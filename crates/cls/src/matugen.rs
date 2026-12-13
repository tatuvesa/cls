//! Material You colour extraction from the current wallpaper via `matugen`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use cls_config::{Config, Matugen, MatugenMode, ThemeColors, ThemeMode, default_bundled_wallpaper, expand_home};
use gtk4::{gio, glib};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppSurfaceLook {
    /// Background-only opacity (`0.2..=1.0`) for themed apps (GTK4/GTK3/terminals).
    pub opacity: f32,
    /// Whether Hyprland blur is enabled.
    pub blur: bool,
    /// Request GTK 4.24 `ext-background-effect-v1` blur (`backdrop-filter: blur(12px)`).
    /// True when blur is enabled and either background opacity or whole-window opacity < 1.0.
    pub force_gtk_blur: bool,
}

impl Default for AppSurfaceLook {
    fn default() -> Self {
        Self { opacity: 1.0, blur: true, force_gtk_blur: false }
    }
}

impl AppSurfaceLook {
    pub fn from_config(config: &Config) -> Self {
        let h = &config.hyprland;
        let opacity = h.window_opacity.clamp(0.2, 1.0);
        let whole_translucent = h.manage_look
            && h.affect_text_opacity
            && (h.active_opacity < 0.995 || h.inactive_opacity < 0.995);
        let force_gtk_blur = h.blur && (opacity < 0.995 || whole_translucent);
        Self { opacity, blur: h.blur, force_gtk_blur }
    }
}

#[derive(Clone, PartialEq)]
struct Key {
    image: PathBuf,
    opts: Matugen,
    effective_mode: MatugenMode,
}

pub struct MatugenManager {
    colors: RefCell<Option<ThemeColors>>,
    last_key: RefCell<Option<Key>>,
    last_exported: RefCell<Option<(ThemeColors, AppSurfaceLook)>>,
    last_look: RefCell<AppSurfaceLook>,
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
            last_exported: RefCell::new(None),
            last_look: RefCell::new(AppSurfaceLook::default()),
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
        *self.last_look.borrow_mut() = AppSurfaceLook::from_config(config);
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
            let (primary, outline) = match crate::load_config() {
                Ok(cfg) => {
                    let a = cfg.theme.colors.hypr_active_border.trim().to_owned();
                    let i = cfg.theme.colors.hypr_inactive_border.trim().to_owned();
                    (
                        if a.is_empty() { colors.primary.clone() } else { a },
                        if i.is_empty() { colors.outline.clone() } else { i },
                    )
                }
                Err(_) => (colors.primary.clone(), colors.outline.clone()),
            };
            let lua = cls_hypr::lua::border_colors_lua(&primary, &outline, &colors.urgent);
            if !lua.is_empty() {
                // Persist outside ~/.config/hypr so Hyprland's inotify config watcher never
                // auto-reloads on wallpaper rotation, while startup still picks up the colours.
                let state_path = cls_config::state_dir().join("matugen-borders.lua");
                if let Some(parent) = state_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&state_path, &lua);
                if let Err(e) = cls_hypr::eval(&lua) {
                    eprintln!("cls: matugen: failed to update Hyprland borders: {e}");
                }
            }
        }
        if opts.gtk_colors {
            let look = *self.last_look.borrow();
            self.export_palette_if_changed(colors, look);
        }
    }

    /// Export GTK4/GTK3 (`cls-colors.css`), terminal (`ghostty`, `kitty`, `foot`) and `hyprlock`
    /// colour files for the effective palette (whether from Matugen or a static theme).
    pub fn sync_app_themes(&self, effective: &Config, is_dark: bool) {
        if !effective.matugen.gtk_colors {
            return;
        }
        let look = AppSurfaceLook::from_config(effective);
        *self.last_look.borrow_mut() = look;
        let colors = theme_colors_from_config(effective, is_dark);
        self.export_palette_if_changed(&colors, look);
    }

    fn export_palette_if_changed(&self, colors: &ThemeColors, look: AppSurfaceLook) {
        // Compare only the actual palette + surface look (ignore `image` path so switching
        // wallpapers before matugen finishes doesn't rewrite identical theme files).
        let changed = match self.last_exported.borrow().as_ref() {
            Some((prev, prev_look)) => {
                *prev_look != look
                    || prev.surface != colors.surface
                    || prev.on_surface != colors.on_surface
                    || prev.muted != colors.muted
                    || prev.primary != colors.primary
                    || prev.on_primary != colors.on_primary
                    || prev.urgent != colors.urgent
                    || prev.outline != colors.outline
                    || prev.is_dark != colors.is_dark
            }
            None => true,
        };
        if !changed {
            return;
        }
        *self.last_exported.borrow_mut() = Some((colors.clone(), look));
        let colors = colors.clone();
        // Write GTK/terminal/hyprlock files and signal terminals off the main thread so
        // animations never stall on disk I/O or process signaling.
        std::thread::spawn(move || {
            if let Err(e) = write_app_themes(&colors, look) {
                eprintln!("cls: failed to write app theme files: {e}");
            }
        });
    }
}

