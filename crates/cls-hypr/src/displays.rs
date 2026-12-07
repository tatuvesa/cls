//! Display settings: the `hl.monitor` lines CLS writes when it manages displays, applying
//! them live, and reading the current state back.
use cls_config::{Output, parse_mode};

use crate::{Monitor, Result, eval, lua_string};

/// Outputs without their own line get their preferred mode, placed automatically.
pub const FALLBACK: &str = r#"hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })"#;

/// One `hl.monitor` line for cls.lua. Hyprland keeps fields that a later rule for the same
/// output leaves out, so every field is written. Adaptive sync is left out when unset, so
/// Hyprland's `misc.vrr` (or the user's own rule) decides.
pub fn spec(name: &str, o: &Output) -> String {
    build(name, o, false)
}

/// Like [`spec`], for a running Hyprland: an unset adaptive sync mode is reset to `misc.vrr`
/// so going back to "Hyprland default" undoes an earlier choice.
pub fn live_spec(name: &str, o: &Output) -> String {
    build(name, o, true)
}

fn build(name: &str, o: &Output, live: bool) -> String {
    let mut f = vec![format!("output = {}", lua_string(name))];
    if !o.enabled {
        f.push("disabled = true".into());
        return format!("hl.monitor({{ {} }})", f.join(", "));
    }
    f.push("disabled = false".into());
    f.push(format!("mode = {}", lua_string(&o.mode)));
    f.push(format!("position = {}", lua_string(&o.position)));
    f.push(if o.scale > 0.0 { format!("scale = {}", o.scale) } else { r#"scale = "auto""#.into() });
    f.push(format!("transform = {}", o.transform));
    match o.vrr {
        Some(vrr) => f.push(format!("vrr = {vrr}")),
        None if live => f.push(r#"vrr = hl.get_config("misc.vrr")"#.into()),
        None => {}
    }
    f.push(format!("bitdepth = {}", o.bitdepth));
    f.push(format!("cm = {}", lua_string(&o.cm)));
    f.push(format!("sdrbrightness = {}", o.sdr_brightness));
    f.push(format!("sdrsaturation = {}", o.sdr_saturation));
    f.push(format!("mirror = {}", lua_string(&o.mirror)));
    format!("hl.monitor({{ {} }})", f.join(", "))
}

/// Apply settings to the running Hyprland in one request.
pub fn apply<'a>(outputs: impl IntoIterator<Item = (&'a String, &'a Output)>) -> Result<()> {
    let code: Vec<String> = outputs.into_iter().map(|(name, o)| live_spec(name, o)).collect();
    if code.is_empty() {
        return Ok(());
    }
    eval(&code.join("\n"))
}

/// Modes the output reports, as `WIDTHxHEIGHT@REFRESH` without the `Hz`.
pub fn modes(m: &Monitor) -> Vec<String> {
    m.available_modes.iter().map(|s| s.trim_end_matches("Hz").to_owned()).collect()
}

/// Settings of every output as Hyprland runs them now.
pub fn current_all(monitors: &[Monitor]) -> std::collections::BTreeMap<String, Output> {
    monitors
        .iter()
        .map(|m| {
            let mut o = current(m);
            // Hyprland reports the mirrored output by id.
            if let Ok(id) = o.mirror.parse::<i64>() {
                o.mirror = monitors.iter().find(|other| other.id == id).map(|other| other.name.clone()).unwrap_or_default();
            }
            (m.name.clone(), o)
        })
        .collect()
}

/// The output's settings as Hyprland runs it now. The adaptive sync mode cannot be read
/// back, so it is left to Hyprland's default. A mirrored output is named by id; see
/// [`current_all`].
pub fn current(m: &Monitor) -> Output {
    if m.disabled {
        let mode = modes(m).into_iter().next().unwrap_or_else(|| "preferred".into());
        return Output { enabled: false, mode, ..Output::default() };
    }
    let mode = modes(m)
        .into_iter()
        .filter(|s| matches!(parse_mode(s), Some((w, h, Some(_))) if i64::from(w) == m.width && i64::from(h) == m.height))
        .min_by(|a, b| {
            let off = |s: &str| parse_mode(s).and_then(|p| p.2).map_or(f64::MAX, |r| (r - m.refresh_rate).abs());
            off(a).total_cmp(&off(b))
        })
        .unwrap_or_else(|| format!("{}x{}@{:.3}", m.width, m.height, m.refresh_rate));
    let bitdepth = if m.current_format.contains("2101010") { 10 } else { 8 };
    // Hyprland's automatic choice is sRGB at 8 bits and wide gamut at 10.
    let cm = match (m.color_management_preset.as_str(), bitdepth) {
        ("srgb", 8) | ("wide", 10) | ("", _) => "auto".to_owned(),
        (preset, _) if cls_config::GAMUTS.iter().any(|(k, _)| *k == preset) => preset.to_owned(),
        _ => "auto".to_owned(),
    };
    Output {
        enabled: true,
        mode,
        position: format!("{}x{}", m.x, m.y),
        scale: (m.scale * 120.0).round() / 120.0,
        transform: m.transform.clamp(0, 7) as u8,
        vrr: None,
        bitdepth,
        cm,
        sdr_brightness: m.sdr_brightness,
        sdr_saturation: m.sdr_saturation,
        mirror: Some(m.mirror_of.as_str()).filter(|s| !s.is_empty() && *s != "none").unwrap_or_default().to_owned(),
    }
}

/// Mode size of an output: its configured mode, else the first mode it reports.
pub fn mode_size(o: &Output, m: Option<&Monitor>) -> Option<(u32, u32)> {
    parse_mode(&o.mode)
        .or_else(|| m.and_then(|m| modes(m).first().and_then(|s| parse_mode(s))))
        .map(|(w, h, _)| (w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> Monitor {
        serde_json::from_str(
            r#"{"id":0,"name":"DP-1","width":3840,"height":2160,"refreshRate":239.996,"x":2560,"y":0,
                "scale":1.5,"transform":1,"currentFormat":"XRGB2101010","mirrorOf":"none",
                "colorManagementPreset":"srgb","sdrBrightness":1,"sdrSaturation":1,
                "availableModes":["3840x2160@60.00Hz","3840x2160@240.00Hz","2560x1440@239.98Hz"]}"#,
        )
        .unwrap()
    }

    #[test]
    fn current_state_reads_back_as_settings() {
        let o = current(&monitor());
        assert_eq!(o.mode, "3840x2160@240.00");
        assert_eq!(o.position, "2560x0");
        assert_eq!((o.scale, o.transform, o.bitdepth), (1.5, 1, 10));
        assert_eq!((o.cm.as_str(), o.mirror.as_str(), o.vrr), ("srgb", "", None));
        let mut mirrored = monitor();
        mirrored.mirror_of = "1".into();
        let mut other = monitor();
        (other.id, other.name) = (1, "HDMI-A-1".into());
        assert_eq!(current_all(&[mirrored, other])["DP-1"].mirror, "HDMI-A-1");
        let mut off = monitor();
        off.disabled = true;
        assert_eq!(current(&off).mode, "3840x2160@60.00");
    }

    #[test]
    fn specs_leave_out_defaults() {
        let name = "DP-1".to_string();
        assert_eq!(
            spec(&name, &Output::default()),
            r#"hl.monitor({ output = "DP-1", disabled = false, mode = "preferred", position = "auto", scale = "auto", transform = 0, bitdepth = 8, cm = "auto", sdrbrightness = 1, sdrsaturation = 1, mirror = "" })"#
        );
        assert!(live_spec(&name, &Output::default()).contains(r#"transform = 0, vrr = hl.get_config("misc.vrr"), bitdepth"#));
        let o = Output {
            mode: "3840x2160@240.00".into(),
            position: "2560x0".into(),
            scale: 1.5,
            transform: 1,
            vrr: Some(2),
            bitdepth: 10,
            cm: "hdr".into(),
            sdr_brightness: 1.2,
            mirror: "DP-2".into(),
            ..Output::default()
        };
        assert_eq!(
            spec(&name, &o),
            r#"hl.monitor({ output = "DP-1", disabled = false, mode = "3840x2160@240.00", position = "2560x0", scale = 1.5, transform = 1, vrr = 2, bitdepth = 10, cm = "hdr", sdrbrightness = 1.2, sdrsaturation = 1, mirror = "DP-2" })"#
        );
        let off = Output { enabled: false, ..o };
        assert_eq!(spec(&name, &off), r#"hl.monitor({ output = "DP-1", disabled = true })"#);
    }
}
