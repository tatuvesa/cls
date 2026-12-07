//! The notification daemon (`org.freedesktop.Notifications`): popups, the history behind
//! the bell, and Do Not Disturb. It runs inside the shell on the GTK main loop, using the
//! D-Bus connection the shell already has.
//!
//! A notification stays open until it is dismissed, an action closes it, the app closes it,
//! or the history drops it. Its popup times out into the history; apps are told it closed
//! only when it really goes, so actions keep working from the history.

mod card;
mod center;
pub mod model;
mod popups;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use serde::{Deserialize, Serialize};

use model::{Note, Urgency};

const PATH: &str = "/org/freedesktop/Notifications";
const NAME: &str = "org.freedesktop.Notifications";
const XML: &str = r#"<node>
  <interface name="org.freedesktop.Notifications">
    <method name="GetCapabilities"><arg type="as" direction="out"/></method>
    <method name="Notify">
      <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
      <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
      <arg type="u" direction="out"/>
    </method>
    <method name="CloseNotification"><arg type="u" direction="in"/></method>
    <method name="GetServerInformation">
      <arg type="s" direction="out"/><arg type="s" direction="out"/>
      <arg type="s" direction="out"/><arg type="s" direction="out"/>
    </method>
    <signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
    <signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
  </interface>
</node>"#;

const CAPABILITIES: [&str; 6] = ["actions", "body", "body-markup", "body-hyperlinks", "icon-static", "persistence"];

/// How long after a change the history is written to disk.
const SAVE_DELAY: Duration = Duration::from_secs(2);

/// Why a notification closed, as the spec numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

/// What the bell shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub count: usize,
    pub dnd: bool,
    /// CLS owns the notification name (false while another daemon runs).
    pub active: bool,
    /// Turned on in the settings.
    pub enabled: bool,
}

/// History and Do Not Disturb, kept across restarts in the state directory.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Saved {
    dnd: bool,
    history: Vec<Note>,
}

#[derive(Serialize)]
struct SavedRef<'a> {
    dnd: bool,
    history: Vec<&'a Note>,
}

fn saved_path() -> std::path::PathBuf {
    cls_config::state_dir().join("notifications.toml")
}

type Listener = Box<dyn Fn(Status) -> bool>;

pub struct Notifications {
    this: Weak<Notifications>,
    app: gtk::Application,
    config: RefCell<cls_config::Notifications>,
    /// Open notifications, oldest first.
    notes: RefCell<Vec<Rc<Note>>>,
    /// Ids that have a popup, oldest first.
    shown: RefCell<Vec<u32>>,
    next_id: Cell<u32>,
    dnd: Cell<bool>,
    active: Cell<bool>,
    connection: RefCell<Option<gio::DBusConnection>>,
    owner: RefCell<Option<gio::OwnerId>>,
    registration: RefCell<Option<gio::RegistrationId>>,
    /// Popup slide animation length (0 with reduced motion).
    motion_ms: Cell<u32>,
    popups: popups::Popups,
    center: center::Center,
    listeners: RefCell<Vec<Listener>>,
    save_pending: Cell<bool>,
}

