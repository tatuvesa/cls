//! Zone rectangles use the same global logical coordinates as Hyprland's clients.
//! A dynamic window tag remembers the last pick even if an app rounds its size
//! (terminal cell increments, minimum sizes) or CLS restarts.
use cls_config::ZoneGrid;

use crate::{Client, HyprError, Rect, Result, lua_string, request};

/// Split after subtracting the outer and interior gaps. Cumulative boundaries
/// give any fractional pixels to the last cells without leaving seams.
fn split(start: i64, length: i64, weights: &[i64], gap: i64) -> Vec<(i64, i64)> {
    let total: i64 = weights.iter().sum();
    let available = length - (weights.len() as i64 + 1) * gap;
    let mut used = 0;
    weights
        .iter()
        .enumerate()
        .map(|(i, weight)| {
            let left = available * used / total;
            used += weight;
            (start + (i as i64 + 1) * gap + left, available * used / total - left)
        })
        .collect()
}

/// Zone rectangles in zone order. Gaps separate every grid line, so spanning
/// zones fill the gaps between them. Too small or invalid layouts give none.
pub fn rectangles(area: Rect, grid: &ZoneGrid, gap: u16) -> Vec<Rect> {
    if grid.validate().is_err() {
        return Vec::new();
    }
    let gap = i64::from(gap);
    let weights = |tracks: &[u32]| tracks.iter().map(|&w| i64::from(w)).collect::<Vec<_>>();
    let xs = split(area.x, area.w, &weights(&grid.columns), gap);
    let ys = split(area.y, area.h, &weights(&grid.rows), gap);
    let mut result = Vec::new();
    for s in grid.zones() {
        let (x, y) = (xs[s.col].0, ys[s.row].0);
        let (last_x, last_y) = (xs[s.col + s.cols - 1], ys[s.row + s.rows - 1]);
        let (w, h) = (last_x.0 + last_x.1 - x, last_y.0 + last_y.1 - y);
        if w < 32 || h < 32 {
            return Vec::new();
        }
        result.push(Rect { x, y, w, h });
    }
    result
}

/// A placement covers one zone or the bounding box of several. `first` and `last`
/// are the lowest and highest zone indices inside that box, which is what the
/// window tag records (`cls-zone-2` or `cls-zone-1-2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub first: usize,
    pub last: usize,
    pub rect: Rect,
}

impl Placement {
    pub fn tag(&self) -> String {
        if self.first == self.last {
            format!("cls-zone-{}", self.first + 1)
        } else {
            format!("cls-zone-{}-{}", self.first + 1, self.last + 1)
        }
    }
}

/// Parse a zone number or an inclusive range such as `1-2`. Numbers start at one.
pub fn parse_span(text: &str) -> Option<(usize, usize)> {
    let (a, b) = text.split_once('-').unwrap_or((text, text));
    let a = a.trim().parse::<usize>().ok()?.checked_sub(1)?;
    let b = b.trim().parse::<usize>().ok()?.checked_sub(1)?;
    Some((a.min(b), a.max(b)))
}

/// The bounding box of the picked zones. Every zone inside that box is covered,
/// so picking opposite corners of a grid spans the whole grid. The box never
/// leaves the usable area because every zone is inside it.
pub fn span(rects: &[Rect], picked: &[usize]) -> Option<Placement> {
    let mut chosen = picked.iter().filter_map(|&i| rects.get(i));
    let first = *chosen.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x + first.w, first.y + first.h);
    for r in chosen {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    let rect = Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    let inside = covered(rects, rect);
    Some(Placement { first: *inside.first()?, last: *inside.last()?, rect })
}

/// Zones lying completely inside `area`, in zone order.
pub fn covered(rects: &[Rect], area: Rect) -> Vec<usize> {
    rects
        .iter()
        .enumerate()
        .filter(|(_, r)| r.x >= area.x && r.y >= area.y && r.x + r.w <= area.x + area.w && r.y + r.h <= area.y + area.h)
        .map(|(i, _)| i)
        .collect()
}

/// The zone or span recorded on a window, as zero-based (first, last).
pub fn current(client: &Client) -> Option<(usize, usize)> {
    client.tags.iter().find_map(|tag| parse_span(tag.strip_prefix("cls-zone-")?))
}

