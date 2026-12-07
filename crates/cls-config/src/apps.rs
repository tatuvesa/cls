//! Applications: per-app launch options, window rules, icon substitutions, autostart and
//! the clipboard history.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Changes to one installed app, kept in `[apps."firefox.desktop"]`. Used by the launcher,
/// the docks and autostart. Every field is optional; an empty one changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppOverride {
    /// Shown instead of the app's own name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Icon name (from the icon theme) or the path of an image, shown instead of the app's
    /// own icon.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Added after the app's command, e.g. `--ozone-platform=wayland`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub args: String,
    /// Environment variables for the app.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Put in front of the command, e.g. `gamemoderun` or `mangohud`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// Run on the discrete graphics card (through switcheroo-control when it is
    /// installed, `DRI_PRIME=1` otherwise).
    #[serde(skip_serializing_if = "is_false")]
    pub discrete_gpu: bool,
    /// Leave the app out of the launcher.
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
}

impl AppOverride {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn is_true(v: &bool) -> bool {
    *v
}

fn is_one(v: &f32) -> bool {
    (*v - 1.0).abs() < f32::EPSILON
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// How a window rule places the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    /// Leave it to Hyprland.
    #[default]
    Unchanged,
    Float,
    Tile,
    Fullscreen,
    Maximize,
}

impl WindowMode {
    fn is_unchanged(&self) -> bool {
        *self == WindowMode::Unchanged
    }

    pub const ALL: [WindowMode; 5] =
        [WindowMode::Unchanged, WindowMode::Float, WindowMode::Tile, WindowMode::Fullscreen, WindowMode::Maximize];
}

/// A Hyprland window rule, written into cls.lua as `hl.window_rule{...}`.
///
/// The match fields are Hyprland regular expressions (`^firefox$`); empty ones are left
/// out, and a rule without any is never written (it would hit every window). Effects left
/// at their default are not written either.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowRule {
    /// A label for the settings list.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The class / title the window had when it opened.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub initial_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub initial_title: String,
    #[serde(skip_serializing_if = "WindowMode::is_unchanged")]
    pub mode: WindowMode,
    /// `"800 600"`, `"50% 50%"` or Hyprland expressions like `"monitor_w*0.5 monitor_h*0.5"`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub size: String,
    /// Where a floating window opens: `"100 100"`, `"cursor_x cursor_y"`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub position: String,
    /// Center a floating window.
    #[serde(skip_serializing_if = "is_false")]
    pub center: bool,
    /// Open on this workspace (a Hyprland workspace id or name; add ` silent` to not follow it).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workspace: String,
    /// Open on this monitor (output name).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub monitor: String,
    /// 0.0 to 1.0; 1.0 leaves the opacity alone.
    #[serde(skip_serializing_if = "is_one")]
    pub opacity: f32,
    /// Show on every workspace (floating windows).
    #[serde(skip_serializing_if = "is_false")]
    pub pin: bool,
    /// Do not focus the window when it opens.
    #[serde(skip_serializing_if = "is_false")]
    pub no_initial_focus: bool,
    /// Let the app focus itself when it asks to.
    #[serde(skip_serializing_if = "is_false")]
    pub focus_on_activate: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub no_blur: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub no_shadow: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub no_anim: bool,
    /// Ignore the window's transparency.
    #[serde(skip_serializing_if = "is_false")]
    pub opaque: bool,
    /// Allow tearing (for games, with `general.allow_tearing`).
    #[serde(skip_serializing_if = "is_false")]
    pub immediate: bool,
    /// Any other Hyprland window rule effect, e.g. `rounding = 0` or `border_size = 0`.
    /// Values may be strings, numbers, booleans or arrays of numbers.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, toml::Value>,
}

impl Default for WindowRule {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            class: String::new(),
            title: String::new(),
            initial_class: String::new(),
            initial_title: String::new(),
            mode: WindowMode::Unchanged,
            size: String::new(),
            position: String::new(),
            center: false,
            workspace: String::new(),
            monitor: String::new(),
            opacity: 1.0,
            pin: false,
            no_initial_focus: false,
            focus_on_activate: false,
            no_blur: false,
            no_shadow: false,
            no_anim: false,
            opaque: false,
            immediate: false,
            extra: BTreeMap::new(),
        }
    }
}

