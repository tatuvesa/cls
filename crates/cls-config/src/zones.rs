use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Config, normalize_keys};

/// A built-in template or a custom layout from `[[zones.layouts]]`, by name.
/// Stored as a plain string: built-in keys first, anything else is a custom name.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum ZoneLayout {
    #[default]
    Columns,
    Thirds,
    Rows,
    Grid,
    Priority,
    Focus,
    Custom(String),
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
    const KEYS: [&'static str; 6] = ["columns", "thirds", "rows", "grid", "priority", "focus"];

    pub fn key(&self) -> &str {
        match self {
            Self::Custom(name) => name,
            built_in => Self::KEYS[Self::ALL.iter().position(|(l, _)| l == built_in).unwrap_or(0)],
        }
    }

    pub fn from_key(key: &str) -> Self {
        match Self::KEYS.iter().position(|k| *k == key) {
            Some(i) => Self::ALL[i].0.clone(),
            None => Self::Custom(key.to_owned()),
        }
    }

    pub fn is_built_in_key(key: &str) -> bool {
        Self::KEYS.contains(&key)
    }

    /// The built-in templates as grids. Custom layouts use the same model.
    pub fn built_in_grid(&self) -> Option<ZoneGrid> {
        let (columns, rows, cells): (&[u32], &[u32], &[&[u16]]) = match self {
            Self::Columns => (&[1, 1], &[1], &[&[1, 2]]),
            Self::Thirds => (&[1, 1, 1], &[1], &[&[1, 2, 3]]),
            Self::Rows => (&[1], &[1, 1], &[&[1], &[2]]),
            Self::Grid => (&[1, 1], &[1, 1], &[&[1, 2], &[3, 4]]),
            Self::Priority => (&[1, 2, 1], &[1], &[&[1, 2, 3]]),
            Self::Focus => (&[1, 4, 1], &[1], &[&[0, 1, 0]]),
            Self::Custom(_) => return None,
        };
        Some(ZoneGrid {
            columns: columns.to_vec(),
            rows: rows.to_vec(),
            cells: cells.iter().map(|r| r.to_vec()).collect(),
        })
    }
}

impl Serialize for ZoneLayout {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.key())
    }
}

impl<'de> Deserialize<'de> for ZoneLayout {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::from_key(&String::deserialize(d)?))
    }
}

/// Where a zone sits in a grid, in whole cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub row: usize,
    pub col: usize,
    pub rows: usize,
    pub cols: usize,
}

/// Weighted columns and rows plus the zone number of every cell, like the
/// FancyZones grid editor. A zone is a rectangle of equal cells; 0 is empty.
/// Zones are numbered by first appearance, left to right from the top row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneGrid {
    pub columns: Vec<u32>,
    pub rows: Vec<u32>,
    pub cells: Vec<Vec<u16>>,
}

/// Smallest track the editor creates, as a fraction of the screen.
const MIN_TRACK: f64 = 0.04;

impl ZoneGrid {
    pub fn single() -> Self {
        Self { columns: vec![1], rows: vec![1], cells: vec![vec![1]] }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.columns.is_empty() || self.rows.is_empty() {
            return Err("needs at least one column and one row".into());
        }
        if self.columns.iter().chain(&self.rows).any(|&w| w == 0) {
            return Err("column and row sizes must be above zero".into());
        }
        if self.cells.len() != self.rows.len() || self.cells.iter().any(|r| r.len() != self.columns.len()) {
            return Err(format!(
                "cells must have {} rows of {} numbers",
                self.rows.len(),
                self.columns.len()
            ));
        }
        let mut seen = HashSet::new();
        for (r, row) in self.cells.iter().enumerate() {
            for (c, &id) in row.iter().enumerate() {
                if id == 0 || !seen.insert(id) {
                    continue;
                }
                let span = self.span_from(r, c);
                let area = self.cells.iter().flatten().filter(|&&v| v == id).count();
                if area != span.rows * span.cols || !self.span_is(span, id) {
                    return Err(format!("zone {id} is not a rectangle"));
                }
            }
        }
        if seen.is_empty() {
            return Err("has no zones".into());
        }
        Ok(())
    }

