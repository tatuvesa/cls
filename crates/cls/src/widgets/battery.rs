//! Battery charge and time left (UPower). Hidden on machines without a battery.

use gtk4 as gtk;
use gtk4::gio;
use gtk4::prelude::*;

use crate::services::battery::{self, Charge};

use super::{BarContext, Widget};

pub struct Battery {
    root: gtk::Box,
}

impl Battery {
    pub fn new(ctx: &BarContext) -> Self {
        let root = gtk::Box::builder()
            .orientation(ctx.orientation())
            .spacing(4)
            .css_classes(["battery"])
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::new(None);
        root.append(&image);
        root.append(&label);
        let options = ctx.config.widgets.battery.clone();
        let vertical = ctx.vertical;
        label.set_visible(options.show_percentage);
        let weak = root.downgrade();
        battery::get().subscribe(move |b| {
            let Some(root) = weak.upgrade() else { return false };
            root.set_visible(b.present);
            if !b.present {
                return true;
            }
            let names = b.icon_names();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            image.set_from_gicon(&gio::ThemedIcon::from_names(&names));
            // Vertical bars are narrow: "80" instead of "80%".
            label.set_label(&format!("{:.0}{}", b.percent, if vertical { "" } else { "%" }));
            root.set_tooltip_text(Some(&b.describe()));
            let discharging = matches!(b.charge, Charge::Discharging | Charge::Empty);
            let critical = discharging && b.percent <= f64::from(options.critical);
            let warning = discharging && !critical && b.percent <= f64::from(options.warning);
            for (class, on) in [("charging", b.charge == Charge::Charging), ("warning", warning), ("critical", critical)] {
                if on {
                    root.add_css_class(class);
                } else {
                    root.remove_css_class(class);
                }
            }
            true
        });
        Self { root }
    }
}

impl Widget for Battery {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }
}
