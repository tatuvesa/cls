//! Bluetooth adapter, paired/connected/discovered device list, rfkill unblocking,
//! scanning, pairing, and battery percentages via BlueZ (`org.bluez`).

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::{Listeners, Props, prop};

const NAME: &str = "org.bluez";
const OBJ_MGR_IFACE: &str = "org.freedesktop.DBus.ObjectManager";
const ADAPTER_IFACE: &str = "org.bluez.Adapter1";
const DEVICE_IFACE: &str = "org.bluez.Device1";
const BATTERY_IFACE: &str = "org.bluez.Battery1";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub path: String,
    pub name: String,
    pub address: String,
    pub icon: String,
    pub connected: bool,
    pub paired: bool,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bluetooth {
    pub available: bool,
    pub powered: bool,
    pub discovering: bool,
    pub adapter_path: String,
    pub connected_count: usize,
    pub connected_name: String,
    pub devices: Vec<BluetoothDevice>,
    pub discovered: Vec<BluetoothDevice>,
    pub last_error: Option<String>,
}

impl Bluetooth {
    pub fn describe(&self) -> String {
        if !self.available {
            return "Bluetooth unavailable".into();
        }
        if !self.powered {
            return "Off".into();
        }
        if self.connected_count == 0 {
            if self.discovering { "Scanning…".into() } else { "On".into() }
        } else if self.connected_count == 1 && !self.connected_name.is_empty() {
            self.connected_name.clone()
        } else {
            format!("{} connected", self.connected_count)
        }
    }
}

