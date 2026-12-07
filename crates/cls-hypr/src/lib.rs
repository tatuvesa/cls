//! Talking to Hyprland: requests over `.socket.sock`, events from `.socket2.sock`,
//! the per-monitor workspace mapping, and generation of the Lua fragment CLS ships.
//!
//! Hyprland 0.55+ is configured in Lua, and its IPC follows: `dispatch <expr>` runs
//! `hl.dispatch(<expr>)` and `eval <code>` runs arbitrary Lua. CLS uses those instead
//! of the old string dispatchers.

pub mod displays;
pub mod lua;
pub mod workspaces;
pub mod zones;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, thiserror::Error)]
pub enum HyprError {
    #[error("HYPRLAND_INSTANCE_SIGNATURE is not set; is Hyprland running?")]
    NotRunning,
    #[error("Hyprland socket {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("Hyprland returned invalid JSON for {command:?}: {source}")]
    Json { command: String, source: serde_json::Error },
    #[error("Hyprland rejected {command:?}: {reply}")]
    Rejected { command: String, reply: String },
}

pub type Result<T> = std::result::Result<T, HyprError>;

/// `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE`.
pub fn socket_dir() -> Result<PathBuf> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").ok_or(HyprError::NotRunning)?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", fallback_uid())));
    Ok(runtime.join("hypr").join(sig))
}

fn fallback_uid() -> u32 {
    // Only used when XDG_RUNTIME_DIR is missing, which is rare under Hyprland.
    std::fs::metadata("/proc/self").map(|m| std::os::unix::fs::MetadataExt::uid(&m)).unwrap_or(1000)
}

/// Send one request to Hyprland and return the raw reply.
pub fn request(command: &str) -> Result<String> {
    let path = socket_dir()?.join(".socket.sock");
    let io = |source| HyprError::Io { path: path.clone(), source };
    let mut stream = UnixStream::connect(&path).map_err(io)?;
    stream.write_all(command.as_bytes()).map_err(io)?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).map_err(io)?;
    Ok(reply)
}

fn request_ok(command: &str) -> Result<()> {
    let reply = request(command)?;
    if reply.trim() == "ok" {
        Ok(())
    } else {
        Err(HyprError::Rejected { command: command.into(), reply })
    }
}

fn request_json<T: for<'de> Deserialize<'de>>(command: &str) -> Result<T> {
    let reply = request(command)?;
    serde_json::from_str(&reply).map_err(|source| HyprError::Json { command: command.into(), source })
}

/// Run `hl.dispatch(<expr>)`, e.g. `dispatch("hl.dsp.focus({ workspace = '3' })")`.
pub fn dispatch(expr: &str) -> Result<()> {
    request_ok(&format!("dispatch {expr}"))
}

/// Run a Lua chunk inside Hyprland.
pub fn eval(code: &str) -> Result<()> {
    request_ok(&format!("eval {code}"))
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct WorkspaceRef {
    /// 0 when there is none (`specialWorkspace` without a special workspace shown).
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub x: i64,
    #[serde(default)]
    pub y: i64,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub active_workspace: WorkspaceRef,
    /// The special workspace shown on top, if any (id 0 when none).
    #[serde(default)]
    pub special_workspace: WorkspaceRef,
    /// Mode size in pixels (not scaled, not rotated).
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
    #[serde(default = "one")]
    pub scale: f64,
    /// wl_output transform: 1, 3, 5 and 7 are rotated by 90 degrees.
    #[serde(default)]
    pub transform: i64,
    /// Left, top, right and bottom in logical pixels, including exclusive layers.
    #[serde(default)]
    pub reserved: [i64; 4],
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub make: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub refresh_rate: f64,
    /// Like `2560x1440@165.00Hz`.
    #[serde(default)]
    pub available_modes: Vec<String>,
    /// Whether adaptive sync is active right now (not the configured mode).
    #[serde(default)]
    pub vrr: bool,
    /// DRM format, e.g. `XRGB2101010` for 10 bits per channel.
    #[serde(default)]
    pub current_format: String,
    /// `none` or the mirrored output.
    #[serde(default)]
    pub mirror_of: String,
    #[serde(default)]
    pub color_management_preset: String,
    #[serde(default = "one")]
    pub sdr_brightness: f64,
    #[serde(default = "one")]
    pub sdr_saturation: f64,
    #[serde(default)]
    pub hardware_details: HardwareDetails,
}

/// What the output reports it can do.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareDetails {
    #[serde(default)]
    pub hdr: bool,
    #[serde(default)]
    pub bt2020: bool,
    #[serde(default)]
    pub vrr_capable: bool,
}

impl Monitor {
    /// Position and size in the layout (logical) coordinates windows use.
    pub fn logical_rect(&self) -> Rect {
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (w, h) = if self.transform % 2 == 1 { (self.height, self.width) } else { (self.width, self.height) };
        Rect { x: self.x, y: self.y, w: (w as f64 / scale).round() as i64, h: (h as f64 / scale).round() as i64 }
    }

    pub fn usable_rect(&self) -> Rect {
        let r = self.logical_rect();
        let [l, t, right, bottom] = self.reserved;
        Rect { x: r.x + l, y: r.y + t, w: (r.w - l - right).max(0), h: (r.h - t - bottom).max(0) }
    }
}

/// A rectangle in layout coordinates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

