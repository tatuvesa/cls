//! Output volume of the default sink, through libpulse (PulseAudio, or PipeWire's pulse
//! server). Runs on the GTK main loop and is told about every change, so it never polls.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::glib;
use libpulse_binding as pulse;
use libpulse_glib_binding::Mainloop;
use pulse::callbacks::ListResult;
use pulse::context::subscribe::{Facility, InterestMaskSet};
use pulse::context::{Context, FlagSet, State};
use pulse::proplist::{Proplist, properties};
use pulse::volume::{ChannelVolumes, Volume};

use super::Listeners;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinkInfo {
    pub name: String,
    pub description: String,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Audio {
    /// Connected to a sound server.
    pub available: bool,
    /// There is a default output.
    pub has_sink: bool,
    /// Percent (100 = full volume; more is amplified).
    pub volume: u32,
    pub muted: bool,
    /// The output's name, e.g. "Built-in Audio Analog Stereo".
    pub description: String,
    /// The active port is headphones.
    pub headphones: bool,
    /// Available output sinks.
    pub sinks: Vec<SinkInfo>,
}

impl Audio {
    pub fn icon_names(&self) -> Vec<&'static str> {
        let level = match self.volume {
            _ if self.muted || !self.has_sink => "audio-volume-muted-symbolic",
            0 => "audio-volume-muted-symbolic",
            1..=33 => "audio-volume-low-symbolic",
            34..=66 => "audio-volume-medium-symbolic",
            67..=100 => "audio-volume-high-symbolic",
            _ => "audio-volume-overamplified-symbolic",
        };
        vec![level, "audio-volume-high-symbolic", "audio-speakers-symbolic"]
    }

    pub fn describe(&self) -> String {
        if !self.available {
            return "No sound server".into();
        }
        if !self.has_sink {
            return "No sound output".into();
        }
        let level = if self.muted { "Muted".to_owned() } else { format!("{}%", self.volume) };
        if self.description.is_empty() { level } else { format!("{level} · {}", self.description) }
    }
}

fn percent(v: Volume) -> u32 {
    (f64::from(v.0) * 100.0 / f64::from(Volume::NORMAL.0)).round() as u32
}

fn volume(percent: u32) -> Volume {
    Volume((f64::from(percent) / 100.0 * f64::from(Volume::NORMAL.0)).round() as u32)
}

pub struct Service {
    this: Weak<Service>,
    // Dropped before the main loop it runs on.
    context: RefCell<Option<Context>>,
    mainloop: Mainloop,
    /// Bumped for every new context, so callbacks of an old one are ignored.
    generation: Cell<u32>,
    ready: Cell<bool>,
    refresh_pending: Cell<bool>,
    sink: RefCell<String>,
    volumes: Cell<Option<ChannelVolumes>>,
    state: RefCell<Audio>,
    listeners: Listeners<Audio>,
}

thread_local! {
    static SERVICE: OnceCell<Option<Rc<Service>>> = const { OnceCell::new() };
}

/// The shared audio service, started on first use. None if libpulse cannot run at all.
pub fn get() -> Option<Rc<Service>> {
    SERVICE.with(|s| s.get_or_init(Service::start).clone())
}

impl Service {
    fn start() -> Option<Rc<Self>> {
        let Some(mainloop) = Mainloop::new(None) else {
            eprintln!("cls: audio: could not start the libpulse main loop");
            return None;
        };
        let service = Rc::new_cyclic(|this| Self {
            this: this.clone(),
            context: RefCell::default(),
            mainloop,
            generation: Cell::new(0),
            ready: Cell::new(false),
            refresh_pending: Cell::new(false),
            sink: RefCell::default(),
            volumes: Cell::new(None),
            state: RefCell::default(),
            listeners: Listeners::default(),
        });
        service.connect();
        Some(service)
    }

    pub fn subscribe(&self, f: impl Fn(&Audio) -> bool + 'static) {
        let current = self.state.borrow().clone();
        self.listeners.add(&current, f);
    }

    pub fn current(&self) -> Audio {
        self.state.borrow().clone()
    }

    fn update(&self, f: impl FnOnce(&mut Audio)) {
        let mut a = self.state.borrow().clone();
        f(&mut a);
        if *self.state.borrow() != a {
            *self.state.borrow_mut() = a.clone();
            self.listeners.emit(&a);
        }
    }

