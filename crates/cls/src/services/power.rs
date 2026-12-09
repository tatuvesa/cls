//! Power profiles (`power-profiles-daemon`), AC/battery profile switching, low-battery
//! alerts, idle sleep/lock timers, and session power actions.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;

use cls_config::{Power, SuspendAction};
use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::battery::{self, Charge};
use super::idle::{IdleEvent, IdleStage, IdleWatcher};
use super::{Listeners, Props, prop};

const CANDIDATES: [(&str, &str); 2] = [
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
    ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PowerState {
    pub available: bool,
    pub active_profile: String,
    pub profiles: Vec<String>,
    pub inhibited: bool,
}

impl PowerState {
    pub fn label(profile: &str) -> &'static str {
        match profile {
            "power-saver" => "Power saver",
            "balanced" => "Balanced",
            "performance" => "Performance",
            _ => "Unknown",
        }
    }

    pub fn icon_name(profile: &str) -> &'static str {
        match profile {
            "power-saver" => "power-profile-power-saver-symbolic",
            "performance" => "power-profile-performance-symbolic",
            _ => "power-profile-balanced-symbolic",
        }
    }
}

pub struct Service {
    state: RefCell<PowerState>,
    listeners: Listeners<PowerState>,
    conn: RefCell<Option<gio::DBusConnection>>,
    endpoint: RefCell<Option<(&'static str, &'static str)>>,
    watch: RefCell<Option<gio::SignalSubscription>>,
    config: RefCell<Power>,
    idle: IdleWatcher,
    last_on_battery: Cell<Option<bool>>,
    alerted_level: Cell<u8>, // 0 = none, 1 = low, 2 = critical
}

thread_local! {
    static SERVICE: OnceCell<Rc<Service>> = const { OnceCell::new() };
}

pub fn get() -> Rc<Service> {
    SERVICE.with(|s| s.get_or_init(Service::start).clone())
}

impl Service {
    fn start() -> Rc<Self> {
        let service = Rc::new(Self {
            state: RefCell::default(),
            listeners: Listeners::default(),
            conn: RefCell::default(),
            endpoint: RefCell::default(),
            watch: RefCell::default(),
            config: RefCell::default(),
            idle: IdleWatcher::default(),
            last_on_battery: Cell::new(None),
            alerted_level: Cell::new(0),
        });
        let weak = Rc::downgrade(&service);
        super::connect(gio::BusType::System, move |conn| {
            let Some(s) = weak.upgrade() else { return };
            *s.conn.borrow_mut() = Some(conn.clone());
            s.probe_daemon(0);
        });

        let weak = Rc::downgrade(&service);
        battery::get().subscribe(move |b| {
            let Some(s) = weak.upgrade() else { return false };
            s.on_battery_update(b);
            true
        });

        service
    }

    fn probe_daemon(self: &Rc<Self>, idx: usize) {
        let Some((name, path)) = CANDIDATES.get(idx).copied() else {
            return;
        };
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn else { return };
        let weak = Rc::downgrade(self);
        let conn_cb = conn.clone();
        super::get_all(&conn, name, path, name, move |props| {
            let Some(s) = weak.upgrade() else { return };
            if props.is_empty() {
                s.probe_daemon(idx + 1);
                return;
            }
            *s.endpoint.borrow_mut() = Some((name, path));
            let w = Rc::downgrade(&s);
            *s.watch.borrow_mut() = Some(super::on_props_changed(&conn_cb, name, path, name, move |changed, _| {
                if let Some(s) = w.upgrade() {
                    s.apply_props(&changed);
                }
            }));
            s.apply_props(&props);
        });
    }

    fn apply_props(&self, props: &Props) {
        let mut st = self.state.borrow().clone();
        st.available = true;
        if let Some(active) = prop::<String>(props, "ActiveProfile") {
            st.active_profile = active;
        }
        if let Some(v) = props.get("Profiles")
            && let Some(list) = v.get::<Vec<HashMap<String, glib::Variant>>>()
        {
            let profiles: Vec<String> = list
                .into_iter()
                .filter_map(|m| m.get("Profile").and_then(|v| v.get::<String>()))
                .collect();
            if !profiles.is_empty() {
                st.profiles = profiles;
            }
        }
        if *self.state.borrow() != st {
            *self.state.borrow_mut() = st.clone();
            self.listeners.emit(&st);
        }
    }

