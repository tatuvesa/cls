//! App launcher: a layer-shell panel with a search field and a list or grid of apps.
//!
//! Apps come from the standard `.desktop` files (via GIO). Results are ranked by how well
//! the query matches the name (prefix > word start > substring > fuzzy), then by how often
//! the app was launched. Apps are started through Hyprland (`hl.dsp.exec_cmd`) so they are
//! children of the compositor, not of the shell.
//!
//! Normally the launcher lives inside the shell and is only hidden when closed, so it opens
//! instantly. With `launcher.unload_on_close` it runs as its own process (`cls launcher`)
//! that exits when it closes. Icon decoding (GTK goes through glycin) leaves ~25 MB behind
//! that no amount of freeing inside the shell gives back; a process that exits returns all
//! of it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gio_unix::DesktopAppInfo;
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::{Config, LauncherPosition, LauncherSort, LauncherView, NAMESPACE_PREFIX};

/// Lowercased search fields of one app, precomputed once per load.
struct App {
    info: DesktopAppInfo,
    id: String,
    name: String,
    generic: String,
    keywords: Vec<String>,
    exec: String,
}

pub struct Launcher {
    app: gtk::Application,
    /// Running as its own process: closing destroys the window, which ends the process.
    standalone: bool,
    config: RefCell<Config>,
    ui: RefCell<Option<Ui>>,
    apps: RefCell<Vec<App>>,
    apps_dirty: Cell<bool>,
    history: RefCell<History>,
    /// Catches clicks outside while open (the launcher holds the keyboard exclusively).
    backdrop: crate::backdrop::Backdrop,
    _monitor: gio::AppInfoMonitor,
}

struct Ui {
    window: gtk::Window,
    entry: gtk::SearchEntry,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    view: View,
    empty: gtk::Label,
    /// Indices into `apps` for the current results, in display order.
    results: RefCell<Vec<usize>>,
    /// The query `results` were made for. The entry reports typing after a short delay, so
    /// an Enter right after typing may come before the list caught up.
    filtered: RefCell<String>,
    was_active: Cell<bool>,
}

#[derive(Clone)]
enum View {
    List(gtk::ListView),
    Grid(gtk::GridView),
}

impl View {
    fn widget(&self) -> gtk::Widget {
        match self {
            View::List(v) => v.clone().upcast(),
            View::Grid(v) => v.clone().upcast(),
        }
    }

    fn scroll_to(&self, pos: u32) {
        match self {
            View::List(v) => v.scroll_to(pos, gtk::ListScrollFlags::NONE, None),
            View::Grid(v) => v.scroll_to(pos, gtk::ListScrollFlags::NONE, None),
        }
    }
}

impl Launcher {
    pub fn new(app: &gtk::Application, config: &Config, standalone: bool) -> Rc<Self> {
        let monitor = gio::AppInfoMonitor::get();
        let launcher = Rc::new(Self {
            app: app.clone(),
            standalone,
            config: RefCell::new(config.clone()),
            ui: RefCell::new(None),
            apps: RefCell::new(Vec::new()),
            apps_dirty: Cell::new(true),
            history: RefCell::new(History::load()),
            backdrop: crate::backdrop::Backdrop::default(),
            _monitor: monitor.clone(),
        });
        // Installing or removing apps marks the list stale; it reloads on next open.
        let weak = Rc::downgrade(&launcher);
        monitor.connect_changed(move |_| {
            if let Some(l) = weak.upgrade() {
                l.apps_dirty.set(true);
            }
        });
        launcher
    }

    /// The config changed: rebuild the window next time it opens.
    pub fn set_config(&self, config: &Config) {
        if *self.config.borrow() != *config {
            if self.config.borrow().apps != config.apps {
                self.apps_dirty.set(true);
            }
            *self.config.borrow_mut() = config.clone();
            let ui = self.ui.borrow_mut().take();
            if let Some(ui) = ui {
                self.backdrop.hide();
                ui.window.destroy();
            }
        }
    }

