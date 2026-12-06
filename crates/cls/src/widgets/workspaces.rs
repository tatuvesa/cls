use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;

use cls_config::WorkspaceLabels;

use super::{BarContext, Widget};
use crate::state::HyprState;

/// One pill per workspace of this bar's monitor, numbered 1..N per monitor.
pub struct Workspaces {
    root: gtk::Box,
    inner: Rc<Inner>,
}

#[derive(Clone)]
pub struct Options {
    pub monitor: String,
    pub per_monitor: bool,
    pub show_empty: bool,
    pub wrap: bool,
}

struct Inner {
    opts: Options,
    labels: WorkspaceLabels,
    /// Current pills: (Hyprland workspace id, label, button).
    buttons: RefCell<Vec<(i64, i64, gtk::Button)>>,
    /// Snapshot used for scrolling.
    last: RefCell<Option<Rc<HyprState>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Entry {
    id: i64,
    label: i64,
    active: bool,
    focused: bool,
    occupied: bool,
    urgent: bool,
}

impl Options {
    pub fn from_ctx(ctx: &BarContext) -> Self {
        Self {
            monitor: ctx.monitor.clone(),
            per_monitor: ctx.config.workspaces.per_monitor,
            show_empty: ctx.config.workspaces.show_empty,
            wrap: ctx.config.widgets.workspaces.scroll_wraps,
        }
    }
}

impl Workspaces {
    pub fn new(ctx: &BarContext) -> Self {
        let labels = ctx.config.widgets.workspaces.labels;
        let root = gtk::Box::builder().orientation(ctx.orientation()).css_classes(["workspaces"]).build();
        if labels == WorkspaceLabels::Dots {
            root.add_css_class("dots");
            root.set_valign(gtk::Align::Center);
            root.set_halign(gtk::Align::Center);
        }
        let inner = Rc::new(Inner {
            opts: Options::from_ctx(ctx),
            labels,
            buttons: RefCell::new(Vec::new()),
            last: RefCell::new(None),
        });

        // When the whole bar scrolls through workspaces this widget does not need its own.
        if !ctx.bar.scroll_workspaces {
            let scroll = gtk::EventControllerScroll::new(
                gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
            );
            let weak = Rc::downgrade(&inner);
            scroll.connect_scroll(move |_, dx, dy| {
                if let Some(inner) = weak.upgrade() {
                    if let Some(state) = inner.last.borrow().as_ref() {
                        step(state, &inner.opts, if dy + dx > 0.0 { 1 } else { -1 });
                    }
                }
                gtk::glib::Propagation::Stop
            });
            root.add_controller(scroll);
        }
        Self { root, inner }
    }
}

/// Workspace ids a bar on `opts.monitor` lists, in order.
pub fn ids(state: &HyprState, opts: &Options) -> Vec<i64> {
    let Some(monitor) = state.monitor(&opts.monitor) else { return Vec::new() };
    let active = monitor.active_workspace.id;
    let mut ids: Vec<i64> = if opts.per_monitor {
        let range = state.map.range(&opts.monitor);
        if opts.show_empty {
            range.collect()
        } else {
            state.workspaces.iter().map(|w| w.id).filter(|id| range.contains(id)).collect()
        }
    } else {
        state.workspaces.iter().filter(|w| w.monitor == opts.monitor && w.id > 0).map(|w| w.id).collect()
    };
    // The shown workspace is always listed, even if it sits outside the block.
    if active > 0 && !ids.contains(&active) {
        ids.push(active);
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Move `delta` workspaces along this monitor's list (scroll wheel).
pub fn step(state: &HyprState, opts: &Options, delta: i32) {
    let ids = ids(state, opts);
    let Some(active) = state.monitor(&opts.monitor).map(|m| m.active_workspace.id) else { return };
    let Some(pos) = ids.iter().position(|id| *id == active) else { return };
    let len = ids.len() as i32;
    let mut next = pos as i32 + delta;
    if opts.wrap {
        next = next.rem_euclid(len);
    }
    if (0..len).contains(&next) && next != pos as i32 {
        focus(&opts.monitor, ids[next as usize], opts.per_monitor);
    }
}

impl Inner {
    fn entries(&self, state: &HyprState) -> Vec<Entry> {
        let Some(monitor) = state.monitor(&self.opts.monitor) else { return Vec::new() };
        let active = monitor.active_workspace.id;
        ids(state, &self.opts)
            .into_iter()
            .map(|id| Entry {
                id,
                label: state.map.label(&self.opts.monitor, id),
                active: id == active,
                focused: id == active && monitor.focused,
                occupied: state.workspace(id).is_some_and(|w| w.windows > 0),
                urgent: state.urgent.contains(&id),
            })
            .collect()
    }
}

impl Widget for Workspaces {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn update(&self, state: &HyprState) {
        let inner = &self.inner;
        let entries = inner.entries(state);
        *inner.last.borrow_mut() = Some(Rc::new(state.clone()));

        // Rebuild the buttons only when the set of workspaces changed; otherwise just
        // flip CSS classes, which is cheap and keeps the transitions smooth.
        let same_set = {
            let buttons = inner.buttons.borrow();
            buttons.len() == entries.len()
                && buttons.iter().zip(&entries).all(|((id, label, _), e)| *id == e.id && *label == e.label)
        };
        if !same_set {
            let mut buttons = inner.buttons.borrow_mut();
            for (_, _, b) in buttons.drain(..) {
                self.root.remove(&b);
            }
            for e in &entries {
                let button = gtk::Button::builder().focusable(false).build();
                if inner.labels == WorkspaceLabels::Numbers {
                    button.set_label(&e.label.to_string());
                } else {
                    button.set_tooltip_text(Some(&e.label.to_string()));
                }
                let (monitor, id, per_monitor) = (inner.opts.monitor.clone(), e.id, inner.opts.per_monitor);
                button.connect_clicked(move |_| focus(&monitor, id, per_monitor));
                self.root.append(&button);
                buttons.push((e.id, e.label, button));
            }
        }
        for ((_, _, button), e) in inner.buttons.borrow().iter().zip(&entries) {
            set_class(button, "active", e.active);
            set_class(button, "focused", e.focused);
            set_class(button, "occupied", e.occupied);
            set_class(button, "urgent", e.urgent);
        }
    }
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if widget.has_css_class(class) != on {
        if on {
            widget.add_css_class(class);
        } else {
            widget.remove_css_class(class);
        }
    }
}

/// Show workspace `id` on `monitor`: focus the monitor first, so clicking a pill on the
/// second screen's bar opens it there and not on whichever monitor had focus.
pub fn focus(monitor: &str, id: i64, per_monitor: bool) {
    let code = format!(
        "hl.dispatch(hl.dsp.focus({{ monitor = {m} }})) \
         hl.dispatch(hl.dsp.focus({{ workspace = {id}, on_current_monitor = {per_monitor} }}))",
        m = cls_hypr::lua_string(monitor),
        id = cls_hypr::lua_string(&id.to_string()),
    );
    if let Err(e) = cls_hypr::eval(&code) {
        eprintln!("cls: switching workspace failed: {e}");
    }
}
