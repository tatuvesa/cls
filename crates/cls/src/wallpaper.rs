//! Wallpapers. CLS keeps the choice (per monitor, in config.toml) and either draws it
//! itself or hands it to another program:
//!
//! - `cls`: a persistent background layer surface per monitor. Images are decoded,
//!   pre-fitted to the monitor, and analyzed for their visual focus point off the main
//!   thread, then transitioned at display VSync using GTK4 GSK render nodes (content-aware
//!   focus bloom, focus pan/blur morph, directional focus sweep, or crossfade).
//! - `hyprpaper`, `swww`, `command`: CLS runs that program whenever the choice changes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4 as gtk;
use gtk4::graphene::{Point, Rect};
use gtk4::gsk::{ColorStop, RoundedRect};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gdk_pixbuf::Pixbuf, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::{
    Config, NAMESPACE_PREFIX, WallpaperBackend, WallpaperFit, WallpaperTransition,
    bundled_wallpapers, default_bundled_wallpaper, expand_home, wallpaper_images,
};

fn is_software_renderer() -> bool {
    std::env::var("GSK_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("cairo"))
}

/// Visual focus point and dominant focal accent detected from an image's pixel saliency map.
#[derive(Debug, Clone, Copy)]
struct FocalPoint {
    /// Normalized coordinates in `[0.0, 1.0]` within the visible screen crop.
    x: f32,
    y: f32,
    /// Accent RGB `[0.0, 1.0]` sampled around the focal region for the subtle glow rim.
    accent: (f32, f32, f32),
}

impl Default for FocalPoint {
    fn default() -> Self {
        Self { x: 0.5, y: 0.5, accent: (0.65, 0.78, 1.0) }
    }
}

#[derive(Clone)]
struct Slide {
    texture: gdk::Texture,
    fit: WallpaperFit,
    focal: FocalPoint,
}

#[derive(Clone)]
struct AnimState {
    old: Option<Slide>,
    current: Option<Slide>,
    style: WallpaperTransition,
    software: bool,
    /// Linear transition progress in `[0.0, 1.0]`.
    progress: f32,
}

impl Default for AnimState {
    fn default() -> Self {
        Self {
            old: None,
            current: None,
            style: WallpaperTransition::FocusBloom,
            software: is_software_renderer(),
            progress: 1.0,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Custom `gdk::Paintable` using GTK4 GSK render nodes
// ---------------------------------------------------------------------------------------

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct WallpaperPaintable {
        pub(super) state: RefCell<AnimState>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WallpaperPaintable {
        const NAME: &'static str = "ClsWallpaperPaintable";
        type Type = super::WallpaperPaintable;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for WallpaperPaintable {}

    impl PaintableImpl for WallpaperPaintable {
        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let Some(snap) = snapshot.downcast_ref::<gtk::Snapshot>() else { return };
            let (w, h) = (width as f32, height as f32);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let st = self.state.borrow();
            let Some(cur) = st.current.as_ref() else { return };

            // Steady state (not animating): single direct texture blit, 0 overhead.
            if st.old.is_none() || st.progress >= 1.0 || st.style == WallpaperTransition::None {
                draw_slide(snap, cur, w, h, 1.0, 0.0, 0.0, cur.focal);
                return;
            }

            let old = st.old.as_ref().unwrap();
            let raw_t = st.progress.clamp(0.0, 1.0);
            let t = ease_out_quintic(raw_t);

            // Fast zero-FBO software path when GSK_RENDERER=cairo: avoids per-frame full-screen
            // resampling, temporary opacity surfaces, radial gradients, and CPU Gaussian blur so
            // transitions stay smooth even without a GPU renderer.
            if st.software {
                match st.style {
                    WallpaperTransition::FocusBloom | WallpaperTransition::FocusMorph => {
                        draw_slide(snap, old, w, h, 1.0, 0.0, 0.0, old.focal);
                        let cx = cur.focal.x * w;
                        let cy = cur.focal.y * h;
                        let max_r = corner_max_distance(cx, cy, w, h) * 1.02;
                        let radius = (max_r * t).max(1.0);
                        let clip_rect = Rect::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0);
                        snap.push_rounded_clip(&RoundedRect::from_rect(clip_rect, radius));
                        draw_slide(snap, cur, w, h, 1.0, 0.0, 0.0, cur.focal);
                        snap.pop();
                    }
                    WallpaperTransition::FocusWipe => {
                        draw_slide(snap, old, w, h, 1.0, 0.0, 0.0, old.focal);
                        let clip = focal_wipe_rect(cur.focal, w, h, t);
                        snap.push_clip(&clip);
                        draw_slide(snap, cur, w, h, 1.0, 0.0, 0.0, cur.focal);
                        snap.pop();
                    }
                    WallpaperTransition::Crossfade => {
                        draw_slide(snap, old, w, h, 1.0, 0.0, 0.0, old.focal);
                        snap.push_opacity(f64::from(t));
                        draw_slide(snap, cur, w, h, 1.0, 0.0, 0.0, cur.focal);
                        snap.pop();
                    }
                    WallpaperTransition::None => {
                        draw_slide(snap, cur, w, h, 1.0, 0.0, 0.0, cur.focal);
                    }
                }
                return;
            }

            // Full GPU path (Vulkan / OpenGL): zero unnecessary opacity FBOs + hardware shaders.
            match st.style {
                WallpaperTransition::FocusBloom => {
                    // Outgoing wallpaper subtly zooms toward its own focus point (0 offscreen FBOs).
                    let old_scale = 1.0 + 0.06 * t;
                    draw_slide(snap, old, w, h, old_scale, 0.0, 0.0, old.focal);

                    // Incoming wallpaper blooms outward in a GPU circle centered on its focal point
                    // with a cinematic focal zoom-lock (1.11x -> 1.0x anchored on the subject).
                    let cx = cur.focal.x * w;
                    let cy = cur.focal.y * h;
                    let max_r = corner_max_distance(cx, cy, w, h) * 1.04;
                    let radius = (max_r * t).max(1.0);
                    let clip_rect = Rect::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0);

                    snap.push_rounded_clip(&RoundedRect::from_rect(clip_rect, radius));
                    let new_scale = 1.0 + 0.11 * (1.0 - t);
                    draw_slide(snap, cur, w, h, new_scale, 0.0, 0.0, cur.focal);
                    snap.pop();

                    // Soft luminous rim riding the expanding focal wave, clipped strictly to screen.
                    let rim_alpha = (raw_t * 5.0).min(1.0) * (1.0 - t).powf(0.65) * 0.44;
                    if rim_alpha > 0.005 {
                        let (ar, ag, ab) = cur.focal.accent;
                        let halo_r = radius + 36.0;
                        let inner_stop = ((radius - 22.0).max(0.0) / halo_r).clamp(0.0, 0.96);
                        let peak_stop = (radius / halo_r).clamp(inner_stop, 0.99);
                        let stops = [
                            ColorStop::new(inner_stop, gdk::RGBA::new(ar, ag, ab, 0.0)),
                            ColorStop::new(peak_stop, gdk::RGBA::new(ar, ag, ab, rim_alpha)),
                            ColorStop::new(1.0, gdk::RGBA::new(ar, ag, ab, 0.0)),
                        ];
                        let viewport = Rect::new(0.0, 0.0, w, h);
                        snap.push_clip(&viewport);
                        snap.append_radial_gradient(
                            &viewport,
                            &Point::new(cx, cy),
                            halo_r,
                            halo_r,
                            0.0,
                            1.0,
                            &stops,
                        );
                        snap.pop();
                    }
                }
                WallpaperTransition::FocusMorph => {
                    // Smooth GPU camera pan & depth-blur morph from old focus -> new focus.
                    let ease = ease_in_out_cubic(raw_t);
                    let bell = (std::f32::consts::PI * raw_t).sin();
                    let dx = (cur.focal.x - old.focal.x) * w * 0.16;
                    let dy = (cur.focal.y - old.focal.y) * h * 0.16;
                    let blur_px = f64::from(10.0 * bell);

                    if blur_px > 0.4 {
                        snap.push_blur(blur_px);
                    }
                    draw_slide(snap, old, w, h, 1.0 + 0.09 * ease, -dx * ease, -dy * ease, old.focal);
                    if blur_px > 0.4 {
                        snap.pop();
                    }

                    snap.push_opacity(f64::from(ease));
                    if blur_px > 0.4 {
                        snap.push_blur(blur_px * 0.85);
                    }
                    let inv = 1.0 - ease;
                    draw_slide(snap, cur, w, h, 1.0 + 0.09 * inv, dx * inv, dy * inv, cur.focal);
                    if blur_px > 0.4 {
                        snap.pop();
                    }
                    snap.pop();
                }
                WallpaperTransition::FocusWipe => {
                    let (clip, old_dx, old_dy, new_dx, new_dy) = focal_wipe_parallax(cur.focal, w, h, t);
                    draw_slide(snap, old, w, h, 1.0 + 0.04 * t, old_dx, old_dy, old.focal);
                    snap.push_clip(&clip);
                    draw_slide(snap, cur, w, h, 1.0 + 0.07 * (1.0 - t), new_dx, new_dy, cur.focal);
                    snap.pop();
                }
                WallpaperTransition::Crossfade => {
                    draw_slide(snap, old, w, h, 1.0, 0.0, 0.0, old.focal);
                    snap.push_opacity(f64::from(t));
                    draw_slide(snap, cur, w, h, 1.0 + 0.03 * (1.0 - t), 0.0, 0.0, cur.focal);
                    snap.pop();
                }
                WallpaperTransition::None => {
                    draw_slide(snap, cur, w, h, 1.0, 0.0, 0.0, cur.focal);
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct WallpaperPaintable(ObjectSubclass<imp::WallpaperPaintable>)
        @implements gdk::Paintable;
}

impl WallpaperPaintable {
    fn new() -> Self {
        glib::Object::new()
    }

    fn set_immediate(&self, slide: Option<Slide>) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.old = None;
            st.current = slide;
            st.progress = 1.0;
        }
        self.invalidate_contents();
    }

    fn begin_transition(&self, next: Slide, style: WallpaperTransition) -> bool {
        let mut st = self.imp().state.borrow_mut();
        let prev = st.current.take();
        st.current = Some(next);
        if prev.is_none() || style == WallpaperTransition::None {
            st.old = None;
            st.progress = 1.0;
            drop(st);
            self.invalidate_contents();
            return false;
        }
        st.old = prev;
        st.style = style;
        st.software = is_software_renderer();
        st.progress = 0.0;
        drop(st);
        self.invalidate_contents();
        true
    }

    fn set_progress(&self, p: f32) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.progress = p.clamp(0.0, 1.0);
            if st.progress >= 1.0 {
                st.old = None;
            }
        }
        self.invalidate_contents();
    }
}

fn focal_wipe_rect(focal: FocalPoint, w: f32, h: f32, t: f32) -> Rect {
    let d_left = focal.x;
    let d_right = 1.0 - focal.x;
    let d_top = focal.y;
    let d_bottom = 1.0 - focal.y;
    let min_d = d_left.min(d_right).min(d_top).min(d_bottom);
    if (min_d - d_left).abs() < f32::EPSILON {
        Rect::new(0.0, 0.0, w * t, h)
    } else if (min_d - d_right).abs() < f32::EPSILON {
        Rect::new(w * (1.0 - t), 0.0, w * t, h)
    } else if (min_d - d_top).abs() < f32::EPSILON {
        Rect::new(0.0, 0.0, w, h * t)
    } else {
        Rect::new(0.0, h * (1.0 - t), w, h * t)
    }
}

fn focal_wipe_parallax(focal: FocalPoint, w: f32, h: f32, t: f32) -> (Rect, f32, f32, f32, f32) {
    let d_left = focal.x;
    let d_right = 1.0 - focal.x;
    let d_top = focal.y;
    let d_bottom = 1.0 - focal.y;
    let min_d = d_left.min(d_right).min(d_top).min(d_bottom);
    if (min_d - d_left).abs() < f32::EPSILON {
        (Rect::new(0.0, 0.0, w * t, h), w * 0.05 * t, 0.0, -w * 0.06 * (1.0 - t), 0.0)
    } else if (min_d - d_right).abs() < f32::EPSILON {
        (Rect::new(w * (1.0 - t), 0.0, w * t, h), -w * 0.05 * t, 0.0, w * 0.06 * (1.0 - t), 0.0)
    } else if (min_d - d_top).abs() < f32::EPSILON {
        (Rect::new(0.0, 0.0, w, h * t), 0.0, h * 0.05 * t, 0.0, -h * 0.06 * (1.0 - t))
    } else {
        (Rect::new(0.0, h * (1.0 - t), w, h * t), 0.0, -h * 0.05 * t, 0.0, h * 0.06 * (1.0 - t))
    }
}

/// Draw `slide` fitted to `(w, h)` with an optional zoom anchored around `pivot` and pan `(dx, dy)`.
fn draw_slide(
    snap: &gtk::Snapshot,
    slide: &Slide,
    w: f32,
    h: f32,
    scale: f32,
    dx: f32,
    dy: f32,
    pivot: FocalPoint,
) {
    let dest = fit_rect(slide.texture.width() as f32, slide.texture.height() as f32, w, h, slide.fit);
    let needs_transform = (scale - 1.0).abs() > 0.0005 || dx.abs() > 0.05 || dy.abs() > 0.05;
    if needs_transform {
        let px = pivot.x * w;
        let py = pivot.y * h;
        snap.save();
        snap.push_clip(&Rect::new(0.0, 0.0, w, h));
        snap.translate(&Point::new(px + dx, py + dy));
        snap.scale(scale, scale);
        snap.translate(&Point::new(-px, -py));
        snap.append_texture(&slide.texture, &dest);
        snap.pop();
        snap.restore();
    } else {
        snap.append_texture(&slide.texture, &dest);
    }
}

fn fit_rect(tw: f32, th: f32, w: f32, h: f32, fit: WallpaperFit) -> Rect {
    if tw <= 0.0 || th <= 0.0 {
        return Rect::new(0.0, 0.0, w, h);
    }
    match fit {
        WallpaperFit::Fill => Rect::new(0.0, 0.0, w, h),
        WallpaperFit::Cover => {
            let s = (w / tw).max(h / th);
            let dw = tw * s;
            let dh = th * s;
            Rect::new((w - dw) * 0.5, (h - dh) * 0.5, dw, dh)
        }
        WallpaperFit::Contain => {
            let s = (w / tw).min(h / th);
            let dw = tw * s;
            let dh = th * s;
            Rect::new((w - dw) * 0.5, (h - dh) * 0.5, dw, dh)
        }
    }
}

fn corner_max_distance(cx: f32, cy: f32, w: f32, h: f32) -> f32 {
    let corners = [(0.0f32, 0.0f32), (w, 0.0), (0.0, h), (w, h)];
    corners
        .into_iter()
        .map(|(x, y)| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt())
        .fold(0.0f32, f32::max)
}

fn ease_out_quintic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv * inv
}

fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
    }
}

