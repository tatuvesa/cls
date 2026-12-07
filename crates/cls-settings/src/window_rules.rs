//! Window rules page. Rules are written into cls.lua as `hl.window_rule{...}`; rules in the
//! user's own Hyprland config are listed read-only.

use std::path::{Path, PathBuf};

use adw::prelude::*;
use cls_config::{WindowMode, WindowRule, exact_regex, toml};
use gtk4 as gtk;
use gtk4::glib;

use crate::Ctx;
use crate::rows::{button_row, group};

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();
    let g = group(
        "Window rules",
        Some(
            "Float, size, place or style windows by class or title. Class and title are regular expressions \
             (^firefox$ matches exactly firefox). Rules reach Hyprland when you press Apply.",
        ),
    );
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add an empty rule")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    {
        let ctx = ctx.clone();
        add.connect_clicked(move |_| {
            ctx.edit(|c| c.window_rules.push(WindowRule { name: "New rule".into(), ..WindowRule::default() }));
            ctx.reload_ui();
        });
    }
    let from_window = gtk::MenuButton::builder()
        .icon_name("window-new-symbolic")
        .tooltip_text("Add a rule for an open window")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    {
        let ctx = ctx.clone();
        // Asked when opened, so the list shows the windows open right now.
        from_window.set_create_popup_func(move |button| {
            button.set_popover(Some(&window_picker(&ctx)));
        });
    }
    let suffix = gtk::Box::builder().spacing(4).build();
    suffix.append(&from_window);
    suffix.append(&add);
    g.set_header_suffix(Some(&suffix));

    let count = ctx.get(|c| c.window_rules.len());
    if count == 0 {
        g.add(&adw::ActionRow::builder().title("No window rules").subtitle("Add one with the buttons above").build());
    }
    for i in 0..count {
        g.add(&rule_row(ctx, i));
    }
    p.add(&g);

    let g = group("", None);
    let ctx2 = ctx.clone();
    g.add(&button_row(
        "Apply to Hyprland",
        "Write cls.lua and reload Hyprland. Rules apply to windows opened afterwards.",
        "Apply",
        move || crate::keybinds::apply(&ctx2),
    ));
    p.add(&g);

    p.add(&own_rules());
    p
}

/// Every open window (from Hyprland); picking one adds a floating rule for its class.
fn window_picker(ctx: &Ctx) -> gtk::Popover {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let mut clients = cls_hypr::clients().unwrap_or_default();
    clients.retain(|c| !c.class.is_empty());
    clients.sort_by(|a, b| a.class.to_lowercase().cmp(&b.class.to_lowercase()).then(a.title.cmp(&b.title)));
    if clients.is_empty() {
        list.append(&adw::ActionRow::builder().title("No windows (or Hyprland is not reachable)").build());
    }
    for c in &clients {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&c.class).as_str())
            .subtitle(glib::markup_escape_text(&c.title).as_str())
            .title_lines(1)
            .subtitle_lines(1)
            .activatable(true)
            .build();
        list.append(&row);
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(300)
        // With the horizontal policy at Never GTK ignores min_content_width.
        .width_request(300)
        .build();
    let popover = gtk::Popover::builder().child(&scrolled).build();
    let ctx = ctx.clone();
    let p = popover.downgrade();
    list.connect_row_activated(move |_, row| {
        let Some(c) = clients.get(row.index() as usize) else { return };
        let rule = WindowRule {
            name: c.class.clone(),
            class: exact_regex(&c.class),
            mode: if c.floating { WindowMode::Float } else { WindowMode::Unchanged },
            ..WindowRule::default()
        };
        ctx.edit(|cfg| cfg.window_rules.push(rule.clone()));
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
        ctx.reload_ui();
    });
    popover
}

