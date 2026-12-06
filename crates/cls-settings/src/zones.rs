use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use adw::prelude::*;
use cls_config::{Config, ZONE_ACTIONS, ZoneLayout};
use cls_hypr::{Monitor, Rect, zones};
use gtk4 as gtk;
use gtk4::cairo;

use crate::{Ctx, keybinds, rows::*};

type Previews = Rc<RefCell<Vec<gtk::DrawingArea>>>;

/// The layout drawn to scale on a monitor's real usable area, so bars, docks
/// and the gap show up as they will on screen.
fn preview(
    ctx: &Ctx,
    previews: &Previews,
    monitor: Monitor,
    layout: impl Fn(&Config) -> ZoneLayout + 'static,
    (width, height): (i32, i32),
) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(width)
        .content_height(height)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    area.update_property(&[gtk::accessible::Property::Label("Zone layout preview")]);
    let ctx = ctx.clone();
    area.set_draw_func(move |area, cr, w, h| {
        let (layout, gap) = ctx.get(|c| (layout(c), c.zones.gap));
        let _ = draw(cr, area.color(), &monitor, layout, gap, (w, h));
    });
    previews.borrow_mut().push(area.clone());
    area
}

fn draw(
    cr: &cairo::Context,
    fg: gtk::gdk::RGBA,
    monitor: &Monitor,
    layout: ZoneLayout,
    gap: u16,
    (w, h): (i32, i32),
) -> Result<(), cairo::Error> {
    let screen = monitor.logical_rect();
    if screen.w <= 0 || screen.h <= 0 {
        return Ok(());
    }
    let scale = ((f64::from(w) - 2.0) / screen.w as f64).min((f64::from(h) - 2.0) / screen.h as f64);
    let (ox, oy) = (
        (f64::from(w) - screen.w as f64 * scale) / 2.0,
        (f64::from(h) - screen.h as f64 * scale) / 2.0,
    );
    let radius: f64 = if w > 120 { 6.0 } else { 3.0 };
    let shape = |r: &Rect, inset: f64| {
        let (x, y) = (ox + (r.x - screen.x) as f64 * scale + inset, oy + (r.y - screen.y) as f64 * scale + inset);
        let (rw, rh) = (r.w as f64 * scale - 2.0 * inset, r.h as f64 * scale - 2.0 * inset);
        let rad = radius.min(rw / 2.0).min(rh / 2.0).max(0.0);
        cr.new_sub_path();
        cr.arc(x + rw - rad, y + rad, rad, -std::f64::consts::FRAC_PI_2, 0.0);
        cr.arc(x + rw - rad, y + rh - rad, rad, 0.0, std::f64::consts::FRAC_PI_2);
        cr.arc(x + rad, y + rh - rad, rad, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
        cr.arc(x + rad, y + rad, rad, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
        cr.close_path();
    };
    let paint = |alpha: f32| cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), (fg.alpha() * alpha).into());
    // Reserved space (bars, docks) is the darker band around the usable area.
    shape(&screen, 0.5);
    paint(0.16);
    cr.fill_preserve()?;
    paint(0.4);
    cr.set_line_width(1.0);
    cr.stroke()?;
    let usable = monitor.usable_rect();
    cr.rectangle(
        ox + (usable.x - screen.x) as f64 * scale,
        oy + (usable.y - screen.y) as f64 * scale,
        usable.w as f64 * scale,
        usable.h as f64 * scale,
    );
    paint(0.05);
    cr.fill()?;
    let cells = zones::rectangles(usable, layout, gap);
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    for (i, r) in cells.iter().enumerate() {
        shape(r, 0.5);
        paint(0.22);
        cr.fill_preserve()?;
        paint(0.7);
        cr.stroke()?;
        let label = (i + 1).to_string();
        let size = (r.w.min(r.h) as f64 * scale * 0.4).min(28.0);
        if size >= 7.0 {
            cr.set_font_size(size);
            let ext = cr.text_extents(&label)?;
            cr.move_to(
                ox + (r.x - screen.x + r.w / 2) as f64 * scale - ext.width() / 2.0 - ext.x_bearing(),
                oy + (r.y - screen.y + r.h / 2) as f64 * scale - ext.height() / 2.0 - ext.y_bearing(),
            );
            paint(0.9);
            cr.show_text(&label)?;
        }
    }
    Ok(())
}