    pub fn is_open(&self) -> bool {
        self.ui.borrow().as_ref().is_some_and(|ui| ui.window.is_visible())
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() { self.close() } else { self.open() }
    }

    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        if self.apps_dirty.replace(false) || self.apps.borrow().is_empty() {
            *self.apps.borrow_mut() = load_apps();
        }
        if self.ui.borrow().is_none() {
            let ui = self.build();
            *self.ui.borrow_mut() = Some(ui);
        }
        let ui = self.ui.borrow();
        let ui = ui.as_ref().expect("built above");
        if !self.config.borrow().launcher.remember_query {
            ui.entry.set_text("");
        }
        self.refilter();
        ui.was_active.set(false);
        // Exclusive: with on-demand focus, Hyprland's focus-follows-mouse hands the keyboard
        // to any window the pointer crosses. Clicks outside reach the backdrop instead.
        let weak = Rc::downgrade(self);
        self.backdrop.show(&self.app, move || {
            if let Some(l) = weak.upgrade() {
                l.close();
            }
        });
        ui.window.set_keyboard_mode(KeyboardMode::Exclusive);
        ui.window.present();
        ui.entry.grab_focus();
    }

    /// Open with `query` already typed (`cls ipc launcher search firefox`).
    pub fn search(self: &Rc<Self>, query: &str) {
        self.open();
        if let Some(ui) = self.ui.borrow().as_ref() {
            ui.entry.set_text(query);
            ui.entry.set_position(-1);
        }
    }

    pub fn close(&self) {
        self.backdrop.hide();
        {
            let guard = self.ui.borrow();
            let Some(ui) = guard.as_ref() else { return };
            ui.window.set_visible(false);
        }
        if self.standalone {
            // The last window going away ends the process. Taken out first: destroying
            // notifies `is_active`, whose handler borrows `self.ui`.
            let ui = self.ui.borrow_mut().take();
            if let Some(ui) = ui {
                ui.window.destroy();
            }
        }
    }

    fn build(self: &Rc<Self>) -> Ui {
        let config = self.config.borrow();
        let opts = &config.launcher;
        let (mut width, mut height) = opts.size.dimensions();
        let mut top_margin = 120;
        if let Some((mw, mh)) = crate::switcher::focused_monitor_size() {
            width = width.min((mw - 32).max(280));
            height = height.min((mh - 32).max(220));
            if opts.position == LauncherPosition::Top {
                top_margin = top_margin.min((mh - height - 16).max(16));
            }
        }

        let window = gtk::Window::builder().application(&self.app).decorated(false).build();
        window.add_css_class("cls-launcher");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-launcher")));
        window.set_exclusive_zone(-1);
        if opts.position == LauncherPosition::Top {
            window.set_anchor(Edge::Top, true);
            window.set_margin(Edge::Top, top_margin);
        }

        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .css_classes(["launcher"])
            .width_request(width)
            .height_request(height)
            .build();

        let entry = gtk::SearchEntry::builder().placeholder_text("Search apps…").hexpand(true).build();
        panel.append(&entry);

        let store = gio::ListStore::new::<DesktopAppInfo>();
        let selection = gtk::SingleSelection::builder().model(&store).autoselect(true).build();
        let view = match opts.view {
            LauncherView::List => {
                let v = gtk::ListView::new(Some(selection.clone()), Some(list_factory(opts)));
                v.set_single_click_activate(true);
                View::List(v)
            }
            LauncherView::Grid => {
                let v = gtk::GridView::new(Some(selection.clone()), Some(grid_factory(opts)));
                let cols = opts.grid_columns.clamp(1, 12);
                v.set_min_columns(cols);
                v.set_max_columns(cols);
                v.set_single_click_activate(true);
                View::Grid(v)
            }
        };
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&view.widget())
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let empty = gtk::Label::builder().label("No apps match").css_classes(["empty"]).vexpand(true).visible(false).build();
        panel.append(&scrolled);
        panel.append(&empty);
        if opts.show_footer {
            let footer = gtk::Label::builder()
                .label("Enter  launch    ↑↓  select    Esc  close")
                .css_classes(["footer"])
                .halign(gtk::Align::Center)
                .build();
            panel.append(&footer);
        }
        window.set_child(Some(&panel));

        let ui = Ui {
            window: window.clone(),
            entry: entry.clone(),
            store,
            selection,
            view: view.clone(),
            empty,
            results: RefCell::new(Vec::new()),
            filtered: RefCell::default(),
            was_active: Cell::new(false),
        };

        let weak = Rc::downgrade(self);
        entry.connect_search_changed(move |_| {
            if let Some(l) = weak.upgrade() {
                l.refilter();
            }
        });
        let weak = Rc::downgrade(self);
        let activate = move |pos: u32| {
            if let Some(l) = weak.upgrade() {
                l.launch_at(pos);
            }
        };
        match &view {
            View::List(v) => {
                let a = activate.clone();
                v.connect_activate(move |_, pos| a(pos));
            }
            View::Grid(v) => {
                let a = activate.clone();
                v.connect_activate(move |_, pos| a(pos));
            }
        }

        // Keyboard: arrows move the selection while typing stays in the search field.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let columns = if opts.view == LauncherView::Grid { opts.grid_columns.clamp(1, 12) as i32 } else { 1 };
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(l) = weak.upgrade() else { return glib::Propagation::Proceed };
            let delta = match key {
                gdk::Key::Escape => {
                    l.close();
                    return glib::Propagation::Stop;
                }
                // Handled here rather than with SearchEntry::activate, which does not fire
                // reliably on a layer surface.
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                    let stale = l.ui.borrow().as_ref().is_some_and(|ui| {
                        *ui.filtered.borrow() != ui.entry.text().trim().to_lowercase()
                    });
                    if stale {
                        l.refilter();
                    }
                    l.launch_selected();
                    return glib::Propagation::Stop;
                }
                // In the grid, left/right move between apps instead of the text cursor.
                gdk::Key::Right if columns > 1 => 1,
                gdk::Key::Left if columns > 1 => -1,
                gdk::Key::Down => columns,
                gdk::Key::Up => -columns,
                gdk::Key::Tab => 1,
                gdk::Key::ISO_Left_Tab => -1,
                gdk::Key::Page_Down => 8 * columns,
                gdk::Key::Page_Up => -8 * columns,
                _ => return glib::Propagation::Proceed,
            };
            l.move_selection(delta);
            glib::Propagation::Stop
        });
        window.add_controller(keys);

        // Close when focus moves elsewhere (a click outside the launcher).
        let weak = Rc::downgrade(self);
        window.connect_is_active_notify(move |w| {
            let Some(l) = weak.upgrade() else { return };
            let should_close = {
                let guard = l.ui.borrow();
                let Some(ui) = guard.as_ref() else { return };
                if w.is_active() {
                    ui.was_active.set(true);
                    false
                } else {
                    ui.was_active.get() && w.is_visible()
                }
            };
            if should_close {
                l.close();
            }
        });
        ui
    }

    fn refilter(&self) {
        let ui = self.ui.borrow();
        let Some(ui) = ui.as_ref() else { return };
        let query = ui.entry.text().trim().to_lowercase();
        *ui.filtered.borrow_mut() = query.clone();
        let apps = self.apps.borrow();
        let history = self.history.borrow();
        let by_usage = {
            let c = self.config.borrow();
            c.launcher.history && c.launcher.sort == LauncherSort::Usage
        };
        let usage = |a: &App| if by_usage { history.count(&a.id) } else { 0 };

        let mut ranked: Vec<(i64, usize)> = apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| score(a, &query).map(|s| (s, i)))
            .collect();
        ranked.sort_by(|(sa, ia), (sb, ib)| {
            let (a, b) = (&apps[*ia], &apps[*ib]);
            sb.cmp(sa).then(usage(b).cmp(&usage(a))).then_with(|| a.name.cmp(&b.name))
        });
        let indices: Vec<usize> = ranked.into_iter().map(|(_, i)| i).collect();
        let items: Vec<DesktopAppInfo> = indices.iter().map(|i| apps[*i].info.clone()).collect();
        ui.store.splice(0, ui.store.n_items(), &items);
        ui.empty.set_visible(items.is_empty());
        ui.view.widget().set_visible(!items.is_empty());
        *ui.results.borrow_mut() = indices;
        if !items.is_empty() {
            ui.selection.set_selected(0);
            ui.view.scroll_to(0);
        }
    }

    fn move_selection(&self, delta: i32) {
        let ui = self.ui.borrow();
        let Some(ui) = ui.as_ref() else { return };
        let n = ui.store.n_items() as i32;
        if n == 0 {
            return;
        }
        let current = ui.selection.selected();
        let current = if current == gtk::INVALID_LIST_POSITION { 0 } else { current as i32 };
        let next = (current + delta).clamp(0, n - 1) as u32;
        ui.selection.set_selected(next);
        ui.view.scroll_to(next);
    }

    fn launch_selected(&self) {
        let pos = self.ui.borrow().as_ref().map(|ui| ui.selection.selected());
        if let Some(pos) = pos.filter(|p| *p != gtk::INVALID_LIST_POSITION) {
            self.launch_at(pos);
        }
    }

    fn launch_at(&self, pos: u32) {
        let index = self.ui.borrow().as_ref().and_then(|ui| ui.results.borrow().get(pos as usize).copied());
        let Some(index) = index else { return };
        let (info, id) = {
            let apps = self.apps.borrow();
            let app = &apps[index];
            (app.info.clone(), app.id.clone())
        };
        let config = self.config.borrow().clone();
        launch(&info, &config);
        if config.launcher.history {
            let mut history = self.history.borrow_mut();
            history.record(&id);
            history.save();
        }
        self.close();
    }
}

