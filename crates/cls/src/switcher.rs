//! Alt-Tab window switcher.
//!
//! Hyprland owns the keys (see the switcher section of the generated cls.lua): holding the
//! modifier and pressing Tab sends `custom>>cls:switcher next` on the event socket, and
//! letting go sends `confirm`. The shell turns that into a list of windows in
//! most-recently-used order (Hyprland's own `focusHistoryID`) and draws it on an overlay
//! that never takes keyboard focus, so a fullscreen game keeps its input the whole time.
//!
//! Picking a window reaches it wherever it hides: another workspace or monitor (focusing
//! switches there), behind other floating windows (raised to the top), in an inactive group
//! tab (focusing switches the tab), or under a fullscreen window on its workspace (that
//! window leaves fullscreen first, `switcher.leave_fullscreen`).
//!
//! A quick tap (shorter than `switcher.show_delay_ms`) flips to the previous window without
//! drawing anything.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use cls_config::{Config, LauncherView, Switcher as Options, WindowScope, NAMESPACE_PREFIX};
use cls_hypr::workspaces::WorkspaceMap;
use cls_hypr::{Client, Monitor};

/// What a key press asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Prev,
    /// Next window of the focused app.
    App,
    Confirm,
    Cancel,
}

impl Step {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "next" => Step::Next,
            "prev" => Step::Prev,
            "app" => Step::App,
            "confirm" => Step::Confirm,
            "cancel" => Step::Cancel,
            _ => return None,
        })
    }

    /// The step in a `custom>>cls:switcher <step>` event, if it is one.
    pub fn from_event(event: &cls_hypr::Event) -> Option<Self> {
        if event.name != "custom" {
            return None;
        }
        Step::parse(event.data.strip_prefix("cls:switcher ")?)
    }
}

/// One window in the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub address: String,
    pub class: String,
    pub title: String,
    /// Where it is, for display: `2`, `2 · HDMI-A-1`, `special:magic`, ...
    pub place: String,
}

/// Where the user is when the switcher opens.
#[derive(Debug, Clone, PartialEq)]
pub struct Here {
    pub monitor: String,
    pub monitor_id: i64,
    pub workspace: i64,
}

impl Here {
    pub fn find(monitors: &[Monitor]) -> Option<Self> {
        let m = monitors.iter().find(|m| m.focused).or_else(|| monitors.first())?;
        Some(Self { monitor: m.name.clone(), monitor_id: m.id, workspace: m.active_workspace.id })
    }
}

/// The windows to offer, most recently used first. With `app_only`, only windows of the
/// app that has focus.
pub fn collect(
    clients: &[Client],
    monitors: &[Monitor],
    map: &WorkspaceMap,
    opts: &Options,
    here: &Here,
    app_only: bool,
) -> Vec<Entry> {
    let mut windows: Vec<&Client> = clients
        .iter()
        .filter(|c| c.mapped && !c.address.is_empty())
        .filter(|c| match opts.scope {
            WindowScope::All => true,
            WindowScope::Monitor => c.monitor == here.monitor_id,
            WindowScope::Workspace => c.workspace.id == here.workspace,
        })
        .collect();
    // focusHistoryID: 0 is the focused window, 1 the one before... Hyprland reports -1 for
    // windows that were never focused; those go last.
    windows.sort_by_key(|c| (c.focus_history_id < 0, c.focus_history_id));
    if app_only {
        let class = focused_class(clients);
        windows.retain(|c| c.class == class);
    } else if opts.group_by_app {
        let mut seen = std::collections::HashSet::new();
        windows.retain(|c| seen.insert(c.class.as_str()));
    }
    let several_monitors = monitors.iter().filter(|m| !m.disabled).count() > 1;
    windows
        .into_iter()
        .map(|c| Entry {
            address: c.address.clone(),
            class: c.class.clone(),
            title: if c.title.trim().is_empty() { c.class.clone() } else { c.title.clone() },
            place: place(c, monitors, map, several_monitors),
        })
        .collect()
}

