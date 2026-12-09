//! Native Wayland night light / gamma control via `zwlr_gamma_control_manager_v1`.
//! No external `hyprsunset` or `wlsunset` process is needed.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use cls_config::{NightLight, NightLightMode, parse_hhmm};
use gtk4::glib;
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_wlr::gamma_control::v1::client::{zwlr_gamma_control_manager_v1, zwlr_gamma_control_v1};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub enabled: bool,
    pub active_temp: u32,
    pub paused_reason: Option<&'static str>,
    pub supported: bool,
}

impl Status {
    pub fn summary(&self) -> String {
        if !self.enabled {
            return "Off".into();
        }
        if let Some(reason) = self.paused_reason {
            return format!("Paused ({reason})");
        }
        if !self.supported {
            return "Unsupported output".into();
        }
        format!("{} K", self.active_temp)
    }
}

type Listener = Box<dyn Fn(&Status) -> bool>;

enum WorkerMsg {
    SetGamma { temp: u32, gamma: f32 },
    Stop,
}

#[derive(Clone, Copy)]
struct WorkerEvent {
    supported: bool,
}

pub struct Service {
    config: RefCell<NightLight>,
    fullscreen: Cell<bool>,
    focused_class: RefCell<String>,
    supported: Cell<bool>,
    active_temp: Cell<u32>,
    paused_reason: Cell<Option<&'static str>>,
    worker: RefCell<Option<mpsc::Sender<WorkerMsg>>>,
    timer: RefCell<Option<glib::SourceId>>,
    listeners: RefCell<Vec<Listener>>,
}

thread_local! {
    static SERVICE: Rc<Service> = Rc::new(Service::new());
}

pub fn get() -> Rc<Service> {
    SERVICE.with(Rc::clone)
}

impl Service {
    fn new() -> Self {
        Self {
            config: RefCell::new(NightLight::default()),
            fullscreen: Cell::new(false),
            focused_class: RefCell::new(String::new()),
            supported: Cell::new(true),
            active_temp: Cell::new(6500),
            paused_reason: Cell::new(None),
            worker: RefCell::new(None),
            timer: RefCell::new(None),
            listeners: RefCell::new(Vec::new()),
        }
    }

    pub fn status(&self) -> Status {
        Status {
            enabled: self.config.borrow().enabled,
            active_temp: self.active_temp.get(),
            paused_reason: self.paused_reason.get(),
            supported: self.supported.get(),
        }
    }

    pub fn subscribe(&self, f: impl Fn(&Status) -> bool + 'static) {
        let st = self.status();
        if f(&st) {
            self.listeners.borrow_mut().push(Box::new(f));
        }
    }

    fn notify(&self) {
        let st = self.status();
        self.listeners.borrow_mut().retain(|f| f(&st));
    }

    pub fn apply_config(self: &Rc<Self>, cfg: &NightLight) {
        let was_enabled = self.config.borrow().enabled;
        *self.config.borrow_mut() = cfg.clone();
        if !cfg.enabled {
            self.stop_worker();
            self.active_temp.set(6500);
            self.paused_reason.set(None);
            self.supported.set(true);
            self.notify();
            return;
        }
        if !was_enabled || self.worker.borrow().is_none() {
            self.start_worker();
        }
        self.recompute();
    }

    pub fn set_focus_state(&self, fullscreen: bool, app_class: &str) {
        let changed = self.fullscreen.replace(fullscreen) != fullscreen
            || *self.focused_class.borrow() != app_class;
        if changed {
            *self.focused_class.borrow_mut() = app_class.to_owned();
            if self.config.borrow().enabled {
                self.recompute();
            }
        }
    }