pub fn theme_colors_from_config(effective: &Config, is_dark: bool) -> ThemeColors {
    ThemeColors {
        surface: effective.theme.surface.clone(),
        on_surface: effective.theme.on_surface.clone(),
        muted: effective.theme.muted.clone(),
        primary: effective.theme.primary.clone(),
        on_primary: effective.theme.on_primary.clone(),
        urgent: effective.theme.urgent.clone(),
        outline: effective.theme.outline.clone(),
        image: effective.wallpaper.default.clone(),
        is_dark,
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

/// GTK4 + Libadwaita 1.5/1.6+ stylesheet (`~/.config/gtk-4.0/cls-colors.css`).
/// Sets both CSS custom properties (Libadwaita 1.6+, e.g. Nautilus, Loupe, GNOME Text Editor)
/// and `@define-color` rules (GTK4 / Libadwaita 1.5).
/// When `look.opacity < 1.0`, applies background-only translucency (keeping text 100% opaque)
/// and emits `backdrop-filter: blur(12px)` so GTK 4.24's `ext-background-effect-v1` requests
/// real Hyprland blur behind the window.
pub fn gtk_colors_css(c: &ThemeColors, look: AppSurfaceLook) -> String {
    let op = look.opacity.clamp(0.2, 1.0);
    let translucent = op < 0.995;
    let win_bg = if translucent { format!("alpha({}, {op:.2})", c.surface) } else { c.surface.clone() };
    let view_bg = if translucent { format!("alpha({}, 0.04)", c.on_surface) } else { c.surface.clone() };
    let header_bg = if translucent { "transparent".to_owned() } else { c.surface.clone() };
    let sidebar_bg = if translucent {
        format!("alpha({}, 0.05)", c.on_surface)
    } else {
        format!("mix({}, {}, 0.04)", c.surface, c.on_surface)
    };
    let sidebar_backdrop = if translucent {
        format!("alpha({}, 0.04)", c.on_surface)
    } else {
        format!("mix({}, {}, 0.03)", c.surface, c.on_surface)
    };
    let card_bg = if translucent {
        format!("alpha({}, 0.06)", c.on_surface)
    } else {
        format!("mix({}, {}, 0.06)", c.surface, c.on_surface)
    };
    let blur_css = if look.force_gtk_blur {
        "window:not(.solid-csd):not(.popup):not(.tooltip):not(.menu):not(.cls-bar):not(.cls-dock):not(.cls-launcher):not(.cls-switcher):not(.cls-osd):not(.cls-flyout):not(.cls-control-center):not(.cls-power-menu):not(.cls-power-transition):not(.cls-processes):not(.cls-notepad):not(.cls-dash):not(.cls-screenshot):not(.cls-notifications):not(.cls-notification-center):not(.cls-backdrop):not(.cls-blackout):not(.cls-wallpaper):not(.cls-reservation):not(.cls-zones):not(.cls-identify):not(.cls-greeter) { backdrop-filter: blur(12px); }\n"
    } else {
        ""
    };
    format!(
        "/* Generated by CLS — imported via @import \"cls-colors.css\"; in gtk-4.0/gtk.css */\n\
         :root {{\n\
           --accent-bg-color: {primary};\n\
           --accent-fg-color: {on_primary};\n\
           --accent-color: {primary};\n\
           --window-bg-color: {win_bg};\n\
           --window-fg-color: {on_surface};\n\
           --view-bg-color: {view_bg};\n\
           --view-fg-color: {on_surface};\n\
           --headerbar-bg-color: {header_bg};\n\
           --headerbar-fg-color: {on_surface};\n\
           --headerbar-backdrop-color: {header_bg};\n\
           --sidebar-bg-color: {sidebar_bg};\n\
           --sidebar-fg-color: {on_surface};\n\
           --sidebar-backdrop-color: {sidebar_backdrop};\n\
           --card-bg-color: {card_bg};\n\
           --card-fg-color: {on_surface};\n\
           --popover-bg-color: mix({surface}, {on_surface}, 0.06);\n\
           --popover-fg-color: {on_surface};\n\
           --dialog-bg-color: mix({surface}, {on_surface}, 0.04);\n\
           --dialog-fg-color: {on_surface};\n\
           --destructive-bg-color: {urgent};\n\
           --destructive-color: {urgent};\n\
         }}\n\
         @define-color accent_bg_color {primary};\n\
         @define-color accent_fg_color {on_primary};\n\
         @define-color accent_color {primary};\n\
         @define-color window_bg_color {win_bg};\n\
         @define-color window_fg_color {on_surface};\n\
         @define-color view_bg_color {view_bg};\n\
         @define-color view_fg_color {on_surface};\n\
         @define-color headerbar_bg_color {header_bg};\n\
         @define-color headerbar_fg_color {on_surface};\n\
         @define-color sidebar_bg_color {sidebar_bg};\n\
         @define-color sidebar_fg_color {on_surface};\n\
         @define-color card_bg_color {card_bg};\n\
         @define-color card_fg_color {on_surface};\n\
         @define-color popover_bg_color mix({surface}, {on_surface}, 0.06);\n\
         @define-color popover_fg_color {on_surface};\n\
         @define-color dialog_bg_color mix({surface}, {on_surface}, 0.04);\n\
         @define-color dialog_fg_color {on_surface};\n\
         @define-color destructive_bg_color {urgent};\n\
         @define-color destructive_color {urgent};\n\
         {blur_css}",
        surface = c.surface,
        on_surface = c.on_surface,
        primary = c.primary,
        on_primary = c.on_primary,
        urgent = c.urgent,
    )
}

/// GTK3 stylesheet (`~/.config/gtk-3.0/cls-colors.css`) for `polkit-gnome`, Thunar,
/// `pavucontrol`, `nm-connection-editor`, and other GTK3 apps.
pub fn gtk3_colors_css(c: &ThemeColors, look: AppSurfaceLook) -> String {
    let op = look.opacity.clamp(0.2, 1.0);
    let win_bg = if op < 0.995 { format!("alpha({}, {op:.2})", c.surface) } else { "@theme_bg_color".to_owned() };
    format!(
        "/* Generated by CLS — imported via @import \"cls-colors.css\"; in gtk-3.0/gtk.css */\n\
         @define-color theme_bg_color {surface};\n\
         @define-color theme_fg_color {on_surface};\n\
         @define-color theme_base_color {surface};\n\
         @define-color theme_text_color {on_surface};\n\
         @define-color theme_selected_bg_color {primary};\n\
         @define-color theme_selected_fg_color {on_primary};\n\
         @define-color theme_unfocused_bg_color {surface};\n\
         @define-color theme_unfocused_fg_color {muted};\n\
         @define-color theme_unfocused_base_color {surface};\n\
         @define-color theme_unfocused_text_color {on_surface};\n\
         @define-color theme_unfocused_selected_bg_color {primary};\n\
         @define-color theme_unfocused_selected_fg_color {on_primary};\n\
         @define-color insensitive_bg_color mix({surface}, {on_surface}, 0.03);\n\
         @define-color insensitive_fg_color {muted};\n\
         @define-color borders alpha({outline}, 0.18);\n\
         @define-color unfocused_borders alpha({outline}, 0.12);\n\
         @define-color error_color {urgent};\n\
         @define-color warning_color {primary};\n\
         @define-color accent_bg_color {primary};\n\
         @define-color accent_fg_color {on_primary};\n\
         @define-color accent_color {primary};\n\
         @define-color window_bg_color {surface};\n\
         @define-color window_fg_color {on_surface};\n\
         window, dialog, messagedialog, .background {{\n\
           background-color: {win_bg};\n\
           color: @theme_fg_color;\n\
         }}\n\
         headerbar {{\n\
           background-color: {win_bg};\n\
           color: @theme_fg_color;\n\
           border-bottom: 1px solid @borders;\n\
         }}\n\
         entry {{\n\
           background-color: mix({surface}, {on_surface}, 0.07);\n\
           color: @theme_text_color;\n\
           border-color: @borders;\n\
         }}\n\
         entry:focus {{\n\
           border-color: @theme_selected_bg_color;\n\
         }}\n\
         button.suggested-action {{\n\
           background-color: @theme_selected_bg_color;\n\
           color: @theme_selected_fg_color;\n\
         }}\n",
        surface = c.surface,
        on_surface = c.on_surface,
        muted = c.muted,
        primary = c.primary,
        on_primary = c.on_primary,
        urgent = c.urgent,
        outline = c.outline,
    )
}

fn strip_hash(hex: &str) -> &str {
    hex.trim().strip_prefix('#').unwrap_or(hex.trim())
}

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let h = strip_hash(hex);
    if h.len() < 6 {
        return None;
    }
    Some((
        u8::from_str_radix(&h[0..2], 16).ok()?,
        u8::from_str_radix(&h[2..4], 16).ok()?,
        u8::from_str_radix(&h[4..6], 16).ok()?,
    ))
}

fn format_hex_rgb(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn mix_hex(a: &str, b: &str, t: f32) -> String {
    let t = t.clamp(0.0, 1.0);
    let Some((ar, ag, ab)) = parse_hex_rgb(a) else {
        return a.to_owned();
    };
    let Some((br, bg, bb)) = parse_hex_rgb(b) else {
        return a.to_owned();
    };
    let blend = |x: u8, y: u8| ((x as f32) * (1.0 - t) + (y as f32) * t).round().clamp(0.0, 255.0) as u8;
    format_hex_rgb(blend(ar, br), blend(ag, bg), blend(ab, bb))
}

fn shift_hue_hex(hex: &str, deg: f32) -> String {
    let Some((r8, g8, b8)) = parse_hex_rgb(hex) else {
        return hex.to_owned();
    };
    let (r, g, b) = (r8 as f32 / 255.0, g8 as f32 / 255.0, b8 as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-4 {
        return format_hex_rgb(r8, g8, b8);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let mut h = if (max - r).abs() < 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    h = (h + deg / 360.0).rem_euclid(1.0);
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let to_u8 = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    format_hex_rgb(to_u8(hue2rgb(h + 1.0 / 3.0)), to_u8(hue2rgb(h)), to_u8(hue2rgb(h - 1.0 / 3.0)))
}

fn hex_to_ansi_fg(hex: &str, fallback: &str) -> String {
    if let Some((r, g, b)) = parse_hex_rgb(hex) {
        return format!("38;2;{r};{g};{b}");
    }
    fallback.to_owned()
}

pub const FASTFETCH_LOGO: &str = "\
$1 ██████$2╗ $1██$2╗      $1███████$2╗
$1██$2╔════╝ $1██$2║      $1██$2╔════╝
$1██$2║      $1██$2║      $1███████$2╗
$1██$2║      $1██$2║      $2╚════$1██$2║
$2╚$1██████$2╗ $1███████$2╗ $1███████$2║
$2 ╚═════╝ ╚══════╝ ╚══════╝
";

pub fn fastfetch_theme_jsonc(c: &ThemeColors, logo_path: &Path) -> String {
    let primary = hex_to_ansi_fg(&c.primary, "38;2;166;200;255");
    let muted = hex_to_ansi_fg(&c.muted, "38;2;143;141;156");
    let sep = hex_to_ansi_fg(&c.outline, "38;2;110;110;130");
    let version = env!("CARGO_PKG_VERSION");
    let logo_src = serde_json::to_string(&logo_path.to_string_lossy()).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"{{
  "$schema": "https://github.com/fastfetch-cli/fastfetch/raw/dev/doc/json_schema.json",
  "logo": {{
    "type": "file",
    "source": {logo_src},
    "color": {{
      "1": "{primary}",
      "2": "{muted}"
    }},
    "padding": {{
      "top": 4,
      "left": 2,
      "right": 4
    }}
  }},
  "display": {{
    "separator": " │ ",
    "color": {{
      "keys": "{primary}",
      "title": "{primary}",
      "separator": "{sep}"
    }}
  }},
  "modules": [
    {{
      "type": "title",
      "color": {{
        "user": "1;{primary}",
        "at": "{muted}",
        "host": "1;{primary}"
      }}
    }},
    {{
      "type": "separator",
      "string": "─"
    }},
    {{ "type": "os", "key": "os     " }},
    {{ "type": "kernel", "key": "kernel ", "format": "{{2}}" }},
    {{ "type": "wm", "key": "wm     " }},
    {{ "type": "custom", "key": "desktop", "format": "CLS v{version}" }},
    {{ "type": "shell", "key": "shell  " }},
    {{ "type": "terminal", "key": "term   " }},
    {{ "type": "cpu", "key": "cpu    ", "showPeCoreCount": false }},
    {{ "type": "gpu", "key": "gpu    ", "format": "{{2}}" }},
    {{ "type": "memory", "key": "ram    " }},
    {{ "type": "uptime", "key": "uptime " }},
    "break",
    {{
      "type": "colors",
      "symbol": "circle",
      "paddingLeft": 0
    }}
  ]
}}
"#
    )
}

pub fn ghostty_theme_conf(c: &ThemeColors, look: AppSurfaceLook) -> String {
    let op = look.opacity.clamp(0.2, 1.0);
    let blur = look.force_gtk_blur;
    format!(
        "# Generated by CLS — include with: config-file = ?../cls/themes/ghostty.conf\n\
         background = {surface}\n\
         foreground = {on_surface}\n\
         cursor-color = {primary}\n\
         cursor-text = {on_primary}\n\
         selection-background = {primary}\n\
         selection-foreground = {on_primary}\n\
         background-opacity = {op:.2}\n\
         background-blur = {blur}\n\
         app-notifications = no-config-reload\n",
        surface = c.surface,
        on_surface = c.on_surface,
        primary = c.primary,
        on_primary = c.on_primary,
    )
}

pub fn kitty_theme_conf(c: &ThemeColors, look: AppSurfaceLook) -> String {
    let op = look.opacity.clamp(0.2, 1.0);
    let blur = if look.blur && op < 0.995 { 1 } else { 0 };
    format!(
        "# Generated by CLS — include with: globinclude ../cls/themes/kitty.conf\n\
         background {surface}\n\
         foreground {on_surface}\n\
         cursor {primary}\n\
         cursor_text_color {on_primary}\n\
         selection_background {primary}\n\
         selection_foreground {on_primary}\n\
         active_border_color {primary}\n\
         inactive_border_color {muted}\n\
         active_tab_background {primary}\n\
         active_tab_foreground {on_primary}\n\
         inactive_tab_background {surface}\n\
         inactive_tab_foreground {muted}\n\
         background_opacity {op:.2}\n\
         background_blur {blur}\n",
        surface = c.surface,
        on_surface = c.on_surface,
        muted = c.muted,
        primary = c.primary,
        on_primary = c.on_primary,
    )
}

pub fn foot_theme_ini(c: &ThemeColors, look: AppSurfaceLook) -> String {
    let op = look.opacity.clamp(0.2, 1.0);
    format!(
        "# Generated by CLS — include with: include=~/.config/cls/themes/foot.ini\n\
         [colors]\n\
         alpha={op:.2}\n\
         background={surface}\n\
         foreground={on_surface}\n\
         selection-background={primary}\n\
         selection-foreground={on_primary}\n",
        surface = strip_hash(&c.surface),
        on_surface = strip_hash(&c.on_surface),
        primary = strip_hash(&c.primary),
        on_primary = strip_hash(&c.on_primary),
    )
}

pub fn btop_theme(c: &ThemeColors, look: AppSurfaceLook) -> String {
    let translucent = look.opacity.clamp(0.2, 1.0) < 0.995;
    let main_bg = if translucent { "" } else { c.surface.as_str() };
    let secondary = shift_hue_hex(&c.primary, -45.0);
    let tertiary = shift_hue_hex(&c.primary, 55.0);
    let accent_soft = mix_hex(&c.primary, &c.on_surface, 0.25);
    let warn_mid = mix_hex(&tertiary, &c.urgent, 0.50);
    let inactive_fg = mix_hex(&c.outline, &c.surface, 0.35);
    let meter_bg = mix_hex(&c.surface, &c.outline, 0.30);
    let cpu_box = mix_hex(&c.outline, &c.primary, 0.45);
    let mem_box = mix_hex(&c.outline, &secondary, 0.45);
    let net_box = mix_hex(&c.outline, &tertiary, 0.45);
    let proc_box = mix_hex(&c.outline, &c.primary, 0.35);
    let div_line = mix_hex(&c.surface, &c.outline, 0.45);
    let free_start = mix_hex(&secondary, &c.surface, 0.15);
    let cached_start = mix_hex(&c.primary, &c.surface, 0.15);
    let avail_start = mix_hex(&tertiary, &c.surface, 0.15);
    let followed_bg = mix_hex(&c.surface, &c.primary, 0.25);
    format!(
        "# Generated by CLS — Matugen/CLS btop++ theme\n\
         # Linked to ~/.config/btop/themes/cls.theme via `cls theme link`\n\
         \n\
         # Main background, empty when CLS window opacity < 1.0 to preserve terminal blur\n\
         theme[main_bg]=\"{main_bg}\"\n\
         \n\
         # Main text color\n\
         theme[main_fg]=\"{on_surface}\"\n\
         \n\
         # Title color for boxes\n\
         theme[title]=\"{primary}\"\n\
         \n\
         # Highlight color for keyboard shortcuts\n\
         theme[hi_fg]=\"{primary}\"\n\
         \n\
         # Background and foreground color of selected item in processes box\n\
         theme[selected_bg]=\"{primary}\"\n\
         theme[selected_fg]=\"{on_primary}\"\n\
         \n\
         # Color of inactive/disabled text\n\
         theme[inactive_fg]=\"{inactive_fg}\"\n\
         \n\
         # Color of text appearing on top of graphs, i.e uptime and current network graph scaling\n\
         theme[graph_text]=\"{muted}\"\n\
         \n\
         # Background color of the percentage meters\n\
         theme[meter_bg]=\"{meter_bg}\"\n\
         \n\
         # Misc colors for processes box including mini cpu graphs, details memory graph and details status text\n\
         theme[proc_misc]=\"{tertiary}\"\n\
         \n\
         # Box outline and divider colors\n\
         theme[cpu_box]=\"{cpu_box}\"\n\
         theme[mem_box]=\"{mem_box}\"\n\
         theme[net_box]=\"{net_box}\"\n\
         theme[proc_box]=\"{proc_box}\"\n\
         theme[div_line]=\"{div_line}\"\n\
         \n\
         # Temperature graph colors\n\
         theme[temp_start]=\"{primary}\"\n\
         theme[temp_mid]=\"{warn_mid}\"\n\
         theme[temp_end]=\"{urgent}\"\n\
         \n\
         # CPU graph colors\n\
         theme[cpu_start]=\"{secondary}\"\n\
         theme[cpu_mid]=\"{primary}\"\n\
         theme[cpu_end]=\"{urgent}\"\n\
         \n\
         # Mem/Disk free meter\n\
         theme[free_start]=\"{free_start}\"\n\
         theme[free_mid]=\"{secondary}\"\n\
         theme[free_end]=\"{primary}\"\n\
         \n\
         # Mem/Disk cached meter\n\
         theme[cached_start]=\"{cached_start}\"\n\
         theme[cached_mid]=\"{primary}\"\n\
         theme[cached_end]=\"{accent_soft}\"\n\
         \n\
         # Mem/Disk available meter\n\
         theme[available_start]=\"{avail_start}\"\n\
         theme[available_mid]=\"{tertiary}\"\n\
         theme[available_end]=\"{primary}\"\n\
         \n\
         # Mem/Disk used meter\n\
         theme[used_start]=\"{primary}\"\n\
         theme[used_mid]=\"{warn_mid}\"\n\
         theme[used_end]=\"{urgent}\"\n\
         \n\
         # Download graph colors\n\
         theme[download_start]=\"{secondary}\"\n\
         theme[download_mid]=\"{primary}\"\n\
         theme[download_end]=\"{accent_soft}\"\n\
         \n\
         # Upload graph colors\n\
         theme[upload_start]=\"{tertiary}\"\n\
         theme[upload_mid]=\"{warn_mid}\"\n\
         theme[upload_end]=\"{urgent}\"\n\
         \n\
         # Process box color gradient for threads, mem and cpu usage\n\
         theme[process_start]=\"{secondary}\"\n\
         theme[process_mid]=\"{primary}\"\n\
         theme[process_end]=\"{urgent}\"\n\
         \n\
         # Process list pause / follow banners (btop 1.4+)\n\
         theme[proc_pause_bg]=\"{urgent}\"\n\
         theme[proc_follow_bg]=\"{primary}\"\n\
         theme[proc_banner_bg]=\"{secondary}\"\n\
         theme[proc_banner_fg]=\"{on_primary}\"\n\
         theme[followed_bg]=\"{followed_bg}\"\n\
         theme[followed_fg]=\"{on_surface}\"\n",
        on_surface = c.on_surface,
        primary = c.primary,
        on_primary = c.on_primary,
        muted = c.muted,
        urgent = c.urgent,
    )
}

pub fn hyprlock_theme_conf(c: &ThemeColors) -> String {
    format!(
        "# Generated by CLS — include with: source = ~/.config/cls/themes/hyprlock.conf\n\
         $cls_surface = rgb({surface})\n\
         $cls_on_surface = rgb({on_surface})\n\
         $cls_muted = rgb({muted})\n\
         $cls_primary = rgb({primary})\n\
         $cls_on_primary = rgb({on_primary})\n\
         $cls_urgent = rgb({urgent})\n\
         $cls_outline = rgb({outline})\n",
        surface = strip_hash(&c.surface),
        on_surface = strip_hash(&c.on_surface),
        muted = strip_hash(&c.muted),
        primary = strip_hash(&c.primary),
        on_primary = strip_hash(&c.on_primary),
        urgent = strip_hash(&c.urgent),
        outline = strip_hash(&c.outline),
    )
}

fn xdg_config_home() -> PathBuf {
    cls_config::config_dir()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| cls_config::home_dir().join(".config"))
}