    /// The bounding box of the zone whose first cell is at (r, c).
    fn span_from(&self, r: usize, c: usize) -> Span {
        let id = self.cells[r][c];
        let (mut r1, mut c1) = (r, c);
        for (ri, row) in self.cells.iter().enumerate() {
            for (ci, &v) in row.iter().enumerate() {
                if v == id {
                    r1 = r1.max(ri);
                    c1 = c1.max(ci);
                }
            }
        }
        let c0 = (0..self.columns.len())
            .find(|&ci| self.cells.iter().any(|row| row[ci] == id))
            .unwrap_or(c);
        Span { row: r, col: c0, rows: r1 - r + 1, cols: c1 - c0 + 1 }
    }

    fn span_is(&self, s: Span, id: u16) -> bool {
        (s.row..s.row + s.rows).all(|r| (s.col..s.col + s.cols).all(|c| self.cells[r][c] == id))
    }

    /// Zones in number order. Assumes a valid grid.
    pub fn zones(&self) -> Vec<Span> {
        let mut seen = HashSet::new();
        let mut spans = Vec::new();
        for (r, row) in self.cells.iter().enumerate() {
            for (c, &id) in row.iter().enumerate() {
                if id != 0 && seen.insert(id) {
                    spans.push(self.span_from(r, c));
                }
            }
        }
        spans
    }

    /// Renumber zones in display order and drop grid lines no zone uses.
    pub fn normalize(&mut self) {
        let mut map = BTreeMap::new();
        for id in self.cells.iter().flatten().copied().filter(|&id| id != 0) {
            let next = map.len() as u16 + 1;
            map.entry(id).or_insert(next);
        }
        for cell in self.cells.iter_mut().flatten() {
            *cell = map.get(cell).copied().unwrap_or(0);
        }
        let mut r = 1;
        while r < self.rows.len() {
            if self.cells[r] == self.cells[r - 1] {
                self.rows[r - 1] += self.rows.remove(r);
                self.cells.remove(r);
            } else {
                r += 1;
            }
        }
        let mut c = 1;
        while c < self.columns.len() {
            if self.cells.iter().all(|row| row[c] == row[c - 1]) {
                self.columns[c - 1] += self.columns.remove(c);
                for row in &mut self.cells {
                    row.remove(c);
                }
            } else {
                c += 1;
            }
        }
    }

    pub fn transposed(&self) -> Self {
        Self {
            columns: self.rows.clone(),
            rows: self.columns.clone(),
            cells: (0..self.columns.len())
                .map(|c| self.cells.iter().map(|row| row[c]).collect())
                .collect(),
        }
    }

    /// Scale weights to roughly `total` so splits have room for precision.
    fn rescale(&mut self, total: u32) {
        for tracks in [&mut self.columns, &mut self.rows] {
            let sum: u64 = tracks.iter().map(|&w| u64::from(w)).sum();
            for w in tracks.iter_mut() {
                *w = ((u64::from(*w) * u64::from(total) / sum.max(1)) as u32).max(1);
            }
        }
    }

    /// Start of every column (and the end) as fractions of the width.
    pub fn edges(tracks: &[u32]) -> Vec<f64> {
        let sum: u64 = tracks.iter().map(|&w| u64::from(w)).sum();
        let mut at = 0;
        let mut edges = vec![0.0];
        for &w in tracks {
            at += u64::from(w);
            edges.push(at as f64 / sum.max(1) as f64);
        }
        edges
    }

    /// A zone as fractions of the screen: (x, y, w, h).
    pub fn fraction(&self, s: Span) -> (f64, f64, f64, f64) {
        let (xs, ys) = (Self::edges(&self.columns), Self::edges(&self.rows));
        (xs[s.col], ys[s.row], xs[s.col + s.cols] - xs[s.col], ys[s.row + s.rows] - ys[s.row])
    }

    pub fn zone_at(&self, x: f64, y: f64) -> Option<usize> {
        self.zones().iter().position(|&s| {
            let (zx, zy, zw, zh) = self.fraction(s);
            x >= zx && x < zx + zw && y >= zy && y < zy + zh
        })
    }

