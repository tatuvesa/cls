//! Runtime Low Power and Gaming mode controller.
//!
//! Switching into a mode dynamically overrides Hyprland shaders/blur/animations/direct-scanout/
//! VRR/unfocused-FPS/gaps/tearing via `cls_hypr::eval` (zero Hyprland reload banner), drops
//! display refresh rates (e.g. 120 Hz -> 60 Hz), caps screen brightness, turns off keyboard
//! backlight, unloads wallpapers, hides docks/bars, pauses background widget timers & polling,
//! switches the power profile, and optionally enables DND/keep-awake/Bluetooth off.
//! Leaving the mode restores every single setting back to the exact prior baseline without
//! mutating `config.toml`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use cls_config::{
    Config, ModeProfile, Output, SystemMode, WallpaperBackend, active_mode_state_path, parse_mode,
};

use crate::notifications::Notifications;
use crate::osd::Osd;
use crate::services::{Listeners, battery, bluetooth, brightness, laptop, power};

thread_local! {
    static BACKGROUND_PAUSED: Cell<bool> = const { Cell::new(false) };
    static MODE_REDUCE_MOTION: Cell<bool> = const { Cell::new(false) };
    static FOCUSED_FULLSCREEN: Cell<bool> = const { Cell::new(false) };
}

/// True when Low Power or Gaming mode has paused background bar polling (CPU/RAM/VRAM/updates).
pub fn is_background_paused() -> bool {
    BACKGROUND_PAUSED.with(Cell::get)
}

/// True when cosmetic bar animations (22 FPS media equalizer, marquee text scroll, dock_poll)
/// should pause: either paused by a mode, animations disabled by a mode, or a fullscreen window
/// is covering the focused monitor.
pub fn animations_paused() -> bool {
    BACKGROUND_PAUSED.with(Cell::get)
        || MODE_REDUCE_MOTION.with(Cell::get)
        || FOCUSED_FULLSCREEN.with(Cell::get)
}

/// Updated by `Shell::refresh()` whenever the focused monitor's fullscreen state changes.
pub fn set_focused_fullscreen(fs: bool) {
    FOCUSED_FULLSCREEN.with(|c| c.set(fs));
}

pub struct ModeManager {
    active: Cell<SystemMode>,
    listeners: Listeners<SystemMode>,
    saved_power_profile: RefCell<Option<String>>,
    saved_dnd: Cell<Option<bool>>,
    saved_inhibited: Cell<Option<bool>>,
    saved_brightness: Cell<Option<u32>>,
    saved_kbd_backlight: Cell<Option<i32>>,
    saved_bluetooth: Cell<Option<bool>>,
    saved_displays: RefCell<Option<BTreeMap<String, Output>>>,
    auto_low_power_active: Cell<bool>,
    was_below_threshold: Cell<bool>,
}