// ---------------------------------------------------------------------------------------
// Wallpaper manager
// ---------------------------------------------------------------------------------------

/// What is currently shown on one monitor, to skip work when nothing changed.
#[derive(Clone, PartialEq)]
struct Shown {
    path: Option<PathBuf>,
    fit: WallpaperFit,
    size: (i32, i32),
}

struct WallpaperSurface {
    window: gtk::Window,
    picture: gtk::Picture,
    paintable: WallpaperPaintable,
    generation: Cell<u64>,
    shown: RefCell<Shown>,
}

/// Fires `cb` exactly once when `pending` reaches zero.
struct DoneBarrier {
    pending: Cell<usize>,
    cb: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl DoneBarrier {
    fn new(cb: impl FnOnce() + 'static) -> Rc<Self> {
        Rc::new(Self {
            pending: Cell::new(0),
            cb: RefCell::new(Some(Box::new(cb))),
        })
    }

    fn add(&self) {
        self.pending.set(self.pending.get() + 1);
    }

    fn finish_one(&self) {
        let left = self.pending.get().saturating_sub(1);
        self.pending.set(left);
        if left == 0
            && let Some(cb) = self.cb.borrow_mut().take()
        {
            cb();
        }
    }

    fn finish_if_none(&self) {
        if self.pending.get() == 0
            && let Some(cb) = self.cb.borrow_mut().take()
        {
            cb();
        }
    }
}

pub struct Wallpapers {
    app: gtk::Application,
    /// Built-in backend: one persistent surface per monitor connector.
    windows: RefCell<HashMap<String, Rc<WallpaperSurface>>>,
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
        self.apply_with_done(config, || {});
    }

