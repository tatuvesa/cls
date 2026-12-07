//! The dash's media page: album art, the track, a seek bar and the transport buttons of the
//! current MPRIS player, plus a switch between players when there are several.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};

use crate::services::mpris::{self, Media, Playback, Player};

/// Seconds Left/Right jump.
const SEEK_STEP: i64 = 5_000_000;

pub struct Page {
    this: std::rc::Weak<Page>,
    root: gtk::Stack,
    art: gtk::Picture,
    art_stack: gtk::Stack,
    title: gtk::Label,
    artist: gtk::Label,
    album: gtk::Label,
    source: gtk::Label,
    players: gtk::Box,
    seek: gtk::Scale,
    position_label: gtk::Label,
    length_label: gtk::Label,
    shuffle: gtk::ToggleButton,
    prev: gtk::Button,
    play: gtk::Button,
    next: gtk::Button,
    repeat: gtk::Button,
    art_size: i32,
    current: RefCell<Option<Player>>,
    art_url: RefCell<String>,
    position: Cell<i64>,
    poll: RefCell<Option<glib::SourceId>>,
    player_count: Cell<usize>,
    /// Set while we change the switches, so their handlers stay quiet.
    updating: Cell<bool>,
}

impl Page {
    pub fn new(size: (i32, i32)) -> Rc<Self> {
        let art_size = (size.1 - 40).min(size.0 * 2 / 5).clamp(120, 420);

        let art = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        // Sized by the box under it, not by the picture's pixels.
        let art_frame = gtk::Overlay::builder().child(&gtk::Box::builder().width_request(art_size).height_request(art_size).build()).build();
        art_frame.add_overlay(&art);
        let placeholder = gtk::Image::builder().icon_name("audio-x-generic-symbolic").pixel_size(art_size / 3).css_classes(["dash-art-placeholder"]).build();
        let art_stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .width_request(art_size)
            .height_request(art_size)
            .valign(gtk::Align::Center)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["dash-art"])
            .build();
        art_stack.add_named(&placeholder, Some("none"));
        art_stack.add_named(&art_frame, Some("art"));

