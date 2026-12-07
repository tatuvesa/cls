//! Only the temporary picker takes keyboard input. Closing it releases the keys
//! even if CLS exits, and no compositor submap or idle timer is needed.
use std::{cell::RefCell, rc::Rc};

use anyhow::{Context, Result, bail};
use cls_config::{ZONE_ACTIONS, Zones};
use cls_hypr::{Client, Monitor, Rect, zones};
use gtk4 as gtk;
use gtk4::{cairo, gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

#[derive(Default)]
pub struct Picker {
    session: RefCell<Option<Session>>,
    drag: RefCell<Option<DragOverlay>>,
}

struct DragOverlay {
    window: gtk::Window,
    monitor: String,
    rects: Vec<Rect>,
    zones: Vec<gtk::Label>,
    origin: (i64, i64),
    hovered: Option<usize>,
}

impl DragOverlay {
    fn zone_at(&self, x: i64, y: i64) -> Option<usize> {
        self.rects.iter().position(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)
    }

    fn set_hovered(&mut self, next: Option<usize>) {
        if self.hovered == next {
            return;
        }
        self.hovered = next;
        for (i, z) in self.zones.iter().enumerate() {
            set_class(z, "selected", next == Some(i));
        }
    }
}

struct Session {
    window: gtk::Window,
    target: Client,
    rects: Vec<Rect>,
    /// Zone widgets in zone order, positioned on a `gtk::Fixed`.
    zones: Vec<gtk::Label>,
    /// Outline of a multi-zone span, so the gaps between zones light up too.
    frame: gtk::Box,
    canvas: gtk::Fixed,
    origin: (i64, i64),
    /// Zones added with Shift held; placed when Shift is released or Enter pressed.
    picked: Vec<usize>,
    /// Zone where the current drag started and the zone under the pointer now.
    drag: Option<(usize, usize)>,
    hovered: Option<usize>,
}

impl Session {
    fn zone_at(&self, x: f64, y: f64) -> Option<usize> {
        let (x, y) = (x as i64 + self.origin.0, y as i64 + self.origin.1);
        self.rects
            .iter()
            .position(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)
    }

    fn selection(&self) -> Vec<usize> {
        let mut all = self.picked.clone();
        if let Some((a, b)) = self.drag {
            all.extend([a, b]);
        }
        all
    }

    /// Show the span that would be placed now; selected zones and the frame
    /// around them are styled from CSS.
    fn render(&self) {
        let span = zones::span(&self.rects, &self.selection());
        let inside = span.map(|p| zones::covered(&self.rects, p.rect)).unwrap_or_default();
        for (i, zone) in self.zones.iter().enumerate() {
            set_class(zone, "selected", inside.contains(&i));
            set_class(zone, "hover", span.is_none() && self.hovered == Some(i));
        }
        match span.filter(|p| p.first != p.last) {
            Some(p) => {
                self.frame.set_size_request(p.rect.w as i32, p.rect.h as i32);
                self.canvas.move_(
                    &self.frame,
                    (p.rect.x - self.origin.0) as f64,
                    (p.rect.y - self.origin.1) as f64,
                );
                self.frame.set_visible(true);
            }
            None => self.frame.set_visible(false),
        }
    }
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

fn report(result: Result<()>) {
    if let Err(e) = result {
        let message = format!("CLS zones — {e}");
        eprintln!("{message}");
        let text = cls_hypr::lua_string(&message);
        let _ = cls_hypr::eval(&format!("hl.notification.create({{text={text}, timeout=3500}})"));
    }
}

impl Picker {
    pub fn is_dragging(&self) -> bool {
        self.drag.borrow().is_some()
    }

    pub fn cancel_drag(&self) {
        if let Some(d) = self.drag.borrow_mut().take() {
            d.window.destroy();
        }
    }

    pub fn cancel(&self) {
        self.cancel_drag();
        let session = self.session.borrow_mut().take();
        if let Some(s) = session {
            s.window.destroy();
            if let Some(display) = gdk::Display::default() {
                display.sync();
            }
        }
    }

    pub fn window_closed(&self, address: &str) {
        let matches = self
            .session
            .borrow()
            .as_ref()
            .is_some_and(|s| s.target.address.trim_start_matches("0x") == address.trim_start_matches("0x"));
        if matches {
            self.cancel();
        }
    }

    pub fn action(self: &Rc<Self>, app: &gtk::Application, config: &Zones, action: &str) {
        if action == "cancel" {
            self.cancel();
        } else if action == "drag-cancel" {
            self.cancel_drag();
        } else if let Some(rest) = action.strip_prefix("drag-move ") {
            if config.enabled && config.drag_snap {
                report(self.drag_move(app, config, rest));
            }
        } else if let Some(rest) = action.strip_prefix("drag-drop ") {
            if config.enabled && config.drag_snap {
                report(self.drag_drop(config, rest));
            } else {
                self.cancel_drag();
            }
        } else if config.enabled && (ZONE_ACTIONS.iter().any(|(a, _)| *a == action) || zones::parse_span(action).is_some()) {
            report(self.run(app, config, action));
        }
    }

    fn drag_move(&self, app: &gtk::Application, config: &Zones, args: &str) -> Result<()> {
        let (_addr, mon_name, x, y) = parse_drag_args(args)?;
        let need_rebuild = self.drag.borrow().as_ref().is_none_or(|d| d.monitor != mon_name);
        if need_rebuild {
            self.cancel_drag();
            let monitor = cls_hypr::monitors()?
                .into_iter()
                .find(|m| m.name == mon_name)
                .context("Monitor unavailable")?;
            let rects = zones::rectangles(monitor.usable_rect(), &config.grid_for(&monitor.name), config.gap);
            if rects.is_empty() {
                return Ok(());
            }
            let output = crate::switcher::gdk_monitor(&monitor.name).context("Output disconnected")?;
            let screen = monitor.logical_rect();
            let window = gtk::Window::builder().application(app).decorated(false).build();
            window.init_layer_shell();
            window.set_namespace(Some("cls-zones"));
            window.set_monitor(Some(&output));
            window.set_layer(Layer::Overlay);
            window.set_exclusive_zone(-1);
            window.set_keyboard_mode(KeyboardMode::None);
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                window.set_anchor(edge, true);
            }
            window.add_css_class("cls-zones");
            let canvas = gtk::Fixed::new();
            let mut labels = Vec::new();
            for (i, r) in rects.iter().enumerate() {
                let zone = gtk::Label::builder()
                    .label((i + 1).to_string())
                    .css_classes(["zone"])
                    .can_target(false)
                    .build();
                zone.set_size_request(r.w as i32, r.h as i32);
                canvas.put(&zone, (r.x - screen.x) as f64, (r.y - screen.y) as f64);
                labels.push(zone);
            }
            window.set_child(Some(&canvas));
            window.connect_realize(|w| {
                if let Some(surface) = w.surface() {
                    surface.set_input_region(Some(&cairo::Region::create()));
                }
            });
            window.present();
            if let Some(surface) = window.surface() {
                surface.set_input_region(Some(&cairo::Region::create()));
            }
            *self.drag.borrow_mut() = Some(DragOverlay {
                window,
                monitor: monitor.name,
                rects,
                zones: labels,
                origin: (screen.x, screen.y),
                hovered: None,
            });
        }
        if let Some(d) = self.drag.borrow_mut().as_mut() {
            let _ = d.origin;
            let idx = d.zone_at(x, y);
            d.set_hovered(idx);
        }
        Ok(())
    }

    fn drag_drop(&self, config: &Zones, args: &str) -> Result<()> {
        let (addr, mon_name, x, y) = parse_drag_args(args)?;
        let hovered_rect = self
            .drag
            .borrow()
            .as_ref()
            .filter(|d| d.monitor == mon_name)
            .and_then(|d| d.zone_at(x, y).map(|i| (i, d.rects[i])));
        self.cancel_drag();

        let (idx, rect) = match hovered_rect {
            Some(pair) => pair,
            None => {
                let monitor = cls_hypr::monitors()?
                    .into_iter()
                    .find(|m| m.name == mon_name)
                    .context("Monitor unavailable")?;
                let rects = zones::rectangles(monitor.usable_rect(), &config.grid_for(&monitor.name), config.gap);
                let Some(idx) = rects.iter().position(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h) else {
                    return Ok(());
                };
                (idx, rects[idx])
            }
        };
        let norm = addr.trim_start_matches("0x");
        let Some(target) = cls_hypr::clients()?.into_iter().find(|c| c.address.trim_start_matches("0x") == norm) else {
            return Ok(());
        };
        if !target.grouped.is_empty() {
            bail!("Ungroup this window before placing it");
        }
        zones::place(&target, Some(zones::Placement { rect, first: idx, last: idx }))?;
        Ok(())
    }

    fn run(self: &Rc<Self>, app: &gtk::Application, config: &Zones, action: &str) -> Result<()> {
        if self.session.borrow().is_some() {
            if action == "pick" {
                self.cancel();
                return Ok(());
            }
            return self.choose(action);
        }
        let target = cls_hypr::active_window()?.context("Focus a window first")?;
        if !target.grouped.is_empty() {
            bail!("Ungroup this window before placing it");
        }
        if action == "unsnap" {
            return Ok(zones::place(&target, None)?);
        }
        let monitor = cls_hypr::monitors()?
            .into_iter()
            .find(|m| m.id == target.monitor)
            .context("The window's monitor is unavailable")?;
        let rects = zones::rectangles(monitor.usable_rect(), &config.grid_for(&monitor.name), config.gap);
        if rects.is_empty() {
            bail!("Zones are too small. Reduce the gap or choose a simpler layout");
        }
        if action == "pick" {
            self.open(app, target, &monitor, rects)
        } else {
            zones::place(&target, selection(&target, &rects, action)?)?;
            Ok(())
        }
    }

    fn choose(&self, action: &str) -> Result<()> {
        let (target, zone) = {
            let state = self.session.borrow();
            let Some(s) = state.as_ref() else { return Ok(()) };
            (s.target.clone(), selection(&s.target, &s.rects, action)?)
        };
        self.cancel();
        zones::place(&target, zone)?;
        Ok(())
    }

    /// Place the span built from Shift selections and any drag in progress.
    fn commit(&self) -> Result<()> {
        let (target, zone) = {
            let state = self.session.borrow();
            let Some(s) = state.as_ref() else { return Ok(()) };
            let Some(zone) = zones::span(&s.rects, &s.selection()) else { return Ok(()) };
            (s.target.clone(), zone)
        };
        self.cancel();
        zones::place(&target, Some(zone))?;
        Ok(())
    }

    fn with_session(&self, f: impl FnOnce(&mut Session)) {
        if let Some(s) = self.session.borrow_mut().as_mut() {
            f(s);
            s.render();
        }
    }

    fn open(
        self: &Rc<Self>,
        app: &gtk::Application,
        target: Client,
        monitor: &Monitor,
        rects: Vec<Rect>,
    ) -> Result<()> {
        let output = crate::switcher::gdk_monitor(&monitor.name).context("Output disconnected")?;
        let screen = monitor.logical_rect();
        let window = gtk::Window::builder().application(app).decorated(false).build();
        window.init_layer_shell();
        window.set_namespace(Some("cls-zones"));
        window.set_monitor(Some(&output));
        window.set_layer(Layer::Overlay);
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            window.set_anchor(edge, true);
        }
        window.add_css_class("cls-zones");
        let canvas = gtk::Fixed::new();
        let frame = gtk::Box::builder().css_classes(["span"]).visible(false).can_target(false).build();
        canvas.put(&frame, 0.0, 0.0);
        let current = zones::current(&target).filter(|_| target.floating);
        let mut labels = Vec::new();
        for (i, r) in rects.iter().enumerate() {
            let zone = gtk::Label::builder()
                .label((i + 1).to_string())
                .css_classes(["zone"])
                .can_target(false)
                .build();
            zone.set_size_request(r.w as i32, r.h as i32);
            if current.is_some_and(|(a, b)| (a..=b).contains(&i)) {
                zone.add_css_class("current");
            }
            canvas.put(&zone, (r.x - screen.x) as f64, (r.y - screen.y) as f64);
            labels.push(zone);
        }
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&canvas));
        let hint = gtk::Label::builder()
            .label("Click or press a number  ·  Drag or hold Shift to span zones  ·  Backspace to tile  ·  Esc to cancel")
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(monitor.reserved[3] as i32 + 16)
            .can_target(false)
            .build();
        overlay.add_overlay(&hint);
        window.set_child(Some(&overlay));

        // One gesture handles clicks and drags, so a drag that starts and ends on
        // the same zone is a click. Zones are plain labels and take no input.
        let drag = gtk::GestureDrag::new();
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(picker) = weak.upgrade() {
                picker.with_session(|s| s.drag = s.zone_at(x, y).map(|i| (i, i)));
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |gesture, dx, dy| {
            let Some((x, y)) = gesture.start_point() else { return };
            if let Some(picker) = weak.upgrade() {
                picker.with_session(|s| {
                    if let (Some((a, _)), Some(b)) = (s.drag, s.zone_at(x + dx, y + dy)) {
                        s.drag = Some((a, b));
                    }
                });
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |gesture, _, _| {
            let shift = gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
            let Some(picker) = weak.upgrade() else { return };
            let mut ready = false;
            picker.with_session(|s| {
                ready = s.drag.is_some() && !shift;
                if shift && let Some((a, b)) = s.drag.take() {
                    for i in [a, b] {
                        if !s.picked.contains(&i) {
                            s.picked.push(i);
                        }
                    }
                }
            });
            if ready {
                report(picker.commit());
            }
        });
        window.add_controller(drag);
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(picker) = weak.upgrade() {
                picker.with_session(|s| s.hovered = s.zone_at(x, y));
            }
        });
        window.add_controller(motion);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let count = rects.len();
        keys.connect_key_pressed(move |keys, key, code, state| {
            let Some(picker) = weak.upgrade() else { return glib::Propagation::Stop };
            match key {
                gdk::Key::Escape => picker.cancel(),
                gdk::Key::BackSpace => report(picker.choose("unsnap")),
                gdk::Key::Return | gdk::Key::KP_Enter => report(picker.commit()),
                _ => {
                    // Shift+1 types "!" on most layouts, so read the unshifted key.
                    let digit = keys
                        .widget()
                        .and_then(|w| w.display().translate_key(code, gdk::ModifierType::empty(), keys.group() as i32))
                        .and_then(|(plain, ..)| plain.to_unicode())
                        .or_else(|| key.to_unicode())
                        .and_then(|c| c.to_digit(10))
                        .map(|n| n as usize)
                        .filter(|n| (1..=count).contains(n));
                    let Some(n) = digit else { return glib::Propagation::Proceed };
                    if state.contains(gdk::ModifierType::SHIFT_MASK) {
                        picker.with_session(|s| match s.picked.iter().position(|&i| i == n - 1) {
                            Some(at) => drop(s.picked.remove(at)),
                            None => s.picked.push(n - 1),
                        });
                    } else {
                        report(picker.choose(&n.to_string()));
                    }
                }
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |_, key, _, _| {
            if !matches!(key, gdk::Key::Shift_L | gdk::Key::Shift_R) {
                return;
            }
            let Some(picker) = weak.upgrade() else { return };
            let pending = picker.session.borrow().as_ref().is_some_and(|s| !s.picked.is_empty() && s.drag.is_none());
            if pending {
                report(picker.commit());
            }
        });
        window.add_controller(keys);
        let weak = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(picker) = weak.upgrade() {
                picker.cancel();
            }
            glib::Propagation::Stop
        });
        *self.session.borrow_mut() = Some(Session {
            window: window.clone(),
            target,
            rects,
            zones: labels,
            frame,
            canvas,
            origin: (screen.x, screen.y),
            picked: Vec::new(),
            drag: None,
            hovered: None,
        });
        window.present();
        Ok(())
    }
}

fn selection(client: &Client, rects: &[Rect], action: &str) -> Result<Option<zones::Placement>> {
    let picked = match action {
        "unsnap" => return Ok(None),
        "next" | "prev" => {
            let i = zones::cycle(client, rects.len(), action == "next");
            vec![i]
        }
        spec => {
            let (a, b) = zones::parse_span(spec).context("Zone numbers start at one")?;
            if b >= rects.len() {
                bail!("This layout has no zone {}", b + 1);
            }
            vec![a, b]
        }
    };
    Ok(zones::span(rects, &picked))
}

fn parse_drag_args(args: &str) -> Result<(&str, &str, i64, i64)> {
    let mut parts = args.split_whitespace();
    let addr = parts.next().context("missing address")?;
    let mon = parts.next().context("missing monitor")?;
    let x: i64 = parts.next().context("missing x")?.parse().context("bad x")?;
    let y: i64 = parts.next().context("missing y")?.parse().context("bad y")?;
    Ok((addr, mon, x, y))
}
