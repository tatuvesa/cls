//! Wallpaper page: a thumbnail grid of the wallpaper folder, per-monitor targets, and the
//! backend choice (CLS's own, or hyprpaper / swww / any command at the user's own risk).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use cls_config::{WallpaperBackend, WallpaperFit, WallpaperTransition, bundled_wallpapers, expand_home, wallpaper_images};
use gtk4 as gtk;
use gtk4::{gdk, gdk_pixbuf::Pixbuf, gio, glib};

use crate::Ctx;
use crate::rows::{color, combo, entry, group, index_of, spin, switch};

/// Thumbnails cost about 60 KB each, so huge folders are capped.
const MAX_THUMBNAILS: usize = 240;
const THUMB_W: i32 = 192;
const THUMB_H: i32 = 108;

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    // Which monitor a click applies to: index 0 = all monitors, otherwise names[i - 1].
    let mut names: Vec<String> = cls_hypr::monitors_all().map(|m| m.into_iter().map(|m| m.name).collect()).unwrap_or_default();
    for name in ctx.get(|c| c.wallpaper.monitors.keys().cloned().collect::<Vec<_>>()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let target_labels: Vec<String> = std::iter::once("All monitors".to_owned()).chain(names.iter().cloned()).collect();
    let target_refs: Vec<&str> = target_labels.iter().map(String::as_str).collect();
    let target = adw::ComboRow::builder()
        .title("Apply to")
        .model(&gtk::StringList::new(&target_refs))
        .build();
    let current = adw::ActionRow::builder().title("Current wallpaper").build();
    let names = Rc::new(names);

    let picker = Picker { ctx: ctx.clone(), target: target.clone(), names: names.clone(), current: current.clone() };
    picker.show_current();
    {
        let picker = picker.clone();
        target.connect_selected_notify(move |_| picker.show_current());
    }

    let g = group("Wallpaper", None);
    g.add(&target);
    g.add(&current);
    let buttons = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(false)
        .homogeneous(false)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .column_spacing(6)
        .row_spacing(6)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    let choose = gtk::Button::with_label("Choose file…");
    let random = gtk::Button::with_label("Random");
    let clear = gtk::Button::with_label("Clear");
    for b in [&choose, &random, &clear] {
        let child = gtk::FlowBoxChild::builder().focusable(false).child(b).build();
        buttons.insert(&child, -1);
    }
    let actions = adw::PreferencesRow::builder().activatable(false).focusable(false).build();
    actions.set_child(Some(&buttons));
    g.add(&actions);
    p.add(&g);

    // Folder + thumbnails
    let g = group("Wallpaper folder", None);
    // Filled in below, once the thumbnails exist; typing takes effect when it pauses on a
    // folder that exists.
    let on_folder: Rc<RefCell<Option<Rc<dyn Fn(String)>>>> = Rc::default();
    let folder_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let folder = {
        let on_folder = on_folder.clone();
        crate::rows::entry_row(
            "Folder",
            &ctx.get(|c| c.wallpaper.directory.clone()),
            &crate::rows::default_of(|c| c.wallpaper.directory.clone()),
            move |row, v| {
                if let Some(id) = folder_timer.borrow_mut().take() {
                    id.remove();
                }
                let exists = expand_home(v.trim()).is_dir();
                if exists {
                    row.remove_css_class("error");
                } else {
                    row.add_css_class("error");
                    return;
                }
                let (on_folder, timer) = (on_folder.clone(), folder_timer.clone());
                let id = glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                    timer.borrow_mut().take();
                    if let Some(f) = on_folder.borrow().clone() {
                        f(v.trim().to_owned());
                    }
                });
                *folder_timer.borrow_mut() = Some(id);
            },
        )
    };
    let browse = gtk::Button::builder().icon_name("folder-open-symbolic").valign(gtk::Align::Center).tooltip_text("Pick a folder").build();
    browse.add_css_class("flat");
    folder.add_suffix(&browse);
    g.add(&folder);
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .column_spacing(8)
        .row_spacing(8)
        .min_children_per_line(1)
        .max_children_per_line(8)
        .margin_top(12)
        .build();
    let note = gtk::Label::builder().xalign(0.0).wrap(true).margin_top(8).build();
    note.add_css_class("dim-label");
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    holder.append(&grid);
    holder.append(&note);
    g.add(&holder);
    p.add(&g);

    let thumbs = Thumbnails { picker: picker.clone(), grid, note, generation: Rc::new(RefCell::new(0)) };
    thumbs.fill();
    let set_folder: Rc<dyn Fn(String)> = {
        let ctx = ctx.clone();
        let thumbs = thumbs.clone();
        Rc::new(move |v: String| {
            ctx.edit(|c| c.wallpaper.directory = v);
            thumbs.fill();
        })
    };
    *on_folder.borrow_mut() = Some(set_folder.clone());
    {
        let window = ctx.window();
        let folder = folder.clone();
        browse.connect_clicked(move |_| {
            let dialog = gtk::FileDialog::builder().title("Wallpaper folder").build();
            let start = expand_home(&folder.text());
            if start.is_dir() {
                dialog.set_initial_folder(Some(&gio::File::for_path(start)));
            }
            let folder = folder.clone();
            let set_folder = set_folder.clone();
            dialog.select_folder(Some(&window), gio::Cancellable::NONE, move |res| {
                if let Some(path) = res.ok().and_then(|f| f.path()) {
                    let v = tilde(&path);
                    folder.set_text(&v);
                    set_folder(v);
                }
            });
        });
    }
    {
        let window = ctx.window();
        let picker = picker.clone();
        choose.connect_clicked(move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Images"));
            filter.add_pixbuf_formats();
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let dialog = gtk::FileDialog::builder().title("Choose a wallpaper").filters(&filters).default_filter(&filter).build();
            let dir = picker.ctx.get(|c| expand_home(&c.wallpaper.directory));
            if dir.is_dir() {
                dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
            }
            let picker = picker.clone();
            dialog.open(Some(&window), gio::Cancellable::NONE, move |res| {
                if let Some(path) = res.ok().and_then(|f| f.path()) {
                    picker.set(&path);
                }
            });
        });
    }
    {
        let picker = picker.clone();
        random.connect_clicked(move |_| {
            let images = wallpaper_images(&picker.ctx.get(|c| expand_home(&c.wallpaper.directory)));
            if images.is_empty() {
                picker.ctx.toast("The wallpaper folder has no images");
                return;
            }
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
            picker.set(&images[nanos as usize % images.len()]);
        });
    }
    {
        let picker = picker.clone();
        clear.connect_clicked(move |_| picker.set(Path::new("")));
    }

    // Backend
    let g = group(
        "How the wallpaper is drawn",
        Some(
            "CLS draws wallpapers itself by default (scaled to the screen, about 8 MB per 1080p monitor). \
             You can hand them to hyprpaper, swww or any command instead, at your own risk: CLS only runs \
             the program and does not check what it does.",
        ),
    );
    let backends = [
        WallpaperBackend::Cls,
        WallpaperBackend::Hyprpaper,
        WallpaperBackend::Swww,
        WallpaperBackend::Command,
        WallpaperBackend::None,
    ];
    g.add(&combo(
        ctx,
        "Backend",
        "",
        &["CLS (built in)", "hyprpaper", "swww", "Custom command", "None (leave the wallpaper alone)"],
        move |c| index_of(&backends, &c.wallpaper.backend),
        move |c, i| c.wallpaper.backend = backends[i],
    ));
    g.add(&entry(
        ctx,
        "Custom command ({path} and {monitor} are filled in)",
        |c| c.wallpaper.command.clone(),
        |c, v| c.wallpaper.command = v,
    ));
    let fits = [WallpaperFit::Cover, WallpaperFit::Contain, WallpaperFit::Fill];
    g.add(&combo(
        ctx,
        "Fit",
        "CLS backend",
        &["Cover (crop to fill)", "Contain (whole image)", "Stretch"],
        move |c| index_of(&fits, &c.wallpaper.fit),
        move |c, i| c.wallpaper.fit = fits[i],
    ));
    let transitions = [
        WallpaperTransition::FocusBloom,
        WallpaperTransition::FocusMorph,
        WallpaperTransition::FocusWipe,
        WallpaperTransition::Crossfade,
        WallpaperTransition::None,
    ];
    g.add(&combo(
        ctx,
        "Transition",
        "Content-aware transitions detect each wallpaper's visual focus point",
        &[
            "Focus bloom (content-aware)",
            "Focus morph (pan & depth blur)",
            "Focus wipe (directional sweep)",
            "Crossfade",
            "None",
        ],
        move |c| index_of(&transitions, &c.wallpaper.transition),
        move |c, i| c.wallpaper.transition = transitions[i],
    ));
    g.add(&spin(
        ctx,
        "Transition duration",
        "Milliseconds (CLS backend)",
        (150.0, 2500.0, 50.0),
        0,
        |c| f64::from(c.wallpaper.transition_ms),
        |c, v| c.wallpaper.transition_ms = v as u32,
    ));
    g.add(&color(ctx, "Background colour", |c| c.wallpaper.background.clone(), |c, v| c.wallpaper.background = v));
    p.add(&g);

    let bundled = bundled_wallpapers();
    if !bundled.is_empty() {
        let sg = group("Starter wallpapers", Some("Built-in wallpapers included with CLS."));
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(false)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(6)
            .column_spacing(8)
            .row_spacing(8)
            .margin_top(6)
            .build();
        for path in bundled {
            let btn = gtk::Button::builder().css_classes(["flat"]).build();
            let pic = gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .can_shrink(true)
                .width_request(128)
                .height_request(72)
                .build();
            if let Ok(pb) = Pixbuf::from_file_at_scale(&path, 256, 144, true) {
                pic.set_paintable(Some(&gdk::Texture::for_pixbuf(&pb)));
            }
            btn.set_child(Some(&pic));
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                btn.set_tooltip_text(Some(name));
            }
            let picker = picker.clone();
            btn.connect_clicked(move |_| picker.set(&path));
            let child = gtk::FlowBoxChild::builder().focusable(false).child(&btn).build();
            flow.insert(&child, -1);
        }
        sg.add(&flow);
        p.add(&sg);
    }

    let cg = group("Automatic cycling", Some("Periodically switch wallpapers from your wallpaper folder (or starter wallpapers)."));
    cg.add(&spin(ctx, "Cycle every", "Minutes (0 = off)", (0.0, 1440.0, 5.0), 0,
        |c| f64::from(c.wallpaper.cycle_minutes), |c, v| c.wallpaper.cycle_minutes = v as u32));
    cg.add(&switch(ctx, "Random order", "Off cycles in alphabetical order",
        |c| c.wallpaper.cycle_random, |c, v| c.wallpaper.cycle_random = v));
    p.add(&cg);
    p
}

