//! Laptop hardware OSD watchers & controls:
//! - Keyboard backlight (`org.freedesktop.UPower.KbdBacklight` D-Bus signals + Linux
//!   `brightness_hw_changed` `POLLPRI` for instant `Fn+Space` feedback)
//! - Airplane mode (`/dev/rfkill` `poll(POLLIN)` with sysfs fallback, coalescing burst flips)
//! - Touchpad enable/disable (Hyprland `hl.device({ name = ..., enabled = ... })` via
//!   `cls ipc touchpad` plus ACPI/sysfs `touchpad` / `inhibited` watcher)
//! - Caps Lock (`/sys/class/leds/*::capslock/brightness`, hotplug-aware across all keyboards)
//! - Fn Lock (`/sys/class/leds/*fnlock*/brightness_hw_changed` `POLLPRI` + ACPI `fn_lock`)

use std::cell::Cell;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use gtk4::{gio, glib};

use crate::osd::Osd;

const O_NONBLOCK: i32 = 0x800;
const POLLIN: i16 = 0x0001;
const POLLPRI: i16 = 0x0002;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

const UPOWER_NAME: &str = "org.freedesktop.UPower";
const KBD_PATH: &str = "/org/freedesktop/UPower/KbdBacklight";
const KBD_IFACE: &str = "org.freedesktop.UPower.KbdBacklight";

