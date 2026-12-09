//! Material You colour extraction from the current wallpaper via `matugen`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use cls_config::{Config, Matugen, MatugenMode, ThemeColors, ThemeMode, default_bundled_wallpaper, expand_home};
use gtk4::{gio, glib};

#[derive(Clone, PartialEq)]
struct Key {
    image: PathBuf,
    opts: Matugen,
    effective_mode: MatugenMode,
}

pub struct MatugenManager {
    colors: RefCell<Option<ThemeColors>>,
    last_key: RefCell<Option<Key>>,
    generation: Cell<u64>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
}

impl Default for MatugenManager {
    fn default() -> Self {
        Self::new()
    }
}

impl MatugenManager {
    pub fn new() -> Self {
        Self {
            colors: RefCell::new(None),
            last_key: RefCell::new(None),
            generation: Cell::new(0),
            on_change: RefCell::new(None),
        }
    }

    pub fn set_on_change(&self, cb: impl Fn() + 'static) {
        *self.on_change.borrow_mut() = Some(Rc::new(cb));
    }

    fn notify_change(&self) {
        if let Some(cb) = self.on_change.borrow().clone() {
            cb();
        }
    }

    /// Return `config` with `[theme]` colours replaced by the active Matugen palette when enabled,
    /// or static theme surface/text adapted to the resolved dark/light mode.
    pub fn effective_config(&self, config: &Config) -> Config {
        let mut out = config.clone();
        if !config.matugen.enabled {
            let wall = source_wallpaper(config);
            let want_dark = crate::theme_mode::resolve_want_dark(config, wall.as_deref());
            crate::theme_mode::adapt_static_theme(&mut out.theme, want_dark);
            return out;
        }
        if let Some(c) = self.colors.borrow().as_ref() {
            out.theme.use_colors(c);
        }
        out
    }

    pub fn resolved_is_dark(&self, config: &Config) -> bool {
        if config.matugen.enabled
            && let Some(c) = self.colors.borrow().as_ref()
        {
            return c.is_dark;
        }
        let wall = source_wallpaper(config);
        crate::theme_mode::resolve_want_dark(config, wall.as_deref())
    }

    /// Re-run `matugen` if enabled and the wallpaper or matugen options changed (or `force` is true).
    pub fn sync(self: &Rc<Self>, config: &Config, force: bool) {
        if !config.matugen.enabled {
            let had = self.colors.borrow_mut().take().is_some();
            *self.last_key.borrow_mut() = None;
            if had {
                self.notify_change();
            }
            return;
        }

        let effective_mode = match config.theme.mode {
            ThemeMode::Dark => MatugenMode::Dark,
            ThemeMode::Light => MatugenMode::Light,
            ThemeMode::System => {
                if crate::theme_mode::detect_system_is_dark() {
                    MatugenMode::Dark
                } else {
                    MatugenMode::Light
                }
            }
            ThemeMode::Auto => MatugenMode::Auto,
        };

        let Some(image) = source_wallpaper(config) else {
            if self.colors.borrow().is_none()
                && let Some(cached) = ThemeColors::load_cached()
            {
                *self.colors.borrow_mut() = Some(cached);
                self.notify_change();
            }
            return;
        };

        let key = Key { image: image.clone(), opts: config.matugen.clone(), effective_mode };
        if !force && self.last_key.borrow().as_ref() == Some(&key) {
            return;
        }
        *self.last_key.borrow_mut() = Some(key);

        // Apply matching cached colours immediately so startup has no palette flash.
        let image_str = image.to_string_lossy().into_owned();
        if self.colors.borrow().is_none()
            && let Some(cached) = ThemeColors::load_cached().filter(|c| c.image == image_str)
        {
            *self.colors.borrow_mut() = Some(cached.clone());
            self.apply_integrations(&config.matugen, &cached);
            self.notify_change();
        }

        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let opts = config.matugen.clone();
        let sync_gtk = config.theme.sync_gtk_color_scheme;
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || run_matugen(&image, &opts, effective_mode)).await;
            let Some(mgr) = weak.upgrade() else { return };
            if mgr.generation.get() != generation {
                return;
            }
            match result {
                Ok(Ok(colors)) => {
                    if let Err(e) = colors.save_cached() {
                        eprintln!("cls: matugen: failed to save cache: {e}");
                    }
                    if let Some(last) = mgr.last_key.borrow().as_ref() {
                        mgr.apply_integrations(&last.opts, &colors);
                    }
                    if sync_gtk {
                        crate::theme_mode::sync_gsettings_color_scheme(colors.is_dark);
                    }
                    *mgr.colors.borrow_mut() = Some(colors);
                    mgr.notify_change();
                }
                Ok(Err(e)) => eprintln!("cls: matugen: {e}"),
                Err(e) => eprintln!("cls: matugen task failed: {e:?}"),
            }
        });
    }

    fn apply_integrations(&self, opts: &Matugen, colors: &ThemeColors) {
        if opts.hyprland_borders {
            let lua = cls_hypr::lua::border_colors_lua(&colors.primary, &colors.outline, &colors.urgent);
            if !lua.is_empty()
                && let Err(e) = cls_hypr::eval(&lua)
            {
                eprintln!("cls: matugen: failed to update Hyprland borders: {e}");
            }
        }
        if opts.gtk_colors
            && let Err(e) = write_gtk_colors(colors)
        {
            eprintln!("cls: matugen: failed to write GTK colours: {e}");
        }
    }
}

