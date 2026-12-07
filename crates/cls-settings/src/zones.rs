use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use adw::prelude::*;
use cls_config::{Config, ZONE_ACTIONS, ZoneGrid, ZoneLayout};
use cls_hypr::{Monitor, Rect, zones};
use gtk4 as gtk;
use gtk4::cairo;

use crate::{Ctx, keybinds, rows::*, zone_editor};

type Previews = Rc<RefCell<Vec<gtk::DrawingArea>>>;

/// The layout drawn to scale on a monitor's real usable area, so bars, docks
/// and the gap show up as they will on screen.
fn preview(
    ctx: &Ctx,
    previews: &Previews,
    monitor: Monitor,
    layout: impl Fn(&Config) -> ZoneGrid + 'static,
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
        let _ = draw(cr, area.color(), &monitor, &layout, gap, (w, h));
    });
    previews.borrow_mut().push(area.clone());
    area
}

fn draw(
    cr: &cairo::Context,
    fg: gtk::gdk::RGBA,
    monitor: &Monitor,
    layout: &ZoneGrid,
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
    // Built-in templates first, then custom layouts by name.
    let choices: Rc<Vec<(ZoneLayout, String)>> = Rc::new(ctx.get(|c| {
        ZoneLayout::ALL
            .iter()
            .map(|(l, label)| (l.clone(), (*label).to_owned()))
            .chain(c.zones.layouts.iter().map(|l| (ZoneLayout::Custom(l.name.clone()), l.name.clone())))
            .collect()
    }));
    let mut labels: Vec<&str> = choices.iter().map(|(_, label)| label.as_str()).collect();
    let previews: Previews = Rc::default();
    let monitors = cls_hypr::monitors().unwrap_or_default();
    let main = monitors
        .iter()
        .find(|m| m.focused)
        .or(monitors.first())
        .cloned()
        .unwrap_or_else(|| Monitor { width: 1920, height: 1080, scale: 1.0, ..Default::default() });
    let aspect = {
        let r = main.usable_rect();
        if r.w > 0 && r.h > 0 { r.w as f64 / r.h as f64 } else { 16.0 / 9.0 }
    };
    let default_layout = {
        let (get, set) = (choices.clone(), choices.clone());
        combo(
            ctx,
            "Default layout",
            "Zones are numbered left to right, starting with the top row",
            &labels,
            move |c| get.iter().position(|(l, _)| *l == c.zones.layout).unwrap_or_default(),
            move |c, i| c.zones.layout = set[i].0.clone(),
        )
    };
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
    let big = preview(ctx, &previews, main.clone(), |c| c.zones.grid(&c.zones.layout), (260, 150));
    big.set_hexpand(true);
    big.set_halign(gtk::Align::Fill);
    big.set_margin_top(12);
    big.set_margin_bottom(12);
    big.set_tooltip_text(Some(&format!("Default layout on {}", if main.name.is_empty() { "a 1920 × 1080 screen" } else { &main.name })));
    shown.set_child(Some(&big));
    general.add(&shown);
    page.add(&general);
    page.add(&custom_layouts(ctx, aspect));

    let mut names: BTreeSet<_> = ctx.get(|c| c.zones.monitors.keys().cloned().collect());
    names.extend(monitors.iter().map(|m| m.name.clone()));
    if !names.is_empty() {
        let outputs = group("Layout by monitor", None);
        labels.insert(0, "Use default layout");
        for name in names {
            let output = name.clone();
            let lookup = name.clone();
            let key = name.clone();
            let (get, set) = (choices.clone(), choices.clone());
            let row = combo(
                ctx,
                &name,
                "",
                &labels,
                move |c| {
                    get.iter()
                        .position(|(l, _)| Some(l) == c.zones.monitors.get(&key))
                        .map_or(0, |i| i + 1)
                },
                move |c, i| {
                    if i == 0 {
                        c.zones.monitors.remove(&output);
                    } else {
                        c.zones.monitors.insert(output.clone(), set[i - 1].0.clone());
                    }
                },
            );
            // Disconnected outputs keep their setting but have no geometry to draw.
            if let Some(m) = monitors.iter().find(|m| m.name == name) {
                let small = preview(ctx, &previews, m.clone(), move |c| c.zones.grid_for(&lookup), (72, 44));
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
    let ctx_apply = ctx.clone();
    keys.add(&button_row(
        "Apply to Hyprland",
        "Writes cls.lua and reloads Hyprland",
        "Apply",
        move || keybinds::apply(&ctx_apply),
    ));
    page.add(&keys);

    let drag = group(
        "Drag-to-snap",
        Some("Hold the snap modifier while dragging a window with the mouse bind to drop it into a zone. Requires Apply to Hyprland above."),
    );
    drag.add(&switch(
        ctx,
        "Enable drag-to-snap",
        "Shows a non-interactive zone overlay while dragging with the modifier held",
        |c| c.zones.drag_snap,
        |c, v| c.zones.drag_snap = v,
    ));
    const MODS: [&str; 3] = ["SHIFT", "CTRL", "ALT"];
    drag.add(&combo(
        ctx,
        "Snap modifier",
        "",
        &["Shift", "Ctrl", "Alt"],
        |c| MODS.iter().position(|m| m.eq_ignore_ascii_case(&c.zones.drag_modifier)).unwrap_or(0),
        |c, i| c.zones.drag_modifier = MODS[i].to_owned(),
    ));
    drag.add(&entry(
        ctx,
        "Drag bind (e.g. SUPER + mouse:272)",
        |c| c.zones.drag_bind.clone(),
        |c, v| c.zones.drag_bind = v,
    ));
    drag.add(&switch(
        ctx,
        "Clear zone tag when dragged out",
        "Dragging without the modifier forgets the window's saved zone",
        |c| c.zones.unsnap_on_drag,
        |c, v| c.zones.unsnap_on_drag = v,
    ));
    page.add(&drag);
    page
}

/// The list of custom layouts with edit and delete buttons, plus "New layout".
fn custom_layouts(ctx: &Ctx, aspect: f64) -> adw::PreferencesGroup {
    let list = group(
        "Custom layouts",
        Some("Draw your own layouts: split zones, drag the lines between them and merge zones. They appear in the layout lists on this page."),
    );
    let layouts = ctx.get(|c| c.zones.layouts.clone());
    for layout in layouts {
        let grid = layout.grid();
        let valid = grid.validate();
        let zones = grid.zones().len();
        let row = adw::ActionRow::builder()
            .title(&layout.name)
            .subtitle(match &valid {
                Ok(()) if zones == 1 => "1 zone".to_owned(),
                Ok(()) => format!("{zones} zones"),
                Err(e) => format!("Invalid: {e}. Two columns are used instead."),
            })
            .build();
        let thumb = gtk::DrawingArea::builder()
            .content_width(64)
            .content_height((64.0 / aspect).round() as i32)
            .valign(gtk::Align::Center)
            .build();
        if valid.is_ok() {
            let grid = grid.clone();
            thumb.set_draw_func(move |area, cr, w, h| {
                let _ = zone_editor::paint(cr, area.color(), &grid, (0.0, 0.0, f64::from(w), f64::from(h)), &[], 1.5);
            });
        }
        row.add_prefix(&thumb);
        let edit = gtk::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text("Edit")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let delete = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Delete")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        {
            let (ctx, name) = (ctx.clone(), layout.name.clone());
            let grid = if valid.is_ok() { grid.clone() } else { ZoneGrid::single() };
            edit.connect_clicked(move |_| zone_editor::open(&ctx, Some(name.clone()), grid.clone(), aspect));
        }
        {
            let (ctx, name) = (ctx.clone(), layout.name.clone());
            delete.connect_clicked(move |_| confirm_delete(&ctx, &name));
        }
        row.add_suffix(&edit);
        row.add_suffix(&delete);
        list.add(&row);
    }
    let ctx = ctx.clone();
    list.add(&button_row(
        "New layout",
        "Starts from the default layout",
        "New…",
        move || {
            let grid = ctx.get(|c| c.zones.grid(&c.zones.layout));
            zone_editor::open(&ctx, None, grid, aspect);
        },
    ));
    list
}

fn confirm_delete(ctx: &Ctx, name: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Delete “{name}”?"))
        .body("Monitors using this layout switch to two columns.")
        .build();
    dialog.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    let (ctx2, name) = (ctx.clone(), name.to_owned());
    dialog.connect_response(None, move |_, response| {
        if response != "delete" {
            return;
        }
        ctx2.edit(|c| {
            c.zones.layouts.retain(|l| l.name != name);
            let gone = ZoneLayout::Custom(name.clone());
            for used in std::iter::once(&mut c.zones.layout).chain(c.zones.monitors.values_mut()) {
                if *used == gone {
                    *used = ZoneLayout::Columns;
                }
            }
        });
        ctx2.reload_ui();
    });
    dialog.present(Some(&ctx.window()));
}
