//! Workspace Overview settings page (`SUPER + Tab`).

use adw::prelude::*;
use cls_config::OverviewPreviewMode;
use gtk4 as gtk;

use crate::Ctx;
use crate::pages::sibling;
use crate::rows::{combo, group, index_of, spin, switch};

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    // ---- Preview mode & quick test ----
    let g = group(
        "Workspace overview",
        Some("Opened with SUPER + Tab (customizable in Keybinds). Drag windows between workspace tiles to move them."),
    );
    g.add(&switch(
        ctx,
        "Enable overview",
        "Allow opening the workspace overview overlay",
        |c| c.overview.enabled,
        |c, v| c.overview.enabled = v,
    ));

    let modes = [
        OverviewPreviewMode::Live,
        OverviewPreviewMode::Simplified,
        OverviewPreviewMode::Icons,
    ];
    g.add(&combo(
        ctx,
        "Window preview mode",
        "Live captures real window thumbnails; Simplified and Icons use zero screencopy for lighter systems",
        &[
            "Live window previews",
            "Simplified window layout (lightweight)",
            "App icons only (lightest)",
        ],
        move |c| index_of(&modes, &c.overview.preview_mode),
        move |c, i| c.overview.preview_mode = modes[i],
    ));

    g.add(&spin(
        ctx,
        "Live preview refresh rate",
        "Frames per second while open (0 = snapshot on open, 1–15 = live video/terminal updates)",
        (0.0, 15.0, 1.0),
        0,
        |c| f64::from(c.overview.live_fps),
        |c, v| c.overview.live_fps = v as u32,
    ));

    let preview_row = adw::ActionRow::builder()
        .title("Test overview")
        .subtitle("Open the overview right now to preview your size and style settings")
        .activatable(true)
        .build();
    let preview_btn = gtk::Button::builder()
        .label("Open overview")
        .valign(gtk::Align::Center)
        .build();
    let launch = || {
        let cls = sibling("cls");
        let _ = std::process::Command::new(cls).args(["ipc", "overview", "toggle"]).spawn();
    };
    preview_btn.connect_clicked(move |_| launch());
    preview_row.connect_activated(move |_| launch());
    preview_row.add_suffix(&preview_btn);
    g.add(&preview_row);
    p.add(&g);

    // ---- Size and layout ----
    let g = group("Size and layout", Some("Adjust how big the centered overview appears on screen."));
    g.add(&spin(
        ctx,
        "Overview width",
        "Fraction of monitor width (0.45 = compact, 0.95 = nearly full screen)",
        (0.45, 0.95, 0.02),
        2,
        |c| f64::from(c.overview.scale),
        |c, v| c.overview.scale = v as f32,
    ));
    g.add(&spin(
        ctx,
        "Columns per row",
        "Number of workspace tiles shown side by side",
        (2.0, 6.0, 1.0),
        0,
        |c| f64::from(c.overview.columns),
        |c, v| c.overview.columns = v as u32,
    ));
    g.add(&switch(
        ctx,
        "Show empty workspaces",
        "Include open empty workspace slots ready to click or drag windows into",
        |c| c.overview.show_empty_workspaces,
        |c, v| c.overview.show_empty_workspaces = v,
    ));
    g.add(&switch(
        ctx,
        "Include all monitors",
        "Show workspaces from every connected monitor instead of only the focused monitor",
        |c| c.overview.all_monitors,
        |c, v| c.overview.all_monitors = v,
    ));
    p.add(&g);

    // ---- Appearance and behaviour ----
    let g = group("Appearance and behaviour", None);
    g.add(&switch(
        ctx,
        "Show wallpaper in tiles",
        "Draw your wallpaper behind window previews inside each workspace card",
        |c| c.overview.show_wallpaper,
        |c, v| c.overview.show_wallpaper = v,
    ));
    g.add(&switch(
        ctx,
        "Show window titles",
        "Overlay each window's app icon and title bar on its preview",
        |c| c.overview.show_window_titles,
        |c, v| c.overview.show_window_titles = v,
    ));
    g.add(&switch(
        ctx,
        "Close on selection",
        "Dismiss the overview automatically after clicking a window or workspace",
        |c| c.overview.close_on_select,
        |c, v| c.overview.close_on_select = v,
    ));
    g.add(&spin(
        ctx,
        "Background opacity",
        "Translucency of the overview panel (Hyprland blurs behind it)",
        (0.2, 1.0, 0.02),
        2,
        |c| f64::from(c.overview.opacity),
        |c, v| c.overview.opacity = v as f32,
    ));
    g.add(&switch(
        ctx,
        "Show border",
        "Draw a subtle theme outline around the overview panel",
        |c| c.overview.border,
        |c, v| c.overview.border = v,
    ));
    p.add(&g);

    p
}