pub fn source_wallpaper(config: &Config) -> Option<PathBuf> {
    let raw = if !config.wallpaper.default.trim().is_empty() {
        Some(config.wallpaper.default.as_str())
    } else {
        config.wallpaper.monitors.values().find(|p| !p.trim().is_empty()).map(String::as_str)
    };
    if let Some(raw) = raw {
        let path = expand_home(raw);
        if path.exists() {
            return Some(path);
        }
    }
    default_bundled_wallpaper()
}

fn run_matugen_once(image: &Path, opts: &Matugen, mode: MatugenMode) -> Result<ThemeColors, String> {
    let mut cmd = Command::new("matugen");
    cmd.arg("image").arg("--source-color-index").arg("0");
    if !opts.run_user_templates {
        cmd.arg("--dry-run");
    }
    cmd.args(["--json", "hex", "-m", mode.as_cli_arg(), "-t", opts.scheme.as_cli_arg()]);
    let contrast = format!("{:.2}", opts.contrast.clamp(-1.0, 1.0));
    cmd.args(["--contrast", &contrast]);
    cmd.arg(image);

    let out = cmd.output().map_err(|e| format!("could not run matugen: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("matugen exited with {}: {}", out.status, err.trim()));
    }
    let json = String::from_utf8(out.stdout).map_err(|e| format!("invalid matugen UTF-8: {e}"))?;
    parse_matugen_json(&json, mode, &image.to_string_lossy())
}

fn run_matugen(image: &Path, opts: &Matugen, mode: MatugenMode) -> Result<ThemeColors, String> {
    match run_matugen_once(image, opts, mode) {
        Ok(colors) => Ok(colors),
        Err(_) if mode == MatugenMode::Auto => {
            // Older matugen releases lack `-m smart`; fall back to wallpaper luminance.
            let fallback = if crate::theme_mode::wallpaper_is_dark(image).unwrap_or(true) {
                MatugenMode::Dark
            } else {
                MatugenMode::Light
            };
            run_matugen_once(image, opts, fallback)
        }
        Err(e) => Err(e),
    }
}

pub fn parse_matugen_json(json: &str, mode: MatugenMode, image: &str) -> Result<ThemeColors, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("invalid matugen JSON: {e}"))?;
    let colors = v.get("colors").and_then(|c| c.as_object()).ok_or("matugen JSON missing 'colors'")?;
    let is_dark = match mode {
        MatugenMode::Dark => true,
        MatugenMode::Light => false,
        MatugenMode::Auto => v
            .get("is_dark_mode")
            .and_then(|b| b.as_bool())
            .unwrap_or_else(|| v.get("mode").and_then(|m| m.as_str()) != Some("light")),
    };
    let mode_key = if is_dark { "dark" } else { "light" };
    let pick = |name: &str| -> Result<String, String> {
        let entry = colors.get(name).ok_or_else(|| format!("matugen JSON missing color '{name}'"))?;
        entry
            .get(mode_key)
            .and_then(|m| m.get("color"))
            .or_else(|| entry.get("default").and_then(|m| m.get("color")))
            .and_then(|s| s.as_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("matugen JSON missing '{name}.{mode_key}.color'"))
    };
    Ok(ThemeColors {
        surface: pick("surface")?,
        on_surface: pick("on_surface")?,
        muted: pick("on_surface_variant")?,
        primary: pick("primary")?,
        on_primary: pick("on_primary")?,
        urgent: pick("error")?,
        outline: pick("outline")?,
        image: image.to_owned(),
        is_dark,
    })
}

