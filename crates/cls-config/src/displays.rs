//! Monitor settings. With `[displays] managed = true` CLS writes one `hl.monitor` line per
//! output into cls.lua; otherwise your own Hyprland config stays in charge and this is unused.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Displays {
    /// Write monitor lines into cls.lua. Off by default.
    pub managed: bool,
    /// Settings per connector name (DP-1, HDMI-A-1). Kept while an output is unplugged.
    pub outputs: BTreeMap<String, Output>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    pub enabled: bool,
    /// `WIDTHxHEIGHT@REFRESH`, or `preferred`, `highrr` or `highres`.
    pub mode: String,
    /// `XxY` in logical pixels, or `auto`.
    pub position: String,
    /// 0 lets Hyprland choose.
    pub scale: f64,
    /// wl_output transform: 0 normal, 1–3 rotated 90°/180°/270°, 4–7 flipped.
    pub transform: u8,
    /// Adaptive sync: 0 off, 1 on, 2 fullscreen only. Unset uses Hyprland's `misc.vrr`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vrr: Option<u8>,
    /// 8 or 10 bits per channel.
    pub bitdepth: u8,
    /// Colour management preset, one of [`GAMUTS`].
    pub cm: String,
    /// Brightness and saturation of SDR content in HDR modes.
    pub sdr_brightness: f64,
    pub sdr_saturation: f64,
    /// Connector of the output to mirror, empty for none.
    pub mirror: String,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: "preferred".into(),
            position: "auto".into(),
            scale: 0.0,
            transform: 0,
            vrr: None,
            bitdepth: 8,
            cm: "auto".into(),
            sdr_brightness: 1.0,
            sdr_saturation: 1.0,
            mirror: String::new(),
        }
    }
}

pub const MODE_KEYWORDS: [&str; 3] = ["preferred", "highrr", "highres"];

pub const TRANSFORMS: [&str; 8] =
    ["Normal", "90°", "180°", "270°", "Flipped", "Flipped 90°", "Flipped 180°", "Flipped 270°"];

/// Hyprland `cm` values and their labels.
pub const GAMUTS: [(&str, &str); 9] = [
    ("auto", "Auto"),
    ("srgb", "sRGB"),
    ("wide", "Wide (BT2020)"),
    ("dcip3", "DCI-P3"),
    ("dp3", "Apple P3"),
    ("adobe", "Adobe RGB"),
    ("edid", "From EDID"),
    ("hdr", "HDR"),
    ("hdredid", "HDR (from EDID)"),
];

pub const VRR_MODES: [(Option<u8>, &str); 4] =
    [(None, "Hyprland default"), (Some(0), "Off"), (Some(1), "On"), (Some(2), "Fullscreen only")];

/// Parse `WIDTHxHEIGHT[@REFRESH][Hz]`.
pub fn parse_mode(mode: &str) -> Option<(u32, u32, Option<f64>)> {
    let mode = mode.trim().trim_end_matches("Hz");
    let (size, refresh) = match mode.split_once('@') {
        Some((size, r)) => (size, Some(r.parse::<f64>().ok().filter(|r| *r > 0.0)?)),
        None => (mode, None),
    };
    let (w, h) = size.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h, refresh))
}

/// Parse `XxY` (either may be negative).
pub fn parse_position(position: &str) -> Option<(i64, i64)> {
    let (x, y) = position.trim().split_once('x')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// Scales Hyprland accepts for a mode: multiples of 1/120 that divide both sides into whole
/// logical pixels, between 0.5 and 4.
pub fn scale_presets(width: u32, height: u32) -> Vec<f64> {
    let (w, h) = (u64::from(width) * 120, u64::from(height) * 120);
    (60..=480u64).filter(|n| w % n == 0 && h % n == 0).map(|n| n as f64 / 120.0).collect()
}

/// Size in logical pixels after rotation and scaling.
pub fn logical_size(width: u32, height: u32, scale: f64, transform: u8) -> (i64, i64) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (w, h) = if transform % 2 == 1 { (height, width) } else { (width, height) };
    ((f64::from(w) / scale).round() as i64, (f64::from(h) / scale).round() as i64)
}

