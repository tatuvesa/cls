//! The primary network connection (NetworkManager). Click runs a command (by default the
//! connection editor). Hidden when NetworkManager is not running.

use gtk4 as gtk;
use gtk4::gio;
use gtk4::prelude::*;

use crate::services::network::{self, Kind, Status};

use super::{BarContext, Widget};

pub struct Network {
    button: gtk::Button,
}

impl Network {
    pub fn new(ctx: &BarContext) -> Self {
        let options = ctx.config.widgets.network.clone();
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(16)
            .visible(false)
            .build();
        let content = gtk::Box::builder().orientation(ctx.orientation()).spacing(4).build();
        content.append(&image);
        content.append(&label);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "network-widget"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        let command = options.click_command.clone();
        button.connect_clicked(move |_| crate::services::run_command(&command));
        let show_name = options.show_name && !ctx.vertical;
        let weak = button.downgrade();
        network::get().subscribe(move |n| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(n.available);
            image.set_from_gicon(&gio::ThemedIcon::from_names(&n.icon_names()));
            let named = matches!(n.kind, Kind::Wifi | Kind::Vpn | Kind::Other) && n.status != Status::Offline;
            label.set_label(&n.name);
            label.set_visible(show_name && named && !n.name.is_empty());
            let hint = if options.click_command.trim().is_empty() { String::new() } else { "\nClick: network settings".into() };
            button.set_tooltip_text(Some(&format!("{}{hint}", n.describe())));
            if n.status == Status::Online {
                button.remove_css_class("offline");
            } else {
                button.add_css_class("offline");
            }
            true
        });
        Self { button }
    }
}

impl Widget for Network {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}
