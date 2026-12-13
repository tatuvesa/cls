//! CLS configuration schema.
//!
//! This crate is the single source of truth for every user-facing option. The shell,
//! the Hyprland generator and the settings app all read from these types, so an option
//! only has to be defined once. Every struct uses `#[serde(default)]`, which means a config
//! file only needs the keys the user actually wants to change.
//!
//! Many options mirror DankMaterialShell's settings (bar opacity, widget pills, launcher
//! view mode, ...). Only options the shell actually implements live here.

pub mod presets;
mod apps;
mod colors;
mod displays;
mod extras;
mod input;
mod matugen;
mod modes;
mod night_light;
mod notifications;
mod osd;
mod power;
mod widgets;
mod zones;
pub use apps::{AppOverride, Autostart, Clipboard, IconRule, WindowMode, WindowRule, exact_regex, glob_match, valid_effect_name};
pub use colors::CustomColors;
pub use displays::{DisplayProfile, Displays, GAMUTS, MODE_KEYWORDS, Output, TRANSFORMS, VRR_MODES, logical_size, parse_mode, parse_position, scale_presets};
pub use extras::{Dash, DashTab, Notepad, NotepadEdge, NotepadMode, Updates};
pub use input::Input;
pub use matugen::{Matugen, MatugenMode, MatugenScheme, ThemeColors, matugen_cache_path};
pub use modes::{ModeProfile, Modes, SystemMode, active_mode_state_path, read_active_mode};
pub use night_light::{NightLight, NightLightMode, parse_hhmm};
pub use notifications::{NotificationRule, Notifications, PopupPosition};
pub use osd::{Osd, OsdPosition};
pub use power::{POWER_MENU_ACTIONS, Power, PowerMenu, SuspendAction};
pub use widgets::{AudioWidget, BatteryWidget, BluetoothWidget, MediaWidget, NetworkWidget, TrayWidget};
pub use zones::{CustomLayout, Span, ZONE_ACTIONS, ZoneGrid, ZoneLayout, Zones};

use std::path::{Path, PathBuf};

/// For values in `WindowRule::extra`.
pub use toml;

use serde::{Deserialize, Serialize};

/// Bumped whenever a breaking change to the file format needs a migration.
pub const CONFIG_VERSION: u32 = 1;

/// Prefix of every layer-shell namespace CLS creates (`cls-bar-main`, `cls-launcher`, ...).
/// Hyprland layer rules match on this, e.g. blur for `^cls-.*`.
pub const NAMESPACE_PREFIX: &str = "cls";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not read {path}: {source}")]
    Read { path: PathBuf, source: std::io::Error },
    #[error("could not write {path}: {source}")]
    Write { path: PathBuf, source: std::io::Error },
    #[error("invalid config in {path}: {source}")]
    Parse { path: PathBuf, source: toml::de::Error },
    #[error("could not serialize config: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub theme: Theme,
    /// Login greeter / lockscreen (`cls-greeter`) appearance overrides.
    pub greeter: Greeter,
    pub workspaces: Workspaces,
    pub widgets: Widgets,
    pub launcher: Launcher,
    pub switcher: Switcher,
    /// Workspace overview (`SUPER + Tab`).
    pub overview: Overview,
    pub zones: Zones,
    /// Monitor modes, positions and colour. Written to cls.lua only when `managed`.
    pub displays: Displays,
    /// Native Wayland night light / colour temperature (`wlr-gamma-control`).
    pub night_light: NightLight,
    pub notifications: Notifications,
    pub wallpaper: Wallpaper,
    pub hyprland: Hyprland,
    pub performance: Performance,
    /// Clipboard history (SUPER + V).
    pub clipboard: Clipboard,
    /// Scratch notes (SUPER + SHIFT + N).
    pub notepad: Notepad,
    /// Wallpaper browser and media page (SUPER + Y).
    pub dash: Dash,
    /// Package update checks for the `updates` widget.
    pub updates: Updates,
    /// Starting apps with the session (XDG autostart).
    pub autostart: Autostart,
    /// Wallpaper-derived Material You colours (`matugen`).
    pub matugen: Matugen,
    /// Hyprland keyboard, mouse and touchpad settings (opt-in).
    pub input: Input,
    /// Power profiles, battery alerts and idle sleep/lock timers.
    pub power: Power,
    /// Low Power and Gaming modes (live power, wallpaper, animation, and shader switches).
    pub modes: Modes,
    /// Standalone power menu (`SUPER + X`).
    pub power_menu: PowerMenu,
    /// On-screen display for volume, brightness and power profiles.
    pub osd: Osd,
    /// Keybinds written into the generated Hyprland file. Workspace binds are separate
    /// (`hyprland.workspace_binds`).
    pub keybinds: Vec<Keybind>,
    /// Any number of bars, on any edge, on any set of monitors.
    pub bars: Vec<Bar>,
    /// Docks: pinned and running apps. None by default; add one in settings or with the
    /// "Dock + top bar" layout preset.
    pub docks: Vec<Dock>,
    /// Window rules written into cls.lua (Settings → Applications).
    pub window_rules: Vec<WindowRule>,
    /// Icons for windows whose class has no fitting app.
    pub icon_rules: Vec<IconRule>,
    /// Per-app launch options and looks, by desktop id: `[apps."firefox.desktop"]`.
    pub apps: std::collections::BTreeMap<String, AppOverride>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            theme: Theme::default(),
            greeter: Greeter::default(),
            workspaces: Workspaces::default(),
            widgets: Widgets::default(),
            launcher: Launcher::default(),
            switcher: Switcher::default(),
            overview: Overview::default(),
            zones: Zones::default(),
            displays: Displays::default(),
            night_light: NightLight::default(),
            notifications: Notifications::default(),
            wallpaper: Wallpaper::default(),
            hyprland: Hyprland::default(),
            performance: Performance::default(),
            clipboard: Clipboard::default(),
            notepad: Notepad::default(),
            dash: Dash::default(),
            updates: Updates::default(),
            autostart: Autostart::default(),
            matugen: Matugen::default(),
            input: Input::default(),
            power: Power::default(),
            modes: Modes::default(),
            power_menu: PowerMenu::default(),
            osd: Osd::default(),
            keybinds: default_keybinds(),
            bars: vec![Bar::default()],
            docks: Vec::new(),
            window_rules: Vec::new(),
            icon_rules: Vec::new(),
            apps: std::collections::BTreeMap::new(),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------------------

/// How dark/light mode is decided across CLS, `cls-settings`, and Matugen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    /// Follow the desktop portal / `org.gnome.desktop.interface` `color-scheme`.
    #[default]
    System,
    /// Decide automatically from the current wallpaper (`matugen -m smart` / luminance).
    Auto,
    Dark,
    Light,
}

impl ThemeMode {
    pub const ALL: [(ThemeMode, &'static str); 4] = [
        (ThemeMode::System, "System"),
        (ThemeMode::Auto, "Auto"),
        (ThemeMode::Dark, "Dark"),
        (ThemeMode::Light, "Light"),
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "System",
            ThemeMode::Auto => "Auto",
            ThemeMode::Dark => "Dark",
            ThemeMode::Light => "Light",
        }
    }
}

/// How the active/focused workspace is highlighted in the bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceIndicator {
    #[default]
    Pill,
    Underline,
    Box,
}

impl WorkspaceIndicator {
    pub const ALL: [(WorkspaceIndicator, &'static str); 3] = [
        (WorkspaceIndicator::Pill, "Pill"),
        (WorkspaceIndicator::Underline, "Underline"),
        (WorkspaceIndicator::Box, "Rounded box"),
    ];
}

/// DMS animation speed presets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnimationSpeed {
    None,
    Short,
    #[default]
    Medium,
    Long,
    Custom,
}

impl AnimationSpeed {
    pub const ALL: [(AnimationSpeed, &'static str); 5] = [
        (AnimationSpeed::None, "Off"),
        (AnimationSpeed::Short, "Short (150 ms)"),
        (AnimationSpeed::Medium, "Medium (240 ms)"),
        (AnimationSpeed::Long, "Long (420 ms)"),
        (AnimationSpeed::Custom, "Custom"),
    ];

    pub fn duration_ms(self, custom_ms: u32) -> u32 {
        match self {
            AnimationSpeed::None => 0,
            AnimationSpeed::Short => 150,
            AnimationSpeed::Medium => 240,
            AnimationSpeed::Long => 420,
            AnimationSpeed::Custom => custom_ms.clamp(0, 1500),
        }
    }
}

/// Animation effect / motion curve for panels, launcher, flyouts, OSD and modals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnimationEffect {
    /// Material 3 scale-in + subtle directional rise.
    #[default]
    Standard,
    /// Pure slide from anchor edge without scaling.
    Directional,
    /// Sweeping directional slide in and out.
    Slide,
    /// Deeper scale pop + slide.
    Depth,
    /// Expressive spring overshoot + gentle slide.
    Fluid,
    /// Playful bouncy elastic spring + scale.
    Elastic,
    /// Centered smooth scale zoom without slide.
    Zoom,
    /// Opacity fade only, no movement.
    Fade,
}

impl AnimationEffect {
    pub const ALL: [(AnimationEffect, &'static str); 8] = [
        (AnimationEffect::Standard, "Standard (M3)"),
        (AnimationEffect::Directional, "Directional slide"),
        (AnimationEffect::Slide, "Sweeping slide"),
        (AnimationEffect::Depth, "Depth pop"),
        (AnimationEffect::Fluid, "Fluid spring"),
        (AnimationEffect::Elastic, "Elastic bounce"),
        (AnimationEffect::Zoom, "Smooth zoom"),
        (AnimationEffect::Fade, "Fade only"),
    ];

    pub fn timing_function(self) -> &'static str {
        match self {
            AnimationEffect::Standard | AnimationEffect::Directional => "cubic-bezier(0.2, 0.0, 0.0, 1.0)",
            AnimationEffect::Slide => "cubic-bezier(0.16, 1.0, 0.3, 1.0)",
            AnimationEffect::Depth | AnimationEffect::Zoom => "cubic-bezier(0.16, 1.0, 0.3, 1.0)",
            AnimationEffect::Fluid => "cubic-bezier(0.22, 1.18, 0.36, 1.0)",
            AnimationEffect::Elastic => "cubic-bezier(0.34, 1.32, 0.64, 1.0)",
            AnimationEffect::Fade => "ease-out",
        }
    }
}

/// DMS interface density presets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Spacious,
    #[default]
    Comfortable,
    Compact,
    Dense,
}

