//! The primary connection from NetworkManager: wired, Wi-Fi (name and signal) or VPN,
//! and whether it reaches the internet.

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::gio;

use super::{Listeners, Props, prop};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const IFACE: &str = "org.freedesktop.NetworkManager";
const ACTIVE_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    None,
    Wired,
    Wifi,
    Vpn,
    Other,
}

impl Kind {
    fn from_nm(kind: &str) -> Self {
        match kind {
            "" => Kind::None,
            "802-3-ethernet" => Kind::Wired,
            "802-11-wireless" => Kind::Wifi,
            "vpn" | "wireguard" | "tun" => Kind::Vpn,
            _ => Kind::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Offline,
    Connecting,
    /// Connected, but not to the internet.
    Limited,
    Online,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Network {
    /// NetworkManager is running.
    pub available: bool,
    pub kind: Kind,
    pub status: Status,
    /// Wi-Fi name, or the connection's name.
    pub name: String,
    /// Wi-Fi signal, 0–100.
    pub strength: u8,
    pub wifi_enabled: bool,
}

impl Network {
    pub fn icon_names(&self) -> Vec<&'static str> {
        let mut names = match (self.status, self.kind) {
            (Status::Offline, _) | (_, Kind::None) => vec!["network-offline-symbolic"],
            (Status::Connecting, Kind::Wifi) => vec!["network-wireless-acquiring-symbolic"],
            (Status::Connecting, _) => vec!["network-wired-acquiring-symbolic"],
            (Status::Limited, Kind::Wifi) => vec!["network-wireless-no-route-symbolic"],
            (Status::Limited, _) => vec!["network-wired-no-route-symbolic"],
            (Status::Online, Kind::Wifi) => vec![signal_icon(self.strength)],
            (Status::Online, Kind::Vpn) => vec!["network-vpn-symbolic"],
            (Status::Online, _) => vec!["network-wired-symbolic"],
        };
        let fallback = match self.kind {
            Kind::Wifi => "network-wireless-symbolic",
            _ => "network-wired-symbolic",
        };
        names.extend([fallback, "network-workgroup-symbolic"]);
        names
    }

    pub fn describe(&self) -> String {
        let what = match self.kind {
            Kind::Wifi if self.name.is_empty() => "Wi-Fi".to_owned(),
            Kind::Wifi => format!("Wi-Fi {} · {}%", self.name, self.strength),
            Kind::Wired => "Wired".to_owned(),
            Kind::Vpn => format!("VPN {}", self.name),
            Kind::Other => self.name.clone(),
            Kind::None => String::new(),
        };
        let what = what.trim();
        match self.status {
            Status::Offline if !self.wifi_enabled => "Offline · Wi-Fi is off".to_owned(),
            Status::Offline => "Offline".to_owned(),
            Status::Connecting => format!("Connecting {what}").trim().to_owned(),
            Status::Limited => format!("{what} · no internet"),
            Status::Online => what.to_owned(),
        }
    }
}

/// The Wi-Fi icon for a signal strength (0–100).
pub fn signal_icon(strength: u8) -> &'static str {
    match strength {
        s if s > 80 => "network-wireless-signal-excellent-symbolic",
        s if s > 55 => "network-wireless-signal-good-symbolic",
        s if s > 30 => "network-wireless-signal-ok-symbolic",
        s if s > 5 => "network-wireless-signal-weak-symbolic",
        _ => "network-wireless-signal-none-symbolic",
    }
}

#[derive(Default)]
struct Watched {
    path: String,
    props: Option<gio::SignalSubscription>,
}

pub struct Service {
    state: RefCell<Network>,
    listeners: Listeners<Network>,
    conn: RefCell<Option<gio::DBusConnection>>,
    root: RefCell<Option<gio::SignalSubscription>>,
    /// The primary active connection, and its Wi-Fi access point.
    active: RefCell<Watched>,
    ap: RefCell<Watched>,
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
            root: RefCell::default(),
            active: RefCell::default(),
            ap: RefCell::default(),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::System, move |conn| {
            let Some(service) = weak.upgrade() else { return };
            *service.conn.borrow_mut() = Some(conn.clone());
            let w = weak.clone();
            *service.root.borrow_mut() = Some(super::on_props_changed(&conn, NAME, PATH, IFACE, move |changed, _| {
                if let Some(s) = w.upgrade() {
                    s.apply_root(&changed);
                }
            }));
            let (appeared, vanished) = (weak.clone(), weak.clone());
            gio::bus_watch_name_on_connection(
                &conn,
                NAME,
                gio::BusNameWatcherFlags::NONE,
                move |conn, _, _| {
                    let w = appeared.clone();
                    super::get_all(&conn, NAME, PATH, IFACE, move |props| {
                        if let Some(s) = w.upgrade() {
                            s.update(|n| n.available = !props.is_empty());
                            s.apply_root(&props);
                        }
                    });
                },
                move |_, _| {
                    if let Some(s) = vanished.upgrade() {
                        s.watch_active("/");
                        s.update(|n| *n = Network::default());
                    }
                },
            );
        });
        service
    }

    pub fn subscribe(&self, f: impl Fn(&Network) -> bool + 'static) {
        let current = self.state.borrow().clone();
        self.listeners.add(&current, f);
    }

    pub fn current(&self) -> Network {
        self.state.borrow().clone()
    }

    pub fn set_wifi_enabled(&self, enabled: bool) {
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn else { return };
        use gtk4::prelude::ToVariant;
        let args = (IFACE, "WirelessEnabled", enabled.to_variant()).to_variant();
        conn.call(
            Some(NAME),
            PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
            |res| {
                if let Err(e) = res {
                    eprintln!("cls: network: failed to toggle Wi-Fi: {e}");
                }
            },
        );
    }

    fn update(&self, f: impl FnOnce(&mut Network)) {
        let mut n = self.state.borrow().clone();
        f(&mut n);
        if *self.state.borrow() != n {
            *self.state.borrow_mut() = n.clone();
            self.listeners.emit(&n);
        }
    }

    fn apply_root(self: &Rc<Self>, props: &Props) {
        if let Some(state) = prop::<u32>(props, "State") {
            let status = match state {
                70 => Status::Online,
                50 | 60 => Status::Limited,
                40 => Status::Connecting,
                _ => Status::Offline,
            };
            self.update(|n| n.status = status);
        }
        if let Some(on) = prop::<bool>(props, "WirelessEnabled") {
            self.update(|n| n.wifi_enabled = on);
        }
        if let Some(kind) = prop::<String>(props, "PrimaryConnectionType") {
            self.update(|n| n.kind = Kind::from_nm(&kind));
        }
        if let Some(path) = props.get("PrimaryConnection").and_then(|v| v.str().map(str::to_owned)) {
            self.watch_active(&path);
        }
    }

    /// Follow a new primary connection ("/" for none).
    fn watch_active(self: &Rc<Self>, path: &str) {
        if self.active.borrow().path == path {
            return;
        }
        *self.active.borrow_mut() = Watched { path: path.to_owned(), props: None };
        self.watch_ap("/");
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn.filter(|_| path != "/") else {
            self.update(|n| n.name.clear());
            return;
        };
        let weak = Rc::downgrade(self);
        let p = path.to_owned();
        let sub = super::on_props_changed(&conn, NAME, path, ACTIVE_IFACE, move |changed, _| {
            apply_active(&weak, &p, &changed);
        });
        self.active.borrow_mut().props = Some(sub);
        let weak = Rc::downgrade(self);
        let p = path.to_owned();
        super::get_all(&conn, NAME, path, ACTIVE_IFACE, move |props| apply_active(&weak, &p, &props));
    }

    /// Follow the Wi-Fi access point ("/" for none).
    fn watch_ap(self: &Rc<Self>, path: &str) {
        if self.ap.borrow().path == path {
            return;
        }
        *self.ap.borrow_mut() = Watched { path: path.to_owned(), props: None };
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn.filter(|_| path != "/") else {
            self.update(|n| n.strength = 0);
            return;
        };
        let weak = Rc::downgrade(self);
        let p = path.to_owned();
        let sub = super::on_props_changed(&conn, NAME, path, AP_IFACE, move |changed, _| {
            apply_ap(&weak, &p, &changed);
        });
        self.ap.borrow_mut().props = Some(sub);
        let weak = Rc::downgrade(self);
        let p = path.to_owned();
        super::get_all(&conn, NAME, path, AP_IFACE, move |props| apply_ap(&weak, &p, &props));
    }
}

