//! The clipboard history panel (SUPER + V): a search field and the copied entries, newest
//! first. Enter or a click puts an entry back on the clipboard.
//!
//! The window is built when it opens and destroyed when it closes, so image previews only
//! take memory while it is shown.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use cls_config::{Config, NAMESPACE_PREFIX};

use super::{Content, Entry};

pub struct Panel {
    app: gtk::Application,
    config: RefCell<Config>,
    ui: RefCell<Option<Ui>>,
    backdrop: crate::backdrop::Backdrop,
    /// Bumped when the panel closes, so a stale history listener lets go.
    generation: Rc<Cell<u64>>,
}

struct Ui {
    window: gtk::Window,
    entry: gtk::SearchEntry,
    list: gtk::ListBox,
    scrolled: gtk::ScrolledWindow,
    empty: gtk::Label,
    /// Every row with its entry id and lowercased search text, in list order.
    rows: RefCell<Vec<(gtk::ListBoxRow, u64, String)>>,
    was_active: Cell<bool>,
}

impl Panel {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            ui: RefCell::default(),
            backdrop: crate::backdrop::Backdrop::default(),
            generation: Rc::default(),
        })
    }

    pub fn set_config(&self, config: &Config) {
        *self.config.borrow_mut() = config.clone();
        super::get().set_config(&config.clipboard);
        if !config.clipboard.enabled {
            self.close();
        }
    }

    pub fn is_open(&self) -> bool {
        self.ui.borrow().is_some()
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() { self.close() } else { self.open() }
    }

    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        let service = super::get();
        if !service.enabled() {
            eprintln!("cls: clipboard history is off (Settings → Clipboard)");
            return;
        }
        let ui = self.build();
        let weak = Rc::downgrade(self);
        self.backdrop.show(&self.app, move || {
            if let Some(p) = weak.upgrade() {
                p.close();
            }
        });
        ui.window.set_keyboard_mode(KeyboardMode::Exclusive);
        ui.window.present();
        let w_weak = ui.window.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(w) = w_weak.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
        ui.entry.grab_focus();
        *self.ui.borrow_mut() = Some(ui);
        self.fill();
        // Keep the list current while open (a copy made meanwhile, a removal).
        let weak = Rc::downgrade(self);
        let generation = self.generation.get();
        let gen_cell = self.generation.clone();
        service.subscribe(move |_| {
            if gen_cell.get() != generation {
                return false;
            }
            if let Some(p) = weak.upgrade() {
                p.fill();
            }
            true
        });
    }

    pub fn close(&self) {
        self.generation.set(self.generation.get() + 1);
        self.backdrop.hide();
        // Take it out first: destroying the window notifies `is_active`, whose handler
        // looks at `self.ui` again.
        let ui = self.ui.borrow_mut().take();
        if let Some(ui) = ui {
            ui.window.set_keyboard_mode(KeyboardMode::None);
            ui.window.remove_css_class("entering");
            ui.window.add_css_class("leaving");
            ui.window.queue_draw();
            let weak = ui.window.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(185), move || {
                if let Some(w) = weak.upgrade() {
                    w.destroy();
                    // Drop decoded image thumbnails and return transient memory to the OS.
                    super::get().clear_thumbnails();
                    crate::memory::trim_later();
                }
            });
        }
    }

    fn build(self: &Rc<Self>) -> Ui {
        let config = self.config.borrow();
        let c = &config.clipboard;
        let mut width = c.width.clamp(300, 2000) as i32;
        let mut height = c.height.clamp(200, 2000) as i32;
        if let Some((mw, mh)) = crate::switcher::focused_monitor_size() {
            width = width.min((mw - 32).max(280));
            height = height.min((mh - 32).max(200));
        }
        let window = gtk::Window::builder().application(&self.app).decorated(false).build();
        window.add_css_class("cls-launcher");
        window.add_css_class("cls-clipboard");
        window.add_css_class("from-center");
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-clipboard")));
        window.set_exclusive_zone(-1);

        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .css_classes(["launcher", "clipboard"])
            .width_request(width)
            .height_request(height)
            .build();
        let header = gtk::Box::builder().spacing(8).build();
        let entry = gtk::SearchEntry::builder().placeholder_text("Search clipboard…").hexpand(true).build();
        let clear = gtk::Button::builder()
            .icon_name("edit-clear-all-symbolic")
            .tooltip_text("Forget everything except pinned entries")
            .css_classes(["flat", "clipboard-clear"])
            .valign(gtk::Align::Center)
            .focusable(false)
            .build();
        clear.connect_clicked(|_| super::get().clear());
        header.append(&entry);
        header.append(&clear);
        panel.append(&header);

        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["clipboard-list"]).build();
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let empty = gtk::Label::builder().css_classes(["empty"]).vexpand(true).visible(false).build();
        panel.append(&scrolled);
        panel.append(&empty);
        if config.launcher.show_footer {
            panel.append(
                &gtk::Label::builder()
                    .label("Enter  copy    Shift+Del  remove    Ctrl+P  pin    Esc  close")
                    .css_classes(["footer"])
                    .halign(gtk::Align::Center)
                    .build(),
            );
        }
        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["launcher-stage"])
            .build();
        stage.append(&panel);
        window.set_child(Some(&stage));

        let weak = Rc::downgrade(self);
        entry.connect_search_changed(move |_| {
            if let Some(p) = weak.upgrade() {
                p.refilter();
            }
        });
        let weak = Rc::downgrade(self);
        list.connect_row_activated(move |_, row| {
            if let Some(p) = weak.upgrade() {
                p.copy(row);
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            match key {
                gdk::Key::Escape => p.close(),
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                    if let Some(row) = p.selected() {
                        p.copy(&row);
                    }
                }
                gdk::Key::Down | gdk::Key::Tab => p.move_selection(1),
                gdk::Key::Up | gdk::Key::ISO_Left_Tab => p.move_selection(-1),
                gdk::Key::Page_Down => p.move_selection(6),
                gdk::Key::Page_Up => p.move_selection(-6),
                gdk::Key::Delete | gdk::Key::KP_Delete if shift || p.query().is_empty() => p.act_on_selected(|id| super::get().remove(id)),
                gdk::Key::p | gdk::Key::P if ctrl => p.act_on_selected(|id| super::get().toggle_pin(id)),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        window.add_controller(keys);

        // Close when focus moves elsewhere.
        let weak = Rc::downgrade(self);
        window.connect_is_active_notify(move |w| {
            let Some(p) = weak.upgrade() else { return };
            let close = {
                let guard = p.ui.borrow();
                let Some(ui) = guard.as_ref() else { return };
                if w.is_active() {
                    ui.was_active.set(true);
                    false
                } else {
                    ui.was_active.get() && w.is_visible()
                }
            };
            if close {
                p.close();
            }
        });

        Ui { window, entry, list, scrolled, empty, rows: RefCell::default(), was_active: Cell::new(false) }
    }

    fn query(&self) -> String {
        self.ui.borrow().as_ref().map(|ui| ui.entry.text().trim().to_lowercase()).unwrap_or_default()
    }

    /// Rebuild the rows from the history, keeping the selection where it was.
    fn fill(self: &Rc<Self>) {
        let service = super::get();
        let entries = service.entries();
        let guard = self.ui.borrow();
        let Some(ui) = guard.as_ref() else { return };
        let selected = ui.list.selected_row().map(|r| r.index()).unwrap_or(0);
        ui.list.remove_all();
        let width = self.config.borrow().clipboard.width.clamp(300, 2000);
        let mut rows = Vec::with_capacity(entries.len());
        for entry in &entries {
            let row = self.row(entry, width);
            ui.list.append(&row);
            // For searching: lowercased text (images match "image").
            let haystack = match &*entry.content {
                Content::Text(t) => t.to_lowercase(),
                Content::Image { mime, .. } => format!("image {mime}"),
            };
            rows.push((row, entry.id, haystack));
        }
        *ui.rows.borrow_mut() = rows;
        drop(guard);
        self.refilter();
        if let Some(ui) = self.ui.borrow().as_ref() {
            let row = ui.list.row_at_index(selected).filter(|r| r.is_visible()).or_else(|| first_visible(&ui.list));
            ui.list.select_row(row.as_ref());
        }
    }

    fn row(self: &Rc<Self>, entry: &Entry, width: u32) -> gtk::ListBoxRow {
        let body = gtk::Box::builder().spacing(10).build();
        let preview: gtk::Widget = match &*entry.content {
            Content::Text(text) => gtk::Label::builder()
                .label(preview_text(text))
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .lines(3)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .hexpand(true)
                .css_classes(["clipboard-text"])
                .build()
                .upcast(),
            Content::Image { .. } => {
                let max_w = width.saturating_sub(140).max(120);
                match super::get().thumbnail(entry, max_w, 120) {
                    Some(texture) => {
                        let picture = gtk::Picture::for_paintable(&texture);
                        picture.set_can_shrink(true);
                        picture.set_content_fit(gtk::ContentFit::ScaleDown);
                        picture.set_halign(gtk::Align::Start);
                        picture.set_hexpand(true);
                        picture.add_css_class("clipboard-image");
                        picture.upcast()
                    }
                    None => gtk::Label::builder().label("Image").xalign(0.0).hexpand(true).build().upcast(),
                }
            }
        };
        body.append(&preview);

        let id = entry.id;
        let pin = gtk::Button::builder()
            .icon_name("view-pin-symbolic")
            .tooltip_text(if entry.pinned { "Unpin" } else { "Pin (kept when clearing)" })
            .css_classes(["flat", "clipboard-pin"])
            .valign(gtk::Align::Center)
            .focusable(false)
            .build();
        if entry.pinned {
            pin.add_css_class("pinned");
        }
        pin.connect_clicked(move |_| super::get().toggle_pin(id));
        let remove = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Remove")
            .css_classes(["flat", "clipboard-remove"])
            .valign(gtk::Align::Center)
            .focusable(false)
            .build();
        remove.connect_clicked(move |_| super::get().remove(id));
        body.append(&pin);
        body.append(&remove);

        gtk::ListBoxRow::builder().child(&body).build()
    }

    fn refilter(&self) {
        let query = self.query();
        let guard = self.ui.borrow();
        let Some(ui) = guard.as_ref() else { return };
        let mut shown = 0;
        for (row, _, text) in ui.rows.borrow().iter() {
            let visible = query.is_empty() || text.contains(&query);
            row.set_visible(visible);
            shown += usize::from(visible);
        }
        let total = super::get().entries().len();
        ui.empty.set_label(if total == 0 { "Nothing copied yet" } else { "Nothing matches" });
        ui.empty.set_visible(shown == 0);
        if ui.list.selected_row().is_none_or(|r| !r.is_visible()) {
            ui.list.select_row(first_visible(&ui.list).as_ref());
        }
    }

    fn selected(&self) -> Option<gtk::ListBoxRow> {
        self.ui.borrow().as_ref().and_then(|ui| ui.list.selected_row()).filter(|r| r.is_visible())
    }

    fn move_selection(&self, delta: i32) {
        let guard = self.ui.borrow();
        let Some(ui) = guard.as_ref() else { return };
        let visible: Vec<gtk::ListBoxRow> = rows(&ui.list).into_iter().filter(|r| r.is_visible()).collect();
        if visible.is_empty() {
            return;
        }
        let current = ui.list.selected_row().and_then(|s| visible.iter().position(|r| *r == s)).unwrap_or(0) as i32;
        let next = (current + delta).clamp(0, visible.len() as i32 - 1) as usize;
        ui.list.select_row(Some(&visible[next]));
        // Keep the selected row in view (focus stays in the search field).
        if let Some(bounds) = visible[next].compute_bounds(&ui.list) {
            let adj = ui.scrolled.vadjustment();
            adj.clamp_page(f64::from(bounds.y()), f64::from(bounds.y() + bounds.height()));
        }
    }

    fn id_of(&self, row: &gtk::ListBoxRow) -> Option<u64> {
        let guard = self.ui.borrow();
        let ui = guard.as_ref()?;
        let rows = ui.rows.borrow();
        rows.iter().find(|(r, _, _)| r == row).map(|(_, id, _)| *id)
    }

    fn act_on_selected(&self, f: impl FnOnce(u64)) {
        if let Some(id) = self.selected().and_then(|r| self.id_of(&r)) {
            f(id);
        }
    }

    fn copy(&self, row: &gtk::ListBoxRow) {
        if let Some(id) = self.id_of(row) {
            super::get().copy(id);
        }
        self.close();
    }
}

fn rows(list: &gtk::ListBox) -> Vec<gtk::ListBoxRow> {
    let mut out = Vec::new();
    let mut child = list.first_child();
    while let Some(w) = child {
        child = w.next_sibling();
        if let Ok(row) = w.downcast::<gtk::ListBoxRow>() {
            out.push(row);
        }
    }
    out
}

fn first_visible(list: &gtk::ListBox) -> Option<gtk::ListBoxRow> {
    rows(list).into_iter().find(|r| r.is_visible())
}

/// The start of a text entry, cut short so a huge copy does not slow the panel down.
fn preview_text(text: &str) -> String {
    let trimmed = text.trim();
    let mut out: String = trimmed.lines().take(4).collect::<Vec<_>>().join("\n");
    if out.chars().count() > 400 {
        out = out.chars().take(400).collect();
    }
    out
}
