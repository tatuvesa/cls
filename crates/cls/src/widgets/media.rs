//! What is playing (MPRIS). Click the title to open the Media flyout (with animated audio
//! equalizer bars and transport controls), middle-click to raise the player, right-click
//! to switch players. Hidden when nothing plays.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{cairo, gio, glib};
use gtk4::prelude::*;

use crate::services::mpris::{self, Playback, Player};

use super::marquee::Marquee;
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

        // Mini animated equalizer bars shown in the bar while actively playing.
        let bar_eq_playing = Rc::new(Cell::new(false));
        let bar_eq_phase = Rc::new(Cell::new(0.0f64));
        let bar_eq = gtk::DrawingArea::builder()
            .content_width(14)
            .content_height(13)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        {
            let playing = bar_eq_playing.clone();
            let phase = bar_eq_phase.clone();
            bar_eq.set_draw_func(move |area, cr, w, h| {
                let c = area.color();
                draw_equalizer(
                    cr,
                    f64::from(w),
                    f64::from(h),
                    4,
                    playing.get(),
                    phase.get(),
                    (c.red(), c.green(), c.blue()),
                );
            });
        }
        let bar_eq_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

        // The title (with the player's icon); on vertical bars just a play/pause button.
        let icon = gtk::Image::new();
        icon.set_pixel_size(size);
        let reduce_motion = ctx.config.theme.effective_animation_ms() == 0;
        let title = Rc::new(Marquee::new("media-title", options.max_chars.clamp(5, 200), reduce_motion));
        let title_box = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
        title_box.append(&icon);
        if !ctx.vertical {
            title_box.append(&bar_eq);
            title_box.append(title.widget());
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
            let section = ctx.section;
            let anchor_root = root.downgrade();
            title_button.connect_clicked(move |btn| {
                let Some(flyout) = flyout.upgrade() else { return };
                let anchor_widget: gtk::Widget = anchor_root
                    .upgrade()
                    .map(|r| r.upcast())
                    .unwrap_or_else(|| btn.clone().upcast());
                flyout.toggle_anchored("media", &monitor, edge, section, Some(&anchor_widget), build_flyout);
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
            let Some(root) = weak.upgrade() else {
                if let Some(id) = bar_eq_timer.borrow_mut().take() {
                    id.remove();
                }
                return false;
            };
            let Some(p) = &media.current else {
                root.set_visible(false);
                bar_eq_playing.set(false);
                bar_eq.set_visible(false);
                if let Some(id) = bar_eq_timer.borrow_mut().take() {
                    id.remove();
                }
                return true;
            };
            root.set_visible(true);
            let playing = p.playback == Playback::Playing;
            bar_eq_playing.set(playing);
            bar_eq.set_visible(!vertical && playing);

            if !vertical && playing {
                if bar_eq_timer.borrow().is_none() {
                    let phase = bar_eq_phase.clone();
                    let eq_w = bar_eq.downgrade();
                    let id = glib::timeout_add_local(Duration::from_millis(45), move || {
                        let Some(area) = eq_w.upgrade() else {
                            return glib::ControlFlow::Break;
                        };
                        if crate::modes::animations_paused() {
                            return glib::ControlFlow::Continue;
                        }
                        phase.set(phase.get() + 0.16);
                        area.queue_draw();
                        glib::ControlFlow::Continue
                    });
                    *bar_eq_timer.borrow_mut() = Some(id);
                }
            } else if let Some(id) = bar_eq_timer.borrow_mut().take() {
                id.remove();
            }

            let state_icon = if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" };
            play_icon.set_icon_name(Some(state_icon));
            if vertical {
                icon.set_icon_name(Some(state_icon));
            } else {
                icon.set_from_gicon(&player_icon(p));
            }
            title.set_text(&p.label());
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
        .width_request(336)
        .css_classes(["flyout-media"])
        .build();

    let (header, icon, title, subtitle) =
        crate::flyout::header("multimedia-player-symbolic", "Media", Some("Nothing playing"), None);
    root.append(&header);

    // Animated 16-bar equalizer visualizer + transport controls card
    let controls_card = crate::flyout::card();
    let eq_playing = Rc::new(Cell::new(false));
    let eq_phase = Rc::new(Cell::new(0.0f64));
    let eq_level = Rc::new(Cell::new(0.0f64)); // smoothly blends 0.0 (paused) <-> 1.0 (playing)

    let eq_area = gtk::DrawingArea::builder()
        .content_height(42)
        .hexpand(true)
        .margin_bottom(4)
        .build();
    {
        let phase = eq_phase.clone();
        let level = eq_level.clone();
        eq_area.set_draw_func(move |area, cr, w, h| {
            let c = area.color();
            draw_equalizer_blended(
                cr,
                f64::from(w),
                f64::from(h),
                18,
                level.get(),
                phase.get(),
                (c.red(), c.green(), c.blue()),
            );
        });
    }
    controls_card.append(&eq_area);

    let eq_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let playing = eq_playing.clone();
        let phase = eq_phase.clone();
        let level = eq_level.clone();
        let area_w = eq_area.downgrade();
        let timer_slot = eq_timer.clone();
        eq_area.connect_map(move |_| {
            if timer_slot.borrow().is_some() {
                return;
            }
            let playing = playing.clone();
            let phase = phase.clone();
            let level = level.clone();
            let area_w = area_w.clone();
            let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                let Some(area) = area_w.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if !area.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                let target = if playing.get() { 1.0 } else { 0.0 };
                let cur = level.get();
                let next = cur + (target - cur) * 0.14;
                level.set(next);
                if next > 0.01 || target > 0.0 {
                    phase.set(phase.get() + 0.12);
                    area.queue_draw();
                }
                glib::ControlFlow::Continue
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = eq_timer.clone();
        eq_area.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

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
    controls_card.append(&controls);
    root.append(&controls_card);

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
    let eq_area_w = eq_area.downgrade();
    service.subscribe(move |media| {
        if weak.upgrade().is_none() {
            return false;
        }
        if let Some(p) = &media.current {
            let playing = p.playback == Playback::Playing;
            eq_playing.set(playing);
            icon.set_from_gicon(&player_icon(p));
            title.set_text(&p.label());
            let artist = if p.artist.is_empty() { "Unknown artist" } else { &p.artist };
            subtitle.set_text(&format!("{artist}  ·  {}", p.identity));
            subtitle.set_visible(true);
            play.set_icon_name(if playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
            prev.set_sensitive(p.can_previous);
            next.set_sensitive(p.can_next);
            switch.set_visible(media.players > 1);
        } else {
            eq_playing.set(false);
            icon.set_icon_name(Some("multimedia-player-symbolic"));
            title.set_text("Nothing playing");
            subtitle.set_text("");
            subtitle.set_visible(false);
        }
        if let Some(a) = eq_area_w.upgrade() {
            a.queue_draw();
        }
        true
    });

    root.upcast()
}

fn draw_equalizer(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    bars: usize,
    playing: bool,
    phase: f64,
    rgb: (f32, f32, f32),
) {
    draw_equalizer_blended(cr, w, h, bars, if playing { 1.0 } else { 0.0 }, phase, rgb);
}

fn draw_equalizer_blended(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    bars: usize,
    activity: f64,
    phase: f64,
    rgb: (f32, f32, f32),
) {
    let n = bars.max(1) as f64;
    let gap = if bars > 8 { 4.0 } else { 1.5 };
    let bar_w = ((w - gap * (n - 1.0)) / n).max(2.0);
    let total_w = bar_w * n + gap * (n - 1.0);
    let start_x = (w - total_w) * 0.5;
    let mid = (n - 1.0) * 0.5;

    let pal = crate::style::active_palette();
    let act = activity.clamp(0.0, 1.0);
    let r = f64::from(rgb.0) * (1.0 - act) + pal.primary.0 * act;
    let g = f64::from(rgb.1) * (1.0 - act) + pal.primary.1 * act;
    let b = f64::from(rgb.2) * (1.0 - act) + pal.primary.2 * act;

    for i in 0..bars {
        let fi = i as f64;
        // Center-weighted natural audio envelope
        let dist = if mid > 0.0 { ((fi - mid) / mid).abs() } else { 0.0 };
        let envelope = 1.0 - 0.35 * dist * dist;
        let wave = 0.5
            + 0.32 * (phase * 1.35 + fi * 0.72).sin()
            + 0.18 * (phase * 2.15 - fi * 1.15).cos();
        let active_h = (0.20 + 0.78 * wave * envelope).clamp(0.15, 0.98);
        let idle_h = 0.14;
        let frac = idle_h + (active_h - idle_h) * act;
        let bh = (h * frac).max(3.0);
        let bx = start_x + fi * (bar_w + gap);
        let by = (h - bh) * 0.5;
        let alpha = 0.30 + 0.62 * frac * (0.45 + 0.55 * act);
        cr.set_source_rgba(r, g, b, alpha);
        cr.rectangle(bx, by, bar_w, bh);
        let _ = cr.fill();
    }
}