    fn recompute(&self) {
        let cfg = self.config.borrow().clone();
        if !cfg.enabled {
            return;
        }
        let reason = if cfg.pause_fullscreen && self.fullscreen.get() {
            Some("fullscreen")
        } else {
            let cls = self.focused_class.borrow().to_ascii_lowercase();
            if !cls.is_empty()
                && cfg
                    .pause_apps
                    .iter()
                    .any(|p| !p.trim().is_empty() && cls.contains(&p.trim().to_ascii_lowercase()))
            {
                Some("app rule")
            } else {
                None
            }
        };
        let (temp, gamma) = if reason.is_some() {
            (6500, 1.0)
        } else {
            let (now_min, doy, utc_off) = local_time_parts();
            (scheduled_temp(&cfg, now_min, doy, utc_off), cfg.gamma.clamp(0.5, 1.0))
        };
        let changed = self.paused_reason.replace(reason) != reason || self.active_temp.replace(temp) != temp;
        if let Some(tx) = self.worker.borrow().as_ref() {
            let _ = tx.send(WorkerMsg::SetGamma { temp, gamma });
        }
        if changed {
            self.notify();
        }
    }

    fn start_worker(self: &Rc<Self>) {
        self.stop_worker();
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let (ev_tx, ev_rx) = async_channel::unbounded::<WorkerEvent>();
        *self.worker.borrow_mut() = Some(tx);

        std::thread::Builder::new()
            .name("cls-night-light".into())
            .spawn(move || run_wayland_worker(rx, ev_tx))
            .ok();

        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(ev) = ev_rx.recv().await {
                let Some(svc) = weak.upgrade() else { break };
                if svc.supported.replace(ev.supported) != ev.supported {
                    svc.notify();
                }
            }
        });

        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local(Duration::from_secs(30), move || {
            let Some(svc) = weak.upgrade() else { return glib::ControlFlow::Break };
            if !svc.config.borrow().enabled {
                return glib::ControlFlow::Break;
            }
            svc.recompute();
            glib::ControlFlow::Continue
        });
        *self.timer.borrow_mut() = Some(id);
    }

    fn stop_worker(&self) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
        if let Some(tx) = self.worker.borrow_mut().take() {
            let _ = tx.send(WorkerMsg::Stop);
        }
    }
}

// ---- Wayland wlr-gamma-control worker --------------------------------------------------

struct OutputGamma {
    output: wl_output::WlOutput,
    control: Option<zwlr_gamma_control_v1::ZwlrGammaControlV1>,
    ramp_size: usize,
    failed: bool,
}

struct WaylandState {
    manager: Option<zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1>,
    outputs: HashMap<u32, OutputGamma>,
    temp: u32,
    gamma: f32,
    ev_tx: async_channel::Sender<WorkerEvent>,
}

impl WaylandState {
    fn apply_all(&self) {
        let mut any_ok = false;
        let mut any_out = false;
        for out in self.outputs.values() {
            any_out = true;
            if out.failed || out.ramp_size == 0 {
                continue;
            }
            let Some(ctrl) = out.control.as_ref() else { continue };
            any_ok = true;
            let ramp = build_gamma_ramp(out.ramp_size, self.temp, self.gamma);
            if let Ok(file) = write_ramp_memfd(&ramp) {
                ctrl.set_gamma(file.as_fd());
            }
        }
        let supported = !any_out || any_ok;
        let _ = self.ev_tx.try_send(WorkerEvent { supported });
    }
}

fn poll_readable(fd: i32, timeout_ms: i32) -> bool {
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    const POLLIN: i16 = 0x0001;
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    }
    let mut pfd = PollFd { fd, events: POLLIN, revents: 0 };
    // SAFETY: pfd is a valid single-element stack struct for the duration of the syscall.
    let rc = unsafe { poll(&mut pfd, 1, timeout_ms) };
    rc > 0 && (pfd.revents & POLLIN) != 0
}

