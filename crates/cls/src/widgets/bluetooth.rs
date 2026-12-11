//! Bluetooth bar widget (BlueZ). Left-click opens the Bluetooth flyout (power toggle,
//! scan/pair nearby devices, paired & connected devices with battery badges); right-click
//! runs optional settings command.

use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;

use crate::flyout;
use crate::services::bluetooth;

use super::{BarContext, Widget};

pub struct Bluetooth {
    button: gtk::Button,
}

impl Bluetooth {
    pub fn new(ctx: &BarContext) -> Self {
        let options = ctx.config.widgets.bluetooth.clone();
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
            .css_classes(["bar-button", "bluetooth-widget"])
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
            button.connect_clicked(move |btn| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle_anchored("bluetooth", &monitor, edge, section, Some(btn.upcast_ref()), |host| {
                    build_flyout(host, &cmd)
                });
            });
        }

        if !options.click_command.trim().is_empty() {
            let right = gtk::GestureClick::builder().button(3).build();
            let command = options.click_command.clone();
            right.connect_released(move |_, _, _, _| crate::services::run_command(&command));
            button.add_controller(right);
        }

        let show_name = options.show_name && !ctx.vertical;
        let weak = button.downgrade();
        bluetooth::get().subscribe(move |b| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(b.available);
            let icon_name = if b.powered {
                "bluetooth-active-symbolic"
            } else {
                "bluetooth-disabled-symbolic"
            };
            image.set_icon_name(Some(icon_name));
            label.set_label(&b.connected_name);
            label.set_visible(show_name && b.powered && b.connected_count > 0 && !b.connected_name.is_empty());
            button.set_tooltip_text(Some(&format!("Bluetooth: {}\nClick: devices", b.describe())));
            if b.powered {
                button.remove_css_class("offline");
            } else {
                button.add_css_class("offline");
            }
            true
        });
        Self { button }
    }
}

impl Widget for Bluetooth {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

fn build_flyout(host: &Rc<flyout::FlyoutHost>, click_cmd: &str) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(336)
        .css_classes(["flyout-bluetooth"])
        .build();

    let power_switch = gtk::Switch::builder()
        .valign(gtk::Align::Center)
        .tooltip_text("Bluetooth power")
        .build();
    let (header, header_icon, _, status_lbl) =
        flyout::header("bluetooth-active-symbolic", "Bluetooth", Some("Checking…"), Some(&power_switch.clone().upcast()));
    root.append(&header);

