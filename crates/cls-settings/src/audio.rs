//! Audio page: live PipeWire / PulseAudio mixer inside CLS Settings.
//! Controls master output & microphone volume/mute, default devices & ports, per-app
//! playback & recording volume/mute/routing, hardware card profiles (HDMI/A2DP/HFP),
//! and bar widget audio preferences.

use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;

use crate::Ctx;
use crate::rows::{entry, group, spin, switch};

#[derive(Debug, Clone)]
struct PortInfo {
    name: String,
    description: String,
    available: bool,
}

#[derive(Debug, Clone)]
struct DeviceNode {
    index: u32,
    name: String,
    description: String,
    volume_pct: u32,
    muted: bool,
    is_monitor: bool,
    ports: Vec<PortInfo>,
    active_port: String,
}

#[derive(Debug, Clone)]
struct AppStream {
    id: u32,
    app_name: String,
    media_name: String,
    icon_name: String,
    binary: String,
    device_index: u32,
    volume_pct: u32,
    muted: bool,
}

#[derive(Debug, Clone)]
struct CardProfile {
    name: String,
    description: String,
    available: bool,
}

#[derive(Debug, Clone)]
struct AudioCard {
    name: String,
    description: String,
    profiles: Vec<CardProfile>,
    active_profile: String,
}

#[derive(Debug, Clone, Default)]
struct AudioSnapshot {
    available: bool,
    default_sink: String,
    default_source: String,
    sinks: Vec<DeviceNode>,
    sources: Vec<DeviceNode>,
    playback_apps: Vec<AppStream>,
    recording_apps: Vec<AppStream>,
    cards: Vec<AudioCard>,
}

fn run_async<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    let done = RefCell::new(Some(done));
    glib::timeout_add_local(Duration::from_millis(25), move || match rx.try_recv() {
        Ok(val) => {
            if let Some(f) = done.borrow_mut().take() {
                f(val);
            }
            glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
    });
}

fn pactl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("pactl")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .map_err(|e| format!("Could not run pactl: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if err.is_empty() { "pactl failed".into() } else { err })
    }
}

fn pactl_bg(args: Vec<String>) {
    std::thread::spawn(move || {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let _ = pactl(&refs);
    });
}

fn fetch_snapshot() -> AudioSnapshot {
    let Ok(default_sink) = pactl(&["get-default-sink"]) else {
        return AudioSnapshot::default();
    };
    let default_source = pactl(&["get-default-source"]).unwrap_or_default();
    let sinks = pactl(&["list", "sinks"]).map(|s| parse_devices(&s, "Sink #")).unwrap_or_default();
    let sources: Vec<DeviceNode> = pactl(&["list", "sources"])
        .map(|s| parse_devices(&s, "Source #"))
        .unwrap_or_default()
        .into_iter()
        .filter(|src| !src.is_monitor)
        .collect();
    let playback_apps = pactl(&["list", "sink-inputs"])
        .map(|s| parse_streams(&s, "Sink Input #", "Sink:"))
        .unwrap_or_default();
    let recording_apps = pactl(&["list", "source-outputs"])
        .map(|s| parse_streams(&s, "Source Output #", "Source:"))
        .unwrap_or_default()
        .into_iter()
        .filter(|s| !s.media_name.eq_ignore_ascii_case("Peak detect"))
        .collect();
    let cards = pactl(&["list", "cards"]).map(|s| parse_cards(&s)).unwrap_or_default();

    AudioSnapshot {
        available: true,
        default_sink: default_sink.trim().to_owned(),
        default_source: default_source.trim().to_owned(),
        sinks,
        sources,
        playback_apps,
        recording_apps,
        cards,
    }
}

fn parse_percent(line: &str) -> Option<u32> {
    // e.g. "Volume: front-left: 65536 / 100% / 0.00 dB,   front-right: 65536 / 100% / 0.00 dB"
    let mut sum = 0u32;
    let mut count = 0u32;
    for tok in line.split_whitespace() {
        if let Some(num) = tok.strip_suffix('%')
            && let Ok(v) = num.parse::<u32>()
        {
            sum += v;
            count += 1;
        }
    }
    (count > 0).then(|| (sum + count / 2) / count)
}

fn parse_quoted_prop(line: &str) -> Option<(&str, String)> {
    let (k, v) = line.trim().split_once('=')?;
    let val = v.trim().trim_matches('"').to_owned();
    Some((k.trim(), val))
}

