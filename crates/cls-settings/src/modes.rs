//! Modes page: configure Low Power and Gaming modes and switch between them live.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use cls_config::{Config, ModeProfile, SystemMode, active_mode_state_path, read_active_mode};
use gtk4::gio;

use crate::Ctx;
use crate::pages::sibling;
use crate::rows::{combo, group, spin, switch};

const PROFILES: [(&str, &str); 4] = [
    ("", "Leave unchanged"),
    ("power-saver", "Power saver"),
    ("balanced", "Balanced"),
    ("performance", "Performance"),
];

fn trigger_mode(arg: &str) {
    let cls = sibling("cls");
    let cmd = format!("{cls} ipc mode {arg}");
    let _ = std::process::Command::new("sh").arg("-c").arg(cmd).spawn();
}

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    // Live switches for the currently active mode (synced with ~/.local/state/cls/active-mode).
    let live = group(
        "Active mode",
        Some("Overrides apply immediately without modifying your normal settings, and restore cleanly when turned off. Also available in Control Center and the launcher."),
    );
    let initial = read_active_mode();
    let lp_live = adw::SwitchRow::builder()
        .title("Low power mode")
        .subtitle("Lower power draw by switching profile and turning off heavy effects")
        .active(initial == SystemMode::LowPower)
        .build();
    let gm_live = adw::SwitchRow::builder()
        .title("Gaming mode")
        .subtitle("Maximise performance by switching to high power and turning off compositor overhead")
        .active(initial == SystemMode::Gaming)
        .build();

    let syncing = Rc::new(Cell::new(false));
    {
        let syncing = syncing.clone();
        let gm = gm_live.clone();
        lp_live.connect_active_notify(move |r| {
            if syncing.get() {
                return;
            }
            if r.is_active() {
                syncing.set(true);
                gm.set_active(false);
                syncing.set(false);
                trigger_mode("low-power");
            } else if !gm.is_active() {
                trigger_mode("normal");
            }
        });
    }
    {
        let syncing = syncing.clone();
        let lp = lp_live.clone();
        gm_live.connect_active_notify(move |r| {
            if syncing.get() {
                return;
            }
            if r.is_active() {
                syncing.set(true);
                lp.set_active(false);
                syncing.set(false);
                trigger_mode("gaming");
            } else if !lp.is_active() {
                trigger_mode("normal");
            }
        });
    }

    // Watch ~/.local/state/cls/active-mode so toggles from Control Center / keybinds update here live.
    let state_path = active_mode_state_path();
    if let Some(dir) = state_path.parent() {
        let _ = std::fs::create_dir_all(dir);
        if let Ok(mon) = gio::File::for_path(dir)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        {
            let syncing = syncing.clone();
            let lp = lp_live.downgrade();
            let gm = gm_live.downgrade();
            let target_name = state_path.file_name().map(std::ffi::OsStr::to_os_string);
            mon.connect_changed(move |_, file, other, _| {
                let matches = |f: Option<&gio::File>| {
                    f.and_then(|f| f.basename()).as_deref().map(std::path::Path::as_os_str) == target_name.as_deref()
                };
                if !(matches(Some(file)) || matches(other)) {
                    return;
                }
                let (Some(lp), Some(gm)) = (lp.upgrade(), gm.upgrade()) else { return };
                let cur = read_active_mode();
                syncing.set(true);
                lp.set_active(cur == SystemMode::LowPower);
                gm.set_active(cur == SystemMode::Gaming);
                syncing.set(false);
            });
            // Keep the monitor alive for the lifetime of the page widget.
            unsafe {
                p.set_data("cls-mode-monitor", mon);
            }
        }
    }

    live.add(&lp_live);
    live.add(&gm_live);
    p.add(&live);

    // Low power mode profile configuration.
    let lp_group = group(
        "Low power mode",
        Some("Applied while Low power mode is active."),
    );
    add_profile_rows(
        &lp_group,
        ctx,
        false,
        |c| &c.modes.low_power,
        |c| &mut c.modes.low_power,
    );
    lp_group.add(&switch(
        ctx,
        "Auto-enable on low battery",
        "Automatically enter Low power mode when discharging below the threshold and exit when plugged in",
        |c| c.modes.auto_low_power_on_battery,
        |c, v| c.modes.auto_low_power_on_battery = v,
    ));
    lp_group.add(&spin(
        ctx,
        "Auto low power threshold",
        "Battery percent",
        (5.0, 80.0, 1.0),
        0,
        |c| f64::from(c.modes.auto_low_power_percent),
        |c, v| c.modes.auto_low_power_percent = v as u32,
    ));
    p.add(&lp_group);

    // Gaming mode profile configuration.
    let gm_group = group(
        "Gaming mode",
        Some("Applied while Gaming mode is active."),
    );
    add_profile_rows(
        &gm_group,
        ctx,
        true,
        |c| &c.modes.gaming,
        |c| &mut c.modes.gaming,
    );
    p.add(&gm_group);

    // General behaviour.
    let general = group("General", None);
    general.add(&switch(
        ctx,
        "Show OSD notification",
        "Display a brief on-screen pill when switching modes",
        |c| c.modes.show_osd,
        |c, v| c.modes.show_osd = v,
    ));
    general.add(&switch(
        ctx,
        "Restore previous power profile",
        "Return to the power profile that was active before entering Low power or Gaming mode",
        |c| c.modes.restore_power_profile,
        |c, v| c.modes.restore_power_profile = v,
    ));
    p.add(&general);

    p
}

