//! The notepad (`SUPER + SHIFT + N` / `cls ipc notepad`), after DMS's: scratch notes in tabs
//! that save themselves as you type, and text files opened from disk. It slides in from the
//! side of the screen, or opens as a normal window. Nothing of it stays in memory while it
//! is closed: the notes are read when it opens and let go when it closes.

mod store;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Config, NAMESPACE_PREFIX, NotepadEdge, NotepadMode};
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::backdrop::Backdrop;
use store::Store;

/// Typing stops this long before notes are written.
const SAVE_DELAY: Duration = Duration::from_millis(800);
const MARGIN: i32 = 10;
/// Highlighting stops here; more matches are only counted as "many".
const MAX_MATCHES: usize = 5000;
const HINTS: &str = "Ctrl+T new · Ctrl+O open · Ctrl+S save · Ctrl+F find";

pub struct Notepad {
    app: gtk::Application,
    config: RefCell<Config>,
    /// Loaded while open.
    store: RefCell<Option<Store>>,
    ui: RefCell<Option<Ui>>,
    backdrop: Backdrop,
    save_timer: RefCell<Option<glib::SourceId>>,
    /// Tabs typed in since they were last written.
    pending: RefCell<HashSet<u64>>,
    /// Shown in the status line once it opens (the result of an import).
    note: RefCell<Option<String>>,
    /// A tab whose close button was pressed once; pressing again closes it.
    armed: Cell<Option<u64>>,
    renaming: Cell<Option<u64>>,
    /// Text is being put in a buffer by us, not typed.
    loading: Cell<bool>,
    status_gen: Cell<u32>,
    disk_check_pending: Cell<bool>,
}

struct Ui {
    window: gtk::Window,
    windowed: bool,
    tabs: gtk::Box,
    chips: Vec<Chip>,
    view: gtk::TextView,
    /// One per tab looked at since opening, so each keeps its own undo history.
    buffers: HashMap<u64, gtk::TextBuffer>,
    subtitle: gtk::Label,
    position: gtk::Label,
    status: gtk::Label,
    find_bar: gtk::Box,
    find_entry: gtk::SearchEntry,
    find_count: gtk::Label,
    conflict: gtk::Box,
    monitor: Option<gio::FileMonitor>,
}

struct Chip {
    id: u64,
    root: gtk::Box,
    label: Option<gtk::Label>,
    close: gtk::Button,
}

/// `$XDG_STATE_HOME/cls/notepad`.
fn notes_dir() -> PathBuf {
    cls_config::state_dir().join("notepad")
}

fn buffer_text(buffer: &gtk::TextBuffer) -> String {
    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).into()
}

/// The first few lines, enough to name a note after.
fn buffer_head(buffer: &gtk::TextBuffer) -> String {
    let mut end = buffer.start_iter();
    end.forward_lines(6);
    buffer.text(&buffer.start_iter(), &end, false).into()
}

