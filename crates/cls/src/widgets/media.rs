//! What is playing (MPRIS). Click the title to play or pause, middle-click to bring the
//! player up, right-click to switch between players. Hidden when nothing plays.

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::prelude::*;

use crate::services::mpris::{self, Playback, Player};

use super::{BarContext, Widget};

pub struct Media {
    root: gtk::Box,
}

impl Media {
    pub fn new(ctx: &BarContext) -> Self {
        let options = ctx.config.widgets.media.clone();
        let service = mpris::get();
        service.set_show_paused(options.show_paused);
        let root = gtk::Box::builder()
            .orientation(ctx.orientation())
            .spacing(2)
            .css_classes(["media"])
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        let size = ctx.icon_size(16.0);
        let control = |icon: &str, tooltip: &str, run: fn(&mpris::Service)| {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(size);
            let button = gtk::Button::builder()
                .child(&image)
                .css_classes(["bar-button", "media-control"])
                .focusable(false)
                .tooltip_text(tooltip)
                .valign(gtk::Align::Center)
                .build();
            let s = Rc::downgrade(&service);
            button.connect_clicked(move |_| {
                if let Some(s) = s.upgrade() {
                    run(&s);
                }
            });
            (button, image)
        };

        // The title (with the player's icon); on vertical bars just a play/pause button.
        let icon = gtk::Image::new();
        icon.set_pixel_size(size);
        let title = gtk::Label::builder()
            .css_classes(["media-title"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(options.max_chars.clamp(5, 200) as i32)
            .single_line_mode(true)
            .build();
        let title_box = gtk::Box::builder().spacing(6).build();
        title_box.append(&icon);
        if !ctx.vertical {
            title_box.append(&title);
        }
        let title_button = gtk::Button::builder()
            .child(&title_box)
            .css_classes(["bar-button", "media-title-button"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .build();
        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            title_button.connect_clicked(move |_| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle("media", &monitor, edge, true, |host| build_flyout(host));
            });
        }
        let other = gtk::GestureClick::builder().button(0).build();
        let s = Rc::downgrade(&service);
        other.connect_released(move |g, _, _, _| {
            let Some(s) = s.upgrade() else { return };
            match g.current_button() {
                2 => s.raise(),
                3 => s.cycle(),
                _ => {}
            }
        });
        title_button.add_controller(other);

        let show_controls = options.show_controls && !ctx.vertical;
        let (previous, _) = control("media-skip-backward-symbolic", "Previous", |s| s.previous());
        let (play, play_icon) = control("media-playback-start-symbolic", "Play / pause", |s| s.play_pause());
        let (next, _) = control("media-skip-forward-symbolic", "Next", |s| s.next());
        root.append(&title_button);
        if show_controls {
            root.append(&previous);
            root.append(&play);
            root.append(&next);
        }

        let weak = root.downgrade();
        let vertical = ctx.vertical;
        service.subscribe(move |media| {
            let Some(root) = weak.upgrade() else { return false };
            let Some(p) = &media.current else {
                root.set_visible(false);
                return true;
            };
            root.set_visible(true);
            let playing = p.playback == Playback::Playing;
            let state_icon = if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" };
            play_icon.set_icon_name(Some(state_icon));
            if vertical {
                icon.set_icon_name(Some(state_icon));
            } else {
                icon.set_from_gicon(&player_icon(p));
            }
            title.set_label(&p.label());
            previous.set_sensitive(p.can_previous);
            next.set_sensitive(p.can_next);
            let mut tip = format!("{}\n{}", p.label(), p.identity);
            if !playing {
                tip.push_str(" · paused");
            }
            tip.push_str("\nClick: controls · Middle-click: show player");
            if media.players > 1 {
                tip.push_str(" · Right-click: next player");
            }
            root.set_tooltip_text(Some(&tip));
            if playing {
                root.remove_css_class("paused");
            } else {
                root.add_css_class("paused");
            }
            true
        });
        Self { root }
    }
}

/// The player app's icon, falling back to a generic media icon.
fn player_icon(p: &Player) -> gio::Icon {
    let from_app = [p.desktop_entry.as_str(), p.identity.as_str()]
        .into_iter()
        .filter(|id| !id.is_empty())
        .find_map(|id| crate::apps::app_for_class(id).and_then(|a| a.icon()));
    from_app.unwrap_or_else(|| gio::ThemedIcon::from_names(&["multimedia-player-symbolic", "audio-x-generic-symbolic"]).upcast())
}

impl Widget for Media {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }
}

fn build_flyout(host: &Rc<crate::flyout::FlyoutHost>) -> gtk::Widget {
    let service = mpris::get();
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(300)
        .css_classes(["flyout-media"])
        .build();

    let top = gtk::Box::builder().spacing(10).valign(gtk::Align::Center).build();
    let icon = gtk::Image::builder().pixel_size(36).build();
    let info = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
    let title = gtk::Label::builder()
        .css_classes(["flyout-title"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let artist = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let player_lbl = gtk::Label::builder().css_classes(["flyout-muted"]).xalign(0.0).build();
    info.append(&title);
    info.append(&artist);
    info.append(&player_lbl);
    top.append(&icon);
    top.append(&info);
    root.append(&top);

    let controls = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
    let prev = gtk::Button::builder().icon_name("media-skip-backward-symbolic").css_classes(["flyout-icon-btn"]).build();
    let play = gtk::Button::builder().icon_name("media-playback-start-symbolic").css_classes(["flyout-icon-btn", "primary"]).build();
    let next = gtk::Button::builder().icon_name("media-skip-forward-symbolic").css_classes(["flyout-icon-btn"]).build();
    let raise = gtk::Button::builder().icon_name("window-new-symbolic").tooltip_text("Show player").css_classes(["flyout-icon-btn"]).build();
    let switch = gtk::Button::builder().icon_name("view-refresh-symbolic").tooltip_text("Next player").css_classes(["flyout-icon-btn"]).build();
    controls.append(&prev);
    controls.append(&play);
    controls.append(&next);
    controls.append(&raise);
    controls.append(&switch);
    root.append(&controls);

    for (btn, f) in [
        (&prev, (|s: &mpris::Service| s.previous()) as fn(&mpris::Service)),
        (&play, |s| s.play_pause()),
        (&next, |s| s.next()),
        (&switch, |s| s.cycle()),
    ] {
        let s = Rc::downgrade(&service);
        btn.connect_clicked(move |_| {
            if let Some(s) = s.upgrade() {
                f(&s);
            }
        });
    }
    {
        let s = Rc::downgrade(&service);
        let host = Rc::downgrade(host);
        raise.connect_clicked(move |_| {
            if let Some(s) = s.upgrade() {
                s.raise();
            }
            if let Some(h) = host.upgrade() {
                h.close();
            }
        });
    }

    let weak = root.downgrade();
    service.subscribe(move |media| {
        if weak.upgrade().is_none() {
            return false;
        }
        if let Some(p) = &media.current {
            icon.set_from_gicon(&player_icon(p));
            title.set_text(&p.label());
            artist.set_text(if p.artist.is_empty() { "Unknown artist" } else { &p.artist });
            player_lbl.set_text(&p.identity);
            play.set_icon_name(if p.playback == Playback::Playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
            prev.set_sensitive(p.can_previous);
            next.set_sensitive(p.can_next);
            switch.set_visible(media.players > 1);
        } else {
            title.set_text("Nothing playing");
            artist.set_text("");
            player_lbl.set_text("");
        }
        true
    });

    root.upcast()
}
