//! The simpler settings pages.

use adw::prelude::*;
use cls_config::{
    LauncherPosition, LauncherSize, LauncherSort, LauncherView, DashTab, MemoryFormat, NotepadEdge, NotepadMode, Renderer,
    SWITCHER_MODIFIERS, WindowScope, WorkspaceAnimation, WorkspaceLabels, switcher_modifier,
};
use gtk4 as gtk;

use crate::Ctx;
use crate::rows::{button_row, combo, entry, group, index_of, list_entry, spin, switch};

fn page() -> adw::PreferencesPage {
    adw::PreferencesPage::new()
}

pub fn workspaces(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let detected = cls_hypr::monitors_all()
        .map(|m| m.into_iter().map(|m| m.name).collect::<Vec<_>>().join(", "))
        .unwrap_or_else(|_| "Hyprland not reachable".into());

    let g = group(
        "Per-monitor workspaces",
        Some("Every monitor gets its own workspaces 1..N, so switching never jumps to another screen."),
    );
    g.add(&switch(ctx, "Separate workspaces per monitor", "Like niri", |c| c.workspaces.per_monitor, |c, v| {
        c.workspaces.per_monitor = v
    }));
    g.add(&spin(ctx, "Workspaces per monitor", "", (1.0, 20.0, 1.0), 0, |c| c.workspaces.count as f64, |c, v| {
        c.workspaces.count = v as u32;
        c.workspaces.block_size = c.workspaces.block_size.max(c.workspaces.count + 1);
    }));
    g.add(&spin(ctx, "Id block size", "Monitor 2 starts at block + 1 (11 with 10)", (2.0, 100.0, 1.0), 0,
        |c| c.workspaces.block_size as f64, |c, v| c.workspaces.block_size = v as u32));
    let order = list_entry(ctx, "Monitor order (comma separated)", |c| c.workspaces.monitor_order.clone(), |c, v| {
        c.workspaces.monitor_order = v
    });
    g.add(&order);
    g.add(&adw::ActionRow::builder().title("Detected monitors").subtitle(&detected).build());
    g.add(&switch(ctx, "Moving a window follows it", "", |c| c.workspaces.move_follows, |c, v| {
        c.workspaces.move_follows = v
    }));
    p.add(&g);

    let g = group(
        "Workspace switching animation",
        Some("Controls Hyprland's transition flare when switching between workspaces (written to cls.lua)."),
    );
    g.add(&switch(
        ctx,
        "Manage workspace animations with CLS",
        "Turn off to keep custom animation rules from your own hyprland.lua",
        |c| c.hyprland.manage_animations,
        |c, v| c.hyprland.manage_animations = v,
    ));
    let anims: Vec<WorkspaceAnimation> = WorkspaceAnimation::ALL.iter().map(|(a, _)| *a).collect();
    let anim_labels: Vec<&str> = WorkspaceAnimation::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Animation style",
        "Spring and bezier workspace slide / depth-fade presets",
        &anim_labels,
        {
            let anims = anims.clone();
            move |c| index_of(&anims, &c.hyprland.workspace_animation)
        },
        move |c, i| c.hyprland.workspace_animation = anims[i],
    ));
    g.add(&spin(
        ctx,
        "Animation speed",
        "Hyprland deciseconds (lower = snappier, higher = more cinematic)",
        (1.0, 12.0, 0.5),
        1,
        |c| f64::from(c.hyprland.workspace_animation_speed),
        |c, v| c.hyprland.workspace_animation_speed = v as f32,
    ));
    p.add(&g);

    let g = group("Bar widget", None);
    g.add(&switch(ctx, "Show empty workspaces", "Always show all N", |c| c.workspaces.show_empty, |c, v| {
        c.workspaces.show_empty = v
    }));
    let labels = [WorkspaceLabels::Numbers, WorkspaceLabels::Dots];
    g.add(&combo(ctx, "Style", "", &["Numbers", "Dots"], move |c| index_of(&labels, &c.widgets.workspaces.labels),
        move |c, i| c.widgets.workspaces.labels = labels[i]));
    g.add(&switch(ctx, "Scrolling wraps around", "", |c| c.widgets.workspaces.scroll_wraps, |c, v| {
        c.widgets.workspaces.scroll_wraps = v
    }));
    p.add(&g);
    p
}