impl Rect {
    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.x + other.w && other.x < self.x + self.w && self.y < other.y + other.h && other.y < self.y + self.h
    }
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub monitor: String,
    #[serde(default)]
    pub windows: u32,
    #[serde(default, rename = "hasfullscreen")]
    pub has_fullscreen: bool,
    #[serde(default, rename = "lastwindowtitle")]
    pub last_window_title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub address: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub workspace: WorkspaceRef,
    #[serde(default)]
    pub monitor: i64,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub fullscreen: i64,
    #[serde(default, rename = "focusHistoryID")]
    pub focus_history_id: i64,
    #[serde(default)]
    pub grouped: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "yes")]
    pub mapped: bool,
    /// Top-left corner and size in layout coordinates.
    #[serde(default)]
    pub at: [i64; 2],
    #[serde(default)]
    pub size: [i64; 2],
    /// Hex id that grows with every new window: sorting by it gives creation order.
    #[serde(default, rename = "stableId")]
    pub stable_id: String,
}

impl Client {
    pub fn rect(&self) -> Rect {
        Rect { x: self.at[0], y: self.at[1], w: self.size[0], h: self.size[1] }
    }

    /// Creation order (see `stable_id`).
    pub fn creation_order(&self) -> u64 {
        u64::from_str_radix(self.stable_id.trim_start_matches("0x"), 16).unwrap_or(u64::MAX)
    }
}

fn yes() -> bool {
    true
}

/// Enabled monitors, in connection order (by id).
pub fn monitors() -> Result<Vec<Monitor>> {
    let mut monitors: Vec<Monitor> = request_json("j/monitors")?;
    monitors.sort_by_key(|m| m.id);
    Ok(monitors)
}

/// Every monitor Hyprland knows about, including disabled ones, in connection order (by id).
pub fn monitors_all() -> Result<Vec<Monitor>> {
    let mut monitors: Vec<Monitor> = request_json("j/monitors all")?;
    monitors.sort_by_key(|m| m.id);
    Ok(monitors)
}

pub fn workspaces() -> Result<Vec<Workspace>> {
    request_json("j/workspaces")
}

pub fn clients() -> Result<Vec<Client>> {
    request_json("j/clients")
}

/// The focused window, or `None` when nothing is focused (Hyprland replies `{}`).
pub fn active_window() -> Result<Option<Client>> {
    let value: serde_json::Value = request_json("j/activewindow")?;
    if value.get("address").is_none() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|source| HyprError::Json { command: "j/activewindow".into(), source })
}

/// One line from the event socket, split at `>>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub name: String,
    pub data: String,
}

impl Event {
    pub fn parse(line: &str) -> Option<Self> {
        let (name, data) = line.split_once(">>")?;
        Some(Self { name: name.to_owned(), data: data.to_owned() })
    }
}

/// Connect to the event socket. Iterate the result to receive events; it blocks, so run
/// it on its own thread.
pub fn events() -> Result<impl Iterator<Item = Event>> {
    let path = socket_dir()?.join(".socket2.sock");
    let stream = UnixStream::connect(&path).map_err(|source| HyprError::Io { path, source })?;
    Ok(BufReader::new(stream).lines().map_while(|line| line.ok()).filter_map(|line| Event::parse(&line)))
}

/// Escape a string as a Lua string literal (double-quoted).
pub fn lua_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events() {
        let e = Event::parse("activewindow>>kitty,~/code >> stuff").unwrap();
        assert_eq!(e.name, "activewindow");
        assert_eq!(e.data, "kitty,~/code >> stuff");
        assert!(Event::parse("garbage").is_none());
    }

    #[test]
    fn escapes_lua_strings() {
        assert_eq!(lua_string(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(lua_string("x\ny"), r#""x\ny""#);
    }

    #[test]
    fn parses_monitor_json() {
        let json = r#"[{"id":0,"name":"DP-1","x":2560,"y":0,"focused":true,"disabled":false,
            "activeWorkspace":{"id":1,"name":"1"},"extra":"ignored"}]"#;
        let m: Vec<Monitor> = serde_json::from_str(json).unwrap();
        assert_eq!(m[0].name, "DP-1");
        assert_eq!(m[0].active_workspace.id, 1);
        assert_eq!(m[0].scale, 1.0);
    }

    #[test]
    fn monitor_rects_and_window_order() {
        let json = r#"[{"id":0,"name":"DP-1","x":1920,"y":0,"width":3840,"height":2160,"scale":2.0,"transform":0},
            {"id":1,"name":"HDMI-A-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":1}]"#;
        let m: Vec<Monitor> = serde_json::from_str(json).unwrap();
        assert_eq!(m[0].logical_rect(), Rect { x: 1920, y: 0, w: 1920, h: 1080 });
        assert_eq!(m[1].logical_rect(), Rect { x: 0, y: 0, w: 1080, h: 1920 });
        let json = r#"[{"address":"0x1","at":[10,20],"size":[100,50],"stableId":"1800000b"},
            {"address":"0x2","stableId":"18000009"}]"#;
        let c: Vec<Client> = serde_json::from_str(json).unwrap();
        assert!(c[1].creation_order() < c[0].creation_order());
        assert!(c[0].mapped);
        let r = c[0].rect();
        assert!(r.intersects(&Rect { x: 100, y: 60, w: 5, h: 5 }));
        assert!(!r.intersects(&Rect { x: 110, y: 20, w: 5, h: 5 }));
    }
}
