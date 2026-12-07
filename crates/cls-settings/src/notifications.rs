//! Notifications: the daemon, popups, timeouts, Do Not Disturb and the history.

use std::collections::HashMap;

use adw::prelude::*;
use cls_config::{NotificationRule, PopupPosition};
use gtk4 as gtk;
use gtk4::{gio, glib};

use crate::Ctx;
use crate::rows::{button_row, combo, group, spin, switch};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let g = group(
        "Notification daemon",
        Some(
            "CLS shows the notifications apps send. If another notification daemon (mako, dunst, \
             DMS) is running, CLS waits and takes over when it exits.",
        ),
    );
    g.add(&switch(ctx, "Show notifications", "Be the desktop's notification daemon", |c| c.notifications.enabled, |c, v| {
        c.notifications.enabled = v
    }));
    let server = adw::ActionRow::builder().title("Shown by").subtitle("Checking…").build();
    server_name(&server);
    g.add(&server);
    g.add(&button_row("Try it", "Send a notification with an action button", "Send", send_test));
    p.add(&g);

    let g = group("Popups", Some("Popups pause while the pointer is on them. Click one to open its app, middle-click to dismiss."));
    let positions: Vec<&str> = PopupPosition::ALL.iter().map(|(_, name)| *name).collect();
    g.add(&combo(
        ctx,
        "Position",
        "The history panel opens in the same corner",
        &positions,
        |c| PopupPosition::ALL.iter().position(|(p, _)| *p == c.notifications.position).unwrap_or(0),
        |c, i| c.notifications.position = PopupPosition::ALL[i].0,
    ));
    g.add(&monitor_row(ctx));
    g.add(&spin(ctx, "Width", "Pixels", (200.0, 1000.0, 10.0), 0, |c| c.notifications.width as f64, |c, v| {
        c.notifications.width = v as u32
    }));
    g.add(&spin(ctx, "Popups at once", "Older ones wait in the history", (1.0, 10.0, 1.0), 0, |c| {
        c.notifications.max_popups as f64
    }, |c, v| c.notifications.max_popups = v as u32));
    g.add(&switch(ctx, "Show over fullscreen windows", "Games and videos included", |c| c.notifications.over_fullscreen, |c, v| {
        c.notifications.over_fullscreen = v
    }));
    g.add(&switch(ctx, "Hide message text", "Popups show only the title; the history shows everything", |c| {
        c.notifications.privacy
    }, |c, v| c.notifications.privacy = v));
    g.add(&switch(ctx, "Click opens the app", "Runs the notification's default action and focuses the app", |c| {
        c.notifications.click_runs_action
    }, |c, v| c.notifications.click_runs_action = v));
    g.add(&switch(ctx, "Merge repeats", "The same message again only restarts its popup's timer", |c| {
        c.notifications.suppress_duplicates
    }, |c, v| c.notifications.suppress_duplicates = v));
    g.add(&switch(ctx, "Countdown bar", "A thin line showing how long a popup stays", |c| c.notifications.timeout_bar, |c, v| {
        c.notifications.timeout_bar = v
    }));
    g.add(&spin(ctx, "Background opacity", "Lower shows more blur", (0.0, 1.0, 0.05), 2, |c| c.notifications.opacity as f64, |c, v| {
        c.notifications.opacity = v as f32
    }));
    g.add(&switch(ctx, "Border", "", |c| c.notifications.border, |c, v| c.notifications.border = v));
    p.add(&g);

    let g = group("How long popups stay", Some("Seconds. 0 keeps a popup until you dismiss it."));
    let seconds = |ms: u32| f64::from(ms) / 1000.0;
    let millis = |s: f64| (s * 1000.0).round() as u32;
    g.add(&spin(ctx, "Low urgency", "", (0.0, 120.0, 0.5), 1, move |c| seconds(c.notifications.timeout_low), move |c, v| {
        c.notifications.timeout_low = millis(v)
    }));
    g.add(&spin(ctx, "Normal", "", (0.0, 120.0, 0.5), 1, move |c| seconds(c.notifications.timeout_normal), move |c, v| {
        c.notifications.timeout_normal = millis(v)
    }));
    g.add(&spin(ctx, "Critical", "", (0.0, 120.0, 0.5), 1, move |c| seconds(c.notifications.timeout_critical), move |c, v| {
        c.notifications.timeout_critical = millis(v)
    }));
    g.add(&switch(ctx, "Ignore app timeouts", "Use these even when an app asks for its own", |c| {
        c.notifications.ignore_app_timeout
    }, |c, v| c.notifications.ignore_app_timeout = v));
    p.add(&g);

    let g = group(
        "Do Not Disturb",
        Some(
            "Right-click the bell, use the switch in the history panel, or bind “Turn Do Not Disturb on \
             or off” under Keybinds. Notifications still arrive in the history.",
        ),
    );
    g.add(&switch(ctx, "Critical notifications still pop up", "Low battery and the like", |c| {
        c.notifications.dnd_allow_critical
    }, |c, v| c.notifications.dnd_allow_critical = v));
    p.add(&g);

    let g = group("History", Some("Click the bell (or press Super+N) to see notifications you missed."));
    g.add(&switch(ctx, "Keep notifications", "Popups that time out wait in the history", |c| c.notifications.history, |c, v| {
        c.notifications.history = v
    }));
    g.add(&spin(ctx, "Keep at most", "The oldest go first", (1.0, 500.0, 1.0), 0, |c| c.notifications.history_max as f64, |c, v| {
        c.notifications.history_max = v as u32
    }));
    g.add(&spin(ctx, "Forget after", "Days; 0 keeps them", (0.0, 365.0, 1.0), 0, |c| c.notifications.history_days as f64, |c, v| {
        c.notifications.history_days = v as u32
    }));
    p.add(&g);

    p.add(&rules_group(ctx));
    p
}

