//! Clock widget + Calendar flyout with a live animated analog & digital clock hero.

use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{cairo, glib};
use gtk4::prelude::*;

use super::{BarContext, Widget};

pub struct Clock {
    button: gtk::Button,
}

impl Clock {
    pub fn new(ctx: &BarContext) -> Self {
        let opts = &ctx.config.widgets.clock;
        let format = if ctx.vertical { opts.vertical_format.clone() } else { opts.format.clone() };
        let tooltip = opts.tooltip_format.clone();
        let label = gtk::Label::builder().css_classes(["clock"]).justify(gtk::Justification::Center).build();

        let button = gtk::Button::builder()
            .child(&label)
            .css_classes(["bar-button", "clock-button"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();

        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            button.connect_clicked(move |btn| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle_anchored("clock", &monitor, edge, section, Some(btn.upcast_ref()), |_| build_flyout());
            });
        }

        // Wake up once a minute unless the format shows seconds.
        let seconds = ["%S", "%s", "%T", "%r", "%X", "%c"].iter().any(|f| format.contains(f));
        tick(label.downgrade(), button.downgrade(), format, tooltip, seconds);
        Self { button }
    }
}

impl Widget for Clock {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

/// Update the label, then schedule the next update at the start of the next second or
/// minute. Stops by itself once the label is gone (bar destroyed).
fn tick(
    label: glib::WeakRef<gtk::Label>,
    button: glib::WeakRef<gtk::Button>,
    format: String,
    tooltip: String,
    seconds: bool,
) {
    let Some(strong) = label.upgrade() else { return };
    let Ok(now) = glib::DateTime::now_local() else { return };
    if let Ok(text) = now.format(&format)
        && strong.text() != text
    {
        strong.set_text(&text);
    }
    if let Some(btn) = button.upgrade()
        && let Ok(text) = now.format(&tooltip)
    {
        btn.set_tooltip_text(Some(&format!("{text}\nClick: calendar")));
    }
    let wait_ms = if seconds {
        1000 - (now.microsecond() / 1000) as u64
    } else {
        (60 - now.second() as u64) * 1000 - (now.microsecond() / 1000) as u64
    };
    glib::timeout_add_local_once(Duration::from_millis(wait_ms.max(1)), move || {
        tick(label, button, format, tooltip, seconds)
    });
}

fn build_flyout() -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(332)
        .css_classes(["flyout-clock"])
        .build();

    let now = glib::DateTime::now_local().ok();
    let time_str = now.as_ref().and_then(|d| d.format("%H:%M:%S").ok()).map(|s| s.to_string()).unwrap_or_default();
    let date_str = now.as_ref().and_then(|d| d.format("%A, %d %B %Y").ok()).map(|s| s.to_string()).unwrap_or_default();
    let week_str = now.as_ref().and_then(|d| d.format("Week %V · %Z").ok()).map(|s| s.to_string()).unwrap_or_default();

    let cal = gtk::Calendar::builder().css_classes(["flyout-calendar"]).build();
    let today = gtk::Button::builder().label("Today").css_classes(["flyout-tab"]).valign(gtk::Align::Center).build();
    {
        let cal = cal.clone();
        today.connect_clicked(move |_| {
            if let Ok(now) = glib::DateTime::now_local() {
                cal.select_day(&now);
            }
        });
    }

    let (header, _, _, header_sub) = crate::flyout::header(
        "x-office-calendar-symbolic",
        "Clock & Calendar",
        Some(&date_str),
        Some(&today.upcast()),
    );
    root.append(&header);

    // ---- Animated Live Analog + Digital Clock Hero Card ----
    let hero_card = crate::flyout::card();
    let hero_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(14)
        .valign(gtk::Align::Center)
        .build();

    let dial = gtk::DrawingArea::builder()
        .content_width(78)
        .content_height(78)
        .valign(gtk::Align::Center)
        .build();
    dial.set_draw_func(|area, cr, w, h| {
        let c = area.color();
        draw_analog_clock(cr, f64::from(w), f64::from(h), (c.red(), c.green(), c.blue()));
    });

    let digital_col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    let big_time = gtk::Label::builder()
        .label(&time_str)
        .css_classes(["flyout-clock-time"])
        .xalign(0.0)
        .build();
    let sub_date = gtk::Label::builder()
        .label(&date_str)
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let pills_row = gtk::Box::builder().spacing(6).margin_top(2).build();
    let week_pill = gtk::Label::builder()
        .label(&week_str)
        .css_classes(["flyout-stat-pill"])
        .visible(!week_str.is_empty())
        .build();
    pills_row.append(&week_pill);

    digital_col.append(&big_time);
    digital_col.append(&sub_date);
    digital_col.append(&pills_row);
    hero_row.append(&dial);
    hero_row.append(&digital_col);
    hero_card.append(&hero_row);
    root.append(&hero_card);