    let err_lbl = gtk::Label::builder()
        .css_classes(["flyout-error"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    root.append(&err_lbl);

    // Paired & connected devices card
    let devices_card = flyout::card();
    let paired_hdr = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let devices_title = gtk::Label::builder()
        .label("Paired devices")
        .css_classes(["flyout-section"])
        .xalign(0.0)
        .hexpand(true)
        .build();
    let scan_spinner = gtk::Spinner::builder().spinning(false).visible(false).build();
    let scan_btn = gtk::Button::builder()
        .label("Scan")
        .css_classes(["flyout-tab"])
        .tooltip_text("Scan for nearby Bluetooth devices")
        .build();
    scan_btn.connect_clicked(|_| bluetooth::get().toggle_discovery());
    paired_hdr.append(&devices_title);
    paired_hdr.append(&scan_spinner);
    paired_hdr.append(&scan_btn);

    let devices_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    let empty_lbl = gtk::Label::builder()
        .label("No paired devices yet — click Scan to pair")
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .wrap(true)
        .build();
    devices_card.append(&paired_hdr);
    devices_card.append(&devices_box);
    devices_card.append(&empty_lbl);
    root.append(&devices_card);

    // Nearby unpaired devices card (shown while scanning or when devices found)
    let nearby_card = flyout::card();
    nearby_card.set_visible(false);
    let nearby_title = gtk::Label::builder()
        .label("Nearby devices")
        .css_classes(["flyout-section"])
        .xalign(0.0)
        .build();
    let nearby_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    let nearby_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .max_content_height(180)
        .propagate_natural_height(true)
        .child(&nearby_box)
        .build();
    nearby_card.append(&nearby_title);
    nearby_card.append(&nearby_scroll);
    root.append(&nearby_card);

    let syncing = Rc::new(Cell::new(false));
    {
        let syncing = syncing.clone();
        power_switch.connect_active_notify(move |sw| {
            if !syncing.get() {
                bluetooth::get().set_powered(sw.is_active());
            }
        });
    }

    // Stop scanning when the flyout closes so the radio doesn't drain battery.
    root.connect_unmap(|_| bluetooth::get().stop_discovery());

    let weak = root.downgrade();
    bluetooth::get().subscribe(move |b| {
        if weak.upgrade().is_none() {
            return false;
        }
        header_icon.set_icon_name(Some(if b.powered {
            "bluetooth-active-symbolic"
        } else {
            "bluetooth-disabled-symbolic"
        }));
        status_lbl.set_text(&b.describe());
        status_lbl.set_visible(true);
        syncing.set(true);
        power_switch.set_active(b.powered);
        syncing.set(false);

        if let Some(err) = &b.last_error {
            err_lbl.set_text(err);
            err_lbl.set_visible(true);
        } else {
            err_lbl.set_visible(false);
        }

        scan_btn.set_sensitive(b.powered);
        scan_btn.set_label(if b.discovering { "Stop" } else { "Scan" });
        if b.discovering {
            scan_btn.add_css_class("active");
            scan_spinner.set_visible(true);
            scan_spinner.start();
        } else {
            scan_btn.remove_css_class("active");
            scan_spinner.stop();
            scan_spinner.set_visible(false);
        }

        while let Some(c) = devices_box.first_child() {
            devices_box.remove(&c);
        }
        empty_lbl.set_visible(b.devices.is_empty());
        for dev in &b.devices {
            let row = gtk::Button::builder()
                .css_classes(if dev.connected { vec!["flyout-item", "active"] } else { vec!["flyout-item"] })
                .sensitive(b.powered)
                .build();
            let h = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
            let icon = gtk::Image::from_icon_name(if dev.icon.is_empty() { "bluetooth-symbolic" } else { &dev.icon });
            icon.set_pixel_size(16);
            let lbl = gtk::Label::builder()
                .label(&dev.name)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            let badge_text = match (dev.connected, dev.battery) {
                (true, Some(pct)) => format!("Connected · {pct}%"),
                (true, None) => "Connected".into(),
                (false, _) => "Connect".into(),
            };
            let badge = gtk::Label::builder().label(&badge_text).css_classes(["flyout-muted"]).build();
            h.append(&icon);
            h.append(&lbl);
            h.append(&badge);
            row.set_child(Some(&h));
            let path = dev.path.clone();
            let connected = dev.connected;
            row.connect_clicked(move |_| {
                let svc = bluetooth::get();
                if connected {
                    svc.disconnect_device(&path);
                } else {
                    svc.connect_device(&path);
                }
            });
            devices_box.append(&row);
        }

        while let Some(c) = nearby_box.first_child() {
            nearby_box.remove(&c);
        }
        let show_nearby = b.powered && (!b.discovered.is_empty() || b.discovering);
        nearby_card.set_visible(show_nearby);
        if b.discovered.is_empty() && b.discovering {
            nearby_box.append(
                &gtk::Label::builder()
                    .label("Searching for nearby devices…")
                    .css_classes(["flyout-muted"])
                    .xalign(0.0)
                    .build(),
            );
        } else {
            for dev in b.discovered.iter().take(12) {
                let row = gtk::Button::builder().css_classes(["flyout-item"]).build();
                let h = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
                let icon = gtk::Image::from_icon_name(if dev.icon.is_empty() { "bluetooth-symbolic" } else { &dev.icon });
                icon.set_pixel_size(16);
                let lbl = gtk::Label::builder()
                    .label(&dev.name)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build();
                let badge = gtk::Label::builder().label("Pair").css_classes(["flyout-muted"]).build();
                h.append(&icon);
                h.append(&lbl);
                h.append(&badge);
                row.set_child(Some(&h));
                let path = dev.path.clone();
                row.connect_clicked(move |_| bluetooth::get().pair_and_connect(&path));
                nearby_box.append(&row);
            }
        }
        true
    });

    if !click_cmd.trim().is_empty() {
        let cmd = click_cmd.to_owned();
        let host = Rc::downgrade(host);
        root.append(&flyout::footer_action("Bluetooth settings…", "preferences-system-symbolic", move || {
            crate::services::run_command(&cmd);
            if let Some(h) = host.upgrade() {
                h.close();
            }
        }));
    }

    root.upcast()
}