impl Notifications {
    pub fn new(app: &gtk::Application, config: &cls_config::Config) -> Rc<Self> {
        let saved: Saved =
            std::fs::read_to_string(saved_path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
        let next_id = saved.history.iter().map(|n| n.id).max().unwrap_or(0).wrapping_add(1).max(1);
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            app: app.clone(),
            config: RefCell::new(config.notifications.clone()),
            notes: RefCell::new(saved.history.into_iter().map(Rc::new).collect()),
            shown: RefCell::default(),
            next_id: Cell::new(next_id),
            dnd: Cell::new(saved.dnd),
            active: Cell::new(false),
            connection: RefCell::default(),
            owner: RefCell::default(),
            registration: RefCell::default(),
            motion_ms: Cell::new(motion_ms(config)),
            popups: popups::Popups::default(),
            center: center::Center::default(),
            listeners: RefCell::default(),
            save_pending: Cell::new(false),
        })
    }

    pub fn start(self: &Rc<Self>) {
        self.prune();
        if self.config.borrow().enabled {
            self.serve();
        }
    }

    pub fn set_config(self: &Rc<Self>, full: &cls_config::Config) {
        let config = &full.notifications;
        let motion = motion_ms(full);
        let old = self.config.replace(config.clone());
        if old == *config && self.motion_ms.replace(motion) == motion {
            return;
        }
        self.motion_ms.set(motion);
        // Popups are rebuilt for the new position and size; what they showed stays open.
        self.popups.clear();
        self.shown.borrow_mut().clear();
        self.center.close();
        match (old.enabled, config.enabled) {
            (false, true) => self.serve(),
            (true, false) => self.stop(),
            _ => {}
        }
        self.prune();
        self.changed();
    }

    pub fn config(&self) -> cls_config::Notifications {
        self.config.borrow().clone()
    }

    pub fn status(&self) -> Status {
        Status {
            count: self.notes.borrow().len(),
            dnd: self.dnd.get(),
            active: self.active.get(),
            enabled: self.config.borrow().enabled,
        }
    }

    /// Call `f` now and whenever the status changes, until it returns false.
    pub fn subscribe(&self, f: impl Fn(Status) -> bool + 'static) {
        if f(self.status()) {
            self.listeners.borrow_mut().push(Box::new(f));
        }
    }

    /// Open notifications, newest first.
    pub fn newest_first(&self) -> Vec<Rc<Note>> {
        self.notes.borrow().iter().rev().cloned().collect()
    }

    fn find(&self, id: u32) -> Option<Rc<Note>> {
        self.notes.borrow().iter().find(|n| n.id == id).cloned()
    }

    // ---- D-Bus -------------------------------------------------------------------------

    fn serve(self: &Rc<Self>) {
        if self.owner.borrow().is_some() {
            return;
        }
        let Some(connection) = self.app.dbus_connection() else {
            eprintln!("cls: notifications: no D-Bus session connection");
            return;
        };
        let node = gio::DBusNodeInfo::for_xml(XML).expect("valid introspection XML");
        let interface = node.lookup_interface(NAME).expect("interface in XML");
        let weak = Rc::downgrade(self);
        let registration = connection
            .register_object(PATH, &interface)
            .method_call(move |_, _, _, _, method, params, invocation| {
                if let Some(this) = weak.upgrade() {
                    this.handle(method, &params, invocation);
                }
            })
            .build();
        match registration {
            Ok(id) => *self.registration.borrow_mut() = Some(id),
            Err(e) => {
                eprintln!("cls: notifications: cannot register {PATH}: {e}");
                return;
            }
        }
        let (acquired, lost) = (Rc::downgrade(self), Rc::downgrade(self));
        // Without REPLACE: if mako, dunst or DMS runs, wait in line and take over when it quits.
        let owner = gio::bus_own_name_on_connection(
            &connection,
            NAME,
            gio::BusNameOwnerFlags::ALLOW_REPLACEMENT,
            move |_, _| {
                if let Some(this) = acquired.upgrade() {
                    this.active.set(true);
                    eprintln!("cls: notifications: serving {NAME}");
                    this.changed();
                }
            },
            move |_, _| {
                if let Some(this) = lost.upgrade() {
                    if this.active.replace(false) {
                        eprintln!("cls: notifications: another notification daemon took over");
                    } else {
                        eprintln!("cls: notifications: another notification daemon is running; CLS takes over when it exits");
                    }
                    this.changed();
                }
            },
        );
        *self.owner.borrow_mut() = Some(owner);
        *self.connection.borrow_mut() = Some(connection);
    }

    fn stop(&self) {
        if let Some(owner) = self.owner.borrow_mut().take() {
            gio::bus_unown_name(owner);
        }
        if let (Some(connection), Some(id)) = (self.connection.borrow().as_ref(), self.registration.borrow_mut().take()) {
            let _ = connection.unregister_object(id);
        }
        self.active.set(false);
    }

    fn handle(self: &Rc<Self>, method: &str, params: &glib::Variant, invocation: gio::DBusMethodInvocation) {
        match method {
            "GetCapabilities" => invocation.return_value(Some(&(CAPABILITIES.to_vec(),).to_variant())),
            "GetServerInformation" => invocation
                .return_value(Some(&("CLS", "Coasting Larp Shell", env!("CARGO_PKG_VERSION"), "1.2").to_variant())),
            "CloseNotification" => {
                if let Some((id,)) = params.get::<(u32,)>() {
                    self.close(id, Reason::Closed);
                }
                invocation.return_value(None);
            }
            "Notify" => {
                // glib unboxes the `v` hint values.
                type Args = (String, u32, String, String, String, Vec<String>, HashMap<String, glib::Variant>, i32);
                let Some((app, replaces, icon, summary, body, actions, hints, timeout)) = params.get::<Args>() else {
                    invocation.return_error(gio::DBusError::InvalidArgs, "bad Notify arguments");
                    return;
                };
                let note = Note::from_call(app, icon, summary, body, actions, &hints, timeout);
                let id = self.notify(note, replaces);
                invocation.return_value(Some(&(id,).to_variant()));
            }
            _ => invocation.return_error(gio::DBusError::UnknownMethod, &format!("no method {method}")),
        }
    }

    fn signal(&self, name: &str, args: glib::Variant) {
        if let Some(connection) = self.connection.borrow().as_ref() {
            if let Err(e) = connection.emit_signal(None, PATH, NAME, name, Some(&args)) {
                eprintln!("cls: notifications: {name} signal failed: {e}");
            }
        }
    }

    // ---- Lifecycle ---------------------------------------------------------------------

    fn notify(self: &Rc<Self>, mut note: Note, replaces: u32) -> u32 {
        let config = self.config();
        let (rule_mute, rule_allow_dnd) = apply_rule(&mut note, &config);
        let existing = match replaces {
            0 if !note.stack_tag.is_empty() => self
                .notes
                .borrow()
                .iter()
                .find(|n| n.stack_tag == note.stack_tag && n.app_name == note.app_name)
                .map(|n| n.id),
            0 => None,
            id => Some(id),
        };
        if existing.is_none() && config.suppress_duplicates {
            let shown = self.shown.borrow().clone();
            let duplicate = self.notes.borrow().iter().find(|n| shown.contains(&n.id) && n.same_content(&note)).map(|n| n.id);
            if let Some(id) = duplicate {
                self.popups.restart(id);
                return id;
            }
        }
        note.id = existing.unwrap_or_else(|| {
            let id = self.next_id.get();
            self.next_id.set(id.wrapping_add(1).max(1));
            id
        });
        if note.id >= self.next_id.get() {
            self.next_id.set(note.id.wrapping_add(1).max(1));
        }
        let note = Rc::new(note);
        {
            let mut notes = self.notes.borrow_mut();
            // A replacement (a download's progress, say) counts as the newest.
            notes.retain(|n| n.id != note.id);
            notes.push(note.clone());
        }
        let quiet = rule_mute
            || (self.dnd.get() && !rule_allow_dnd && !(config.dnd_allow_critical && note.urgency == Urgency::Critical));
        // While the history is open the notification shows up there instead.
        if !quiet && !self.center.is_open() && config.max_popups > 0 {
            self.show(&note, &config);
        } else if self.shown.borrow().contains(&note.id) {
            self.unshow(note.id);
        }
        if !self.shown.borrow().contains(&note.id) && !keeps(&note, &config) {
            // Nowhere to show it: it is over as soon as the app has its id.
            let (weak, id) = (Rc::downgrade(self), note.id);
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade() {
                    this.close(id, Reason::Expired);
                }
            });
        }
        self.prune();
        self.changed();
        note.id
    }

    fn show(self: &Rc<Self>, note: &Rc<Note>, config: &cls_config::Notifications) {
        if !self.shown.borrow().contains(&note.id) {
            self.shown.borrow_mut().push(note.id);
        }
        self.popups.show(self, note, config);
        loop {
            let oldest = {
                let shown = self.shown.borrow();
                (shown.len() > config.max_popups as usize).then(|| shown[0])
            };
            match oldest {
                Some(id) => self.popup_done(id),
                None => break,
            }
        }
    }

    fn unshow(&self, id: u32) {
        self.shown.borrow_mut().retain(|&i| i != id);
        self.popups.remove(id);
    }

    /// A popup timed out or made room: the notification moves to the history, or ends.
    fn popup_done(&self, id: u32) {
        self.unshow(id);
        let Some(note) = self.find(id) else { return };
        if keeps(&note, &self.config.borrow()) {
            self.prune();
            self.changed();
        } else {
            self.close(id, Reason::Expired);
        }
    }

    pub fn close(&self, id: u32, reason: Reason) {
        let removed = {
            let mut notes = self.notes.borrow_mut();
            let before = notes.len();
            notes.retain(|n| n.id != id);
            notes.len() != before
        };
        self.unshow(id);
        if removed {
            self.signal("NotificationClosed", (id, reason as u32).to_variant());
            self.changed();
        }
    }

    /// Dismiss every notification (the history's "Clear all").
    pub fn clear(&self) {
        let ids: Vec<u32> = self.notes.borrow().iter().map(|n| n.id).collect();
        for id in ids {
            self.close(id, Reason::Dismissed);
        }
    }

    /// Dismiss the newest popup, if any.
    pub fn dismiss_newest(&self) {
        let newest = self.shown.borrow().last().copied();
        if let Some(id) = newest {
            self.close(id, Reason::Dismissed);
        }
    }

    pub fn invoke(&self, id: u32, key: &str) {
        let Some(note) = self.find(id) else { return };
        self.signal("ActionInvoked", (id, key).to_variant());
        if key == "default" {
            focus_app(&note);
        }
        if note.resident {
            self.popup_done(id);
        } else {
            self.close(id, Reason::Dismissed);
        }
        self.center.close();
    }

    /// A click on the notification itself.
    pub fn click(&self, id: u32) {
        let Some(note) = self.find(id) else { return };
        if !self.config.borrow().click_runs_action {
            return;
        }
        if note.default_action {
            self.invoke(id, "default");
        } else {
            focus_app(&note);
            self.close(id, Reason::Dismissed);
            self.center.close();
        }
    }

    pub fn set_dnd(&self, on: bool) {
        if self.dnd.replace(on) != on {
            if on {
                // Popups already on screen go to the history, like ones that arrive now.
                let shown = self.shown.borrow().clone();
                for id in shown {
                    let critical = self.find(id).is_some_and(|n| n.urgency == Urgency::Critical);
                    if !(critical && self.config.borrow().dnd_allow_critical) {
                        self.popup_done(id);
                    }
                }
            }
            self.changed();
        }
    }

    pub fn dnd(&self) -> bool {
        self.dnd.get()
    }

    /// Open or close the history on `monitor` (the focused one when None).
    pub fn toggle_center(self: &Rc<Self>, monitor: Option<&str>) {
        if self.center.is_open() {
            self.center.close();
        } else {
            self.open_center(monitor);
        }
    }

    pub fn open_center(self: &Rc<Self>, monitor: Option<&str>) {
        if self.center.is_open() {
            return;
        }
        // Popups would sit under the panel; what they show is in the list. They go at once:
        // a popup window unmapping after the panel maps makes Hyprland move the keyboard
        // focus, which would close the panel again.
        self.popups.clear();
        let shown = std::mem::take(&mut *self.shown.borrow_mut());
        for id in shown {
            self.popup_done(id);
        }
        self.center.open(self, monitor);
    }

    pub fn close_center(&self) {
        self.center.close();
    }

    /// Drop history entries past the age and count limits.
    fn prune(&self) {
        let config = self.config.borrow().clone();
        let now = model::now();
        let shown = self.shown.borrow().clone();
        let history: Vec<Rc<Note>> = self.notes.borrow().iter().filter(|n| !shown.contains(&n.id)).cloned().collect();
        let max_age = u64::from(config.history_days) * 86_400;
        let limit = if config.history { config.history_max as usize } else { 0 };
        let excess = history.len().saturating_sub(limit);
        let drop: Vec<u32> = history
            .iter()
            .enumerate()
            .filter(|(i, n)| *i < excess || (max_age > 0 && now.saturating_sub(n.time) > max_age))
            .map(|(_, n)| n.id)
            .collect();
        for id in drop {
            self.close(id, Reason::Expired);
        }
    }

    /// Tell the bell and the history panel, and save soon.
    fn changed(&self) {
        let status = self.status();
        // Listeners may subscribe or change things while they run.
        let listeners = std::mem::take(&mut *self.listeners.borrow_mut());
        let mut kept: Vec<Listener> = listeners.into_iter().filter(|f| f(status)).collect();
        let mut current = self.listeners.borrow_mut();
        kept.append(&mut current);
        *current = kept;
        drop(current);
        if let Some(this) = self.this.upgrade() {
            self.center.queue_refresh(&this);
        }
        self.schedule_save();
    }

    fn schedule_save(&self) {
        if self.save_pending.replace(true) {
            return;
        }
        let weak = self.this.clone();
        glib::timeout_add_local_once(SAVE_DELAY, move || {
            if let Some(this) = weak.upgrade() {
                this.save_now();
            }
        });
    }

    /// Write the history and Do Not Disturb to the state directory.
    pub fn save_now(&self) {
        self.save_pending.set(false);
        let config = self.config.borrow();
        let notes = self.notes.borrow();
        let saved = SavedRef { dnd: self.dnd.get(), history: notes.iter().filter(|n| keeps(n, &config)).map(|n| &**n).collect() };
        let path = saved_path();
        let tmp = path.with_extension("toml.tmp");
        let result = toml::to_string(&saved)
            .map_err(std::io::Error::other)
            .and_then(|text| {
                std::fs::create_dir_all(path.parent().expect("state dir has a parent"))?;
                std::fs::write(&tmp, text)?;
                std::fs::rename(&tmp, &path)
            });
        if let Err(e) = result {
            eprintln!("cls: saving notifications to {} failed: {e}", path.display());
        }
    }
}