fn parse_devices(raw: &str, header_prefix: &str) -> Vec<DeviceNode> {
    let mut out = Vec::new();
    let mut cur: Option<DeviceNode> = None;
    let mut in_ports = false;
    let mut in_props = false;

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix(header_prefix) {
            if let Some(d) = cur.take() {
                out.push(d);
            }
            let index = rest.trim().parse().unwrap_or(0);
            cur = Some(DeviceNode {
                index,
                name: String::new(),
                description: String::new(),
                volume_pct: 100,
                muted: false,
                is_monitor: false,
                ports: Vec::new(),
                active_port: String::new(),
            });
            in_ports = false;
            in_props = false;
            continue;
        }
        let Some(dev) = cur.as_mut() else { continue };
        if line.starts_with('\t') && !line.starts_with("\t\t") {
            let trimmed = line.trim();
            in_ports = trimmed == "Ports:";
            in_props = trimmed == "Properties:";
            if let Some(v) = trimmed.strip_prefix("Name:") {
                dev.name = v.trim().to_owned();
            } else if let Some(v) = trimmed.strip_prefix("Description:") {
                dev.description = v.trim().to_owned();
            } else if let Some(v) = trimmed.strip_prefix("Mute:") {
                dev.muted = v.trim() == "yes";
            } else if trimmed.starts_with("Volume:")
                && let Some(pct) = parse_percent(trimmed)
            {
                dev.volume_pct = pct;
            } else if let Some(v) = trimmed.strip_prefix("Monitor of Sink:") {
                let val = v.trim();
                if !val.is_empty() && val != "n/a" {
                    dev.is_monitor = true;
                }
            } else if let Some(v) = trimmed.strip_prefix("Active Port:") {
                dev.active_port = v.trim().to_owned();
            }
        } else if in_ports && line.starts_with("\t\t") && !line.starts_with("\t\t\t") {
            let trimmed = line.trim();
            if let Some((pname, rest)) = trimmed.split_once(": ") {
                let desc = rest.split(" (").next().unwrap_or(rest).trim().to_owned();
                let available = !rest.contains("not available");
                dev.ports.push(PortInfo {
                    name: pname.trim().to_owned(),
                    description: desc,
                    available,
                });
            }
        } else if in_props && line.starts_with("\t\t") {
            if let Some((k, v)) = parse_quoted_prop(line)
                && k == "device.class"
                && v == "monitor"
            {
                dev.is_monitor = true;
            }
        }
    }
    if let Some(d) = cur {
        out.push(d);
    }
    out
}

fn parse_streams(raw: &str, header_prefix: &str, device_field: &str) -> Vec<AppStream> {
    let mut out = Vec::new();
    let mut cur: Option<AppStream> = None;
    let mut in_props = false;

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix(header_prefix) {
            if let Some(s) = cur.take() {
                out.push(s);
            }
            cur = Some(AppStream {
                id: rest.trim().parse().unwrap_or(0),
                app_name: String::new(),
                media_name: String::new(),
                icon_name: String::new(),
                binary: String::new(),
                device_index: 0,
                volume_pct: 100,
                muted: false,
            });
            in_props = false;
            continue;
        }
        let Some(st) = cur.as_mut() else { continue };
        if line.starts_with('\t') && !line.starts_with("\t\t") {
            let trimmed = line.trim();
            in_props = trimmed == "Properties:";
            if let Some(v) = trimmed.strip_prefix(device_field) {
                st.device_index = v.trim().parse().unwrap_or(0);
            } else if let Some(v) = trimmed.strip_prefix("Mute:") {
                st.muted = v.trim() == "yes";
            } else if trimmed.starts_with("Volume:")
                && let Some(pct) = parse_percent(trimmed)
            {
                st.volume_pct = pct;
            }
        } else if in_props && line.starts_with("\t\t") {
            if let Some((k, v)) = parse_quoted_prop(line) {
                match k {
                    "application.name" => st.app_name = v,
                    "media.name" => st.media_name = v,
                    "application.icon_name" => st.icon_name = v,
                    "application.process.binary" => st.binary = v,
                    _ => {}
                }
            }
        }
    }
    if let Some(s) = cur {
        out.push(s);
    }
    out
}

fn parse_cards(raw: &str) -> Vec<AudioCard> {
    let mut out = Vec::new();
    let mut cur: Option<AudioCard> = None;
    let mut in_profiles = false;
    let mut in_props = false;

    for line in raw.lines() {
        if line.starts_with("Card #") {
            if let Some(c) = cur.take() {
                out.push(c);
            }
            cur = Some(AudioCard {
                name: String::new(),
                description: String::new(),
                profiles: Vec::new(),
                active_profile: String::new(),
            });
            in_profiles = false;
            in_props = false;
            continue;
        }
        let Some(card) = cur.as_mut() else { continue };
        if line.starts_with('\t') && !line.starts_with("\t\t") {
            let trimmed = line.trim();
            in_profiles = trimmed == "Profiles:";
            in_props = trimmed == "Properties:";
            if let Some(v) = trimmed.strip_prefix("Name:") {
                card.name = v.trim().to_owned();
            } else if let Some(v) = trimmed.strip_prefix("Active Profile:") {
                card.active_profile = v.trim().to_owned();
            }
        } else if in_profiles && line.starts_with("\t\t") && !line.starts_with("\t\t\t") {
            let trimmed = line.trim();
            if let Some((pname, rest)) = trimmed.split_once(": ") {
                let desc = rest.split(" (sinks:").next().unwrap_or(rest).trim().to_owned();
                let available = !rest.contains("available: no");
                card.profiles.push(CardProfile {
                    name: pname.trim().to_owned(),
                    description: desc,
                    available,
                });
            }
        } else if in_props && line.starts_with("\t\t") {
            if let Some((k, v)) = parse_quoted_prop(line)
                && (k == "device.description" || (k == "alsa.card_name" && card.description.is_empty()))
            {
                card.description = v;
            }
        }
    }
    if let Some(c) = cur {
        out.push(c);
    }
    out
}

