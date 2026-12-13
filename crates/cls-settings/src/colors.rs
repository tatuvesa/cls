//! Settings → Colors: complete custom colour control for the base palette, bar, dock,
//! every bar widget, every popup/panel/overlay, Hyprland borders, and the lockscreen.
//!
//! Any override set here always takes precedence over both Matugen and presets while
//! leaving untouched elements synced to Matugen / your theme automatically.

use adw::prelude::*;
use cls_config::{Config, CustomColors, ThemeColors};

use crate::Ctx;
use crate::rows::{button_row, color, group, optional_color, switch};

/// Resolve the live base palette (respecting cached Matugen colours when enabled) so
/// "Auto (following theme)" swatches display the real current colour.
fn live_slot(c: &Config, slot: fn(&ThemeColors) -> &str, fallback: fn(&Config) -> &str) -> String {
    if c.matugen.enabled
        && let Some(cached) = ThemeColors::load_cached()
    {
        return slot(&cached).to_owned();
    }
    fallback(c).to_owned()
}

fn live_surface(c: &Config) -> String {
    live_slot(c, |m| &m.surface, |c| &c.theme.surface)
}
fn live_fg(c: &Config) -> String {
    live_slot(c, |m| &m.on_surface, |c| &c.theme.on_surface)
}
fn live_muted(c: &Config) -> String {
    live_slot(c, |m| &m.muted, |c| &c.theme.muted)
}
fn live_primary(c: &Config) -> String {
    live_slot(c, |m| &m.primary, |c| &c.theme.primary)
}
fn live_on_primary(c: &Config) -> String {
    live_slot(c, |m| &m.on_primary, |c| &c.theme.on_primary)
}
fn live_urgent(c: &Config) -> String {
    live_slot(c, |m| &m.urgent, |c| &c.theme.urgent)
}
fn live_outline(c: &Config) -> String {
    live_slot(c, |m| &m.outline, |c| &c.theme.outline)
}

fn expander(title: &str, subtitle: &str, expanded: bool) -> adw::ExpanderRow {
    adw::ExpanderRow::builder()
        .title(title)
        .subtitle(subtitle)
        .expanded(expanded)
        .build()
}