impl Output {
    pub fn is_hdr(&self) -> bool {
        matches!(self.cm.as_str(), "hdr" | "hdredid")
    }

    fn validate(&self, name: &str, w: &mut Vec<String>) {
        let mut warn = |msg: String| w.push(format!("displays.outputs.{name}: {msg}"));
        if !MODE_KEYWORDS.contains(&self.mode.as_str()) && parse_mode(&self.mode).is_none() {
            warn(format!("mode {:?} is not WIDTHxHEIGHT@REFRESH, preferred, highrr or highres", self.mode));
        }
        if self.position != "auto" && parse_position(&self.position).is_none() {
            warn(format!("position {:?} is not XxY or auto", self.position));
        }
        if self.scale != 0.0 && !(0.25..=4.0).contains(&self.scale) {
            warn(format!("scale {} is outside 0.25–4 (0 = automatic)", self.scale));
        }
        if self.transform > 7 {
            warn(format!("transform {} is outside 0–7", self.transform));
        }
        if self.vrr.is_some_and(|v| v > 2) {
            warn("vrr must be 0, 1 or 2".into());
        }
        if self.bitdepth != 8 && self.bitdepth != 10 {
            warn(format!("bitdepth {} must be 8 or 10", self.bitdepth));
        }
        if !GAMUTS.iter().any(|(k, _)| *k == self.cm) {
            warn(format!("unknown cm {:?}", self.cm));
        }
        if self.mirror == name {
            warn("an output cannot mirror itself".into());
        }
    }
}

impl Displays {
    pub fn validate(&self, w: &mut Vec<String>) {
        for (name, output) in &self.outputs {
            output.validate(name, w);
            if !output.mirror.is_empty() && !self.outputs.contains_key(&output.mirror) {
                // Unknown here does not mean disconnected, so only mention it.
                w.push(format!("displays.outputs.{name}: mirrors {:?}, which has no settings here", output.mirror));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_and_positions_parse() {
        assert_eq!(parse_mode("3840x2160@239.996"), Some((3840, 2160, Some(239.996))));
        assert_eq!(parse_mode("1920x1080@60.00Hz"), Some((1920, 1080, Some(60.0))));
        assert_eq!(parse_mode("1920x1080"), Some((1920, 1080, None)));
        assert_eq!(parse_mode("preferred"), None);
        assert_eq!(parse_mode("0x1080"), None);
        assert_eq!(parse_position("-1920x0"), Some((-1920, 0)));
        assert_eq!(parse_position("auto"), None);
    }

    #[test]
    fn scale_presets_give_whole_logical_pixels() {
        let presets = scale_presets(1920, 1080);
        for s in [1.0, 1.25, 1.5, 2.0] {
            assert!(presets.contains(&s), "{s} missing from {presets:?}");
        }
        assert!(!presets.contains(&1.75));
        for s in scale_presets(2560, 1440) {
            let (w, h) = (2560.0 / s, 1440.0 / s);
            assert!((w - w.round()).abs() < 1e-6 && (h - h.round()).abs() < 1e-6, "{s}");
        }
        assert_eq!(logical_size(3840, 2160, 1.5, 1), (1440, 2560));
    }

    #[test]
    fn validation_flags_bad_values() {
        let mut displays = Displays::default();
        displays.outputs.insert(
            "DP-1".into(),
            Output { mode: "huge".into(), bitdepth: 9, mirror: "DP-1".into(), ..Output::default() },
        );
        let mut w = Vec::new();
        displays.validate(&mut w);
        assert_eq!(w.len(), 3, "{w:?}");
        let mut w = Vec::new();
        Displays { outputs: [("DP-1".into(), Output::default())].into(), managed: true }.validate(&mut w);
        assert!(w.is_empty(), "{w:?}");
    }
}
