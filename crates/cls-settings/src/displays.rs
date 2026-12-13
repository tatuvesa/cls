//! Settings → Displays: arrange outputs and change their mode, scale, rotation, adaptive
//! sync and colour. Changes go to Hyprland right away (after a short pause, so a drag or a
//! held spin button ends in one change), and a bar at the top asks whether to keep them,
//! reverting on its own after 15 seconds. Only with "Manage displays with CLS" on are they
//! saved (and the shell writes them to cls.lua); otherwise the page only shows the current
//! state.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use cls_config::{
    DisplayProfile, GAMUTS, NightLightMode, Output, TRANSFORMS, VRR_MODES, logical_size, parse_mode, parse_position,
    scale_presets,
};
use cls_hypr::{Monitor, displays};
use gtk4 as gtk;
use gtk4::{cairo, gdk, glib};

use crate::Ctx;
use crate::rows::{button_row, combo as row_combo, combo_row, entry, group, index_of, list_entry, spin, spin_row, switch, switch_row};

const KEEP_SECONDS: u32 = 15;
/// Wait this long after the last change before sending it to Hyprland.
const APPLY_DELAY: Duration = Duration::from_millis(700);
/// Space between the arrangement and the row of disabled or mirroring outputs (logical px).
const LANE_GAP: i64 = 240;
/// Pull towards a neighbour's edge within this many canvas pixels.
const SNAP_PX: f64 = 24.0;
const CANVAS_HEIGHT: i32 = 260;
const PAD: f64 = 16.0;

type Outputs = BTreeMap<String, Output>;

thread_local! {
    static CURRENT: RefCell<Option<Rc<Page>>> = const { RefCell::new(None) };
    /// Changes Hyprland runs that aren't kept yet. Lives outside the page, so the countdown
    /// still reverts them when the page is rebuilt meanwhile.
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

struct Pending {
    /// What was kept before the first unkept change: the revert target.
    saved: Outputs,
    /// What Hyprland runs now.
    applied: Outputs,
    left: u32,
    timer: Option<glib::SourceId>,
}

fn banner_text(left: u32) -> String {
    format!("Keep these display settings? They go back in {left} s.")
}

/// Count down to a revert, starting over when another change is applied meanwhile.
fn pending_start(ctx: &Ctx, kept: Outputs, applied: Outputs) {
    // A countdown already running keeps its revert target: what was kept before it.
    let saved = PENDING.with(|p| {
        p.borrow_mut().take().map(|old| {
            if let Some(id) = old.timer {
                id.remove();
            }
            old.saved
        })
    });
    let ctx_t = ctx.clone();
    let timer = glib::timeout_add_seconds_local(1, move || {
        let left = PENDING.with(|p| {
            let mut p = p.borrow_mut();
            let pending = p.as_mut()?;
            pending.left = pending.left.saturating_sub(1);
            if pending.left == 0 {
                // This source ends now; don't remove it again later.
                pending.timer = None;
            }
            Some(pending.left)
        });
        match left {
            Some(0) => {
                pending_revert(&ctx_t);
                glib::ControlFlow::Break
            }
            Some(left) => {
                ctx_t.banner().set_title(&banner_text(left));
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        }
    });
    PENDING.with(|p| {
        *p.borrow_mut() = Some(Pending { saved: saved.unwrap_or(kept), applied, left: KEEP_SECONDS, timer: Some(timer) });
    });
    let banner = ctx.banner();
    banner.set_title(&banner_text(KEEP_SECONDS));
    banner.set_button_label(Some("Keep"));
    banner.set_revealed(true);
}

pub fn has_pending() -> bool {
    PENDING.with(|p| p.borrow().is_some())
}

/// Keep what Hyprland runs now (the banner's button).
pub fn pending_keep(ctx: &Ctx) {
    let Some(pending) = PENDING.with(|p| p.borrow_mut().take()) else { return };
    if let Some(id) = pending.timer {
        id.remove();
    }
    ctx.banner().set_revealed(false);
    let applied = pending.applied;
    ctx.edit(|c| c.displays.outputs.extend(applied.clone()));
    ctx.toast("Display settings kept");
    if let Some(page) = CURRENT.with(|c| c.borrow().clone()) {
        {
            let mut s = page.state.borrow_mut();
            s.saved.extend(applied.clone());
            s.staged = s.saved.clone();
        }
        page.refresh_monitors();
    }
}

/// Put back what was kept before (the countdown ran out, "Revert", or the window closes).
pub fn pending_revert(ctx: &Ctx) {
    let Some(pending) = PENDING.with(|p| p.borrow_mut().take()) else { return };
    if let Some(id) = pending.timer {
        id.remove();
    }
    ctx.banner().set_revealed(false);
    let back: Outputs =
        pending.saved.iter().filter(|(k, v)| pending.applied.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
    if let Err(e) = displays::apply(&back) {
        ctx.toast(&format!("Reverting failed: {e}"));
    } else {
        ctx.toast("Display settings reverted");
    }
    if let Some(page) = CURRENT.with(|c| c.borrow().clone()) {
        {
            let mut s = page.state.borrow_mut();
            s.staged = s.saved.clone();
        }
        page.refresh_monitors();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// Canvas transform: canvas = (logical - origin) * factor + PAD.
#[derive(Clone, Copy)]
struct View {
    factor: f64,
    origin: (f64, f64),
    shift: (f64, f64),
}

impl View {
    fn to_canvas(self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.origin.0) * self.factor + self.shift.0, (y - self.origin.1) * self.factor + self.shift.1)
    }

    fn to_logical(self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.shift.0) / self.factor + self.origin.0, (y - self.shift.1) / self.factor + self.origin.1)
    }
}

struct Placed {
    name: String,
    rect: Rect,
    /// Part of the arrangement (enabled and not mirroring).
    arranged: bool,
    note: String,
}

struct Drag {
    name: String,
    start: (i64, i64),
    now: (i64, i64),
    view: View,
    valid: bool,
}

struct State {
    managed: bool,
    monitors: Vec<Monitor>,
    /// Applied and kept: the config when managed, else the live state.
    saved: Outputs,
    staged: Outputs,
    selected: String,
    drag: Option<Drag>,
}

impl State {
    fn monitor(&self, name: &str) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.name == name)
    }

    fn output(&self, name: &str) -> Output {
        self.staged
            .get(name)
            .cloned()
            .or_else(|| self.monitor(name).map(displays::current))
            .unwrap_or_default()
    }

    fn size(&self, name: &str, o: &Output) -> (i64, i64) {
        displays::mode_size(o, self.monitor(name))
            .map(|(w, h)| logical_size(w, h, o.scale, o.transform))
            .unwrap_or((1920, 1080))
    }

    fn position(&self, name: &str, o: &Output) -> (i64, i64) {
        if let Some(d) = self.drag.as_ref().filter(|d| d.name == name) {
            return d.now;
        }
        parse_position(&o.position).unwrap_or_else(|| self.monitor(name).map_or((0, 0), |m| (m.x, m.y)))
    }

    /// Every connected output: the arrangement first, then a lane below it for outputs
    /// that are off or mirroring.
    fn layout(&self) -> Vec<Placed> {
        let mut placed = Vec::new();
        let mut lane = Vec::new();
        for m in &self.monitors {
            let o = self.output(&m.name);
            let (w, h) = self.size(&m.name, &o);
            if o.enabled && o.mirror.is_empty() {
                let (x, y) = self.position(&m.name, &o);
                placed.push(Placed { name: m.name.clone(), rect: Rect { x, y, w, h }, arranged: true, note: String::new() });
            } else {
                let note = if o.enabled { format!("mirrors {}", o.mirror) } else { "off".into() };
                lane.push((m.name.clone(), w, h, note));
            }
        }
        let left = placed.iter().map(|p| p.rect.x).min().unwrap_or(0);
        let bottom = placed.iter().map(|p| p.rect.y + p.rect.h).max().map_or(0, |b| b + LANE_GAP);
        let mut x = left;
        for (name, w, h, note) in lane {
            placed.push(Placed { name, rect: Rect { x, y: bottom, w, h }, arranged: false, note });
            x += w + LANE_GAP;
        }
        placed
    }

    fn arranged_except(&self, name: &str) -> Vec<Rect> {
        self.layout().into_iter().filter(|p| p.arranged && p.name != name).map(|p| p.rect).collect()
    }
}

