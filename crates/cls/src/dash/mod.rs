//! The dash (`SUPER + Y` / `cls ipc dash`), after DMS's: a popup with a wallpaper browser
//! and the media player. Each page is built the first time it is shown, and everything is
//! dropped when the dash closes.

mod media;
mod wallpapers;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Config, DashTab, NAMESPACE_PREFIX};
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use crate::backdrop::Backdrop;

const TABS: [(DashTab, &str, &str); 2] = [
    (DashTab::Wallpapers, "Wallpapers", "preferences-desktop-wallpaper-symbolic"),
    (DashTab::Media, "Media", "multimedia-player-symbolic"),
];

pub struct Dash {
    app: gtk::Application,
    config: RefCell<Config>,
    backdrop: Backdrop,
    ui: RefCell<Option<Ui>>,
}

struct Ui {
    window: gtk::Window,
    stack: gtk::Stack,
    buttons: Vec<(DashTab, gtk::ToggleButton)>,
    tab: Cell<DashTab>,
    walls: Option<Rc<wallpapers::Page>>,
    media: Option<Rc<media::Page>>,
    /// The page area, for sizing pages built later.
    size: (i32, i32),
}

impl Dash {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            backdrop: Backdrop::default(),
            ui: RefCell::new(None),
        })
    }

    pub fn set_config(self: &Rc<Self>, config: &Config) {
        let old = self.config.replace(config.clone());
        if self.is_open() && (old.dash != config.dash || old.wallpaper.directory != config.wallpaper.directory) {
            let tab = self.ui.borrow().as_ref().map(|u| u.tab.get());
            self.close();
            if config.dash.enabled {
                self.open(tab);
            }
        }
    }

    pub fn is_open(&self) -> bool {
        self.ui.borrow().is_some()
    }

    /// Open on `tab`; when open already, switch to `tab`, or close if it shows already.
    pub fn toggle(self: &Rc<Self>, tab: Option<DashTab>) {
        let shown = self.ui.borrow().as_ref().map(|u| u.tab.get());
        match (shown, tab) {
            (Some(shown), Some(tab)) if shown != tab => self.show_tab(tab),
            (Some(_), _) => self.close(),
            (None, _) => self.open(tab),
        }
    }

    pub fn close(&self) {
        self.backdrop.hide();
        let ui = self.ui.borrow_mut().take();
        if let Some(ui) = ui {
            if let Some(media) = &ui.media {
                media.set_active(false);
            }
            ui.window.destroy();
            crate::memory::trim_later();
        }
    }

    pub fn open(self: &Rc<Self>, tab: Option<DashTab>) {
        if self.is_open() {
            if let Some(tab) = tab {
                self.show_tab(tab);
            }
            return;
        }
        let config = self.config.borrow().clone();
        if !config.dash.enabled {
            return;
        }
        let monitor = cls_hypr::monitors().ok().and_then(|ms| ms.into_iter().find(|m| m.focused).map(|m| m.name));
        let gdk_monitor = monitor.as_deref().and_then(crate::switcher::gdk_monitor);
        let (mut width, mut height) = (config.dash.width.clamp(480, 4000) as i32, config.dash.height.clamp(360, 3000) as i32);
        if let Some(g) = gdk_monitor.as_ref().map(|m| m.geometry()) {
            width = width.min(g.width() - 48).max(320);
            height = height.min(g.height() - 48).max(260);
        }

        let window = gtk::Window::builder().application(&self.app).decorated(false).resizable(false).build();
        window.add_css_class("cls-dash");
        window.add_css_class("from-center");
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-dash")));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);
        if let Some(m) = &gdk_monitor {
            window.set_monitor(Some(m));
        }

        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .width_request(width)
            .height_request(height)
            .css_classes(["dash"])
            .build();

        // Tabs on the left of the header, close on the right.
        let header = gtk::Box::builder().spacing(6).css_classes(["dash-header"]).build();
        let mut buttons = Vec::new();
        let mut group: Option<gtk::ToggleButton> = None;
        for (tab, label, icon) in TABS {
            let content = gtk::Box::builder().spacing(6).build();
            content.append(&gtk::Image::from_icon_name(icon));
            content.append(&gtk::Label::new(Some(label)));
            let button = gtk::ToggleButton::builder().child(&content).css_classes(["flyout-tab", "dash-tab"]).focusable(false).build();
            if let Some(first) = &group {
                button.set_group(Some(first));
            } else {
                group = Some(button.clone());
            }
            let weak = Rc::downgrade(self);
            button.connect_toggled(move |b| {
                if b.is_active()
                    && let Some(dash) = weak.upgrade()
                {
                    dash.show_tab(tab);
                }
            });
            header.append(&button);
            buttons.push((tab, button));
        }
        header.append(&gtk::Box::builder().hexpand(true).build());
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flyout-icon-btn"])
            .tooltip_text("Close (Esc)")
            .focusable(false)
            .build();
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(dash) = weak.upgrade() {
                dash.close();
            }
        });
        header.append(&close);
        panel.append(&header);

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(config.theme.effective_animation_ms().min(250))
            .vexpand(true)
            .hexpand(true)
            .build();
        panel.append(&stack);

        let stage = gtk::Box::builder().css_classes(["dash-stage"]).build();
        stage.append(&panel);
        window.set_child(Some(&stage));

        // Size left for a page: the panel less its padding and the header.
        let pad = (14.0 * config.theme.density.padding_scale()).round() as i32;
        let size = (width - 2 * pad, height - 2 * pad - 12 - 40);

        self.add_keys(&window);
        let was_active = Cell::new(false);
        let weak = Rc::downgrade(self);
        window.connect_is_active_notify(move |w| {
            if w.is_active() {
                was_active.set(true);
            } else if was_active.get()
                && let Some(dash) = weak.upgrade()
            {
                dash.close();
            }
        });

        let tab = tab.unwrap_or(config.dash.tab);
        *self.ui.borrow_mut() =
            Some(Ui { window: window.clone(), stack, buttons, tab: Cell::new(tab), walls: None, media: None, size });
        self.show_tab(tab);

        let weak = Rc::downgrade(self);
        self.backdrop.show_with_dim(&self.app, config.theme.modal_darken_background, move || {
            if let Some(dash) = weak.upgrade() {
                dash.close();
            }
        });
        window.present();
        let w = window.clone();
        glib::timeout_add_local_once(Duration::from_millis(16), move || w.remove_css_class("entering"));
    }

    fn show_tab(self: &Rc<Self>, tab: DashTab) {
        let config = self.config.borrow().clone();
        let weak = Rc::downgrade(self);
        let on_close = move || {
            if let Some(dash) = weak.upgrade() {
                dash.close();
            }
        };
        let (stack, buttons, media) = {
            let mut ui = self.ui.borrow_mut();
            let Some(ui) = ui.as_mut() else { return };
            ui.tab.set(tab);
            match tab {
                DashTab::Wallpapers if ui.walls.is_none() => {
                    let page = wallpapers::Page::new(&config, ui.size, on_close);
                    ui.stack.add_named(&page.root(), Some(tab.as_str()));
                    ui.walls = Some(page);
                }
                DashTab::Media if ui.media.is_none() => {
                    let page = media::Page::new(ui.size);
                    ui.stack.add_named(&page.root(), Some(tab.as_str()));
                    ui.media = Some(page);
                }
                _ => {}
            }
            (ui.stack.clone(), ui.buttons.clone(), ui.media.clone())
        };
        stack.set_visible_child_name(tab.as_str());
        for (t, button) in &buttons {
            if *t == tab && !button.is_active() {
                button.set_active(true);
            }
        }
        // The media page asks the player where it is only while it is shown.
        if let Some(media) = media {
            media.set_active(tab == DashTab::Media);
        }
        self.focus_page();
    }

    fn focus_page(&self) {
        let ui = self.ui.borrow();
        let Some(ui) = ui.as_ref() else { return };
        match ui.tab.get() {
            DashTab::Wallpapers => {
                if let Some(page) = &ui.walls {
                    page.focus();
                }
            }
            DashTab::Media => {
                if let Some(page) = &ui.media {
                    page.focus();
                }
            }
        }
    }

    fn add_keys(self: &Rc<Self>, window: &gtk::Window) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(dash) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            // Switch pages: Ctrl+Tab, Ctrl+PageUp/Down, Alt+1/2.
            let step = match key {
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab if ctrl => Some(if shift { -1 } else { 1 }),
                gdk::Key::Page_Down if ctrl => Some(1),
                gdk::Key::Page_Up if ctrl => Some(-1),
                _ => None,
            };
            let current = dash.ui.borrow().as_ref().map(|u| u.tab.get());
            let Some(current) = current else { return glib::Propagation::Proceed };
            if let Some(step) = step {
                let i = TABS.iter().position(|(t, _, _)| *t == current).unwrap_or(0) as i32;
                dash.show_tab(TABS[(i + step).rem_euclid(TABS.len() as i32) as usize].0);
                return glib::Propagation::Stop;
            }
            if state.contains(gdk::ModifierType::ALT_MASK)
                && let Some(n) = key.to_unicode().and_then(|c| c.to_digit(10))
                && let Some((tab, _, _)) = TABS.get((n as usize).wrapping_sub(1))
            {
                dash.show_tab(*tab);
                return glib::Propagation::Stop;
            }
            let (walls, media) = {
                let ui = dash.ui.borrow();
                let Some(ui) = ui.as_ref() else { return glib::Propagation::Proceed };
                (ui.walls.clone(), ui.media.clone())
            };
            let handled = match current {
                DashTab::Wallpapers => walls.is_some_and(|p| p.key(key, state)),
                DashTab::Media => media.is_some_and(|p| p.key(key, state)),
            };
            if handled {
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape {
                dash.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }
}

/// "1:05" / "1:02:03" for a time in microseconds.
fn clock(us: i64) -> String {
    let s = (us.max(0) / 1_000_000) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn clock_formats() {
        assert_eq!(super::clock(0), "0:00");
        assert_eq!(super::clock(65_000_000), "1:05");
        assert_eq!(super::clock(3_723_000_000), "1:02:03");
        assert_eq!(super::clock(-5), "0:00");
    }
}