pub fn gtk_colors_css(c: &ThemeColors) -> String {
    format!(
        "/* Generated by CLS (matugen) — import with @import \"cls-colors.css\"; in gtk.css */\n\
         @define-color accent_bg_color {primary};\n\
         @define-color accent_fg_color {on_primary};\n\
         @define-color accent_color {primary};\n\
         @define-color window_bg_color {surface};\n\
         @define-color window_fg_color {on_surface};\n\
         @define-color view_bg_color {surface};\n\
         @define-color view_fg_color {on_surface};\n\
         @define-color headerbar_bg_color {surface};\n\
         @define-color headerbar_fg_color {on_surface};\n\
         @define-color card_bg_color mix({surface}, {on_surface}, 0.06);\n\
         @define-color card_fg_color {on_surface};\n\
         @define-color destructive_color {urgent};\n",
        surface = c.surface,
        on_surface = c.on_surface,
        primary = c.primary,
        on_primary = c.on_primary,
        urgent = c.urgent,
    )
}

fn write_gtk_colors(c: &ThemeColors) -> Result<(), String> {
    let css = gtk_colors_css(c);
    let base = glib::user_config_dir();
    for dir_name in ["gtk-4.0", "gtk-3.0"] {
        let dir = base.join(dir_name);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("cls-colors.css"), &css).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_matugen_json_and_builds_gtk_css() {
        let sample = r##"{
            "colors": {
                "surface": {"dark": {"color": "#111318"}, "light": {"color": "#f9f9ff"}},
                "on_surface": {"dark": {"color": "#e1e2e9"}, "light": {"color": "#191c20"}},
                "on_surface_variant": {"dark": {"color": "#c4c6cf"}, "light": {"color": "#43474e"}},
                "primary": {"dark": {"color": "#a8c8ff"}, "light": {"color": "#3f5f90"}},
                "on_primary": {"dark": {"color": "#06305f"}, "light": {"color": "#ffffff"}},
                "error": {"dark": {"color": "#ffb4ab"}, "light": {"color": "#ba1a1a"}},
                "outline": {"dark": {"color": "#8e9099"}, "light": {"color": "#74777f"}}
            }
        }"##;
        let dark = parse_matugen_json(sample, MatugenMode::Dark, "/tmp/w.png").unwrap();
        assert_eq!(dark.primary, "#a8c8ff");
        assert_eq!(dark.surface, "#111318");
        assert_eq!(dark.muted, "#c4c6cf");

        let light = parse_matugen_json(sample, MatugenMode::Light, "/tmp/w.png").unwrap();
        assert_eq!(light.primary, "#3f5f90");
        assert_eq!(light.surface, "#f9f9ff");
        assert!(!light.is_dark);

        let smart_sample = r##"{
            "is_dark_mode": false,
            "mode": "light",
            "colors": {
                "surface": {"dark": {"color": "#111318"}, "light": {"color": "#f5fafd"}},
                "on_surface": {"dark": {"color": "#e1e2e9"}, "light": {"color": "#191c20"}},
                "on_surface_variant": {"dark": {"color": "#c4c6cf"}, "light": {"color": "#43474e"}},
                "primary": {"dark": {"color": "#a8c8ff"}, "light": {"color": "#00658f"}},
                "on_primary": {"dark": {"color": "#06305f"}, "light": {"color": "#ffffff"}},
                "error": {"dark": {"color": "#ffb4ab"}, "light": {"color": "#ba1a1a"}},
                "outline": {"dark": {"color": "#8e9099"}, "light": {"color": "#74777f"}}
            }
        }"##;
        let smart = parse_matugen_json(smart_sample, MatugenMode::Auto, "/tmp/s.png").unwrap();
        assert!(!smart.is_dark);
        assert_eq!(smart.surface, "#f5fafd");

        let css = gtk_colors_css(&dark);
        assert!(css.contains("@define-color accent_bg_color #a8c8ff;"));
        assert!(css.contains("@define-color window_bg_color #111318;"));
    }
}
