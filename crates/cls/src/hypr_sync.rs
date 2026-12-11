//! Keeps `cls.lua` in step with config.toml. Whenever the file would come out different,
//! the shell writes it and reloads Hyprland, so keybinds, blur, window rules, input and
//! window-look settings apply as soon as they're changed, with no Apply button.

use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

use cls_config::Config;
use gtk4::glib;

/// Let a burst of edits (a spin button held down, typing in a field) end in one reload.
const SETTLE: Duration = Duration::from_millis(400);

thread_local! {
    static PENDING: RefCell<Option<(glib::SourceId, Config)>> = const { RefCell::new(None) };
}

/// Sync shortly, after edits stop coming in.
pub fn schedule(config: &Config) {
    PENDING.with(|p| {
        let mut p = p.borrow_mut();
        if let Some((id, _)) = p.take() {
            id.remove();
        }
        let id = glib::timeout_add_local_once(SETTLE, || {
            if let Some((_, config)) = PENDING.with(|p| p.borrow_mut().take()) {
                sync_now(&config);
            }
        });
        *p = Some((id, config.clone()));
    });
}

/// Write cls.lua if it changed, and update a running Hyprland that loads it.
/// When only the dynamic Matugen border colours changed (e.g. automatic wallpaper rotation),
/// apply them live via `repl` instead of `reload` so Hyprland doesn't pop up its
/// "Config reloaded" banner on every wallpaper switch.
pub fn sync_now(config: &Config) {
    let lua = cls_hypr::lua::generate(config, &crate::cls_command(config));
    let path = cls_config::hypr_dir().join("cls.lua");
    let old = std::fs::read_to_string(&path).ok();
    if old.as_deref() == Some(lua.as_str()) {
        return;
    }
    let only_borders_changed = old.as_deref().is_some_and(|prev| {
        cls_hypr::lua::strip_border_colors(prev) == cls_hypr::lua::strip_border_colors(&lua)
    });
    if let Err(e) = write(&path, &lua) {
        eprintln!("cls: cannot write {}: {e}", path.display());
        return;
    }
    // A Hyprland that doesn't load cls.lua has nothing to pick up.
    let loaded = cls_hypr::request("repl return _G.cls ~= nil").is_ok_and(|r| r.trim() == "true");
    if !loaded {
        eprintln!("cls: wrote {} (Hyprland doesn't load it yet)", path.display());
        return;
    }
    if only_borders_changed {
        let borders = cls_hypr::lua::current_border_colors_lua(config);
        if !borders.is_empty() {
            // Single-line Lua for Hyprland's line-oriented `repl` IPC command.
            let inline = borders
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with("--"))
                .collect::<Vec<_>>()
                .join(" ");
            if cls_hypr::request(&format!("repl {inline}")).is_ok() {
                return;
            }
        }
    }
    match cls_hypr::request("reload") {
        Ok(_) => eprintln!("cls: cls.lua changed, Hyprland reloaded"),
        Err(e) => eprintln!("cls: cls.lua changed, but Hyprland did not reload: {e}"),
    }
}

/// Replace the file in one step, so Hyprland never reads half of it.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("lua.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}