    /// Bring every monitor in line with the config, then invoke `on_done` once all active
    /// wallpaper transitions complete (so Matugen / theme sync can run lazily afterwards
    /// without stalling frames mid-animation).
    pub fn apply_with_done(&self, config: &Config, on_done: impl FnOnce() + 'static) {
        self.sync_cycling(config);
        let barrier = DoneBarrier::new(on_done);
        let monitors = monitors();
        let w = &config.wallpaper;
        if w.backend != WallpaperBackend::Cls {
            let had_windows = !self.windows.borrow().is_empty();
            for (_, surface) in self.windows.borrow_mut().drain() {
                // Explicitly drop decoded textures before destroying the window so
                // pixel buffers and Wayland SHM memfds are returned to the OS immediately.
                {
                    let mut st = surface.paintable.imp().state.borrow_mut();
                    st.old = None;
                    st.current = None;
                }
                surface.picture.set_paintable(None::<&gdk::Paintable>);
                surface.window.destroy();
            }
            if had_windows {
                crate::memory::trim();
            }
        }
        if w.backend == WallpaperBackend::None {
            self.applied.borrow_mut().clear();
            barrier.finish_if_none();
            return;
        }
        let reduce = config.theme.effective_animation_ms() == 0;
        let style = if reduce { WallpaperTransition::None } else { w.transition };
        let duration_ms = if reduce || style == WallpaperTransition::None {
            0
        } else {
            w.transition_ms.clamp(150, 2500)
        };
        let fallback = default_bundled_wallpaper();
        let physical_sizes = hypr_physical_sizes();
        for (connector, monitor) in &monitors {
            let path = w.for_monitor(connector).map(expand_home).or_else(|| fallback.clone());
            match w.backend {
                WallpaperBackend::Cls => {
                    let phys = physical_sizes.get(connector).copied();
                    self.show(connector, monitor, phys, path, w.fit, style, duration_ms, &barrier);
                }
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
        self.windows.borrow_mut().retain(|connector, surface| {
            let keep = monitors.iter().any(|(c, _)| c == connector);
            if !keep {
                surface.window.destroy();
            }
            keep
        });
        barrier.finish_if_none();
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
            if !imgs.is_empty()
                && let Ok((mut cfg, _)) = Config::load(&cls_config::config_path())
            {
                let cur_path = expand_home(&cfg.wallpaper.default);
                let pick = if random {
                    let nanos = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.subsec_nanos() as usize)
                        .unwrap_or(0);
                    let mut i = nanos % imgs.len();
                    if imgs.len() > 1 && imgs[i] == cur_path {
                        i = (i + 1) % imgs.len();
                    }
                    &imgs[i]
                } else {
                    let next = (idx.get() + 1) % imgs.len();
                    idx.set(next);
                    &imgs[next]
                };
                cfg.wallpaper.default = pick.to_string_lossy().into_owned();
                let _ = cfg.save(&cls_config::config_path());
            }
            glib::ControlFlow::Continue
        });
        *self.cycle_timer.borrow_mut() = Some(id);
    }

    fn show(
        &self,
        connector: &str,
        monitor: &gdk::Monitor,
        physical_size: Option<(i32, i32)>,
        path: Option<PathBuf>,
        fit: WallpaperFit,
        style: WallpaperTransition,
        duration_ms: u32,
        barrier: &Rc<DoneBarrier>,
    ) {
        let geometry = monitor.geometry();
        // Software Cairo renders into CPU memory at 1x logical size; GPU renderers decode at
        // the monitor's exact physical pixel resolution from Hyprland (e.g. 2880x1800 on a 1.5x
        // HiDPI panel instead of GTK's integer-rounded 2x = 3840x2400, saving ~44% texture RAM
        // with zero loss in native sharpness).
        let size = if is_software_renderer() {
            (geometry.width().max(1), geometry.height().max(1))
        } else if let Some((pw, ph)) = physical_size.filter(|&(w, h)| w > 0 && h > 0) {
            (pw, ph)
        } else {
            let scale = monitor.scale_factor().max(1);
            (geometry.width().max(1) * scale, geometry.height().max(1) * scale)
        };
        let wanted = Shown { path: path.clone(), fit, size };

        let existing = self.windows.borrow().get(connector).cloned();
        let surface = if let Some(s) = existing {
            if *s.shown.borrow() == wanted {
                return;
            }
            *s.shown.borrow_mut() = wanted;
            s
        } else {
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
            let paintable = WallpaperPaintable::new();
            let picture = gtk::Picture::builder()
                .paintable(&paintable)
                .can_shrink(true)
                .content_fit(gtk::ContentFit::Fill)
                .hexpand(true)
                .vexpand(true)
                .build();
            window.set_child(Some(&picture));
            window.present();

            let s = Rc::new(WallpaperSurface {
                window,
                picture,
                paintable,
                generation: Cell::new(0),
                shown: RefCell::new(wanted),
            });
            self.windows.borrow_mut().insert(connector.to_owned(), s.clone());
            s
        };

        let generation = surface.generation.get().wrapping_add(1);
        surface.generation.set(generation);

        let Some(path) = path else {
            surface.paintable.set_immediate(None);
            return;
        };

        // Decode, pre-crop to screen aspect, and detect content-aware focal point off the main
        // thread while keeping the current wallpaper visible, then run the VSync transition.
        barrier.add();
        let barrier = barrier.clone();
        let weak = Rc::downgrade(&surface);
        let (w, h) = size;
        glib::spawn_future_local(async move {
            let display = path.display().to_string();
            let result = gtk4::gio::spawn_blocking(move || load_slide(&path, w, h, fit)).await;
            match (result, weak.upgrade()) {
                (Ok(Ok(slide)), Some(surface)) => {
                    if surface.generation.get() != generation {
                        barrier.finish_one();
                        return;
                    }
                    if duration_ms == 0 || !surface.paintable.begin_transition(slide, style) {
                        crate::memory::trim_later();
                        barrier.finish_one();
                        return;
                    }
                    let start = Instant::now();
                    let dur_secs = f32::from(duration_ms as u16) / 1000.0;
                    let weak2 = Rc::downgrade(&surface);
                    let barrier2 = barrier.clone();
                    surface.picture.add_tick_callback(move |_, _| {
                        let Some(s) = weak2.upgrade() else {
                            barrier2.finish_one();
                            return glib::ControlFlow::Break;
                        };
                        if s.generation.get() != generation {
                            barrier2.finish_one();
                            return glib::ControlFlow::Break;
                        }
                        let p = (start.elapsed().as_secs_f32() / dur_secs.max(0.05)).clamp(0.0, 1.0);
                        s.paintable.set_progress(p);
                        if p >= 1.0 {
                            crate::memory::trim_later();
                            barrier2.finish_one();
                            glib::ControlFlow::Break
                        } else {
                            glib::ControlFlow::Continue
                        }
                    });
                }
                (Ok(Err(e)), _) => {
                    eprintln!("cls: cannot load wallpaper {display}: {e}");
                    barrier.finish_one();
                }
                _ => {
                    barrier.finish_one();
                }
            }
        });
    }
}