pub fn widgets(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();

    let g = group("Clock", Some("Formats use strftime codes: %H hour, %M minute, %a weekday, %d day, %b month."));
    const CLOCKS: [(&str, &str); 5] = [
        ("24-hour with date", "%a %d %b  %H:%M"),
        ("24-hour", "%H:%M"),
        ("24-hour with seconds", "%H:%M:%S"),
        ("12-hour with date", "%a %d %b  %I:%M %p"),
        ("12-hour", "%I:%M %p"),
    ];
    let names: Vec<&str> = CLOCKS.iter().map(|(n, _)| *n).collect();
    let format_row = entry(ctx, "Format", |c| c.widgets.clock.format.clone(), |c, v| c.widgets.clock.format = v);
    let preset = adw::ComboRow::builder().title("Preset").model(&gtk::StringList::new(&names)).build();
    let current = ctx.get(|c| CLOCKS.iter().position(|(_, f)| *f == c.widgets.clock.format));
    preset.set_selected(current.map(|i| i as u32).unwrap_or(gtk::INVALID_LIST_POSITION));
    {
        let format_row = format_row.clone();
        preset.connect_selected_notify(move |r| {
            if let Some((_, f)) = CLOCKS.get(r.selected() as usize) {
                format_row.set_text(f);
            }
        });
    }
    g.add(&preset);
    g.add(&format_row);
    g.add(&entry(ctx, "Format on vertical bars (\\n = new line)", |c| c.widgets.clock.vertical_format.replace('\n', "\\n"),
        |c, v| c.widgets.clock.vertical_format = v.replace("\\n", "\n")));
    g.add(&entry(ctx, "Tooltip format", |c| c.widgets.clock.tooltip_format.clone(), |c, v| {
        c.widgets.clock.tooltip_format = v
    }));
    p.add(&g);

    let g = group("Notifications", Some("The bell. Click it for the history, right-click for Do Not Disturb."));
    g.add(&switch(ctx, "Show the count", "How many notifications are waiting", |c| c.widgets.notifications.show_count, |c, v| {
        c.widgets.notifications.show_count = v
    }));
    p.add(&g);

    let g = group("Media player", Some("Any app that supports MPRIS. Click the title to play or pause, middle-click to show the player, right-click to switch players."));
    g.add(&spin(ctx, "Maximum title length", "Characters", (5.0, 200.0, 1.0), 0, |c| c.widgets.media.max_chars as f64,
        |c, v| c.widgets.media.max_chars = v as u32));
    g.add(&switch(ctx, "Previous / next buttons", "", |c| c.widgets.media.show_controls, |c, v| c.widgets.media.show_controls = v));
    g.add(&switch(ctx, "Show paused players", "Off: the widget hides when nothing plays", |c| c.widgets.media.show_paused,
        |c, v| c.widgets.media.show_paused = v));
    p.add(&g);

    let g = group("System tray", Some("Click an icon for its app, middle-click for its second action, right-click for its menu."));
    g.add(&switch(ctx, "Hide inactive icons", "Icons their app marks as unimportant", |c| c.widgets.tray.hide_passive,
        |c, v| c.widgets.tray.hide_passive = v));
    g.add(&list_entry(ctx, "Never show (ids or titles, comma-separated)", |c| c.widgets.tray.hidden.clone(),
        |c, v| c.widgets.tray.hidden = v));
    p.add(&g);

    let g = group("Volume", Some("Scroll to change the volume, click to mute. Volume keys use the same step."));
    g.add(&switch(ctx, "Show the percentage", "", |c| c.widgets.audio.show_percentage, |c, v| c.widgets.audio.show_percentage = v));
    g.add(&spin(ctx, "Step", "Percent per scroll or key press", (1.0, 50.0, 1.0), 0, |c| c.widgets.audio.step as f64,
        |c, v| c.widgets.audio.step = v as u32));
    g.add(&spin(ctx, "Maximum volume", "Percent; above 100 amplifies", (10.0, 150.0, 5.0), 0, |c| c.widgets.audio.max_volume as f64,
        |c, v| c.widgets.audio.max_volume = v as u32));
    g.add(&entry(ctx, "Right-click runs", |c| c.widgets.audio.right_click_command.clone(), |c, v| {
        c.widgets.audio.right_click_command = v
    }));
    p.add(&g);

    let g = group("Network", Some("Shows NetworkManager's main connection."));
    g.add(&switch(ctx, "Show the Wi-Fi name", "", |c| c.widgets.network.show_name, |c, v| c.widgets.network.show_name = v));
    g.add(&entry(ctx, "Click runs", |c| c.widgets.network.click_command.clone(), |c, v| c.widgets.network.click_command = v));
    p.add(&g);

    let g = group("Bluetooth", Some("BlueZ adapter status and paired device flyout."));
    g.add(&switch(ctx, "Show connected device name", "", |c| c.widgets.bluetooth.show_name, |c, v| c.widgets.bluetooth.show_name = v));
    g.add(&entry(ctx, "Settings command", |c| c.widgets.bluetooth.click_command.clone(), |c, v| c.widgets.bluetooth.click_command = v));
    p.add(&g);

    let g = group("Battery", Some("Hidden on computers without a battery."));
    g.add(&switch(ctx, "Show the percentage", "", |c| c.widgets.battery.show_percentage, |c, v| c.widgets.battery.show_percentage = v));
    g.add(&spin(ctx, "Warning below", "Percent", (0.0, 100.0, 1.0), 0, |c| c.widgets.battery.warning as f64,
        |c, v| c.widgets.battery.warning = v as u32));
    g.add(&spin(ctx, "Critical below", "Percent", (0.0, 100.0, 1.0), 0, |c| c.widgets.battery.critical as f64,
        |c, v| c.widgets.battery.critical = v as u32));
    p.add(&g);

    let g = group("Window title", None);
    g.add(&spin(ctx, "Maximum length", "Characters", (4.0, 200.0, 1.0), 0, |c| c.widgets.window_title.max_chars as f64,
        |c, v| c.widgets.window_title.max_chars = v as u32));
    g.add(&switch(ctx, "Show on vertical bars", "", |c| c.widgets.window_title.show_on_vertical, |c, v| {
        c.widgets.window_title.show_on_vertical = v
    }));
    p.add(&g);

    let g = group("CPU, RAM and VRAM", Some("Add the optional VRAM widget to any bar under Bars."));
    g.add(&spin(ctx, "Refresh every", "Seconds", (1.0, 60.0, 1.0), 0, |c| c.widgets.system.interval_secs as f64,
        |c, v| c.widgets.system.interval_secs = v as u32));
    let formats = [MemoryFormat::Percent, MemoryFormat::Used];
    g.add(&combo(ctx, "RAM / VRAM shows", "", &["Percent", "Used GiB"], move |c| index_of(&formats, &c.widgets.system.memory_format),
        move |c, i| c.widgets.system.memory_format = formats[i]));
    p.add(&g);

    let g = group("Launcher button", None);
    g.add(&entry(ctx, "Icon name", |c| c.widgets.launcher_button.icon.clone(), |c, v| c.widgets.launcher_button.icon = v));
    p.add(&g);

    let g = group(
        "Updates",
        Some(
            "The updates widget counts waiting package updates: checkupdates (pacman-contrib) on Arch, \
             dnf, apt or zypper elsewhere, the AUR through paru or yay, and Flatpak. It only checks while \
             a bar shows it, and never installs anything itself: \"Update all\" opens your terminal.",
        ),
    );
    g.add(&spin(ctx, "Check every", "Minutes", (15.0, 1440.0, 15.0), 0, |c| c.updates.interval_minutes as f64,
        |c, v| c.updates.interval_minutes = v as u32));
    g.add(&switch(ctx, "AUR", "Through paru or yay, when one is installed", |c| c.updates.aur, |c, v| c.updates.aur = v));
    g.add(&switch(ctx, "Flatpak", "", |c| c.updates.flatpak, |c, v| c.updates.flatpak = v));
    g.add(&switch(ctx, "Notify", "When more updates are waiting than at the last check", |c| c.updates.notify,
        |c, v| c.updates.notify = v));
    g.add(&switch(ctx, "Hide when up to date", "", |c| c.updates.hide_when_current, |c, v| c.updates.hide_when_current = v));
    g.add(&entry(ctx, "\"Update all\" runs (empty: paru -Syu, sudo pacman -Syu, sudo dnf upgrade, …)",
        |c| c.updates.command.clone(), |c, v| c.updates.command = v));
    g.add(&list_entry(ctx, "Never count (package names, comma-separated)", |c| c.updates.ignore.clone(),
        |c, v| c.updates.ignore = v));
    p.add(&g);
    p
}

