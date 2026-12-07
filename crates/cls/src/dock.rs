//! Docks: pinned apps plus running ones, on any edge of any monitor.
//!
//! - Left click starts an app, focuses its most recent window, or (when it already has
//!   focus) cycles through its windows. Focusing reaches hidden windows the same way the
//!   Alt-Tab switcher does.
//! - Middle click starts another instance (or closes a window, `middle_click`).
//! - Scrolling cycles through an app's windows.
//! - Right click lists the app's windows and offers new window / pin / unpin / close.
//! - Pinned apps can be dragged to reorder them; dropping a running app among them pins it.
//!   Pin edits are written to config.toml, which the shell then reloads.
//!
//! Hiding: `never`, `auto` (until the pointer touches the edge) or `intellihide` (only when
//! a window on the dock's workspace would be under it).
//!
//! Magnification is a CSS transform on the icon. The window keeps some transparent room
//! for the grown icons on the inner side, and that room is left out of the input region so
//! it never eats clicks meant for the windows below.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::{
    Config, Dock as DockConfig, DockHide, DockIndicator, DockMiddleClick, Edge as DockEdge, LayerChoice,
    NAMESPACE_PREFIX, WindowScope,
};
use cls_hypr::{Client, Monitor, Rect};

use crate::state::HyprState;

// ---------------------------------------------------------------------------------------
// Model (no GTK): what the dock shows and what a click does
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Win {
    pub address: String,
    pub title: String,
    pub focused: bool,
    /// Hyprland's focusHistoryID: lower is more recent.
    pub history: i64,
    /// Creation order.
    pub order: u64,
}

/// One icon in the dock.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Desktop id (`firefox.desktop`) when the app is known.
    pub app_id: Option<String>,
    /// Window class, for running apps.
    pub class: String,
    pub pinned: bool,
    /// The app's windows, most recently used first.
    pub windows: Vec<Win>,
}

impl Item {
    pub fn focused(&self) -> bool {
        self.windows.iter().any(|w| w.focused)
    }

    /// What decides whether the icons must be recreated. Window counts and focus are
    /// updated in place, so hovering an icon survives focus changes.
    fn identity(&self) -> (Option<&str>, &str, bool) {
        (self.app_id.as_deref(), &self.class, self.pinned)
    }

    /// Tooltip: the app's name, or the window title for apps without a desktop file.
    fn label(&self, app: Option<&gio_unix::DesktopAppInfo>) -> String {
        match app {
            Some(a) => crate::apps::name_of(a),
            None => self.windows.first().map(|w| w.title.clone()).unwrap_or_else(|| self.class.clone()),
        }
    }
}

/// Where a dock is: its monitor and the workspace that monitor shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub monitor_id: i64,
    pub workspace: i64,
}

/// The dock's icons: pinned apps in their configured order, then running apps in the order
/// they were started (so icons do not jump around as focus changes). `resolve` maps a window
/// class to a desktop id.
pub fn items(dock: &DockConfig, clients: &[Client], place: Place, resolve: &dyn Fn(&str) -> Option<String>) -> Vec<Item> {
    struct Group {
        key: String,
        app_id: Option<String>,
        class: String,
        windows: Vec<Win>,
        first: u64,
    }
    let mut groups: Vec<Group> = Vec::new();
    let in_scope = |c: &&Client| match dock.running_scope {
        WindowScope::All => true,
        WindowScope::Monitor => c.monitor == place.monitor_id,
        WindowScope::Workspace => c.workspace.id == place.workspace,
    };
    for c in clients.iter().filter(|c| c.mapped && !c.address.is_empty()).filter(in_scope) {
        let app_id = resolve(&c.class).map(|id| cls_config::desktop_id(&id));
        let key = app_id.clone().unwrap_or_else(|| format!("class:{}", c.class));
        let win = Win {
            address: c.address.clone(),
            title: c.title.clone(),
            focused: c.focus_history_id == 0,
            history: c.focus_history_id,
            order: c.creation_order(),
        };
        match groups.iter_mut().find(|g| g.key == key) {
            Some(g) => {
                g.first = g.first.min(win.order);
                g.windows.push(win);
            }
            None => groups.push(Group { key, app_id, class: c.class.clone(), first: win.order, windows: vec![win] }),
        }
    }
    for g in &mut groups {
        g.windows.sort_by_key(|w| (w.history < 0, w.history));
    }

    let mut out: Vec<Item> = Vec::new();
    for id in dock.pinned.iter().map(|p| cls_config::desktop_id(p)) {
        if out.iter().any(|i| i.app_id.as_deref() == Some(id.as_str())) {
            continue;
        }
        let (class, windows) = match groups.iter().position(|g| g.key == id) {
            Some(i) => {
                let g = groups.remove(i);
                (g.class, g.windows)
            }
            None => (String::new(), Vec::new()),
        };
        out.push(Item { app_id: Some(id), class, pinned: true, windows });
    }
    if dock.show_running {
        groups.sort_by_key(|g| g.first);
        out.extend(groups.into_iter().map(|g| Item { app_id: g.app_id, class: g.class, pinned: false, windows: g.windows }));
    }
    if !dock.group_by_app {
        out = out
            .into_iter()
            .flat_map(|item| {
                if item.windows.len() <= 1 {
                    return vec![item];
                }
                let mut windows = item.windows.clone();
                windows.sort_by_key(|w| w.order);
                windows.into_iter().map(|w| Item { windows: vec![w], ..item.clone() }).collect()
            })
            .collect();
    }
    out
}

