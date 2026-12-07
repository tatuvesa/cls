//! Standalone Power Menu overlay (`SUPER + X` / `cls ipc power-menu`).
//! Mirrors DMS's configurable power menu (grid or list layout, configurable actions,
//! keyboard 1..N + arrows + Enter navigation, optional second-click/Enter confirm).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Config, NAMESPACE_PREFIX, POWER_MENU_ACTIONS};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use crate::backdrop::Backdrop;

pub struct PowerMenu {
    app: gtk::Application,
    config: RefCell<Config>,
    backdrop: Backdrop,
    window: RefCell<Option<gtk::Window>>,
}

impl PowerMenu {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            backdrop: Backdrop::default(),
            window: RefCell::new(None),
        })
    }

    pub fn set_config(&self, config: &Config) {
        *self.config.borrow_mut() = config.clone();
    }

    pub fn is_open(&self) -> bool {
        self.window.borrow().is_some()
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn close(&self) {
        self.backdrop.hide();
        if let Some(w) = self.window.borrow_mut().take() {
            w.destroy();
            crate::memory::trim_later();
        }
    }

    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        let cfg = self.config.borrow().clone();
        let pm = &cfg.power_menu;

        let actions: Vec<(&'static str, &'static str, &'static str)> = pm
            .actions
            .iter()
            .filter_map(|id| POWER_MENU_ACTIONS.iter().find(|(k, _, _)| k == id).copied())
            .collect();
        let actions = if actions.is_empty() {
            POWER_MENU_ACTIONS.iter().copied().take(6).collect()
        } else {
            actions
        };

        let weak = Rc::downgrade(self);
        self.backdrop.show_with_dim(&self.app, cfg.theme.modal_darken_background, move || {
            if let Some(m) = weak.upgrade() {
                m.close();
            }
        });

        let window = gtk::Window::builder()
            .application(&self.app)
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("cls-power-menu");
        window.add_css_class("from-center");
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-power-menu")));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);

        if let Some(mon) = cls_hypr::monitors()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.focused).map(|m| m.name))
            && let Some(m) = crate::switcher::gdk_monitor(&mon)
        {
            window.set_monitor(Some(&m));
        }

        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["power-menu-stage"])
            .build();
        let width = if pm.grid_layout { 460 } else { 320 };
        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .width_request(width)
            .css_classes(["power-menu"])
            .build();

        let close_btn = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flyout-icon-btn"])
            .tooltip_text("Close (Esc)")
            .build();
        {
            let weak = Rc::downgrade(self);
            close_btn.connect_clicked(move |_| {
                if let Some(m) = weak.upgrade() {
                    m.close();
                }
            });
        }
        let (header, _, _, subtitle) = crate::flyout::header(
            "system-shutdown-symbolic",
            "Power",
            Some("1–N or arrows + Enter  ·  Esc to close"),
            Some(&close_btn.upcast()),
        );
        panel.append(&header);

        let selected = Rc::new(Cell::new(
            actions
                .iter()
                .position(|(id, _, _)| *id == pm.default_action)
                .unwrap_or(0),
        ));
        let armed: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
        let buttons: Rc<RefCell<Vec<gtk::Button>>> = Rc::new(RefCell::new(Vec::new()));

        let update_styles = {
            let buttons = buttons.clone();
            let selected = selected.clone();
            let armed = armed.clone();
            let subtitle = subtitle.clone();
            let actions = actions.clone();
            move || {
                let sel = selected.get();
                let arm = armed.get();
                for (i, btn) in buttons.borrow().iter().enumerate() {
                    if i == sel {
                        btn.add_css_class("selected");
                    } else {
                        btn.remove_css_class("selected");
                    }
                    if arm == Some(i) {
                        btn.add_css_class("confirm");
                    } else {
                        btn.remove_css_class("confirm");
                    }
                }
                if let Some(i) = arm
                    && let Some((_, label, _)) = actions.get(i)
                {
                    subtitle.set_text(&format!("Click or press Enter again to {label}"));
                } else {
                    subtitle.set_text("1–N or arrows + Enter  ·  Esc to close");
                }
            }
        };

        let trigger = {
            let weak = Rc::downgrade(self);
            let armed = armed.clone();
            let selected = selected.clone();
            let cfg = cfg.clone();
            let actions = actions.clone();
            let update_styles = update_styles.clone();
            Rc::new(move |idx: usize| {
                let Some((id, _, _)) = actions.get(idx) else { return };
                selected.set(idx);
                let destructive = matches!(*id, "logout" | "suspend" | "hibernate" | "reboot" | "reboot-uefi" | "poweroff");
                if cfg.power_menu.confirm && destructive && armed.get() != Some(idx) {
                    armed.set(Some(idx));
                    update_styles();
                    return;
                }
                if let Some(m) = weak.upgrade() {
                    m.close();
                }
                execute_action(id, &cfg);
            })
        };

        if pm.grid_layout {
            let flow = gtk::FlowBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .homogeneous(true)
                .min_children_per_line(3)
                .max_children_per_line(3)
                .column_spacing(8)
                .row_spacing(8)
                .build();
            for (i, (_, label, icon_name)) in actions.iter().enumerate() {
                let tile = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(6)
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Center)
                    .build();
                let icon = gtk::Image::from_icon_name(icon_name);
                icon.set_pixel_size(28);
                let lbl = gtk::Label::builder()
                    .label(*label)
                    .css_classes(["power-tile-label"])
                    .justify(gtk::Justification::Center)
                    .build();
                let num = gtk::Label::builder()
                    .label(format!("{}", i + 1))
                    .css_classes(["flyout-muted"])
                    .build();
                tile.append(&icon);
                tile.append(&lbl);
                tile.append(&num);

                let btn = gtk::Button::builder()
                    .child(&tile)
                    .css_classes(["power-tile"])
                    .build();
                let trig = trigger.clone();
                btn.connect_clicked(move |_| trig(i));
                buttons.borrow_mut().push(btn.clone());
                let child = gtk::FlowBoxChild::builder().focusable(false).child(&btn).build();
                flow.insert(&child, -1);
            }
            panel.append(&flow);
        } else {
            let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
            for (i, (_, label, icon_name)) in actions.iter().enumerate() {
                let row = gtk::Box::builder().spacing(10).valign(gtk::Align::Center).build();
                let icon = gtk::Image::from_icon_name(icon_name);
                icon.set_pixel_size(18);
                let lbl = gtk::Label::builder().label(*label).xalign(0.0).hexpand(true).build();
                let num = gtk::Label::builder().label(format!("{}", i + 1)).css_classes(["flyout-muted"]).build();
                row.append(&icon);
                row.append(&lbl);
                row.append(&num);
                let btn = gtk::Button::builder().child(&row).css_classes(["power-tile"]).build();
                let trig = trigger.clone();
                btn.connect_clicked(move |_| trig(i));
                buttons.borrow_mut().push(btn.clone());
                list.append(&btn);
            }
            panel.append(&list);
        }

        update_styles();
        stage.append(&panel);
        window.set_child(Some(&stage));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let count = actions.len();
        let cols = if pm.grid_layout { 3i32 } else { 1i32 };
        let trig = trigger.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(m) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Escape => {
                    if armed.get().is_some() {
                        armed.set(None);
                        update_styles();
                    } else {
                        m.close();
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                    trig(selected.get());
                    glib::Propagation::Stop
                }
                gdk::Key::Left if cols > 1 => {
                    let next = (selected.get() as i32 - 1).rem_euclid(count as i32) as usize;
                    selected.set(next);
                    armed.set(None);
                    update_styles();
                    glib::Propagation::Stop
                }
                gdk::Key::Right | gdk::Key::Tab => {
                    let next = (selected.get() + 1) % count;
                    selected.set(next);
                    armed.set(None);
                    update_styles();
                    glib::Propagation::Stop
                }
                gdk::Key::Up => {
                    let next = (selected.get() as i32 - cols).rem_euclid(count as i32) as usize;
                    selected.set(next);
                    armed.set(None);
                    update_styles();
                    glib::Propagation::Stop
                }
                gdk::Key::Down => {
                    let next = (selected.get() as i32 + cols).rem_euclid(count as i32) as usize;
                    selected.set(next);
                    armed.set(None);
                    update_styles();
                    glib::Propagation::Stop
                }
                _ => {
                    if let Some(ch) = key.to_unicode()
                        && let Some(d) = ch.to_digit(10)
                        && d >= 1
                        && (d as usize) <= count
                    {
                        trig((d as usize) - 1);
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                }
            }
        });
        window.add_controller(keys);

        window.present();
        let w_weak = window.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(w) = w_weak.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
        *self.window.borrow_mut() = Some(window);
    }
}