pub fn launcher(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let g = group("Look", None);
    let views = [LauncherView::List, LauncherView::Grid];
    g.add(&combo(ctx, "View", "", &["List", "Grid"], move |c| index_of(&views, &c.launcher.view), move |c, i| {
        c.launcher.view = views[i]
    }));
    let sizes: Vec<LauncherSize> = LauncherSize::ALL.iter().map(|(s, _)| *s).collect();
    let size_labels: Vec<&str> = LauncherSize::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Size",
        "",
        &size_labels,
        {
            let sizes = sizes.clone();
            move |c| index_of(&sizes, &c.launcher.size)
        },
        move |c, i| c.launcher.size = sizes[i],
    ));
    let positions: Vec<LauncherPosition> = LauncherPosition::ALL.iter().map(|(p, _)| *p).collect();
    let pos_labels: Vec<&str> = LauncherPosition::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Position",
        "Used by the launcher keybind (SUPER + space)",
        &pos_labels,
        {
            let positions = positions.clone();
            move |c| index_of(&positions, &c.launcher.position)
        },
        move |c, i| c.launcher.position = positions[i],
    ));
    g.add(&switch(
        ctx,
        "Open from trigger button",
        "Bar and dock launcher buttons open from their edge; off always uses Position above",
        |c| c.launcher.open_from_trigger,
        |c, v| c.launcher.open_from_trigger = v,
    ));
    g.add(&spin(ctx, "Icon size (list)", "Pixels", (16.0, 96.0, 2.0), 0, |c| c.launcher.icon_size as f64, |c, v| {
        c.launcher.icon_size = v as u32
    }));
    g.add(&spin(ctx, "Icon size (grid)", "Pixels", (24.0, 128.0, 2.0), 0, |c| c.launcher.grid_icon_size as f64,
        |c, v| c.launcher.grid_icon_size = v as u32));
    g.add(&spin(ctx, "Grid columns", "", (2.0, 10.0, 1.0), 0, |c| c.launcher.grid_columns as f64, |c, v| {
        c.launcher.grid_columns = v as u32
    }));
    g.add(&switch(ctx, "Show descriptions", "List view", |c| c.launcher.show_descriptions, |c, v| {
        c.launcher.show_descriptions = v
    }));
    g.add(&spin(ctx, "Background opacity", "", (0.0, 1.0, 0.05), 2, |c| c.launcher.opacity as f64, |c, v| {
        c.launcher.opacity = v as f32
    }));
    g.add(&switch(ctx, "Border", "", |c| c.launcher.border, |c, v| c.launcher.border = v));
    g.add(&switch(ctx, "Show key hints", "", |c| c.launcher.show_footer, |c, v| c.launcher.show_footer = v));
    p.add(&g);

    let g = group("Behaviour", None);
    let sorts = [LauncherSort::Usage, LauncherSort::Alphabetical];
    g.add(&combo(ctx, "Sort apps", "", &["Most used first", "Alphabetically"], move |c| index_of(&sorts, &c.launcher.sort),
        move |c, i| c.launcher.sort = sorts[i]));
    g.add(&switch(ctx, "Remember launches", "Used for sorting and ranking", |c| c.launcher.history, |c, v| {
        c.launcher.history = v
    }));
    g.add(&switch(ctx, "Keep the last search", "", |c| c.launcher.remember_query, |c, v| c.launcher.remember_query = v));
    g.add(&switch(
        ctx,
        "Inline calculator",
        "Type math like 2+2 or = sqrt(144) to evaluate and copy",
        |c| c.launcher.calculator,
        |c, v| c.launcher.calculator = v,
    ));
    g.add(&switch(
        ctx,
        "Quick commands and actions",
        "> command runs a shell command; ? searches CLS actions",
        |c| c.launcher.commands,
        |c, v| c.launcher.commands = v,
    ));
    g.add(&switch(ctx, "Free memory when closed", "Runs as its own process that exits on close: ~0.1 s slower to open, ~30 MB lighter afterwards", |c| c.launcher.unload_on_close,
        |c, v| c.launcher.unload_on_close = v));
    g.add(&entry(ctx, "Launch prefix (e.g. uwsm app --)", |c| c.launcher.launch_prefix.clone(), |c, v| {
        c.launcher.launch_prefix = v
    }));
    g.add(&entry(ctx, "Terminal for terminal apps (empty = auto)", |c| c.launcher.terminal.clone(), |c, v| {
        c.launcher.terminal = v
    }));
    let ctx2 = ctx.clone();
    g.add(&button_row("Launch history", "Forget how often apps were launched", "Clear", move || {
        let path = cls_config::state_dir().join("launcher-history.toml");
        match std::fs::remove_file(&path) {
            Ok(()) => ctx2.toast("History cleared (takes effect when the shell restarts)"),
            Err(_) => ctx2.toast("No history to clear"),
        }
    }));
    p.add(&g);
    p
}

