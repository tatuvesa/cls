//! Primary network connection (NetworkManager). Left-click opens the Network flyout
//! (status, signal bar, Wi-Fi toggle, nearby networks, network settings); right-click
//! opens network settings.

use std::cell::Cell;
use std::rc::Rc;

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

        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            let cmd = options.click_command.clone();
            button.connect_clicked(move |_| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle("network", &monitor, edge, section, |host| build_flyout(host, &cmd));
            });
        }

        let right = gtk::GestureClick::builder().button(3).build();
        let command = options.click_command.clone();
        right.connect_released(move |_, _, _, _| crate::services::run_command(&command));
        button.add_controller(right);

        let show_name = options.show_name && !ctx.vertical;
        let weak = button.downgrade();
        network::get().subscribe(move |n| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(n.available);
            image.set_from_gicon(&gio::ThemedIcon::from_names(&n.icon_names()));
            let named = matches!(n.kind, Kind::Wifi | Kind::Vpn | Kind::Other) && n.status != Status::Offline;
            label.set_label(&n.name);
            label.set_visible(show_name && named && !n.name.is_empty());
            let hint = if options.click_command.trim().is_empty() {
                "\nClick: details"
            } else {
                "\nClick: details · Right-click: network settings"
            };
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

fn build_flyout(host: &Rc<crate::flyout::FlyoutHost>, click_cmd: &str) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(320)
        .css_classes(["flyout-network"])
        .build();

    let wifi_switch = gtk::Switch::builder().valign(gtk::Align::Center).tooltip_text("Wi-Fi").build();
    let (header, icon, _, subtitle) = crate::flyout::header(
        "network-wireless-symbolic",
        "Network",
        Some("Checking…"),
        Some(&wifi_switch.clone().upcast()),
    );
    root.append(&header);

    let card = crate::flyout::card();
    let status = gtk::Label::builder().css_classes(["flyout-muted"]).xalign(0.0).wrap(true).build();
    let signal_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar"]).visible(false).build();
    card.append(&status);
    card.append(&signal_bar);
    root.append(&card);
    root.append(&super::wifi_list::card());

    let syncing = Rc::new(Cell::new(false));
    {
        let syncing = syncing.clone();
        wifi_switch.connect_active_notify(move |sw| {
            if !syncing.get() {
                network::get().set_wifi_enabled(sw.is_active());
            }
        });
    }

    let weak = root.downgrade();
    network::get().subscribe(move |n| {
        if weak.upgrade().is_none() {
            return false;
        }
        icon.set_from_gicon(&gio::ThemedIcon::from_names(&n.icon_names()));
        subtitle.set_text(if n.wifi_enabled { "Wi-Fi on" } else { "Wi-Fi off" });
        subtitle.set_visible(true);
        status.set_text(&n.describe());
        syncing.set(true);
        wifi_switch.set_active(n.wifi_enabled);
        syncing.set(false);
        if n.kind == Kind::Wifi && n.status == Status::Online {
            signal_bar.set_fraction(f64::from(n.strength) / 100.0);
            signal_bar.set_visible(true);
        } else {
            signal_bar.set_visible(false);
        }
        true
    });

    if !click_cmd.trim().is_empty() {
        let cmd = click_cmd.to_owned();
        let host = Rc::downgrade(host);
        root.append(&crate::flyout::footer_action("Network settings…", "preferences-system-symbolic", move || {
            crate::services::run_command(&cmd);
            if let Some(h) = host.upgrade() {
                h.close();
            }
        }));
    }

    root.upcast()
}
