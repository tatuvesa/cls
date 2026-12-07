//! The system tray: StatusNotifierItem icons apps publish on the session bus.
//!
//! Apps register their icons with a "watcher" (org.kde.StatusNotifierWatcher); trays are
//! "hosts" that ask the watcher for the list. CLS is always a host. It is also the watcher
//! when no other one runs: like the notification daemon it queues for the name, so with
//! DMS or Waybar running it uses theirs and takes over when they quit (apps then
//! register again by themselves).
//!
//! Right-click menus come over com.canonical.dbusmenu; see `menu_layout`.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::{Listeners, Props, prop};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";

const WATCHER_XML: &str = r#"
<node>
  <interface name="org.kde.StatusNotifierWatcher">
    <method name="RegisterStatusNotifierItem"><arg name="service" type="s" direction="in"/></method>
    <method name="RegisterStatusNotifierHost"><arg name="service" type="s" direction="in"/></method>
    <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
    <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
    <property name="ProtocolVersion" type="i" access="read"/>
    <signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
    <signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
    <signal name="StatusNotifierHostRegistered"/>
    <signal name="StatusNotifierHostUnregistered"/>
  </interface>
</node>"#;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    Passive,
    #[default]
    Active,
    NeedsAttention,
}

/// One icon image an app sent: width, height and ARGB32 pixels (network byte order).
#[derive(Debug, Clone, PartialEq)]
pub struct Pixmap {
    pub width: i32,
    pub height: i32,
    pub argb: glib::Bytes,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    /// "bus/path": unique per icon.
    pub key: String,
    pub bus: String,
    pub path: String,
    pub id: String,
    pub title: String,
    pub status: Status,
    pub icon_name: String,
    pub icon_pixmaps: Vec<Pixmap>,
    pub attention_icon_name: String,
    pub attention_pixmaps: Vec<Pixmap>,
    /// Extra folder the app's icon names are looked up in.
    pub icon_theme_path: String,
    pub tooltip: String,
    /// Object path of the dbusmenu, if the item has a menu.
    pub menu: Option<String>,
    /// The item has no action of its own: a click opens the menu.
    pub item_is_menu: bool,
}

impl Item {
    /// The icon to show now: (name, pixmaps).
    pub fn icon(&self) -> (&str, &[Pixmap]) {
        if self.status == Status::NeedsAttention
            && (!self.attention_icon_name.is_empty() || !self.attention_pixmaps.is_empty())
        {
            (&self.attention_icon_name, &self.attention_pixmaps)
        } else {
            (&self.icon_name, &self.icon_pixmaps)
        }
    }
}

/// `"bus/path"` or a bare bus name (path /StatusNotifierItem).
fn split_key(key: &str) -> (String, String) {
    match key.find('/') {
        Some(i) => (key[..i].to_owned(), key[i..].to_owned()),
        None => (key.to_owned(), "/StatusNotifierItem".to_owned()),
    }
}

fn pixmaps(v: Option<&glib::Variant>) -> Vec<Pixmap> {
    let Some(v) = v.filter(|v| v.type_().as_str() == "a(iiay)") else { return Vec::new() };
    v.iter()
        .filter_map(|p| {
            let width = p.child_value(0).get::<i32>()?;
            let height = p.child_value(1).get::<i32>()?;
            let argb = p.child_value(2).data_as_bytes();
            let ok = width > 0 && height > 0 && argb.len() >= (width as usize) * (height as usize) * 4;
            ok.then_some(Pixmap { width, height, argb })
        })
        .collect()
}