/// Every app that should be shown in a launcher.
fn load_apps() -> Vec<App> {
    gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|a| a.downcast::<DesktopAppInfo>().ok())
        .filter(|info| !crate::apps::is_hidden(info))
        .map(|info| {
            let lower = |s: Option<glib::GString>| s.map(|s| s.to_lowercase()).unwrap_or_default();
            App {
                id: info.id().map(|s| s.to_string()).unwrap_or_default(),
                name: crate::apps::name_of(&info).to_lowercase(),
                generic: lower(info.generic_name()),
                keywords: info.keywords().iter().map(|k| k.to_lowercase()).collect(),
                exec: info.executable().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default(),
                info,
            }
        })
        .collect()
}

/// How well `query` matches an app; `None` hides it. Higher is better.
fn score(app: &App, query: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let name = &app.name;
    if name == query {
        return Some(1000);
    }
    if name.starts_with(query) {
        return Some(900 - name.len() as i64);
    }
    if name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(query)) {
        return Some(800 - name.len() as i64);
    }
    if name.contains(query) {
        return Some(700 - name.len() as i64);
    }
    if app.generic.contains(query) || app.keywords.iter().any(|k| k.starts_with(query)) {
        return Some(500);
    }
    if app.exec.contains(query) {
        return Some(400);
    }
    fuzzy(name, query).map(|gaps| 300 - gaps as i64)
}