fn motion_ms(config: &cls_config::Config) -> u32 {
    if config.theme.reduce_motion { 0 } else { config.theme.animation_ms.min(1000) }
}

/// Apply the first matching per-app rule to `note`. Returns `(mute_popup, allow_in_dnd)`.
pub(crate) fn apply_rule(note: &mut Note, config: &cls_config::Notifications) -> (bool, bool) {
    let Some(rule) = config.matching_rule(&note.app_name, &note.desktop_entry, &note.summary) else {
        return (false, false);
    };
    match rule.urgency.trim() {
        "low" => note.urgency = Urgency::Low,
        "normal" => note.urgency = Urgency::Normal,
        "critical" => note.urgency = Urgency::Critical,
        _ => {}
    }
    if rule.hide_from_history {
        note.transient = true;
    }
    (rule.mute, rule.allow_in_dnd)
}

/// Whether a notification goes to the history once its popup is done.
fn keeps(note: &Note, config: &cls_config::Notifications) -> bool {
    config.history && config.history_max > 0 && !note.transient
}

/// Whether a window class belongs to the app that sent `note`.
fn class_matches(note: &Note, class: &str) -> bool {
    let class = class.to_lowercase();
    if class.is_empty() {
        return false;
    }
    [note.desktop_entry.as_str(), note.app_name.as_str()]
        .iter()
        .filter(|k| !k.is_empty())
        .map(|k| k.to_lowercase().trim_end_matches(".desktop").to_owned())
        .any(|k| k == class || k.rsplit('.').next() == Some(class.as_str()) || class.rsplit('.').next() == Some(k.as_str()))
}

