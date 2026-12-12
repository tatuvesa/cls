//! Runtime Low Power and Gaming mode controller.
//!
//! Switching into a mode dynamically overrides Hyprland shaders/blur/animations/gaps/tearing
//! via `cls_hypr::eval` (zero Hyprland reload banner), hides/unloads the wallpaper, flattens
//! CLS/app opacity & animations, switches the power profile, and optionally enables DND and
//! idle inhibition. Leaving the mode restores every single setting back to the exact prior
//! baseline without mutating `config.toml`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use cls_config::{Config, ModeProfile, SystemMode, WallpaperBackend, active_mode_state_path};

use crate::notifications::Notifications;
use crate::osd::Osd;
use crate::services::{Listeners, battery, power};

pub struct ModeManager {
    active: Cell<SystemMode>,
    listeners: Listeners<SystemMode>,
    saved_power_profile: RefCell<Option<String>>,
    saved_dnd: Cell<Option<bool>>,
    saved_inhibited: Cell<Option<bool>>,
    auto_low_power_active: Cell<bool>,
    was_below_threshold: Cell<bool>,
}

impl ModeManager {
    pub fn new() -> Rc<Self> {
        write_mode_state(SystemMode::Normal);
        Rc::new(Self {
            active: Cell::new(SystemMode::Normal),
            listeners: Listeners::default(),
            saved_power_profile: RefCell::new(None),
            saved_dnd: Cell::new(None),
            saved_inhibited: Cell::new(None),
            auto_low_power_active: Cell::new(false),
            was_below_threshold: Cell::new(false),
        })
    }

    pub fn active(&self) -> SystemMode {
        self.active.get()
    }

    pub fn subscribe(&self, f: impl Fn(&SystemMode) -> bool + 'static) {
        let cur = self.active.get();
        self.listeners.add(&cur, f);
    }

    /// Watch battery level for optional automatic Low Power mode on low battery.
    pub fn watch_battery(
        self: &Rc<Self>,
        get_config: impl Fn() -> Config + 'static,
        on_auto_mode: impl Fn(SystemMode) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        battery::get().subscribe(move |b| {
            let Some(mgr) = weak.upgrade() else { return false };
            if !b.present {
                return true;
            }
            let cfg = get_config();
            if !cfg.modes.auto_low_power_on_battery {
                mgr.was_below_threshold.set(false);
                mgr.auto_low_power_active.set(false);
                return true;
            }
            let threshold = cfg.modes.auto_low_power_percent.clamp(1, 99) as f64;
            let discharging = b.charge == battery::Charge::Discharging;
            if discharging && b.percent <= threshold {
                if !mgr.was_below_threshold.replace(true) && mgr.active.get() == SystemMode::Normal {
                    mgr.auto_low_power_active.set(true);
                    on_auto_mode(SystemMode::LowPower);
                }
            } else {
                mgr.was_below_threshold.set(false);
                if !discharging
                    && mgr.auto_low_power_active.replace(false)
                    && mgr.active.get() == SystemMode::LowPower
                {
                    on_auto_mode(SystemMode::Normal);
                }
            }
            true
        });
    }

    /// Produce the effective runtime `Config` with the active mode's visual/wallpaper overrides
    /// applied on top of `config`, without modifying `config.toml`.
    pub fn effective_config(&self, config: &Config) -> Config {
        let mode = self.active.get();
        let Some(profile) = config.modes.profile(mode) else {
            return config.clone();
        };
        apply_profile_to_config(config, profile)
    }

    /// Switch to `target` mode, updating power profile, DND, keep-awake, and Hyprland live
    /// options. Returns `true` if the active mode changed.
    pub fn set_mode(
        &self,
        target: SystemMode,
        config: &Config,
        notifications: &Notifications,
        osd: &Rc<Osd>,
        show_osd: bool,
    ) -> bool {
        let prev = self.active.get();
        if prev == target {
            if show_osd && config.modes.show_osd {
                show_mode_osd(osd, target);
            }
            return false;
        }

        // Manual mode switch clears the auto-battery flag unless set right before by watch_battery.
        if target != SystemMode::LowPower {
            self.auto_low_power_active.set(false);
        }

        // Capture pre-mode baseline only when leaving Normal so switching LowPower <-> Gaming
        // preserves the user's true Normal settings.
        if prev == SystemMode::Normal {
            let pstate = power::get().current();
            if pstate.available && !pstate.active_profile.is_empty() {
                *self.saved_power_profile.borrow_mut() = Some(pstate.active_profile);
            }
            self.saved_dnd.set(Some(notifications.dnd()));
            self.saved_inhibited.set(Some(pstate.inhibited));
        }

        self.active.set(target);
        write_mode_state(target);

        match config.modes.profile(target) {
            Some(profile) => {
                self.apply_profile_side_effects(profile, config, notifications);
                apply_hyprland_profile(profile);
            }
            None => {
                self.restore_side_effects(config, notifications);
                restore_hyprland();
            }
        }

        if show_osd && config.modes.show_osd {
            show_mode_osd(osd, target);
        }
        self.listeners.emit(&target);
        true
    }

