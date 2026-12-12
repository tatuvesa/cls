//! App launcher: a layer-shell panel with a search field, list/grid of apps,
//! inline math calculator (`=` or math expression), shell command runner (`>`),
//! quick CLS actions (`?`), relative trigger positioning, and DMS entrance animations.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gio_unix::DesktopAppInfo;
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::{Config, Edge as BarEdge, LauncherPosition, LauncherSort, LauncherView, NAMESPACE_PREFIX};

use crate::flyout::FlyoutAlign;

/// Where a launcher trigger lives (bar button or dock button).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchOrigin {
    pub position: Option<LauncherPosition>,
    pub monitor: Option<String>,
}

pub fn position_from_bar(edge: BarEdge, section: FlyoutAlign) -> LauncherPosition {
    match (edge, section) {
        (BarEdge::Top, FlyoutAlign::Start) => LauncherPosition::TopLeft,
        (BarEdge::Top, FlyoutAlign::Center) => LauncherPosition::Top,
        (BarEdge::Top, FlyoutAlign::End) => LauncherPosition::TopRight,
        (BarEdge::Bottom, FlyoutAlign::Start) => LauncherPosition::BottomLeft,
        (BarEdge::Bottom, FlyoutAlign::Center) => LauncherPosition::Bottom,
        (BarEdge::Bottom, FlyoutAlign::End) => LauncherPosition::BottomRight,
        (BarEdge::Left, FlyoutAlign::Start) => LauncherPosition::TopLeft,
        (BarEdge::Left, FlyoutAlign::Center) => LauncherPosition::Left,
        (BarEdge::Left, FlyoutAlign::End) => LauncherPosition::BottomLeft,
        (BarEdge::Right, FlyoutAlign::Start) => LauncherPosition::TopRight,
        (BarEdge::Right, FlyoutAlign::Center) => LauncherPosition::Right,
        (BarEdge::Right, FlyoutAlign::End) => LauncherPosition::BottomRight,
    }
}

pub fn position_from_dock(edge: BarEdge) -> LauncherPosition {
    match edge {
        BarEdge::Bottom => LauncherPosition::Bottom,
        BarEdge::Top => LauncherPosition::Top,
        BarEdge::Left => LauncherPosition::Left,
        BarEdge::Right => LauncherPosition::Right,
    }
}

/// Split `toggle@top_left@DP-1` or `open@bottom` into `(verb, LaunchOrigin)`.
pub fn parse_action(arg: &str) -> (&str, LaunchOrigin) {
    if let Some(rest) = arg.strip_prefix("search:") {
        let _ = rest;
        return (arg, LaunchOrigin::default());
    }
    let mut parts = arg.splitn(3, '@');
    let verb = parts.next().unwrap_or("toggle");
    let position = parts.next().and_then(LauncherPosition::parse);
    let monitor = parts.next().filter(|m| !m.is_empty()).map(str::to_owned);
    (verb, LaunchOrigin { position, monitor })
}

/// Lowercased search fields of one app, precomputed once per load.
struct App {
    info: DesktopAppInfo,
    id: String,
    name: String,
    generic: String,
    keywords: Vec<String>,
    exec: String,
}

#[derive(Clone)]
enum ExtraAction {
    CopyCalc(String),
    RunCommand(String),
    QuickAction { action: &'static str, param: Option<&'static str> },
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
    close_gen: Rc<Cell<u64>>,
    _monitor: gio::AppInfoMonitor,
}

