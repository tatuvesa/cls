//! `cls greeter` subcommands: sync your active CLS theme/wallpaper to `/var/cache/cls-greeter`,
//! preview `cls-greeter`, or print the `greetd` + Hyprland config files.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use cls_config::{Config, ThemeColors};

pub const CACHE_DIR: &str = "/var/cache/cls-greeter";

pub const GREETD_CONFIG_TOML: &str = r#"[terminal]
vt = 1

[default_session]
command = "sh -c 'printf \"\\033[2J\\033[H\\033[?25l\"; if command -v start-hyprland >/dev/null 2>&1; then exec start-hyprland -- -c /etc/cls/greeter-hyprland.lua >/dev/null 2>&1; else exec Hyprland -c /etc/cls/greeter-hyprland.lua >/dev/null 2>&1; fi'"
user = "greeter"
"#;

pub const GREETER_HYPRLAND_LUA: &str = r#"-- Minimal Hyprland config for cls-greeter (launched by greetd).
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })

hl.config({
	general = {
		gaps_in = 0,
		gaps_out = 0,
		border_size = 0,
	},
	decoration = {
		blur = {
			enabled = true,
			ignore_opacity = true,
			popups = true,
			size = 10,
			passes = 3,
			vibrancy = 0.2,
		},
	},
	animations = {
		enabled = false,
	},
	misc = {
		disable_hyprland_logo = true,
		disable_splash_rendering = true,
		force_default_wallpaper = 0,
	},
	ecosystem = {
		no_update_news = true,
		no_donation_nag = true,
	},
})

hl.layer_rule({
	name = "cls-greeter-blur",
	match = { namespace = "^cls-greeter$" },
	blur = true,
	ignore_alpha = 0.2,
})

hl.on("hyprland.start", function()
	hl.exec_cmd("PATH=/usr/local/bin:/usr/bin:$PATH GSK_RENDERER=cairo GTK_A11Y=none GIO_USE_VFS=local GTK_USE_PORTAL=0 cls-greeter >/dev/null 2>&1; hyprctl dispatch 'hl.dsp.exit()' >/dev/null 2>&1")
end)
"#;

pub fn print_config() {
    println!("# /etc/greetd/config.toml");
    print!("{GREETD_CONFIG_TOML}");
    println!("\n# /etc/cls/greeter-hyprland.lua");
    print!("{GREETER_HYPRLAND_LUA}");
}

