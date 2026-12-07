//! Battery charge from UPower's "display device" (the combined battery laptops show).

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::gio;

use super::{Listeners, Props, prop};

const NAME: &str = "org.freedesktop.UPower";
const PATH: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const IFACE: &str = "org.freedesktop.UPower.Device";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Charge {
    #[default]
    Unknown,
    Charging,
    Discharging,
    Empty,
    Full,
    /// Plugged in but not charging (charge limit reached).
    NotCharging,
}

impl Charge {
    fn from_upower(state: u32) -> Self {
        match state {
            1 => Charge::Charging,
            2 | 6 => Charge::Discharging,
            3 => Charge::Empty,
            4 => Charge::Full,
            5 => Charge::NotCharging,
            _ => Charge::Unknown,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    /// False on machines without a battery (and until UPower answers).
    pub present: bool,
    pub percent: f64,
    pub charge: Charge,
    /// Seconds; 0 when UPower does not know.
    pub time_to_empty: i64,
    pub time_to_full: i64,
}

impl Battery {
    /// Themed icon names, best first.
    pub fn icon_names(&self) -> Vec<String> {
        let level = ((self.percent / 10.0).round() as u32 * 10).min(100);
        let plugged = matches!(self.charge, Charge::Charging | Charge::Full | Charge::NotCharging);
        let mut names = Vec::new();
        if level == 100 && plugged {
            names.push("battery-level-100-charged-symbolic".to_owned());
        }
        names.push(format!("battery-level-{level}{}-symbolic", if plugged { "-charging" } else { "" }));
        let coarse = match self.percent {
            p if p < 10.0 => "empty",
            p if p < 30.0 => "caution",
            p if p < 60.0 => "low",
            p if p < 90.0 => "good",
            _ => "full",
        };
        names.push(format!("battery-{coarse}{}-symbolic", if plugged { "-charging" } else { "" }));
        names.push("battery-symbolic".to_owned());
        names
    }

    pub fn describe(&self) -> String {
        let pct = format!("{:.0}%", self.percent);
        match self.charge {
            Charge::Full => format!("{pct} · Fully charged"),
            Charge::NotCharging => format!("{pct} · Plugged in, not charging"),
            Charge::Charging if self.time_to_full > 0 => {
                format!("{pct} · Charging, full in {}", super::duration(self.time_to_full))
            }
            Charge::Charging => format!("{pct} · Charging"),
            Charge::Discharging | Charge::Empty if self.time_to_empty > 0 => {
                format!("{pct} · {} left", super::duration(self.time_to_empty))
            }
            _ => pct,
        }
    }
}

pub struct Service {
    state: RefCell<Battery>,
    /// UPower's IsPresent and Type (2 battery, 3 UPS), as last reported.
    raw: Cell<(bool, u32)>,
    listeners: Listeners<Battery>,
    /// Keeps the property subscription alive.
    watch: RefCell<Option<gio::SignalSubscription>>,
}

thread_local! {
    static SERVICE: OnceCell<Rc<Service>> = const { OnceCell::new() };
}

/// The shared battery service, started on first use.
pub fn get() -> Rc<Service> {
    SERVICE.with(|s| s.get_or_init(Service::start).clone())
}

impl Service {
    fn start() -> Rc<Self> {
        let service = Rc::new(Self {
            state: RefCell::default(),
            raw: Cell::new((false, 0)),
            listeners: Listeners::default(), watch: RefCell::default() });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::System, move |conn| {
            let Some(service) = weak.upgrade() else { return };
            let (w, c) = (weak.clone(), conn.clone());
            *service.watch.borrow_mut() = Some(super::on_props_changed(&conn, NAME, PATH, IFACE, move |changed, invalidated| {
                if let Some(s) = w.upgrade() {
                    s.apply(&changed);
                    if !invalidated.is_empty() {
                        refresh(&c, &w);
                    }
                }
            }));
            // Reads everything now, and again whenever UPower restarts.
            let w = weak.clone();
            gio::bus_watch_name_on_connection(
                &conn,
                NAME,
                gio::BusNameWatcherFlags::AUTO_START,
                move |conn, _, _| refresh(&conn, &w),
                |_, _| {},
            );
        });
        service
    }

    pub fn subscribe(&self, f: impl Fn(&Battery) -> bool + 'static) {
        let current = self.state.borrow().clone();
        self.listeners.add(&current, f);
    }

    fn apply(&self, props: &Props) {
        let mut b = self.state.borrow().clone();
        let (mut present, mut kind) = self.raw.get();
        if let Some(v) = prop::<bool>(props, "IsPresent") {
            present = v;
        }
        if let Some(v) = prop::<u32>(props, "Type") {
            kind = v;
        }
        self.raw.set((present, kind));
        b.present = present && (kind == 2 || kind == 3);
        if let Some(v) = prop::<f64>(props, "Percentage") {
            b.percent = v.clamp(0.0, 100.0);
        }
        if let Some(v) = prop::<u32>(props, "State") {
            b.charge = Charge::from_upower(v);
        }
        if let Some(v) = prop::<i64>(props, "TimeToEmpty") {
            b.time_to_empty = v;
        }
        if let Some(v) = prop::<i64>(props, "TimeToFull") {
            b.time_to_full = v;
        }
        if *self.state.borrow() != b {
            *self.state.borrow_mut() = b.clone();
            self.listeners.emit(&b);
        }
    }
}

fn refresh(conn: &gio::DBusConnection, weak: &Weak<Service>) {
    let weak = weak.clone();
    super::get_all(conn, NAME, PATH, IFACE, move |props| {
        if let Some(s) = weak.upgrade() {
            s.apply(&props);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_and_text_follow_the_charge() {
        let b = Battery { present: true, percent: 47.0, charge: Charge::Discharging, time_to_empty: 5400, time_to_full: 0 };
        assert_eq!(b.icon_names()[0], "battery-level-50-symbolic");
        assert_eq!(b.describe(), "47% · 1 h 30 min left");
        let b = Battery { percent: 100.0, charge: Charge::Full, ..b };
        assert_eq!(b.icon_names()[0], "battery-level-100-charged-symbolic");
        assert_eq!(b.describe(), "100% · Fully charged");
        let b = Battery { percent: 3.0, charge: Charge::Charging, time_to_full: 0, ..b };
        assert_eq!(b.icon_names()[0], "battery-level-0-charging-symbolic");
        assert_eq!(b.describe(), "3% · Charging");
    }
}
