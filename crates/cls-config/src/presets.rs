//! Built-in presets: colour palettes and bar layouts. Applying a preset only touches the
//! part of the config it is about, so a layout preset keeps your colours and vice versa.

use crate::{Bar, BarStyle, Config, Edge, LauncherView, WidgetKind, WidgetStyle};

#[derive(Debug, Clone, Copy)]
pub struct ThemePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub surface: &'static str,
    pub on_surface: &'static str,
    pub muted: &'static str,
    pub primary: &'static str,
    pub on_primary: &'static str,
    pub urgent: &'static str,
    pub outline: &'static str,
}

/// The first entry is the default theme.
pub const THEMES: [ThemePreset; 7] = [
    ThemePreset {
        id: "ocean",
        name: "Ocean (default)",
        surface: "#12131a",
        on_surface: "#e4e2ec",
        muted: "#8f8d9c",
        primary: "#a6c8ff",
        on_primary: "#0b1d33",
        urgent: "#ffb4ab",
        outline: "#ffffff",
    },
    ThemePreset {
        id: "rose",
        name: "Rose",
        surface: "#1a1215",
        on_surface: "#f0dee3",
        muted: "#a08a90",
        primary: "#ffb1c8",
        on_primary: "#3d0f20",
        urgent: "#ffb4ab",
        outline: "#ffffff",
    },
    ThemePreset {
        id: "forest",
        name: "Forest",
        surface: "#111611",
        on_surface: "#dfe5d9",
        muted: "#8b9586",
        primary: "#a6d394",
        on_primary: "#11380a",
        urgent: "#ffb4ab",
        outline: "#ffffff",
    },
    ThemePreset {
        id: "amber",
        name: "Amber",
        surface: "#17130e",
        on_surface: "#ede1d5",
        muted: "#9d9185",
        primary: "#ffb870",
        on_primary: "#3b2000",
        urgent: "#ffb4ab",
        outline: "#ffffff",
    },
    ThemePreset {
        id: "lavender",
        name: "Lavender",
        surface: "#14121a",
        on_surface: "#e6e0ee",
        muted: "#948d9f",
        primary: "#cfbcff",
        on_primary: "#2a1660",
        urgent: "#ffb4ab",
        outline: "#ffffff",
    },
    ThemePreset {
        id: "amoled",
        name: "Amoled Noir",
        surface: "#000000",
        on_surface: "#f2f2f2",
        muted: "#8a8a8a",
        primary: "#ffffff",
        on_primary: "#000000",
        urgent: "#ff6b6b",
        outline: "#ffffff",
    },
    ThemePreset {
        id: "light",
        name: "Paper (light)",
        surface: "#f7f5fb",
        on_surface: "#1b1b21",
        muted: "#6d6a78",
        primary: "#3d5ba9",
        on_primary: "#ffffff",
        urgent: "#ba1a1a",
        outline: "#000000",
    },
];

pub fn apply_theme(config: &mut Config, preset: &ThemePreset) {
    let t = &mut config.theme;
    t.surface = preset.surface.into();
    t.on_surface = preset.on_surface.into();
    t.muted = preset.muted.into();
    t.primary = preset.primary.into();
    t.on_primary = preset.on_primary.into();
    t.urgent = preset.urgent.into();
    t.outline = preset.outline.into();
}

#[derive(Debug, Clone, Copy)]
pub struct LayoutPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub apply: fn(&mut Config),
}

pub const LAYOUTS: [LayoutPreset; 7] = [
    LayoutPreset {
        id: "top",
        name: "Top bar",
        description: "One floating bar at the top (the default).",
        apply: |c| c.bars = vec![Bar::default()],
    },
    LayoutPreset {
        id: "bottom",
        name: "Bottom bar",
        description: "One floating bar at the bottom.",
        apply: |c| c.bars = vec![Bar::new("main", Edge::Bottom)],
    },
    LayoutPreset {
        id: "left",
        name: "Vertical left",
        description: "A slim full-height bar on the left.",
        apply: |c| {
            let mut bar = Bar::new("main", Edge::Left);
            bar.style = BarStyle::Full;
            c.bars = vec![bar];
        },
    },
    LayoutPreset {
        id: "dms",
        name: "DMS-like",
        description: "Top bar with widget pills, like DankMaterialShell's default.",
        apply: |c| {
            let mut bar = Bar::default();
            bar.widget_style = WidgetStyle::Pills;
            bar.opacity = 0.5;
            bar.spacing = 6;
            c.bars = vec![bar];
        },
    },
    LayoutPreset {
        id: "dock",
        name: "Dock + top bar",
        description: "Top bar plus a bottom dock that gets out of the way of windows.",
        apply: |c| {
            c.bars = vec![Bar::default()];
            let pinned = c.docks.first().map(|d| d.pinned.clone()).unwrap_or_default();
            c.docks = vec![crate::Dock { pinned, ..crate::Dock::default() }];
        },
    },
    LayoutPreset {
        id: "minimal",
        name: "Minimal",
        description: "Workspaces and a clock, no background.",
        apply: |c| {
            let mut bar = Bar::default();
            bar.no_background = true;
            bar.start = vec![WidgetKind::Workspaces];
            bar.center = Vec::new();
            bar.end = vec![WidgetKind::Clock];
            c.bars = vec![bar];
        },
    },
    LayoutPreset {
        id: "low-end",
        name: "Low-end",
        description: "Software rendering, no animations, list launcher that frees memory when closed.",
        apply: |c| {
            c.performance.renderer = crate::Renderer::Cairo;
            c.theme.reduce_motion = true;
            c.launcher.view = LauncherView::List;
            c.launcher.unload_on_close = true;
            for bar in &mut c.bars {
                bar.start.retain(|w| !matches!(w, WidgetKind::Cpu | WidgetKind::Memory | WidgetKind::Vram));
                bar.center.retain(|w| !matches!(w, WidgetKind::Cpu | WidgetKind::Memory | WidgetKind::Vram));
                bar.end.retain(|w| !matches!(w, WidgetKind::Cpu | WidgetKind::Memory | WidgetKind::Vram));
            }
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_gives_a_valid_config() {
        for layout in LAYOUTS {
            let mut config = Config::default();
            (layout.apply)(&mut config);
            assert!(config.validate().is_empty(), "{}: {:?}", layout.id, config.validate());
        }
        for theme in THEMES {
            let mut config = Config::default();
            apply_theme(&mut config, &theme);
            assert_eq!(config.theme.primary, theme.primary);
        }
    }
}
