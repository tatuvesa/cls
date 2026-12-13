//! Power profiles (`power-profiles-daemon`), AC/battery profile switching, low-battery
//! alerts, idle sleep/lock timers, and session power actions.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;

use cls_config::{NAMESPACE_PREFIX, Power, SuspendAction};
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{cairo, gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use super::battery::{self, Charge};
use super::brightness;
use super::idle::{IdleEvent, IdleStage, IdleWatcher};
use super::laptop;
use super::{Listeners, Props, prop};

const CANDIDATES: [(&str, &str); 2] = [
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
    ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PowerState {
    pub available: bool,
    pub active_profile: String,
    pub profiles: Vec<String>,
    pub inhibited: bool,
}

impl PowerState {
    pub fn label(profile: &str) -> &'static str {
        match profile {
            "power-saver" => "Power saver",
            "balanced" => "Balanced",
            "performance" => "Performance",
            _ => "Unknown",
        }
    }

    pub fn icon_name(profile: &str) -> &'static str {
        match profile {
            "power-saver" => "power-profile-power-saver-symbolic",
            "performance" => "power-profile-performance-symbolic",
            _ => "power-profile-balanced-symbolic",
        }
    }
}

#[derive(Default)]
struct BlackoutState {
    windows: Vec<gtk::Window>,
    saved_kbd: Option<i32>,
    hid_cursor: bool,
}

impl BlackoutState {
    fn active(&self) -> bool {
        !self.windows.is_empty()
    }

    fn enter(&mut self, app: &gtk::Application) {
        if self.active() {
            return;
        }
        let Some(display) = gdk::Display::default() else { return };
        let monitors = display.monitors();
        for i in 0..monitors.n_items() {
            let Some(mon) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue };
            let win = gtk::Window::builder()
                .application(app)
                .decorated(false)
                .resizable(false)
                .build();
            win.add_css_class("cls-blackout");
            win.init_layer_shell();
            win.set_layer(Layer::Overlay);
            win.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-blackout")));
            win.set_monitor(Some(&mon));
            win.set_keyboard_mode(KeyboardMode::None);
            win.set_exclusive_zone(-1);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                win.set_anchor(edge, true);
            }
            // Empty input region: mouse moves and keystrokes pass straight through so
            // Wayland ext-idle-notify-v1 fires Resumed within 1 frame without eating input.
            win.connect_realize(|w| {
                if let Some(surface) = w.surface() {
                    surface.set_input_region(Some(&cairo::Region::create()));
                }
            });
            win.present();
            self.windows.push(win);
        }
        if let Some(kb) = laptop::kbd_backlight()
            && kb.current > 0
        {
            self.saved_kbd = Some(kb.current);
            laptop::set_kbd_backlight(0);
        }
        // Hide the mouse cursor during OLED blackout so not even the pointer can burn in.
        let _ = cls_hypr::eval(
            "if _G.cls_blackout_cursor_timeout == nil then \
                local ok, v = pcall(hl.get_config, \"cursor:inactive_timeout\") \
                _G.cls_blackout_cursor_timeout = ok and v or 0 \
            end \
            pcall(hl.config, { cursor = { inactive_timeout = 1 } })",
        );
        self.hid_cursor = true;
    }

    fn exit(&mut self) {
        for w in self.windows.drain(..) {
            w.destroy();
        }
        if let Some(level) = self.saved_kbd.take() {
            laptop::set_kbd_backlight(level);
        }
        if self.hid_cursor {
            self.hid_cursor = false;
            let _ = cls_hypr::eval(
                "if _G.cls_blackout_cursor_timeout ~= nil then \
                    pcall(hl.config, { cursor = { inactive_timeout = _G.cls_blackout_cursor_timeout } }) \
                    _G.cls_blackout_cursor_timeout = nil \
                end",
            );
        }
    }
}

