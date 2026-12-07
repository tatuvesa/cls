//! Config for the notepad, the dash (wallpaper browser and media) and update checks.

use serde::{Deserialize, Serialize};

/// Where the notepad opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotepadMode {
    /// A panel that slides in from the side of the screen.
    #[default]
    Panel,
    /// A normal window you can move, tile or float.
    Window,
}

impl NotepadMode {
    pub const ALL: [(NotepadMode, &'static str); 2] =
        [(NotepadMode::Panel, "Side panel"), (NotepadMode::Window, "Window")];
}

/// Which side the notepad panel comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotepadEdge {
    Left,
    #[default]
    Right,
}

/// Scratch notes in tabs (SUPER + SHIFT + N), like DMS's notepad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notepad {
    pub enabled: bool,
    pub mode: NotepadMode,
    pub edge: NotepadEdge,
    /// Panel width in pixels (also the window's starting width).
    pub width: u32,
    pub monospace: bool,
    /// Text size in points; 0 uses the theme's font size.
    pub font_size: f32,
    /// Wrap long lines.
    pub wrap: bool,
    /// Files opened in the notepad are saved as you type (scratch notes always are).
    pub autosave_files: bool,
}

impl Default for Notepad {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: NotepadMode::Panel,
            edge: NotepadEdge::Right,
            width: 560,
            monospace: false,
            font_size: 0.0,
            wrap: true,
            autosave_files: false,
        }
    }
}

/// The page the dash opens on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DashTab {
    #[default]
    Wallpapers,
    Media,
}

impl DashTab {
    pub fn as_str(self) -> &'static str {
        match self {
            DashTab::Wallpapers => "wallpapers",
            DashTab::Media => "media",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "wallpapers" | "wallpaper" => Some(DashTab::Wallpapers),
            "media" => Some(DashTab::Media),
            _ => None,
        }
    }
}

/// A dashboard popup (SUPER + Y): a wallpaper browser and a media player page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dash {
    pub enabled: bool,
    pub tab: DashTab,
    pub width: u32,
    pub height: u32,
    /// Wallpaper thumbnails per row.
    pub columns: u32,
}

impl Default for Dash {
    fn default() -> Self {
        Self { enabled: true, tab: DashTab::Wallpapers, width: 920, height: 600, columns: 4 }
    }
}

/// Checking for package updates (the `updates` bar widget).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Minutes between checks. Checks only run while a bar shows the `updates` widget.
    pub interval_minutes: u32,
    /// AUR packages too, through paru or yay when one is installed.
    pub aur: bool,
    pub flatpak: bool,
    /// A notification when more updates are waiting than at the last check.
    pub notify: bool,
    /// Hide the widget while everything is up to date.
    pub hide_when_current: bool,
    /// The command "Update all" runs in your terminal; empty picks one for the package
    /// manager found (`paru`, `yay`, `sudo pacman -Syu`, `sudo dnf upgrade`, ...).
    pub command: String,
    /// Packages never counted.
    pub ignore: Vec<String>,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            interval_minutes: 360,
            aur: true,
            flatpak: true,
            notify: true,
            hide_when_current: true,
            command: String::new(),
            ignore: Vec::new(),
        }
    }
}

pub(crate) fn validate(config: &crate::Config, out: &mut Vec<String>) {
    if config.notepad.width < 280 {
        out.push("notepad.width: at least 280".into());
    }
    if config.dash.columns == 0 || config.dash.columns > 8 {
        out.push("dash.columns: 1 to 8".into());
    }
    if config.updates.interval_minutes < 15 {
        out.push("updates.interval_minutes: at least 15".into());
    }
}
