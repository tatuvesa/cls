//! Full-screen smooth power transition overlays (Shutting down, Restarting, Restarting to BIOS,
//! Logging out, Suspending, Hibernating, Locking).
//!
//! Renders at display VSync via `add_tick_callback` using Cairo vector rings/icons + Hyprland
//! backdrop blur (`cls-power-transition` layer rule), with an optional `preview` mode that
//! plays the exact animation safely and fades back out without executing any system command.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use cls_config::{Config, NAMESPACE_PREFIX};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::style::ThemePalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    Poweroff,
    Reboot,
    RebootUefi,
    Logout,
    Suspend,
    Hibernate,
    Lock,
}

impl TransitionKind {
    pub fn parse(action: &str) -> Option<Self> {
        match action {
            "poweroff" | "shutdown" => Some(Self::Poweroff),
            "reboot" | "restart-system" => Some(Self::Reboot),
            "reboot-uefi" | "bios" | "uefi" => Some(Self::RebootUefi),
            "logout" | "log-out" => Some(Self::Logout),
            "suspend" | "sleep" => Some(Self::Suspend),
            "hibernate" => Some(Self::Hibernate),
            "lock" => Some(Self::Lock),
            _ => None,
        }
    }

    pub fn action_id(self) -> &'static str {
        match self {
            Self::Poweroff => "poweroff",
            Self::Reboot => "reboot",
            Self::RebootUefi => "reboot-uefi",
            Self::Logout => "logout",
            Self::Suspend => "suspend",
            Self::Hibernate => "hibernate",
            Self::Lock => "lock",
        }
    }

    fn headline(self) -> &'static str {
        match self {
            Self::Poweroff => "Shutting down",
            Self::Reboot => "Restarting",
            Self::RebootUefi => "Restarting to BIOS",
            Self::Logout => "Logging out",
            Self::Suspend => "Suspending",
            Self::Hibernate => "Hibernating",
            Self::Lock => "Locking",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Poweroff => "Closing session safely",
            Self::Reboot => "Preparing to restart",
            Self::RebootUefi => "Entering UEFI firmware setup",
            Self::Logout => "Returning to lockscreen",
            Self::Suspend => "Entering sleep mode",
            Self::Hibernate => "Saving session to disk",
            Self::Lock => "",
        }
    }

    fn duration_ms(self) -> u64 {
        match self {
            Self::Poweroff => 1050,
            Self::Reboot => 1000,
            Self::RebootUefi => 1050,
            Self::Logout => 820,
            Self::Suspend => 760,
            Self::Hibernate => 860,
            Self::Lock => 380,
        }
    }

    /// Actions where the compositor session stays alive afterward, so the overlay
    /// must tear down cleanly after the action fires.
    fn returns_to_session(self) -> bool {
        matches!(self, Self::Suspend | Self::Hibernate | Self::Lock)
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<ActiveTransition>>> = const { RefCell::new(None) };
}

struct ActiveTransition {
    windows: RefCell<Vec<gtk::Window>>,
    cancelled: Cell<bool>,
    committed: Cell<bool>,
}

impl ActiveTransition {
    fn destroy_all(&self) {
        for w in self.windows.borrow_mut().drain(..) {
            w.set_keyboard_mode(KeyboardMode::None);
            w.destroy();
        }
        crate::memory::trim_later();
    }
}

/// Run a session power action, playing its full-screen transition first unless
/// `power_menu.animations` is disabled or `theme.reduce_motion` is active.
pub fn run_with_transition(app: &gtk::Application, config: &Config, action: &str) {
    let Some(kind) = TransitionKind::parse(action) else {
        crate::services::power::run_session_action(action, &config.power);
        return;
    };
    if !config.power_menu.animations || config.theme.reduce_motion {
        crate::services::power::run_session_action(kind.action_id(), &config.power);
        return;
    }
    let power_cfg = config.power.clone();
    start(app, config, kind, false, move || {
        crate::services::power::run_session_action(kind.action_id(), &power_cfg);
    });
}