    /// Split zone `index` with a line at `at` (a fraction of the screen): a
    /// vertical line makes left and right zones. Snaps to an existing grid line
    /// nearby. Returns false if the line would leave a sliver.
    pub fn split(&mut self, index: usize, vertical: bool, at: f64) -> bool {
        if !vertical {
            // Zone order differs in the transposed grid, so find the zone by its cell.
            let Some(span) = self.zones().get(index).copied() else { return false };
            let mut t = self.transposed();
            let Some(i) = t.zones().iter().position(|z| z.row == span.col && z.col == span.row) else {
                return false;
            };
            let done = t.split(i, true, at);
            *self = t.transposed();
            self.normalize();
            return done;
        }
        let Some(span) = self.zones().get(index).copied() else { return false };
        self.rescale(10_000);
        let xs = Self::edges(&self.columns);
        let (start, end) = (xs[span.col], xs[span.col + span.cols]);
        if at < start + MIN_TRACK || at > end - MIN_TRACK {
            return false;
        }
        let id = self.cells[span.row][span.col];
        let existing = (span.col + 1..span.col + span.cols).find(|&b| (xs[b] - at).abs() < 0.01);
        let boundary = match existing {
            Some(b) => b,
            None => {
                let Some(t) = (span.col..span.col + span.cols).find(|&t| at > xs[t] && at < xs[t + 1]) else {
                    return false;
                };
                let w = self.columns[t];
                let left = ((f64::from(w) * (at - xs[t]) / (xs[t + 1] - xs[t])).round() as u32).clamp(1, w - 1);
                self.columns[t] = left;
                self.columns.insert(t + 1, w - left);
                for row in &mut self.cells {
                    let v = row[t];
                    row.insert(t + 1, v);
                }
                t + 1
            }
        };
        let end_col = span.col + span.cols + usize::from(existing.is_none());
        let new = self.cells.iter().flatten().max().copied().unwrap_or(0) + 1;
        for r in span.row..span.row + span.rows {
            for c in boundary..end_col {
                if self.cells[r][c] == id {
                    self.cells[r][c] = new;
                }
            }
        }
        self.normalize();
        true
    }

    /// The zones a merge of `indices` takes: everything inside the smallest
    /// rectangle that holds them without cutting another zone.
    pub fn closure(&self, indices: &[usize]) -> Vec<usize> {
        let spans = self.zones();
        let chosen: Vec<Span> = indices.iter().filter_map(|&i| spans.get(i).copied()).collect();
        let Some(first) = chosen.first() else { return Vec::new() };
        let (mut r0, mut c0, mut r1, mut c1) = (first.row, first.col, first.row + first.rows, first.col + first.cols);
        for s in &chosen {
            r0 = r0.min(s.row);
            c0 = c0.min(s.col);
            r1 = r1.max(s.row + s.rows);
            c1 = c1.max(s.col + s.cols);
        }
        loop {
            let mut grown = false;
            for s in &spans {
                let touches = s.row < r1 && s.row + s.rows > r0 && s.col < c1 && s.col + s.cols > c0;
                let inside = s.row >= r0 && s.row + s.rows <= r1 && s.col >= c0 && s.col + s.cols <= c1;
                if touches && !inside {
                    r0 = r0.min(s.row);
                    c0 = c0.min(s.col);
                    r1 = r1.max(s.row + s.rows);
                    c1 = c1.max(s.col + s.cols);
                    grown = true;
                }
            }
            if !grown {
                break;
            }
        }
        (0..spans.len())
            .filter(|&i| {
                let s = spans[i];
                s.row >= r0 && s.row + s.rows <= r1 && s.col >= c0 && s.col + s.cols <= c1
            })
            .collect()
    }

    /// Merge the chosen zones and anything else needed to keep a rectangle.
    /// Empty cells inside that rectangle join the merged zone.
    pub fn merge(&mut self, indices: &[usize]) -> bool {
        let spans = self.zones();
        let taken = self.closure(indices);
        if taken.len() < 2 {
            return false;
        }
        let r0 = taken.iter().map(|&i| spans[i].row).min().unwrap_or(0);
        let c0 = taken.iter().map(|&i| spans[i].col).min().unwrap_or(0);
        let r1 = taken.iter().map(|&i| spans[i].row + spans[i].rows).max().unwrap_or(0);
        let c1 = taken.iter().map(|&i| spans[i].col + spans[i].cols).max().unwrap_or(0);
        let id = self.cells[spans[taken[0]].row][spans[taken[0]].col];
        for row in &mut self.cells[r0..r1] {
            for cell in &mut row[c0..c1] {
                *cell = id;
            }
        }
        self.normalize();
        true
    }