pub fn write_app_themes(c: &ThemeColors, look: AppSurfaceLook) -> Result<(), String> {
    let base = xdg_config_home();
    let gtk4_dir = base.join("gtk-4.0");
    std::fs::create_dir_all(&gtk4_dir).map_err(|e| e.to_string())?;
    std::fs::write(gtk4_dir.join("cls-colors.css"), gtk_colors_css(c, look)).map_err(|e| e.to_string())?;

    let gtk3_dir = base.join("gtk-3.0");
    std::fs::create_dir_all(&gtk3_dir).map_err(|e| e.to_string())?;
    std::fs::write(gtk3_dir.join("cls-colors.css"), gtk3_colors_css(c, look)).map_err(|e| e.to_string())?;

    let themes_dir = cls_config::config_dir().join("themes");
    std::fs::create_dir_all(&themes_dir).map_err(|e| e.to_string())?;
    std::fs::write(themes_dir.join("ghostty.conf"), ghostty_theme_conf(c, look)).map_err(|e| e.to_string())?;
    std::fs::write(themes_dir.join("kitty.conf"), kitty_theme_conf(c, look)).map_err(|e| e.to_string())?;
    std::fs::write(themes_dir.join("foot.ini"), foot_theme_ini(c, look)).map_err(|e| e.to_string())?;
    std::fs::write(themes_dir.join("hyprlock.conf"), hyprlock_theme_conf(c)).map_err(|e| e.to_string())?;
    let ff_logo = themes_dir.join("fastfetch-logo.txt");
    std::fs::write(&ff_logo, FASTFETCH_LOGO).map_err(|e| e.to_string())?;
    std::fs::write(themes_dir.join("fastfetch.jsonc"), fastfetch_theme_jsonc(c, &ff_logo))
        .map_err(|e| e.to_string())?;
    std::fs::write(themes_dir.join("btop.theme"), btop_theme(c, look)).map_err(|e| e.to_string())?;
    // Live-reload running Ghostty, Kitty, and btop instances so colour/opacity/blur changes apply immediately.
    let _ = Command::new("pkill").args(["-USR2", "-x", "ghostty"]).status();
    let _ = Command::new("pkill").args(["-USR1", "-x", "kitty"]).status();
    let _ = Command::new("pkill").args(["-USR2", "-x", "btop"]).status();
    Ok(())
}