fn execute_action(id: &str, cfg: &Config) {
    match id {
        "lock" => {
            let cmd = if cfg.power.lock_command.trim().is_empty() {
                "loginctl lock-session"
            } else {
                cfg.power.lock_command.trim()
            };
            crate::services::run_command(cmd);
        }
        "logout" => {
            let _ = cls_hypr::dispatch("hl.dsp.exit()");
        }
        "suspend" => {
            if cfg.power.lock_before_suspend && !cfg.power.lock_command.trim().is_empty() {
                crate::services::run_command(cfg.power.lock_command.trim());
            }
            crate::services::run_command(&format!("systemctl {}", cfg.power.suspend_action.systemctl_arg()));
        }
        "hibernate" => crate::services::run_command("systemctl hibernate"),
        "reboot" => crate::services::run_command("systemctl reboot"),
        "reboot-uefi" => crate::services::run_command("systemctl reboot --firmware-setup"),
        "poweroff" => crate::services::run_command("systemctl poweroff"),
        "restart" => {
            let exe = crate::self_exe();
            let _ = std::process::Command::new("sh")
                .args(["-c", &format!("sleep 0.2 && {} run", cls_hypr::lua::shell_quote(&exe.to_string_lossy()))])
                .spawn();
            if let Some(app) = gtk::gio::Application::default() {
                app.quit();
            }
        }
        _ => {}
    }
}
