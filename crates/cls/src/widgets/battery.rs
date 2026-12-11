//! Battery charge and time left (UPower). Left-click opens the Battery & Laptop Power
//! flyout with an animated battery visual (smooth wave on battery, rising energy bubbles
//! & pulsing bolt while charging, expressive sad face when low), live wattage/health/cycles,
//! power profile selector, battery conservation mode, and keyboard backlight controls.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{cairo, gio, glib};
use gtk4::prelude::*;

use crate::services::battery::{self, Charge};
use crate::services::laptop;
use crate::services::power::{self, PowerState};

use super::{BarContext, Widget};

pub struct Battery {
    button: gtk::Button,
}

impl Battery {
    pub fn new(ctx: &BarContext) -> Self {
        let content = gtk::Box::builder()
            .orientation(ctx.orientation())
            .spacing(4)
            .build();
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::new(None);
        content.append(&image);
        content.append(&label);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "battery"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();

        let options = ctx.config.widgets.battery.clone();
        let low_warn = options.warning;
        {
            let flyout = Rc::downgrade(ctx.flyout);
            let osd = Rc::downgrade(ctx.osd);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            button.connect_clicked(move |btn| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle_anchored("battery", &monitor, edge, section, Some(btn.upcast_ref()), |_| {
                    build_flyout(osd.clone(), low_warn)
                });
            });
        }

        let vertical = ctx.vertical;
        label.set_visible(options.show_percentage);
        let weak = button.downgrade();
        battery::get().subscribe(move |b| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(b.present);
            if !b.present {
                return true;
            }
            let names = b.icon_names();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            image.set_from_gicon(&gio::ThemedIcon::from_names(&names));
            label.set_label(&format!("{:.0}{}", b.percent, if vertical { "" } else { "%" }));
            button.set_tooltip_text(Some(&format!("{}\nClick: power details", b.describe())));
            let discharging = matches!(b.charge, Charge::Discharging | Charge::Empty);
            let critical = discharging && b.percent <= f64::from(options.critical);
            let warning = discharging && !critical && b.percent <= f64::from(options.warning);
            for (class, on) in [("charging", b.charge == Charge::Charging), ("warning", warning), ("critical", critical)] {
                if on {
                    button.add_css_class(class);
                } else {
                    button.remove_css_class("charging");
                    if class != "charging" {
                        button.remove_css_class(class);
                    }
                }
            }
            true
        });
        Self { button }
    }
}

impl Widget for Battery {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

pub fn open_flyout(
    flyout: &Rc<crate::flyout::FlyoutHost>,
    osd: std::rc::Weak<crate::osd::Osd>,
    monitor: &str,
    edge: cls_config::Edge,
) {
    flyout.toggle("battery", monitor, edge, crate::flyout::FlyoutAlign::End, |_| build_flyout(osd, 20));
}

#[derive(Clone, Copy)]
struct AnimState {
    percent: f64,
    charge: Charge,
    warning_pct: f64,
    phase: f64,
}

fn build_flyout(osd: std::rc::Weak<crate::osd::Osd>, warning_pct: u32) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(340)
        .css_classes(["flyout-battery"])
        .build();

    let (header, header_icon, title, status) =
        crate::flyout::header("battery-good-symbolic", "Battery", Some("Checking…"), None);
    root.append(&header);

    // ---- Animated Battery Hero Card ----
    let charge_card = crate::flyout::card();
    let anim = Rc::new(RefCell::new(AnimState {
        percent: 50.0,
        charge: Charge::Unknown,
        warning_pct: f64::from(warning_pct),
        phase: 0.0,
    }));

    let canvas = gtk::DrawingArea::builder()
        .content_height(98)
        .hexpand(true)
        .build();
    {
        let anim = anim.clone();
        canvas.set_draw_func(move |area, cr, w, h| {
            let st = *anim.borrow();
            let color = area.color();
            draw_battery_hero(cr, f64::from(w), f64::from(h), st, (color.red(), color.green(), color.blue()));
        });
    }
    charge_card.append(&canvas);