/// Plain text of a tooltip (title and body; the body may hold markup).
fn tooltip(v: Option<&glib::Variant>) -> String {
    let Some(v) = v.filter(|v| v.type_().as_str() == "(sa(iiay)ss)") else { return String::new() };
    let title = v.child_value(2).get::<String>().unwrap_or_default();
    let body = plain_text(&v.child_value(3).get::<String>().unwrap_or_default());
    [title.trim(), body.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n")
}

/// Text of a markup string. Apps send all kinds of HTML-ish markup; if Pango cannot read
/// it, anything that looks like a tag is dropped.
fn plain_text(markup: &str) -> String {
    let markup = ["<br/>", "<br />", "<br>", "<BR>"].iter().fold(markup.to_owned(), |m, br| m.replace(br, "\n"));
    if let Ok((_, text, _)) = gtk4::pango::parse_markup(&markup, '\0') {
        return text.to_string();
    }
    let mut out = String::new();
    let mut in_tag = false;
    for c in markup.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

struct Tracked {
    item: Rc<Item>,
    _signals: gio::SignalSubscription,
    refresh_pending: bool,
}

pub struct Service {
    this: Weak<Service>,
    conn: RefCell<Option<gio::DBusConnection>>,
    items: RefCell<Vec<Tracked>>,
    listeners: Listeners<Vec<Rc<Item>>>,
    /// While CLS is the watcher: registered items and their name watchers.
    registered: RefCell<Vec<(String, gio::WatcherId)>>,
    is_watcher: RefCell<bool>,
    _subscriptions: RefCell<Vec<gio::SignalSubscription>>,
}

thread_local! {
    static SERVICE: OnceCell<Rc<Service>> = const { OnceCell::new() };
}

pub fn get() -> Rc<Service> {
    SERVICE.with(|s| s.get_or_init(Service::start).clone())
}

impl Service {
    fn start() -> Rc<Self> {
        let service = Rc::new_cyclic(|this| Self {
            this: this.clone(),
            conn: RefCell::default(),
            items: RefCell::default(),
            listeners: Listeners::default(),
            registered: RefCell::default(),
            is_watcher: RefCell::new(false),
            _subscriptions: RefCell::default(),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::Session, move |conn| {
            if let Some(s) = weak.upgrade() {
                *s.conn.borrow_mut() = Some(conn.clone());
                s.serve_watcher(&conn);
                s.host(&conn);
            }
        });
        service
    }

    pub fn subscribe(&self, f: impl Fn(&Vec<Rc<Item>>) -> bool + 'static) {
        self.listeners.add(&self.list(), f);
    }

    fn list(&self) -> Vec<Rc<Item>> {
        self.items.borrow().iter().map(|t| t.item.clone()).collect()
    }

    fn changed(&self) {
        self.listeners.emit(&self.list());
    }

    // ---- Watcher (only while no other tray provides one) --------------------------------

    fn serve_watcher(&self, conn: &gio::DBusConnection) {
        let node = gio::DBusNodeInfo::for_xml(WATCHER_XML).expect("valid introspection XML");
        let iface = node.lookup_interface(WATCHER).expect("interface in XML");
        let (calls, props) = (self.this.clone(), self.this.clone());
        let registration = conn
            .register_object(WATCHER_PATH, &iface)
            .method_call(move |_, sender, _, _, method, params, invocation| {
                let Some(s) = calls.upgrade() else { return };
                let arg = params.get::<(String,)>().map(|(a,)| a).unwrap_or_default();
                match method {
                    "RegisterStatusNotifierItem" => {
                        // Either a bus name or an object path on the caller's connection.
                        let key = match (arg.starts_with('/'), sender) {
                            (true, Some(sender)) => format!("{sender}{arg}"),
                            (false, _) if !arg.is_empty() => arg.clone(),
                            (_, Some(sender)) => sender.to_owned(),
                            _ => {
                                invocation.return_error(gio::DBusError::InvalidArgs, "no service");
                                return;
                            }
                        };
                        s.watcher_register(&key);
                        invocation.return_value(None);
                    }
                    "RegisterStatusNotifierHost" => {
                        s.watcher_emit("StatusNotifierHostRegistered", None);
                        invocation.return_value(None);
                    }
                    _ => invocation.return_error(gio::DBusError::UnknownMethod, &format!("no method {method}")),
                }
            })
            .property(move |_, _, _, _, name| {
                let Some(s) = props.upgrade() else { return false.to_variant() };
                match name {
                    "RegisteredStatusNotifierItems" => {
                        s.registered.borrow().iter().map(|(k, _)| k.clone()).collect::<Vec<_>>().to_variant()
                    }
                    "IsStatusNotifierHostRegistered" => true.to_variant(),
                    _ => 0i32.to_variant(),
                }
            })
            .build();
        if let Err(e) = registration {
            eprintln!("cls: tray: cannot register {WATCHER_PATH}: {e}");
            return;
        }
        let (acquired, lost) = (self.this.clone(), self.this.clone());
        gio::bus_own_name_on_connection(
            conn,
            WATCHER,
            gio::BusNameOwnerFlags::ALLOW_REPLACEMENT,
            move |_, _| {
                if let Some(s) = acquired.upgrade() {
                    *s.is_watcher.borrow_mut() = true;
                    eprintln!("cls: tray: serving {WATCHER}");
                }
            },
            move |_, _| {
                if let Some(s) = lost.upgrade() {
                    if std::mem::replace(&mut *s.is_watcher.borrow_mut(), false) {
                        eprintln!("cls: tray: another tray took over {WATCHER}");
                    }
                    for (_, id) in s.registered.borrow_mut().drain(..) {
                        gio::bus_unwatch_name(id);
                    }
                }
            },
        );
    }

    fn watcher_register(&self, key: &str) {
        if self.registered.borrow().iter().any(|(k, _)| k == key) {
            return;
        }
        let Some(conn) = self.conn.borrow().clone() else { return };
        let (bus, _) = split_key(key);
        let weak = self.this.clone();
        let k = key.to_owned();
        let id = gio::bus_watch_name_on_connection(
            &conn,
            &bus,
            gio::BusNameWatcherFlags::NONE,
            |_, _, _| {},
            move |_, _| {
                if let Some(s) = weak.upgrade() {
                    s.watcher_unregister(&k);
                }
            },
        );
        self.registered.borrow_mut().push((key.to_owned(), id));
        self.watcher_emit("StatusNotifierItemRegistered", Some((key,).to_variant()));
    }

    fn watcher_unregister(&self, key: &str) {
        let removed = {
            let mut reg = self.registered.borrow_mut();
            reg.iter().position(|(k, _)| k == key).map(|i| reg.remove(i))
        };
        if let Some((_, id)) = removed {
            // Unwatching from inside the watcher's own callback is fine later.
            glib::idle_add_local_once(move || gio::bus_unwatch_name(id));
            self.watcher_emit("StatusNotifierItemUnregistered", Some((key,).to_variant()));
        }
    }

    fn watcher_emit(&self, signal: &str, args: Option<glib::Variant>) {
        if let Some(conn) = self.conn.borrow().as_ref() {
            if let Err(e) = conn.emit_signal(None, WATCHER_PATH, WATCHER, signal, args.as_ref()) {
                eprintln!("cls: tray: {signal} failed: {e}");
            }
        }
    }

    // ---- Host -------------------------------------------------------------------------

    fn host(&self, conn: &gio::DBusConnection) {
        let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
        gio::bus_own_name_on_connection(conn, &host_name, gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});
        let mut subs = Vec::new();
        for (signal, added) in [("StatusNotifierItemRegistered", true), ("StatusNotifierItemUnregistered", false)] {
            let weak = self.this.clone();
            subs.push(conn.subscribe_to_signal(
                Some(WATCHER),
                Some(WATCHER),
                Some(signal),
                Some(WATCHER_PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    let Some((key,)) = signal.parameters.get::<(String,)>() else { return };
                    if let Some(s) = weak.upgrade() {
                        if added { s.add(&key) } else { s.remove(&key) }
                    }
                },
            ));
        }
        *self._subscriptions.borrow_mut() = subs;
        // Whenever a watcher appears (ours or another tray's): register and list its items.
        let (appeared, vanished) = (self.this.clone(), self.this.clone());
        gio::bus_watch_name_on_connection(
            conn,
            WATCHER,
            gio::BusNameWatcherFlags::NONE,
            move |conn, _, _| {
                let Some(s) = appeared.upgrade() else { return };
                super::call(&conn, WATCHER, WATCHER_PATH, WATCHER, "RegisterStatusNotifierHost", Some((host_name.as_str(),).to_variant()));
                let weak = Rc::downgrade(&s);
                super::get_all(&conn, WATCHER, WATCHER_PATH, WATCHER, move |props| {
                    let Some(s) = weak.upgrade() else { return };
                    let keys: Vec<String> = prop(&props, "RegisteredStatusNotifierItems").unwrap_or_default();
                    s.items.borrow_mut().retain(|t| keys.contains(&t.item.key));
                    for key in keys {
                        s.add(&key);
                    }
                    s.changed();
                });
            },
            move |_, _| {
                // Its items register again with the next watcher.
                if let Some(s) = vanished.upgrade() {
                    s.items.borrow_mut().clear();
                    s.changed();
                }
            },
        );
    }

    fn add(&self, key: &str) {
        if self.items.borrow().iter().any(|t| t.item.key == key) {
            return;
        }
        let Some(conn) = self.conn.borrow().clone() else { return };
        let (bus, path) = split_key(key);
        let weak = self.this.clone();
        let k = key.to_owned();
        // NewIcon, NewTitle, NewStatus, ...: read the properties again.
        let signals = conn.subscribe_to_signal(
            Some(&bus),
            Some(ITEM_IFACE),
            None,
            Some(&path),
            None,
            gio::DBusSignalFlags::NONE,
            move |_| {
                if let Some(s) = weak.upgrade() {
                    s.queue_refresh(&k);
                }
            },
        );
        let item = Item { key: key.to_owned(), bus, path, ..Item::default() };
        self.items.borrow_mut().push(Tracked { item: Rc::new(item), _signals: signals, refresh_pending: false });
        self.refresh(key);
    }

    fn remove(&self, key: &str) {
        let before = self.items.borrow().len();
        self.items.borrow_mut().retain(|t| t.item.key != key);
        if self.items.borrow().len() != before {
            self.changed();
        }
    }

    /// Re-read an item soon (apps often send several New* signals at once).
    fn queue_refresh(&self, key: &str) {
        {
            let mut items = self.items.borrow_mut();
            let Some(t) = items.iter_mut().find(|t| t.item.key == key) else { return };
            if std::mem::replace(&mut t.refresh_pending, true) {
                return;
            }
        }
        let weak = self.this.clone();
        let key = key.to_owned();
        glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
            if let Some(s) = weak.upgrade() {
                s.refresh(&key);
            }
        });
    }

    fn refresh(&self, key: &str) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        let (bus, path) = split_key(key);
        let weak = self.this.clone();
        let key = key.to_owned();
        super::get_all(&conn, &bus, &path, ITEM_IFACE, move |props| {
            if let Some(s) = weak.upgrade() {
                s.apply(&key, &props);
            }
        });
    }

    fn apply(&self, key: &str, props: &Props) {
        let changed = {
            let mut items = self.items.borrow_mut();
            let Some(t) = items.iter_mut().find(|t| t.item.key == key) else { return };
            t.refresh_pending = false;
            // An item that answers nothing (gone, or broken) keeps what it had.
            if props.is_empty() {
                return;
            }
            let old = &t.item;
            let string = |name: &str| prop::<String>(props, name).unwrap_or_default();
            let item = Item {
                key: old.key.clone(),
                bus: old.bus.clone(),
                path: old.path.clone(),
                id: string("Id"),
                title: string("Title"),
                status: match string("Status").as_str() {
                    "Passive" => Status::Passive,
                    "NeedsAttention" => Status::NeedsAttention,
                    _ => Status::Active,
                },
                icon_name: string("IconName"),
                icon_pixmaps: pixmaps(props.get("IconPixmap")),
                attention_icon_name: string("AttentionIconName"),
                attention_pixmaps: pixmaps(props.get("AttentionIconPixmap")),
                icon_theme_path: string("IconThemePath"),
                tooltip: tooltip(props.get("ToolTip")),
                menu: props
                    .get("Menu")
                    .and_then(|v| v.str().map(str::to_owned))
                    .filter(|p| !p.is_empty() && p != "/"),
                item_is_menu: prop::<bool>(props, "ItemIsMenu").unwrap_or(false),
            };
            let changed = *t.item != item;
            if changed {
                t.item = Rc::new(item);
            }
            changed
        };
        if changed {
            self.changed();
        }
    }

    // ---- Actions ----------------------------------------------------------------------

    /// Left click. `on_unsupported` runs when the app has no click action (show the menu).
    pub fn activate(&self, item: &Item, on_unsupported: impl FnOnce() + 'static) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        conn.call(
            Some(&item.bus),
            &item.path,
            ITEM_IFACE,
            "Activate",
            Some(&(0i32, 0i32).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            5000,
            gio::Cancellable::NONE,
            move |reply| {
                if reply.is_err() {
                    on_unsupported();
                }
            },
        );
    }

    pub fn secondary_activate(&self, item: &Item) {
        if let Some(conn) = self.conn.borrow().as_ref() {
            super::call(conn, &item.bus, &item.path, ITEM_IFACE, "SecondaryActivate", Some((0i32, 0i32).to_variant()));
        }
    }

    pub fn scroll(&self, item: &Item, delta: i32, vertical: bool) {
        if let Some(conn) = self.conn.borrow().as_ref() {
            let orientation = if vertical { "vertical" } else { "horizontal" };
            super::call(conn, &item.bus, &item.path, ITEM_IFACE, "Scroll", Some((delta, orientation).to_variant()));
        }
    }

    /// Fetch the item's menu (after telling the app it is about to be shown).
    pub fn menu_layout(&self, item: &Item, f: impl FnOnce(Option<MenuNode>) + 'static) {
        let (Some(conn), Some(path)) = (self.conn.borrow().clone(), item.menu.clone()) else {
            f(None);
            return;
        };
        let bus = item.bus.clone();
        let (c, b, p) = (conn.clone(), bus.clone(), path.clone());
        // Apps fill their menu in AboutToShow; ask for the layout once that returns.
        conn.call(
            Some(&b),
            &p,
            MENU_IFACE,
            "AboutToShow",
            Some(&(0i32,).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
            gio::Cancellable::NONE,
            move |_| {
                c.call(
                    Some(&bus),
                    &path,
                    MENU_IFACE,
                    "GetLayout",
                    Some(&(0i32, -1i32, Vec::<String>::new()).to_variant()),
                    Some(glib::VariantTy::new("(u(ia{sv}av))").expect("valid type")),
                    gio::DBusCallFlags::NO_AUTO_START,
                    5000,
                    gio::Cancellable::NONE,
                    move |reply| f(reply.ok().map(|v| MenuNode::parse(&v.child_value(1)))),
                );
            },
        );
    }

    /// Tell the app a menu entry was clicked (or the menu opened/closed: id 0).
    pub fn menu_event(&self, item: &Item, id: i32, event: &str) {
        let (Some(conn), Some(path)) = (self.conn.borrow().clone(), item.menu.clone()) else { return };
        let time = u32::try_from(glib::monotonic_time() / 1000).unwrap_or(0);
        let args = glib::Variant::tuple_from_iter([
            id.to_variant(),
            event.to_variant(),
            glib::Variant::from_variant(&0i32.to_variant()),
            time.to_variant(),
        ]);
        super::call(&conn, &item.bus, &path, MENU_IFACE, "Event", Some(args));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    None,
    Check(bool),
    Radio(bool),
}

/// One entry of a dbusmenu.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuNode {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub separator: bool,
    pub toggle: Toggle,
    pub children: Vec<MenuNode>,
}