pub fn clipboard(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let g = group(
        "Clipboard history",
        Some(
            "SUPER + V shows what you copied; Enter puts it back on the clipboard. Copies a password manager \
             marks as secret are never kept.",
        ),
    );
    g.add(&switch(ctx, "Keep a clipboard history", "Off: nothing is remembered and the shell does not watch the clipboard",
        |c| c.clipboard.enabled, |c, v| c.clipboard.enabled = v));
    g.add(&spin(ctx, "Entries", "Pinned entries come on top of these", (5.0, 1000.0, 5.0), 0,
        |c| c.clipboard.max_entries as f64, |c, v| c.clipboard.max_entries = v as u32));
    g.add(&spin(ctx, "Largest copy kept", "KiB; bigger copies are skipped", (16.0, 65536.0, 256.0), 0,
        |c| c.clipboard.max_entry_kb as f64, |c, v| c.clipboard.max_entry_kb = v as u32));
    g.add(&switch(ctx, "Images", "Keep copied images too", |c| c.clipboard.images, |c, v| c.clipboard.images = v));
    g.add(&switch(ctx, "Keep after restarts",
        "Saved in ~/.local/state/cls/clipboard, readable only by you. Pinned entries are always kept",
        |c| c.clipboard.persist, |c, v| c.clipboard.persist = v));
    g.add(&switch(ctx, "Keep the clipboard when an app closes",
        "Normally what you copied disappears with the app you copied it from",
        |c| c.clipboard.keep_on_close, |c, v| c.clipboard.keep_on_close = v));
    g.add(&button_row("Forget the history", "Pinned entries stay", "Forget", || {
        let program = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("cls"))).filter(|p| p.exists());
        let program = program.unwrap_or_else(|| "cls".into());
        if let Ok(mut child) = std::process::Command::new(program).args(["ipc", "clipboard", "clear"]).spawn() {
            std::thread::spawn(move || child.wait());
        }
    }));
    p.add(&g);

    let g = group("Look", None);
    g.add(&spin(ctx, "Width", "Pixels", (300.0, 1600.0, 10.0), 0, |c| c.clipboard.width as f64,
        |c, v| c.clipboard.width = v as u32));
    g.add(&spin(ctx, "Height", "Pixels", (200.0, 1600.0, 10.0), 0, |c| c.clipboard.height as f64,
        |c, v| c.clipboard.height = v as u32));
    p.add(&g);
    p
}

