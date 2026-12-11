//! Output volume. Left-click opens the Audio flyout (animated acoustic wave visualizer,
//! slider, quick level presets, mute, output devices); scroll changes volume (with OSD);
//! middle-click mutes; right-click opens the mixer.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{cairo, gio, glib};

use crate::services::audio;

use super::{BarContext, Widget};

pub struct Audio {
    button: gtk::Button,
}

impl Audio {
    pub fn new(ctx: &BarContext) -> Self {
        let options = ctx.config.widgets.audio.clone();
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::builder()
            .visible(options.show_percentage)
            .width_chars(if ctx.vertical { 3 } else { 4 })
            .xalign(if ctx.vertical { 0.5 } else { 0.0 })
            .build();
        let content = gtk::Box::builder().orientation(ctx.orientation()).spacing(4).build();
        content.append(&image);
        content.append(&label);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "audio"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        let Some(service) = audio::get() else { return Self { button } };

        // Left-click: Audio flyout anchored directly under this button
        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            let max_vol = options.max_volume;
            let cmd = options.right_click_command.clone();
            button.connect_clicked(move |btn| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle_anchored("audio", &monitor, edge, section, Some(btn.upcast_ref()), |host| {
                    build_flyout(host, max_vol, &cmd)
                });
            });
        }

        // Middle-click: mute, Right-click: mixer command
        let other = gtk::GestureClick::builder().button(0).build();
        {
            let s = Rc::downgrade(&service);
            let osd = Rc::downgrade(ctx.osd);
            let max_vol = options.max_volume;
            let command = options.right_click_command.clone();
            other.connect_released(move |g, _, _, _| match g.current_button() {
                2 => {
                    if let Some(s) = s.upgrade() {
                        s.toggle_mute();
                        if let Some(osd) = osd.upgrade() {
                            let st = s.current();
                            let icon = st.icon_names().first().copied().unwrap_or("audio-volume-high-symbolic");
                            osd.show_volume(st.volume, st.muted, icon, max_vol);
                        }
                    }
                }
                3 => open_audio_settings(&command),
                _ => {}
            });
        }
        button.add_controller(other);

        // One step per wheel notch; touchpads add up to whole steps.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        {
            let s = Rc::downgrade(&service);
            let osd = Rc::downgrade(ctx.osd);
            let pending = Cell::new(0.0);
            let (step, max) = (options.step.clamp(1, 50) as i32, options.max_volume);
            scroll.connect_scroll(move |c, dx, dy| {
                let Some(s) = s.upgrade() else { return glib::Propagation::Proceed };
                let delta = if dy != 0.0 { dy } else { dx };
                let notches = if c.unit() == gtk::gdk::ScrollUnit::Wheel { delta } else { delta / 20.0 };
                pending.set(pending.get() + notches);
                let whole = pending.get().trunc();
                pending.set(pending.get() - whole);
                let n = whole as i32;
                if n != 0 {
                    s.change_volume(-n.signum() * step * n.abs(), max);
                    if let Some(osd) = osd.upgrade() {
                        let st = s.current();
                        let icon = st.icon_names().first().copied().unwrap_or("audio-volume-high-symbolic");
                        osd.show_volume(st.volume, st.muted, icon, max);
                    }
                }
                glib::Propagation::Stop
            });
        }
        button.add_controller(scroll);

        let weak = button.downgrade();
        let show_percentage = options.show_percentage;
        let vertical = ctx.vertical;
        service.subscribe(move |a| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(a.available);
            image.set_from_gicon(&gio::ThemedIcon::from_names(&a.icon_names()));
            label.set_label(&if vertical { a.volume.to_string() } else { format!("{}%", a.volume) });
            label.set_visible(show_percentage && a.has_sink);
            button.set_tooltip_text(Some(&format!(
                "{}\nClick: controls · Scroll: volume · Middle-click: mute · Right-click: audio settings",
                a.describe()
            )));
            if a.muted || !a.has_sink {
                button.add_css_class("muted");
            } else {
                button.remove_css_class("muted");
            }
            true
        });
        Self { button }
    }
}