/// The window `step` (+1 / -1) away from the focused one, going through the app's windows in
/// the order they were opened. With none focused: the most recent one.
pub fn cycle(item: &Item, step: i32) -> Option<&Win> {
    let mut windows: Vec<&Win> = item.windows.iter().collect();
    windows.sort_by_key(|w| w.order);
    let Some(i) = windows.iter().position(|w| w.focused) else { return item.windows.first() };
    let n = windows.len() as i32;
    Some(windows[(i as i32 + step).rem_euclid(n) as usize])
}

#[derive(Debug, Clone, PartialEq)]
pub enum Click {
    Launch,
    Focus(String),
    Nothing,
}

pub fn left_click(item: &Item) -> Click {
    match item.windows.first() {
        None if item.app_id.is_some() => Click::Launch,
        None => Click::Nothing,
        Some(w) if w.focused && item.windows.len() > 1 => {
            cycle(item, 1).map(|w| Click::Focus(w.address.clone())).unwrap_or(Click::Nothing)
        }
        Some(w) => Click::Focus(w.address.clone()),
    }
}

/// Return the compositor's centering area and the extra layer margin. Zone -1
/// ignores every reservation, so restore only other panels on the dock's own edge.
fn placement(m: &Monitor, dock: &DockConfig, own: i32) -> (Rect, i64) {
    if !dock.center_on_screen {
        return (m.usable_rect(), 0);
    }
    let [left, top, right, bottom] = m.reserved;
    let reserved = match dock.edge {
        DockEdge::Top => top,
        DockEdge::Bottom => bottom,
        DockEdge::Left => left,
        DockEdge::Right => right,
    };
    (m.logical_rect(), (reserved - i64::from(own)).max(0))
}

/// Where the dock sits on its monitor (layout coordinates), given its size.
pub fn dock_rect(monitor: Rect, edge: DockEdge, margin: i64, (w, h): (i64, i64)) -> Rect {
    let cx = monitor.x + (monitor.w - w) / 2;
    let cy = monitor.y + (monitor.h - h) / 2;
    match edge {
        DockEdge::Bottom => Rect { x: cx, y: monitor.y + monitor.h - margin - h, w, h },
        DockEdge::Top => Rect { x: cx, y: monitor.y + margin, w, h },
        DockEdge::Left => Rect { x: monitor.x + margin, y: cy, w, h },
        DockEdge::Right => Rect { x: monitor.x + monitor.w - margin - w, y: cy, w, h },
    }
}

/// Whether a window shown on the dock's monitor covers the dock (intellihide).
pub fn overlapped(clients: &[Client], monitor_id: i64, workspaces: &[i64], dock: Rect) -> bool {
    clients
        .iter()
        .filter(|c| c.mapped && c.monitor == monitor_id && workspaces.contains(&c.workspace.id))
        .any(|c| c.fullscreen > 0 || c.rect().intersects(&dock))
}

// ---------------------------------------------------------------------------------------
// GTK
// ---------------------------------------------------------------------------------------

/// One dock on one monitor.
pub struct DockView {
    window: gtk::Window,
    // A layer cannot both ignore perpendicular reservations (-1) and reserve space
    // (>0). Only a screen-centered exclusive dock needs this tiny second surface.
    reservation: Option<gtk::Window>,
    app: gtk::Application,
    /// The config the dock was built from (its layout and look).
    config: Config,
    /// The latest config, for what a click does (launch options, Alt-Tab settings), so
    /// changes there do not need a rebuild.
    live: RefCell<Config>,
    index: usize,
    monitor: String,
    body: gtk::Box,
    /// Whether the dock is currently shown.
    shown: Cell<bool>,
    /// Transparent room for magnified icons, in pixels, on the inner side.
    headroom: i32,
    /// The input region last given to the surface; setting it again would cause another
    /// layout, and so on forever.
    input_region: Cell<(i32, i32, i32, i32)>,
    items: RefCell<Vec<Item>>,
    /// The icon widget and its indicator box for each item, in the same order.
    slots: RefCell<Vec<(gtk::Box, gtk::Box)>>,
    hover: Cell<bool>,
    menu_open: Cell<bool>,
    overlap: Cell<bool>,
    /// "Show the dock" from the keybind (`cls ipc dock toggle`), shared by all docks.
    peek: Rc<Cell<bool>>,
    hide_timer: RefCell<Option<glib::SourceId>>,
}