fn fit(placed: &[Placed], width: f64, height: f64) -> View {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in placed {
        x0 = x0.min(p.rect.x as f64);
        y0 = y0.min(p.rect.y as f64);
        x1 = x1.max((p.rect.x + p.rect.w) as f64);
        y1 = y1.max((p.rect.y + p.rect.h) as f64);
    }
    if placed.is_empty() {
        (x0, y0, x1, y1) = (0.0, 0.0, 1920.0, 1080.0);
    }
    let factor = ((width - 2.0 * PAD) / (x1 - x0)).min((height - 2.0 * PAD) / (y1 - y0)).max(0.001);
    let shift = ((width - (x1 - x0) * factor) / 2.0, (height - (y1 - y0) * factor) / 2.0);
    View { factor, origin: (x0, y0), shift }
}

/// Where a dragged output lands. It is pulled onto nearby edges of the others (the same
/// rule DMS uses), and pushed out to the nearest free side if it would overlap one.
/// None when no free spot is near.
fn snap(others: &[Rect], x: i64, y: i64, w: i64, h: i64, threshold: i64) -> Option<(i64, i64)> {
    let mut best = ((x, threshold), (y, threshold));
    for o in others {
        for cx in [o.x - w, o.x + o.w, o.x, o.x + o.w - w] {
            if (cx - x).abs() < best.0.1 {
                best.0 = (cx, (cx - x).abs());
            }
        }
        for cy in [o.y - h, o.y + o.h, o.y, o.y + o.h - h] {
            if (cy - y).abs() < best.1.1 {
                best.1 = (cy, (cy - y).abs());
            }
        }
    }
    let free = |&(x, y): &(i64, i64)| !others.iter().any(|o| Rect { x, y, w, h }.overlaps(o));
    let (sx, sy) = (best.0.0, best.1.0);
    if let Some(spot) = [(sx, sy), (sx, y), (x, sy)].into_iter().find(free) {
        return Some(spot);
    }
    others
        .iter()
        .flat_map(|o| [(o.x - w, sy), (o.x + o.w, sy), (sx, o.y - h), (sx, o.y + o.h)])
        .filter(free)
        .min_by_key(|&(cx, cy)| (cx - x).abs() + (cy - y).abs())
}

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    Page::build(ctx)
}

struct Page {
    ctx: Ctx,
    state: RefCell<State>,
    canvas: gtk::DrawingArea,
    undo: gtk::Button,
    /// The pause before a change goes to Hyprland.
    apply_timer: RefCell<Option<glib::SourceId>>,
    details: adw::PreferencesGroup,
    detail_rows: RefCell<Vec<gtk::Widget>>,
    rebuild_pending: Cell<bool>,
}

impl Page {
    fn build(ctx: &Ctx) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::new();
        let monitors = cls_hypr::monitors_all().unwrap_or_default();
        let managed = ctx.get(|c| c.displays.managed);
        let mut saved: Outputs = displays::current_all(&monitors);
        if managed {
            ctx.get(|c| {
                for (name, o) in &c.displays.outputs {
                    if saved.contains_key(name) {
                        saved.insert(name.clone(), o.clone());
                    }
                }
            });
        }
        // Unkept changes from before this page was rebuilt are what Hyprland runs.
        let mut staged = saved.clone();
        PENDING.with(|p| {
            if let Some(p) = p.borrow().as_ref() {
                staged.extend(p.applied.clone());
            }
        });
        let selected = monitors
            .iter()
            .find(|m| m.focused)
            .or(monitors.first())
            .map(|m| m.name.clone())
            .unwrap_or_default();

        page.add(&intro(ctx, managed));

        if monitors.is_empty() {
            let g = group("No displays", Some("Hyprland did not report any outputs. Is it running?"));
            page.add(&g);
            return page;
        }

        let canvas = gtk::DrawingArea::builder()
            .content_height(CANVAS_HEIGHT)
            .hexpand(true)
            .focusable(true)
            .css_classes(["card"])
            .build();
        let undo = gtk::Button::builder().label("Revert").tooltip_text("Go back to the kept settings").build();
        let identify = gtk::Button::builder().label("Identify").tooltip_text("Show each output's name on it").build();
        let buttons = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(false)
            .homogeneous(false)
            .min_children_per_line(1)
            .max_children_per_line(3)
            .column_spacing(6)
            .row_spacing(6)
            .margin_top(8)
            .halign(gtk::Align::End)
            .build();
        for b in [&identify, &undo] {
            let child = gtk::FlowBoxChild::builder().focusable(false).child(b).build();
            buttons.insert(&child, -1);
        }
        let arrangement = group(
            "Arrangement",
            Some("Drag a display to move it; it snaps to the edges of the others. Click one to change it below."),
        );
        arrangement.add(&canvas);
        arrangement.add(&buttons);
        page.add(&arrangement);

