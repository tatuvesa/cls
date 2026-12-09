//! Interactive screenshot capture (`cls screenshot [region|full]`):
//! 1. Captures a region (`slurp` + `grim`) or full screen (`grim`) into memory.
//! 2. Immediately copies the PNG to the Wayland clipboard (`wl-copy` + GTK4 clipboard so
//!    CLS's `keep_on_close` clipboard daemon also retains it even without `wl-clipboard`).
//! 3. Shows a blurred CLS preview popup letting the user Save, Save As…, or Discard
//!    (without cluttering `~/Pictures/Screenshots` unless they choose to save).

use std::cell::Cell;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cls_config::{Config, NAMESPACE_PREFIX};
use gtk4 as gtk;
use gtk4::{gdk, gio, glib};
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    Region,
    Full,
}

pub fn run(mode: CaptureMode, config: Config) -> Result<()> {
    let png = match capture_png(mode)? {
        Some(bytes) => bytes,
        None => return Ok(()), // User cancelled slurp with Escape.
    };

    // Copy via wl-copy right away if installed so clipboard survives even without CLS running.
    let copied_wl = copy_via_wl_copy(&png);

    let effective = effective_theme_config(&config);
    let png = Rc::new(png);

    let app = gtk::Application::builder()
        .application_id("dev.cls.Screenshot")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_activate(move |app| {
        let providers = crate::style::Providers::install();
        providers.load(&effective, "");

        let bytes = glib::Bytes::from(png.as_slice());
        let texture = match gdk::Texture::from_bytes(&bytes) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cls screenshot: failed to decode captured PNG: {e}");
                app.quit();
                return;
            }
        };

        // Also put the PNG onto GTK's Wayland clipboard (when wl-copy isn't installed, CLS's
        // clipboard daemon captures it immediately and retains it via keep_on_close).
        if !copied_wl {
            if let Some(display) = gdk::Display::default() {
                let provider = gdk::ContentProvider::for_bytes("image/png", &bytes);
                let _ = display.clipboard().set_content(Some(&provider));
            }
        }

        build_preview_window(app, &texture, &png);
    });

    app.run_with_args::<&str>(&[]);
    Ok(())
}

fn capture_png(mode: CaptureMode) -> Result<Option<Vec<u8>>> {
    let geom = if mode == CaptureMode::Region {
        let out = Command::new("slurp")
            .output()
            .context("running `slurp` (install `slurp` for region screenshots)")?;
        if !out.status.success() {
            return Ok(None);
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if s.is_empty() {
            return Ok(None);
        }
        Some(s)
    } else {
        None
    };

    let mut cmd = Command::new("grim");
    if let Some(g) = geom {
        cmd.args(["-g", &g]);
    }
    cmd.arg("-");
    let out = cmd.output().context("running `grim` (install `grim` for screenshots)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("grim failed: {}", err.trim());
    }
    if out.stdout.is_empty() {
        bail!("grim returned an empty image");
    }
    Ok(Some(out.stdout))
}

fn copy_via_wl_copy(png: &[u8]) -> bool {
    let Ok(mut child) = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(png).is_err() {
            return false;
        }
    }
    // wl-copy forks a background helper to serve the selection and exits immediately.
    child.wait().is_ok_and(|s| s.success())
}

fn effective_theme_config(config: &Config) -> Config {
    let mut out = config.clone();
    if config.matugen.enabled {
        if let Some(cached) = cls_config::ThemeColors::load_cached() {
            out.theme.use_colors(&cached);
        }
    }
    out
}

