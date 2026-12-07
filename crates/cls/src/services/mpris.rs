//! Media players (MPRIS) on the session bus. The "current" player is the one that most
//! recently started playing; if nothing plays, the one that played last.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::{Listeners, Props, prop};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Paused,
    #[default]
    Stopped,
}

/// What the widgets show about the current player.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Player {
    /// Bus name, e.g. org.mpris.MediaPlayer2.spotify.
    pub bus: String,
    /// "Spotify", "Firefox", ...
    pub identity: String,
    /// Desktop file id without ".desktop", for the icon.
    pub desktop_entry: String,
    pub title: String,
    pub artist: String,
    pub playback: Playback,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_raise: bool,
    pub album: String,
    /// `file://` or `https://` picture of the album or track.
    pub art_url: String,
    /// Track length in microseconds; 0 when the player does not say.
    pub length: i64,
    /// Object path naming the track, needed to seek.
    pub track_id: String,
    pub can_seek: bool,
    /// None when the player does not support it.
    pub shuffle: Option<bool>,
    /// "None", "Track" or "Playlist"; None when not supported.
    pub loop_status: Option<String>,
}

impl Player {
    /// "Artist — Title", or whichever of them is known.
    pub fn label(&self) -> String {
        match (self.artist.trim(), self.title.trim()) {
            ("", "") => self.identity.clone(),
            ("", title) => title.to_owned(),
            (artist, "") => artist.to_owned(),
            (artist, title) => format!("{artist} — {title}"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Media {
    pub current: Option<Player>,
    /// How many players exist (right-click switches between them).
    pub players: usize,
}

struct Entry {
    player: Player,
    /// When it last started playing (a counter); orders the players.
    last_played: u64,
    _props: gio::SignalSubscription,
}

pub struct Service {
    this: Weak<Service>,
    conn: RefCell<Option<gio::DBusConnection>>,
    entries: RefCell<Vec<Entry>>,
    clock: Cell<u64>,
    /// Picked by right-click; current until another player starts playing.
    pinned: RefCell<Option<String>>,
    /// Paused players count as current.
    show_paused: Cell<bool>,
    state: RefCell<Media>,
    listeners: Listeners<Media>,
    _owners: RefCell<Option<gio::SignalSubscription>>,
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
            entries: RefCell::default(),
            clock: Cell::new(0),
            pinned: RefCell::default(),
            show_paused: Cell::new(true),
            state: RefCell::default(),
            listeners: Listeners::default(),
            _owners: RefCell::default(),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::Session, move |conn| {
            let Some(s) = weak.upgrade() else { return };
            *s.conn.borrow_mut() = Some(conn.clone());
            // Players appearing and leaving.
            let w = weak.clone();
            let owners = conn.subscribe_to_signal(
                Some("org.freedesktop.DBus"),
                Some("org.freedesktop.DBus"),
                Some("NameOwnerChanged"),
                Some("/org/freedesktop/DBus"),
                Some("org.mpris.MediaPlayer2"),
                gio::DBusSignalFlags::MATCH_ARG0_NAMESPACE,
                move |signal| {
                    let Some((name, _old, new)) = signal.parameters.get::<(String, String, String)>() else { return };
                    if let Some(s) = w.upgrade() {
                        s.remove(&name);
                        if !new.is_empty() {
                            s.add(&name);
                        }
                    }
                },
            );
            *s._owners.borrow_mut() = Some(owners);
            let w = weak.clone();
            conn.call(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "ListNames",
                None,
                Some(glib::VariantTy::new("(as)").expect("valid type")),
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
                move |reply| {
                    let names = reply.ok().and_then(|v| v.get::<(Vec<String>,)>()).map(|(n,)| n).unwrap_or_default();
                    if let Some(s) = w.upgrade() {
                        for name in names.iter().filter(|n| n.starts_with(PREFIX)) {
                            s.add(name);
                        }
                    }
                },
            );
        });
        service
    }

    pub fn subscribe(&self, f: impl Fn(&Media) -> bool + 'static) {
        let current = self.state.borrow().clone();
        self.listeners.add(&current, f);
    }

    pub fn set_show_paused(&self, show: bool) {
        if self.show_paused.replace(show) != show {
            self.changed();
        }
    }

    fn add(&self, name: &str) {
        // playerctld mirrors other players; showing it too would list them twice.
        if !name.starts_with(PREFIX) || name.starts_with("org.mpris.MediaPlayer2.playerctld") {
            return;
        }
        let Some(conn) = self.conn.borrow().clone() else { return };
        if self.entries.borrow().iter().any(|e| e.player.bus == name) {
            return;
        }
        let weak = self.this.clone();
        let bus = name.to_owned();
        let props = super::on_props_changed(&conn, name, PATH, PLAYER_IFACE, move |changed, invalidated| {
            if let Some(s) = weak.upgrade() {
                s.apply(&bus, &changed);
                // Some players invalidate instead of sending values.
                if !invalidated.is_empty() {
                    s.reload(&bus);
                }
            }
        });
        let player = Player { bus: name.to_owned(), identity: name[PREFIX.len()..].to_owned(), ..Player::default() };
        self.entries.borrow_mut().push(Entry { player, last_played: 0, _props: props });
        let weak = self.this.clone();
        let bus = name.to_owned();
        super::get_all(&conn, name, PATH, ROOT_IFACE, move |props| {
            let Some(s) = weak.upgrade() else { return };
            s.edit(&bus, |p| {
                if let Some(identity) = prop::<String>(&props, "Identity").filter(|i| !i.is_empty()) {
                    p.identity = identity;
                }
                p.desktop_entry = prop::<String>(&props, "DesktopEntry").unwrap_or_default();
                p.can_raise = prop::<bool>(&props, "CanRaise").unwrap_or(false);
            });
        });
        self.reload(name);
    }

    fn reload(&self, bus: &str) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        let weak = self.this.clone();
        let b = bus.to_owned();
        super::get_all(&conn, bus, PATH, PLAYER_IFACE, move |props| {
            if let Some(s) = weak.upgrade() {
                s.apply(&b, &props);
            }
        });
    }

    fn remove(&self, name: &str) {
        let before = self.entries.borrow().len();
        self.entries.borrow_mut().retain(|e| e.player.bus != name);
        if self.entries.borrow().len() != before {
            self.changed();
        }
    }

    fn apply(&self, bus: &str, props: &Props) {
        let started = self.edit(bus, |p| {
            let was = p.playback;
            if let Some(status) = prop::<String>(props, "PlaybackStatus") {
                p.playback = match status.as_str() {
                    "Playing" => Playback::Playing,
                    "Paused" => Playback::Paused,
                    _ => Playback::Stopped,
                };
            }
            if let Some(meta) = prop::<Props>(props, "Metadata") {
                p.title = prop::<String>(&meta, "xesam:title").unwrap_or_default();
                p.artist = prop::<Vec<String>>(&meta, "xesam:artist")
                    .map(|a| a.join(", "))
                    .or_else(|| prop::<String>(&meta, "xesam:artist"))
                    .unwrap_or_default();
                p.album = prop::<String>(&meta, "xesam:album").unwrap_or_default();
                p.art_url = prop::<String>(&meta, "mpris:artUrl").unwrap_or_default();
                p.length = meta.get("mpris:length").and_then(as_i64).unwrap_or(0);
                p.track_id = prop::<glib::variant::ObjectPath>(&meta, "mpris:trackid")
                    .map(|o| o.as_str().to_owned())
                    .or_else(|| prop::<String>(&meta, "mpris:trackid"))
                    .unwrap_or_default();
            }
            if let Some(v) = prop::<bool>(props, "CanSeek") {
                p.can_seek = v;
            }
            if let Some(v) = prop::<bool>(props, "Shuffle") {
                p.shuffle = Some(v);
            }
            if let Some(v) = prop::<String>(props, "LoopStatus") {
                p.loop_status = Some(v);
            }
            if let Some(v) = prop::<bool>(props, "CanGoNext") {
                p.can_next = v;
            }
            if let Some(v) = prop::<bool>(props, "CanGoPrevious") {
                p.can_previous = v;
            }
            was != Playback::Playing && p.playback == Playback::Playing
        });
        if started == Some(true) {
            self.bump(bus);
            self.pinned.borrow_mut().take();
        }
        self.changed();
    }

    /// Change one player; returns what `f` returned, or None if there is no such player.
    fn edit<R>(&self, bus: &str, f: impl FnOnce(&mut Player) -> R) -> Option<R> {
        let r = self.entries.borrow_mut().iter_mut().find(|e| e.player.bus == bus).map(|e| f(&mut e.player));
        if r.is_some() {
            self.changed();
        }
        r
    }

    fn bump(&self, bus: &str) {
        let now = self.clock.get() + 1;
        self.clock.set(now);
        if let Some(e) = self.entries.borrow_mut().iter_mut().find(|e| e.player.bus == bus) {
            e.last_played = now;
        }
    }

    fn current(&self) -> Option<Player> {
        let entries = self.entries.borrow();
        let pinned = self.pinned.borrow();
        if let Some(e) = entries.iter().find(|e| Some(&e.player.bus) == pinned.as_ref()) {
            if e.player.playback != Playback::Stopped {
                return Some(e.player.clone());
            }
        }
        let best = |playback: Playback| {
            entries.iter().filter(|e| e.player.playback == playback).max_by_key(|e| e.last_played).map(|e| e.player.clone())
        };
        best(Playback::Playing).or_else(|| if self.show_paused.get() { best(Playback::Paused) } else { None })
    }

    fn changed(&self) {
        let media = Media { current: self.current(), players: self.entries.borrow().len() };
        if *self.state.borrow() != media {
            *self.state.borrow_mut() = media.clone();
            self.listeners.emit(&media);
        }
    }

    /// Call a Player method (PlayPause, Next, Stop, ...) on the current player.
    pub fn command(&self, method: &str) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        let Some(current) = self.state.borrow().current.clone() else { return };
        super::call(&conn, &current.bus, PATH, PLAYER_IFACE, method, None);
    }