    // Live laptop telemetry chips (wattage, health %, cycle count, Fn-lock)
    let stats_row = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
    let refresh_stats = {
        let stats_row = stats_row.clone();
        move |charge: Charge| {
            while let Some(c) = stats_row.first_child() {
                stats_row.remove(&c);
            }
            let tel = laptop::battery_telemetry();
            if let Some(w) = tel.watts {
                let sign = if charge == Charge::Charging { "+" } else { "" };
                stats_row.append(&stat_pill(&format!("{sign}{w:.1} W")));
            }
            if let Some(h) = tel.health_percent {
                stats_row.append(&stat_pill(&format!("{h}% health")));
            }
            if let Some(cycles) = tel.cycle_count {
                stats_row.append(&stat_pill(&format!("{cycles} cyc")));
            }
            if let Some(fnl) = laptop::fn_lock() {
                stats_row.append(&stat_pill(if fnl { "Fn on" } else { "Fn off" }));
            }
            stats_row.set_visible(stats_row.first_child().is_some());
        }
    };
    charge_card.append(&stats_row);
    root.append(&charge_card);

    // 30 FPS animation tick — stops automatically once the flyout closes/unmaps.
    let anim_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let anim = anim.clone();
        let canvas_w = canvas.downgrade();
        let timer_slot = anim_timer.clone();
        canvas.connect_map(move |_| {
            if timer_slot.borrow().is_some() {
                return;
            }
            let anim = anim.clone();
            let canvas_w = canvas_w.clone();
            let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                let Some(area) = canvas_w.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if !area.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                anim.borrow_mut().phase += 0.085;
                area.queue_draw();
                glib::ControlFlow::Continue
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = anim_timer.clone();
        canvas.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    let weak = root.downgrade();
    let anim_sub = anim.clone();
    let canvas_sub = canvas.downgrade();
    battery::get().subscribe(move |b| {
        if weak.upgrade().is_none() {
            return false;
        }
        let names = b.icon_names();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        header_icon.set_from_gicon(&gio::ThemedIcon::from_names(&names));
        title.set_text(&format!("Battery {:.0}%", b.percent));
        status.set_text(&b.describe());
        status.set_visible(true);
        {
            let mut st = anim_sub.borrow_mut();
            st.percent = b.percent;
            st.charge = b.charge;
        }
        if let Some(area) = canvas_sub.upgrade() {
            area.queue_draw();
        }
        refresh_stats(b.charge);
        true
    });

    // ---- Power Profile Card ----
    let prof_card = crate::flyout::card();
    let prof_title = gtk::Label::builder().label("Power profile").css_classes(["flyout-section"]).xalign(0.0).build();
    let prof_box = gtk::Box::builder().spacing(6).build();
    prof_card.append(&prof_title);
    prof_card.append(&prof_box);
    root.append(&prof_card);

    let weak = root.downgrade();
    let osd_prof = osd.clone();
    power::get().subscribe(move |p| {
        if weak.upgrade().is_none() {
            return false;
        }
        prof_card.set_visible(p.available && !p.profiles.is_empty());
        while let Some(c) = prof_box.first_child() {
            prof_box.remove(&c);
        }
        for prof in &p.profiles {
            let active = prof == &p.active_profile;
            let btn = gtk::Button::builder()
                .label(PowerState::label(prof))
                .hexpand(true)
                .css_classes(if active { vec!["flyout-tab", "active"] } else { vec!["flyout-tab"] })
                .build();
            let prof_name = prof.clone();
            let osd = osd_prof.clone();
            btn.connect_clicked(move |_| {
                if power::get().set_profile(&prof_name)
                    && let Some(o) = osd.upgrade()
                {
                    o.show_power_profile(&prof_name);
                }
            });
            prof_box.append(&btn);
        }
        true
    });

    // ---- Laptop Hardware Controls Card (Charge limit + Keyboard backlight) ----
    let limit = laptop::charge_limit();
    let kbd = laptop::kbd_backlight();
    if limit.is_some() || kbd.is_some() {
        let laptop_card = crate::flyout::card();
        let section = gtk::Label::builder()
            .label("Laptop controls")
            .css_classes(["flyout-section"])
            .xalign(0.0)
            .build();
        laptop_card.append(&section);

        if let Some(lim) = limit {
            let row = gtk::Box::builder().spacing(10).valign(gtk::Align::Center).build();
            let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(1).hexpand(true).build();
            col.append(&gtk::Label::builder().label(lim.label).xalign(0.0).build());
            col.append(
                &gtk::Label::builder()
                    .label(lim.detail)
                    .css_classes(["flyout-muted"])
                    .xalign(0.0)
                    .wrap(true)
                    .build(),
            );
            let sw = gtk::Switch::builder().active(lim.active).valign(gtk::Align::Center).build();
            let syncing = Rc::new(Cell::new(false));
            let kind = lim.kind;
            let osd_lim = osd.clone();
            let label_str = lim.label;
            let syncing_cb = syncing.clone();
            sw.connect_active_notify(move |s| {
                if syncing_cb.get() {
                    return;
                }
                let want = s.is_active();
                s.set_sensitive(false);
                let s_weak = s.downgrade();
                let sync2 = syncing_cb.clone();
                let osd2 = osd_lim.clone();
                laptop::set_charge_limit(kind.clone(), want, move |res| {
                    if let Some(sw) = s_weak.upgrade() {
                        sw.set_sensitive(true);
                        match res {
                            Ok(applied) => {
                                if let Some(o) = osd2.upgrade() {
                                    o.show_status(
                                        "battery-good-symbolic",
                                        label_str,
                                        if applied { "Enabled" } else { "Disabled" },
                                    );
                                }
                            }
                            Err(_) => {
                                sync2.set(true);
                                sw.set_active(!want);
                                sync2.set(false);
                            }
                        }
                    }
                });
            });
            row.append(&col);
            row.append(&sw);
            laptop_card.append(&row);
        }

        if let Some(kb) = kbd {
            let kbd_row = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
            kbd_row.append(&gtk::Image::builder().icon_name("keyboard-brightness-symbolic").pixel_size(16).build());
            kbd_row.append(&gtk::Label::builder().label("Keyboard backlight").xalign(0.0).hexpand(true).build());

            let steps_box = gtk::Box::builder().spacing(4).build();
            let buttons: Rc<RefCell<Vec<(i32, gtk::Button)>>> = Rc::new(RefCell::new(Vec::new()));
            let levels: Vec<(i32, String)> = match kb.max {
                1 => vec![(0, "Off".into()), (1, "On".into())],
                2 => vec![(0, "Off".into()), (1, "Low".into()), (2, "High".into())],
                3 => vec![(0, "Off".into()), (1, "Low".into()), (2, "Med".into()), (3, "High".into())],
                m => (0..=m).map(|v| (v, if v == 0 { "Off".into() } else { format!("{v}") })).collect(),
            };
            for (lvl, text) in levels {
                let btn = gtk::Button::builder()
                    .label(&text)
                    .css_classes(if lvl == kb.current { vec!["flyout-tab", "active"] } else { vec!["flyout-tab"] })
                    .build();
                steps_box.append(&btn);
                buttons.borrow_mut().push((lvl, btn));
            }
            for (lvl, btn) in buttons.borrow().iter() {
                let lvl = *lvl;
                let all = buttons.clone();
                let osd_kb = osd.clone();
                let max = kb.max;
                btn.connect_clicked(move |_| {
                    laptop::set_kbd_backlight(lvl);
                    for (v, b) in all.borrow().iter() {
                        if *v == lvl {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    if let Some(o) = osd_kb.upgrade() {
                        let pct = ((f64::from(lvl) / f64::from(max.max(1))) * 100.0).round() as u32;
                        let val = if lvl == 0 { "Off".to_owned() } else { format!("{pct}%") };
                        o.show_status("keyboard-brightness-symbolic", "Keyboard backlight", &val);
                    }
                });
            }
            kbd_row.append(&steps_box);
            laptop_card.append(&kbd_row);
        }

        root.append(&laptop_card);
    }

    root.upcast()
}

fn stat_pill(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).css_classes(["flyout-stat-pill"]).build()
}

/// Custom animated battery graphic:
/// - Discharging (normal): smooth dual-layer liquid sine wave filling to `percent%`
/// - Charging: vibrant green/accent fill with rising energy bubbles & pulsing lightning bolt
/// - Low battery (discharging <= warning): pulsing coral-red wave + expressive sad face :(
fn draw_battery_hero(cr: &cairo::Context, w: f64, h: f64, st: AnimState, fg: (f32, f32, f32)) {
    let pct = (st.percent / 100.0).clamp(0.0, 1.0);
    let charging = st.charge == Charge::Charging;
    let discharging = matches!(st.charge, Charge::Discharging | Charge::Empty);
    let low = discharging && st.percent <= st.warning_pct;

    // Centered sleek battery silhouette
    let pal = crate::style::active_palette();
    let cap_w = 8.0;
    let body_w = (w - 36.0 - cap_w).clamp(160.0, 260.0);
    let body_h = (h - 14.0).clamp(64.0, 84.0);
    let x = (w - (body_w + cap_w + 3.0)) * 0.5;
    let y = (h - body_h) * 0.5;
    let r = if pal.square_corners { 0.0 } else { 8.0 };

    // Live theme-harmonized palette based on charge state
    let (r1, g1, b1) = if low {
        pal.urgent
    } else if charging {
        pal.secondary
    } else {
        pal.primary
    };

    // Subtle battery shell background
    rounded_rect(cr, x, y, body_w, body_h, r);
    cr.set_source_rgba(f64::from(fg.0), f64::from(fg.1), f64::from(fg.2), 0.06);
    let _ = cr.fill();

    // Positive battery terminal cap on the right
    let cap_h = body_h * 0.38;
    let cap_x = x + body_w + 3.0;
    let cap_y = y + (body_h - cap_h) * 0.5;
    rounded_rect(cr, cap_x, cap_y, cap_w, cap_h, if pal.square_corners { 0.0 } else { 3.0 });
    let cap_alpha = if charging { 0.55 + 0.25 * (st.phase * 1.4).sin() } else { 0.28 };
    cr.set_source_rgba(r1, g1, b1, cap_alpha);
    let _ = cr.fill();

    // Clipped interior for animated liquid fill
    let pad = 4.0;
    let ix = x + pad;
    let iy = y + pad;
    let iw = body_w - pad * 2.0;
    let ih = body_h - pad * 2.0;

    let _ = cr.save();
    rounded_rect(cr, ix, iy, iw, ih, if pal.square_corners { 0.0 } else { (r - 3.0).max(2.0) });
    cr.clip();

    // Liquid height from bottom to top (keep at least 14% visible wave at very low levels)
    let fill_frac = pct.max(0.14);
    let base_y = iy + ih * (1.0 - fill_frac);
    let amp = if low { 2.6 } else if charging { 3.6 } else { 3.2 };

    // Back wave (softer, slightly out of phase)
    cr.new_path();
    cr.move_to(ix, iy + ih);
    let steps = 48;
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let px = ix + t * iw;
        let py = base_y + (t * PI * 2.2 - st.phase * 0.9 + 1.4).sin() * (amp * 0.85);
        cr.line_to(px, py);
    }
    cr.line_to(ix + iw, iy + ih);
    cr.close_path();
    let pulse = if low { 0.30 + 0.14 * (st.phase * 1.5).sin() } else { 0.32 };
    cr.set_source_rgba(r1, g1, b1, pulse);
    let _ = cr.fill();

    // Front wave (richer primary fill)
    cr.new_path();
    cr.move_to(ix, iy + ih);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let px = ix + t * iw;
        let py = base_y + (t * PI * 2.6 + st.phase * 1.25).sin() * amp;
        cr.line_to(px, py);
    }
    cr.line_to(ix + iw, iy + ih);
    cr.close_path();
    let front_alpha = if low { 0.56 + 0.16 * (st.phase * 1.5).sin() } else { 0.62 };
    cr.set_source_rgba(r1, g1, b1, front_alpha);
    let _ = cr.fill();

    // Charging extras: drifting glowing energy bubbles + sweeping highlight
    if charging {
        for i in 0..7 {
            let fi = i as f64;
            let progress = ((st.phase * 0.18 + fi * 0.17) % 1.0 + 1.0) % 1.0;
            let bx = ix + iw * (0.12 + ((fi * 0.37) % 0.76)) + (st.phase + fi).sin() * 4.5;
            let by = (iy + ih) - progress * (ih * fill_frac + 10.0);
            let br = 2.0 + (fi % 3.0) * 0.9;
            let alpha = (1.0 - progress) * 0.65;
            cr.arc(bx, by, br, 0.0, 2.0 * PI);
            cr.set_source_rgba(0.92, 1.0, 0.94, alpha);
            let _ = cr.fill();
        }
    }

    let _ = cr.restore();

    // Crisp battery outline
    rounded_rect(cr, x + 0.75, y + 0.75, body_w - 1.5, body_h - 1.5, r);
    cr.set_line_width(1.5);
    if low {
        cr.set_source_rgba(r1, g1, b1, 0.65 + 0.25 * (st.phase * 1.5).sin());
    } else if charging {
        cr.set_source_rgba(r1, g1, b1, 0.60);
    } else {
        cr.set_source_rgba(f64::from(fg.0), f64::from(fg.1), f64::from(fg.2), 0.22);
    }
    let _ = cr.stroke();

    // Center emblem inside the battery
    let cx = x + body_w * 0.5;
    let cy = y + body_h * 0.5;

    if low {
        // Expressive sad face :( with subtle gentle bob
        let bob = (st.phase * 0.8).sin() * 1.2;
        let fy = cy + bob;
        cr.set_source_rgba(f64::from(fg.0), f64::from(fg.1), f64::from(fg.2), 0.95);
        // Eyes (blink periodically)
        let blink = ((st.phase * 0.35) % (2.0 * PI)) > 6.0;
        if blink {
            cr.set_line_width(2.2);
            cr.move_to(cx - 14.0, fy - 7.0);
            cr.line_to(cx - 8.0, fy - 7.0);
            cr.move_to(cx + 8.0, fy - 7.0);
            cr.line_to(cx + 14.0, fy - 7.0);
            let _ = cr.stroke();
        } else {
            cr.arc(cx - 11.0, fy - 7.0, 3.0, 0.0, 2.0 * PI);
            let _ = cr.fill();
            cr.arc(cx + 11.0, fy - 7.0, 3.0, 0.0, 2.0 * PI);
            let _ = cr.fill();
        }
        // Sad curved frown arc
        cr.set_line_width(2.4);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.arc(cx, fy + 14.0, 11.0, PI * 1.22, PI * 1.78);
        let _ = cr.stroke();
    } else if charging {
        // Pulsing glowing lightning bolt
        let glow = 0.82 + 0.18 * (st.phase * 1.6).sin();
        let s = 1.0 + 0.05 * (st.phase * 1.6).sin();
        let _ = cr.save();
        cr.translate(cx, cy);
        cr.scale(s, s);
        cr.new_path();
        cr.move_to(3.0, -16.0);
        cr.line_to(-10.0, 2.0);
        cr.line_to(-1.0, 2.0);
        cr.line_to(-3.0, 16.0);
        cr.line_to(10.0, -2.0);
        cr.line_to(1.0, -2.0);
        cr.close_path();
        cr.set_source_rgba(1.0, 1.0, 1.0, glow);
        let _ = cr.fill();
        let _ = cr.restore();
    } else {
        // Clean percentage readout over the calm liquid wave
        let label = format!("{:.0}%", st.percent);
        cr.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(20.0);
        if let Ok(ext) = cr.text_extents(&label) {
            let tx = cx - (ext.width() * 0.5 + ext.x_bearing());
            let ty = cy - (ext.height() * 0.5 + ext.y_bearing());
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.30);
            cr.move_to(tx, ty + 1.2);
            let _ = cr.show_text(&label);
            cr.set_source_rgba(f64::from(fg.0), f64::from(fg.1), f64::from(fg.2), 0.96);
            cr.move_to(tx, ty);
            let _ = cr.show_text(&label);
        }
    }
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, PI * 1.5);
    cr.close_path();
}
