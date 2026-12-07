//! Hyprland keyboard, mouse and touchpad settings (opt-in; written to `cls.lua`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    /// Off by default so your own `hyprland.lua` input block stays in charge.
    pub managed: bool,
    // Keyboard
    pub kb_layout: String,
    pub kb_variant: String,
    pub kb_model: String,
    pub kb_options: String,
    pub repeat_rate: u32,
    pub repeat_delay: u32,
    pub numlock_by_default: bool,
    // Mouse
    /// 0 = disabled, 1 = follow mouse, 2 = cursor focus detached, 3 = cursor focus strictly.
    pub follow_mouse: u8,
    /// -1.0 to 1.0.
    pub sensitivity: f32,
    /// "" (default), "flat", or "adaptive".
    pub accel_profile: String,
    pub natural_scroll: bool,
    pub left_handed: bool,
    pub scroll_factor: f32,
    // Touchpad
    pub touchpad_natural_scroll: bool,
    pub touchpad_tap_to_click: bool,
    pub touchpad_tap_and_drag: bool,
    pub touchpad_disable_while_typing: bool,
    pub touchpad_middle_button_emulation: bool,
    pub touchpad_clickfinger_behavior: bool,
    pub touchpad_scroll_factor: f32,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            managed: false,
            kb_layout: "us".into(),
            kb_variant: String::new(),
            kb_model: String::new(),
            kb_options: String::new(),
            repeat_rate: 25,
            repeat_delay: 600,
            numlock_by_default: false,
            follow_mouse: 1,
            sensitivity: 0.0,
            accel_profile: String::new(),
            natural_scroll: false,
            left_handed: false,
            scroll_factor: 1.0,
            touchpad_natural_scroll: true,
            touchpad_tap_to_click: true,
            touchpad_tap_and_drag: true,
            touchpad_disable_while_typing: true,
            touchpad_middle_button_emulation: false,
            touchpad_clickfinger_behavior: false,
            touchpad_scroll_factor: 1.0,
        }
    }
}

impl Input {
    pub fn validate(&self, w: &mut Vec<String>) {
        if self.repeat_rate == 0 || self.repeat_rate > 200 {
            w.push(format!("input.repeat_rate {} should be between 1 and 200", self.repeat_rate));
        }
        if self.repeat_delay < 100 || self.repeat_delay > 3000 {
            w.push(format!("input.repeat_delay {} should be between 100 and 3000 ms", self.repeat_delay));
        }
        if self.follow_mouse > 3 {
            w.push(format!("input.follow_mouse {} should be 0..=3", self.follow_mouse));
        }
        if !(-1.0..=1.0).contains(&self.sensitivity) {
            w.push(format!("input.sensitivity {} should be between -1.0 and 1.0", self.sensitivity));
        }
        if self.scroll_factor <= 0.0 {
            w.push(format!("input.scroll_factor {} must be positive", self.scroll_factor));
        }
        if self.touchpad_scroll_factor <= 0.0 {
            w.push(format!("input.touchpad_scroll_factor {} must be positive", self.touchpad_scroll_factor));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_defaults_and_validation() {
        let i = Input::default();
        assert!(!i.managed);
        let mut w = Vec::new();
        i.validate(&mut w);
        assert!(w.is_empty());

        let bad = Input {
            follow_mouse: 4,
            sensitivity: 2.0,
            scroll_factor: 0.0,
            ..i
        };
        bad.validate(&mut w);
        assert_eq!(w.len(), 3);
    }
}