    fn connect(&self) {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.ready.set(false);
        let mut props = Proplist::new();
        if let Some(p) = props.as_mut() {
            let _ = p.set_str(properties::APPLICATION_NAME, "CLS");
            let _ = p.set_str(properties::APPLICATION_ID, "dev.cls.Shell");
            let _ = p.set_str(properties::APPLICATION_ICON_NAME, "audio-volume-high-symbolic");
        }
        let context = match &props {
            Some(p) => Context::new_with_proplist(&self.mainloop, "CLS", p),
            None => Context::new(&self.mainloop, "CLS"),
        };
        let Some(mut context) = context else {
            eprintln!("cls: audio: could not create a libpulse context");
            return;
        };
        let weak = self.this.clone();
        // Called from inside libpulse (even from `connect` itself), so act later.
        context.set_state_callback(Some(Box::new(move || {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(s) = weak.upgrade().filter(|s| s.generation.get() == generation) {
                    s.state_changed();
                }
            });
        })));
        // NOFAIL: wait for a sound server that is not running yet instead of failing.
        if let Err(e) = context.connect(None, FlagSet::NOFAIL, None) {
            eprintln!("cls: audio: connecting to the sound server failed: {e}");
            self.retry_later();
            return;
        }
        *self.context.borrow_mut() = Some(context);
    }

    fn retry_later(&self) {
        let weak = self.this.clone();
        glib::timeout_add_local_once(Duration::from_secs(3), move || {
            if let Some(s) = weak.upgrade() {
                s.connect();
            }
        });
    }

    fn state_changed(&self) {
        let state = self.context.borrow().as_ref().map(|c| c.get_state());
        match state {
            Some(State::Ready) if !self.ready.get() => {
                self.ready.set(true);
                let generation = self.generation.get();
                let weak = self.this.clone();
                if let Some(c) = self.context.borrow_mut().as_mut() {
                    c.set_subscribe_callback(Some(Box::new(move |facility, _, _| {
                        if matches!(facility, Some(Facility::Sink | Facility::Server)) {
                            if let Some(s) = weak.upgrade().filter(|s| s.generation.get() == generation) {
                                s.queue_refresh();
                            }
                        }
                    })));
                    c.subscribe(InterestMaskSet::SINK | InterestMaskSet::SERVER, |_| {});
                }
                self.update(|a| a.available = true);
                self.queue_refresh();
            }
            Some(State::Failed | State::Terminated) => {
                // The server went away (e.g. PipeWire restarted): start over.
                if let Some(mut c) = self.context.borrow_mut().take() {
                    c.set_state_callback(None);
                    c.set_subscribe_callback(None);
                }
                self.ready.set(false);
                self.volumes.set(None);
                self.update(|a| *a = Audio::default());
                self.retry_later();
            }
            _ => {}
        }
    }

    /// Read the default sink again, once per burst of change events.
    fn queue_refresh(&self) {
        if self.refresh_pending.replace(true) {
            return;
        }
        let weak = self.this.clone();
        glib::idle_add_local_once(move || {
            if let Some(s) = weak.upgrade() {
                s.refresh_pending.set(false);
                s.refresh();
            }
        });
    }

    fn refresh(&self) {
        let ctx = self.context.borrow();
        let Some(ctx) = ctx.as_ref().filter(|_| self.ready.get()) else { return };
        let weak = self.this.clone();
        ctx.introspect().get_server_info(move |info| {
            let name = info.default_sink_name.as_deref().unwrap_or_default().to_owned();
            if let Some(s) = weak.upgrade() {
                *s.sink.borrow_mut() = name.clone();
                s.query_sink(&name);
                s.query_sinks(&name);
            }
        });
    }

    fn query_sinks(&self, active_name: &str) {
        let ctx = self.context.borrow();
        let Some(ctx) = ctx.as_ref() else { return };
        let weak = self.this.clone();
        let active_name = active_name.to_owned();
        let collected = Rc::new(RefCell::new(Vec::<SinkInfo>::new()));
        ctx.introspect().get_sink_info_list(move |result| match result {
            ListResult::Item(info) => {
                if let Some(name) = info.name.as_deref() {
                    let description = info.description.as_deref().unwrap_or(name).to_owned();
                    collected.borrow_mut().push(SinkInfo {
                        name: name.to_owned(),
                        description,
                        active: name == active_name,
                    });
                }
            }
            ListResult::End => {
                if let Some(s) = weak.upgrade() {
                    let sinks = collected.borrow().clone();
                    s.update(|a| a.sinks = sinks);
                }
            }
            ListResult::Error => {}
        });
    }

    fn query_sink(&self, name: &str) {
        if name.is_empty() {
            self.volumes.set(None);
            self.update(|a| a.has_sink = false);
            return;
        }
        let ctx = self.context.borrow();
        let Some(ctx) = ctx.as_ref() else { return };
        let weak = self.this.clone();
        ctx.introspect().get_sink_info_by_name(name, move |result| {
            let (ListResult::Item(info), Some(s)) = (result, weak.upgrade()) else { return };
            s.volumes.set(Some(info.volume));
            let headphones = info
                .active_port
                .as_ref()
                .and_then(|p| p.name.as_deref())
                .is_some_and(|n| n.contains("headphone") || n.contains("headset"));
            let description = info.description.as_deref().unwrap_or_default().to_owned();
            s.update(|a| {
                a.has_sink = true;
                a.volume = percent(info.volume.max());
                a.muted = info.mute;
                a.description = description;
                a.headphones = headphones;
            });
        });
    }

    /// Set the volume (percent, at most `max`). Raising it unmutes, like volume keys do.
    pub fn set_volume(&self, pct: u32, max: u32) {
        let pct = pct.min(max.clamp(1, 150));
        let Some(mut cv) = self.volumes.get() else { return };
        let sink = self.sink.borrow().clone();
        let ctx = self.context.borrow();
        let Some(ctx) = ctx.as_ref().filter(|_| self.ready.get() && !sink.is_empty()) else { return };
        if cv.scale(volume(pct)).is_none() {
            return;
        }
        let raise = pct > self.state.borrow().volume;
        let mut introspect = ctx.introspect();
        introspect.set_sink_volume_by_name(&sink, &cv, None);
        let unmute = raise && self.state.borrow().muted;
        if unmute {
            introspect.set_sink_mute_by_name(&sink, false, None);
        }
        // Show it now; the server confirms shortly. Fast scrolling builds on this value.
        self.volumes.set(Some(cv));
        self.update(|a| {
            a.volume = pct;
            if unmute {
                a.muted = false;
            }
        });
    }

    /// Change the volume by `delta` percent, stepping to multiples of the step.
    pub fn change_volume(&self, delta: i32, max: u32) {
        let current = self.state.borrow().volume as i32;
        let step = delta.unsigned_abs().max(1) as i32;
        let target = if delta > 0 { (current / step + 1) * step } else { (current + step - 1) / step * step - step };
        self.set_volume(target.max(0) as u32, max);
    }

    pub fn set_muted(&self, muted: bool) {
        let sink = self.sink.borrow().clone();
        let ctx = self.context.borrow();
        let Some(ctx) = ctx.as_ref().filter(|_| self.ready.get() && !sink.is_empty()) else { return };
        ctx.introspect().set_sink_mute_by_name(&sink, muted, None);
        self.update(|a| a.muted = muted);
    }

    pub fn toggle_mute(&self) {
        let muted = self.state.borrow().muted;
        self.set_muted(!muted);
    }

    pub fn set_default_sink(&self, name: &str) {
        let mut ctx = self.context.borrow_mut();
        let Some(ctx) = ctx.as_mut().filter(|_| self.ready.get()) else { return };
        ctx.set_default_sink(name, |_| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_round_trips() {
        for p in [0, 1, 5, 33, 50, 99, 100, 150] {
            assert_eq!(percent(volume(p)), p);
        }
    }

    #[test]
    fn icons_and_text() {
        let a = Audio {
            available: true,
            has_sink: true,
            volume: 40,
            muted: false,
            description: "Speakers".into(),
            headphones: false,
            sinks: Vec::new(),
        };
        assert_eq!(a.icon_names()[0], "audio-volume-medium-symbolic");
        assert_eq!(a.describe(), "40% · Speakers");
        let a = Audio { muted: true, ..a };
        assert_eq!(a.icon_names()[0], "audio-volume-muted-symbolic");
        assert_eq!(a.describe(), "Muted · Speakers");
    }
}