    /// Weights as thousandths, which reads well in config.toml.
    pub fn tidy(&mut self) {
        self.normalize();
        self.rescale(1000);
    }

    /// Move the grid line before column `boundary` (or row) to `at`. Both
    /// neighbouring tracks keep at least the minimum size.
    pub fn move_line(&mut self, vertical: bool, boundary: usize, at: f64) {
        if !vertical {
            let mut t = self.transposed();
            t.move_line(true, boundary, at);
            *self = t.transposed();
            return;
        }
        if boundary == 0 || boundary >= self.columns.len() {
            return;
        }
        self.rescale(10_000);
        let xs = Self::edges(&self.columns);
        let at = at.clamp(xs[boundary - 1] + MIN_TRACK, xs[boundary + 1] - MIN_TRACK);
        if xs[boundary + 1] - xs[boundary - 1] < 2.0 * MIN_TRACK {
            return;
        }
        let pair = self.columns[boundary - 1] + self.columns[boundary];
        let span = xs[boundary + 1] - xs[boundary - 1];
        let left = ((f64::from(pair) * (at - xs[boundary - 1]) / span).round() as u32).clamp(1, pair - 1);
        self.columns[boundary - 1] = left;
        self.columns[boundary] = pair - left;
    }

    /// Whether the line before column `boundary` separates two different
    /// cells in row `row` (so it is a visible divider there).
    pub fn is_divider(&self, vertical: bool, boundary: usize, cross: usize) -> bool {
        if vertical {
            self.cells.get(cross).is_some_and(|row| boundary > 0 && boundary < row.len() && row[boundary] != row[boundary - 1])
        } else {
            boundary > 0
                && boundary < self.cells.len()
                && self.cells[boundary].get(cross) != self.cells[boundary - 1].get(cross)
        }
    }
}

/// A named layout from `[[zones.layouts]]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomLayout {
    pub name: String,
    pub columns: Vec<u32>,
    pub rows: Vec<u32>,
    pub cells: Vec<Vec<u16>>,
}

impl CustomLayout {
    pub fn grid(&self) -> ZoneGrid {
        ZoneGrid { columns: self.columns.clone(), rows: self.rows.clone(), cells: self.cells.clone() }
    }

    pub fn new(name: &str, grid: ZoneGrid) -> Self {
        Self { name: name.to_owned(), columns: grid.columns, rows: grid.rows, cells: grid.cells }
    }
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
    /// Hold `drag_modifier` while dragging a window with `drag_bind` to snap into a zone.
    pub drag_snap: bool,
    /// Modifier held during window drag to activate zone snapping (`SHIFT`, `CTRL`, `ALT`).
    pub drag_modifier: String,
    /// Hyprland mouse drag bind (e.g. `SUPER + mouse:272`).
    pub drag_bind: String,
    /// Clear the window's `cls-zone-*` tag when dragged without the snap modifier.
    pub unsnap_on_drag: bool,
    pub monitors: BTreeMap<String, ZoneLayout>,
    pub keys: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<CustomLayout>,
}

impl Default for Zones {
    fn default() -> Self {
        Self {
            enabled: false,
            layout: ZoneLayout::default(),
            gap: 8,
            drag_snap: false,
            drag_modifier: "SHIFT".into(),
            drag_bind: "SUPER + mouse:272".into(),
            unsnap_on_drag: true,
            monitors: BTreeMap::new(),
            keys: BTreeMap::new(),
            layouts: Vec::new(),
        }
    }
}

impl Zones {
    /// The grid for a layout. A missing or broken custom layout falls back to
    /// two columns so the picker keeps working; `validate` reports it.
    pub fn grid(&self, layout: &ZoneLayout) -> ZoneGrid {
        if let Some(grid) = layout.built_in_grid() {
            return grid;
        }
        self.layouts
            .iter()
            .find(|l| l.name == layout.key())
            .map(CustomLayout::grid)
            .filter(|g| g.validate().is_ok())
            .unwrap_or_else(|| ZoneLayout::Columns.built_in_grid().unwrap_or_else(ZoneGrid::single))
    }

    pub fn layout_for(&self, monitor: &str) -> &ZoneLayout {
        self.monitors.get(monitor).unwrap_or(&self.layout)
    }

    pub fn grid_for(&self, monitor: &str) -> ZoneGrid {
        self.grid(self.layout_for(monitor))
    }