    pub fn subscribe(&self, f: impl Fn(&PowerState) -> bool + 'static) {
        let cur = self.state.borrow().clone();
        self.listeners.add(&cur, f);
    }

    pub fn current(&self) -> PowerState {
        self.state.borrow().clone()
    }

    pub fn set_profile(&self, profile: &str) -> bool {
        let conn = self.conn.borrow().clone();
        let ep = *self.endpoint.borrow();
        let (Some(conn), Some((name, path))) = (conn, ep) else { return false };
        if !self.state.borrow().profiles.iter().any(|p| p == profile) {
            return false;
        }
        let args = (name, "ActiveProfile", profile.to_variant()).to_variant();
        conn.call(
            Some(name),
            path,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
            |res| {
                if let Err(e) = res {
                    eprintln!("cls: power: failed to set ActiveProfile: {e}");
                }
            },
        );
        let mut st = self.state.borrow().clone();
        if st.active_profile != profile {
            st.active_profile = profile.to_owned();
            *self.state.borrow_mut() = st.clone();
            self.listeners.emit(&st);
        }
        true
    }

    pub fn cycle_profile(&self) -> Option<String> {
        let st = self.state.borrow().clone();
        if !st.available || st.profiles.is_empty() {
            return None;
        }
        let idx = st.profiles.iter().position(|p| p == &st.active_profile).unwrap_or(0);
        let next = st.profiles[(idx + 1) % st.profiles.len()].clone();
        self.set_profile(&next).then_some(next)
    }

    pub fn set_inhibited(&self, inhibited: bool) {
        let mut st = self.state.borrow().clone();
        if st.inhibited == inhibited {
            return;
        }
        st.inhibited = inhibited;
        *self.state.borrow_mut() = st.clone();
        self.listeners.emit(&st);
        self.sync_idle();
    }

    pub fn apply_config(&self, cfg: &Power) {
        *self.config.borrow_mut() = cfg.clone();
        self.sync_idle();
    }

    fn on_battery_update(&self, b: &battery::Battery) {
        if !b.present {
            return;
        }
        let on_battery = matches!(b.charge, Charge::Discharging | Charge::Empty);
        let prev = self.last_on_battery.replace(Some(on_battery));
        if prev != Some(on_battery) {
            if !on_battery {
                self.alerted_level.set(0);
            }
            let cfg = self.config.borrow().clone();
            let wanted = if on_battery { &cfg.battery_profile } else { &cfg.ac_profile };
            if !wanted.trim().is_empty() {
                self.set_profile(wanted.trim());
            }
            self.sync_idle();
        }
        let cfg = self.config.borrow().clone();
        if on_battery && cfg.battery_low_notify {
            let pct = b.percent.round() as u32;
            if pct <= cfg.battery_critical_percent && self.alerted_level.get() < 2 {
                self.alerted_level.set(2);
                send_battery_alert("Battery critical", &format!("{pct}% remaining — plug in soon"), true);
            } else if pct <= cfg.battery_low_percent && self.alerted_level.get() < 1 {
                self.alerted_level.set(1);
                send_battery_alert("Battery low", &format!("{pct}% remaining"), false);
            }
        }
    }