/// The class of the focused window (empty when nothing has focus).
fn focused_class(clients: &[Client]) -> String {
    clients.iter().find(|c| c.focus_history_id == 0).map(|c| c.class.clone()).unwrap_or_default()
}

fn place(c: &Client, monitors: &[Monitor], map: &WorkspaceMap, several_monitors: bool) -> String {
    let monitor = monitors.iter().find(|m| m.id == c.monitor).map(|m| m.name.as_str()).unwrap_or("");
    let number = match map.local(c.workspace.id) {
        Some((owner, n)) if owner == monitor => n.to_string(),
        _ if c.workspace.id > 0 => c.workspace.id.to_string(),
        // Special and named workspaces.
        _ => c.workspace.name.clone(),
    };
    if several_monitors && !monitor.is_empty() { format!("{number} · {monitor}") } else { number }
}

/// Which entry a step moves to. `app_class` is the focused app, for `App` steps in a list
/// that holds every app.
pub fn move_selection(entries: &[Entry], selected: usize, step: Step, app_class: &str) -> usize {
    let len = entries.len();
    if len == 0 {
        return 0;
    }
    match step {
        Step::Next => (selected + 1) % len,
        Step::Prev => (selected + len - 1) % len,
        Step::App => (1..=len)
            .map(|i| (selected + i) % len)
            .find(|&i| entries[i].class == app_class)
            .unwrap_or(selected),
        Step::Confirm | Step::Cancel => selected,
    }
}

/// Where the selection starts when the switcher opens with `step`.
pub fn first_selection(len: usize, step: Step) -> usize {
    match step {
        Step::Prev if len > 0 => len - 1,
        _ if len > 1 => 1,
        _ => 0,
    }
}

/// The Lua that brings a window forward, run with one `eval` so it happens in one go.
pub fn activate_lua(address: &str, leave_fullscreen: bool) -> String {
    let sel = cls_hypr::lua_string(&format!("address:{address}"));
    format!(
        "local sel = {sel} \
         local w = hl.get_window(sel) \
         if w then \
           local fs = w.workspace and w.workspace.fullscreen_window \
           if {leave_fullscreen} and fs and fs.address ~= w.address and not w.floating then \
             hl.dispatch(hl.dsp.window.fullscreen({{ action = \"unset\", window = \"address:\" .. fs.address }})) \
           end \
           hl.dispatch(hl.dsp.focus({{ window = sel }})) \
           if w.floating then \
             hl.dispatch(hl.dsp.window.alter_zorder({{ mode = \"top\", window = sel }})) \
           end \
         end"
    )
}

/// Like [`activate_lua`], but the pointer stays where it is (Hyprland normally warps it
/// to the focused window). For clicks in the dock, so the next click or scroll still lands
/// on the dock. `cursor.no_warps` is restored afterwards, even if focusing fails.
pub fn activate_lua_keep_cursor(address: &str, leave_fullscreen: bool) -> String {
    let inner = activate_lua(address, leave_fullscreen);
    format!(
        "if not hl.get_config then {inner} return end \
         local cls_nw = hl.get_config(\"cursor.no_warps\") \
         hl.config({{ cursor = {{ no_warps = true }} }}) \
         local cls_ok, cls_err = pcall(function() {inner} end) \
         hl.config({{ cursor = {{ no_warps = cls_nw and true or false }} }}) \
         if not cls_ok then error(cls_err) end"
    )
}

/// An open switcher (between the first Tab and letting go).
struct Session {
    entries: Vec<Entry>,
    selected: usize,
    app_class: String,
    monitor: String,
    /// Pending "draw it now" timer; `None` once shown.
    show: Option<glib::SourceId>,
}

struct Ui {
    window: gtk::Window,
    /// Rows (list view) or tiles (grid view), in entry order.
    items: gtk::Box,
    grid: Option<gtk::FlowBox>,
    scrolled: gtk::ScrolledWindow,
    caption: gtk::Label,
    widgets: RefCell<Vec<gtk::Widget>>,
}

pub struct Switcher {
    app: gtk::Application,
    config: RefCell<Config>,
    session: RefCell<Option<Session>>,
    ui: RefCell<Option<Ui>>,
}