    /// Re-apply the active mode's live Hyprland and service overrides (e.g. after the user edits
    /// `[modes]` in Settings or after Hyprland reloads `cls.lua`).
    pub fn reapply(&self, config: &Config, notifications: &Notifications) {
        let mode = self.active.get();
        if let Some(profile) = config.modes.profile(mode) {
            self.apply_profile_side_effects(profile, config, notifications);
            apply_hyprland_profile(profile);
        }
    }

    /// Restore Hyprland and side effects cleanly on shell shutdown.
    pub fn restore_on_shutdown(&self, config: &Config, notifications: &Notifications) {
        if self.active.get() != SystemMode::Normal {
            self.active.set(SystemMode::Normal);
            self.restore_side_effects(config, notifications);
            restore_hyprland();
        }
        write_mode_state(SystemMode::Normal);
    }

    fn apply_profile_side_effects(
        &self,
        profile: &ModeProfile,
        config: &Config,
        notifications: &Notifications,
    ) {
        let psvc = power::get();
        if !profile.power_profile.is_empty() {
            psvc.set_profile(&profile.power_profile);
        } else if config.modes.restore_power_profile
            && let Some(saved) = self.saved_power_profile.borrow().as_deref()
        {
            psvc.set_profile(saved);
        }

        if profile.do_not_disturb {
            notifications.set_dnd(true);
        } else if let Some(saved) = self.saved_dnd.get() {
            notifications.set_dnd(saved);
        }

        if profile.keep_awake {
            psvc.set_inhibited(true);
        } else if let Some(saved) = self.saved_inhibited.get() {
            psvc.set_inhibited(saved);
        }
    }

    fn restore_side_effects(&self, config: &Config, notifications: &Notifications) {
        let psvc = power::get();
        if let Some(saved) = self.saved_power_profile.borrow_mut().take()
            && config.modes.restore_power_profile
        {
            psvc.set_profile(&saved);
        }
        if let Some(saved) = self.saved_dnd.take() {
            notifications.set_dnd(saved);
        }
        if let Some(saved) = self.saved_inhibited.take() {
            psvc.set_inhibited(saved);
        }
    }
}

pub fn apply_profile_to_config(config: &Config, profile: &ModeProfile) -> Config {
    let mut out = config.clone();
    if profile.disable_wallpaper {
        out.wallpaper.backend = WallpaperBackend::None;
    }
    if profile.disable_animations {
        out.theme.reduce_motion = true;
    }
    if profile.disable_blur_and_shaders {
        out.hyprland.blur = false;
        out.hyprland.window_opacity = 1.0;
        out.hyprland.active_opacity = 1.0;
        out.hyprland.inactive_opacity = 1.0;
        out.hyprland.affect_text_opacity = false;
        for bar in &mut out.bars {
            bar.opacity = 1.0;
        }
        for dock in &mut out.docks {
            dock.opacity = 1.0;
        }
        out.launcher.opacity = 1.0;
        out.switcher.opacity = 1.0;
        out.overview.opacity = 1.0;
        out.notifications.opacity = 1.0;
        out.osd.opacity = 1.0;
        out.power_menu.opacity = 1.0;
    }
    if profile.disable_gaps_and_rounding {
        out.theme.radius = 0;
    }
    out
}

fn show_mode_osd(osd: &Rc<Osd>, mode: SystemMode) {
    match mode {
        SystemMode::Normal => osd.show_status(mode.icon_name(), "Mode", "Normal"),
        SystemMode::LowPower => osd.show_status(mode.icon_name(), "Low power mode", "On"),
        SystemMode::Gaming => osd.show_status(mode.icon_name(), "Gaming mode", "On"),
    }
}

fn write_mode_state(mode: SystemMode) {
    let path = active_mode_state_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, format!("{}\n", mode.as_str()));
}

