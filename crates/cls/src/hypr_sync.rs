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
    static PENDING: RefCell<Option<(glib::SourceId, Config, Option<Box<dyn FnOnce()>>)>> = const { RefCell::new(None) };
}

/// Sync shortly, after edits stop coming in.
pub fn schedule(config: &Config) {
    schedule_with_after(config, None);
}

/// Sync shortly, then run `after` once `sync_now` completes (e.g. to re-apply live mode overrides).
pub fn schedule_with_after(config: &Config, after: Option<Box<dyn FnOnce()>>) {
    PENDING.with(|p| {
        let mut p = p.borrow_mut();
        if let Some((id, _, _)) = p.take() {
            id.remove();
        }
        let id = glib::timeout_add_local_once(SETTLE, || {
            if let Some((_, config, after)) = PENDING.with(|p| p.borrow_mut().take()) {
                sync_now(&config);
                if let Some(cb) = after {
                    cb();
                }
            }
        });
        *p = Some((id, config.clone(), after));
    });
}

/// Write cls.lua if it changed, and reload a running Hyprland that loads it.
/// Dynamic Matugen border colours live in `~/.local/state/cls/matugen-borders.lua` and are
/// applied live via `eval`, so wallpaper rotation never modifies `cls.lua` or triggers
/// Hyprland's "Config reloaded" banner.
pub fn sync_now(config: &Config) {
    let borders = cls_hypr::lua::current_border_colors_lua(config);
    if !borders.is_empty() {
        let state_path = cls_config::state_dir().join("matugen-borders.lua");
        let changed = std::fs::read_to_string(&state_path).ok().as_deref() != Some(borders.as_str());
        let _ = write(&state_path, &borders);
        if changed {
            let _ = cls_hypr::eval(&borders);
        }
    }

    let lua = cls_hypr::lua::generate(config, &crate::cls_command(config));
    let path = cls_config::hypr_dir().join("cls.lua");
    if std::fs::read_to_string(&path).is_ok_and(|old| old == lua) {
        return;
    }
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
