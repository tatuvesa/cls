//! System dark/light theme detection, wallpaper luminance fallback, and static theme adaptation.

use std::path::Path;
use std::rc::Rc;

use cls_config::{Config, Theme, ThemeMode};
use gtk4::{gdk_pixbuf::Pixbuf, gio, glib};
use gtk4::prelude::*;

/// Detect whether the desktop environment prefers dark mode.
/// Checks:
/// 1. `org.freedesktop.portal.Settings.Read("org.freedesktop.appearance", "color-scheme")`
/// 2. `org.gnome.desktop.interface` `color-scheme` via `gio::Settings`
/// 3. `GTK_THEME` (`:dark`) and `$XDG_CONFIG_HOME/gtk-4.0/settings.ini` (`gtk-application-prefer-dark-theme`)
/// 4. Fallback `true` (dark)
pub fn detect_system_is_dark() -> bool {
    if let Some(dark) = portal_color_scheme() {
        return dark;
    }
    if let Some(dark) = gsettings_color_scheme() {
        return dark;
    }
    if let Ok(theme) = std::env::var("GTK_THEME")
        && theme.to_ascii_lowercase().contains(":dark")
    {
        return true;
    }
    if let Some(dark) = gtk_ini_prefer_dark() {
        return dark;
    }
    true
}

fn portal_color_scheme() -> Option<bool> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = conn
        .call_sync(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "Read",
            Some(&("org.freedesktop.appearance", "color-scheme").to_variant()),
            Some(glib::VariantTy::new("(v)").ok()?),
            gio::DBusCallFlags::NO_AUTO_START,
            400,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let (inner,) = reply.get::<(glib::Variant,)>()?;
    let code = inner.get::<u32>()?;
    match code {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

fn gsettings_color_scheme() -> Option<bool> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup("org.gnome.desktop.interface", true)?;
    if !schema.has_key("color-scheme") {
        return None;
    }
    let settings = gio::Settings::new("org.gnome.desktop.interface");
    match settings.string("color-scheme").as_str() {
        "prefer-dark" => Some(true),
        "prefer-light" => Some(false),
        _ => None,
    }
}

fn gtk_ini_prefer_dark() -> Option<bool> {
    let path = glib::user_config_dir().join("gtk-4.0").join("settings.ini");
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(val) = line.strip_prefix("gtk-application-prefer-dark-theme") {
            let val = val.trim_start_matches([' ', '=']).trim();
            return match val {
                "1" | "true" | "True" => Some(true),
                "0" | "false" | "False" => Some(false),
                _ => None,
            };
        }
    }
    None
}

/// Estimate whether `path` is a dark wallpaper using mean perceptual luminance on a 64×64 downscale.
pub fn wallpaper_is_dark(path: &Path) -> Option<bool> {
    let pixbuf = Pixbuf::from_file_at_scale(path, 64, 64, true).ok()?;
    let pixels = pixbuf.read_pixel_bytes();
    let bytes = pixels.as_ref();
    let channels = pixbuf.n_channels() as usize;
    let w = pixbuf.width() as usize;
    let h = pixbuf.height() as usize;
    let stride = pixbuf.rowstride() as usize;
    if channels < 3 || w == 0 || h == 0 {
        return None;
    }
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for y in 0..h {
        let row = y * stride;
        for x in 0..w {
            let idx = row + x * channels;
            if idx + 2 >= bytes.len() {
                break;
            }
            let r = f64::from(bytes[idx]) / 255.0;
            let g = f64::from(bytes[idx + 1]) / 255.0;
            let b = f64::from(bytes[idx + 2]) / 255.0;
            sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count += 1;
        }
    }
    (count > 0).then(|| (sum / count as f64) < 0.52)
}

/// Parse `#rrggbb` into perceptual luminance `0.0..=1.0`.
pub fn hex_luminance(hex: &str) -> Option<f64> {
    let h = hex.trim().strip_prefix('#')?;
    if h.len() < 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as f64 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as f64 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as f64 / 255.0;
    Some(0.2126 * r + 0.7152 * g + 0.0722 * b)
}

/// Resolve whether the shell should be dark or light for `config` (when Matugen cache isn't overriding).
pub fn resolve_want_dark(config: &Config, wallpaper_path: Option<&Path>) -> bool {
    match config.theme.mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => detect_system_is_dark(),
        ThemeMode::Auto => wallpaper_path.and_then(wallpaper_is_dark).unwrap_or_else(detect_system_is_dark),
    }
}