fn rule_row(ctx: &Ctx, i: usize) -> adw::ExpanderRow {
    let rule = ctx.get(|c| c.window_rules[i].clone());
    let title = if rule.name.trim().is_empty() { format!("Rule {}", i + 1) } else { rule.name.clone() };
    let row = adw::ExpanderRow::builder()
        .title(glib::markup_escape_text(&title).as_str())
        .subtitle(glib::markup_escape_text(&subtitle(&rule)).as_str())
        .show_enable_switch(true)
        .enable_expansion(rule.enabled)
        .build();
    // Keeps the subtitle in step with the rule.
    let refresh = {
        let (ctx, row) = (ctx.clone(), row.clone());
        move || {
            if let Some(r) = ctx.get(|c| c.window_rules.get(i).cloned()) {
                row.set_subtitle(&glib::markup_escape_text(&subtitle(&r)));
            }
        }
    };
    let edit = {
        let ctx = ctx.clone();
        let refresh = refresh.clone();
        move |f: &dyn Fn(&mut WindowRule)| {
            ctx.edit(|c| {
                if let Some(r) = c.window_rules.get_mut(i) {
                    f(r);
                }
            });
            refresh();
        }
    };
    {
        let edit = edit.clone();
        row.connect_enable_expansion_notify(move |r| {
            let on = r.enables_expansion();
            edit(&|rule| rule.enabled = on);
        });
    }

    let text = |title: &str, value: &str, set: fn(&mut WindowRule, String)| {
        let r = adw::EntryRow::builder().title(title).text(value).build();
        let edit = edit.clone();
        r.connect_changed(move |r| {
            let v = r.text().to_string();
            edit(&|rule| set(rule, v.clone()));
        });
        r
    };
    let name = text("Name", &rule.name, |r, v| r.name = v);
    {
        let row = row.clone();
        name.connect_changed(move |e| row.set_title(&glib::markup_escape_text(&e.text())));
    }
    row.add_row(&name);
    row.add_row(&text("Class (regex)", &rule.class, |r, v| r.class = v));
    row.add_row(&text("Title (regex)", &rule.title, |r, v| r.title = v));
    row.add_row(&text("Class when opened (regex)", &rule.initial_class, |r, v| r.initial_class = v));
    row.add_row(&text("Title when opened (regex)", &rule.initial_title, |r, v| r.initial_title = v));

    let modes = ["Leave as is", "Float", "Tile", "Fullscreen", "Maximize"];
    let mode = adw::ComboRow::builder()
        .title("Window")
        .model(&gtk::StringList::new(&modes))
        .selected(crate::rows::index_of(&WindowMode::ALL, &rule.mode) as u32)
        .build();
    {
        let edit = edit.clone();
        mode.connect_selected_notify(move |m| {
            let v = WindowMode::ALL.get(m.selected() as usize).copied().unwrap_or_default();
            edit(&|r| r.mode = v);
        });
    }
    row.add_row(&mode);
    row.add_row(&text("Size: 800 600, 50% 50%", &rule.size, |r, v| r.size = v));
    row.add_row(&text("Position: 100 100, cursor_x cursor_y", &rule.position, |r, v| r.position = v));
    row.add_row(&text("Workspace (id or name; add “ silent” to stay)", &rule.workspace, |r, v| r.workspace = v));
    row.add_row(&text("Monitor (output name)", &rule.monitor, |r, v| r.monitor = v));

    let opacity = adw::SpinRow::with_range(0.05, 1.0, 0.05);
    opacity.set_title("Opacity");
    opacity.set_subtitle("1 leaves it alone");
    opacity.set_digits(2);
    opacity.set_value(f64::from(rule.opacity));
    {
        let edit = edit.clone();
        opacity.connect_value_notify(move |s| {
            let v = s.value() as f32;
            edit(&|r| r.opacity = v);
        });
    }
    row.add_row(&opacity);

    let flag = |title: &str, subtitle: &str, value: bool, set: fn(&mut WindowRule, bool)| {
        let r = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(value).build();
        let edit = edit.clone();
        r.connect_active_notify(move |r| {
            let v = r.is_active();
            edit(&|rule| set(rule, v));
        });
        r
    };
    row.add_row(&flag("Center", "Floating windows open in the middle", rule.center, |r, v| r.center = v));
    row.add_row(&flag("Pin", "Floating window shows on every workspace", rule.pin, |r, v| r.pin = v));
    row.add_row(&flag("Do not focus when opened", "", rule.no_initial_focus, |r, v| r.no_initial_focus = v));
    row.add_row(&flag("Let it focus itself", "When the app asks for attention", rule.focus_on_activate, |r, v| r.focus_on_activate = v));
    row.add_row(&flag("No blur", "", rule.no_blur, |r, v| r.no_blur = v));
    row.add_row(&flag("No shadow", "", rule.no_shadow, |r, v| r.no_shadow = v));
    row.add_row(&flag("No animation", "", rule.no_anim, |r, v| r.no_anim = v));
    row.add_row(&flag("Opaque", "Ignore the window's transparency", rule.opaque, |r, v| r.opaque = v));
    row.add_row(&flag("Allow tearing", "For games; needs general.allow_tearing", rule.immediate, |r, v| r.immediate = v));

    let extra = adw::EntryRow::builder().title("Other effects: rounding = 0, border_size = 0").text(extra_text(&rule)).build();
    {
        let edit = edit.clone();
        extra.connect_changed(move |e| {
            let v = parse_extra(&e.text());
            edit(&|r| r.extra = v.clone());
        });
    }
    row.add_row(&extra);

    let ctx2 = ctx.clone();
    row.add_row(&button_row("Remove this rule", "", "Remove", move || {
        ctx2.edit(|c| {
            if i < c.window_rules.len() {
                c.window_rules.remove(i);
            }
        });
        ctx2.reload_ui();
    }));
    row
}

fn subtitle(rule: &WindowRule) -> String {
    let what = rule.matches().iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ");
    let what = if what.is_empty() { "Matches nothing yet".to_owned() } else { what };
    format!("{what} → {}", rule.summary())
}

