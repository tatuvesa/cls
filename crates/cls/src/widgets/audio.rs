//! Output volume. Left-click opens the Audio flyout (slider, mute, output devices);
//! scroll changes volume (with OSD); middle-click mutes; right-click opens the mixer.

use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gio, glib};

use crate::services::audio;

use super::{BarContext, Widget};

pub struct Audio {
    button: gtk::Button,
}

impl Audio {
    pub fn new(ctx: &BarContext) -> Self {
        let options = ctx.config.widgets.audio.clone();
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::builder()
            .visible(options.show_percentage)
            .width_chars(if ctx.vertical { 3 } else { 4 })
            .xalign(if ctx.vertical { 0.5 } else { 0.0 })
            .build();
        let content = gtk::Box::builder().orientation(ctx.orientation()).spacing(4).build();
        content.append(&image);
        content.append(&label);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "audio"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        let Some(service) = audio::get() else { return Self { button } };

        // Left-click: Audio flyout
        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let max_vol = options.max_volume;
            let cmd = options.right_click_command.clone();
            button.connect_clicked(move |_| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle("audio", &monitor, edge, true, |host| build_flyout(host, max_vol, &cmd));
            });
        }

        // Middle-click: mute, Right-click: mixer command
        let other = gtk::GestureClick::builder().button(0).build();
        {
            let s = Rc::downgrade(&service);
            let osd = Rc::downgrade(ctx.osd);
            let max_vol = options.max_volume;
            let command = options.right_click_command.clone();
            other.connect_released(move |g, _, _, _| match g.current_button() {
                2 => {
                    if let Some(s) = s.upgrade() {
                        s.toggle_mute();
                        if let Some(osd) = osd.upgrade() {
                            let st = s.current();
                            let icon = st.icon_names().first().copied().unwrap_or("audio-volume-high-symbolic");
                            osd.show_volume(st.volume, st.muted, icon, max_vol);
                        }
                    }
                }
                3 => crate::services::run_command(&command),
                _ => {}
            });
        }
        button.add_controller(other);

        // One step per wheel notch; touchpads add up to whole steps.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        {
            let s = Rc::downgrade(&service);
            let osd = Rc::downgrade(ctx.osd);
            let pending = Cell::new(0.0);
            let (step, max) = (options.step.clamp(1, 50) as i32, options.max_volume);
            scroll.connect_scroll(move |c, dx, dy| {
                let Some(s) = s.upgrade() else { return glib::Propagation::Proceed };
                let delta = if dy != 0.0 { dy } else { dx };
                let notches = if c.unit() == gtk::gdk::ScrollUnit::Wheel { delta } else { delta / 20.0 };
                pending.set(pending.get() + notches);
                let whole = pending.get().trunc();
                pending.set(pending.get() - whole);
                let n = whole as i32;
                if n != 0 {
                    s.change_volume(-n.signum() * step * n.abs(), max);
                    if let Some(osd) = osd.upgrade() {
                        let st = s.current();
                        let icon = st.icon_names().first().copied().unwrap_or("audio-volume-high-symbolic");
                        osd.show_volume(st.volume, st.muted, icon, max);
                    }
                }
                glib::Propagation::Stop
            });
        }
        button.add_controller(scroll);

        let weak = button.downgrade();
        let show_percentage = options.show_percentage;
        let vertical = ctx.vertical;
        let has_command = !options.right_click_command.trim().is_empty();
        service.subscribe(move |a| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(a.available);
            image.set_from_gicon(&gio::ThemedIcon::from_names(&a.icon_names()));
            label.set_label(&if vertical { a.volume.to_string() } else { format!("{}%", a.volume) });
            label.set_visible(show_percentage && a.has_sink);
            let hint = if has_command {
                "\nClick: controls · Scroll: volume · Middle-click: mute · Right-click: mixer"
            } else {
                "\nClick: controls · Scroll: volume · Middle-click: mute"
            };
            button.set_tooltip_text(Some(&format!("{}{hint}", a.describe())));
            if a.muted || !a.has_sink {
                button.add_css_class("muted");
            } else {
                button.remove_css_class("muted");
            }
            true
        });
        Self { button }
    }
}

