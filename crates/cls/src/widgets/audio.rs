//! Output volume. Scroll to change it, click to mute, right-click for the mixer.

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
        // Room for "100%", so the bar does not shift as the volume changes.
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

        let s = Rc::downgrade(&service);
        button.connect_clicked(move |_| {
            if let Some(s) = s.upgrade() {
                s.toggle_mute();
            }
        });
        let right = gtk::GestureClick::builder().button(3).build();
        let command = options.right_click_command.clone();
        right.connect_released(move |_, _, _, _| crate::services::run_command(&command));
        button.add_controller(right);

        // One step per wheel notch; touchpads add up to whole steps.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let s = Rc::downgrade(&service);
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
                // Up (negative) is louder.
                s.change_volume(-n.signum() * step * n.abs(), max);
            }
            glib::Propagation::Stop
        });
        button.add_controller(scroll);

        let weak = button.downgrade();
        let show_percentage = options.show_percentage;
        let vertical = ctx.vertical;
        let has_command = !options.right_click_command.trim().is_empty();
        service.subscribe(move |a| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(a.available);
            image.set_from_gicon(&gio::ThemedIcon::from_names(&a.icon_names()));
            // Vertical bars are narrow: "45" instead of "45%". Muted shows dimmed.
            label.set_label(&if vertical { a.volume.to_string() } else { format!("{}%", a.volume) });
            label.set_visible(show_percentage && a.has_sink);
            let hint = if has_command { "\nScroll: volume · Click: mute · Right-click: mixer" } else { "\nScroll: volume · Click: mute" };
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