pub struct Service {
    state: RefCell<PowerState>,
    listeners: Listeners<PowerState>,
    conn: RefCell<Option<gio::DBusConnection>>,
    endpoint: RefCell<Option<(&'static str, &'static str)>>,
    watch: RefCell<Option<gio::SignalSubscription>>,
    app: RefCell<Option<gtk::Application>>,
    config: RefCell<Power>,
    idle: IdleWatcher,
    dim_saved_brightness: Rc<Cell<Option<u32>>>,
    blackout: Rc<RefCell<BlackoutState>>,
    last_on_battery: Cell<Option<bool>>,
    alert_tracker: RefCell<BatteryAlertTracker>,
}

thread_local! {
    static SERVICE: OnceCell<Rc<Service>> = const { OnceCell::new() };
}

pub fn get() -> Rc<Service> {
    SERVICE.with(|s| s.get_or_init(Service::start).clone())
}

impl Service {
    fn start() -> Rc<Self> {
        let service = Rc::new(Self {
            state: RefCell::default(),
            listeners: Listeners::default(),
            conn: RefCell::default(),
            endpoint: RefCell::default(),
            watch: RefCell::default(),
            app: RefCell::default(),
            config: RefCell::default(),
            idle: IdleWatcher::default(),
            dim_saved_brightness: Rc::new(Cell::new(None)),
            blackout: Rc::new(RefCell::new(BlackoutState::default())),
            last_on_battery: Cell::new(None),
            alert_tracker: RefCell::new(BatteryAlertTracker::default()),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::System, move |conn| {
            let Some(s) = weak.upgrade() else { return };
            *s.conn.borrow_mut() = Some(conn.clone());
            s.probe_daemon(0);
        });

        let weak = Rc::downgrade(&service);
        battery::get().subscribe(move |b| {
            let Some(s) = weak.upgrade() else { return false };
            s.on_battery_update(b);
            true
        });

        service
    }

    fn probe_daemon(self: &Rc<Self>, idx: usize) {
        let Some((name, path)) = CANDIDATES.get(idx).copied() else {
            return;
        };
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn else { return };
        let weak = Rc::downgrade(self);
        let conn_cb = conn.clone();
        super::get_all(&conn, name, path, name, move |props| {
            let Some(s) = weak.upgrade() else { return };
            if props.is_empty() {
                s.probe_daemon(idx + 1);
                return;
            }
            *s.endpoint.borrow_mut() = Some((name, path));
            let w = Rc::downgrade(&s);
            *s.watch.borrow_mut() = Some(super::on_props_changed(&conn_cb, name, path, name, move |changed, _| {
                if let Some(s) = w.upgrade() {
                    s.apply_props(&changed);
                }
            }));
            s.apply_props(&props);
        });
    }

    fn apply_props(&self, props: &Props) {
        let mut st = self.state.borrow().clone();
        st.available = true;
        if let Some(active) = prop::<String>(props, "ActiveProfile") {
            st.active_profile = active;
        }
        if let Some(v) = props.get("Profiles")
            && let Some(list) = v.get::<Vec<HashMap<String, glib::Variant>>>()
        {
            let profiles: Vec<String> = list
                .into_iter()
                .filter_map(|m| m.get("Profile").and_then(|v| v.get::<String>()))
                .collect();
            if !profiles.is_empty() {
                st.profiles = profiles;
            }
        }
        if *self.state.borrow() != st {
            *self.state.borrow_mut() = st.clone();
            self.listeners.emit(&st);
        }
    }

    pub fn subscribe(&self, f: impl Fn(&PowerState) -> bool + 'static) {
        let cur = self.state.borrow().clone();
        self.listeners.add(&cur, f);
    }

    pub fn current(&self) -> PowerState {
        self.state.borrow().clone()
    }

    pub fn set_profile(&self, profile: &str) -> bool {
        let conn = self.conn.borrow().clone();
        let ep = *self.endpoint.borrow();
        let (Some(conn), Some((name, path))) = (conn, ep) else { return false };
        if !self.state.borrow().profiles.iter().any(|p| p == profile) {
            return false;
        }
        let args = (name, "ActiveProfile", profile.to_variant()).to_variant();
        conn.call(
            Some(name),
            path,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
            |res| {
                if let Err(e) = res {
                    eprintln!("cls: power: failed to set ActiveProfile: {e}");
                }
            },
        );
        let mut st = self.state.borrow().clone();
        if st.active_profile != profile {
            st.active_profile = profile.to_owned();
            *self.state.borrow_mut() = st.clone();
            self.listeners.emit(&st);
        }
        true
    }

    pub fn cycle_profile(&self) -> Option<String> {
        let st = self.state.borrow().clone();
        if !st.available || st.profiles.is_empty() {
            return None;
        }
        let idx = st.profiles.iter().position(|p| p == &st.active_profile).unwrap_or(0);
        let next = st.profiles[(idx + 1) % st.profiles.len()].clone();
        self.set_profile(&next).then_some(next)
    }

    pub fn set_app(&self, app: &gtk::Application) {
        *self.app.borrow_mut() = Some(app.clone());
    }

    pub fn restore_idle_effects(&self) {
        self.blackout.borrow_mut().exit();
        if let Some(saved) = self.dim_saved_brightness.take() {
            brightness::get().set_percent(saved);
        }
    }

    pub fn set_inhibited(&self, inhibited: bool) {
        let mut st = self.state.borrow().clone();
        if st.inhibited == inhibited {
            return;
        }
        st.inhibited = inhibited;
        *self.state.borrow_mut() = st.clone();
        self.listeners.emit(&st);
        if inhibited {
            self.restore_idle_effects();
        }
        self.sync_idle();
    }

    pub fn apply_config(&self, cfg: &Power) {
        *self.config.borrow_mut() = cfg.clone();
        if !cfg.oled_blackout_enabled {
            self.blackout.borrow_mut().exit();
        }
        if !cfg.dim_enabled
            && let Some(saved) = self.dim_saved_brightness.take()
        {
            brightness::get().set_percent(saved);
        }
        self.sync_idle();
    }

    fn on_battery_update(&self, b: &battery::Battery) {
        if !b.present {
            return;
        }
        let on_battery = matches!(b.charge, Charge::Discharging | Charge::Empty);
        let prev = self.last_on_battery.replace(Some(on_battery));
        if prev != Some(on_battery) {
            if !on_battery {
                self.alert_tracker.borrow_mut().reset();
            }
            let cfg = self.config.borrow().clone();
            let wanted = if on_battery { &cfg.battery_profile } else { &cfg.ac_profile };
            if !wanted.trim().is_empty() {
                self.set_profile(wanted.trim());
            }
            self.sync_idle();
        }
        let cfg = self.config.borrow().clone();
        if cfg.battery_low_notify {
            let pct = b.percent.round().clamp(0.0, 100.0) as u32;
            if let Some(alert) = self.alert_tracker.borrow_mut().update(on_battery, pct, cfg.battery_low_percent) {
                let time_note = if b.time_to_empty > 0 {
                    format!(" (~{} left)", super::duration(b.time_to_empty))
                } else {
                    String::new()
                };
                if alert.stern_critical {
                    send_battery_alert(
                        &format!("CRITICAL BATTERY — {pct}% remaining!"),
                        &format!("Plug in your charger immediately{time_note} to avoid losing unsaved work."),
                        true,
                        0,
                    );
                } else if alert.step <= 10 {
                    send_battery_alert(
                        &format!("Battery very low ({pct}%)"),
                        &format!("Plug in your charger soon{time_note}."),
                        false,
                        14_000,
                    );
                } else {
                    send_battery_alert(
                        &format!("Battery low ({pct}%)"),
                        &format!("{pct}% remaining{time_note}."),
                        false,
                        14_000,
                    );
                }
            }
        }
    }

    fn sync_idle(&self) {
        let cfg = self.config.borrow().clone();
        if self.state.borrow().inhibited {
            self.idle.configure(&[], |_| {});
            return;
        }
        let on_battery = self.last_on_battery.get().unwrap_or(false);
        let dim_mins = if cfg.dim_enabled {
            if on_battery { cfg.battery_dim_mins } else { cfg.ac_dim_mins }
        } else {
            0
        };
        let blackout_mins = if cfg.oled_blackout_enabled {
            if on_battery { cfg.battery_blackout_mins } else { cfg.ac_blackout_mins }
        } else {
            0
        };
        let lock_mins = if cfg.auto_lock {
            if on_battery { cfg.battery_lock_mins } else { cfg.ac_lock_mins }
        } else {
            0
        };
        let dpms_mins = if on_battery { cfg.battery_dpms_mins } else { cfg.ac_dpms_mins };
        let suspend_mins = if on_battery { cfg.battery_suspend_mins } else { cfg.ac_suspend_mins };
        let timers = [
            (dim_mins, IdleStage::Dim),
            (blackout_mins, IdleStage::Blackout),
            (lock_mins, IdleStage::Lock),
            (dpms_mins, IdleStage::Dpms),
            (suspend_mins, IdleStage::Suspend),
        ];
        let cfg_for_cb = cfg;
        let dim_saved = self.dim_saved_brightness.clone();
        let blackout = self.blackout.clone();
        let app = self.app.borrow().clone();
        self.idle.configure(&timers, move |ev| match ev {
            IdleEvent::Idled(IdleStage::Dim) => {
                let target = cfg_for_cb.dim_percent.clamp(1, 80);
                let br = brightness::get();
                let cur = br.current();
                if cur.available && cur.percent > target {
                    if dim_saved.get().is_none() {
                        dim_saved.set(Some(cur.percent));
                    }
                    br.set_percent(target);
                }
            }
            IdleEvent::Resumed(IdleStage::Dim) => {
                if let Some(saved) = dim_saved.take() {
                    brightness::get().set_percent(saved);
                }
            }
            IdleEvent::Idled(IdleStage::Blackout) => {
                if let Some(app) = app.as_ref() {
                    blackout.borrow_mut().enter(app);
                }
            }
            IdleEvent::Resumed(IdleStage::Blackout) => {
                blackout.borrow_mut().exit();
            }
            IdleEvent::Idled(IdleStage::Lock) => {
                blackout.borrow_mut().exit();
                run_lock(&cfg_for_cb);
            }
            IdleEvent::Idled(IdleStage::Dpms) => {
                let _ = cls_hypr::dispatch("hl.dsp.dpms(\"off\")");
            }
            IdleEvent::Resumed(IdleStage::Dpms) => {
                let _ = cls_hypr::dispatch("hl.dsp.dpms(\"on\")");
            }
            IdleEvent::Idled(IdleStage::Suspend) => {
                blackout.borrow_mut().exit();
                run_suspend_with_optional_lock(&cfg_for_cb, cfg_for_cb.suspend_action.systemctl_arg());
            }
            _ => {}
        });
    }
}

pub fn resolve_lock_command(cfg: &Power) -> Option<String> {
    let cmd = cfg.lock_command.trim();
    if cmd.is_empty() {
        return Some("loginctl lock-session".into());
    }
    // If the default `hyprlock` isn't installed on a clean machine, try common lockers
    // before falling back to loginctl.
    if cmd == "hyprlock" && glib::find_program_in_path("hyprlock").is_none() {
        for fallback in ["swaylock", "gtklock"] {
            if glib::find_program_in_path(fallback).is_some() {
                return Some(fallback.into());
            }
        }
        return Some("loginctl lock-session".into());
    }
    Some(cmd.to_owned())
}

fn run_lock(cfg: &Power) {
    if let Some(cmd) = resolve_lock_command(cfg) {
        crate::services::run_command(&cmd);
    }
}

fn run_suspend_with_optional_lock(cfg: &Power, systemctl_arg: &str) {
    if cfg.lock_before_suspend
        && let Some(lock) = resolve_lock_command(cfg)
    {
        // Give the lock screen a moment to grab the surface before suspending so the
        // desktop doesn't flash on resume.
        let cmd = format!("({lock}) >/dev/null 2>&1 & sleep 0.35 && systemctl {systemctl_arg}");
        let _ = Command::new("sh").args(["-c", &cmd]).spawn();
        return;
    }
    let _ = Command::new("systemctl").arg(systemctl_arg).spawn();
}

pub fn run_session_action(action: &str, cfg: &Power) {
    match action {
        "lock" => run_lock(cfg),
        "logout" => {
            let _ = cls_hypr::dispatch("hl.dsp.exit()");
        }
        "suspend" => run_suspend_with_optional_lock(cfg, cfg.suspend_action.systemctl_arg()),
        "hibernate" => run_suspend_with_optional_lock(cfg, SuspendAction::Hibernate.systemctl_arg()),
        "reboot" => {
            let _ = Command::new("systemctl").arg("reboot").spawn();
        }
        "reboot-uefi" => {
            let _ = Command::new("systemctl").args(["reboot", "--firmware-setup"]).spawn();
        }
        "poweroff" => {
            let _ = Command::new("systemctl").arg("poweroff").spawn();
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BatteryAlert {
    step: u32,
    stern_critical: bool,
}

/// Emits low-battery alerts at descending 5% milestones (e.g. 20%, 15%, 10%, 5%)
/// without spamming on minor percentage fluctuations, and triggers a stern persistent
/// warning at <= 5%.
#[derive(Default)]
struct BatteryAlertTracker {
    last_step: Option<u32>,
}

impl BatteryAlertTracker {
    fn reset(&mut self) {
        self.last_step = None;
    }

    fn update(&mut self, on_battery: bool, pct: u32, low_threshold: u32) -> Option<BatteryAlert> {
        if !on_battery {
            self.last_step = None;
            return None;
        }
        let threshold = low_threshold.max(5);
        if pct > threshold {
            // Only clear once battery recovers well above threshold (hysteresis).
            if pct > threshold + 5 {
                self.last_step = None;
            }
            return None;
        }
        // Round up to the 5% bucket (20->20, 19..16->20, 15->15, 14..11->15, 10->10, 5..0->5).
        let step = if pct <= 5 { 5 } else { ((pct + 4) / 5) * 5 }.min(threshold);
        let should_fire = match self.last_step {
            None => true,
            Some(prev) => step < prev,
        };
        if !should_fire {
            return None;
        }
        self.last_step = Some(step);
        Some(BatteryAlert { step, stern_critical: step <= 5 })
    }
}

fn send_battery_alert(summary: &str, body: &str, critical: bool, timeout_ms: i32) {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let mut hints = HashMap::<String, glib::Variant>::new();
    hints.insert("urgency".into(), (if critical { 2u8 } else { 1u8 }).to_variant());
    hints.insert("x-canonical-private-synchronous".into(), "cls-battery-low".to_variant());
    let args = (
        "CLS",
        0u32,
        if critical { "battery-empty-symbolic" } else { "battery-caution-symbolic" },
        summary,
        body,
        Vec::<String>::new(),
        hints,
        timeout_ms,
    )
        .to_variant();
    conn.call(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&args),
        Some(glib::VariantTy::new("(u)").expect("valid type")),
        gio::DBusCallFlags::NO_AUTO_START,
        2000,
        gio::Cancellable::NONE,
        |_| {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_alerts_fire_every_5_percent_without_spam() {
        let mut t = BatteryAlertTracker::default();
        assert_eq!(t.update(true, 25, 20), None);
        // 20% milestone fires once
        assert_eq!(t.update(true, 20, 20), Some(BatteryAlert { step: 20, stern_critical: false }));
        assert_eq!(t.update(true, 19, 20), None);
        assert_eq!(t.update(true, 16, 20), None);
        // 15% milestone fires once, fluctuation back to 16% does not re-trigger
        assert_eq!(t.update(true, 15, 20), Some(BatteryAlert { step: 15, stern_critical: false }));
        assert_eq!(t.update(true, 16, 20), None);
        assert_eq!(t.update(true, 15, 20), None);
        // 10% milestone
        assert_eq!(t.update(true, 10, 20), Some(BatteryAlert { step: 10, stern_critical: false }));
        assert_eq!(t.update(true, 8, 20), None);
        // 5% triggers stern critical warning once
        assert_eq!(t.update(true, 5, 20), Some(BatteryAlert { step: 5, stern_critical: true }));
        assert_eq!(t.update(true, 4, 20), None);
        assert_eq!(t.update(true, 2, 20), None);
        // Plugging in resets tracker
        assert_eq!(t.update(false, 4, 20), None);
        assert_eq!(t.update(true, 15, 20), Some(BatteryAlert { step: 15, stern_critical: false }));
    }
}