impl ModeManager {
    pub fn new() -> Rc<Self> {
        write_mode_state(SystemMode::Normal);
        BACKGROUND_PAUSED.with(|c| c.set(false));
        MODE_REDUCE_MOTION.with(|c| c.set(false));
        Rc::new(Self {
            active: Cell::new(SystemMode::Normal),
            listeners: Listeners::default(),
            saved_power_profile: RefCell::new(None),
            saved_dnd: Cell::new(None),
            saved_inhibited: Cell::new(None),
            saved_brightness: Cell::new(None),
            saved_kbd_backlight: Cell::new(None),
            saved_bluetooth: Cell::new(None),
            saved_displays: RefCell::new(None),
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

    /// Produce the effective runtime `Config` with the active mode's visual/wallpaper/surface
    /// overrides applied on top of `config`, without modifying `config.toml`.
    pub fn effective_config(&self, config: &Config) -> Config {
        let mode = self.active.get();
        let Some(profile) = config.modes.profile(mode) else {
            return config.clone();
        };
        apply_profile_to_config(config, profile)
    }

    /// Switch to `target` mode, updating power profile, hardware power savers, DND, keep-awake,
    /// and Hyprland live options. Returns `true` if the active mode changed.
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

            let br = brightness::get().current();
            if br.available {
                self.saved_brightness.set(Some(br.percent));
            }
            if let Some(kb) = laptop::kbd_backlight() {
                self.saved_kbd_backlight.set(Some(kb.current));
            }
            let bt = bluetooth::get().current();
            if bt.available {
                self.saved_bluetooth.set(Some(bt.powered));
            }
        }

        self.active.set(target);
        write_mode_state(target);

        match config.modes.profile(target) {
            Some(profile) => {
                BACKGROUND_PAUSED.with(|c| c.set(profile.pause_background_widgets));
                MODE_REDUCE_MOTION.with(|c| c.set(profile.disable_animations));
                self.apply_profile_side_effects(profile, config, notifications);
                apply_hyprland_profile(profile);
            }
            None => {
                BACKGROUND_PAUSED.with(|c| c.set(false));
                MODE_REDUCE_MOTION.with(|c| c.set(false));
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
            BACKGROUND_PAUSED.with(|c| c.set(profile.pause_background_widgets));
            MODE_REDUCE_MOTION.with(|c| c.set(profile.disable_animations));
            self.apply_profile_side_effects(profile, config, notifications);
            apply_hyprland_profile(profile);
        }
    }

    /// Restore Hyprland, display refresh rate, hardware settings, and side effects cleanly on shutdown.
    pub fn restore_on_shutdown(&self, config: &Config, notifications: &Notifications) {
        if self.active.get() != SystemMode::Normal {
            self.active.set(SystemMode::Normal);
            BACKGROUND_PAUSED.with(|c| c.set(false));
            MODE_REDUCE_MOTION.with(|c| c.set(false));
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

        // Display refresh rate lowering (e.g. 120 Hz -> 60 Hz).
        if profile.lower_refresh_rate {
            self.apply_lower_refresh_rate();
        } else {
            self.restore_refresh_rate();
        }

        // Screen brightness cap (only dims down, never brightens; restores when disabled).
        if profile.dim_brightness_percent > 0 {
            let cap = profile.dim_brightness_percent.clamp(5, 100);
            let br_svc = brightness::get();
            let cur = br_svc.current();
            if cur.available && cur.percent > cap {
                br_svc.set_percent(cap);
            }
        } else if let Some(saved) = self.saved_brightness.get() {
            brightness::get().set_percent(saved);
        }

        // Keyboard backlight off.
        if profile.turn_off_kbd_backlight {
            if laptop::kbd_backlight().is_some_and(|kb| kb.current > 0) {
                laptop::set_kbd_backlight(0);
            }
        } else if let Some(saved) = self.saved_kbd_backlight.get() {
            laptop::set_kbd_backlight(saved);
        }

        // Optional Bluetooth power-off.
        if profile.disable_bluetooth {
            let bt = bluetooth::get();
            if bt.current().powered {
                bt.set_powered(false);
            }
        } else if let Some(saved) = self.saved_bluetooth.get() {
            let bt = bluetooth::get();
            if bt.current().powered != saved {
                bt.set_powered(saved);
            }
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
        self.restore_refresh_rate();
        if let Some(saved) = self.saved_brightness.take() {
            brightness::get().set_percent(saved);
        }
        if let Some(saved) = self.saved_kbd_backlight.take() {
            laptop::set_kbd_backlight(saved);
        }
        if let Some(saved) = self.saved_bluetooth.take() {
            let bt = bluetooth::get();
            if bt.current().available && bt.current().powered != saved {
                bt.set_powered(saved);
            }
        }
        if let Some(saved) = self.saved_dnd.take() {
            notifications.set_dnd(saved);
        }
        if let Some(saved) = self.saved_inhibited.take() {
            psvc.set_inhibited(saved);
        }
    }

    fn apply_lower_refresh_rate(&self) {
        let Ok(monitors) = cls_hypr::monitors() else { return };
        let mut to_save: BTreeMap<String, Output> = BTreeMap::new();
        let mut to_apply: BTreeMap<String, Output> = BTreeMap::new();
        let current_map = cls_hypr::displays::current_all(&monitors);

        for m in &monitors {
            if m.disabled || m.refresh_rate <= 65.0 {
                continue;
            }
            let Some(low_mode) = find_lower_refresh_mode(m) else { continue };
            if let Some(orig) = current_map.get(&m.name) {
                let mut lowered = orig.clone();
                lowered.mode = low_mode;
                to_save.insert(m.name.clone(), orig.clone());
                to_apply.insert(m.name.clone(), lowered);
            }
        }

        if to_apply.is_empty() {
            return;
        }
        if self.saved_displays.borrow().is_none() {
            *self.saved_displays.borrow_mut() = Some(to_save);
        }
        if let Err(e) = cls_hypr::displays::apply(&to_apply) {
            eprintln!("cls: modes: failed to lower display refresh rate: {e}");
        }
    }

    fn restore_refresh_rate(&self) {
        if let Some(saved) = self.saved_displays.borrow_mut().take()
            && !saved.is_empty()
            && let Err(e) = cls_hypr::displays::apply(&saved)
        {
            eprintln!("cls: modes: failed to restore display refresh rate: {e}");
        }
    }
}

/// Pick the lowest available refresh rate in `48..=65 Hz` matching the monitor's current
/// `width x height` (e.g. `2880x1800@120.00` -> `2880x1800@60.00`).
fn find_lower_refresh_mode(m: &cls_hypr::Monitor) -> Option<String> {
    cls_hypr::displays::modes(m)
        .into_iter()
        .filter_map(|mode| {
            let (w, h, hz) = parse_mode(&mode)?;
            let hz = hz?;
            (i64::from(w) == m.width
                && i64::from(h) == m.height
                && (48.0..=65.0).contains(&hz)
                && hz < m.refresh_rate - 5.0)
                .then_some((hz, mode))
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, mode)| mode)
}

pub fn apply_profile_to_config(config: &Config, profile: &ModeProfile) -> Config {
    let mut out = config.clone();
    if profile.disable_wallpaper {
        out.wallpaper.backend = WallpaperBackend::None;
    }
    if profile.hide_dock {
        for dock in &mut out.docks {
            dock.enabled = false;
        }
    }
    if profile.hide_bars {
        for bar in &mut out.bars {
            bar.enabled = false;
        }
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
                dim_special = g(\"decoration:dim_special\"), \
                dim_modal = g(\"decoration:dim_modal\"), \
                active_opacity = g(\"decoration:active_opacity\"), \
                inactive_opacity = g(\"decoration:inactive_opacity\"), \
                screen_shader = g(\"decoration:screen_shader\"), \
                rounding = g(\"decoration:rounding\"), \
                gaps_in = g(\"general:gaps_in\"), \
                gaps_out = g(\"general:gaps_out\"), \
                allow_tearing = g(\"general:allow_tearing\"), \
                direct_scanout = g(\"render:direct_scanout\"), \
                vrr = g(\"misc:vrr\"), \
                render_unfocused_fps = g(\"misc:render_unfocused_fps\"), \
                background_color = g(\"misc:background_color\"), \
            } \
        end \
        local s = _G.cls_mode_saved \
        local cfg = { \
            animations = { enabled = s.animations_enabled }, \
            decoration = { \
                blur = { enabled = s.blur_enabled }, \
                shadow = { enabled = s.shadow_enabled }, \
                dim_inactive = s.dim_inactive, \
                dim_special = s.dim_special, \
                dim_modal = s.dim_modal, \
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
            render = { \
                direct_scanout = s.direct_scanout, \
            }, \
            misc = { \
                vrr = s.vrr, \
                render_unfocused_fps = s.render_unfocused_fps, \
                background_color = s.background_color, \
            }, \
        } ",
    );
    if profile.disable_wallpaper {
        lua.push_str("cfg.misc.background_color = \"rgb(000000)\" ");
    }
    if profile.disable_animations {
        lua.push_str("cfg.animations.enabled = false ");
    }
    if profile.disable_blur_and_shaders {
        lua.push_str(
            "cfg.decoration.blur.enabled = false \
             cfg.decoration.shadow.enabled = false \
             cfg.decoration.dim_inactive = false \
             cfg.decoration.dim_special = 0.0 \
             cfg.decoration.dim_modal = false \
             cfg.decoration.active_opacity = 1.0 \
             cfg.decoration.inactive_opacity = 1.0 \
             cfg.decoration.screen_shader = \"\" ",
        );
    }
    if profile.throttle_unfocused_fps {
        lua.push_str("cfg.misc.render_unfocused_fps = 1 ");
    }
    if profile.direct_scanout {
        lua.push_str("cfg.render.direct_scanout = 1 ");
    }
    if profile.enable_vrr {
        lua.push_str("cfg.misc.vrr = 2 ");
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
                dim_special = s.dim_special, \
                dim_modal = s.dim_modal, \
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
            render = { \
                direct_scanout = s.direct_scanout, \
            }, \
            misc = { \
                vrr = s.vrr, \
                render_unfocused_fps = s.render_unfocused_fps, \
                background_color = s.background_color, \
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
    fn effective_config_overrides_visuals_and_surfaces() {
        let mut cfg = Config::default();
        cfg.wallpaper.backend = WallpaperBackend::Cls;
        cfg.hyprland.blur = true;
        cfg.hyprland.window_opacity = 0.7;
        cfg.theme.reduce_motion = false;
        cfg.docks.push(cls_config::Dock::default());

        let mut prof = ModeProfile::low_power_default();
        prof.hide_bars = true;
        let eff = apply_profile_to_config(&cfg, &prof);
        assert_eq!(eff.wallpaper.backend, WallpaperBackend::None);
        assert!(eff.theme.reduce_motion);
        assert!(!eff.hyprland.blur);
        assert!((eff.hyprland.window_opacity - 1.0).abs() < 1e-6);
        assert!(eff.docks.iter().all(|d| !d.enabled));
        assert!(eff.bars.iter().all(|b| !b.enabled));

        // Original config untouched
        assert_eq!(cfg.wallpaper.backend, WallpaperBackend::Cls);
        assert!(cfg.hyprland.blur);
        assert!(cfg.docks[0].enabled);
    }

    #[test]
    fn hyprland_lua_contains_expected_performance_overrides() {
        let mut p = ModeProfile::gaming_default();
        p.allow_tearing = true;
        p.enable_vrr = true;
        p.disable_gaps_and_rounding = true;
        let lua = hyprland_apply_lua(&p);
        assert!(lua.contains("cfg.animations.enabled = false"));
        assert!(lua.contains("cfg.decoration.blur.enabled = false"));
        assert!(lua.contains("cfg.decoration.shadow.enabled = false"));
        assert!(lua.contains("cfg.decoration.dim_special = 0.0"));
        assert!(lua.contains("cfg.decoration.screen_shader = \"\""));
        assert!(lua.contains("cfg.misc.render_unfocused_fps = 1"));
        assert!(lua.contains("cfg.render.direct_scanout = 1"));
        assert!(lua.contains("cfg.misc.vrr = 2"));
        assert!(lua.contains("cfg.general.allow_tearing = true"));
        assert!(lua.contains("cfg.decoration.rounding = 0"));
    }
}
