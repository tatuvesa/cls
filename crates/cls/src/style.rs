//! Turns the config into GTK CSS. A user `style.css` is loaded on top of this with higher
//! priority, so anything here can be overridden.

use std::cell::RefCell;
use std::fmt::Write;

use cls_config::{AnimationEffect, Bar, Config, CustomColors, Dock, Edge, WidgetStyle, WorkspaceIndicator};
use gtk4 as gtk;

/// Resolved live theme colors (including Matugen wallpaper overrides) for Cairo canvases.
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub primary: (f64, f64, f64),
    pub secondary: (f64, f64, f64),
    pub tertiary: (f64, f64, f64),
    pub urgent: (f64, f64, f64),
    pub fg: (f64, f64, f64),
    pub muted: (f64, f64, f64),
    pub outline: (f64, f64, f64),
    pub square_corners: bool,
}

impl Default for ThemePalette {
    fn default() -> Self {
        let primary = (0.54, 0.71, 0.98);
        Self {
            primary,
            secondary: shift_hue(primary, 42.0),
            tertiary: shift_hue(primary, -42.0),
            urgent: (0.95, 0.55, 0.66),
            fg: (0.80, 0.84, 0.96),
            muted: (0.65, 0.68, 0.78),
            outline: (0.42, 0.44, 0.53),
            square_corners: false,
        }
    }
}

thread_local! {
    static PALETTE: RefCell<ThemePalette> = RefCell::new(ThemePalette::default());
}

/// Current resolved theme colors for custom Cairo drawings (sparklines, clock, audio, battery, etc.).
pub fn active_palette() -> ThemePalette {
    PALETTE.with(|p| *p.borrow())
}

fn update_palette(config: &Config) {
    let t = &config.theme;
    let d = ThemePalette::default();
    let primary = parse_hex_rgb(&t.primary).unwrap_or(d.primary);
    let palette = ThemePalette {
        primary,
        secondary: shift_hue(primary, 44.0),
        tertiary: shift_hue(primary, -44.0),
        urgent: parse_hex_rgb(&t.urgent).unwrap_or(d.urgent),
        fg: parse_hex_rgb(&t.on_surface).unwrap_or(d.fg),
        muted: parse_hex_rgb(&t.muted).unwrap_or(d.muted),
        outline: parse_hex_rgb(&t.outline).unwrap_or(d.outline),
        square_corners: t.radius == 0,
    };
    PALETTE.with(|p| *p.borrow_mut() = palette);
}

fn parse_hex_rgb(raw: &str) -> Option<(f64, f64, f64)> {
    let hex = raw.trim().strip_prefix('#')?;
    if hex.len() < 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0))
}

