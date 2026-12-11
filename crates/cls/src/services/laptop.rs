//! Laptop-specific hardware telemetry and controls:
//! - Live battery wattage, health % and cycle count from `/sys/class/power_supply/BAT*`
//! - Battery conservation / charge-limit mode (`ideapad_acpi` conservation_mode and
//!   standard `charge_control_end_threshold` on ThinkPad/ASUS/Dell/Framework)
//! - Keyboard backlight brightness via `org.freedesktop.UPower.KbdBacklight` (no sudo)
//! - Fn-lock state from `/sys/class/leds/platform::fnlock`

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gtk4::gio;
use gtk4::prelude::*;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BatteryTelemetry {
    pub watts: Option<f64>,
    pub health_percent: Option<u32>,
    pub cycle_count: Option<u32>,
    pub energy_wh: Option<(f64, f64)>,
}

/// Read live wattage, battery health % and cycle count from the first battery in sysfs.
pub fn battery_telemetry() -> BatteryTelemetry {
    let Some(dir) = first_battery_dir() else {
        return BatteryTelemetry::default();
    };
    let read_u64 = |name: &str| -> Option<u64> {
        fs::read_to_string(dir.join(name)).ok()?.trim().parse::<u64>().ok()
    };

    let watts = read_u64("power_now")
        .map(|uw| uw as f64 / 1_000_000.0)
        .or_else(|| {
            let ua = read_u64("current_now")?;
            let uv = read_u64("voltage_now")?;
            Some((ua as f64 * uv as f64) / 1e12)
        })
        .filter(|w| *w >= 0.05 && *w < 500.0);

    let (energy_now, energy_full, energy_design) = match (
        read_u64("energy_now"),
        read_u64("energy_full"),
        read_u64("energy_full_design"),
    ) {
        (now, Some(full), Some(design)) if full > 0 && design > 0 => (now, Some(full), Some(design)),
        _ => (read_u64("charge_now"), read_u64("charge_full"), read_u64("charge_full_design")),
    };

    let health_percent = match (energy_full, energy_design) {
        (Some(full), Some(design)) if design > 0 => {
            Some(((full as f64 / design as f64) * 100.0).round().clamp(1.0, 100.0) as u32)
        }
        _ => None,
    };

    let energy_wh = match (read_u64("energy_now"), read_u64("energy_full")) {
        (Some(now), Some(full)) if full > 0 => Some((now as f64 / 1_000_000.0, full as f64 / 1_000_000.0)),
        _ => match (energy_now, energy_full, read_u64("voltage_min_design").or_else(|| read_u64("voltage_now"))) {
            (Some(now), Some(full), Some(uv)) if full > 0 && uv > 0 => {
                Some(((now as f64 * uv as f64) / 1e12, (full as f64 * uv as f64) / 1e12))
            }
            _ => None,
        },
    };

    let cycle_count = read_u64("cycle_count").filter(|c| *c > 0 && *c < 100_000).map(|c| c as u32);
    BatteryTelemetry { watts, health_percent, cycle_count, energy_wh }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChargeLimitKind {
    /// Lenovo IdeaPad / Legion `ideapad_acpi/.../conservation_mode` (0 = full, 1 = conserve ~60–80%).
    IdeapadConservation(PathBuf),
    /// Standard Linux `charge_control_end_threshold` (toggles 80% vs 100%).
    EndThreshold(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChargeLimit {
    pub kind: ChargeLimitKind,
    pub active: bool,
    pub label: &'static str,
    pub detail: &'static str,
}

/// Detect whether this laptop supports battery conservation / charge limiting.
pub fn charge_limit() -> Option<ChargeLimit> {
    if let Some(p) = find_ideapad_attr("conservation_mode")
        && let Ok(text) = fs::read_to_string(&p)
    {
        let active = text.trim() == "1";
        return Some(ChargeLimit {
            kind: ChargeLimitKind::IdeapadConservation(p),
            active,
            label: "Conservation mode",
            detail: "Caps charge around 60–80% to extend battery lifespan",
        });
    }
    if let Some(dir) = first_battery_dir() {
        let p = dir.join("charge_control_end_threshold");
        if let Ok(text) = fs::read_to_string(&p)
            && let Ok(val) = text.trim().parse::<u32>()
        {
            return Some(ChargeLimit {
                kind: ChargeLimitKind::EndThreshold(p),
                active: val <= 85,
                label: "Charge limit (80%)",
                detail: "Stops charging at 80% to reduce battery wear",
            });
        }
    }
    None
}

/// Toggle battery conservation / charge limit on a background thread (direct sysfs write if
/// permitted, falling back to `pkexec` via the polkit agent), then invoke `on_done` on the
/// GTK main loop.
pub fn set_charge_limit(kind: ChargeLimitKind, enable: bool, on_done: impl FnOnce(Result<bool, String>) + 'static) {
    let (path, value) = match kind {
        ChargeLimitKind::IdeapadConservation(p) => (p, if enable { "1" } else { "0" }),
        ChargeLimitKind::EndThreshold(p) => (p, if enable { "80" } else { "100" }),
    };
    let (tx, rx) = async_channel::bounded::<Result<bool, String>>(1);
    std::thread::spawn(move || {
        let res = write_sysfs_privileged(&path, value).map(|()| enable);
        let _ = tx.send_blocking(res);
    });
    gtk4::glib::spawn_future_local(async move {
        if let Ok(res) = rx.recv().await {
            on_done(res);
        }
    });
}

fn write_sysfs_privileged(path: &Path, value: &str) -> Result<(), String> {
    if fs::write(path, format!("{value}\n")).is_ok() {
        return Ok(());
    }
    let path_str = path.to_string_lossy().into_owned();
    let out = Command::new("pkexec")
        .args(["sh", "-c", r#"printf '%s\n' "$1" > "$2""#, "cls-sysfs", value, &path_str])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("pkexec failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if msg.is_empty() { format!("exited with {}", out.status) } else { msg })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KbdBacklight {
    pub current: i32,
    pub max: i32,
}

const UPOWER_NAME: &str = "org.freedesktop.UPower";
const KBD_PATH: &str = "/org/freedesktop/UPower/KbdBacklight";
const KBD_IFACE: &str = "org.freedesktop.UPower.KbdBacklight";

/// Query laptop keyboard backlight levels via `org.freedesktop.UPower.KbdBacklight`.
pub fn kbd_backlight() -> Option<KbdBacklight> {
    let conn = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()?;
    let max = conn
        .call_sync(
            Some(UPOWER_NAME),
            KBD_PATH,
            KBD_IFACE,
            "GetMaxBrightness",
            None,
            Some(gtk4::glib::VariantTy::new("(i)").expect("valid type")),
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .ok()?
        .child_value(0)
        .get::<i32>()?;
    if max <= 0 {
        return None;
    }
    let current = conn
        .call_sync(
            Some(UPOWER_NAME),
            KBD_PATH,
            KBD_IFACE,
            "GetBrightness",
            None,
            Some(gtk4::glib::VariantTy::new("(i)").expect("valid type")),
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .ok()?
        .child_value(0)
        .get::<i32>()?
        .clamp(0, max);
    Some(KbdBacklight { current, max })
}

/// Set keyboard backlight brightness asynchronously via UPower (requires no root).
pub fn set_kbd_backlight(level: i32) {
    super::connect(gio::BusType::System, move |conn| {
        conn.call(
            Some(UPOWER_NAME),
            KBD_PATH,
            KBD_IFACE,
            "SetBrightness",
            Some(&(level,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
            |res| {
                if let Err(e) = res {
                    eprintln!("cls: laptop: SetBrightness failed: {e}");
                }
            },
        );
    });
}

/// Read Fn-Lock LED/ACPI state if the laptop exposes one.
pub fn fn_lock() -> Option<bool> {
    let led = Path::new("/sys/class/leds/platform::fnlock/brightness");
    if let Ok(text) = fs::read_to_string(led) {
        return Some(text.trim() != "0");
    }
    let acpi = find_ideapad_attr("fn_lock")?;
    let text = fs::read_to_string(acpi).ok()?;
    Some(text.trim() != "0")
}

fn first_battery_dir() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("BAT"))
        })
        .collect();
    dirs.sort();
    dirs.into_iter().next()
}

fn find_ideapad_attr(attr: &str) -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/bus/platform/drivers/ideapad_acpi").ok()?;
    for entry in entries.flatten() {
        let p = entry.path().join(attr);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}
