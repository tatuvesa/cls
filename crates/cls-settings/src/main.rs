//! CLS settings: a plain libadwaita window that edits ~/.config/cls/config.toml.
//!
//! It runs as its own process, started on demand (`cls settings` / SUPER+comma), so the
//! always-running shell never carries this UI in memory. Every change is written to the
//! config file shortly after it is made; the shell notices and applies it live.

mod appearance;
mod apps;
mod audio;
mod bars;
mod colors;
mod displays;
mod docks;
mod input;
mod keybinds;
mod look;
mod modes;
mod network;
mod notifications;
mod osd;
mod overview;
mod pages;
mod power;
mod rows;
mod search;
mod setup;
mod sidebar;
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

fn parse_page_arg(args: &[String]) -> Option<String> {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if let Some(p) = arg.strip_prefix("--page=") {
            return Some(p.to_owned());
        }
        if arg == "--page" {
            return iter.next().cloned();
        }
        if !arg.starts_with('-') {
            return Some(arg.clone());
        }
    }
    None
}

fn main() -> glib::ExitCode {
    if let Some(icd_files) = cls_config::preferred_igpu_vulkan_icd_files() {
        // SAFETY: called before GTK or any other thread is started.
        unsafe { std::env::set_var("VK_DRIVER_FILES", icd_files) };
    }
    if std::env::args().skip(1).any(|a| a == "--setup") {
        return setup::run();
    }
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let stack_ref: Rc<RefCell<Option<gtk::Stack>>> = Rc::default();
    let open_or_focus = {
        let stack_ref = stack_ref.clone();
        move |app: &adw::Application, page: Option<&str>| {
            if let Some(window) = app.active_window() {
                if let Some(p) = page
                    && let Some(stack) = stack_ref.borrow().as_ref()
                    && sidebar::entries().any(|e| e.name == p)
                {
                    stack.set_visible_child_name(p);
                }
                window.present();
                return;
            }
            let stack = App::build(app, page);
            *stack_ref.borrow_mut() = Some(stack);
        }
    };
    {
        let open = open_or_focus.clone();
        app.connect_activate(move |app| open(app, None));
    }
    app.connect_command_line(move |app, cmd| {
        let args: Vec<String> = cmd.arguments().into_iter().map(|s| s.to_string_lossy().into_owned()).collect();
        let page = parse_page_arg(&args);
        open_or_focus(app, page.as_deref());
        glib::ExitCode::SUCCESS
    });
    app.run()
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
    /// A bar above every page, for questions that must stay in view (keeping display changes).
    banner: adw::Banner,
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
            theme_mode::apply_theme(&cfg);
        }
        self.notify_edits();
        self.schedule_save();
    }

    pub fn window(&self) -> adw::ApplicationWindow {
        self.inner.window.clone()
    }

    pub fn banner(&self) -> adw::Banner {
        self.inner.banner.clone()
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
                    theme_mode::apply_theme(&config);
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
    fn build(app: &adw::Application, initial_page: Option<&str>) -> gtk::Stack {
        let path = cls_config::config_path();
        let (config, error) = match Config::load(&path) {
            Ok((config, _)) => (config, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        };
        theme_mode::apply_theme(&config);

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("CLS Settings")
            .default_width(980)
            .default_height(720)
            .width_request(360)
            .build();
        let toasts = adw::ToastOverlay::new();
        let banner = adw::Banner::builder().revealed(false).build();
        let ctx = Ctx {
            inner: Rc::new(CtxInner {
                config: RefCell::new(config),
                read_only: error.is_some(),
                save_pending: Cell::new(false),
                toasts: toasts.clone(),
                window: window.clone(),
                banner: banner.clone(),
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
                ctx_w.get(|c| theme_mode::apply_theme(c));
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
        // Each pane gets its own header bar (the libadwaita split-view layout), so the
        // sidebar colour reaches the top edge and the window buttons sit on the content side.
        let sidebar_list = sidebar::build(&stack);
        let sidebar = gtk::ScrolledWindow::builder()
            .child(&sidebar_list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let sidebar_header = adw::HeaderBar::builder().title_widget(&adw::WindowTitle::new("CLS Settings", "")).build();
        let sidebar_pane = adw::ToolbarView::new();
        sidebar_pane.add_top_bar(&sidebar_header);
        let content_pane = adw::ToolbarView::new();
        let split = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_pane)
            .content(&content_pane)
            .min_sidebar_width(230.0)
            .max_sidebar_width(290.0)
            .sidebar_width_fraction(0.3)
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
        {
            // A sidebar that floats over the page can't be see-through: the page's options
            // would show through the list.
            let pane = sidebar_pane.clone();
            split.connect_collapsed_notify(move |split| {
                if split.is_collapsed() {
                    pane.add_css_class("floating-sidebar");
                } else {
                    pane.remove_css_class("floating-sidebar");
                }
            });
        }

        let search = {
            // A result on the page already showing must still close a collapsed sidebar.
            let split = split.clone();
            search::Search::new(&stack, &sidebar, move || {
                if split.is_collapsed() {
                    split.set_show_sidebar(false);
                }
            })
        };
        search.entry.set_margin_start(10);
        search.entry.set_margin_end(10);
        search.entry.set_margin_bottom(6);
        sidebar_pane.add_top_bar(&search.entry);
        sidebar_pane.set_content(Some(&search.view));
        {
            // Ctrl+F searches, opening a collapsed sidebar first. The shortcut keeps the
            // search alive for as long as the window.
            let split = split.clone();
            let search = search.clone();
            let shortcuts = gtk::ShortcutController::new();
            shortcuts.set_scope(gtk::ShortcutScope::Global);
            shortcuts.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string("<Control>f"),
                Some(gtk::CallbackAction::new(move |_, _| {
                    if split.is_collapsed() {
                        split.set_show_sidebar(true);
                    }
                    search.focus();
                    glib::Propagation::Stop
                })),
            ));
            window.add_controller(shortcuts);
        }

        let title = adw::WindowTitle::new("", "");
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

        {
            // Picking the page that is already showing still closes a collapsed sidebar.
            let split = split.clone();
            sidebar_list.connect_row_activated(move |_, _| {
                if split.is_collapsed() {
                    split.set_show_sidebar(false);
                }
            });
        }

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
                title.set_title(&page_title);
                if !reloading.get() && split.is_collapsed() {
                    split.set_show_sidebar(false);
                }
            });
        }

        let fill = {
            let ctx = ctx.clone();
            let stack = stack.clone();
            let reloading = reloading.clone();
            let search = Rc::downgrade(&search);
            move || {
                reloading.set(true);
                let visible = stack.visible_child_name();
                while let Some(child) = stack.first_child() {
                    stack.remove(&child);
                }
                for entry in sidebar::entries() {
                    stack.add_titled(&(entry.page)(&ctx), Some(entry.name), entry.title);
                }
                if let Some(name) = visible {
                    stack.set_visible_child_name(&name);
                }
                reloading.set(false);
                // Results point at the old pages; find them again on the new ones.
                if let Some(search) = search.upgrade() {
                    search.refresh();
                }
            }
        };
        fill();
        if let Some(page_name) = initial_page
            && sidebar::entries().any(|e| e.name == page_name)
        {
            stack.set_visible_child_name(page_name);
        }
        *ctx.inner.reload.borrow_mut() = Some(Rc::new(fill));
        ctx.watch_file();

        content_pane.add_top_bar(&header);
        content_pane.add_top_bar(&banner);
        {
            let ctx = ctx.clone();
            banner.connect_button_clicked(move |_| displays::pending_keep(&ctx));
        }
        {
            // Display changes nobody kept go back when the window closes.
            let ctx = ctx.clone();
            window.connect_close_request(move |_| {
                if displays::has_pending() {
                    displays::pending_revert(&ctx);
                }
                glib::Propagation::Proceed
            });
        }
        if let Some(error) = error {
            let banner = adw::Banner::builder()
                .title(format!("config.toml has an error, so changes are not saved: {error}"))
                .revealed(true)
                .build();
            content_pane.add_top_bar(&banner);
        }
        content_pane.set_content(Some(&stack));
        toasts.set_child(Some(&split));
        window.set_content(Some(&toasts));
        window.present();
        stack
    }
}