impl DockView {
    pub fn new(
        app: &gtk::Application,
        config: &Config,
        index: usize,
        monitor: &gdk::Monitor,
        connector: &str,
        peek: Rc<Cell<bool>>,
    ) -> Rc<Self> {
        let dock = &config.docks[index];
        let vertical = dock.edge.is_vertical();
        // Not resizable: the surface then always follows the content, so it shrinks when the
        // dock loses icons. Hiding does not resize it (that would mean a new surface size on
        // every animation frame); the content slides out and the input region shrinks.
        let window = gtk::Window::builder().application(app).decorated(false).resizable(false).build();
        window.set_widget_name(&format!("dock-{}", dock.name));
        window.add_css_class("cls-dock");
        window.add_css_class(dock.edge.as_str());
        window.init_layer_shell();
        window.set_layer(match dock.layer {
            LayerChoice::Top => Layer::Top,
            LayerChoice::Overlay => Layer::Overlay,
        });
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-dock-{}", dock.name)));
        window.set_monitor(Some(monitor));
        window.set_keyboard_mode(KeyboardMode::None);
        let edge = layer_edge(dock.edge);
        window.set_anchor(edge, true);
        window.set_margin(edge, 0);
        window.set_exclusive_zone(if dock.center_on_screen { -1 } else { 0 });
        let reservation = (dock.center_on_screen && dock.exclusive && dock.hide == DockHide::Never).then(|| {
            let w = gtk::Window::builder().application(app).decorated(false).resizable(false)
                .default_width(1).default_height(1).build();
            w.add_css_class("cls-reservation");
            w.init_layer_shell();
            w.set_namespace(Some("cls-reservation"));
            w.set_monitor(Some(monitor));
            w.set_layer(Layer::Top);
            w.set_keyboard_mode(KeyboardMode::None);
            w.set_anchor(edge, true);
            w.connect_realize(|w| {
                if let Some(s) = w.surface() {
                    s.set_input_region(Some(&gtk::cairo::Region::create()));
                }
            });
            w
        });

        let along = if vertical { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
        let across = if vertical { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical };
        let body = gtk::Box::builder().orientation(along).spacing(dock.spacing as i32).css_classes(["dock"]).build();
        body.set_halign(gtk::Align::Center);
        body.set_valign(gtk::Align::Center);

        // The gap to the screen edge and the room for magnified icons are part of the
        // frame, so the frame slides out as a whole.
        let headroom = if dock.magnify {
            (dock.icon_size as f32 * (dock.magnify_scale.clamp(1.0, 2.0) - 1.0)).ceil() as i32 + 2
        } else {
            0
        };
        // Body plus the gaps around it; slides out of view when the window has the `hidden`
        // CSS class.
        let frame = gtk::Box::builder().orientation(across).css_classes(["dock-frame"]).build();
        frame.append(&body);
        let margin = dock.margin as i32;
        match dock.edge {
            DockEdge::Bottom => {
                frame.set_margin_bottom(margin);
                frame.set_margin_top(headroom);
            }
            DockEdge::Top => {
                frame.set_margin_top(margin);
                frame.set_margin_bottom(headroom);
            }
            DockEdge::Left => {
                frame.set_margin_start(margin);
                frame.set_margin_end(headroom);
            }
            DockEdge::Right => {
                frame.set_margin_end(margin);
                frame.set_margin_start(headroom);
            }
        }
        let starts_hidden = dock.hide == DockHide::Auto;
        if starts_hidden {
            window.add_css_class("hidden");
        }
        window.set_child(Some(&frame));

        let view = Rc::new(Self {
            window,
            reservation,
            app: app.clone(),
            config: config.clone(),
            live: RefCell::new(config.clone()),
            index,
            monitor: connector.to_owned(),
            body,
            shown: Cell::new(!starts_hidden),
            headroom,
            input_region: Cell::new((0, 0, 0, 0)),
            items: RefCell::new(Vec::new()),
            slots: RefCell::new(Vec::new()),
            hover: Cell::new(false),
            menu_open: Cell::new(false),
            overlap: Cell::new(false),
            peek,
            hide_timer: RefCell::new(None),
        });
        view.watch_pointer();
        view.keep_input_region();
        view
    }

    /// Take a config change that does not alter the dock itself.
    pub fn set_config(&self, config: &Config) {
        *self.live.borrow_mut() = config.clone();
    }

    fn dock(&self) -> &DockConfig {
        &self.config.docks[self.index]
    }

    pub fn present(&self) {
        if let Some(w) = &self.reservation {
            w.present();
        }
        self.window.present();
    }

    pub fn destroy(&self) {
        if let Some(w) = &self.reservation {
            w.destroy();
        }
        self.window.destroy();
    }

    /// New Hyprland state: rebuild the icons if the apps changed, re-check intellihide.
    pub fn update(self: &Rc<Self>, state: &HyprState) {
        let dock = self.dock();
        let monitor = state.monitor(&self.monitor);
        let place = Place {
            monitor_id: monitor.map(|m| m.id).unwrap_or(-1),
            workspace: monitor.map(|m| m.active_workspace.id).unwrap_or(0),
        };
        let resolve = |class: &str| crate::apps::app_for_class(class).map(|a| crate::apps::id_of(&a));
        let new = items(dock, &state.clients, place, &resolve);
        let same = self.body.first_child().is_some() && {
            let old = self.items.borrow();
            old.len() == new.len() && old.iter().zip(&new).all(|(a, b)| a.identity() == b.identity())
        };
        let refresh = same && *self.items.borrow() != new;
        *self.items.borrow_mut() = new;
        if !same {
            self.rebuild();
        } else if refresh {
            let items = self.items.borrow();
            for (item, (widget, indicator)) in items.iter().zip(self.slots.borrow().iter()) {
                self.show_state(dock, item, widget, indicator);
            }
        }

        if let Some(m) = monitor {
            let own = self.reservation.as_ref().map_or(0, |w| w.exclusive_zone());
            let (area, inset) = placement(m, dock, own);
            let own_edge = layer_edge(dock.edge);
            if self.window.margin(own_edge) != inset as i32 {
                self.window.set_margin(own_edge, inset as i32);
            }
            if dock.hide == DockHide::Intellihide {
                let (_, w, _, _) = self.body.measure(gtk::Orientation::Horizontal, -1);
                let (_, h, _, _) = self.body.measure(gtk::Orientation::Vertical, -1);
                let rect = dock_rect(area, dock.edge, dock.margin as i64 + inset, (w as i64, h as i64));
                let shown: Vec<i64> = [m.active_workspace.id, m.special_workspace.id].into_iter().filter(|id| *id != 0).collect();
                self.overlap.set(overlapped(&state.clients, m.id, &shown, rect));
            }
        }
        self.update_reveal();
    }

    /// Show or hide according to the hide mode, the pointer, open menus and the keybind.
    pub fn update_reveal(&self) {
        let dock = self.dock();
        let wanted = self.hover.get() || self.menu_open.get() || self.peek.get();
        let show = match dock.hide {
            DockHide::Never => true,
            DockHide::Auto => wanted,
            DockHide::Intellihide => wanted || !self.overlap.get(),
        };
        if self.shown.replace(show) == show {
            return;
        }
        // The `hidden` class slides the frame away and gives the window an almost invisible
        // background: GTK sends no new frame at all when nothing would be drawn, which left
        // the last visible frame on screen (and a dock hidden from the start never appeared).
        if show {
            self.window.remove_css_class("hidden");
        } else {
            self.window.add_css_class("hidden");
        }
        self.apply_input_region();
    }

    /// Hovering the dock (or, while hidden, the strip at the screen edge) shows it; leaving
    /// hides it again after `hide_delay_ms`.
    fn watch_pointer(self: &Rc<Self>) {
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_enter(move |_, _, _| {
            if let Some(v) = weak.upgrade() {
                // Back before the hide delay ran out: stay.
                if let Some(id) = v.hide_timer.borrow_mut().take() {
                    id.remove();
                }
                v.hover.set(true);
                v.update_reveal();
            }
        });
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            let Some(v) = weak.upgrade() else { return };
            let delay = v.dock().hide_delay_ms as u64;
            let weak = Rc::downgrade(&v);
            let id = glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                if let Some(v) = weak.upgrade() {
                    v.hide_timer.replace(None);
                    v.hover.set(false);
                    v.update_reveal();
                }
            });
            if let Some(old) = v.hide_timer.replace(Some(id)) {
                old.remove();
            }
        });
        self.window.add_controller(motion);
    }

    /// Keep the input region right: while shown, everything but the transparent room for
    /// magnified icons (clicks there reach the windows below); while hidden, a 2px strip at
    /// the screen edge for the pointer to touch. Redone whenever the surface changes size.
    fn keep_input_region(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.window.connect_realize(move |w| {
            let Some(surface) = w.surface() else { return };
            let weak = weak.clone();
            surface.connect_layout(move |_, _, _| {
                if let Some(v) = weak.upgrade() {
                    v.apply_input_region();
                }
            });
        });
    }

    fn apply_input_region(&self) {
        let Some(surface) = self.window.surface() else { return };
        let (width, height) = (surface.width(), surface.height());
        if width <= 0 || height <= 0 {
            return;
        }
        let edge = self.dock().edge;
        let rect = if self.shown.get() {
            let room = self.headroom.min(width.min(height) - 2).max(0);
            match edge {
                DockEdge::Bottom => (0, room, width, height - room),
                DockEdge::Top => (0, 0, width, height - room),
                DockEdge::Left => (0, 0, width - room, height),
                DockEdge::Right => (room, 0, width - room, height),
            }
        } else {
            match edge {
                DockEdge::Bottom => (0, height - 2, width, 2),
                DockEdge::Top => (0, 0, width, 2),
                DockEdge::Left => (0, 0, 2, height),
                DockEdge::Right => (width - 2, 0, 2, height),
            }
        };
        let rect = (rect.0, rect.1, rect.2.max(1), rect.3.max(1));
        // Setting the same region again would trigger another layout, and so on forever.
        if self.input_region.replace(rect) == rect {
            return;
        }
        let region = gtk::cairo::Region::create_rectangle(&gtk::cairo::RectangleInt::new(rect.0, rect.1, rect.2, rect.3));
        surface.set_input_region(Some(&region));
    }

    /// Recreate the icons from `items`.
    fn rebuild(self: &Rc<Self>) {
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child);
        }
        self.slots.borrow_mut().clear();
        let dock = self.dock().clone();
        if dock.launcher_button {
            self.body.append(&self.launcher_button(&dock));
        }
        let items = self.items.borrow().clone();
        let mut previous_pinned = None;
        for (i, item) in items.iter().enumerate() {
            if dock.separator && previous_pinned == Some(true) && !item.pinned {
                let orientation =
                    if dock.edge.is_vertical() { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical };
                self.body.append(&gtk::Separator::builder().orientation(orientation).css_classes(["dock-separator"]).build());
            }
            previous_pinned = Some(item.pinned);
            let (widget, indicator) = self.item_widget(&dock, item, i);
            self.body.append(&widget);
            self.slots.borrow_mut().push((widget, indicator));
        }
        if dock.hide == DockHide::Never && dock.exclusive {
            let across = if dock.edge.is_vertical() { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical };
            let (_, size, _, _) = self.body.measure(across, -1);
            self.reservation.as_ref().unwrap_or(&self.window).set_exclusive_zone(size + dock.margin as i32);
        }
    }

    fn launcher_button(self: &Rc<Self>, dock: &DockConfig) -> gtk::Widget {
        let image = gtk::Image::from_icon_name(&self.config.widgets.launcher_button.icon);
        image.set_pixel_size((dock.icon_size as f32 * 0.6) as i32);
        // Same footprint as an app icon.
        let size = dock.icon_size.clamp(16, 256) as i32;
        image.set_size_request(size, size);
        let item = self.item_box(dock, &image, &gtk::Box::new(gtk::Orientation::Horizontal, 0));
        item.add_css_class("dock-launcher");
        if dock.tooltips {
            item.set_tooltip_text(Some("Apps"));
        }
        let click = gtk::GestureClick::new();
        let app = self.app.downgrade();
        let pos = crate::launcher::position_from_dock(dock.edge);
        let target = format!("toggle@{}@{}", pos.as_str(), self.monitor);
        click.connect_released(move |_, _, _, _| {
            if let Some(app) = app.upgrade() {
                app.activate_action("launcher", Some(&target.to_variant()));
            }
        });
        item.add_controller(click);
        item.upcast()
    }

    /// An icon with its window indicator on the screen-edge side.
    fn item_box(&self, dock: &DockConfig, image: &gtk::Image, indicator: &gtk::Box) -> gtk::Box {
        let across = if dock.edge.is_vertical() { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical };
        let item = gtk::Box::builder().orientation(across).spacing(2).css_classes(["dock-item"]).build();
        indicator.add_css_class("dock-indicator");
        image.add_css_class("dock-icon");
        indicator.set_halign(gtk::Align::Center);
        indicator.set_valign(gtk::Align::Center);
        image.set_halign(gtk::Align::Center);
        image.set_valign(gtk::Align::Center);
        match dock.edge {
            DockEdge::Bottom | DockEdge::Right => {
                item.append(image);
                item.append(indicator);
            }
            DockEdge::Top | DockEdge::Left => {
                item.append(indicator);
                item.append(image);
            }
        }
        item
    }

    /// Window indicator, running/active classes and tooltip for an item.
    fn show_state(&self, dock: &DockConfig, item: &Item, widget: &gtk::Box, indicator: &gtk::Box) {
        while let Some(child) = indicator.first_child() {
            indicator.remove(&child);
        }
        let n = item.windows.len();
        match dock.indicator {
            DockIndicator::Dots => {
                for _ in 0..n.min(3) {
                    indicator.append(&gtk::Box::builder().css_classes(["dock-dot"]).build());
                }
            }
            DockIndicator::Line if n > 0 => indicator.append(&gtk::Box::builder().css_classes(["dock-line"]).build()),
            // Always there (empty when not running) so icons stay in line.
            DockIndicator::Count => {
                let label = if n > 0 { n.to_string() } else { String::new() };
                indicator.append(&gtk::Label::builder().label(label).css_classes(["dock-count"]).build())
            }
            _ => {}
        }
        let toggle = |class: &str, on: bool| {
            if on {
                widget.add_css_class(class)
            } else {
                widget.remove_css_class(class)
            }
        };
        toggle("running", n > 0);
        toggle("active", item.focused());
        if dock.tooltips && item.app_id.is_none() {
            widget.set_tooltip_text(Some(&item.label(None)));
        }
    }

    fn item_widget(self: &Rc<Self>, dock: &DockConfig, item: &Item, index: usize) -> (gtk::Box, gtk::Box) {
        let app = item.app_id.as_deref().and_then(crate::apps::app_by_id);
        let icon = crate::apps::icon_for(app.as_ref(), &item.class);
        let image = gtk::Image::from_gicon(&icon);
        image.set_pixel_size(dock.icon_size.clamp(16, 256) as i32);
        let along = if dock.edge.is_vertical() { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
        let indicator = gtk::Box::builder().orientation(along).spacing(3).build();
        let widget = self.item_box(dock, &image, &indicator);
        if dock.tooltips {
            widget.set_tooltip_text(Some(&item.label(app.as_ref())));
        }
        self.show_state(dock, item, &widget, &indicator);

        let click = gtk::GestureClick::builder().button(0).build();
        let weak = Rc::downgrade(self);
        click.connect_released(move |gesture, _, _, _| {
            let Some(v) = weak.upgrade() else { return };
            let button = gesture.current_button();
            let Some(widget) = gesture.widget() else { return };
            v.clicked(index, button, &widget);
        });
        widget.add_controller(click);

        if dock.scroll_cycles {
            let scroll = gtk::EventControllerScroll::new(
                gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
            );
            let weak = Rc::downgrade(self);
            scroll.connect_scroll(move |_, dx, dy| {
                if let Some(v) = weak.upgrade() {
                    let item = v.items.borrow().get(index).cloned();
                    if let Some(w) = item.as_ref().and_then(|i| cycle(i, if dx + dy > 0.0 { 1 } else { -1 })) {
                        v.focus(&w.address);
                    }
                }
                glib::Propagation::Stop
            });
            widget.add_controller(scroll);
        }

        self.drag_and_drop(&widget, item, index);
        (widget, indicator)
    }

    /// Pinned icons can be dragged; dropping onto an icon puts the dragged app (pinned or
    /// running) at that spot among the pinned ones.
    fn drag_and_drop(self: &Rc<Self>, widget: &gtk::Box, item: &Item, index: usize) {
        if let Some(id) = item.app_id.clone() {
            let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
            source.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&id.to_value())));
            let w = widget.downgrade();
            source.connect_drag_begin(move |source, _| {
                if let Some(w) = w.upgrade() {
                    source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&w))), 0, 0);
                }
            });
            widget.add_controller(source);
        }
        let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
        let weak = Rc::downgrade(self);
        target.connect_drop(move |_, value, _, _| {
            let (Some(v), Ok(id)) = (weak.upgrade(), value.get::<String>()) else { return false };
            v.drop_app(&id, index);
            true
        });
        let w = widget.downgrade();
        target.connect_enter(move |_, _, _| {
            if let Some(w) = w.upgrade() {
                w.add_css_class("drop-target");
            }
            gdk::DragAction::MOVE
        });
        let w = widget.downgrade();
        target.connect_leave(move |_| {
            if let Some(w) = w.upgrade() {
                w.remove_css_class("drop-target");
            }
        });
        widget.add_controller(target);
    }

    fn drop_app(&self, id: &str, onto: usize) {
        let items = self.items.borrow().clone();
        let pinned_before = items.iter().take(onto).filter(|i| i.pinned).count();
        let target_pinned = items.get(onto).is_some_and(|i| i.pinned);
        let id = cls_config::desktop_id(id);
        self.edit_dock(move |dock| {
            let from = dock.pinned.iter().position(|p| cls_config::desktop_id(p) == id);
            let mut to = if target_pinned { pinned_before } else { dock.pinned.len() };
            if let Some(from) = from {
                dock.pinned.remove(from);
                if from < to {
                    to = to.saturating_sub(if target_pinned { 0 } else { 1 });
                }
            }
            dock.pinned.insert(to.min(dock.pinned.len()), id);
        });
    }

    fn clicked(self: &Rc<Self>, index: usize, button: u32, widget: &gtk::Widget) {
        let Some(item) = self.items.borrow().get(index).cloned() else { return };
        match button {
            1 => match left_click(&item) {
                Click::Launch => self.launch(&item),
                Click::Focus(address) => self.focus(&address),
                Click::Nothing => {}
            },
            2 => match self.dock().middle_click {
                DockMiddleClick::NewWindow => self.launch(&item),
                DockMiddleClick::Close => {
                    if let Some(w) = item.windows.first() {
                        close(&w.address);
                    }
                }
                DockMiddleClick::None => {}
            },
            3 => self.menu(&item, widget),
            _ => {}
        }
    }

    fn launch(&self, item: &Item) {
        if let Some(app) = item.app_id.as_deref().and_then(crate::apps::app_by_id) {
            crate::launcher::launch(&app, &self.live.borrow());
        }
    }

    fn focus(&self, address: &str) {
        let lua = crate::switcher::activate_lua_keep_cursor(address, self.live.borrow().switcher.leave_fullscreen);
        if let Err(e) = cls_hypr::eval(&lua) {
            eprintln!("cls: dock: focusing {address} failed: {e}");
        }
    }

    /// Right-click menu: the app's windows, then new window / pin / close.
    fn menu(self: &Rc<Self>, item: &Item, anchor: &gtk::Widget) {
        let app = item.app_id.as_deref().and_then(crate::apps::app_by_id);
        let popover = gtk::Popover::builder().has_arrow(false).css_classes(["cls-dock-menu"]).build();
        popover.set_position(match self.dock().edge {
            DockEdge::Bottom => gtk::PositionType::Top,
            DockEdge::Top => gtk::PositionType::Bottom,
            DockEdge::Left => gtk::PositionType::Right,
            DockEdge::Right => gtk::PositionType::Left,
        });
        let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        let name = app.as_ref().map(crate::apps::name_of).unwrap_or_else(|| item.class.clone());
        list.append(&gtk::Label::builder().label(&name).xalign(0.0).css_classes(["dock-menu-title"]).build());

        let entry = |label: &str, run: Box<dyn Fn()>| {
            let button = gtk::Button::builder()
                .child(&gtk::Label::builder().label(label).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(40).build())
                .css_classes(["flat"])
                .build();
            let p = popover.downgrade();
            button.connect_clicked(move |_| {
                run();
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            list.append(&button);
        };
        if !item.windows.is_empty() {
            list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            for w in &item.windows {
                let weak = Rc::downgrade(self);
                let address = w.address.clone();
                let title = if w.title.trim().is_empty() { item.class.clone() } else { w.title.clone() };
                entry(&title, Box::new(move || {
                    if let Some(v) = weak.upgrade() {
                        v.focus(&address);
                    }
                }));
            }
        }
        list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        if let (Some(app), Some(id)) = (app.clone(), item.app_id.clone()) {
            let config = self.live.borrow().clone();
            entry("New window", Box::new(move || crate::launcher::launch(&app, &config)));
            let weak = Rc::downgrade(self);
            if item.pinned {
                entry("Unpin from dock", Box::new(move || {
                    if let Some(v) = weak.upgrade() {
                        let id = id.clone();
                        v.edit_dock(move |d| d.pinned.retain(|p| cls_config::desktop_id(p) != id));
                    }
                }));
            } else {
                entry("Pin to dock", Box::new(move || {
                    if let Some(v) = weak.upgrade() {
                        let id = id.clone();
                        v.edit_dock(move |d| d.pinned.push(id));
                    }
                }));
            }
        }
        if !item.windows.is_empty() {
            let addresses: Vec<String> = item.windows.iter().map(|w| w.address.clone()).collect();
            let label = if addresses.len() == 1 { "Close window".to_owned() } else { format!("Close {} windows", addresses.len()) };
            entry(&label, Box::new(move || addresses.iter().for_each(|a| close(a))));
        }
        popover.set_child(Some(&list));
        popover.set_parent(anchor);
        self.menu_open.set(true);
        let weak = Rc::downgrade(self);
        popover.connect_closed(move |p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
            if let Some(v) = weak.upgrade() {
                v.menu_open.set(false);
                v.update_reveal();
            }
        });
        popover.popup();
    }

    /// Change this dock in config.toml (pins, order). The shell reloads it from there.
    fn edit_dock(&self, edit: impl FnOnce(&mut DockConfig)) {
        let mut config = match crate::load_config() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("cls: dock: cannot change the config: {e:#}");
                return;
            }
        };
        let name = &self.dock().name;
        let Some(dock) = config.docks.iter_mut().find(|d| &d.name == name) else { return };
        edit(dock);
        if let Err(e) = config.save(&cls_config::config_path()) {
            eprintln!("cls: dock: saving the config failed: {e}");
        }
    }
}