impl MenuNode {
    /// From a `(ia{sv}av)` layout.
    fn parse(v: &glib::Variant) -> MenuNode {
        let id = v.child_value(0).get::<i32>().unwrap_or(0);
        let props: HashMap<String, glib::Variant> = v.child_value(1).get().unwrap_or_default();
        let children = v
            .child_value(2)
            .iter()
            .filter_map(|c| c.as_variant())
            .filter(|c| c.type_().as_str() == "(ia{sv}av)")
            .map(|c| MenuNode::parse(&c))
            .collect();
        let toggled = prop::<i32>(&props, "toggle-state") == Some(1);
        MenuNode {
            id,
            label: prop::<String>(&props, "label").unwrap_or_default(),
            enabled: prop::<bool>(&props, "enabled").unwrap_or(true),
            visible: prop::<bool>(&props, "visible").unwrap_or(true),
            separator: prop::<String>(&props, "type").as_deref() == Some("separator"),
            toggle: match prop::<String>(&props, "toggle-type").as_deref() {
                Some("checkmark") => Toggle::Check(toggled),
                Some("radio") => Toggle::Radio(toggled),
                _ => Toggle::None,
            },
            children,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_split_into_bus_and_path() {
        assert_eq!(split_key(":1.42/org/ayatana/NotificationItem/x"), (":1.42".into(), "/org/ayatana/NotificationItem/x".into()));
        assert_eq!(split_key("org.kde.StatusNotifierItem-5-1"), ("org.kde.StatusNotifierItem-5-1".into(), "/StatusNotifierItem".into()));
    }

    #[test]
    fn tooltips_lose_their_markup() {
        let v = ("", Vec::<(i32, i32, Vec<u8>)>::new(), "Steam", "<b>Friends</b> &amp; you<br/>online").to_variant();
        assert_eq!(tooltip(Some(&v)), "Steam\nFriends & you\nonline");
        assert_eq!(plain_text("<a href='x'>link</a> 3 & more"), "link 3 & more");
    }

    #[test]
    fn menus_parse_recursively() {
        let leaf = |id: i32, label: &str| {
            let mut props = HashMap::new();
            props.insert("label".to_owned(), label.to_variant());
            (id, props, Vec::<glib::Variant>::new()).to_variant()
        };
        let mut sep = HashMap::new();
        sep.insert("type".to_owned(), "separator".to_variant());
        let sep = (3i32, sep, Vec::<glib::Variant>::new()).to_variant();
        let root = (0i32, HashMap::<String, glib::Variant>::new(), vec![leaf(1, "_Open"), sep, leaf(2, "Quit")]).to_variant();
        let node = MenuNode::parse(&root);
        assert_eq!(node.children.len(), 3);
        assert_eq!(node.children[0].label, "_Open");
        assert!(node.children[1].separator);
        assert_eq!(node.children[2].id, 2);
    }
}