fn extra_text(rule: &WindowRule) -> String {
    rule.extra
        .iter()
        .map(|(k, v)| match v {
            toml::Value::String(s) => format!("{k} = \"{s}\""),
            v => format!("{k} = {v}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `rounding = 0, border_color = "rgb(ff0000)"` into values. Each part is parsed as TOML,
/// so strings need quotes; a part that does not parse is left out.
fn parse_extra(text: &str) -> std::collections::BTreeMap<String, toml::Value> {
    let mut out = std::collections::BTreeMap::new();
    // Split on commas outside quotes and brackets.
    let (mut depth, mut quoted, mut start) = (0i32, false, 0);
    let mut parts = Vec::new();
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    for part in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        if let Ok(table) = part.parse::<toml::Table>() {
            out.extend(table.into_iter().filter(|(k, _)| cls_config::valid_effect_name(k)));
        }
    }
    out
}

/// Window rules from the user's own Hyprland config files, read-only.
fn own_rules() -> adw::PreferencesGroup {
    let g = group(
        "Rules in your Hyprland config",
        Some("For reference; CLS does not change them. Rules set in both places: Hyprland applies both."),
    );
    let dir = hypr_dir();
    let rules = find_rules(&dir);
    if rules.is_empty() {
        g.add(&adw::ActionRow::builder().title("None found").build());
        return g;
    }
    let expander = adw::ExpanderRow::builder()
        .title(format!("{} rules", rules.len()))
        .subtitle(glib::markup_escape_text(&dir.display().to_string()).as_str())
        .build();
    for (file, line, text) in rules {
        let file = file.strip_prefix(&dir).unwrap_or(&file);
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&text).as_str())
            .subtitle(glib::markup_escape_text(&format!("{}:{line}", file.display())).as_str())
            .title_lines(3)
            .subtitle_selectable(true)
            .build();
        row.add_css_class("monospace");
        expander.add_row(&row);
    }
    g.add(&expander);
    g
}

fn hypr_dir() -> PathBuf {
    glib::user_config_dir().join("hypr")
}

/// `hl.window_rule(...)` calls in the Lua files under `dir`, as (file, line, one-line text).
fn find_rules(dir: &Path) -> Vec<(PathBuf, usize, String)> {
    let mut files = Vec::new();
    collect_lua(dir, &mut files, 0);
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        for (line, call) in rule_calls(&text) {
            out.push((file.clone(), line, call));
        }
    }
    out
}

fn collect_lua(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        // Skip hidden entries: backup folders (DMS keeps .dms-backups/) would list every rule again.
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth < 4 {
            collect_lua(&path, out, depth + 1);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "lua") {
            out.push(path);
        }
    }
}

/// Each `hl.window_rule(` call with its line number, squeezed onto one line.
fn rule_calls(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("hl.window_rule(") {
        let start = from + at;
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let commented = text[line_start..start].trim_start().starts_with("--");
        // Find the closing parenthesis, skipping strings.
        let mut depth = 0i32;
        let mut end = text.len();
        let mut quote: Option<char> = None;
        let mut escaped = false;
        for (i, c) in text[start..].char_indices() {
            if let Some(q) = quote {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
                continue;
            }
            match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !commented {
            let line = text[..start].matches('\n').count() + 1;
            let call = text[start..end].split_whitespace().collect::<Vec<_>>().join(" ");
            out.push((line, call));
        }
        from = end.max(start + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_rule_calls() {
        let text = "hl.window_rule({ match = { class = \"^(a)$\" }, float = true })\n-- hl.window_rule({ x })\nhl.window_rule({\n\tname = \"x)\",\n\tpin = true,\n})\n";
        let calls = rule_calls(text);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], (1, "hl.window_rule({ match = { class = \"^(a)$\" }, float = true })".into()));
        assert_eq!(calls[1], (3, "hl.window_rule({ name = \"x)\", pin = true, })".into()));
    }

    #[test]
    fn parses_extra_effects() {
        let extra = parse_extra("rounding = 0, border_color = \"rgb(1, 2, 3)\", max_size = [900, 700], Bad = 1, junk");
        assert_eq!(extra.get("rounding"), Some(&toml::Value::Integer(0)));
        assert_eq!(extra.get("border_color"), Some(&toml::Value::String("rgb(1, 2, 3)".into())));
        assert!(matches!(extra.get("max_size"), Some(toml::Value::Array(a)) if a.len() == 2));
        assert_eq!(extra.len(), 3);
        let rule = WindowRule { extra, ..WindowRule::default() };
        assert_eq!(parse_extra(&extra_text(&rule)), rule.extra);
    }

    #[test]
    fn skips_hidden_backup_folders() {
        let dir = std::env::temp_dir().join(format!("cls-rules-test-{}", std::process::id()));
        let rule = "hl.window_rule({ match = { class = \"x\" }, float = true })\n";
        std::fs::create_dir_all(dir.join(".dms-backups/old")).unwrap();
        std::fs::create_dir_all(dir.join("dms")).unwrap();
        std::fs::write(dir.join("hyprland.lua"), rule).unwrap();
        std::fs::write(dir.join("dms/windowrules.lua"), rule).unwrap();
        std::fs::write(dir.join("hyprland.lua.backup1"), rule).unwrap();
        std::fs::write(dir.join(".dms-backups/old/hyprland.lua"), rule).unwrap();
        let found = find_rules(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
    }
}