/// All query characters appear in order in `text`; returns how spread out they are.
fn fuzzy(text: &str, query: &str) -> Option<usize> {
    let mut chars = text.chars().enumerate();
    let mut first = None;
    let mut last = 0;
    for q in query.chars() {
        let (i, _) = chars.find(|(_, c)| *c == q)?;
        first.get_or_insert(i);
        last = i;
    }
    Some(last - first.unwrap_or(0))
}

fn list_factory(opts: &cls_config::Launcher) -> gtk::SignalListItemFactory {
    let icon_size = opts.icon_size.clamp(16, 128) as i32;
    let descriptions = opts.show_descriptions;
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("ListItem");
        let image = gtk::Image::builder().pixel_size(icon_size).build();
        let name = gtk::Label::builder().xalign(0.0).css_classes(["app-name"]).ellipsize(gtk4::pango::EllipsizeMode::End).build();
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
        text.append(&name);
        if descriptions {
            let desc = gtk::Label::builder()
                .xalign(0.0)
                .css_classes(["app-description"])
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();
            text.append(&desc);
        }
        let row = gtk::Box::builder().spacing(12).build();
        row.append(&image);
        row.append(&text);
        item.set_child(Some(&row));
    });
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("ListItem");
        let (Some(info), Some(row)) = (item.item().and_downcast::<DesktopAppInfo>(), item.child()) else { return };
        let image = row.first_child().and_downcast::<gtk::Image>().expect("image");
        set_icon(&image, &info);
        let text = row.last_child().expect("text box");
        let name = text.first_child().and_downcast::<gtk::Label>().expect("name");
        name.set_text(&crate::apps::name_of(&info));
        if let Some(desc) = name.next_sibling().and_downcast::<gtk::Label>() {
            let d = info.description().unwrap_or_default();
            desc.set_text(&d);
            desc.set_visible(!d.is_empty());
        }
    });
    factory
}

fn grid_factory(opts: &cls_config::Launcher) -> gtk::SignalListItemFactory {
    let icon_size = opts.grid_icon_size.clamp(16, 256) as i32;
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("ListItem");
        let image = gtk::Image::builder().pixel_size(icon_size).build();
        let name = gtk::Label::builder()
            .css_classes(["app-name"])
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(12)
            .justify(gtk::Justification::Center)
            .build();
        let cell = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        cell.append(&image);
        cell.append(&name);
        item.set_child(Some(&cell));
    });
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("ListItem");
        let (Some(info), Some(cell)) = (item.item().and_downcast::<DesktopAppInfo>(), item.child()) else { return };
        let image = cell.first_child().and_downcast::<gtk::Image>().expect("image");
        set_icon(&image, &info);
        let name = cell.last_child().and_downcast::<gtk::Label>().expect("name");
        name.set_text(&crate::apps::name_of(&info));
        cell.set_tooltip_text(info.description().as_deref());
    });
    factory
}

