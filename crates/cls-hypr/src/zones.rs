//! Zone rectangles use the same global logical coordinates as Hyprland's clients.
//! A dynamic window tag remembers the last pick even if an app rounds its size
//! (terminal cell increments, minimum sizes) or CLS restarts.
use cls_config::ZoneLayout;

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

pub fn rectangles(area: Rect, layout: ZoneLayout, gap: u16) -> Vec<Rect> {
    use ZoneLayout::*;
    let (columns, rows): (&[i64], &[i64]) = match layout {
        Columns => (&[1, 1], &[1]),
        Thirds => (&[1, 1, 1], &[1]),
        Rows => (&[1], &[1, 1]),
        Grid => (&[1, 1], &[1, 1]),
        Priority => (&[1, 2, 1], &[1]),
        Focus => (&[1], &[1]),
    };
    let gap = i64::from(gap);
    let mut result = Vec::new();
    let xs = split(area.x, area.w, columns, gap);
    for (y, h) in split(area.y, area.h, rows, gap) {
        for &(mut x, mut w) in &xs {
            if layout == Focus {
                let inset = w / 6;
                x += inset;
                w -= 2 * inset;
            }
            if w < 32 || h < 32 {
                return Vec::new();
            }
            result.push(Rect { x, y, w, h });
        }
    }
    result
}

pub fn current(client: &Client) -> Option<usize> {
    client
        .tags
        .iter()
        .find_map(|tag| tag.strip_prefix("cls-zone-")?.parse::<usize>().ok()?.checked_sub(1))
}

pub fn cycle(client: &Client, count: usize, forward: bool) -> usize {
    match current(client).filter(|&i| client.floating && i < count) {
        Some(i) if forward => (i + 1) % count,
        Some(i) => (i + count - 1) % count,
        None if forward => 0,
        None => count - 1,
    }
}

/// Resolve the captured window again inside one compositor request. Focus can
/// change while the picker is visible. Never dispatch against an implicit target.
pub fn place(client: &Client, zone: Option<(usize, Rect)>) -> Result<()> {
    let target = match zone {
        Some((i, r)) => format!("{{ n={}, x={}, y={}, w={}, h={} }}", i + 1, r.x, r.y, r.w, r.h),
        None => "nil".into(),
    };
    let code = format!(
        r#"
local sel, id, zone = {}, {}, {target}
local w = hl.get_window(sel)
if not w or (id ~= "" and w.stable_id ~= id) then return "Window closed" end
local old = {{}}
for _, tag in ipairs(w.tags) do
    if tag:match("^cls%-zone%-%d+$") then table.insert(old, tag) end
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
if zone then run(d.tag({{window=sel, tag="+cls-zone-" .. zone.n}})) end
run(hl.dsp.focus({{window=sel}}))
if zone then run(d.alter_zorder({{window=sel, mode="top"}})) end
return "ok"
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
        let grid = rectangles(area, ZoneLayout::Grid, 10);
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
            let cells = rectangles(area, layout, 7);
            assert!(!cells.is_empty());
            for (i, r) in cells.iter().enumerate() {
                assert!(r.x >= 107 && r.y >= 7 && r.x + r.w <= 1293 && r.y + r.h <= 793);
                assert!(cells[..i].iter().all(|other| !other.intersects(r)));
            }
            assert!(rectangles(area, layout, 500).is_empty());
        }
        let priority = rectangles(area, ZoneLayout::Priority, 0);
        assert_eq!(priority.iter().map(|r| r.w).collect::<Vec<_>>(), [300, 600, 300]);
        assert_eq!(
            rectangles(area, ZoneLayout::Focus, 0)[0],
            Rect {
                x: 300,
                y: 0,
                w: 800,
                h: 800
            }
        );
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
