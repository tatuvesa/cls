//! Power page: power profiles, battery alerts and idle sleep/lock timers.

use adw::prelude::*;
use cls_config::{POWER_MENU_ACTIONS, SuspendAction};

use crate::Ctx;
use crate::pages::sibling;
use crate::rows::{combo, default_of, entry, group, index_of, spin, switch, switch_row};

const PROFILES: [(&str, &str); 4] = [
    ("", "Leave unchanged"),
    ("power-saver", "Power saver"),
    ("balanced", "Balanced"),
    ("performance", "Performance"),
];

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let g = group("Power profiles", Some("Requires power-profiles-daemon (or tuned-ppd)."));
    let live = adw::ComboRow::builder()
        .title("Active profile now")
        .model(&gtk4::StringList::new(&["Power saver", "Balanced", "Performance"]))
        .selected(1)
        .build();
    live.connect_selected_notify(|r| {
        let prof = match r.selected() {
            0 => "power-saver",
            2 => "performance",
            _ => "balanced",
        };
        let cls = sibling("cls");
        let cmd = format!("{cls} ipc power-profile {prof}");
        let _ = std::process::Command::new("sh").arg("-c").arg(cmd).spawn();
    });
    g.add(&live);

    let prof_labels: Vec<&str> = PROFILES.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Profile on AC",
        "Applied automatically when plugged in",
        &prof_labels,
        |c| PROFILES.iter().position(|(k, _)| *k == c.power.ac_profile).unwrap_or(0),
        |c, i| c.power.ac_profile = PROFILES[i].0.to_owned(),
    ));
    g.add(&combo(
        ctx,
        "Profile on battery",
        "Applied automatically when unplugged",
        &prof_labels,
        |c| PROFILES.iter().position(|(k, _)| *k == c.power.battery_profile).unwrap_or(0),
        |c, i| c.power.battery_profile = PROFILES[i].0.to_owned(),
    ));
    p.add(&g);

    let g = group("Battery alerts", None);
    g.add(&switch(ctx, "Notify on low battery", "", |c| c.power.battery_low_notify, |c, v| c.power.battery_low_notify = v));
    g.add(&spin(ctx, "Low battery", "Percent", (1.0, 99.0, 1.0), 0,
        |c| f64::from(c.power.battery_low_percent), |c, v| c.power.battery_low_percent = v as u32));
    g.add(&spin(ctx, "Critical battery", "Percent", (1.0, 99.0, 1.0), 0,
        |c| f64::from(c.power.battery_critical_percent), |c, v| c.power.battery_critical_percent = v as u32));
    p.add(&g);

    let g = group("Auto-lock", Some("Optional automatic screen locking after inactivity (off by default)."));
    g.add(&switch(
        ctx,
        "Auto-lock when idle",
        "Automatically lock the screen after the AC or battery timeout below",
        |c| c.power.auto_lock,
        |c, v| c.power.auto_lock = v,
    ));
    g.add(&spin(ctx, "Lock after (AC)", "Minutes (0 = never)", (0.0, 240.0, 1.0), 0,
        |c| f64::from(c.power.ac_lock_mins), |c, v| c.power.ac_lock_mins = v as u32));
    g.add(&spin(ctx, "Lock after (Battery)", "Minutes (0 = never)", (0.0, 240.0, 1.0), 0,
        |c| f64::from(c.power.battery_lock_mins), |c, v| c.power.battery_lock_mins = v as u32));
    p.add(&g);

    let g = group("Idle and sleep (AC)", Some("Minutes of inactivity; 0 disables a timer. Screen dimming and OLED blackout live under Settings → Displays."));
    g.add(&spin(ctx, "Turn displays off (DPMS)", "Minutes (0 = never)", (0.0, 240.0, 1.0), 0,
        |c| f64::from(c.power.ac_dpms_mins), |c, v| c.power.ac_dpms_mins = v as u32));
    g.add(&spin(ctx, "Suspend", "Minutes (0 = never)", (0.0, 240.0, 1.0), 0,
        |c| f64::from(c.power.ac_suspend_mins), |c, v| c.power.ac_suspend_mins = v as u32));
    p.add(&g);

    let g = group("Idle and sleep (Battery)", Some("Minutes of inactivity; 0 disables a timer."));
    g.add(&spin(ctx, "Turn displays off (DPMS)", "Minutes (0 = never)", (0.0, 240.0, 1.0), 0,
        |c| f64::from(c.power.battery_dpms_mins), |c, v| c.power.battery_dpms_mins = v as u32));
    g.add(&spin(ctx, "Suspend", "Minutes (0 = never)", (0.0, 240.0, 1.0), 0,
        |c| f64::from(c.power.battery_suspend_mins), |c, v| c.power.battery_suspend_mins = v as u32));
    p.add(&g);

    let g = group("Lock and suspend", None);
    g.add(&entry(ctx, "Lock command", |c| c.power.lock_command.clone(), |c, v| c.power.lock_command = v));
    let actions: Vec<SuspendAction> = SuspendAction::ALL.iter().map(|(a, _)| *a).collect();
    let action_labels: Vec<&str> = SuspendAction::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Sleep action",
        "",
        &action_labels,
        {
            let actions = actions.clone();
            move |c| index_of(&actions, &c.power.suspend_action)
        },
        move |c, i| c.power.suspend_action = actions[i],
    ));
    g.add(&switch(ctx, "Lock before suspend", "", |c| c.power.lock_before_suspend, |c, v| c.power.lock_before_suspend = v));
    p.add(&g);

    let g = group("Power menu", Some("Standalone session menu (SUPER + X)."));
    g.add(&combo(
        ctx,
        "Layout",
        "",
        &["Grid", "List"],
        |c| usize::from(!c.power_menu.grid_layout),
        |c, i| c.power_menu.grid_layout = i == 0,
    ));
    g.add(&switch(
        ctx,
        "Confirm destructive actions",
        "Require a second click or Enter press before logout, suspend, reboot or power off",
        |c| c.power_menu.confirm,
        |c, v| c.power_menu.confirm = v,
    ));
    g.add(&switch(
        ctx,
        "Power transition animations",
        "Play smooth waterdrop ripple and blur-out transitions before shutdown, restart, BIOS reboot, logout, suspend and lock",
        |c| c.power_menu.animations,
        |c, v| c.power_menu.animations = v,
    ));
    {
        const PREVIEW_KINDS: [(&str, &str); 7] = [
            ("poweroff", "Shutting down"),
            ("reboot", "Restarting"),
            ("reboot-uefi", "Restarting to BIOS"),
            ("logout", "Logging out"),
            ("suspend", "Suspending"),
            ("hibernate", "Hibernating"),
            ("lock", "Locking"),
        ];
        let preview_labels: Vec<&str> = PREVIEW_KINDS.iter().map(|(_, l)| *l).collect();
        let preview_row = adw::ComboRow::builder()
            .title("Preview transition")
            .subtitle("Safely previews the animation without executing the power action")
            .model(&gtk4::StringList::new(&preview_labels))
            .selected(0)
            .build();
        let play_btn = gtk4::Button::builder()
            .label("Preview")
            .valign(gtk4::Align::Center)
            .build();
        let row_ref = preview_row.downgrade();
        play_btn.connect_clicked(move |_| {
            let idx = row_ref.upgrade().map_or(0, |r| r.selected() as usize);
            let kind = PREVIEW_KINDS.get(idx).map_or("poweroff", |(k, _)| *k);
            let cls = sibling("cls");
            let cmd = format!("{cls} ipc power-menu preview {kind}");
            let _ = std::process::Command::new("sh").arg("-c").arg(cmd).spawn();
        });
        preview_row.add_suffix(&play_btn);
        g.add(&preview_row);
    }
    let pm_ids: Vec<&'static str> = POWER_MENU_ACTIONS.iter().map(|(id, _, _)| *id).collect();
    let pm_labels: Vec<&'static str> = POWER_MENU_ACTIONS.iter().map(|(_, lbl, _)| *lbl).collect();
    g.add(&combo(
        ctx,
        "Default selection",
        "",
        &pm_labels,
        {
            let pm_ids = pm_ids.clone();
            move |c| pm_ids.iter().position(|id| *id == c.power_menu.default_action).unwrap_or(0)
        },
        move |c, i| c.power_menu.default_action = pm_ids[i].to_owned(),
    ));
    for (id, label, _) in POWER_MENU_ACTIONS {
        let shown = |c: &cls_config::Config| c.power_menu.actions.iter().any(|a| a == id);
        let ctx = ctx.clone();
        let row = switch_row(&format!("Show {label}"), "", ctx.get(shown), default_of(shown), move |on| {
            ctx.edit(|c| {
                if on {
                    if !c.power_menu.actions.iter().any(|a| a == id) {
                        c.power_menu.actions.push(id.to_owned());
                    }
                } else {
                    c.power_menu.actions.retain(|a| a != id);
                }
            });
        });
        g.add(&row);
    }
    p.add(&g);
    p
}
