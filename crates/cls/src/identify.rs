//! `cls ipc displays identify`: a large label on every output for a few seconds, so the
//! names in Settings → Displays can be matched to the screens. Clicks pass through.
use std::{cell::RefCell, rc::Rc, time::Duration};

use gtk4 as gtk;
use gtk4::{gdk, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

const SHOW_FOR: Duration = Duration::from_secs(4);

#[derive(Default)]
pub struct Identify {
    windows: RefCell<Vec<gtk::Window>>,
    timer: RefCell<Option<glib::SourceId>>,
}

impl Identify {
    pub fn show(self: &Rc<Self>, app: &gtk::Application) {
        self.hide();
        let Some(display) = gdk::Display::default() else { return };
        let hypr = cls_hypr::monitors().unwrap_or_default();
        let monitors = display.monitors();
        let mut windows = Vec::new();
        for output in (0..monitors.n_items()).filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>()) {
            let Some(name) = output.connector() else { continue };
            let window = gtk::Window::builder().application(app).decorated(false).build();
            window.init_layer_shell();
            window.set_namespace(Some("cls-identify"));
            window.set_monitor(Some(&output));
            window.set_layer(Layer::Overlay);
            window.set_keyboard_mode(KeyboardMode::None);
            window.add_css_class("cls-identify");
            let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
            content.append(&gtk::Label::builder().label(name.as_str()).css_classes(["name"]).build());
            if let Some(m) = hypr.iter().find(|m| m.name == name) {
                let model = [m.make.as_str(), m.model.as_str()].join(" ").trim().to_owned();
                let mode = format!("{} × {} @ {:.0} Hz · scale {}", m.width, m.height, m.refresh_rate, m.scale);
                for line in [model, mode].into_iter().filter(|l| !l.is_empty()) {
                    content.append(&gtk::Label::builder().label(line).css_classes(["detail"]).build());
                }
            }
            window.set_child(Some(&content));
            window.connect_realize(|w| {
                if let Some(s) = w.surface() {
                    s.set_input_region(Some(&gtk::cairo::Region::create()));
                }
            });
            window.present();
            windows.push(window);
        }
        *self.windows.borrow_mut() = windows;
        let weak = Rc::downgrade(self);
        *self.timer.borrow_mut() = Some(glib::timeout_add_local_once(SHOW_FOR, move || {
            if let Some(this) = weak.upgrade() {
                this.timer.borrow_mut().take();
                this.hide();
            }
        }));
    }

    pub fn hide(&self) {
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
        for window in self.windows.borrow_mut().drain(..) {
            window.destroy();
        }
    }
}