// Linux <linux/rfkill.h> constants and layout.
const RFKILL_TYPE_WLAN: u8 = 1;
const RFKILL_TYPE_BLUETOOTH: u8 = 2;
const RFKILL_TYPE_WWAN: u8 = 5;
const RFKILL_OP_DEL: u8 = 1;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct RfkillEvent {
    idx: u32,
    type_: u8,
    op: u8,
    soft: u8,
    hard: u8,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

#[derive(Debug, Clone, Copy)]
enum HwEvent {
    KbdBacklight { current: i32, max: i32 },
    AirplaneMode(bool),
    Touchpad(bool),
    CapsLock(bool),
    FnLock(bool),
}

thread_local! {
    static TOUCHPAD_ENABLED: Cell<bool> = const { Cell::new(true) };
    static LAST_TOUCHPAD_OSD: Cell<Option<(bool, Instant)>> = const { Cell::new(None) };
    static LAST_KBD_OSD: Cell<Option<(i32, i32, Instant)>> = const { Cell::new(None) };
    static KBD_MAX_CACHE: Cell<i32> = const { Cell::new(0) };
}

/// Start all background hardware OSD watchers and route changes to `osd`.
pub fn start(osd: Rc<Osd>) {
    // 1. UPower D-Bus watcher for keyboard backlight (catches software & UPower hardware events).
    start_kbd_dbus_watcher(&osd);

    // 2. Kernel/sysfs watchers in lightweight blocking threads (0% CPU when idle).
    let (tx, rx) = async_channel::unbounded::<HwEvent>();

    let tx_kbd = tx.clone();
    let _ = thread::Builder::new().name("cls-kbd-bl".into()).spawn(move || watch_kbd_sysfs(tx_kbd));

    let tx_rf = tx.clone();
    let _ = thread::Builder::new().name("cls-rfkill".into()).spawn(move || watch_rfkill(tx_rf));

    let tx_leds = tx;
    let _ = thread::Builder::new().name("cls-hw-leds".into()).spawn(move || watch_leds_and_sysfs(tx_leds));

    let weak = Rc::downgrade(&osd);
    glib::spawn_future_local(async move {
        while let Ok(ev) = rx.recv().await {
            let Some(osd) = weak.upgrade() else { break };
            match ev {
                HwEvent::KbdBacklight { current, max } => emit_kbd_osd(&osd, current, max),
                HwEvent::AirplaneMode(enabled) => osd.show_airplane_mode(enabled),
                HwEvent::Touchpad(enabled) => {
                    TOUCHPAD_ENABLED.with(|c| c.set(enabled));
                    emit_touchpad_osd(&osd, enabled);
                }
                HwEvent::CapsLock(enabled) => osd.show_caps_lock(enabled),
                HwEvent::FnLock(enabled) => osd.show_fn_lock(enabled),
            }
        }
    });
}

/// Handle `cls ipc touchpad toggle|on|off`: applies the state to every Hyprland touchpad
/// device via `hl.device(name, { enabled = ... })` and shows the Touchpad OSD.
pub fn touchpad_action(action: &str, osd: &Rc<Osd>) {
    let next = match action.trim() {
        "on" | "enable" => true,
        "off" | "disable" => false,
        _ => TOUCHPAD_ENABLED.with(|c| !c.get()),
    };
    TOUCHPAD_ENABLED.with(|c| c.set(next));

    for name in hypr_touchpad_devices() {
        let code = format!("hl.device({{ name = {}, enabled = {next} }})", cls_hypr::lua_string(&name));
        if let Err(e) = cls_hypr::eval(&code) {
            eprintln!("cls: touchpad: failed to set {name} enabled={next}: {e}");
        }
    }
    emit_touchpad_osd(osd, next);
}

fn emit_kbd_osd(osd: &Rc<Osd>, current: i32, max: i32) {
    if max <= 0 {
        return;
    }
    let current = current.clamp(0, max);
    let now = Instant::now();
    let dup = LAST_KBD_OSD.with(|cell| {
        if let Some((prev_cur, prev_max, at)) = cell.get()
            && prev_cur == current
            && prev_max == max
            && now.duration_since(at) < Duration::from_millis(350)
        {
            return true;
        }
        cell.set(Some((current, max, now)));
        false
    });
    if !dup {
        osd.show_keyboard_backlight(current, max);
    }
}

fn emit_touchpad_osd(osd: &Rc<Osd>, enabled: bool) {
    let now = Instant::now();
    let dup = LAST_TOUCHPAD_OSD.with(|cell| {
        if let Some((prev, at)) = cell.get()
            && prev == enabled
            && now.duration_since(at) < Duration::from_millis(350)
        {
            return true;
        }
        cell.set(Some((enabled, now)));
        false
    });
    if !dup {
        osd.show_touchpad(enabled);
    }
}

// ---------------------------------------------------------------------------------------
// Keyboard backlight (UPower D-Bus + Linux LED brightness_hw_changed POLLPRI)
// ---------------------------------------------------------------------------------------

fn start_kbd_dbus_watcher(osd: &Rc<Osd>) {
    let weak = Rc::downgrade(osd);
    super::connect(gio::BusType::System, move |conn| {
        if let Some(kb) = super::laptop::kbd_backlight() {
            KBD_MAX_CACHE.with(|c| c.set(kb.max));
        }
        let weak1 = weak.clone();
        let sub1 = conn.subscribe_to_signal(
            Some(UPOWER_NAME),
            Some(KBD_IFACE),
            Some("BrightnessChanged"),
            Some(KBD_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |sig| {
                let Some(osd) = weak1.upgrade() else { return };
                if let Some(level) = sig.parameters.child_value(0).get::<i32>() {
                    let max = resolve_kbd_max();
                    emit_kbd_osd(&osd, level, max);
                }
            },
        );
        let weak2 = weak.clone();
        let sub2 = conn.subscribe_to_signal(
            Some(UPOWER_NAME),
            Some(KBD_IFACE),
            Some("BrightnessChangedWithSource"),
            Some(KBD_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |sig| {
                let Some(osd) = weak2.upgrade() else { return };
                if let Some(level) = sig.parameters.child_value(0).get::<i32>() {
                    let max = resolve_kbd_max();
                    emit_kbd_osd(&osd, level, max);
                }
            },
        );
        // Keep subscriptions alive for the lifetime of the shell.
        std::mem::forget(sub1);
        std::mem::forget(sub2);
    });
}

fn resolve_kbd_max() -> i32 {
    let cached = KBD_MAX_CACHE.with(|c| c.get());
    if cached > 0 {
        return cached;
    }
    let max = find_kbd_led_dir()
        .and_then(|d| read_i32(&d.join("max_brightness")))
        .or_else(|| super::laptop::kbd_backlight().map(|k| k.max))
        .unwrap_or(0);
    if max > 0 {
        KBD_MAX_CACHE.with(|c| c.set(max));
    }
    max
}

fn find_kbd_led_dir() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir("/sys/class/leds")
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.to_ascii_lowercase().contains("kbd_backlight").then(|| e.path())
        })
        .collect();
    dirs.sort();
    dirs.into_iter().next()
}