fn play_test_sound(ctx: &Ctx) {
    let candidates = [
        "/usr/share/sounds/freedesktop/stereo/audio-volume-change.oga",
        "/usr/share/sounds/freedesktop/stereo/bell.oga",
        "/usr/share/sounds/freedesktop/stereo/complete.oga",
    ];
    let Some(file) = candidates.iter().find(|p| std::path::Path::new(p).exists()).copied() else {
        ctx.toast("No system test sound found");
        return;
    };
    let file = file.to_owned();
    std::thread::spawn(move || {
        let ok = Command::new("pw-play").arg(&file).status().is_ok_and(|s| s.success());
        if !ok {
            let _ = Command::new("paplay").arg(&file).status();
        }
    });
}

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    // Timestamp of last slider interaction so auto-refresh doesn't fight an active drag.
    let last_interact = Rc::new(Cell::new(Instant::now() - Duration::from_secs(10)));

    // ---- 1. Output (Speakers & Headphones) ----
    let out_group = group("Output", Some("Master volume, active speakers/headphones, and port selection."));
    let hdr_box = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    let test_btn = gtk::Button::builder()
        .label("Test sound")
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    {
        let ctx_c = ctx.clone();
        test_btn.connect_clicked(move |_| play_test_sound(&ctx_c));
    }
    let refresh_btn = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Refresh audio devices and apps")
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    hdr_box.append(&test_btn);
    hdr_box.append(&refresh_btn);
    out_group.set_header_suffix(Some(&hdr_box));

    let max_vol = ctx.get(|c| c.widgets.audio.max_volume.clamp(100, 150));
    let out_vol_row = adw::ActionRow::builder().title("Output volume").subtitle("Checking…").build();
    let out_mute_btn = gtk::ToggleButton::builder()
        .icon_name("audio-volume-high-symbolic")
        .tooltip_text("Mute output")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .build();
    let out_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, f64::from(max_vol), 1.0);
    out_scale.set_draw_value(false);
    out_scale.set_width_request(190);
    out_scale.set_valign(gtk::Align::Center);
    let out_pct_lbl = gtk::Label::builder()
        .label("—")
        .width_chars(4)
        .xalign(1.0)
        .css_classes(["numeric", "dim-label"])
        .valign(gtk::Align::Center)
        .build();
    out_vol_row.add_prefix(&out_mute_btn);
    out_vol_row.add_suffix(&out_scale);
    out_vol_row.add_suffix(&out_pct_lbl);
    out_group.add(&out_vol_row);

    let out_rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    p.add(&out_group);

    // ---- 2. Input (Microphone) ----
    let in_group = group("Input", Some("Microphone gain, mute, and active recording device."));
    let in_vol_row = adw::ActionRow::builder().title("Microphone volume").subtitle("Checking…").build();
    let in_mute_btn = gtk::ToggleButton::builder()
        .icon_name("audio-input-microphone-symbolic")
        .tooltip_text("Mute microphone")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .build();
    let in_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
    in_scale.set_draw_value(false);
    in_scale.set_width_request(190);
    in_scale.set_valign(gtk::Align::Center);
    let in_pct_lbl = gtk::Label::builder()
        .label("—")
        .width_chars(4)
        .xalign(1.0)
        .css_classes(["numeric", "dim-label"])
        .valign(gtk::Align::Center)
        .build();
    in_vol_row.add_prefix(&in_mute_btn);
    in_vol_row.add_suffix(&in_scale);
    in_vol_row.add_suffix(&in_pct_lbl);
    in_group.add(&in_vol_row);

    let in_rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    p.add(&in_group);

    // ---- 3. Applications (Per-App Volume, Mute & Routing) ----
    let apps_group = group(
        "Applications",
        Some("Per-application volume, mute, and output/input device routing for running streams."),
    );
    let app_rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    p.add(&apps_group);

    // ---- 4. Hardware Profiles ----
    let cards_group = group(
        "Hardware profiles",
        Some("Switch sound card modes such as Analog Stereo, HDMI, Pro Audio, or Bluetooth A2DP/Headset."),
    );
    let card_rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    p.add(&cards_group);

    // ---- 5. Volume & Bar Widget Preferences ----
    let pref_group = group("Volume and bar widget", Some("Defaults for volume keys, bar scrolling, and over-amplification."));
    pref_group.add(&switch(
        ctx,
        "Show volume percentage in bar",
        "Display numeric percentage next to the bar speaker icon",
        |c| c.widgets.audio.show_percentage,
        |c, v| c.widgets.audio.show_percentage = v,
    ));
    pref_group.add(&spin(
        ctx,
        "Volume step",
        "Percent changed per scroll notch or media key press",
        (1.0, 25.0, 1.0),
        0,
        |c| f64::from(c.widgets.audio.step),
        |c, v| c.widgets.audio.step = v as u32,
    ));
    {
        let out_scale_c = out_scale.clone();
        pref_group.add(&spin(
            ctx,
            "Maximum volume (over-amplification)",
            "Set above 100% (up to 150%) to allow boosting quiet audio",
            (100.0, 150.0, 5.0),
            0,
            |c| f64::from(c.widgets.audio.max_volume),
            move |c, v| {
                c.widgets.audio.max_volume = v as u32;
                out_scale_c.set_range(0.0, v);
            },
        ));
    }
    pref_group.add(&entry(
        ctx,
        "External mixer command (empty = this Audio tab)",
        |c| c.widgets.audio.right_click_command.clone(),
        |c, v| c.widgets.audio.right_click_command = v,
    ));
    p.add(&pref_group);

    // Master slider & mute handlers
    let syncing = Rc::new(Cell::new(false));
    {
        let syncing = syncing.clone();
        let lbl = out_pct_lbl.clone();
        let li = last_interact.clone();
        out_scale.connect_value_changed(move |sc| {
            if syncing.get() {
                return;
            }
            li.set(Instant::now());
            let pct = sc.value().round() as u32;
            lbl.set_label(&format!("{pct}%"));
            pactl_bg(vec!["set-sink-volume".into(), "@DEFAULT_SINK@".into(), format!("{pct}%")]);
        });
    }
    {
        let syncing = syncing.clone();
        let li = last_interact.clone();
        out_mute_btn.connect_toggled(move |b| {
            if syncing.get() {
                return;
            }
            li.set(Instant::now());
            let muted = b.is_active();
            b.set_icon_name(if muted { "audio-volume-muted-symbolic" } else { "audio-volume-high-symbolic" });
            pactl_bg(vec!["set-sink-mute".into(), "@DEFAULT_SINK@".into(), if muted { "1" } else { "0" }.into()]);
        });
    }
    {
        let syncing = syncing.clone();
        let lbl = in_pct_lbl.clone();
        let li = last_interact.clone();
        in_scale.connect_value_changed(move |sc| {
            if syncing.get() {
                return;
            }
            li.set(Instant::now());
            let pct = sc.value().round() as u32;
            lbl.set_label(&format!("{pct}%"));
            pactl_bg(vec!["set-source-volume".into(), "@DEFAULT_SOURCE@".into(), format!("{pct}%")]);
        });
    }
    {
        let syncing = syncing.clone();
        let li = last_interact.clone();
        in_mute_btn.connect_toggled(move |b| {
            if syncing.get() {
                return;
            }
            li.set(Instant::now());
            let muted = b.is_active();
            b.set_icon_name(if muted { "microphone-sensitivity-muted-symbolic" } else { "audio-input-microphone-symbolic" });
            pactl_bg(vec!["set-source-mute".into(), "@DEFAULT_SOURCE@".into(), if muted { "1" } else { "0" }.into()]);
        });
    }

    // Async refresh routine
    let busy = Rc::new(Cell::new(false));
    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh_fn: Rc<dyn Fn()> = {
        let ctx = ctx.clone();
        let out_group = out_group.clone();
        let in_group = in_group.clone();
        let apps_group = apps_group.clone();
        let cards_group = cards_group.clone();
        let out_vol_row = out_vol_row.clone();
        let out_scale = out_scale.clone();
        let out_pct_lbl = out_pct_lbl.clone();
        let out_mute_btn = out_mute_btn.clone();
        let in_vol_row = in_vol_row.clone();
        let in_scale = in_scale.clone();
        let in_pct_lbl = in_pct_lbl.clone();
        let in_mute_btn = in_mute_btn.clone();
        let out_rows = out_rows.clone();
        let in_rows = in_rows.clone();
        let app_rows = app_rows.clone();
        let card_rows = card_rows.clone();
        let refresh_btn = refresh_btn.clone();
        let syncing = syncing.clone();
        let busy = busy.clone();
        let last_interact = last_interact.clone();
        let refresh_slot = refresh_slot.clone();

        Rc::new(move || {
            if busy.replace(true) {
                return;
            }
            refresh_btn.set_sensitive(false);
            let ctx = ctx.clone();
            let out_group = out_group.clone();
            let in_group = in_group.clone();
            let apps_group = apps_group.clone();
            let cards_group = cards_group.clone();
            let out_vol_row = out_vol_row.clone();
            let out_scale = out_scale.clone();
            let out_pct_lbl = out_pct_lbl.clone();
            let out_mute_btn = out_mute_btn.clone();
            let in_vol_row = in_vol_row.clone();
            let in_scale = in_scale.clone();
            let in_pct_lbl = in_pct_lbl.clone();
            let in_mute_btn = in_mute_btn.clone();
            let out_rows = out_rows.clone();
            let in_rows = in_rows.clone();
            let app_rows = app_rows.clone();
            let card_rows = card_rows.clone();
            let refresh_btn = refresh_btn.clone();
            let syncing = syncing.clone();
            let busy = busy.clone();
            let last_interact = last_interact.clone();
            let refresh_slot = refresh_slot.clone();

            run_async(fetch_snapshot, move |snap| {
                busy.set(false);
                refresh_btn.set_sensitive(true);

                let trigger: Rc<dyn Fn()> = {
                    let slot = refresh_slot.clone();
                    Rc::new(move || {
                        if let Some(f) = slot.borrow().as_ref() {
                            f();
                        }
                    })
                };

                for w in out_rows.borrow_mut().drain(..) {
                    out_group.remove(&w);
                }
                for w in in_rows.borrow_mut().drain(..) {
                    in_group.remove(&w);
                }
                for w in app_rows.borrow_mut().drain(..) {
                    apps_group.remove(&w);
                }
                for w in card_rows.borrow_mut().drain(..) {
                    cards_group.remove(&w);
                }

                if !snap.available {
                    out_vol_row.set_subtitle("PipeWire / PulseAudio (pactl) is not running");
                    in_vol_row.set_subtitle("Unavailable");
                    return;
                }

                // ---- Update Master Output ----
                syncing.set(true);
                if let Some(def_sink) = snap.sinks.iter().find(|s| s.name == snap.default_sink).or_else(|| snap.sinks.first()) {
                    out_vol_row.set_subtitle(&glib::markup_escape_text(&def_sink.description));
                    out_scale.set_value(f64::from(def_sink.volume_pct));
                    out_pct_lbl.set_label(&format!("{}%", def_sink.volume_pct));
                    out_mute_btn.set_active(def_sink.muted);
                    out_mute_btn.set_icon_name(if def_sink.muted {
                        "audio-volume-muted-symbolic"
                    } else if def_sink.volume_pct >= 66 {
                        "audio-volume-high-symbolic"
                    } else if def_sink.volume_pct >= 33 {
                        "audio-volume-medium-symbolic"
                    } else {
                        "audio-volume-low-symbolic"
                    });
                } else {
                    out_vol_row.set_subtitle("No output device detected");
                }

                // ---- Update Master Input ----
                if let Some(def_src) = snap.sources.iter().find(|s| s.name == snap.default_source).or_else(|| snap.sources.first()) {
                    in_vol_row.set_subtitle(&glib::markup_escape_text(&def_src.description));
                    in_scale.set_value(f64::from(def_src.volume_pct));
                    in_pct_lbl.set_label(&format!("{}%", def_src.volume_pct));
                    in_mute_btn.set_active(def_src.muted);
                    in_mute_btn.set_icon_name(if def_src.muted {
                        "microphone-sensitivity-muted-symbolic"
                    } else {
                        "audio-input-microphone-symbolic"
                    });
                } else {
                    in_vol_row.set_subtitle("No microphone detected");
                }
                syncing.set(false);

                // ---- Output Devices & Ports ----
                for sink in &snap.sinks {
                    let is_def = sink.name == snap.default_sink;
                    let active_port_desc = sink
                        .ports
                        .iter()
                        .find(|p| p.name == sink.active_port)
                        .map(|p| p.description.as_str())
                        .unwrap_or("");
                    let sub = if is_def && !active_port_desc.is_empty() {
                        format!("Default · {active_port_desc} · {}%", sink.volume_pct)
                    } else if is_def {
                        format!("Default · {}%", sink.volume_pct)
                    } else if !active_port_desc.is_empty() {
                        format!("{active_port_desc} · {}%", sink.volume_pct)
                    } else {
                        format!("{}%", sink.volume_pct)
                    };
                    let row = adw::ActionRow::builder()
                        .title(glib::markup_escape_text(&sink.description))
                        .subtitle(glib::markup_escape_text(&sub))
                        .build();
                    row.add_prefix(&gtk::Image::from_icon_name(if is_def {
                        "object-select-symbolic"
                    } else {
                        "audio-speakers-symbolic"
                    }));

                    // Port selector when sink has multiple ports (e.g. Speakers / Headphones)
                    if sink.ports.len() > 1 {
                        let port_labels: Vec<String> = sink
                            .ports
                            .iter()
                            .map(|pt| {
                                if pt.available {
                                    pt.description.clone()
                                } else {
                                    format!("{} (unplugged)", pt.description)
                                }
                            })
                            .collect();
                        let refs: Vec<&str> = port_labels.iter().map(String::as_str).collect();
                        let dd = gtk::DropDown::from_strings(&refs);
                        let sel = sink.ports.iter().position(|pt| pt.name == sink.active_port).unwrap_or(0);
                        dd.set_selected(sel as u32);
                        dd.set_valign(gtk::Align::Center);
                        let sink_name = sink.name.clone();
                        let port_names: Vec<String> = sink.ports.iter().map(|pt| pt.name.clone()).collect();
                        let trig = trigger.clone();
                        dd.connect_selected_notify(move |d| {
                            if let Some(pn) = port_names.get(d.selected() as usize) {
                                let sn = sink_name.clone();
                                let pn = pn.clone();
                                let trig = trig.clone();
                                run_async(
                                    move || pactl(&["set-sink-port", &sn, &pn]),
                                    move |_| trig(),
                                );
                            }
                        });
                        row.add_suffix(&dd);
                    }

                    if !is_def {
                        let btn = gtk::Button::builder()
                            .label("Use")
                            .valign(gtk::Align::Center)
                            .build();
                        let sink_name = sink.name.clone();
                        let desc = sink.description.clone();
                        let ctx_c = ctx.clone();
                        let trig = trigger.clone();
                        btn.connect_clicked(move |_| {
                            let sn = sink_name.clone();
                            let d = desc.clone();
                            let ctx_c = ctx_c.clone();
                            let trig = trig.clone();
                            run_async(
                                move || pactl(&["set-default-sink", &sn]),
                                move |res| {
                                    match res {
                                        Ok(_) => ctx_c.toast(&format!("Output switched to {d}")),
                                        Err(e) => ctx_c.toast(&format!("Failed: {e}")),
                                    }
                                    trig();
                                },
                            );
                        });
                        row.add_suffix(&btn);
                    }

                    out_group.add(&row);
                    out_rows.borrow_mut().push(row.upcast());
                }

                // ---- Input Devices ----
                for src in &snap.sources {
                    let is_def = src.name == snap.default_source;
                    let active_port_desc = src
                        .ports
                        .iter()
                        .find(|p| p.name == src.active_port)
                        .map(|p| p.description.as_str())
                        .unwrap_or("");
                    let sub = if is_def && !active_port_desc.is_empty() {
                        format!("Default · {active_port_desc} · {}%", src.volume_pct)
                    } else if is_def {
                        format!("Default · {}%", src.volume_pct)
                    } else if !active_port_desc.is_empty() {
                        format!("{active_port_desc} · {}%", src.volume_pct)
                    } else {
                        format!("{}%", src.volume_pct)
                    };
                    let row = adw::ActionRow::builder()
                        .title(glib::markup_escape_text(&src.description))
                        .subtitle(glib::markup_escape_text(&sub))
                        .build();
                    row.add_prefix(&gtk::Image::from_icon_name(if is_def {
                        "object-select-symbolic"
                    } else {
                        "audio-input-microphone-symbolic"
                    }));
                    if !is_def {
                        let btn = gtk::Button::builder().label("Use").valign(gtk::Align::Center).build();
                        let src_name = src.name.clone();
                        let desc = src.description.clone();
                        let ctx_c = ctx.clone();
                        let trig = trigger.clone();
                        btn.connect_clicked(move |_| {
                            let sn = src_name.clone();
                            let d = desc.clone();
                            let ctx_c = ctx_c.clone();
                            let trig = trig.clone();
                            run_async(
                                move || pactl(&["set-default-source", &sn]),
                                move |res| {
                                    match res {
                                        Ok(_) => ctx_c.toast(&format!("Input switched to {d}")),
                                        Err(e) => ctx_c.toast(&format!("Failed: {e}")),
                                    }
                                    trig();
                                },
                            );
                        });
                        row.add_suffix(&btn);
                    }
                    in_group.add(&row);
                    in_rows.borrow_mut().push(row.upcast());
                }

                // ---- Per-Application Playback & Recording Streams ----
                if snap.playback_apps.is_empty() && snap.recording_apps.is_empty() {
                    let row = adw::ActionRow::builder()
                        .title("No applications currently playing or recording audio")
                        .subtitle("Start playback in a browser, music player, or call app to control it per-app here")
                        .build();
                    apps_group.add(&row);
                    app_rows.borrow_mut().push(row.upcast());
                } else {
                    for app in &snap.playback_apps {
                        let title = if app.app_name.is_empty() { &app.binary } else { &app.app_name };
                        let title = if title.is_empty() { "Audio stream" } else { title };
                        let sub = if !app.media_name.is_empty() && app.media_name != title {
                            format!("Playback · {}", app.media_name)
                        } else {
                            "Playback".into()
                        };
                        let row = adw::ActionRow::builder()
                            .title(glib::markup_escape_text(title))
                            .subtitle(glib::markup_escape_text(&sub))
                            .build();
                        let icon_name = if !app.icon_name.is_empty() {
                            app.icon_name.as_str()
                        } else {
                            "multimedia-player-symbolic"
                        };
                        let icon = gtk::Image::from_icon_name(icon_name);
                        icon.set_pixel_size(24);
                        row.add_prefix(&icon);

                        // Per-app output routing dropdown when >1 sink exists
                        if snap.sinks.len() > 1 {
                            let sink_descs: Vec<&str> = snap.sinks.iter().map(|s| s.description.as_str()).collect();
                            let dd = gtk::DropDown::from_strings(&sink_descs);
                            let cur_i = snap.sinks.iter().position(|s| s.index == app.device_index).unwrap_or(0);
                            dd.set_selected(cur_i as u32);
                            dd.set_valign(gtk::Align::Center);
                            dd.set_tooltip_text(Some("Route this app to output device"));
                            let app_id = app.id;
                            let sink_names: Vec<String> = snap.sinks.iter().map(|s| s.name.clone()).collect();
                            let li = last_interact.clone();
                            dd.connect_selected_notify(move |d| {
                                li.set(Instant::now());
                                if let Some(sn) = sink_names.get(d.selected() as usize) {
                                    pactl_bg(vec!["move-sink-input".into(), app_id.to_string(), sn.clone()]);
                                }
                            });
                            row.add_suffix(&dd);
                        }

                        let mute = gtk::ToggleButton::builder()
                            .icon_name(if app.muted { "audio-volume-muted-symbolic" } else { "audio-volume-high-symbolic" })
                            .active(app.muted)
                            .tooltip_text("Mute app")
                            .css_classes(["flat", "circular"])
                            .valign(gtk::Align::Center)
                            .build();
                        {
                            let app_id = app.id;
                            let li = last_interact.clone();
                            mute.connect_toggled(move |b| {
                                li.set(Instant::now());
                                let m = b.is_active();
                                b.set_icon_name(if m { "audio-volume-muted-symbolic" } else { "audio-volume-high-symbolic" });
                                pactl_bg(vec!["set-sink-input-mute".into(), app_id.to_string(), if m { "1" } else { "0" }.into()]);
                            });
                        }

                        let sc = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 150.0, 1.0);
                        sc.set_draw_value(false);
                        sc.set_value(f64::from(app.volume_pct.min(150)));
                        sc.set_width_request(135);
                        sc.set_valign(gtk::Align::Center);
                        let pct_lbl = gtk::Label::builder()
                            .label(format!("{}%", app.volume_pct))
                            .width_chars(4)
                            .xalign(1.0)
                            .css_classes(["numeric", "dim-label"])
                            .valign(gtk::Align::Center)
                            .build();
                        {
                            let app_id = app.id;
                            let lbl = pct_lbl.clone();
                            let li = last_interact.clone();
                            sc.connect_value_changed(move |s| {
                                li.set(Instant::now());
                                let v = s.value().round() as u32;
                                lbl.set_label(&format!("{v}%"));
                                pactl_bg(vec!["set-sink-input-volume".into(), app_id.to_string(), format!("{v}%")]);
                            });
                        }

                        row.add_suffix(&mute);
                        row.add_suffix(&sc);
                        row.add_suffix(&pct_lbl);
                        apps_group.add(&row);
                        app_rows.borrow_mut().push(row.upcast());
                    }

                    for app in &snap.recording_apps {
                        let title = if app.app_name.is_empty() { &app.binary } else { &app.app_name };
                        let title = if title.is_empty() { "Recording stream" } else { title };
                        let row = adw::ActionRow::builder()
                            .title(glib::markup_escape_text(title))
                            .subtitle("Recording from microphone")
                            .build();
                        row.add_prefix(&gtk::Image::from_icon_name("audio-input-microphone-symbolic"));
                        let mute = gtk::ToggleButton::builder()
                            .icon_name(if app.muted { "microphone-sensitivity-muted-symbolic" } else { "audio-input-microphone-symbolic" })
                            .active(app.muted)
                            .tooltip_text("Mute app microphone")
                            .css_classes(["flat", "circular"])
                            .valign(gtk::Align::Center)
                            .build();
                        {
                            let app_id = app.id;
                            let li = last_interact.clone();
                            mute.connect_toggled(move |b| {
                                li.set(Instant::now());
                                let m = b.is_active();
                                b.set_icon_name(if m { "microphone-sensitivity-muted-symbolic" } else { "audio-input-microphone-symbolic" });
                                pactl_bg(vec!["set-source-output-mute".into(), app_id.to_string(), if m { "1" } else { "0" }.into()]);
                            });
                        }
                        row.add_suffix(&mute);
                        apps_group.add(&row);
                        app_rows.borrow_mut().push(row.upcast());
                    }
                }

                // ---- Audio Cards & Profiles ----
                if snap.cards.is_empty() {
                    let row = adw::ActionRow::builder().title("No hardware audio cards detected").build();
                    cards_group.add(&row);
                    card_rows.borrow_mut().push(row.upcast());
                } else {
                    for card in &snap.cards {
                        let avail_profiles: Vec<&CardProfile> = card
                            .profiles
                            .iter()
                            .filter(|pr| pr.available || pr.name == card.active_profile)
                            .collect();
                        if avail_profiles.is_empty() {
                            continue;
                        }
                        let labels: Vec<&str> = avail_profiles.iter().map(|pr| pr.description.as_str()).collect();
                        let sel = avail_profiles
                            .iter()
                            .position(|pr| pr.name == card.active_profile)
                            .unwrap_or(0);
                        let title = if card.description.is_empty() { &card.name } else { &card.description };
                        let row = adw::ComboRow::builder()
                            .title(glib::markup_escape_text(title))
                            .model(&gtk::StringList::new(&labels))
                            .selected(sel as u32)
                            .build();
                        let card_name = card.name.clone();
                        let prof_names: Vec<String> = avail_profiles.iter().map(|pr| pr.name.clone()).collect();
                        let ctx_c = ctx.clone();
                        let trig = trigger.clone();
                        row.connect_selected_notify(move |r| {
                            if let Some(pn) = prof_names.get(r.selected() as usize) {
                                let cn = card_name.clone();
                                let pn = pn.clone();
                                let ctx_c = ctx_c.clone();
                                let trig = trig.clone();
                                run_async(
                                    move || pactl(&["set-card-profile", &cn, &pn]),
                                    move |res| {
                                        if let Err(e) = res {
                                            ctx_c.toast(&format!("Profile change failed: {e}"));
                                        }
                                        trig();
                                    },
                                );
                            }
                        });
                        cards_group.add(&row);
                        card_rows.borrow_mut().push(row.upcast());
                    }
                }
            });
        })
    };
    *refresh_slot.borrow_mut() = Some(refresh_fn.clone());

    {
        let r = refresh_fn.clone();
        refresh_btn.connect_clicked(move |_| r());
    }

    // Gentle auto-refresh every 3s while this page is visible (pauses while dragging sliders).
    let timer_slot: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let r = refresh_fn.clone();
        let li = last_interact.clone();
        let slot = timer_slot.clone();
        let p_w = p.downgrade();
        p.connect_map(move |_| {
            r();
            if slot.borrow().is_some() {
                return;
            }
            let r2 = r.clone();
            let li2 = li.clone();
            let p_w2 = p_w.clone();
            let id = glib::timeout_add_local(Duration::from_secs(3), move || {
                let Some(page) = p_w2.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if page.is_mapped() && li2.get().elapsed() > Duration::from_secs(2) {
                    r2();
                }
                glib::ControlFlow::Continue
            });
            *slot.borrow_mut() = Some(id);
        });
    }
    {
        let slot = timer_slot.clone();
        p.connect_unmap(move |_| {
            if let Some(id) = slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    refresh_fn();
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_sink_and_ports() {
        let sample = "\
Sink #57
\tState: RUNNING
\tName: alsa_output.pci
\tDescription: Ryzen HD Audio
\tMute: no
\tVolume: front-left: 49152 /  75% / -7.50 dB,   front-right: 49152 /  75% / -7.50 dB
\tPorts:
\t\tanalog-output-speaker: Speakers (type: Speaker, priority: 10000, availability unknown)
\t\tanalog-output-headphones: Headphones (type: Headphones, priority: 9900, not available)
\tActive Port: analog-output-speaker
";
        let sinks = parse_devices(sample, "Sink #");
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].index, 57);
        assert_eq!(sinks[0].volume_pct, 75);
        assert!(!sinks[0].muted);
        assert_eq!(sinks[0].ports.len(), 2);
        assert!(sinks[0].ports[0].available);
        assert!(!sinks[0].ports[1].available);
        assert_eq!(sinks[0].active_port, "analog-output-speaker");

        let sources_sample = "\
Source #57
\tName: alsa_output.pci.monitor
\tDescription: Monitor of Speakers
\tMonitor of Sink: alsa_output.pci
Source #58
\tName: alsa_input.pci
\tDescription: Internal Microphone
\tMonitor of Sink: n/a
\tVolume: front-left: 65536 / 100% / 0.00 dB
";
        let srcs = parse_devices(sources_sample, "Source #");
        assert_eq!(srcs.len(), 2);
        assert!(srcs[0].is_monitor);
        assert!(!srcs[1].is_monitor);
    }

    #[test]
    fn parses_pactl_sink_input_and_card_profiles() {
        let stream_sample = "\
Sink Input #112
\tSink: 57
\tMute: yes
\tVolume: front-left: 32768 /  50% / -18.06 dB
\tProperties:
\t\tapplication.name = \"Firefox\"
\t\tmedia.name = \"Lo-Fi Radio\"
\t\tapplication.icon_name = \"firefox\"
";
        let streams = parse_streams(stream_sample, "Sink Input #", "Sink:");
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].id, 112);
        assert_eq!(streams[0].app_name, "Firefox");
        assert_eq!(streams[0].media_name, "Lo-Fi Radio");
        assert_eq!(streams[0].volume_pct, 50);
        assert!(streams[0].muted);

        let card_sample = "\
Card #48
\tName: alsa_card.pci
\tProperties:
\t\tdevice.description = \"Ryzen HD Audio Controller\"
\tProfiles:
\t\toff: Off (sinks: 0, sources: 0, priority: 0, available: yes)
\t\toutput:analog-stereo+input:analog-stereo: Analog Stereo Duplex (sinks: 1, sources: 1, priority: 6565, available: yes)
\tActive Profile: output:analog-stereo+input:analog-stereo
";
        let cards = parse_cards(card_sample);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].description, "Ryzen HD Audio Controller");
        assert_eq!(cards[0].profiles.len(), 2);
        assert_eq!(cards[0].profiles[1].name, "output:analog-stereo+input:analog-stereo");
        assert_eq!(cards[0].profiles[1].description, "Analog Stereo Duplex");
    }
}
