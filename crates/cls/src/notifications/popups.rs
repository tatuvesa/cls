//! Popups: one layer-shell window holding a column of the newest notifications. It exists
//! only while something is on screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::glib;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::NAMESPACE_PREFIX;

use super::Notifications;
use super::card::{self, Place};
use super::model::Note;

/// Gap between the popups and the screen edges (or bars).
const MARGIN: i32 = 10;

#[derive(Default)]
pub struct Popups {
    ui: RefCell<Option<Ui>>,
    entries: RefCell<Vec<Entry>>,
}

struct Ui {
    window: gtk::Window,
    column: gtk::Box,
    top: bool,
}

struct Entry {
    id: u32,
    revealer: gtk::Revealer,
    timer: Rc<Timer>,
}

impl Popups {
    /// Show `note`, or update its popup in place if it has one.
    pub fn show(&self, n: &Rc<Notifications>, note: &Rc<Note>, config: &cls_config::Notifications) {
        if self.ui.borrow().is_none() {
            *self.ui.borrow_mut() = Some(window(n, config));
        }
        let ui = self.ui.borrow();
        let ui = ui.as_ref().expect("created above");
        let card = card::build(n, note, Place::Popup);
        let id = note.id;
        let total = note.timeout_ms(config).map(|ms| Duration::from_millis(ms.into()));
        let bar = (config.timeout_bar && total.is_some()).then(|| {
            let bar = gtk::ProgressBar::builder().fraction(1.0).css_classes(["timeout"]).build();
            card.append(&bar);
            bar
        });

        let mut entries = self.entries.borrow_mut();
        if let Some(entry) = entries.iter().find(|e| e.id == id) {
            entry.revealer.set_child(Some(&card));
            entry.timer.reset(total, bar);
            return;
        }
        let weak = Rc::downgrade(n);
        let timer = Timer::new(move || {
            if let Some(n) = weak.upgrade() {
                n.popup_done(id);
            }
        });
        timer.reset(total, bar);

        let ms = n.motion_ms.get();
        let revealer = gtk::Revealer::builder()
            .transition_type(if ui.top { gtk::RevealerTransitionType::SlideDown } else { gtk::RevealerTransitionType::SlideUp })
            .transition_duration(ms)
            .child(&card)
            .build();
        // Pausing while the pointer is over a popup gives time to read it.
        let motion = gtk::EventControllerMotion::new();
        let t = Rc::downgrade(&timer);
        motion.connect_enter(move |_, _, _| {
            if let Some(t) = t.upgrade() {
                t.hovered.set(true);
                t.pause();
            }
        });
        let t = Rc::downgrade(&timer);
        motion.connect_leave(move |_| {
            if let Some(t) = t.upgrade() {
                t.hovered.set(false);
                t.run();
            }
        });
        revealer.add_controller(motion);
        // Slide in once on screen (an unmapped revealer would just appear).
        revealer.connect_map(|r| r.set_reveal_child(true));
        if ui.top {
            ui.column.prepend(&revealer);
        } else {
            ui.column.append(&revealer);
        }
        entries.push(Entry { id, revealer, timer });
        drop(entries);
        if !ui.window.is_visible() {
            // Hidden since the last popup went: follow the focus to where the user is now.
            if let Some(m) = popup_monitor(config).as_deref().and_then(crate::switcher::gdk_monitor) {
                ui.window.set_monitor(Some(&m));
            }
            ui.window.present();
        }
    }

    /// Take a popup off the screen.
    pub fn remove(&self, id: u32) {
        let entry = {
            let mut entries = self.entries.borrow_mut();
            let Some(i) = entries.iter().position(|e| e.id == id) else { return };
            entries.remove(i)
        };
        entry.timer.stop();
        let revealer = entry.revealer;
        let animate = revealer.is_mapped() && revealer.transition_duration() > 0;
        if !animate {
            self.detach(&revealer);
            return;
        }
        // Gone from `entries` already, so a replacement gets a new popup; this one slides away.
        revealer.set_can_target(false);
        revealer.connect_child_revealed_notify(|r| {
            if !r.is_child_revealed() {
                if let Some(column) = r.parent().and_downcast::<gtk::Box>() {
                    column.remove(r);
                    if column.first_child().is_none() {
                        if let Some(window) = column.root().and_downcast::<gtk::Window>() {
                            window.set_visible(false);
                        }
                    }
                }
            }
        });
        revealer.set_reveal_child(false);
    }

    fn detach(&self, revealer: &gtk::Revealer) {
        let ui = self.ui.borrow();
        let Some(ui) = ui.as_ref() else { return };
        ui.column.remove(revealer);
        if ui.column.first_child().is_none() {
            ui.window.set_visible(false);
        }
    }