fn add_profile_rows(
    g: &adw::PreferencesGroup,
    ctx: &Ctx,
    show_tearing: bool,
    get: fn(&Config) -> &ModeProfile,
    get_mut: fn(&mut Config) -> &mut ModeProfile,
) {
    let prof_labels: Vec<&str> = PROFILES.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Power profile",
        "Requires power-profiles-daemon (or tuned-ppd)",
        &prof_labels,
        move |c| PROFILES.iter().position(|(k, _)| *k == get(c).power_profile).unwrap_or(0),
        move |c, i| get_mut(c).power_profile = PROFILES[i].0.to_owned(),
    ));
    g.add(&switch(
        ctx,
        "Disable wallpaper",
        "Unloads the desktop wallpaper and pauses automatic cycling",
        move |c| get(c).disable_wallpaper,
        move |c, v| get_mut(c).disable_wallpaper = v,
    ));
    g.add(&switch(
        ctx,
        "Disable animations",
        "Turns off Hyprland window/workspace animations and CLS shell animations",
        move |c| get(c).disable_animations,
        move |c, v| get_mut(c).disable_animations = v,
    ));
    g.add(&switch(
        ctx,
        "Disable blur, shadows and shaders",
        "Turns off Hyprland blur, drop shadows, inactive dimming, screen shaders and window translucency",
        move |c| get(c).disable_blur_and_shaders,
        move |c, v| get_mut(c).disable_blur_and_shaders = v,
    ));
    g.add(&switch(
        ctx,
        "Disable gaps and rounding",
        "Sets Hyprland window gaps and corner rounding to zero while active",
        move |c| get(c).disable_gaps_and_rounding,
        move |c, v| get_mut(c).disable_gaps_and_rounding = v,
    ));
    g.add(&switch(
        ctx,
        "Do Not Disturb",
        "Suppress notification popups while this mode is active",
        move |c| get(c).do_not_disturb,
        move |c, v| get_mut(c).do_not_disturb = v,
    ));
    g.add(&switch(
        ctx,
        "Keep awake",
        "Inhibit idle lock, display sleep and automatic suspend while active",
        move |c| get(c).keep_awake,
        move |c, v| get_mut(c).keep_awake = v,
    ));
    if show_tearing {
        g.add(&switch(
            ctx,
            "Allow screen tearing",
            "Enables Hyprland general:allow_tearing for minimal latency in fullscreen games",
            move |c| get(c).allow_tearing,
            move |c, v| get_mut(c).allow_tearing = v,
        ));
    }
}