impl Widget for Audio {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

#[derive(Clone, Copy)]
struct AudioAnim {
    target_vol: f64,
    smooth_vol: f64,
    muted: bool,
    max_vol: f64,
    phase: f64,
}

fn build_flyout(host: &Rc<crate::flyout::FlyoutHost>, max_vol: u32, mixer_cmd: &str) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(336)
        .css_classes(["flyout-audio"])
        .build();

    let (header, header_icon, _, pct_lbl) = crate::flyout::header("audio-volume-high-symbolic", "Audio", Some("—"), None);
    root.append(&header);

    // ---- Animated Acoustic Wave Visualizer + Volume Slider Card ----
    let slider_card = crate::flyout::card();
    let anim = Rc::new(RefCell::new(AudioAnim {
        target_vol: 50.0,
        smooth_vol: 50.0,
        muted: false,
        max_vol: f64::from(max_vol.max(100)),
        phase: 0.0,
    }));

    let wave_canvas = gtk::DrawingArea::builder()
        .content_height(64)
        .hexpand(true)
        .build();
    {
        let anim = anim.clone();
        wave_canvas.set_draw_func(move |area, cr, w, h| {
            let st = *anim.borrow();
            let c = area.color();
            draw_audio_hero(cr, f64::from(w), f64::from(h), st, (c.red(), c.green(), c.blue()));
        });
    }
    slider_card.append(&wave_canvas);

