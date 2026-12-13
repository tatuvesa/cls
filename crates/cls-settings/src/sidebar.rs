//! The sidebar: pages sorted into coloured groups (the DMS layout), each with an icon tile
//! and a line saying what the page holds. It drives the page stack and follows it, so pages
//! that open another page (Keybinds → Zones) keep the selection right.

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gio;

use crate::{Ctx, appearance, apps, audio, bars, colors, displays, docks, input, keybinds, modes, network, notifications, osd, overview, pages, power,
    wallpaper, window_rules, zones};

pub struct Entry {
    pub name: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub icon: &'static str,
    /// Other words people search for this page with, comma-separated ("monitor" for Displays).
    pub keywords: &'static str,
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
    keywords: &'static str, page: fn(&Ctx) -> adw::PreferencesPage) -> Entry {
    Entry { name, title, subtitle, icon, keywords, page }
}

/// Every page, in sidebar order.
pub const GROUPS: &[Group] = &[
    Group { id: "look", tile: "#cbbcf6", ink: "#2c1b66", entries: &[
        e("appearance", "Appearance", "Theme, colours, fonts", "preferences-desktop-appearance-symbolic", "theme, colors, dark mode, light mode, accent, palette, font, corners, radius, rounding, lockscreen, greeter, opacity, transparency, matugen, animation, density", appearance::page),
        e("colors", "Colors", "Bar, widgets, panels, borders", "preferences-color-symbolic", "colors, colours, custom colors, bar color, widget color, dock color, launcher color, osd color, border color, black bar, oled, override, matugen", colors::page),
        e("wallpaper", "Wallpaper", "Folder, cycling, starters", "preferences-desktop-wallpaper-symbolic", "background, image, picture, slideshow", wallpaper::page),
    ]},
    Group { id: "shell", tile: "#a9c9f2", ink: "#0d2d52", entries: &[
        e("bars", "Bars", "Edges, size, layout", "focus-top-bar-symbolic", "panel, top bar, taskbar, status bar, waybar", bars::page),
        e("widgets", "Bar widgets", "Clock, media, tray, volume", "preferences-desktop-apps-symbolic", "clock, calendar, tray, media, volume, battery, network, bluetooth, cpu, memory, updates", pages::widgets),
        e("dock", "Dock", "Position, pinned apps, hiding", "focus-top-bar-symbolic", "taskbar, pinned apps, favorites", docks::page),
        e("launcher", "Launcher", "Look, sorting, terminal", "system-search-symbolic", "app menu, applications, run, search, spotlight, rofi", pages::launcher),
        e("dash", "Dash", "Wallpapers and media", "multimedia-player-symbolic", "dashboard, media player, music", pages::dash),
        e("notepad", "Notepad", "Scratch notes", "text-editor-symbolic", "notes, scratchpad, text", pages::notepad),
    ]},
    Group { id: "alerts", tile: "#b6d99e", ink: "#1b380b", entries: &[
        e("notifications", "Notifications", "Popups, history, rules", "preferences-system-notifications-symbolic", "dnd, do not disturb, popups, history, alerts", notifications::page),
        e("osd", "On-screen display", "Volume and brightness", "audio-volume-high-symbolic", "osd, volume, brightness, indicator", osd::page),
    ]},
    Group { id: "windows", tile: "#f1b6cd", ink: "#4d132f", entries: &[
        e("overview", "Overview", "Workspace previews, live thumbnails", "view-grid-symbolic", "overview, expose, mission control, super tab, live preview, thumbnails, workspaces", overview::page),
        e("workspaces", "Workspaces", "Per-monitor workspaces", "preferences-desktop-multitasking-symbolic", "virtual desktops, per-monitor", pages::workspaces),
        e("switcher", "Alt-Tab", "Window switcher", "focus-windows-symbolic", "alt tab, window switcher, alttab", pages::switcher),
        e("zones", "Zones", "Snap layouts", "view-dual-symbolic", "fancyzones, snap, tiling, layouts", zones::page),
        e("window-rules", "Window rules", "Float, size, opacity per app", "view-list-bullet-symbolic", "rules, float, opacity, class", window_rules::page),
    ]},
    Group { id: "devices", tile: "#f3c28e", ink: "#472600", entries: &[
        e("audio", "Audio", "Volume, apps, devices, profiles", "audio-volume-high-symbolic", "sound, volume, mixer, pavucontrol, speakers, headphones, microphone, input, output, pipewire, per app, profiles", audio::page),
        e("network", "Network", "Wi-Fi, 802.1X, VPN, DNS", "network-wireless-symbolic", "wifi, wireless, ethernet, vpn, wireguard, openvpn, dns, static ip, 802.1x, enterprise, eduroam, hidden network, hotspot, mac address", network::page),
        e("displays", "Displays", "Resolution, scale, layout", "video-display-symbolic", "monitor, screen, resolution, refresh rate, scale, hdr, vrr, night light, gamma, profiles, dim, dimming, oled, blackout, idle", displays::page),
        e("input", "Input", "Keyboard, mouse, touchpad", "input-mouse-symbolic", "keyboard, mouse, touchpad, layout, repeat, sensitivity", input::page),
        e("keybinds", "Keybinds", "Shortcuts", "preferences-desktop-keyboard-shortcuts-symbolic", "shortcuts, hotkeys, keys, bindings", keybinds::page),
        e("power", "Power", "Profiles, idle, power menu", "system-shutdown-symbolic", "battery, sleep, suspend, idle, lock, auto lock, autolock, power profile, shutdown, dpms", power::page),
        e("modes", "Modes", "Low power and gaming", "input-gaming-symbolic", "modes, low power, gaming, game mode, battery saver, performance, shaders, blur, animations, tearing, eco", modes::page),
    ]},
    Group { id: "system", tile: "#93d5c8", ink: "#00362d", entries: &[
        e("applications", "Applications", "Defaults, autostart, icons", "view-app-grid-symbolic", "default apps, autostart, startup, terminal, browser, file manager", apps::page),
        e("clipboard", "Clipboard", "History", "edit-paste-symbolic", "copy, paste, history", pages::clipboard),
        e("hyprland", "Hyprland", "Gaps, borders, blur", "preferences-system-symbolic", "gaps, borders, rounding, blur, layout, dwindle, master", keybinds::hyprland_page),
        e("performance", "Performance", "Renderer", "power-profile-performance-symbolic", "renderer, gpu, cairo, opengl, vulkan, memory", pages::performance),
    ]},
    Group { id: "about", tile: "#ddd08a", ink: "#383000", entries: &[
        e("about", "About", "Version, config files", "help-about-symbolic", "version, config file, css", pages::about),
    ]},
];