    pub fn validate(&self, warnings: &mut Vec<String>) {
        let mut names = HashSet::new();
        for layout in &self.layouts {
            if layout.name.trim().is_empty() || ZoneLayout::is_built_in_key(&layout.name) {
                warnings.push(format!("zone layout name {:?} is empty or taken by a built-in layout", layout.name));
            }
            if !names.insert(layout.name.as_str()) {
                warnings.push(format!("zone layout {:?} is defined more than once", layout.name));
            }
            if let Err(e) = layout.grid().validate() {
                warnings.push(format!("zone layout {:?} {e}; using two columns instead", layout.name));
            }
        }
        for used in std::iter::once(&self.layout).chain(self.monitors.values()) {
            if let ZoneLayout::Custom(name) = used
                && !names.contains(name.as_str())
            {
                warnings.push(format!("zone layout {name:?} does not exist; using two columns instead"));
            }
        }
        if !matches!(self.drag_modifier.to_ascii_uppercase().as_str(), "SHIFT" | "CTRL" | "CONTROL" | "ALT") {
            warnings.push(format!(
                "zones.drag_modifier {:?} is not supported (use SHIFT, CTRL, or ALT)",
                self.drag_modifier
            ));
        }
        if self.drag_snap && !self.drag_bind.contains("mouse:") {
            warnings.push(format!(
                "zones.drag_bind {:?} should include a mouse button such as `SUPER + mouse:272`",
                self.drag_bind
            ));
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
            for scroll in ["mouse_down", "mouse_up"] {
                used.insert(normalize_keys(&format!("{} + {scroll}", self.hyprland.modifier)));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn g(columns: &[u32], rows: &[u32], cells: &[&[u16]]) -> ZoneGrid {
        ZoneGrid { columns: columns.to_vec(), rows: rows.to_vec(), cells: cells.iter().map(|r| r.to_vec()).collect() }
    }

    #[test]
    fn built_ins_are_valid_grids_and_round_trip_as_keys() {
        for (layout, _) in ZoneLayout::ALL {
            assert!(layout.built_in_grid().unwrap().validate().is_ok(), "{layout:?}");
            assert_eq!(ZoneLayout::from_key(layout.key()), layout);
        }
        assert_eq!(ZoneLayout::from_key("Coding"), ZoneLayout::Custom("Coding".into()));
        assert_eq!(ZoneLayout::Focus.built_in_grid().unwrap().zones().len(), 1);
    }

    #[test]
    fn validation_rejects_non_rectangles_and_bad_shapes() {
        assert!(g(&[1, 1], &[1, 1], &[&[1, 1], &[1, 2]]).validate().is_err());
        assert!(g(&[1, 1], &[1, 1], &[&[1, 2], &[2, 1]]).validate().is_err());
        assert!(g(&[1, 1], &[1], &[&[1]]).validate().is_err());
        assert!(g(&[1, 0], &[1], &[&[1, 2]]).validate().is_err());
        assert!(g(&[1], &[1], &[&[0]]).validate().is_err());
        assert!(g(&[1, 1], &[1, 1], &[&[7, 7], &[3, 0]]).validate().is_ok());
    }

    #[test]
    fn zones_are_numbered_by_first_appearance() {
        let grid = g(&[1, 1, 1], &[1, 1], &[&[5, 9, 9], &[5, 2, 3]]);
        let spans = grid.zones();
        assert_eq!(spans[0], Span { row: 0, col: 0, rows: 2, cols: 1 });
        assert_eq!(spans[1], Span { row: 0, col: 1, rows: 1, cols: 2 });
        assert_eq!(spans.len(), 4);
        let mut n = grid.clone();
        n.normalize();
        assert_eq!(n.cells, vec![vec![1, 2, 2], vec![1, 3, 4]]);
    }

    #[test]
    fn splitting_adds_a_line_only_where_needed() {
        let mut grid = ZoneLayout::Columns.built_in_grid().unwrap();
        // Split the right column into top and bottom at 60 % height.
        assert!(grid.split(1, false, 0.6));
        assert_eq!(grid.cells, vec![vec![1, 2], vec![1, 3]]);
        let ys = ZoneGrid::edges(&grid.rows);
        assert!((ys[1] - 0.6).abs() < 0.001);
        // Splitting the left column near the existing line snaps to it.
        assert!(grid.split(0, false, 0.605));
        assert_eq!(grid.cells, vec![vec![1, 2], vec![3, 4]]);
        assert_eq!(grid.rows.len(), 2);
        // A line hugging the zone edge is refused.
        assert!(!grid.split(0, true, 0.01));
        // Vertical split of zone 1 at a quarter of the screen.
        assert!(grid.split(0, true, 0.25));
        assert_eq!(grid.cells, vec![vec![1, 2, 3], vec![4, 4, 5]]);
        assert!(grid.validate().is_ok());
    }

    #[test]
    fn merging_grows_to_a_rectangle_and_drops_unused_lines() {
        let mut grid = ZoneLayout::Grid.built_in_grid().unwrap();
        assert!(grid.merge(&[0, 1]));
        assert_eq!(grid.cells, vec![vec![1, 1], vec![2, 3]]);
        assert!(grid.merge(&[1, 2]));
        assert_eq!(grid.cells, vec![vec![1], vec![2]]);
        assert_eq!(grid.columns.len(), 1);
        let mut grid = g(&[1, 1, 1], &[1, 1], &[&[1, 2, 3], &[4, 4, 5]]);
        // Zone 4 is below the merged pair, so it stays; the shared line goes.
        assert!(grid.merge(&[0, 1]));
        assert_eq!(grid.cells, vec![vec![1, 2], vec![3, 4]]);
        assert!(!grid.merge(&[0]));
        // Zones 1 and 3 overlap zone 2's columns, which then pulls in zone 4.
        let mut grid = g(&[1, 1, 1], &[1, 1], &[&[1, 2, 2], &[3, 3, 4]]);
        assert_eq!(grid.closure(&[0, 2]), vec![0, 1, 2, 3]);
        assert!(grid.merge(&[0, 2]));
        assert_eq!((grid.cells.clone(), grid.columns.len(), grid.rows.len()), (vec![vec![1]], 1, 1));
        assert!(grid.validate().is_ok());
    }

    #[test]
    fn moving_a_line_keeps_minimum_sizes() {
        let mut grid = ZoneLayout::Columns.built_in_grid().unwrap();
        grid.move_line(true, 1, 0.3);
        let xs = ZoneGrid::edges(&grid.columns);
        assert!((xs[1] - 0.3).abs() < 0.001);
        grid.move_line(true, 1, 0.999);
        let xs = ZoneGrid::edges(&grid.columns);
        assert!((xs[1] - (1.0 - MIN_TRACK)).abs() < 0.001);
        let mut rows = ZoneLayout::Rows.built_in_grid().unwrap();
        rows.move_line(false, 1, 0.7);
        assert!((ZoneGrid::edges(&rows.rows)[1] - 0.7).abs() < 0.001);
        assert!(rows.is_divider(false, 1, 0));
        assert!(!rows.is_divider(true, 1, 0));
    }

    #[test]
    fn custom_layouts_resolve_and_bad_ones_fall_back() {
        let toml = r#"
            layout = "Coding"
            [monitors]
            DP-2 = "grid"
            HDMI-A-1 = "Missing"
            [[layouts]]
            name = "Coding"
            columns = [30, 40, 30]
            rows = [1, 1]
            cells = [[1, 2, 3], [1, 2, 4]]
            [[layouts]]
            name = "Broken"
            columns = [1]
            rows = [1]
            cells = [[1, 2]]
        "#;
        let zones: Zones = toml::from_str(toml).unwrap();
        assert_eq!(zones.layout, ZoneLayout::Custom("Coding".into()));
        assert_eq!(zones.grid_for("DP-1").zones().len(), 4);
        assert_eq!(zones.grid_for("DP-2"), ZoneLayout::Grid.built_in_grid().unwrap());
        assert_eq!(zones.grid_for("HDMI-A-1"), ZoneLayout::Columns.built_in_grid().unwrap());
        assert_eq!(zones.grid(&ZoneLayout::Custom("Broken".into())).zones().len(), 2);
        let mut warnings = Vec::new();
        zones.validate(&mut warnings);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        let text = toml::to_string(&zones).unwrap();
        assert!(text.contains("layout = \"Coding\""));
        assert_eq!(toml::from_str::<Zones>(&text).unwrap(), zones);
    }
}