struct Ui {
    window: gtk::Window,
    entry: gtk::SearchEntry,
    extra_btn: gtk::Button,
    extra_title: gtk::Label,
    extra_hint: gtk::Label,
    extra_icon: gtk::Image,
    extra_action: RefCell<Option<ExtraAction>>,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    view: View,
    empty: gtk::Label,
    /// Indices into `apps` for the current results, in display order.
    results: RefCell<Vec<usize>>,
    /// The query `results` were made for.
    filtered: RefCell<String>,
    was_active: Cell<bool>,
    built_pos: LauncherPosition,
    built_monitor: Option<String>,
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
            close_gen: Rc::new(Cell::new(0)),
            _monitor: monitor.clone(),
        });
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
        self.ui
            .borrow()
            .as_ref()
            .is_some_and(|ui| ui.window.is_visible() && !ui.window.has_css_class("leaving"))
    }

    pub fn run_action(self: &Rc<Self>, arg: &str) {
        if let Some(q) = arg.strip_prefix("search:") {
            self.search(q);
            return;
        }
        let (verb, origin) = parse_action(arg);
        match verb {
            "open" => self.open_with_origin(origin),
            "close" => self.close(),
            _ => self.toggle_with_origin(origin),
        }
    }

    pub fn toggle_with_origin(self: &Rc<Self>, origin: LaunchOrigin) {
        if self.is_open() {
            self.close();
        } else {
            self.open_with_origin(origin);
        }
    }

    pub fn open_with_origin(self: &Rc<Self>, origin: LaunchOrigin) {
        if self.is_open() {
            return;
        }
        if self.apps_dirty.replace(false) || self.apps.borrow().is_empty() {
            *self.apps.borrow_mut() = load_apps();
        }

        let (resolved_pos, resolved_mon, from_trigger, dim_bg) = {
            let cfg = self.config.borrow();
            let from_trig = cfg.launcher.open_from_trigger && origin.position.is_some();
            let pos = if from_trig {
                origin.position.unwrap_or(cfg.launcher.position)
            } else {
                cfg.launcher.position
            };
            let mon = if from_trig { origin.monitor.clone() } else { None };
            (pos, mon, from_trig, cfg.theme.modal_darken_background)
        };

        // Rebuild if trigger position or target monitor changed so layer-shell anchors cleanly.
        let needs_rebuild = self.ui.borrow().as_ref().is_some_and(|ui| {
            ui.built_pos != resolved_pos || ui.built_monitor != resolved_mon
        });
        if needs_rebuild {
            if let Some(old) = self.ui.borrow_mut().take() {
                old.window.destroy();
            }
        }
        if self.ui.borrow().is_none() {
            let ui = self.build(resolved_pos, resolved_mon, from_trigger);
            *self.ui.borrow_mut() = Some(ui);
        }

        let window_for_anim = {
            let ui = self.ui.borrow();
            let ui = ui.as_ref().expect("built above");
            if !self.config.borrow().launcher.remember_query {
                ui.entry.set_text("");
            }
            self.refilter();
            ui.was_active.set(false);
            self.close_gen.set(self.close_gen.get().wrapping_add(1));
            ui.window.remove_css_class("leaving");
            ui.window.add_css_class("entering");
            let weak = Rc::downgrade(self);
            self.backdrop.show_with_dim(&self.app, dim_bg, move || {
                if let Some(l) = weak.upgrade() {
                    l.close();
                }
            });
            ui.window.set_keyboard_mode(KeyboardMode::Exclusive);
            ui.window.present();
            ui.entry.grab_focus();
            ui.window.downgrade()
        };

        glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(w) = window_for_anim.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
    }

    /// Open with `query` already typed (`cls ipc launcher search firefox`).
    pub fn search(self: &Rc<Self>, query: &str) {
        self.open_with_origin(LaunchOrigin::default());
        if let Some(ui) = self.ui.borrow().as_ref() {
            ui.entry.set_text(query);
            ui.entry.set_position(-1);
        }
    }

    pub fn close(&self) {
        self.backdrop.hide();
        let exit_ms = u64::from(self.config.borrow().theme.effective_animation_ms().min(220));
        let close_id = self.close_gen.get().wrapping_add(1);
        self.close_gen.set(close_id);

        let Some(win_weak) = self.ui.borrow().as_ref().map(|ui| {
            ui.window.set_keyboard_mode(KeyboardMode::None);
            if exit_ms > 0 {
                ui.window.remove_css_class("entering");
                ui.window.add_css_class("leaving");
                ui.window.queue_draw();
            } else {
                ui.window.set_visible(false);
            }
            ui.window.downgrade()
        }) else {
            return;
        };

        if exit_ms == 0 {
            if self.standalone
                && let Some(ui) = self.ui.borrow_mut().take()
            {
                ui.window.destroy();
            }
            return;
        }

        let close_gen = self.close_gen.clone();
        let standalone = self.standalone;
        glib::timeout_add_local_once(Duration::from_millis(exit_ms + 20), move || {
            if close_gen.get() != close_id {
                return;
            }
            if let Some(w) = win_weak.upgrade() {
                w.remove_css_class("leaving");
                if standalone {
                    w.destroy();
                } else {
                    w.set_visible(false);
                }
            }
        });
    }

    fn build(self: &Rc<Self>, pos: LauncherPosition, target_mon: Option<String>, from_trigger: bool) -> Ui {
        let config = self.config.borrow();
        let opts = &config.launcher;
        let (mut width, mut height) = opts.size.dimensions();
        let mut top_margin = if from_trigger { 12 } else { 80 };
        if let Some((mw, mh)) = crate::switcher::focused_monitor_size() {
            width = width.min((mw - 32).max(280));
            height = height.min((mh - 32).max(220));
            if pos == LauncherPosition::Top {
                top_margin = top_margin.min((mh - height - 16).max(12));
            }
        }

        let window = gtk::Window::builder().application(&self.app).decorated(false).build();
        window.add_css_class("cls-launcher");
        window.add_css_class(position_css_class(pos));
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-launcher")));
        window.set_exclusive_zone(-1);
        if let Some(mon_name) = target_mon.as_deref()
            && let Some(m) = crate::switcher::gdk_monitor(mon_name)
        {
            window.set_monitor(Some(&m));
        }

        let edge_margin = 12;
        match pos {
            LauncherPosition::Center => {}
            LauncherPosition::Top => {
                window.set_anchor(Edge::Top, true);
                window.set_margin(Edge::Top, top_margin);
            }
            LauncherPosition::Bottom => {
                window.set_anchor(Edge::Bottom, true);
                window.set_margin(Edge::Bottom, edge_margin);
            }
            LauncherPosition::Left => {
                window.set_anchor(Edge::Left, true);
                window.set_margin(Edge::Left, edge_margin);
            }
            LauncherPosition::Right => {
                window.set_anchor(Edge::Right, true);
                window.set_margin(Edge::Right, edge_margin);
            }
            LauncherPosition::TopLeft => {
                window.set_anchor(Edge::Top, true);
                window.set_anchor(Edge::Left, true);
                window.set_margin(Edge::Top, edge_margin);
                window.set_margin(Edge::Left, edge_margin);
            }
            LauncherPosition::TopRight => {
                window.set_anchor(Edge::Top, true);
                window.set_anchor(Edge::Right, true);
                window.set_margin(Edge::Top, edge_margin);
                window.set_margin(Edge::Right, edge_margin);
            }
            LauncherPosition::BottomLeft => {
                window.set_anchor(Edge::Bottom, true);
                window.set_anchor(Edge::Left, true);
                window.set_margin(Edge::Bottom, edge_margin);
                window.set_margin(Edge::Left, edge_margin);
            }
            LauncherPosition::BottomRight => {
                window.set_anchor(Edge::Bottom, true);
                window.set_anchor(Edge::Right, true);
                window.set_margin(Edge::Bottom, edge_margin);
                window.set_margin(Edge::Right, edge_margin);
            }
        }

        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["launcher-stage"])
            .build();

        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .css_classes(["launcher"])
            .width_request(width)
            .height_request(height)
            .build();

        let placeholder = match (opts.calculator, opts.commands) {
            (true, true) => "Search apps, = math, > run, ? actions…",
            (true, false) => "Search apps or = math…",
            (false, true) => "Search apps, > run, ? actions…",
            (false, false) => "Search apps…",
        };
        let entry = gtk::SearchEntry::builder().placeholder_text(placeholder).hexpand(true).build();
        panel.append(&entry);

        // Spotlight extra card (calculator / > command / ? action)
        let extra_row = gtk::Box::builder().spacing(10).valign(gtk::Align::Center).build();
        let extra_icon = gtk::Image::builder().pixel_size(20).build();
        let extra_text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
        let extra_title = gtk::Label::builder()
            .css_classes(["launcher-calc-result"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let extra_hint = gtk::Label::builder()
            .css_classes(["launcher-extra-hint"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        extra_text.append(&extra_title);
        extra_text.append(&extra_hint);
        extra_row.append(&extra_icon);
        extra_row.append(&extra_text);
        let extra_btn = gtk::Button::builder()
            .child(&extra_row)
            .css_classes(["launcher-extra"])
            .visible(false)
            .focusable(false)
            .build();
        panel.append(&extra_btn);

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
        let empty = gtk::Label::builder()
            .label("No apps match")
            .css_classes(["empty"])
            .vexpand(true)
            .visible(false)
            .build();
        panel.append(&scrolled);
        panel.append(&empty);
        if opts.show_footer {
            let footer = gtk::Label::builder()
                .label("Enter  launch    ↑↓  select    = math  > cmd  ? action    Esc  close")
                .css_classes(["footer"])
                .halign(gtk::Align::Center)
                .build();
            panel.append(&footer);
        }
        stage.append(&panel);
        window.set_child(Some(&stage));

        let ui = Ui {
            window: window.clone(),
            entry: entry.clone(),
            extra_btn: extra_btn.clone(),
            extra_title,
            extra_hint,
            extra_icon,
            extra_action: RefCell::new(None),
            store,
            selection,
            view: view.clone(),
            empty,
            results: RefCell::new(Vec::new()),
            filtered: RefCell::default(),
            was_active: Cell::new(false),
            built_pos: pos,
            built_monitor: target_mon,
        };

        let weak = Rc::downgrade(self);
        extra_btn.connect_clicked(move |_| {
            if let Some(l) = weak.upgrade() {
                l.activate_extra();
            }
        });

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
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                    let stale = l.ui.borrow().as_ref().is_some_and(|ui| {
                        *ui.filtered.borrow() != ui.entry.text().trim().to_lowercase()
                    });
                    if stale {
                        l.refilter();
                    }
                    l.activate_primary();
                    return glib::Propagation::Stop;
                }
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
        let raw = ui.entry.text();
        let trimmed = raw.trim();
        let query = trimmed.to_lowercase();
        *ui.filtered.borrow_mut() = query.clone();

        let (calc_on, cmd_on, by_usage) = {
            let c = self.config.borrow();
            (
                c.launcher.calculator,
                c.launcher.commands,
                c.launcher.history && c.launcher.sort == LauncherSort::Usage,
            )
        };

        // Update Spotlight extra card
        let extra = spotlight_extra(trimmed, calc_on, cmd_on);
        match extra {
            Some((icon, title, hint, act)) => {
                ui.extra_icon.set_icon_name(Some(icon));
                ui.extra_title.set_text(&title);
                ui.extra_hint.set_text(&hint);
                ui.extra_btn.set_visible(true);
                *ui.extra_action.borrow_mut() = Some(act);
            }
            None => {
                ui.extra_btn.set_visible(false);
                *ui.extra_action.borrow_mut() = None;
            }
        }

        // Prefix modes (`=`, `>`, `?`) focus on the extra card rather than unrelated apps.
        let prefix_mode = (calc_on && trimmed.starts_with('='))
            || (cmd_on && (trimmed.starts_with('>') || trimmed.starts_with('?')));

        if prefix_mode {
            ui.store.splice(0, ui.store.n_items(), &[] as &[DesktopAppInfo]);
            ui.results.borrow_mut().clear();
            ui.view.widget().set_visible(false);
            ui.empty.set_visible(false);
            return;
        }

        let apps = self.apps.borrow();
        let history = self.history.borrow();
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
        ui.empty.set_visible(items.is_empty() && ui.extra_action.borrow().is_none());
        ui.view.widget().set_visible(!items.is_empty());
        *ui.results.borrow_mut() = indices;
        if !items.is_empty() {
            ui.selection.set_selected(0);
            ui.view.scroll_to(0);
        }
    }

    fn activate_primary(&self) {
        let has_extra_priority = {
            let guard = self.ui.borrow();
            let Some(ui) = guard.as_ref() else { return };
            let q = ui.entry.text();
            let t = q.trim();
            ui.extra_action.borrow().is_some()
                && (t.starts_with('=') || t.starts_with('>') || t.starts_with('?') || ui.store.n_items() == 0)
        };
        if has_extra_priority {
            self.activate_extra();
        } else {
            self.launch_selected();
        }
    }

    fn activate_extra(&self) {
        let act = self.ui.borrow().as_ref().and_then(|ui| ui.extra_action.borrow().clone());
        let Some(act) = act else { return };
        match act {
            ExtraAction::CopyCalc(val) => {
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(&val);
                }
                if glib::find_program_in_path("wl-copy").is_some() {
                    let _ = std::process::Command::new("wl-copy").arg("--").arg(&val).spawn();
                }
                self.close();
            }
            ExtraAction::RunCommand(cmd) => {
                if !cmd.is_empty() {
                    let _ = cls_hypr::dispatch(&format!("hl.dsp.exec_cmd({})", cls_hypr::lua_string(&cmd)));
                }
                self.close();
            }
            ExtraAction::QuickAction { action, param } => {
                self.close();
                if action == "settings" {
                    let exe = crate::self_exe();
                    let _ = std::process::Command::new(exe).arg("settings").spawn();
                } else if action == "wallpaper-next" {
                    let exe = crate::self_exe();
                    let _ = std::process::Command::new(exe).args(["wallpaper", "next"]).spawn();
                } else {
                    self.app.activate_action(action, param.map(|p| p.to_variant()).as_ref());
                }
            }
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

fn position_css_class(pos: LauncherPosition) -> &'static str {
    match pos {
        LauncherPosition::Center => "from-center",
        LauncherPosition::Top => "from-top",
        LauncherPosition::Bottom => "from-bottom",
        LauncherPosition::Left => "from-left",
        LauncherPosition::Right => "from-right",
        LauncherPosition::TopLeft => "from-top-left",
        LauncherPosition::TopRight => "from-top-right",
        LauncherPosition::BottomLeft => "from-bottom-left",
        LauncherPosition::BottomRight => "from-bottom-right",
    }
}

fn spotlight_extra(
    trimmed: &str,
    calc_on: bool,
    cmd_on: bool,
) -> Option<(&'static str, String, String, ExtraAction)> {
    if cmd_on && let Some(rest) = trimmed.strip_prefix('>') {
        let cmd = rest.trim();
        let label = if cmd.is_empty() { "Type a shell command…".to_owned() } else { format!("Run: {cmd}") };
        return Some((
            "utilities-terminal-symbolic",
            label,
            "Enter or click to run via Hyprland".into(),
            ExtraAction::RunCommand(cmd.to_owned()),
        ));
    }
    if cmd_on && let Some(rest) = trimmed.strip_prefix('?') {
        let q = rest.trim().to_lowercase();
        const ACTIONS: [(&str, &str, &str, Option<&str>); 12] = [
            ("Power menu", "power menu lock suspend reboot", "power-menu", Some("open")),
            ("Process monitor", "processes cpu memory top kill", "processes", Some("open")),
            ("Control center", "control center quick toggles", "control-center", Some("open")),
            ("Settings", "settings preferences config", "settings", None),
            ("Clipboard history", "clipboard copy paste", "clipboard", Some("open")),
            ("Notification center", "notifications history dnd", "notifications", Some("open")),
            ("Toggle Night Light", "night light gamma warmth", "night-light", Some("toggle")),
            ("Toggle Low Power mode", "low power battery eco saver mode", "mode", Some("toggle-low-power")),
            ("Toggle Gaming mode", "gaming game performance mode", "mode", Some("toggle-gaming")),
            ("Normal mode", "normal mode exit restore", "mode", Some("normal")),
            ("Next wallpaper", "wallpaper background next", "wallpaper-next", None),
            ("Reload CLS", "reload config css", "reload", None),
        ];
        if let Some((name, _, action, param)) = ACTIONS
            .iter()
            .find(|(n, kw, _, _)| q.is_empty() || n.to_lowercase().contains(&q) || kw.contains(&q))
        {
            return Some((
                "system-run-symbolic",
                (*name).to_owned(),
                "Enter or click to trigger action".into(),
                ExtraAction::QuickAction { action, param: *param },
            ));
        }
    }
    if calc_on {
        let expr = trimmed.strip_prefix('=').map(str::trim);
        let should_eval = expr.is_some()
            || (trimmed.chars().any(|c| c.is_ascii_digit())
                && trimmed.chars().any(|c| "+-*/^%()".contains(c)));
        if should_eval {
            let source = expr.unwrap_or(trimmed);
            if let Some(res) = eval_math(source) {
                let formatted = format_number(res);
                return Some((
                    "accessories-calculator-symbolic",
                    format!("= {formatted}"),
                    "Enter or click to copy result".into(),
                    ExtraAction::CopyCalc(formatted),
                ));
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------
// Pure-Rust math evaluator for Spotlight calculator
// ---------------------------------------------------------------------------------------

pub fn eval_math(input: &str) -> Option<f64> {
    let tokens = tokenize_math(input)?;
    if tokens.is_empty() {
        return None;
    }
    let mut pos = 0;
    let val = parse_expr(&tokens, &mut pos)?;
    if pos == tokens.len() && val.is_finite() { Some(val) } else { None }
}

fn format_number(v: f64) -> String {
    let v = if v.abs() < 1e-12 { 0.0 } else { v };
    if (v - v.round()).abs() < 1e-10 && v.abs() < 1e15 {
        format!("{:.0}", v.round())
    } else {
        let s = format!("{v:.8}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(char),
    LParen,
    RParen,
}

fn tokenize_math(s: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == '_') {
                i += 1;
            }
            let num_str: String = chars[start..i].iter().filter(|&&ch| ch != '_').collect();
            let val = num_str.parse::<f64>().ok()?;
            out.push(Tok::Num(val));
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            out.push(Tok::Ident(ident.to_ascii_lowercase()));
            continue;
        }
        match c {
            '+' | '-' | '*' | '/' | '%' | '^' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            _ => return None,
        }
    }
    Some(out)
}

fn parse_expr(toks: &[Tok], pos: &mut usize) -> Option<f64> {
    let mut lhs = parse_term(toks, pos)?;
    while let Some(Tok::Op(op @ ('+' | '-'))) = toks.get(*pos) {
        *pos += 1;
        let rhs = parse_term(toks, pos)?;
        lhs = if *op == '+' { lhs + rhs } else { lhs - rhs };
    }
    Some(lhs)
}

fn parse_term(toks: &[Tok], pos: &mut usize) -> Option<f64> {
    let mut lhs = parse_power(toks, pos)?;
    while let Some(Tok::Op(op @ ('*' | '/' | '%'))) = toks.get(*pos) {
        *pos += 1;
        let rhs = parse_power(toks, pos)?;
        lhs = match op {
            '*' => lhs * rhs,
            '/' => {
                if rhs == 0.0 {
                    return None;
                }
                lhs / rhs
            }
            '%' => {
                if rhs == 0.0 {
                    return None;
                }
                lhs % rhs
            }
            _ => unreachable!(),
        };
    }
    Some(lhs)
}

fn parse_power(toks: &[Tok], pos: &mut usize) -> Option<f64> {
    let base = parse_unary(toks, pos)?;
    if let Some(Tok::Op('^')) = toks.get(*pos) {
        *pos += 1;
        let exp = parse_power(toks, pos)?;
        Some(base.powf(exp))
    } else {
        Some(base)
    }
}

fn parse_unary(toks: &[Tok], pos: &mut usize) -> Option<f64> {
    match toks.get(*pos) {
        Some(Tok::Op('-')) => {
            *pos += 1;
            Some(-parse_unary(toks, pos)?)
        }
        Some(Tok::Op('+')) => {
            *pos += 1;
            parse_unary(toks, pos)
        }
        _ => parse_primary(toks, pos),
    }
}

fn parse_primary(toks: &[Tok], pos: &mut usize) -> Option<f64> {
    match toks.get(*pos) {
        Some(Tok::Num(n)) => {
            *pos += 1;
            Some(*n)
        }
        Some(Tok::LParen) => {
            *pos += 1;
            let v = parse_expr(toks, pos)?;
            if toks.get(*pos) == Some(&Tok::RParen) {
                *pos += 1;
                Some(v)
            } else {
                None
            }
        }
        Some(Tok::Ident(name)) => {
            *pos += 1;
            match name.as_str() {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                func => {
                    if toks.get(*pos) != Some(&Tok::LParen) {
                        return None;
                    }
                    *pos += 1;
                    let arg = parse_expr(toks, pos)?;
                    if toks.get(*pos) != Some(&Tok::RParen) {
                        return None;
                    }
                    *pos += 1;
                    match func {
                        "sqrt" => (arg >= 0.0).then(|| arg.sqrt()),
                        "abs" => Some(arg.abs()),
                        "sin" => Some(arg.sin()),
                        "cos" => Some(arg.cos()),
                        "tan" => Some(arg.tan()),
                        "ln" => (arg > 0.0).then(|| arg.ln()),
                        "log" => (arg > 0.0).then(|| arg.log10()),
                        "round" => Some(arg.round()),
                        "floor" => Some(arg.floor()),
                        "ceil" => Some(arg.ceil()),
                        _ => None,
                    }
                }
            }
        }
        _ => None,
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

/// Start (or signal) the launcher process with an action. Used by the shell when
/// `launcher.unload_on_close` is on.
pub fn spawn_process(action: &str) {
    let exe = crate::self_exe();
    let argv = [exe.as_os_str(), std::ffi::OsStr::new("launcher"), std::ffi::OsStr::new(action)];
    match gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
        Ok(child) => child.wait_async(gio::Cancellable::NONE, |_| {}),
        Err(e) => eprintln!("cls: starting the launcher process failed: {e}"),
    }
}

/// `cls launcher [ACTION]`: run the launcher on its own.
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
        let args = cmdline.arguments();
        let action = args.get(2).map(|a| a.to_string_lossy().into_owned()).unwrap_or_else(|| "toggle".into());
        let launcher = state.borrow().as_ref().map(|(l, _)| l.clone());
        if let Some(l) = launcher {
            l.run_action(&action);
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

struct Launch<'a> {
    args: &'a str,
    app_prefix: &'a str,
    terminal: Option<String>,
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

pub(crate) fn terminal(configured: &str) -> String {
    if !configured.trim().is_empty() {
        return configured.trim().to_owned();
    }
    if let Ok(t) = std::env::var("TERMINAL") {
        let t = t.trim();
        if !t.is_empty() {
            return cls_config::terminal_prefix(t);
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

    #[test]
    fn math_evaluator_handles_precedence_and_functions() {
        assert_eq!(eval_math("2+2"), Some(4.0));
        assert_eq!(eval_math("2 + 3 * 4"), Some(14.0));
        assert_eq!(eval_math("(2 + 3) * 4"), Some(20.0));
        assert_eq!(eval_math("-5 + 10"), Some(5.0));
        assert_eq!(eval_math("2^10"), Some(1024.0));
        assert_eq!(eval_math("sqrt(144)"), Some(12.0));
        assert_eq!(format_number(10.0 / 4.0), "2.5");
        assert_eq!(eval_math("10 / 0"), None);
        assert_eq!(eval_math("firefox"), None);
    }

    #[test]
    fn origin_parsing() {
        let (verb, o) = parse_action("toggle@top_left@DP-1");
        assert_eq!(verb, "toggle");
        assert_eq!(o.position, Some(LauncherPosition::TopLeft));
        assert_eq!(o.monitor.as_deref(), Some("DP-1"));
        assert_eq!(position_from_dock(BarEdge::Bottom), LauncherPosition::Bottom);
        assert_eq!(position_from_bar(BarEdge::Top, FlyoutAlign::Start), LauncherPosition::TopLeft);
    }
}
