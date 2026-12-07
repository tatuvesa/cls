//! The bell: how many notifications are waiting, and whether Do Not Disturb is on. Click
//! for the history, right-click to toggle Do Not Disturb.

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::prelude::*;

use super::{BarContext, Widget};

pub struct Bell {
    button: gtk::Button,
}

impl Bell {
    pub fn new(ctx: &BarContext) -> Self {
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(18.0));
        let count = gtk::Label::builder().css_classes(["count"]).visible(false).build();
        let content = gtk::Box::builder().orientation(ctx.orientation()).spacing(4).build();
        content.append(&image);
        content.append(&count);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["notifications-button"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();

        let n = Rc::downgrade(ctx.notifications);
        let monitor = ctx.monitor.clone();
        button.connect_clicked(move |_| {
            if let Some(n) = n.upgrade() {
                n.toggle_center(Some(&monitor));
            }
        });
        let right = gtk::GestureClick::builder().button(3).build();
        let n = Rc::downgrade(ctx.notifications);
        right.connect_released(move |_, _, _, _| {
            if let Some(n) = n.upgrade() {
                n.set_dnd(!n.dnd());
            }
        });
        button.add_controller(right);

        let weak = button.downgrade();
        let show_count = ctx.config.widgets.notifications.show_count;
        ctx.notifications.subscribe(move |status| {
            let Some(button) = weak.upgrade() else { return false };
            let names: &[&str] = if status.dnd {
                &["notifications-disabled-symbolic", "notifications-symbolic"]
            } else {
                &["notifications-symbolic", "preferences-system-notifications-symbolic"]
            };
            image.set_from_gicon(&gio::ThemedIcon::from_names(names));
            count.set_label(&status.count.to_string());
            count.set_visible(show_count && status.count > 0);
            let tooltip = match (status.active, status.dnd, status.count) {
                _ if !status.enabled => "Notifications are turned off in the settings".to_owned(),
                (false, _, _) => "Another notification daemon is running".to_owned(),
                (_, true, 0) => "Do Not Disturb is on".to_owned(),
                (_, true, n) => format!("Do Not Disturb is on · {n} notification{}", if n == 1 { "" } else { "s" }),
                (_, false, 0) => "No notifications".to_owned(),
                (_, false, n) => format!("{n} notification{}", if n == 1 { "" } else { "s" }),
            };
            button.set_tooltip_text(Some(&format!("{tooltip}\nRight-click: Do Not Disturb")));
            for (class, on) in [("dnd", status.dnd), ("inactive", !status.active), ("unread", status.count > 0)] {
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

impl Widget for Bell {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}
