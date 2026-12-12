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
    /// Drop high-refresh displays (e.g. 120 Hz -> 60 Hz) while active and restore on exit.
    pub lower_refresh_rate: bool,
    /// Cap screen brightness to this percent while active (0 = leave unchanged; never brightens).
    pub dim_brightness_percent: u32,
    /// Turn off the laptop keyboard backlight while active and restore on exit.
    pub turn_off_kbd_backlight: bool,
    /// Power off Bluetooth while active and restore its previous state on exit.
    pub disable_bluetooth: bool,
    /// Hide/unload the desktop wallpaper and pause cycling while the mode is active.
    pub disable_wallpaper: bool,
    /// Destroy dock surfaces while active to free dock RAM/VRAM and stop floating-window polling.
    pub hide_dock: bool,
    /// Destroy all bar surfaces while active for absolute minimum RAM, VRAM and compositor overhead.
    pub hide_bars: bool,
    /// Pause background bar polling (CPU/RAM/VRAM/updates) and cosmetic widget animations (0 Hz).
    pub pause_background_widgets: bool,
    /// Disable both Hyprland animations and CLS shell animations.
    pub disable_animations: bool,
    /// Disable Hyprland blur, shadows, inactive/special/modal dimming, screen shaders, and make surfaces opaque.
    pub disable_blur_and_shaders: bool,
    /// Throttle unfocused/occluded Hyprland windows to 1 FPS (`misc:render_unfocused_fps = 1`).
    pub throttle_unfocused_fps: bool,
    /// Enable Hyprland `render:direct_scanout = 1` so fullscreen games bypass the compositor.
    pub direct_scanout: bool,
    /// Enable Hyprland fullscreen VRR / Adaptive Sync (`misc:vrr = 2`).
    pub enable_vrr: bool,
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
            lower_refresh_rate: true,
            dim_brightness_percent: 35,
            turn_off_kbd_backlight: true,
            disable_bluetooth: false,
            disable_wallpaper: true,
            hide_dock: true,
            hide_bars: false,
            pause_background_widgets: true,
            disable_animations: true,
            disable_blur_and_shaders: true,
            throttle_unfocused_fps: true,
            direct_scanout: false,
            enable_vrr: false,
            disable_gaps_and_rounding: false,
            do_not_disturb: false,
            keep_awake: false,
            allow_tearing: false,
        }
    }

    pub fn gaming_default() -> Self {
        Self {
            power_profile: "performance".into(),
            lower_refresh_rate: false,
            dim_brightness_percent: 0,
            turn_off_kbd_backlight: false,
            disable_bluetooth: false,
            disable_wallpaper: true,
            hide_dock: true,
            hide_bars: false,
            pause_background_widgets: true,
            disable_animations: true,
            disable_blur_and_shaders: true,
            throttle_unfocused_fps: true,
            direct_scanout: true,
            enable_vrr: false,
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
        if self.dim_brightness_percent > 100 {
            w.push(format!(
                "modes.{name}.dim_brightness_percent ({}) must be 0..=100",
                self.dim_brightness_percent
            ));
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct PartialModeProfile {
    power_profile: Option<String>,
    lower_refresh_rate: Option<bool>,
    dim_brightness_percent: Option<u32>,
    turn_off_kbd_backlight: Option<bool>,
    disable_bluetooth: Option<bool>,
    disable_wallpaper: Option<bool>,
    hide_dock: Option<bool>,
    hide_bars: Option<bool>,
    pause_background_widgets: Option<bool>,
    disable_animations: Option<bool>,
    disable_blur_and_shaders: Option<bool>,
    throttle_unfocused_fps: Option<bool>,
    direct_scanout: Option<bool>,
    enable_vrr: Option<bool>,
    disable_gaps_and_rounding: Option<bool>,
    do_not_disturb: Option<bool>,
    keep_awake: Option<bool>,
    allow_tearing: Option<bool>,
}

impl PartialModeProfile {
    fn merge_into(self, mut base: ModeProfile) -> ModeProfile {
        if let Some(v) = self.power_profile { base.power_profile = v; }
        if let Some(v) = self.lower_refresh_rate { base.lower_refresh_rate = v; }
        if let Some(v) = self.dim_brightness_percent { base.dim_brightness_percent = v; }
        if let Some(v) = self.turn_off_kbd_backlight { base.turn_off_kbd_backlight = v; }
        if let Some(v) = self.disable_bluetooth { base.disable_bluetooth = v; }
        if let Some(v) = self.disable_wallpaper { base.disable_wallpaper = v; }
        if let Some(v) = self.hide_dock { base.hide_dock = v; }
        if let Some(v) = self.hide_bars { base.hide_bars = v; }
        if let Some(v) = self.pause_background_widgets { base.pause_background_widgets = v; }
        if let Some(v) = self.disable_animations { base.disable_animations = v; }
        if let Some(v) = self.disable_blur_and_shaders { base.disable_blur_and_shaders = v; }
        if let Some(v) = self.throttle_unfocused_fps { base.throttle_unfocused_fps = v; }
        if let Some(v) = self.direct_scanout { base.direct_scanout = v; }
        if let Some(v) = self.enable_vrr { base.enable_vrr = v; }
        if let Some(v) = self.disable_gaps_and_rounding { base.disable_gaps_and_rounding = v; }
        if let Some(v) = self.do_not_disturb { base.do_not_disturb = v; }
        if let Some(v) = self.keep_awake { base.keep_awake = v; }
        if let Some(v) = self.allow_tearing { base.allow_tearing = v; }
        base
    }
}

fn de_low_power<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ModeProfile, D::Error> {
    Ok(PartialModeProfile::deserialize(d)?.merge_into(ModeProfile::low_power_default()))
}

fn de_gaming<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ModeProfile, D::Error> {
    Ok(PartialModeProfile::deserialize(d)?.merge_into(ModeProfile::gaming_default()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Modes {
    /// Low Power mode settings (default: power-saver + 60 Hz + dim + no wallpaper/dock/animations/blur).
    #[serde(deserialize_with = "de_low_power")]
    pub low_power: ModeProfile,
    /// Gaming mode settings (default: performance + direct scanout + no wallpaper/dock/animations/blur + DND + keep awake).
    #[serde(deserialize_with = "de_gaming")]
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

        // Partial [modes.gaming] from an older config.toml must inherit gaming defaults, not low-power defaults.
        let partial_toml = r#"
[gaming]
power_profile = "performance"
allow_tearing = true
"#;
        let parsed: Modes = toml::from_str(partial_toml).unwrap();
        assert!(!parsed.gaming.lower_refresh_rate);
        assert!(parsed.gaming.direct_scanout);
        assert_eq!(parsed.gaming.dim_brightness_percent, 0);
        assert!(parsed.gaming.allow_tearing);
        assert!(parsed.low_power.lower_refresh_rate);
    }
}
