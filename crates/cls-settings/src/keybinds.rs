//! Keybinds page and Hyprland page. Both end up in `~/.config/cls/hypr/cls.lua`, which the
//! user's hyprland.lua loads; CLS itself never touches the Hyprland config.

use adw::prelude::*;
use cls_config::{HyprLayout, KEYBIND_ACTIONS, Keybind, default_keybinds};
use cls_hypr::lua::LOADER;
use gtk4 as gtk;
use gtk4::{gdk, glib};

use crate::Ctx;
use crate::pages::sibling;
use crate::rows::{add_entry_reset, button_row, combo, entry, group, index_of, keys_ok, reset_button, spin, switch};

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let g = group(
        "Keybinds",
        Some(
            "Hyprland key syntax, e.g. SUPER + SHIFT + comma. The keyboard button records a combination \
             (keys Hyprland already uses may never reach this window, so type those). \
             Changes reach Hyprland as soon as the keys are complete.",
        ),
    );
    let count = ctx.get(|c| c.keybinds.len());
    for i in 0..count {
        g.add(&bind_row(ctx, i));
    }
    if count == 0 {
        g.add(&adw::ActionRow::builder().title("No keybinds").build());
    }
    p.add(&g);

    let g = group("Add a keybind", None);
    let mut labels: Vec<&str> = KEYBIND_ACTIONS.iter().map(|(_, d)| *d).collect();
    labels.push("Run a command");
    let action = adw::ComboRow::builder().title("Action").model(&gtk::StringList::new(&labels)).build();
    let keys = adw::EntryRow::builder().title("Keys, e.g. SUPER + SHIFT + W").build();
    keys.add_suffix(&record_button(&keys));
    let command = adw::EntryRow::builder().title("Command to run").visible(false).build();
    {
        let command = command.clone();
        action.connect_selected_notify(move |a| command.set_visible(a.selected() as usize == KEYBIND_ACTIONS.len()));
    }
    g.add(&action);
    g.add(&keys);
    g.add(&command);
    let ctx2 = ctx.clone();
    g.add(&button_row("Add", "", "Add keybind", move || {
        let k = keys.text().trim().to_owned();
        if k.is_empty() {
            ctx2.toast("Enter or record the keys first");
            return;
        }
        let a = match KEYBIND_ACTIONS.get(action.selected() as usize) {
            Some((id, _)) => (*id).to_owned(),
            None => {
                let cmd = command.text().trim().to_owned();
                if cmd.is_empty() {
                    ctx2.toast("Enter the command to run");
                    return;
                }
                format!("exec:{cmd}")
            }
        };
        ctx2.edit(|c| c.keybinds.push(Keybind { keys: k, action: a, enabled: true }));
        ctx2.reload_ui();
    }));
    p.add(&g);

    let g = group("Window zones", Some("Zone shortcuts are optional and have no defaults."));
    let open = gtk::Button::with_label("Configure zones and shortcuts");
    let page = p.downgrade();
    open.connect_clicked(move |_| {
        if let Some(stack) = page.upgrade().and_then(|p| p.parent()).and_downcast::<gtk::Stack>() {
            stack.set_visible_child_name("zones");
        }
    });
    g.add(&open);
    p.add(&g);

    let g = group("", None);
    let ctx2 = ctx.clone();
    g.add(&button_row("Reset all keybinds", "Back to the CLS defaults, removing binds you added", "Reset", move || {
        ctx2.edit(|c| c.keybinds = default_keybinds());
        ctx2.reload_ui();
    }));
    p.add(&g);
    p
}

fn action_label(action: &str) -> String {
    if let Some(cmd) = action.strip_prefix("exec:") {
        return format!("Run: {}", cmd.trim());
    }
    KEYBIND_ACTIONS
        .iter()
        .find(|(id, _)| *id == action)
        .map(|(_, d)| (*d).to_owned())
        .unwrap_or_else(|| format!("Unknown action “{action}”"))
}