impl Widget for Audio {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

fn build_flyout(host: &Rc<crate::flyout::FlyoutHost>, max_vol: u32, mixer_cmd: &str) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(300)
        .css_classes(["flyout-audio"])
        .build();

    let header = gtk::Box::builder().spacing(8).build();
    let title = gtk::Label::builder().label("Audio").css_classes(["flyout-title"]).xalign(0.0).hexpand(true).build();
    let pct_lbl = gtk::Label::builder().css_classes(["flyout-muted"]).xalign(1.0).build();
    header.append(&title);
    header.append(&pct_lbl);
    root.append(&header);

    let slider_row = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let mute_btn = gtk::Button::builder().css_classes(["flyout-icon-btn"]).valign(gtk::Align::Center).build();
    let mute_icon = gtk::Image::builder().pixel_size(18).build();
    mute_btn.set_child(Some(&mute_icon));
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, f64::from(max_vol.max(100)), 1.0);
    scale.set_hexpand(true);
    scale.set_draw_value(false);
    slider_row.append(&mute_btn);
    slider_row.append(&scale);
    root.append(&slider_row);

    let sinks_title = gtk::Label::builder().label("Output devices").css_classes(["flyout-section"]).xalign(0.0).build();
    let sinks_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    root.append(&sinks_title);
    root.append(&sinks_box);

    if let Some(service) = audio::get() {
        let s = Rc::downgrade(&service);
        mute_btn.connect_clicked(move |_| {
            if let Some(s) = s.upgrade() {
                s.toggle_mute();
            }
        });

        let syncing = Rc::new(Cell::new(false));
        {
            let s = Rc::downgrade(&service);
            let syncing = syncing.clone();
            scale.connect_value_changed(move |sc| {
                if syncing.get() {
                    return;
                }
                if let Some(s) = s.upgrade() {
                    s.set_volume(sc.value().round() as u32, max_vol);
                }
            });
        }

        let weak = root.downgrade();
        let s_weak = Rc::downgrade(&service);
        service.subscribe(move |a| {
            if weak.upgrade().is_none() {
                return false;
            }
            syncing.set(true);
            scale.set_value(f64::from(a.volume));
            syncing.set(false);
            pct_lbl.set_text(&if a.muted { "Muted".into() } else { format!("{}%", a.volume) });
            mute_icon.set_from_gicon(&gio::ThemedIcon::from_names(&a.icon_names()));

            while let Some(c) = sinks_box.first_child() {
                sinks_box.remove(&c);
            }
            sinks_title.set_visible(!a.sinks.is_empty());
            for sink in &a.sinks {
                let row = gtk::Button::builder()
                    .css_classes(if sink.active { vec!["flyout-item", "active"] } else { vec!["flyout-item"] })
                    .build();
                let h = gtk::Box::builder().spacing(8).build();
                let check = gtk::Image::from_icon_name(if sink.active { "object-select-symbolic" } else { "audio-card-symbolic" });
                check.set_pixel_size(16);
                let lbl = gtk::Label::builder()
                    .label(&sink.description)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build();
                h.append(&check);
                h.append(&lbl);
                row.set_child(Some(&h));
                let s_weak2 = s_weak.clone();
                let name = sink.name.clone();
                row.connect_clicked(move |_| {
                    if let Some(s) = s_weak2.upgrade() {
                        s.set_default_sink(&name);
                    }
                });
                sinks_box.append(&row);
            }
            true
        });
    }

    if !mixer_cmd.trim().is_empty() {
        let btn = gtk::Button::builder().label("Open mixer…").css_classes(["flyout-action"]).build();
        let cmd = mixer_cmd.to_owned();
        let host = Rc::downgrade(host);
        btn.connect_clicked(move |_| {
            crate::services::run_command(&cmd);
            if let Some(h) = host.upgrade() {
                h.close();
            }
        });
        root.append(&btn);
    }

    root.upcast()
}