fn rules_group(ctx: &Ctx) -> adw::PreferencesGroup {
    let g = group(
        "Per-app rules",
        Some("Mute popups, omit from history, allow through Do Not Disturb, or override urgency. You can also right-click any notification card."),
    );
    let add_btn = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add rule")
        .css_classes(["flat"])
        .build();
    {
        let ctx = ctx.clone();
        add_btn.connect_clicked(move |_| {
            ctx.edit(|c| {
                c.notifications.rules.push(NotificationRule {
                    app: "*".into(),
                    ..NotificationRule::default()
                });
            });
            ctx.reload_ui();
        });
    }
    g.set_header_suffix(Some(&add_btn));

    let rules = ctx.get(|c| c.notifications.rules.clone());
    if rules.is_empty() {
        g.add(&adw::ActionRow::builder()
            .title("No per-app rules yet")
            .subtitle("Click + above or right-click a notification popup to add one")
            .build());
        return g;
    }

    for (i, rule) in rules.into_iter().enumerate() {
        let title = if rule.app.trim().is_empty() { "(any app)".to_owned() } else { rule.app.clone() };
        let mut flags = Vec::new();
        if rule.mute {
            flags.push("mute");
        }
        if rule.hide_from_history {
            flags.push("no history");
        }
        if rule.allow_in_dnd {
            flags.push("allow in DND");
        }
        if !rule.urgency.is_empty() {
            flags.push(match rule.urgency.as_str() {
                "low" => "urgency: low",
                "normal" => "urgency: normal",
                "critical" => "urgency: critical",
                _ => "urgency",
            });
        }
        let exp = adw::ExpanderRow::builder()
            .title(&title)
            .subtitle(if flags.is_empty() { "No action".into() } else { flags.join(" · ") })
            .build();

        let app_row = adw::EntryRow::builder().title("App or desktop-entry glob (*, ?)").text(&rule.app).build();
        {
            let ctx = ctx.clone();
            app_row.connect_changed(move |r| {
                let v = r.text().to_string();
                ctx.edit(|c| {
                    if let Some(item) = c.notifications.rules.get_mut(i) {
                        item.app = v;
                    }
                });
            });
        }
        exp.add_row(&app_row);

        let sum_row = adw::EntryRow::builder().title("Summary filter (optional glob or text)").text(&rule.summary).build();
        {
            let ctx = ctx.clone();
            sum_row.connect_changed(move |r| {
                let v = r.text().to_string();
                ctx.edit(|c| {
                    if let Some(item) = c.notifications.rules.get_mut(i) {
                        item.summary = v;
                    }
                });
            });
        }
        exp.add_row(&sum_row);

        let mute_row = adw::SwitchRow::builder().title("Mute popups").active(rule.mute).build();
        {
            let ctx = ctx.clone();
            mute_row.connect_active_notify(move |r| {
                let v = r.is_active();
                ctx.edit(|c| {
                    if let Some(item) = c.notifications.rules.get_mut(i) {
                        item.mute = v;
                    }
                });
            });
        }
        exp.add_row(&mute_row);

        let hist_row = adw::SwitchRow::builder().title("Hide from history").active(rule.hide_from_history).build();
        {
            let ctx = ctx.clone();
            hist_row.connect_active_notify(move |r| {
                let v = r.is_active();
                ctx.edit(|c| {
                    if let Some(item) = c.notifications.rules.get_mut(i) {
                        item.hide_from_history = v;
                    }
                });
            });
        }
        exp.add_row(&hist_row);

        let dnd_row = adw::SwitchRow::builder().title("Allow during Do Not Disturb").active(rule.allow_in_dnd).build();
        {
            let ctx = ctx.clone();
            dnd_row.connect_active_notify(move |r| {
                let v = r.is_active();
                ctx.edit(|c| {
                    if let Some(item) = c.notifications.rules.get_mut(i) {
                        item.allow_in_dnd = v;
                    }
                });
            });
        }
        exp.add_row(&dnd_row);

        const URGENCIES: [&str; 4] = ["", "low", "normal", "critical"];
        let urg_idx = URGENCIES.iter().position(|u| *u == rule.urgency.as_str()).unwrap_or(0) as u32;
        let urg_row = adw::ComboRow::builder()
            .title("Urgency override")
            .model(&gtk::StringList::new(&["App default", "Low", "Normal", "Critical"]))
            .selected(urg_idx)
            .build();
        {
            let ctx = ctx.clone();
            urg_row.connect_selected_notify(move |r| {
                if let Some(&u) = URGENCIES.get(r.selected() as usize) {
                    ctx.edit(|c| {
                        if let Some(item) = c.notifications.rules.get_mut(i) {
                            item.urgency = u.to_owned();
                        }
                    });
                }
            });
        }
        exp.add_row(&urg_row);

        let del = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Remove rule")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        {
            let ctx = ctx.clone();
            del.connect_clicked(move |_| {
                ctx.edit(|c| {
                    if i < c.notifications.rules.len() {
                        c.notifications.rules.remove(i);
                    }
                });
                ctx.reload_ui();
            });
        }
        exp.add_suffix(&del);
        g.add(&exp);
    }
    g
}