fn default_screenshot_path() -> PathBuf {
    let pictures = std::env::var_os("XDG_PICTURES_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| cls_config::home_dir().join("Pictures"));
    let dir = pictures.join("Screenshots");
    let stamp = glib::DateTime::now_local()
        .ok()
        .and_then(|dt| dt.format("%Y-%m-%d_%H-%M-%S").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "screenshot".into());
    dir.join(format!("{stamp}.png"))
}

fn build_preview_window(app: &gtk::Application, texture: &gdk::Texture, png: &Rc<Vec<u8>>) {
    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .decorated(false)
        .resizable(false)
        .build();
    win.add_css_class("cls-screenshot");
    win.init_layer_shell();
    win.set_layer(Layer::Overlay);
    win.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-screenshot")));
    win.set_keyboard_mode(KeyboardMode::OnDemand);
    win.set_exclusive_zone(0);
    win.set_anchor(Edge::Top, true);
    win.set_anchor(Edge::Right, true);
    win.set_margin(Edge::Top, 16);
    win.set_margin(Edge::Right, 16);

    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .css_classes(["screenshot-card"])
        .width_request(336)
        .build();

    let close_btn = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .css_classes(["flyout-icon-btn"])
        .valign(gtk::Align::Center)
        .tooltip_text("Dismiss (stays in clipboard)")
        .build();
    {
        let app = app.clone();
        close_btn.connect_clicked(move |_| app.quit());
    }

    let dims = format!("{} × {} · Copied to clipboard", texture.width(), texture.height());
    let (header, _, _, subtitle) = crate::flyout::header(
        "camera-photo-symbolic",
        "Screenshot ready",
        Some(&dims),
        Some(close_btn.upcast_ref()),
    );
    card.append(&header);

    // Proportional thumbnail preview drawn into a fixed-size DrawingArea so the
    // non-resizable layer window never expands to the full capture resolution.
    let (tw, th) = fit_dimensions(texture.width(), texture.height(), 308, 180);
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(png.as_slice()));
    let thumb_pixbuf = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        (tw * 2).max(1),
        (th * 2).max(1),
        true,
        gio::Cancellable::NONE,
    )
    .ok();
    let preview = gtk::DrawingArea::builder()
        .content_width(tw)
        .content_height(th)
        .halign(gtk::Align::Center)
        .css_classes(["screenshot-thumb"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    preview.set_draw_func(move |_, cr, w, h| {
        if let Some(ref pb) = thumb_pixbuf {
            let pw = pb.width().max(1) as f64;
            let ph = pb.height().max(1) as f64;
            let sx = (w as f64) / pw;
            let sy = (h as f64) / ph;
            let scale = sx.min(sy);
            let ox = ((w as f64) - pw * scale) * 0.5;
            let oy = ((h as f64) - ph * scale) * 0.5;
            cr.translate(ox, oy);
            cr.scale(scale, scale);
            cr.set_source_pixbuf(pb, 0.0, 0.0);
            let _ = cr.paint();
        }
    });
    card.append(&preview);

    // Actions: Save | Save As… | Discard
    let actions = gtk::Box::builder().spacing(8).homogeneous(false).build();

    let save_content = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
    save_content.append(&gtk::Image::builder().icon_name("document-save-symbolic").pixel_size(14).build());
    save_content.append(&gtk::Label::new(Some("Save")));
    let save_btn = gtk::Button::builder()
        .child(&save_content)
        .css_classes(["flyout-tab", "active"])
        .hexpand(true)
        .build();

    let save_as_btn = gtk::Button::builder()
        .label("Save As…")
        .css_classes(["flyout-tab"])
        .build();

    let discard_btn = gtk::Button::builder()
        .label("Discard")
        .css_classes(["flyout-tab"])
        .build();

    actions.append(&save_btn);
    actions.append(&save_as_btn);
    actions.append(&discard_btn);
    card.append(&actions);

    let stage = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    stage.set_margin_top(6);
    stage.set_margin_bottom(6);
    stage.set_margin_start(6);
    stage.set_margin_end(6);
    stage.append(&card);
    win.set_child(Some(&stage));

    let paused = Rc::new(Cell::new(false));
    let ticks_left = Rc::new(Cell::new(10u32));

    // Pause auto-dismiss while hovering over the toast.
    let motion = gtk::EventControllerMotion::new();
    {
        let paused = paused.clone();
        motion.connect_enter(move |_, _, _| paused.set(true));
    }
    {
        let paused = paused.clone();
        let ticks_left = ticks_left.clone();
        motion.connect_leave(move |_| {
            paused.set(false);
            if ticks_left.get() < 4 {
                ticks_left.set(4);
            }
        });
    }
    card.add_controller(motion);

    // Save to ~/Pictures/Screenshots/YYYY-MM-DD_HH-MM-SS.png
    {
        let png = png.clone();
        let subtitle = subtitle.clone();
        let save_as_btn = save_as_btn.clone();
        let app = app.clone();
        let paused = paused.clone();
        save_btn.connect_clicked(move |btn| {
            paused.set(true);
            let path = default_screenshot_path();
            if let Some(parent) = path.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    subtitle.set_text(&format!("Save failed: {e}"));
                    paused.set(false);
                    return;
                }
            }
            match std::fs::write(&path, png.as_slice()) {
                Ok(()) => {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("saved");
                    subtitle.set_text(&format!("Saved ~/Pictures/Screenshots/{name}"));
                    btn.set_sensitive(false);
                    save_as_btn.set_sensitive(false);
                    let app2 = app.clone();
                    glib::timeout_add_local_once(Duration::from_millis(850), move || app2.quit());
                }
                Err(e) => {
                    subtitle.set_text(&format!("Save failed: {e}"));
                    paused.set(false);
                }
            }
        });
    }

    // Save As… via native GTK4 FileDialog
    {
        let png = png.clone();
        let subtitle = subtitle.clone();
        let win_ref = win.clone();
        let app = app.clone();
        let paused = paused.clone();
        save_as_btn.connect_clicked(move |_| {
            paused.set(true);
            let path = default_screenshot_path();
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let dialog = gtk::FileDialog::builder().title("Save Screenshot").build();
            if let Some(parent) = path.parent() {
                dialog.set_initial_folder(Some(&gio::File::for_path(parent)));
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                dialog.set_initial_name(Some(name));
            }
            let png = png.clone();
            let subtitle = subtitle.clone();
            let app = app.clone();
            let paused = paused.clone();
            dialog.save(Some(&win_ref), gio::Cancellable::NONE, move |res| {
                match res {
                    Ok(file) => {
                        if let Some(dest) = file.path() {
                            match std::fs::write(&dest, png.as_slice()) {
                                Ok(()) => {
                                    subtitle.set_text(&format!("Saved {}", dest.display()));
                                    let app2 = app.clone();
                                    glib::timeout_add_local_once(Duration::from_millis(750), move || app2.quit());
                                    return;
                                }
                                Err(e) => subtitle.set_text(&format!("Save failed: {e}")),
                            }
                        }
                    }
                    Err(_) => {}
                }
                paused.set(false);
            });
        });
    }

    // Discard (keeps clipboard intact)
    {
        let app = app.clone();
        discard_btn.connect_clicked(move |_| app.quit());
    }

    // Esc closes
    let keys = gtk::EventControllerKey::new();
    {
        let app = app.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                app.quit();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(keys);

    // Auto-dismiss after 10 seconds when not hovered / saving.
    {
        let app = app.clone();
        let paused = paused.clone();
        let ticks_left = ticks_left.clone();
        glib::timeout_add_seconds_local(1, move || {
            if !paused.get() {
                let left = ticks_left.get().saturating_sub(1);
                ticks_left.set(left);
                if left == 0 {
                    app.quit();
                    return glib::ControlFlow::Break;
                }
            }
            glib::ControlFlow::Continue
        });
    }

    win.present();
}

fn fit_dimensions(w: i32, h: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    if w <= 0 || h <= 0 {
        return (max_w, max_h);
    }
    let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h)).min(1.0);
    (((f64::from(w) * scale).round() as i32).max(64), ((f64::from(h) * scale).round() as i32).max(48))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_dimensions_preserve_aspect() {
        assert_eq!(fit_dimensions(1920, 1080, 308, 180), (308, 173));
        assert_eq!(fit_dimensions(600, 1200, 308, 180), (90, 180));
        assert_eq!(fit_dimensions(200, 100, 308, 180), (200, 100));
    }
}
