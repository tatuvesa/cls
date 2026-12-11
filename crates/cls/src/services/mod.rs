//! Shared connections to system services: battery (UPower), network (NetworkManager),
//! audio (PulseAudio / PipeWire), media players (MPRIS) and the system tray.
//!
//! Each service starts the first time a widget asks for it and is then shared by every
//! bar, so a service nobody shows costs nothing. Services push their state to listeners
//! when it changes; nothing polls.

pub mod audio;
pub mod battery;
pub mod bluetooth;
pub mod brightness;
pub mod camera;
pub mod gpu;
pub mod hardware_osd;
pub mod idle;
pub mod laptop;
pub mod mpris;
pub mod network;
pub mod night_light;
pub mod power;
pub mod tray;
pub mod updates;
pub mod wifi;

use std::cell::RefCell;
use std::collections::HashMap;

use gtk4::prelude::*;
use gtk4::{gio, glib};

/// Callbacks that get the latest state. A callback returning `false` is dropped (its
/// widget is gone).
pub struct Listeners<T>(RefCell<Vec<Box<dyn Fn(&T) -> bool>>>);

impl<T> Default for Listeners<T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<T> Listeners<T> {
    /// Call `f` with `current` now, and keep it for later changes.
    pub fn add(&self, current: &T, f: impl Fn(&T) -> bool + 'static) {
        if f(current) {
            self.0.borrow_mut().push(Box::new(f));
        }
    }

    /// No one listens (after the last `emit` dropped the listeners that are gone).
    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    pub fn emit(&self, state: &T) {
        // Listeners may add listeners while they run.
        let listeners = std::mem::take(&mut *self.0.borrow_mut());
        let mut kept: Vec<_> = listeners.into_iter().filter(|f| f(state)).collect();
        let mut current = self.0.borrow_mut();
        kept.append(&mut current);
        *current = kept;
    }
}

/// D-Bus properties by name (values unboxed).
pub type Props = HashMap<String, glib::Variant>;

pub fn prop<T: glib::variant::FromVariant>(props: &Props, name: &str) -> Option<T> {
    props.get(name).and_then(|v| v.get::<T>())
}

/// Connect to a bus, then call `f`. Failures are logged (a missing system bus is not fatal).
pub fn connect(bus: gio::BusType, f: impl FnOnce(gio::DBusConnection) + 'static) {
    gio::bus_get(bus, gio::Cancellable::NONE, move |conn| match conn {
        Ok(conn) => f(conn),
        Err(e) => eprintln!("cls: connecting to the {bus:?} D-Bus failed: {e}"),
    });
}

/// Every property of `iface` on `path` at `name`; empty when the call fails.
pub fn get_all(conn: &gio::DBusConnection, name: &str, path: &str, iface: &str, f: impl FnOnce(Props) + 'static) {
    conn.call(
        Some(name),
        path,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&(iface,).to_variant()),
        Some(glib::VariantTy::new("(a{sv})").expect("valid type")),
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
        move |reply| f(reply.ok().and_then(|v| v.child_value(0).get::<Props>()).unwrap_or_default()),
    );
}

/// Call `f` with the changed properties whenever `iface` on `path` at `name` changes.
/// Invalidated properties are passed by name; their values have to be fetched.
pub fn on_props_changed(
    conn: &gio::DBusConnection,
    name: &str,
    path: &str,
    iface: &str,
    f: impl Fn(Props, Vec<String>) + 'static,
) -> gio::SignalSubscription {
    let iface = iface.to_owned();
    conn.subscribe_to_signal(
        Some(name),
        Some("org.freedesktop.DBus.Properties"),
        Some("PropertiesChanged"),
        Some(path),
        Some(&iface.clone()),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let Some((changed_iface, changed, invalidated)) =
                signal.parameters.get::<(String, Props, Vec<String>)>()
            else {
                return;
            };
            if changed_iface == iface {
                f(changed, invalidated);
            }
        },
    )
}

/// Call a method and ignore the reply (errors are logged).
pub fn call(conn: &gio::DBusConnection, name: &str, path: &str, iface: &str, method: &str, args: Option<glib::Variant>) {
    let what = format!("{name} {iface}.{method}");
    conn.call(
        Some(name),
        path,
        iface,
        method,
        args.as_ref(),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        5000,
        gio::Cancellable::NONE,
        move |reply| {
            if let Err(e) = reply {
                eprintln!("cls: {what} failed: {e}");
            }
        },
    );
}

/// Run a command line from the config (a click action). Through Hyprland when possible,
/// so the program is not a child of the shell.
pub fn run_command(cmd: &str) {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return;
    }
    if cls_hypr::dispatch(&format!("hl.dsp.exec_cmd({})", cls_hypr::lua_string(cmd))).is_ok() {
        return;
    }
    match gio::Subprocess::newv(&["sh".as_ref(), "-c".as_ref(), cmd.as_ref()], gio::SubprocessFlags::NONE) {
        Ok(child) => child.wait_async(gio::Cancellable::NONE, |_| {}),
        Err(e) => eprintln!("cls: running {cmd:?} failed: {e}"),
    }
}

/// "2 h 5 min", "45 min", "under a minute".
pub fn duration(secs: i64) -> String {
    let mins = (secs + 30) / 60;
    match (mins / 60, mins % 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration(10), "under a minute");
        assert_eq!(duration(45 * 60), "45 min");
        assert_eq!(duration(2 * 3600 + 5 * 60 + 10), "2 h 5 min");
        assert_eq!(duration(3600), "1 h");
    }

    #[test]
    fn listeners_drop_when_they_say_so() {
        let l: Listeners<u32> = Listeners::default();
        let seen = std::rc::Rc::new(std::cell::Cell::new(0));
        let s = seen.clone();
        l.add(&1, move |v| {
            s.set(s.get() + v);
            *v < 3
        });
        l.emit(&2);
        l.emit(&3);
        l.emit(&4);
        assert_eq!(seen.get(), 6);
    }
}
