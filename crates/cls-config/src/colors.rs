//! Per-surface and per-widget custom colour overrides (`[theme.colors]`).
//!
//! Every field defaults to `""` (empty string), which means "follow the active theme or
//! Matugen wallpaper palette". Setting any field to a CSS colour (e.g. `"#000000"`) overrides
//! only that element while keeping Matugen active for everything else — and preserves the
//! element's opacity, blur, and Low Power / Gaming opaque overrides automatically.

use serde::{Deserialize, Serialize};

fn is_empty(s: &String) -> bool {
    s.trim().is_empty()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomColors {
    // ---- Bar & Dock ----
    #[serde(skip_serializing_if = "is_empty")]
    pub bar_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub bar_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub bar_border: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub bar_pill_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub dock_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub dock_border: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub dock_indicator: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub separator: String,

    // ---- Bar Widgets ----
    #[serde(skip_serializing_if = "is_empty")]
    pub workspaces_active_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub workspaces_active_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub workspaces_occupied_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub workspaces_empty_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub workspaces_urgent_bg: String,

    #[serde(skip_serializing_if = "is_empty")]
    pub clock_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub clock_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub window_title_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub window_title_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub cpu_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub cpu_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub memory_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub memory_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub vram_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub vram_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub battery_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub battery_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub battery_charging: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub battery_low: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub network_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub network_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub bluetooth_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub bluetooth_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub audio_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub audio_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub media_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub media_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notifications_bell_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notifications_bell_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub control_center_btn_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub control_center_btn_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub launcher_btn_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub launcher_btn_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub clipboard_btn_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub clipboard_btn_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notepad_btn_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notepad_btn_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub updates_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub updates_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub tray_bg: String,

    // ---- Panels & Overlays ----
    #[serde(skip_serializing_if = "is_empty")]
    pub flyout_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub flyout_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub flyout_border: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub control_center_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub control_center_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub control_center_accent: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub launcher_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub launcher_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub launcher_accent: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub overview_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub overview_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub overview_accent: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub switcher_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub switcher_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub switcher_accent: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub osd_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub osd_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub osd_accent: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notification_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notification_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notification_urgent: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub power_menu_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub power_menu_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub process_monitor_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub process_monitor_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub clipboard_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub clipboard_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notepad_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub notepad_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub dash_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub dash_fg: String,

    // ---- Hyprland Borders & Greeter ----
    #[serde(skip_serializing_if = "is_empty")]
    pub hypr_active_border: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub hypr_inactive_border: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub greeter_bg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub greeter_fg: String,
    #[serde(skip_serializing_if = "is_empty")]
    pub greeter_accent: String,
}

impl CustomColors {
    /// Return `override_val` trimmed when non-empty, otherwise `fallback`.
    pub fn pick<'a>(override_val: &'a str, fallback: &'a str) -> &'a str {
        let t = override_val.trim();
        if t.is_empty() { fallback } else { t }
    }

    pub fn is_all_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn clear_all(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_colors_defaults_empty_and_omits_unset_fields() {
        let c = CustomColors::default();
        assert!(c.is_all_default());
        assert_eq!(CustomColors::pick(&c.bar_bg, "#12131a"), "#12131a");

        let mut custom = CustomColors::default();
        custom.bar_bg = "#000000".into();
        custom.clock_fg = "#ffaa00".into();
        let toml = toml::to_string(&custom).unwrap();
        assert!(toml.contains("bar_bg = \"#000000\""));
        assert!(toml.contains("clock_fg = \"#ffaa00\""));
        assert!(!toml.contains("dock_bg"));
        let roundtrip: CustomColors = toml::from_str(&toml).unwrap();
        assert_eq!(roundtrip, custom);
    }
}
