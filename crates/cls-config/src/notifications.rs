//! The notification daemon: popups, history and Do Not Disturb. Defaults follow DMS.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PopupPosition {
    #[default]
    TopRight,
    TopCenter,
    TopLeft,
    BottomRight,
    BottomCenter,
    BottomLeft,
}

impl PopupPosition {
    pub const ALL: [(PopupPosition, &'static str); 6] = [
        (PopupPosition::TopRight, "Top right"),
        (PopupPosition::TopCenter, "Top center"),
        (PopupPosition::TopLeft, "Top left"),
        (PopupPosition::BottomRight, "Bottom right"),
        (PopupPosition::BottomCenter, "Bottom center"),
        (PopupPosition::BottomLeft, "Bottom left"),
    ];

    pub fn is_top(self) -> bool {
        matches!(self, Self::TopRight | Self::TopCenter | Self::TopLeft)
    }

    /// -1 left, 0 center, 1 right.
    pub fn side(self) -> i8 {
        match self {
            Self::TopLeft | Self::BottomLeft => -1,
            Self::TopCenter | Self::BottomCenter => 0,
            Self::TopRight | Self::BottomRight => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    /// Be the desktop's notification daemon. If another one (mako, dunst, DMS) already
    /// runs, CLS waits and takes over when it exits.
    pub enabled: bool,
    pub position: PopupPosition,
    /// Output for popups. Empty follows the focused monitor.
    pub monitor: String,
    /// Popup and history card width in pixels.
    pub width: u32,
    /// Background opacity of popups and the history panel. Lower shows more blur.
    pub opacity: f32,
    pub border: bool,
    /// Popups shown at once; older ones wait in the history.
    pub max_popups: u32,
    /// How long popups stay, in milliseconds per urgency. 0 keeps them until dismissed.
    pub timeout_low: u32,
    pub timeout_normal: u32,
    pub timeout_critical: u32,
    /// Use the timeouts above even when an app asks for its own.
    pub ignore_app_timeout: bool,
    /// Show popups above fullscreen windows (games, videos).
    pub over_fullscreen: bool,
    /// Clicking a notification runs its default action (and focuses the app).
    pub click_runs_action: bool,
    /// Hide the message text in popups; the history still shows it.
    pub privacy: bool,
    /// An identical notification while the first is still shown only restarts its timer.
    pub suppress_duplicates: bool,
    /// A thin bar that shows how long a popup stays.
    pub timeout_bar: bool,
    /// Critical notifications still pop up during Do Not Disturb.
    pub dnd_allow_critical: bool,
    /// Keep notifications that time out, to read later from the bell.
    pub history: bool,
    pub history_max: u32,
    /// Drop history entries older than this many days. 0 keeps them.
    pub history_days: u32,
    /// Per-app notification rules, evaluated top to bottom (first match wins).
    pub rules: Vec<NotificationRule>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationRule {
    /// Glob (`*`, `?`, case-insensitive) matched against `app_name` or `desktop_entry`.
    pub app: String,
    /// Optional glob or substring (case-insensitive) matched against notification summary.
    pub summary: String,
    /// Suppress popup banners for matching notifications.
    pub mute: bool,
    /// Mark matching notifications transient so they are omitted from history.
    pub hide_from_history: bool,
    /// Allow popups through Do Not Disturb (ignored if `mute = true`).
    pub allow_in_dnd: bool,
    /// Optional urgency override: empty (unchanged), `low`, `normal`, or `critical`.
    pub urgency: String,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            position: PopupPosition::TopRight,
            monitor: String::new(),
            width: 380,
            opacity: 0.85,
            border: true,
            max_popups: 4,
            timeout_low: 5000,
            timeout_normal: 5000,
            timeout_critical: 0,
            ignore_app_timeout: false,
            over_fullscreen: false,
            click_runs_action: true,
            privacy: false,
            suppress_duplicates: true,
            timeout_bar: false,
            dnd_allow_critical: true,
            history: true,
            history_max: 50,
            history_days: 7,
            rules: Vec::new(),
        }
    }
}

impl Notifications {
    pub fn matching_rule(&self, app_name: &str, desktop_entry: &str, summary: &str) -> Option<&NotificationRule> {
        let app_l = app_name.to_ascii_lowercase();
        let entry_l = desktop_entry.to_ascii_lowercase();
        let sum_l = summary.to_ascii_lowercase();
        self.rules.iter().find(|r| {
            let pat = r.app.trim().to_ascii_lowercase();
            let app_ok = pat.is_empty()
                || crate::glob_match(&pat, &app_l)
                || (!entry_l.is_empty() && crate::glob_match(&pat, &entry_l));
            if !app_ok {
                return false;
            }
            let sum_pat = r.summary.trim().to_ascii_lowercase();
            sum_pat.is_empty() || crate::glob_match(&sum_pat, &sum_l) || sum_l.contains(&sum_pat)
        })
    }

    pub fn validate(&self, w: &mut Vec<String>) {
        if !(200..=1000).contains(&self.width) {
            w.push(format!("notifications.width {} is outside 200–1000", self.width));
        }
        if !(0.0..=1.0).contains(&self.opacity) {
            w.push(format!("notifications.opacity {} is outside 0–1", self.opacity));
        }
        if self.max_popups == 0 {
            w.push("notifications.max_popups is 0, so no popups appear".into());
        }
        if self.history_max > 500 {
            w.push(format!("notifications.history_max {} is above 500", self.history_max));
        }
        for (i, r) in self.rules.iter().enumerate() {
            if r.app.trim().is_empty() && r.summary.trim().is_empty() {
                w.push(format!("notifications.rules[{i}]: app and summary cannot both be empty"));
            }
            if !matches!(r.urgency.trim(), "" | "low" | "normal" | "critical") {
                w.push(format!(
                    "notifications.rules[{i}]: urgency {:?} must be empty, low, normal, or critical",
                    r.urgency
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_matching_and_validation() {
        let mut n = Notifications::default();
        n.rules.push(NotificationRule {
            app: "*discord*".into(),
            summary: String::new(),
            mute: true,
            hide_from_history: true,
            allow_in_dnd: false,
            urgency: "low".into(),
        });
        assert!(n.matching_rule("Discord", "", "hello").is_some());
        assert!(n.matching_rule("vesktop", "discord-canary", "ping").is_some());
        assert!(n.matching_rule("Firefox", "", "hello").is_none());

        let mut w = Vec::new();
        n.validate(&mut w);
        assert!(w.is_empty(), "{w:?}");

        n.rules.push(NotificationRule { urgency: "urgent".into(), ..NotificationRule::default() });
        n.validate(&mut w);
        assert_eq!(w.len(), 2, "{w:?}");
    }
}