    let slider_row = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let mute_btn = gtk::Button::builder()
        .css_classes(["flyout-icon-btn"])
        .valign(gtk::Align::Center)
        .tooltip_text("Toggle mute")
        .build();
    let mute_icon = gtk::Image::builder().pixel_size(18).build();
    mute_btn.set_child(Some(&mute_icon));
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, f64::from(max_vol.max(100)), 1.0);
    scale.set_hexpand(true);
    scale.set_draw_value(false);
    slider_row.append(&mute_btn);
    slider_row.append(&scale);
    slider_card.append(&slider_row);

    // Quick level presets row
    let presets = gtk::Box::builder().spacing(6).homogeneous(true).build();
    for &lvl in &[25u32, 50, 75, 100] {
        if lvl <= max_vol.max(100) {
            let b = gtk::Button::builder()
                .label(format!("{lvl}%"))
                .css_classes(["flyout-tab"])
                .build();
            if let Some(service) = audio::get() {
                let s = Rc::downgrade(&service);
                b.connect_clicked(move |_| {
                    if let Some(s) = s.upgrade() {
                        s.set_volume(lvl, max_vol);
                    }
                });
            }
            presets.append(&b);
        }
    }
    slider_card.append(&presets);
    root.append(&slider_card);

    // 30 FPS smooth acoustic wave tick — stops automatically on unmap.
    let anim_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let anim = anim.clone();
        let canvas_w = wave_canvas.downgrade();
        let timer_slot = anim_timer.clone();
        wave_canvas.connect_map(move |_| {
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
                {
                    let mut st = anim.borrow_mut();
                    let goal = if st.muted { 0.0 } else { st.target_vol };
                    st.smooth_vol += (goal - st.smooth_vol) * 0.22;
                    let speed = 0.06 + (st.smooth_vol / st.max_vol.max(1.0)) * 0.14;
                    st.phase += speed;
                }
                area.queue_draw();
                glib::ControlFlow::Continue
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = anim_timer.clone();
        wave_canvas.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    let sinks_card = crate::flyout::card();
    let sinks_title = gtk::Label::builder().label("Output devices").css_classes(["flyout-section"]).xalign(0.0).build();
    let sinks_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    sinks_card.append(&sinks_title);
    sinks_card.append(&sinks_box);
    root.append(&sinks_card);

    if let Some(service) = audio::get() {
        let s = Rc::downgrade(&service);
        mute_btn.connect_clicked(move |_| {
            if let Some(s) = s.upgrade() {
                s.toggle_mute();
            }
        });

        let syncing = Rc::new(Cell::new(false));
        {
            let s = Rc::downgrade(&service);
            let syncing = syncing.clone();
            scale.connect_value_changed(move |sc| {
                if syncing.get() {
                    return;
                }
                if let Some(s) = s.upgrade() {
                    s.set_volume(sc.value().round() as u32, max_vol);
                }
            });
        }

        let weak = root.downgrade();
        let s_weak = Rc::downgrade(&service);
        let anim_sub = anim.clone();
        let canvas_sub = wave_canvas.downgrade();
        service.subscribe(move |a| {
            if weak.upgrade().is_none() {
                return false;
            }
            syncing.set(true);
            scale.set_value(f64::from(a.volume));
            syncing.set(false);
            let active_sink = a.sinks.iter().find(|s| s.active).map(|s| s.description.as_str());
            let sub = if a.muted {
                match active_sink {
                    Some(d) => format!("Muted · {d}"),
                    None => "Muted".into(),
                }
            } else {
                match active_sink {
                    Some(d) => format!("{}% · {d}", a.volume),
                    None => format!("{}%", a.volume),
                }
            };
            pct_lbl.set_text(&sub);
            pct_lbl.set_visible(true);
            let gicon = gio::ThemedIcon::from_names(&a.icon_names());
            mute_icon.set_from_gicon(&gicon);
            header_icon.set_from_gicon(&gicon);

            {
                let mut st = anim_sub.borrow_mut();
                st.target_vol = f64::from(a.volume);
                st.muted = a.muted || !a.has_sink;
            }
            if let Some(area) = canvas_sub.upgrade() {
                area.queue_draw();
            }

            while let Some(c) = sinks_box.first_child() {
                sinks_box.remove(&c);
            }
            sinks_card.set_visible(!a.sinks.is_empty());
            for sink in &a.sinks {
                let row = gtk::Button::builder()
                    .css_classes(if sink.active { vec!["flyout-item", "active"] } else { vec!["flyout-item"] })
                    .build();
                let h = gtk::Box::builder().spacing(8).build();
                let check = gtk::Image::from_icon_name(if sink.active { "object-select-symbolic" } else { "audio-card-symbolic" });
                check.set_pixel_size(16);
                let lbl = gtk::Label::builder()
                    .label(&sink.description)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build();
                h.append(&check);
                h.append(&lbl);
                if sink.active {
                    h.append(&gtk::Label::builder().label("Active").css_classes(["flyout-stat-pill"]).build());
                }
                row.set_child(Some(&h));
                let s_weak2 = s_weak.clone();
                let name = sink.name.clone();
                row.connect_clicked(move |_| {
                    if let Some(s) = s_weak2.upgrade() {
                        s.set_default_sink(&name);
                    }
                });
                sinks_box.append(&row);
            }
            true
        });
    }

    {
        let cmd = mixer_cmd.to_owned();
        let host = Rc::downgrade(host);
        root.append(&crate::flyout::footer_action("Audio settings…", "preferences-system-symbolic", move || {
            open_audio_settings(&cmd);
            if let Some(h) = host.upgrade() {
                h.close();
            }
        }));
    }

    root.upcast()
}

fn open_audio_settings(mixer_cmd: &str) {
    let trimmed = mixer_cmd.trim();
    if !trimmed.is_empty()
        && let Some(prog) = trimmed.split_whitespace().next()
        && command_exists(prog)
    {
        crate::services::run_command(trimmed);
        return;
    }
    crate::spawn_settings(Some("audio"));
}

fn command_exists(program: &str) -> bool {
    let p = std::path::Path::new(program);
    if p.components().count() > 1 {
        return p.is_file();
    }
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
    })
}

