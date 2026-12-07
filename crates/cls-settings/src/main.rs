//! CLS settings: a plain libadwaita window that edits ~/.config/cls/config.toml.
//!
//! It runs as its own process, started on demand (`cls settings` / SUPER+comma), so the
//! always-running shell never carries this UI in memory. Every change is written to the
//! config file shortly after it is made; the shell notices and applies it live.

mod appearance;
mod apps;
mod bars;
mod displays;
mod docks;
mod input;
mod keybinds;
mod notifications;
mod osd;
mod pages;
mod power;
mod rows;
mod theme_mode;
mod window_rules;
mod wallpaper;
mod zone_editor;
mod zones;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use cls_config::Config;
use gtk4 as gtk;
use gtk4::{gio, glib};

const APP_ID: &str = "dev.cls.Settings";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        // A second launch focuses the existing window.
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        App::build(app);
    });
    app.run_with_args::<&str>(&[])
}

/// Shared state handed to every page.
#[derive(Clone)]
pub struct Ctx {
    inner: Rc<CtxInner>,
}

struct CtxInner {
    config: RefCell<Config>,
    /// True when config.toml could not be parsed; saving is disabled so the user's file is
    /// never replaced by defaults.
    read_only: bool,
    save_pending: Cell<bool>,
    toasts: adw::ToastOverlay,
    window: adw::ApplicationWindow,
    /// Rebuilds every page (after presets or adding/removing bars).
    reload: RefCell<Option<Rc<dyn Fn()>>>,
    /// Watches config.toml for changes made elsewhere (the dock pins apps there).
    file_monitor: RefCell<Option<gio::FileMonitor>>,
    reread_pending: Cell<bool>,
    _theme_watcher: RefCell<Option<theme_mode::ThemeWatcher>>,
    edit_listeners: RefCell<Vec<Box<dyn Fn() -> bool>>>,
}

impl Ctx {
    pub fn get<T>(&self, f: impl FnOnce(&Config) -> T) -> T {
        f(&self.inner.config.borrow())
    }

    pub fn on_edit(&self, f: impl Fn() -> bool + 'static) {
        self.inner.edit_listeners.borrow_mut().push(Box::new(f));
    }

    fn notify_edits(&self) {
        self.inner.edit_listeners.borrow_mut().retain(|f| f());
    }

    /// Change the config and schedule a save.
    pub fn edit(&self, f: impl FnOnce(&mut Config)) {
        {
            let mut cfg = self.inner.config.borrow_mut();
            f(&mut cfg);
            theme_mode::apply_adw_color_scheme(&cfg);
        }
        self.notify_edits();
        self.schedule_save();
    }

    pub fn window(&self) -> adw::ApplicationWindow {
        self.inner.window.clone()
    }

    pub fn toast(&self, text: &str) {
        self.inner.toasts.add_toast(adw::Toast::new(text));
    }

    /// Rebuild all pages from the current config (keeps the visible page).
    pub fn reload_ui(&self) {
        let reload = self.inner.reload.borrow().clone();
        if let Some(reload) = reload {
            // Defer: we are usually inside a signal handler of a widget about to be removed.
            glib::idle_add_local_once(move || reload());
        }
    }

    /// Pick up changes other programs make to config.toml (pinning from the dock, a text
    /// editor), unless an edit made here is about to be saved anyway.
    fn watch_file(&self) {
        if self.inner.read_only {
            return;
        }
        let file = gio::File::for_path(cls_config::config_path());
        let Ok(monitor) = file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) else { return };
        let weak = Rc::downgrade(&self.inner);
        monitor.connect_changed(move |_, _, _, _| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.reread_pending.replace(true) {
                return;
            }
            let weak = Rc::downgrade(&inner);
            glib::timeout_add_local_once(Duration::from_millis(300), move || {
                let Some(inner) = weak.upgrade() else { return };
                inner.reread_pending.set(false);
                if inner.save_pending.get() {
                    return;
                }
                let Ok((config, _)) = Config::load(&cls_config::config_path()) else { return };
                if *inner.config.borrow() != config {
                    theme_mode::apply_adw_color_scheme(&config);
                    *inner.config.borrow_mut() = config;
                    Ctx { inner }.reload_ui();
                }
            });
        });
        *self.inner.file_monitor.borrow_mut() = Some(monitor);
    }

    fn schedule_save(&self) {
        if self.inner.read_only || self.inner.save_pending.replace(true) {
            return;
        }
        let ctx = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            ctx.inner.save_pending.set(false);
            let config = ctx.inner.config.borrow().clone();
            if let Err(e) = config.save(&cls_config::config_path()) {
                ctx.toast(&format!("Saving failed: {e}"));
                return;
            }
            if let Some(warning) = config.validate().first() {
                ctx.toast(&format!("Saved, but: {warning}"));
            }
        });
    }
}

struct App;

