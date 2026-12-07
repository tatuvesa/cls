//! Night light / gamma control: manual temperature, fixed schedule, or local sunrise/sunset.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NightLightMode {
    #[default]
    Manual,
    Schedule,
    Location,
}

impl NightLightMode {
    pub const ALL: [(NightLightMode, &'static str); 3] = [
        (NightLightMode::Manual, "Manual"),
        (NightLightMode::Schedule, "Scheduled"),
        (NightLightMode::Location, "Sunrise to sunset"),
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightLight {
    pub enabled: bool,
    pub mode: NightLightMode,
    /// Colour temperature in Kelvin during night / manual mode (1500–6500).
    pub night_temp: u32,
    /// Colour temperature in Kelvin during daytime (2500–6500).
    pub day_temp: u32,
    /// Gamma exponent (0.5–1.0).
    pub gamma: f32,
    /// Start of night period in `HH:MM` (24-hour) for `Schedule` mode.
    pub start_time: String,
    /// End of night period in `HH:MM` (24-hour) for `Schedule` mode.
    pub end_time: String,
    /// Transition duration in minutes around sunrise/sunset or schedule edges.
    pub transition_minutes: u32,
    /// Latitude in degrees (-90..=90) for `Location` mode.
    pub latitude: f64,
    /// Longitude in degrees (-180..=180) for `Location` mode.
    pub longitude: f64,
    /// Pause night light while a fullscreen window is focused.
    pub pause_fullscreen: bool,
    /// Pause night light while any listed window class (substring, case-insensitive) is focused.
    pub pause_apps: Vec<String>,
}

impl Default for NightLight {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: NightLightMode::Manual,
            night_temp: 3800,
            day_temp: 6500,
            gamma: 1.0,
            start_time: "21:00".into(),
            end_time: "07:00".into(),
            transition_minutes: 30,
            latitude: 60.17,
            longitude: 24.94,
            pause_fullscreen: true,
            pause_apps: Vec::new(),
        }
    }
}

/// Parse `HH:MM` (00:00–23:59) into minutes since midnight.
pub fn parse_hhmm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let h: u32 = h.parse().ok()?;
    let m: u32 = m.parse().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl NightLight {
    pub fn validate(&self, w: &mut Vec<String>) {
        if !(1500..=6500).contains(&self.night_temp) {
            w.push(format!("night_light.night_temp {} is outside 1500–6500 K", self.night_temp));
        }
        if !(2500..=6500).contains(&self.day_temp) {
            w.push(format!("night_light.day_temp {} is outside 2500–6500 K", self.day_temp));
        }
        if !(0.5..=1.0).contains(&self.gamma) {
            w.push(format!("night_light.gamma {} is outside 0.5–1.0", self.gamma));
        }
        if parse_hhmm(&self.start_time).is_none() {
            w.push(format!("night_light.start_time {:?} is not HH:MM", self.start_time));
        }
        if parse_hhmm(&self.end_time).is_none() {
            w.push(format!("night_light.end_time {:?} is not HH:MM", self.end_time));
        }
        if self.transition_minutes > 120 {
            w.push(format!("night_light.transition_minutes {} is above 120", self.transition_minutes));
        }
        if !(-90.0..=90.0).contains(&self.latitude) {
            w.push(format!("night_light.latitude {} is outside -90..=90", self.latitude));
        }
        if !(-180.0..=180.0).contains(&self.longitude) {
            w.push(format!("night_light.longitude {} is outside -180..=180", self.longitude));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hhmm_and_validation() {
        assert_eq!(parse_hhmm("00:00"), Some(0));
        assert_eq!(parse_hhmm("21:30"), Some(21 * 60 + 30));
        assert_eq!(parse_hhmm("23:59"), Some(23 * 60 + 59));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("12:60"), None);
        assert_eq!(parse_hhmm("nope"), None);

        let mut w = Vec::new();
        NightLight::default().validate(&mut w);
        assert!(w.is_empty(), "{w:?}");

        let bad = NightLight {
            night_temp: 900,
            start_time: "bad".into(),
            latitude: 95.0,
            ..NightLight::default()
        };
        bad.validate(&mut w);
        assert_eq!(w.len(), 3, "{w:?}");
    }
}
