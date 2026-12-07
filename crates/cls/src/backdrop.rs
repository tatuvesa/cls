//! Invisible click-catchers behind a panel that holds the keyboard (the launcher, the
//! notification history).
//!
//! Such a panel asks Hyprland for the keyboard exclusively: with `input:follow_mouse = 1`
//! Hyprland moves the keyboard to any window the pointer passes over, unless the focused
//! layer surface is exclusive. But while an exclusive surface is up, Hyprland also refuses
//! to focus a window that is clicked, so the panel never learns about a click outside it.
//! A full-screen, see-through surface under the panel on every monitor catches those clicks.
//! The catchers exist only while the panel is open.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::NAMESPACE_PREFIX;

#[derive(Default)]
pub struct Backdrop {
    windows: RefCell<Vec<gtk::Window>>,
}

impl Backdrop {
    /// Cover every monitor; a click anywhere on the cover calls `on_click`. Show the panel
    /// itself after this, so it is stacked above the cover.
    pub fn show(&self, app: &gtk::Application, on_click: impl Fn() + 'static) {
        self.show_with_dim(app, false, on_click);
    }

    pub fn show_with_dim(&self, app: &gtk::Application, dim: bool, on_click: impl Fn() + 'static) {
        self.hide();
        let Some(display) = gdk::Display::default() else { return };
        let on_click = Rc::new(on_click);
        let monitors = display.monitors();
        for monitor in (0..monitors.n_items()).filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>()) {
            let window = gtk::Window::builder().application(app).decorated(false).build();
            window.add_css_class("cls-backdrop");
            if dim {
                window.add_css_class("dim");
            }
            window.init_layer_shell();
            window.set_layer(Layer::Overlay);
            // Not matched by the blur rule.
            window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-backdrop")));
            window.set_keyboard_mode(KeyboardMode::None);
            window.set_exclusive_zone(-1);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                window.set_anchor(edge, true);
            }
            window.set_monitor(Some(&monitor));
            let click = gtk::GestureClick::builder().button(0).build();
            let f = on_click.clone();
            // After the event: `on_click` usually destroys this window.
            click.connect_pressed(move |_, _, _, _| {
                let f = f.clone();
                gtk4::glib::idle_add_local_once(move || f());
            });
            window.add_controller(click);
            window.present();
            self.windows.borrow_mut().push(window);
        }
    }

    pub fn hide(&self) {
        let windows = std::mem::take(&mut *self.windows.borrow_mut());
        for window in windows {
            window.destroy();
        }
    }
}
