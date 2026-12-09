//! Greeter theme loading (synced from CLS config/matugen) and GTK4 CSS generation.

use std::fs;
use std::path::{Path, PathBuf};

use cls_config::{Config, ThemeColors};
use serde::{Deserialize, Serialize};

use crate::users::CACHE_DIR;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GreeterTheme {
    pub font_family: String,
    pub mono_font_family: String,
    pub font_size: f32,
    pub surface: String,
    pub on_surface: String,
    pub muted: String,
    pub primary: String,
    pub on_primary: String,
    pub urgent: String,
    pub outline: String,
    pub panel_opacity: f32,
    pub radius: u32,
    pub pill_radius: u32,
    pub avatar_radius: u32,
    pub border_width: u32,
    pub border_opacity: f32,
    pub shadow: bool,
    pub icon_theme: String,
    pub wallpaper: String,
    pub clock_format: String,
    pub date_format: String,
}

impl Default for GreeterTheme {
    fn default() -> Self {
        let cfg = Config::default();
        Self::from_config(&cfg, None)
    }
}

impl GreeterTheme {
    pub fn cache_path() -> PathBuf {
        PathBuf::from(CACHE_DIR).join("theme.toml")
    }

    pub fn from_config(config: &Config, cached_colors: Option<&ThemeColors>) -> Self {
        let mut t = config.theme.clone();
        if config.matugen.enabled {
            if let Some(c) = cached_colors {
                t.use_colors(c);
            }
        }
        let (radius, pill_radius, avatar_radius) = config.greeter.effective_radii(&t);
        Self {
            font_family: t.font_family,
            mono_font_family: t.mono_font_family,
            font_size: t.font_size * t.font_scale.clamp(0.75, 1.5),
            surface: t.surface,
            on_surface: t.on_surface,
            muted: t.muted,
            primary: t.primary,
            on_primary: t.on_primary,
            urgent: t.urgent,
            outline: t.outline,
            panel_opacity: t.panel_opacity.clamp(0.35, 0.96),
            radius,
            pill_radius,
            avatar_radius,
            border_width: t.border_width.min(3),
            border_opacity: t.border_opacity.clamp(0.0, 1.0),
            shadow: t.shadow,
            icon_theme: t.icon_theme,
            wallpaper: config.wallpaper.default.clone(),
            clock_format: "%H:%M".into(),
            date_format: "%A, %d %B".into(),
        }
    }

    /// Load theme from an explicit path, `/var/cache/cls-greeter/theme.toml`, or (in preview
    /// mode) directly from the current user's `~/.config/cls/config.toml`.
    pub fn load(explicit: Option<&Path>, preview: bool) -> Self {
        if let Some(p) = explicit {
            if let Ok(text) = fs::read_to_string(p) {
                if let Ok(theme) = toml::from_str::<Self>(&text) {
                    return theme.with_fallback_wallpaper();
                }
            }
        }
        if preview {
            let cfg_path = cls_config::config_path();
            if let Ok((cfg, _)) = Config::load(&cfg_path) {
                let cached = ThemeColors::load_cached();
                return Self::from_config(&cfg, cached.as_ref()).with_fallback_wallpaper();
            }
        }
        if let Ok(text) = fs::read_to_string(Self::cache_path()) {
            if let Ok(theme) = toml::from_str::<Self>(&text) {
                return theme.with_fallback_wallpaper();
            }
        }
        Self::default().with_fallback_wallpaper()
    }

    fn with_fallback_wallpaper(mut self) -> Self {
        let wp = cls_config::expand_home(&self.wallpaper);
        if !self.wallpaper.is_empty() && wp.is_file() {
            self.wallpaper = wp.to_string_lossy().into_owned();
            return self;
        }
        let fallbacks = [
            PathBuf::from(CACHE_DIR).join("wallpaper"),
            PathBuf::from(CACHE_DIR).join("wallpaper.jpg"),
            PathBuf::from(CACHE_DIR).join("wallpaper.png"),
            PathBuf::from(CACHE_DIR).join("wallpaper.webp"),
            PathBuf::from("/usr/local/share/cls/wallpapers/night-peaks.jpg"),
            PathBuf::from("/usr/share/cls/wallpapers/night-peaks.jpg"),
        ];
        if let Some(found) = fallbacks.into_iter().find(|p| p.is_file()) {
            self.wallpaper = found.to_string_lossy().into_owned();
        } else {
            self.wallpaper.clear();
        }
        self
    }