fn read_i32(path: &Path) -> Option<i32> {
    fs::read_to_string(path).ok()?.trim().parse::<i32>().ok()
}

fn watch_kbd_sysfs(tx: async_channel::Sender<HwEvent>) {
    let Some(dir) = find_kbd_led_dir() else { return };
    let max = read_i32(&dir.join("max_brightness")).unwrap_or(0);
    if max <= 0 {
        return;
    }
    let hw_path = dir.join("brightness_hw_changed");
    let br_path = dir.join("brightness");
    let mut last = read_i32(&br_path).unwrap_or(0);

    if let Ok(mut file) = OpenOptions::new().read(true).open(&hw_path) {
        let mut scratch = String::new();
        let _ = file.read_to_string(&mut scratch);
        loop {
            let mut pfd = PollFd { fd: file.as_raw_fd(), events: POLLPRI | POLLERR, revents: 0 };
            let rc = unsafe { poll(&mut pfd, 1, -1) };
            if rc <= 0 {
                continue;
            }
            if (pfd.revents & (POLLHUP | POLLNVAL)) != 0 {
                break;
            }
            let _ = file.seek(SeekFrom::Start(0));
            scratch.clear();
            let _ = file.read_to_string(&mut scratch);
            let cur = scratch
                .trim()
                .parse::<i32>()
                .ok()
                .or_else(|| read_i32(&br_path))
                .unwrap_or(last);
            if cur != last {
                last = cur;
                if tx.send_blocking(HwEvent::KbdBacklight { current: cur, max }).is_err() {
                    break;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Airplane mode (/dev/rfkill poll(POLLIN) with sysfs fallback)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct AirplaneTracker {
    radios: HashMap<u32, (u8, bool)>,
    prev_airplane: Option<bool>,
}

impl AirplaneTracker {
    fn is_tracked_type(ty: u8) -> bool {
        matches!(ty, RFKILL_TYPE_WLAN | RFKILL_TYPE_BLUETOOTH | RFKILL_TYPE_WWAN)
    }

    fn apply_event(&mut self, ev: RfkillEvent) {
        if ev.op == RFKILL_OP_DEL {
            self.radios.remove(&ev.idx);
            return;
        }
        if Self::is_tracked_type(ev.type_) {
            let blocked = ev.soft != 0 || ev.hard != 0;
            self.radios.insert(ev.idx, (ev.type_, blocked));
        }
    }

    fn is_airplane(&self) -> Option<bool> {
        if self.radios.is_empty() {
            return None;
        }
        // Airplane mode is on when every tracked wireless radio (WLAN/BT/WWAN) is blocked.
        Some(self.radios.values().all(|&(_, blocked)| blocked))
    }

    /// Capture initial baseline without firing an OSD.
    fn init_baseline(&mut self) {
        self.prev_airplane = self.is_airplane();
    }

    /// Evaluate current state; returns `Some(enabled)` only when airplane mode toggled.
    fn check_transition(&mut self) -> Option<bool> {
        let cur = self.is_airplane()?;
        let prev = self.prev_airplane;
        self.prev_airplane = Some(cur);
        match prev {
            Some(old) if old != cur => Some(cur),
            _ => None,
        }
    }
}

fn drain_rfkill(file: &mut File, tracker: &mut AirplaneTracker) -> bool {
    let mut got_any = false;
    let mut buf = [0u8; std::mem::size_of::<RfkillEvent>()];
    loop {
        match file.read_exact(&mut buf) {
            Ok(()) => {
                // SAFETY: `RfkillEvent` is a plain-old-data C struct matching `<linux/rfkill.h>`.
                let ev: RfkillEvent = unsafe { std::ptr::read_unaligned(buf.as_ptr().cast()) };
                tracker.apply_event(ev);
                got_any = true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(_) => break,
        }
    }
    got_any
}

fn watch_rfkill(tx: async_channel::Sender<HwEvent>) {
    if let Ok(mut file) = OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open("/dev/rfkill") {
        let mut tracker = AirplaneTracker::default();
        drain_rfkill(&mut file, &mut tracker);
        tracker.init_baseline();

        loop {
            let mut pfd = PollFd { fd: file.as_raw_fd(), events: POLLIN, revents: 0 };
            let rc = unsafe { poll(&mut pfd, 1, -1) };
            if rc <= 0 {
                continue;
            }
            if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                break;
            }
            if drain_rfkill(&mut file, &mut tracker) {
                // Coalesce burst flips (e.g. Fn+F8 toggling wlan + bluetooth rfkill indices together).
                thread::sleep(Duration::from_millis(140));
                drain_rfkill(&mut file, &mut tracker);
                if let Some(enabled) = tracker.check_transition()
                    && tx.send_blocking(HwEvent::AirplaneMode(enabled)).is_err()
                {
                    break;
                }
            }
        }
        return;
    }

    // Fallback when `/dev/rfkill` isn't readable: light sysfs polling.
    let mut tracker = AirplaneTracker::default();
    read_rfkill_sysfs(&mut tracker);
    tracker.init_baseline();
    loop {
        thread::sleep(Duration::from_millis(600));
        read_rfkill_sysfs(&mut tracker);
        if let Some(enabled) = tracker.check_transition()
            && tx.send_blocking(HwEvent::AirplaneMode(enabled)).is_err()
        {
            break;
        }
    }
}

fn read_rfkill_sysfs(tracker: &mut AirplaneTracker) {
    tracker.radios.clear();
    let Ok(entries) = fs::read_dir("/sys/class/rfkill") else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(idx) = name.to_str().and_then(|s| s.strip_prefix("rfkill")).and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let dir = entry.path();
        let ty = match fs::read_to_string(dir.join("type")).ok().as_deref().map(str::trim) {
            Some("wlan") => RFKILL_TYPE_WLAN,
            Some("bluetooth") => RFKILL_TYPE_BLUETOOTH,
            Some("wwan") => RFKILL_TYPE_WWAN,
            _ => continue,
        };
        let soft = fs::read_to_string(dir.join("soft")).ok().is_some_and(|v| v.trim() == "1");
        let hard = fs::read_to_string(dir.join("hard")).ok().is_some_and(|v| v.trim() == "1");
        tracker.radios.insert(idx, (ty, soft || hard));
    }
}

// ---------------------------------------------------------------------------------------
// Touchpad device discovery (Hyprland) + ACPI/sysfs fallback watcher
// ---------------------------------------------------------------------------------------

fn hypr_touchpad_devices() -> Vec<String> {
    let Ok(raw) = cls_hypr::request("j/devices") else {
        return Vec::new();
    };
    parse_hypr_touchpad_names(&raw)
}

fn parse_hypr_touchpad_names(json_text: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_text) else {
        return Vec::new();
    };
    let Some(mice) = val.get("mice").and_then(|m| m.as_array()) else {
        return Vec::new();
    };
    mice.iter()
        .filter_map(|m| m.get("name").and_then(|n| n.as_str()))
        .filter(|name| {
            let low = name.to_ascii_lowercase();
            low.contains("touchpad") || low.contains("trackpad")
        })
        .map(str::to_owned)
        .collect()
}

fn find_touchpad_sysfs_paths() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut acpi_paths = Vec::new();
    if let Ok(drivers) = fs::read_dir("/sys/bus/platform/drivers") {
        for drv in drivers.flatten() {
            if let Ok(devs) = fs::read_dir(drv.path()) {
                for dev in devs.flatten() {
                    let p = dev.path().join("touchpad");
                    if p.is_file() {
                        acpi_paths.push(p);
                    }
                }
            }
        }
    }

    let mut inhibited_paths = Vec::new();
    if let Ok(inputs) = fs::read_dir("/sys/class/input") {
        for inp in inputs.flatten() {
            let dir = inp.path();
            let Ok(name) = fs::read_to_string(dir.join("name")) else { continue };
            let low = name.to_ascii_lowercase();
            if low.contains("touchpad") || low.contains("trackpad") {
                let inh = dir.join("inhibited");
                if inh.is_file() {
                    inhibited_paths.push(inh);
                }
            }
        }
    }
    (acpi_paths, inhibited_paths)
}

fn read_touchpad_sysfs_enabled(acpi_paths: &[PathBuf], inhibited_paths: &[PathBuf]) -> Option<bool> {
    for p in acpi_paths {
        if let Ok(text) = fs::read_to_string(p) {
            return Some(text.trim() != "0");
        }
    }
    for p in inhibited_paths {
        if let Ok(text) = fs::read_to_string(p) {
            return Some(text.trim() == "0");
        }
    }
    None
}

fn find_capslock_led_paths() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir("/sys/class/leds") else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if name.to_ascii_lowercase().ends_with("::capslock") {
                let br = e.path().join("brightness");
                br.is_file().then_some(br)
            } else {
                None
            }
        })
        .collect();
    paths.sort();
    paths
}