        let this = Rc::new(Page {
            ctx: ctx.clone(),
            state: RefCell::new(State { managed, monitors, staged, saved, selected, drag: None }),
            canvas: canvas.clone(),
            undo: undo.clone(),
            apply_timer: RefCell::new(None),
            details: adw::PreferencesGroup::new(),
            detail_rows: RefCell::default(),
            rebuild_pending: Cell::new(false),
        });

        identify.connect_clicked(|_| identify_outputs());
        let weak = Rc::downgrade(&this);
        undo.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else { return };
            if let Some(id) = p.apply_timer.borrow_mut().take() {
                id.remove();
            }
            if has_pending() {
                pending_revert(&p.ctx);
            } else {
                let mut s = p.state.borrow_mut();
                s.staged = s.saved.clone();
                drop(s);
                p.changed(true);
            }
        });

        this.setup_canvas();
        page.add(&this.details);
        if let Some(g) = forgotten(ctx, &this.state.borrow()) {
            page.add(&g);
        }
        page.add(&profiles_group(ctx, &this));
        page.add(&night_light_group(ctx));
        page.add(&dim_and_blackout_group(ctx));
        this.rebuild_details_now();
        this.update_buttons();
        // Widgets only hold weak references to the page state. Only one Displays page
        // exists at a time, so the previous one (from before a reload) is dropped here.
        CURRENT.with(|c| *c.borrow_mut() = Some(this));
        page
    }

    fn setup_canvas(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.canvas.set_draw_func(move |area, cr, w, h| {
            if let Some(p) = weak.upgrade() {
                let _ = draw(cr, area.color(), &p.state.borrow(), f64::from(w), f64::from(h));
            }
        });

        let drag = gtk::GestureDrag::new();
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |g, x, y| {
            let Some(p) = weak.upgrade() else { return };
            p.canvas.grab_focus();
            let (w, h) = (f64::from(p.canvas.width()), f64::from(p.canvas.height()));
            let mut s = p.state.borrow_mut();
            let placed = s.layout();
            let view = fit(&placed, w, h);
            let (lx, ly) = view.to_logical(x, y);
            let hit = placed.iter().rev().find(|q| {
                let r = q.rect;
                lx >= r.x as f64 && ly >= r.y as f64 && lx < (r.x + r.w) as f64 && ly < (r.y + r.h) as f64
            });
            let Some(hit) = hit else {
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            };
            let changed = s.selected != hit.name;
            s.selected = hit.name.clone();
            if s.managed && hit.arranged {
                let start = (hit.rect.x, hit.rect.y);
                s.drag = Some(Drag { name: hit.name.clone(), start, now: start, view, valid: true });
            }
            drop(s);
            if changed {
                p.schedule_rebuild();
            }
            p.canvas.queue_draw();
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |_, dx, dy| {
            let Some(p) = weak.upgrade() else { return };
            let mut s = p.state.borrow_mut();
            let Some(d) = s.drag.as_ref() else { return };
            let (name, start, view) = (d.name.clone(), d.start, d.view);
            let o = s.output(&name);
            let (w, h) = s.size(&name, &o);
            let raw = (start.0 + (dx / view.factor).round() as i64, start.1 + (dy / view.factor).round() as i64);
            let others = s.arranged_except(&name);
            let threshold = (SNAP_PX / view.factor).round() as i64;
            let (now, valid) = match snap(&others, raw.0, raw.1, w, h, threshold) {
                Some(spot) => (spot, true),
                None => (raw, false),
            };
            if let Some(d) = s.drag.as_mut() {
                d.now = now;
                d.valid = valid;
            }
            drop(s);
            p.canvas.queue_draw();
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            let Some(p) = weak.upgrade() else { return };
            let Some(d) = p.state.borrow_mut().drag.take() else { return };
            if d.valid && d.now != d.start {
                let mut s = p.state.borrow_mut();
                let mut o = s.output(&d.name);
                o.position = format!("{}x{}", d.now.0, d.now.1);
                s.staged.insert(d.name.clone(), o);
                drop(s);
                p.changed(true);
            } else {
                p.canvas.queue_draw();
            }
        });
        self.canvas.add_controller(drag);
    }

    /// Change the selected output. Outputs touching its right or bottom edge move along
    /// when its size changes, so the arrangement keeps no gaps or overlaps.
    fn edit(self: &Rc<Self>, rebuild: bool, f: impl FnOnce(&mut Output)) {
        let mut s = self.state.borrow_mut();
        let name = s.selected.clone();
        let before = s.output(&name);
        let mut after = before.clone();
        f(&mut after);
        if after == before {
            return;
        }
        let old = (s.position(&name, &before), s.size(&name, &before));
        let new = s.size(&name, &after);
        if before.enabled && before.mirror.is_empty() && old.1 != new {
            let ((x, y), (w, h)) = old;
            for m in s.monitors.clone() {
                if m.name == name {
                    continue;
                }
                let mut o = s.output(&m.name);
                let Some((ox, oy)) = parse_position(&o.position) else { continue };
                let moved = (
                    if (ox - (x + w)).abs() <= 1 { ox + new.0 - w } else { ox },
                    if (oy - (y + h)).abs() <= 1 { oy + new.1 - h } else { oy },
                );
                if moved != (ox, oy) {
                    o.position = format!("{}x{}", moved.0, moved.1);
                    s.staged.insert(m.name.clone(), o);
                }
            }
        }
        s.staged.insert(name, after);
        drop(s);
        self.changed(rebuild);
    }

    fn changed(self: &Rc<Self>, rebuild: bool) {
        self.canvas.queue_draw();
        self.update_buttons();
        if rebuild {
            self.schedule_rebuild();
        }
        self.schedule_apply();
    }

    fn update_buttons(&self) {
        let s = self.state.borrow();
        self.undo.set_sensitive(s.managed && (s.staged != s.saved || has_pending()));
    }

    /// What Hyprland runs now: the unkept changes over the kept settings.
    fn live(s: &State) -> Outputs {
        let mut live = s.saved.clone();
        PENDING.with(|p| {
            if let Some(p) = p.borrow().as_ref() {
                live.extend(p.applied.clone());
            }
        });
        live
    }

    /// Send the change to Hyprland once edits pause.
    fn schedule_apply(self: &Rc<Self>) {
        if let Some(id) = self.apply_timer.borrow_mut().take() {
            id.remove();
        }
        {
            let s = self.state.borrow();
            if !s.managed || s.drag.is_some() || s.staged == Self::live(&s) {
                return;
            }
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(APPLY_DELAY, move || {
            if let Some(p) = weak.upgrade() {
                // This source is done; forget it before anything can try to remove it.
                p.apply_timer.borrow_mut().take();
                p.apply();
            }
        });
        *self.apply_timer.borrow_mut() = Some(id);
    }

    /// Rebuild the details group after the current signal handler returns (its widgets
    /// may be the ones being replaced).
    fn schedule_rebuild(self: &Rc<Self>) {
        if self.rebuild_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.rebuild_pending.set(false);
                p.rebuild_details_now();
            }
        });
    }

    /// Swap the rows rather than the group, so the page keeps its scroll position.
    fn rebuild_details_now(self: &Rc<Self>) {
        for row in self.detail_rows.borrow_mut().drain(..) {
            self.details.remove(&row);
        }
        let rows = self.fill_details(&self.details);
        *self.detail_rows.borrow_mut() = rows;
    }

    /// Fill the details group for the selected output, recording the rows added.
    fn fill_details(self: &Rc<Self>, g: &adw::PreferencesGroup) -> Vec<gtk::Widget> {
        let mut rows: Vec<gtk::Widget> = Vec::new();
        let mut add = |w: &gtk::Widget| {
            g.add(w);
            rows.push(w.clone());
        };
        let s = self.state.borrow();
        let name = s.selected.clone();
        let o = s.output(&name);
        let m = s.monitor(&name).cloned().unwrap_or_default();
        let model = [m.make.as_str(), m.model.as_str()].join(" ").trim().to_owned();
        g.set_title(&name);
        g.set_description(Some(&model).filter(|d| !d.is_empty()).map(String::as_str));
        g.set_sensitive(s.managed);
        let enabled_count = s.monitors.iter().filter(|m| s.output(&m.name).enabled).count();

        let weak = Rc::downgrade(self);
        let enabled = switch_row("Enabled", "", o.enabled, Output::default().enabled, move |on| {
            if let Some(p) = weak.upgrade() {
                p.edit(true, |o| o.enabled = on);
            }
        });
        enabled.set_sensitive(!o.enabled || enabled_count > 1);
        if o.enabled && enabled_count <= 1 {
            enabled.set_subtitle("The only display that is on");
        }
        add(enabled.upcast_ref());
        if !o.enabled {
            return rows;
        }

        // Resolution, then the refresh rates of that resolution.
        let modes = displays::modes(&m);
        let mut sizes: Vec<(u32, u32)> = Vec::new();
        for (w, h, _) in modes.iter().filter_map(|s| parse_mode(s)) {
            if !sizes.contains(&(w, h)) {
                sizes.push((w, h));
            }
        }
        let current = parse_mode(&o.mode);
        if let Some((w, h, _)) = current
            && !sizes.contains(&(w, h))
        {
            sizes.push((w, h));
        }
        sizes.sort_by_key(|&(w, h)| std::cmp::Reverse(u64::from(w) * u64::from(h)));
        const KEYWORDS: [(&str, &str); 3] =
            [("preferred", "Preferred"), ("highrr", "Highest refresh rate"), ("highres", "Highest resolution")];
        let mut labels: Vec<String> = KEYWORDS.iter().map(|(_, l)| l.to_string()).collect();
        labels.extend(sizes.iter().map(|(w, h)| format!("{w} × {h}")));
        let selected = KEYWORDS
            .iter()
            .position(|(k, _)| *k == o.mode)
            .or_else(|| current.and_then(|(w, h, _)| sizes.iter().position(|s| *s == (w, h)).map(|i| i + 3)))
            .unwrap_or(0);
        let weak = Rc::downgrade(self);
        let (sizes_c, modes_c) = (sizes.clone(), modes.clone());
        add(&combo("Resolution", "", &labels, selected, Some(0), move |i| {
            let Some(p) = weak.upgrade() else { return };
            let mode = match i.checked_sub(3) {
                None => KEYWORDS[i].0.to_owned(),
                Some(i) => {
                    let (w, h) = sizes_c[i];
                    let wanted = current.and_then(|c| c.2);
                    best_mode(&modes_c, w, h, wanted).unwrap_or_else(|| format!("{w}x{h}"))
                }
            };
            p.edit(true, |o| o.mode = mode);
        }));

        if let Some((w, h, refresh)) = current {
            let mut rates: Vec<(String, f64)> = modes
                .iter()
                .filter_map(|s| match parse_mode(s) {
                    Some((mw, mh, Some(r))) if (mw, mh) == (w, h) => Some((s.clone(), r)),
                    _ => None,
                })
                .collect();
            if !rates.iter().any(|(s, _)| *s == o.mode) {
                rates.push((o.mode.clone(), refresh.unwrap_or(0.0)));
            }
            rates.sort_by(|a, b| b.1.total_cmp(&a.1));
            let labels: Vec<String> =
                rates.iter().map(|(_, r)| if *r > 0.0 { format!("{} Hz", trim(*r, 2)) } else { "Default".into() }).collect();
            let selected = rates.iter().position(|(s, _)| *s == o.mode).unwrap_or(0);
            let weak = Rc::downgrade(self);
            add(&combo("Refresh rate", "", &labels, selected, None, move |i| {
                if let Some(p) = weak.upgrade() {
                    let mode = rates[i].0.clone();
                    p.edit(true, |o| o.mode = mode);
                }
            }));
        }

        // Scale: only values that give whole logical pixels, as Hyprland requires.
        let mut scales = vec![0.0];
        if let Some((w, h)) = displays::mode_size(&o, Some(&m)) {
            scales.extend(scale_presets(w, h));
        }
        if !scales.iter().any(|s| (s - o.scale).abs() < 1e-6) {
            scales.push(o.scale);
            scales.sort_by(f64::total_cmp);
        }
        let labels: Vec<String> = scales
            .iter()
            .map(|&scale| {
                if scale == 0.0 {
                    return "Automatic".into();
                }
                match displays::mode_size(&o, Some(&m)) {
                    Some((w, h)) => {
                        let (lw, lh) = logical_size(w, h, scale, 0);
                        format!("{}× · {lw} × {lh}", trim(scale, 3))
                    }
                    None => format!("{}×", trim(scale, 3)),
                }
            })
            .collect();
        let selected = scales.iter().position(|s| (s - o.scale).abs() < 1e-6).unwrap_or(0);
        let weak = Rc::downgrade(self);
        add(&combo("Scale", "", &labels, selected, Some(0), move |i| {
            if let Some(p) = weak.upgrade() {
                let scale = scales[i];
                p.edit(true, |o| o.scale = scale);
            }
        }));

        let labels: Vec<String> = TRANSFORMS.iter().map(|t| t.to_string()).collect();
        let weak = Rc::downgrade(self);
        add(&combo("Rotation", "", &labels, usize::from(o.transform.min(7)), Some(0), move |i| {
            if let Some(p) = weak.upgrade() {
                p.edit(true, |o| o.transform = i as u8);
            }
        }));

        // Position, for exact numbers. The canvas above does the same by dragging.
        if o.mirror.is_empty() {
            let (x, y) = s.position(&name, &o);
            for (axis, title, value) in [(0, "Position X", x), (1, "Position Y", y)] {
                let row = adw::SpinRow::with_range(-32768.0, 32768.0, 1.0);
                row.set_title(title);
                row.set_subtitle("Logical pixels");
                row.set_digits(0);
                row.set_value(value as f64);
                let weak = Rc::downgrade(self);
                row.connect_value_notify(move |r| {
                    let Some(p) = weak.upgrade() else { return };
                    let v = r.value() as i64;
                    let (cx, cy) = {
                        let s = p.state.borrow();
                        let o = s.output(&s.selected);
                        s.position(&s.selected, &o)
                    };
                    let (nx, ny) = if axis == 0 { (v, cy) } else { (cx, v) };
                    p.edit(false, |o| o.position = format!("{nx}x{ny}"));
                });
                add(row.upcast_ref());
            }
        }

        let others: Vec<String> = s
            .monitors
            .iter()
            .filter(|other| other.name != name && s.output(&other.name).mirror.is_empty())
            .map(|other| other.name.clone())
            .collect();
        if !others.is_empty() || !o.mirror.is_empty() {
            let mut labels = vec!["Off".to_owned()];
            labels.extend(others.iter().cloned());
            if !o.mirror.is_empty() && !others.contains(&o.mirror) {
                labels.push(o.mirror.clone());
            }
            let selected = labels.iter().position(|l| *l == o.mirror).unwrap_or(0);
            let weak = Rc::downgrade(self);
            let names = labels.clone();
            add(&combo("Mirror", "Show the same picture as another display", &labels, selected, Some(0), move |i| {
                if let Some(p) = weak.upgrade() {
                    let mirror = if i == 0 { String::new() } else { names[i].clone() };
                    p.edit(true, |o| o.mirror = mirror);
                }
            }));
        }

        let labels: Vec<String> = VRR_MODES.iter().map(|(_, l)| l.to_string()).collect();
        let selected = VRR_MODES.iter().position(|(v, _)| *v == o.vrr).unwrap_or(0);
        let subtitle = if m.hardware_details.vrr_capable {
            "Hyprland default follows misc:vrr in your Hyprland config"
        } else {
            "This display does not report adaptive sync support"
        };
        let weak = Rc::downgrade(self);
        let default = VRR_MODES.iter().position(|(v, _)| *v == Output::default().vrr);
        add(&combo("Adaptive sync (VRR)", subtitle, &labels, selected, default, move |i| {
            if let Some(p) = weak.upgrade() {
                p.edit(true, |o| o.vrr = VRR_MODES[i].0);
            }
        }));

        let weak = Rc::downgrade(self);
        let ten = switch_row("10-bit colour", "", o.bitdepth == 10, Output::default().bitdepth == 10, move |on| {
            if let Some(p) = weak.upgrade() {
                p.edit(true, |o| o.bitdepth = if on { 10 } else { 8 });
            }
        });
        add(ten.upcast_ref());

        let labels: Vec<String> = GAMUTS.iter().map(|(_, l)| l.to_string()).collect();
        let selected = GAMUTS.iter().position(|(k, _)| *k == o.cm).unwrap_or(0);
        let subtitle = match (o.is_hdr(), m.hardware_details.hdr) {
            (true, false) => "This display does not report HDR support, so Hyprland falls back to sRGB",
            (true, true) => "HDR in Hyprland is experimental",
            _ => "",
        };
        let weak = Rc::downgrade(self);
        let default = GAMUTS.iter().position(|(k, _)| *k == Output::default().cm);
        add(&combo("Colour gamut", subtitle, &labels, selected, default, move |i| {
            if let Some(p) = weak.upgrade() {
                p.edit(true, |o| o.cm = GAMUTS[i].0.to_owned());
            }
        }));

        if o.is_hdr() {
            for (title, value, range, set) in [
                ("SDR brightness", o.sdr_brightness, (0.5, 3.0), (|o: &mut Output, v| o.sdr_brightness = v) as fn(&mut Output, f64)),
                ("SDR saturation", o.sdr_saturation, (0.0, 2.0), |o: &mut Output, v| o.sdr_saturation = v),
            ] {
                let weak = Rc::downgrade(self);
                let row = spin_row(title, "For SDR windows while HDR is on", (range.0, range.1, 0.05), 2, value, 1.0, move |v| {
                    let v = (v * 100.0).round() / 100.0;
                    if let Some(p) = weak.upgrade() {
                        p.edit(false, |o| set(o, v));
                    }
                });
                add(row.upcast_ref());
            }
        }
        rows
    }

    /// Send what changed to Hyprland and count down to a revert unless it's kept.
    fn apply(self: &Rc<Self>) {
        let (changed, live, saved, staged) = {
            let s = self.state.borrow();
            let live = Self::live(&s);
            let changed: Outputs =
                s.staged.iter().filter(|(k, v)| live.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
            (changed, live, s.saved.clone(), s.staged.clone())
        };
        if changed.is_empty() {
            return;
        }
        if let Err(e) = displays::apply(&changed) {
            self.ctx.toast(&format!("Hyprland refused the change: {e}"));
            let back: Outputs = changed.keys().filter_map(|k| live.get(k).map(|v| (k.clone(), v.clone()))).collect();
            let _ = displays::apply(&back);
            self.state.borrow_mut().staged = live;
            self.refresh_monitors();
            return;
        }
        let applied: Outputs = staged.into_iter().filter(|(k, v)| saved.get(k) != Some(v)).collect();
        if applied.is_empty() {
            // Back to exactly what's kept: nothing to confirm.
            if let Some(pending) = PENDING.with(|p| p.borrow_mut().take())
                && let Some(id) = pending.timer
            {
                id.remove();
            }
            self.ctx.banner().set_revealed(false);
        } else {
            pending_start(&self.ctx, saved, applied);
        }
        self.update_buttons();
        self.refresh_monitors();
    }

    /// Read the outputs again once Hyprland has settled (positions of automatically placed
    /// outputs and the reported state may change).
    fn refresh_monitors(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(400), move || {
            let Some(p) = weak.upgrade() else { return };
            if let Ok(monitors) = cls_hypr::monitors_all() {
                p.state.borrow_mut().monitors = monitors;
            }
            p.changed(true);
        });
    }
}