fn rgb_to_hex((r, g, b): (f64, f64, f64)) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Rotate an RGB color's hue in HSL space by `degrees` while preserving perceived brightness.
fn shift_hue((r, g, b): (f64, f64, f64), degrees: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-4 {
        return (r, g, b);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let mut h = if (max - r).abs() < 1e-6 {
        ((g - b) / d) + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h = ((h / 6.0) + degrees / 360.0).rem_euclid(1.0);

    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue_to_rgb = |mut t: f64| {
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        if t < 1.0 / 6.0 { return p + (q - p) * 6.0 * t; }
        if t < 0.5 { return q; }
        if t < 2.0 / 3.0 { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
        p
    };
    (hue_to_rgb(h + 1.0 / 3.0), hue_to_rgb(h), hue_to_rgb(h - 1.0 / 3.0))
}

/// Two CSS providers on the default display: the generated theme, and the user's
/// style.css on top of it.
pub struct Providers {
    theme: gtk::CssProvider,
    user: gtk::CssProvider,
}

impl Providers {
    pub fn install() -> Self {
        let providers = Self { theme: gtk::CssProvider::new(), user: gtk::CssProvider::new() };
        // Say what is wrong instead of silently ignoring a rule (mostly for style.css).
        for (provider, what) in [(&providers.theme, "generated CSS"), (&providers.user, "style.css")] {
            provider.connect_parsing_error(move |_, section, error| {
                let at = section.start_location();
                eprintln!("cls: {what} line {}: {error}", at.lines() + 1);
            });
        }
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &providers.theme,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            gtk::style_context_add_provider_for_display(&display, &providers.user, gtk::STYLE_PROVIDER_PRIORITY_USER);
        }
        providers
    }

    /// Load the theme for `config` (plus `extra` CSS) and the user's style.css, and apply
    /// the configured icon theme.
    pub fn load(&self, config: &Config, extra: &str) {
        update_palette(config);
        let mut css = generate(config);
        css.push_str(extra);
        self.theme.load_from_string(&css);
        let user = std::fs::read_to_string(cls_config::user_css_path()).unwrap_or_default();
        self.user.load_from_string(&user);
        if let Some(settings) = gtk::Settings::default() {
            let theme = config.theme.icon_theme.trim();
            if !theme.is_empty() {
                settings.set_gtk_icon_theme_name(Some(theme));
            }
        }
    }
}

/// GTK 4.24 binds `ext-background-effect-v1` on every Wayland surface and sends an empty
/// blur region unless CSS declares `backdrop-filter: blur()`. Only emit it when Hyprland
/// blur is enabled and the surface is actually translucent (`opacity < 1.0`).
fn blur_rule(config: &Config, opacity: f32) -> &'static str {
    if config.hyprland.blur && opacity < 0.995 { "backdrop-filter: blur(12px);" } else { "" }
}

fn big_radius(r: u32) -> u32 {
    if r == 0 { 0 } else { r + 6 }
}

fn small_radius(r: u32) -> u32 {
    if r == 0 { 0 } else { r.saturating_sub(4).max(4) }
}

pub fn generate(config: &Config) -> String {
    let t = &config.theme;
    let ms = t.effective_animation_ms();
    let ease = t.animation_effect.timing_function();
    let transition = if ms == 0 { "none".to_owned() } else { format!("all {ms}ms {ease}") };
    let d_scale = t.density.padding_scale();
    let l_pad = (14.0 * d_scale).round() as u32;
    // A slightly lifted surface for pills, hover states and the launcher search field.
    let container = format!("mix({}, {}, {:.2})", t.surface, t.on_surface, t.surface_tint.clamp(0.0, 0.35));
    let scaled_font = t.font_size * t.font_scale.clamp(0.75, 1.5);
    let launcher = &config.launcher;
    let switcher = &config.switcher;

    let (ws_radius, ws_focused_css, ws_focused_v_css) = match t.workspace_indicator {
        WorkspaceIndicator::Pill => (
            t.pill_radius,
            format!("background: {}; color: {}; padding-left: 16px; padding-right: 16px;", t.primary, t.on_primary),
            "padding: 14px 2px;".to_owned(),
        ),
        WorkspaceIndicator::Underline => (
            6,
            format!(
                "background: alpha({}, 0.16); color: {}; border-radius: 6px 6px 0 0; border-bottom: 2px solid {}; padding-left: 12px; padding-right: 12px;",
                t.primary, t.on_surface, t.primary
            ),
            format!("border-bottom: none; border-right: 2px solid {}; padding: 10px 2px;", t.primary),
        ),
        WorkspaceIndicator::Box => (
            t.radius.min(10),
            format!(
                "background: alpha({}, 0.22); color: {}; border: 1px solid {}; padding-left: 12px; padding-right: 12px;",
                t.primary, t.on_surface, t.primary
            ),
            "padding: 10px 2px;".to_owned(),
        ),
    };
    let l_blur = blur_rule(config, launcher.opacity.clamp(0.0, 1.0));
    let s_blur = blur_rule(config, switcher.opacity.clamp(0.0, 1.0));
    let pt_blur = if config.hyprland.blur { "backdrop-filter: blur(22px);" } else { "" };
    let mut css = format!(
        r#"
/* ---- generated by CLS from config.toml; override in style.css ---- */
window.cls-bar, window.cls-launcher, window.cls-switcher, window.cls-osd, window.cls-flyout, window.cls-control-center, window.cls-power-menu, window.cls-power-transition, window.cls-processes, window.cls-notepad, window.cls-dash, window.cls-screenshot {{
    background: transparent;
}}

.cls-power-transition .power-transition-canvas {{
    background: transparent;
    {pt_blur}
}}
.cls-power-transition.no-blur .power-transition-canvas {{
    backdrop-filter: none;
}}

.cls-bar, .cls-launcher, .cls-switcher, .cls-osd, .cls-flyout, .cls-control-center, .cls-power-menu, .cls-processes, .cls-notepad, .cls-dash, .cls-screenshot {{
    color: {fg};
    font-family: {font};
    font-size: {size}px;
}}

/* Click-catcher behind the launcher and the notification history; see backdrop.rs.
   Not quite transparent, or GTK never draws (and maps) it. */
window.cls-backdrop {{
    background: rgba(0, 0, 0, 0.004);
}}
window.cls-backdrop.dim {{
    background: rgba(0, 0, 0, 0.36);
    transition: background {ms}ms ease-out;
}}

window.cls-zones {{
    background: rgba(0, 0, 0, 0.18);
}}
.cls-zones overlay > label {{
    color: {fg};
    background: {surface};
    padding: 8px 16px;
    border-radius: {radius}px;
    font-family: {font};
    font-size: {size}px;
}}
.cls-zones .zone {{
    background: alpha({surface}, 0.56);
    border: 2px solid alpha({primary}, 0.72);
    border-radius: {radius}px;
    color: {fg};
    font-size: 32px;
    font-weight: bold;
}}
.cls-zones .zone.current {{
    border-color: {fg};
}}
.cls-zones .zone.hover, .cls-zones .zone.selected {{
    background: alpha({primary}, 0.76);
    color: {on_primary};
}}
window.cls-identify {{
    background: alpha({surface}, 0.92);
    border: 2px solid {primary};
    border-radius: {radius}px;
    color: {fg};
    font-family: {font};
    padding: 28px 48px;
}}
.cls-identify .name {{
    font-size: 64px;
    font-weight: bold;
}}
.cls-identify .detail {{
    font-size: {size}px;
    opacity: 0.8;
}}
.cls-zones .span {{
    background: alpha({primary}, 0.32);
    border: 2px solid {primary};
    border-radius: {radius}px;
}}

.cls-bar .widget {{
    transition: {transition};
}}

.cls-bar .separator-widget {{
    background: alpha({outline}, 0.30);
    min-width: 1px;
    min-height: 16px;
    margin: 0 6px;
    padding: 0;
}}

.cls-bar.vertical .separator-widget {{
    min-width: 16px;
    min-height: 1px;
    margin: 6px 0;
}}

/* Workspaces */
.workspaces button {{
    min-width: 0;
    min-height: 0;
    padding: 2px 9px;
    margin: 4px 1px;
    border: none;
    border-radius: {ws_radius}px;
    background: transparent;
    box-shadow: none;
    color: {muted};
    font-weight: {weight};
    transition: {transition};
}}

.cls-bar.vertical .workspaces button {{
    padding: 6px 2px;
    margin: 1px 4px;
}}

.workspaces button:hover {{
    background: alpha({fg}, 0.12);
}}

.workspaces button.occupied {{
    color: {fg};
}}

.workspaces button.active {{
    background: alpha({primary}, 0.35);
    color: {fg};
}}

.workspaces button.focused {{
    {ws_focused_css}
}}

.workspaces:not(.dots) button.focused {{
    padding: 2px 13px;
}}

.cls-bar.vertical .workspaces button.focused {{
    {ws_focused_v_css}
}}

.cls-bar.vertical .workspaces:not(.dots) button.focused {{
    padding: 10px 2px;
}}

.workspaces button.urgent {{
    background: {urgent};
    color: {on_primary};
}}

/* Dots style: no numbers, the focused workspace stretches into a pill. */
.workspaces.dots button {{
    padding: 0;
    min-width: 8px;
    min-height: 8px;
    margin: 0 3px;
    background: alpha({fg}, 0.25);
}}

.workspaces.dots button.occupied {{
    background: alpha({fg}, 0.6);
}}

.workspaces.dots button.active {{
    background: alpha({primary}, 0.6);
}}

.workspaces.dots button.focused {{
    min-width: 26px;
    background: {primary};
    padding: 0;
}}

.cls-bar.vertical .workspaces.dots button {{
    margin: 3px 0;
}}

.cls-bar.vertical .workspaces.dots button.focused {{
    min-width: 8px;
    min-height: 26px;
    padding: 0;
}}

.workspaces.dots button.urgent {{
    background: {urgent};
}}

.clock, .cpu, .memory {{
    font-weight: {weight};
    font-feature-settings: "tnum";
}}

.window-title {{
    color: {muted};
}}

.marquee-viewport,
.marquee-viewport viewport {{
    background: transparent;
    border: none;
    box-shadow: none;
    padding: 0;
    margin: 0;
}}
.marquee-gap {{
    opacity: 0.45;
}}

.launcher-button {{
    min-width: 0;
    min-height: 0;
    padding: 4px;
    border: none;
    box-shadow: none;
    background: transparent;
    border-radius: 999px;
    color: {fg};
}}

.launcher-button:hover {{
    background: alpha({fg}, 0.12);
}}

/* ---- Launcher ---- */
.cls-launcher .launcher-stage,
.cls-flyout .flyout-stage,
.cls-notification-center .center-stage,
.cls-overview .overview-stage,
.cls-power-menu .power-menu-stage,
.cls-processes .process-stage,
.cls-dash .dash-stage {{
    padding: 14px;
}}
.cls-launcher .launcher {{
    background: alpha({surface}, {l_opacity});
    {l_blur}
    border-radius: {l_radius}px;
    border: {l_border}px solid alpha({outline}, 0.16);
    padding: {l_pad}px;
}}
.cls-launcher .launcher-extra {{
    min-height: 0;
    padding: 10px 12px;
    border: 1px solid alpha({primary}, 0.40);
    border-radius: {radius}px;
    background: alpha({primary}, 0.12);
    color: {fg};
    box-shadow: none;
    transition: {transition};
}}
.cls-launcher .launcher-extra:hover {{
    background: alpha({primary}, 0.22);
}}
.cls-launcher .launcher-calc-result {{
    font-size: {l_font}px;
    font-weight: bold;
    font-feature-settings: "tnum";
}}
.cls-launcher .launcher-extra-hint {{
    color: {muted};
    font-size: {small}px;
}}

/* Style the entry only: its inner text node drawing its own box made a second layer. */
.cls-launcher .launcher entry,
.cls-processes .process-monitor entry,
.cls-notepad .notepad entry,
.cls-dash .dash entry,
.cls-flyout .flyout entry {{
    background: alpha({container_raw}, 0.9);
    color: {fg};
    border-radius: {radius}px;
    border: none;
    box-shadow: none;
    outline: none;
    min-height: 38px;
    padding: 0 12px;
    font-size: {l_font}px;
}}

.cls-launcher .launcher entry > text,
.cls-processes .process-monitor entry > text,
.cls-notepad .notepad entry > text,
.cls-dash .dash entry > text,
.cls-flyout .flyout entry > text {{
    background: none;
    border: none;
    border-radius: 0;
    box-shadow: none;
    outline: none;
    min-height: 0;
    padding: 0;
    margin: 0;
}}

.cls-launcher .launcher entry > image,
.cls-processes .process-monitor entry > image,
.cls-notepad .notepad entry > image,
.cls-dash .dash entry > image,
.cls-flyout .flyout entry > image {{
    color: {muted};
}}

.cls-launcher .launcher entry:focus-within,
.cls-processes .process-monitor entry:focus-within,
.cls-notepad .notepad entry:focus-within,
.cls-dash .dash entry:focus-within,
.cls-flyout .flyout entry:focus-within {{
    box-shadow: inset 0 0 0 2px alpha({primary}, 0.7);
}}

.cls-launcher listview, .cls-launcher gridview, .cls-launcher scrolledwindow, .cls-launcher viewport {{
    background: transparent;
    color: {fg};
}}

.cls-launcher row, .cls-launcher gridview > child {{
    border-radius: {radius}px;
    padding: 6px 8px;
    margin: 1px 0;
    background: transparent;
    transition: {transition};
}}

.cls-launcher gridview > child {{
    margin: 3px;
    padding: 10px 4px;
}}

.cls-launcher row:hover, .cls-launcher gridview > child:hover {{
    background: alpha({fg}, 0.08);
}}

.cls-launcher row:selected, .cls-launcher gridview > child:selected {{
    background: alpha({primary}, 0.28);
    color: {fg};
}}

.cls-launcher .app-name {{
    font-weight: {weight};
}}

.cls-launcher .app-description, .cls-launcher .footer, .cls-launcher .empty {{
    color: {muted};
    font-size: {small}px;
}}

.cls-launcher .footer {{
    margin-top: 8px;
}}

/* ---- Clipboard history (uses the launcher's look) ---- */
.cls-clipboard .clipboard-list {{
    background: transparent;
    color: {fg};
}}

.cls-clipboard .clipboard-list > row {{
    padding: 8px 10px;
    color: {fg};
    background: transparent;
}}

.cls-clipboard .clipboard-list > row:hover {{
    background: alpha({fg}, 0.08);
}}

.cls-clipboard .clipboard-list > row:selected {{
    background: alpha({primary}, 0.28);
}}

.cls-clipboard .clipboard-image {{
    border-radius: {radius}px;
}}

.cls-clipboard .clipboard-pin, .cls-clipboard .clipboard-remove, .cls-clipboard .clipboard-clear {{
    min-width: 28px;
    min-height: 28px;
    padding: 0;
    color: {muted};
    background: transparent;
    border-radius: {radius}px;
}}

.cls-clipboard .clipboard-pin:hover, .cls-clipboard .clipboard-remove:hover, .cls-clipboard .clipboard-clear:hover {{
    background: alpha({fg}, 0.10);
    color: {fg};
}}

.cls-clipboard .clipboard-pin {{
    opacity: 0.45;
}}

.cls-clipboard .clipboard-pin.pinned {{
    opacity: 1;
    color: {primary};
}}

/* ---- Window switcher (Alt-Tab) ---- */
.cls-switcher .switcher {{
    background: alpha({surface}, {s_opacity});
    {s_blur}
    border-radius: {l_radius}px;
    border: {s_border}px solid alpha({outline}, 0.12);
    padding: 10px;
}}

.cls-switcher scrolledwindow, .cls-switcher viewport, .cls-switcher flowbox {{
    background: transparent;
}}

.cls-switcher .switcher-row, .cls-switcher flowboxchild {{
    border-radius: {radius}px;
    padding: 6px 10px;
    transition: {transition};
}}

.cls-switcher flowboxchild {{
    padding: 10px 6px;
}}

.cls-switcher .switcher-row:hover, .cls-switcher flowboxchild:hover {{
    background: alpha({fg}, 0.08);
}}

.cls-switcher .switcher-row.selected, .cls-switcher flowboxchild.selected {{
    background: alpha({primary}, 0.28);
}}

.cls-switcher .switcher-title {{
    font-weight: {weight};
}}

.cls-switcher .switcher-class, .cls-switcher .switcher-place, .cls-switcher .switcher-caption {{
    color: {muted};
    font-size: {small}px;
    font-feature-settings: "tnum";
}}

.cls-switcher .switcher-caption {{
    margin-top: 8px;
}}
"#,
        fg = t.on_surface,
        muted = t.muted,
        primary = t.primary,
        on_primary = t.on_primary,
        urgent = t.urgent,
        surface = t.surface,
        outline = t.outline,
        font = t.font_family,
        size = scaled_font,
        small = (scaled_font * 0.9).round(),
        weight = t.font_weight,
        radius = t.radius,
        ws_radius = ws_radius,
        ws_focused_css = ws_focused_css,
        ws_focused_v_css = ws_focused_v_css,
        container_raw = container,
        l_opacity = launcher.opacity.clamp(0.0, 1.0),
        l_radius = big_radius(t.radius),
        l_border = if launcher.border { t.border_width.max(1).min(4) } else { 0 },
        s_opacity = switcher.opacity.clamp(0.0, 1.0),
        s_border = if switcher.border { t.border_width.max(1).min(4) } else { 0 },
        l_font = scaled_font + 2.0,
        ms = ms,
        l_pad = l_pad,
    );

    notifications_css(&mut css, config);
    popup_surfaces_css(&mut css, config);
    notepad_css(&mut css, config);
    dash_css(&mut css, config);
    service_widgets_css(&mut css, config);
    for bar in &config.bars {
        bar_css(&mut css, config, bar);
    }
    if !config.docks.is_empty() {
        dock_base_css(&mut css, config);
    }
    for dock in &config.docks {
        dock_css(&mut css, config, dock);
    }
    custom_colors_css(&mut css, config);
    css
}

/// The dash: wallpaper thumbnails and the media page.
fn dash_css(css: &mut String, config: &Config) {
    let t = &config.theme;
    let scaled_font = t.font_size * t.font_scale.clamp(0.75, 1.5);
    let ms = t.effective_animation_ms();
    let ease = t.animation_effect.timing_function();
    let transition = if ms == 0 { "none".to_owned() } else { format!("all {ms}ms {ease}") };
    let container = format!("mix({}, {}, {:.2})", t.surface, t.on_surface, t.surface_tint.clamp(0.0, 0.35));
    let _ = write!(
        css,
        r#"
/* ---- Dash ---- */
.cls-dash scrolledwindow, .cls-dash viewport {{
    background: transparent;
}}
.dash-tab image {{
    -gtk-icon-size: 16px;
}}
.dash-wall {{
    padding: 0;
    border: none;
    box-shadow: none;
    background: none;
    border-radius: {radius}px;
}}
.dash-wall-frame {{
    border-radius: {radius}px;
    border: 3px solid transparent;
    background: alpha({container}, 0.8);
    transition: {transition};
}}
.dash-wall:hover .dash-wall-frame {{
    border-color: alpha({fg}, 0.35);
}}
.dash-wall.selected .dash-wall-frame {{
    border-color: {primary};
}}
.dash-wall-check {{
    margin: 6px;
    padding: 4px;
    border-radius: 999px;
    background: {primary};
    color: {on_primary};
    -gtk-icon-size: 14px;
}}
.dash-target > button {{
    min-height: 38px;
    padding: 0 10px;
    border: none;
    box-shadow: none;
    border-radius: {radius}px;
    background: alpha({fg}, 0.08);
    color: {fg};
}}
.dash-footer label {{
    font-feature-settings: "tnum";
}}
.dash-art {{
    border-radius: {big_radius}px;
    background: alpha({container}, 0.8);
}}
.dash-art-placeholder {{
    color: {muted};
}}
.dash-media-source {{
    color: {primary};
    font-size: {small}px;
    font-weight: bold;
}}
.dash-media-title {{
    font-size: {huge}px;
    font-weight: bold;
}}
.dash-media-artist {{
    font-size: {big}px;
}}
.dash-media-empty image {{
    color: {muted};
}}
.dash-time {{
    color: {muted};
    font-size: {small}px;
    font-feature-settings: "tnum";
}}
.dash-seek trough {{
    min-height: 6px;
    border-radius: 3px;
    border: none;
    background: alpha({fg}, 0.14);
}}
.dash-seek highlight {{
    border-radius: 3px;
    border: none;
    background: {primary};
}}
.dash-seek slider {{
    min-width: 14px;
    min-height: 14px;
    margin: -5px 0;
    border: none;
    border-radius: 999px;
    box-shadow: none;
    background: {primary};
}}
.dash-transport {{
    padding: 10px;
    -gtk-icon-size: 18px;
}}
.dash-transport.on, .dash-transport:checked {{
    background: alpha({primary}, 0.22);
    color: {primary};
}}
.dash-transport.dash-play {{
    padding: 16px;
    -gtk-icon-size: 24px;
}}
.dash-player-chip {{
    min-height: 0;
    padding: 4px 12px;
    border: none;
    box-shadow: none;
    border-radius: 999px;
    background: alpha({fg}, 0.08);
    color: {fg};
    font-size: {small}px;
}}
.dash-player-chip.active {{
    background: alpha({primary}, 0.22);
    color: {fg};
}}
"#,
        fg = t.on_surface,
        muted = t.muted,
        primary = t.primary,
        on_primary = t.on_primary,
        small = (scaled_font * 0.9).round(),
        big = scaled_font + 2.0,
        huge = scaled_font + 8.0,
        radius = t.radius,
        big_radius = big_radius(t.radius),
    );
}

/// The notepad: tabs, the text, the find and "changed on disk" bars.
fn notepad_css(css: &mut String, config: &Config) {
    let t = &config.theme;
    let n = &config.notepad;
    let scaled_font = t.font_size * t.font_scale.clamp(0.75, 1.5);
    let ms = t.effective_animation_ms();
    let ease = t.animation_effect.timing_function();
    let transition = if ms == 0 { "none".to_owned() } else { format!("all {ms}ms {ease}") };
    let container = format!("mix({}, {}, {:.2})", t.surface, t.on_surface, t.surface_tint.clamp(0.0, 0.35));
    let text_font = if n.monospace { "monospace".to_owned() } else { t.font_family.clone() };
    let text_size = if n.font_size > 0.0 { format!("{:.1}pt", n.font_size.clamp(6.0, 72.0)) } else { format!("{scaled_font}px") };
    let _ = write!(
        css,
        r#"
/* ---- Notepad ---- */
window.cls-notepad.windowed {{
    background: {surface};
}}
window.cls-notepad.windowed .notepad {{
    background: transparent;
    border: none;
    border-radius: 0;
    box-shadow: none;
}}
.cls-notepad .notepad-stage {{
    padding: 0;
}}
.cls-notepad scrolledwindow, .cls-notepad viewport {{
    background: transparent;
}}
.notepad-tab {{
    padding: 3px 4px 3px 10px;
    border-radius: {small_radius}px;
    background: alpha({fg}, 0.05);
    color: {muted};
    transition: {transition};
}}
.notepad-tab:hover {{
    background: alpha({fg}, 0.09);
}}
.notepad-tab.active {{
    background: alpha({primary}, 0.20);
    color: {fg};
}}
.notepad-tab .notepad-rename {{
    min-height: 0;
    padding: 0 6px;
    font-size: {size}px;
}}
.notepad-tab-close {{
    min-height: 0;
    min-width: 0;
    padding: 2px;
    border: none;
    border-radius: 999px;
    box-shadow: none;
    background: none;
    color: {muted};
    -gtk-icon-size: 12px;
}}
.notepad-tab-close:hover {{
    background: alpha({fg}, 0.14);
    color: {fg};
}}
.notepad-tab-close.confirm {{
    background: {urgent};
    color: {on_primary};
}}
.cls-notepad .notepad-editor {{
    background: alpha({container}, 0.55);
    border-radius: {radius}px;
}}
.notepad-text, .notepad-text > text {{
    background: transparent;
    color: {fg};
    caret-color: {primary};
    font-family: {text_font};
    font-size: {text_size};
}}
.notepad-text > text > selection {{
    background: alpha({primary}, 0.35);
}}
.notepad-footer {{
    color: {muted};
    font-size: {small}px;
    font-feature-settings: "tnum";
}}
.notepad-footer .flash {{
    color: {fg};
}}
.notepad-conflict {{
    padding: 6px 6px 6px 12px;
    border-radius: {radius}px;
    background: alpha({urgent}, 0.18);
}}
.notepad-button {{
    min-height: 0;
    padding: 4px 12px;
    border: none;
    border-radius: {small_radius}px;
    box-shadow: none;
    background: alpha({fg}, 0.10);
    color: {fg};
}}
.notepad-button:hover {{
    background: alpha({fg}, 0.18);
}}
.cls-notepad .notepad-find entry {{
    min-height: 32px;
    font-size: {size}px;
}}
"#,
        fg = t.on_surface,
        muted = t.muted,
        primary = t.primary,
        on_primary = t.on_primary,
        urgent = t.urgent,
        surface = t.surface,
        size = scaled_font,
        small = (scaled_font * 0.9).round(),
        radius = t.radius,
        small_radius = small_radius(t.radius),
    );
}

/// Battery, network, volume, media and tray widgets, and the tray's menus.
fn service_widgets_css(css: &mut String, config: &Config) {
    let t = &config.theme;
    let _ = write!(
        css,
        r#"
.bar-button {{
    min-width: 0;
    min-height: 0;
    padding: 4px;
    border: none;
    box-shadow: none;
    background: transparent;
    border-radius: 999px;
    color: {fg};
}}
.bar-button:hover {{
    background: alpha({fg}, 0.12);
}}
.updates-count {{
    font-weight: {weight};
    font-feature-settings: "tnum";
}}
.updates-button.has-updates image {{
    color: {primary};
}}
.updates-row {{
    padding: 5px 8px;
    border-radius: 8px;
}}
.updates-row:hover {{
    background: alpha({fg}, 0.06);
}}
.updates-name {{
    font-weight: bold;
}}
.updates-source {{
    padding: 1px 8px;
    border-radius: 999px;
    background: alpha({primary}, 0.18);
    font-size: 0.85em;
}}
.battery label, .audio label, .network-widget label {{
    font-weight: {weight};
    font-feature-settings: "tnum";
}}
.battery.charging image {{
    color: {primary};
}}
.battery.warning {{
    color: mix({fg}, {urgent}, 0.5);
}}
.battery.critical {{
    color: {urgent};
}}
.audio.muted, .network-widget.offline {{
    color: {muted};
}}
.media .media-title {{
    font-weight: {weight};
}}
.media.paused .media-title {{
    color: {muted};
}}
.media .media-control {{
    padding: 2px;
}}
.tray {{
    padding: 0;
}}
.tray .tray-item {{
    padding: 3px;
}}
.tray .tray-item.attention {{
    background: alpha({urgent}, 0.22);
}}
popover.cls-tray-menu > contents {{
    background: alpha({surface}, 0.96);
    color: {fg};
    border-radius: {radius}px;
    border: 1px solid alpha({outline}, 0.16);
    padding: 6px;
    font-family: {font};
    font-size: {size}px;
}}
popover.cls-tray-menu modelbutton {{
    padding: 4px 10px;
    border-radius: {small_radius}px;
    min-height: 0;
}}
popover.cls-tray-menu modelbutton:hover, popover.cls-tray-menu modelbutton:selected {{
    background: alpha({fg}, 0.10);
}}
popover.cls-tray-menu modelbutton:disabled {{
    color: {muted};
}}
popover.cls-tray-menu separator {{
    margin: 4px 6px;
    background: alpha({fg}, 0.12);
}}
"#,
        fg = t.on_surface,
        muted = t.muted,
        primary = t.primary,
        urgent = t.urgent,
        surface = t.surface,
        outline = t.outline,
        font = t.font_family,
        size = t.font_size,
        weight = t.font_weight,
        radius = t.radius,
        small_radius = small_radius(t.radius),
    );
}

fn notifications_css(css: &mut String, config: &Config) {
    let t = &config.theme;
    let n = &config.notifications;
    let ms = t.effective_animation_ms();
    let ease = t.animation_effect.timing_function();
    let transition = if ms == 0 { "none".to_owned() } else { format!("all {ms}ms {ease}") };
    let n_blur = blur_rule(config, n.opacity.clamp(0.0, 1.0));
    let _ = write!(
        css,
        r#"
/* ---- Notifications ---- */
window.cls-notifications, window.cls-notification-center {{
    background: transparent;
}}
.cls-notifications, .cls-notification-center {{
    color: {fg};
    font-family: {font};
    font-size: {size}px;
}}
.cls-notifications .notification {{
    margin: 4px 0;
}}
.notification {{
    background: alpha({surface}, {opacity});
    {n_blur}
    border: {border}px solid alpha({outline}, 0.14);
    border-radius: {big_radius}px;
    padding: 10px 12px 12px 14px;
    transition: {transition};
}}
.notification:hover {{
    border-color: alpha({primary}, 0.45);
}}
.notification.critical {{
    border: 1px solid alpha({urgent}, 0.85);
    box-shadow: inset 3px 0 0 {urgent};
}}
.notification .app-name, .notification .age {{
    color: {muted};
    font-size: {small}px;
}}
.notification .summary {{
    font-weight: bold;
}}
.notification .body {{
    color: alpha({fg}, 0.86);
}}
.notification .body link {{
    color: {primary};
}}
.notification .image {{
    border-radius: {radius}px;
}}
.notification button {{
    min-width: 0;
    min-height: 0;
    border: none;
    box-shadow: none;
    color: {fg};
    transition: {transition};
}}
.notification .close {{
    padding: 2px;
    border-radius: 999px;
    background: transparent;
    color: {muted};
}}
.notification .close:hover {{
    background: alpha({fg}, 0.12);
    color: {fg};
}}
.notification .actions {{
    margin-top: 4px;
}}
.notification .actions button {{
    background: alpha({fg}, 0.08);
    border-radius: {radius}px;
    padding: 6px 10px;
}}
.notification .actions button:hover {{
    background: alpha({primary}, 0.3);
}}
.notification progressbar trough, .notification progressbar progress {{
    min-height: 6px;
    border-radius: 3px;
    border: none;
}}
.notification progressbar trough {{
    background: alpha({fg}, 0.12);
}}
.notification progressbar progress {{
    background: {primary};
}}
.notification progressbar.timeout {{
    margin: 6px -2px -4px -4px;
}}
.notification progressbar.timeout trough, .notification progressbar.timeout progress {{
    min-height: 2px;
}}

.cls-notification-center .center {{
    background: alpha({surface}, {opacity});
    {n_blur}
    border: {border}px solid alpha({outline}, 0.14);
    border-radius: {big_radius}px;
    padding: 14px;
}}
.cls-notification-center .notification {{
    background: alpha({fg}, 0.06);
    backdrop-filter: none;
    border-color: transparent;
}}
.cls-notification-center .notification:hover {{
    border-color: alpha({primary}, 0.45);
}}
.cls-notification-center .title {{
    font-size: {big}px;
    font-weight: bold;
}}
.cls-notification-center .dnd-label, .cls-notification-center .empty {{
    color: {muted};
    font-size: {small}px;
}}
.cls-notification-center .empty {{
    padding: 32px 0;
}}
.cls-notification-center .clear {{
    min-height: 0;
    padding: 4px 12px;
    border: none;
    box-shadow: none;
    border-radius: {radius}px;
    background: alpha({fg}, 0.08);
    color: {fg};
}}
.cls-notification-center .clear:hover {{
    background: alpha({fg}, 0.14);
}}
.cls-notification-center switch {{
    border: none;
    background: alpha({fg}, 0.18);
}}
.cls-notification-center switch:checked {{
    background: {primary};
}}
.cls-notification-center switch slider {{
    background: {muted};
    border: none;
    box-shadow: none;
}}
.cls-notification-center switch:checked slider {{
    background: {on_primary};
}}
.cls-notification-center scrolledwindow, .cls-notification-center viewport {{
    background: transparent;
}}

.notifications-button {{
    min-width: 0;
    min-height: 0;
    padding: 4px;
    border: none;
    box-shadow: none;
    background: transparent;
    border-radius: 999px;
    color: {fg};
}}
.notifications-button:hover {{
    background: alpha({fg}, 0.12);
}}
.notifications-button .count {{
    font-size: {small}px;
    font-weight: bold;
    font-feature-settings: "tnum";
    color: {primary};
}}
.notifications-button.dnd {{
    color: {muted};
}}
.notifications-button.inactive {{
    opacity: 0.5;
}}
"#,
        fg = t.on_surface,
        muted = t.muted,
        primary = t.primary,
        on_primary = t.on_primary,
        urgent = t.urgent,
        surface = t.surface,
        outline = t.outline,
        font = t.font_family,
        size = t.font_size,
        small = (t.font_size * 0.9).round(),
        big = t.font_size + 2.0,
        radius = t.radius,
        big_radius = big_radius(t.radius),
        opacity = n.opacity.clamp(0.0, 1.0),
        border = if n.border { 1 } else { 0 },
    );
}

fn popup_surfaces_css(css: &mut String, config: &Config) {
    let t = &config.theme;
    let o = &config.osd;
    let pm = &config.power_menu;
    let ov = &config.overview;
    let scaled_font = t.font_size * t.font_scale.clamp(0.75, 1.5);
    let panel_opacity = t.panel_opacity.clamp(0.2, 1.0);
    let pm_opacity = pm.opacity.clamp(0.2, 1.0);
    let ov_opacity = ov.opacity.clamp(0.2, 1.0);
    let border_w = t.border_width.min(4);
    let pm_border = if pm.border { border_w.max(1) } else { 0 };
    let ov_border = if ov.border { border_w.max(1) } else { 0 };
    let border_a = t.border_opacity.clamp(0.0, 1.0);
    let shadow = if t.shadow { "0 8px 24px rgba(0, 0, 0, 0.30)" } else { "none" };
    let ms = t.effective_animation_ms();
    let ease = t.animation_effect.timing_function();
    let transition = if ms == 0 { "none".to_owned() } else { format!("all {ms}ms {ease}") };
    let d_scale = t.density.padding_scale();
    let pad = (14.0 * d_scale).round() as u32;
    let card_pad = (10.0 * d_scale).round() as u32;
    let osd_blur = blur_rule(config, o.opacity.clamp(0.0, 1.0));
    let panel_blur = blur_rule(config, panel_opacity);
    let pm_blur = blur_rule(config, pm_opacity);
    let ov_blur = blur_rule(config, ov_opacity);
    let _ = write!(
        css,
        r#"
/* ---- OSD ---- */
.cls-osd .osd {{
    background: alpha({surface}, {osd_opacity});
    {osd_blur}
    border: {osd_border}px solid alpha({outline}, {border_a:.2});
    border-radius: {big_radius}px;
    box-shadow: {shadow};
    padding: 12px 16px;
}}
.cls-osd .osd-title {{
    font-weight: bold;
    color: {fg};
}}
.cls-osd .osd-value {{
    color: {muted};
    font-feature-settings: "tnum";
}}
.cls-osd .osd-bar trough, .cls-osd .osd-bar progress {{
    min-height: 6px;
    border-radius: 3px;
    border: none;
}}
.cls-osd .osd-bar trough {{
    background: alpha({fg}, 0.14);
}}
.cls-osd .osd-bar progress {{
    background: {primary};
}}

/* ---- Bar Flyouts, Control Center, Power Menu, Process Monitor, Screenshot ---- */
.cls-flyout .flyout, .cls-control-center .control-center, .cls-processes .process-monitor, .cls-notepad .notepad, .cls-dash .dash, .cls-screenshot .screenshot-card {{
    background: alpha({surface}, {panel_opacity:.2});
    {panel_blur}
    border: {border_w}px solid alpha({outline}, {border_a:.2});
    border-radius: {big_radius}px;
    box-shadow: {shadow};
    padding: {pad}px;
}}
.cls-screenshot .screenshot-thumb {{
    border-radius: {radius}px;
    border: 1px solid alpha({outline}, 0.14);
}}
.cls-power-menu .power-menu {{
    background: alpha({surface}, {pm_opacity:.2});
    {pm_blur}
    border: {pm_border}px solid alpha({outline}, {border_a:.2});
    border-radius: {big_radius}px;
    box-shadow: {shadow};
    padding: {pad}px;
}}

/* ---- Workspace Overview (SUPER + Tab) ---- */
.cls-overview .overview {{
    background: alpha({surface}, {ov_opacity:.2});
    {ov_blur}
    border: {ov_border}px solid alpha({outline}, {border_a:.2});
    border-radius: {big_radius}px;
    box-shadow: {shadow};
    padding: {pad}px;
}}
.cls-overview scrolledwindow, .cls-overview viewport {{
    background: transparent;
}}
.overview-ws {{
    background: alpha({fg}, 0.045);
    border: 1px solid alpha({outline}, 0.12);
    border-radius: {radius}px;
    padding: 8px;
    transition: {transition};
}}
.overview-ws:hover {{
    background: alpha({fg}, 0.08);
    border-color: alpha({outline}, 0.28);
}}
.overview-ws.active {{
    border-color: alpha({primary}, 0.65);
    background: alpha({primary}, 0.08);
}}
.overview-ws.selected {{
    border-color: {primary};
    box-shadow: inset 0 0 0 1px alpha({primary}, 0.75);
}}
.overview-ws.drop-hover {{
    border-color: {primary};
    background: alpha({primary}, 0.20);
}}
.overview-ws-title {{
    font-weight: bold;
    font-size: {small}px;
}}
.overview-canvas {{
    border-radius: {small_radius}px;
    background: alpha({surface}, 0.75);
    border: 1px solid alpha({outline}, 0.10);
}}
.overview-wallpaper {{
    opacity: 0.62;
}}
.overview-wallpaper-empty {{
    background: alpha({surface}, 0.65);
}}
.overview-empty-icon {{
    color: {muted};
    opacity: 0.55;
}}
.overview-win {{
    border-radius: {small_radius}px;
    border: 1px solid alpha({outline}, 0.24);
    background: alpha({surface}, 0.88);
    box-shadow: 0 3px 10px rgba(0, 0, 0, 0.35);
    transition: {transition};
}}
.overview-win:hover {{
    border-color: alpha({primary}, 0.85);
}}
.overview-win.focused {{
    border: 2px solid {primary};
}}
.overview-win-simple {{
    background: alpha({fg}, 0.08);
}}
.overview-win-bar {{
    background: alpha({surface}, 0.82);
    padding: 3px 6px;
    border-top: 1px solid alpha({outline}, 0.10);
}}
.overview-win-title {{
    font-size: {tiny}px;
    font-weight: 600;
    color: {fg};
}}
.overview-win-close {{
    min-width: 18px;
    min-height: 18px;
    padding: 2px;
    border: none;
    box-shadow: none;
    border-radius: {icon_btn_radius}px;
    background: alpha({surface}, 0.75);
    color: {fg};
    opacity: 0.75;
    -gtk-icon-size: 11px;
    transition: {transition};
}}
.overview-win-close:hover {{
    opacity: 1.0;
    background: {urgent};
    color: {on_primary};
}}
.overview-icon-card {{
    padding: 8px 10px;
    border-radius: {small_radius}px;
    background: alpha({surface}, 0.72);
    border: 1px solid alpha({outline}, 0.14);
    transition: {transition};
}}
.overview-icon-card:hover {{
    background: alpha({fg}, 0.12);
    border-color: alpha({primary}, 0.7);
}}
.overview-icon-card.focused {{
    border-color: {primary};
    background: alpha({primary}, 0.16);
}}
.overview-footer {{
    color: {muted};
    font-size: {small}px;
    margin-top: 2px;
}}
.flyout-header {{
    margin-bottom: 4px;
}}
.flyout-header-badge {{
    min-width: 34px;
    min-height: 34px;
    border-radius: {tile_radius}px;
    background: alpha({primary}, 0.16);
    border: 1px solid alpha({primary}, 0.24);
    color: {primary};
}}
.flyout-title {{
    font-size: {big}px;
    font-weight: bold;
}}
.flyout-subtitle {{
    color: {muted};
    font-size: {small}px;
    font-feature-settings: "tnum";
}}
.flyout-card {{
    background: alpha({fg}, 0.045);
    border: 1px solid alpha({outline}, 0.11);
    border-radius: {radius}px;
    padding: {card_pad}px;
}}
.flyout-stat-pill {{
    background: alpha({fg}, 0.06);
    border: 1px solid alpha({outline}, 0.09);
    border-radius: {small_radius}px;
    padding: 4px 8px;
    font-size: {tiny}px;
    color: {muted};
    font-feature-settings: "tnum";
}}
.flyout-big {{
    font-size: {huge}px;
    font-weight: bold;
    font-feature-settings: "tnum";
}}
.flyout-clock-time {{
    font-size: {clock_hero}px;
    font-weight: bold;
    font-feature-settings: "tnum";
    letter-spacing: 0.5px;
}}
.flyout-muted {{
    color: {muted};
    font-size: {small}px;
    font-feature-settings: "tnum";
}}
.flyout-section {{
    font-size: {small}px;
    font-weight: bold;
    color: {muted};
    letter-spacing: 0.2px;
    margin-top: 2px;
}}
.flyout-tab, .cc-pill, .cc-power-btn {{
    min-height: 0;
    padding: 6px 12px;
    border: 1px solid alpha({outline}, 0.08);
    box-shadow: none;
    border-radius: {small_radius}px;
    background: alpha({fg}, 0.06);
    color: {fg};
    transition: {transition};
}}
.flyout-tab:hover, .cc-pill:hover, .cc-power-btn:hover {{
    background: alpha({fg}, 0.12);
    border-color: alpha({outline}, 0.16);
}}
.flyout-tab:checked, .flyout-tab.active {{
    background: {primary};
    border-color: {primary};
    color: {on_primary};
    font-weight: bold;
}}
.cls-flyout .flyout entry {{
    min-height: 32px;
    font-size: inherit;
}}
/* The Wi-Fi list's scrollbar sits beside the rows: slim, no track. */
.wifi-list scrollbar {{
    background: transparent;
    border: none;
    margin-left: 4px;
}}
.wifi-list scrollbar slider {{
    min-width: 4px;
    min-height: 24px;
    margin: 0;
    border: none;
    border-radius: 999px;
    background: alpha({fg}, 0.22);
}}
.wifi-list scrollbar slider:hover {{
    background: alpha({fg}, 0.36);
}}
.flyout-error {{
    color: {urgent};
    font-size: {small}px;
}}
.cc-power-btn.confirm, .flyout-tab.confirm {{
    background: {urgent};
    color: {on_primary};
    font-weight: bold;
}}
.cls-bar .cpu, .cls-bar .memory, .cls-bar .vram, .cls-bar .clock {{
    font-feature-settings: "tnum";
}}
.flyout-bar trough, .flyout-bar progress,
.flyout-core-bar trough, .flyout-core-bar progress {{
    min-height: 6px;
    border-radius: {bar_radius}px;
    border: none;
}}
.flyout-core-bar trough, .flyout-core-bar progress {{
    min-height: 4px;
}}
.flyout-bar trough, .flyout-core-bar trough {{
    background: alpha({fg}, 0.12);
}}
.flyout-bar progress, .flyout-core-bar progress {{
    background: {primary};
}}
.flyout-bar.accent-secondary progress {{
    background: {secondary};
}}
.flyout-bar.accent-tertiary progress {{
    background: {tertiary};
}}
.flyout-core-label {{
    font-size: {tiny}px;
    color: {muted};
    font-feature-settings: "tnum";
}}
.flyout-proc-row {{
    padding: 4px 8px;
    border-radius: {small_radius}px;
    background: alpha({fg}, 0.04);
    transition: {transition};
}}
.flyout-proc-row:hover {{
    background: alpha({fg}, 0.08);
}}
.flyout-item, .flyout-action {{
    min-height: 0;
    padding: 8px 11px;
    border: 1px solid transparent;
    box-shadow: none;
    border-radius: {small_radius}px;
    background: alpha({fg}, 0.05);
    color: {fg};
    transition: {transition};
}}
.flyout-item:hover, .flyout-action:hover {{
    background: alpha({fg}, 0.11);
    border-color: alpha({outline}, 0.12);
}}
.flyout-item.active {{
    background: alpha({primary}, 0.20);
    border: 1px solid alpha({primary}, 0.55);
}}
.flyout-icon-btn, .cc-icon-btn {{
    min-width: 0;
    min-height: 0;
    padding: 7px;
    border: 1px solid alpha({outline}, 0.08);
    box-shadow: none;
    border-radius: {icon_btn_radius}px;
    background: alpha({fg}, 0.06);
    color: {fg};
    transition: {transition};
}}
.flyout-icon-btn:hover, .cc-icon-btn:hover {{
    background: alpha({fg}, 0.14);
    border-color: alpha({outline}, 0.18);
}}
.flyout-icon-btn.primary {{
    background: {primary};
    border-color: {primary};
    color: {on_primary};
}}
calendar.flyout-calendar {{
    background: transparent;
    border: none;
    box-shadow: none;
    color: {fg};
    font-feature-settings: "tnum";
    padding: 2px;
}}
calendar.flyout-calendar > header {{
    background: transparent;
    border: none;
    border-bottom: 1px solid alpha({outline}, 0.12);
    padding: 2px 2px 8px 2px;
    margin-bottom: 4px;
    color: {fg};
}}
calendar.flyout-calendar > header > button {{
    min-width: 26px;
    min-height: 26px;
    padding: 2px 6px;
    border: 1px solid transparent;
    border-radius: {small_radius}px;
    background: transparent;
    color: {fg};
    box-shadow: none;
    transition: {transition};
}}
calendar.flyout-calendar > header > button:hover {{
    background: alpha({fg}, 0.10);
    border-color: alpha({outline}, 0.14);
}}
calendar.flyout-calendar > header > button:active {{
    background: alpha({primary}, 0.22);
    color: {primary};
}}
calendar.flyout-calendar > grid {{
    margin-top: 2px;
}}
calendar.flyout-calendar > grid > label {{
    padding: 5px 4px;
    margin: 1px;
    border-radius: {small_radius}px;
    border: 1px solid transparent;
    transition: {transition};
}}
calendar.flyout-calendar > grid > label.day-name {{
    color: {muted};
    font-size: {tiny}px;
    font-weight: bold;
    padding-bottom: 6px;
}}
calendar.flyout-calendar > grid > label.week-number {{
    color: alpha({muted}, 0.65);
    font-size: {tiny}px;
}}
calendar.flyout-calendar > grid > label.day-number {{
    color: {fg};
}}
calendar.flyout-calendar > grid > label.day-number:hover {{
    background: alpha({fg}, 0.10);
}}
calendar.flyout-calendar > grid > label.day-number.other-month {{
    color: alpha({muted}, 0.40);
}}
calendar.flyout-calendar > grid > label.day-number.today {{
    background: alpha({primary}, 0.16);
    border-color: alpha({primary}, 0.45);
    color: {primary};
    font-weight: bold;
}}
calendar.flyout-calendar > grid > label.day-number:selected {{
    background: {primary};
    border-color: {primary};
    color: {on_primary};
    font-weight: bold;
}}

.cc-header-meta {{
    color: {muted};
    font-size: {small}px;
}}
.cc-toggle {{
    min-height: 0;
    padding: 10px 12px;
    border: none;
    box-shadow: none;
    border-radius: {radius}px;
    background: alpha({fg}, 0.08);
    color: {fg};
    transition: {transition};
}}
.cc-toggle:hover {{
    background: alpha({fg}, 0.14);
}}
.cc-toggle.active {{
    background: {primary};
    color: {on_primary};
}}
.cc-toggle-title {{
    font-weight: bold;
    font-size: {size}px;
}}
.cc-toggle-sub {{
    font-size: {tiny}px;
    opacity: 0.8;
}}
.cc-card {{
    background: alpha({fg}, 0.045);
    border: 1px solid alpha({outline}, 0.11);
    border-radius: {radius}px;
    padding: 10px 12px;
}}
.cc-media-title {{
    font-weight: bold;
}}
.cls-flyout scale trough, .cls-control-center scale trough {{
    min-height: 6px;
    border-radius: {bar_radius}px;
    background: alpha({fg}, 0.15);
}}
.cls-flyout scale highlight, .cls-control-center scale highlight {{
    background: {primary};
    border-radius: {bar_radius}px;
}}
.cls-flyout scale slider, .cls-control-center scale slider {{
    min-width: 14px;
    min-height: 14px;
    border-radius: {slider_radius}px;
    background: {fg};
    border: none;
    box-shadow: none;
}}

/* ---- Power Menu & Process Monitor ---- */
.power-tile {{
    min-height: 0;
    padding: 14px 10px;
    border-radius: {radius}px;
    border: 1px solid alpha({outline}, 0.10);
    background: alpha({fg}, 0.06);
    color: {fg};
    box-shadow: none;
    transition: {transition};
}}
.power-tile:hover {{
    background: alpha({fg}, 0.12);
}}
.power-tile.selected {{
    border-color: {primary};
    background: alpha({primary}, 0.18);
}}
.power-tile.confirm {{
    border-color: {urgent};
    background: alpha({urgent}, 0.28);
}}
.power-tile-label {{
    font-weight: bold;
}}

.cls-processes scrolledwindow, .cls-processes viewport {{
    background: transparent;
}}
.proc-row {{
    padding: 5px 8px;
    border-radius: {small_radius}px;
    background: alpha({fg}, 0.04);
}}
.proc-row:hover {{
    background: alpha({fg}, 0.08);
}}
.proc-kill-btn {{
    min-height: 0;
    padding: 3px 10px;
    border-radius: {small_radius}px;
    border: none;
    box-shadow: none;
    background: alpha({fg}, 0.08);
    color: {fg};
    font-size: {small}px;
    transition: {transition};
}}
.proc-kill-btn:hover {{
    background: alpha({urgent}, 0.25);
}}
.proc-kill-btn.confirm {{
    background: {urgent};
    color: {on_primary};
    font-weight: bold;
}}
"#,
        fg = t.on_surface,
        muted = t.muted,
        primary = t.primary,
        secondary = rgb_to_hex(shift_hue(parse_hex_rgb(&t.primary).unwrap_or((0.54, 0.71, 0.98)), 44.0)),
        tertiary = rgb_to_hex(shift_hue(parse_hex_rgb(&t.primary).unwrap_or((0.54, 0.71, 0.98)), -44.0)),
        on_primary = t.on_primary,
        urgent = t.urgent,
        surface = t.surface,
        outline = t.outline,
        size = scaled_font,
        small = (scaled_font * 0.9).round(),
        tiny = (scaled_font * 0.8).round(),
        big = scaled_font + 2.0,
        huge = scaled_font + 6.0,
        clock_hero = (scaled_font * 1.9).round(),
        radius = t.radius,
        small_radius = small_radius(t.radius),
        big_radius = big_radius(t.radius),
        bar_radius = if t.radius == 0 { 0 } else { 3 },
        slider_radius = if t.radius == 0 { 0 } else { 7 },
        tile_radius = t.radius.min(10),
        icon_btn_radius = if t.radius == 0 && t.pill_radius == 0 { 0 } else { t.pill_radius.min(999) },
        transition = transition,
        osd_opacity = o.opacity.clamp(0.0, 1.0),
        osd_border = if o.border { border_w.max(1) } else { 0 },
        panel_opacity = panel_opacity,
        pm_opacity = pm_opacity,
        pm_border = pm_border,
        ov_opacity = ov_opacity,
        ov_border = ov_border,
        pad = pad,
        card_pad = card_pad,
        border_w = border_w,
        border_a = border_a,
        shadow = shadow,
    );

    if ms > 0 {
        let op_ms = ((ms as f32) * 0.72).round() as u32;
        let exit_ms = ms.min(190);
        let exit_op_ms = ((exit_ms as f32) * 0.85).round() as u32;
        let (off, scale_str) = match t.animation_effect {
            AnimationEffect::Standard => (14, " scale(0.95)"),
            AnimationEffect::Directional => (26, ""),
            AnimationEffect::Slide => (36, ""),
            AnimationEffect::Depth => (18, " scale(0.86)"),
            AnimationEffect::Fluid => (18, " scale(0.92)"),
            AnimationEffect::Elastic => (24, " scale(0.88)"),
            AnimationEffect::Zoom => (0, " scale(0.84)"),
            AnimationEffect::Fade => (0, ""),
        };
        let exit_off = off.max(if t.animation_effect == AnimationEffect::Fade || t.animation_effect == AnimationEffect::Zoom { 0 } else { 24 });
        let _ = write!(
            css,
            r#"
/* ---- Surface entrance & slide-out exit animations ---- */
.cls-osd .osd,
.cls-launcher .launcher,
.cls-flyout .flyout,
.cls-notification-center .center,
.cls-overview .overview,
.cls-control-center .control-center,
.cls-power-menu .power-menu,
.cls-processes .process-monitor,
.cls-notepad .notepad,
.cls-dash .dash {{
    opacity: 1;
    transform: none;
    transition: transform {ms}ms {ease}, opacity {op_ms}ms ease-out;
}}
.cls-osd.entering .osd,
.cls-launcher.entering .launcher,
.cls-flyout.entering .flyout,
.cls-notification-center.entering .center,
.cls-overview.entering .overview,
.cls-control-center.entering .control-center,
.cls-power-menu.entering .power-menu,
.cls-processes.entering .process-monitor,
.cls-notepad.entering .notepad,
.cls-dash.entering .dash {{
    opacity: 0;
}}
.cls-osd.leaving .osd,
.cls-launcher.leaving .launcher,
.cls-flyout.leaving .flyout,
.cls-notification-center.leaving .center,
.cls-overview.leaving .overview,
.cls-control-center.leaving .control-center,
.cls-power-menu.leaving .power-menu,
.cls-processes.leaving .process-monitor,
.cls-notepad.leaving .notepad,
.cls-dash.leaving .dash {{
    opacity: 0;
    backdrop-filter: none;
    transition: transform {exit_ms}ms cubic-bezier(0.4, 0.0, 1.0, 1.0), opacity {exit_op_ms}ms ease-in;
}}
"#
        );
        if off > 0 || !scale_str.is_empty() {
            let dirs: [(&str, i32, i32, i32, i32); 9] = [
                ("from-center", 0, (off / 2).max(if scale_str.is_empty() { 0 } else { 10 }), 0, -((exit_off / 2).max(16))),
                ("from-top", 0, -off, 0, -exit_off),
                ("from-bottom", 0, off, 0, exit_off),
                ("from-left", -off, 0, -exit_off, 0),
                ("from-right", off, 0, exit_off, 0),
                ("from-top-left", -off / 2, -off, -exit_off / 2, -exit_off),
                ("from-top-right", off / 2, -off, exit_off / 2, -exit_off),
                ("from-bottom-left", -off / 2, off, -exit_off / 2, exit_off),
                ("from-bottom-right", off / 2, off, exit_off / 2, exit_off),
            ];
            for (cls, dx, dy, ex, ey) in dirs {
                let enter_tr = format!("translate({dx}px, {dy}px){scale_str}");
                let leave_tr = if t.animation_effect == AnimationEffect::Zoom {
                    "scale(0.86)".to_owned()
                } else {
                    format!("translate({ex}px, {ey}px){scale_str}")
                };
                let _ = write!(
                    css,
                    r#"
.cls-osd.{cls}.entering .osd,
.cls-launcher.{cls}.entering .launcher,
.cls-flyout.{cls}.entering .flyout,
.cls-notification-center.{cls}.entering .center,
.cls-overview.{cls}.entering .overview,
.cls-control-center.{cls}.entering .control-center,
.cls-power-menu.{cls}.entering .power-menu,
.cls-processes.{cls}.entering .process-monitor,
.cls-notepad.{cls}.entering .notepad,
.cls-dash.{cls}.entering .dash {{
    transform: {enter_tr};
}}
.cls-osd.{cls}.leaving .osd,
.cls-launcher.{cls}.leaving .launcher,
.cls-flyout.{cls}.leaving .flyout,
.cls-notification-center.{cls}.leaving .center,
.cls-overview.{cls}.leaving .overview,
.cls-control-center.{cls}.leaving .control-center,
.cls-power-menu.{cls}.leaving .power-menu,
.cls-processes.{cls}.leaving .process-monitor,
.cls-notepad.{cls}.leaving .notepad,
.cls-dash.{cls}.leaving .dash {{
    transform: {leave_tr};
}}
"#
                );
            }
        }
    }
}

fn dock_base_css(css: &mut String, config: &Config) {
    let t = &config.theme;
    let ms = t.effective_animation_ms();
    let ease = t.animation_effect.timing_function();
    let transition = if ms == 0 { "none".to_owned() } else { format!("all {ms}ms {ease}") };
    let c = &t.colors;
    let dock_ind = CustomColors::pick(&c.dock_indicator, &t.primary);
    let _ = write!(
        css,
        r#"
/* ---- Docks ---- */
window.cls-dock {{
    background: transparent;
}}
/* Not quite nothing: GTK skips frames with nothing to draw (and Hyprland's blur ignores
   pixels this transparent). */
window.cls-dock.hidden, window.cls-reservation {{
    background: rgba(0, 0, 0, 0.004);
}}
.cls-dock {{
    color: {fg};
    font-family: {font};
    font-size: {size}px;
}}
.cls-dock .dock-item {{
    border-radius: {radius}px;
    padding: 2px;
    transition: {transition};
}}
.cls-dock .dock-item.drop-target {{
    background: alpha({dock_ind}, 0.28);
}}
.cls-dock.top .dock-indicator, .cls-dock.bottom .dock-indicator {{
    min-height: 4px;
}}
.cls-dock.left .dock-indicator, .cls-dock.right .dock-indicator {{
    min-width: 4px;
}}
.cls-dock .dock-dot {{
    min-width: 4px;
    min-height: 4px;
    border-radius: 999px;
    background: alpha({fg}, 0.55);
}}
.cls-dock .dock-line {{
    border-radius: 999px;
    background: alpha({fg}, 0.55);
}}
.cls-dock.top .dock-line, .cls-dock.bottom .dock-line {{
    min-width: 18px;
    min-height: 3px;
}}
.cls-dock.left .dock-line, .cls-dock.right .dock-line {{
    min-width: 3px;
    min-height: 18px;
}}
.cls-dock .dock-item.active .dock-dot, .cls-dock .dock-item.active .dock-line {{
    background: {dock_ind};
}}
.cls-dock .dock-count {{
    font-size: {small}px;
    font-weight: bold;
    min-width: 14px;
    border-radius: 999px;
}}
.cls-dock .dock-item.active .dock-count {{
    color: {dock_ind};
}}
.cls-dock .dock-separator {{
    background: alpha({fg}, 0.18);
    min-width: 1px;
    min-height: 1px;
}}
.cls-dock.top .dock-separator, .cls-dock.bottom .dock-separator {{
    margin: 8px 2px;
}}
.cls-dock.left .dock-separator, .cls-dock.right .dock-separator {{
    margin: 2px 8px;
}}
popover.cls-dock-menu > contents {{
    background: alpha({surface}, 0.96);
    color: {fg};
    border-radius: {radius}px;
    border: 1px solid alpha({outline}, 0.16);
    padding: 6px;
    font-family: {font};
    font-size: {size}px;
}}
popover.cls-dock-menu button {{
    padding: 4px 10px;
    border-radius: {small_radius}px;
    min-height: 0;
}}
popover.cls-dock-menu .dock-menu-title {{
    font-weight: bold;
    padding: 2px 10px 4px;
}}
popover.cls-dock-menu separator {{
    margin: 4px 6px;
    background: alpha({fg}, 0.12);
}}
"#,
        fg = t.on_surface,
        surface = t.surface,
        outline = t.outline,
        font = t.font_family,
        size = t.font_size,
        small = (t.font_size * 0.75).round(),
        radius = t.radius,
        small_radius = small_radius(t.radius),
    );
}

fn dock_css(css: &mut String, config: &Config, dock: &Dock) {
    let t = &config.theme;
    let c = &t.colors;
    let id = format!("#dock-{}", dock.name);
    let dock_bg = CustomColors::pick(&c.dock_bg, &t.surface);
    let dock_border_col = CustomColors::pick(&c.dock_border, &t.outline);
    let border = if dock.border {
        format!("1px solid alpha({dock_border_col}, 0.16)")
    } else if !c.dock_border.trim().is_empty() {
        format!("1px solid {}", c.dock_border.trim())
    } else {
        "none".to_owned()
    };
    let opacity = dock.opacity.clamp(0.0, 1.0);
    let dock_blur = blur_rule(config, opacity);
    let _ = write!(
        css,
        r#"
{id} .dock {{
    background: alpha({dock_bg}, {opacity});
    {dock_blur}
    border-radius: {radius}px;
    border: {border};
    padding: {padding}px;
}}
"#,
        radius = big_radius(t.radius),
        padding = dock.padding,
    );
    // Hiding slides the whole dock past the screen edge (overshooting is harmless).
    let away = (dock.margin + 2 * dock.padding + dock.icon_size + 40) as f32;
    let away = match dock.edge {
        Edge::Bottom => format!("translateY({away}px)"),
        Edge::Top => format!("translateY(-{away}px)"),
        Edge::Left => format!("translateX(-{away}px)"),
        Edge::Right => format!("translateX({away}px)"),
    };
    let ms = t.effective_animation_ms();
    let ease = t.animation_effect.timing_function();
    let slide = if ms == 0 {
        "none".to_owned()
    } else {
        format!("transform {ms}ms {ease}, opacity {ms}ms ease-out")
    };
    let _ = write!(
        css,
        r#"
{id} .dock-frame {{
    transition: {slide};
}}
{id}.hidden .dock-frame {{
    transform: {away};
    opacity: 0;
}}
{id}.hidden .dock {{
    backdrop-filter: none;
}}
"#
    );
    if dock.magnify && ms > 0 {
        // Grow from the screen edge: scale around the centre, then shift by half the growth.
        let scale = dock.magnify_scale.clamp(1.0, 2.0);
        let shift = (scale - 1.0) * dock.icon_size as f32 / 2.0;
        let shift = match dock.edge {
            Edge::Bottom => format!("translateY(-{shift:.1}px)"),
            Edge::Top => format!("translateY({shift:.1}px)"),
            Edge::Left => format!("translateX({shift:.1}px)"),
            Edge::Right => format!("translateX(-{shift:.1}px)"),
        };
        let _ = write!(
            css,
            r#"
{id} .dock-icon {{
    transition: transform {ms}ms {ease};
}}
{id} .dock-item:hover .dock-icon {{
    transform: {shift} scale({scale});
}}
"#,
        );
    } else {
        let _ = write!(css, "\n{id} .dock-item:hover {{ background: alpha({}, 0.10); }}\n", t.on_surface);
    }
}

fn bar_css(css: &mut String, config: &Config, bar: &Bar) {
    let t = &config.theme;
    let c = &t.colors;
    let id = format!("#bar-{}", bar.name);
    let bar_opacity = bar.opacity.clamp(0.0, 1.0);
    let bar_bg = CustomColors::pick(&c.bar_bg, &t.surface);
    let background = if bar.no_background {
        "transparent".to_owned()
    } else {
        format!("alpha({bar_bg}, {bar_opacity})")
    };
    let bar_fg_line = if c.bar_fg.trim().is_empty() {
        String::new()
    } else {
        format!("\n    color: {};", c.bar_fg.trim())
    };
    let bar_blur = if bar.no_background { "" } else { blur_rule(config, bar_opacity) };
    let radius = if bar.square_corners || bar.style == cls_config::BarStyle::Full { 0 } else { t.radius };
    let border_col = CustomColors::pick(&c.bar_border, t.color(&bar.border_color));
    let border = if bar.border {
        format!("{}px solid alpha({border_col}, {})", bar.border_width, bar.border_opacity.clamp(0.0, 1.0))
    } else if !c.bar_border.trim().is_empty() {
        format!("1px solid {}", c.bar_border.trim())
    } else {
        "none".to_owned()
    };
    let (pad_v, pad_h) = if bar.edge.is_vertical() { (bar.padding, 0) } else { (0, bar.padding) };
    let font = t.font_size * bar.font_scale.clamp(0.5, 3.0);
    let _ = write!(
        css,
        r#"
{id} .bar-body {{
    background: {background};{bar_fg_line}
    {bar_blur}
    border-radius: {radius}px;
    border: {border};
    padding: {pad_v}px {pad_h}px;
    font-size: {font}px;
}}
{id}.hidden .bar-body {{
    backdrop-filter: none;
}}
"#
    );
    if !c.bar_fg.trim().is_empty() {
        let fg = c.bar_fg.trim();
        let _ = write!(css, "\n{id} .bar-button, {id} .bar-body label {{ color: {fg}; }}\n");
    }
    if bar.widget_style == WidgetStyle::Pills {
        let (wp_v, wp_h) = if bar.edge.is_vertical() { (bar.widget_padding, 2) } else { (2, bar.widget_padding) };
        let w_opacity = bar.widget_opacity.clamp(0.0, 1.0);
        let w_blur = if bar.no_background { blur_rule(config, w_opacity) } else { "" };
        let pill_bg = if c.bar_pill_bg.trim().is_empty() {
            format!("alpha(mix({}, {}, 0.16), {w_opacity})", t.surface, t.on_surface)
        } else {
            format!("alpha({}, {w_opacity})", c.bar_pill_bg.trim())
        };
        let _ = write!(
            css,
            r#"
{id} .widget:not(.separator-widget):not(.spacer-widget) {{
    background: {pill_bg};
    {w_blur}
    border-radius: {radius}px;
    padding: {wp_v}px {wp_h}px;
    margin: 4px 0;
}}
{id}.vertical .widget:not(.separator-widget):not(.spacer-widget) {{
    margin: 0 4px;
}}
"#,
            radius = small_radius(t.radius),
        );
    } else {
        let (wp_v, wp_h) = if bar.edge.is_vertical() { (bar.widget_padding / 2, 0) } else { (0, bar.widget_padding / 2) };
        let _ = write!(css, "\n{id} .widget:not(.separator-widget) {{ padding: {wp_v}px {wp_h}px; }}\n");
    }
}

/// Per-widget and per-panel colour overrides from `[theme.colors]`.
/// Emitted last so user overrides always win over both Matugen and static presets while
/// keeping every surface's configured opacity, blur, and Low Power / Gaming opaque state intact.
fn custom_colors_css(css: &mut String, config: &Config) {
    let t = &config.theme;
    let c = &t.colors;
    if c.is_all_default() {
        return;
    }
    let small_r = small_radius(t.radius);
    let panel_op = t.panel_opacity.clamp(0.2, 1.0);
    let panel_blur = blur_rule(config, panel_op);
    let pill_op = config.bars.first().map_or(0.90, |b| b.widget_opacity.clamp(0.0, 1.0));

    let _ = writeln!(css, "\n/* ---- Custom per-surface & per-widget colour overrides ---- */");

    // Separator
    if !c.separator.trim().is_empty() {
        let _ = write!(css, ".cls-bar .separator-widget {{ background: {}; }}\n", c.separator.trim());
    }

    // Workspaces
    if !c.workspaces_empty_fg.trim().is_empty() {
        let _ = write!(css, ".cls-bar .workspaces button {{ color: {}; }}\n", c.workspaces_empty_fg.trim());
    }
    if !c.workspaces_occupied_fg.trim().is_empty() {
        let _ = write!(css, ".cls-bar .workspaces button.occupied {{ color: {}; }}\n", c.workspaces_occupied_fg.trim());
    }
    if !c.workspaces_active_bg.trim().is_empty() || !c.workspaces_active_fg.trim().is_empty() {
        let bg = c.workspaces_active_bg.trim();
        let fg = c.workspaces_active_fg.trim();
        match t.workspace_indicator {
            WorkspaceIndicator::Pill => {
                if !bg.is_empty() {
                    let _ = write!(css, ".cls-bar .workspaces button.focused {{ background: {bg}; }}\n");
                }
                if !fg.is_empty() {
                    let _ = write!(css, ".cls-bar .workspaces button.focused {{ color: {fg}; }}\n");
                }
            }
            WorkspaceIndicator::Underline => {
                if !bg.is_empty() {
                    let _ = write!(
                        css,
                        ".cls-bar .workspaces button.focused {{ background: alpha({bg}, 0.16); border-bottom-color: {bg}; }}\n\
                         .cls-bar.vertical .workspaces button.focused {{ border-right-color: {bg}; }}\n"
                    );
                }
                if !fg.is_empty() {
                    let _ = write!(css, ".cls-bar .workspaces button.focused {{ color: {fg}; }}\n");
                }
            }
            WorkspaceIndicator::Box => {
                if !bg.is_empty() {
                    let _ = write!(
                        css,
                        ".cls-bar .workspaces button.focused {{ background: alpha({bg}, 0.22); border-color: {bg}; }}\n"
                    );
                }
                if !fg.is_empty() {
                    let _ = write!(css, ".cls-bar .workspaces button.focused {{ color: {fg}; }}\n");
                }
            }
        }
    }
    if !c.workspaces_urgent_bg.trim().is_empty() {
        let u = c.workspaces_urgent_bg.trim();
        let _ = write!(css, ".cls-bar .workspaces button.urgent {{ background: {u}; color: {}; }}\n", t.on_primary);
    }

    // Helper for standard bar widgets (text/icon colour + optional pill background).
    let widget_override = |css: &mut String, sel: &str, fg: &str, bg: &str| {
        let fg = fg.trim();
        let bg = bg.trim();
        if !fg.is_empty() {
            let _ = write!(
                css,
                ".cls-bar {sel}, .cls-bar {sel} label, .cls-bar {sel} image, .cls-bar {sel} button {{ color: {fg}; }}\n"
            );
        }
        if !bg.is_empty() {
            let _ = write!(
                css,
                ".cls-bar {sel} {{ background: alpha({bg}, {pill_op}); border-radius: {small_r}px; }}\n"
            );
        }
    };

    widget_override(css, ".clock-button", &c.clock_fg, &c.clock_bg);
    widget_override(css, ".window-title", &c.window_title_fg, &c.window_title_bg);
    widget_override(css, ".cpu", &c.cpu_fg, &c.cpu_bg);
    widget_override(css, ".memory", &c.memory_fg, &c.memory_bg);
    widget_override(css, ".vram", &c.vram_fg, &c.vram_bg);
    widget_override(css, ".battery", &c.battery_fg, &c.battery_bg);
    if !c.battery_charging.trim().is_empty() {
        let col = c.battery_charging.trim();
        let _ = write!(css, ".cls-bar .battery.charging, .cls-bar .battery.charging label, .cls-bar .battery.charging image {{ color: {col}; }}\n");
    }
    if !c.battery_low.trim().is_empty() {
        let col = c.battery_low.trim();
        let _ = write!(css, ".cls-bar .battery.low, .cls-bar .battery.low label, .cls-bar .battery.low image, .cls-bar .battery.critical, .cls-bar .battery.critical label, .cls-bar .battery.critical image {{ color: {col}; }}\n");
    }
    widget_override(css, ".network-widget", &c.network_fg, &c.network_bg);
    widget_override(css, ".bluetooth-widget", &c.bluetooth_fg, &c.bluetooth_bg);
    widget_override(css, ".audio", &c.audio_fg, &c.audio_bg);
    widget_override(css, ".media", &c.media_fg, &c.media_bg);
    widget_override(css, ".notifications-button", &c.notifications_bell_fg, &c.notifications_bell_bg);
    widget_override(css, ".control-center-button", &c.control_center_btn_fg, &c.control_center_btn_bg);
    widget_override(css, ".launcher-button", &c.launcher_btn_fg, &c.launcher_btn_bg);
    widget_override(css, ".clipboard-button", &c.clipboard_btn_fg, &c.clipboard_btn_bg);
    widget_override(css, ".notepad-button", &c.notepad_btn_fg, &c.notepad_btn_bg);
    widget_override(css, ".updates-button", &c.updates_fg, &c.updates_bg);
    if !c.tray_bg.trim().is_empty() {
        let _ = write!(
            css,
            ".cls-bar .tray {{ background: alpha({}, {pill_op}); border-radius: {small_r}px; }}\n",
            c.tray_bg.trim()
        );
    }

    // ---- Panels & Overlays (preserving each surface's opacity & blur!) ----
    let surface_override = |css: &mut String, sel: &str, bg: &str, fg: &str, border: &str, opacity: f32, blur: &str| {
        let bg = bg.trim();
        let fg = fg.trim();
        let border = border.trim();
        if bg.is_empty() && fg.is_empty() && border.is_empty() {
            return;
        }
        let _ = write!(css, "{sel} {{\n");
        if !bg.is_empty() {
            let _ = write!(css, "    background: alpha({bg}, {opacity});\n    {blur}\n");
        }
        if !fg.is_empty() {
            let _ = write!(css, "    color: {fg};\n");
        }
        if !border.is_empty() {
            let _ = write!(css, "    border-color: {border};\n");
        }
        let _ = writeln!(css, "}}");
    };

    surface_override(css, ".cls-flyout .flyout", &c.flyout_bg, &c.flyout_fg, &c.flyout_border, panel_op, panel_blur);
    surface_override(css, ".cls-control-center .control-center", &c.control_center_bg, &c.control_center_fg, "", panel_op, panel_blur);
    if !c.control_center_accent.trim().is_empty() {
        let a = c.control_center_accent.trim();
        let _ = write!(
            css,
            ".cls-control-center .cc-toggle.active {{ background: {a}; border-color: {a}; }}\n\
             .cls-control-center scale highlight {{ background: {a}; }}\n"
        );
    }

    let l_op = config.launcher.opacity.clamp(0.0, 1.0);
    surface_override(css, ".cls-launcher .launcher", &c.launcher_bg, &c.launcher_fg, "", l_op, blur_rule(config, l_op));
    if !c.launcher_accent.trim().is_empty() {
        let a = c.launcher_accent.trim();
        let _ = write!(
            css,
            ".cls-launcher .launcher entry:focus-within {{ border-color: {a}; }}\n\
             .cls-launcher .launcher list row:selected, .cls-launcher .launcher flowboxchild:selected {{ background: alpha({a}, 0.28); border-color: {a}; }}\n"
        );
    }

    let ov_op = config.overview.opacity.clamp(0.0, 1.0);
    surface_override(css, ".cls-overview .overview", &c.overview_bg, &c.overview_fg, "", ov_op, blur_rule(config, ov_op));
    if !c.overview_accent.trim().is_empty() {
        let a = c.overview_accent.trim();
        let _ = write!(
            css,
            ".cls-overview .ov-ws-card.active {{ border-color: {a}; }}\n\
             .cls-overview .ov-win-card:hover, .cls-overview .ov-win-card.focused {{ border-color: {a}; }}\n"
        );
    }

    let sw_op = config.switcher.opacity.clamp(0.0, 1.0);
    surface_override(css, ".cls-switcher .switcher", &c.switcher_bg, &c.switcher_fg, "", sw_op, blur_rule(config, sw_op));
    if !c.switcher_accent.trim().is_empty() {
        let a = c.switcher_accent.trim();
        let _ = write!(css, ".cls-switcher .switcher-item.selected {{ background: alpha({a}, 0.28); border-color: {a}; }}\n");
    }

    let osd_op = config.osd.opacity.clamp(0.0, 1.0);
    surface_override(css, ".cls-osd .osd", &c.osd_bg, &c.osd_fg, "", osd_op, blur_rule(config, osd_op));
    if !c.osd_accent.trim().is_empty() {
        let a = c.osd_accent.trim();
        let _ = write!(css, ".cls-osd .osd progressbar progress {{ background: {a}; }}\n");
    }

    let n_op = config.notifications.opacity.clamp(0.0, 1.0);
    let n_blur = blur_rule(config, n_op);
    surface_override(css, ".cls-notifications .notification, .cls-notification-center .center", &c.notification_bg, &c.notification_fg, "", n_op, n_blur);
    if !c.notification_urgent.trim().is_empty() {
        let u = c.notification_urgent.trim();
        let _ = write!(css, ".cls-notifications .notification.critical {{ border-color: {u}; }}\n");
    }

    let pm_op = config.power_menu.opacity.clamp(0.0, 1.0);
    surface_override(css, ".cls-power-menu .power-menu", &c.power_menu_bg, &c.power_menu_fg, "", pm_op, blur_rule(config, pm_op));
    surface_override(css, ".cls-processes .process-monitor", &c.process_monitor_bg, &c.process_monitor_fg, "", panel_op, panel_blur);
    surface_override(css, ".cls-clipboard .clipboard", &c.clipboard_bg, &c.clipboard_fg, "", panel_op, panel_blur);
    surface_override(css, ".cls-notepad .notepad", &c.notepad_bg, &c.notepad_fg, "", panel_op, panel_blur);
    surface_override(css, ".cls-dash .dash", &c.dash_bg, &c.dash_fg, "", panel_op, panel_blur);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_bar_bg_preserves_blur_and_turns_opaque_in_low_power() {
        let mut cfg = Config::default();
        cfg.hyprland.blur = true;
        cfg.bars[0].opacity = 0.72;
        cfg.theme.colors.bar_bg = "#000000".into();
        cfg.theme.colors.clock_fg = "#aaffcc".into();

        let normal_css = generate(&cfg);
        assert!(normal_css.contains("background: alpha(#000000, 0.72);"));
        assert!(normal_css.contains("backdrop-filter: blur(12px);"));
        assert!(normal_css.contains(".cls-bar .clock-button"));
        assert!(normal_css.contains("color: #aaffcc;"));

        let lp_cfg = crate::modes::apply_profile_to_config(&cfg, &cls_config::ModeProfile::low_power_default());
        let lp_css = generate(&lp_cfg);
        assert!(lp_css.contains("background: alpha(#000000, 1);"));
        assert!(!lp_css.contains("backdrop-filter: blur(12px);"));
    }
}
