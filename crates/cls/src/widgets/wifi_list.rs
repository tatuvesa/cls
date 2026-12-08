//! The Wi-Fi network list in the network flyout: nearby networks best first, joining one
//! (asking for its password in place), and disconnecting from or forgetting saved ones.
//!
//! Rows are kept per network and updated in place, so a scan never wipes a password
//! being typed; the order only changes while the pointer is off the list and no row is
//! open, so a row never moves away from under a click.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::flyout;
use crate::services::network::signal_icon;
use crate::services::wifi::{self, Join, Link, Security, Wifi, WifiNetwork};

/// How long "Forget" waits for the confirming second click.
const CONFIRM: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Detail {
    Password,
    Actions,
    Note,
}

struct Row {
    root: gtk::Box,
    button: gtk::Button,
    signal: gtk::Image,
    name: gtk::Label,
    lock: gtk::Image,
    status: gtk::Label,
    more: gtk::Button,
    detail: gtk::Box,
    password: gtk::Box,
    entry: gtk::PasswordEntry,
    actions: gtk::Box,
    primary: gtk::Button,
    forget: gtk::Button,
    note: gtk::Label,
    error: gtk::Label,
    net: RefCell<Option<WifiNetwork>>,
    /// A problem with the typed password, found before asking NetworkManager.
    hint: RefCell<Option<&'static str>>,
    confirm: RefCell<Option<glib::SourceId>>,
}

impl Drop for Row {
    fn drop(&mut self) {
        if let Some(id) = self.confirm.borrow_mut().take() {
            id.remove();
        }
    }
}

struct View {
    service: Weak<wifi::Service>,
    list: gtk::Box,
    rows: RefCell<HashMap<String, Rc<Row>>>,
    open: RefCell<Option<(String, Detail)>>,
    hover: Cell<bool>,
    last: RefCell<Wifi>,
}

/// The "Wi-Fi networks" card. Hidden while there is no Wi-Fi device or Wi-Fi is off; the
/// list (and its scanning) stops when the card goes away.
pub fn card() -> gtk::Box {
    let service = wifi::open();
    let card = flyout::card();
    card.add_css_class("wifi-list");
    card.set_visible(false);

    let head = gtk::Box::builder().spacing(6).build();
    let title = gtk::Label::builder()
        .label("Wi-Fi networks")
        .css_classes(["flyout-section"])
        .xalign(0.0)
        .hexpand(true)
        .build();
    let spinner = gtk::Spinner::builder().visible(false).tooltip_text("Looking for networks").build();
    let refresh = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .css_classes(["flyout-icon-btn"])
        .tooltip_text("Look for networks again")
        .valign(gtk::Align::Center)
        .build();
    head.append(&title);
    head.append(&spinner);
    head.append(&refresh);

    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(300)
        // A scrollbar beside the rows, not over their buttons.
        .overlay_scrolling(false)
        .child(&list)
        .build();
    let empty = gtk::Label::builder().css_classes(["flyout-muted"]).xalign(0.0).build();
    card.append(&head);
    card.append(&scroller);
    card.append(&empty);

    let view = Rc::new(View {
        service: Rc::downgrade(&service),
        list,
        rows: RefCell::default(),
        open: RefCell::default(),
        hover: Cell::new(false),
        last: RefCell::default(),
    });

    let w = Rc::downgrade(&view);
    refresh.connect_clicked(move |_| {
        if let Some(s) = w.upgrade().and_then(|v| v.service.upgrade()) {
            s.scan();
        }
    });

    let motion = gtk::EventControllerMotion::new();
    let w = Rc::downgrade(&view);
    motion.connect_enter(move |_, _, _| {
        if let Some(v) = w.upgrade() {
            v.hover.set(true);
        }
    });
    let w = Rc::downgrade(&view);
    motion.connect_leave(move |_| {
        if let Some(v) = w.upgrade() {
            v.hover.set(false);
            v.render();
        }
    });
    scroller.add_controller(motion);

    let card_weak = card.downgrade();
    service.subscribe(move |w| {
        let Some(card) = card_weak.upgrade() else { return false };
        card.set_visible(w.device && w.enabled);
        spinner.set_visible(w.scanning);
        spinner.set_spinning(w.scanning);
        refresh.set_visible(!w.scanning);
        empty.set_visible(w.networks.is_empty());
        empty.set_label(if w.scanning { "Looking for networks…" } else { "No networks found" });
        view.update(w);
        true
    });

    // The card holds the service: it scans while the flyout is open.
    card.connect_destroy(move |_| {
        let _ = &service;
    });
    card
}