fn read_capslock_state(paths: &[PathBuf]) -> Option<bool> {
    let mut saw_any = false;
    for p in paths {
        if let Ok(text) = fs::read_to_string(p) {
            saw_any = true;
            if text.trim() != "0" {
                return Some(true);
            }
        }
    }
    saw_any.then_some(false)
}

fn find_fnlock_paths() -> (Option<PathBuf>, Vec<PathBuf>) {
    let mut hw_changed = None;
    let mut value_paths = Vec::new();
    if let Ok(entries) = fs::read_dir("/sys/class/leds") {
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                name.to_ascii_lowercase().contains("fnlock").then(|| e.path())
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            let hw = dir.join("brightness_hw_changed");
            if hw_changed.is_none() && hw.is_file() {
                hw_changed = Some(hw);
            }
            let br = dir.join("brightness");
            if br.is_file() {
                value_paths.push(br);
            }
        }
    }
    if let Ok(drivers) = fs::read_dir("/sys/bus/platform/drivers") {
        for drv in drivers.flatten() {
            if let Ok(devs) = fs::read_dir(drv.path()) {
                for dev in devs.flatten() {
                    let p = dev.path().join("fn_lock");
                    if p.is_file() {
                        value_paths.push(p);
                    }
                }
            }
        }
    }
    (hw_changed, value_paths)
}

