//! Shared single-instance flyout popover host for clickable bar widgets.

use std::cell::RefCell;
use std::rc::Rc;

use cls_config::{Edge as BarEdge, NAMESPACE_PREFIX};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::backdrop::Backdrop;

pub struct FlyoutHost {
    app: gtk::Application,
    backdrop: Backdrop,
    current: RefCell<Option<(String, gtk::Window)>>,
}

impl FlyoutHost {
    pub fn new(app: &gtk::Application) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            backdrop: Backdrop::default(),
            current: RefCell::new(None),
        })
    }

    pub fn close(&self) {
        self.backdrop.hide();
        // Take out before destroy() so any synchronous signal never hits a borrowed RefCell.
        if let Some((_, window)) = self.current.borrow_mut().take() {
            window.destroy();
            crate::memory::trim_later();
        }
    }

    pub fn toggle(
        self: &Rc<Self>,
        id: &str,
        monitor: &str,
        bar_edge: BarEdge,
        align_end: bool,
        build: impl FnOnce(&Rc<Self>) -> gtk::Widget,
    ) {
        let same = self.current.borrow().as_ref().is_some_and(|(cur_id, _)| cur_id == id);
        self.close();
        if same {
            return;
        }

        let weak = Rc::downgrade(self);
        self.backdrop.show(&self.app, move || {
            if let Some(host) = weak.upgrade() {
                host.close();
            }
        });

        let window = gtk::Window::builder()
            .application(&self.app)
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("cls-flyout");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-flyout")));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(0);

        if let Some(m) = crate::switcher::gdk_monitor(monitor) {
            window.set_monitor(Some(&m));
        }

        let margin = 10;
        match bar_edge {
            BarEdge::Top => {
                window.set_anchor(Edge::Top, true);
                window.set_margin(Edge::Top, margin);
                if align_end {
                    window.set_anchor(Edge::Right, true);
                    window.set_margin(Edge::Right, margin);
                } else {
                    window.set_anchor(Edge::Left, true);
                    window.set_margin(Edge::Left, margin);
                }
            }
            BarEdge::Bottom => {
                window.set_anchor(Edge::Bottom, true);
                window.set_margin(Edge::Bottom, margin);
                if align_end {
                    window.set_anchor(Edge::Right, true);
                    window.set_margin(Edge::Right, margin);
                } else {
                    window.set_anchor(Edge::Left, true);
                    window.set_margin(Edge::Left, margin);
                }
            }
            BarEdge::Left => {
                window.set_anchor(Edge::Left, true);
                window.set_margin(Edge::Left, margin);
                window.set_anchor(if align_end { Edge::Bottom } else { Edge::Top }, true);
                window.set_margin(if align_end { Edge::Bottom } else { Edge::Top }, margin);
            }
            BarEdge::Right => {
                window.set_anchor(Edge::Right, true);
                window.set_margin(Edge::Right, margin);
                window.set_anchor(if align_end { Edge::Bottom } else { Edge::Top }, true);
                window.set_margin(if align_end { Edge::Bottom } else { Edge::Top }, margin);
            }
        }

        let content = build(self);
        let box_wrap = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["flyout"])
            .build();
        box_wrap.append(&content);
        window.set_child(Some(&box_wrap));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(host) = weak.upgrade() {
                    host.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);

        window.present();
        *self.current.borrow_mut() = Some((id.to_owned(), window));
    }
}