/// Bring the app's most recently used window to the front.
fn focus_app(note: &Note) {
    let Ok(clients) = cls_hypr::clients() else { return };
    let Some(client) = clients
        .iter()
        .filter(|c| c.mapped && class_matches(note, &c.class))
        .min_by_key(|c| if c.focus_history_id < 0 { i64::MAX } else { c.focus_history_id })
    else {
        return;
    };
    let lua = crate::switcher::activate_lua(&client.address, true);
    if let Err(e) = cls_hypr::eval(&lua) {
        eprintln!("cls: notifications: focusing {} failed: {e}", client.class);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_matched_to_window_classes() {
        let note = |desktop_entry: &str, app_name: &str| Note {
            desktop_entry: desktop_entry.into(),
            app_name: app_name.into(),
            ..Note::default()
        };
        assert!(class_matches(&note("org.mozilla.firefox", "Firefox"), "firefox"));
        assert!(class_matches(&note("", "discord"), "discord"));
        assert!(class_matches(&note("vesktop.desktop", ""), "vesktop"));
        assert!(class_matches(&note("", "Thunderbird"), "org.mozilla.Thunderbird"));
        assert!(!class_matches(&note("", "notify-send"), "kitty"));
        assert!(!class_matches(&note("", ""), ""));
    }

    #[test]
    fn history_round_trips() {
        let note = Note {
            id: 7,
            app_name: "x".into(),
            actions: vec![("a".into(), "A".into())],
            progress: Some(5),
            ..Note::default()
        };
        let text = toml::to_string(&SavedRef { dnd: true, history: vec![&note, &Note::default()] }).unwrap();
        let back: Saved = toml::from_str(&text).unwrap();
        assert!(back.dnd);
        assert_eq!(back.history[0], note);
        assert_eq!(back.history.len(), 2);
    }

    #[test]
    fn per_app_rules_apply_mute_transient_dnd_and_urgency() {
        let mut cfg = cls_config::Notifications::default();
        cfg.rules.push(cls_config::NotificationRule {
            app: "*discord*".into(),
            summary: String::new(),
            mute: true,
            hide_from_history: true,
            allow_in_dnd: false,
            urgency: "low".into(),
        });
        cfg.rules.push(cls_config::NotificationRule {
            app: "Calendar".into(),
            summary: "*meeting*".into(),
            mute: false,
            hide_from_history: false,
            allow_in_dnd: true,
            urgency: "critical".into(),
        });

        let mut n1 = Note { app_name: "Discord".into(), urgency: Urgency::Normal, ..Note::default() };
        assert_eq!(apply_rule(&mut n1, &cfg), (true, false));
        assert!(n1.transient);
        assert_eq!(n1.urgency, Urgency::Low);

        let mut n2 = Note { app_name: "Calendar".into(), summary: "Team meeting".into(), ..Note::default() };
        assert_eq!(apply_rule(&mut n2, &cfg), (false, true));
        assert!(!n2.transient);
        assert_eq!(n2.urgency, Urgency::Critical);
    }
}