fn set_icon(image: &gtk::Image, info: &DesktopAppInfo) {
    image.set_from_gicon(&crate::apps::icon_for_app(info));
}

// ---------------------------------------------------------------------------------------
// Separate-process mode
// ---------------------------------------------------------------------------------------

/// D-Bus name of the launcher process, so a second `cls launcher` reaches the first.
pub const PROCESS_APP_ID: &str = "dev.cls.Launcher";

/// Start (or signal) the launcher process with an action: `toggle`, `open`, `close` or
/// `search:TEXT`. Used by the shell when `launcher.unload_on_close` is on.
pub fn spawn_process(action: &str) {
    let exe = crate::self_exe();
    let argv = [exe.as_os_str(), std::ffi::OsStr::new("launcher"), std::ffi::OsStr::new(action)];
    match gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
        // Reap it when it exits.
        Ok(child) => child.wait_async(gio::Cancellable::NONE, |_| {}),
        Err(e) => eprintln!("cls: starting the launcher process failed: {e}"),
    }
}

/// `cls launcher [ACTION]`: run the launcher on its own. A second invocation while one is
/// running passes its action to the first (so `toggle` closes it).
pub fn run_process(config: Config) -> glib::ExitCode {
    crate::shell::choose_renderer(&config);
    let app = gtk::Application::new(Some(PROCESS_APP_ID), gio::ApplicationFlags::HANDLES_COMMAND_LINE);
    let state: Rc<RefCell<Option<(Rc<Launcher>, crate::style::Providers)>>> = Rc::default();
    {
        let state = state.clone();
        app.connect_startup(move |app| {
            let css = crate::style::Providers::install();
            css.load(&config, "");
            *state.borrow_mut() = Some((Launcher::new(app, &config, true), css));
        });
    }
    app.connect_command_line(move |_, cmdline| {
        // argv: cls launcher [ACTION]
        let args = cmdline.arguments();
        let action = args.get(2).map(|a| a.to_string_lossy().into_owned()).unwrap_or_else(|| "toggle".into());
        let launcher = state.borrow().as_ref().map(|(l, _)| l.clone());
        if let Some(l) = launcher {
            match action.as_str() {
                "open" => l.open(),
                "close" => l.close(),
                s if s.starts_with("search:") => l.search(&s["search:".len()..]),
                _ => l.toggle(),
            }
        }
        glib::ExitCode::SUCCESS
    });
    let argv: Vec<String> = std::env::args().collect();
    app.run_with_args(&argv)
}

// ---------------------------------------------------------------------------------------
// Launching
// ---------------------------------------------------------------------------------------

/// Start an app through Hyprland, falling back to GIO if that fails.
pub fn launch(info: &DesktopAppInfo, config: &Config) {
    if let Some(cmd) = command_line(info, config) {
        match cls_hypr::dispatch(&format!("hl.dsp.exec_cmd({})", cls_hypr::lua_string(&cmd))) {
            Ok(()) => return,
            Err(e) => eprintln!("cls: launching through Hyprland failed ({e}); using GIO"),
        }
    }
    if let Err(e) = info.launch(&[], None::<&gio::AppLaunchContext>) {
        eprintln!("cls: launching {} failed: {e}", info.display_name());
    }
}

/// The shell command for a desktop entry: Exec without field codes, with the user's
/// per-app arguments, prefix and environment (Settings → Applications), wrapped in a
/// terminal if needed, prefixed with `launcher.launch_prefix`, run from `Path` if set.
fn command_line(info: &DesktopAppInfo, config: &Config) -> Option<String> {
    let exec = strip_field_codes(&info.string("Exec")?);
    if exec.is_empty() {
        return None;
    }
    let app = crate::apps::override_for(info).unwrap_or_default();
    let mut env: Vec<(String, String)> = Vec::new();
    if app.discrete_gpu {
        env.extend(crate::services::gpu::discrete_env_or_default());
    } else if info.boolean("PrefersNonDefaultGPU") {
        // Only when there is a second GPU to prefer; DRI_PRIME on a one-GPU machine is noise.
        env.extend(crate::services::gpu::discrete_env().unwrap_or_default());
    }
    env.extend(app.env.iter().map(|(k, v)| (k.clone(), v.clone())));
    Some(build_command(
        &exec,
        &Launch {
            args: app.args.trim(),
            app_prefix: app.prefix.trim(),
            terminal: info.boolean("Terminal").then(|| terminal(&config.launcher.terminal)),
            prefix: config.launcher.launch_prefix.trim(),
            env: &env,
            dir: info.string("Path").filter(|p| !p.is_empty()).as_deref(),
        },
    ))
}

