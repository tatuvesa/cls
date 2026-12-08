//! Finding the desktop app behind a window, and its icon. Shared by the Alt-Tab switcher
//! and the docks.
//!
//! Lookups are cached per window class for the life of the shell, and the cache is dropped
//! whenever apps are installed or removed.
//!
//! The user's changes from Settings → Applications (a different name or icon per app, icon
//! rules for window classes) are applied here, so every place that shows apps agrees.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use cls_config::{AppOverride, Config, IconRule};

use gio_unix::DesktopAppInfo;
use gtk4::gio;
use gtk4::prelude::*;

#[derive(Default)]
struct Overrides {
    apps: BTreeMap<String, AppOverride>,
    icon_rules: Vec<IconRule>,
}

thread_local! {
    static OVERRIDES: RefCell<Overrides> = RefCell::default();
    static CACHE: RefCell<HashMap<String, Option<DesktopAppInfo>>> = RefCell::default();
    static WATCH: gio::AppInfoMonitor = {
        let monitor = gio::AppInfoMonitor::get();
        monitor.connect_changed(|_| CACHE.with(|c| c.borrow_mut().clear()));
        monitor
    };
}

/// The desktop app a window class belongs to: `<class>.desktop`, then a desktop file whose
/// `StartupWMClass` or last id component matches (`org.mozilla.firefox` for `firefox`).
pub fn app_for_class(class: &str) -> Option<DesktopAppInfo> {
    if class.is_empty() {
        return None;
    }
    WATCH.with(|_| ());
    if let Some(hit) = CACHE.with(|c| c.borrow().get(class).cloned()) {
        return hit;
    }
    let found = find(class);
    CACHE.with(|c| c.borrow_mut().insert(class.to_owned(), found.clone()));
    found
}

fn find(class: &str) -> Option<DesktopAppInfo> {
    for id in [format!("{class}.desktop"), format!("{}.desktop", class.to_lowercase())] {
        if let Some(app) = DesktopAppInfo::new(&id) {
            return Some(app);
        }
    }
    let matches = |info: &DesktopAppInfo| {
        let wm = info.startup_wm_class().is_some_and(|w| w.eq_ignore_ascii_case(class));
        let id = info.id().map(|id| id.trim_end_matches(".desktop").rsplit('.').next().unwrap_or("").to_owned());
        wm || id.is_some_and(|id| id.eq_ignore_ascii_case(class))
    };
    gio::AppInfo::all().into_iter().filter_map(|a| a.downcast::<DesktopAppInfo>().ok()).find(matches)
}

/// Take the per-app names and icons and the icon rules from `config`.
pub fn set_config(config: &Config) {
    OVERRIDES.with(|o| {
        let mut o = o.borrow_mut();
        o.apps = config.apps.iter().map(|(k, v)| (cls_config::desktop_id(k), v.clone())).collect();
        o.icon_rules = config.icon_rules.clone();
    });
}

/// The user's changes to an app, if any.
pub fn override_for(info: &DesktopAppInfo) -> Option<AppOverride> {
    let id = id_of(info);
    OVERRIDES.with(|o| o.borrow().apps.get(&id).cloned())
}

/// The app's name, or the one the user gave it.
pub fn name_of(info: &DesktopAppInfo) -> String {
    override_for(info)
        .map(|o| o.name.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| info.display_name().to_string())
}

/// Hidden from the launcher by the user.
pub fn is_hidden(info: &DesktopAppInfo) -> bool {
    override_for(info).is_some_and(|o| o.hidden)
}

/// An icon name or an image path (`~` allowed) as an icon.
pub fn icon_from_string(icon: &str) -> gio::Icon {
    let icon = icon.trim();
    if icon.contains('/') {
        return gio::FileIcon::new(&gio::File::for_path(cls_config::expand_home(icon))).upcast();
    }
    first_themed(&[icon, "application-x-executable"])
}

/// The first of `names` the icon theme has. A themed icon with several names does not do
/// this: GTK tries every name in the current theme before the themes it inherits from, so
/// Adwaita's generic icon would beat an app icon that only hicolor has.
pub(crate) fn first_themed(names: &[&str]) -> gio::Icon {
    let theme = gtk4::gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
    let name = names
        .iter()
        .find(|n| theme.as_ref().is_none_or(|t| t.has_icon(n)))
        .or(names.last())
        .copied()
        .unwrap_or("application-x-executable");
    gio::ThemedIcon::new(name).upcast()
}

/// The icon an icon rule gives windows of `class`.
fn rule_icon(class: &str) -> Option<gio::Icon> {
    OVERRIDES.with(|o| {
        o.borrow()
            .icon_rules
            .iter()
            .find(|r| !r.class.trim().is_empty() && !r.icon.trim().is_empty() && cls_config::glob_match(r.class.trim(), class))
            .map(|r| icon_from_string(&r.icon))
    })
}

/// The icon for a window of `class` that belongs to `app` (if known): an icon rule for the
/// class wins, then the app's icon, then a guess from the class.
pub fn icon_for(app: Option<&DesktopAppInfo>, class: &str) -> gio::Icon {
    if let Some(icon) = (!class.is_empty()).then(|| rule_icon(class)).flatten() {
        return icon;
    }
    match app {
        Some(a) => icon_for_app(a),
        None => fallback_icon(class),
    }
}

/// An installed app by desktop id, with or without `.desktop`.
pub fn app_by_id(id: &str) -> Option<DesktopAppInfo> {
    DesktopAppInfo::new(&cls_config::desktop_id(id))
}

/// The desktop id of an app (`firefox.desktop`).
pub fn id_of(info: &DesktopAppInfo) -> String {
    info.id()
        .map(String::from)
        // Loaded by path (autostart entries) there is no id; those files are named after
        // the app's own desktop file, so launch options still find them.
        .or_else(|| info.filename().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())))
        .unwrap_or_default()
}

/// The icon for a window class: an icon rule, its app's icon, or a guess.
pub fn icon_for_class(class: &str) -> gio::Icon {
    icon_for(app_for_class(class).as_ref(), class)
}

/// An app's icon (or the one the user picked), or the generic one.
pub fn icon_for_app(info: &DesktopAppInfo) -> gio::Icon {
    if let Some(icon) = override_for(info).map(|o| o.icon).filter(|i| !i.trim().is_empty()) {
        return icon_from_string(&icon);
    }
    info.icon().unwrap_or_else(|| fallback_icon(""))
}

/// An icon named like the class, then a generic one.
pub fn fallback_icon(class: &str) -> gio::Icon {
    let lower = class.to_lowercase();
    let mut names = Vec::new();
    // Steam games: class steam_app_<id>, icon steam_icon_<id>.
    if let Some(id) = lower.strip_prefix("steam_app_") {
        names.push(format!("steam_icon_{id}"));
    }
    // CLS's own windows (the settings app) have no desktop file.
    if lower.starts_with("dev.cls.") {
        names.push("preferences-system".into());
    }
    if !lower.is_empty() {
        names.push(lower);
    }
    names.push("application-x-executable".into());
    first_themed(&names.iter().map(String::as_str).collect::<Vec<_>>())
}