impl Switcher {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            session: RefCell::new(None),
            ui: RefCell::new(None),
        })
    }

    pub fn set_config(&self, config: &Config) {
        if *self.config.borrow() != *config {
            *self.config.borrow_mut() = config.clone();
            self.close();
            if let Some(ui) = self.ui.borrow_mut().take() {
                ui.window.destroy();
            }
        }
    }

    pub fn step(self: &Rc<Self>, step: Step) {
        match step {
            Step::Confirm => {
                let picked = self.session.borrow().as_ref().and_then(|s| s.entries.get(s.selected).cloned());
                if self.close() {
                    // When an overlay goes away Hyprland refocuses the window under the
                    // pointer. Let that happen first, or it undoes our focus.
                    if let Some(display) = gdk::Display::default() {
                        display.sync();
                    }
                }
                if let Some(entry) = picked {
                    self.activate(&entry);
                }
            }
            Step::Cancel => {
                self.close();
            }
            _ if self.session.borrow().is_some() => {
                {
                    let mut guard = self.session.borrow_mut();
                    let s = guard.as_mut().expect("checked above");
                    s.selected = move_selection(&s.entries, s.selected, step, &s.app_class);
                }
                self.highlight();
            }
            _ => self.open(step),
        }
    }

    /// A window closed (`closewindow>>ADDRESS`): drop it from an open list.
    pub fn window_closed(self: &Rc<Self>, address: &str) {
        let address = format!("0x{}", address.trim_start_matches("0x"));
        let changed = {
            let mut guard = self.session.borrow_mut();
            let Some(s) = guard.as_mut() else { return };
            let Some(i) = s.entries.iter().position(|e| e.address == address) else { return };
            s.entries.remove(i);
            if s.selected > i || s.selected >= s.entries.len() {
                s.selected = s.selected.saturating_sub(1);
            }
            if s.entries.is_empty() {
                None
            } else {
                Some(s.show.is_none())
            }
        };
        match changed {
            None => {
                self.close();
            }
            Some(true) => {
                self.fill();
                self.highlight();
            }
            Some(false) => {}
        }
    }

    fn open(self: &Rc<Self>, step: Step) {
        let config = self.config.borrow().clone();
        let (clients, monitors) = match (cls_hypr::clients(), cls_hypr::monitors_all()) {
            (Ok(c), Ok(m)) => (c, m),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("cls: switcher: reading windows failed: {e}");
                return;
            }
        };
        let Some(here) = Here::find(&monitors) else { return };
        let map = WorkspaceMap::new(&config.workspaces, monitors.iter().map(|m| m.name.as_str()));
        let entries = collect(&clients, &monitors, &map, &config.switcher, &here, step == Step::App);
        if entries.is_empty() {
            return;
        }
        let selected = first_selection(entries.len(), step);
        let delay = config.switcher.show_delay_ms.min(2000);
        let weak = Rc::downgrade(self);
        let show = glib::timeout_add_local_once(Duration::from_millis(delay as u64), move || {
            if let Some(s) = weak.upgrade() {
                s.show();
            }
        });
        *self.session.borrow_mut() = Some(Session {
            entries,
            selected,
            app_class: focused_class(&clients),
            monitor: here.monitor,
            show: Some(show),
        });
    }

    /// Close the switcher. Returns whether it was on screen.
    fn close(&self) -> bool {
        let Some(mut session) = self.session.borrow_mut().take() else { return false };
        if let Some(id) = session.show.take() {
            id.remove();
            return false;
        }
        let mut was_visible = false;
        if let Some(ui) = self.ui.borrow().as_ref() {
            was_visible = ui.window.is_visible();
            ui.window.set_visible(false);
            // Drop the rows (and their icon textures) until next time.
            for w in ui.widgets.borrow_mut().drain(..) {
                if let Some(grid) = &ui.grid {
                    grid.remove(&w);
                } else {
                    ui.items.remove(&w);
                }
            }
        }
        was_visible
    }

    fn activate(&self, entry: &Entry) {
        let lua = activate_lua(&entry.address, self.config.borrow().switcher.leave_fullscreen);
        if let Err(e) = cls_hypr::eval(&lua) {
            eprintln!("cls: switcher: focusing {} failed: {e}", entry.address);
        }
    }

    /// The tap lasted long enough: draw the switcher.
    fn show(self: &Rc<Self>) {
        let monitor = {
            let mut guard = self.session.borrow_mut();
            let Some(s) = guard.as_mut() else { return };
            s.show = None;
            s.monitor.clone()
        };
        if self.ui.borrow().is_none() {
            let ui = self.build();
            *self.ui.borrow_mut() = Some(ui);
        }
        self.fill();
        let guard = self.ui.borrow();
        let ui = guard.as_ref().expect("built above");
        ui.window.set_monitor(gdk_monitor(&monitor).as_ref());
        ui.window.present();
        drop(guard);
        self.highlight();
    }

    fn build(self: &Rc<Self>) -> Ui {
        let config = self.config.borrow();
        let opts = &config.switcher;
        let window = gtk::Window::builder().application(&self.app).decorated(false).build();
        window.add_css_class("cls-switcher");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-switcher")));
        // Never take the keyboard: Hyprland's submap handles the keys.
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);

        let panel = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["switcher"]).build();
        let items = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        let grid = (opts.view == LauncherView::Grid).then(|| {
            gtk::FlowBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .max_children_per_line(8)
                .min_children_per_line(1)
                .homogeneous(true)
                .row_spacing(4)
                .column_spacing(4)
                .build()
        });
        let mon = focused_monitor_size();
        let max_h = mon.map_or(560, |(_, mh)| 560.min((mh - 64).max(200)));
        let list_w = mon.map_or(480, |(mw, _)| 480.min((mw - 48).max(280)));
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(max_h)
            .build();
        match &grid {
            Some(g) => scrolled.set_child(Some(g)),
            None => {
                items.set_width_request(list_w);
                scrolled.set_child(Some(&items));
            }
        }
        panel.append(&scrolled);
        let caption = gtk::Label::builder()
            .css_classes(["switcher-caption"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(60)
            .visible(grid.is_some())
            .build();
        panel.append(&caption);
        window.set_child(Some(&panel));
        Ui { window, items, grid, scrolled, caption, widgets: RefCell::new(Vec::new()) }
    }

    /// (Re)create the rows for the current entries.
    fn fill(self: &Rc<Self>) {
        let entries = match self.session.borrow().as_ref() {
            Some(s) => s.entries.clone(),
            None => return,
        };
        let guard = self.ui.borrow();
        let Some(ui) = guard.as_ref() else { return };
        let opts = self.config.borrow().switcher.clone();
        for w in ui.widgets.borrow_mut().drain(..) {
            match &ui.grid {
                Some(g) => g.remove(&w),
                None => ui.items.remove(&w),
            }
        }
        let mut widgets = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            let icon = gtk::Image::from_gicon(&crate::apps::icon_for_class(&entry.class));
            icon.set_pixel_size(opts.icon_size.clamp(16, 128) as i32);
            let item = if ui.grid.is_some() {
                let tile = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(6)
                    .css_classes(["switcher-tile"])
                    .build();
                tile.append(&icon);
                let name = gtk::Label::builder()
                    .label(&entry.title)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .max_width_chars(12)
                    .width_chars(12)
                    .css_classes(["switcher-title"])
                    .build();
                tile.append(&name);
                if opts.show_workspace {
                    tile.append(&gtk::Label::builder().label(&entry.place).css_classes(["switcher-place"]).build());
                }
                tile
            } else {
                let row = gtk::Box::builder().spacing(12).css_classes(["switcher-row"]).build();
                row.append(&icon);
                let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).hexpand(true).build();
                text.append(
                    &gtk::Label::builder()
                        .label(&entry.title)
                        .xalign(0.0)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .max_width_chars(60)
                        .css_classes(["switcher-title"])
                        .build(),
                );
                if !entry.class.is_empty() && entry.class != entry.title {
                    text.append(
                        &gtk::Label::builder()
                            .label(&entry.class)
                            .xalign(0.0)
                            .ellipsize(gtk::pango::EllipsizeMode::End)
                            .css_classes(["switcher-class"])
                            .build(),
                    );
                }
                row.append(&text);
                if opts.show_workspace {
                    row.append(
                        &gtk::Label::builder()
                            .label(&entry.place)
                            .valign(gtk::Align::Center)
                            .css_classes(["switcher-place"])
                            .build(),
                    );
                }
                row
            };
            // Clicking an entry picks it (the overlay gets pointer input, never the keyboard).
            let click = gtk::GestureClick::new();
            let weak = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                let Some(s) = weak.upgrade() else { return };
                if let Some(session) = s.session.borrow_mut().as_mut() {
                    session.selected = i;
                }
                // Not from inside the handler: confirming removes this very row.
                glib::idle_add_local_once(move || s.step(Step::Confirm));
            });
            item.add_controller(click);
            match &ui.grid {
                Some(g) => g.append(&item),
                None => ui.items.append(&item),
            }
            // FlowBox wraps each child; remember what was actually added.
            let added: gtk::Widget = match &ui.grid {
                Some(_) => item.parent().unwrap_or_else(|| item.clone().upcast()),
                None => item.upcast(),
            };
            widgets.push(added);
        }
        *ui.widgets.borrow_mut() = widgets;
    }

    /// Mark the selected entry and keep it in view.
    fn highlight(&self) {
        let guard = self.session.borrow();
        let Some(s) = guard.as_ref() else { return };
        if s.show.is_some() {
            return;
        }
        let ui = self.ui.borrow();
        let Some(ui) = ui.as_ref() else { return };
        for (i, w) in ui.widgets.borrow().iter().enumerate() {
            if i == s.selected {
                w.add_css_class("selected");
                if let Some(viewport) = ui.scrolled.child().and_downcast::<gtk::Viewport>() {
                    viewport.scroll_to(w, None);
                }
            } else {
                w.remove_css_class("selected");
            }
        }
        if let Some(entry) = s.entries.get(s.selected) {
            ui.caption.set_label(&entry.title);
        }
    }
}