impl View {
    fn update(self: &Rc<Self>, w: &Wifi) {
        let before = std::mem::replace(&mut *self.last.borrow_mut(), w.clone());
        // A join that failed opens its row again, with the reason (and the password
        // field when the password was probably wrong).
        if w.join != before.join
            && let Some(Join::Failed { ssid, wrong_password, .. }) = &w.join
        {
            let secured = w.networks.iter().any(|n| &n.ssid == ssid && n.security.needs_password());
            let detail = if *wrong_password && secured { Detail::Password } else { Detail::Actions };
            *self.open.borrow_mut() = Some((ssid.clone(), detail));
            self.render();
            if detail == Detail::Password
                && let Some(row) = self.row(ssid)
            {
                row.entry.grab_focus();
            }
            return;
        }
        self.render();
    }

    fn render(self: &Rc<Self>) {
        let w = self.last.borrow().clone();
        let names: HashSet<&str> = w.networks.iter().map(|n| n.ssid.as_str()).collect();
        if self.open.borrow().as_ref().is_some_and(|(s, _)| !names.contains(s.as_str())) {
            *self.open.borrow_mut() = None;
        }
        let open = self.open.borrow().clone();
        let mut rows = self.rows.borrow_mut();
        rows.retain(|ssid, row| {
            let keep = names.contains(ssid.as_str());
            if !keep {
                self.list.remove(&row.root);
            }
            keep
        });
        for net in &w.networks {
            let row = rows.entry(net.ssid.clone()).or_insert_with(|| {
                let row = Row::new(self, &net.ssid);
                self.list.append(&row.root);
                row
            });
            let detail = open.as_ref().filter(|(s, _)| *s == net.ssid).map(|(_, d)| *d);
            row.show(net, w.join.as_ref(), detail);
        }
        if !self.hover.get() && open.is_none() {
            let mut prev: Option<gtk::Widget> = None;
            for net in &w.networks {
                let root = rows[&net.ssid].root.clone().upcast::<gtk::Widget>();
                self.list.reorder_child_after(&root, prev.as_ref());
                prev = Some(root);
            }
        }
    }

    fn row(&self, ssid: &str) -> Option<Rc<Row>> {
        self.rows.borrow().get(ssid).cloned()
    }

    fn service(&self) -> Option<Rc<wifi::Service>> {
        self.service.upgrade()
    }

    fn clicked(self: &Rc<Self>, ssid: &str) {
        let Some(net) = self.row(ssid).and_then(|r| r.net.borrow().clone()) else { return };
        match net.link {
            Link::Connecting => {}
            Link::Connected => self.toggle(ssid, Detail::Actions),
            Link::None if net.saved || net.security == Security::Open => {
                self.close();
                if let Some(s) = self.service() {
                    s.connect(ssid, None);
                }
            }
            Link::None if net.security == Security::Enterprise => self.toggle(ssid, Detail::Note),
            Link::None => self.toggle(ssid, Detail::Password),
        }
    }