/// "Focused monitor" or one of the connected outputs (plus the configured one if it is
/// not connected now).
fn monitor_row(ctx: &Ctx) -> adw::ComboRow {
    let mut names: Vec<String> =
        cls_hypr::monitors_all().map(|ms| ms.into_iter().map(|m| m.name).collect()).unwrap_or_default();
    let current = ctx.get(|c| c.notifications.monitor.clone());
    if !current.is_empty() && !names.contains(&current) {
        names.push(current);
    }
    let mut options = vec!["Focused monitor".to_owned()];
    options.extend(names.iter().cloned());
    let labels: Vec<&str> = options.iter().map(String::as_str).collect();
    let (get_names, set_names) = (names.clone(), names);
    combo(
        ctx,
        "Monitor",
        "",
        &labels,
        move |c| get_names.iter().position(|n| *n == c.notifications.monitor).map_or(0, |i| i + 1),
        move |c, i| c.notifications.monitor = if i == 0 { String::new() } else { set_names[i - 1].clone() },
    )
}

/// Which program shows notifications right now.
fn server_name(row: &adw::ActionRow) {
    let row = row.downgrade();
    gio::bus_get(gio::BusType::Session, gio::Cancellable::NONE, move |conn| {
        let Ok(conn) = conn else { return };
        conn.call(
            Some(NAME),
            PATH,
            NAME,
            "GetServerInformation",
            None,
            Some(glib::VariantTy::new("(ssss)").expect("valid type")),
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
            gio::Cancellable::NONE,
            move |reply| {
                let Some(row) = row.upgrade() else { return };
                let text = match reply.ok().and_then(|v| v.get::<(String, String, String, String)>()) {
                    Some((name, ..)) if name == "CLS" => "CLS".to_owned(),
                    Some((name, ..)) => format!("{name} — CLS takes over when it exits"),
                    None => "Nothing (is the shell running?)".to_owned(),
                };
                row.set_subtitle(&text);
            },
        );
    });
}

fn send_test() {
    gio::bus_get(gio::BusType::Session, gio::Cancellable::NONE, |conn| {
        let Ok(conn) = conn else { return };
        let actions = vec!["default".to_owned(), "Open".to_owned(), "ok".to_owned(), "Looks good".to_owned()];
        let args = (
            "CLS",
            0u32,
            "preferences-system-notifications-symbolic",
            "Notifications work",
            "Messages can use <b>bold</b>, <i>italic</i> and <a href=\"https://github.com/tatuvesa/cls\">links</a>.",
            actions,
            HashMap::<String, glib::Variant>::new(),
            -1i32,
        )
            .to_variant();
        conn.call(
            Some(NAME),
            PATH,
            NAME,
            "Notify",
            Some(&args),
            Some(glib::VariantTy::new("(u)").expect("valid type")),
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
            |reply| {
                if let Err(e) = reply {
                    eprintln!("cls-settings: test notification failed: {e}");
                }
            },
        );
    });
}