pub(crate) fn gdk_monitor(name: &str) -> Option<gdk::Monitor> {
    let monitors = gdk::Display::default()?.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>())
        .find(|m| m.connector().is_some_and(|c| c == name))
}

pub(crate) fn focused_monitor_size() -> Option<(i32, i32)> {
    let name = cls_hypr::monitors().ok()?.into_iter().find(|m| m.focused).map(|m| m.name)?;
    let g = gdk_monitor(&name)?.geometry();
    Some((g.width(), g.height()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cls_hypr::WorkspaceRef;

    fn client(address: &str, class: &str, ws: i64, monitor: i64, history: i64) -> Client {
        Client {
            address: address.into(),
            title: format!("{class} window"),
            class: class.into(),
            workspace: WorkspaceRef { id: ws, name: ws.to_string() },
            monitor,
            floating: false,
            fullscreen: 0,
            focus_history_id: history,
            mapped: true,
            ..Default::default()
        }
    }

    fn monitor(id: i64, name: &str, ws: i64, focused: bool) -> Monitor {
        Monitor {
            id,
            name: name.into(),
            x: 0,
            y: 0,
            focused,
            active_workspace: WorkspaceRef { id: ws, name: ws.to_string() },
            ..Default::default()
        }
    }

    fn setup() -> (Vec<Client>, Vec<Monitor>, WorkspaceMap) {
        let clients = vec![
            client("0x3", "firefox", 2, 0, 2),
            client("0x1", "kitty", 1, 0, 0),
            client("0x4", "discord", 11, 1, 3),
            client("0x2", "kitty", 1, 0, 1),
            client("0x5", "steam", 1, 0, -1),
        ];
        let monitors = vec![monitor(0, "DP-1", 1, true), monitor(1, "HDMI-A-1", 11, false)];
        let map = WorkspaceMap::new(&Default::default(), ["DP-1", "HDMI-A-1"]);
        (clients, monitors, map)
    }

    fn addresses(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.address.as_str()).collect()
    }

    #[test]
    fn most_recent_first_and_scopes() {
        let (clients, monitors, map) = setup();
        let here = Here::find(&monitors).unwrap();
        let mut opts = Options::default();
        let all = collect(&clients, &monitors, &map, &opts, &here, false);
        assert_eq!(addresses(&all), ["0x1", "0x2", "0x3", "0x4", "0x5"]);
        // Per-monitor numbers, with the monitor named because there are two.
        assert_eq!(all[3].place, "1 · HDMI-A-1");
        assert_eq!(all[2].place, "2 · DP-1");

        opts.scope = WindowScope::Monitor;
        assert_eq!(addresses(&collect(&clients, &monitors, &map, &opts, &here, false)), ["0x1", "0x2", "0x3", "0x5"]);
        opts.scope = WindowScope::Workspace;
        assert_eq!(addresses(&collect(&clients, &monitors, &map, &opts, &here, false)), ["0x1", "0x2", "0x5"]);
    }

    #[test]
    fn grouping_and_same_app() {
        let (clients, monitors, map) = setup();
        let here = Here::find(&monitors).unwrap();
        let mut opts = Options::default();
        opts.group_by_app = true;
        assert_eq!(addresses(&collect(&clients, &monitors, &map, &opts, &here, false)), ["0x1", "0x3", "0x4", "0x5"]);
        // Same-app mode ignores grouping: every kitty window, most recent first.
        assert_eq!(addresses(&collect(&clients, &monitors, &map, &opts, &here, true)), ["0x1", "0x2"]);
    }

    #[test]
    fn unmapped_windows_are_skipped() {
        let (mut clients, monitors, map) = setup();
        clients[1].mapped = false;
        let here = Here::find(&monitors).unwrap();
        let entries = collect(&clients, &monitors, &map, &Options::default(), &here, false);
        assert!(!addresses(&entries).contains(&"0x1"));
    }

    #[test]
    fn selection_moves() {
        let (clients, monitors, map) = setup();
        let here = Here::find(&monitors).unwrap();
        let entries = collect(&clients, &monitors, &map, &Options::default(), &here, false);
        assert_eq!(first_selection(entries.len(), Step::Next), 1);
        assert_eq!(first_selection(entries.len(), Step::Prev), 4);
        assert_eq!(first_selection(1, Step::Next), 0);
        assert_eq!(move_selection(&entries, 4, Step::Next, "kitty"), 0);
        assert_eq!(move_selection(&entries, 0, Step::Prev, "kitty"), 4);
        // App jumps to the next kitty window, wrapping around.
        assert_eq!(move_selection(&entries, 1, Step::App, "kitty"), 0);
        assert_eq!(move_selection(&entries, 2, Step::App, "nothing"), 2);
    }

    #[test]
    fn steps_parse_from_events() {
        let event = cls_hypr::Event::parse("custom>>cls:switcher prev").unwrap();
        assert_eq!(Step::from_event(&event), Some(Step::Prev));
        assert_eq!(Step::from_event(&cls_hypr::Event::parse("custom>>other").unwrap()), None);
        assert_eq!(Step::from_event(&cls_hypr::Event::parse("activewindow>>a,b").unwrap()), None);
    }

    #[test]
    fn activation_lua_is_escaped() {
        let lua = activate_lua("0x55\"evil", true);
        assert!(lua.contains(r#"local sel = "address:0x55\"evil""#));
        assert!(lua.contains("if true and fs"));
        assert!(activate_lua("0x1", false).contains("if false and fs"));
    }

    #[test]
    fn keep_cursor_restores_no_warps() {
        let lua = activate_lua_keep_cursor("0x1", false);
        assert!(lua.contains(&activate_lua("0x1", false)));
        let off = lua.find("no_warps = true").unwrap();
        let focus = lua.rfind("hl.dsp.focus").unwrap();
        let restore = lua.find("no_warps = cls_nw").unwrap();
        assert!(off < focus && focus < restore);
    }
}
