//! Power profiles, battery alerts and idle sleep/lock timers.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SuspendAction {
    #[default]
    Suspend,
    Hibernate,
    SuspendThenHibernate,
}

impl SuspendAction {
    pub const ALL: [(SuspendAction, &'static str); 3] = [
        (SuspendAction::Suspend, "Suspend"),
        (SuspendAction::Hibernate, "Hibernate"),
        (SuspendAction::SuspendThenHibernate, "Suspend then hibernate"),
    ];

    pub fn systemctl_arg(self) -> &'static str {
        match self {
            SuspendAction::Suspend => "suspend",
            SuspendAction::Hibernate => "hibernate",
            SuspendAction::SuspendThenHibernate => "suspend-then-hibernate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    /// Power profile to apply when plugged in (empty = leave unchanged).
    pub ac_profile: String,
    /// Power profile to apply on battery (empty = leave unchanged).
    pub battery_profile: String,
    /// Send a desktop notification when battery drops below the low/critical thresholds.
    pub battery_low_notify: bool,
    pub battery_low_percent: u32,
    pub battery_critical_percent: u32,
    /// Dim the display after inactivity and restore brightness instantly on input.
    pub dim_enabled: bool,
    /// Target brightness percentage while dimmed (1..=80; never brightens above current level).
    pub dim_percent: u32,
    /// Minutes of inactivity before dimming on AC / battery (0 = disabled).
    pub ac_dim_mins: u32,
    pub battery_dim_mins: u32,
    /// Show a pure #000000 OLED blackout overlay (with cursor and keyboard backlight hidden)
    /// for instant 0 ms wake without locking or DisplayPort re-training.
    pub oled_blackout_enabled: bool,
    /// Minutes of inactivity before OLED blackout on AC / battery (0 = disabled).
    pub ac_blackout_mins: u32,
    pub battery_blackout_mins: u32,
    /// Automatically lock the screen after `ac_lock_mins` / `battery_lock_mins` of inactivity.
    pub auto_lock: bool,
    /// Idle timers on AC, in minutes (0 = disabled).
    pub ac_lock_mins: u32,
    pub ac_dpms_mins: u32,
    pub ac_suspend_mins: u32,
    /// Idle timers on battery, in minutes (0 = disabled).
    pub battery_lock_mins: u32,
    pub battery_dpms_mins: u32,
    pub battery_suspend_mins: u32,
    /// Command run to lock the screen.
    pub lock_command: String,
    pub suspend_action: SuspendAction,
    pub lock_before_suspend: bool,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            ac_profile: String::new(),
            battery_profile: String::new(),
            battery_low_notify: true,
            battery_low_percent: 20,
            battery_critical_percent: 10,
            dim_enabled: true,
            dim_percent: 10,
            ac_dim_mins: 5,
            battery_dim_mins: 5,
            oled_blackout_enabled: false,
            ac_blackout_mins: 10,
            battery_blackout_mins: 5,
            auto_lock: false,
            ac_lock_mins: 15,
            ac_dpms_mins: 0,
            ac_suspend_mins: 0,
            battery_lock_mins: 10,
            battery_dpms_mins: 0,
            battery_suspend_mins: 0,
            lock_command: "hyprlock".into(),
            suspend_action: SuspendAction::Suspend,
            lock_before_suspend: true,
        }
    }
}

impl Power {
    pub fn validate(&self, w: &mut Vec<String>) {
        if self.battery_critical_percent > self.battery_low_percent {
            w.push(format!(
                "power.battery_critical_percent ({}) is higher than power.battery_low_percent ({})",
                self.battery_critical_percent, self.battery_low_percent
            ));
        }
        if self.battery_low_percent > 100 || self.battery_critical_percent > 100 {
            w.push("power battery alert thresholds must be 0..=100".into());
        }
        if self.dim_percent == 0 || self.dim_percent > 100 {
            w.push(format!("power.dim_percent ({}) must be 1..=100", self.dim_percent));
        }
    }
}

/// Every action the standalone Power Menu (`SUPER + X`) supports: `(id, label, icon_name)`.
pub const POWER_MENU_ACTIONS: [(&str, &str, &str); 8] = [
    ("lock", "Lock", "system-lock-screen-symbolic"),
    ("logout", "Log out", "system-log-out-symbolic"),
    ("suspend", "Suspend", "weather-clear-night-symbolic"),
    ("hibernate", "Hibernate", "media-playback-pause-symbolic"),
    ("reboot", "Reboot", "system-reboot-symbolic"),
    ("reboot-uefi", "Reboot to UEFI", "preferences-system-symbolic"),
    ("poweroff", "Power off", "system-shutdown-symbolic"),
    ("restart", "Restart CLS", "view-refresh-symbolic"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PowerMenu {
    /// Ordered list of visible actions (`lock`, `logout`, `suspend`, `hibernate`, `reboot`, `reboot-uefi`, `poweroff`, `restart`).
    pub actions: Vec<String>,
    /// Initially selected action id.
    pub default_action: String,
    /// Grid of tiles (true) or vertical list (false).
    pub grid_layout: bool,
    /// Require a second click / Enter press before executing destructive actions.
    pub confirm: bool,
    /// Show smooth full-screen transition animations before power actions (shutdown, reboot, logout, suspend, lock).
    pub animations: bool,
    pub opacity: f32,
    pub border: bool,
}

impl Default for PowerMenu {
    fn default() -> Self {
        Self {
            actions: vec![
                "lock".into(),
                "logout".into(),
                "suspend".into(),
                "reboot".into(),
                "poweroff".into(),
                "restart".into(),
            ],
            default_action: "lock".into(),
            grid_layout: true,
            confirm: true,
            animations: true,
            opacity: 0.90,
            border: true,
        }
    }
}

impl PowerMenu {
    pub fn validate(&self, w: &mut Vec<String>) {
        if !(0.2..=1.0).contains(&self.opacity) {
            w.push(format!("power_menu.opacity {} is outside 0.2–1.0", self.opacity));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_defaults_and_validation() {
        let p = Power::default();
        let mut w = Vec::new();
        p.validate(&mut w);
        assert!(w.is_empty());

        let bad = Power { battery_critical_percent: 30, battery_low_percent: 20, ..p };
        bad.validate(&mut w);
        assert_eq!(w.len(), 1);
    }
}