fn tilde(path: &Path) -> String {
    let home = cls_config::home_dir();
    match path.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

impl Notepad {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            store: RefCell::new(None),
            ui: RefCell::new(None),
            backdrop: Backdrop::default(),
            save_timer: RefCell::new(None),
            pending: RefCell::new(HashSet::new()),
            note: RefCell::new(None),
            armed: Cell::new(None),
            renaming: Cell::new(None),
            loading: Cell::new(false),
            status_gen: Cell::new(0),
            disk_check_pending: Cell::new(false),
        })
    }

    pub fn set_config(self: &Rc<Self>, config: &Config) {
        let old = self.config.replace(config.clone());
        if !self.is_open() {
            return;
        }
        let (new, old) = (&config.notepad, &old.notepad);
        if !new.enabled {
            self.close();
        } else if new.mode != old.mode || new.edge != old.edge || new.width != old.width {
            self.close();
            self.open();
        } else if new.wrap != old.wrap
            && let Some(view) = self.ui.borrow().as_ref().map(|u| u.view.clone())
        {
            view.set_wrap_mode(if new.wrap { gtk::WrapMode::WordChar } else { gtk::WrapMode::None });
        }
    }

    pub fn is_open(&self) -> bool {
        self.ui.borrow().is_some()
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn close(self: &Rc<Self>) {
        if let Some(window) = self.teardown() {
            window.destroy();
        }
    }

    /// Save everything and let go of the notes; returns the window to get rid of.
    fn teardown(self: &Rc<Self>) -> Option<gtk::Window> {
        if !self.is_open() {
            return None;
        }
        self.flush();
        self.backdrop.hide();
        let ui = self.ui.borrow_mut().take()?;
        *self.store.borrow_mut() = None;
        self.armed.set(None);
        self.renaming.set(None);
        drop(ui.monitor);
        crate::memory::trim_later();
        Some(ui.window)
    }

    /// Bring over DMS's notes, then show them.
    pub fn import_dms(self: &Rc<Self>) {
        if self.is_open() {
            self.flush();
        }
        if self.store.borrow().is_none() {
            *self.store.borrow_mut() = Some(Store::load(notes_dir()));
        }
        let result = self.store.borrow_mut().as_mut().map(|s| s.import_dms(&store::dms_dir()));
        let message = match result {
            Some(Ok(0)) => "Nothing new to import from DMS".to_owned(),
            Some(Ok(1)) => "Imported 1 note from DMS".to_owned(),
            Some(Ok(n)) => format!("Imported {n} notes from DMS"),
            Some(Err(e)) => e,
            None => return,
        };
        if self.is_open() {
            self.refresh_tabs();
            self.show_current();
            self.flash(&message);
        } else {
            *self.note.borrow_mut() = Some(message);
            self.open();
        }
    }

    pub fn open(self: &Rc<Self>) {
        if let Some(window) = self.ui.borrow().as_ref().map(|u| u.window.clone()) {
            window.present();
            return;
        }
        let config = self.config.borrow().clone();
        let cfg = &config.notepad;
        if !cfg.enabled {
            return;
        }
        if self.store.borrow().is_none() {
            *self.store.borrow_mut() = Some(Store::load(notes_dir()));
        }
        let windowed = cfg.mode == NotepadMode::Window;
        let width = cfg.width.clamp(280, 4000) as i32;

        let window = gtk::Window::builder().application(&self.app).build();
        window.add_css_class("cls-notepad");
        if windowed {
            window.add_css_class("windowed");
            window.set_title(Some("Notepad"));
            window.set_default_size(width, 720);
        } else {
            // Resizable, or GTK keeps it at its natural height instead of the screen's; the
            // default width keeps a long file name from widening it.
            window.set_decorated(false);
            window.set_default_size(width, -1);
            window.add_css_class(if cfg.edge == NotepadEdge::Left { "from-left" } else { "from-right" });
            window.add_css_class("entering");
            window.init_layer_shell();
            window.set_layer(Layer::Overlay);
            window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-notepad")));
            // Exclusive, so focus-follows-mouse cannot take the keyboard away; see backdrop.rs.
            window.set_keyboard_mode(KeyboardMode::Exclusive);
            // Next to the bars, not under them.
            window.set_exclusive_zone(0);
            let edge = if cfg.edge == NotepadEdge::Left { Edge::Left } else { Edge::Right };
            for e in [Edge::Top, Edge::Bottom, edge] {
                window.set_anchor(e, true);
                window.set_margin(e, MARGIN);
            }
            if let Some(m) = cls_hypr::monitors()
                .ok()
                .and_then(|ms| ms.into_iter().find(|m| m.focused).map(|m| m.name))
                .and_then(|name| crate::switcher::gdk_monitor(&name))
            {
                window.set_monitor(Some(&m));
            }
        }

        let panel = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).css_classes(["notepad"]).build();
        if !windowed {
            panel.set_width_request(width);
        }

        // Header: title, what the tab is, and the file buttons.
        let buttons = gtk::Box::builder().spacing(2).valign(gtk::Align::Center).build();
        let (header, _, _, subtitle) = crate::flyout::header("accessories-text-editor-symbolic", "Notepad", Some(" "), Some(&buttons.clone().upcast()));
        panel.append(&header);

        // Tabs, scrolling sideways when there are many.
        let tabs = gtk::Box::builder().spacing(4).css_classes(["notepad-tabs"]).build();
        let tabs_scroll = gtk::ScrolledWindow::builder()
            .child(&tabs)
            .hexpand(true)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .build();
        let tab_row = gtk::Box::builder().spacing(4).build();
        tab_row.append(&tabs_scroll);
        let add = self.icon_button("tab-new-symbolic", "New note (Ctrl+T)", |np| np.new_tab());
        tab_row.append(&add);
        panel.append(&tab_row);
        // Wheel scrolls the tabs sideways.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.connect_scroll(|wheel, _, dy| {
            if let Some(scroll) = wheel.widget().and_downcast::<gtk::ScrolledWindow>() {
                let adj = scroll.hadjustment();
                adj.set_value(adj.value() + dy * 40.0);
            }
            glib::Propagation::Stop
        });
        tabs_scroll.add_controller(wheel);

        // "Changed on disk" bar.
        let conflict = gtk::Box::builder().spacing(8).css_classes(["notepad-conflict"]).visible(false).build();
        conflict.append(
            &gtk::Label::builder()
                .label("The file changed on disk while you were editing it.")
                .wrap(true)
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        conflict.append(&self.text_button("Reload", |np| np.reload_current()));
        conflict.append(&self.text_button("Keep mine", |np| np.keep_mine()));
        panel.append(&conflict);

        // Find bar.
        let find_bar = gtk::Box::builder().spacing(6).css_classes(["notepad-find"]).visible(false).build();
        let find_entry = gtk::SearchEntry::builder().placeholder_text("Find in note").hexpand(true).build();
        let find_count = gtk::Label::builder().css_classes(["flyout-muted"]).build();
        find_bar.append(&find_entry);
        find_bar.append(&find_count);
        find_bar.append(&self.icon_button("go-up-symbolic", "Previous (Shift+Enter)", |np| np.find_step(false)));
        find_bar.append(&self.icon_button("go-down-symbolic", "Next (Enter)", |np| np.find_step(true)));
        find_bar.append(&self.icon_button("window-close-symbolic", "Close (Esc)", |np| np.show_find(false)));
        panel.append(&find_bar);
        {
            let weak = Rc::downgrade(self);
            find_entry.connect_search_changed(move |_| {
                if let Some(np) = weak.upgrade() {
                    np.find_refresh();
                }
            });
        }

        // The text.
        let view = gtk::TextView::builder()
            .css_classes(["notepad-text"])
            .wrap_mode(if cfg.wrap { gtk::WrapMode::WordChar } else { gtk::WrapMode::None })
            .top_margin(10)
            .bottom_margin(10)
            .left_margin(12)
            .right_margin(12)
            .vexpand(true)
            .hexpand(true)
            .build();
        let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).css_classes(["notepad-editor"]).build();
        panel.append(&scroll);

        // Footer: shortcuts or the last message, and where the cursor is.
        let footer = gtk::Box::builder().spacing(8).css_classes(["notepad-footer"]).build();
        let status = gtk::Label::builder()
            .label(HINTS)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let position = gtk::Label::builder().xalign(1.0).build();
        footer.append(&status);
        footer.append(&position);
        panel.append(&footer);

        buttons.append(&self.icon_button("document-open-symbolic", "Open a file (Ctrl+O)", |np| np.open_dialog()));
        buttons.append(&self.icon_button("document-save-symbolic", "Save (Ctrl+S)", |np| np.save()));
        buttons.append(&self.icon_button("document-save-as-symbolic", "Save as (Ctrl+Shift+S)", |np| np.save_as()));
        buttons.append(&self.icon_button("edit-find-symbolic", "Find (Ctrl+F)", |np| np.show_find(true)));
        if !windowed {
            buttons.append(&self.icon_button("window-close-symbolic", "Close (Esc)", |np| np.close()));
        }

        if windowed {
            window.set_child(Some(&panel));
        } else {
            let stage = gtk::Box::builder().css_classes(["notepad-stage"]).build();
            stage.append(&panel);
            window.set_child(Some(&stage));
        }

        self.add_keys(&window, windowed);
        if windowed {
            let weak = Rc::downgrade(self);
            window.connect_close_request(move |_| {
                if let Some(np) = weak.upgrade() {
                    np.teardown();
                }
                glib::Propagation::Proceed
            });
        } else {
            // Close when another window takes the keyboard (a click elsewhere).
            let was_active = Cell::new(false);
            let weak = Rc::downgrade(self);
            window.connect_is_active_notify(move |w| {
                if w.is_active() {
                    was_active.set(true);
                } else if was_active.get()
                    && let Some(np) = weak.upgrade()
                {
                    np.close();
                }
            });
        }

        *self.ui.borrow_mut() = Some(Ui {
            window: window.clone(),
            windowed,
            tabs,
            chips: Vec::new(),
            view,
            buffers: HashMap::new(),
            subtitle,
            position,
            status,
            find_bar,
            find_entry,
            find_count,
            conflict,
            monitor: None,
        });
        self.refresh_tabs();
        self.show_current();
        if let Some(note) = self.note.take() {
            self.flash(&note);
        }
        if !windowed {
            let weak = Rc::downgrade(self);
            self.backdrop.show(&self.app, move || {
                if let Some(np) = weak.upgrade() {
                    np.close();
                }
            });
        }
        window.present();
        if !windowed {
            let w = window.clone();
            glib::timeout_add_local_once(Duration::from_millis(16), move || w.remove_css_class("entering"));
        }
    }

    fn icon_button(self: &Rc<Self>, icon: &str, tooltip: &str, f: impl Fn(&Rc<Self>) + 'static) -> gtk::Button {
        let button = gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .css_classes(["flyout-icon-btn"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .build();
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(np) = weak.upgrade() {
                f(&np);
            }
        });
        button
    }

    fn text_button(self: &Rc<Self>, label: &str, f: impl Fn(&Rc<Self>) + 'static) -> gtk::Button {
        let button = gtk::Button::builder().label(label).css_classes(["notepad-button"]).focusable(false).build();
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(np) = weak.upgrade() {
                f(&np);
            }
        });
        button
    }

    fn add_keys(self: &Rc<Self>, window: &gtk::Window, windowed: bool) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(np) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            if key == gdk::Key::Escape {
                if np.renaming.take().is_some() {
                    np.refresh_tabs();
                    np.focus_text();
                } else if np.find_visible() {
                    np.show_find(false);
                } else if !windowed {
                    np.close();
                } else {
                    return glib::Propagation::Proceed;
                }
                return glib::Propagation::Stop;
            }
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && np.find_has_focus() {
                np.find_step(!shift);
                return glib::Propagation::Stop;
            }
            if !ctrl {
                return glib::Propagation::Proceed;
            }
            match key.to_lower() {
                gdk::Key::t | gdk::Key::n => np.new_tab(),
                gdk::Key::w => np.close_tab(np.current_id()),
                gdk::Key::o => np.open_dialog(),
                gdk::Key::s if shift => np.save_as(),
                gdk::Key::s => np.save(),
                gdk::Key::f => np.show_find(true),
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab => np.step(if shift { -1 } else { 1 }),
                gdk::Key::Page_Down => np.step(1),
                gdk::Key::Page_Up => np.step(-1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        window.add_controller(keys);
    }

    // ---- tabs ----

    fn current_id(&self) -> u64 {
        self.store.borrow().as_ref().and_then(|s| s.tabs.get(s.current).map(|t| t.id)).unwrap_or(0)
    }

    /// The label a tab gets: its name, file name, or first line.
    fn title_of(&self, id: u64) -> String {
        let head = self.ui.borrow().as_ref().and_then(|u| u.buffers.get(&id).map(buffer_head));
        let store = self.store.borrow();
        let Some(tab) = store.as_ref().and_then(|s| s.index_of(id).map(|i| &s.tabs[i])) else { return String::new() };
        tab.title(head.as_deref().unwrap_or(&tab.text))
    }

    /// Build the tab strip again (after tabs came or went).
    fn refresh_tabs(self: &Rc<Self>) {
        let Some(tabs_box) = self.ui.borrow().as_ref().map(|u| u.tabs.clone()) else { return };
        while let Some(child) = tabs_box.first_child() {
            tabs_box.remove(&child);
        }
        let ids: Vec<u64> = self.store.borrow().as_ref().map(|s| s.tabs.iter().map(|t| t.id).collect()).unwrap_or_default();
        let mut chips = Vec::with_capacity(ids.len());
        for id in ids {
            let root = gtk::Box::builder().spacing(2).css_classes(["notepad-tab"]).build();
            root.set_cursor_from_name(Some("pointer"));
            let mut label = None;
            if self.renaming.get() == Some(id) {
                root.append(&self.rename_entry(id));
            } else {
                let l = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(22).build();
                root.append(&l);
                label = Some(l);
            }
            let close = gtk::Button::builder()
                .icon_name("window-close-symbolic")
                .css_classes(["notepad-tab-close"])
                .tooltip_text("Close (Ctrl+W)")
                .focusable(false)
                .valign(gtk::Align::Center)
                .build();
            {
                let weak = Rc::downgrade(self);
                close.connect_clicked(move |_| {
                    let weak = weak.clone();
                    // Not while the button that was clicked is being taken apart.
                    glib::idle_add_local_once(move || {
                        if let Some(np) = weak.upgrade() {
                            np.close_tab(id);
                        }
                    });
                });
            }
            root.append(&close);
            let click = gtk::GestureClick::builder().button(0).build();
            {
                let weak = Rc::downgrade(self);
                click.connect_pressed(move |g, n, _, _| {
                    let button = g.current_button();
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        let Some(np) = weak.upgrade() else { return };
                        match (button, n) {
                            (1, 2) | (3, _) => np.start_rename(id),
                            (1, _) => np.switch_to(id),
                            (2, _) => np.close_tab(id),
                            _ => {}
                        }
                    });
                });
            }
            root.add_controller(click);
            tabs_box.append(&root);
            chips.push(Chip { id, root, label, close });
        }
        if let Some(ui) = self.ui.borrow_mut().as_mut() {
            ui.chips = chips;
        }
        self.update_tabs();
    }

    /// Titles, marks and the highlighted tab, without building anything.
    fn update_tabs(&self) {
        let (current, dirty): (u64, HashSet<u64>) = {
            let store = self.store.borrow();
            let Some(s) = store.as_ref() else { return };
            (
                s.tabs.get(s.current).map_or(0, |t| t.id),
                s.tabs.iter().filter(|t| t.dirty).map(|t| t.id).collect(),
            )
        };
        let chips: Vec<(u64, gtk::Box, Option<gtk::Label>, gtk::Button)> = self
            .ui
            .borrow()
            .as_ref()
            .map(|u| u.chips.iter().map(|c| (c.id, c.root.clone(), c.label.clone(), c.close.clone())).collect())
            .unwrap_or_default();
        for (id, root, label, close) in chips {
            let title = self.title_of(id);
            if let Some(label) = label {
                label.set_label(&if dirty.contains(&id) { format!("• {title}") } else { title.clone() });
            }
            root.set_tooltip_text(Some(&title));
            if id == current {
                root.add_css_class("active");
            } else {
                root.remove_css_class("active");
            }
            if self.armed.get() == Some(id) {
                close.add_css_class("confirm");
            } else {
                close.remove_css_class("confirm");
            }
        }
    }

    fn rename_entry(self: &Rc<Self>, id: u64) -> gtk::Entry {
        let name = self.store.borrow().as_ref().and_then(|s| s.index_of(id).map(|i| s.tabs[i].name.clone())).unwrap_or_default();
        let entry = gtk::Entry::builder()
            .text(if name.is_empty() { self.title_of(id) } else { name })
            .width_chars(14)
            .css_classes(["notepad-rename"])
            .build();
        let commit = {
            let weak = Rc::downgrade(self);
            move |entry: &gtk::Entry| {
                let Some(np) = weak.upgrade() else { return };
                if np.renaming.get() != Some(id) {
                    return;
                }
                np.renaming.set(None);
                // Typing the name it would have anyway (or nothing) goes back to that.
                let text = entry.text().trim().to_owned();
                let default = np.default_title(id);
                if let Some(store) = np.store.borrow_mut().as_mut()
                    && let Some(i) = store.index_of(id)
                {
                    store.rename(i, if text == default { "" } else { &text });
                    let _ = store.save_session();
                }
                let weak = Rc::downgrade(&np);
                glib::idle_add_local_once(move || {
                    if let Some(np) = weak.upgrade() {
                        np.refresh_tabs();
                        np.focus_text();
                    }
                });
            }
        };
        entry.connect_activate(commit.clone());
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(move |focus| {
            if let Some(entry) = focus.widget().and_downcast::<gtk::Entry>() {
                commit(&entry);
            }
        });
        entry.add_controller(focus);
        let e = entry.clone();
        glib::idle_add_local_once(move || {
            e.grab_focus();
            e.select_region(0, -1);
        });
        entry
    }

    /// What a tab is called when it has no name of its own.
    fn default_title(&self, id: u64) -> String {
        let head = self.ui.borrow().as_ref().and_then(|u| u.buffers.get(&id).map(buffer_head));
        let store = self.store.borrow();
        let Some(tab) = store.as_ref().and_then(|s| s.index_of(id).map(|i| &s.tabs[i])) else { return String::new() };
        tab.default_title(head.as_deref().unwrap_or(&tab.text))
    }

    fn start_rename(self: &Rc<Self>, id: u64) {
        self.switch_to(id);
        self.renaming.set(Some(id));
        self.refresh_tabs();
    }

    fn switch_to(self: &Rc<Self>, id: u64) {
        let changed = {
            let mut store = self.store.borrow_mut();
            let Some(s) = store.as_mut() else { return };
            let Some(i) = s.index_of(id) else { return };
            let changed = s.current != i;
            s.current = i;
            changed
        };
        if changed {
            self.show_current();
        }
    }

    fn step(self: &Rc<Self>, delta: i32) {
        let id = {
            let store = self.store.borrow();
            let Some(s) = store.as_ref() else { return };
            let n = s.tabs.len() as i32;
            s.tabs[(s.current as i32 + delta).rem_euclid(n) as usize].id
        };
        self.switch_to(id);
    }

    fn new_tab(self: &Rc<Self>) {
        if let Some(s) = self.store.borrow_mut().as_mut() {
            s.add_scratch();
            let _ = s.save_session();
        }
        self.refresh_tabs();
        self.show_current();
    }

    /// Close a tab; a note with text or a file with unsaved changes needs a second press.
    fn close_tab(self: &Rc<Self>, id: u64) {
        let (scratch, dirty, empty) = {
            let store = self.store.borrow();
            let Some(tab) = store.as_ref().and_then(|s| s.index_of(id).map(|i| &s.tabs[i])) else { return };
            let empty = match self.ui.borrow().as_ref().and_then(|u| u.buffers.get(&id).cloned()) {
                Some(buffer) => buffer.char_count() == 0 || buffer_text(&buffer).trim().is_empty(),
                None => tab.text.trim().is_empty(),
            };
            (tab.is_scratch(), tab.dirty, empty)
        };
        if ((scratch && !empty) || dirty) && self.armed.get() != Some(id) {
            self.armed.set(Some(id));
            self.update_tabs();
            self.flash(if scratch {
                "Close it again to delete this note"
            } else {
                "Unsaved changes: close it again to throw them away"
            });
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_secs(3), move || {
                if let Some(np) = weak.upgrade()
                    && np.armed.get() == Some(id)
                {
                    np.armed.set(None);
                    np.update_tabs();
                }
            });
            return;
        }
        self.armed.set(None);
        self.pending.borrow_mut().remove(&id);
        if let Some(ui) = self.ui.borrow_mut().as_mut() {
            ui.buffers.remove(&id);
        }
        if let Some(s) = self.store.borrow_mut().as_mut()
            && let Some(i) = s.index_of(id)
        {
            s.close(i);
            let _ = s.save_session();
        }
        self.refresh_tabs();
        self.show_current();
    }

    // ---- the text ----

    /// The buffer of a tab, made on first look.
    fn buffer_for(self: &Rc<Self>, id: u64) -> Option<gtk::TextBuffer> {
        if let Some(buffer) = self.ui.borrow().as_ref().and_then(|u| u.buffers.get(&id).cloned()) {
            return Some(buffer);
        }
        let (text, cursor) = {
            let store = self.store.borrow();
            let tab = store.as_ref().and_then(|s| s.index_of(id).map(|i| &s.tabs[i]))?;
            (tab.text.clone(), tab.cursor)
        };
        let buffer = gtk::TextBuffer::new(None);
        buffer.begin_irreversible_action();
        buffer.set_text(&text);
        buffer.end_irreversible_action();
        buffer.place_cursor(&buffer.iter_at_offset(cursor));
        let primary = gdk::RGBA::parse(&self.config.borrow().theme.primary).unwrap_or(gdk::RGBA::BLUE);
        let tint = |alpha: f32| gdk::RGBA::new(primary.red(), primary.green(), primary.blue(), alpha);
        buffer.create_tag(Some("find"), &[("background-rgba", &tint(0.28))]);
        buffer.create_tag(Some("find-current"), &[("background-rgba", &tint(0.6))]);
        let weak = Rc::downgrade(self);
        buffer.connect_changed(move |_| {
            if let Some(np) = weak.upgrade()
                && !np.loading.get()
            {
                np.on_changed(id);
            }
        });
        let weak = Rc::downgrade(self);
        buffer.connect_cursor_position_notify(move |_| {
            if let Some(np) = weak.upgrade() {
                np.update_position();
            }
        });
        if let Some(ui) = self.ui.borrow_mut().as_mut() {
            ui.buffers.insert(id, buffer.clone());
        }
        Some(buffer)
    }

    fn on_changed(self: &Rc<Self>, id: u64) {
        let newly_dirty = {
            let mut store = self.store.borrow_mut();
            match store.as_mut().and_then(|s| s.index_of(id).map(|i| &mut s.tabs[i])) {
                Some(tab) if !tab.is_scratch() && !tab.dirty => {
                    tab.dirty = true;
                    true
                }
                _ => false,
            }
        };
        if self.armed.get() == Some(id) {
            self.armed.set(None);
        }
        self.schedule_save(id);
        self.update_tabs();
        if newly_dirty {
            self.update_subtitle();
        }
        if self.find_visible() {
            self.find_refresh();
        }
    }

    /// Put the current tab in the text view.
    fn show_current(self: &Rc<Self>) {
        let id = self.current_id();
        let Some(buffer) = self.buffer_for(id) else { return };
        let Some((view, conflict)) = self.ui.borrow().as_ref().map(|u| (u.view.clone(), u.conflict.clone())) else { return };
        view.set_buffer(Some(&buffer));
        conflict.set_visible(false);
        self.update_tabs();
        self.update_subtitle();
        self.update_position();
        self.watch_file();
        if self.find_visible() {
            self.find_refresh();
        }
        let insert = buffer.get_insert();
        glib::idle_add_local_once(move || {
            view.scroll_to_mark(&insert, 0.1, false, 0.0, 0.0);
        });
        if self.renaming.get().is_none() {
            self.focus_text();
        }
    }

    fn focus_text(&self) {
        if let Some(view) = self.ui.borrow().as_ref().map(|u| u.view.clone()) {
            view.grab_focus();
        }
    }

    fn update_subtitle(&self) {
        let text = {
            let store = self.store.borrow();
            let Some(tab) = store.as_ref().and_then(|s| s.tabs.get(s.current)) else { return };
            match &tab.path {
                None => "Note · kept as you type".to_owned(),
                Some(path) if tab.dirty => format!("{} · unsaved", tilde(path)),
                Some(path) => tilde(path),
            }
        };
        if let Some(label) = self.ui.borrow().as_ref().map(|u| u.subtitle.clone()) {
            label.set_label(&text);
            label.set_tooltip_text(Some(&text));
        }
    }

    fn update_position(&self) {
        let Some((view, label)) = self.ui.borrow().as_ref().map(|u| (u.view.clone(), u.position.clone())) else { return };
        let buffer = view.buffer();
        let iter = buffer.iter_at_offset(buffer.cursor_position());
        label.set_label(&format!(
            "Ln {}, Col {} · {} chars",
            iter.line() + 1,
            iter.line_offset() + 1,
            buffer.char_count()
        ));
    }

    /// Show a message in the footer for a few seconds.
    fn flash(self: &Rc<Self>, message: &str) {
        let Some(status) = self.ui.borrow().as_ref().map(|u| u.status.clone()) else { return };
        status.set_label(message);
        status.add_css_class("flash");
        let generation = self.status_gen.get().wrapping_add(1);
        self.status_gen.set(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(4), move || {
            let Some(np) = weak.upgrade() else { return };
            if np.status_gen.get() != generation {
                return;
            }
            if let Some(status) = np.ui.borrow().as_ref().map(|u| u.status.clone()) {
                status.set_label(HINTS);
                status.remove_css_class("flash");
            }
        });
    }

    // ---- saving ----

    fn schedule_save(self: &Rc<Self>, id: u64) {
        self.pending.borrow_mut().insert(id);
        if self.save_timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(SAVE_DELAY, move || {
            if let Some(np) = weak.upgrade() {
                np.save_timer.borrow_mut().take();
                np.flush();
            }
        });
        *self.save_timer.borrow_mut() = Some(source);
    }

    /// Copy what was typed into the store and write it: notes, unsaved-change copies (or
    /// the files themselves with `autosave_files`), the tab list.
    fn flush(self: &Rc<Self>) {
        if let Some(source) = self.save_timer.borrow_mut().take() {
            source.remove();
        }
        let pending: Vec<u64> = self.pending.borrow_mut().drain().collect();
        let autosave = self.config.borrow().notepad.autosave_files;
        let mut error = None;
        let mut saved_files = false;
        {
            let ui = self.ui.borrow();
            let mut store = self.store.borrow_mut();
            let Some(store) = store.as_mut() else { return };
            if let Some(ui) = ui.as_ref() {
                for (id, buffer) in &ui.buffers {
                    if let Some(i) = store.index_of(*id) {
                        if pending.contains(id) {
                            store.tabs[i].text = buffer_text(buffer);
                        }
                        store.tabs[i].cursor = buffer.cursor_position();
                    }
                }
            }
            for id in pending {
                let Some(i) = store.index_of(id) else { continue };
                let result = if autosave && store.tabs[i].dirty {
                    saved_files = true;
                    store.save_file(i)
                } else {
                    store.save_note(i)
                };
                if let Err(e) = result {
                    error = Some(e);
                }
            }
            if let Err(e) = store.save_session() {
                error = Some(e);
            }
        }
        if let Some(e) = error {
            self.flash(&format!("Saving failed: {e}"));
        }
        if saved_files {
            self.update_tabs();
            self.update_subtitle();
        }
    }

    fn save(self: &Rc<Self>) {
        let id = self.current_id();
        let scratch = self.store.borrow().as_ref().and_then(|s| s.tabs.get(s.current).map(|t| t.is_scratch())).unwrap_or(true);
        if scratch {
            self.save_as();
            return;
        }
        self.pending.borrow_mut().insert(id);
        self.flush();
        let result = {
            let mut store = self.store.borrow_mut();
            let Some(s) = store.as_mut() else { return };
            let Some(i) = s.index_of(id) else { return };
            let result = s.save_file(i);
            let _ = s.save_session();
            result
        };
        match result {
            Ok(()) => self.flash("Saved"),
            Err(e) => self.flash(&format!("Couldn't save: {e}")),
        }
        self.update_tabs();
        self.update_subtitle();
    }

    fn save_as(self: &Rc<Self>) {
        let id = self.current_id();
        self.pending.borrow_mut().insert(id);
        self.flush();
        let (folder, name) = {
            let store = self.store.borrow();
            let Some(tab) = store.as_ref().and_then(|s| s.index_of(id).map(|i| &s.tabs[i])) else { return };
            match &tab.path {
                Some(path) => (
                    path.parent().map(Path::to_owned),
                    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                ),
                None => (None, format!("{}.txt", tab.title(&tab.text).trim_end_matches('…').trim())),
            }
        };
        let dialog = gtk::FileDialog::builder().title("Save as").modal(true).initial_name(name).build();
        dialog.set_initial_folder(Some(&gio::File::for_path(folder.unwrap_or_else(cls_config::home_dir))));
        self.run_dialog(dialog, true, move |np, path| {
            let result = {
                let mut store = np.store.borrow_mut();
                let Some(s) = store.as_mut() else { return };
                let Some(i) = s.index_of(id) else { return };
                let result = s.save_as(i, &path);
                let _ = s.save_session();
                result
            };
            match result {
                Ok(()) => np.flash(&format!("Saved as {}", tilde(&path))),
                Err(e) => np.flash(&format!("Couldn't save: {e}")),
            }
            np.update_tabs();
            np.update_subtitle();
            np.watch_file();
        });
    }

    fn open_dialog(self: &Rc<Self>) {
        let folder = self
            .store
            .borrow()
            .as_ref()
            .and_then(|s| s.tabs.get(s.current).and_then(|t| t.path.as_ref().and_then(|p| p.parent().map(Path::to_owned))))
            .unwrap_or_else(cls_config::home_dir);
        let dialog = gtk::FileDialog::builder().title("Open a text file").modal(true).build();
        dialog.set_initial_folder(Some(&gio::File::for_path(folder)));
        self.run_dialog(dialog, false, |np, path| {
            let result = np.store.borrow_mut().as_mut().map(|s| {
                let r = s.open_file(&path);
                let _ = s.save_session();
                r
            });
            match result {
                Some(Ok(_)) => {
                    np.refresh_tabs();
                    np.show_current();
                }
                Some(Err(e)) => np.flash(&format!("Couldn't open {}: {e}", tilde(&path))),
                None => {}
            }
        });
    }

    /// Ask for a file. The side panel holds the keyboard and covers the screen, so it
    /// closes while the dialog is up and comes back after.
    fn run_dialog(self: &Rc<Self>, dialog: gtk::FileDialog, save: bool, then: impl FnOnce(&Rc<Self>, PathBuf) + 'static) {
        let Some((window, windowed)) = self.ui.borrow().as_ref().map(|u| (u.window.clone(), u.windowed)) else { return };
        let parent = if windowed {
            Some(window)
        } else {
            self.close();
            None
        };
        let weak = Rc::downgrade(self);
        let done = move |result: Result<gio::File, glib::Error>| {
            let Some(np) = weak.upgrade() else { return };
            if !windowed {
                np.open();
            }
            if let Some(path) = result.ok().and_then(|f| f.path()) {
                then(&np, path);
            }
        };
        if save {
            dialog.save(parent.as_ref(), gio::Cancellable::NONE, done);
        } else {
            dialog.open(parent.as_ref(), gio::Cancellable::NONE, done);
        }
    }

    // ---- files changed elsewhere ----

    fn watch_file(self: &Rc<Self>) {
        let path = self.store.borrow().as_ref().and_then(|s| s.tabs.get(s.current).and_then(|t| t.path.clone()));
        let monitor = path.and_then(|p| gio::File::for_path(p).monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE).ok());
        if let Some(monitor) = &monitor {
            let weak = Rc::downgrade(self);
            monitor.connect_changed(move |_, _, _, _| {
                let Some(np) = weak.upgrade() else { return };
                if np.disk_check_pending.replace(true) {
                    return;
                }
                let weak = Rc::downgrade(&np);
                glib::timeout_add_local_once(Duration::from_millis(300), move || {
                    if let Some(np) = weak.upgrade() {
                        np.disk_check_pending.set(false);
                        np.check_disk();
                    }
                });
            });
        }
        if let Some(ui) = self.ui.borrow_mut().as_mut() {
            ui.monitor = monitor;
        }
    }

    fn check_disk(self: &Rc<Self>) {
        let dirty = {
            let mut store = self.store.borrow_mut();
            let Some(tab) = store.as_mut().and_then(|s| s.tabs.get_mut(s.current)) else { return };
            let Some(path) = &tab.path else { return };
            let now = store::modified(path);
            if now.is_none() || now == tab.mtime {
                return;
            }
            // Asked once per change.
            tab.mtime = now;
            tab.dirty
        };
        if dirty {
            if let Some(conflict) = self.ui.borrow().as_ref().map(|u| u.conflict.clone()) {
                conflict.set_visible(true);
            }
        } else {
            self.reload_current();
            self.flash("Reloaded: the file changed on disk");
        }
    }

    fn reload_current(self: &Rc<Self>) {
        let id = self.current_id();
        let result = {
            let mut store = self.store.borrow_mut();
            let Some(s) = store.as_mut() else { return };
            let Some(i) = s.index_of(id) else { return };
            s.reload(i).map(|()| s.tabs[i].text.clone())
        };
        match result {
            Ok(text) => {
                self.pending.borrow_mut().remove(&id);
                if let Some(buffer) = self.ui.borrow().as_ref().and_then(|u| u.buffers.get(&id).cloned()) {
                    let offset = buffer.cursor_position();
                    self.loading.set(true);
                    buffer.begin_irreversible_action();
                    buffer.set_text(&text);
                    buffer.end_irreversible_action();
                    self.loading.set(false);
                    buffer.place_cursor(&buffer.iter_at_offset(offset));
                }
            }
            Err(e) => self.flash(&format!("Couldn't reload: {e}")),
        }
        if let Some(conflict) = self.ui.borrow().as_ref().map(|u| u.conflict.clone()) {
            conflict.set_visible(false);
        }
        self.update_tabs();
        self.update_subtitle();
        if self.find_visible() {
            self.find_refresh();
        }
    }

    fn keep_mine(self: &Rc<Self>) {
        if let Some(conflict) = self.ui.borrow().as_ref().map(|u| u.conflict.clone()) {
            conflict.set_visible(false);
        }
        self.flash("Saving will replace the file's new content");
    }

    // ---- find ----

    fn find_visible(&self) -> bool {
        self.ui.borrow().as_ref().is_some_and(|u| u.find_bar.is_visible())
    }

    fn find_has_focus(&self) -> bool {
        self.ui.borrow().as_ref().is_some_and(|u| u.find_entry.has_focus() || u.find_entry.focus_child().is_some())
    }

    fn show_find(self: &Rc<Self>, show: bool) {
        let Some((bar, entry, view)) = self.ui.borrow().as_ref().map(|u| (u.find_bar.clone(), u.find_entry.clone(), u.view.clone()))
        else {
            return;
        };
        bar.set_visible(show);
        if show {
            // Start from the selected text, if any.
            let buffer = view.buffer();
            if let Some((a, b)) = buffer.selection_bounds()
                && a.line() == b.line()
            {
                entry.set_text(&buffer.text(&a, &b, false));
            }
            entry.grab_focus();
            entry.select_region(0, -1);
            self.find_refresh();
        } else {
            let buffer = view.buffer();
            buffer.remove_all_tags(&buffer.start_iter(), &buffer.end_iter());
            view.grab_focus();
        }
    }

    /// Mark every match in the current tab.
    fn find_refresh(&self) {
        let Some((view, entry, count)) = self.ui.borrow().as_ref().map(|u| (u.view.clone(), u.find_entry.clone(), u.find_count.clone()))
        else {
            return;
        };
        let buffer = view.buffer();
        let (start, end) = (buffer.start_iter(), buffer.end_iter());
        buffer.remove_all_tags(&start, &end);
        let query = entry.text();
        if query.is_empty() {
            count.set_label("");
            return;
        }
        let mut n = 0;
        let mut from = start;
        while let Some((a, b)) = from.forward_search(&query, gtk::TextSearchFlags::CASE_INSENSITIVE, None) {
            n += 1;
            if n > MAX_MATCHES {
                break;
            }
            buffer.apply_tag_by_name("find", &a, &b);
            from = b;
        }
        count.set_label(&match n {
            0 => "No matches".to_owned(),
            1 => "1 match".to_owned(),
            n if n > MAX_MATCHES => format!("{MAX_MATCHES}+ matches"),
            n => format!("{n} matches"),
        });
    }

    /// Select the next (or previous) match, going round at the ends.
    fn find_step(&self, forward: bool) {
        let Some((view, entry)) = self.ui.borrow().as_ref().map(|u| (u.view.clone(), u.find_entry.clone())) else { return };
        let query = entry.text();
        if query.is_empty() {
            return;
        }
        let buffer = view.buffer();
        let flags = gtk::TextSearchFlags::CASE_INSENSITIVE;
        let (sel_start, sel_end) = buffer
            .selection_bounds()
            .unwrap_or_else(|| {
                let at = buffer.iter_at_offset(buffer.cursor_position());
                (at.clone(), at)
            });
        let found = if forward {
            sel_end.forward_search(&query, flags, None).or_else(|| buffer.start_iter().forward_search(&query, flags, None))
        } else {
            sel_start.backward_search(&query, flags, None).or_else(|| buffer.end_iter().backward_search(&query, flags, None))
        };
        let Some((a, b)) = found else { return };
        buffer.remove_tag_by_name("find-current", &buffer.start_iter(), &buffer.end_iter());
        buffer.apply_tag_by_name("find-current", &a, &b);
        buffer.select_range(&a, &b);
        view.scroll_to_mark(&buffer.get_insert(), 0.1, false, 0.0, 0.0);
    }
}