pub fn notepad(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let g = group(
        "Notepad",
        Some(
            "SUPER + SHIFT + N opens scratch notes in tabs, kept as you type, and text files you open \
             in it. Notes live in ~/.local/state/cls/notepad, readable only by you.",
        ),
    );
    g.add(&switch(ctx, "Notepad", "Off: the keybind and the bar button do nothing", |c| c.notepad.enabled,
        |c, v| c.notepad.enabled = v));
    let modes: Vec<&str> = NotepadMode::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&combo(ctx, "Opens as", "A panel sliding in from the side, or a window you can move and tile", &modes,
        |c| NotepadMode::ALL.iter().position(|(m, _)| *m == c.notepad.mode).unwrap_or(0),
        |c, i| c.notepad.mode = NotepadMode::ALL[i].0));
    g.add(&combo(ctx, "Side", "Where the panel comes from", &["Left", "Right"],
        |c| usize::from(c.notepad.edge == NotepadEdge::Right),
        |c, i| c.notepad.edge = if i == 0 { NotepadEdge::Left } else { NotepadEdge::Right }));
    g.add(&spin(ctx, "Width", "Pixels; also the window's starting width", (280.0, 2000.0, 10.0), 0,
        |c| c.notepad.width as f64, |c, v| c.notepad.width = v as u32));
    p.add(&g);

    let g = group("Text", None);
    g.add(&switch(ctx, "Monospace font", "Off: the shell's font", |c| c.notepad.monospace,
        |c, v| c.notepad.monospace = v));
    g.add(&spin(ctx, "Text size", "Points; 0 uses the shell's font size", (0.0, 48.0, 1.0), 0,
        |c| c.notepad.font_size as f64, |c, v| c.notepad.font_size = v as f32));
    g.add(&switch(ctx, "Wrap long lines", "", |c| c.notepad.wrap, |c, v| c.notepad.wrap = v));
    g.add(&switch(ctx, "Save files as you type",
        "Files opened in the notepad are written shortly after each change, like notes are. \
         Off: Ctrl+S saves them, and unsaved changes are kept until you do",
        |c| c.notepad.autosave_files, |c, v| c.notepad.autosave_files = v));
    p.add(&g);

    let g = group("Moving from DMS", None);
    g.add(&button_row("Import notes from DMS",
        "Copies the tabs of DankMaterialShell's notepad here; DMS keeps its own. Running it again only adds what is new",
        "Import", || {
        let program = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("cls"))).filter(|p| p.exists());
        let program = program.unwrap_or_else(|| "cls".into());
        if let Ok(mut child) = std::process::Command::new(program).args(["ipc", "notepad", "import-dms"]).spawn() {
            std::thread::spawn(move || child.wait());
        }
    }));
    p.add(&g);
    p
}