    // Smooth 30 FPS sweep for the analog second hand + live digital clock updates; auto-stops on unmap.
    let anim_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let dial_w = dial.downgrade();
        let time_w = big_time.downgrade();
        let date_w = sub_date.downgrade();
        let hdr_w = header_sub.downgrade();
        let timer_slot = anim_timer.clone();
        dial.connect_map(move |_| {
            if timer_slot.borrow().is_some() {
                return;
            }
            let dial_w = dial_w.clone();
            let time_w = time_w.clone();
            let date_w = date_w.clone();
            let hdr_w = hdr_w.clone();
            let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                let Some(area) = dial_w.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if !area.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                area.queue_draw();
                if let Ok(now) = glib::DateTime::now_local() {
                    if let (Some(tl), Ok(s)) = (time_w.upgrade(), now.format("%H:%M:%S"))
                        && tl.text() != s
                    {
                        tl.set_text(&s);
                    }
                    if let Ok(ds) = now.format("%A, %d %B %Y") {
                        if let Some(dl) = date_w.upgrade()
                            && dl.text() != ds
                        {
                            dl.set_text(&ds);
                        }
                        if let Some(hl) = hdr_w.upgrade()
                            && hl.text() != ds
                        {
                            hl.set_text(&ds);
                        }
                    }
                }
                glib::ControlFlow::Continue
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = anim_timer.clone();
        dial.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    let cal_card = crate::flyout::card();
    cal_card.append(&cal);
    root.append(&cal_card);
    root.upcast()
}

fn draw_analog_clock(cr: &cairo::Context, w: f64, h: f64, fg: (f32, f32, f32)) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.5) - 3.0;
    if r <= 8.0 {
        return;
    }

    let (fr, fg_c, fb) = (f64::from(fg.0), f64::from(fg.1), f64::from(fg.2));
    // Soft accent hue for the sweeping second hand and cardinal ticks.
    let (ar, ag, ab) = (0.48, 0.72, 1.0);

    // Subtle dial disc + rim
    cr.arc(cx, cy, r, 0.0, 2.0 * PI);
    cr.set_source_rgba(fr, fg_c, fb, 0.06);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(fr, fg_c, fb, 0.24);
    cr.set_line_width(1.6);
    let _ = cr.stroke();

    // 12 hour markers
    cr.set_line_cap(cairo::LineCap::Round);
    for i in 0..12 {
        let angle = (f64::from(i) / 12.0) * 2.0 * PI - PI * 0.5;
        let major = i % 3 == 0;
        let inner = r - if major { 7.5 } else { 4.5 };
        let outer = r - 2.2;
        cr.move_to(cx + angle.cos() * inner, cy + angle.sin() * inner);
        cr.line_to(cx + angle.cos() * outer, cy + angle.sin() * outer);
        if major {
            cr.set_source_rgba(fr, fg_c, fb, 0.75);
            cr.set_line_width(2.0);
        } else {
            cr.set_source_rgba(fr, fg_c, fb, 0.30);
            cr.set_line_width(1.1);
        }
        let _ = cr.stroke();
    }

    let Ok(now) = glib::DateTime::now_local() else { return };
    let sec = f64::from(now.second()) + f64::from(now.microsecond()) / 1_000_000.0;
    let min = f64::from(now.minute()) + sec / 60.0;
    let hr = f64::from(now.hour() % 12) + min / 60.0;

    let hr_ang = (hr / 12.0) * 2.0 * PI - PI * 0.5;
    let min_ang = (min / 60.0) * 2.0 * PI - PI * 0.5;
    let sec_ang = (sec / 60.0) * 2.0 * PI - PI * 0.5;

    // Hour hand
    cr.move_to(cx, cy);
    cr.line_to(cx + hr_ang.cos() * (r * 0.50), cy + hr_ang.sin() * (r * 0.50));
    cr.set_source_rgba(fr, fg_c, fb, 0.92);
    cr.set_line_width(3.0);
    let _ = cr.stroke();

    // Minute hand
    cr.move_to(cx, cy);
    cr.line_to(cx + min_ang.cos() * (r * 0.72), cy + min_ang.sin() * (r * 0.72));
    cr.set_source_rgba(fr, fg_c, fb, 0.88);
    cr.set_line_width(2.2);
    let _ = cr.stroke();

    // Smooth sweeping second hand with subtle counterweight tail
    cr.move_to(cx - sec_ang.cos() * (r * 0.18), cy - sec_ang.sin() * (r * 0.18));
    cr.line_to(cx + sec_ang.cos() * (r * 0.80), cy + sec_ang.sin() * (r * 0.80));
    cr.set_source_rgba(ar, ag, ab, 0.95);
    cr.set_line_width(1.4);
    let _ = cr.stroke();

    // Center cap
    cr.arc(cx, cy, 3.0, 0.0, 2.0 * PI);
    cr.set_source_rgba(ar, ag, ab, 1.0);
    let _ = cr.fill();
    cr.arc(cx, cy, 1.3, 0.0, 2.0 * PI);
    cr.set_source_rgba(fr, fg_c, fb, 0.95);
    let _ = cr.fill();
}
