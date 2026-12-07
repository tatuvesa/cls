//! Input page: opt-in Hyprland keyboard, mouse and touchpad settings written to cls.lua.

use adw::prelude::*;

use crate::Ctx;
use crate::rows::{button_row, combo, entry, group, spin, switch};

const SWITCH_SHORTCUTS: [(&str, &str); 5] = [
    ("", "None"),
    ("grp:alt_shift_toggle", "Alt + Shift"),
    ("grp:shifts_toggle", "Both Shifts"),
    ("grp:caps_toggle", "Caps Lock"),
    ("grp:win_space_toggle", "Super + Space"),
];

const ACCEL_PROFILES: [(&str, &str); 3] = [
    ("", "Default"),
    ("flat", "Flat (no acceleration)"),
    ("adaptive", "Adaptive"),
];

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let g = group(
        "Hyprland input",
        Some("Off by default so your own hyprland.lua input block stays in charge. Press Apply below to write cls.lua and reload Hyprland."),
    );
    g.add(&switch(ctx, "Manage input with CLS", "Write hl.config({ input = ... }) into cls.lua",
        |c| c.input.managed, |c, v| c.input.managed = v));
    p.add(&g);

    // Keyboard
    let g = group("Keyboard", None);
    g.add(&entry(ctx, "Layout(s), e.g. us,fi", |c| c.input.kb_layout.clone(), |c, v| c.input.kb_layout = v));
    let sc_labels: Vec<&str> = SWITCH_SHORTCUTS.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Layout switch shortcut",
        "Updates the grp: option in XKB options",
        &sc_labels,
        |c| current_switch_index(&c.input.kb_options),
        |c, i| c.input.kb_options = set_switch_option(&c.input.kb_options, SWITCH_SHORTCUTS[i].0),
    ));
    g.add(&entry(ctx, "Variant", |c| c.input.kb_variant.clone(), |c, v| c.input.kb_variant = v));
    g.add(&entry(ctx, "Model", |c| c.input.kb_model.clone(), |c, v| c.input.kb_model = v));
    g.add(&entry(ctx, "XKB options", |c| c.input.kb_options.clone(), |c, v| c.input.kb_options = v));
    g.add(&spin(ctx, "Repeat rate", "Keys per second", (1.0, 200.0, 1.0), 0,
        |c| f64::from(c.input.repeat_rate), |c, v| c.input.repeat_rate = v as u32));
    g.add(&spin(ctx, "Repeat delay", "Milliseconds before repeating", (100.0, 3000.0, 50.0), 0,
        |c| f64::from(c.input.repeat_delay), |c, v| c.input.repeat_delay = v as u32));
    g.add(&switch(ctx, "Num Lock at startup", "", |c| c.input.numlock_by_default, |c, v| c.input.numlock_by_default = v));
    p.add(&g);

    // Mouse
    let g = group("Mouse", None);
    g.add(&combo(
        ctx,
        "Focus follows mouse",
        "",
        &["Disabled", "Follow mouse", "Cursor focus detached", "Strict cursor focus"],
        |c| usize::from(c.input.follow_mouse.min(3)),
        |c, i| c.input.follow_mouse = i as u8,
    ));
    g.add(&spin(ctx, "Pointer speed", "-1.0 slowest to 1.0 fastest", (-1.0, 1.0, 0.05), 2,
        |c| f64::from(c.input.sensitivity), |c, v| c.input.sensitivity = v as f32));
    let accel_labels: Vec<&str> = ACCEL_PROFILES.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Acceleration profile",
        "",
        &accel_labels,
        |c| ACCEL_PROFILES.iter().position(|(k, _)| *k == c.input.accel_profile).unwrap_or(0),
        |c, i| c.input.accel_profile = ACCEL_PROFILES[i].0.to_owned(),
    ));
    g.add(&switch(ctx, "Natural scrolling", "", |c| c.input.natural_scroll, |c, v| c.input.natural_scroll = v));
    g.add(&switch(ctx, "Left-handed", "", |c| c.input.left_handed, |c, v| c.input.left_handed = v));
    g.add(&spin(ctx, "Scroll speed", "Multiplier", (0.1, 5.0, 0.1), 1,
        |c| f64::from(c.input.scroll_factor), |c, v| c.input.scroll_factor = v as f32));
    p.add(&g);

    // Touchpad
    let g = group("Touchpad", None);
    g.add(&switch(ctx, "Natural scrolling", "", |c| c.input.touchpad_natural_scroll, |c, v| c.input.touchpad_natural_scroll = v));
    g.add(&switch(ctx, "Tap to click", "", |c| c.input.touchpad_tap_to_click, |c, v| c.input.touchpad_tap_to_click = v));
    g.add(&switch(ctx, "Tap and drag", "", |c| c.input.touchpad_tap_and_drag, |c, v| c.input.touchpad_tap_and_drag = v));
    g.add(&switch(ctx, "Disable while typing", "", |c| c.input.touchpad_disable_while_typing, |c, v| c.input.touchpad_disable_while_typing = v));
    g.add(&switch(ctx, "Middle-click emulation", "Press left + right together",
        |c| c.input.touchpad_middle_button_emulation, |c, v| c.input.touchpad_middle_button_emulation = v));
    g.add(&switch(ctx, "Clickfinger behavior", "1/2/3-finger click instead of areas",
        |c| c.input.touchpad_clickfinger_behavior, |c, v| c.input.touchpad_clickfinger_behavior = v));
    g.add(&spin(ctx, "Scroll speed", "Multiplier", (0.1, 5.0, 0.1), 1,
        |c| f64::from(c.input.touchpad_scroll_factor), |c, v| c.input.touchpad_scroll_factor = v as f32));
    p.add(&g);

    let g = group("", None);
    let ctx2 = ctx.clone();
    g.add(&button_row("Apply to Hyprland", "Writes cls.lua and reloads Hyprland", "Apply", move || {
        crate::keybinds::apply(&ctx2);
    }));
    p.add(&g);
    p
}

fn current_switch_index(opts: &str) -> usize {
    for tok in opts.split(',').map(str::trim) {
        if let Some(idx) = SWITCH_SHORTCUTS.iter().position(|(k, _)| !k.is_empty() && *k == tok) {
            return idx;
        }
    }
    0
}

fn set_switch_option(opts: &str, grp: &str) -> String {
    let mut parts: Vec<String> = opts
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("grp:"))
        .map(str::to_owned)
        .collect();
    if !grp.is_empty() {
        parts.push(grp.to_owned());
    }
    parts.join(",")
}
