//! On-screen display (OSD) configuration for volume, brightness and power profile.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsdPosition {
    #[default]
    BottomCenter,
    TopCenter,
    BottomLeft,
    BottomRight,
    TopLeft,
    TopRight,
}

impl OsdPosition {
    pub const ALL: [(OsdPosition, &'static str); 6] = [
        (OsdPosition::BottomCenter, "Bottom centre"),
        (OsdPosition::TopCenter, "Top centre"),
        (OsdPosition::BottomLeft, "Bottom left"),
        (OsdPosition::BottomRight, "Bottom right"),
        (OsdPosition::TopLeft, "Top left"),
        (OsdPosition::TopRight, "Top right"),
    ];

    pub fn is_top(self) -> bool {
        matches!(self, OsdPosition::TopCenter | OsdPosition::TopLeft | OsdPosition::TopRight)
    }

    /// -1 = left, 0 = centered, 1 = right.
    pub fn side(self) -> i8 {
        match self {
            OsdPosition::TopLeft | OsdPosition::BottomLeft => -1,
            OsdPosition::TopRight | OsdPosition::BottomRight => 1,
            OsdPosition::TopCenter | OsdPosition::BottomCenter => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Osd {
    pub enabled: bool,
    pub position: OsdPosition,
    /// How long the OSD stays on screen, in milliseconds.
    pub duration_ms: u32,
    pub width: u32,
    pub opacity: f32,
    pub border: bool,
    pub show_percentage: bool,
    pub volume: bool,
    pub brightness: bool,
    pub keyboard_backlight: bool,
    pub power_profile: bool,
    pub camera: bool,
    pub airplane_mode: bool,
    pub touchpad: bool,
    pub caps_lock: bool,
    pub fn_lock: bool,
}

impl Default for Osd {
    fn default() -> Self {
        Self {
            enabled: true,
            position: OsdPosition::BottomCenter,
            duration_ms: 1800,
            width: 260,
            opacity: 0.88,
            border: true,
            show_percentage: true,
            volume: true,
            brightness: true,
            keyboard_backlight: true,
            power_profile: true,
            camera: true,
            airplane_mode: true,
            touchpad: true,
            caps_lock: true,
            fn_lock: true,
        }
    }
}

impl Osd {
    pub fn validate(&self, w: &mut Vec<String>) {
        if !(0.0..=1.0).contains(&self.opacity) {
            w.push(format!("osd.opacity {} should be between 0.0 and 1.0", self.opacity));
        }
        if self.width < 140 || self.width > 800 {
            w.push(format!("osd.width {} should be between 140 and 800", self.width));
        }
        if self.duration_ms < 300 || self.duration_ms > 10_000 {
            w.push(format!("osd.duration_ms {} should be between 300 and 10000", self.duration_ms));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_defaults_and_validation() {
        let o = Osd::default();
        let mut w = Vec::new();
        o.validate(&mut w);
        assert!(w.is_empty());

        let bad = Osd { opacity: 1.2, width: 100, duration_ms: 100, ..o };
        bad.validate(&mut w);
        assert_eq!(w.len(), 3);
    }
}
