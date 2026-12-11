//! The history panel behind the bell: every open notification, newest first, with Do Not
//! Disturb and "Clear all". Built when opened and destroyed when closed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::NAMESPACE_PREFIX;

use super::Notifications;
use super::card::{self, Place};

const MARGIN: i32 = 10;

#[derive(Default)]
pub struct Center {
    ui: RefCell<Option<Ui>>,
    refresh_pending: Cell<bool>,
    /// Catches clicks outside while open (the panel holds the keyboard exclusively).
    backdrop: crate::backdrop::Backdrop,
}

struct Ui {
    window: gtk::Window,
    list: gtk::Box,
    scrolled: gtk::ScrolledWindow,
    empty: gtk::Widget,
    dnd: gtk::Switch,
    clear: gtk::Button,
    ages: Option<glib::SourceId>,
}

impl Center {
    pub fn is_open(&self) -> bool {
        self.ui.borrow().is_some()
    }

    pub fn open(&self, n: &Rc<Notifications>, monitor: Option<&str>) {
        if self.is_open() {
            return;
        }
        let config = n.config.borrow().clone();
        let window = gtk::Window::builder().application(&n.app).decorated(false).resizable(false).build();
        window.add_css_class("cls-notification-center");
        window.add_css_class(if config.position.is_top() { "from-top" } else { "from-bottom" });
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-notification-center")));
        // Exclusive, so focus-follows-mouse cannot take the keyboard away; see backdrop.rs.
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(0);
        let edge = if config.position.is_top() { Edge::Top } else { Edge::Bottom };
        window.set_anchor(edge, true);
        window.set_margin(edge, MARGIN);
        let side = match config.position.side() {
            -1 => Some(Edge::Left),
            1 => Some(Edge::Right),
            _ => None,
        };
        if let Some(side) = side {
            window.set_anchor(side, true);
            window.set_margin(side, MARGIN);
        }
        let monitor = monitor.map(str::to_owned).or_else(super::popups::focused_monitor);
        let gdk_monitor = monitor.as_deref().and_then(crate::switcher::gdk_monitor);
        if let Some(m) = &gdk_monitor {
            window.set_monitor(Some(m));
        }

        let panel = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).css_classes(["center"]).build();
        let header = gtk::Box::builder().spacing(8).css_classes(["center-header"]).build();
        header.append(&gtk::Label::builder().label("Notifications").css_classes(["title"]).xalign(0.0).hexpand(true).build());
        let dnd_label = gtk::Label::builder().label("Do not disturb").css_classes(["dnd-label"]).build();
        let dnd = gtk::Switch::builder().active(n.dnd()).valign(gtk::Align::Center).focusable(false).build();
        header.append(&dnd_label);
        header.append(&dnd);
        let clear = gtk::Button::builder().label("Clear all").css_classes(["clear"]).focusable(false).build();
        header.append(&clear);
        panel.append(&header);

        let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).css_classes(["list"]).build();
        // At most most of the screen; it scrolls past that.
        let max = gdk_monitor.map_or(700, |m| m.geometry().height() * 7 / 10);
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(max)
            .build();
        panel.append(&scrolled);
        let empty = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).css_classes(["empty"]).build();
        let icon = gtk::Image::from_icon_name("notifications-disabled-symbolic");
        icon.set_pixel_size(48);
        empty.append(&icon);
        empty.append(&gtk::Label::new(Some("No notifications")));
        // Same width as the cards, so the panel does not jump when the list empties.
        empty.set_size_request(config.width.clamp(200, 1000) as i32, -1);
        panel.append(&empty);
        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["center-stage"])
            .margin_top(4)
            .margin_bottom(8)
            .margin_start(6)
            .margin_end(6)
            .build();
        stage.append(&panel);
        window.set_child(Some(&stage));

        let weak = Rc::downgrade(n);
        dnd.connect_active_notify(move |s| {
            if let Some(n) = weak.upgrade() {
                n.set_dnd(s.is_active());
            }
        });
        let weak = Rc::downgrade(n);
        clear.connect_clicked(move |_| {
            if let Some(n) = weak.upgrade() {
                n.clear();
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(n);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(n) = weak.upgrade() {
                    n.close_center();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
        // Close when another window takes the keyboard (a click elsewhere).
        let was_active = Cell::new(false);
        let weak = Rc::downgrade(n);
        window.connect_is_active_notify(move |w| {
            if w.is_active() {
                was_active.set(true);
            } else if was_active.get() {
                if let Some(n) = weak.upgrade() {
                    n.close_center();
                }
            }
        });

        // Ages ("5 min") stay right while it is open.
        let weak = Rc::downgrade(n);
        let ages = glib::timeout_add_seconds_local(30, move || {
            let Some(n) = weak.upgrade() else { return glib::ControlFlow::Break };
            n.center.fill(&n);
            glib::ControlFlow::Continue
        });

        *self.ui.borrow_mut() =
            Some(Ui { window: window.clone(), list, scrolled, empty: empty.upcast(), dnd, clear, ages: Some(ages) });
        self.fill(n);
        let weak = Rc::downgrade(n);
        self.backdrop.show(&n.app, move || {
            if let Some(n) = weak.upgrade() {
                n.close_center();
            }
        });
        window.present();
        let w_weak = window.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(w) = w_weak.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
    }

    pub fn close(&self) {
        self.backdrop.hide();
        let ui = self.ui.borrow_mut().take();
        if let Some(mut ui) = ui {
            if let Some(ages) = ui.ages.take() {
                ages.remove();
            }
            ui.window.set_keyboard_mode(KeyboardMode::None);
            ui.window.remove_css_class("entering");
            ui.window.add_css_class("leaving");
            ui.window.queue_draw();
            let weak = ui.window.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(185), move || {
                if let Some(w) = weak.upgrade() {
                    w.destroy();
                    crate::memory::trim_later();
                }
            });
        }
    }

    /// Rebuild the list soon (once for a burst of changes).
    pub fn queue_refresh(&self, n: &Rc<Notifications>) {
        if !self.is_open() || self.refresh_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(n);
        glib::idle_add_local_once(move || {
            if let Some(n) = weak.upgrade() {
                n.center.refresh_pending.set(false);
                n.center.fill(&n);
            }
        });
    }

    fn fill(&self, n: &Rc<Notifications>) {
        let ui = self.ui.borrow();
        let Some(ui) = ui.as_ref() else { return };
        while let Some(child) = ui.list.first_child() {
            ui.list.remove(&child);
        }
        let notes = n.newest_first();
        for note in &notes {
            ui.list.append(&card::build(n, note, Place::History));
        }
        ui.scrolled.set_visible(!notes.is_empty());
        ui.empty.set_visible(notes.is_empty());
        ui.clear.set_sensitive(!notes.is_empty());
        if ui.dnd.is_active() != n.dnd() {
            ui.dnd.set_active(n.dnd());
        }
    }
}
