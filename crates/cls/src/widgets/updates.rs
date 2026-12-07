//! Waiting package updates (`updates`): how many, a list in the flyout, and "Update all",
//! which opens your terminal with the update command. Hidden while everything is current
//! (unless `updates.hide_when_current` is off).

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::services::updates::{self, Source, State};

use super::{BarContext, Widget};

/// Rows the flyout lists; past this it says how many more.
const MAX_ROWS: usize = 150;

pub struct Updates {
    root: gtk::Button,
}

impl Widget for Updates {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }
}

fn checked_at(state: &State) -> Option<String> {
    let t = state.checked?;
    glib::DateTime::from_unix_local(t).ok()?.format("%H:%M").ok().map(|s| s.to_string())
}

fn summary(state: &State) -> String {
    let parts: Vec<String> = [Source::System, Source::Aur, Source::Flatpak]
        .into_iter()
        .filter_map(|s| match state.count(s) {
            0 => None,
            n => Some(format!("{} {n}", s.label())),
        })
        .collect();
    let mut text = parts.join(" · ");
    if let Some(at) = checked_at(state) {
        if !text.is_empty() {
            text.push_str(" · ");
        }
        text.push_str(&format!("checked {at}"));
    }
    text
}

impl Updates {
    pub fn new(ctx: &BarContext) -> Self {
        let service = updates::get();
        service.set_config(&ctx.config.updates);
        let icon = gtk::Image::from_icon_name("software-update-available-symbolic");
        icon.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::builder().css_classes(["updates-count"]).visible(false).build();
        let content = gtk::Box::builder().orientation(ctx.orientation()).spacing(4).halign(gtk::Align::Center).build();
        content.append(&icon);
        content.append(&label);
        let root = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "updates-button"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();
        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            let terminal = crate::launcher::terminal(&ctx.config.launcher.terminal);
            root.connect_clicked(move |_| {
                let Some(flyout) = flyout.upgrade() else { return };
                let terminal = terminal.clone();
                flyout.toggle("updates", &monitor, edge, section, move |host| build_flyout(host, terminal));
            });
        }
        let hide = ctx.config.updates.hide_when_current;
        let weak = root.downgrade();
        service.subscribe(move |state| {
            let Some(root) = weak.upgrade() else { return false };
            let n = state.updates.len();
            label.set_label(&n.to_string());
            label.set_visible(n > 0);
            root.set_visible(n > 0 || !hide);
            if n > 0 {
                root.add_css_class("has-updates");
            } else {
                root.remove_css_class("has-updates");
            }
            let head = match n {
                _ if state.checking && state.checked.is_none() => "Checking for updates…".to_owned(),
                0 => "Up to date".to_owned(),
                1 => "1 update".to_owned(),
                n => format!("{n} updates"),
            };
            let detail = summary(state);
            root.set_tooltip_text(Some(&if detail.is_empty() { head } else { format!("{head}\n{detail}") }));
            true
        });
        Self { root }
    }
}

fn build_flyout(host: &Rc<crate::flyout::FlyoutHost>, terminal: String) -> gtk::Widget {
    let service = updates::get();
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(360)
        .css_classes(["flyout-updates"])
        .build();

    let refresh = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Check now")
        .css_classes(["flyout-icon-btn"])
        .build();
    let (header, _, title, subtitle) =
        crate::flyout::header("software-update-available-symbolic", "Updates", Some(" "), Some(&refresh.clone().upcast()));
    root.append(&header);

    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(380)
        .build();
    let card = crate::flyout::card();
    card.append(&scrolled);
    root.append(&card);

    let errors = gtk::Label::builder().css_classes(["flyout-muted"]).xalign(0.0).wrap(true).visible(false).build();
    root.append(&errors);

    let update_all = {
        let host = Rc::downgrade(host);
        crate::flyout::footer_action("Update all in a terminal", "utilities-terminal-symbolic", move || {
            updates::get().update_all(&terminal);
            if let Some(host) = host.upgrade() {
                host.close();
            }
        })
    };
    root.append(&update_all);

    refresh.connect_clicked(|_| updates::get().check_now());

    let weak = root.downgrade();
    service.subscribe(move |state| {
        if weak.upgrade().is_none() {
            return false;
        }
        let n = state.updates.len();
        title.set_label(&match n {
            _ if state.checking => "Checking…".to_owned(),
            0 => "Up to date".to_owned(),
            1 => "1 update".to_owned(),
            n => format!("{n} updates"),
        });
        let detail = summary(state);
        subtitle.set_label(if detail.is_empty() { "Not checked yet" } else { &detail });
        subtitle.set_visible(true);
        refresh.set_sensitive(!state.checking);
        update_all.set_sensitive(n > 0 && !state.checking);

        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        if n == 0 {
            let text = if state.checking { "Looking for updates…" } else { "Everything is up to date." };
            list.append(&gtk::Label::builder().label(text).css_classes(["flyout-muted"]).margin_top(6).margin_bottom(6).build());
        }
        for update in state.updates.iter().take(MAX_ROWS) {
            let row = gtk::Box::builder().spacing(8).css_classes(["updates-row"]).build();
            let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
            text.append(&gtk::Label::builder().label(&update.name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["updates-name"]).build());
            let versions = if update.from.is_empty() { update.to.clone() } else { format!("{} → {}", update.from, update.to) };
            if !versions.is_empty() {
                text.append(&gtk::Label::builder().label(&versions).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["flyout-muted"]).build());
            }
            row.append(&text);
            if update.source != Source::System {
                row.append(&gtk::Label::builder().label(update.source.label()).valign(gtk::Align::Center).css_classes(["updates-source"]).build());
            }
            list.append(&row);
        }
        if n > MAX_ROWS {
            list.append(&gtk::Label::builder().label(format!("and {} more", n - MAX_ROWS)).css_classes(["flyout-muted"]).build());
        }
        errors.set_label(&state.errors.join("\n"));
        errors.set_visible(!state.errors.is_empty());
        true
    });
    root.upcast()
}