/// When Matugen is disabled, adapt static theme surface/text/outline colours if the configured
/// palette polarity (`surface` luminance) differs from `want_dark`.
pub fn adapt_static_theme(theme: &mut Theme, want_dark: bool) {
    let current_dark = hex_luminance(&theme.surface).map(|l| l < 0.5).unwrap_or(true);
    if current_dark == want_dark {
        return;
    }
    if want_dark {
        theme.surface = "#12131a".into();
        theme.on_surface = "#e4e2ec".into();
        theme.muted = "#8f8d9c".into();
        theme.outline = "#ffffff".into();
        if hex_luminance(&theme.primary).is_some_and(|l| l < 0.35) {
            theme.primary = "#a6c8ff".into();
            theme.on_primary = "#0b1d33".into();
        }
    } else {
        theme.surface = "#f7f5fb".into();
        theme.on_surface = "#1b1b21".into();
        theme.muted = "#6d6a78".into();
        theme.outline = "#1b1b21".into();
        if hex_luminance(&theme.primary).is_some_and(|l| l > 0.65) {
            theme.primary = "#3d5ba9".into();
            theme.on_primary = "#ffffff".into();
        }
    }
}

/// Opt-in sync to `org.gnome.desktop.interface color-scheme` (only called when `sync_gtk_color_scheme = true`).
pub fn sync_gsettings_color_scheme(is_dark: bool) {
    let Some(source) = gio::SettingsSchemaSource::default() else { return };
    let Some(schema) = source.lookup("org.gnome.desktop.interface", true) else { return };
    if !schema.has_key("color-scheme") {
        return;
    }
    let settings = gio::Settings::new("org.gnome.desktop.interface");
    let wanted = if is_dark { "prefer-dark" } else { "prefer-light" };
    if settings.string("color-scheme").as_str() != wanted {
        let _ = settings.set_string("color-scheme", wanted);
    }
}

pub struct SystemThemeWatcher {
    _portal_conn: Option<gio::DBusConnection>,
    _portal_sub: Option<gio::SignalSubscription>,
    _gsettings: Option<gio::Settings>,
}

/// Watch portal `SettingChanged` and `gsettings color-scheme` for live system theme updates.
pub fn watch_system_theme(on_change: impl Fn() + 'static) -> SystemThemeWatcher {
    let cb: Rc<dyn Fn()> = Rc::new(on_change);
    let mut portal_conn = None;
    let mut portal_sub = None;
    if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let cb2 = cb.clone();
        let sub = conn.subscribe_to_signal(
            Some("org.freedesktop.portal.Desktop"),
            Some("org.freedesktop.portal.Settings"),
            Some("SettingChanged"),
            Some("/org/freedesktop/portal/desktop"),
            Some("org.freedesktop.appearance"),
            gio::DBusSignalFlags::NONE,
            move |sig| {
                let key = sig.parameters.child_value(1).get::<String>().unwrap_or_default();
                if key == "color-scheme" {
                    cb2();
                }
            },
        );
        portal_conn = Some(conn);
        portal_sub = Some(sub);
    }

    let gsettings = gio::SettingsSchemaSource::default()
        .and_then(|s| s.lookup("org.gnome.desktop.interface", true))
        .filter(|s| s.has_key("color-scheme"))
        .map(|_| {
            let s = gio::Settings::new("org.gnome.desktop.interface");
            let cb2 = cb.clone();
            s.connect_changed(Some("color-scheme"), move |_, _| cb2());
            s
        });

    SystemThemeWatcher { _portal_conn: portal_conn, _portal_sub: portal_sub, _gsettings: gsettings }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_luminance_and_static_adaptation() {
        assert!(hex_luminance("#12131a").unwrap() < 0.1);
        assert!(hex_luminance("#f7f5fb").unwrap() > 0.9);
        let mut theme = Theme::default();
        adapt_static_theme(&mut theme, false);
        assert!(hex_luminance(&theme.surface).unwrap() > 0.8);
        adapt_static_theme(&mut theme, true);
        assert!(hex_luminance(&theme.surface).unwrap() < 0.2);
    }
}