macro_rules! opt_row {
    ($ctx:expr, $title:expr, $fb:expr, $field:ident) => {
        optional_color(
            $ctx,
            $title,
            $fb,
            |c| c.theme.colors.$field.clone(),
            |c, v| c.theme.colors.$field = v,
        )
    };
}

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    // ---- 1. Source & Global Reset ----
    let top = group(
        "Colour overrides",
        Some("Customise any bar, widget, panel or border independently. Leave a slot on Auto to keep following Matugen or your base palette. Opacity, blur and Low power / Gaming opaque mode still apply automatically."),
    );
    top.add(&switch(
        ctx,
        "Use Matugen wallpaper colours as base",
        "Auto slots follow the active wallpaper palette; custom overrides below always win",
        |c| c.matugen.enabled,
        |c, v| c.matugen.enabled = v,
    ));
    {
        let ctx2 = ctx.clone();
        top.add(&button_row(
            "Reset all custom overrides",
            "Return every bar, widget, panel and border colour back to Auto",
            "Reset all",
            move || {
                ctx2.edit(|c| c.theme.colors = CustomColors::default());
                ctx2.toast("All custom colour overrides cleared");
                ctx2.reload_ui();
            },
        ));
    }
    p.add(&top);

    // ---- 2. Base Palette ----
    let base = group(
        "Base palette",
        Some("Used for all Auto slots when Matugen is off."),
    );
    let base_exp = expander("Base theme colours", "Surface, text, muted text, accent, urgent and outline", false);
    base_exp.add_row(&color(ctx, "Surface (background)", |c| c.theme.surface.clone(), |c, v| c.theme.surface = v));
    base_exp.add_row(&color(ctx, "Text", |c| c.theme.on_surface.clone(), |c, v| c.theme.on_surface = v));
    base_exp.add_row(&color(ctx, "Muted text", |c| c.theme.muted.clone(), |c, v| c.theme.muted = v));
    base_exp.add_row(&color(ctx, "Accent (primary)", |c| c.theme.primary.clone(), |c, v| c.theme.primary = v));
    base_exp.add_row(&color(ctx, "Text on accent", |c| c.theme.on_primary.clone(), |c, v| c.theme.on_primary = v));
    base_exp.add_row(&color(ctx, "Urgent", |c| c.theme.urgent.clone(), |c, v| c.theme.urgent = v));
    base_exp.add_row(&color(ctx, "Outline", |c| c.theme.outline.clone(), |c, v| c.theme.outline = v));
    base.add(&base_exp);
    p.add(&base);

    // ---- 3. Bar & Dock ----
    let chrome = group(
        "Bar and dock",
        Some("Tip: set Bar background to #000000 for a frosted black bar with blur that blends into OLED black in Low power mode."),
    );
    chrome.add(&opt_row!(ctx, "Bar background", live_surface, bar_bg));
    chrome.add(&opt_row!(ctx, "Bar text and icons", live_fg, bar_fg));
    chrome.add(&opt_row!(ctx, "Bar border", live_outline, bar_border));
    chrome.add(&opt_row!(ctx, "Bar widget pill background", live_surface, bar_pill_bg));
    chrome.add(&opt_row!(ctx, "Bar separator", live_outline, separator));
    chrome.add(&opt_row!(ctx, "Dock background", live_surface, dock_bg));
    chrome.add(&opt_row!(ctx, "Dock border", live_outline, dock_border));
    chrome.add(&opt_row!(ctx, "Dock active indicator", live_primary, dock_indicator));
    p.add(&chrome);

    // ---- 4. Bar Widgets ----
    let widgets = group(
        "Bar widgets",
        Some("Override text, icon and background colours for individual bar widgets."),
    );

    let ws_exp = expander("Workspaces", "Active pill, occupied, empty and urgent colours", false);
    ws_exp.add_row(&opt_row!(ctx, "Active workspace accent", live_primary, workspaces_active_bg));
    ws_exp.add_row(&opt_row!(ctx, "Active workspace text", live_on_primary, workspaces_active_fg));
    ws_exp.add_row(&opt_row!(ctx, "Occupied workspace text", live_fg, workspaces_occupied_fg));
    ws_exp.add_row(&opt_row!(ctx, "Empty workspace text", live_muted, workspaces_empty_fg));
    ws_exp.add_row(&opt_row!(ctx, "Urgent workspace highlight", live_urgent, workspaces_urgent_bg));
    widgets.add(&ws_exp);

    let clock_exp = expander("Clock and window title", "Clock and focused window title colours", false);
    clock_exp.add_row(&opt_row!(ctx, "Clock text", live_fg, clock_fg));
    clock_exp.add_row(&opt_row!(ctx, "Clock background", live_surface, clock_bg));
    clock_exp.add_row(&opt_row!(ctx, "Window title text", live_fg, window_title_fg));
    clock_exp.add_row(&opt_row!(ctx, "Window title background", live_surface, window_title_bg));
    widgets.add(&clock_exp);

    let sys_exp = expander("System monitors (CPU, RAM, VRAM)", "Individual colours for CPU, RAM and VRAM widgets", false);
    sys_exp.add_row(&opt_row!(ctx, "CPU text", live_fg, cpu_fg));
    sys_exp.add_row(&opt_row!(ctx, "CPU background", live_surface, cpu_bg));
    sys_exp.add_row(&opt_row!(ctx, "RAM text", live_fg, memory_fg));
    sys_exp.add_row(&opt_row!(ctx, "RAM background", live_surface, memory_bg));
    sys_exp.add_row(&opt_row!(ctx, "VRAM text", live_fg, vram_fg));
    sys_exp.add_row(&opt_row!(ctx, "VRAM background", live_surface, vram_bg));
    widgets.add(&sys_exp);

    let bat_exp = expander("Battery", "Normal, charging and low battery colours", false);
    bat_exp.add_row(&opt_row!(ctx, "Battery text and icon", live_fg, battery_fg));
    bat_exp.add_row(&opt_row!(ctx, "Battery background", live_surface, battery_bg));
    bat_exp.add_row(&opt_row!(ctx, "Charging highlight", live_primary, battery_charging));
    bat_exp.add_row(&opt_row!(ctx, "Low battery highlight", live_urgent, battery_low));
    widgets.add(&bat_exp);

    let conn_exp = expander("Network, Bluetooth, Audio and Media", "Connectivity and media bar widgets", false);
    conn_exp.add_row(&opt_row!(ctx, "Network text and icon", live_fg, network_fg));
    conn_exp.add_row(&opt_row!(ctx, "Network background", live_surface, network_bg));
    conn_exp.add_row(&opt_row!(ctx, "Bluetooth text and icon", live_fg, bluetooth_fg));
    conn_exp.add_row(&opt_row!(ctx, "Bluetooth background", live_surface, bluetooth_bg));
    conn_exp.add_row(&opt_row!(ctx, "Audio text and icon", live_fg, audio_fg));
    conn_exp.add_row(&opt_row!(ctx, "Audio background", live_surface, audio_bg));
    conn_exp.add_row(&opt_row!(ctx, "Media text and icon", live_fg, media_fg));
    conn_exp.add_row(&opt_row!(ctx, "Media background", live_surface, media_bg));
    widgets.add(&conn_exp);

    let btns_exp = expander("Buttons, updates and tray", "Launcher, Control Center, Bell, Clipboard, Notepad, Updates and Tray", false);
    btns_exp.add_row(&opt_row!(ctx, "Launcher button icon", live_fg, launcher_btn_fg));
    btns_exp.add_row(&opt_row!(ctx, "Launcher button background", live_surface, launcher_btn_bg));
    btns_exp.add_row(&opt_row!(ctx, "Control Center button icon", live_fg, control_center_btn_fg));
    btns_exp.add_row(&opt_row!(ctx, "Control Center button background", live_surface, control_center_btn_bg));
    btns_exp.add_row(&opt_row!(ctx, "Notifications bell icon", live_fg, notifications_bell_fg));
    btns_exp.add_row(&opt_row!(ctx, "Notifications bell background", live_surface, notifications_bell_bg));
    btns_exp.add_row(&opt_row!(ctx, "Clipboard button icon", live_fg, clipboard_btn_fg));
    btns_exp.add_row(&opt_row!(ctx, "Clipboard button background", live_surface, clipboard_btn_bg));
    btns_exp.add_row(&opt_row!(ctx, "Notepad button icon", live_fg, notepad_btn_fg));
    btns_exp.add_row(&opt_row!(ctx, "Notepad button background", live_surface, notepad_btn_bg));
    btns_exp.add_row(&opt_row!(ctx, "Updates text and icon", live_fg, updates_fg));
    btns_exp.add_row(&opt_row!(ctx, "Updates background", live_surface, updates_bg));
    btns_exp.add_row(&opt_row!(ctx, "System tray background", live_surface, tray_bg));
    widgets.add(&btns_exp);
    p.add(&widgets);

    // ---- 5. Panels, Popups & Overlays ----
    let panels = group(
        "Panels, popups and overlays",
        Some("Each surface keeps its configured opacity and blur, and becomes opaque in Low power and Gaming modes."),
    );

    let fly_exp = expander("Widget flyouts and Control Center", "Bar widget popouts and Control Center", false);
    fly_exp.add_row(&opt_row!(ctx, "Flyout background", live_surface, flyout_bg));
    fly_exp.add_row(&opt_row!(ctx, "Flyout text", live_fg, flyout_fg));
    fly_exp.add_row(&opt_row!(ctx, "Flyout border", live_outline, flyout_border));
    fly_exp.add_row(&opt_row!(ctx, "Control Center background", live_surface, control_center_bg));
    fly_exp.add_row(&opt_row!(ctx, "Control Center text", live_fg, control_center_fg));
    fly_exp.add_row(&opt_row!(ctx, "Control Center accent", live_primary, control_center_accent));
    panels.add(&fly_exp);

    let ov_exp = expander("Launcher, Overview and Alt-Tab", "App launcher, workspace overview and window switcher", false);
    ov_exp.add_row(&opt_row!(ctx, "Launcher background", live_surface, launcher_bg));
    ov_exp.add_row(&opt_row!(ctx, "Launcher text", live_fg, launcher_fg));
    ov_exp.add_row(&opt_row!(ctx, "Launcher accent", live_primary, launcher_accent));
    ov_exp.add_row(&opt_row!(ctx, "Overview background", live_surface, overview_bg));
    ov_exp.add_row(&opt_row!(ctx, "Overview text", live_fg, overview_fg));
    ov_exp.add_row(&opt_row!(ctx, "Overview accent", live_primary, overview_accent));
    ov_exp.add_row(&opt_row!(ctx, "Alt-Tab background", live_surface, switcher_bg));
    ov_exp.add_row(&opt_row!(ctx, "Alt-Tab text", live_fg, switcher_fg));
    ov_exp.add_row(&opt_row!(ctx, "Alt-Tab accent", live_primary, switcher_accent));
    panels.add(&ov_exp);

    let alert_exp = expander("OSD and Notifications", "On-screen display pills, notification popups and center", false);
    alert_exp.add_row(&opt_row!(ctx, "OSD background", live_surface, osd_bg));
    alert_exp.add_row(&opt_row!(ctx, "OSD text", live_fg, osd_fg));
    alert_exp.add_row(&opt_row!(ctx, "OSD accent", live_primary, osd_accent));
    alert_exp.add_row(&opt_row!(ctx, "Notification background", live_surface, notification_bg));
    alert_exp.add_row(&opt_row!(ctx, "Notification text", live_fg, notification_fg));
    alert_exp.add_row(&opt_row!(ctx, "Critical notification border", live_urgent, notification_urgent));
    panels.add(&alert_exp);

    let util_exp = expander("Power menu, Process monitor, Clipboard, Notepad and Dash", "Utility overlays and tools", false);
    util_exp.add_row(&opt_row!(ctx, "Power menu background", live_surface, power_menu_bg));
    util_exp.add_row(&opt_row!(ctx, "Power menu text", live_fg, power_menu_fg));
    util_exp.add_row(&opt_row!(ctx, "Process monitor background", live_surface, process_monitor_bg));
    util_exp.add_row(&opt_row!(ctx, "Process monitor text", live_fg, process_monitor_fg));
    util_exp.add_row(&opt_row!(ctx, "Clipboard background", live_surface, clipboard_bg));
    util_exp.add_row(&opt_row!(ctx, "Clipboard text", live_fg, clipboard_fg));
    util_exp.add_row(&opt_row!(ctx, "Notepad background", live_surface, notepad_bg));
    util_exp.add_row(&opt_row!(ctx, "Notepad text", live_fg, notepad_fg));
    util_exp.add_row(&opt_row!(ctx, "Dash background", live_surface, dash_bg));
    util_exp.add_row(&opt_row!(ctx, "Dash text", live_fg, dash_fg));
    panels.add(&util_exp);
    p.add(&panels);

    // ---- 6. Hyprland Borders & Lockscreen ----
    let sys = group(
        "Window borders and lockscreen",
        Some("Hyprland borders update live; run Sync to greeter in Appearance after changing lockscreen colours."),
    );
    sys.add(&opt_row!(ctx, "Hyprland active window border", live_primary, hypr_active_border));
    sys.add(&opt_row!(ctx, "Hyprland inactive window border", live_outline, hypr_inactive_border));
    sys.add(&opt_row!(ctx, "Lockscreen card background", live_surface, greeter_bg));
    sys.add(&opt_row!(ctx, "Lockscreen text", live_fg, greeter_fg));
    sys.add(&opt_row!(ctx, "Lockscreen accent", live_primary, greeter_accent));
    p.add(&sys);

    p
}