        let label = |class: &str| {
            gtk::Label::builder().css_classes([class]).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).build()
        };
        let source = gtk::Label::builder().css_classes(["dash-media-source"]).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let title = label("dash-media-title");
        let artist = label("dash-media-artist");
        let album = label("flyout-muted");

        let seek = gtk::Scale::builder().orientation(gtk::Orientation::Horizontal).hexpand(true).css_classes(["dash-seek"]).focusable(false).build();
        seek.set_range(0.0, 1.0);
        let position_label = gtk::Label::builder().css_classes(["dash-time"]).build();
        let length_label = gtk::Label::builder().css_classes(["dash-time"]).build();
        let seek_row = gtk::Box::builder().spacing(8).build();
        seek_row.append(&position_label);
        seek_row.append(&seek);
        seek_row.append(&length_label);

        let button = |icon: &str, tooltip: &str| {
            gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["flyout-icon-btn", "dash-transport"]).focusable(false).build()
        };
        let shuffle = gtk::ToggleButton::builder()
            .icon_name("media-playlist-shuffle-symbolic")
            .tooltip_text("Shuffle")
            .css_classes(["flyout-icon-btn", "dash-transport"])
            .focusable(false)
            .build();
        let prev = button("media-skip-backward-symbolic", "Previous");
        let play = button("media-playback-start-symbolic", "Play or pause (Space)");
        play.add_css_class("primary");
        play.add_css_class("dash-play");
        let next = button("media-skip-forward-symbolic", "Next");
        let repeat = button("media-playlist-repeat-symbolic", "Repeat");
        let transport = gtk::Box::builder().spacing(10).halign(gtk::Align::Center).css_classes(["dash-transport-row"]).build();
        for b in [shuffle.upcast_ref::<gtk::Widget>(), prev.upcast_ref(), play.upcast_ref(), next.upcast_ref(), repeat.upcast_ref()] {
            transport.append(b);
        }

        let players = gtk::Box::builder().spacing(6).css_classes(["dash-players"]).build();

        let info = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).hexpand(true).valign(gtk::Align::Center).build();
        info.append(&source);
        info.append(&title);
        info.append(&artist);
        info.append(&album);
        let spacer = gtk::Box::builder().height_request(12).build();
        info.append(&spacer);
        info.append(&seek_row);
        info.append(&transport);
        info.append(&players);

        let content = gtk::Box::builder().spacing(24).valign(gtk::Align::Center).vexpand(true).css_classes(["dash-media"]).build();
        content.append(&art_stack);
        content.append(&info);

        let empty = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .css_classes(["dash-media-empty"])
            .build();
        empty.append(&gtk::Image::builder().icon_name("multimedia-player-symbolic").pixel_size(56).build());
        empty.append(&gtk::Label::builder().label("Nothing playing").css_classes(["flyout-title"]).build());
        empty.append(&gtk::Label::builder().label("Start music or a video in any app that supports MPRIS.").css_classes(["flyout-muted"]).build());

        let root = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        root.add_named(&empty, Some("empty"));
        root.add_named(&content, Some("player"));

        let page = Rc::new_cyclic(|this| Page {
            this: this.clone(),
            root,
            art,
            art_stack,
            title,
            artist,
            album,
            source,
            players,
            seek,
            position_label,
            length_label,
            shuffle,
            prev,
            play,
            next,
            repeat,
            art_size,
            current: RefCell::new(None),
            art_url: RefCell::new(String::new()),
            position: Cell::new(0),
            poll: RefCell::new(None),
            player_count: Cell::new(0),
            updating: Cell::new(false),
        });

        let svc = mpris::get();
        page.prev.connect_clicked(|_| mpris::get().previous());
        page.next.connect_clicked(|_| mpris::get().next());
        page.play.connect_clicked(|_| mpris::get().play_pause());
        let weak = Rc::downgrade(&page);
        page.shuffle.connect_toggled(move |b| {
            if let Some(page) = weak.upgrade()
                && !page.updating.get()
            {
                mpris::get().set_shuffle(b.is_active());
            }
        });
        let weak = Rc::downgrade(&page);
        page.repeat.connect_clicked(move |_| {
            let Some(page) = weak.upgrade() else { return };
            let now = page.current.borrow().as_ref().and_then(|p| p.loop_status.clone()).unwrap_or_default();
            mpris::get().set_loop(match now.as_str() {
                "None" => "Playlist",
                "Playlist" => "Track",
                _ => "None",
            });
        });
        // Only the user dragging or clicking moves the player; our own updates do not.
        let weak = Rc::downgrade(&page);
        page.seek.connect_change_value(move |_, _, value| {
            if let Some(page) = weak.upgrade() {
                let us = value as i64;
                page.show_position(us);
                mpris::get().set_position(us);
            }
            glib::Propagation::Proceed
        });

        let weak = Rc::downgrade(&page);
        svc.subscribe(move |media| {
            let Some(page) = weak.upgrade() else { return false };
            page.update(media);
            true
        });
        page
    }

    pub fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    pub fn focus(&self) {
        self.root.grab_focus();
    }

    /// Ask where the track is once a second, while the page is shown.
    pub fn set_active(&self, active: bool) {
        if let Some(source) = self.poll.borrow_mut().take() {
            source.remove();
        }
        if !active {
            return;
        }
        self.refresh_position();
        let weak = self.this.clone();
        let source = glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(page) = weak.upgrade() else { return glib::ControlFlow::Break };
            page.refresh_position();
            glib::ControlFlow::Continue
        });
        *self.poll.borrow_mut() = Some(source);
    }

    fn refresh_position(&self) {
        let seekable = self.current.borrow().as_ref().is_some_and(|p| p.length > 0);
        if !seekable {
            return;
        }
        let weak = self.this.clone();
        mpris::get().position(move |position| {
            if let (Some(page), Some(position)) = (weak.upgrade(), position) {
                page.show_position(position);
            }
        });
    }

    fn show_position(&self, us: i64) {
        self.position.set(us);
        self.seek.set_value(us as f64);
        self.position_label.set_label(&super::clock(us));
    }

    fn update(&self, media: &Media) {
        let Some(player) = media.current.clone() else {
            self.root.set_visible_child_name("empty");
            *self.current.borrow_mut() = None;
            return;
        };
        self.root.set_visible_child_name("player");
        let new_track = self.current.borrow().as_ref().is_none_or(|p| p.track_id != player.track_id || p.bus != player.bus);
        self.updating.set(true);

        self.source.set_label(&player.identity);
        self.title.set_label(if player.title.is_empty() { &player.identity } else { &player.title });
        self.artist.set_label(&player.artist);
        self.artist.set_visible(!player.artist.is_empty());
        self.album.set_label(&player.album);
        self.album.set_visible(!player.album.is_empty());

        let playing = player.playback == Playback::Playing;
        self.play.set_icon_name(if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
        self.prev.set_sensitive(player.can_previous);
        self.next.set_sensitive(player.can_next);

        self.shuffle.set_visible(player.shuffle.is_some());
        self.shuffle.set_active(player.shuffle == Some(true));
        self.repeat.set_visible(player.loop_status.is_some());
        let (icon, tip, on) = match player.loop_status.as_deref() {
            Some("Track") => ("media-playlist-repeat-song-symbolic", "Repeating this track", true),
            Some("Playlist") => ("media-playlist-repeat-symbolic", "Repeating the playlist", true),
            _ => ("media-playlist-repeat-symbolic", "Repeat off", false),
        };
        self.repeat.set_icon_name(icon);
        self.repeat.set_tooltip_text(Some(tip));
        if on {
            self.repeat.add_css_class("on");
        } else {
            self.repeat.remove_css_class("on");
        }

        let length = player.length.max(0);
        let seekable = length > 0;
        self.seek.set_visible(seekable);
        self.position_label.set_visible(seekable);
        self.length_label.set_visible(seekable);
        self.seek.set_sensitive(player.can_seek && !player.track_id.is_empty());
        if seekable {
            self.seek.set_range(0.0, length as f64);
            self.length_label.set_label(&super::clock(length));
            if new_track {
                self.show_position(0);
            }
        }
        self.updating.set(false);

        if *self.art_url.borrow() != player.art_url {
            self.load_art(&player.art_url);
        }
        *self.current.borrow_mut() = Some(player);
        if new_track || self.player_count.replace(media.players) != media.players {
            self.fill_players();
        }
        if new_track {
            self.refresh_position();
        }
    }

    /// Chips to switch between players, when there are several.
    fn fill_players(&self) {
        while let Some(child) = self.players.first_child() {
            self.players.remove(&child);
        }
        let players = mpris::get().players();
        if players.len() < 2 {
            return;
        }
        let current = self.current.borrow().as_ref().map(|p| p.bus.clone());
        for player in players {
            let chip = gtk::Button::builder().label(&player.identity).css_classes(["dash-player-chip"]).focusable(false).build();
            if Some(&player.bus) == current.as_ref() {
                chip.add_css_class("active");
            }
            let bus = player.bus.clone();
            chip.connect_clicked(move |_| mpris::get().select(&bus));
            self.players.append(&chip);
        }
    }

    fn load_art(&self, url: &str) {
        *self.art_url.borrow_mut() = url.to_owned();
        if url.is_empty() {
            self.art.set_paintable(None::<&gdk::Paintable>);
            self.art_stack.set_visible_child_name("none");
            return;
        }
        let weak = self.this.clone();
        let url = url.to_owned();
        let size = self.art_size * 2;
        glib::spawn_future_local(async move {
            let file = gio::File::for_uri(&url);
            let texture = match file.path() {
                // Local art: decode at the shown size in a worker thread.
                Some(path) => gio::spawn_blocking(move || {
                    Pixbuf::from_file_at_scale(&path, size, size, true).ok().map(|p| gdk::Texture::for_pixbuf(&p))
                })
                .await
                .ok()
                .flatten(),
                // Remote art (streaming services) through GIO; needs gvfs for http.
                None => match file.load_bytes_future().await {
                    Ok((bytes, _)) => gdk::Texture::from_bytes(&bytes).ok(),
                    Err(_) => None,
                },
            };
            let Some(page) = weak.upgrade() else { return };
            // A newer track may have come meanwhile.
            if *page.art_url.borrow() != url {
                return;
            }
            match texture {
                Some(texture) => {
                    page.art.set_paintable(Some(&texture));
                    page.art_stack.set_visible_child_name("art");
                }
                None => page.art_stack.set_visible_child_name("none"),
            }
        });
    }

    /// Jump from where we last saw the track; shown at once, so presses add up.
    fn seek_by(&self, delta: i64) {
        let Some(length) = self.current.borrow().as_ref().filter(|p| p.can_seek && p.length > 0).map(|p| p.length) else { return };
        let to = (self.position.get() + delta).clamp(0, length);
        self.show_position(to);
        mpris::get().set_position(to);
    }

    /// Keys for this page; true when used.
    pub fn key(&self, key: gdk::Key, _state: gdk::ModifierType) -> bool {
        let svc = mpris::get();
        match key {
            gdk::Key::space | gdk::Key::k => svc.play_pause(),
            gdk::Key::n => svc.next(),
            gdk::Key::p => svc.previous(),
            gdk::Key::Right | gdk::Key::l => self.seek_by(SEEK_STEP),
            gdk::Key::Left | gdk::Key::j => self.seek_by(-SEEK_STEP),
            _ => return false,
        }
        if matches!(key, gdk::Key::Right | gdk::Key::Left | gdk::Key::l | gdk::Key::j) {
            let weak = self.this.clone();
            glib::timeout_add_local_once(Duration::from_millis(120), move || {
                if let Some(page) = weak.upgrade() {
                    page.refresh_position();
                }
            });
        }
        true
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        if let Some(source) = self.poll.borrow_mut().take() {
            source.remove();
        }
    }
}