impl Density {
    pub const ALL: [(Density, &'static str); 4] = [
        (Density::Spacious, "Spacious"),
        (Density::Comfortable, "Comfortable"),
        (Density::Compact, "Compact"),
        (Density::Dense, "Dense"),
    ];

    pub fn padding_scale(self) -> f32 {
        match self {
            Density::Spacious => 1.25,
            Density::Comfortable => 1.0,
            Density::Compact => 0.80,
            Density::Dense => 0.65,
        }
    }
}

/// Colours follow Material naming, like DMS: `surface` is the background, `primary` the
/// accent, `on_*` the text drawn on top of them. Colours are CSS colours (`#rrggbb`,
/// `rgb()`, names); opacity is set separately where it matters (bar, launcher).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub mode: ThemeMode,
    pub font_family: String,
    pub mono_font_family: String,
    /// Base font size in pixels.
    pub font_size: f32,
    /// Global UI font scale multiplier (0.75–1.5).
    pub font_scale: f32,
    /// Weight for emphasised text (clock, workspace numbers): 400 normal ... 800 extra bold.
    pub font_weight: u16,
    pub surface: String,
    #[serde(alias = "foreground")]
    pub on_surface: String,
    /// Secondary text (empty workspaces, window title, descriptions).
    pub muted: String,
    #[serde(alias = "accent")]
    pub primary: String,
    #[serde(alias = "on_accent")]
    pub on_primary: String,
    pub urgent: String,
    /// Borders and separators.
    pub outline: String,
    /// Elevated container mix factor (0.0–0.35).
    pub surface_tint: f32,
    /// Opacity for popups, flyouts, control center and OSD (0.2–1.0).
    pub panel_opacity: f32,
    /// Drop shadow on floating panels, flyouts and cards.
    pub shadow: bool,
    /// Border thickness in pixels for bars and panels (0–4).
    pub border_width: u32,
    /// Border opacity (0.0–1.0).
    pub border_opacity: f32,
    /// Corner radius in pixels for bars, pills and panels.
    pub radius: u32,
    /// Corner radius for pills, quick toggles and workspace chips (999 = full pill).
    pub pill_radius: u32,
    pub workspace_indicator: WorkspaceIndicator,
    /// Opt-in: mirror resolved dark/light mode to `gsettings org.gnome.desktop.interface color-scheme`.
    pub sync_gtk_color_scheme: bool,
    /// DMS animation speed preset (`none`, `short`, `medium`, `long`, `custom`).
    pub animation_speed: AnimationSpeed,
    /// DMS animation style (`standard`, `directional`, `depth`, `fluid`, `fade`).
    pub animation_effect: AnimationEffect,
    /// DMS interface density (`spacious`, `comfortable`, `compact`, `dense`).
    pub density: Density,
    /// Dim the screen behind modal overlays (launcher, power menu, process monitor).
    pub modal_darken_background: bool,
    /// Length of custom/hover/selection transitions in milliseconds.
    pub animation_ms: u32,
    /// Turn off all transitions.
    pub reduce_motion: bool,
    /// Icon theme for app icons. Empty uses the system default.
    pub icon_theme: String,
    /// Optional per-surface and per-widget colour overrides (empty = follow theme / Matugen).
    #[serde(default, skip_serializing_if = "CustomColors::is_all_default")]
    pub colors: CustomColors,
}

impl Default for Theme {
    fn default() -> Self {
        let p = presets::THEMES[0];
        Self {
            mode: ThemeMode::System,
            font_family: "Inter, Noto Sans, sans-serif".into(),
            mono_font_family: "JetBrains Mono, monospace".into(),
            font_size: 13.0,
            font_scale: 1.0,
            font_weight: 600,
            surface: p.surface.into(),
            on_surface: p.on_surface.into(),
            muted: p.muted.into(),
            primary: p.primary.into(),
            on_primary: p.on_primary.into(),
            urgent: p.urgent.into(),
            outline: p.outline.into(),
            surface_tint: 0.10,
            panel_opacity: 0.90,
            shadow: true,
            border_width: 1,
            border_opacity: 0.16,
            radius: 14,
            pill_radius: 999,
            workspace_indicator: WorkspaceIndicator::Pill,
            sync_gtk_color_scheme: true,
            animation_speed: AnimationSpeed::Medium,
            animation_effect: AnimationEffect::Standard,
            density: Density::Comfortable,
            modal_darken_background: true,
            animation_ms: 180,
            reduce_motion: false,
            icon_theme: String::new(),
            colors: CustomColors::default(),
        }
    }
}

impl Theme {
    /// Effective transition duration in milliseconds (`0` when motion is off).
    pub fn effective_animation_ms(&self) -> u32 {
        if self.reduce_motion { 0 } else { self.animation_speed.duration_ms(self.animation_ms) }
    }

    /// Resolve a colour reference: a theme slot name (`primary`, `outline`, ...) or a literal.
    pub fn color<'a>(&'a self, value: &'a str) -> &'a str {
        match value {
            "surface" => &self.surface,
            "on_surface" => &self.on_surface,
            "muted" => &self.muted,
            "primary" => &self.primary,
            "on_primary" => &self.on_primary,
            "urgent" => &self.urgent,
            "outline" => &self.outline,
            other => other,
        }
    }

    /// Use the Matugen palette's colours.
    pub fn use_colors(&mut self, c: &ThemeColors) {
        self.surface = c.surface.clone();
        self.on_surface = c.on_surface.clone();
        self.muted = c.muted.clone();
        self.primary = c.primary.clone();
        self.on_primary = c.on_primary.clone();
        self.urgent = c.urgent.clone();
        self.outline = c.outline.clone();
    }

    /// Without Matugen, swap the static surface/text/outline colours for dark or light ones
    /// when the configured palette (judged by `surface`) is the other way round.
    pub fn adapt_static(&mut self, want_dark: bool) {
        let current_dark = hex_luminance(&self.surface).map(|l| l < 0.5).unwrap_or(true);
        if current_dark == want_dark {
            return;
        }
        if want_dark {
            self.surface = "#12131a".into();
            self.on_surface = "#e4e2ec".into();
            self.muted = "#8f8d9c".into();
            self.outline = "#ffffff".into();
            if hex_luminance(&self.primary).is_some_and(|l| l < 0.35) {
                self.primary = "#a6c8ff".into();
                self.on_primary = "#0b1d33".into();
            }
        } else {
            self.surface = "#f7f5fb".into();
            self.on_surface = "#1b1b21".into();
            self.muted = "#6d6a78".into();
            self.outline = "#1b1b21".into();
            if hex_luminance(&self.primary).is_some_and(|l| l > 0.65) {
                self.primary = "#3d5ba9".into();
                self.on_primary = "#ffffff".into();
            }
        }
    }
}

/// Parse `#rrggbb` into perceptual luminance `0.0..=1.0`.
pub fn hex_luminance(hex: &str) -> Option<f64> {
    let h = hex.trim().strip_prefix('#')?;
    if h.len() < 6 || !h.is_char_boundary(6) {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as f64 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as f64 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as f64 / 255.0;
    Some(0.2126 * r + 0.7152 * g + 0.0722 * b)
}

/// Login greeter / lockscreen (`cls-greeter`) appearance overrides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Greeter {
    /// Inherit `theme.radius` and `theme.pill_radius` automatically. Set `false` to tune
    /// lockscreen rounding independently.
    pub match_theme_radius: bool,
    /// Force sharp 0 px square corners on every element of the greeter/lockscreen.
    pub square_corners: bool,
    /// Card and input corner radius in pixels (0–40) when `match_theme_radius = false`.
    pub radius: u32,
    /// Top/bottom pill, dropdown and power button radius (0–999) when `match_theme_radius = false`.
    pub pill_radius: u32,
    /// Match the user avatar frame to the lockscreen corner radius instead of always circular.
    pub square_avatar: bool,
}

impl Default for Greeter {
    fn default() -> Self {
        Self {
            match_theme_radius: true,
            square_corners: false,
            radius: 14,
            pill_radius: 999,
            square_avatar: false,
        }
    }
}

impl Greeter {
    /// Effective `(radius, pill_radius, avatar_radius)` for `cls-greeter`.
    pub fn effective_radii(&self, theme: &Theme) -> (u32, u32, u32) {
        if self.square_corners {
            return (0, 0, 0);
        }
        let (r, pill) = if self.match_theme_radius {
            (theme.radius, theme.pill_radius)
        } else {
            (self.radius, self.pill_radius)
        };
        let avatar = if self.square_avatar || (r == 0 && pill == 0) { r } else { 999 };
        (r, pill, avatar)
    }
}

// ---------------------------------------------------------------------------------------
// Workspaces
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspaces {
    /// Give every monitor its own workspaces 1..=count (niri style).
    pub per_monitor: bool,
    /// Workspaces per monitor. Must be smaller than `block_size`.
    pub count: u32,
    /// Size of each monitor's block of Hyprland workspace ids. With 10, the first
    /// monitor owns 1-9, the second 11-19, and so on.
    pub block_size: u32,
    /// Explicit monitor order (output names such as "DP-1"). Monitors not listed here
    /// follow in the order they were connected. The position in this order decides the
    /// id block (first: 1-9, second: 11-19, ...).
    pub monitor_order: Vec<String>,
    /// Show all `count` workspaces in the bar, not just the ones that exist.
    pub show_empty: bool,
    /// Moving a window to a workspace also moves focus there.
    pub move_follows: bool,
}