fn close(address: &str) {
    let sel = cls_hypr::lua_string(&format!("address:{address}"));
    if let Err(e) = cls_hypr::dispatch(&format!("hl.dsp.window.close({{ window = {sel} }})")) {
        eprintln!("cls: dock: closing {address} failed: {e}");
    }
}

fn layer_edge(edge: DockEdge) -> Edge {
    match edge {
        DockEdge::Top => Edge::Top,
        DockEdge::Bottom => Edge::Bottom,
        DockEdge::Left => Edge::Left,
        DockEdge::Right => Edge::Right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cls_hypr::WorkspaceRef;

    fn client(address: &str, class: &str, monitor: i64, ws: i64, history: i64, order: u64) -> Client {
        Client {
            address: address.into(),
            title: format!("{class} {address}"),
            class: class.into(),
            monitor,
            workspace: WorkspaceRef { id: ws, name: ws.to_string() },
            focus_history_id: history,
            mapped: true,
            stable_id: format!("{order:x}"),
            at: [0, 0],
            size: [100, 100],
            ..Default::default()
        }
    }

    fn resolve(class: &str) -> Option<String> {
        match class {
            "firefox" => Some("firefox.desktop".into()),
            "kitty" => Some("kitty".into()),
            _ => None,
        }
    }

    fn clients() -> Vec<Client> {
        vec![
            client("0x1", "kitty", 0, 1, 1, 5),
            client("0x2", "firefox", 0, 1, 0, 3),
            client("0x3", "weird", 1, 11, 2, 1),
            client("0x4", "kitty", 0, 2, 3, 2),
        ]
    }

    fn keys(items: &[Item]) -> Vec<String> {
        items.iter().map(|i| i.app_id.clone().unwrap_or_else(|| i.class.clone())).collect()
    }

    #[test]
    fn pinned_first_then_running_in_start_order() {
        let mut dock = DockConfig::default();
        dock.pinned = vec!["files".into(), "firefox".into()];
        let place = Place { monitor_id: 0, workspace: 1 };
        let items = items(&dock, &clients(), place, &resolve);
        // weird (started first, no desktop file) before kitty (oldest window 0x4, order 2).
        assert_eq!(keys(&items), ["files.desktop", "firefox.desktop", "weird", "kitty.desktop"]);
        assert!(items[0].pinned && items[0].windows.is_empty());
        assert!(items[1].focused());
        // kitty windows, most recent first.
        assert_eq!(items[3].windows.iter().map(|w| w.address.as_str()).collect::<Vec<_>>(), ["0x1", "0x4"]);
    }

    #[test]
    fn scopes_and_options() {
        let mut dock = DockConfig::default();
        let place = Place { monitor_id: 0, workspace: 1 };
        dock.running_scope = WindowScope::Monitor;
        assert_eq!(keys(&items(&dock, &clients(), place, &resolve)), ["kitty.desktop", "firefox.desktop"]);
        dock.running_scope = WindowScope::Workspace;
        let it = items(&dock, &clients(), place, &resolve);
        assert_eq!(it.iter().find(|i| i.class == "kitty").unwrap().windows.len(), 1);
        dock.running_scope = WindowScope::All;
        dock.group_by_app = false;
        assert_eq!(items(&dock, &clients(), place, &resolve).len(), 4);
        dock.show_running = false;
        dock.pinned = vec!["kitty.desktop".into()];
        let it = items(&dock, &clients(), place, &resolve);
        // Ungrouped: one icon per kitty window, oldest first.
        assert_eq!(it.iter().map(|i| i.windows[0].address.as_str()).collect::<Vec<_>>(), ["0x4", "0x1"]);
    }

    #[test]
    fn clicks_launch_focus_and_cycle() {
        let dock = DockConfig { pinned: vec!["files".into()], ..Default::default() };
        let place = Place { monitor_id: 0, workspace: 1 };
        let mut clients = clients();
        let it = items(&dock, &clients, place, &resolve);
        assert_eq!(left_click(&it[0]), Click::Launch);
        let kitty = it.iter().find(|i| i.class == "kitty").unwrap();
        assert_eq!(left_click(kitty), Click::Focus("0x1".into()));
        assert_eq!(left_click(it.iter().find(|i| i.class == "weird").unwrap()), Click::Focus("0x3".into()));
        // Kitty focused: clicking cycles to its next window in start order (0x4 -> 0x1 -> 0x4).
        clients[0].focus_history_id = 0;
        clients[1].focus_history_id = 1;
        let it = items(&dock, &clients, place, &resolve);
        let kitty = it.iter().find(|i| i.class == "kitty").unwrap();
        assert_eq!(left_click(kitty), Click::Focus("0x4".into()));
        assert_eq!(cycle(kitty, -1).unwrap().address, "0x4");
    }

    #[test]
    fn screen_center_ignores_side_bars_but_keeps_same_edge_panels() {
        let m = Monitor {
            x: 1920, width: 3840, height: 2160, scale: 2.,
            reserved: [92, 40, 0, 100], ..Default::default()
        };
        let mut dock = DockConfig::default();
        let (area, inset) = placement(&m, &dock, 0);
        assert_eq!(dock_rect(area, dock.edge, inset, (120, 60)).x, 1920 + 960 + 46 - 60);
        dock.center_on_screen = true;
        let (area, inset) = placement(&m, &dock, 80);
        assert_eq!(dock_rect(area, dock.edge, inset, (120, 60)), Rect {
            x: 1920 + 960 - 60, y: 1080 - 20 - 60, w: 120, h: 60
        });
        dock.edge = DockEdge::Right;
        let (area, inset) = placement(&m, &dock, 0);
        assert_eq!(dock_rect(area, dock.edge, inset, (60, 120)).y, 540 - 60);
    }

    #[test]
    fn intellihide_geometry() {
        let monitor = Rect { x: 1920, y: 0, w: 1920, h: 1080 };
        let rect = dock_rect(monitor, DockEdge::Bottom, 8, (400, 60));
        assert_eq!(rect, Rect { x: 1920 + 760, y: 1012, w: 400, h: 60 });
        assert_eq!(dock_rect(monitor, DockEdge::Left, 8, (60, 400)), Rect { x: 1928, y: 340, w: 60, h: 400 });
        let mut c = client("0x1", "kitty", 0, 1, 0, 1);
        c.at = [2000, 500];
        c.size = [900, 400];
        assert!(!overlapped(&[c.clone()], 0, &[1], rect));
        c.size = [900, 600];
        assert!(overlapped(&[c.clone()], 0, &[1], rect));
        assert!(!overlapped(&[c.clone()], 0, &[2], rect), "other workspace");
        c.size = [10, 10];
        c.fullscreen = 2;
        assert!(overlapped(&[c], 0, &[1], rect), "fullscreen always covers");
    }
}