fn apply_active(weak: &Weak<Service>, path: &str, props: &Props) {
    let Some(s) = weak.upgrade() else { return };
    if s.active.borrow().path != path {
        return;
    }
    let kind = prop::<String>(props, "Type");
    // The connection's name; for Wi-Fi the access point's SSID replaces it below.
    if let Some(id) = prop::<String>(props, "Id") {
        s.update(|n| n.name = id);
    }
    let wifi = kind.as_deref().map(|k| k == "802-11-wireless").unwrap_or(s.state.borrow().kind == Kind::Wifi);
    if let Some(ap) = props.get("SpecificObject").and_then(|v| v.str().map(str::to_owned)) {
        s.watch_ap(if wifi { &ap } else { "/" });
    }
}

fn apply_ap(weak: &Weak<Service>, path: &str, props: &Props) {
    let Some(s) = weak.upgrade() else { return };
    if s.ap.borrow().path != path {
        return;
    }
    if let Some(strength) = prop::<u8>(props, "Strength") {
        s.update(|n| n.strength = strength.min(100));
    }
    if let Some(ssid) = prop::<Vec<u8>>(props, "Ssid") {
        let ssid = String::from_utf8_lossy(&ssid).into_owned();
        if !ssid.is_empty() {
            s.update(|n| n.name = ssid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_and_text_follow_the_connection() {
        let n = Network {
            available: true,
            kind: Kind::Wifi,
            status: Status::Online,
            name: "Home".into(),
            strength: 62,
            wifi_enabled: true,
        };
        assert_eq!(n.icon_names()[0], "network-wireless-signal-good-symbolic");
        assert_eq!(n.describe(), "Wi-Fi Home · 62%");
        let n = Network { kind: Kind::Wired, status: Status::Limited, ..n };
        assert_eq!(n.icon_names()[0], "network-wired-no-route-symbolic");
        assert_eq!(n.describe(), "Wired · no internet");
        let n = Network { kind: Kind::None, status: Status::Offline, wifi_enabled: false, ..n };
        assert_eq!(n.icon_names()[0], "network-offline-symbolic");
        assert_eq!(n.describe(), "Offline · Wi-Fi is off");
    }
}
