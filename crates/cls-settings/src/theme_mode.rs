//! Dark/light theme detection and live `adw::StyleManager` synchronization for `cls-settings`.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use cls_config::{Config, ThemeColors, ThemeMode, default_bundled_wallpaper, expand_home};
use gtk4::{gdk_pixbuf::Pixbuf, gio, glib};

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
    match inner.get::<u32>()? {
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

pub fn active_wallpaper_path(config: &Config) -> Option<PathBuf> {
    let raw = if !config.wallpaper.default.trim().is_empty() {
        Some(config.wallpaper.default.as_str())
    } else {
        config.wallpaper.monitors.values().find(|p| !p.trim().is_empty()).map(String::as_str)
    };
    if let Some(raw) = raw {
        let p = expand_home(raw);
        if p.exists() {
            return Some(p);
        }
    }
    default_bundled_wallpaper()
}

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

pub fn resolve_is_dark(config: &Config) -> bool {
    match config.theme.mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => detect_system_is_dark(),
        ThemeMode::Auto => {
            let wall = active_wallpaper_path(config);
            if config.matugen.enabled
                && let Some(cached) = ThemeColors::load_cached()
                && wall.as_ref().is_some_and(|w| w.to_string_lossy() == cached.image)
            {
                return cached.is_dark;
            }
            wall.as_deref()
                .and_then(wallpaper_is_dark)
                .unwrap_or_else(detect_system_is_dark)
        }
    }
}

pub fn mode_status_label(config: &Config) -> String {
    let dark = resolve_is_dark(config);
    let pol = if dark { "Dark" } else { "Light" };
    match config.theme.mode {
        ThemeMode::System => format!("System · {pol}"),
        ThemeMode::Auto => {
            let name = active_wallpaper_path(config)
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "wallpaper".into());
            format!("Auto · {pol} (from {name})")
        }
        ThemeMode::Dark => "Always Dark".into(),
        ThemeMode::Light => "Always Light".into(),
    }
}

/// Dark or light like the shell, in the shell's colours (see look.rs).
pub fn apply_theme(config: &Config) {
    let dark = resolve_is_dark(config);
    adw::StyleManager::default().set_color_scheme(if dark {
        adw::ColorScheme::ForceDark
    } else {
        adw::ColorScheme::ForceLight
    });
    crate::look::apply(config, dark);
}

pub struct ThemeWatcher {
    _portal_conn: Option<gio::DBusConnection>,
    _portal_sub: Option<gio::SignalSubscription>,
    _gsettings: Option<gio::Settings>,
    _matugen_monitor: Option<gio::FileMonitor>,
}

pub fn watch_theme_sources(on_change: impl Fn() + 'static) -> ThemeWatcher {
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

    let matugen_monitor = gio::File::for_path(cls_config::matugen_cache_path())
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .ok()
        .map(|m| {
            let cb2 = cb.clone();
            m.connect_changed(move |_, _, _, _| cb2());
            m
        });

    ThemeWatcher {
        _portal_conn: portal_conn,
        _portal_sub: portal_sub,
        _gsettings: gsettings,
        _matugen_monitor: matugen_monitor,
    }
}
