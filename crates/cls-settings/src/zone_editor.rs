//! Custom zone layout editor, modelled on the FancyZones grid editor: click a
//! zone to split it, drag the lines between zones, select zones and merge them.
use std::{cell::RefCell, f64::consts::PI, rc::Rc};

use adw::prelude::*;
use cls_config::{CustomLayout, ZoneGrid, ZoneLayout};
use gtk4 as gtk;
use gtk4::{cairo, gdk};

use crate::Ctx;

/// How close to a line (in pixels) the pointer grabs it instead of the zone.
const GRAB: f64 = 7.0;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Line { vertical: bool, boundary: usize },
    Select { from: usize },
}

struct State {
    grid: ZoneGrid,
    history: Vec<ZoneGrid>,
    selected: Vec<usize>,
    pointer: Option<(f64, f64)>,
    shift: bool,
    drag: Drag,
    aspect: f64,
}

/// The screen rectangle inside the drawing area, keeping the monitor's shape.
fn frame(w: f64, h: f64, aspect: f64) -> (f64, f64, f64, f64) {
    let (fw, fh) = if w / h > aspect { (h * aspect, h) } else { (w, w / aspect) };
    ((w - fw) / 2.0, (h - fh) / 2.0, fw, fh)
}

impl State {
    fn push(&mut self) {
        self.history.push(self.grid.clone());
        if self.history.len() > 100 {
            self.history.remove(0);
        }
    }

    /// Pointer in screen fractions.
    fn fraction(&self, area: (f64, f64), x: f64, y: f64) -> (f64, f64) {
        let (fx, fy, fw, fh) = frame(area.0, area.1, self.aspect);
        ((x - fx) / fw, (y - fy) / fh)
    }

    /// A zone edge under the pointer: (vertical, boundary index).
    fn line_at(&self, area: (f64, f64), x: f64, y: f64) -> Option<(bool, usize)> {
        let (fx, fy, fw, fh) = frame(area.0, area.1, self.aspect);
        let (px, py) = self.fraction(area, x, y);
        if !(0.0..1.0).contains(&px) || !(0.0..1.0).contains(&py) {
            return None;
        }
        let xs = ZoneGrid::edges(&self.grid.columns);
        let ys = ZoneGrid::edges(&self.grid.rows);
        let row = ys.windows(2).position(|e| py >= e[0] && py < e[1])?;
        let col = xs.windows(2).position(|e| px >= e[0] && px < e[1])?;
        for b in 1..self.grid.columns.len() {
            if (fx + xs[b] * fw - x).abs() < GRAB && self.grid.is_divider(true, b, row) {
                return Some((true, b));
            }
        }
        for b in 1..self.grid.rows.len() {
            if (fy + ys[b] * fh - y).abs() < GRAB && self.grid.is_divider(false, b, col) {
                return Some((false, b));
            }
        }
        None
    }
}

pub fn paint(
    cr: &cairo::Context,
    fg: gdk::RGBA,
    grid: &ZoneGrid,
    (fx, fy, fw, fh): (f64, f64, f64, f64),
    selected: &[usize],
    inset: f64,
) -> Result<(), cairo::Error> {
    let paint = |alpha: f32| {
        cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), (fg.alpha() * alpha).into())
    };
    let rounded = |x: f64, y: f64, w: f64, h: f64, r: f64| {
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        cr.new_sub_path();
        cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
        cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
        cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
        cr.arc(x + r, y + r, r, PI, 1.5 * PI);
        cr.close_path();
    };
    let radius = if fw > 200.0 { 8.0 } else { 3.0 };
    rounded(fx + 0.5, fy + 0.5, fw - 1.0, fh - 1.0, radius);
    paint(0.06);
    cr.fill_preserve()?;
    paint(0.35);
    cr.set_line_width(1.0);
    cr.stroke()?;
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    for (i, span) in grid.zones().into_iter().enumerate() {
        let (x, y, w, h) = grid.fraction(span);
        let (x, y, w, h) = (fx + x * fw + inset, fy + y * fh + inset, w * fw - 2.0 * inset, h * fh - 2.0 * inset);
        rounded(x, y, w, h, radius);
        paint(if selected.contains(&i) { 0.42 } else { 0.16 });
        cr.fill_preserve()?;
        paint(0.6);
        cr.stroke()?;
        let size = (w.min(h) * 0.4).min(30.0);
        if size >= 7.0 {
            let label = (i + 1).to_string();
            cr.set_font_size(size);
            let ext = cr.text_extents(&label)?;
            cr.move_to(x + w / 2.0 - ext.width() / 2.0 - ext.x_bearing(), y + h / 2.0 - ext.height() / 2.0 - ext.y_bearing());
            paint(0.9);
            cr.show_text(&label)?;
        }
    }
    Ok(())
}