    pub fn play_pause(&self) {
        self.command("PlayPause");
    }

    pub fn next(&self) {
        self.command("Next");
    }

    pub fn previous(&self) {
        self.command("Previous");
    }

    /// Bring the current player's window up (if it supports that).
    pub fn raise(&self) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        let Some(current) = self.state.borrow().current.clone() else { return };
        super::call(&conn, &current.bus, PATH, ROOT_IFACE, "Raise", None);
    }

    /// Every player, the one shown first.
    pub fn players(&self) -> Vec<Player> {
        let current = self.state.borrow().current.as_ref().map(|p| p.bus.clone());
        let mut players: Vec<Player> = self.entries.borrow().iter().map(|e| e.player.clone()).collect();
        players.sort_by_key(|p| Some(&p.bus) != current.as_ref());
        players
    }

    /// Show this player (until another one starts playing).
    pub fn select(&self, bus: &str) {
        *self.pinned.borrow_mut() = Some(bus.to_owned());
        self.changed();
    }

    /// Where the current player is in its track, in microseconds. Players do not announce
    /// this as it moves, so it is asked for.
    pub fn position(&self, f: impl FnOnce(Option<i64>) + 'static) {
        let conn = self.conn.borrow().clone();
        let current = self.state.borrow().current.clone();
        let (Some(conn), Some(current)) = (conn, current) else {
            f(None);
            return;
        };
        conn.call(
            Some(&current.bus),
            PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(PLAYER_IFACE, "Position").to_variant()),
            Some(glib::VariantTy::new("(v)").expect("valid type")),
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
            move |reply| f(reply.ok().and_then(|v| v.child_value(0).as_variant()).as_ref().and_then(as_i64)),
        );
    }

    /// Jump to a point in the current track (microseconds).
    pub fn set_position(&self, position: i64) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        let Some(current) = self.state.borrow().current.clone() else { return };
        let Ok(track) = glib::variant::ObjectPath::try_from(current.track_id.clone()) else { return };
        super::call(&conn, &current.bus, PATH, PLAYER_IFACE, "SetPosition", Some((track, position.max(0)).to_variant()));
    }

    pub fn set_shuffle(&self, on: bool) {
        self.set_prop("Shuffle", on.to_variant());
    }

    /// "None", "Track" or "Playlist".
    pub fn set_loop(&self, status: &str) {
        self.set_prop("LoopStatus", status.to_variant());
    }

    fn set_prop(&self, name: &str, value: glib::Variant) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        let Some(current) = self.state.borrow().current.clone() else { return };
        super::call(
            &conn,
            &current.bus,
            PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some((PLAYER_IFACE, name, value).to_variant()),
        );
    }

    /// Show the next player (paused or playing) instead.
    pub fn cycle(&self) {
        let current = self.state.borrow().current.as_ref().map(|p| p.bus.clone());
        let next = {
            let entries = self.entries.borrow();
            let candidates: Vec<&Entry> =
                entries.iter().filter(|e| e.player.playback != Playback::Stopped).collect();
            if candidates.len() < 2 {
                return;
            }
            let i = candidates.iter().position(|e| Some(&e.player.bus) == current.as_ref()).unwrap_or(0);
            candidates[(i + 1) % candidates.len()].player.bus.clone()
        };
        *self.pinned.borrow_mut() = Some(next);
        self.changed();
    }
}

/// MPRIS times are `x`, but some players send `t` or `i`.
fn as_i64(v: &glib::Variant) -> Option<i64> {
    v.get::<i64>()
        .or_else(|| v.get::<u64>().map(|u| u.min(i64::MAX as u64) as i64))
        .or_else(|| v.get::<i32>().map(i64::from))
        .or_else(|| v.get::<f64>().map(|f| f as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_use_what_is_known() {
        let p = Player { identity: "Spotify".into(), ..Player::default() };
        assert_eq!(p.label(), "Spotify");
        let p = Player { title: "Song".into(), ..p };
        assert_eq!(p.label(), "Song");
        let p = Player { artist: "Band".into(), ..p };
        assert_eq!(p.label(), "Band — Song");
    }
}
