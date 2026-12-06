//! Only the temporary picker takes keyboard input. Closing it releases the keys
//! even if CLS exits, and no compositor submap or idle timer is needed.
use std::{cell::RefCell, rc::Rc};

use anyhow::{Context, Result, bail};
use cls_config::{ZONE_ACTIONS, Zones};
use cls_hypr::{Client, Monitor, Rect, zones};
use gtk4 as gtk;
use gtk4::{gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

#[derive(Default)]
pub struct Picker(RefCell<Option<Session>>);

struct Session {
    window: gtk::Window,
    target: Client,
    rects: Vec<Rect>,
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
    pub fn cancel(&self) {
        let session = self.0.borrow_mut().take();
        if let Some(s) = session {
            s.window.destroy();
            if let Some(display) = gdk::Display::default() {
                display.sync();
            }
        }
    }

    pub fn window_closed(&self, address: &str) {
        let matches = self
            .0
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
        } else if config.enabled && ZONE_ACTIONS.iter().any(|(a, _)| *a == action) {
            report(self.run(app, config, action));
        }
    }

    fn run(self: &Rc<Self>, app: &gtk::Application, config: &Zones, action: &str) -> Result<()> {
        if self.0.borrow().is_some() {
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
        let layout = config.monitors.get(&monitor.name).copied().unwrap_or(config.layout);
        let rects = zones::rectangles(monitor.usable_rect(), layout, config.gap);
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
            let state = self.0.borrow();
            let Some(s) = state.as_ref() else { return Ok(()) };
            (s.target.clone(), selection(&s.target, &s.rects, action)?)
        };
        self.cancel();
        zones::place(&target, zone)?;
        Ok(())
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
        for (i, r) in rects.iter().enumerate() {
            let number = (i + 1).to_string();
            let button = gtk::Button::with_label(&number);
            button.set_size_request(r.w as i32, r.h as i32);
            if target.floating && zones::current(&target) == Some(i) {
                button.add_css_class("current");
            }
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(picker) = weak.upgrade() {
                    report(picker.choose(&number));
                }
            });
            canvas.put(&button, (r.x - screen.x) as f64, (r.y - screen.y) as f64);
        }
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&canvas));
        let hint = gtk::Label::builder()
            .label("Click or press a number    ·    Backspace to tile    ·    Esc to cancel")
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(monitor.reserved[3] as i32 + 16)
            .can_target(false)
            .build();
        overlay.add_overlay(&hint);
        window.set_child(Some(&overlay));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let count = rects.len();
        keys.connect_key_pressed(move |_, key, _, _| {
            if let Some(picker) = weak.upgrade() {
                match key {
                    gdk::Key::Escape => picker.cancel(),
                    gdk::Key::BackSpace => report(picker.choose("unsnap")),
                    _ => {
                        if let Some(n) = key.to_unicode().and_then(|c| c.to_digit(10)) {
                            if (1..=count).contains(&(n as usize)) {
                                report(picker.choose(&n.to_string()));
                            }
                        } else {
                            return glib::Propagation::Proceed;
                        }
                    }
                }
            }
            glib::Propagation::Stop
        });
        window.add_controller(keys);
        let weak = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(picker) = weak.upgrade() {
                picker.cancel();
            }
            glib::Propagation::Stop
        });
        *self.0.borrow_mut() = Some(Session {
            window: window.clone(),
            target,
            rects,
        });
        window.present();
        Ok(())
    }
}

fn selection(client: &Client, rects: &[Rect], action: &str) -> Result<Option<(usize, Rect)>> {
    let i = match action {
        "unsnap" => return Ok(None),
        "next" | "prev" => zones::cycle(client, rects.len(), action == "next"),
        n => n
            .parse::<usize>()?
            .checked_sub(1)
            .context("Zone numbers start at one")?,
    };
    let rect = rects.get(i).context("This layout has no such zone")?;
    Ok(Some((i, *rect)))
}