/// `/home/me/Pictures` -> `~/Pictures`.
fn tilde(path: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let s = path.to_string_lossy();
    match s.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
        _ => s.into_owned(),
    }
}

#[derive(Clone)]
struct Picker {
    ctx: Ctx,
    target: adw::ComboRow,
    names: Rc<Vec<String>>,
    current: adw::ActionRow,
}

impl Picker {
    /// The selected monitor, or `None` for "All monitors".
    fn monitor(&self) -> Option<String> {
        let i = self.target.selected() as usize;
        if i == 0 { None } else { self.names.get(i - 1).cloned() }
    }

    fn show_current(&self) {
        let monitor = self.monitor();
        let path = self.ctx.get(|c| match &monitor {
            Some(m) => c.wallpaper.for_monitor(m).map(String::from),
            None => Some(c.wallpaper.default.clone()).filter(|d| !d.is_empty()),
        });
        let overrides = self.ctx.get(|c| c.wallpaper.monitors.len());
        let text = match (path, &monitor) {
            (Some(p), _) => tilde(Path::new(&p)),
            (None, _) => "None".to_owned(),
        };
        let text = if monitor.is_none() && overrides > 0 {
            format!("{text}  ({overrides} monitor(s) have their own)")
        } else {
            text
        };
        self.current.set_subtitle(&text);
    }