/// A combo row; with a `default` index it gets a reset button.
fn combo(
    title: &str,
    subtitle: &str,
    labels: &[String],
    selected: usize,
    default: Option<usize>,
    on: impl Fn(usize) + 'static,
) -> gtk::Widget {
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    if let Some(default) = default {
        return combo_row(title, subtitle, &labels, selected, default, on).upcast();
    }
    let row = adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&labels)).selected(selected as u32).build();
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    row.connect_selected_notify(move |r| on(r.selected() as usize));
    row.upcast()
}

/// The reported mode of this size closest to `refresh`, else the fastest.
fn best_mode(modes: &[String], w: u32, h: u32, refresh: Option<f64>) -> Option<String> {
    let of_size = modes.iter().filter_map(|s| match parse_mode(s) {
        Some((mw, mh, Some(r))) if (mw, mh) == (w, h) => Some((s, r)),
        _ => None,
    });
    match refresh {
        Some(want) => of_size.min_by(|a, b| (a.1 - want).abs().total_cmp(&(b.1 - want).abs())),
        None => of_size.max_by(|a, b| a.1.total_cmp(&b.1)),
    }
    .map(|(s, _)| s.clone())
}

fn trim(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_owned()
}

/// The switch that hands displays to CLS, and a note about other monitor lines.
fn intro(ctx: &Ctx, managed: bool) -> adw::PreferencesGroup {
    let g = group(
        "Displays",
        Some(
            "Change resolution, refresh rate, scale, rotation, adaptive sync and colour, and arrange your displays. \
             Changes apply at once and go back after 15 seconds unless you keep them.",
        ),
    );
    let switch = adw::SwitchRow::builder()
        .title("Manage displays with CLS")
        .subtitle(
            "Writes monitor lines to cls.lua, starting from your current setup. When off, your Hyprland config \
             decides and this page is read-only.",
        )
        .active(managed)
        .build();
    let ctx_c = ctx.clone();
    switch.connect_active_notify(move |r| {
        let on = r.is_active();
        let monitors = cls_hypr::monitors_all().unwrap_or_default();
        ctx_c.edit(|c| {
            c.displays.managed = on;
            if on {
                // Start from what Hyprland runs now, so turning this on changes nothing.
                c.displays.outputs.extend(displays::current_all(&monitors));
            }
        });
        ctx_c.toast(if on {
            "CLS now manages your displays"
        } else {
            "Your Hyprland config's monitor lines are in charge again"
        });
        ctx_c.reload_ui();
    });
    g.add(&switch);

    let lines = other_monitor_lines();
    if !lines.is_empty() {
        let expander = adw::ExpanderRow::builder()
            .title("Monitor lines in your Hyprland config")
            .subtitle(if managed {
                "cls.lua overrides these for the same outputs when it loads after them"
            } else {
                "These set up your displays now"
            })
            .build();
        for (file, line, text) in lines.iter().take(20) {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(text).as_str())
                .subtitle(format!("{}:{line}", file.display()))
                .title_lines(2)
                .css_classes(["monospace"])
                .build();
            expander.add_row(&row);
        }
        g.add(&expander);
    }
    g
}

