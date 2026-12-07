//! Bluetooth adapter, paired/connected device list, and connect/disconnect via BlueZ (`org.bluez`).

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::{Listeners, Props, prop};

const NAME: &str = "org.bluez";
const OBJ_MGR_IFACE: &str = "org.freedesktop.DBus.ObjectManager";
const ADAPTER_IFACE: &str = "org.bluez.Adapter1";
const DEVICE_IFACE: &str = "org.bluez.Device1";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub path: String,
    pub name: String,
    pub icon: String,
    pub connected: bool,
    pub paired: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bluetooth {
    pub available: bool,
    pub powered: bool,
    pub adapter_path: String,
    pub connected_count: usize,
    pub connected_name: String,
    pub devices: Vec<BluetoothDevice>,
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
            "On".into()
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
    watch: RefCell<Option<gio::SignalSubscription>>,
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
            watch: RefCell::default(),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::System, move |conn| {
            let Some(s) = weak.upgrade() else { return };
            *s.conn.borrow_mut() = Some(conn.clone());
            let w = weak.clone();
            *s.watch.borrow_mut() = Some(conn.subscribe_to_signal(
                Some(NAME),
                Some("org.freedesktop.DBus.Properties"),
                Some("PropertiesChanged"),
                None,
                None,
                gio::DBusSignalFlags::NONE,
                move |sig| {
                    if let Some((iface, _, _)) = sig.parameters.get::<(String, Props, Vec<String>)>()
                        && (iface == ADAPTER_IFACE || iface == DEVICE_IFACE)
                        && let Some(s) = w.upgrade()
                    {
                        s.refresh();
                    }
                },
            ));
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
                let mut connected_count = 0usize;
                let mut connected_name = String::new();
                let mut devices = Vec::new();
                for (path, ifaces) in objs {
                    if let Some(a) = ifaces.get(ADAPTER_IFACE) && adapter_path.is_empty() {
                        adapter_path = path.clone();
                        powered = prop::<bool>(a, "Powered").unwrap_or(false);
                    }
                    if let Some(d) = ifaces.get(DEVICE_IFACE) {
                        let connected = prop::<bool>(d, "Connected").unwrap_or(false);
                        let paired = prop::<bool>(d, "Paired").unwrap_or(false);
                        let name = prop::<String>(d, "Alias")
                            .or_else(|| prop::<String>(d, "Name"))
                            .unwrap_or_default();
                        let icon = prop::<String>(d, "Icon").unwrap_or_else(|| "bluetooth-symbolic".into());
                        if connected {
                            connected_count += 1;
                            if connected_name.is_empty() {
                                connected_name = name.clone();
                            }
                        }
                        if (paired || connected) && !name.is_empty() {
                            devices.push(BluetoothDevice { path, name, icon, connected, paired });
                        }
                    }
                }
                devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
                s.update(|b| {
                    b.available = !adapter_path.is_empty();
                    b.adapter_path = adapter_path;
                    b.powered = powered;
                    b.connected_count = connected_count;
                    b.connected_name = connected_name;
                    b.devices = devices;
                });
            },
        );
    }

    pub fn set_powered(&self, powered: bool) {
        let conn = self.conn.borrow().clone();
        let path = self.state.borrow().adapter_path.clone();
        let (Some(conn), false) = (conn, path.is_empty()) else { return };
        let args = (ADAPTER_IFACE, "Powered", powered.to_variant()).to_variant();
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
            |res| {
                if let Err(e) = res {
                    eprintln!("cls: bluetooth: failed to set Powered: {e}");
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
                if let Err(e) = res {
                    eprintln!("cls: bluetooth: {method_owned} failed: {e}");
                }
                if let Some(s) = weak.upgrade() {
                    s.refresh();
                }
            },
        );
    }
}
