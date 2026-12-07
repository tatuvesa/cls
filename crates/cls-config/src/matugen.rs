//! Material You wallpaper colours via the optional `matugen` binary.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatugenMode {
    #[default]
    Auto,
    Dark,
    Light,
}

impl MatugenMode {
    pub const ALL: [MatugenMode; 3] = [MatugenMode::Auto, MatugenMode::Dark, MatugenMode::Light];

    pub fn as_cli_arg(self) -> &'static str {
        match self {
            MatugenMode::Auto => "smart",
            MatugenMode::Dark => "dark",
            MatugenMode::Light => "light",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MatugenScheme {
    #[default]
    TonalSpot,
    Content,
    Expressive,
    Fidelity,
    FruitSalad,
    Monochrome,
    Neutral,
    Rainbow,
    Vibrant,
}

impl MatugenScheme {
    pub const ALL: [(MatugenScheme, &'static str); 9] = [
        (MatugenScheme::TonalSpot, "Tonal spot"),
        (MatugenScheme::Content, "Content"),
        (MatugenScheme::Expressive, "Expressive"),
        (MatugenScheme::Fidelity, "Fidelity"),
        (MatugenScheme::FruitSalad, "Fruit salad"),
        (MatugenScheme::Monochrome, "Monochrome"),
        (MatugenScheme::Neutral, "Neutral"),
        (MatugenScheme::Rainbow, "Rainbow"),
        (MatugenScheme::Vibrant, "Vibrant"),
    ];

    pub fn as_cli_arg(self) -> &'static str {
        match self {
            MatugenScheme::TonalSpot => "scheme-tonal-spot",
            MatugenScheme::Content => "scheme-content",
            MatugenScheme::Expressive => "scheme-expressive",
            MatugenScheme::Fidelity => "scheme-fidelity",
            MatugenScheme::FruitSalad => "scheme-fruit-salad",
            MatugenScheme::Monochrome => "scheme-monochrome",
            MatugenScheme::Neutral => "scheme-neutral",
            MatugenScheme::Rainbow => "scheme-rainbow",
            MatugenScheme::Vibrant => "scheme-vibrant",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Matugen {
    /// Derive CLS colours from the current wallpaper using `matugen`.
    pub enabled: bool,
    pub mode: MatugenMode,
    pub scheme: MatugenScheme,
    /// -1.0 to 1.0 (0.0 = standard Material contrast).
    pub contrast: f32,
    /// Apply generated accent/outline colours to Hyprland window and group borders.
    pub hyprland_borders: bool,
    /// Write `$XDG_CONFIG_HOME/gtk-{3,4}.0/cls-colors.css` for GTK apps that import it.
    pub gtk_colors: bool,
    /// Allow `matugen` to run user templates configured in `~/.config/matugen/config.toml`.
    /// Off by default (CLS passes `--dry-run`) so CLS never overwrites external app configs unasked.
    pub run_user_templates: bool,
}

impl Default for Matugen {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: MatugenMode::Auto,
            scheme: MatugenScheme::TonalSpot,
            contrast: 0.0,
            hyprland_borders: true,
            gtk_colors: false,
            run_user_templates: false,
        }
    }
}

impl Matugen {
    pub fn validate(&self, w: &mut Vec<String>) {
        if !(-1.0..=1.0).contains(&self.contrast) {
            w.push(format!("matugen.contrast {} should be between -1.0 and 1.0", self.contrast));
        }
    }
}

/// Cached Material You palette generated from a wallpaper.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    pub surface: String,
    pub on_surface: String,
    pub muted: String,
    pub primary: String,
    pub on_primary: String,
    pub urgent: String,
    pub outline: String,
    /// Wallpaper path these colours were generated from.
    pub image: String,
    /// Whether this palette is dark (from explicit mode or `matugen -m smart`).
    pub is_dark: bool,
}

pub fn matugen_cache_path() -> PathBuf {
    crate::state_dir().join("matugen-colors.toml")
}

impl ThemeColors {
    pub fn load_cached() -> Option<Self> {
        let text = std::fs::read_to_string(matugen_cache_path()).ok()?;
        let colors: Self = toml::from_str(&text).ok()?;
        if colors.surface.is_empty() || colors.primary.is_empty() {
            return None;
        }
        Some(colors)
    }

    pub fn save_cached(&self) -> Result<(), String> {
        let path = matugen_cache_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matugen_defaults_and_validation() {
        let m = Matugen::default();
        assert!(!m.enabled);
        let mut w = Vec::new();
        m.validate(&mut w);
        assert!(w.is_empty());

        let bad = Matugen { contrast: 1.5, ..m };
        bad.validate(&mut w);
        assert_eq!(w.len(), 1);
    }
}
