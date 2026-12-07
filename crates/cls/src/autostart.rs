//! Starting the XDG autostart apps (`~/.config/autostart`, `/etc/xdg/autostart`) when the
//! session starts, for sessions where nothing else does (`autostart.run`, off by default).
//!
//! It happens once per Hyprland session: restarting the shell does not start the apps
//! again. When systemd already runs them (`xdg-desktop-autostart.target`, as under uwsm),
//! CLS leaves it to systemd.

use std::time::Duration;

use gio_unix::DesktopAppInfo;
use gtk4::glib;

use cls_config::Config;

pub fn run_once(config: &Config) {
    if !config.autostart.run {
        return;
    }
    let Some(marker) = marker() else { return };
    if marker.exists() {
        return;
    }
    if let Err(e) = std::fs::write(&marker, b"") {
        eprintln!("cls: autostart: could not write {}: {e}", marker.display());
        return;
    }
    if systemd_runs_autostart() {
        eprintln!("cls: autostart: systemd's xdg-desktop-autostart.target is active, so it starts the apps");
        return;
    }
    let config = config.clone();
    glib::timeout_add_local_once(Duration::from_millis(u64::from(config.autostart.delay_ms.min(60_000))), move || {
        for (name, path, _) in cls_config::autostart_files() {
            let Some(info) = DesktopAppInfo::from_filename(&path) else {
                // Unreadable, or its TryExec program is not installed.
                continue;
            };
            if !should_start(&info) {
                continue;
            }
            eprintln!("cls: autostart: starting {name}");
            crate::launcher::launch(&info, &config);
        }
    });
}

/// Hidden, turned off (GNOME's key), or not meant for this desktop.
fn should_start(info: &DesktopAppInfo) -> bool {
    if info.is_hidden() {
        return false;
    }
    if info.has_key("X-GNOME-Autostart-enabled") && !info.boolean("X-GNOME-Autostart-enabled") {
        return false;
    }
    info.shows_in(None)
}

/// One marker per Hyprland instance, in the runtime directory (cleared at logout).
fn marker() -> Option<std::path::PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok().filter(|s| !s.is_empty())?;
    let safe: String = sig.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    Some(glib::user_runtime_dir().join(format!("cls-autostart-{safe}")))
}

fn systemd_runs_autostart() -> bool {
    std::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "xdg-desktop-autostart.target"])
        .status()
        .is_ok_and(|s| s.success())
}