pub fn dash(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let g = group(
        "Dash",
        Some(
            "SUPER + Y opens a popup with your wallpapers and the media player. Ctrl+Tab or Alt+1/2 \
             switches pages; on the wallpaper page arrows move, Enter sets it, typing searches; on the \
             media page Space plays or pauses and the arrows seek.",
        ),
    );
    g.add(&switch(ctx, "Dash", "Off: the keybind does nothing", |c| c.dash.enabled, |c, v| c.dash.enabled = v));
    g.add(&combo(ctx, "Opens on", "Keybinds can open a given page: cls ipc dash media", &["Wallpapers", "Media"],
        |c| usize::from(c.dash.tab == DashTab::Media),
        |c, i| c.dash.tab = if i == 0 { DashTab::Wallpapers } else { DashTab::Media }));
    g.add(&spin(ctx, "Width", "Pixels; never wider than the screen", (480.0, 3000.0, 10.0), 0,
        |c| c.dash.width as f64, |c, v| c.dash.width = v as u32));
    g.add(&spin(ctx, "Height", "Pixels", (360.0, 2000.0, 10.0), 0,
        |c| c.dash.height as f64, |c, v| c.dash.height = v as u32));
    g.add(&spin(ctx, "Wallpapers per row", "", (1.0, 8.0, 1.0), 0,
        |c| c.dash.columns as f64, |c, v| c.dash.columns = v as u32));
    p.add(&g);
    p
}