fn draw(cr: &cairo::Context, fg: gdk::RGBA, s: &State, area: (f64, f64)) -> Result<(), cairo::Error> {
    let rect = frame(area.0, area.1, s.aspect);
    let (fx, fy, fw, fh) = rect;
    paint(cr, fg, &s.grid, rect, &s.selected, 4.0)?;
    let set = |alpha: f32| {
        cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), (fg.alpha() * alpha).into())
    };
    let Some((px, py)) = s.pointer else { return Ok(()) };
    let xs = ZoneGrid::edges(&s.grid.columns);
    let ys = ZoneGrid::edges(&s.grid.rows);
    let line = match s.drag {
        Drag::Line { vertical, boundary } => Some((vertical, boundary)),
        Drag::None => s.line_at(area, px, py),
        Drag::Select { .. } => None,
    };
    if let Some((vertical, b)) = line {
        // Highlight every piece of that grid line that separates two zones.
        set(0.95);
        cr.set_line_width(4.0);
        let (count, cross) = if vertical { (s.grid.rows.len(), &ys) } else { (s.grid.columns.len(), &xs) };
        for t in 0..count {
            if s.grid.is_divider(vertical, b, t) {
                if vertical {
                    cr.move_to(fx + xs[b] * fw, fy + cross[t] * fh + 6.0);
                    cr.line_to(fx + xs[b] * fw, fy + cross[t + 1] * fh - 6.0);
                } else {
                    cr.move_to(fx + cross[t] * fw + 6.0, fy + ys[b] * fh);
                    cr.line_to(fx + cross[t + 1] * fw - 6.0, fy + ys[b] * fh);
                }
            }
        }
        cr.stroke()?;
        return Ok(());
    }
    if s.drag != Drag::None {
        return Ok(());
    }
    // Preview the split a click would make.
    let (ux, uy) = s.fraction(area, px, py);
    let Some(i) = s.grid.zone_at(ux, uy) else { return Ok(()) };
    // No guide where the click would be refused (too close to a zone edge).
    if !s.grid.clone().split(i, !s.shift, if s.shift { uy } else { ux }) {
        return Ok(());
    }
    let (zx, zy, zw, zh) = s.grid.fraction(s.grid.zones()[i]);
    set(0.85);
    cr.set_line_width(2.0);
    cr.set_dash(&[6.0, 4.0], 0.0);
    if s.shift {
        cr.move_to(fx + zx * fw + 6.0, py);
        cr.line_to(fx + (zx + zw) * fw - 6.0, py);
    } else {
        cr.move_to(px, fy + zy * fh + 6.0);
        cr.line_to(px, fy + (zy + zh) * fh - 6.0);
    }
    cr.stroke()?;
    cr.set_dash(&[], 0.0);
    Ok(())
}