impl App {
    fn build(app: &adw::Application) {
        let path = cls_config::config_path();
        let (config, error) = match Config::load(&path) {
            Ok((config, _)) => (config, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        };
        theme_mode::apply_adw_color_scheme(&config);

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("CLS Settings")
            .default_width(980)
            .default_height(720)
            .width_request(360)
            .build();
        let toasts = adw::ToastOverlay::new();
        let ctx = Ctx {
            inner: Rc::new(CtxInner {
                config: RefCell::new(config),
                read_only: error.is_some(),
                save_pending: Cell::new(false),
                toasts: toasts.clone(),
                window: window.clone(),
                reload: RefCell::new(None),
                file_monitor: RefCell::new(None),
                reread_pending: Cell::new(false),
                _theme_watcher: RefCell::new(None),
                edit_listeners: RefCell::new(Vec::new()),
            }),
        };
        {
            let ctx_w = ctx.clone();
            let watcher = theme_mode::watch_theme_sources(move || {
                ctx_w.get(|c| theme_mode::apply_adw_color_scheme(c));
                ctx_w.notify_edits();
            });
            *ctx.inner._theme_watcher.borrow_mut() = Some(watcher);
        }

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .hhomogeneous(false)
            .vhomogeneous(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        let sidebar = gtk::StackSidebar::builder().stack(&stack).vexpand(true).build();
        let split = adw::OverlaySplitView::builder()
            .sidebar(&sidebar)
            .content(&stack)
            .min_sidebar_width(180.0)
            .max_sidebar_width(220.0)
            .sidebar_width_fraction(0.25)
            .enable_hide_gesture(true)
            .enable_show_gesture(true)
            .build();

        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            650.0,
            adw::LengthUnit::Sp,
        ));
        bp.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(bp);

        let title = adw::WindowTitle::new("CLS Settings", "");
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        let sidebar_btn = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Show sidebar")
            .build();
        header.pack_start(&sidebar_btn);
        split
            .bind_property("collapsed", &sidebar_btn, "visible")
            .flags(glib::BindingFlags::SYNC_CREATE)
            .build();
        split
            .bind_property("show-sidebar", &sidebar_btn, "active")
            .flags(glib::BindingFlags::BIDIRECTIONAL | glib::BindingFlags::SYNC_CREATE)
            .build();

        let reloading = Rc::new(Cell::new(false));
        {
            let title = title.clone();
            let split = split.clone();
            let reloading = reloading.clone();
            stack.connect_visible_child_name_notify(move |s| {
                let page_title = s
                    .visible_child()
                    .and_then(|c| s.page(&c).title())
                    .map(|t| t.to_string())
                    .unwrap_or_default();
                title.set_subtitle(&page_title);
                if !reloading.get() && split.is_collapsed() {
                    split.set_show_sidebar(false);
                }
            });
        }

        let fill = {
            let ctx = ctx.clone();
            let stack = stack.clone();
            let reloading = reloading.clone();
            move || {
                reloading.set(true);
                let visible = stack.visible_child_name();
                while let Some(child) = stack.first_child() {
                    stack.remove(&child);
                }
                for (name, title, page) in [
                    ("appearance", "Appearance", appearance::page(&ctx)),
                    ("bars", "Bars", bars::page(&ctx)),
                    ("dock", "Dock", docks::page(&ctx)),
                    ("displays", "Displays", displays::page(&ctx)),
                    ("workspaces", "Workspaces", pages::workspaces(&ctx)),
                    ("widgets", "Widgets", pages::widgets(&ctx)),
                    ("notifications", "Notifications", notifications::page(&ctx)),
                    ("osd", "OSD", osd::page(&ctx)),
                    ("launcher", "Launcher", pages::launcher(&ctx)),
                    ("clipboard", "Clipboard", pages::clipboard(&ctx)),
                    ("applications", "Applications", apps::page(&ctx)),
                    ("window-rules", "Window rules", window_rules::page(&ctx)),
                    ("switcher", "Alt-Tab", pages::switcher(&ctx)),
                    ("zones", "Zones", zones::page(&ctx)),
                    ("wallpaper", "Wallpaper", wallpaper::page(&ctx)),
                    ("input", "Input", input::page(&ctx)),
                    ("power", "Power", power::page(&ctx)),
                    ("keybinds", "Keybinds", keybinds::page(&ctx)),
                    ("hyprland", "Hyprland", keybinds::hyprland_page(&ctx)),
                    ("performance", "Performance", pages::performance(&ctx)),
                    ("about", "About", pages::about(&ctx)),
                ] {
                    stack.add_titled(&page, Some(name), title);
                }
                if let Some(name) = visible {
                    stack.set_visible_child_name(&name);
                }
                reloading.set(false);
            }
        };
        fill();
        *ctx.inner.reload.borrow_mut() = Some(Rc::new(fill));
        ctx.watch_file();

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        if let Some(error) = error {
            let banner = adw::Banner::builder()
                .title(format!("config.toml has an error, so changes are not saved: {error}"))
                .revealed(true)
                .build();
            toolbar.add_top_bar(&banner);
        }
        toasts.set_child(Some(&split));
        toolbar.set_content(Some(&toasts));
        window.set_content(Some(&toolbar));
        window.present();
    }
}
