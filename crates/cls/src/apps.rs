//! Finding the desktop app behind a window, and its icon. Shared by the Alt-Tab switcher
//! and the docks.
//!
//! Lookups are cached per window class for the life of the shell, and the cache is dropped
//! whenever apps are installed or removed.

use std::cell::RefCell;
use std::collections::HashMap;

use gio_unix::DesktopAppInfo;
use gtk4::gio;
use gtk4::prelude::*;

thread_local! {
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

/// An installed app by desktop id, with or without `.desktop`.
pub fn app_by_id(id: &str) -> Option<DesktopAppInfo> {
    DesktopAppInfo::new(&cls_config::desktop_id(id))
}

/// The desktop id of an app (`firefox.desktop`).
pub fn id_of(info: &DesktopAppInfo) -> String {
    info.id().map(String::from).unwrap_or_default()
}

/// The icon for a window class: its app's icon, or a guess.
pub fn icon_for_class(class: &str) -> gio::Icon {
    app_for_class(class).and_then(|a| a.icon()).unwrap_or_else(|| fallback_icon(class))
}

/// An app's icon, or the generic one.
pub fn icon_for_app(info: &DesktopAppInfo) -> gio::Icon {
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
    gio::ThemedIcon::from_names(&names.iter().map(String::as_str).collect::<Vec<_>>()).upcast()
}