/// Decode `path` scaled & pre-cropped to `(w, h)` so blitting hits a fast 1:1 path, and
/// compute its content-aware visual focal point + accent color on the visible crop.
fn load_slide(path: &Path, w: i32, h: i32, fit: WallpaperFit) -> Result<Slide, String> {
    let (_, iw, ih) = Pixbuf::file_info(path).ok_or("unsupported or unreadable image")?;
    let (sx, sy) = (w as f64 / iw.max(1) as f64, h as f64 / ih.max(1) as f64);
    let scale = match fit {
        WallpaperFit::Cover | WallpaperFit::Fill => sx.max(sy),
        WallpaperFit::Contain => sx.min(sy),
    }
    .min(1.0);
    let (tw, th) = (((iw as f64) * scale).round().max(1.0) as i32, ((ih as f64) * scale).round().max(1.0) as i32);
    let pixbuf = Pixbuf::from_file_at_scale(path, tw, th, true).map_err(|e| e.to_string())?;

    // For Cover, center-crop to exact target aspect ratio off-thread so the GPU/CPU renderer
    // never crops or resamples extra margins per frame and focal coordinates match the screen.
    let (ox, oy, cw, ch) = if fit == WallpaperFit::Cover
        && pixbuf.width() >= w
        && pixbuf.height() >= h
        && (pixbuf.width() != w || pixbuf.height() != h)
    {
        let ox = ((pixbuf.width() - w) / 2).max(0);
        let oy = ((pixbuf.height() - h) / 2).max(0);
        (ox, oy, w.min(pixbuf.width() - ox), h.min(pixbuf.height() - oy))
    } else {
        (0, 0, pixbuf.width(), pixbuf.height())
    };

    let cropped = if ox != 0 || oy != 0 || cw != pixbuf.width() || ch != pixbuf.height() {
        pixbuf.new_subpixbuf(ox, oy, cw, ch)
    } else {
        pixbuf.clone()
    };
    let focal = detect_focal_point(&cropped);
    // Copy only the visible pixels into a tightly-packed MemoryTexture and drop `pixbuf`
    // immediately. Otherwise `gdk::Texture::for_pixbuf` pins glycin's full uncropped
    // `/memfd:glycin-frame` (often 24+ MB) in RAM for the entire lifetime of the wallpaper.
    let texture = pack_pixbuf_texture(&pixbuf, ox, oy, cw, ch);
    drop(cropped);
    drop(pixbuf);
    Ok(Slide { texture, fit, focal })
}