pub fn entries() -> impl Iterator<Item = &'static Entry> {
    GROUPS.iter().flat_map(|g| g.entries)
}

fn group_of(name: &str) -> Option<&'static str> {
    group_of_entry(name).map(|g| g.id)
}

pub fn group_of_entry(name: &str) -> Option<&'static Group> {
    GROUPS.iter().find(|g| g.entries.iter().any(|e| e.name == name))
}

/// A page's icon tile with two lines of text: the sidebar row, and search results.
pub fn item(group: &Group, entry: &Entry, title: &str, subtitle: &str) -> gtk::Box {
    let icon = gtk::Image::from_gicon(&gio::ThemedIcon::from_names(&[entry.icon, "preferences-other-symbolic"]));
    icon.set_pixel_size(16);
    let tile = gtk::CenterBox::builder()
        .css_classes(["settings-icon", &format!("settings-icon-{}", group.id), &format!("settings-icon-{}", entry.name)])
        .center_widget(&icon)
        .valign(gtk::Align::Center)
        .build();

    let title = gtk::Label::builder().label(title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
    let subtitle = gtk::Label::builder()
        .label(subtitle)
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
    content
}

fn row(group: &Group, entry: &Entry) -> gtk::ListBoxRow {
    let content = item(group, entry, entry.title, entry.subtitle);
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