fn redraw(previews: &Previews) {
    for area in previews.borrow().iter() {
        area.queue_draw();
    }
}

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let general = group(
        "Window zones",
        Some(
            "Only windows you snap become floating. Other windows keep tiling. In the picker, click a zone or press its number. To span several zones, drag across them, or hold Shift while clicking or pressing numbers and let go of Shift. Esc cancels and Backspace returns a snapped window to tiling.",
        ),
    );
    general.add(&switch(
        ctx,
        "Enable window zones",
        "No shortcuts are assigned automatically",
        |c| c.zones.enabled,
        |c, v| c.zones.enabled = v,
    ));
    let layouts = ZoneLayout::ALL;
    let mut labels = layouts.map(|(_, name)| name).to_vec();
    let previews: Previews = Rc::default();
    let monitors = cls_hypr::monitors().unwrap_or_default();
    let main = monitors
        .iter()
        .find(|m| m.focused)
        .or(monitors.first())
        .cloned()
        .unwrap_or_else(|| Monitor { width: 1920, height: 1080, scale: 1.0, ..Default::default() });
    let default_layout = combo(
        ctx,
        "Default layout",
        "Zones are numbered left to right, starting with the top row",
        &labels,
        |c| {
            layouts
                .iter()
                .position(|(l, _)| *l == c.zones.layout)
                .unwrap_or_default()
        },
        move |c, i| c.zones.layout = layouts[i].0,
    );
    let p = previews.clone();
    default_layout.connect_selected_notify(move |_| redraw(&p));
    general.add(&default_layout);
    let gap = spin(
        ctx,
        "Gap",
        "Logical pixels between zones and around the edges, inside reserved bars and docks",
        (0.0, 128.0, 1.0),
        0,
        |c| f64::from(c.zones.gap),
        |c, v| c.zones.gap = v as u16,
    );
    let p = previews.clone();
    gap.connect_value_notify(move |_| redraw(&p));
    general.add(&gap);
    let shown = adw::PreferencesRow::builder().activatable(false).focusable(false).build();
    let big = preview(ctx, &previews, main.clone(), |c| c.zones.layout, (320, 180));
    big.set_margin_top(12);
    big.set_margin_bottom(12);
    big.set_tooltip_text(Some(&format!("Default layout on {}", if main.name.is_empty() { "a 1920 × 1080 screen" } else { &main.name })));
    shown.set_child(Some(&big));
    general.add(&shown);
    page.add(&general);

    let mut names: BTreeSet<_> = ctx.get(|c| c.zones.monitors.keys().cloned().collect());
    names.extend(monitors.iter().map(|m| m.name.clone()));
    if !names.is_empty() {
        let outputs = group("Layout by monitor", None);
        labels.insert(0, "Use default layout");
        for name in names {
            let output = name.clone();
            let lookup = name.clone();
            let row = combo(
                ctx,
                &name,
                "",
                &labels,
                |c| {
                    layouts
                        .iter()
                        .position(|(l, _)| Some(l) == c.zones.monitors.get(&name))
                        .map_or(0, |i| i + 1)
                },
                move |c, i| {
                    if i == 0 {
                        c.zones.monitors.remove(&output);
                    } else {
                        c.zones.monitors.insert(output.clone(), layouts[i - 1].0);
                    }
                },
            );
            // Disconnected outputs keep their setting but have no geometry to draw.
            if let Some(m) = monitors.iter().find(|m| m.name == name) {
                let small = preview(
                    ctx,
                    &previews,
                    m.clone(),
                    move |c| c.zones.monitors.get(&lookup).copied().unwrap_or(c.zones.layout),
                    (72, 44),
                );
                row.add_suffix(&small);
                let p = previews.clone();
                row.connect_selected_notify(move |_| redraw(&p));
            }
            outputs.add(&row);
        }
        page.add(&outputs);
    }

    let keys = group(
        "Zone shortcuts",
        Some(
            "Type or record only the shortcuts you want. Clear a field to remove its shortcut. Apply after changing shortcuts or enabling or disabling zones. You can also run cls ipc zones pick.",
        ),
    );
    for (action, label) in ZONE_ACTIONS {
        let row = adw::EntryRow::builder()
            .title(label)
            .text(ctx.get(|c| c.zones.keys.get(action).cloned().unwrap_or_default()))
            .build();
        row.add_suffix(&keybinds::record_button(&row));
        let ctx = ctx.clone();
        row.connect_changed(move |r| {
            let text = r.text();
            ctx.edit(|c| {
                if text.trim().is_empty() {
                    c.zones.keys.remove(action);
                } else {
                    c.zones.keys.insert(action.to_owned(), text.trim().to_owned());
                }
            });
        });
        keys.add(&row);
    }
    let ctx = ctx.clone();
    keys.add(&button_row(
        "Apply to Hyprland",
        "Writes cls.lua and reloads Hyprland",
        "Apply",
        move || keybinds::apply(&ctx),
    ));
    page.add(&keys);
    page
}
