//! System power actions (Suspend, Reboot, Power Off) via systemd-logind D-Bus,
//! with a `systemctl` fallback.

use std::process::Command;

use gtk4::gio;
use gtk4::glib::Variant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Suspend,
    Reboot,
    PowerOff,
}

impl PowerAction {
    pub fn label(self) -> &'static str {
        match self {
            PowerAction::Suspend => "Suspend",
            PowerAction::Reboot => "Reboot",
            PowerAction::PowerOff => "Power off",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            PowerAction::Suspend => "weather-clear-night-symbolic",
            PowerAction::Reboot => "system-reboot-symbolic",
            PowerAction::PowerOff => "system-shutdown-symbolic",
        }
    }

    fn logind_method(self) -> &'static str {
        match self {
            PowerAction::Suspend => "Suspend",
            PowerAction::Reboot => "Reboot",
            PowerAction::PowerOff => "PowerOff",
        }
    }

    fn systemctl_verb(self) -> &'static str {
        match self {
            PowerAction::Suspend => "suspend",
            PowerAction::Reboot => "reboot",
            PowerAction::PowerOff => "poweroff",
        }
    }
}

pub fn trigger(action: PowerAction) -> Result<(), String> {
    if let Ok(conn) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        let params = Variant::tuple_from_iter([Variant::from(false)]);
        let res = conn.call_sync(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            action.logind_method(),
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
        );
        if res.is_ok() {
            return Ok(());
        }
    }
    let status = Command::new("systemctl")
        .arg(action.systemctl_verb())
        .status()
        .map_err(|e| format!("failed to run systemctl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} was denied by the system", action.label()))
    }
}