/// Draws a live acoustic wave visualizer: stylized speaker icon with pulsing sound arcs on
/// the left, and a smooth reactive waveform ribbon on the right (flattens cleanly when muted).
fn draw_audio_hero(cr: &cairo::Context, w: f64, h: f64, st: AudioAnim, fg: (f32, f32, f32)) {
    let (fr, fg_c, fb) = (f64::from(fg.0), f64::from(fg.1), f64::from(fg.2));
    let ratio = (st.smooth_vol / st.max_vol.max(1.0)).clamp(0.0, 1.0);
    let cy = h * 0.5;

    // Accent color from live theme palette (primary normally, urgent when muted, tertiary when >100%).
    let pal = crate::style::active_palette();
    let boosted = !st.muted && st.target_vol > 100.0;
    let (ar, ag, ab) = if boosted {
        pal.tertiary
    } else if st.muted {
        pal.urgent
    } else {
        pal.primary
    };

    // ---- Left: speaker silhouette + animated sound arcs ----
    let sx = 24.0;
    cr.save().ok();
    cr.set_source_rgba(fr, fg_c, fb, if st.muted { 0.45 } else { 0.88 });
    cr.move_to(sx - 12.0, cy - 6.0);
    cr.line_to(sx - 5.0, cy - 6.0);
    cr.line_to(sx + 3.0, cy - 13.0);
    cr.line_to(sx + 3.0, cy + 13.0);
    cr.line_to(sx - 5.0, cy + 6.0);
    cr.line_to(sx - 12.0, cy + 6.0);
    cr.close_path();
    let _ = cr.fill();

    cr.set_line_cap(cairo::LineCap::Round);
    if st.muted {
        // Crisp mute X beside speaker
        cr.set_source_rgba(ar, ag, ab, 0.92);
        cr.set_line_width(2.2);
        cr.move_to(sx + 10.0, cy - 6.0);
        cr.line_to(sx + 22.0, cy + 6.0);
        cr.move_to(sx + 22.0, cy - 6.0);
        cr.line_to(sx + 10.0, cy + 6.0);
        let _ = cr.stroke();
    } else {
        for i in 0..3 {
            let threshold = f64::from(i) * 0.28 + 0.04;
            let active = ((ratio - threshold) / 0.28).clamp(0.0, 1.0);
            let pulse = (st.phase - f64::from(i) * 0.75).sin() * 0.5 + 0.5;
            let rad = 9.0 + f64::from(i) * 6.0 + pulse * 1.4 * active;
            let alpha = if active > 0.02 { 0.25 + 0.70 * active * (0.65 + 0.35 * pulse) } else { 0.12 };
            cr.arc(sx + 5.0, cy, rad, -0.34 * PI, 0.34 * PI);
            cr.set_source_rgba(ar, ag, ab, alpha);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
        }
    }
    cr.restore().ok();

    // ---- Right: smooth reactive acoustic bars ----
    let bars_x = 64.0;
    let bars_w = (w - bars_x - 8.0).max(40.0);
    let count = 24usize;
    let gap = 3.0;
    let bar_w = ((bars_w - gap * (count as f64 - 1.0)) / count as f64).max(2.0);
    let max_h = h * 0.78;

    for i in 0..count {
        let t = i as f64 / (count as f64 - 1.0);
        // Gentle bell-curve envelope so center bars breathe higher than edges
        let env = (t * PI).sin().powf(0.75);
        let wave = ((t * 9.0 - st.phase * 1.35).sin() * 0.5 + 0.5) * 0.65
            + ((t * 15.0 + st.phase * 0.9).cos() * 0.5 + 0.5) * 0.35;
        let bh = if st.muted || ratio < 0.01 {
            3.0
        } else {
            (4.0 + (max_h - 4.0) * ratio * env * (0.35 + 0.65 * wave)).clamp(3.0, max_h)
        };
        let x = bars_x + i as f64 * (bar_w + gap);
        let y = cy - bh * 0.5;
        let lit = t <= ratio + 0.04;
        if lit && !st.muted {
            cr.set_source_rgba(ar, ag, ab, 0.55 + 0.40 * env);
        } else {
            cr.set_source_rgba(fr, fg_c, fb, 0.14);
        }
        let bar_r = if pal.square_corners { 0.0 } else { (bar_w * 0.5).min(2.5) };
        rounded_rect(cr, x, y, bar_w, bh, bar_r);
        let _ = cr.fill();
    }
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}