/// Safely preview a power transition animation without executing any power action.
pub fn preview(app: &gtk::Application, config: &Config, action: &str) {
    let kind = TransitionKind::parse(action).unwrap_or(TransitionKind::Poweroff);
    start(app, config, kind, true, || {});
}

fn start(
    app: &gtk::Application,
    config: &Config,
    kind: TransitionKind,
    is_preview: bool,
    on_commit: impl FnOnce() + 'static,
) {
    // Cancel any existing transition cleanly before starting a new one.
    ACTIVE.with(|slot| {
        if let Some(prev) = slot.borrow_mut().take() {
            prev.cancelled.set(true);
            prev.destroy_all();
        }
    });

    let Some(display) = gdk::Display::default() else {
        on_commit();
        return;
    };
    let monitors = display.monitors();
    if monitors.n_items() == 0 {
        on_commit();
        return;
    }

    let focused_name = cls_hypr::monitors()
        .ok()
        .and_then(|ms| ms.into_iter().find(|m| m.focused).map(|m| m.name))
        .unwrap_or_default();

    let palette = crate::style::active_palette();
    let font_family = config
        .theme
        .font_family
        .split(',')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Sans")
        .to_owned();
    let blur_enabled = config.hyprland.blur;
    let total_secs = kind.duration_ms() as f64 / 1000.0;
    let hold_secs = if is_preview { 0.24 } else { 0.0 };
    let fade_out_secs = if is_preview { 0.26 } else { 0.0 };
    let started = Instant::now();

    let state = Rc::new(ActiveTransition {
        windows: RefCell::new(Vec::new()),
        cancelled: Cell::new(false),
        committed: Cell::new(false),
    });
    ACTIVE.with(|slot| *slot.borrow_mut() = Some(state.clone()));

    let on_commit = Rc::new(RefCell::new(Some(Box::new(on_commit) as Box<dyn FnOnce()>)));
    let mut primary_canvas: Option<gtk::DrawingArea> = None;

    for i in 0..monitors.n_items() {
        let Some(mon) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue };
        let is_focused = focused_name.is_empty()
            || mon.connector().is_some_and(|c| c.as_str() == focused_name);

        let win = gtk::Window::builder()
            .application(app)
            .decorated(false)
            .resizable(false)
            .build();
        win.add_css_class("cls-power-transition");
        if !blur_enabled {
            win.add_css_class("no-blur");
        }
        win.init_layer_shell();
        win.set_layer(Layer::Overlay);
        win.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-power-transition")));
        win.set_monitor(Some(&mon));
        win.set_keyboard_mode(if is_focused { KeyboardMode::Exclusive } else { KeyboardMode::None });
        win.set_exclusive_zone(-1);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            win.set_anchor(edge, true);
        }

        let canvas = gtk::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .css_classes(["power-transition-canvas"])
            .build();

        let state_draw = state.clone();
        let font_draw = font_family.clone();
        canvas.set_draw_func(move |_, cr, w, h| {
            if state_draw.cancelled.get() {
                return;
            }
            let elapsed = started.elapsed().as_secs_f64();
            let p = (elapsed / total_secs).clamp(0.0, 1.0);
            let master_alpha = if is_preview && elapsed > total_secs + hold_secs {
                let f = ((elapsed - total_secs - hold_secs) / fade_out_secs).clamp(0.0, 1.0);
                1.0 - ease_in_cubic(f)
            } else {
                1.0
            };
            draw_frame(
                cr,
                f64::from(w),
                f64::from(h),
                kind,
                p,
                master_alpha,
                is_focused,
                is_preview,
                palette,
                &font_draw,
            );
        });

        win.set_child(Some(&canvas));

        // Esc cancels a preview (or cancels before commit).
        if is_focused {
            let keys = gtk::EventControllerKey::new();
            let st_esc = state.clone();
            keys.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape && (is_preview || !st_esc.committed.get()) {
                    st_esc.cancelled.set(true);
                    st_esc.destroy_all();
                    ACTIVE.with(|slot| {
                        slot.borrow_mut().take();
                    });
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            win.add_controller(keys);
        }

        win.present();
        if primary_canvas.is_none() || is_focused {
            primary_canvas = Some(canvas);
        }
        state.windows.borrow_mut().push(win);
    }

    if let Some(driver) = primary_canvas {
        let state_tick = state.clone();
        let on_commit_tick = on_commit.clone();
        driver.add_tick_callback(move |_, _| {
            if state_tick.cancelled.get() {
                return glib::ControlFlow::Break;
            }
            let elapsed = started.elapsed().as_secs_f64();
            for win in state_tick.windows.borrow().iter() {
                if let Some(child) = win.child() {
                    child.queue_draw();
                }
            }

            if elapsed >= total_secs && !state_tick.committed.replace(true) {
                if let Some(cb) = on_commit_tick.borrow_mut().take() {
                    cb();
                }
                if !is_preview {
                    if kind.returns_to_session() {
                        // Keep the overlay briefly while lock/suspend engages so there's zero flash,
                        // then tear it down cleanly so waking/unlocking returns straight to desktop.
                        let cleanup_ms = match kind {
                            TransitionKind::Lock => 350,
                            TransitionKind::Suspend | TransitionKind::Hibernate => 1200,
                            _ => 500,
                        };
                        let st_clean = state_tick.clone();
                        glib::timeout_add_local_once(Duration::from_millis(cleanup_ms), move || {
                            st_clean.destroy_all();
                            ACTIVE.with(|slot| {
                                if slot.borrow().as_ref().is_some_and(|cur| Rc::ptr_eq(cur, &st_clean)) {
                                    slot.borrow_mut().take();
                                }
                            });
                        });
                    }
                    return glib::ControlFlow::Break;
                }
            }

            if is_preview && elapsed >= total_secs + hold_secs + fade_out_secs {
                state_tick.destroy_all();
                ACTIVE.with(|slot| {
                    if slot.borrow().as_ref().is_some_and(|cur| Rc::ptr_eq(cur, &state_tick)) {
                        slot.borrow_mut().take();
                    }
                });
                return glib::ControlFlow::Break;
            }

            glib::ControlFlow::Continue
        });
    }
}