    /// Set the wallpaper for the selected target; an empty path clears it.
    fn set(&self, path: &Path) {
        let value = if path.as_os_str().is_empty() { String::new() } else { tilde(path) };
        let monitor = self.monitor();
        self.ctx.edit(|c| match &monitor {
            Some(m) if value.is_empty() => {
                c.wallpaper.monitors.remove(m);
            }
            Some(m) => {
                c.wallpaper.monitors.insert(m.clone(), value.clone());
            }
            None => {
                // "All monitors" really means all: drop per-monitor choices.
                c.wallpaper.default = value.clone();
                c.wallpaper.monitors.clear();
            }
        });
        self.show_current();
    }
}

#[derive(Clone)]
struct Thumbnails {
    picker: Picker,
    grid: gtk::FlowBox,
    note: gtk::Label,
    /// Bumped on every refill so a slow, older load stops adding thumbnails.
    generation: Rc<RefCell<u32>>,
}

impl Thumbnails {
    fn fill(&self) {
        while let Some(child) = self.grid.first_child() {
            self.grid.remove(&child);
        }
        let generation = {
            let mut g = self.generation.borrow_mut();
            *g += 1;
            *g
        };
        let dir = self.picker.ctx.get(|c| expand_home(&c.wallpaper.directory));
        let images = wallpaper_images(&dir);
        self.note.set_label(&match images.len() {
            0 if !dir.is_dir() => format!("{} does not exist.", tilde(&dir)),
            0 => "No images here (jpg, png, webp, bmp, gif, avif).".to_owned(),
            n if n > MAX_THUMBNAILS => format!("Showing the first {MAX_THUMBNAILS} of {n} images."),
            n => format!("{n} images. Click one to use it."),
        });

        let mut pending = Vec::new();
        for path in images.into_iter().take(MAX_THUMBNAILS) {
            let picture = gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .width_request(THUMB_W)
                .height_request(THUMB_H)
                .build();
            let button = gtk::Button::builder()
                .child(&picture)
                .tooltip_text(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                .build();
            button.add_css_class("flat");
            let picker = self.picker.clone();
            let p = path.clone();
            button.connect_clicked(move |_| picker.set(&p));
            self.grid.append(&button);
            pending.push((path, picture.downgrade()));
        }

        // Decode one thumbnail at a time off the main thread.
        let current = self.generation.clone();
        glib::spawn_future_local(async move {
            for (path, picture) in pending {
                if *current.borrow() != generation {
                    return;
                }
                let texture = gio::spawn_blocking(move || thumbnail(&path)).await;
                if let (Ok(Some(texture)), Some(picture)) = (texture, picture.upgrade()) {
                    picture.set_paintable(Some(&texture));
                }
            }
        });
    }
}

fn thumbnail(path: &PathBuf) -> Option<gdk::Texture> {
    // gtk::Picture sizes itself by the texture's pixels, so decode at the shown size.
    let pixbuf = Pixbuf::from_file_at_scale(path, THUMB_W, THUMB_H, true).ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}
