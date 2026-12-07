//! Wallpapers. CLS keeps the choice (per monitor, in config.toml) and either draws it
//! itself or hands it to another program:
//!
//! - `cls`: a background layer surface per monitor. The image is decoded already scaled
//!   to the monitor, so a 6000×4000 photo costs no more than a screen-sized one.
//! - `hyprpaper`, `swww`, `command`: CLS runs that program whenever the choice changes.
//!   These are for people who prefer them; they are not tested as much.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gdk_pixbuf::Pixbuf, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::{Config, NAMESPACE_PREFIX, WallpaperBackend, WallpaperFit, default_bundled_wallpaper, expand_home, wallpaper_images, bundled_wallpapers};

/// What is currently shown on one monitor, to skip work when nothing changed.
#[derive(Clone, PartialEq)]
struct Shown {
    path: Option<PathBuf>,
    fit: WallpaperFit,
    size: (i32, i32),
}

pub struct Wallpapers {
    app: gtk::Application,
    /// Built-in backend: one window per monitor connector.
    windows: RefCell<HashMap<String, (gtk::Window, Shown)>>,
    /// External backends: last path handed over per monitor.
    applied: RefCell<HashMap<String, PathBuf>>,
    cycle_timer: Rc<RefCell<Option<glib::SourceId>>>,
    cycle_key: RefCell<(u32, bool, String)>,
    cycle_index: Rc<Cell<usize>>,
}

impl Wallpapers {
    pub fn new(app: &gtk::Application) -> Self {
        Self {
            app: app.clone(),
            windows: RefCell::new(HashMap::new()),
            applied: RefCell::new(HashMap::new()),
            cycle_timer: Rc::new(RefCell::new(None)),
            cycle_key: RefCell::new((0, true, String::new())),
            cycle_index: Rc::new(Cell::new(0)),
        }
    }

    /// Bring every monitor in line with the config.
    pub fn apply(&self, config: &Config) {
        self.sync_cycling(config);
        let monitors = monitors();
        let w = &config.wallpaper;
        if w.backend != WallpaperBackend::Cls {
            for (_, (window, _)) in self.windows.borrow_mut().drain() {
                window.destroy();
            }
        }
        if w.backend == WallpaperBackend::None {
            self.applied.borrow_mut().clear();
            return;
        }
        let fallback = default_bundled_wallpaper();
        for (connector, monitor) in &monitors {
            let path = w.for_monitor(connector).map(expand_home).or_else(|| fallback.clone());
            match w.backend {
                WallpaperBackend::Cls => self.show(connector, monitor, path, w.fit),
                _ => {
                    let Some(path) = path else { continue };
                    if self.applied.borrow().get(connector) == Some(&path) {
                        continue;
                    }
                    if let Err(e) = run_external(config, connector, &path) {
                        eprintln!("cls: wallpaper backend failed for {connector}: {e}");
                    }
                    self.applied.borrow_mut().insert(connector.clone(), path);
                }
            }
        }
        // Monitors that went away.
        self.windows.borrow_mut().retain(|connector, (window, _)| {
            let keep = monitors.iter().any(|(c, _)| c == connector);
            if !keep {
                window.destroy();
            }
            keep
        });
    }

