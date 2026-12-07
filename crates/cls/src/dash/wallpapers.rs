//! The dash's wallpaper page: the wallpaper folder as pages of thumbnails. Arrow keys move,
//! Enter (or a click) sets the wallpaper, typing searches. Only the thumbnails of the page
//! shown are decoded, one at a time off the main thread.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cls_config::{Config, bundled_wallpapers, default_bundled_wallpaper, expand_home, wallpaper_images};
use gtk4 as gtk;
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};

const GAP: i32 = 10;

pub struct Page {
    this: std::rc::Weak<Page>,
    root: gtk::Box,
    config: RefCell<Config>,
    images: Vec<PathBuf>,
    /// Indices into `images` that match the search.
    shown: RefCell<Vec<usize>>,
    /// Position in `shown`.
    selected: Cell<usize>,
    columns: usize,
    rows: usize,
    thumb: (i32, i32),
    scale: i32,
    grid: gtk::Grid,
    cells: RefCell<Vec<(usize, gtk::Button)>>,
    thumbs: RefCell<HashMap<PathBuf, gdk::Texture>>,
    generation: Cell<u32>,
    search: gtk::SearchEntry,
    target: gtk::DropDown,
    monitors: Vec<String>,
    page_label: gtk::Label,
    name_label: gtk::Label,
    prev: gtk::Button,
    next: gtk::Button,
    on_close: Box<dyn Fn()>,
}