    fn toggle(self: &Rc<Self>, ssid: &str, detail: Detail) {
        let same = self.open.borrow().as_ref().is_some_and(|(s, d)| s == ssid && *d == detail);
        *self.open.borrow_mut() = (!same).then(|| (ssid.to_owned(), detail));
        self.render();
        if !same
            && detail == Detail::Password
            && let Some(row) = self.row(ssid)
        {
            row.entry.grab_focus();
        }
    }

    fn close(self: &Rc<Self>) {
        self.open.borrow_mut().take();
        self.render();
    }

    fn join(self: &Rc<Self>, ssid: &str) {
        let Some(row) = self.row(ssid) else { return };
        let Some(net) = row.net.borrow().clone() else { return };
        let password = row.entry.text();
        if let Err(why) = wifi::check_password(net.security, &password) {
            row.hint.replace(Some(why));
            self.render();
            return;
        }
        row.entry.set_text("");
        self.close();
        if let Some(s) = self.service() {
            s.connect(ssid, Some(&password));
        }
    }

    fn primary(self: &Rc<Self>, ssid: &str) {
        let Some(net) = self.row(ssid).and_then(|r| r.net.borrow().clone()) else { return };
        self.close();
        let Some(s) = self.service() else { return };
        if net.link == Link::None {
            s.connect(ssid, None);
        } else {
            s.disconnect();
        }
    }

    /// The first click asks, the second (within a few seconds) forgets.
    fn forget(self: &Rc<Self>, ssid: &str) {
        let Some(row) = self.row(ssid) else { return };
        // Taken first: closing redraws the row, which needs the cell again.
        let asked = row.confirm.borrow_mut().take();
        if let Some(id) = asked {
            id.remove();
            self.close();
            if let Some(s) = self.service() {
                s.forget(ssid);
            }
            return;
        }
        row.forget.set_label("Click again to forget");
        row.forget.add_css_class("confirm");
        let w = Rc::downgrade(&row);
        let id = glib::timeout_add_local_once(CONFIRM, move || {
            if let Some(row) = w.upgrade() {
                row.confirm.borrow_mut().take();
                row.reset_forget();
            }
        });
        row.confirm.replace(Some(id));
    }
}

