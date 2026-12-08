//! Nearby Wi-Fi networks from NetworkManager, for the network flyout: the list (from
//! scans), which networks are saved, joining one (with a password when it needs one),
//! disconnecting and forgetting.
//!
//! Unlike the other services this one runs only while someone holds it (the open
//! flyout): following every access point means work on each scan, and nothing else needs
//! the list. A join in progress keeps it alive until NetworkManager says how it went, so
//! a network joined with a wrong password is never left behind as a saved network.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::{Listeners, Props, prop};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const IFACE: &str = "org.freedesktop.NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

const DEVICE_TYPE_WIFI: u32 = 2;
/// Look again this often while the list is open (DMS: 10 s).
const RESCAN: Duration = Duration::from_secs(15);
/// Stop showing "scanning" if NetworkManager never reports a finished scan.
const SCAN_TIMEOUT: Duration = Duration::from_secs(10);
/// Give up on a join NetworkManager never finishes.
const JOIN_TIMEOUT: Duration = Duration::from_secs(60);
/// Access points report their signal one by one after a scan: show them together.
const SETTLE: Duration = Duration::from_millis(60);

/// `NMDeviceState`.
const PREPARE: u32 = 40;
const SECONDARIES: u32 = 90;
const ACTIVATED: u32 = 100;
const FAILED: u32 = 120;

/// What a network asks for before it lets you in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// No password (also "enhanced open", which encrypts without one).
    Open,
    Wep,
    /// WPA/WPA2 personal (also WPA3 networks that accept WPA2).
    Psk,
    /// WPA3 personal only.
    Sae,
    /// Needs a user name or a certificate (802.1X).
    Enterprise,
}

impl Security {
    /// From an access point's `Flags`, `WpaFlags` and `RsnFlags`.
    pub fn from_flags(flags: u32, wpa: u32, rsn: u32) -> Self {
        const PRIVACY: u32 = 0x1;
        const PSK: u32 = 0x100;
        const EAP: u32 = 0x200;
        const SAE: u32 = 0x400;
        const EAP_SUITE_B: u32 = 0x2000;
        let keys = wpa | rsn;
        if keys & PSK != 0 {
            Security::Psk
        } else if keys & SAE != 0 {
            Security::Sae
        } else if keys & (EAP | EAP_SUITE_B) != 0 {
            Security::Enterprise
        } else if keys == 0 && flags & PRIVACY != 0 {
            Security::Wep
        } else {
            Security::Open
        }
    }

    pub fn needs_password(self) -> bool {
        matches!(self, Security::Wep | Security::Psk | Security::Sae)
    }

    /// What joining asks for.
    pub fn label(self) -> &'static str {
        match self {
            Security::Open => "Open",
            Security::Wep => "WEP password (outdated, weak)",
            Security::Psk => "WPA password",
            Security::Sae => "WPA3 password",
            Security::Enterprise => "User name or certificate (Enterprise)",
        }
    }
}