    /// Start a popup's timeout again (the same message came in again).
    pub fn restart(&self, id: u32) {
        let timer = self.entries.borrow().iter().find(|e| e.id == id).map(|e| e.timer.clone());
        if let Some(timer) = timer {
            timer.restart();
        }
    }

    /// Close the window; it is made again, with the current settings, for the next popup.
    pub fn clear(&self) {
        for entry in self.entries.borrow_mut().drain(..) {
            entry.timer.stop();
        }
        if let Some(ui) = self.ui.borrow_mut().take() {
            ui.window.destroy();
        }
    }
}

fn window(n: &Notifications, config: &cls_config::Notifications) -> Ui {
    // Not resizable: the surface follows the content, so it shrinks as popups leave.
    let window = gtk::Window::builder().application(&n.app).decorated(false).resizable(false).build();
    window.add_css_class("cls-notifications");
    window.init_layer_shell();
    window.set_layer(if config.over_fullscreen { Layer::Overlay } else { Layer::Top });
    window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-notifications")));
    window.set_keyboard_mode(KeyboardMode::None);
    // Zero: keep clear of bars and other reserved space, reserve none.
    window.set_exclusive_zone(0);
    let position = config.position;
    let top = position.is_top();
    let edge = if top { Edge::Top } else { Edge::Bottom };
    window.set_anchor(edge, true);
    window.set_margin(edge, MARGIN);
    let side = match position.side() {
        -1 => Some(Edge::Left),
        1 => Some(Edge::Right),
        _ => None,
    };
    if let Some(side) = side {
        window.set_anchor(side, true);
        window.set_margin(side, MARGIN);
    }
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["popups"]).build();
    window.set_child(Some(&column));
    Ui { window, column, top }
}

/// The configured output, else the focused one.
fn popup_monitor(config: &cls_config::Notifications) -> Option<String> {
    Some(config.monitor.trim()).filter(|m| !m.is_empty()).map(str::to_owned).or_else(focused_monitor)
}

/// The output Hyprland has focused.
pub fn focused_monitor() -> Option<String> {
    cls_hypr::monitors().ok()?.into_iter().find(|m| m.focused).map(|m| m.name)
}

/// A popup's countdown, which pauses while hovered. A replaced notification reuses its
/// popup's timer, so hovering keeps working.
struct Timer {
    total: Cell<Option<Duration>>,
    left: Cell<Duration>,
    since: Cell<Option<Instant>>,
    source: RefCell<Option<glib::SourceId>>,
    hovered: Cell<bool>,
    done: Box<dyn Fn()>,
    bar: RefCell<Option<gtk::ProgressBar>>,
    tick: RefCell<Option<glib::SourceId>>,
}

impl Timer {
    fn new(done: impl Fn() + 'static) -> Rc<Self> {
        Rc::new(Self {
            total: Cell::new(None),
            left: Cell::new(Duration::ZERO),
            since: Cell::new(None),
            source: RefCell::default(),
            hovered: Cell::new(false),
            done: Box::new(done),
            bar: RefCell::default(),
            tick: RefCell::default(),
        })
    }

    /// Count down `total` from the start (None: stay until dismissed).
    fn reset(self: &Rc<Self>, total: Option<Duration>, bar: Option<gtk::ProgressBar>) {
        self.stop();
        self.total.set(total);
        self.left.set(total.unwrap_or_default());
        *self.bar.borrow_mut() = bar;
        self.run();
    }

    fn run(self: &Rc<Self>) {
        let Some(total) = self.total.get() else { return };
        if self.hovered.get() || self.source.borrow().is_some() {
            return;
        }
        self.since.set(Some(Instant::now()));
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(self.left.get(), move || {
            if let Some(t) = weak.upgrade() {
                t.source.take();
                t.stop();
                (t.done)();
            }
        });
        *self.source.borrow_mut() = Some(source);
        if self.bar.borrow().is_some() && self.tick.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let tick = glib::timeout_add_local(Duration::from_millis(40), move || {
                let Some(t) = weak.upgrade() else { return glib::ControlFlow::Break };
                if let Some(bar) = t.bar.borrow().as_ref() {
                    let elapsed = t.since.get().map(|s| s.elapsed()).unwrap_or_default();
                    bar.set_fraction(t.left.get().saturating_sub(elapsed).as_secs_f64() / total.as_secs_f64().max(0.001));
                }
                glib::ControlFlow::Continue
            });
            *self.tick.borrow_mut() = Some(tick);
        }
    }

    fn pause(&self) {
        if let Some(source) = self.source.take() {
            source.remove();
        }
        if let Some(since) = self.since.take() {
            self.left.set(self.left.get().saturating_sub(since.elapsed()));
        }
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }

    fn stop(&self) {
        self.pause();
    }

    fn restart(self: &Rc<Self>) {
        let bar = self.bar.borrow_mut().take();
        if let Some(bar) = &bar {
            bar.set_fraction(1.0);
        }
        self.reset(self.total.get(), bar);
    }
}
