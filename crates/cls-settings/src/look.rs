//! Dresses the settings window in the CLS theme: the palette (Matugen's when it's on), the
//! panel opacity, corner radius and font. The window is see-through like the rest of the
//! shell and asks Hyprland to blur what's behind it. Re-applied on every edit.

use cls_config::{Config, Theme, ThemeColors};
use gtk4 as gtk;

thread_local! {
    static PROVIDER: gtk::CssProvider = {
        let provider = gtk::CssProvider::new();
        provider.connect_parsing_error(|_, section, error| eprintln!("cls-settings: CSS {}: {error}", section.to_str()));
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        provider
    };
}

/// Style the window for `config`; `dark` is the resolved theme mode.
pub fn apply(config: &Config, dark: bool) {
    let css = css(&palette(config, dark), adw::minor_version() >= 6, config.hyprland.blur);
    PROVIDER.with(|p| p.load_from_string(&css));
}

/// The colours the shell itself uses right now.
fn palette(config: &Config, dark: bool) -> Theme {
    let mut theme = config.theme.clone();
    match config.matugen.enabled.then(ThemeColors::load_cached).flatten() {
        Some(colors) => theme.use_colors(&colors),
        None => theme.adapt_static(dark),
    }
    theme
}

fn css(t: &Theme, variables: bool, blur_enabled: bool) -> String {
    let (s, f, p) = (&t.surface, &t.on_surface, &t.primary);
    let opacity = t.panel_opacity.clamp(0.2, 1.0);
    let tint = t.surface_tint.clamp(0.0, 0.35);
    let colors = [
        ("window_bg_color", format!("alpha({s}, {opacity:.2})")),
        ("window_fg_color", f.clone()),
        // Only the window background carries the opacity. Layers on top are thin tints of
        // the text colour (over the window they give the same colour as `mix()` did); as
        // translucent fills they stacked up to an almost opaque window with no blur showing.
        ("view_bg_color", format!("alpha({f}, {:.3})", tint / 2.0)),
        ("view_fg_color", f.clone()),
        ("headerbar_bg_color", "transparent".into()),
        ("headerbar_backdrop_color", "transparent".into()),
        ("headerbar_fg_color", f.clone()),
        ("headerbar_border_color", format!("alpha({}, 0.12)", t.outline)),
        ("headerbar_shade_color", "transparent".into()),
        ("sidebar_bg_color", format!("alpha({f}, 0.05)")),
        ("sidebar_backdrop_color", format!("alpha({f}, 0.05)")),
        ("sidebar_fg_color", f.clone()),
        ("sidebar_border_color", format!("alpha({}, 0.12)", t.outline)),
        ("sidebar_shade_color", "transparent".into()),
        ("card_bg_color", format!("alpha({f}, {:.3})", tint.max(0.05))),
        ("card_fg_color", f.clone()),
        ("card_shade_color", "alpha(black, 0.07)".into()),
        // Popovers are surfaces of their own that Hyprland doesn't blur: keep them solid.
        ("popover_bg_color", format!("mix({s}, {f}, 0.06)")),
        ("popover_fg_color", f.clone()),
        ("dialog_bg_color", format!("mix({s}, {f}, 0.04)")),
        ("dialog_fg_color", f.clone()),
        ("accent_bg_color", p.clone()),
        ("accent_fg_color", t.on_primary.clone()),
        ("accent_color", p.clone()),
        ("destructive_bg_color", t.urgent.clone()),
        ("destructive_color", t.urgent.clone()),
        ("border_color", format!("alpha({}, 0.15)", t.outline)),
    ];
    let mut out = String::new();
    if variables {
        // libadwaita 1.6+ reads CSS variables.
        out.push_str(":root {\n");
        for (name, value) in &colors {
            out.push_str(&format!("  --{}: {value};\n", name.replace('_', "-")));
        }
        out.push_str("}\n");
    } else {
        for (name, value) in &colors {
            out.push_str(&format!("@define-color {name} {value};\n"));
        }
    }
    let radius = t.radius.min(24);
    let font = if t.font_family.trim().is_empty() { String::new() } else { format!("font-family: {};", t.font_family) };
    // GTK 4.24 binds ext-background-effect for every window but sends a blur region only for
    // `backdrop-filter: blur()`. Without one, Hyprland 0.57 blurs nothing behind it. The radius
    // is ignored: Hyprland uses its own blur settings.
    let blur = if blur_enabled && opacity < 0.995 { "backdrop-filter: blur(12px);" } else { "" };
    out.push_str(&format!(
        r#"
window {{ {font} {blur} }}
.boxed-list, .card, list.boxed-list {{ border-radius: {radius}px; }}
.boxed-list > row:first-child, list.boxed-list > row:first-child {{
    border-top-left-radius: {radius}px; border-top-right-radius: {radius}px;
}}
.boxed-list > row:last-child, list.boxed-list > row:last-child {{
    border-bottom-left-radius: {radius}px; border-bottom-right-radius: {radius}px;
}}
.settings-sidebar row:selected {{ background-color: alpha({p}, 0.24); }}
.settings-sidebar row:selected:hover {{ background-color: alpha({p}, 0.30); }}
button.reset-button {{
    min-width: 26px;
    min-height: 26px;
    padding: 0;
    color: alpha(currentColor, 0.7);
}}
button.reset-button:hover {{ color: {p}; }}
.settings-sidebar {{ background: none; }}
.settings-sidebar > row {{ padding: 6px 8px; border-radius: {row_radius}px; }}
.settings-sidebar-gap {{ margin: 5px 10px; background: alpha({outline}, 0.18); }}
.floating-sidebar {{ background-color: mix({s}, {f}, 0.05); }}
/* Search: a found option lights up, then fades back. */
.search-fade {{ transition: background-color 600ms ease-out; }}
row.search-hit, preferencesgroup.search-hit {{ background-color: alpha({p}, 0.26); }}
preferencesgroup.search-fade {{ border-radius: {row_radius}px; }}
.settings-icon {{ min-width: 32px; min-height: 32px; border-radius: {tile_radius}px; }}
/* The dock icon is the bar icon upside down: a bar along the bottom edge. */
.settings-icon-dock image {{ -gtk-icon-transform: rotate(180deg); }}
"#,
        outline = t.outline,
        row_radius = t.radius.min(14),
        tile_radius = t.radius.min(10),
    ));
    for group in crate::sidebar::GROUPS {
        out.push_str(&format!(".settings-icon-{} {{ background-color: {}; color: {}; }}\n", group.id, group.tile, group.ink));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_palette_and_opacity() {
        let mut theme = Theme::default();
        theme.panel_opacity = 0.5;
        theme.primary = "#ff0000".into();
        let css = css(&theme, true, true);
        assert!(css.contains(&format!("--window-bg-color: alpha({}, 0.50);", theme.surface)));
        assert!(css.contains("--accent-bg-color: #ff0000;"));
        let old = css_old(&theme);
        assert!(old.contains("@define-color accent_bg_color #ff0000;"));
        assert!(!old.contains(":root"));
    }

    fn css_old(theme: &Theme) -> String {
        css(theme, false, true)
    }
}