fn read_fnlock_state(paths: &[PathBuf]) -> Option<bool> {
    for p in paths {
        if let Ok(text) = fs::read_to_string(p) {
            return Some(text.trim() != "0");
        }
    }
    None
}

/// Unified low-overhead watcher for Fn Lock (instant `POLLPRI` on `brightness_hw_changed`
/// plus ACPI fallback), Caps Lock (all keyboard LEDs, hotplug-aware), and touchpad sysfs.
fn watch_leds_and_sysfs(tx: async_channel::Sender<HwEvent>) {
    let (tp_acpi, tp_inh) = find_touchpad_sysfs_paths();
    let (fn_hw_path, fn_val_paths) = find_fnlock_paths();
    let mut caps_paths = find_capslock_led_paths();

    let mut fn_hw_file = fn_hw_path
        .as_ref()
        .and_then(|p| OpenOptions::new().read(true).open(p).ok());
    let mut fn_scratch = String::new();
    if let Some(ref mut f) = fn_hw_file {
        let _ = f.read_to_string(&mut fn_scratch);
    }

    let mut prev_tp = read_touchpad_sysfs_enabled(&tp_acpi, &tp_inh);
    let mut prev_fn = read_fnlock_state(&fn_val_paths);
    let mut prev_caps = read_capslock_state(&caps_paths);
    let mut last_rescan = Instant::now();

    loop {
        if let Some(ref mut f) = fn_hw_file {
            let mut pfd = PollFd { fd: f.as_raw_fd(), events: POLLPRI | POLLERR, revents: 0 };
            let rc = unsafe { poll(&mut pfd, 1, 120) };
            if rc > 0 {
                if (pfd.revents & (POLLHUP | POLLNVAL)) != 0 {
                    fn_hw_file = None;
                } else {
                    let _ = f.seek(SeekFrom::Start(0));
                    fn_scratch.clear();
                    let _ = f.read_to_string(&mut fn_scratch);
                }
            }
        } else {
            thread::sleep(Duration::from_millis(120));
        }

        // Periodically refresh capslock LEDs so hotplugged USB keyboards are picked up.
        if last_rescan.elapsed() >= Duration::from_secs(3) {
            caps_paths = find_capslock_led_paths();
            last_rescan = Instant::now();
        }

        let cur_fn = (!fn_scratch.trim().is_empty())
            .then(|| fn_scratch.trim() != "0")
            .or_else(|| read_fnlock_state(&fn_val_paths));
        fn_scratch.clear();
        if let (Some(old), Some(new)) = (prev_fn, cur_fn)
            && old != new
            && tx.send_blocking(HwEvent::FnLock(new)).is_err()
        {
            break;
        }
        if cur_fn.is_some() {
            prev_fn = cur_fn;
        }

        let cur_caps = read_capslock_state(&caps_paths);
        if let (Some(old), Some(new)) = (prev_caps, cur_caps)
            && old != new
            && tx.send_blocking(HwEvent::CapsLock(new)).is_err()
        {
            break;
        }
        if cur_caps.is_some() {
            prev_caps = cur_caps;
        }

        if !tp_acpi.is_empty() || !tp_inh.is_empty() {
            let cur_tp = read_touchpad_sysfs_enabled(&tp_acpi, &tp_inh);
            if let (Some(old), Some(new)) = (prev_tp, cur_tp)
                && old != new
                && tx.send_blocking(HwEvent::Touchpad(new)).is_err()
            {
                break;
            }
            if cur_tp.is_some() {
                prev_tp = cur_tp;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn airplane_tracker_only_fires_when_all_radios_flip() {
        let mut t = AirplaneTracker::default();
        t.apply_event(RfkillEvent { idx: 0, type_: RFKILL_TYPE_BLUETOOTH, op: 0, soft: 0, hard: 0 });
        t.apply_event(RfkillEvent { idx: 1, type_: RFKILL_TYPE_WLAN, op: 0, soft: 0, hard: 0 });
        t.init_baseline();

        // Disabling only Bluetooth while Wi-Fi stays on is NOT airplane mode.
        t.apply_event(RfkillEvent { idx: 0, type_: RFKILL_TYPE_BLUETOOTH, op: 2, soft: 1, hard: 0 });
        assert_eq!(t.check_transition(), None);

        // Blocking Wi-Fi too enters airplane mode.
        t.apply_event(RfkillEvent { idx: 1, type_: RFKILL_TYPE_WLAN, op: 2, soft: 1, hard: 0 });
        assert_eq!(t.check_transition(), Some(true));

        // Unblocking Wi-Fi exits airplane mode.
        t.apply_event(RfkillEvent { idx: 1, type_: RFKILL_TYPE_WLAN, op: 2, soft: 0, hard: 0 });
        assert_eq!(t.check_transition(), Some(false));
    }

    #[test]
    fn parses_hyprland_touchpad_devices() {
        let json = r#"{
            "mice": [
                {"name": "logitech-usb-mouse"},
                {"name": "syna2ba6:00-06cb:cef5-touchpad"},
                {"name": "apple-magic-trackpad"}
            ]
        }"#;
        assert_eq!(
            parse_hypr_touchpad_names(json),
            vec!["syna2ba6:00-06cb:cef5-touchpad", "apple-magic-trackpad"]
        );
    }
}