fn tilde(path: &Path) -> String {
    let home = cls_config::home_dir();
    match path.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

impl Page {
    pub fn new(config: &Config, size: (i32, i32), on_close: impl Fn() + 'static) -> Rc<Self> {
        let dir = expand_home(&config.wallpaper.directory);
        let mut images = wallpaper_images(&dir);
        let from_bundle = images.is_empty();
        if from_bundle {
            images = bundled_wallpapers();
        }

        // Thumbnails 16:9, as many rows as fit.
        let columns = config.dash.columns.clamp(1, 8) as usize;
        let thumb_w = ((size.0 - GAP * (columns as i32 - 1)) / columns as i32).max(60);
        let thumb_h = thumb_w * 9 / 16;
        let grid_h = size.1 - 44 - 40 - 2 * GAP;
        let rows = ((grid_h + GAP) / (thumb_h + GAP)).max(1) as usize;

        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(GAP).css_classes(["dash-walls"]).build();

        // Search, where to apply, random.
        let toolbar = gtk::Box::builder().spacing(8).build();
        let search = gtk::SearchEntry::builder().placeholder_text("Search wallpapers").hexpand(true).build();
        let mut monitors: Vec<String> = cls_hypr::monitors().map(|ms| ms.into_iter().map(|m| m.name).collect()).unwrap_or_default();
        monitors.sort();
        let mut targets = vec!["All monitors".to_owned()];
        targets.extend(monitors.iter().cloned());
        let target = gtk::DropDown::from_strings(&targets.iter().map(String::as_str).collect::<Vec<_>>());
        target.set_tooltip_text(Some("Where the wallpaper goes"));
        target.add_css_class("dash-target");
        // Per-monitor choices in use: start on the focused monitor.
        if !config.wallpaper.monitors.is_empty()
            && let Some(focused) = cls_hypr::monitors().ok().and_then(|ms| ms.into_iter().find(|m| m.focused))
            && let Some(i) = monitors.iter().position(|m| *m == focused.name)
        {
            target.set_selected(i as u32 + 1);
        }
        let random = gtk::Button::builder()
            .icon_name("media-playlist-shuffle-symbolic")
            .tooltip_text("A random wallpaper")
            .css_classes(["flyout-icon-btn"])
            .focusable(false)
            .build();
        toolbar.append(&search);
        toolbar.append(&target);
        toolbar.append(&random);
        root.append(&toolbar);

        let grid = gtk::Grid::builder()
            .row_spacing(GAP)
            .column_spacing(GAP)
            .row_homogeneous(true)
            .column_homogeneous(true)
            .vexpand(true)
            .valign(gtk::Align::Start)
            .css_classes(["dash-wall-grid"])
            .build();
        root.append(&grid);

        let footer = gtk::Box::builder().spacing(8).css_classes(["dash-footer"]).build();
        let prev = gtk::Button::builder().icon_name("go-previous-symbolic").css_classes(["flyout-icon-btn"]).tooltip_text("Previous page (Page Up)").focusable(false).build();
        let page_label = gtk::Label::builder().css_classes(["flyout-muted"]).build();
        let next = gtk::Button::builder().icon_name("go-next-symbolic").css_classes(["flyout-icon-btn"]).tooltip_text("Next page (Page Down)").focusable(false).build();
        let name_label = gtk::Label::builder()
            .css_classes(["flyout-muted"])
            .hexpand(true)
            .xalign(1.0)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        footer.append(&prev);
        footer.append(&page_label);
        footer.append(&next);
        footer.append(&name_label);
        root.append(&footer);

        let scale = cls_hypr::monitors()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.focused))
            .and_then(|m| crate::switcher::gdk_monitor(&m.name))
            .map_or(1, |m| m.scale_factor().max(1));
        let page = Rc::new_cyclic(|this| Page {
            this: this.clone(),
            root,
            config: RefCell::new(config.clone()),
            shown: RefCell::new((0..images.len()).collect()),
            images,
            selected: Cell::new(0),
            columns,
            rows,
            thumb: (thumb_w, thumb_h),
            scale,
            grid,
            cells: RefCell::new(Vec::new()),
            thumbs: RefCell::new(HashMap::new()),
            generation: Cell::new(0),
            search,
            target,
            monitors,
            page_label,
            name_label,
            prev,
            next,
            on_close: Box::new(on_close),
        });
        if page.images.is_empty() {
            page.name_label.set_label(&format!("No images in {}", tilde(&dir)));
        } else if from_bundle {
            page.name_label.set_label(&format!("{} has no images; showing the starter wallpapers", tilde(&dir)));
        }

        let weak = Rc::downgrade(&page);
        page.search.connect_search_changed(move |_| {
            if let Some(page) = weak.upgrade() {
                page.filter();
            }
        });
        let weak = Rc::downgrade(&page);
        page.search.connect_activate(move |_| {
            if let Some(page) = weak.upgrade() {
                page.apply_selected();
            }
        });
        let weak = Rc::downgrade(&page);
        page.target.connect_selected_notify(move |_| {
            if let Some(page) = weak.upgrade() {
                page.mark_current();
            }
        });
        let weak = Rc::downgrade(&page);
        random.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.random();
            }
        });
        let weak = Rc::downgrade(&page);
        page.prev.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.turn(-1);
            }
        });
        let weak = Rc::downgrade(&page);
        page.next.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.turn(1);
            }
        });

        // Start on the wallpaper in use.
        if let Some(current) = page.current_path()
            && let Some(i) = page.images.iter().position(|p| *p == current)
        {
            page.selected.set(i);
        }
        page.render();
        page
    }

    pub fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    pub fn focus(&self) {
        self.search.grab_focus();
    }

    fn per_page(&self) -> usize {
        self.columns * self.rows
    }

    /// The monitor picked in "Apply to", or None for all of them.
    fn target_monitor(&self) -> Option<String> {
        let i = self.target.selected() as usize;
        if i == 0 { None } else { self.monitors.get(i - 1).cloned() }
    }

    /// The wallpaper of the picked target.
    fn current_path(&self) -> Option<PathBuf> {
        let config = self.config.borrow();
        let w = &config.wallpaper;
        let path = match self.target_monitor() {
            Some(m) => w.for_monitor(&m).map(expand_home),
            None => Some(w.default.as_str()).filter(|d| !d.is_empty()).map(expand_home),
        };
        path.or_else(default_bundled_wallpaper)
    }

    fn filter(&self) {
        let query = self.search.text().to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let shown: Vec<usize> = self
            .images
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                terms.iter().all(|t| name.contains(t))
            })
            .map(|(i, _)| i)
            .collect();
        *self.shown.borrow_mut() = shown;
        self.selected.set(0);
        self.render();
    }

    /// Show the page holding the selection.
    fn render(&self) {
        while let Some(child) = self.grid.first_child() {
            self.grid.remove(&child);
        }
        let shown = self.shown.borrow().clone();
        let per_page = self.per_page();
        let pages = shown.len().div_ceil(per_page).max(1);
        let selected = self.selected.get().min(shown.len().saturating_sub(1));
        self.selected.set(selected);
        let page = selected / per_page;
        self.page_label.set_label(&format!("{} / {pages}", page + 1));
        self.prev.set_sensitive(page > 0);
        self.next.set_sensitive(page + 1 < pages);

        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let mut cells = Vec::new();
        let mut pending = Vec::new();
        for (slot, &index) in shown.iter().skip(page * per_page).take(per_page).enumerate() {
            let path = self.images[index].clone();
            let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
            match self.thumbs.borrow().get(&path) {
                Some(texture) => picture.set_paintable(Some(texture)),
                None => pending.push((path.clone(), picture.downgrade())),
            }
            // The cell's size comes from this box; the picture is laid over it, so a
            // thumbnail decoded for a HiDPI screen does not make the cell bigger.
            let size = gtk::Box::builder().width_request(self.thumb.0).height_request(self.thumb.1).build();
            let frame = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).css_classes(["dash-wall-frame"]).build();
            frame.add_overlay(&picture);
            let check = gtk::Image::builder()
                .icon_name("object-select-symbolic")
                .css_classes(["dash-wall-check"])
                .halign(gtk::Align::End)
                .valign(gtk::Align::Start)
                .visible(false)
                .build();
            frame.add_overlay(&check);
            let button = gtk::Button::builder()
                .child(&frame)
                .css_classes(["dash-wall"])
                .focusable(false)
                .tooltip_text(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                .build();
            let weak = self.this.clone();
            let pos = page * per_page + slot;
            button.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.selected.set(pos);
                    page.mark_selected();
                    page.apply_selected();
                }
            });
            self.grid.attach(&button, (slot % self.columns) as i32, (slot / self.columns) as i32, 1, 1);
            cells.push((pos, button));
        }
        *self.cells.borrow_mut() = cells;
        self.mark_selected();
        self.mark_current();
        self.load_thumbnails(generation, pending);
    }

    fn load_thumbnails(&self, generation: u32, pending: Vec<(PathBuf, glib::WeakRef<gtk::Picture>)>) {
        let weak = self.this.clone();
        let (w, h) = (self.thumb.0 * self.scale, self.thumb.1 * self.scale);
        glib::spawn_future_local(async move {
            for (path, picture) in pending {
                if weak.upgrade().is_none_or(|p| p.generation.get() != generation) {
                    return;
                }
                let p = path.clone();
                let texture = gio::spawn_blocking(move || thumbnail(&p, w, h)).await.ok().flatten();
                let (Some(page), Some(texture)) = (weak.upgrade(), texture) else { continue };
                if let Some(picture) = picture.upgrade() {
                    picture.set_paintable(Some(&texture));
                }
                page.thumbs.borrow_mut().insert(path, texture);
            }
        });
    }

    fn mark_selected(&self) {
        let selected = self.selected.get();
        for (pos, button) in self.cells.borrow().iter() {
            if *pos == selected {
                button.add_css_class("selected");
            } else {
                button.remove_css_class("selected");
            }
        }
        let shown = self.shown.borrow();
        if let Some(&i) = shown.get(selected) {
            self.name_label.set_label(&self.images[i].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        } else if !self.images.is_empty() {
            self.name_label.set_label("No matches");
        }
    }

    /// Tick the wallpaper the picked target uses now.
    fn mark_current(&self) {
        let current = self.current_path();
        let shown = self.shown.borrow();
        for (pos, button) in self.cells.borrow().iter() {
            let is_current = shown.get(*pos).is_some_and(|&i| Some(&self.images[i]) == current.as_ref());
            if is_current {
                button.add_css_class("current");
            } else {
                button.remove_css_class("current");
            }
            if let Some(check) = button.child().and_then(|f| f.last_child()) {
                check.set_visible(is_current);
            }
        }
    }

    fn select(&self, pos: usize) {
        let len = self.shown.borrow().len();
        if len == 0 {
            return;
        }
        let pos = pos.min(len - 1);
        let old_page = self.selected.get() / self.per_page();
        self.selected.set(pos);
        if pos / self.per_page() == old_page {
            self.mark_selected();
        } else {
            self.render();
        }
    }

    fn turn(&self, pages: i32) {
        let per_page = self.per_page() as i32;
        let len = self.shown.borrow().len() as i32;
        if len == 0 {
            return;
        }
        let page = (self.selected.get() as i32 / per_page + pages).clamp(0, (len - 1) / per_page);
        self.select((page * per_page) as usize);
    }

    fn apply_selected(&self) {
        let path = self.shown.borrow().get(self.selected.get()).map(|&i| self.images[i].clone());
        if let Some(path) = path {
            self.apply(&path);
        }
    }

    fn random(&self) {
        let shown = self.shown.borrow().clone();
        if shown.is_empty() {
            return;
        }
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize);
        let current = self.selected.get();
        let mut pos = nanos % shown.len();
        if pos == current && shown.len() > 1 {
            pos = (pos + 1) % shown.len();
        }
        self.select(pos);
        self.apply_selected();
    }

    /// Write the choice to config.toml; the shell picks it up from there like any edit.
    fn apply(&self, path: &Path) {
        let file = cls_config::config_path();
        let mut config = match Config::load(&file) {
            Ok((config, _)) => config,
            Err(e) => {
                // Never replace a config with a typo by the defaults.
                self.name_label.set_label(&format!("config.toml has an error: {e}"));
                return;
            }
        };
        let value = tilde(path);
        match self.target_monitor() {
            Some(monitor) => {
                config.wallpaper.monitors.insert(monitor, value);
            }
            None => {
                config.wallpaper.default = value;
                config.wallpaper.monitors.clear();
            }
        }
        if let Err(e) = config.save(&file) {
            self.name_label.set_label(&format!("Saving failed: {e}"));
            return;
        }
        *self.config.borrow_mut() = config;
        self.mark_current();
    }

    /// Keys for this page; true when used.
    pub fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        // Arrows move in the search text only once something is typed there.
        let typing = (self.search.has_focus() || self.search.focus_child().is_some()) && !self.search.text().is_empty();
        let selected = self.selected.get();
        let columns = self.columns;
        match key {
            gdk::Key::Escape if !self.search.text().is_empty() => self.search.set_text(""),
            gdk::Key::Escape => (self.on_close)(),
            gdk::Key::f if ctrl => self.focus(),
            gdk::Key::Return | gdk::Key::KP_Enter => self.apply_selected(),
            gdk::Key::Right if !typing || ctrl => self.select(selected + 1),
            gdk::Key::Left if !typing || ctrl => self.select(selected.saturating_sub(1)),
            gdk::Key::Down => self.select(selected + columns),
            gdk::Key::Up if selected >= columns => self.select(selected - columns),
            gdk::Key::Up => {}
            gdk::Key::Page_Down if !ctrl => self.turn(1),
            gdk::Key::Page_Up if !ctrl => self.turn(-1),
            gdk::Key::Home if ctrl || !typing => self.select(0),
            gdk::Key::End if ctrl || !typing => self.select(usize::MAX),
            _ => return false,
        }
        true
    }
}

/// A thumbnail about as wide as the cell (photos are cropped to fit, not stretched).
fn thumbnail(path: &Path, w: i32, h: i32) -> Option<gdk::Texture> {
    let (_, iw, ih) = Pixbuf::file_info(path)?;
    // Scale so the image covers w×h; decoding at that size is cheap for JPEGs.
    let scale = (f64::from(w) / f64::from(iw.max(1))).max(f64::from(h) / f64::from(ih.max(1))).min(1.0);
    let (sw, sh) = (((f64::from(iw) * scale).round() as i32).max(1), ((f64::from(ih) * scale).round() as i32).max(1));
    let pixbuf = Pixbuf::from_file_at_scale(path, sw, sh, false).ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}