impl Default for Workspaces {
    fn default() -> Self {
        Self {
            per_monitor: true,
            count: 9,
            block_size: 10,
            monitor_order: Vec::new(),
            show_empty: false,
            move_follows: true,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Bars
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    pub fn is_vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Edge::Top => "top",
            Edge::Bottom => "bottom",
            Edge::Left => "left",
            Edge::Right => "right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarStyle {
    /// Spans the whole edge, flush with the screen.
    Full,
    /// Floats `margin` pixels away from the screen edges, with rounded corners.
    Floating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetStyle {
    /// Widgets sit directly on the bar background.
    Plain,
    /// Every widget gets its own rounded background (DMS "pills").
    Pills,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayerChoice {
    /// Below fullscreen windows.
    Top,
    /// Above everything, including fullscreen windows.
    Overlay,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    Workspaces,
    WindowTitle,
    Clock,
    /// Button that opens the app launcher.
    LauncherButton,
    Cpu,
    Memory,
    /// GPU VRAM (and shared GTT on APUs); disabled by default.
    Vram,
    /// Bell with the number of notifications; opens the history.
    Notifications,
    /// Charge and time left. Hidden on machines without a battery.
    Battery,
    /// Connection type, Wi-Fi strength and name (NetworkManager).
    Network,
    /// Bluetooth adapter and paired devices (BlueZ).
    Bluetooth,
    /// Output volume; scroll to change it, click to mute.
    Audio,
    /// What is playing (any MPRIS player), with play/pause.
    Media,
    /// Icons apps put in the system tray.
    Tray,
    /// Opens the clipboard history.
    Clipboard,
    /// Opens the notepad.
    Notepad,
    /// Waiting package updates; click for the list.
    Updates,
    /// Opens the control center.
    ControlCenter,
    /// A thin line between widgets.
    Separator,
    /// Empty space that pushes neighbours apart.
    Spacer,
    /// Anything this version does not know. Kept so newer configs still load.
    #[serde(other)]
    Unknown,
}

impl WidgetKind {
    /// Every widget a user can pick, with a human name (for the settings app).
    pub const AVAILABLE: [(WidgetKind, &'static str); 20] = [
        (WidgetKind::LauncherButton, "Launcher button"),
        (WidgetKind::Workspaces, "Workspaces"),
        (WidgetKind::WindowTitle, "Window title"),
        (WidgetKind::Clock, "Clock"),
        (WidgetKind::Cpu, "CPU usage"),
        (WidgetKind::Memory, "Memory usage"),
        (WidgetKind::Vram, "VRAM usage"),
        (WidgetKind::Notifications, "Notifications"),
        (WidgetKind::ControlCenter, "Control center"),
        (WidgetKind::Media, "Media player"),
        (WidgetKind::Tray, "System tray"),
        (WidgetKind::Clipboard, "Clipboard"),
        (WidgetKind::Notepad, "Notepad"),
        (WidgetKind::Updates, "Updates"),
        (WidgetKind::Audio, "Volume"),
        (WidgetKind::Network, "Network"),
        (WidgetKind::Bluetooth, "Bluetooth"),
        (WidgetKind::Battery, "Battery"),
        (WidgetKind::Separator, "Separator"),
        (WidgetKind::Spacer, "Spacer"),
    ];

    pub fn id(&self) -> &'static str {
        match self {
            WidgetKind::Workspaces => "workspaces",
            WidgetKind::WindowTitle => "window_title",
            WidgetKind::Clock => "clock",
            WidgetKind::LauncherButton => "launcher_button",
            WidgetKind::Cpu => "cpu",
            WidgetKind::Memory => "memory",
            WidgetKind::Vram => "vram",
            WidgetKind::Notifications => "notifications",
            WidgetKind::ControlCenter => "control_center",
            WidgetKind::Battery => "battery",
            WidgetKind::Network => "network",
            WidgetKind::Bluetooth => "bluetooth",
            WidgetKind::Audio => "audio",
            WidgetKind::Media => "media",
            WidgetKind::Tray => "tray",
            WidgetKind::Clipboard => "clipboard",
            WidgetKind::Notepad => "notepad",
            WidgetKind::Updates => "updates",
            WidgetKind::Separator => "separator",
            WidgetKind::Spacer => "spacer",
            WidgetKind::Unknown => "unknown",
        }
    }

    pub fn from_id(id: &str) -> WidgetKind {
        Self::AVAILABLE.iter().find(|(k, _)| k.id() == id).map(|(k, _)| k.clone()).unwrap_or(WidgetKind::Unknown)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    /// Unique name, used in the layer namespace (`cls-bar-<name>`) and CSS (`#bar-<name>`).
    pub name: String,
    pub enabled: bool,
    pub edge: Edge,
    /// Output names to show this bar on. Empty means every monitor.
    pub monitors: Vec<String>,
    /// Thickness in pixels (height for top/bottom bars, width for left/right bars).
    pub size: u32,
    pub style: BarStyle,
    /// Gap between the bar and the screen edge, in pixels (floating style).
    pub margin: u32,
    /// Extra inset at both ends of the bar, in pixels (makes a shorter bar).
    pub length_padding: u32,
    /// Reserve space so windows do not go under the bar.
    pub exclusive: bool,
    pub layer: LayerChoice,
    /// Background opacity, 0.0 (invisible) to 1.0 (solid). Lower shows more blur.
    pub opacity: f32,
    /// Hide the bar background entirely; only widgets are drawn.
    pub no_background: bool,
    pub square_corners: bool,
    /// Gap between widgets, in pixels.
    pub spacing: u32,
    /// Padding inside the bar at its ends, in pixels.
    pub padding: u32,
    /// Padding inside each widget, in pixels.
    pub widget_padding: u32,
    pub widget_style: WidgetStyle,
    /// Background opacity of widget pills (pills style).
    pub widget_opacity: f32,
    pub border: bool,
    pub border_width: u32,
    /// Theme slot (`outline`, `primary`, ...) or a CSS colour.
    pub border_color: String,
    pub border_opacity: f32,
    pub font_scale: f32,
    pub icon_scale: f32,
    /// Slide the bar away until the pointer touches the screen edge.
    pub auto_hide: bool,
    /// Delay before hiding again, in milliseconds.
    pub auto_hide_delay_ms: u32,
    /// Scroll anywhere on the bar to switch workspaces.
    pub scroll_workspaces: bool,
    pub start: Vec<WidgetKind>,
    pub center: Vec<WidgetKind>,
    pub end: Vec<WidgetKind>,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            name: "main".into(),
            enabled: true,
            edge: Edge::Top,
            monitors: Vec::new(),
            size: 38,
            style: BarStyle::Floating,
            margin: 6,
            length_padding: 0,
            exclusive: true,
            layer: LayerChoice::Top,
            opacity: 0.55,
            no_background: false,
            square_corners: false,
            spacing: 4,
            padding: 6,
            widget_padding: 8,
            widget_style: WidgetStyle::Plain,
            widget_opacity: 0.7,
            border: false,
            border_width: 1,
            border_color: "outline".into(),
            border_opacity: 0.12,
            font_scale: 1.0,
            icon_scale: 1.0,
            auto_hide: false,
            auto_hide_delay_ms: 250,
            scroll_workspaces: true,
            start: vec![
                WidgetKind::LauncherButton,
                WidgetKind::Workspaces,
                WidgetKind::Separator,
                WidgetKind::WindowTitle,
            ],
            center: vec![WidgetKind::Clock],
            end: vec![
                WidgetKind::Media,
                WidgetKind::Tray,
                WidgetKind::Cpu,
                WidgetKind::Memory,
                WidgetKind::Network,
                WidgetKind::Audio,
                WidgetKind::Battery,
                WidgetKind::Clipboard,
                WidgetKind::Notifications,
                WidgetKind::ControlCenter,
            ],
        }
    }
}

impl Bar {
    /// A new bar named `name` with defaults, placed on `edge`.
    pub fn new(name: impl Into<String>, edge: Edge) -> Self {
        let mut bar = Bar { name: name.into(), edge, ..Bar::default() };
        if edge.is_vertical() {
            bar.size = 44;
            bar.start = vec![WidgetKind::LauncherButton, WidgetKind::Workspaces];
            bar.center = Vec::new();
            bar.end = vec![WidgetKind::Tray, WidgetKind::Network, WidgetKind::Audio, WidgetKind::Battery, WidgetKind::Clock];
        }
        bar
    }
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widgets {
    pub clock: ClockWidget,
    pub window_title: WindowTitleWidget,
    pub workspaces: WorkspacesWidget,
    pub system: SystemWidget,
    pub launcher_button: LauncherButtonWidget,
    pub notifications: NotificationsWidget,
    pub battery: BatteryWidget,
    pub network: NetworkWidget,
    pub bluetooth: BluetoothWidget,
    pub audio: AudioWidget,
    pub media: MediaWidget,
    pub tray: TrayWidget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockWidget {
    /// strftime-style format (GLib `g_date_time_format`), e.g. `%H:%M`, `%I:%M %p`.
    pub format: String,
    /// Format used on left/right bars, where space is narrow.
    pub vertical_format: String,
    pub tooltip_format: String,
}

impl Default for ClockWidget {
    fn default() -> Self {
        Self {
            format: "%a %d %b  %H:%M".into(),
            vertical_format: "%H\n%M".into(),
            tooltip_format: "%A, %d %B %Y".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowTitleWidget {
    pub max_chars: u32,
    /// Show the window title on left/right bars (it gets very cramped there).
    pub show_on_vertical: bool,
}

impl Default for WindowTitleWidget {
    fn default() -> Self {
        Self { max_chars: 24, show_on_vertical: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceLabels {
    /// 1, 2, 3 ...
    Numbers,
    /// Small dots, the focused one stretched into a pill.
    Dots,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspacesWidget {
    pub labels: WorkspaceLabels,
    /// Scrolling past the last workspace wraps around to the first.
    pub scroll_wraps: bool,
}

impl Default for WorkspacesWidget {
    fn default() -> Self {
        Self { labels: WorkspaceLabels::Numbers, scroll_wraps: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryFormat {
    Percent,
    /// Used memory in GiB.
    Used,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemWidget {
    /// How often CPU and memory widgets refresh, in seconds. Only runs when one is on a bar.
    pub interval_secs: u32,
    pub memory_format: MemoryFormat,
}

impl Default for SystemWidget {
    fn default() -> Self {
        Self { interval_secs: 3, memory_format: MemoryFormat::Percent }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherButtonWidget {
    /// Icon name from the icon theme.
    pub icon: String,
}

impl Default for LauncherButtonWidget {
    fn default() -> Self {
        Self { icon: "view-app-grid-symbolic".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationsWidget {
    /// Show how many notifications are waiting next to the bell.
    pub show_count: bool,
}

impl Default for NotificationsWidget {
    fn default() -> Self {
        Self { show_count: true }
    }
}

// ---------------------------------------------------------------------------------------
// Launcher
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LauncherView {
    List,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LauncherSize {
    Micro,
    Small,
    Medium,
    Large,
}

impl LauncherSize {
    pub const ALL: [(LauncherSize, &'static str); 4] = [
        (LauncherSize::Micro, "Micro"),
        (LauncherSize::Small, "Small"),
        (LauncherSize::Medium, "Medium"),
        (LauncherSize::Large, "Large"),
    ];

    /// Width and height in pixels.
    pub fn dimensions(self) -> (i32, i32) {
        match self {
            LauncherSize::Micro => (440, 340),
            LauncherSize::Small => (520, 420),
            LauncherSize::Medium => (640, 540),
            LauncherSize::Large => (820, 660),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LauncherPosition {
    Center,
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl LauncherPosition {
    pub const ALL: [(LauncherPosition, &'static str); 9] = [
        (LauncherPosition::Center, "Centre"),
        (LauncherPosition::Top, "Top"),
        (LauncherPosition::Bottom, "Bottom"),
        (LauncherPosition::Left, "Left"),
        (LauncherPosition::Right, "Right"),
        (LauncherPosition::TopLeft, "Top left"),
        (LauncherPosition::TopRight, "Top right"),
        (LauncherPosition::BottomLeft, "Bottom left"),
        (LauncherPosition::BottomRight, "Bottom right"),
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            LauncherPosition::Center => "center",
            LauncherPosition::Top => "top",
            LauncherPosition::Bottom => "bottom",
            LauncherPosition::Left => "left",
            LauncherPosition::Right => "right",
            LauncherPosition::TopLeft => "top_left",
            LauncherPosition::TopRight => "top_right",
            LauncherPosition::BottomLeft => "bottom_left",
            LauncherPosition::BottomRight => "bottom_right",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "center" | "centre" => Some(Self::Center),
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "top_left" | "top-left" | "topleft" => Some(Self::TopLeft),
            "top_right" | "top-right" | "topright" => Some(Self::TopRight),
            "bottom_left" | "bottom-left" | "bottomleft" => Some(Self::BottomLeft),
            "bottom_right" | "bottom-right" | "bottomright" => Some(Self::BottomRight),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LauncherSort {
    /// Most launched first (needs `history`).
    Usage,
    Alphabetical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launcher {
    pub view: LauncherView,
    pub size: LauncherSize,
    pub position: LauncherPosition,
    /// When opened from a bar or dock button, spawn from that button's edge/corner.
    pub open_from_trigger: bool,
    /// Inline math calculator (`2+2` or `= sqrt(144)`).
    pub calculator: bool,
    /// `> command` runs a shell command; `? query` searches quick CLS actions.
    pub commands: bool,
    /// Icon size in the list view, in pixels.
    pub icon_size: u32,
    /// Icon size in the grid view, in pixels.
    pub grid_icon_size: u32,
    pub grid_columns: u32,
    pub show_descriptions: bool,
    pub sort: LauncherSort,
    /// Remember how often apps are launched, for sorting and search ranking.
    pub history: bool,
    /// Keep the last search text when the launcher reopens.
    pub remember_query: bool,
    /// Prepended to every launched command, e.g. `uwsm app --` or `systemd-run --user --scope`.
    pub launch_prefix: String,
    /// Terminal for apps that need one. Empty: `$TERMINAL`, then the first one found.
    pub terminal: String,
    /// Opacity of the launcher background.
    pub opacity: f32,
    pub border: bool,
    pub show_footer: bool,
    /// Run the launcher as its own process that exits when it closes: about 0.1 s slower
    /// to open, but the ~30 MB it uses while open (mostly icons) is fully given back.
    pub unload_on_close: bool,
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            view: LauncherView::List,
            size: LauncherSize::Medium,
            position: LauncherPosition::Center,
            open_from_trigger: true,
            calculator: true,
            commands: true,
            icon_size: 32,
            grid_icon_size: 48,
            grid_columns: 5,
            show_descriptions: true,
            sort: LauncherSort::Usage,
            history: true,
            remember_query: false,
            launch_prefix: String::new(),
            terminal: String::new(),
            opacity: 0.8,
            border: true,
            show_footer: true,
            unload_on_close: false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Window switcher (Alt-Tab)
// ---------------------------------------------------------------------------------------

/// Which windows a feature looks at, relative to where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowScope {
    /// Every window, on every monitor and workspace.
    All,
    /// Windows on the focused monitor (any of its workspaces).
    Monitor,
    /// Windows on the focused workspace.
    Workspace,
}

/// Alt-Tab. Hyprland handles the keys (generated into cls.lua), the shell draws the list.
/// Windows are in most-recently-used order and picking one also reaches windows that are
/// hidden: behind other floating windows, in an inactive group tab, under a fullscreen
/// window or on another workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Switcher {
    /// Bind modifier + Tab (next window), modifier + Shift + Tab (back) and modifier +
    /// `same_app_key`. Needs `cls gen` (or "Apply to Hyprland") after changing.
    pub enabled: bool,
    /// Hold this while pressing Tab; letting go of it switches. ALT, SUPER or CTRL.
    pub modifier: String,
    /// With the modifier: cycle the windows of the focused app only. `code:49` is the key
    /// above Tab on every layout (` on US keyboards). Empty: no such bind.
    pub same_app_key: String,
    pub scope: WindowScope,
    /// One entry per app (its most recent window) instead of one per window.
    pub group_by_app: bool,
    pub view: LauncherView,
    /// Icon size in pixels.
    pub icon_size: u32,
    /// A tap shorter than this switches straight to the previous window without showing
    /// the switcher at all.
    pub show_delay_ms: u32,
    /// When the picked window is tiled and another window on its workspace is fullscreen,
    /// leave fullscreen first. Off: Hyprland's `misc.on_focus_under_fullscreen` decides.
    pub leave_fullscreen: bool,
    /// Show the workspace each window is on.
    pub show_workspace: bool,
    /// Opacity of the switcher background.
    pub opacity: f32,
    pub border: bool,
}

impl Default for Switcher {
    fn default() -> Self {
        Self {
            enabled: true,
            modifier: "ALT".into(),
            same_app_key: "code:49".into(),
            scope: WindowScope::All,
            group_by_app: false,
            view: LauncherView::List,
            icon_size: 32,
            show_delay_ms: 120,
            leave_fullscreen: true,
            show_workspace: true,
            opacity: 0.85,
            border: true,
        }
    }
}

/// The modifiers the switcher can be held with, and the keys that count as "still held".
pub const SWITCHER_MODIFIERS: [(&str, [&str; 2]); 3] =
    [("ALT", ["Alt_L", "Alt_R"]), ("SUPER", ["Super_L", "Super_R"]), ("CTRL", ["Control_L", "Control_R"])];

/// Canonical switcher modifier (`alt`, `Mod1` -> `ALT`) and its key names, if supported.
pub fn switcher_modifier(name: &str) -> Option<(&'static str, [&'static str; 2])> {
    let canonical = normalize_keys(&format!("{name} + x"));
    let modifier = canonical.strip_suffix("+x")?;
    SWITCHER_MODIFIERS.iter().find(|(m, _)| *m == modifier).copied()
}

// ---------------------------------------------------------------------------------------
// Workspace Overview (SUPER + Tab)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverviewPreviewMode {
    /// Live window previews via Wayland ext-image-copy-capture.
    #[default]
    Live,
    /// Stylized mini-map window cards matching exact layout (lightweight, zero capture).
    Simplified,
    /// App icons & names per workspace (lightest mode).
    Icons,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overview {
    pub enabled: bool,
    /// How windows inside each workspace tile are rendered: "live" | "simplified" | "icons".
    pub preview_mode: OverviewPreviewMode,
    /// Width of the overview modal as a fraction of the monitor width (0.45–0.95).
    pub scale: f32,
    /// Workspace columns per row (2–6).
    pub columns: u32,
    /// Show empty workspaces alongside occupied ones.
    pub show_empty_workspaces: bool,
    /// Show the current wallpaper behind window previews inside workspace tiles.
    pub show_wallpaper: bool,
    /// Show window titles & app badges on previews.
    pub show_window_titles: bool,
    /// Include workspaces from all monitors instead of only the focused monitor.
    pub all_monitors: bool,
    /// Live capture refresh rate in FPS while overview is open (0 = snapshot on open, 1–15 = live).
    pub live_fps: u32,
    /// Close overview automatically after selecting a window or workspace.
    pub close_on_select: bool,
    /// Background opacity of the overview container (0.2–1.0).
    pub opacity: f32,
    /// Draw a subtle border around the overview container.
    pub border: bool,
}

impl Default for Overview {
    fn default() -> Self {
        Self {
            enabled: true,
            preview_mode: OverviewPreviewMode::Live,
            scale: 0.78,
            columns: 3,
            show_empty_workspaces: true,
            show_wallpaper: true,
            show_window_titles: true,
            all_monitors: false,
            live_fps: 4,
            close_on_select: true,
            opacity: 0.86,
            border: true,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Dock
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockHide {
    /// Always shown.
    Never,
    /// Hidden until the pointer touches the screen edge.
    Auto,
    /// Shown unless a window on that monitor's workspace would be under it; the pointer at
    /// the edge still brings it back.
    Intellihide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockIndicator {
    /// One dot per window, up to three.
    Dots,
    /// A short line under running apps.
    Line,
    /// The number of windows.
    Count,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockMiddleClick {
    /// Start another instance of the app.
    NewWindow,
    /// Close the app's most recent window.
    Close,
    None,
}

/// A dock: pinned apps plus running ones, on any edge of any monitors.
///
/// Left click starts an app, focuses its window, or cycles through its windows when it
/// already has focus. Right click lists its windows and offers pin / unpin / close.
/// Pinned apps can be dragged to reorder them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dock {
    /// Letters, digits, '-' and '_'.
    pub name: String,
    pub enabled: bool,
    pub edge: Edge,
    /// Center along the entire output, even when another edge reserves space.
    pub center_on_screen: bool,
    /// Output names; empty = every monitor.
    pub monitors: Vec<String>,
    pub layer: LayerChoice,
    pub hide: DockHide,
    /// How long the dock stays after the pointer leaves it (auto and intellihide).
    pub hide_delay_ms: u32,
    /// Reserve space so windows never go under the dock. Only with `hide = "never"`.
    pub exclusive: bool,
    /// Gap between the dock and the screen edge.
    pub margin: u32,
    /// App icon size in pixels.
    pub icon_size: u32,
    /// Space between icons.
    pub spacing: u32,
    /// Space between the icons and the dock's edge.
    pub padding: u32,
    /// Background opacity.
    pub opacity: f32,
    pub border: bool,
    /// Grow icons under the pointer.
    pub magnify: bool,
    /// How much (1.0 - 2.0).
    pub magnify_scale: f32,
    pub indicator: DockIndicator,
    /// Desktop file ids (`firefox.desktop`, `org.gnome.Nautilus.desktop`), in order.
    pub pinned: Vec<String>,
    /// Also show apps that are running but not pinned.
    pub show_running: bool,
    /// One icon per app (off: one per window).
    pub group_by_app: bool,
    /// Which running windows count: all, the dock's monitor, or its active workspace.
    pub running_scope: WindowScope,
    /// An app grid button that opens the launcher.
    pub launcher_button: bool,
    /// A line between pinned and running apps.
    pub separator: bool,
    pub middle_click: DockMiddleClick,
    /// Scrolling over an app cycles through its windows.
    pub scroll_cycles: bool,
    /// Show the app name on hover.
    pub tooltips: bool,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            name: "dock".into(),
            enabled: true,
            edge: Edge::Bottom,
            center_on_screen: false,
            monitors: Vec::new(),
            layer: LayerChoice::Top,
            hide: DockHide::Intellihide,
            hide_delay_ms: 400,
            exclusive: false,
            margin: 8,
            icon_size: 44,
            spacing: 6,
            padding: 8,
            opacity: 0.6,
            border: true,
            magnify: true,
            magnify_scale: 1.3,
            indicator: DockIndicator::Dots,
            pinned: Vec::new(),
            show_running: true,
            group_by_app: true,
            running_scope: WindowScope::All,
            launcher_button: true,
            separator: true,
            middle_click: DockMiddleClick::NewWindow,
            scroll_cycles: true,
            tooltips: true,
        }
    }
}

impl Dock {
    pub fn new(name: &str, edge: Edge) -> Self {
        Self { name: name.into(), edge, ..Self::default() }
    }

    /// Whether `id` (with or without `.desktop`) is pinned.
    pub fn is_pinned(&self, id: &str) -> bool {
        let id = desktop_id(id);
        self.pinned.iter().any(|p| desktop_id(p) == id)
    }
}

impl Config {
    /// The user's changes to an app, by desktop id (with or without `.desktop`).
    pub fn app(&self, id: &str) -> Option<&AppOverride> {
        let id = desktop_id(id);
        self.apps.get(&id).or_else(|| self.apps.iter().find(|(k, _)| desktop_id(k) == id).map(|(_, v)| v))
    }

    /// The icon an icon rule gives windows of `class`.
    pub fn icon_rule(&self, class: &str) -> Option<&str> {
        self.icon_rules
            .iter()
            .find(|r| !r.class.trim().is_empty() && !r.icon.trim().is_empty() && glob_match(r.class.trim(), class))
            .map(|r| r.icon.trim())
    }
}

/// How to run a program in a known terminal: `(binary, command prefix)`.
pub const TERMINALS: [(&str, &str); 9] = [
    ("xdg-terminal-exec", "xdg-terminal-exec"),
    ("ghostty", "ghostty -e"),
    ("kitty", "kitty"),
    ("foot", "foot"),
    ("alacritty", "alacritty -e"),
    ("wezterm", "wezterm start --"),
    ("konsole", "konsole -e"),
    ("gnome-terminal", "gnome-terminal --"),
    ("xterm", "xterm -e"),
];

/// The command prefix that runs a program in the terminal `binary` (`kitty`, `foot -e`...).
pub fn terminal_prefix(binary: &str) -> String {
    let name = binary.rsplit('/').next().unwrap_or(binary);
    TERMINALS.iter().find(|(b, _)| *b == name).map(|(_, c)| (*c).to_owned()).unwrap_or_else(|| format!("{name} -e"))
}

/// `firefox` and `firefox.desktop` are the same app.
pub fn desktop_id(id: &str) -> String {
    let id = id.trim();
    if id.ends_with(".desktop") { id.to_owned() } else { format!("{id}.desktop") }
}

// ---------------------------------------------------------------------------------------
// Wallpaper
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperBackend {
    /// CLS draws the wallpaper itself (background layer surfaces).
    Cls,
    /// Hand the image to hyprpaper (must be installed and running).
    Hyprpaper,
    /// Hand the image to swww (must be installed, `swww-daemon` running).
    Swww,
    /// Run `wallpaper.command` with `{path}` and `{monitor}` filled in.
    Command,
    /// CLS does not touch the wallpaper.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperFit {
    /// Fill the screen, cropping the image.
    Cover,
    /// Show the whole image, with bars of `wallpaper.background`.
    Contain,
    /// Stretch to the screen size.
    Fill,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperTransition {
    /// Content-aware circular bloom expanding out from the incoming image's focal point.
    #[default]
    FocusBloom,
    /// Content-aware camera pan & depth-blur morph from the old focal point to the new one.
    FocusMorph,
    /// Content-aware directional sweep originating from the edge nearest the focal point.
    FocusWipe,
    /// Classic smooth dissolve.
    Crossfade,
    /// Instant switch with no animation.
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    pub backend: WallpaperBackend,
    /// Folder the picker shows. `~` is expanded.
    pub directory: String,
    /// Wallpaper for monitors without their own entry. Empty: uses bundled starter wallpaper if available.
    pub default: String,
    /// Per-monitor wallpapers: output name -> image path.
    pub monitors: std::collections::BTreeMap<String, String>,
    pub fit: WallpaperFit,
    /// Transition style when switching wallpapers (CLS backend).
    pub transition: WallpaperTransition,
    /// Duration of wallpaper transitions in milliseconds (150–2500).
    pub transition_ms: u32,
    /// Colour behind `contain` wallpapers and when no image is set.
    pub background: String,
    /// For the `command` backend, e.g. `swaybg -o {monitor} -i {path} -m fill`.
    pub command: String,
    /// Automatically cycle wallpapers every N minutes (0 = off).
    pub cycle_minutes: u32,
    /// Pick a random wallpaper when cycling instead of sequential order.
    pub cycle_random: bool,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            backend: WallpaperBackend::Cls,
            directory: "~/Pictures/Wallpapers".into(),
            default: String::new(),
            monitors: Default::default(),
            fit: WallpaperFit::Cover,
            transition: WallpaperTransition::FocusBloom,
            transition_ms: 850,
            background: "#000000".into(),
            command: String::new(),
            cycle_minutes: 0,
            cycle_random: true,
        }
    }
}

impl Wallpaper {
    /// The image for `monitor`, if any.
    pub fn for_monitor(&self, monitor: &str) -> Option<&str> {
        self.monitors
            .get(monitor)
            .map(String::as_str)
            .filter(|p| !p.is_empty())
            .or(Some(self.default.as_str()).filter(|p| !p.is_empty()))
    }
}

/// Image files directly inside `dir`, sorted by name.
pub fn wallpaper_images(dir: &Path) -> Vec<PathBuf> {
    const EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "webp", "bmp", "gif", "avif"];
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut images: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_lowercase().as_str()))
        })
        .collect();
    images.sort();
    images
}

/// Locate the bundled starter wallpapers directory (`~/.local/share/cls/wallpapers`,
/// `/usr/share/cls/wallpapers`, adjacent to the binary, or `assets/wallpapers` in the repo).
pub fn bundled_wallpapers_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        candidates.push(PathBuf::from(data_home).join("cls").join("wallpapers"));
    }
    candidates.push(home_dir().join(".local").join("share").join("cls").join("wallpapers"));
    candidates.push(PathBuf::from("/usr/local/share/cls/wallpapers"));
    candidates.push(PathBuf::from("/usr/share/cls/wallpapers"));
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("../share/cls/wallpapers"));
        candidates.push(dir.join("../../assets/wallpapers"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/wallpapers"));
    candidates.into_iter().find(|p| p.is_dir() && !wallpaper_images(p).is_empty())
}

/// Bundled starter wallpapers, with `night-peaks.jpg` first when present.
pub fn bundled_wallpapers() -> Vec<PathBuf> {
    let Some(dir) = bundled_wallpapers_dir() else { return Vec::new() };
    let mut imgs = wallpaper_images(&dir);
    if let Some(pos) = imgs.iter().position(|p| p.file_name().and_then(|n| n.to_str()) == Some("night-peaks.jpg")) {
        let default_img = imgs.remove(pos);
        imgs.insert(0, default_img);
    }
    imgs
}

/// First bundled starter wallpaper (`night-peaks.jpg` when installed).
pub fn default_bundled_wallpaper() -> Option<PathBuf> {
    bundled_wallpapers().into_iter().next()
}

/// Expand a leading `~/` to `$HOME`.
pub fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home_dir().join(rest),
        None if path == "~" => home_dir(),
        None => PathBuf::from(path),
    }
}

pub fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()))
}

// ---------------------------------------------------------------------------------------
// Hyprland, keybinds, performance
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceAnimation {
    /// Physics spring horizontal slide with subtle depth fade (`slidefade 18%`).
    #[default]
    SlideFadeSpring,
    /// Expressive horizontal slide with a lively overshoot bounce.
    OvershootSlide,
    /// Silky quintic horizontal slide with zero bounce.
    FluidSlide,
    /// Dramatic parallax slide and fade (`slidefade 24%`).
    DepthSlide,
    /// Physics spring vertical slide with depth fade (`slidefadevert 18%`).
    VerticalSlide,
    /// Smooth crossfade.
    Fade,
    /// Instant switch (no workspace animation).
    None,
}

impl WorkspaceAnimation {
    pub const ALL: [(WorkspaceAnimation, &'static str); 7] = [
        (WorkspaceAnimation::SlideFadeSpring, "Slide & fade (spring)"),
        (WorkspaceAnimation::OvershootSlide, "Bouncy overshoot slide"),
        (WorkspaceAnimation::FluidSlide, "Fluid horizontal slide"),
        (WorkspaceAnimation::DepthSlide, "Depth parallax slide & fade"),
        (WorkspaceAnimation::VerticalSlide, "Vertical slide & fade (spring)"),
        (WorkspaceAnimation::Fade, "Smooth crossfade"),
        (WorkspaceAnimation::None, "None (instant)"),
    ];
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HyprLayout {
    #[default]
    Dwindle,
    Master,
}

impl HyprLayout {
    pub const ALL: [(HyprLayout, &'static str); 2] = [
        (HyprLayout::Dwindle, "Dwindle"),
        (HyprLayout::Master, "Master"),
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            HyprLayout::Dwindle => "dwindle",
            HyprLayout::Master => "master",
        }
    }
}

/// What `cls gen` writes into `~/.config/cls/hypr/cls.lua`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hyprland {
    /// Ask Hyprland to blur behind every CLS surface.
    pub blur: bool,
    /// Pixels with alpha below this are not blurred (keeps rounded corners clean).
    pub ignore_alpha: f32,
    /// Generate per-monitor workspace binds (mod+N, mod+shift+N).
    pub workspace_binds: bool,
    /// Modifier for the workspace binds.
    pub modifier: String,
    /// Before CLS binds a key, remove whatever else is bound to it (DMS's SUPER + space,
    /// SUPER + 1..9, ...). Load cls.lua after your other binds for this to work.
    pub replace_binds: bool,
    /// How Hyprland should run CLS in keybinds. Empty: the absolute path of the `cls`
    /// binary that ran `cls gen`.
    pub cls_command: String,
    /// Opt-in: write window gaps, rounding, border size, blur, opacity and layout into cls.lua.
    pub manage_look: bool,
    pub gaps_in: u32,
    pub gaps_out: u32,
    pub rounding: u32,
    pub border_size: u32,
    /// Background-only opacity for themed apps (GTK4, GTK3, Ghostty, Kitty, Foot).
    /// Keeps text 100% opaque while Hyprland blurs behind translucent backgrounds.
    pub window_opacity: f32,
    /// Opt-in: apply Hyprland's whole-window `active_opacity` / `inactive_opacity`
    /// (which also fades text and media inside windows). Off by default.
    pub affect_text_opacity: bool,
    pub active_opacity: f32,
    pub inactive_opacity: f32,
    pub blur_size: u32,
    pub blur_passes: u32,
    pub blur_vibrancy: f32,
    pub layout: HyprLayout,
    pub resize_on_border: bool,
    pub dwindle_preserve_split: bool,
    pub master_mfact: f32,
    /// Write Hyprland workspace switching animations into cls.lua.
    pub manage_animations: bool,
    /// Workspace switching animation preset written to Hyprland (`slide_fade_spring`,
    /// `overshoot_slide`, `fluid_slide`, `depth_slide`, `vertical_slide`, `fade`, `none`).
    pub workspace_animation: WorkspaceAnimation,
    /// Hyprland animation speed (in deciseconds, 1.0 = snappy, 5.0 = balanced, 12.0 = cinematic).
    pub workspace_animation_speed: f32,
}

impl Default for Hyprland {
    fn default() -> Self {
        Self {
            blur: true,
            ignore_alpha: 0.2,
            workspace_binds: true,
            modifier: "SUPER".into(),
            replace_binds: true,
            cls_command: String::new(),
            manage_look: false,
            gaps_in: 5,
            gaps_out: 10,
            rounding: 12,
            border_size: 2,
            window_opacity: 1.0,
            affect_text_opacity: false,
            active_opacity: 1.0,
            inactive_opacity: 0.95,
            blur_size: 8,
            blur_passes: 3,
            blur_vibrancy: 0.2,
            layout: HyprLayout::Dwindle,
            resize_on_border: true,
            dwindle_preserve_split: true,
            master_mfact: 0.55,
            manage_animations: true,
            workspace_animation: WorkspaceAnimation::SlideFadeSpring,
            workspace_animation_speed: 5.0,
        }
    }
}

/// A key combination and what it does.
///
/// `action` is one of `launcher`, `settings`, `reload`, `wallpaper-next`, `dock`, or
/// `exec:<command>` to run any command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keybind {
    /// Hyprland key syntax, e.g. `SUPER + space`, `SUPER + SHIFT + comma`.
    pub keys: String,
    pub action: String,
    pub enabled: bool,
}

impl Default for Keybind {
    fn default() -> Self {
        Self { keys: String::new(), action: String::new(), enabled: true }
    }
}

/// Actions a keybind can name, with a description (for the settings app).
pub const KEYBIND_ACTIONS: [(&str, &str); 42] = [
    ("launcher", "Toggle the app launcher"),
    ("overview", "Toggle the workspace overview"),
    ("terminal", "Open the default terminal"),
    ("file-manager", "Open the default file manager"),
    ("settings", "Open CLS settings"),
    ("reload", "Reload the CLS config"),
    ("wallpaper-next", "Next wallpaper from the wallpaper folder"),
    ("dock", "Show or hide the dock (auto-hiding docks)"),
    ("notifications", "Show or hide the notification history"),
    ("dnd", "Turn Do Not Disturb on or off"),
    ("clipboard", "Show or hide the clipboard history"),
    ("control-center", "Show or hide the control center"),
    ("night-light", "Turn Night Light on or off"),
    ("mode-low-power", "Toggle Low Power mode"),
    ("mode-gaming", "Toggle Gaming mode"),
    ("mode-normal", "Return to Normal mode"),
    ("power-menu", "Open the power menu"),
    ("processes", "Open the process monitor"),
    ("notepad", "Show or hide the notepad"),
    ("dash", "Open the wallpaper browser and media dash"),
    ("lock", "Lock the screen"),
    ("screenshot-region", "Screenshot a selected region"),
    ("screenshot-full", "Screenshot the full screen"),
    ("window-close", "Close the active window"),
    ("window-float", "Toggle floating on the active window"),
    ("window-fullscreen", "Toggle fullscreen on the active window"),
    ("window-maximize", "Toggle maximize on the active window"),
    ("window-pin", "Pin floating window to all workspaces"),
    ("window-pseudo", "Toggle pseudo-tiling on the active window"),
    ("window-split", "Toggle split direction (dwindle)"),
    ("volume-up", "Raise the volume"),
    ("volume-down", "Lower the volume"),
    ("volume-mute", "Mute or unmute"),
    ("mic-mute", "Mute or unmute the microphone"),
    ("brightness-up", "Raise screen brightness"),
    ("brightness-down", "Lower screen brightness"),
    ("media-play-pause", "Play or pause media"),
    ("media-next", "Next track"),
    ("media-previous", "Previous track"),
    ("touchpad-toggle", "Toggle the touchpad"),
    ("touchpad-on", "Enable the touchpad"),
    ("touchpad-off", "Disable the touchpad"),
];

/// Complete, zero-overlap CLS defaults covering shell panels, default apps,
/// window management, and media/hardware keys.
pub fn default_keybinds() -> Vec<Keybind> {
    let bind = |keys: &str, action: &str| Keybind { keys: keys.into(), action: action.into(), enabled: true };
    vec![
        bind("SUPER + space", "launcher"),
        bind("SUPER + Tab", "overview"),
        bind("SUPER + q", "terminal"),
        bind("SUPER + e", "file-manager"),
        bind("SUPER + comma", "settings"),
        bind("SUPER + a", "control-center"),
        bind("SUPER + n", "notifications"),
        bind("SUPER + v", "clipboard"),
        bind("SUPER + m", "processes"),
        bind("SUPER + x", "power-menu"),
        bind("SUPER + SHIFT + n", "notepad"),
        bind("SUPER + y", "dash"),
        bind("SUPER + ALT + l", "lock"),
        bind("SUPER + SHIFT + s", "screenshot-region"),
        bind("Print", "screenshot-full"),
        bind("SUPER + c", "window-close"),
        bind("SUPER + t", "window-float"),
        bind("SUPER + f", "window-fullscreen"),
        bind("SUPER + SHIFT + f", "window-maximize"),
        bind("SUPER + p", "window-pseudo"),
        bind("SUPER + SHIFT + p", "window-pin"),
        bind("SUPER + j", "window-split"),
        bind("XF86AudioRaiseVolume", "volume-up"),
        bind("XF86AudioLowerVolume", "volume-down"),
        bind("XF86AudioMute", "volume-mute"),
        bind("XF86AudioMicMute", "mic-mute"),
        bind("XF86MonBrightnessUp", "brightness-up"),
        bind("XF86MonBrightnessDown", "brightness-down"),
        bind("XF86AudioPlay", "media-play-pause"),
        bind("XF86AudioPause", "media-play-pause"),
        bind("XF86AudioNext", "media-next"),
        bind("XF86AudioPrev", "media-previous"),
        bind("XF86TouchpadToggle", "touchpad-toggle"),
        bind("XF86TouchpadOn", "touchpad-on"),
        bind("XF86TouchpadOff", "touchpad-off"),
    ]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    /// Whatever GTK picks (Vulkan on most systems). Fastest for heavy animation, most RAM.
    Auto,
    /// Software rendering. Bars redraw rarely, so this is the lightest choice by far
    /// (roughly 12 MB private memory vs 40+ MB for the GPU renderers).
    #[default]
    Cairo,
    Gl,
    Vulkan,
}

impl Renderer {
    /// Value for the `GSK_RENDERER` environment variable, if any.
    pub fn gsk_name(self) -> Option<&'static str> {
        match self {
            Renderer::Auto => None,
            Renderer::Cairo => Some("cairo"),
            Renderer::Gl => Some("gl"),
            Renderer::Vulkan => Some("vulkan"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Performance {
    /// GTK renderer. Takes effect on restart. A `GSK_RENDERER` environment variable wins.
    pub renderer: Renderer,
}

impl Default for Performance {
    fn default() -> Self {
        Self { renderer: Renderer::default() }
    }
}

/// On hybrid laptops with an integrated AMD/Intel boot GPU and a secondary NVIDIA dGPU,
/// Vulkan's loader enumerates every ICD in `/usr/share/vulkan/icd.d/`, pulling ~23 MB PSS
/// (~43 MB RSS) of `libnvidia-gpucomp`/`libnvidia-glcore` into every GTK4 Vulkan process
/// and risking dGPU wakeups. When that layout is detected (and the user hasn't overridden
/// `VK_DRIVER_FILES` / `VK_ICD_FILENAMES`), return a colon-separated `VK_DRIVER_FILES`
/// value restricted to the boot integrated GPU's ICD(s).
pub fn preferred_igpu_vulkan_icd_files() -> Option<String> {
    if std::env::var_os("VK_DRIVER_FILES").is_some() || std::env::var_os("VK_ICD_FILENAMES").is_some() {
        return None;
    }
    preferred_igpu_vulkan_icd_in(Path::new("/sys/class/drm"), Path::new("/usr/share/vulkan/icd.d"))
}

fn preferred_igpu_vulkan_icd_in(drm_dir: &Path, icd_dir: &Path) -> Option<String> {
    let mut boot_igpu_prefix: Option<&'static str> = None;
    let mut has_secondary_nvidia = false;

    for entry in std::fs::read_dir(drm_dir).ok()?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(rest) = name.strip_prefix("card") else { continue };
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let dev = entry.path().join("device");
        let vendor = std::fs::read_to_string(dev.join("vendor")).ok()?;
        let vendor = vendor.trim().to_ascii_lowercase();
        let boot_vga = std::fs::read_to_string(dev.join("boot_vga"))
            .ok()
            .is_some_and(|v| v.trim() == "1");

        match (vendor.as_str(), boot_vga) {
            ("0x1002", true) => boot_igpu_prefix = Some("radeon_icd"),
            ("0x8086", true) => boot_igpu_prefix = Some("intel_icd"),
            ("0x10de", false) => has_secondary_nvidia = true,
            _ => {}
        }
    }

    let prefix = boot_igpu_prefix?;
    if !has_secondary_nvidia {
        return None;
    }

    let mut has_nvidia_icd = false;
    let mut igpu_icds = Vec::new();
    for entry in std::fs::read_dir(icd_dir).ok()?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.ends_with(".json") {
            continue;
        }
        if name.starts_with("nvidia_icd") {
            has_nvidia_icd = true;
        } else if name.starts_with(prefix) && !name.contains("i686") {
            igpu_icds.push(entry.path().to_string_lossy().into_owned());
        }
    }
    if !has_nvidia_icd || igpu_icds.is_empty() {
        return None;
    }
    igpu_icds.sort();
    Some(igpu_icds.join(":"))
}

// ---------------------------------------------------------------------------------------
// Loading, saving, validation
// ---------------------------------------------------------------------------------------

impl Config {
    /// Parse a config from TOML text. Problems that are not fatal come back as warnings.
    pub fn from_toml(text: &str, path: &Path) -> Result<(Self, Vec<String>), ConfigError> {
        let config: Config = toml::from_str(text)
            .map_err(|source| ConfigError::Parse { path: path.to_owned(), source })?;
        let warnings = config.validate();
        Ok((config, warnings))
    }

    /// Load the config from `path`. A missing file gives the defaults.
    pub fn load(path: &Path) -> Result<(Self, Vec<String>), ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text, path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Self::default(), Vec::new())),
            Err(source) => Err(ConfigError::Read { path: path.to_owned(), source }),
        }
    }

    pub fn to_toml(&self) -> Result<String, ConfigError> {
        Ok(compact_number_arrays(&toml::to_string_pretty(self)?))
    }

    /// Write the config atomically (temp file + rename), creating parent directories.
    /// Atomic writes matter: the shell watches this file and must never read half of it.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let text = self.to_toml()?;
        let write = |p: &Path, source| ConfigError::Write { path: p.to_owned(), source };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| write(dir, e))?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| write(&tmp, e))?;
        std::fs::rename(&tmp, path).map_err(|e| write(path, e))
    }

    /// Check for values that would misbehave. Returns human-readable warnings; the shell
    /// clamps the offending values at use sites instead of refusing to start.
    pub fn validate(&self) -> Vec<String> {
        let mut w = Vec::new();
        if self.version > CONFIG_VERSION {
            w.push(format!(
                "config version {} is newer than this CLS build understands ({CONFIG_VERSION})",
                self.version
            ));
        }
        let ws = &self.workspaces;
        if ws.count == 0 {
            w.push("workspaces.count must be at least 1".into());
        }
        if ws.per_monitor && ws.count >= ws.block_size {
            w.push(format!(
                "workspaces.count ({}) must be smaller than workspaces.block_size ({})",
                ws.count, ws.block_size
            ));
        }
        let mut names = std::collections::HashSet::new();
        for bar in &self.bars {
            if !valid_name(&bar.name) {
                w.push(format!("bar name {:?} may only contain letters, digits, '-' and '_'", bar.name));
            }
            if !names.insert(bar.name.as_str()) {
                w.push(format!("bar name {:?} is used more than once", bar.name));
            }
            if bar.size < 16 {
                w.push(format!("bar {:?}: size {} is very small (minimum 16)", bar.name, bar.size));
            }
            for widget in bar.start.iter().chain(&bar.center).chain(&bar.end) {
                if *widget == WidgetKind::Unknown {
                    w.push(format!("bar {:?}: unknown widget ignored", bar.name));
                }
            }
        }
        let mut dock_names = std::collections::HashSet::new();
        for dock in &self.docks {
            if !valid_name(&dock.name) {
                w.push(format!("dock name {:?} may only contain letters, digits, '-' and '_'", dock.name));
            }
            if !dock_names.insert(dock.name.as_str()) {
                w.push(format!("dock name {:?} is used more than once", dock.name));
            }
            if dock.icon_size < 16 {
                w.push(format!("dock {:?}: icon_size {} is very small (minimum 16)", dock.name, dock.icon_size));
            }
            if !(1.0..=2.0).contains(&dock.magnify_scale) {
                w.push(format!("dock {:?}: magnify_scale should be between 1.0 and 2.0", dock.name));
            }
            if dock.exclusive && dock.hide != DockHide::Never {
                w.push(format!("dock {:?}: exclusive only works with hide = \"never\"", dock.name));
            }
        }
        let mut seen = std::collections::HashSet::new();
        for bind in &self.keybinds {
            let known = KEYBIND_ACTIONS.iter().any(|(a, _)| *a == bind.action) || bind.action.starts_with("exec:");
            if !known {
                w.push(format!("keybind {:?}: unknown action {:?}", bind.keys, bind.action));
            }
            if bind.enabled && !bind.keys.trim().is_empty() && !seen.insert(normalize_keys(&bind.keys)) {
                w.push(format!("keybind {:?} is used twice", bind.keys));
            }
        }
        if self.hyprland.workspace_binds {
            let m = self.hyprland.modifier.trim();
            for n in 1..=self.workspaces.count.min(10) {
                for extra in ["", "SHIFT + "] {
                    let combo = format!("{m} + {extra}{}", n % 10);
                    if !seen.insert(normalize_keys(&combo)) {
                        w.push(format!("keybind {combo:?} overlaps with a workspace bind"));
                    }
                }
            }
            for scroll in ["mouse_down", "mouse_up"] {
                let combo = format!("{m} + {scroll}");
                if !seen.insert(normalize_keys(&combo)) {
                    w.push(format!("keybind {combo:?} overlaps with a workspace scroll bind"));
                }
            }
        }
        if self.switcher.enabled {
            let modifier = switcher_modifier(&self.switcher.modifier).map_or("ALT", |(m, _)| m);
            let mut switcher_keys = vec![format!("{modifier} + Tab"), format!("{modifier} + SHIFT + Tab")];
            if !self.switcher.same_app_key.trim().is_empty() {
                switcher_keys.push(format!("{modifier} + {}", self.switcher.same_app_key.trim()));
            }
            for combo in switcher_keys {
                if !seen.insert(normalize_keys(&combo)) {
                    w.push(format!("keybind {combo:?} overlaps with a switcher bind"));
                }
            }
        }
        self.zone_binds(&mut w);
        self.zones.validate(&mut w);
        self.displays.validate(&mut w);
        self.modes.validate(&mut w);
        self.night_light.validate(&mut w);
        self.notifications.validate(&mut w);
        self.matugen.validate(&mut w);
        self.input.validate(&mut w);
        self.power.validate(&mut w);
        self.power_menu.validate(&mut w);
        self.osd.validate(&mut w);
        if !(0.0..=0.35).contains(&self.theme.surface_tint) {
            w.push(format!("theme.surface_tint {} is outside 0.0–0.35", self.theme.surface_tint));
        }
        if !(0.2..=1.0).contains(&self.theme.panel_opacity) {
            w.push(format!("theme.panel_opacity {} is outside 0.2–1.0", self.theme.panel_opacity));
        }
        if !(0.75..=1.5).contains(&self.theme.font_scale) {
            w.push(format!("theme.font_scale {} is outside 0.75–1.5", self.theme.font_scale));
        }
        if !(0..=4).contains(&self.theme.border_width) {
            w.push(format!("theme.border_width {} is outside 0–4", self.theme.border_width));
        }
        if !(0.0..=1.0).contains(&self.theme.border_opacity) {
            w.push(format!("theme.border_opacity {} is outside 0.0–1.0", self.theme.border_opacity));
        }
        widgets::validate(&self.widgets, &mut w);
        apps::validate(self, &mut w);
        extras::validate(self, &mut w);
        if switcher_modifier(&self.switcher.modifier).is_none() {
            w.push(format!(
                "switcher.modifier {:?} is not supported (use ALT, SUPER or CTRL); using ALT",
                self.switcher.modifier
            ));
        }
        if self.wallpaper.backend == WallpaperBackend::Command && self.wallpaper.command.is_empty() {
            w.push("wallpaper.backend is \"command\" but wallpaper.command is empty".into());
        }
        w
    }
}

/// Canonical form of a Hyprland key combination, for comparing binds:
/// `super+Shift + Comma` and `SHIFT + SUPER + comma` both become `SHIFT+SUPER+comma`.
pub fn normalize_keys(keys: &str) -> String {
    let mut parts: Vec<&str> = keys.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let Some(key) = parts.pop() else { return String::new() };
    let mut mods: Vec<String> = parts
        .iter()
        .map(|m| match m.to_uppercase().as_str() {
            "MOD4" | "WIN" | "LOGO" | "META" => "SUPER".to_owned(),
            "CONTROL" => "CTRL".to_owned(),
            "MOD1" => "ALT".to_owned(),
            other => other.to_owned(),
        })
        .collect();
    mods.sort();
    mods.dedup();
    mods.push(key.to_lowercase());
    mods.join("+")
}

/// Modifier names Hyprland accepts in a key combination.
pub const KEY_MODIFIERS: [&str; 14] =
    ["SUPER", "WIN", "LOGO", "MOD4", "META", "SHIFT", "CTRL", "CONTROL", "ALT", "MOD1", "MOD2", "MOD3", "MOD5", "CAPS"];

/// Check the shape of a Hyprland key combination: known modifiers joined by `+`, then one
/// key that `key_exists` knows (or `code:N`, `mouse:N`, `mouse_up` and the like). Hyprland
/// refuses a bind that fails this, so settings only save combinations that pass.
pub fn valid_keys(keys: &str, key_exists: impl Fn(&str) -> bool) -> bool {
    let parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    let Some((key, mods)) = parts.split_last() else { return false };
    if mods.iter().any(|m| !KEY_MODIFIERS.contains(&m.to_uppercase().as_str())) {
        return false;
    }
    let lower = key.to_lowercase();
    if let Some(n) = lower.strip_prefix("code:").or_else(|| lower.strip_prefix("mouse:")) {
        return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    }
    if ["mouse_up", "mouse_down", "mouse_left", "mouse_right"].contains(&lower.as_str()) {
        return true;
    }
    !key.is_empty() && !key.contains(char::is_whitespace) && key_exists(key)
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `$XDG_CONFIG_HOME/cls`, falling back to `~/.config/cls`.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir).join("cls");
    }
    home_dir().join(".config").join("cls")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Optional user stylesheet, loaded after the generated theme so it can override anything.
pub fn user_css_path() -> PathBuf {
    config_dir().join("style.css")
}

/// Where `cls gen` writes Hyprland Lua fragments.
pub fn hypr_dir() -> PathBuf {
    config_dir().join("hypr")
}

/// XDG autostart folders: the user's (`$XDG_CONFIG_HOME/autostart`), then the system ones
/// (`$XDG_CONFIG_DIRS`, default `/etc/xdg`). A user file hides a system file of the same name.
pub fn autostart_dirs() -> (PathBuf, Vec<PathBuf>) {
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
        .join("autostart");
    let dirs = std::env::var("XDG_CONFIG_DIRS").unwrap_or_default();
    let mut system: Vec<PathBuf> =
        dirs.split(':').filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("autostart")).collect();
    if system.is_empty() {
        system.push(PathBuf::from("/etc/xdg/autostart"));
    }
    (user, system)
}

/// Every autostart entry that counts, by file name: the user's, then system ones the user
/// has no file of the same name for. Sorted by file name.
pub fn autostart_files() -> Vec<(String, PathBuf, bool)> {
    let (user, system) = autostart_dirs();
    let mut out: Vec<(String, PathBuf, bool)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (dir, is_user) in std::iter::once((user, true)).chain(system.into_iter().map(|d| (d, false))) {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        let mut names: Vec<_> = read.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for name in names.into_iter().filter(|n| n.ends_with(".desktop")) {
            if seen.insert(name.clone()) {
                out.push((name.clone(), dir.join(&name), is_user));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// `$XDG_STATE_HOME/cls` (launcher history and other non-config state).
pub fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir).join("cls");
    }
    home_dir().join(".local").join("state").join("cls")
}

/// The pretty printer puts every array element on its own line, which makes
/// zone grids unreadable. Arrays holding only numbers go on one line instead.
fn compact_number_arrays(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("= [") {
        let open = at + 2;
        out.push_str(&rest[..open]);
        let mut depth = 0;
        let mut end = None;
        for (i, ch) in rest[open..].char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else { break };
        let array = &rest[open..end];
        if array.chars().all(|c| c.is_ascii_digit() || "[],.-+ \n".contains(c)) {
            let mut flat = String::new();
            for token in array.split_whitespace() {
                flat.push_str(token);
            }
            out.push_str(&flat.replace(",]", "]").replace(',', ", "));
        } else {
            out.push_str(array);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn keys_validate() {
        use super::valid_keys;
        let known = |k: &str| ["q", "Return", "comma", "XF86AudioRaiseVolume"].contains(&k);
        assert!(valid_keys("SUPER + q", known));
        assert!(valid_keys("super+SHIFT+comma", known));
        assert!(valid_keys("XF86AudioRaiseVolume", known));
        assert!(valid_keys("ALT + code:49", known));
        assert!(valid_keys("SUPER + mouse:272", known));
        assert!(valid_keys("SUPER + mouse_down", known));
        assert!(!valid_keys("SUPER + ", known), "no key yet");
        assert!(!valid_keys("SUPER + SH", known), "unknown key");
        assert!(!valid_keys("SUPR + q", known), "unknown modifier");
        assert!(!valid_keys("SUPER + code:", known));
        assert!(!valid_keys("", known));
    }

    #[test]
    fn keys_normalize() {
        use super::normalize_keys;
        assert_eq!(normalize_keys("super+Shift + Comma"), "SHIFT+SUPER+comma");
        assert_eq!(normalize_keys("SHIFT + SUPER + comma"), "SHIFT+SUPER+comma");
        assert_eq!(normalize_keys("SUPER + space"), normalize_keys("mod4+SPACE"));
        assert_eq!(normalize_keys(""), "");
    }

    #[test]
    fn switcher_modifiers() {
        use super::switcher_modifier;
        assert_eq!(switcher_modifier("alt").map(|m| m.0), Some("ALT"));
        assert_eq!(switcher_modifier("Mod1").map(|m| m.1), Some(["Alt_L", "Alt_R"]));
        assert_eq!(switcher_modifier("win").map(|m| m.0), Some("SUPER"));
        assert_eq!(switcher_modifier("control").map(|m| m.0), Some("CTRL"));
        assert_eq!(switcher_modifier("SHIFT"), None);
        assert_eq!(switcher_modifier("ALT + CTRL"), None);
        assert_eq!(switcher_modifier(""), None);
    }

    use super::*;

    #[test]
    fn docks_round_trip_and_validate() {
        let mut config = Config::default();
        let mut dock = Dock::new("main", Edge::Left);
        dock.pinned = vec!["firefox".into(), "org.gnome.Nautilus.desktop".into()];
        config.docks.push(dock);
        let text = config.to_toml().unwrap();
        let (parsed, warnings) = Config::from_toml(&text, Path::new("test.toml")).unwrap();
        assert_eq!(parsed, config);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(parsed.docks[0].is_pinned("firefox.desktop"));
        assert!(parsed.docks[0].is_pinned("org.gnome.Nautilus"));
        assert!(!parsed.docks[0].is_pinned("kitty.desktop"));

        config.docks.push(Dock { exclusive: true, magnify_scale: 3.0, ..Dock::new("main", Edge::Bottom) });
        let warnings = config.validate();
        assert!(warnings.iter().any(|w| w.contains("used more than once")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("magnify_scale")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("exclusive only works")), "{warnings:?}");
    }

    #[test]
    fn defaults_round_trip() {
        let config = Config::default();
        let text = config.to_toml().unwrap();
        let (parsed, warnings) = Config::from_toml(&text, Path::new("test.toml")).unwrap();
        assert_eq!(parsed, config);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn partial_config_fills_defaults() {
        let text = r#"
            [workspaces]
            count = 5

            [[bars]]
            name = "side"
            edge = "left"
            center = ["workspaces", "clock"]
        "#;
        let (config, warnings) = Config::from_toml(text, Path::new("test.toml")).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.workspaces.count, 5);
        assert_eq!(config.workspaces.block_size, 10);
        assert_eq!(config.bars.len(), 1);
        assert_eq!(config.bars[0].edge, Edge::Left);
        assert_eq!(config.bars[0].size, 38);
        assert_eq!(config.keybinds, default_keybinds());
    }

    #[test]
    fn old_theme_names_still_load() {
        let text = r##"
            [theme]
            accent = "#ff0000"
            foreground = "#00ff00"
        "##;
        let (config, _) = Config::from_toml(text, Path::new("test.toml")).unwrap();
        assert_eq!(config.theme.primary, "#ff0000");
        assert_eq!(config.theme.on_surface, "#00ff00");
    }

    #[test]
    fn unknown_widget_is_a_warning_not_an_error() {
        let text = r#"
            [[bars]]
            start = ["workspaces", "flux_capacitor"]
        "#;
        let (config, warnings) = Config::from_toml(text, Path::new("test.toml")).unwrap();
        assert_eq!(config.bars[0].start[1], WidgetKind::Unknown);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn bad_values_warn() {
        let mut config = Config::default();
        config.workspaces.count = 10;
        config.bars.push(Bar::default());
        config.keybinds.push(Keybind { keys: "SUPER + F12".into(), action: "explode".into(), enabled: true });
        let warnings = config.validate();
        assert_eq!(warnings.len(), 3, "{warnings:?}");
    }

    #[test]
    fn widget_ids_round_trip() {
        for (kind, _) in WidgetKind::AVAILABLE {
            assert_eq!(WidgetKind::from_id(kind.id()), kind);
        }
    }

    #[test]
    fn wallpaper_per_monitor_falls_back_to_default() {
        let mut w = Wallpaper { default: "/a.png".into(), ..Default::default() };
        w.monitors.insert("DP-2".into(), "/b.png".into());
        assert_eq!(w.for_monitor("DP-1"), Some("/a.png"));
        assert_eq!(w.for_monitor("DP-2"), Some("/b.png"));
        w.default.clear();
        assert_eq!(w.for_monitor("DP-1"), None);
    }

    #[test]
    fn number_arrays_are_written_on_one_line() {
        let text = "a = [\n    1,\n    2,\n]\ncells = [\n    [\n    1,\n    2,\n],\n    [\n    3,\n    4,\n],\n]\nnames = [\n    \"x\",\n]\n";
        let compact = compact_number_arrays(text);
        assert_eq!(compact, "a = [1, 2]\ncells = [[1, 2], [3, 4]]\nnames = [\n    \"x\",\n]\n");
        let mut config = Config::default();
        config.zones.layouts.push(crate::CustomLayout::new("Coding", crate::ZoneLayout::Grid.built_in_grid().unwrap()));
        let written = config.to_toml().unwrap();
        assert!(written.contains("cells = [[1, 2], [3, 4]]"), "{written}");
        assert_eq!(Config::from_toml(&written, Path::new("x")).unwrap().0, config);
    }

    #[test]
    fn save_is_atomic_and_loadable() {
        let dir = std::env::temp_dir().join(format!("cls-config-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        Config::default().save(&path).unwrap();
        let (loaded, _) = Config::load(&path).unwrap();
        assert_eq!(loaded, Config::default());
        assert!(!path.with_extension("toml.tmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dms_animations_launcher_positions_and_power_menu_round_trip() {
        let mut config = Config::default();
        config.theme.animation_speed = AnimationSpeed::Long;
        config.theme.animation_effect = AnimationEffect::Fluid;
        config.theme.density = Density::Compact;
        config.theme.modal_darken_background = false;
        config.launcher.size = LauncherSize::Micro;
        config.launcher.position = LauncherPosition::BottomLeft;
        config.launcher.open_from_trigger = false;
        config.power_menu.grid_layout = false;
        config.power_menu.actions = vec!["lock".into(), "poweroff".into()];
        config.bars[0].end.push(WidgetKind::Bluetooth);

        let text = config.to_toml().unwrap();
        let (parsed, warnings) = Config::from_toml(&text, Path::new("dms.toml")).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(parsed, config);
        assert_eq!(parsed.theme.effective_animation_ms(), 420);
        assert_eq!(LauncherPosition::parse("top_left"), Some(LauncherPosition::TopLeft));
        assert_eq!(LauncherPosition::parse("bottom-right"), Some(LauncherPosition::BottomRight));
        assert_eq!(WidgetKind::from_id("bluetooth"), WidgetKind::Bluetooth);
    }

    #[test]
    fn default_keybinds_have_no_overlaps_and_validate_cleanly() {
        let config = Config::default();
        let warnings = config.validate();
        assert!(warnings.is_empty(), "default config produced warnings: {warnings:?}");

        let mut dup = Config::default();
        dup.keybinds.push(Keybind { keys: "SUPER + 1".into(), action: "launcher".into(), enabled: true });
        dup.keybinds.push(Keybind { keys: "ALT + Tab".into(), action: "settings".into(), enabled: true });
        let w = dup.validate();
        assert!(w.iter().any(|m| m.contains("workspace bind")), "{w:?}");
        assert!(w.iter().any(|m| m.contains("switcher bind")), "{w:?}");
    }

    #[test]
    fn hybrid_igpu_vulkan_icd_filters_out_nvidia() {
        let base = std::env::temp_dir().join(format!("cls-icd-test-{}", std::process::id()));
        let drm = base.join("drm");
        let icd = base.join("icd.d");
        std::fs::create_dir_all(drm.join("card1/device")).unwrap();
        std::fs::create_dir_all(drm.join("card2/device")).unwrap();
        std::fs::create_dir_all(&icd).unwrap();

        std::fs::write(drm.join("card1/device/vendor"), "0x1002\n").unwrap();
        std::fs::write(drm.join("card1/device/boot_vga"), "1\n").unwrap();
        std::fs::write(drm.join("card2/device/vendor"), "0x10de\n").unwrap();
        std::fs::write(drm.join("card2/device/boot_vga"), "0\n").unwrap();
        std::fs::write(icd.join("radeon_icd.json"), "{}").unwrap();
        std::fs::write(icd.join("radeon_icd.i686.json"), "{}").unwrap();
        std::fs::write(icd.join("nvidia_icd.json"), "{}").unwrap();

        let picked = preferred_igpu_vulkan_icd_in(&drm, &icd).unwrap();
        assert_eq!(picked, icd.join("radeon_icd.json").to_string_lossy());

        // If NVIDIA is the primary/MUX GPU, never filter it out.
        std::fs::write(drm.join("card1/device/boot_vga"), "0\n").unwrap();
        std::fs::write(drm.join("card2/device/boot_vga"), "1\n").unwrap();
        assert_eq!(preferred_igpu_vulkan_icd_in(&drm, &icd), None);

        std::fs::remove_dir_all(base).unwrap();
    }
}
