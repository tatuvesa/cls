//! Performance & battery modes (Low Power and Gaming).
//!
//! Activating a mode applies runtime overrides (power profile, disabling wallpaper,
//! animations, blur/shadows/shaders, DND, idle inhibit, tearing) without modifying
//! the user's normal configuration, and restores everything cleanly on exit.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SystemMode {
    #[default]
    Normal,
    LowPower,
    Gaming,
}

impl SystemMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SystemMode::Normal => "normal",
            SystemMode::LowPower => "low-power",
            SystemMode::Gaming => "gaming",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" | "off" | "none" => Some(SystemMode::Normal),
            "low-power" | "low_power" | "lowpower" | "battery" | "eco" => Some(SystemMode::LowPower),
            "gaming" | "game" | "performance" => Some(SystemMode::Gaming),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SystemMode::Normal => "Normal",
            SystemMode::LowPower => "Low power",
            SystemMode::Gaming => "Gaming",
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            SystemMode::Normal => "power-profile-balanced-symbolic",
            SystemMode::LowPower => "power-profile-power-saver-symbolic",
            SystemMode::Gaming => "input-gaming-symbolic",
        }
    }
}

/// Path where the running shell writes the currently active mode (`normal`, `low-power`, `gaming`)
/// so external tools like `cls-settings` can display and mirror live state.
pub fn active_mode_state_path() -> PathBuf {
    crate::state_dir().join("active-mode")
}

/// Read the currently active mode from the state file (defaults to `Normal`).
pub fn read_active_mode() -> SystemMode {
    std::fs::read_to_string(active_mode_state_path())
        .ok()
        .and_then(|s| SystemMode::parse(&s))
        .unwrap_or(SystemMode::Normal)
}

/// Configurable overrides for a single mode (Low Power or Gaming).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeProfile {
    /// Power profile to activate (`"power-saver"`, `"balanced"`, `"performance"`, or `""` to leave unchanged).
    pub power_profile: String,
    /// Hide/unload the desktop wallpaper and pause cycling while the mode is active.
    pub disable_wallpaper: bool,
    /// Disable both Hyprland animations and CLS shell animations.
    pub disable_animations: bool,
    /// Disable Hyprland blur, shadows, inactive dimming, screen shaders, and make surfaces opaque.
    pub disable_blur_and_shaders: bool,
    /// Set window gaps and corner rounding to zero while the mode is active.
    pub disable_gaps_and_rounding: bool,
    /// Enable Do Not Disturb (silence notification popups) while the mode is active.
    pub do_not_disturb: bool,
    /// Inhibit idle lock, DPMS screen-off, and suspend while the mode is active.
    pub keep_awake: bool,
    /// Enable Hyprland `general:allow_tearing` for lower input latency in fullscreen games.
    pub allow_tearing: bool,
}

impl Default for ModeProfile {
    fn default() -> Self {
        Self::low_power_default()
    }
}

impl ModeProfile {
    pub fn low_power_default() -> Self {
        Self {
            power_profile: "power-saver".into(),
            disable_wallpaper: true,
            disable_animations: true,
            disable_blur_and_shaders: true,
            disable_gaps_and_rounding: false,
            do_not_disturb: false,
            keep_awake: false,
            allow_tearing: false,
        }
    }

    pub fn gaming_default() -> Self {
        Self {
            power_profile: "performance".into(),
            disable_wallpaper: true,
            disable_animations: true,
            disable_blur_and_shaders: true,
            disable_gaps_and_rounding: false,
            do_not_disturb: true,
            keep_awake: true,
            allow_tearing: false,
        }
    }

    pub fn validate(&self, name: &str, w: &mut Vec<String>) {
        if !matches!(self.power_profile.as_str(), "" | "power-saver" | "balanced" | "performance") {
            w.push(format!(
                "modes.{name}.power_profile {:?} must be \"\", \"power-saver\", \"balanced\", or \"performance\"",
                self.power_profile
            ));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Modes {
    /// Low Power mode settings (default: power-saver + no wallpaper, animations, blur/shaders).
    pub low_power: ModeProfile,
    /// Gaming mode settings (default: performance + no wallpaper, animations, blur/shaders, DND, keep awake).
    pub gaming: ModeProfile,
    /// Show an OSD pill when switching modes.
    pub show_osd: bool,
    /// Restore the previous power profile when returning to Normal mode.
    pub restore_power_profile: bool,
    /// Automatically activate Low Power mode when discharging below `auto_low_power_percent`.
    pub auto_low_power_on_battery: bool,
    /// Battery percentage threshold for automatic Low Power mode (1..=99).
    pub auto_low_power_percent: u32,
}

impl Default for Modes {
    fn default() -> Self {
        Self {
            low_power: ModeProfile::low_power_default(),
            gaming: ModeProfile::gaming_default(),
            show_osd: true,
            restore_power_profile: true,
            auto_low_power_on_battery: false,
            auto_low_power_percent: 20,
        }
    }
}

impl Modes {
    pub fn profile(&self, mode: SystemMode) -> Option<&ModeProfile> {
        match mode {
            SystemMode::Normal => None,
            SystemMode::LowPower => Some(&self.low_power),
            SystemMode::Gaming => Some(&self.gaming),
        }
    }

    pub fn validate(&self, w: &mut Vec<String>) {
        self.low_power.validate("low_power", w);
        self.gaming.validate("gaming", w);
        if self.auto_low_power_percent == 0 || self.auto_low_power_percent > 100 {
            w.push(format!(
                "modes.auto_low_power_percent ({}) must be 1..=100",
                self.auto_low_power_percent
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_defaults_and_parsing() {
        let m = Modes::default();
        assert_eq!(m.low_power.power_profile, "power-saver");
        assert!(m.low_power.disable_wallpaper);
        assert!(m.low_power.disable_animations);
        assert!(m.low_power.disable_blur_and_shaders);
        assert_eq!(m.gaming.power_profile, "performance");
        assert!(m.gaming.disable_wallpaper);
        assert!(m.gaming.disable_animations);
        assert!(m.gaming.disable_blur_and_shaders);
        assert!(m.gaming.do_not_disturb);
        assert!(m.gaming.keep_awake);

        let mut w = Vec::new();
        m.validate(&mut w);
        assert!(w.is_empty());

        assert_eq!(SystemMode::parse("low-power"), Some(SystemMode::LowPower));
        assert_eq!(SystemMode::parse("gaming"), Some(SystemMode::Gaming));
        assert_eq!(SystemMode::parse("normal"), Some(SystemMode::Normal));
        assert_eq!(SystemMode::parse("off"), Some(SystemMode::Normal));
    }
}