fn write_ramp_memfd(ramp: &[u16]) -> std::io::Result<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = dir.join(format!("cls-gamma-{}-{nanos}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    // Unlink immediately so no file lingers even on abrupt exit.
    let _ = std::fs::remove_file(&path);
    let mut bytes = Vec::with_capacity(ramp.len() * 2);
    for &v in ramp {
        bytes.extend_from_slice(&v.to_ne_bytes());
    }
    file.write_all(&bytes)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

fn run_wayland_worker(rx: mpsc::Receiver<WorkerMsg>, ev_tx: async_channel::Sender<WorkerEvent>) {
    let Ok(conn) = Connection::connect_to_env() else { return };
    let display = conn.display();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    display.get_registry(&qh, ());

    let mut state = WaylandState {
        manager: None,
        outputs: HashMap::new(),
        temp: 6500,
        gamma: 1.0,
        ev_tx,
    };

    let _ = queue.roundtrip(&mut state);
    if state.manager.is_none() {
        let _ = state.ev_tx.try_send(WorkerEvent { supported: false });
        return;
    }
    if let Some(mgr) = state.manager.as_ref() {
        for out in state.outputs.values_mut() {
            if out.control.is_none() {
                out.control = Some(mgr.get_gamma_control(&out.output, &qh, out.output.id().protocol_id()));
            }
        }
    }
    let _ = queue.roundtrip(&mut state);

    loop {
        while let Ok(msg) = rx.try_recv() {
            match msg {
                WorkerMsg::SetGamma { temp, gamma } => {
                    state.temp = temp;
                    state.gamma = gamma;
                    state.apply_all();
                }
                WorkerMsg::Stop => {
                    for out in state.outputs.values_mut() {
                        if let Some(ctrl) = out.control.take() {
                            ctrl.destroy();
                        }
                    }
                    let _ = conn.flush();
                    return;
                }
            }
        }
        let _ = conn.flush();
        let _ = queue.dispatch_pending(&mut state);
        if let Some(guard) = conn.prepare_read() {
            if poll_readable(conn.backend().poll_fd().as_raw_fd(), 80) {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
        let _ = queue.dispatch_pending(&mut state);
        if let Ok(msg) = rx.recv_timeout(Duration::from_millis(40)) {
            match msg {
                WorkerMsg::SetGamma { temp, gamma } => {
                    state.temp = temp;
                    state.gamma = gamma;
                    state.apply_all();
                }
                WorkerMsg::Stop => {
                    for out in state.outputs.values_mut() {
                        if let Some(ctrl) = out.control.take() {
                            ctrl.destroy();
                        }
                    }
                    let _ = conn.flush();
                    return;
                }
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for WaylandState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } => {
                if interface == "zwlr_gamma_control_manager_v1" {
                    let mgr = registry.bind::<zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    );
                    for out in state.outputs.values_mut() {
                        if out.control.is_none() {
                            out.control = Some(mgr.get_gamma_control(&out.output, qh, out.output.id().protocol_id()));
                        }
                    }
                    state.manager = Some(mgr);
                } else if interface == "wl_output" {
                    let output = registry.bind::<wl_output::WlOutput, _, _>(name, version.min(4), qh, ());
                    let id = output.id().protocol_id();
                    let control = state.manager.as_ref().map(|m| m.get_gamma_control(&output, qh, id));
                    state.outputs.insert(
                        name,
                        OutputGamma { output, control, ramp_size: 0, failed: false },
                    );
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(mut out) = state.outputs.remove(&name)
                    && let Some(ctrl) = out.control.take()
                {
                    ctrl.destroy();
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(WaylandState: ignore wl_output::WlOutput);
delegate_noop!(WaylandState: ignore zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1);

impl Dispatch<zwlr_gamma_control_v1::ZwlrGammaControlV1, u32> for WaylandState {
    fn event(
        state: &mut Self,
        _: &zwlr_gamma_control_v1::ZwlrGammaControlV1,
        event: zwlr_gamma_control_v1::Event,
        output_id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(out) = state.outputs.values_mut().find(|o| o.output.id().protocol_id() == *output_id) else {
            return;
        };
        match event {
            zwlr_gamma_control_v1::Event::GammaSize { size } => {
                out.ramp_size = size as usize;
                out.failed = false;
                state.apply_all();
            }
            zwlr_gamma_control_v1::Event::Failed => {
                out.failed = true;
                state.apply_all();
            }
            _ => {}
        }
    }
}

use wayland_client::Proxy;

// ---- Pure math: Planckian RGB, gamma ramp, schedule & solar times --------------------

/// Tanner Helland blackbody approximation, normalized so 6500 K yields `(1.0, 1.0, 1.0)`.
pub fn kelvin_to_rgb(kelvin: u32) -> (f64, f64, f64) {
    let k = (kelvin.clamp(1000, 12000) as f64) / 100.0;
    let r = if k <= 66.0 {
        1.0
    } else {
        (329.698727446 * (k - 60.0).powf(-0.1332047592) / 255.0).clamp(0.0, 1.0)
    };
    let g = if k <= 66.0 {
        ((99.4708025861 * k.ln() - 161.1195681661) / 255.0).clamp(0.0, 1.0)
    } else {
        (288.1221695283 * (k - 60.0).powf(-0.0755148492) / 255.0).clamp(0.0, 1.0)
    };
    let b = if k >= 66.0 {
        1.0
    } else if k <= 19.0 {
        0.0
    } else {
        ((138.5177312231 * (k - 10.0).ln() - 305.0447927307) / 255.0).clamp(0.0, 1.0)
    };
    // At 6500K, Helland gives ~ (1.0, 0.992, 0.985); snap 6500K cleanly to (1, 1, 1).
    if kelvin == 6500 { (1.0, 1.0, 1.0) } else { (r, g, b) }
}

/// Build `3 * size` u16 gamma LUT values `[R0..Rn, G0..Gn, B0..Bn]`.
pub fn build_gamma_ramp(size: usize, kelvin: u32, gamma: f32) -> Vec<u16> {
    if size == 0 {
        return Vec::new();
    }
    let (r_mul, g_mul, b_mul) = kelvin_to_rgb(kelvin);
    let exp = 1.0 / f64::from(gamma.clamp(0.5, 1.0));
    let mut out = vec![0u16; size * 3];
    let denom = (size.saturating_sub(1)).max(1) as f64;
    for i in 0..size {
        let base = (i as f64 / denom).powf(exp);
        out[i] = ((base * r_mul).clamp(0.0, 1.0) * 65535.0).round() as u16;
        out[size + i] = ((base * g_mul).clamp(0.0, 1.0) * 65535.0).round() as u16;
        out[2 * size + i] = ((base * b_mul).clamp(0.0, 1.0) * 65535.0).round() as u16;
    }
    out
}

/// Approximate local `(sunrise_min, sunset_min)` in minutes since midnight using NOAA solar equations.
pub fn solar_times(day_of_year: u32, lat_deg: f64, lon_deg: f64, utc_offset_min: i32) -> (f64, f64) {
    let lat = lat_deg.clamp(-89.0, 89.0).to_radians();
    let d = f64::from(day_of_year.clamp(1, 366));
    let gamma = 2.0 * std::f64::consts::PI / 365.0 * (d - 1.0);
    let eqtime = 229.18
        * (0.000075 + 0.001868 * gamma.cos() - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());
    let decl = 0.006918 - 0.399912 * gamma.cos() + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.00148 * (3.0 * gamma).sin();
    let cos_ha = (90.833f64.to_radians().cos() / (lat.cos() * decl.cos())) - lat.tan() * decl.tan();
    if cos_ha >= 1.0 {
        return (12.0 * 60.0, 12.0 * 60.0); // Polar night
    }
    if cos_ha <= -1.0 {
        return (0.0, 24.0 * 60.0); // Midnight sun
    }
    let ha = cos_ha.acos().to_degrees();
    let sunrise_utc = 720.0 - 4.0 * (lon_deg + ha) - eqtime;
    let sunset_utc = 720.0 - 4.0 * (lon_deg - ha) - eqtime;
    let off = f64::from(utc_offset_min);
    ((sunrise_utc + off).rem_euclid(1440.0), (sunset_utc + off).rem_euclid(1440.0))
}

/// Compute target Kelvin at `now_min` (minutes since midnight).
pub fn scheduled_temp(cfg: &NightLight, now_min: f64, day_of_year: u32, utc_offset_min: i32) -> u32 {
    match cfg.mode {
        NightLightMode::Manual => cfg.night_temp,
        NightLightMode::Schedule => {
            let start = f64::from(parse_hhmm(&cfg.start_time).unwrap_or(21 * 60));
            let end = f64::from(parse_hhmm(&cfg.end_time).unwrap_or(7 * 60));
            interpolate_window(now_min, start, end, f64::from(cfg.transition_minutes), cfg.day_temp, cfg.night_temp)
        }
        NightLightMode::Location => {
            let (sunrise, sunset) = solar_times(day_of_year, cfg.latitude, cfg.longitude, utc_offset_min);
            interpolate_window(now_min, sunset, sunrise, f64::from(cfg.transition_minutes), cfg.day_temp, cfg.night_temp)
        }
    }
}

fn interpolate_window(now: f64, night_start: f64, night_end: f64, trans: f64, day_temp: u32, night_temp: u32) -> u32 {
    let trans = trans.max(0.0);
    let half = trans / 2.0;
    let night_factor = if (night_start - night_end).abs() < 1.0 {
        1.0
    } else {
        let in_night = if night_start > night_end {
            now >= night_start || now < night_end
        } else {
            now >= night_start && now < night_end
        };
        if trans <= 0.0 {
            if in_night { 1.0 } else { 0.0 }
        } else {
            let dist_start = circular_signed_dist(now, night_start);
            let dist_end = circular_signed_dist(now, night_end);
            if dist_start.abs() <= half {
                ((dist_start + half) / trans).clamp(0.0, 1.0)
            } else if dist_end.abs() <= half {
                (1.0 - (dist_end + half) / trans).clamp(0.0, 1.0)
            } else if in_night {
                1.0
            } else {
                0.0
            }
        }
    };
    let t = f64::from(day_temp) + (f64::from(night_temp) - f64::from(day_temp)) * night_factor;
    t.round() as u32
}

fn circular_signed_dist(a: f64, b: f64) -> f64 {
    let mut d = (a - b).rem_euclid(1440.0);
    if d > 720.0 {
        d -= 1440.0;
    }
    d
}

fn local_time_parts() -> (f64, u32, i32) {
    if let Ok(dt) = glib::DateTime::now_local() {
        let now_min = f64::from(dt.hour() * 60 + dt.minute()) + f64::from(dt.seconds()) / 60.0;
        let doy = dt.day_of_year().max(1) as u32;
        let utc_off = (dt.utc_offset().as_seconds() / 60) as i32;
        return (now_min, doy, utc_off);
    }
    (12.0 * 60.0, 172, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blackbody_and_ramp_work() {
        assert_eq!(kelvin_to_rgb(6500), (1.0, 1.0, 1.0));
        let (r, g, b) = kelvin_to_rgb(3500);
        assert!(r > g && g > b);
        let ramp = build_gamma_ramp(256, 4000, 1.0);
        assert_eq!(ramp.len(), 256 * 3);
        assert_eq!(ramp[0], 0);
        assert_eq!(ramp[255], 65535); // Red stays full at 4000K
        assert!(ramp[256 + 255] < 65535); // Green attenuated
        assert!(ramp[512 + 255] < ramp[256 + 255]); // Blue attenuated further
    }

    #[test]
    fn schedule_and_solar_interpolate() {
        let cfg = NightLight {
            mode: NightLightMode::Schedule,
            day_temp: 6500,
            night_temp: 3500,
            start_time: "21:00".into(),
            end_time: "07:00".into(),
            transition_minutes: 30,
            ..NightLight::default()
        };
        assert_eq!(scheduled_temp(&cfg, 14.0 * 60.0, 172, 0), 6500);
        assert_eq!(scheduled_temp(&cfg, 23.0 * 60.0, 172, 0), 3500);
        assert_eq!(scheduled_temp(&cfg, 21.0 * 60.0, 172, 0), 5000);

        let (sr, ss) = solar_times(172, 60.17, 24.94, 180); // Helsinki summer solstice
        assert!(sr < 360.0 && ss > 1260.0, "sr={sr}, ss={ss}");
    }
}