impl WindowRule {
    /// The match fields that are set, as Hyprland names them.
    pub fn matches(&self) -> Vec<(&'static str, &str)> {
        [
            ("class", self.class.as_str()),
            ("title", self.title.as_str()),
            ("initial_class", self.initial_class.as_str()),
            ("initial_title", self.initial_title.as_str()),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.trim()))
        .filter(|(_, v)| !v.is_empty())
        .collect()
    }

    /// What the rule does, for the settings list: "Float, 800 600, workspace 3".
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        match self.mode {
            WindowMode::Unchanged => {}
            WindowMode::Float => parts.push("float".into()),
            WindowMode::Tile => parts.push("tile".into()),
            WindowMode::Fullscreen => parts.push("fullscreen".into()),
            WindowMode::Maximize => parts.push("maximize".into()),
        }
        if !self.size.trim().is_empty() {
            parts.push(format!("size {}", self.size.trim()));
        }
        if !self.position.trim().is_empty() {
            parts.push(format!("at {}", self.position.trim()));
        }
        if self.center {
            parts.push("centered".into());
        }
        if !self.workspace.trim().is_empty() {
            parts.push(format!("workspace {}", self.workspace.trim()));
        }
        if !self.monitor.trim().is_empty() {
            parts.push(format!("on {}", self.monitor.trim()));
        }
        if self.opacity < 1.0 {
            parts.push(format!("opacity {:.2}", self.opacity.max(0.0)));
        }
        for (on, what) in [
            (self.pin, "pinned"),
            (self.no_initial_focus, "no initial focus"),
            (self.focus_on_activate, "focus on activate"),
            (self.no_blur, "no blur"),
            (self.no_shadow, "no shadow"),
            (self.no_anim, "no animation"),
            (self.opaque, "opaque"),
            (self.immediate, "tearing"),
        ] {
            if on {
                parts.push(what.into());
            }
        }
        parts.extend(self.extra.keys().cloned());
        if parts.is_empty() {
            return "No effects".into();
        }
        let mut s = parts.join(", ");
        s[..1].make_ascii_uppercase();
        s
    }
}

/// A Hyprland-style `^name$` regex for a window class or title typed literally.
pub fn exact_regex(text: &str) -> String {
    let mut out = String::from("^");
    for c in text.chars() {
        if "\\.^$|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('$');
    out
}

/// Two whitespace-separated values, like Hyprland's `size` and `move`.
fn is_pair(s: &str) -> bool {
    s.split_whitespace().count() == 2
}

/// Field names Hyprland uses for effects CLS already has a typed option for.
const TYPED_EFFECTS: [&str; 21] = [
    "name", "enabled", "match", "float", "tile", "fullscreen", "maximize", "size", "move", "center", "workspace",
    "monitor", "opacity", "pin", "no_initial_focus", "focus_on_activate", "no_blur", "no_shadow", "no_anim",
    "opaque", "immediate",
];

pub fn valid_effect_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Replace the icon of windows whose class matches `class`: a pattern where `*` is any
/// text and `?` one character, ignoring case (`steam_app_*`). Used by the docks, Alt-Tab
/// and the bar for windows without a fitting desktop file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IconRule {
    pub class: String,
    /// Icon name or image path.
    pub icon: String,
}

/// `*` matches any text, `?` one character; case is ignored.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    // Classic two-pointer match with backtracking to the last '*'.
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Apps that start with the session: the XDG autostart entries in `~/.config/autostart`
/// and `/etc/xdg/autostart`. CLS edits them in settings; starting them is opt-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Autostart {
    /// Start the autostart apps when the session starts. Hyprland does not do this on its
    /// own; sessions run through systemd (uwsm) usually do, and then CLS leaves it to them.
    pub run: bool,
    /// Wait this long after the shell starts, so the tray is up first.
    pub delay_ms: u32,
}

impl Default for Autostart {
    fn default() -> Self {
        Self { run: false, delay_ms: 1500 }
    }
}

/// Clipboard history (SUPER + V).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clipboard {
    /// Remember what is copied. Off: no history and no clipboard connection at all.
    pub enabled: bool,
    /// Entries kept (pinned ones are not counted).
    pub max_entries: u32,
    /// Copies larger than this (in KiB) are not remembered.
    pub max_entry_kb: u32,
    /// Remember copied images too.
    pub images: bool,
    /// Keep the history across restarts (in ~/.local/state/cls/clipboard, readable only
    /// by you). Pinned entries are always kept.
    pub persist: bool,
    /// When the app you copied from closes, keep what you copied on the clipboard.
    pub keep_on_close: bool,
    /// Panel size in pixels.
    pub width: u32,
    pub height: u32,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries: 100,
            max_entry_kb: 5120,
            images: true,
            persist: true,
            keep_on_close: true,
            width: 560,
            height: 600,
        }
    }
}