/// Opens the editor. `original` is the name of the layout being edited, if any.
pub fn open(ctx: &Ctx, original: Option<String>, grid: ZoneGrid, aspect: f64) {
    let state = Rc::new(RefCell::new(State {
        grid,
        history: Vec::new(),
        selected: Vec::new(),
        pointer: None,
        shift: false,
        drag: Drag::None,
        aspect: aspect.clamp(0.3, 4.0),
    }));
    let existing: Vec<String> = ctx.get(|c| c.zones.layouts.iter().map(|l| l.name.clone()).collect());
    let suggested = original.clone().unwrap_or_else(|| {
        (1..).map(|n| format!("Layout {n}")).find(|n| !existing.contains(n)).unwrap_or_default()
    });

    let dialog = adw::Dialog::builder()
        .title(if original.is_some() { "Edit zone layout" } else { "New zone layout" })
        .content_width(800)
        .build();
    let header = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    let cancel = gtk::Button::with_label("Cancel");
    let save = gtk::Button::builder().label("Save").css_classes(["suggested-action"]).build();
    header.pack_start(&cancel);
    header.pack_end(&save);

    let name = adw::EntryRow::builder().title("Name").text(&suggested).build();
    let names = adw::PreferencesGroup::new();
    names.add(&name);

    let undo = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Undo (Ctrl+Z)")
        .sensitive(false)
        .build();
    let merge = gtk::Button::builder().label("Merge selected").sensitive(false).build();
    let even = gtk::Button::builder().label("Even out").tooltip_text("Give every column and row the same size").build();
    let reset = gtk::Button::builder().label("Start over").tooltip_text("One zone covering the screen").build();
    let count = gtk::Label::builder().hexpand(true).xalign(1.0).css_classes(["dim-label"]).build();
    let tools_flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(false)
        .homogeneous(false)
        .min_children_per_line(1)
        .max_children_per_line(5)
        .column_spacing(6)
        .row_spacing(6)
        .build();
    for b in [&undo, &merge, &even, &reset] {
        let child = gtk::FlowBoxChild::builder().focusable(false).child(b).build();
        tools_flow.insert(&child, -1);
    }
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    tools.append(&tools_flow);
    tools.append(&count);

    let height = (640.0 / state.borrow().aspect).clamp(200.0, 480.0) as i32;
    let canvas = gtk::DrawingArea::builder()
        .content_width(260)
        .content_height(height)
        .hexpand(true)
        .focusable(true)
        .build();
    canvas.update_property(&[gtk::accessible::Property::Label("Zone layout editor")]);
    let hint = gtk::Label::builder()
        .label("Click a zone to split it where you click; hold Shift to split the other way. Drag the line between zones to resize. Drag across zones or Ctrl+click them to select, then merge.")
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    let error = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["error"]).visible(false).build();

    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    body.append(&names);
    body.append(&tools);
    body.append(&canvas);
    body.append(&hint);
    body.append(&error);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&body));
    dialog.set_child(Some(&view));

    // Refresh everything that depends on the state.
    let refresh = {
        let (state, canvas, undo, merge, count) = (state.clone(), canvas.clone(), undo.clone(), merge.clone(), count.clone());
        Rc::new(move || {
            let s = state.borrow();
            undo.set_sensitive(!s.history.is_empty());
            merge.set_sensitive(s.grid.closure(&s.selected).len() > 1);
            let n = s.grid.zones().len();
            count.set_label(&if n == 1 { "1 zone".into() } else { format!("{n} zones") });
            canvas.queue_draw();
        })
    };
    refresh();

    {
        let state = state.clone();
        canvas.set_draw_func(move |area, cr, w, h| {
            let _ = draw(cr, area.color(), &state.borrow(), (f64::from(w), f64::from(h)));
        });
    }

    let size = |w: &gtk::DrawingArea| (f64::from(w.width()), f64::from(w.height()));
    let motion = gtk::EventControllerMotion::new();
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        motion.connect_motion(move |m, x, y| {
            let Some(area) = m.widget().and_downcast::<gtk::DrawingArea>() else { return };
            {
                let mut s = state.borrow_mut();
                s.pointer = Some((x, y));
                s.shift = m.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                let cursor = match s.drag {
                    Drag::Line { vertical: true, .. } => "col-resize",
                    Drag::Line { .. } => "row-resize",
                    _ => match s.line_at(size(&area), x, y) {
                        Some((true, _)) => "col-resize",
                        Some(_) => "row-resize",
                        None => "crosshair",
                    },
                };
                area.set_cursor_from_name(Some(cursor));
            }
            refresh();
        });
    }
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        motion.connect_leave(move |_| {
            state.borrow_mut().pointer = None;
            refresh();
        });
    }
    canvas.add_controller(motion);

    let drag = gtk::GestureDrag::new();
    {
        let state = state.clone();
        drag.connect_drag_begin(move |g, x, y| {
            let Some(area) = g.widget().and_downcast::<gtk::DrawingArea>() else { return };
            area.grab_focus();
            let mut s = state.borrow_mut();
            let area = size(&area);
            s.drag = if let Some((vertical, boundary)) = s.line_at(area, x, y) {
                s.push();
                Drag::Line { vertical, boundary }
            } else {
                let (fx, fy) = s.fraction(area, x, y);
                s.grid.zone_at(fx, fy).map_or(Drag::None, |from| Drag::Select { from })
            };
        });
    }
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let (Some(area), Some((x, y))) = (g.widget().and_downcast::<gtk::DrawingArea>(), g.start_point()) else {
                return;
            };
            {
                let mut s = state.borrow_mut();
                let area = size(&area);
                let (fx, fy) = s.fraction(area, x + dx, y + dy);
                s.pointer = Some((x + dx, y + dy));
                match s.drag {
                    Drag::Line { vertical, boundary } => s.grid.move_line(vertical, boundary, if vertical { fx } else { fy }),
                    Drag::Select { from } if dx.hypot(dy) > 4.0 => {
                        if let Some(to) = s.grid.zone_at(fx, fy) {
                            s.selected = s.grid.closure(&[from, to]);
                        }
                    }
                    _ => {}
                }
            }
            refresh();
        });
    }
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        drag.connect_drag_end(move |g, dx, dy| {
            let (Some(area), Some((x, y))) = (g.widget().and_downcast::<gtk::DrawingArea>(), g.start_point()) else {
                return;
            };
            let mods = g.current_event_state();
            {
                let mut s = state.borrow_mut();
                let area = size(&area);
                match std::mem::replace(&mut s.drag, Drag::None) {
                    Drag::Line { .. } => {
                        if s.history.last() == Some(&s.grid) {
                            s.history.pop();
                        }
                    }
                    Drag::Select { from } if dx.hypot(dy) <= 4.0 => {
                        if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                            match s.selected.iter().position(|&i| i == from) {
                                Some(at) => drop(s.selected.remove(at)),
                                None => s.selected.push(from),
                            }
                        } else {
                            let (fx, fy) = s.fraction(area, x, y);
                            let vertical = !mods.contains(gdk::ModifierType::SHIFT_MASK);
                            let before = s.grid.clone();
                            if s.grid.split(from, vertical, if vertical { fx } else { fy }) {
                                s.history.push(before);
                                s.selected.clear();
                            }
                        }
                    }
                    _ => {}
                }
            }
            refresh();
        });
    }
    canvas.add_controller(drag);

    {
        let (state, refresh, canvas) = (state.clone(), refresh.clone(), canvas.clone());
        // A button that turns insensitive would drop focus out of the dialog,
        // taking Ctrl+Z with it, so the canvas takes focus back.
        undo.connect_clicked(move |_| {
            canvas.grab_focus();
            {
                let mut s = state.borrow_mut();
                if let Some(previous) = s.history.pop() {
                    s.grid = previous;
                    s.selected.clear();
                }
            }
            refresh();
        });
    }
    {
        let (state, refresh, canvas) = (state.clone(), refresh.clone(), canvas.clone());
        merge.connect_clicked(move |_| {
            canvas.grab_focus();
            {
                let mut s = state.borrow_mut();
                let before = s.grid.clone();
                let selected = std::mem::take(&mut s.selected);
                if s.grid.merge(&selected) {
                    s.history.push(before);
                }
            }
            refresh();
        });
    }
    {
        let (state, refresh, canvas) = (state.clone(), refresh.clone(), canvas.clone());
        even.connect_clicked(move |_| {
            canvas.grab_focus();
            {
                let mut s = state.borrow_mut();
                s.push();
                s.grid.columns.fill(1);
                s.grid.rows.fill(1);
            }
            refresh();
        });
    }
    {
        let (state, refresh, canvas) = (state.clone(), refresh.clone(), canvas.clone());
        reset.connect_clicked(move |_| {
            canvas.grab_focus();
            {
                let mut s = state.borrow_mut();
                s.push();
                s.grid = ZoneGrid::single();
                s.selected.clear();
            }
            refresh();
        });
    }

    // Capture phase so buttons don't swallow Ctrl+Z; the name field keeps its own undo.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (state, refresh, undo, name) = (state.clone(), refresh.clone(), undo.clone(), name.clone());
        keys.connect_key_pressed(move |keys, key, _, mods| {
            let typing = keys
                .widget()
                .and_downcast::<adw::Dialog>()
                .and_then(|d| d.focus())
                .is_some_and(|f| f.is_ancestor(&name));
            if matches!(key, gdk::Key::Shift_L | gdk::Key::Shift_R) {
                state.borrow_mut().shift = true;
                refresh();
            } else if !typing && mods.contains(gdk::ModifierType::CONTROL_MASK) && matches!(key, gdk::Key::z | gdk::Key::Z) {
                undo.emit_clicked();
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
    }
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        keys.connect_key_released(move |_, key, _, _| {
            if matches!(key, gdk::Key::Shift_L | gdk::Key::Shift_R) {
                state.borrow_mut().shift = false;
                refresh();
            }
        });
    }
    dialog.add_controller(keys);

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| {
            dialog.close();
        });
    }
    {
        let (dialog, ctx, state) = (dialog.clone(), ctx.clone(), state.clone());
        save.connect_clicked(move |_| {
            let new_name = name.text().trim().to_owned();
            let taken = existing.iter().any(|n| *n == new_name && Some(n) != original.as_ref());
            let problem = if new_name.is_empty() {
                Some("Give the layout a name.".to_owned())
            } else if ZoneLayout::is_built_in_key(&new_name) {
                Some(format!("“{new_name}” is the name of a built-in layout."))
            } else if taken {
                Some(format!("There is already a layout called “{new_name}”."))
            } else {
                None
            };
            if let Some(problem) = problem {
                error.set_label(&problem);
                error.set_visible(true);
                return;
            }
            let mut grid = state.borrow().grid.clone();
            grid.tidy();
            let old = original.clone();
            ctx.edit(|c| {
                let layout = CustomLayout::new(&new_name, grid);
                match old.as_ref().and_then(|o| c.zones.layouts.iter().position(|l| &l.name == o)) {
                    Some(i) => c.zones.layouts[i] = layout,
                    None => c.zones.layouts.push(layout),
                }
                if let Some(old) = old.filter(|o| *o != new_name) {
                    let renamed = ZoneLayout::Custom(new_name.clone());
                    for used in std::iter::once(&mut c.zones.layout).chain(c.zones.monitors.values_mut()) {
                        if *used == ZoneLayout::Custom(old.clone()) {
                            *used = renamed.clone();
                        }
                    }
                }
            });
            dialog.close();
            ctx.reload_ui();
        });
    }
    dialog.present(Some(&ctx.window()));
}