impl Row {
    fn new(view: &Rc<View>, ssid: &str) -> Rc<Self> {
        let signal = gtk::Image::builder().pixel_size(16).build();
        let name = gtk::Label::builder()
            .label(ssid)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let lock = gtk::Image::builder()
            .gicon(&crate::apps::first_themed(&[
                "network-wireless-encrypted-symbolic",
                "changes-prevent-symbolic",
                "system-lock-screen-symbolic",
            ]))
            .pixel_size(12)
            .css_classes(["flyout-muted"])
            .build();
        let status = gtk::Label::builder().css_classes(["flyout-muted"]).build();
        let content = gtk::Box::builder().spacing(8).build();
        content.append(&signal);
        content.append(&name);
        content.append(&status);
        content.append(&lock);
        let button = gtk::Button::builder().child(&content).css_classes(["flyout-item"]).hexpand(true).build();
        let more = gtk::Button::builder()
            .icon_name("view-more-symbolic")
            .css_classes(["flyout-icon-btn"])
            .tooltip_text("Options")
            .valign(gtk::Align::Center)
            .build();
        let line = gtk::Box::builder().spacing(4).build();
        line.append(&button);
        line.append(&more);

        let entry = gtk::PasswordEntry::builder()
            .show_peek_icon(true)
            .placeholder_text("Password")
            .hexpand(true)
            .build();
        let join = gtk::Button::builder().label("Join").css_classes(["flyout-tab"]).build();
        let password = gtk::Box::builder().spacing(6).build();
        password.append(&entry);
        password.append(&join);

        let primary = gtk::Button::builder().css_classes(["flyout-tab"]).build();
        let forget = gtk::Button::builder().label("Forget").css_classes(["flyout-tab"]).build();
        let actions = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
        actions.append(&primary);
        actions.append(&forget);

        let note = gtk::Label::builder()
            .label("This network needs a user name or a certificate: set it up in your network settings.")
            .css_classes(["flyout-muted"])
            .xalign(0.0)
            .wrap(true)
            .build();
        let error = gtk::Label::builder().css_classes(["flyout-error"]).xalign(0.0).wrap(true).build();
        let detail = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(4)
            .margin_end(4)
            .margin_bottom(4)
            .visible(false)
            .build();
        detail.append(&password);
        detail.append(&actions);
        detail.append(&note);
        detail.append(&error);

        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
        root.append(&line);
        root.append(&detail);

        let on = |f: fn(&Rc<View>, &str)| {
            let (w, ssid) = (Rc::downgrade(view), ssid.to_owned());
            move || {
                if let Some(v) = w.upgrade() {
                    f(&v, &ssid);
                }
            }
        };
        let f = on(View::clicked);
        button.connect_clicked(move |_| f());
        let f = on(|v, s| v.toggle(s, Detail::Actions));
        more.connect_clicked(move |_| f());
        let f = on(View::join);
        entry.connect_activate(move |_| f());
        let f = on(View::join);
        join.connect_clicked(move |_| f());
        let f = on(View::primary);
        primary.connect_clicked(move |_| f());
        let f = on(View::forget);
        forget.connect_clicked(move |_| f());

        let row = Rc::new(Row {
            root,
            button,
            signal,
            name,
            lock,
            status,
            more,
            detail,
            password,
            entry,
            actions,
            primary,
            forget,
            note,
            error,
            net: RefCell::default(),
            hint: RefCell::default(),
            confirm: RefCell::default(),
        });
        // Typing again clears the complaint about the last password.
        let w = Rc::downgrade(&row);
        row.entry.connect_changed(move |_| {
            if let Some(row) = w.upgrade()
                && row.hint.take().is_some()
            {
                row.error.set_visible(false);
            }
        });
        row
    }

    fn show(&self, net: &WifiNetwork, join: Option<&Join>, detail: Option<Detail>) {
        self.net.replace(Some(net.clone()));
        self.signal.set_icon_name(Some(signal_icon(net.strength)));
        self.name.set_label(&net.ssid);
        self.lock.set_visible(net.security != Security::Open);
        let status = match net.link {
            Link::Connected => "Connected",
            Link::Connecting => "Connecting…",
            Link::None if net.saved => "Saved",
            Link::None => "",
        };
        self.status.set_label(status);
        self.status.set_visible(!status.is_empty());
        if net.link == Link::Connected {
            self.button.add_css_class("active");
        } else {
            self.button.remove_css_class("active");
        }
        // On the small icons: a tooltip on the whole row covered the password field.
        self.signal.set_tooltip_text(Some(&format!("Signal {}%", net.strength)));
        self.lock.set_tooltip_text(Some(net.security.label()));
        self.more.set_visible(net.saved || net.link == Link::Connected);

        self.detail.set_visible(detail.is_some());
        self.password.set_visible(detail == Some(Detail::Password));
        self.actions.set_visible(detail == Some(Detail::Actions));
        self.note.set_visible(detail == Some(Detail::Note));
        self.primary.set_label(if net.link == Link::None { "Connect" } else { "Disconnect" });
        self.forget.set_visible(net.saved);
        if detail.is_none() {
            if let Some(id) = self.confirm.borrow_mut().take() {
                id.remove();
            }
            self.reset_forget();
        }
        let failed = match join {
            Some(Join::Failed { ssid, message, .. }) if *ssid == net.ssid => Some(message.as_str()),
            _ => None,
        };
        let error = (*self.hint.borrow()).or(failed).filter(|_| detail.is_some());
        self.error.set_label(error.unwrap_or(""));
        self.error.set_visible(error.is_some());
    }

    fn reset_forget(&self) {
        self.forget.set_label("Forget");
        self.forget.remove_css_class("confirm");
    }
}