    fn sync_idle(&self) {
        let cfg = self.config.borrow().clone();
        if self.state.borrow().inhibited {
            self.idle.configure(&[], |_| {});
            return;
        }
        let on_battery = self.last_on_battery.get().unwrap_or(false);
        let timers = if on_battery {
            [
                (cfg.battery_lock_mins, IdleStage::Lock),
                (cfg.battery_dpms_mins, IdleStage::Dpms),
                (cfg.battery_suspend_mins, IdleStage::Suspend),
            ]
        } else {
            [
                (cfg.ac_lock_mins, IdleStage::Lock),
                (cfg.ac_dpms_mins, IdleStage::Dpms),
                (cfg.ac_suspend_mins, IdleStage::Suspend),
            ]
        };
        let cfg_for_cb = cfg;
        self.idle.configure(&timers, move |ev| match ev {
            IdleEvent::Idled(IdleStage::Lock) => run_lock(&cfg_for_cb),
            IdleEvent::Idled(IdleStage::Dpms) => {
                let _ = cls_hypr::dispatch("hl.dsp.dpms(\"off\")");
            }
            IdleEvent::Resumed(IdleStage::Dpms) => {
                let _ = cls_hypr::dispatch("hl.dsp.dpms(\"on\")");
            }
            IdleEvent::Idled(IdleStage::Suspend) => {
                run_suspend_with_optional_lock(&cfg_for_cb, cfg_for_cb.suspend_action.systemctl_arg());
            }
            _ => {}
        });
    }
}

pub fn resolve_lock_command(cfg: &Power) -> Option<String> {
    let cmd = cfg.lock_command.trim();
    if cmd.is_empty() {
        return Some("loginctl lock-session".into());
    }
    // If the default `hyprlock` isn't installed on a clean machine, try common lockers
    // before falling back to loginctl.
    if cmd == "hyprlock" && glib::find_program_in_path("hyprlock").is_none() {
        for fallback in ["swaylock", "gtklock"] {
            if glib::find_program_in_path(fallback).is_some() {
                return Some(fallback.into());
            }
        }
        return Some("loginctl lock-session".into());
    }
    Some(cmd.to_owned())
}

fn run_lock(cfg: &Power) {
    if let Some(cmd) = resolve_lock_command(cfg) {
        crate::services::run_command(&cmd);
    }
}

fn run_suspend_with_optional_lock(cfg: &Power, systemctl_arg: &str) {
    if cfg.lock_before_suspend
        && let Some(lock) = resolve_lock_command(cfg)
    {
        // Give the lock screen a moment to grab the surface before suspending so the
        // desktop doesn't flash on resume.
        let cmd = format!("({lock}) >/dev/null 2>&1 & sleep 0.35 && systemctl {systemctl_arg}");
        let _ = Command::new("sh").args(["-c", &cmd]).spawn();
        return;
    }
    let _ = Command::new("systemctl").arg(systemctl_arg).spawn();
}

pub fn run_session_action(action: &str, cfg: &Power) {
    match action {
        "lock" => run_lock(cfg),
        "logout" => {
            let _ = cls_hypr::dispatch("hl.dsp.exit()");
        }
        "suspend" => run_suspend_with_optional_lock(cfg, cfg.suspend_action.systemctl_arg()),
        "hibernate" => run_suspend_with_optional_lock(cfg, SuspendAction::Hibernate.systemctl_arg()),
        "reboot" => {
            let _ = Command::new("systemctl").arg("reboot").spawn();
        }
        "reboot-uefi" => {
            let _ = Command::new("systemctl").args(["reboot", "--firmware-setup"]).spawn();
        }
        "poweroff" => {
            let _ = Command::new("systemctl").arg("poweroff").spawn();
        }
        _ => {}
    }
}

fn send_battery_alert(summary: &str, body: &str, critical: bool) {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let mut hints = HashMap::<String, glib::Variant>::new();
    hints.insert("urgency".into(), (if critical { 2u8 } else { 1u8 }).to_variant());
    let args = (
        "CLS",
        0u32,
        if critical { "battery-empty-symbolic" } else { "battery-caution-symbolic" },
        summary,
        body,
        Vec::<String>::new(),
        hints,
        if critical { 0i32 } else { 7000i32 },
    )
        .to_variant();
    conn.call(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&args),
        Some(glib::VariantTy::new("(u)").expect("valid type")),
        gio::DBusCallFlags::NO_AUTO_START,
        2000,
        gio::Cancellable::NONE,
        |_| {},
    );
}