/// Pack the `(ox, oy, cw, ch)` sub-rectangle of `pixbuf` into a tight `gdk::MemoryTexture`
/// (3-byte RGB when opaque, 4-byte RGBA when alpha is present) with no reference back to
/// the source `Pixbuf` or its glycin memfd.
fn pack_pixbuf_texture(pixbuf: &Pixbuf, ox: i32, oy: i32, cw: i32, ch: i32) -> gdk::Texture {
    let n_ch = pixbuf.n_channels() as usize;
    let src_stride = pixbuf.rowstride() as usize;
    let format = match (n_ch, pixbuf.has_alpha()) {
        (3, false) => Some(gdk::MemoryFormat::R8g8b8),
        (4, true) => Some(gdk::MemoryFormat::R8g8b8a8),
        _ => None,
    };
    if let (Some(fmt), Some(src_bytes)) = (format, pixbuf.pixel_bytes()) {
        let src: &[u8] = &src_bytes;
        let dst_stride = cw as usize * n_ch;
        let last_end = ((oy + ch - 1) as usize) * src_stride + ((ox + cw) as usize) * n_ch;
        if cw > 0 && ch > 0 && src.len() >= last_end {
            let mut out = vec![0u8; dst_stride * ch as usize];
            let x_off = ox as usize * n_ch;
            for y in 0..(ch as usize) {
                let s_off = (oy as usize + y) * src_stride + x_off;
                let d_off = y * dst_stride;
                out[d_off..d_off + dst_stride].copy_from_slice(&src[s_off..s_off + dst_stride]);
            }
            let bytes = glib::Bytes::from_owned(out);
            return gdk::MemoryTexture::new(cw, ch, fmt, &bytes, dst_stride).upcast();
        }
    }
    if ox != 0 || oy != 0 || cw != pixbuf.width() || ch != pixbuf.height() {
        let sub = pixbuf.new_subpixbuf(ox, oy, cw, ch);
        gdk::Texture::for_pixbuf(&sub)
    } else {
        gdk::Texture::for_pixbuf(pixbuf)
    }
}