/// Saved settings for outputs that are not connected now.
fn forgotten(ctx: &Ctx, s: &State) -> Option<adw::PreferencesGroup> {
    if !s.managed {
        return None;
    }
    let names: Vec<String> = ctx.get(|c| {
        c.displays.outputs.keys().filter(|k| s.monitor(k).is_none()).cloned().collect()
    });
    if names.is_empty() {
        return None;
    }
    let g = group("Not connected", Some("Their settings are used again when they come back."));
    for name in names {
        let row = adw::ActionRow::builder().title(name.as_str()).build();
        let button = gtk::Button::builder().label("Forget").valign(gtk::Align::Center).build();
        let ctx = ctx.clone();
        button.connect_clicked(move |_| {
            ctx.edit(|c| {
                c.displays.outputs.remove(&name);
            });
            ctx.reload_ui();
        });
        row.add_suffix(&button);
        g.add(&row);
    }
    Some(g)
}

/// `hl.monitor(` and `monitor =` lines in the Hyprland config directory, outside CLS's own files.
fn other_monitor_lines() -> Vec<(PathBuf, usize, String)> {
    let Some(dir) = cls_config::config_dir().parent().map(|p| p.join("hypr")) else { return Vec::new() };
    let mut files = Vec::new();
    collect(&dir, 3, &mut files);
    files.sort();
    let mut found = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            let lua = t.contains("hl.monitor(") && !t.starts_with("--");
            let conf = t.starts_with("monitor") && t.contains('=') && !t.starts_with('#');
            if lua || conf {
                let shown = file.strip_prefix(&dir).map(|p| Path::new("hypr").join(p)).unwrap_or(file.clone());
                found.push((shown, i + 1, t.to_owned()));
            }
        }
    }
    found
}

fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, out);
            }
        } else if name.ends_with(".lua") || name.ends_with(".conf") {
            out.push(path);
        }
    }
}

fn identify_outputs() {
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("cls"))).filter(|p| p.exists());
    let program = exe.unwrap_or_else(|| PathBuf::from("cls"));
    if let Ok(mut child) = std::process::Command::new(program).args(["ipc", "displays", "identify"]).spawn() {
        // Reap it without blocking the UI.
        std::thread::spawn(move || child.wait());
    }
}

fn draw(cr: &cairo::Context, fg: gdk::RGBA, s: &State, w: f64, h: f64) -> Result<(), cairo::Error> {
    let placed = s.layout();
    let view = s.drag.as_ref().map(|d| d.view).unwrap_or_else(|| fit(&placed, w, h));
    let paint = |alpha: f64| cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), f64::from(fg.alpha()) * alpha);
    let rounded = |x: f64, y: f64, w: f64, h: f64, r: f64| {
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        cr.new_sub_path();
        cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
        cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
        cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
        cr.arc(x + r, y + r, r, PI, 1.5 * PI);
        cr.close_path();
    };
    for p in &placed {
        let (x, y) = view.to_canvas(p.rect.x as f64, p.rect.y as f64);
        let (rw, rh) = (p.rect.w as f64 * view.factor, p.rect.h as f64 * view.factor);
        let selected = p.name == s.selected;
        let dragging = s.drag.as_ref().is_some_and(|d| d.name == p.name);
        let invalid = s.drag.as_ref().is_some_and(|d| d.name == p.name && !d.valid);
        rounded(x + 2.0, y + 2.0, rw - 4.0, rh - 4.0, 6.0);
        paint(match (selected, p.arranged) {
            (true, _) => 0.28,
            (false, true) => 0.12,
            (false, false) => 0.04,
        });
        cr.fill_preserve()?;
        if !p.arranged {
            cr.set_dash(&[5.0, 4.0], 0.0);
        }
        cr.set_line_width(if selected { 2.5 } else { 1.2 });
        paint(if invalid { 0.3 } else if selected || dragging { 0.9 } else { 0.5 });
        cr.stroke()?;
        cr.set_dash(&[], 0.0);

        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        let size = (rh / 5.0).clamp(10.0, 18.0);
        cr.set_font_size(size);
        let title = if p.note.is_empty() { p.name.clone() } else { format!("{} ({})", p.name, p.note) };
        let ext = cr.text_extents(&title)?;
        paint(0.95);
        cr.move_to(x + (rw - ext.width()) / 2.0 - ext.x_bearing(), y + rh / 2.0);
        cr.show_text(&title)?;
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        cr.set_font_size(size * 0.75);
        let sub = format!("{} × {}", p.rect.w, p.rect.h);
        let ext = cr.text_extents(&sub)?;
        paint(0.7);
        cr.move_to(x + (rw - ext.width()) / 2.0 - ext.x_bearing(), y + rh / 2.0 + size * 1.2);
        cr.show_text(&sub)?;
    }
    Ok(())
}