    fn sync_cycling(&self, config: &Config) {
        let key = (config.wallpaper.cycle_minutes, config.wallpaper.cycle_random, config.wallpaper.directory.clone());
        if *self.cycle_key.borrow() == key {
            return;
        }
        *self.cycle_key.borrow_mut() = key;
        if let Some(id) = self.cycle_timer.borrow_mut().take() {
            id.remove();
        }
        let mins = config.wallpaper.cycle_minutes;
        if mins == 0 {
            return;
        }
        let random = config.wallpaper.cycle_random;
        let dir = config.wallpaper.directory.clone();
        let idx = self.cycle_index.clone();
        let id = glib::timeout_add_local(Duration::from_secs(u64::from(mins) * 60), move || {
            let mut imgs = wallpaper_images(&expand_home(&dir));
            if imgs.is_empty() {
                imgs = bundled_wallpapers();
            }
            if !imgs.is_empty() {
                let pick = if random {
                    let nanos = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.subsec_nanos() as usize)
                        .unwrap_or(0);
                    &imgs[nanos % imgs.len()]
                } else {
                    let next = (idx.get() + 1) % imgs.len();
                    idx.set(next);
                    &imgs[next]
                };
                if let Ok((mut cfg, _)) = Config::load(&cls_config::config_path()) {
                    cfg.wallpaper.default = pick.to_string_lossy().into_owned();
                    let _ = cfg.save(&cls_config::config_path());
                }
            }
            glib::ControlFlow::Continue
        });
        *self.cycle_timer.borrow_mut() = Some(id);
    }

    fn show(&self, connector: &str, monitor: &gdk::Monitor, path: Option<PathBuf>, fit: WallpaperFit) {
        let geometry = monitor.geometry();
        let scale = monitor.scale_factor().max(1);
        let size = (geometry.width() * scale, geometry.height() * scale);
        let wanted = Shown { path: path.clone(), fit, size };
        if self.windows.borrow().get(connector).is_some_and(|(_, shown)| *shown == wanted) {
            return;
        }
        if let Some((old, _)) = self.windows.borrow_mut().remove(connector) {
            old.destroy();
        }

        let window = gtk::Window::builder().application(&self.app).decorated(false).build();
        window.add_css_class("cls-wallpaper");
        window.init_layer_shell();
        window.set_layer(Layer::Background);
        // Not matched by the blur rule (`^cls-(bar|launcher|...)`): nothing is behind it.
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-wallpaper")));
        window.set_monitor(Some(monitor));
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(match fit {
                WallpaperFit::Cover => gtk::ContentFit::Cover,
                WallpaperFit::Contain => gtk::ContentFit::Contain,
                WallpaperFit::Fill => gtk::ContentFit::Fill,
            })
            .build();
        window.set_child(Some(&picture));
        window.present();

        if let Some(path) = path {
            // Decode off the main thread so a big image never freezes the bars.
            let weak = picture.downgrade();
            let (w, h) = size;
            glib::spawn_future_local(async move {
                let display = path.display().to_string();
                let result = gtk4::gio::spawn_blocking(move || load_scaled(&path, w, h, fit)).await;
                match (result, weak.upgrade()) {
                    (Ok(Ok(texture)), Some(picture)) => {
                        picture.set_paintable(Some(&texture));
                        // Decoding a large image leaves big freed buffers behind.
                        crate::memory::trim_later();
                    }
                    (Ok(Err(e)), _) => eprintln!("cls: cannot load wallpaper {display}: {e}"),
                    _ => {}
                }
            });
        }
        self.windows.borrow_mut().insert(connector.to_owned(), (window, wanted));
    }
}

/// Decode `path` at the smallest size that still fills a `w`×`h` screen (never upscaled).
fn load_scaled(path: &Path, w: i32, h: i32, fit: WallpaperFit) -> Result<gdk::Texture, String> {
    let (_, iw, ih) = Pixbuf::file_info(path).ok_or("unsupported or unreadable image")?;
    let (sx, sy) = (w as f64 / iw.max(1) as f64, h as f64 / ih.max(1) as f64);
    let scale = match fit {
        WallpaperFit::Cover | WallpaperFit::Fill => sx.max(sy),
        WallpaperFit::Contain => sx.min(sy),
    }
    .min(1.0);
    let (tw, th) = (((iw as f64) * scale).round().max(1.0) as i32, ((ih as f64) * scale).round().max(1.0) as i32);
    let pixbuf = Pixbuf::from_file_at_scale(path, tw, th, true).map_err(|e| e.to_string())?;
    Ok(gdk::Texture::for_pixbuf(&pixbuf))
}

/// Hand the wallpaper to an external program.
fn run_external(config: &Config, monitor: &str, path: &Path) -> std::io::Result<()> {
    let p = path.display().to_string();
    let quote = cls_hypr::lua::shell_quote;
    let cmd = match config.wallpaper.backend {
        WallpaperBackend::Hyprpaper => format!(
            "hyprctl hyprpaper preload {path} && hyprctl hyprpaper wallpaper {target}",
            path = quote(&p),
            target = quote(&format!("{monitor},{p}"))
        ),
        WallpaperBackend::Swww => format!("swww img {} --outputs {}", quote(&p), quote(monitor)),
        WallpaperBackend::Command => {
            config.wallpaper.command.replace("{path}", &quote(&p)).replace("{monitor}", &quote(monitor))
        }
        WallpaperBackend::Cls | WallpaperBackend::None => return Ok(()),
    };
    std::process::Command::new("sh").arg("-c").arg(&cmd).spawn().map(drop)
}

/// (connector, monitor) for every monitor GDK knows.
fn monitors() -> Vec<(String, gdk::Monitor)> {
    let Some(display) = gdk::Display::default() else { return Vec::new() };
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
        .filter_map(|m| Some((m.connector()?.to_string(), m)))
        .collect()
}