/// Exact physical pixel dimensions per monitor from Hyprland (swapping width/height on 90/270
/// degree rotations). Returns an empty map if Hyprland cannot be queried.
fn hypr_physical_sizes() -> HashMap<String, (i32, i32)> {
    cls_hypr::monitors()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| !m.disabled && m.width > 0 && m.height > 0)
        .map(|m| {
            let rotated = m.transform.rem_euclid(2) == 1;
            let (w, h) = if rotated { (m.height as i32, m.width as i32) } else { (m.width as i32, m.height as i32) };
            (m.name, (w, h))
        })
        .collect()
}

/// Fast content-aware visual focal point detector (<2 ms on a 64×36 saliency grid).
/// Combines local edge/detail energy, chromatic saturation, luminance contrast against
/// scene mean, and a gentle rule-of-thirds prior so corners/borders never hijack focus.
fn detect_focal_point(pixbuf: &Pixbuf) -> FocalPoint {
    let iw = pixbuf.width() as usize;
    let ih = pixbuf.height() as usize;
    let n_ch = pixbuf.n_channels() as usize;
    let stride = pixbuf.rowstride() as usize;
    if iw < 4 || ih < 4 || n_ch < 3 {
        return FocalPoint::default();
    }
    let Some(bytes) = pixbuf.pixel_bytes() else {
        return FocalPoint::default();
    };
    let data: &[u8] = &bytes;
    if data.len() < (ih - 1) * stride + iw * n_ch {
        return FocalPoint::default();
    }

    const GW: usize = 64;
    const GH: usize = 36;
    let mut lum = vec![0.0f32; GW * GH];
    let mut sat = vec![0.0f32; GW * GH];
    let mut rgb = vec![(0.0f32, 0.0f32, 0.0f32); GW * GH];
    let mut lum_sum = 0.0f32;

    for gy in 0..GH {
        let py = ((gy as f32 + 0.5) / GH as f32 * ih as f32) as usize;
        let py = py.min(ih - 1);
        for gx in 0..GW {
            let px = ((gx as f32 + 0.5) / GW as f32 * iw as f32) as usize;
            let px = px.min(iw - 1);
            let off = py * stride + px * n_ch;
            let r = f32::from(data[off]) / 255.0;
            let g = f32::from(data[off + 1]) / 255.0;
            let b = f32::from(data[off + 2]) / 255.0;
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let idx = gy * GW + gx;
            lum[idx] = y;
            sat[idx] = max_c - min_c;
            rgb[idx] = (r, g, b);
            lum_sum += y;
        }
    }
    let mean_lum = lum_sum / (GW * GH) as f32;

    // Raw per-cell saliency
    let mut sal = vec![0.0f32; GW * GH];
    for gy in 1..(GH - 1) {
        let ny = (gy as f32 + 0.5) / GH as f32;
        for gx in 1..(GW - 1) {
            let nx = (gx as f32 + 0.5) / GW as f32;
            let idx = gy * GW + gx;
            let dx = (lum[idx + 1] - lum[idx - 1]).abs();
            let dy = (lum[idx + GW] - lum[idx - GW]).abs();
            let edge = (dx * dx + dy * dy).sqrt();
            let contrast = (lum[idx] - mean_lum).abs();
            let color_pop = sat[idx];

            // Gentle compositional bias so extreme frame edges don't win over real subjects
            let dist_sq = (nx - 0.5).powi(2) + (ny - 0.5).powi(2);
            let prior = 0.60 + 0.40 * (-dist_sq * 2.2).exp();

            sal[idx] = (edge * 1.9 + color_pop * 1.15 + contrast * 0.95) * prior;
        }
    }

    // 5×5 box smooth to find true focal regions rather than isolated high-frequency noise
    let mut smooth = vec![0.0f32; GW * GH];
    let mut max_s = 0.0f32;
    for gy in 2..(GH - 2) {
        for gx in 2..(GW - 2) {
            let mut acc = 0.0f32;
            for oy in -2isize..=2 {
                let row = (gy as isize + oy) as usize * GW;
                for ox in -2isize..=2 {
                    acc += sal[row + (gx as isize + ox) as usize];
                }
            }
            let v = acc / 25.0;
            smooth[gy * GW + gx] = v;
            if v > max_s {
                max_s = v;
            }
        }
    }

    if max_s <= 0.001 {
        return FocalPoint::default();
    }

    // Weighted centroid of the top saliency cluster (>= 78% of peak)
    let threshold = max_s * 0.78;
    let mut wx = 0.0f32;
    let mut wy = 0.0f32;
    let mut w_sum = 0.0f32;
    let mut ar = 0.0f32;
    let mut ag = 0.0f32;
    let mut ab = 0.0f32;

    for gy in 2..(GH - 2) {
        let ny = (gy as f32 + 0.5) / GH as f32;
        for gx in 2..(GW - 2) {
            let v = smooth[gy * GW + gx];
            if v >= threshold {
                let weight = (v - threshold + 0.01).powi(2);
                let nx = (gx as f32 + 0.5) / GW as f32;
                wx += nx * weight;
                wy += ny * weight;
                let (r, g, b) = rgb[gy * GW + gx];
                ar += r * weight;
                ag += g * weight;
                ab += b * weight;
                w_sum += weight;
            }
        }
    }

    if w_sum <= 0.0 {
        return FocalPoint::default();
    }

    // Lift the focal accent slightly so the subtle bloom glow reads cleanly on dark wallpapers
    let accent = (
        (ar / w_sum * 0.75 + 0.25).clamp(0.0, 1.0),
        (ag / w_sum * 0.75 + 0.25).clamp(0.0, 1.0),
        (ab / w_sum * 0.75 + 0.25).clamp(0.0, 1.0),
    );
    FocalPoint {
        x: (wx / w_sum).clamp(0.12, 0.88),
        y: (wy / w_sum).clamp(0.12, 0.88),
        accent,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_pixbuf(w: i32, h: i32, spot_x: i32, spot_y: i32, r: i32) -> Pixbuf {
        let mut buf = vec![20u8; (w * h * 3) as usize];
        for y in 0..h {
            for x in 0..w {
                let d2 = (x - spot_x).pow(2) + (y - spot_y).pow(2);
                if d2 <= r * r {
                    let i = ((y * w + x) * 3) as usize;
                    buf[i] = 255;
                    buf[i + 1] = 170;
                    buf[i + 2] = 60;
                }
            }
        }
        let bytes = glib::Bytes::from_owned(buf);
        Pixbuf::from_bytes(&bytes, gtk4::gdk_pixbuf::Colorspace::Rgb, false, 8, w, h, w * 3)
    }

    #[test]
    fn focal_point_tracks_salient_subject() {
        let top_left = detect_focal_point(&synthetic_pixbuf(160, 90, 36, 22, 12));
        assert!(top_left.x < 0.38 && top_left.y < 0.40, "expected top-left focus, got {top_left:?}");

        let bot_right = detect_focal_point(&synthetic_pixbuf(160, 90, 124, 68, 12));
        assert!(bot_right.x > 0.62 && bot_right.y > 0.60, "expected bottom-right focus, got {bot_right:?}");
    }
}