fn profiles_group(ctx: &Ctx, page: &Rc<Page>) -> adw::PreferencesGroup {
    let g = group(
        "Display profiles",
        Some("Save a monitor arrangement for a set of connected outputs; CLS switches automatically on hotplug when Manage displays with CLS is on."),
    );
    g.add(&switch(
        ctx,
        "Switch profiles automatically on hotplug",
        "",
        |c| c.displays.auto_switch_profiles,
        |c, v| c.displays.auto_switch_profiles = v,
    ));

    let name_entry = adw::EntryRow::builder().title("New profile name").build();
    let save_btn = gtk::Button::builder()
        .label("Save current")
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    {
        let ctx = ctx.clone();
        let page = Rc::downgrade(page);
        let name_entry_ref = name_entry.clone();
        save_btn.connect_clicked(move |_| {
            let Some(p) = page.upgrade() else { return };
            let name = name_entry_ref.text().trim().to_owned();
            if name.is_empty() {
                ctx.toast("Enter a profile name first");
                return;
            }
            let s = p.state.borrow();
            let monitors: Vec<String> = s.monitors.iter().map(|m| m.name.clone()).collect();
            let outputs: BTreeMap<String, Output> = s
                .monitors
                .iter()
                .map(|m| (m.name.clone(), s.output(&m.name)))
                .collect();
            drop(s);
            ctx.edit(|c| {
                if let Some(existing) = c.displays.profiles.iter_mut().find(|pr| pr.name == name) {
                    existing.monitors = monitors;
                    existing.outputs = outputs;
                } else {
                    c.displays.profiles.push(DisplayProfile { name: name.clone(), monitors, outputs });
                }
            });
            ctx.toast(&format!("Saved profile “{name}”"));
            ctx.reload_ui();
        });
    }
    name_entry.add_suffix(&save_btn);
    g.add(&name_entry);

    let profiles = ctx.get(|c| c.displays.profiles.clone());
    for (idx, prof) in profiles.into_iter().enumerate() {
        let row = adw::ActionRow::builder()
            .title(&prof.name)
            .subtitle(prof.monitors.join(", "))
            .build();
        let apply_btn = gtk::Button::builder().label("Use").tooltip_text("Switch to this profile").valign(gtk::Align::Center).build();
        {
            let ctx = ctx.clone();
            let prof_name = prof.name.clone();
            let prof_outputs = prof.outputs.clone();
            let page = Rc::downgrade(page);
            apply_btn.connect_clicked(move |_| {
                match page.upgrade() {
                    // Managed: like any other change, it applies and asks to be kept.
                    Some(p) if p.state.borrow().managed => {
                        p.state.borrow_mut().staged.extend(prof_outputs.clone());
                        p.changed(true);
                        if let Some(id) = p.apply_timer.borrow_mut().take() {
                            id.remove();
                        }
                        p.apply();
                    }
                    _ => {
                        let cls = crate::pages::sibling("cls");
                        let _ = std::process::Command::new(cls).args(["ipc", "displays", "profile", &prof_name]).spawn();
                        ctx.toast(&format!("Switched to profile “{prof_name}”"));
                    }
                }
            });
        }
        let del_btn = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Delete profile")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        {
            let ctx = ctx.clone();
            del_btn.connect_clicked(move |_| {
                ctx.edit(|c| {
                    if idx < c.displays.profiles.len() {
                        c.displays.profiles.remove(idx);
                    }
                });
                ctx.reload_ui();
            });
        }
        row.add_suffix(&apply_btn);
        row.add_suffix(&del_btn);
        g.add(&row);
    }
    g
}

