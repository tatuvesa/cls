//! The sidebar: pages sorted into coloured groups (the DMS layout), each with an icon tile
//! and a line saying what the page holds. It drives the page stack and follows it, so pages
//! that open another page (Keybinds → Zones) keep the selection right.

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gio;

use crate::{Ctx, appearance, apps, bars, displays, docks, input, keybinds, notifications, osd, pages, power,
    wallpaper, window_rules, zones};

pub struct Entry {
    pub name: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub icon: &'static str,
    pub page: fn(&Ctx) -> adw::PreferencesPage,
}

pub struct Group {
    /// Names the tile colour class, `settings-icon-<id>`.
    pub id: &'static str,
    /// Tile background and icon colour: pastel tiles with dark ink read on light and dark themes.
    pub tile: &'static str,
    pub ink: &'static str,
    pub entries: &'static [Entry],
}

const fn e(name: &'static str, title: &'static str, subtitle: &'static str, icon: &'static str,
    page: fn(&Ctx) -> adw::PreferencesPage) -> Entry {
    Entry { name, title, subtitle, icon, page }
}

/// Every page, in sidebar order.
pub const GROUPS: &[Group] = &[
    Group { id: "look", tile: "#cbbcf6", ink: "#2c1b66", entries: &[
        e("appearance", "Appearance", "Theme, colours, fonts", "preferences-desktop-appearance-symbolic", appearance::page),
        e("wallpaper", "Wallpaper", "Folder, cycling, starters", "preferences-desktop-wallpaper-symbolic", wallpaper::page),
    ]},
    Group { id: "shell", tile: "#a9c9f2", ink: "#0d2d52", entries: &[
        e("bars", "Bars", "Edges, size, layout", "focus-top-bar-symbolic", bars::page),
        e("widgets", "Bar widgets", "Clock, media, tray, volume", "preferences-desktop-apps-symbolic", pages::widgets),
        e("dock", "Dock", "Position, pinned apps, hiding", "focus-top-bar-symbolic", docks::page),
        e("launcher", "Launcher", "Look, sorting, terminal", "system-search-symbolic", pages::launcher),
        e("dash", "Dash", "Wallpapers and media", "multimedia-player-symbolic", pages::dash),
        e("notepad", "Notepad", "Scratch notes", "text-editor-symbolic", pages::notepad),
    ]},
    Group { id: "alerts", tile: "#b6d99e", ink: "#1b380b", entries: &[
        e("notifications", "Notifications", "Popups, history, rules", "preferences-system-notifications-symbolic", notifications::page),
        e("osd", "On-screen display", "Volume and brightness", "audio-volume-high-symbolic", osd::page),
    ]},
    Group { id: "windows", tile: "#f1b6cd", ink: "#4d132f", entries: &[
        e("workspaces", "Workspaces", "Per-monitor workspaces", "preferences-desktop-multitasking-symbolic", pages::workspaces),
        e("switcher", "Alt-Tab", "Window switcher", "focus-windows-symbolic", pages::switcher),
        e("zones", "Zones", "Snap layouts", "view-dual-symbolic", zones::page),
        e("window-rules", "Window rules", "Float, size, opacity per app", "view-list-bullet-symbolic", window_rules::page),
    ]},
    Group { id: "devices", tile: "#f3c28e", ink: "#472600", entries: &[
        e("displays", "Displays", "Resolution, scale, layout", "video-display-symbolic", displays::page),
        e("input", "Input", "Keyboard, mouse, touchpad", "input-mouse-symbolic", input::page),
        e("keybinds", "Keybinds", "Shortcuts", "preferences-desktop-keyboard-shortcuts-symbolic", keybinds::page),
        e("power", "Power", "Profiles, idle, power menu", "system-shutdown-symbolic", power::page),
    ]},
    Group { id: "system", tile: "#93d5c8", ink: "#00362d", entries: &[
        e("applications", "Applications", "Defaults, autostart, icons", "view-app-grid-symbolic", apps::page),
        e("clipboard", "Clipboard", "History", "edit-paste-symbolic", pages::clipboard),
        e("hyprland", "Hyprland", "Gaps, borders, blur", "preferences-system-symbolic", keybinds::hyprland_page),
        e("performance", "Performance", "Renderer", "power-profile-performance-symbolic", pages::performance),
    ]},
    Group { id: "about", tile: "#ddd08a", ink: "#383000", entries: &[
        e("about", "About", "Version, config files", "help-about-symbolic", pages::about),
    ]},
];

pub fn entries() -> impl Iterator<Item = &'static Entry> {
    GROUPS.iter().flat_map(|g| g.entries)
}

fn group_of(name: &str) -> Option<&'static str> {
    GROUPS.iter().find(|g| g.entries.iter().any(|e| e.name == name)).map(|g| g.id)
}

fn row(group: &Group, entry: &Entry) -> gtk::ListBoxRow {
    let icon = gtk::Image::from_gicon(&gio::ThemedIcon::from_names(&[entry.icon, "preferences-other-symbolic"]));
    icon.set_pixel_size(16);
    let tile = gtk::CenterBox::builder()
        .css_classes(["settings-icon", &format!("settings-icon-{}", group.id), &format!("settings-icon-{}", entry.name)])
        .center_widget(&icon)
        .valign(gtk::Align::Center)
        .build();

    let title = gtk::Label::builder().label(entry.title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
    let subtitle = gtk::Label::builder()
        .label(entry.subtitle)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption", "dim-label"])
        .build();
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).hexpand(true).build();
    text.append(&title);
    text.append(&subtitle);

    let content = gtk::Box::builder().spacing(12).build();
    content.append(&tile);
    content.append(&text);
    let row = gtk::ListBoxRow::builder().child(&content).tooltip_text(entry.subtitle).build();
    row.set_widget_name(entry.name);
    row
}

fn row_named(list: &gtk::ListBox, name: &str) -> Option<gtk::ListBoxRow> {
    (0..).map_while(|i| list.row_at_index(i)).find(|r| r.widget_name() == name)
}

/// The sidebar list for `stack`, whose pages are named after the entries.
pub fn build(stack: &gtk::Stack) -> gtk::ListBox {
    let list = gtk::ListBox::builder().css_classes(["navigation-sidebar", "settings-sidebar"]).build();
    for group in GROUPS {
        for entry in group.entries {
            list.append(&row(group, entry));
        }
    }
    // A gap between groups, like DMS.
    list.set_header_func(|row, before| {
        let starts_group = before.is_some_and(|b| group_of(&b.widget_name()) != group_of(&row.widget_name()));
        if starts_group {
            row.set_header(Some(&gtk::Separator::builder().css_classes(["settings-sidebar-gap"]).build()));
        } else {
            row.set_header(None::<&gtk::Widget>);
        }
    });
    {
        let stack = stack.downgrade();
        list.connect_row_selected(move |_, row| {
            if let (Some(stack), Some(row)) = (stack.upgrade(), row) {
                stack.set_visible_child_name(&row.widget_name());
            }
        });
    }
    {
        let list = list.downgrade();
        stack.connect_visible_child_name_notify(move |stack| {
            let (Some(list), Some(name)) = (list.upgrade(), stack.visible_child_name()) else { return };
            let row = row_named(&list, &name);
            if row.is_some() && list.selected_row() != row {
                list.select_row(row.as_ref());
            }
        });
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = entries().map(|e| e.name).collect();
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all);
        assert_eq!(group_of("zones"), Some("windows"));
        assert_eq!(group_of("nope"), None);
    }
}
