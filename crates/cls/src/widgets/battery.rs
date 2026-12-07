//! Battery charge and time left (UPower). Left-click opens the Battery & Power Profile
//! flyout. Hidden on machines without a battery.

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::prelude::*;

use crate::services::battery::{self, Charge};
use crate::services::power::{self, PowerState};

use super::{BarContext, Widget};

pub struct Battery {
    button: gtk::Button,
}

impl Battery {
    pub fn new(ctx: &BarContext) -> Self {
        let content = gtk::Box::builder()
            .orientation(ctx.orientation())
            .spacing(4)
            .build();
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::new(None);
        content.append(&image);
        content.append(&label);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "battery"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();

        {
            let flyout = Rc::downgrade(ctx.flyout);
            let osd = Rc::downgrade(ctx.osd);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            button.connect_clicked(move |_| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle("battery", &monitor, edge, section, |_| build_flyout(osd.clone()));
            });
        }

        let options = ctx.config.widgets.battery.clone();
        let vertical = ctx.vertical;
        label.set_visible(options.show_percentage);
        let weak = button.downgrade();
        battery::get().subscribe(move |b| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(b.present);
            if !b.present {
                return true;
            }
            let names = b.icon_names();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            image.set_from_gicon(&gio::ThemedIcon::from_names(&names));
            label.set_label(&format!("{:.0}{}", b.percent, if vertical { "" } else { "%" }));
            button.set_tooltip_text(Some(&format!("{}\nClick: power details", b.describe())));
            let discharging = matches!(b.charge, Charge::Discharging | Charge::Empty);
            let critical = discharging && b.percent <= f64::from(options.critical);
            let warning = discharging && !critical && b.percent <= f64::from(options.warning);
            for (class, on) in [("charging", b.charge == Charge::Charging), ("warning", warning), ("critical", critical)] {
                if on {
                    button.add_css_class(class);
                } else {
                    button.remove_css_class(class);
                }
            }
            true
        });
        Self { button }
    }
}

impl Widget for Battery {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

pub fn open_flyout(
    flyout: &Rc<crate::flyout::FlyoutHost>,
    osd: std::rc::Weak<crate::osd::Osd>,
    monitor: &str,
    edge: cls_config::Edge,
) {
    flyout.toggle("battery", monitor, edge, crate::flyout::FlyoutAlign::End, |_| build_flyout(osd));
}

fn build_flyout(osd: std::rc::Weak<crate::osd::Osd>) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(320)
        .css_classes(["flyout-battery"])
        .build();

    let (header, header_icon, title, status) =
        crate::flyout::header("battery-good-symbolic", "Battery", Some("Checking…"), None);
    root.append(&header);

    let charge_card = crate::flyout::card();
    let bar = gtk::ProgressBar::builder().css_classes(["flyout-bar"]).build();
    charge_card.append(&bar);
    root.append(&charge_card);

    let weak = root.downgrade();
    battery::get().subscribe(move |b| {
        if weak.upgrade().is_none() {
            return false;
        }
        let names = b.icon_names();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        header_icon.set_from_gicon(&gio::ThemedIcon::from_names(&names));
        title.set_text(&format!("Battery {:.0}%", b.percent));
        status.set_text(&b.describe());
        status.set_visible(true);
        bar.set_fraction((b.percent / 100.0).clamp(0.0, 1.0));
        true
    });

    let prof_card = crate::flyout::card();
    let prof_title = gtk::Label::builder().label("Power profile").css_classes(["flyout-section"]).xalign(0.0).build();
    let prof_box = gtk::Box::builder().spacing(6).build();
    prof_card.append(&prof_title);
    prof_card.append(&prof_box);
    root.append(&prof_card);

    let weak = root.downgrade();
    power::get().subscribe(move |p| {
        if weak.upgrade().is_none() {
            return false;
        }
        prof_card.set_visible(p.available && !p.profiles.is_empty());
        while let Some(c) = prof_box.first_child() {
            prof_box.remove(&c);
        }
        for prof in &p.profiles {
            let active = prof == &p.active_profile;
            let btn = gtk::Button::builder()
                .label(PowerState::label(prof))
                .hexpand(true)
                .css_classes(if active { vec!["flyout-tab", "active"] } else { vec!["flyout-tab"] })
                .build();
            let prof_name = prof.clone();
            let osd = osd.clone();
            btn.connect_clicked(move |_| {
                if power::get().set_profile(&prof_name)
                    && let Some(o) = osd.upgrade()
                {
                    o.show_power_profile(&prof_name);
                }
            });
            prof_box.append(&btn);
        }
        true
    });

    root.upcast()
}
