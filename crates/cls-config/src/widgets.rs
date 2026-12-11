//! Options for the bar widgets that show system services: battery, network, audio,
//! media and the system tray.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BatteryWidget {
    pub show_percentage: bool,
    /// Below this percentage (while discharging) the widget is drawn as a warning.
    pub warning: u32,
    /// Below this percentage it is drawn in the urgent colour.
    pub critical: u32,
}

impl Default for BatteryWidget {
    fn default() -> Self {
        Self { show_percentage: true, warning: 20, critical: 10 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkWidget {
    /// Show the Wi-Fi name (or the connection name) next to the icon.
    pub show_name: bool,
    /// Run on click. Empty does nothing.
    pub click_command: String,
}

impl Default for NetworkWidget {
    fn default() -> Self {
        Self { show_name: false, click_command: "nm-connection-editor".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BluetoothWidget {
    /// Show the connected device name next to the icon.
    pub show_name: bool,
    /// Optional command for the flyout footer / right-click (e.g. `blueman-manager`).
    pub click_command: String,
}

impl Default for BluetoothWidget {
    fn default() -> Self {
        Self { show_name: false, click_command: String::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioWidget {
    pub show_percentage: bool,
    /// Percent per scroll step (and per volume key press).
    pub step: u32,
    /// Highest volume scrolling and the keys go to, in percent (up to 150).
    pub max_volume: u32,
    /// Run on right-click, e.g. a mixer. Empty does nothing.
    pub right_click_command: String,
}

impl Default for AudioWidget {
    fn default() -> Self {
        Self { show_percentage: true, step: 5, max_volume: 100, right_click_command: "pavucontrol".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaWidget {
    /// Longest "Artist — Title" before it is cut off.
    pub max_chars: u32,
    /// Previous and next buttons beside the title.
    pub show_controls: bool,
    /// Keep showing a player that is paused (otherwise only playing media shows).
    pub show_paused: bool,
}

impl Default for MediaWidget {
    fn default() -> Self {
        Self { max_chars: 22, show_controls: true, show_paused: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrayWidget {
    /// Hide icons whose app marks them as unimportant ("Passive" status).
    pub hide_passive: bool,
    /// Ids or titles of tray icons never to show (case does not matter).
    pub hidden: Vec<String>,
}

impl Default for TrayWidget {
    fn default() -> Self {
        Self { hide_passive: true, hidden: Vec::new() }
    }
}

impl TrayWidget {
    pub fn is_hidden(&self, id: &str, title: &str) -> bool {
        self.hidden.iter().any(|h| {
            let h = h.trim();
            !h.is_empty() && (h.eq_ignore_ascii_case(id) || h.eq_ignore_ascii_case(title))
        })
    }
}

pub(crate) fn validate(w: &crate::Widgets, out: &mut Vec<String>) {
    let b = &w.battery;
    if b.critical > b.warning {
        out.push(format!("widgets.battery.critical {} is above widgets.battery.warning {}", b.critical, b.warning));
    }
    if b.warning > 100 {
        out.push(format!("widgets.battery.warning {} is above 100", b.warning));
    }
    if w.audio.step == 0 || w.audio.step > 50 {
        out.push(format!("widgets.audio.step {} is outside 1–50", w.audio.step));
    }
    if w.audio.max_volume < 10 || w.audio.max_volume > 150 {
        out.push(format!("widgets.audio.max_volume {} is outside 10–150", w.audio.max_volume));
    }
    if w.media.max_chars < 5 {
        out.push(format!("widgets.media.max_chars {} is below 5", w.media.max_chars));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_tray_items_match_id_or_title() {
        let tray = TrayWidget { hidden: vec!["Steam".into(), " ".into()], ..TrayWidget::default() };
        assert!(tray.is_hidden("steam", ""));
        assert!(tray.is_hidden("chrome_status_icon_1", "STEAM"));
        assert!(!tray.is_hidden("discord", "Discord"));
        assert!(!tray.is_hidden("", ""));
    }
}
