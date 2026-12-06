//! A snapshot of the Hyprland state the widgets need, refreshed on events.
//!
//! Every refresh is two small socket requests (`monitors all`, `workspaces`), plus
//! `clients` when a dock needs the window list. Event
//! bursts are coalesced before refreshing, so switching workspaces costs one refresh,
//! not one per event.

use std::collections::HashSet;

use cls_config::Workspaces as WorkspaceConfig;
use cls_hypr::workspaces::WorkspaceMap;
use cls_hypr::{Client, Event, Monitor, Workspace};

#[derive(Debug, Clone)]
pub struct HyprState {
    pub monitors: Vec<Monitor>,
    pub workspaces: Vec<Workspace>,
    /// Every window; only fetched when something (a dock) shows them.
    pub clients: Vec<Client>,
    pub map: WorkspaceMap,
    /// Workspaces holding a window that asked for attention and has not been seen yet.
    pub urgent: HashSet<i64>,
}

impl HyprState {
    pub fn empty(config: &WorkspaceConfig) -> Self {
        Self {
            monitors: Vec::new(),
            workspaces: Vec::new(),
            clients: Vec::new(),
            map: WorkspaceMap::new(config, std::iter::empty()),
            urgent: HashSet::new(),
        }
    }

    pub fn fetch(config: &WorkspaceConfig, urgent: HashSet<i64>, with_clients: bool) -> cls_hypr::Result<Self> {
        let monitors = cls_hypr::monitors_all()?;
        let workspaces = cls_hypr::workspaces()?;
        let clients = if with_clients { cls_hypr::clients()? } else { Vec::new() };
        let map = WorkspaceMap::new(config, monitors.iter().map(|m| m.name.as_str()));
        let mut state = Self { monitors, workspaces, clients, map, urgent };
        // A workspace stops being urgent once it is shown.
        let shown: Vec<i64> = state.monitors.iter().map(|m| m.active_workspace.id).collect();
        state.urgent.retain(|id| !shown.contains(id));
        Ok(state)
    }

    pub fn monitor(&self, name: &str) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.name == name)
    }

    pub fn workspace(&self, id: i64) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }
}

/// What an event means for us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Nothing we display changed.
    None,
    /// Workspaces, monitors, focus or titles changed: refresh the snapshot.
    Refresh,
    /// Monitors were added or removed: rebuild the bars too.
    Monitors,
}

pub fn classify(event: &Event) -> Change {
    match event.name.as_str() {
        "monitoradded" | "monitoraddedv2" | "monitorremoved" | "monitorremovedv2" | "configreloaded" => {
            Change::Monitors
        }
        "workspace" | "workspacev2" | "focusedmon" | "focusedmonv2" | "createworkspace" | "createworkspacev2"
        | "destroyworkspace" | "destroyworkspacev2" | "moveworkspace" | "moveworkspacev2" | "renameworkspace"
        | "activewindow" | "activewindowv2" | "windowtitle" | "windowtitlev2" | "openwindow" | "closewindow"
        | "movewindow" | "movewindowv2" | "fullscreen" | "urgent" | "activespecial" | "activespecialv2"
        | "changefloatingmode" | "moveintogroup" | "moveoutofgroup" | "togglegroup"
        | "openlayer" | "closelayer" => {
            Change::Refresh
        }
        _ => Change::None,
    }
}

/// For an `urgent>>ADDRESS` event, find the workspace of that window.
pub fn urgent_workspace(event: &Event) -> Option<i64> {
    if event.name != "urgent" {
        return None;
    }
    let address = format!("0x{}", event.data.trim_start_matches("0x"));
    let clients = cls_hypr::clients().ok()?;
    clients.into_iter().find(|c| c.address == address).map(|c| c.workspace.id)
}