/// Why a password can't be right, before NetworkManager is asked.
pub fn check_password(security: Security, password: &str) -> Result<(), &'static str> {
    match security {
        _ if password.is_empty() => Err("Enter the password"),
        Security::Psk => {
            let n = password.len();
            if (8..=63).contains(&n) || (n == 64 && password.bytes().all(|b| b.is_ascii_hexdigit())) {
                Ok(())
            } else {
                Err("WPA passwords are 8 to 63 characters long")
            }
        }
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    None,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub strength: u8,
    pub security: Security,
    pub saved: bool,
    pub link: Link,
    raw: Vec<u8>,
    /// The strongest access point.
    ap: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Join {
    Connecting { ssid: String },
    Failed { ssid: String, wrong_password: bool, message: String },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wifi {
    /// There is a Wi-Fi device.
    pub device: bool,
    pub enabled: bool,
    pub scanning: bool,
    /// Nearby networks, best first.
    pub networks: Vec<WifiNetwork>,
    /// The last join started here, until it worked (then `None`) or failed.
    pub join: Option<Join>,
}

#[derive(Debug, Clone)]
struct Ap {
    ssid: Vec<u8>,
    strength: u8,
    security: Security,
}

impl Ap {
    fn apply(&mut self, props: &Props) {
        if let Some(ssid) = prop::<Vec<u8>>(props, "Ssid") {
            self.ssid = ssid;
        }
        if let Some(strength) = prop::<u8>(props, "Strength") {
            self.strength = strength.min(100);
        }
        if props.contains_key("Flags") || props.contains_key("WpaFlags") || props.contains_key("RsnFlags") {
            self.security = Security::from_flags(
                prop(props, "Flags").unwrap_or(0),
                prop(props, "WpaFlags").unwrap_or(0),
                prop(props, "RsnFlags").unwrap_or(0),
            );
        }
    }
}

/// A join started here.
struct Pending {
    ssid: Vec<u8>,
    name: String,
    secured: bool,
    /// The profile this join created: deleted again if the join fails.
    created: Option<String>,
    /// The device started on it (so an older attempt's result doesn't count).
    started: bool,
}

#[derive(Default)]
struct Inner {
    device: String,
    device_state: u32,
    enabled: bool,
    active_ap: String,
    aps: HashMap<String, Ap>,
    /// Saved Wi-Fi profiles: path → SSID.
    profiles: HashMap<String, Vec<u8>>,
    scanning: bool,
    last_scan: i64,
    pending: Option<Pending>,
    join: Option<Join>,
}

pub struct Service {
    inner: RefCell<Inner>,
    state: RefCell<Wifi>,
    listeners: Listeners<Wifi>,
    conn: RefCell<Option<gio::DBusConnection>>,
    subs: RefCell<Vec<gio::SignalSubscription>>,
    rescan: RefCell<Option<glib::SourceId>>,
    scan_timeout: RefCell<Option<glib::SourceId>>,
    join_timeout: RefCell<Option<glib::SourceId>>,
    settle: Cell<bool>,
    /// Set while a join runs, so the result is handled even if the flyout closed.
    keepalive: RefCell<Option<Rc<Service>>>,
}

thread_local! {
    static CURRENT: RefCell<Weak<Service>> = RefCell::default();
}

/// The running service, or a new one. It stops when the last holder lets go.
pub fn open() -> Rc<Service> {
    CURRENT.with(|c| {
        if let Some(s) = c.borrow().upgrade() {
            return s;
        }
        let s = Service::start();
        *c.borrow_mut() = Rc::downgrade(&s);
        s
    })
}

impl Drop for Service {
    fn drop(&mut self) {
        for slot in [&self.rescan, &self.scan_timeout, &self.join_timeout] {
            if let Some(id) = slot.borrow_mut().take() {
                id.remove();
            }
        }
    }
}

impl Service {
    fn start() -> Rc<Self> {
        let service = Rc::new(Self {
            inner: RefCell::default(),
            state: RefCell::default(),
            listeners: Listeners::default(),
            conn: RefCell::default(),
            subs: RefCell::default(),
            rescan: RefCell::default(),
            scan_timeout: RefCell::default(),
            join_timeout: RefCell::default(),
            settle: Cell::new(false),
            keepalive: RefCell::default(),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::System, move |conn| {
            if let Some(s) = weak.upgrade() {
                s.attach(conn);
            }
        });
        service
    }

    pub fn subscribe(&self, f: impl Fn(&Wifi) -> bool + 'static) {
        let current = self.state.borrow().clone();
        self.listeners.add(&current, f);
    }

    /// Look for networks now. NetworkManager may say no if it scanned a moment ago.
    pub fn scan(self: &Rc<Self>) {
        let (Some(conn), device) = (self.conn(), self.inner.borrow().device.clone()) else { return };
        if device.is_empty() || !self.inner.borrow().enabled {
            return;
        }
        self.inner.borrow_mut().scanning = true;
        self.publish();
        let weak = Rc::downgrade(self);
        let options = HashMap::<String, glib::Variant>::new();
        call(&conn, &device, WIRELESS, "RequestScan", Some((options,).to_variant()), None, move |reply| {
            if reply.is_err()
                && let Some(s) = weak.upgrade()
            {
                s.scan_done();
            }
        });
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(SCAN_TIMEOUT, move || {
            if let Some(s) = weak.upgrade() {
                s.scan_timeout.borrow_mut().take();
                s.scan_done();
            }
        });
        if let Some(old) = self.scan_timeout.borrow_mut().replace(id) {
            old.remove();
        }
    }

    /// Join `ssid`: a saved network with its saved password (or `password`, which then
    /// replaces it); a new one with `password` (none for open networks).
    pub fn connect(self: &Rc<Self>, ssid: &str, password: Option<&str>) {
        let Some(conn) = self.conn() else { return };
        let Some(net) = self.state.borrow().networks.iter().find(|n| n.ssid == ssid).cloned() else { return };
        let (device, profile) = {
            let i = self.inner.borrow();
            let profile = i.profiles.iter().find(|(_, s)| **s == net.raw).map(|(p, _)| p.clone());
            (i.device.clone(), profile)
        };
        if device.is_empty() {
            return;
        }
        self.begin_join(&net);
        let weak = Rc::downgrade(self);
        let failed = move |e: glib::Error| {
            if let Some(s) = weak.upgrade() {
                s.join_error(&e);
            }
        };
        match (profile, password) {
            (Some(profile), None) => activate(&conn, &profile, &device, &net.ap, failed),
            (Some(profile), Some(password)) => {
                let (c, security, password) = (conn.clone(), net.security, password.to_owned());
                call(&conn, &profile.clone(), PROFILE, "GetSettings", None, Some("(a{sa{sv}})"), move |reply| {
                    let mut settings = match reply.map(|v| v.child_value(0).get::<Profile>()) {
                        Ok(Some(settings)) => settings,
                        Ok(None) => return,
                        Err(e) => return failed(e),
                    };
                    set_secret(&mut settings, security, &password);
                    let (c2, p2) = (c.clone(), profile.clone());
                    call(&c, &profile, PROFILE, "Update", Some((settings,).to_variant()), None, move |reply| {
                        match reply {
                            Ok(_) => activate(&c2, &p2, &device, &net.ap, failed),
                            Err(e) => failed(e),
                        }
                    });
                });
            }
            (None, password) => {
                let settings = new_profile(&net.raw, &net.ssid, net.security, password);
                let weak = Rc::downgrade(self);
                let args = (settings, as_path(&device), as_path(&net.ap)).to_variant();
                call(&conn, PATH, IFACE, "AddAndActivateConnection", Some(args), Some("(oo)"), move |reply| {
                    let Some(s) = weak.upgrade() else { return };
                    match reply {
                        Ok(v) => {
                            let created = v.child_value(0).str().map(str::to_owned);
                            if let Some(p) = s.inner.borrow_mut().pending.as_mut() {
                                p.created = created;
                            }
                        }
                        Err(e) => s.join_error(&e),
                    }
                });
            }
        }
    }

    pub fn disconnect(&self) {
        let (Some(conn), device) = (self.conn(), self.inner.borrow().device.clone()) else { return };
        if !device.is_empty() {
            super::call(&conn, NAME, &device, DEVICE, "Disconnect", None);
        }
    }

    /// Delete every saved profile for `ssid` (with its password).
    pub fn forget(&self, ssid: &str) {
        let Some(conn) = self.conn() else { return };
        let raw = self.state.borrow().networks.iter().find(|n| n.ssid == ssid).map(|n| n.raw.clone());
        let raw = raw.unwrap_or_else(|| ssid.as_bytes().to_vec());
        let paths: Vec<String> =
            self.inner.borrow().profiles.iter().filter(|(_, s)| **s == raw).map(|(p, _)| p.clone()).collect();
        for path in paths {
            super::call(&conn, NAME, &path, PROFILE, "Delete", None);
        }
        let mut i = self.inner.borrow_mut();
        if matches!(&i.join, Some(Join::Failed { ssid: s, .. }) if s == ssid) {
            i.join = None;
        }
        drop(i);
        self.publish();
    }

    fn conn(&self) -> Option<gio::DBusConnection> {
        self.conn.borrow().clone()
    }

    fn attach(self: &Rc<Self>, conn: gio::DBusConnection) {
        *self.conn.borrow_mut() = Some(conn.clone());
        let mut subs = Vec::new();
        let w = Rc::downgrade(self);
        subs.push(super::on_props_changed(&conn, NAME, PATH, IFACE, move |props, _| {
            if let Some(s) = w.upgrade() {
                s.apply_root(&props);
            }
        }));
        let w = Rc::downgrade(self);
        subs.push(on_signal(&conn, None, PROPERTIES, "PropertiesChanged", Some(AP), move |path, params| {
            let Some(s) = w.upgrade() else { return };
            let Some(props) = params.child_value(1).get::<Props>() else { return };
            if let Some(ap) = s.inner.borrow_mut().aps.get_mut(path) {
                ap.apply(&props);
            }
            s.publish_soon();
        }));
        let w = Rc::downgrade(self);
        subs.push(on_signal(&conn, Some(SETTINGS_PATH), SETTINGS, "NewConnection", None, move |_, params| {
            if let (Some(s), Some(path)) = (w.upgrade(), params.child_value(0).str()) {
                s.load_profile(path);
            }
        }));
        let w = Rc::downgrade(self);
        subs.push(on_signal(&conn, Some(SETTINGS_PATH), SETTINGS, "ConnectionRemoved", None, move |_, params| {
            if let (Some(s), Some(path)) = (w.upgrade(), params.child_value(0).str()) {
                s.inner.borrow_mut().profiles.remove(path);
                s.publish();
            }
        }));
        let w = Rc::downgrade(self);
        subs.push(on_signal(&conn, None, PROFILE, "Updated", None, move |path, _| {
            if let Some(s) = w.upgrade() {
                s.load_profile(path);
            }
        }));
        *self.subs.borrow_mut() = subs;

        let w = Rc::downgrade(self);
        super::get_all(&conn, NAME, PATH, IFACE, move |props| {
            if let Some(s) = w.upgrade() {
                // `Devices` in the reply already looks for the device.
                let looks = props.contains_key("Devices");
                s.apply_root(&props);
                if !looks {
                    s.find_device();
                }
            }
        });
        let w = Rc::downgrade(self);
        call(&conn, SETTINGS_PATH, SETTINGS, "ListConnections", None, Some("(ao)"), move |reply| {
            let Some(s) = w.upgrade() else { return };
            for path in reply.ok().and_then(|v| v.child_value(0).get::<Vec<glib::variant::ObjectPath>>()).unwrap_or_default() {
                s.load_profile(path.as_str());
            }
        });
    }

    fn apply_root(self: &Rc<Self>, props: &Props) {
        if let Some(on) = prop::<bool>(props, "WirelessEnabled") {
            let was = std::mem::replace(&mut self.inner.borrow_mut().enabled, on);
            if on && !was {
                self.inner.borrow_mut().aps.clear();
            }
            self.publish();
        }
        if props.contains_key("Devices") && self.inner.borrow().device.is_empty() {
            self.find_device();
        }
    }

    /// Use the first Wi-Fi device.
    fn find_device(self: &Rc<Self>) {
        let Some(conn) = self.conn() else { return };
        let w = Rc::downgrade(self);
        let c = conn.clone();
        call(&conn, PATH, IFACE, "GetDevices", None, Some("(ao)"), move |reply| {
            let paths = reply.ok().and_then(|v| v.child_value(0).get::<Vec<glib::variant::ObjectPath>>());
            for path in paths.unwrap_or_default() {
                let (w, c2, path) = (w.clone(), c.clone(), path.as_str().to_owned());
                super::get_all(&c, NAME, &path.clone(), DEVICE, move |props| {
                    let Some(s) = w.upgrade() else { return };
                    if prop::<u32>(&props, "DeviceType") == Some(DEVICE_TYPE_WIFI) && s.inner.borrow().device.is_empty() {
                        s.use_device(&c2, &path, &props);
                    }
                });
            }
        });
    }

    fn use_device(self: &Rc<Self>, conn: &gio::DBusConnection, path: &str, props: &Props) {
        {
            let mut i = self.inner.borrow_mut();
            i.device = path.to_owned();
            i.device_state = prop(props, "State").unwrap_or(0);
        }
        let mut subs = Vec::new();
        let w = Rc::downgrade(self);
        subs.push(on_signal(conn, Some(path), DEVICE, "StateChanged", None, move |_, params| {
            if let (Some(s), Some((new, _old, reason))) = (w.upgrade(), params.get::<(u32, u32, u32)>()) {
                s.device_state(new, reason);
            }
        }));
        let w = Rc::downgrade(self);
        subs.push(super::on_props_changed(conn, NAME, path, WIRELESS, move |props, _| {
            if let Some(s) = w.upgrade() {
                s.apply_wireless(&props);
            }
        }));
        for (signal, added) in [("AccessPointAdded", true), ("AccessPointRemoved", false)] {
            let w = Rc::downgrade(self);
            subs.push(on_signal(conn, Some(path), WIRELESS, signal, None, move |_, params| {
                let ap = params.child_value(0);
                let (Some(s), Some(ap)) = (w.upgrade(), ap.str()) else { return };
                if added {
                    s.load_ap(ap);
                } else if s.inner.borrow_mut().aps.remove(ap).is_some() {
                    s.publish_soon();
                }
            }));
        }
        self.subs.borrow_mut().extend(subs);
        let w = Rc::downgrade(self);
        super::get_all(conn, NAME, path, WIRELESS, move |props| {
            if let Some(s) = w.upgrade() {
                s.apply_wireless(&props);
                s.scan();
            }
        });
        let w = Rc::downgrade(self);
        let id = glib::timeout_add_local(RESCAN, move || {
            if let Some(s) = w.upgrade() {
                s.scan();
            }
            glib::ControlFlow::Continue
        });
        if let Some(old) = self.rescan.borrow_mut().replace(id) {
            old.remove();
        }
        self.publish();
    }

    fn apply_wireless(self: &Rc<Self>, props: &Props) {
        if let Some(list) = prop::<Vec<glib::variant::ObjectPath>>(props, "AccessPoints") {
            let list: Vec<String> = list.into_iter().map(String::from).collect();
            self.inner.borrow_mut().aps.retain(|p, _| list.contains(p));
            for path in &list {
                self.load_ap(path);
            }
            self.publish_soon();
        }
        if let Some(active) = props.get("ActiveAccessPoint").and_then(|v| v.str().map(str::to_owned)) {
            self.inner.borrow_mut().active_ap = active.clone();
            self.load_ap(&active);
            self.publish();
        }
        if let Some(last) = prop::<i64>(props, "LastScan") {
            let changed = std::mem::replace(&mut self.inner.borrow_mut().last_scan, last) != last;
            if changed && self.inner.borrow().scanning {
                if let Some(id) = self.scan_timeout.borrow_mut().take() {
                    id.remove();
                }
                self.scan_done();
            }
        }
    }

    fn load_ap(self: &Rc<Self>, path: &str) {
        if path == "/" || self.inner.borrow().aps.contains_key(path) {
            return;
        }
        let Some(conn) = self.conn() else { return };
        let w = Rc::downgrade(self);
        let p = path.to_owned();
        super::get_all(&conn, NAME, path, AP, move |props| {
            let Some(s) = w.upgrade() else { return };
            if props.is_empty() {
                return;
            }
            let mut ap = Ap { ssid: Vec::new(), strength: 0, security: Security::Open };
            ap.apply(&props);
            s.inner.borrow_mut().aps.insert(p, ap);
            s.publish_soon();
        });
    }

    fn load_profile(self: &Rc<Self>, path: &str) {
        let Some(conn) = self.conn() else { return };
        let w = Rc::downgrade(self);
        let p = path.to_owned();
        call(&conn, path, PROFILE, "GetSettings", None, Some("(a{sa{sv}})"), move |reply| {
            let Some(s) = w.upgrade() else { return };
            let ssid = reply.ok().and_then(|v| v.child_value(0).get::<Profile>()).and_then(|p| wifi_ssid(&p));
            let mut i = s.inner.borrow_mut();
            match ssid {
                Some(ssid) => i.profiles.insert(p, ssid),
                None => i.profiles.remove(&p),
            };
            drop(i);
            s.publish();
        });
    }

    fn scan_done(&self) {
        self.inner.borrow_mut().scanning = false;
        self.publish();
    }

    fn begin_join(self: &Rc<Self>, net: &WifiNetwork) {
        {
            let mut i = self.inner.borrow_mut();
            i.pending = Some(Pending {
                ssid: net.raw.clone(),
                name: net.ssid.clone(),
                secured: net.security.needs_password(),
                created: None,
                started: false,
            });
            i.join = Some(Join::Connecting { ssid: net.ssid.clone() });
        }
        *self.keepalive.borrow_mut() = Some(self.clone());
        let w = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(JOIN_TIMEOUT, move || {
            if let Some(s) = w.upgrade() {
                s.join_timeout.borrow_mut().take();
                s.end_join(Some(0));
            }
        });
        if let Some(old) = self.join_timeout.borrow_mut().replace(id) {
            old.remove();
        }
        self.publish();
    }

    fn device_state(self: &Rc<Self>, new: u32, reason: u32) {
        self.inner.borrow_mut().device_state = new;
        let started = match self.inner.borrow_mut().pending.as_mut() {
            Some(p) if (PREPARE..=SECONDARIES).contains(&new) => {
                p.started = true;
                true
            }
            Some(p) => p.started,
            None => false,
        };
        match new {
            ACTIVATED if started => self.end_join(None),
            FAILED if started => self.end_join(Some(reason)),
            _ => self.publish(),
        }
    }

    /// NetworkManager refused the request itself (no permission, bad settings…).
    fn join_error(self: &Rc<Self>, error: &glib::Error) {
        let message = error.message().rsplit(": ").next().unwrap_or("").trim().to_owned();
        eprintln!("cls: wifi: joining failed: {}", error.message());
        self.finish_join(Some((false, if message.is_empty() { "NetworkManager refused".into() } else { message })));
    }

    /// The device finished: `None` worked, otherwise the `NMDeviceStateReason`.
    fn end_join(self: &Rc<Self>, failure: Option<u32>) {
        let secured = self.inner.borrow().pending.as_ref().is_some_and(|p| p.secured);
        self.finish_join(failure.map(|reason| (secured && wrong_password(reason), reason_text(reason).to_owned())));
    }

    fn finish_join(self: &Rc<Self>, failure: Option<(bool, String)>) {
        let Some(pending) = self.inner.borrow_mut().pending.take() else { return };
        if let Some(id) = self.join_timeout.borrow_mut().take() {
            id.remove();
        }
        let join = failure.map(|(wrong_password, message)| {
            // Like `nmcli device wifi connect`: a network that never worked isn't kept.
            if let (Some(path), Some(conn)) = (&pending.created, self.conn()) {
                super::call(&conn, NAME, path, PROFILE, "Delete", None);
            }
            Join::Failed { ssid: pending.name.clone(), wrong_password, message }
        });
        self.inner.borrow_mut().join = join;
        self.publish();
        // Last: this may let go of the service (the caller still holds it).
        let keep = self.keepalive.borrow_mut().take();
        drop(keep);
    }

    fn publish_soon(self: &Rc<Self>) {
        if self.settle.replace(true) {
            return;
        }
        let w = Rc::downgrade(self);
        glib::timeout_add_local_once(SETTLE, move || {
            if let Some(s) = w.upgrade() {
                s.settle.set(false);
                s.publish();
            }
        });
    }

    fn publish(&self) {
        let wifi = {
            let i = self.inner.borrow();
            let link = match i.device_state {
                ACTIVATED => Link::Connected,
                PREPARE..=SECONDARIES => Link::Connecting,
                _ => Link::None,
            };
            let active = i.aps.get(&i.active_ap).map(|ap| (ap.ssid.as_slice(), link));
            let pending = i.pending.as_ref().map(|p| p.ssid.as_slice());
            Wifi {
                device: !i.device.is_empty(),
                enabled: i.enabled,
                scanning: i.scanning,
                networks: networks(&i.aps, i.profiles.values().map(Vec::as_slice), active, pending),
                join: i.join.clone(),
            }
        };
        if *self.state.borrow() != wifi {
            *self.state.borrow_mut() = wifi.clone();
            self.listeners.emit(&wifi);
        }
    }
}

/// A profile's settings, `a{sa{sv}}`.
type Profile = HashMap<String, HashMap<String, glib::Variant>>;

/// One entry per network name, from its strongest access point, best first: the
/// connected network, then saved ones, then by signal in steps of 25 %, then by name (as
/// DMS sorts them). Hidden networks (no name) are left out.
fn networks<'a>(
    aps: &HashMap<String, Ap>,
    saved: impl Iterator<Item = &'a [u8]>,
    active: Option<(&[u8], Link)>,
    pending: Option<&[u8]>,
) -> Vec<WifiNetwork> {
    let saved: Vec<&[u8]> = saved.collect();
    let mut by_ssid: HashMap<&[u8], WifiNetwork> = HashMap::new();
    for (path, ap) in aps {
        if ap.ssid.iter().all(|&b| b == 0) {
            continue;
        }
        let better = by_ssid.get(ap.ssid.as_slice()).is_none_or(|n| ap.strength > n.strength);
        if better {
            let link = match active {
                Some((ssid, link)) if ssid == ap.ssid.as_slice() => link,
                _ if pending == Some(ap.ssid.as_slice()) => Link::Connecting,
                _ => Link::None,
            };
            by_ssid.insert(
                ap.ssid.as_slice(),
                WifiNetwork {
                    ssid: String::from_utf8_lossy(&ap.ssid).into_owned(),
                    strength: ap.strength,
                    security: ap.security,
                    saved: saved.contains(&ap.ssid.as_slice()),
                    link,
                    raw: ap.ssid.clone(),
                    ap: path.clone(),
                },
            );
        }
    }
    let mut list: Vec<WifiNetwork> = by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        (b.link != Link::None)
            .cmp(&(a.link != Link::None))
            .then(b.saved.cmp(&a.saved))
            .then((b.strength / 25).cmp(&(a.strength / 25)))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    list
}

/// The SSID of a saved Wi-Fi client profile (not a hotspot).
fn wifi_ssid(profile: &Profile) -> Option<Vec<u8>> {
    let kind = profile.get("connection")?.get("type")?.str()?;
    let wifi = profile.get("802-11-wireless")?;
    if kind != "802-11-wireless" || wifi.get("mode").and_then(|m| m.str()) == Some("ap") {
        return None;
    }
    wifi.get("ssid")?.get::<Vec<u8>>()
}

fn security_settings(security: Security, password: &str) -> HashMap<String, glib::Variant> {
    let mut s = HashMap::new();
    match security {
        Security::Wep => {
            let n = password.len();
            let hex = password.bytes().all(|b| b.is_ascii_hexdigit());
            // 1: a key (5/13 characters, or 10/26 hex digits); 2: a passphrase.
            let key = matches!(n, 5 | 13) || (hex && matches!(n, 10 | 26));
            s.insert("key-mgmt".into(), "none".to_variant());
            s.insert("auth-alg".into(), "open".to_variant());
            s.insert("wep-key0".into(), password.to_variant());
            s.insert("wep-key-type".into(), (if key { 1u32 } else { 2u32 }).to_variant());
            s.insert("wep-key-flags".into(), 0u32.to_variant());
        }
        _ => {
            let mgmt = if security == Security::Sae { "sae" } else { "wpa-psk" };
            s.insert("key-mgmt".into(), mgmt.to_variant());
            s.insert("psk".into(), password.to_variant());
            s.insert("psk-flags".into(), 0u32.to_variant());
        }
    }
    s
}

/// A new profile for `ssid`, kept by NetworkManager (password included), like
/// `nmcli device wifi connect` makes.
fn new_profile(ssid: &[u8], name: &str, security: Security, password: Option<&str>) -> Profile {
    let mut p = Profile::new();
    p.insert(
        "connection".into(),
        HashMap::from([("id".into(), name.to_variant()), ("type".into(), "802-11-wireless".to_variant())]),
    );
    p.insert(
        "802-11-wireless".into(),
        HashMap::from([("ssid".into(), ssid.to_vec().to_variant()), ("mode".into(), "infrastructure".to_variant())]),
    );
    if let Some(password) = password.filter(|_| security.needs_password()) {
        p.insert("802-11-wireless-security".into(), security_settings(security, password));
    }
    p
}

/// Put a new password into a saved profile (kept by NetworkManager, not a keyring).
fn set_secret(profile: &mut Profile, security: Security, password: &str) {
    let section = profile.entry("802-11-wireless-security".into()).or_default();
    let fresh = security_settings(security, password);
    for (key, value) in fresh {
        // A profile may use a different key management than the scan suggests; keep it.
        if key == "key-mgmt" && section.contains_key("key-mgmt") {
            continue;
        }
        section.insert(key, value);
    }
}

/// `NMDeviceStateReason`s that, on a network with a password, mostly mean a wrong one.
fn wrong_password(reason: u32) -> bool {
    // NO_SECRETS, SUPPLICANT_DISCONNECT, SUPPLICANT_TIMEOUT
    matches!(reason, 7 | 8 | 11)
}

fn reason_text(reason: u32) -> &'static str {
    match reason {
        0 => "Timed out",
        5 => "Didn't get an address (DHCP)",
        // Also when another app (a keyring) held the password and isn't running.
        7 => "Wrong or missing password",
        8 | 9 | 10 => "The network refused the connection",
        11 => "The network didn't answer",
        53 => "The network is out of range",
        _ => "Couldn't connect",
    }
}

fn as_path(path: &str) -> glib::variant::ObjectPath {
    glib::variant::ObjectPath::try_from(path).unwrap_or_else(|_| glib::variant::ObjectPath::try_from("/").expect("valid path"))
}

fn activate(conn: &gio::DBusConnection, profile: &str, device: &str, ap: &str, failed: impl FnOnce(glib::Error) + 'static) {
    let args = (as_path(profile), as_path(device), as_path(ap)).to_variant();
    call(conn, PATH, IFACE, "ActivateConnection", Some(args), Some("(o)"), move |reply| {
        if let Err(e) = reply {
            failed(e);
        }
    });
}

fn call(
    conn: &gio::DBusConnection,
    path: &str,
    iface: &str,
    method: &str,
    args: Option<glib::Variant>,
    reply: Option<&str>,
    f: impl FnOnce(Result<glib::Variant, glib::Error>) + 'static,
) {
    conn.call(
        Some(NAME),
        path,
        iface,
        method,
        args.as_ref(),
        reply.map(|t| glib::VariantTy::new(t).expect("valid type")),
        gio::DBusCallFlags::NONE,
        30_000,
        gio::Cancellable::NONE,
        f,
    );
}

fn on_signal(
    conn: &gio::DBusConnection,
    path: Option<&str>,
    iface: &str,
    member: &str,
    arg0: Option<&str>,
    f: impl Fn(&str, &glib::Variant) + 'static,
) -> gio::SignalSubscription {
    conn.subscribe_to_signal(Some(NAME), Some(iface), Some(member), path, arg0, gio::DBusSignalFlags::NONE, move |s| {
        f(s.object_path, s.parameters)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ap(ssid: &str, strength: u8, security: Security) -> Ap {
        Ap { ssid: ssid.as_bytes().to_vec(), strength, security }
    }

    #[test]
    fn security_follows_the_flags() {
        assert_eq!(Security::from_flags(0, 0, 0), Security::Open);
        assert_eq!(Security::from_flags(1, 0, 0), Security::Wep);
        assert_eq!(Security::from_flags(1, 0, 0x188), Security::Psk);
        // WPA2/WPA3 transition mode accepts a WPA2 join.
        assert_eq!(Security::from_flags(1, 0, 0x588), Security::Psk);
        assert_eq!(Security::from_flags(1, 0, 0x488), Security::Sae);
        assert_eq!(Security::from_flags(1, 0x288, 0x288), Security::Enterprise);
        // Enhanced open (OWE) needs no password.
        assert_eq!(Security::from_flags(1, 0, 0x888), Security::Open);
    }

    #[test]
    fn passwords_are_checked_first() {
        assert!(check_password(Security::Psk, "short").is_err());
        assert!(check_password(Security::Psk, "long enough").is_ok());
        assert!(check_password(Security::Psk, &"a".repeat(64)).is_ok());
        assert!(check_password(Security::Psk, &"g".repeat(64)).is_err());
        assert!(check_password(Security::Sae, "x").is_ok());
        assert!(check_password(Security::Wep, "").is_err());
    }

    #[test]
    fn one_entry_per_name_best_first() {
        let aps = HashMap::from([
            ("/1".to_owned(), ap("Cafe", 40, Security::Open)),
            ("/2".to_owned(), ap("Cafe", 70, Security::Open)),
            ("/3".to_owned(), ap("Home", 30, Security::Psk)),
            ("/4".to_owned(), ap("Zebra", 90, Security::Psk)),
            ("/5".to_owned(), ap("apple", 80, Security::Psk)),
            ("/6".to_owned(), ap("Office", 20, Security::Psk)),
            ("/7".to_owned(), Ap { ssid: vec![0; 6], strength: 99, security: Security::Open }),
        ]);
        let saved: [&[u8]; 1] = [b"Home"];
        let list = networks(&aps, saved.into_iter(), Some((b"Office", Link::Connected)), None);
        let names: Vec<&str> = list.iter().map(|n| n.ssid.as_str()).collect();
        // Connected, saved, then 75–100 % by name (case aside), then 50–74 %.
        assert_eq!(names, ["Office", "Home", "apple", "Zebra", "Cafe"]);
        assert_eq!(list[4].ap, "/2");
        assert_eq!(list[4].strength, 70);
        assert!(list[1].saved && !list[2].saved);
        assert_eq!(list[0].link, Link::Connected);

        let list = networks(&aps, std::iter::empty(), None, Some(b"Cafe"));
        assert_eq!(list[0].ssid, "Cafe");
        assert_eq!(list[0].link, Link::Connecting);
    }

    #[test]
    fn profiles_carry_the_password() {
        let p = new_profile(b"Home", "Home", Security::Psk, Some("hunter22"));
        assert_eq!(wifi_ssid(&p).as_deref(), Some(&b"Home"[..]));
        let sec = &p["802-11-wireless-security"];
        assert_eq!(sec["key-mgmt"].str(), Some("wpa-psk"));
        assert_eq!(sec["psk"].str(), Some("hunter22"));
        assert!(!new_profile(b"Cafe", "Cafe", Security::Open, None).contains_key("802-11-wireless-security"));
        let wep = security_settings(Security::Wep, "0123456789");
        assert_eq!(wep["wep-key-type"].get::<u32>(), Some(1));

        // A saved profile keeps its own key management.
        let mut saved = new_profile(b"Home", "Home", Security::Sae, Some("old"));
        set_secret(&mut saved, Security::Psk, "new password");
        let sec = &saved["802-11-wireless-security"];
        assert_eq!(sec["key-mgmt"].str(), Some("sae"));
        assert_eq!(sec["psk"].str(), Some("new password"));

        let mut hotspot = new_profile(b"Mine", "Mine", Security::Open, None);
        hotspot.get_mut("802-11-wireless").unwrap().insert("mode".into(), "ap".to_variant());
        assert_eq!(wifi_ssid(&hotspot), None);
    }
}