pub fn switcher(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let g = group(
        "Keys",
        Some(
            "Hold the modifier and press Tab to go through your windows, most recent first; let go \
             to switch. Shift+Tab and the arrow keys move too, Escape cancels, a click picks.",
        ),
    );
    g.add(&switch(ctx, "Alt-Tab switcher", "Bind the keys in cls.lua", |c| c.switcher.enabled, |c, v| {
        c.switcher.enabled = v
    }));
    g.add(&combo(
        ctx,
        "Modifier",
        "Hold it while pressing Tab",
        &["Alt", "Super", "Ctrl"],
        |c| {
            let m = switcher_modifier(&c.switcher.modifier).map(|m| m.0).unwrap_or("ALT");
            SWITCHER_MODIFIERS.iter().position(|(name, _)| *name == m).unwrap_or(0)
        },
        |c, i| c.switcher.modifier = SWITCHER_MODIFIERS[i].0.to_owned(),
    ));
    g.add(&entry(ctx, "Same-app key (code:49 = the key above Tab)", |c| c.switcher.same_app_key.clone(), |c, v| {
        c.switcher.same_app_key = v
    }));
    p.add(&g);

    let g = group("Windows", None);
    let scopes = [WindowScope::All, WindowScope::Monitor, WindowScope::Workspace];
    g.add(&combo(
        ctx,
        "Show windows from",
        "",
        &["Every monitor and workspace", "This monitor", "This workspace"],
        move |c| index_of(&scopes, &c.switcher.scope),
        move |c, i| c.switcher.scope = scopes[i],
    ));
    g.add(&switch(ctx, "One entry per app", "Its most recent window", |c| c.switcher.group_by_app, |c, v| {
        c.switcher.group_by_app = v
    }));
    g.add(&switch(
        ctx,
        "Leave fullscreen to reach a window",
        "When the picked window is tiled and another window on its workspace is fullscreen",
        |c| c.switcher.leave_fullscreen,
        |c, v| c.switcher.leave_fullscreen = v,
    ));
    g.add(&spin(
        ctx,
        "Quick-tap time",
        "Milliseconds. A shorter tap switches to the previous window without showing the list",
        (0.0, 1000.0, 10.0),
        0,
        |c| c.switcher.show_delay_ms as f64,
        |c, v| c.switcher.show_delay_ms = v as u32,
    ));
    p.add(&g);

    let g = group("Look", None);
    let views = [LauncherView::List, LauncherView::Grid];
    g.add(&combo(ctx, "View", "", &["List", "Grid"], move |c| index_of(&views, &c.switcher.view), move |c, i| {
        c.switcher.view = views[i]
    }));
    g.add(&spin(ctx, "Icon size", "Pixels", (16.0, 128.0, 2.0), 0, |c| c.switcher.icon_size as f64, |c, v| {
        c.switcher.icon_size = v as u32
    }));
    g.add(&switch(ctx, "Show workspaces", "Which workspace and monitor each window is on", |c| c.switcher.show_workspace,
        |c, v| c.switcher.show_workspace = v));
    g.add(&spin(ctx, "Background opacity", "", (0.0, 1.0, 0.05), 2, |c| c.switcher.opacity as f64, |c, v| {
        c.switcher.opacity = v as f32
    }));
    g.add(&switch(ctx, "Border", "", |c| c.switcher.border, |c, v| c.switcher.border = v));
    p.add(&g);
    p
}