pub(crate) fn validate(config: &crate::Config, out: &mut Vec<String>) {
    for (i, rule) in config.window_rules.iter().enumerate() {
        let label = if rule.name.is_empty() { format!("window rule {}", i + 1) } else { format!("window rule {:?}", rule.name) };
        if rule.enabled && rule.matches().is_empty() {
            out.push(format!("{label} matches nothing (set a class or title), so it is not used"));
        }
        if !rule.size.trim().is_empty() && !is_pair(&rule.size) {
            out.push(format!("{label}: size must be two values, like \"800 600\""));
        }
        if !rule.position.trim().is_empty() && !is_pair(&rule.position) {
            out.push(format!("{label}: position must be two values, like \"100 100\""));
        }
        if !(0.0..=1.0).contains(&rule.opacity) {
            out.push(format!("{label}: opacity must be between 0 and 1"));
        }
        for (key, value) in &rule.extra {
            if !valid_effect_name(key) {
                out.push(format!("{label}: {key:?} is not a window rule effect name"));
            } else if TYPED_EFFECTS.contains(&key.as_str()) {
                out.push(format!("{label}: set {key:?} with its own option, not in extra"));
            }
            let scalar = |v: &toml::Value| {
                matches!(v, toml::Value::String(_) | toml::Value::Integer(_) | toml::Value::Float(_) | toml::Value::Boolean(_))
            };
            let ok = match value {
                toml::Value::Array(items) => {
                    items.iter().all(|v| matches!(v, toml::Value::Integer(_) | toml::Value::Float(_)))
                }
                v => scalar(v),
            };
            if !ok {
                out.push(format!("{label}: {key:?} must be a string, number, boolean or list of numbers"));
            }
        }
    }
    for rule in &config.icon_rules {
        if rule.class.trim().is_empty() || rule.icon.trim().is_empty() {
            out.push("icon rules need both a class pattern and an icon".into());
        }
    }
    for (id, app) in &config.apps {
        for name in app.env.keys() {
            let ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !ok {
                out.push(format!("apps.{id:?}: {name:?} is not a valid environment variable name"));
            }
        }
    }
    let c = &config.clipboard;
    if c.max_entries == 0 {
        out.push("clipboard.max_entries must be at least 1".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("steam_app_*", "steam_app_1234"));
        assert!(glob_match("STEAM_*", "steam_app_1"));
        assert!(glob_match("*fox", "firefox"));
        assert!(glob_match("f?r*x", "firefox"));
        assert!(glob_match("*", ""));
        assert!(!glob_match("steam_app_*", "steam"));
        assert!(!glob_match("fire", "firefox"));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
    }

    #[test]
    fn exact_regexes_escape() {
        assert_eq!(exact_regex("org.gnome.Nautilus"), r"^org\.gnome\.Nautilus$");
        assert_eq!(exact_regex("a(b)"), r"^a\(b\)$");
    }

    #[test]
    fn rules_validate_and_summarize() {
        let mut config = crate::Config::default();
        config.window_rules.push(WindowRule { mode: WindowMode::Float, ..WindowRule::default() });
        config.window_rules.push(WindowRule {
            class: "^mpv$".into(),
            size: "800".into(),
            extra: [("rounding".to_owned(), toml::Value::Integer(0)), ("Bad Key".to_owned(), toml::Value::Boolean(true))]
                .into(),
            ..WindowRule::default()
        });
        let w = config.validate();
        assert!(w.iter().any(|w| w.contains("rule 1 matches nothing")), "{w:?}");
        assert!(w.iter().any(|w| w.contains("size must be two values")), "{w:?}");
        assert!(w.iter().any(|w| w.contains("not a window rule effect name")), "{w:?}");
        let r = WindowRule { mode: WindowMode::Float, size: "800 600".into(), center: true, ..WindowRule::default() };
        assert_eq!(r.summary(), "Float, size 800 600, centered");
    }

    #[test]
    fn app_overrides_round_trip_compactly() {
        let mut config = crate::Config::default();
        config.apps.insert(
            "firefox.desktop".into(),
            AppOverride { args: "--private-window".into(), env: [("MOZ_X".into(), "1".into())].into(), ..AppOverride::default() },
        );
        let text = config.to_toml().unwrap();
        assert!(text.contains("[apps.\"firefox.desktop\"]"), "{text}");
        assert!(!text.contains("discrete_gpu"), "{text}");
        let (back, _) = crate::Config::from_toml(&text, std::path::Path::new("x")).unwrap();
        assert_eq!(back.apps, config.apps);
    }

    #[test]
    fn window_rules_round_trip_compactly() {
        let mut config = crate::Config::default();
        config.window_rules.push(WindowRule { name: "pip".into(), class: "^mpv$".into(), mode: WindowMode::Float, ..WindowRule::default() });
        config.window_rules.push(WindowRule { class: "x".into(), enabled: false, opacity: 0.8, ..WindowRule::default() });
        let text = config.to_toml().unwrap();
        let start = text.find("[[window_rules]]").unwrap();
        let rules = &text[start..text[start..].find("\n[apps]").map_or(text.len(), |i| start + i)];
        for absent in ["title =", "size =", "pin =", "opacity = 1", "name = \"\"", "[window_rules.extra]"] {
            assert!(!rules.contains(absent), "{absent} in {rules}");
        }
        assert!(rules.contains("enabled = false") && rules.contains("mode = \"float\""), "{rules}");
        let (back, _) = crate::Config::from_toml(&text, std::path::Path::new("x")).unwrap();
        assert_eq!(back.window_rules, config.window_rules);
    }
}