fn night_light_group(ctx: &Ctx) -> adw::PreferencesGroup {
    let g = group(
        "Night light",
        Some("Built-in Wayland gamma control (wlr-gamma-control). No external hyprsunset or wlsunset needed."),
    );
    g.add(&switch(ctx, "Enable night light", "Warm screen colours in the evening",
        |c| c.night_light.enabled, |c, v| c.night_light.enabled = v));
    let modes: Vec<NightLightMode> = NightLightMode::ALL.iter().map(|(m, _)| *m).collect();
    let mode_labels: Vec<&str> = NightLightMode::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&row_combo(
        ctx,
        "Schedule mode",
        "",
        &mode_labels,
        {
            let modes = modes.clone();
            move |c| index_of(&modes, &c.night_light.mode)
        },
        move |c, i| c.night_light.mode = modes[i],
    ));
    g.add(&spin(ctx, "Night temperature", "Kelvin (1500–6500)", (1500.0, 6500.0, 100.0), 0,
        |c| f64::from(c.night_light.night_temp), |c, v| c.night_light.night_temp = v as u32));
    g.add(&spin(ctx, "Day temperature", "Kelvin (2500–6500)", (2500.0, 6500.0, 100.0), 0,
        |c| f64::from(c.night_light.day_temp), |c, v| c.night_light.day_temp = v as u32));
    g.add(&spin(ctx, "Gamma", "0.50–1.00", (0.50, 1.0, 0.05), 2,
        |c| f64::from(c.night_light.gamma), |c, v| c.night_light.gamma = v as f32));
    g.add(&entry(ctx, "Start time (HH:MM)",
        |c| c.night_light.start_time.clone(), |c, v| c.night_light.start_time = v));
    g.add(&entry(ctx, "End time (HH:MM)",
        |c| c.night_light.end_time.clone(), |c, v| c.night_light.end_time = v));
    g.add(&spin(ctx, "Transition", "Minutes", (0.0, 120.0, 5.0), 0,
        |c| f64::from(c.night_light.transition_minutes), |c, v| c.night_light.transition_minutes = v as u32));
    g.add(&spin(ctx, "Latitude", "Degrees for sunrise/sunset", (-90.0, 90.0, 0.1), 2,
        |c| c.night_light.latitude, |c, v| c.night_light.latitude = v));
    g.add(&spin(ctx, "Longitude", "Degrees for sunrise/sunset", (-180.0, 180.0, 0.1), 2,
        |c| c.night_light.longitude, |c, v| c.night_light.longitude = v));
    g.add(&switch(ctx, "Pause for fullscreen windows", "",
        |c| c.night_light.pause_fullscreen, |c, v| c.night_light.pause_fullscreen = v));
    g.add(&list_entry(ctx, "Pause for apps (window class substrings, comma-separated)",
        |c| c.night_light.pause_apps.clone(), |c, v| c.night_light.pause_apps = v));
    let ctx2 = ctx.clone();
    g.add(&button_row("Toggle now", "Enable or disable night light immediately", "Toggle", move || {
        ctx2.edit(|c| c.night_light.enabled = !c.night_light.enabled);
        ctx2.reload_ui();
    }));
    g
}

fn dim_and_blackout_group(ctx: &Ctx) -> adw::PreferencesGroup {
    let g = group(
        "Screen dimming and OLED blackout",
        Some("Dim the display after inactivity and optionally show a pure black OLED screen for instant wake without locking or DisplayPort re-training."),
    );
    g.add(&switch(
        ctx,
        "Dim screen when idle",
        "Lowers brightness after inactivity and restores it immediately on input",
        |c| c.power.dim_enabled,
        |c, v| c.power.dim_enabled = v,
    ));
    g.add(&spin(
        ctx,
        "Dimmed brightness",
        "Percent (never brightens above current level)",
        (1.0, 80.0, 1.0),
        0,
        |c| f64::from(c.power.dim_percent),
        |c, v| c.power.dim_percent = v as u32,
    ));
    g.add(&spin(
        ctx,
        "Dim after (AC)",
        "Minutes of inactivity (0 = disabled)",
        (0.0, 120.0, 1.0),
        0,
        |c| f64::from(c.power.ac_dim_mins),
        |c, v| c.power.ac_dim_mins = v as u32,
    ));
    g.add(&spin(
        ctx,
        "Dim after (Battery)",
        "Minutes of inactivity (0 = disabled)",
        (0.0, 120.0, 1.0),
        0,
        |c| f64::from(c.power.battery_dim_mins),
        |c, v| c.power.battery_dim_mins = v as u32,
    ));
    g.add(&switch(
        ctx,
        "OLED blackout when idle",
        "Covers all displays with pure #000000 black and hides cursor and keyboard light for 0 ms instant wake without logging in",
        |c| c.power.oled_blackout_enabled,
        |c, v| c.power.oled_blackout_enabled = v,
    ));
    g.add(&spin(
        ctx,
        "OLED blackout after (AC)",
        "Minutes of inactivity (0 = disabled)",
        (0.0, 240.0, 1.0),
        0,
        |c| f64::from(c.power.ac_blackout_mins),
        |c, v| c.power.ac_blackout_mins = v as u32,
    ));
    g.add(&spin(
        ctx,
        "OLED blackout after (Battery)",
        "Minutes of inactivity (0 = disabled)",
        (0.0, 240.0, 1.0),
        0,
        |c| f64::from(c.power.battery_blackout_mins),
        |c, v| c.power.battery_blackout_mins = v as u32,
    ));
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapping_pulls_to_edges_without_overlap() {
        let main = Rect { x: 0, y: 0, w: 2560, h: 1440 };
        // Dropped slightly overlapping the right edge: pulled flush against it, tops aligned.
        assert_eq!(snap(&[main], 2500, 40, 1920, 1080, 100), Some((2560, 0)));
        // Far away: left alone.
        assert_eq!(snap(&[main], 4000, 900, 1920, 1080, 100), Some((4000, 900)));
        // Below, aligned to the right edge.
        assert_eq!(snap(&[main], 600, 1500, 1920, 1080, 100), Some((640, 1440)));
        // Dropped on top of it: pushed out through the nearest side.
        assert_eq!(snap(&[main], 2000, 100, 1920, 1080, 100), Some((2560, 100)));
        // Between two outputs with no room: pushed above both (the shorter way).
        let right = Rect { x: 2560, y: 0, w: 1920, h: 1080 };
        assert_eq!(snap(&[main, right], 2400, 0, 1920, 1080, 10), Some((2400, -1080)));
    }

    #[test]
    fn best_mode_keeps_refresh_when_possible() {
        let modes: Vec<String> =
            ["2560x1440@60.00", "2560x1440@165.00", "1920x1080@60.00", "1920x1080@144.00"].map(String::from).into();
        assert_eq!(best_mode(&modes, 1920, 1080, Some(165.0)).as_deref(), Some("1920x1080@144.00"));
        assert_eq!(best_mode(&modes, 1920, 1080, Some(60.0)).as_deref(), Some("1920x1080@60.00"));
        assert_eq!(best_mode(&modes, 2560, 1440, None).as_deref(), Some("2560x1440@165.00"));
        assert_eq!(trim(239.98, 2), "239.98");
        assert_eq!(trim(60.0, 2), "60");
        assert_eq!(trim(1.25, 3), "1.25");
    }
}