    pub fn css(&self) -> String {
        let card_radius = if self.radius == 0 { 0 } else { (self.radius + 8).min(32) };
        let input_radius = if self.radius == 0 { 0 } else { self.radius.clamp(4, 20) };
        let pill = self.pill_radius.min(999);
        let avatar_radius = if self.radius == 0 && self.pill_radius == 0 { 0 } else { self.avatar_radius.min(999) };
        let card_opacity = (self.panel_opacity * 0.78).clamp(0.42, 0.85);
        let bar_opacity = (self.panel_opacity * 0.62).clamp(0.32, 0.76);
        let shadow = if self.shadow {
            "box-shadow: 0 20px 60px rgba(0, 0, 0, 0.45);"
        } else {
            "box-shadow: none;"
        };
        format!(
            r#"
window.cls-greeter-bg {{
    background: {surface};
}}

window.cls-greeter {{
    background: rgba(0, 0, 0, 0.14);
    color: {fg};
    font-family: {font};
    font-size: {size}px;
    transition: background 220ms ease-out;
}}

window.cls-greeter.leaving {{
    background: transparent;
}}

.greeter-root {{
    opacity: 1;
    transform: none;
    transition: opacity 240ms ease-out, transform 240ms cubic-bezier(0.2, 0.0, 0.0, 1.0);
}}

window.cls-greeter.entering .greeter-root {{
    opacity: 0;
    transform: translateY(10px) scale(0.985);
}}

window.cls-greeter.leaving .greeter-root {{
    opacity: 0;
    transform: scale(0.975);
}}

.greeter-spinner {{
    color: {primary};
    min-width: 15px;
    min-height: 15px;
}}

.greeter-topbar {{
    padding: 18px 28px;
}}

.greeter-pill {{
    background: alpha({surface}, {bar_opacity:.2});
    backdrop-filter: blur(12px);
    border: {bw}px solid alpha({outline}, {bo:.2});
    border-radius: {pill}px;
    padding: 6px 14px;
    color: {fg};
}}

.greeter-hostname {{
    font-weight: 600;
    letter-spacing: 0.4px;
    color: alpha({fg}, 0.90);
}}

.greeter-preview-badge {{
    background: alpha({primary}, 0.22);
    border: 1px solid alpha({primary}, 0.55);
    border-radius: {pill}px;
    padding: 5px 14px;
    color: {primary};
    font-weight: 600;
    font-size: 12px;
}}

.greeter-clock {{
    font-size: 76px;
    font-weight: 700;
    letter-spacing: -1.5px;
    color: {fg};
    text-shadow: 0 4px 24px rgba(0, 0, 0, 0.45);
}}

.greeter-date {{
    font-size: 18px;
    font-weight: 500;
    color: alpha({fg}, 0.86);
    text-shadow: 0 2px 12px rgba(0, 0, 0, 0.45);
    margin-bottom: 18px;
}}

.greeter-card {{
    background: alpha({surface}, {card_opacity:.2});
    backdrop-filter: blur(12px);
    border: {bw}px solid alpha({outline}, {bo:.2});
    border-radius: {card_radius}px;
    padding: 28px 30px 24px 30px;
    min-width: 340px;
    {shadow}
}}

.greeter-avatar {{
    min-width: 76px;
    min-height: 76px;
    border-radius: {avatar_radius}px;
    background: alpha({primary}, 0.20);
    border: 2px solid alpha({primary}, 0.55);
    color: {primary};
    font-size: 30px;
    font-weight: 700;
}}

.greeter-avatar-pic {{
    border-radius: {avatar_radius}px;
}}

.greeter-username {{
    font-size: 20px;
    font-weight: 700;
    color: {fg};
    margin-top: 4px;
}}

.greeter-user-handle {{
    font-size: 12px;
    color: {muted};
    margin-bottom: 6px;
}}

.greeter-password {{
    background: alpha({surface}, 0.72);
    border: 1px solid alpha({outline}, 0.24);
    border-radius: {input_radius}px;
    padding: 4px 10px;
    min-height: 40px;
    color: {fg};
    caret-color: {primary};
}}

.greeter-password:focus-within {{
    border-color: {primary};
    box-shadow: 0 0 0 2px alpha({primary}, 0.28);
}}

.greeter-password.error {{
    border-color: {urgent};
    box-shadow: 0 0 0 2px alpha({urgent}, 0.28);
}}

.greeter-submit {{
    background: {primary};
    color: {on_primary};
    border: none;
    border-radius: {input_radius}px;
    min-height: 40px;
    font-weight: 700;
    padding: 6px 18px;
}}

.greeter-submit:hover {{
    background: mix({primary}, {fg}, 0.10);
}}

.greeter-submit:disabled {{
    opacity: 0.55;
}}

.greeter-status {{
    font-size: 12.5px;
    color: {muted};
    min-height: 18px;
}}

.greeter-status.error {{
    color: {urgent};
    font-weight: 600;
}}

.greeter-caps {{
    font-size: 12px;
    font-weight: 600;
    color: {urgent};
}}

dropdown.greeter-dropdown > button {{
    background: alpha({surface}, {bar_opacity:.2});
    backdrop-filter: blur(12px);
    border: {bw}px solid alpha({outline}, {bo:.2});
    border-radius: {pill}px;
    padding: 5px 14px;
    color: {fg};
    min-height: 32px;
}}

dropdown.greeter-dropdown > button:hover {{
    border-color: alpha({primary}, 0.60);
}}

dropdown.greeter-dropdown popover > contents {{
    border-radius: {input_radius}px;
}}

.greeter-powerbar {{
    padding: 18px 28px;
}}

button.greeter-power-btn {{
    background: alpha({surface}, {bar_opacity:.2});
    backdrop-filter: blur(12px);
    border: {bw}px solid alpha({outline}, {bo:.2});
    border-radius: {pill}px;
    color: {fg};
    padding: 8px 16px;
    min-height: 36px;
}}

button.greeter-power-btn:hover {{
    background: alpha({primary}, 0.22);
    border-color: alpha({primary}, 0.55);
    color: {primary};
}}

button.greeter-power-btn.armed {{
    background: alpha({urgent}, 0.26);
    border-color: {urgent};
    color: {urgent};
}}
"#,
            surface = self.surface,
            fg = self.on_surface,
            muted = self.muted,
            primary = self.primary,
            on_primary = self.on_primary,
            urgent = self.urgent,
            outline = self.outline,
            font = self.font_family,
            size = self.font_size,
            bw = self.border_width,
            bo = self.border_opacity,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_corners_produce_zero_radius_everywhere() {
        let mut theme = GreeterTheme::default();
        theme.radius = 0;
        theme.pill_radius = 0;
        let css = theme.css();
        assert!(!css.contains("border-radius: 8px;"), "card/input should not clamp to 8px when radius=0");
        assert!(!css.contains("border-radius: 999px;"), "avatar/pills should be square when radius=0 and pill_radius=0");
        assert!(css.contains("border-radius: 0px;"));
    }

    #[test]
    fn greeter_config_overrides_theme_rounding() {
        let mut cfg = Config::default();
        cfg.theme.radius = 14;
        cfg.theme.pill_radius = 999;

        // Default follows theme
        assert_eq!(cfg.greeter.effective_radii(&cfg.theme), (14, 999, 999));

        // Independent rounding override
        cfg.greeter.match_theme_radius = false;
        cfg.greeter.radius = 6;
        cfg.greeter.pill_radius = 12;
        cfg.greeter.square_avatar = true;
        assert_eq!(cfg.greeter.effective_radii(&cfg.theme), (6, 12, 6));

        // Explicit square_corners forces 0 everywhere regardless of theme or custom radius
        cfg.greeter.square_corners = true;
        assert_eq!(cfg.greeter.effective_radii(&cfg.theme), (0, 0, 0));
    }
}