/// Idempotently set `color_theme = "<theme_path>"` in `btop.conf`, replacing an existing
/// `color_theme` line in place so user preferences are preserved.
fn set_btop_color_theme(conf_path: &Path, theme_path: &Path) -> Result<bool, String> {
    if let Some(dir) = conf_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    let desired = format!("color_theme = \"{}\"", theme_path.display());
    let existing = std::fs::read_to_string(conf_path).unwrap_or_default();
    let mut found = false;
    let mut changed = false;
    let mut out = String::with_capacity(existing.len() + desired.len() + 2);
    for line in existing.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#')
            && trimmed.strip_prefix("color_theme").is_some_and(|rest| rest.trim_start().starts_with('='))
        {
            if !found {
                found = true;
                if line.trim() != desired {
                    changed = true;
                }
                out.push_str(&desired);
                out.push('\n');
            } else {
                changed = true;
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !found {
        out.push_str(&desired);
        out.push('\n');
        changed = true;
    }
    if changed || !conf_path.exists() {
        std::fs::write(conf_path, out).map_err(|e| format!("writing {}: {e}", conf_path.display()))?;
    }
    Ok(changed)
}

/// Ensure `line` is present in `path` (creating parent dirs and the file if needed).
/// Returns `true` if the file was modified.
fn ensure_line(path: &Path, needle: &str, line: &str) -> Result<bool, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    if existing.contains(needle) {
        return Ok(false);
    }
    let mut next = existing;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(line);
    next.push('\n');
    std::fs::write(path, next).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(true)
}

/// Write the active CLS palette files and idempotently hook up GTK4, GTK3 (`polkit-gnome`,
/// Thunar, …), and installed/requested terminals (`ghostty`, `kitty`, `foot`).
pub fn link_app_themes(config: &Config, explicit_terminal: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let wall = source_wallpaper(config);
    let mut effective = config.clone();
    let is_dark = if config.matugen.enabled
        && let Some(cached) = ThemeColors::load_cached()
    {
        effective.theme.use_colors(&cached);
        cached.is_dark
    } else {
        let dark = crate::theme_mode::resolve_want_dark(config, wall.as_deref());
        crate::theme_mode::adapt_static_theme(&mut effective.theme, dark);
        dark
    };
    let colors = theme_colors_from_config(&effective, is_dark);
    write_app_themes(&colors, AppSurfaceLook::from_config(config))?;
    if config.theme.sync_gtk_color_scheme {
        crate::theme_mode::sync_gsettings_color_scheme(is_dark);
    }

    let base = xdg_config_home();
    let mut linked = Vec::new();

    for dir_name in ["gtk-4.0", "gtk-3.0"] {
        let css = base.join(dir_name).join("gtk.css");
        ensure_line(&css, "cls-colors.css", r#"@import "cls-colors.css";"#)?;
        linked.push(css);
    }

    let wants = |bin: &str, dir_name: &str| {
        explicit_terminal == Some(bin)
            || base.join(dir_name).exists()
            || glib::find_program_in_path(bin).is_some()
    };

    if wants("ghostty", "ghostty") {
        let p = base.join("ghostty").join("config");
        ensure_line(&p, "cls/themes/ghostty.conf", "config-file = ?../cls/themes/ghostty.conf")?;
        linked.push(p);
    }
    if wants("kitty", "kitty") {
        let p = base.join("kitty").join("kitty.conf");
        ensure_line(&p, "cls/themes/kitty.conf", "globinclude ../cls/themes/kitty.conf")?;
        linked.push(p);
    }
    if wants("foot", "foot") {
        let p = base.join("foot").join("foot.ini");
        ensure_line(&p, "cls/themes/foot.ini", "include=~/.config/cls/themes/foot.ini")?;
        linked.push(p);
    }
    if wants("fastfetch", "fastfetch") {
        let ff_dir = base.join("fastfetch");
        std::fs::create_dir_all(&ff_dir).map_err(|e| format!("creating {}: {e}", ff_dir.display()))?;
        let dest = ff_dir.join("config.jsonc");
        let target = cls_config::config_dir().join("themes").join("fastfetch.jsonc");
        let already = std::fs::read_link(&dest).ok().is_some_and(|cur| cur == target);
        if !already {
            if dest.symlink_metadata().is_ok() {
                if !dest.is_symlink() {
                    let backup = ff_dir.join("config.jsonc.bak");
                    if !backup.exists() {
                        let _ = std::fs::rename(&dest, &backup);
                    } else {
                        let _ = std::fs::remove_file(&dest);
                    }
                } else {
                    let _ = std::fs::remove_file(&dest);
                }
            }
            std::os::unix::fs::symlink(&target, &dest)
                .map_err(|e| format!("linking {}: {e}", dest.display()))?;
        }
        linked.push(dest);
    }

    if wants("btop", "btop") {
        let btop_dir = base.join("btop");
        let btop_themes_dir = btop_dir.join("themes");
        std::fs::create_dir_all(&btop_themes_dir)
            .map_err(|e| format!("creating {}: {e}", btop_themes_dir.display()))?;
        let dest = btop_themes_dir.join("cls.theme");
        let target = cls_config::config_dir().join("themes").join("btop.theme");
        let already = std::fs::read_link(&dest).ok().is_some_and(|cur| cur == target);
        if !already {
            if dest.symlink_metadata().is_ok() {
                let _ = std::fs::remove_file(&dest);
            }
            std::os::unix::fs::symlink(&target, &dest)
                .map_err(|e| format!("linking {}: {e}", dest.display()))?;
        }
        let conf = btop_dir.join("btop.conf");
        set_btop_color_theme(&conf, &dest)?;
        let _ = Command::new("pkill").args(["-USR2", "-x", "btop"]).status();
        linked.push(dest);
        linked.push(conf);
    }

    Ok(linked)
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

        let opaque = AppSurfaceLook::default();
        let css4 = gtk_colors_css(&dark, opaque);
        assert!(css4.contains("--accent-bg-color: #a8c8ff;"));
        assert!(css4.contains("@define-color accent_bg_color #a8c8ff;"));
        assert!(css4.contains("@define-color window_bg_color #111318;"));
        assert!(!css4.contains("backdrop-filter"), "opaque windows must not draw blur");

        let glass = AppSurfaceLook { opacity: 0.7, blur: true, force_gtk_blur: true };
        let css4_glass = gtk_colors_css(&dark, glass);
        assert!(css4_glass.contains("--window-bg-color: alpha(#111318, 0.70);"));
        assert!(css4_glass.contains("backdrop-filter: blur(12px);"));

        let css3 = gtk3_colors_css(&dark, opaque);
        assert!(css3.contains("@define-color theme_bg_color #111318;"));
        assert!(css3.contains("@define-color theme_selected_bg_color #a8c8ff;"));

        let ghostty = ghostty_theme_conf(&dark, glass);
        assert!(ghostty.contains("background = #111318"));
        assert!(ghostty.contains("background-opacity = 0.70"));
        assert!(ghostty.contains("background-blur = true"));

        let kitty = kitty_theme_conf(&dark, glass);
        assert!(kitty.contains("background #111318"));
        assert!(kitty.contains("background_opacity 0.70"));
        assert!(kitty.contains("background_blur 1"));

        let foot = foot_theme_ini(&dark, glass);
        assert!(foot.contains("background=111318"));
        assert!(foot.contains("alpha=0.70"));

        let hyprlock = hyprlock_theme_conf(&dark);
        assert!(hyprlock.contains("$cls_primary = rgb(a8c8ff)"));

        let ff = fastfetch_theme_jsonc(&dark, Path::new("/tmp/cls-logo.txt"));
        let parsed: serde_json::Value = serde_json::from_str(&ff).expect("valid fastfetch json");
        assert_eq!(parsed["display"]["color"]["keys"], "38;2;168;200;255");
        assert_eq!(parsed["logo"]["source"], "/tmp/cls-logo.txt");
        assert_eq!(parsed["logo"]["padding"]["top"], 4);
        assert!(!FASTFETCH_LOGO.contains("Coasting"));
        assert!(!FASTFETCH_LOGO.contains("───"));

        let btop_glass = btop_theme(&dark, glass);
        assert!(btop_glass.contains("theme[main_bg]=\"\""));
        assert!(btop_glass.contains("theme[main_fg]=\"#e1e2e9\""));
        assert!(btop_glass.contains("theme[selected_bg]=\"#a8c8ff\""));
        assert!(btop_glass.contains("theme[temp_end]=\"#ffb4ab\""));

        let btop_opaque = btop_theme(&dark, opaque);
        assert!(btop_opaque.contains("theme[main_bg]=\"#111318\""));
    }

    #[test]
    fn set_btop_color_theme_updates_in_place() {
        let dir = std::env::temp_dir().join(format!("cls-btop-conf-test-{}", std::process::id()));
        let conf = dir.join("btop.conf");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&conf, "# comment\ncolor_theme = \"Default\"\ntruecolor = true\n").unwrap();
        let theme = Path::new("/home/test/.config/btop/themes/cls.theme");
        assert!(set_btop_color_theme(&conf, theme).unwrap());
        let first = std::fs::read_to_string(&conf).unwrap();
        assert!(first.contains("color_theme = \"/home/test/.config/btop/themes/cls.theme\""));
        assert!(first.contains("truecolor = true"));
        assert!(!set_btop_color_theme(&conf, theme).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_line_is_idempotent() {
        let dir = std::env::temp_dir().join(format!("cls-theme-link-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("gtk.css");
        assert!(ensure_line(&file, "cls-colors.css", r#"@import "cls-colors.css";"#).unwrap());
        assert!(!ensure_line(&file, "cls-colors.css", r#"@import "cls-colors.css";"#).unwrap());
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, "@import \"cls-colors.css\";\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
