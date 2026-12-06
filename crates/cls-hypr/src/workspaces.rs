//! Per-monitor workspaces.
//!
//! Hyprland has one global list of workspace ids. CLS gives each monitor a block of them:
//! with `block_size = 10`, the first monitor owns 1-9, the second 11-19, and so on.
//! "Workspace 2" then always means "workspace 2 *of this monitor*".
//!
//! The monitor order must be identical here and in the generated Lua (`lua.rs`), so both
//! use the same rule: the configured `monitor_order` first, then every other monitor
//! Hyprland knows about (including disabled ones) in connection order (Hyprland's monitor
//! id). A monitor plugged in later therefore always gets the next free block and never
//! renumbers the monitors that were already there.

use cls_config::Workspaces as WorkspaceConfig;

/// Resolve the full monitor order from the configured order and the known output names.
/// `known` must be in connection order (see [`crate::monitors_all`], which sorts by id).
pub fn monitor_order<'a>(configured: &[String], known: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    for name in configured {
        if !order.contains(name) {
            order.push(name.clone());
        }
    }
    for name in known {
        if !order.iter().any(|o| o == name) {
            order.push(name.to_owned());
        }
    }
    order
}

/// The mapping between local workspace numbers (1..=count, per monitor) and Hyprland ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMap {
    pub per_monitor: bool,
    pub count: u32,
    pub block_size: u32,
    pub order: Vec<String>,
}

impl WorkspaceMap {
    pub fn new<'a>(config: &WorkspaceConfig, known_monitors: impl IntoIterator<Item = &'a str>) -> Self {
        let count = config.count.max(1);
        // Never let blocks overlap, even if the config is wrong.
        let block_size = config.block_size.max(count + 1);
        Self {
            per_monitor: config.per_monitor,
            count,
            block_size,
            order: monitor_order(&config.monitor_order, known_monitors),
        }
    }

    /// First id of a monitor's block, minus one (local n maps to `offset + n`).
    /// Unknown monitors and the non-per-monitor mode both get offset 0.
    pub fn offset(&self, monitor: &str) -> i64 {
        if !self.per_monitor {
            return 0;
        }
        self.order
            .iter()
            .position(|m| m == monitor)
            .map(|i| i as i64 * self.block_size as i64)
            .unwrap_or(0)
    }

    /// Hyprland id for local workspace `n` on `monitor`.
    pub fn global(&self, monitor: &str, n: u32) -> i64 {
        self.offset(monitor) + n as i64
    }

    /// Which monitor's block a Hyprland id belongs to, and its local number.
    /// Returns `None` for ids outside every block (named/special workspaces, gaps).
    pub fn local(&self, id: i64) -> Option<(&str, u32)> {
        if !self.per_monitor || id <= 0 {
            return None;
        }
        let block = self.block_size as i64;
        let index = (id / block) as usize;
        let n = (id % block) as u32;
        if n == 0 || n > self.count {
            return None;
        }
        self.order.get(index).map(|m| (m.as_str(), n))
    }

    /// Local number for display: the per-monitor number when it belongs to `monitor`,
    /// otherwise the raw Hyprland id.
    pub fn label(&self, monitor: &str, id: i64) -> i64 {
        match self.local(id) {
            Some((m, n)) if m == monitor => n as i64,
            _ => id,
        }
    }

    /// Ids a bar on `monitor` should consider part of its workspace list.
    pub fn range(&self, monitor: &str) -> std::ops::RangeInclusive<i64> {
        let offset = self.offset(monitor);
        offset + 1..=offset + self.count as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(order: &[&str], known: &[&str]) -> WorkspaceMap {
        let config = WorkspaceConfig {
            monitor_order: order.iter().map(|s| s.to_string()).collect(),
            ..WorkspaceConfig::default()
        };
        WorkspaceMap::new(&config, known.iter().copied())
    }

    #[test]
    fn order_is_configured_then_connection_order() {
        let m = map(&["HDMI-A-1"], &["DP-2", "DP-1", "HDMI-A-1", "DP-1"]);
        assert_eq!(m.order, vec!["HDMI-A-1", "DP-2", "DP-1"]);
    }

    #[test]
    fn a_new_monitor_never_renumbers_old_ones() {
        // CLSTEST sorts before WAYLAND-1 by name, but was connected later.
        let before = map(&[], &["WAYLAND-1"]);
        let after = map(&[], &["WAYLAND-1", "CLSTEST"]);
        assert_eq!(before.offset("WAYLAND-1"), after.offset("WAYLAND-1"));
        assert_eq!(after.offset("CLSTEST"), 10);
    }

    #[test]
    fn blocks_per_monitor() {
        let m = map(&[], &["DP-1", "DP-2"]);
        assert_eq!(m.global("DP-1", 2), 2);
        assert_eq!(m.global("DP-2", 2), 12);
        assert_eq!(m.local(12), Some(("DP-2", 2)));
        assert_eq!(m.local(10), None);
        assert_eq!(m.local(-98), None);
        assert_eq!(m.label("DP-2", 12), 2);
        assert_eq!(m.label("DP-1", 12), 12);
        assert_eq!(m.range("DP-2"), 11..=19);
    }

    #[test]
    fn unknown_monitor_and_disabled_mode_use_plain_ids() {
        let m = map(&[], &["DP-1"]);
        assert_eq!(m.global("NOPE-1", 3), 3);
        let flat = WorkspaceMap::new(&WorkspaceConfig { per_monitor: false, ..Default::default() }, ["DP-1", "DP-2"]);
        assert_eq!(flat.global("DP-2", 3), 3);
        assert_eq!(flat.local(13), None);
    }

    #[test]
    fn bad_config_never_overlaps() {
        let config = WorkspaceConfig { count: 12, block_size: 10, ..Default::default() };
        let m = WorkspaceMap::new(&config, ["A", "B"]);
        assert_eq!(m.block_size, 13);
        assert_eq!(m.global("B", 12), 25);
    }
}