/// Lua snippet that captures the current Hyprland baseline (once), restores from it,
/// and applies `profile`'s live overrides without reloading `cls.lua`.
fn hyprland_apply_lua(profile: &ModeProfile) -> String {
    let mut lua = String::from(
        "if _G.cls_mode_saved == nil then \
            local function g(k) local ok, v = pcall(hl.get_config, k); if ok then return v end return nil end \
            _G.cls_mode_saved = { \
                animations_enabled = g(\"animations:enabled\"), \
                blur_enabled = g(\"decoration:blur:enabled\"), \
                shadow_enabled = g(\"decoration:shadow:enabled\"), \
                dim_inactive = g(\"decoration:dim_inactive\"), \
                active_opacity = g(\"decoration:active_opacity\"), \
                inactive_opacity = g(\"decoration:inactive_opacity\"), \
                screen_shader = g(\"decoration:screen_shader\"), \
                rounding = g(\"decoration:rounding\"), \
                gaps_in = g(\"general:gaps_in\"), \
                gaps_out = g(\"general:gaps_out\"), \
                allow_tearing = g(\"general:allow_tearing\"), \
            } \
        end \
        local s = _G.cls_mode_saved \
        local cfg = { \
            animations = { enabled = s.animations_enabled }, \
            decoration = { \
                blur = { enabled = s.blur_enabled }, \
                shadow = { enabled = s.shadow_enabled }, \
                dim_inactive = s.dim_inactive, \
                active_opacity = s.active_opacity, \
                inactive_opacity = s.inactive_opacity, \
                screen_shader = s.screen_shader, \
                rounding = s.rounding, \
            }, \
            general = { \
                gaps_in = s.gaps_in, \
                gaps_out = s.gaps_out, \
                allow_tearing = s.allow_tearing, \
            }, \
        } ",
    );
    if profile.disable_animations {
        lua.push_str("cfg.animations.enabled = false ");
    }
    if profile.disable_blur_and_shaders {
        lua.push_str(
            "cfg.decoration.blur.enabled = false \
             cfg.decoration.shadow.enabled = false \
             cfg.decoration.dim_inactive = false \
             cfg.decoration.active_opacity = 1.0 \
             cfg.decoration.inactive_opacity = 1.0 \
             cfg.decoration.screen_shader = \"\" ",
        );
    }
    if profile.disable_gaps_and_rounding {
        lua.push_str(
            "cfg.decoration.rounding = 0 \
             cfg.general.gaps_in = 0 \
             cfg.general.gaps_out = 0 ",
        );
    }
    if profile.allow_tearing {
        lua.push_str("cfg.general.allow_tearing = true ");
    }
    lua.push_str("pcall(hl.config, cfg)");
    lua
}

fn hyprland_restore_lua() -> &'static str {
    "if _G.cls_mode_saved ~= nil then \
        local s = _G.cls_mode_saved \
        pcall(hl.config, { \
            animations = { enabled = s.animations_enabled }, \
            decoration = { \
                blur = { enabled = s.blur_enabled }, \
                shadow = { enabled = s.shadow_enabled }, \
                dim_inactive = s.dim_inactive, \
                active_opacity = s.active_opacity, \
                inactive_opacity = s.inactive_opacity, \
                screen_shader = s.screen_shader, \
                rounding = s.rounding, \
            }, \
            general = { \
                gaps_in = s.gaps_in, \
                gaps_out = s.gaps_out, \
                allow_tearing = s.allow_tearing, \
            }, \
        }) \
        _G.cls_mode_saved = nil \
    end"
}

fn apply_hyprland_profile(profile: &ModeProfile) {
    let lua = hyprland_apply_lua(profile);
    if let Err(e) = cls_hypr::eval(&lua) {
        eprintln!("cls: modes: failed to apply Hyprland overrides: {e}");
    }
}

fn restore_hyprland() {
    if let Err(e) = cls_hypr::eval(hyprland_restore_lua()) {
        eprintln!("cls: modes: failed to restore Hyprland settings: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_config_overrides_visuals_without_mutating_source() {
        let mut cfg = Config::default();
        cfg.wallpaper.backend = WallpaperBackend::Cls;
        cfg.hyprland.blur = true;
        cfg.hyprland.window_opacity = 0.7;
        cfg.theme.reduce_motion = false;

        let eff = apply_profile_to_config(&cfg, &ModeProfile::low_power_default());
        assert_eq!(eff.wallpaper.backend, WallpaperBackend::None);
        assert!(eff.theme.reduce_motion);
        assert!(!eff.hyprland.blur);
        assert!((eff.hyprland.window_opacity - 1.0).abs() < 1e-6);
        assert!(eff.bars.iter().all(|b| (b.opacity - 1.0).abs() < 1e-6));

        // Original config untouched
        assert_eq!(cfg.wallpaper.backend, WallpaperBackend::Cls);
        assert!(cfg.hyprland.blur);
    }

    #[test]
    fn hyprland_lua_contains_expected_overrides() {
        let mut p = ModeProfile::gaming_default();
        p.allow_tearing = true;
        p.disable_gaps_and_rounding = true;
        let lua = hyprland_apply_lua(&p);
        assert!(lua.contains("cfg.animations.enabled = false"));
        assert!(lua.contains("cfg.decoration.blur.enabled = false"));
        assert!(lua.contains("cfg.decoration.shadow.enabled = false"));
        assert!(lua.contains("cfg.decoration.screen_shader = \"\""));
        assert!(lua.contains("cfg.general.allow_tearing = true"));
        assert!(lua.contains("cfg.decoration.rounding = 0"));
    }
}
