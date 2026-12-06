use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Config, normalize_keys};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneLayout {
    #[default]
    Columns,
    Thirds,
    Rows,
    Grid,
    Priority,
    Focus,
}

impl ZoneLayout {
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::Columns, "Two columns"),
        (Self::Thirds, "Three columns"),
        (Self::Rows, "Two rows"),
        (Self::Grid, "2 × 2 grid"),
        (Self::Priority, "Wide center column"),
        (Self::Focus, "Single centered window"),
    ];
}

pub const ZONE_ACTIONS: [(&str, &str); 8] = [
    ("pick", "Show the zone picker"),
    ("next", "Next zone"),
    ("prev", "Previous zone"),
    ("unsnap", "Return to tiling"),
    ("1", "Snap to zone 1"),
    ("2", "Snap to zone 2"),
    ("3", "Snap to zone 3"),
    ("4", "Snap to zone 4"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Zones {
    pub enabled: bool,
    pub layout: ZoneLayout,
    pub gap: u16,
    pub monitors: BTreeMap<String, ZoneLayout>,
    pub keys: BTreeMap<String, String>,
}

impl Default for Zones {
    fn default() -> Self {
        Self {
            enabled: false,
            layout: ZoneLayout::default(),
            gap: 8,
            monitors: BTreeMap::new(),
            keys: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Optional zone shortcuts have lower priority than existing CLS controls.
    /// Validation and Lua generation must agree about which combinations are safe.
    pub fn zone_binds(&self, warnings: &mut Vec<String>) -> Vec<(&str, &str)> {
        if !self.zones.enabled || self.zones.keys.is_empty() {
            return Vec::new();
        }
        let mut used: HashSet<_> = self
            .keybinds
            .iter()
            .filter(|b| b.enabled)
            .map(|b| normalize_keys(&b.keys))
            .collect();
        if self.hyprland.workspace_binds {
            for n in 1..=self.workspaces.count.min(10) {
                for extra in ["", "SHIFT + "] {
                    used.insert(normalize_keys(&format!(
                        "{} + {extra}{}",
                        self.hyprland.modifier,
                        n % 10
                    )));
                }
            }
        }
        if self.switcher.enabled {
            let modifier = crate::switcher_modifier(&self.switcher.modifier).map_or("ALT", |(m, _)| m);
            for key in ["Tab", "SHIFT + Tab", &self.switcher.same_app_key] {
                used.insert(normalize_keys(&format!("{modifier} + {key}")));
            }
        }
        let mut binds = Vec::new();
        for (action, keys) in &self.zones.keys {
            let keys = keys.trim();
            if keys.is_empty() {
                continue;
            }
            if !ZONE_ACTIONS.iter().any(|(a, _)| a == action) {
                warnings.push(format!("Unknown zone action {action:?}"));
            } else if !used.insert(normalize_keys(keys)) {
                warnings.push(format!("Skipped zone shortcut {action}: {keys} is already assigned"));
            } else {
                binds.push((action.as_str(), keys));
            }
        }
        binds
    }
}