/// Floating windows step from the end of their span; others start at an edge.
pub fn cycle(client: &Client, count: usize, forward: bool) -> usize {
    match current(client).filter(|&(_, last)| client.floating && last < count) {
        Some((_, last)) if forward => (last + 1) % count,
        Some((first, _)) => (first + count - 1) % count,
        None if forward => 0,
        None => count - 1,
    }
}

/// Delay of the focus check after a placement. Any timer runs after Hyprland's
/// queued refocus, so this needs no margin.
const REFOCUS_MS: u32 = 1;

/// Resolve the captured window again inside one compositor request. Focus can
/// change while the picker is visible. Never dispatch against an implicit target.
pub fn place(client: &Client, zone: Option<Placement>) -> Result<()> {
    let target = match zone {
        Some(p) => {
            let r = p.rect;
            format!("{{ tag={}, x={}, y={}, w={}, h={} }}", lua_string(&p.tag()), r.x, r.y, r.w, r.h)
        }
        None => "nil".into(),
    };
    // Focus without warping the cursor, as the dock does. Right after the
    // picker closes, Hyprland queues a refocus of whatever is under the
    // pointer, which can run after this request. A timer inside Hyprland
    // runs after that queued work and gives focus back to the placed window.
    let code = format!(
        r#"
local sel, id, zone = {}, {}, {target}
local function place()
    local w = hl.get_window(sel)
    if not w or (id ~= "" and w.stable_id ~= id) then return "Window closed" end
    local old = {{}}
    for _, tag in ipairs(w.tags) do
        if tag:match("^cls%-zone%-[%d%-]+$") then table.insert(old, tag) end
    end
    if not zone and #old == 0 then return "ok" end
    local d = hl.dsp.window
    local function run(cmd)
        local result = hl.dispatch(cmd)
        if not result.ok then error(result.error or "Window action failed") end
    end
    if w.fullscreen ~= 0 then
        run(d.fullscreen({{window=sel, action="unset", mode=w.fullscreen == 1 and "maximized" or "fullscreen"}}))
    end
    if w.floating ~= (zone ~= nil) then
        run(d.float({{window=sel, action=zone and "set" or "unset"}}))
    end
    if zone then
        run(d.resize({{window=sel, x=zone.w, y=zone.h, relative=false}}))
        run(d.move({{window=sel, x=zone.x, y=zone.y, relative=false}}))
    end
    for _, tag in ipairs(old) do run(d.tag({{window=sel, tag="-" .. tag}})) end
    if zone then run(d.tag({{window=sel, tag="+" .. zone.tag}})) end
    run(hl.dsp.focus({{window=sel}}))
    if zone then run(d.alter_zorder({{window=sel, mode="top"}})) end
    return "ok"
end
local function quietly(f)
    local warps = hl.get_config("cursor.no_warps")
    hl.config({{ cursor = {{ no_warps = true }} }})
    local ok, result = pcall(f)
    hl.config({{ cursor = {{ no_warps = warps and true or false }} }})
    return ok, result
end
local ok, result = quietly(place)
if not ok then error(result) end
if result == "ok" then
    hl.timer(function()
        local w = hl.get_window(sel)
        if w and (id == "" or w.stable_id == id) and not w.active and w.visible then
            quietly(function() hl.dispatch(hl.dsp.focus({{window=sel}})) end)
        end
    end, {{ timeout = {REFOCUS_MS}, type = "oneshot" }})
end
return result
"#,
        lua_string(&format!("address:{}", client.address)),
        lua_string(&client.stable_id)
    );
    let reply = request(&format!("repl {code}"))?;
    if reply.trim() == "ok" {
        Ok(())
    } else {
        Err(HyprError::Rejected {
            command: "place window".into(),
            reply,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Monitor;
    use cls_config::ZoneLayout;

    fn built(layout: ZoneLayout) -> ZoneGrid {
        layout.built_in_grid().unwrap()
    }

    #[test]
    fn scaled_rotated_output_with_bars_and_odd_dimensions() {
        let m = Monitor {
            x: -960,
            y: -100,
            width: 2160,
            height: 1920,
            scale: 2.,
            transform: 1,
            reserved: [51, 32, 0, 73],
            ..Default::default()
        };
        let area = m.usable_rect();
        assert_eq!(
            area,
            Rect {
                x: -909,
                y: -68,
                w: 909,
                h: 975
            }
        );
        let grid = rectangles(area, &built(ZoneLayout::Grid), 10);
        assert_eq!(grid.len(), 4);
        assert_eq!(
            grid[0],
            Rect {
                x: -899,
                y: -58,
                w: 439,
                h: 472
            }
        );
        assert_eq!(
            grid[3],
            Rect {
                x: -450,
                y: 424,
                w: 440,
                h: 473
            }
        );
    }

    #[test]
    fn templates_stay_inside_the_work_area() {
        let area = Rect {
            x: 100,
            y: 0,
            w: 1200,
            h: 800,
        };
        for (layout, _) in ZoneLayout::ALL {
            let cells = rectangles(area, &built(layout.clone()), 7);
            assert!(!cells.is_empty());
            for (i, r) in cells.iter().enumerate() {
                assert!(r.x >= 107 && r.y >= 7 && r.x + r.w <= 1293 && r.y + r.h <= 793);
                assert!(cells[..i].iter().all(|other| !other.intersects(r)));
            }
            assert!(rectangles(area, &built(layout), 500).is_empty());
        }
        let priority = rectangles(area, &built(ZoneLayout::Priority), 0);
        assert_eq!(priority.iter().map(|r| r.w).collect::<Vec<_>>(), [300, 600, 300]);
        assert_eq!(
            rectangles(area, &built(ZoneLayout::Focus), 0)[0],
            Rect {
                x: 300,
                y: 0,
                w: 800,
                h: 800
            }
        );
    }

    #[test]
    fn spans_cover_the_bounding_box_and_record_their_corners() {
        let area = Rect { x: 0, y: 0, w: 1000, h: 600 };
        let grid = rectangles(area, &built(ZoneLayout::Grid), 10);
        let p = span(&grid, &[1, 2]).unwrap();
        assert_eq!((p.first, p.last), (0, 3));
        assert_eq!(p.rect, Rect { x: 10, y: 10, w: 980, h: 580 });
        assert_eq!(p.tag(), "cls-zone-1-4");
        let top = span(&grid, &[1, 0]).unwrap();
        assert_eq!((top.first, top.last, top.tag()), (0, 1, "cls-zone-1-2".into()));
        assert_eq!(top.rect, Rect { x: 10, y: 10, w: 980, h: 285 });
        assert_eq!(covered(&grid, top.rect), [0, 1]);
        let one = span(&grid, &[3]).unwrap();
        assert_eq!((one.rect, one.tag()), (grid[3], "cls-zone-4".into()));
        assert_eq!(span(&grid, &[]), None);
        assert_eq!(span(&grid, &[7]), None);
        let thirds = rectangles(area, &built(ZoneLayout::Thirds), 0);
        let pair = span(&thirds, &[parse_span("2-3").unwrap().0, 2]).unwrap();
        assert_eq!(pair.rect, Rect { x: 333, y: 0, w: 667, h: 600 });
        assert_eq!(parse_span("3-1"), Some((0, 2)));
        assert_eq!(parse_span("0"), None);
        assert_eq!(parse_span("x-2"), None);
    }

    #[test]
    fn cycling_steps_out_of_a_span() {
        let c = Client { floating: true, tags: vec!["cls-zone-2-3".into()], ..Default::default() };
        assert_eq!(current(&c), Some((1, 2)));
        assert_eq!(cycle(&c, 4, true), 3);
        assert_eq!(cycle(&c, 4, false), 0);
        assert_eq!(cycle(&c, 3, true), 0);
        assert_eq!(cycle(&c, 2, true), 0);
    }

    #[test]
    fn cycling_wraps_and_ignores_stale_tags_on_tiled_windows() {
        let mut c = Client {
            floating: true,
            tags: vec!["other".into(), "cls-zone-3".into()],
            ..Default::default()
        };
        assert_eq!(cycle(&c, 3, true), 0);
        assert_eq!(cycle(&c, 3, false), 1);
        assert_eq!(cycle(&c, 2, false), 1);
        c.floating = false;
        assert_eq!(cycle(&c, 3, false), 2);
    }
}