fn ease_out_cubic(t: f64) -> f64 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_in_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

fn ease_in_out_sine(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    0.5 * (1.0 - (PI * t).cos())
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[allow(clippy::too_many_arguments)]
fn draw_frame(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    kind: TransitionKind,
    p: f64,
    master_alpha: f64,
    show_center: bool,
    is_preview: bool,
    pal: ThemePalette,
    font_family: &str,
) {
    cr.set_operator(cairo::Operator::Source);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
    let _ = cr.paint();
    cr.set_operator(cairo::Operator::Over);

    let cx = w * 0.5;
    let cy = h * 0.5;
    let max_r = (cx * cx + cy * cy).sqrt();
    let (pr, pg, pb) = pal.primary;
    let (fr, fg, fb) = pal.fg;
    let (mr, mg, mb) = pal.muted;

    // 1. Backdrop veil choreography tailored to each action.
    match kind {
        TransitionKind::Logout | TransitionKind::Lock => {
            // Smooth frosted blur-in veil (matches cls-greeter / lockscreen tone seamlessly).
            let veil_t = ease_out_cubic(smoothstep(0.0, 0.65, p));
            let finish_dim = if kind == TransitionKind::Logout {
                smoothstep(0.65, 1.0, p) * 0.32
            } else {
                smoothstep(0.65, 1.0, p) * 0.18
            };
            let alpha = (0.62 * veil_t + finish_dim).clamp(0.0, 0.96) * master_alpha;

            // Expanding soft frosted bloom from center so the blur feels like it washes across screen.
            let bloom_r = (max_r * 1.15 * ease_out_cubic(smoothstep(0.0, 0.55, p))).max(2.0);
            let grad = cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, bloom_r);
            grad.add_color_stop_rgba(0.0, 0.04, 0.05, 0.07, alpha);
            grad.add_color_stop_rgba(0.75, 0.03, 0.04, 0.06, alpha * 0.94);
            grad.add_color_stop_rgba(1.0, 0.02, 0.02, 0.03, alpha * smoothstep(0.20, 0.60, p));
            let _ = cr.set_source(&grad);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();
        }
        _ => {
            // Waterdrop + frosted blur swell, then smooth extinguish to pure #000000 OLED black.
            let blur_veil = ease_out_cubic(smoothstep(0.0, 0.42, p)) * 0.62;
            let blackout = ease_in_out_sine(smoothstep(0.68, 0.98, p));
            let alpha = (blur_veil + (1.0 - blur_veil) * blackout).clamp(0.0, 1.0) * master_alpha;

            // Radial droplet darkening: spreads smoothly from center before solidifying to #000000.
            let spread_r = (max_r * 1.18 * ease_out_cubic(smoothstep(0.0, 0.50, p))).max(2.0);
            let grad = cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, spread_r);
            let tint = (1.0 - blackout) * 0.035;
            grad.add_color_stop_rgba(0.0, pr * tint, pg * tint, pb * tint, alpha);
            grad.add_color_stop_rgba(0.72, 0.0, 0.0, 0.0, alpha * (0.92 + 0.08 * blackout));
            grad.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, (alpha * smoothstep(0.12, 0.58, p)).max(blackout * master_alpha));
            let _ = cr.set_source(&grad);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();
        }
    }

    // 2. Waterdrop ripple rings (primary wave + trailing harmonic ripples).
    let ripple_fade_out = 1.0 - smoothstep(0.70, 0.96, p);
    if ripple_fade_out > 0.005 {
        let rings: &[(f64, f64, f64)] = match kind {
            TransitionKind::Logout | TransitionKind::Lock => &[(0.0, 0.72, 1.8), (0.14, 0.85, 1.1)],
            TransitionKind::RebootUefi => &[(0.0, 0.70, 2.0), (0.12, 0.84, 1.3)],
            _ => &[(0.0, 0.68, 2.4), (0.11, 0.80, 1.6), (0.23, 0.92, 1.0)],
        };
        for &(start_t, end_t, base_width) in rings {
            if p < start_t || p > end_t {
                continue;
            }
            let rt = ((p - start_t) / (end_t - start_t)).clamp(0.0, 1.0);
            let eased = ease_out_cubic(rt);
            let radius = 26.0 + max_r * 0.82 * eased;
            let ring_alpha = (1.0 - rt).powf(1.55) * 0.48 * ripple_fade_out * master_alpha;
            if ring_alpha <= 0.003 {
                continue;
            }

            // Soft outer glow halo around the waterdrop wave
            cr.arc(cx, cy, radius, 0.0, 2.0 * PI);
            cr.set_source_rgba(pr, pg, pb, ring_alpha * 0.30);
            cr.set_line_width(base_width * 4.5 * (1.0 - 0.35 * rt));
            let _ = cr.stroke();

            // Crisp specular droplet crest
            cr.arc(cx, cy, radius, 0.0, 2.0 * PI);
            cr.set_source_rgba(
                (pr * 0.75 + 0.25).min(1.0),
                (pg * 0.75 + 0.25).min(1.0),
                (pb * 0.75 + 0.25).min(1.0),
                ring_alpha,
            );
            cr.set_line_width(base_width * (1.0 - 0.3 * rt));
            let _ = cr.stroke();
        }
    }

    if !show_center {
        return;
    }

    // 3. Center icon + headline + subtitle choreography.
    let content_in = ease_out_cubic(smoothstep(0.10, 0.36, p));
    let content_out = if matches!(kind, TransitionKind::Logout | TransitionKind::Lock) {
        1.0 - smoothstep(0.84, 1.0, p) * 0.45
    } else {
        1.0 - smoothstep(0.68, 0.92, p)
    };
    let content_alpha = (content_in * content_out * master_alpha).clamp(0.0, 1.0);
    if content_alpha <= 0.005 {
        return;
    }

    let lift_y = (1.0 - content_in) * 14.0;
    let icon_cy = cy - 28.0 + lift_y;

    // Subtle radial accent glow behind emblem
    let halo = cairo::RadialGradient::new(cx, icon_cy, 4.0, cx, icon_cy, 74.0);
    halo.add_color_stop_rgba(0.0, pr, pg, pb, 0.22 * content_alpha);
    halo.add_color_stop_rgba(1.0, pr, pg, pb, 0.0);
    let _ = cr.set_source(&halo);
    cr.arc(cx, icon_cy, 74.0, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Draw action-specific crisp geometric emblem
    draw_emblem(cr, cx, icon_cy, kind, p, content_alpha, pal);

    // Headline text
    cr.select_font_face(font_family, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(24.0);
    let headline = kind.headline();
    if let Ok(ext) = cr.text_extents(headline) {
        cr.set_source_rgba(fr, fg, fb, content_alpha);
        cr.move_to(cx - ext.width() * 0.5 - ext.x_bearing(), cy + 36.0 + lift_y);
        let _ = cr.show_text(headline);
    }

    // Subtitle text
    let sub = if is_preview {
        format!("{}  ·  Preview (Esc to close)", kind.subtitle())
    } else {
        kind.subtitle().to_owned()
    };
    if !sub.is_empty() {
        cr.select_font_face(font_family, cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        cr.set_font_size(13.5);
        if let Ok(ext) = cr.text_extents(&sub) {
            cr.set_source_rgba(mr, mg, mb, content_alpha * 0.85);
            cr.move_to(cx - ext.width() * 0.5 - ext.x_bearing(), cy + 62.0 + lift_y);
            let _ = cr.show_text(&sub);
        }
    }
}

fn draw_emblem(
    cr: &cairo::Context,
    cx: f64,
    cy: f64,
    kind: TransitionKind,
    p: f64,
    alpha: f64,
    pal: ThemePalette,
) {
    let (pr, pg, pb) = pal.primary;
    let r = 24.0;
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);

    match kind {
        TransitionKind::Poweroff => {
            // Classic power symbol (open circle + top stem)
            cr.set_source_rgba(pr, pg, pb, alpha);
            cr.set_line_width(3.4);
            cr.arc(cx, cy, r, -PI * 0.28, PI * 1.28);
            let _ = cr.stroke();
            cr.move_to(cx, cy - r - 3.0);
            cr.line_to(cx, cy - 3.0);
            let _ = cr.stroke();
        }
        TransitionKind::Reboot => {
            // Smoothly rotating circular refresh arc
            let rot = p * PI * 2.2;
            let _ = cr.save();
            cr.translate(cx, cy);
            cr.rotate(rot);
            cr.set_source_rgba(pr, pg, pb, alpha);
            cr.set_line_width(3.4);
            cr.arc(0.0, 0.0, r, -PI * 0.75, PI * 0.85);
            let _ = cr.stroke();
            // Arrowhead at the leading tip
            let tip_a = PI * 0.85;
            let tx = r * tip_a.cos();
            let ty = r * tip_a.sin();
            cr.move_to(tx + 7.5, ty - 2.0);
            cr.line_to(tx, ty);
            cr.line_to(tx + 2.5, ty + 7.5);
            let _ = cr.stroke();
            let _ = cr.restore();
        }
        TransitionKind::RebootUefi => {
            // Precision UEFI/BIOS corner brackets + horizontal scan beam
            let s = 22.0;
            let c = 8.0;
            cr.set_source_rgba(pr, pg, pb, alpha);
            cr.set_line_width(3.0);
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                cr.move_to(cx + sx * s, cy + sy * (s - c));
                cr.line_to(cx + sx * s, cy + sy * s);
                cr.line_to(cx + sx * (s - c), cy + sy * s);
                let _ = cr.stroke();
            }
            // Inner chip square + animated scan line
            cr.set_line_width(2.2);
            cr.rectangle(cx - 9.0, cy - 9.0, 18.0, 18.0);
            let _ = cr.stroke();
            let scan_y = cy - 14.0 + 28.0 * ease_in_out_sine((p * 1.4).min(1.0));
            cr.set_source_rgba(pr, pg, pb, alpha * 0.65);
            cr.set_line_width(2.0);
            cr.move_to(cx - 16.0, scan_y);
            cr.line_to(cx + 16.0, scan_y);
            let _ = cr.stroke();
        }
        TransitionKind::Logout => {
            // Clean exit frame + rightward gliding arrow
            let slide = ease_out_cubic(p) * 5.0;
            cr.set_source_rgba(pr, pg, pb, alpha);
            cr.set_line_width(3.2);
            cr.move_to(cx + 2.0, cy - 18.0);
            cr.line_to(cx - 16.0, cy - 18.0);
            cr.line_to(cx - 16.0, cy + 18.0);
            cr.line_to(cx + 2.0, cy + 18.0);
            let _ = cr.stroke();
            cr.move_to(cx - 4.0 + slide, cy);
            cr.line_to(cx + 18.0 + slide, cy);
            let _ = cr.stroke();
            cr.move_to(cx + 11.0 + slide, cy - 7.5);
            cr.line_to(cx + 18.0 + slide, cy);
            cr.line_to(cx + 11.0 + slide, cy + 7.5);
            let _ = cr.stroke();
        }
        TransitionKind::Suspend | TransitionKind::Hibernate => {
            // Calm crescent moon with gentle breathing scale
            let _ = cr.save();
            cr.translate(cx, cy);
            let s = 0.94 + 0.08 * ease_in_out_sine(p);
            cr.scale(s, s);
            cr.set_source_rgba(pr, pg, pb, alpha);
            cr.set_line_width(3.2);
            cr.arc(0.0, 0.0, r * 0.88, -PI * 0.35, PI * 1.15);
            let _ = cr.stroke();
            cr.arc(7.0, -5.0, r * 0.66, PI * 0.05, PI * 0.95);
            let _ = cr.stroke();
            let _ = cr.restore();
        }
        TransitionKind::Lock => {
            // Clean padlock glyph
            cr.set_source_rgba(pr, pg, pb, alpha);
            cr.set_line_width(3.2);
            cr.arc(cx, cy - 7.0, 10.0, PI, 2.0 * PI);
            let _ = cr.stroke();
            cr.move_to(cx - 10.0, cy - 7.0);
            cr.line_to(cx - 10.0, cy + 1.0);
            cr.move_to(cx + 10.0, cy - 7.0);
            cr.line_to(cx + 10.0, cy + 1.0);
            let _ = cr.stroke();
            cr.rectangle(cx - 15.0, cy + 1.0, 30.0, 21.0);
            let _ = cr.stroke();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_power_transition_action() {
        assert_eq!(TransitionKind::parse("poweroff"), Some(TransitionKind::Poweroff));
        assert_eq!(TransitionKind::parse("reboot"), Some(TransitionKind::Reboot));
        assert_eq!(TransitionKind::parse("reboot-uefi"), Some(TransitionKind::RebootUefi));
        assert_eq!(TransitionKind::parse("logout"), Some(TransitionKind::Logout));
        assert_eq!(TransitionKind::parse("suspend"), Some(TransitionKind::Suspend));
        assert_eq!(TransitionKind::parse("hibernate"), Some(TransitionKind::Hibernate));
        assert_eq!(TransitionKind::parse("lock"), Some(TransitionKind::Lock));
        assert_eq!(TransitionKind::Poweroff.headline(), "Shutting down");
        assert_eq!(TransitionKind::Reboot.headline(), "Restarting");
        assert_eq!(TransitionKind::RebootUefi.headline(), "Restarting to BIOS");
        assert_eq!(TransitionKind::Logout.headline(), "Logging out");
        assert!(TransitionKind::Suspend.returns_to_session());
        assert!(TransitionKind::Lock.returns_to_session());
        assert!(!TransitionKind::Poweroff.returns_to_session());
    }
}