/// Everything that goes around an app's command.
struct Launch<'a> {
    args: &'a str,
    /// Per-app prefix (`gamemoderun`): runs inside the terminal, right before the app.
    app_prefix: &'a str,
    terminal: Option<String>,
    /// `launcher.launch_prefix` (`uwsm app --`): wraps everything.
    prefix: &'a str,
    env: &'a [(String, String)],
    dir: Option<&'a str>,
}

fn build_command(exec: &str, l: &Launch) -> String {
    use cls_hypr::lua::shell_quote;
    let mut cmd = exec.to_owned();
    if !l.args.is_empty() {
        cmd = format!("{cmd} {}", l.args);
    }
    if !l.app_prefix.is_empty() {
        cmd = format!("{} {cmd}", l.app_prefix);
    }
    if let Some(term) = &l.terminal {
        cmd = format!("{term} {cmd}");
    }
    if !l.prefix.is_empty() {
        cmd = format!("{} {cmd}", l.prefix);
    }
    if !l.env.is_empty() {
        let vars: Vec<String> = l.env.iter().map(|(k, v)| shell_quote(&format!("{k}={v}"))).collect();
        cmd = format!("env {} {cmd}", vars.join(" "));
    }
    if let Some(dir) = l.dir {
        cmd = format!("cd {} && {cmd}", shell_quote(dir));
    }
    cmd
}

/// Remove `%f %F %u %U %i %c %k ...` from an Exec line (we launch without files) and
/// unescape `%%`.
fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('%') => out.push('%'),
                Some(_) | None => {}
            }
        } else {
            out.push(c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Command prefix that runs a program in a terminal.
fn terminal(configured: &str) -> String {
    if !configured.trim().is_empty() {
        return configured.trim().to_owned();
    }
    if let Ok(t) = std::env::var("TERMINAL") {
        if !t.is_empty() {
            return format!("{t} -e");
        }
    }
    cls_config::TERMINALS
        .iter()
        .find(|(bin, _)| glib::find_program_in_path(bin).is_some())
        .map(|(_, cmd)| (*cmd).to_owned())
        .unwrap_or_else(|| "xterm -e".into())
}

// ---------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct History {
    #[serde(default)]
    launches: HashMap<String, u32>,
}

impl History {
    fn path() -> std::path::PathBuf {
        cls_config::state_dir().join("launcher-history.toml")
    }

    fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let path = Self::path();
        let result = std::fs::create_dir_all(path.parent().expect("state dir has a parent"))
            .and_then(|()| std::fs::write(&path, toml::to_string(self).unwrap_or_default()));
        if let Err(e) = result {
            eprintln!("cls: saving launcher history to {} failed: {e}", path.display());
        }
    }

    fn count(&self, id: &str) -> u32 {
        self.launches.get(id).copied().unwrap_or(0)
    }

    fn record(&mut self, id: &str) {
        *self.launches.entry(id.to_owned()).or_default() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_field_codes() {
        assert_eq!(strip_field_codes("firefox %u"), "firefox");
        assert_eq!(strip_field_codes("code --new-window %F"), "code --new-window");
        assert_eq!(strip_field_codes("printf 100%% %i"), "printf 100%");
    }

    #[test]
    fn commands_wrap_in_order() {
        let env = [("DRI_PRIME".to_owned(), "1".to_owned()), ("A".to_owned(), "x y".to_owned())];
        let l = Launch {
            args: "--wayland",
            app_prefix: "gamemoderun",
            terminal: Some("foot".into()),
            prefix: "uwsm app --",
            env: &env,
            dir: Some("/opt/my app"),
        };
        assert_eq!(
            build_command("game", &l),
            "cd '/opt/my app' && env 'DRI_PRIME=1' 'A=x y' uwsm app -- foot gamemoderun game --wayland"
        );
        let plain = Launch { args: "", app_prefix: "", terminal: None, prefix: "", env: &[], dir: None };
        assert_eq!(build_command("firefox", &plain), "firefox");
    }

    #[test]
    fn fuzzy_matching() {
        assert_eq!(fuzzy("firefox", "ffx"), Some(6));
        assert_eq!(fuzzy("firefox", "xf"), None);
    }
}
