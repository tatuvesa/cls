//! Backlight brightness via sysfs (`CLS_BACKLIGHT_DIR` or `/sys/class/backlight`),
//! with writes via `brightnessctl`, logind `SetBrightness`, or direct sysfs.

use std::cell::{OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use gtk4::gio;
use gtk4::prelude::*;

use super::Listeners;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brightness {
    pub available: bool,
    pub percent: u32,
    pub device: String,
}

pub struct Service {
    dir: Option<PathBuf>,
    max: u32,
    state: RefCell<Brightness>,
    listeners: Listeners<Brightness>,
}

thread_local! {
    static SERVICE: OnceCell<Rc<Service>> = const { OnceCell::new() };
}

pub fn get() -> Rc<Service> {
    SERVICE.with(|s| s.get_or_init(Service::start).clone())
}

impl Service {
    fn start() -> Rc<Self> {
        let base = std::env::var_os("CLS_BACKLIGHT_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/sys/class/backlight"));
        let found = find_device(&base);
        let (dir, max, state) = match found {
            Some((dir, device, max, current)) => {
                let percent = to_percent(current, max);
                (Some(dir), max, Brightness { available: true, percent, device })
            }
            None => (None, 0, Brightness::default()),
        };
        Rc::new(Self {
            dir,
            max,
            state: RefCell::new(state),
            listeners: Listeners::default(),
        })
    }

    pub fn subscribe(&self, f: impl Fn(&Brightness) -> bool + 'static) {
        let cur = self.state.borrow().clone();
        self.listeners.add(&cur, f);
    }

    pub fn current(&self) -> Brightness {
        self.refresh();
        self.state.borrow().clone()
    }

    pub fn refresh(&self) {
        let Some(dir) = &self.dir else { return };
        if self.max == 0 {
            return;
        }
        if let Some(cur) = read_u32(&dir.join("brightness")) {
            let pct = to_percent(cur, self.max);
            let mut st = self.state.borrow().clone();
            if st.percent != pct {
                st.percent = pct;
                *self.state.borrow_mut() = st.clone();
                self.listeners.emit(&st);
            }
        }
    }

    /// Set brightness percentage (clamped to 1..=100 when available).
    pub fn set_percent(&self, percent: u32) -> Option<u32> {
        let dir = self.dir.as_ref()?;
        if self.max == 0 {
            return None;
        }
        let pct = percent.clamp(1, 100);
        let raw = ((f64::from(pct) / 100.0) * f64::from(self.max)).round().max(1.0) as u32;
        let device = self.state.borrow().device.clone();

        if !write_via_brightnessctl(&device, pct) && !write_via_logind(&device, raw) {
            let _ = std::fs::write(dir.join("brightness"), format!("{raw}\n"));
        }

        let mut st = self.state.borrow().clone();
        st.percent = pct;
        *self.state.borrow_mut() = st.clone();
        self.listeners.emit(&st);
        Some(pct)
    }

    pub fn change(&self, delta: i32) -> Option<u32> {
        let cur = self.current();
        if !cur.available {
            return None;
        }
        let next = (cur.percent as i32 + delta).clamp(1, 100) as u32;
        self.set_percent(next)
    }
}

fn find_device(base: &Path) -> Option<(PathBuf, String, u32, u32)> {
    let entries = std::fs::read_dir(base).ok()?;
    let mut best: Option<(PathBuf, String, u32, u32)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(max) = read_u32(&path.join("max_brightness")).filter(|&m| m > 0) else { continue };
        let cur = read_u32(&path.join("brightness")).unwrap_or(max);
        let name = entry.file_name().to_string_lossy().into_owned();
        if best.as_ref().is_none_or(|b| max > b.2) {
            best = Some((path, name, max, cur));
        }
    }
    best
}

fn read_u32(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn to_percent(raw: u32, max: u32) -> u32 {
    if max == 0 {
        return 0;
    }
    ((f64::from(raw) * 100.0) / f64::from(max)).round().clamp(0.0, 100.0) as u32
}

fn write_via_brightnessctl(device: &str, pct: u32) -> bool {
    Command::new("brightnessctl")
        .args(["-q", "-d", device, "set", &format!("{pct}%")])
        .status()
        .is_ok_and(|s| s.success())
}

fn write_via_logind(device: &str, raw: u32) -> bool {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) else {
        return false;
    };
    let args = ("backlight", device, raw).to_variant();
    conn.call_sync(
        Some("org.freedesktop.login1"),
        "/org/freedesktop/login1/session/auto",
        "org.freedesktop.login1.Session",
        "SetBrightness",
        Some(&args),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
    )
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_largest_backlight_and_computes_percent() {
        let dir = std::env::temp_dir().join(format!("cls-bl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("acpi_video0")).unwrap();
        std::fs::write(dir.join("acpi_video0/max_brightness"), "100\n").unwrap();
        std::fs::write(dir.join("acpi_video0/brightness"), "50\n").unwrap();

        std::fs::create_dir_all(dir.join("intel_backlight")).unwrap();
        std::fs::write(dir.join("intel_backlight/max_brightness"), "1000\n").unwrap();
        std::fs::write(dir.join("intel_backlight/brightness"), "250\n").unwrap();

        let (found_dir, name, max, cur) = find_device(&dir).unwrap();
        assert_eq!(name, "intel_backlight");
        assert_eq!(max, 1000);
        assert_eq!(cur, 250);
        assert_eq!(to_percent(cur, max), 25);
        assert!(found_dir.ends_with("intel_backlight"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