fn bind_row(ctx: &Ctx, i: usize) -> adw::EntryRow {
    let bind = ctx.get(|c| c.keybinds[i].clone());
    // The bind CLS ships for this action, if any; custom commands have none.
    let default = default_keybinds().into_iter().find(|b| b.action == bind.action);
    let row = adw::EntryRow::builder().title(action_label(&bind.action)).text(&bind.keys).build();
    row.add_suffix(&record_button(&row));
    let enabled = gtk::Switch::builder().active(bind.enabled).valign(gtk::Align::Center).tooltip_text("Enabled").build();
    row.add_suffix(&enabled);

    let reset = default.as_ref().map(|d| {
        let reset = reset_button(&format!("{}{}", d.keys, if d.enabled { "" } else { ", off" }));
        add_entry_reset(&row, &reset);
        let (row, enabled, keys, on) = (row.downgrade(), enabled.downgrade(), d.keys.clone(), d.enabled);
        reset.connect_clicked(move |_| {
            if let (Some(row), Some(enabled)) = (row.upgrade(), enabled.upgrade()) {
                row.set_text(&keys);
                enabled.set_active(on);
            }
        });
        reset
    });
    let update_reset = {
        let (reset, row, enabled) = (reset.clone(), row.downgrade(), enabled.downgrade());
        let default = default.clone();
        move || {
            if let (Some(reset), Some(d), Some(row), Some(enabled)) = (&reset, &default, row.upgrade(), enabled.upgrade()) {
                reset.set_visible(row.text().trim() != d.keys || enabled.is_active() != d.enabled);
            }
        }
    };
    update_reset();
    {
        let ctx = ctx.clone();
        let update_reset = update_reset.clone();
        // Only keys Hyprland accepts are saved, so half-typed keys never reach cls.lua.
        row.connect_changed(move |r| {
            update_reset();
            let v = r.text().trim().to_owned();
            if !v.is_empty() && !keys_ok(&v) {
                r.add_css_class("error");
                r.set_tooltip_text(Some("Hyprland doesn't know this key combination, so it isn't saved"));
                return;
            }
            r.remove_css_class("error");
            r.set_tooltip_text(None);
            ctx.edit(|c| {
                if let Some(b) = c.keybinds.get_mut(i) {
                    b.keys = v
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        enabled.connect_active_notify(move |s| {
            update_reset();
            let v = s.is_active();
            ctx.edit(|c| {
                if let Some(b) = c.keybinds.get_mut(i) {
                    b.enabled = v
                }
            });
        });
    }

    let delete = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text("Remove")
        .build();
    delete.add_css_class("flat");
    let ctx = ctx.clone();
    delete.connect_clicked(move |_| {
        ctx.edit(|c| {
            if i < c.keybinds.len() {
                c.keybinds.remove(i);
            }
        });
        ctx.reload_ui();
    });
    row.add_suffix(&delete);
    row
}

/// A button that records the next key combination into `target`.
pub(crate) fn record_button(target: &adw::EntryRow) -> gtk::MenuButton {
    let label = gtk::Label::builder()
        .label("Press a key combination…\nEsc cancels")
        .justify(gtk::Justification::Center)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    let popover = gtk::Popover::builder().child(&label).build();
    let button = gtk::MenuButton::builder()
        .icon_name("input-keyboard-symbolic")
        .tooltip_text("Record keys")
        .valign(gtk::Align::Center)
        .popover(&popover)
        .build();
    button.add_css_class("flat");

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = target.downgrade();
    let pop = popover.downgrade();
    keys.connect_key_pressed(move |_, keyval, code, state| {
        let (Some(target), Some(pop)) = (target.upgrade(), pop.upgrade()) else {
            return glib::Propagation::Stop;
        };
        let mods = state
            & (gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK);
        if keyval == gdk::Key::Escape && mods.is_empty() {
            pop.popdown();
        } else if let Some(combo) = combo_string(keyval, code, mods) {
            target.set_text(&combo);
            pop.popdown();
        }
        glib::Propagation::Stop
    });
    popover.add_controller(keys);
    button
}

/// `SUPER + SHIFT + comma` from a key press, or `None` for a bare modifier press.
fn combo_string(keyval: gdk::Key, code: u32, state: gdk::ModifierType) -> Option<String> {
    const MODIFIER_KEYS: [gdk::Key; 12] = [
        gdk::Key::Shift_L,
        gdk::Key::Shift_R,
        gdk::Key::Control_L,
        gdk::Key::Control_R,
        gdk::Key::Alt_L,
        gdk::Key::Alt_R,
        gdk::Key::Super_L,
        gdk::Key::Super_R,
        gdk::Key::Meta_L,
        gdk::Key::Meta_R,
        gdk::Key::ISO_Level3_Shift,
        gdk::Key::Caps_Lock,
    ];
    if MODIFIER_KEYS.contains(&keyval) {
        return None;
    }
    // Hyprland matches the unshifted key (comma, not less), so look up level 0 of the key.
    let base = gdk::Display::default()
        .and_then(|d| d.map_keycode(code))
        .and_then(|keys| keys.into_iter().find(|(k, _)| k.group() == 0 && k.level() == 0).map(|(_, key)| key))
        .unwrap_or_else(|| keyval.to_lower());
    let name = base.name()?;
    let mut parts = Vec::new();
    for (mask, name) in [
        (gdk::ModifierType::SUPER_MASK, "SUPER"),
        (gdk::ModifierType::CONTROL_MASK, "CTRL"),
        (gdk::ModifierType::ALT_MASK, "ALT"),
        (gdk::ModifierType::SHIFT_MASK, "SHIFT"),
    ] {
        if state.contains(mask) {
            parts.push(name.to_owned());
        }
    }
    parts.push(name.to_string());
    Some(parts.join(" + "))
}

/// Whether the running Hyprland has loaded cls.lua (it sets the global `cls`).
fn hyprland_has_cls() -> Option<bool> {
    let reply = cls_hypr::request("repl return _G.cls ~= nil").ok()?;
    Some(reply.trim() == "true")
}

pub fn hyprland_page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let g = group(
        "Connect CLS to Hyprland",
        Some(
            "CLS never edits your Hyprland config. The shell keeps ~/.config/cls/hypr/cls.lua (blur, workspace \
             rules, keybinds, window look) up to date and reloads Hyprland whenever you change something here; \
             you add the lines below to ~/.config/hypr/hyprland.lua once. If cls.lua is missing, Hyprland shows \
             a notification instead of failing.",
        ),
    );
    let code = gtk::Label::builder()
        .label(LOADER.trim_end())
        .selectable(true)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    code.add_css_class("monospace");
    let frame = gtk::Frame::builder().child(&code).build();
    frame.add_css_class("view");
    g.add(&frame);
    p.add(&g);

    // A separate group, so the rows come after the code (a group puts plain widgets below
    // its rows).
    let g = group("", None);
    let window = ctx.window();
    let ctx2 = ctx.clone();
    g.add(&button_row("Copy these lines", "Paste them at the end of hyprland.lua", "Copy", move || {
        window.clipboard().set_text(LOADER);
        ctx2.toast("Copied");
    }));
    let status = match hyprland_has_cls() {
        Some(true) => "Yes, the running Hyprland has loaded cls.lua",
        Some(false) => "No, the running Hyprland has not loaded cls.lua",
        None => "Hyprland is not reachable",
    };
    g.add(&adw::ActionRow::builder().title("Loaded").subtitle(status).build());
    p.add(&g);

    let g = group("Blur", Some("Hyprland blurs behind bars, the launcher and popups (needs decoration blur enabled)."));
    g.add(&switch(ctx, "Blur behind CLS", "", |c| c.hyprland.blur, |c, v| c.hyprland.blur = v));
    g.add(&spin(
        ctx,
        "Ignore alpha",
        "Pixels more transparent than this are not blurred (keeps corners clean)",
        (0.0, 1.0, 0.05),
        2,
        |c| c.hyprland.ignore_alpha as f64,
        |c, v| c.hyprland.ignore_alpha = v as f32,
    ));
    p.add(&g);

    let g = group(
        "Workspace keys",
        Some("MOD + 1…9 shows workspace N of the focused monitor; MOD + SHIFT + 1…9 moves the window there."),
    );
    g.add(&switch(ctx, "Generate workspace keybinds", "Turn off if you bind workspaces yourself", |c| {
        c.hyprland.workspace_binds
    }, |c, v| c.hyprland.workspace_binds = v));
    g.add(&entry(ctx, "Modifier", |c| c.hyprland.modifier.clone(), |c, v| c.hyprland.modifier = v));
    g.add(&switch(
        ctx,
        "Take over keys bound elsewhere",
        "Removes other binds on the same keys (e.g. DMS's) when cls.lua loads after them",
        |c| c.hyprland.replace_binds,
        |c, v| c.hyprland.replace_binds = v,
    ));
    p.add(&g);

    let g = group(
        "Window look and layout",
        Some("Opt-in Hyprland window gaps, rounding, borders, blur, opacity and layout written to cls.lua."),
    );
    g.add(&switch(ctx, "Manage window look with CLS", "Off by default so your hyprland.lua stays in charge",
        |c| c.hyprland.manage_look, |c, v| c.hyprland.manage_look = v));
    g.add(&spin(ctx, "Inner gaps", "Pixels between windows", (0.0, 64.0, 1.0), 0,
        |c| f64::from(c.hyprland.gaps_in), |c, v| c.hyprland.gaps_in = v as u32));
    g.add(&spin(ctx, "Outer gaps", "Pixels around screen edges", (0.0, 128.0, 1.0), 0,
        |c| f64::from(c.hyprland.gaps_out), |c, v| c.hyprland.gaps_out = v as u32));
    g.add(&spin(ctx, "Window rounding", "Pixels", (0.0, 48.0, 1.0), 0,
        |c| f64::from(c.hyprland.rounding), |c, v| c.hyprland.rounding = v as u32));
    g.add(&spin(ctx, "Border size", "Pixels", (0.0, 16.0, 1.0), 0,
        |c| f64::from(c.hyprland.border_size), |c, v| c.hyprland.border_size = v as u32));
    g.add(&spin(
        ctx,
        "Window background opacity",
        "Makes app backgrounds translucent (GTK, Ghostty, Kitty, Foot) with blur, keeping text crisp",
        (0.20, 1.0, 0.05),
        2,
        |c| f64::from(c.hyprland.window_opacity),
        |c, v| c.hyprland.window_opacity = v as f32,
    ));
    g.add(&switch(
        ctx,
        "Fade text and content with opacity",
        "Use Hyprland whole-window opacity (affects text and media inside all apps)",
        |c| c.hyprland.affect_text_opacity,
        |c, v| c.hyprland.affect_text_opacity = v,
    ));
    g.add(&spin(ctx, "Active whole-window opacity", "Only used when fading text and content is on", (0.10, 1.0, 0.05), 2,
        |c| f64::from(c.hyprland.active_opacity), |c, v| c.hyprland.active_opacity = v as f32));
    g.add(&spin(ctx, "Inactive whole-window opacity", "Only used when fading text and content is on", (0.10, 1.0, 0.05), 2,
        |c| f64::from(c.hyprland.inactive_opacity), |c, v| c.hyprland.inactive_opacity = v as f32));
    g.add(&spin(ctx, "Blur size", "", (1.0, 32.0, 1.0), 0,
        |c| f64::from(c.hyprland.blur_size), |c, v| c.hyprland.blur_size = v as u32));
    g.add(&spin(ctx, "Blur passes", "", (1.0, 8.0, 1.0), 0,
        |c| f64::from(c.hyprland.blur_passes), |c, v| c.hyprland.blur_passes = v as u32));
    g.add(&spin(ctx, "Blur vibrancy", "", (0.0, 1.0, 0.05), 2,
        |c| f64::from(c.hyprland.blur_vibrancy), |c, v| c.hyprland.blur_vibrancy = v as f32));
    let layouts: Vec<HyprLayout> = HyprLayout::ALL.iter().map(|(l, _)| *l).collect();
    let layout_labels: Vec<&str> = HyprLayout::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Tiling layout",
        "",
        &layout_labels,
        {
            let layouts = layouts.clone();
            move |c| index_of(&layouts, &c.hyprland.layout)
        },
        move |c, i| c.hyprland.layout = layouts[i],
    ));
    g.add(&switch(ctx, "Resize on border", "", |c| c.hyprland.resize_on_border, |c, v| c.hyprland.resize_on_border = v));
    g.add(&switch(ctx, "Dwindle preserve split", "", |c| c.hyprland.dwindle_preserve_split, |c, v| c.hyprland.dwindle_preserve_split = v));
    g.add(&spin(ctx, "Master split factor", "0.15–0.85", (0.15, 0.85, 0.05), 2,
        |c| f64::from(c.hyprland.master_mfact), |c, v| c.hyprland.master_mfact = v as f32));
    p.add(&g);

    let g = group("Advanced", None);
    let auto = sibling("cls");
    g.add(&entry(
        ctx,
        &format!("Command that runs CLS (empty = {auto})"),
        |c| c.hyprland.cls_command.clone(),
        |c, v| c.hyprland.cls_command = v,
    ));
    p.add(&g);
    p
}