pub fn performance(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let g = group(
        "Rendering",
        Some("Bars redraw rarely, so software rendering (Cairo) uses the least memory. Changes need a shell restart."),
    );
    let renderers = [Renderer::Cairo, Renderer::Gl, Renderer::Vulkan, Renderer::Auto];
    g.add(&combo(ctx, "Renderer", "", &["Cairo (lightest)", "OpenGL", "Vulkan", "GTK default"],
        move |c| index_of(&renderers, &c.performance.renderer), move |c, i| c.performance.renderer = renderers[i]));
    let ctx2 = ctx.clone();
    g.add(&button_row("Restart the shell", "Applies the renderer", "Restart", move || {
        let cls = sibling("cls");
        let cmd = format!("{cls} ipc quit; sleep 0.5; setsid -f {cls} run >/dev/null 2>&1");
        match std::process::Command::new("sh").arg("-c").arg(cmd).spawn() {
            Ok(_) => ctx2.toast("Restarting the shell…"),
            Err(e) => ctx2.toast(&format!("Could not restart: {e}")),
        }
    }));
    p.add(&g);
    p
}

pub fn about(ctx: &Ctx) -> adw::PreferencesPage {
    let p = page();
    let g = group("CLS — Coasting Larp Shell", Some(
        "A Hyprland shell that tries to feel like DankMaterialShell on a fraction of the memory. \
         Mostly written by a machine while a human pointed at things.",
    ));
    g.add(&adw::ActionRow::builder().title("Version").subtitle(env!("CARGO_PKG_VERSION")).build());
    g.add(&adw::ActionRow::builder().title("Config").subtitle(cls_config::config_path().display().to_string()).build());
    g.add(&adw::ActionRow::builder().title("Extra CSS").subtitle(cls_config::user_css_path().display().to_string()).build());
    g.add(&button_row("Setup wizard", "Re-run the guided setup anytime (same as `cls setup`)", "Run setup…", move || {
        let bin = sibling("cls-settings");
        let _ = std::process::Command::new("sh").args(["-c", &format!("{bin} --setup >/dev/null 2>&1 &")]).spawn();
    }));
    let window = ctx.window();
    g.add(&button_row("Config folder", "Open it in your file manager", "Open", move || {
        let launcher = gtk::FileLauncher::new(Some(&gtk4::gio::File::for_path(cls_config::config_dir())));
        launcher.launch(Some(&window), gtk4::gio::Cancellable::NONE, |_| {});
    }));
    p.add(&g);
    p
}

/// Path of a CLS binary installed next to this one, else its bare name (PATH lookup).
pub fn sibling(name: &str) -> String {
    let exe = std::env::current_exe().ok().map(|p| {
        if p.exists() {
            p
        } else {
            p.to_str()
                .and_then(|s| s.strip_suffix(" (deleted)"))
                .map(std::path::PathBuf::from)
                .unwrap_or(p)
        }
    });
    exe.and_then(|p| p.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .map(|p| cls_hypr::lua::shell_quote(&p.to_string_lossy()))
        .unwrap_or_else(|| name.to_owned())
}
