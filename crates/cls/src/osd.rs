//! On-screen display (OSD) pill for volume, brightness and power profile changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Config, NAMESPACE_PREFIX};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

struct Ui {
    window: gtk::Window,
    icon: gtk::Image,
    title: gtk::Label,
    value: gtk::Label,
    bar: gtk::ProgressBar,
}

pub struct Osd {
    app: gtk::Application,
    config: RefCell<Config>,
    ui: RefCell<Option<Ui>>,
    timer: RefCell<Option<glib::SourceId>>,
    generation: Cell<u64>,
}

impl Osd {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            ui: RefCell::new(None),
            timer: RefCell::new(None),
            generation: Cell::new(0),
        })
    }

    pub fn set_config(&self, config: &Config) {
        *self.config.borrow_mut() = config.clone();
    }

    pub fn show_volume(self: &Rc<Self>, volume: u32, muted: bool, icon_name: &str, max: u32) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.volume {
            return;
        }
        let value = if muted {
            "Muted".to_owned()
        } else if opts.show_percentage {
            format!("{volume}%")
        } else {
            String::new()
        };
        let frac = if muted { 0.0 } else { (f64::from(volume) / f64::from(max.max(100))).clamp(0.0, 1.0) };
        self.show_inner(icon_name, "Volume", &value, Some(frac));
    }

    pub fn show_brightness(self: &Rc<Self>, percent: u32) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.brightness {
            return;
        }
        let value = if opts.show_percentage { format!("{percent}%") } else { String::new() };
        let frac = (f64::from(percent) / 100.0).clamp(0.0, 1.0);
        self.show_inner("display-brightness-symbolic", "Brightness", &value, Some(frac));
    }

    pub fn show_power_profile(self: &Rc<Self>, profile: &str) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.power_profile {
            return;
        }
        let label = crate::services::power::PowerState::label(profile);
        let icon = crate::services::power::PowerState::icon_name(profile);
        self.show_inner(icon, "Power profile", label, None);
    }

    pub fn show_camera(self: &Rc<Self>, enabled: bool) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.camera {
            return;
        }
        let (icon, value) = if enabled {
            ("camera-web-symbolic", "Enabled")
        } else {
            ("camera-disabled-symbolic", "Disabled")
        };
        self.show_inner(icon, "Camera", value, None);
    }

    pub fn show_mic_mute(self: &Rc<Self>, muted: bool) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.volume {
            return;
        }
        let (icon, value) = if muted {
            ("microphone-sensitivity-muted-symbolic", "Muted")
        } else {
            ("audio-input-microphone-symbolic", "Active")
        };
        self.show_inner(icon, "Microphone", value, None);
    }

    pub fn show_keyboard_backlight(self: &Rc<Self>, current: i32, max: i32) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.keyboard_backlight || max <= 0 {
            return;
        }
        let current = current.clamp(0, max);
        let frac = (f64::from(current) / f64::from(max)).clamp(0.0, 1.0);
        let pct = (frac * 100.0).round() as u32;
        let value = if current == 0 {
            "Off".to_owned()
        } else if opts.show_percentage {
            format!("{pct}%")
        } else {
            String::new()
        };
        self.show_inner("keyboard-brightness-symbolic", "Keyboard backlight", &value, Some(frac));
    }

    pub fn show_airplane_mode(self: &Rc<Self>, enabled: bool) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.airplane_mode {
            return;
        }
        let (icon, value) = if enabled {
            ("airplane-mode-symbolic", "On")
        } else {
            ("airplane-mode-disabled-symbolic", "Off")
        };
        self.show_inner(icon, "Airplane mode", value, None);
    }

    pub fn show_touchpad(self: &Rc<Self>, enabled: bool) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.touchpad {
            return;
        }
        let (icon, value) = if enabled {
            ("input-touchpad-symbolic", "Enabled")
        } else {
            ("touchpad-disabled-symbolic", "Disabled")
        };
        self.show_inner(icon, "Touchpad", value, None);
    }

    pub fn show_caps_lock(self: &Rc<Self>, enabled: bool) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.caps_lock {
            return;
        }
        let (icon, value) = if enabled {
            ("go-up-symbolic", "On")
        } else {
            ("input-keyboard-symbolic", "Off")
        };
        self.show_inner(icon, "Caps Lock", value, None);
    }

    pub fn show_fn_lock(self: &Rc<Self>, enabled: bool) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled || !opts.fn_lock {
            return;
        }
        let (icon, value) = if enabled {
            ("changes-prevent-symbolic", "On")
        } else {
            ("changes-allow-symbolic", "Off")
        };
        self.show_inner(icon, "Fn Lock", value, None);
    }

    pub fn show_test(self: &Rc<Self>) {
        self.show_inner("audio-volume-high-symbolic", "Volume", "65%", Some(0.65));
    }

    pub fn show_status(self: &Rc<Self>, icon_name: &str, title: &str, value: &str) {
        self.show_inner(icon_name, title, value, None);
    }

    fn show_inner(self: &Rc<Self>, icon_name: &str, title: &str, value: &str, fraction: Option<f64>) {
        let opts = self.config.borrow().osd.clone();
        if !opts.enabled {
            return;
        }
        if let Some(src) = self.timer.borrow_mut().take() {
            src.remove();
        }
        let is_new = self.ui.borrow().is_none();
        if is_new {
            let ui = self.build(&opts);
            *self.ui.borrow_mut() = Some(ui);
        }
        if let Some(ui) = self.ui.borrow().as_ref() {
            ui.window.remove_css_class("leaving");
            ui.icon.set_icon_name(Some(icon_name));
            ui.title.set_text(title);
            ui.value.set_text(value);
            ui.value.set_visible(!value.is_empty());
            if let Some(f) = fraction {
                ui.bar.set_fraction(f);
                ui.bar.set_visible(true);
            } else {
                ui.bar.set_visible(false);
            }
            ui.window.present();
            if is_new {
                let w_weak = ui.window.downgrade();
                glib::timeout_add_local_once(Duration::from_millis(16), move || {
                    if let Some(w) = w_weak.upgrade() {
                        w.remove_css_class("entering");
                        w.queue_draw();
                    }
                });
            }
        }
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(u64::from(opts.duration_ms.clamp(300, 10_000))), move || {
            let Some(osd) = weak.upgrade() else { return };
            if osd.generation.get() != generation {
                return;
            }
            osd.close_animated(generation);
        });
        *self.timer.borrow_mut() = Some(id);
    }

    fn close_animated(self: &Rc<Self>, generation: u64) {
        let exit_ms = u64::from(self.config.borrow().theme.effective_animation_ms().min(220));
        if exit_ms == 0 {
            self.close();
            return;
        }
        if let Some(ui) = self.ui.borrow().as_ref() {
            ui.window.remove_css_class("entering");
            ui.window.add_css_class("leaving");
            ui.window.queue_draw();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(exit_ms + 20), move || {
            let Some(osd) = weak.upgrade() else { return };
            if osd.generation.get() != generation {
                return;
            }
            osd.close();
        });
        *self.timer.borrow_mut() = Some(id);
    }

    pub fn close(&self) {
        if let Some(src) = self.timer.borrow_mut().take() {
            src.remove();
        }
        // Take out before destroy() so any synchronous signal never sees a borrowed RefCell.
        if let Some(ui) = self.ui.borrow_mut().take() {
            ui.window.destroy();
            crate::memory::trim_later();
        }
    }

    fn build(&self, opts: &cls_config::Osd) -> Ui {
        let window = gtk::Window::builder()
            .application(&self.app)
            .decorated(false)
            .resizable(false)
            .build();
        let dir_class = match (opts.position.is_top(), opts.position.side()) {
            (true, -1) => "from-top-left",
            (true, 1) => "from-top-right",
            (true, _) => "from-top",
            (false, -1) => "from-bottom-left",
            (false, 1) => "from-bottom-right",
            (false, _) => "from-bottom",
        };
        window.add_css_class("cls-osd");
        window.add_css_class(dir_class);
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-osd")));
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);

        if let Some(name) = cls_hypr::monitors().ok().and_then(|ms| ms.into_iter().find(|m| m.focused).map(|m| m.name))
            && let Some(m) = crate::switcher::gdk_monitor(&name)
        {
            window.set_monitor(Some(&m));
        }

        let edge = if opts.position.is_top() { Edge::Top } else { Edge::Bottom };
        window.set_anchor(edge, true);
        window.set_margin(edge, 32);
        match opts.position.side() {
            -1 => {
                window.set_anchor(Edge::Left, true);
                window.set_margin(Edge::Left, 24);
            }
            1 => {
                window.set_anchor(Edge::Right, true);
                window.set_margin(Edge::Right, 24);
            }
            _ => {}
        }

        let width = (opts.width as i32).clamp(160, 600);
        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .css_classes(["osd"])
            .width_request(width)
            .build();

        let top = gtk::Box::builder().spacing(10).valign(gtk::Align::Center).build();
        let icon = gtk::Image::builder().pixel_size(22).css_classes(["osd-icon"]).build();
        let title = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["osd-title"]).build();
        let value = gtk::Label::builder().xalign(1.0).css_classes(["osd-value"]).build();
        top.append(&icon);
        top.append(&title);
        top.append(&value);

        let bar = gtk::ProgressBar::builder().css_classes(["osd-bar"]).build();
        panel.append(&top);
        panel.append(&bar);
        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["osd-stage"])
            .margin_top(16)
            .margin_bottom(16)
            .margin_start(16)
            .margin_end(16)
            .build();
        stage.append(&panel);
        window.set_child(Some(&stage));

        Ui { window, icon, title, value, bar }
    }
}
