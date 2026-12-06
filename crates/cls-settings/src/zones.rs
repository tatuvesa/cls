use std::collections::BTreeSet;

use adw::prelude::*;
use cls_config::{ZONE_ACTIONS, ZoneLayout};

use crate::{Ctx, keybinds, rows::*};

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let general = group(
        "Window zones",
        Some(
            "Only windows you snap become floating. Other windows keep tiling. In the picker, click a zone or press its number. Esc cancels and Backspace returns a snapped window to tiling.",
        ),
    );
    general.add(&switch(
        ctx,
        "Enable window zones",
        "No shortcuts are assigned automatically",
        |c| c.zones.enabled,
        |c, v| c.zones.enabled = v,
    ));
    let layouts = ZoneLayout::ALL;
    let mut labels = layouts.map(|(_, name)| name).to_vec();
    general.add(&combo(
        ctx,
        "Default layout",
        "Zones are numbered left to right, starting with the top row",
        &labels,
        |c| {
            layouts
                .iter()
                .position(|(l, _)| *l == c.zones.layout)
                .unwrap_or_default()
        },
        move |c, i| c.zones.layout = layouts[i].0,
    ));
    general.add(&spin(
        ctx,
        "Gap",
        "Logical pixels between zones and around the edges, inside reserved bars and docks",
        (0.0, 128.0, 1.0),
        0,
        |c| f64::from(c.zones.gap),
        |c, v| c.zones.gap = v as u16,
    ));
    page.add(&general);

    let mut names: BTreeSet<_> = ctx.get(|c| c.zones.monitors.keys().cloned().collect());
    names.extend(cls_hypr::monitors().unwrap_or_default().into_iter().map(|m| m.name));
    if !names.is_empty() {
        let outputs = group("Layout by monitor", None);
        labels.insert(0, "Use default layout");
        for name in names {
            let output = name.clone();
            outputs.add(&combo(
                ctx,
                &name,
                "",
                &labels,
                |c| {
                    layouts
                        .iter()
                        .position(|(l, _)| Some(l) == c.zones.monitors.get(&name))
                        .map_or(0, |i| i + 1)
                },
                move |c, i| {
                    if i == 0 {
                        c.zones.monitors.remove(&output);
                    } else {
                        c.zones.monitors.insert(output.clone(), layouts[i - 1].0);
                    }
                },
            ));
        }
        page.add(&outputs);
    }

    let keys = group(
        "Zone shortcuts",
        Some(
            "Type or record only the shortcuts you want. Clear a field to remove its shortcut. Apply after changing shortcuts or enabling or disabling zones. You can also run cls ipc zones pick.",
        ),
    );
    for (action, label) in ZONE_ACTIONS {
        let row = adw::EntryRow::builder()
            .title(label)
            .text(ctx.get(|c| c.zones.keys.get(action).cloned().unwrap_or_default()))
            .build();
        row.add_suffix(&keybinds::record_button(&row));
        let ctx = ctx.clone();
        row.connect_changed(move |r| {
            let text = r.text();
            ctx.edit(|c| {
                if text.trim().is_empty() {
                    c.zones.keys.remove(action);
                } else {
                    c.zones.keys.insert(action.to_owned(), text.trim().to_owned());
                }
            });
        });
        keys.add(&row);
    }
    let ctx = ctx.clone();
    keys.add(&button_row(
        "Apply to Hyprland",
        "Writes cls.lua and reloads Hyprland",
        "Apply",
        move || keybinds::apply(&ctx),
    ));
    page.add(&keys);
    page
}