pub struct Service {
    state: RefCell<Bluetooth>,
    listeners: Listeners<Bluetooth>,
    conn: RefCell<Option<gio::DBusConnection>>,
    watches: RefCell<Vec<gio::SignalSubscription>>,
    scan_timer: RefCell<Option<glib::SourceId>>,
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
            watches: RefCell::default(),
            scan_timer: RefCell::default(),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::System, move |conn| {
            let Some(s) = weak.upgrade() else { return };
            *s.conn.borrow_mut() = Some(conn.clone());

            let mut subs = Vec::new();
            let w = weak.clone();
            subs.push(conn.subscribe_to_signal(
                Some(NAME),
                Some("org.freedesktop.DBus.Properties"),
                Some("PropertiesChanged"),
                None,
                None,
                gio::DBusSignalFlags::NONE,
                move |sig| {
                    if let Some((iface, _, _)) = sig.parameters.get::<(String, Props, Vec<String>)>()
                        && (iface == ADAPTER_IFACE || iface == DEVICE_IFACE || iface == BATTERY_IFACE)
                        && let Some(s) = w.upgrade()
                    {
                        s.refresh();
                    }
                },
            ));
            for member in ["InterfacesAdded", "InterfacesRemoved"] {
                let w = weak.clone();
                subs.push(conn.subscribe_to_signal(
                    Some(NAME),
                    Some(OBJ_MGR_IFACE),
                    Some(member),
                    None,
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_| {
                        if let Some(s) = w.upgrade() {
                            s.refresh();
                        }
                    },
                ));
            }
            *s.watches.borrow_mut() = subs;

            let (appeared, vanished) = (weak.clone(), weak.clone());
            gio::bus_watch_name_on_connection(
                &conn,
                NAME,
                gio::BusNameWatcherFlags::NONE,
                move |_, _, _| {
                    if let Some(s) = appeared.upgrade() {
                        s.refresh();
                    }
                },
                move |_, _| {
                    if let Some(s) = vanished.upgrade() {
                        s.update(|b| *b = Bluetooth::default());
                    }
                },
            );
        });
        service
    }

    pub fn subscribe(&self, f: impl Fn(&Bluetooth) -> bool + 'static) {
        let cur = self.state.borrow().clone();
        self.listeners.add(&cur, f);
    }

    pub fn current(&self) -> Bluetooth {
        self.state.borrow().clone()
    }

    fn update(&self, f: impl FnOnce(&mut Bluetooth)) {
        let mut next = self.state.borrow().clone();
        f(&mut next);
        if *self.state.borrow() != next {
            *self.state.borrow_mut() = next.clone();
            self.listeners.emit(&next);
        }
    }

    pub fn refresh(self: &Rc<Self>) {
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn else { return };
        let weak = Rc::downgrade(self);
        conn.call(
            Some(NAME),
            "/",
            OBJ_MGR_IFACE,
            "GetManagedObjects",
            None,
            Some(glib::VariantTy::new("(a{oa{sa{sv}}})").expect("valid type")),
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
            move |reply| {
                let Some(s) = weak.upgrade() else { return };
                let Ok(v) = reply else {
                    s.update(|b| *b = Bluetooth::default());
                    return;
                };
                let Some(objs) = v.child_value(0).get::<HashMap<String, HashMap<String, Props>>>() else {
                    return;
                };
                let mut adapter_path = String::new();
                let mut powered = false;
                let mut discovering = false;
                let mut connected_count = 0usize;
                let mut connected_name = String::new();
                let mut devices = Vec::new();
                let mut discovered = Vec::new();

                for (path, ifaces) in objs {
                    if let Some(a) = ifaces.get(ADAPTER_IFACE)
                        && adapter_path.is_empty()
                    {
                        adapter_path = path.clone();
                        powered = prop::<bool>(a, "Powered").unwrap_or(false);
                        discovering = prop::<bool>(a, "Discovering").unwrap_or(false);
                    }
                    if let Some(d) = ifaces.get(DEVICE_IFACE) {
                        let connected = prop::<bool>(d, "Connected").unwrap_or(false);
                        let paired = prop::<bool>(d, "Paired").unwrap_or(false);
                        let address = prop::<String>(d, "Address").unwrap_or_default();
                        let raw_name = prop::<String>(d, "Name").unwrap_or_default();
                        let alias = prop::<String>(d, "Alias").unwrap_or_default();
                        let name = if !alias.is_empty() { alias } else { raw_name.clone() };
                        let icon = prop::<String>(d, "Icon").unwrap_or_else(|| "bluetooth-symbolic".into());
                        let battery = ifaces.get(BATTERY_IFACE).and_then(|b| prop::<u8>(b, "Percentage"));

                        if connected {
                            connected_count += 1;
                            if connected_name.is_empty() {
                                connected_name = name.clone();
                            }
                        }
                        if (paired || connected) && !name.is_empty() {
                            devices.push(BluetoothDevice { path, name, address, icon, connected, paired, battery });
                        } else if !raw_name.is_empty() {
                            // Only surface nearby devices that broadcast a human-readable name.
                            discovered.push(BluetoothDevice { path, name, address, icon, connected, paired, battery });
                        }
                    }
                }
                devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
                discovered.sort_by(|a, b| a.name.cmp(&b.name));
                s.update(|b| {
                    b.available = !adapter_path.is_empty();
                    b.adapter_path = adapter_path;
                    b.powered = powered;
                    b.discovering = discovering;
                    b.connected_count = connected_count;
                    b.connected_name = connected_name;
                    b.devices = devices;
                    b.discovered = discovered;
                    if powered {
                        b.last_error = None;
                    }
                });
            },
        );
    }

    pub fn set_powered(self: &Rc<Self>, powered: bool) {
        self.update(|b| b.last_error = None);
        if powered {
            // Unblock soft-blocked adapters (common on laptops where `hci0` boots in
            // `PowerState: off-blocked` and BlueZ rejects `Powered = true`).
            let _ = Command::new("rfkill").args(["unblock", "bluetooth"]).status();
        }
        self.set_powered_attempt(powered, true);
    }

    fn set_powered_attempt(self: &Rc<Self>, powered: bool, retry_once: bool) {
        let conn = self.conn.borrow().clone();
        let path = self.state.borrow().adapter_path.clone();
        let (Some(conn), false) = (conn, path.is_empty()) else {
            self.update(|b| b.last_error = Some("No Bluetooth adapter found".into()));
            return;
        };
        let args = (ADAPTER_IFACE, "Powered", powered.to_variant()).to_variant();
        let weak = Rc::downgrade(self);
        conn.call(
            Some(NAME),
            &path,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
            move |res| {
                let Some(s) = weak.upgrade() else { return };
                match res {
                    Ok(_) => {
                        s.update(|b| b.last_error = None);
                        s.refresh();
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if powered && retry_once {
                            // Give rfkill unblock a brief moment to propagate into hci0.
                            let weak2 = Rc::downgrade(&s);
                            glib::timeout_add_local_once(Duration::from_millis(250), move || {
                                if let Some(s) = weak2.upgrade() {
                                    let _ = Command::new("rfkill").args(["unblock", "bluetooth"]).status();
                                    s.set_powered_attempt(true, false);
                                }
                            });
                            return;
                        }
                        eprintln!("cls: bluetooth: failed to set Powered={powered}: {msg}");
                        let friendly = if msg.contains("Blocked") {
                            "Bluetooth is blocked by rfkill or hardware switch".to_owned()
                        } else {
                            format!("Could not toggle Bluetooth: {msg}")
                        };
                        s.update(|b| b.last_error = Some(friendly));
                        s.refresh();
                    }
                }
            },
        );
    }

    pub fn toggle_discovery(self: &Rc<Self>) {
        if self.state.borrow().discovering {
            self.stop_discovery();
        } else {
            self.start_discovery();
        }
    }

    pub fn start_discovery(self: &Rc<Self>) {
        let conn = self.conn.borrow().clone();
        let path = self.state.borrow().adapter_path.clone();
        let (Some(conn), false) = (conn, path.is_empty()) else { return };
        if let Some(src) = self.scan_timer.borrow_mut().take() {
            src.remove();
        }
        let weak = Rc::downgrade(self);
        conn.call(
            Some(NAME),
            &path,
            ADAPTER_IFACE,
            "StartDiscovery",
            None,
            None,
            gio::DBusCallFlags::NONE,
            4000,
            gio::Cancellable::NONE,
            move |res| {
                let Some(s) = weak.upgrade() else { return };
                if let Err(e) = res
                    && !e.to_string().contains("InProgress")
                {
                    s.update(|b| b.last_error = Some(format!("Scan failed: {e}")));
                }
                s.refresh();
                // Auto-stop scanning after 20s to save battery.
                let weak2 = Rc::downgrade(&s);
                let id = glib::timeout_add_local_once(Duration::from_secs(20), move || {
                    if let Some(s) = weak2.upgrade() {
                        *s.scan_timer.borrow_mut() = None;
                        s.stop_discovery();
                    }
                });
                *s.scan_timer.borrow_mut() = Some(id);
            },
        );
    }

    pub fn stop_discovery(self: &Rc<Self>) {
        if let Some(src) = self.scan_timer.borrow_mut().take() {
            src.remove();
        }
        if !self.state.borrow().discovering {
            return;
        }
        let conn = self.conn.borrow().clone();
        let path = self.state.borrow().adapter_path.clone();
        let (Some(conn), false) = (conn, path.is_empty()) else { return };
        let weak = Rc::downgrade(self);
        conn.call(
            Some(NAME),
            &path,
            ADAPTER_IFACE,
            "StopDiscovery",
            None,
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
            move |_| {
                if let Some(s) = weak.upgrade() {
                    s.refresh();
                }
            },
        );
    }

    pub fn connect_device(self: &Rc<Self>, path: &str) {
        self.call_device_method(path, "Connect");
    }

    pub fn disconnect_device(self: &Rc<Self>, path: &str) {
        self.call_device_method(path, "Disconnect");
    }

    pub fn pair_and_connect(self: &Rc<Self>, path: &str) {
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn else { return };
        let path_owned = path.to_owned();
        let weak = Rc::downgrade(self);
        conn.call(
            Some(NAME),
            path,
            DEVICE_IFACE,
            "Pair",
            None,
            None,
            gio::DBusCallFlags::NONE,
            25000,
            gio::Cancellable::NONE,
            move |res| {
                let Some(s) = weak.upgrade() else { return };
                if let Err(e) = res
                    && !e.to_string().contains("AlreadyExists")
                {
                    s.update(|b| b.last_error = Some(format!("Pairing failed: {e}")));
                    s.refresh();
                    return;
                }
                // Trust the paired device so future reconnects work smoothly.
                if let Some(c) = s.conn.borrow().clone() {
                    let args = (DEVICE_IFACE, "Trusted", true.to_variant()).to_variant();
                    c.call(
                        Some(NAME),
                        &path_owned,
                        "org.freedesktop.DBus.Properties",
                        "Set",
                        Some(&args),
                        None,
                        gio::DBusCallFlags::NONE,
                        3000,
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                }
                s.connect_device(&path_owned);
            },
        );
    }

    fn call_device_method(self: &Rc<Self>, path: &str, method: &str) {
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn else { return };
        let weak = Rc::downgrade(self);
        let method_owned = method.to_owned();
        conn.call(
            Some(NAME),
            path,
            DEVICE_IFACE,
            method,
            None,
            None,
            gio::DBusCallFlags::NONE,
            15000,
            gio::Cancellable::NONE,
            move |res| {
                let Some(s) = weak.upgrade() else { return };
                if let Err(e) = res {
                    eprintln!("cls: bluetooth: {method_owned} failed: {e}");
                    s.update(|b| b.last_error = Some(format!("{method_owned} failed: {e}")));
                } else {
                    s.update(|b| b.last_error = None);
                }
                s.refresh();
            },
        );
    }
}