/// Sync the user's current CLS palette, typography, wallpaper and optional `~/.face` avatar
/// into `target_dir` (normally `/var/cache/cls-greeter`) with `0644` permissions so the
/// `greeter` user can read them without access to `$HOME`.
pub fn sync(config: &Config, target_dir: &Path) -> Result<()> {
    fs::create_dir_all(target_dir).with_context(|| {
        format!(
            "creating {} (run with `sudo -E cls greeter sync` or grant write permission)",
            target_dir.display()
        )
    })?;

    let mut t = config.theme.clone();
    if config.matugen.enabled {
        if let Some(cached) = ThemeColors::load_cached() {
            t.use_colors(&cached);
        }
    }
    if !t.colors.greeter_bg.trim().is_empty() {
        t.surface = t.colors.greeter_bg.trim().to_owned();
    }
    if !t.colors.greeter_fg.trim().is_empty() {
        t.on_surface = t.colors.greeter_fg.trim().to_owned();
    }
    if !t.colors.greeter_accent.trim().is_empty() {
        t.primary = t.colors.greeter_accent.trim().to_owned();
    }

    // Resolve and copy wallpaper if available.
    let src_wp = resolve_wallpaper(config);
    let mut synced_wp = String::new();
    if let Some(src) = src_wp {
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("img");
        // Remove stale wallpapers with other extensions.
        if let Ok(entries) = fs::read_dir(target_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("wallpaper.") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        let dst = target_dir.join(format!("wallpaper.{ext}"));
        fs::copy(&src, &dst)
            .with_context(|| format!("copying wallpaper {} to {}", src.display(), dst.display()))?;
        let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o644));
        synced_wp = dst.to_string_lossy().into_owned();
    }

    // Copy ~/.face avatar if present.
    if let (Some(home), Some(user)) = (std::env::var_os("HOME"), current_username()) {
        let face = PathBuf::from(home).join(".face");
        if face.is_file() {
            let avatars = target_dir.join("avatars");
            if fs::create_dir_all(&avatars).is_ok() {
                let dst = avatars.join(user);
                if fs::copy(&face, &dst).is_ok() {
                    let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o644));
                }
            }
        }
    }

    let (radius, pill_radius, avatar_radius) = config.greeter.effective_radii(&t);
    let mut doc = toml::map::Map::new();
    doc.insert("font_family".into(), t.font_family.into());
    doc.insert("mono_font_family".into(), t.mono_font_family.into());
    doc.insert("font_size".into(), f64::from(t.font_size * t.font_scale.clamp(0.75, 1.5)).into());
    doc.insert("surface".into(), t.surface.into());
    doc.insert("on_surface".into(), t.on_surface.into());
    doc.insert("muted".into(), t.muted.into());
    doc.insert("primary".into(), t.primary.into());
    doc.insert("on_primary".into(), t.on_primary.into());
    doc.insert("urgent".into(), t.urgent.into());
    doc.insert("outline".into(), t.outline.into());
    doc.insert("panel_opacity".into(), f64::from(t.panel_opacity.clamp(0.35, 0.96)).into());
    doc.insert("radius".into(), i64::from(radius).into());
    doc.insert("pill_radius".into(), i64::from(pill_radius).into());
    doc.insert("avatar_radius".into(), i64::from(avatar_radius).into());
    doc.insert("border_width".into(), i64::from(t.border_width.min(3)).into());
    doc.insert("border_opacity".into(), f64::from(t.border_opacity.clamp(0.0, 1.0)).into());
    doc.insert("shadow".into(), t.shadow.into());
    doc.insert("icon_theme".into(), t.icon_theme.into());
    doc.insert("wallpaper".into(), synced_wp.clone().into());
    doc.insert("clock_format".into(), "%H:%M".into());
    doc.insert("date_format".into(), "%A, %d %B".into());

    let toml_text = toml::to_string_pretty(&toml::Value::Table(doc)).context("serializing greeter theme")?;
    let theme_path = target_dir.join("theme.toml");
    let tmp = theme_path.with_extension("toml.tmp");
    fs::write(&tmp, toml_text).with_context(|| {
        format!(
            "writing {} (run with `sudo -E cls greeter sync` if permission is denied)",
            theme_path.display()
        )
    })?;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644));
    fs::rename(&tmp, &theme_path)
        .with_context(|| format!("moving greeter theme into {}", theme_path.display()))?;

    println!("synced greeter theme to {}", theme_path.display());
    if !synced_wp.is_empty() {
        println!("synced greeter wallpaper to {synced_wp}");
    }
    Ok(())
}

pub fn run_subcommand(args: &[&str], config: &Config, sibling_greeter: Option<PathBuf>) -> Result<()> {
    match args {
        ["sync"] => sync(config, Path::new(CACHE_DIR)),
        ["sync", dir] => sync(config, Path::new(dir)),
        ["config"] => {
            print_config();
            Ok(())
        }
        ["preview"] => {
            let bin = sibling_greeter
                .filter(|p| p.exists())
                .or_else(|| {
                    let usr = PathBuf::from("/usr/local/bin/cls-greeter");
                    usr.exists().then_some(usr)
                })
                .unwrap_or_else(|| PathBuf::from("cls-greeter"));
            let status = std::process::Command::new(&bin)
                .arg("--preview")
                .status()
                .with_context(|| format!("launching {} --preview", bin.display()))?;
            if status.success() {
                Ok(())
            } else {
                bail!("{} exited with {status}", bin.display())
            }
        }
        _ => bail!("usage: cls greeter sync [DIR] | preview | config"),
    }
}

fn resolve_wallpaper(config: &Config) -> Option<PathBuf> {
    let candidates = std::iter::once(config.wallpaper.default.as_str())
        .chain(config.wallpaper.monitors.values().map(String::as_str));
    for raw in candidates {
        if raw.trim().is_empty() {
            continue;
        }
        let path = cls_config::expand_home(raw);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn current_username() -> Option<String> {
    std::env::var("SUDO_USER")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("USER").ok().filter(|s| !s.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_writes_theme_toml() {
        let dir = std::env::temp_dir().join(format!("cls-greeter-sync-test-{}", std::process::id()));
        let mut cfg = Config::default();
        cfg.wallpaper.default.clear();
        sync(&cfg, &dir).unwrap();
        let text = fs::read_to_string(dir.join("theme.toml")).unwrap();
        assert!(text.contains("surface = "));
        assert!(text.contains("primary = "));
        let _ = fs::remove_dir_all(dir);
    }
}
