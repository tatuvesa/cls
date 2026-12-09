//! Applications page: default apps, autostart, per-app launch options and icon rules.
//!
//! Default apps are the standard XDG ones (`mimeapps.list`, written through GIO), so every
//! program that opens files or links follows them, not only CLS. Autostart entries are the
//! standard `.desktop` files in `~/.config/autostart`.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use cls_config::{AppOverride, IconRule, desktop_id};
use gio_unix::DesktopAppInfo;
use gtk4 as gtk;
use gtk4::{gio, glib};

use crate::Ctx;
use crate::docks::app_picker;
use crate::rows::{button_row, group, spin, switch};

/// Default app categories and the MIME types each one sets. The first type decides what is
/// shown as the current choice.
const DEFAULTS: [(&str, &[&str]); 14] = [
    ("Web browser", &["x-scheme-handler/http", "x-scheme-handler/https", "text/html", "application/xhtml+xml"]),
    ("Email", &["x-scheme-handler/mailto"]),
    ("File manager", &["inode/directory"]),
    ("Text editor", &["text/plain"]),
    ("Images", &["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/tiff", "image/avif"]),
    ("Video", &["video/mp4", "video/x-matroska", "video/webm", "video/quicktime", "video/x-msvideo", "video/mpeg"]),
    ("Music", &["audio/mpeg", "audio/flac", "audio/ogg", "audio/x-vorbis+ogg", "audio/opus", "audio/x-wav", "audio/mp4"]),
    ("PDF documents", &["application/pdf"]),
    (
        "Archives",
        &[
            "application/zip",
            "application/x-tar",
            "application/x-compressed-tar",
            "application/x-xz-compressed-tar",
            "application/x-zstd-compressed-tar",
            "application/x-7z-compressed",
            "application/vnd.rar",
            "application/gzip",
        ],
    ),
    (
        "Documents",
        &[
            "application/vnd.oasis.opendocument.text",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "application/msword",
        ],
    ),
    (
        "Spreadsheets",
        &[
            "application/vnd.oasis.opendocument.spreadsheet",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "application/vnd.ms-excel",
        ],
    ),
    (
        "Presentations",
        &[
            "application/vnd.oasis.opendocument.presentation",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "application/vnd.ms-powerpoint",
        ],
    ),
    ("Calendar", &["text/calendar"]),
    ("Torrents", &["x-scheme-handler/magnet", "application/x-bittorrent"]),
];

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();
    p.add(&default_apps(ctx));
    p.add(&autostart(ctx));
    p.add(&launch_options(ctx));
    p.add(&icon_rules(ctx));
    p
}

// ---------------------------------------------------------------------------------------
// Default apps
// ---------------------------------------------------------------------------------------

fn default_apps(ctx: &Ctx) -> adw::PreferencesGroup {
    let g = group(
        "Default apps",
        Some(
            "What opens links and files, for every program (stored in mimeapps.list). The terminal is the one the \
             launcher and other tools use for terminal apps.",
        ),
    );
    g.add(&terminal_row(ctx));
    for (title, types) in DEFAULTS {
        g.add(&default_row(ctx, title, types));
    }
    g
}

/// Apps that can open any of `types`, sorted by name, without duplicates.
pub(crate) fn candidates(types: &[&str]) -> Vec<gio::AppInfo> {
    let mut apps: Vec<gio::AppInfo> = Vec::new();
    for t in types {
        for app in gio::AppInfo::all_for_type(t) {
            if !apps.iter().any(|a| a.id() == app.id()) {
                apps.push(app);
            }
        }
    }
    apps.sort_by_key(|a| a.display_name().to_lowercase());
    apps
}

fn default_row(ctx: &Ctx, title: &str, types: &'static [&'static str]) -> adw::ComboRow {
    let apps = candidates(types);
    let current = gio::AppInfo::default_for_type(types[0], false).and_then(|a| a.id());
    let mut labels = vec!["Not set".to_owned()];
    labels.extend(apps.iter().map(|a| a.display_name().to_string()));
    let selected = current.as_ref().and_then(|id| apps.iter().position(|a| a.id().as_ref() == Some(id))).map_or(0, |i| i + 1);
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .selected(selected as u32)
        .sensitive(!apps.is_empty())
        .build();
    if apps.is_empty() {
        row.set_subtitle("No installed app opens these");
    }
    let ctx = ctx.clone();
    row.connect_selected_notify(move |r| {
        let result = match r.selected() as usize {
            0 => {
                types.iter().for_each(|t| gio::AppInfo::reset_type_associations(t));
                Ok(())
            }
            i => match apps.get(i - 1) {
                Some(app) => set_default(app, types),
                None => Ok(()),
            },
        };
        if let Err(e) = result {
            ctx.toast(&format!("Could not change the default app: {e}"));
        }
    });
    row
}

/// Make `app` the default for every type in `types` it can open.
pub(crate) fn set_default(app: &gio::AppInfo, types: &[&str]) -> Result<(), glib::Error> {
    for t in types {
        if gio::AppInfo::all_for_type(t).iter().any(|a| a.id() == app.id()) {
            app.set_as_default_for_type(t)?;
        }
    }
    Ok(())
}

/// `$XDG_CONFIG_HOME/xdg-terminals.list`: the terminal xdg-terminal-exec (and so the
/// launcher) starts, first line first.
pub(crate) fn terminals_list() -> PathBuf {
    glib::user_config_dir().join("xdg-terminals.list")
}

fn terminal_row(ctx: &Ctx) -> adw::ComboRow {
    let mut apps: Vec<DesktopAppInfo> = gio::AppInfo::all()
        .into_iter()
        .filter_map(|a| a.downcast::<DesktopAppInfo>().ok())
        .filter(|a| a.categories().is_some_and(|c| c.split(';').any(|c| c == "TerminalEmulator")))
        .collect();
    apps.sort_by_key(|a| a.display_name().to_lowercase());
    let listed: Option<String> = std::fs::read_to_string(terminals_list())
        .ok()
        .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned));
    let configured = ctx.get(|c| c.launcher.terminal.clone());
    let current = apps.iter().position(|a| {
        let id = a.id().map(|s| s.to_string()).unwrap_or_default();
        let exe = a.executable().and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned())).unwrap_or_default();
        listed.as_deref() == Some(id.as_str())
            || (!configured.trim().is_empty() && configured.split_whitespace().next() == Some(exe.as_str()))
    });
    let mut labels = vec!["Automatic".to_owned()];
    labels.extend(apps.iter().map(|a| a.display_name().to_string()));
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title("Terminal")
        .subtitle("Automatic: $TERMINAL, then the first one installed")
        .model(&gtk::StringList::new(&labels))
        .selected(current.map_or(0, |i| i + 1) as u32)
        .build();
    let ctx = ctx.clone();
    row.connect_selected_notify(move |r| {
        let Some(app) = (r.selected() as usize).checked_sub(1).and_then(|i| apps.get(i)) else {
            ctx.edit(|c| c.launcher.terminal.clear());
            return;
        };
        let id = app.id().map(|s| s.to_string()).unwrap_or_default();
        if let Err(e) = put_first(&terminals_list(), &id) {
            ctx.toast(&format!("Could not write xdg-terminals.list: {e}"));
        }
        let exe = app.executable().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let prefix = cls_config::terminal_prefix(&exe);
        ctx.edit(|c| c.launcher.terminal = prefix);
    });
    row
}

/// Put `line` at the top of a list file, keeping the other lines.
pub(crate) fn put_first(path: &Path, line: &str) -> std::io::Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines = vec![line.to_owned()];
    lines.extend(old.lines().filter(|l| l.trim() != line).map(str::to_owned));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, lines.join("\n") + "\n")
}

// ---------------------------------------------------------------------------------------
// Autostart
// ---------------------------------------------------------------------------------------

const GROUP: &str = "Desktop Entry";

struct AutostartEntry {
    file: String,
    path: PathBuf,
    is_user: bool,
    /// A system entry of the same name exists (the user file overrides it).
    overrides_system: bool,
    name: String,
    detail: String,
    icon: Option<String>,
    enabled: bool,
    /// OnlyShowIn / NotShowIn rule it out on this desktop.
    other_desktop: bool,
}

fn read_entries() -> Vec<AutostartEntry> {
    let (_, system) = cls_config::autostart_dirs();
    let desktops: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(str::to_owned)
        .collect();
    let mut out = Vec::new();
    for (file, path, is_user) in cls_config::autostart_files() {
        let kf = glib::KeyFile::new();
        if kf.load_from_file(&path, glib::KeyFileFlags::KEEP_TRANSLATIONS).is_err() {
            continue;
        }
        let get = |k: &str| kf.locale_string(GROUP, k, None).ok().map(|s| s.to_string()).filter(|s| !s.is_empty());
        let flag = |k: &str| kf.boolean(GROUP, k).ok();
        let list = |k: &str| kf.string_list(GROUP, k).map(|l| l.iter().map(|s| s.to_string()).collect::<Vec<_>>()).ok();
        let enabled = !flag("Hidden").unwrap_or(false) && flag("X-GNOME-Autostart-enabled").unwrap_or(true);
        let only = list("OnlyShowIn");
        let not = list("NotShowIn").unwrap_or_default();
        let other_desktop = only.is_some_and(|o| !o.iter().any(|d| desktops.contains(d)))
            || not.iter().any(|d| desktops.contains(d));
        out.push(AutostartEntry {
            name: get("Name").unwrap_or_else(|| file.trim_end_matches(".desktop").to_owned()),
            detail: get("Comment").or_else(|| get("Exec")).unwrap_or_default(),
            icon: get("Icon"),
            enabled,
            other_desktop,
            overrides_system: is_user && system.iter().any(|d| d.join(&file).exists()),
            file,
            path,
            is_user,
        });
    }
    out
}

fn autostart(ctx: &Ctx) -> adw::PreferencesGroup {
    let g = group(
        "Autostart",
        Some(
            "Apps started when you log in (~/.config/autostart and /etc/xdg/autostart). Turning off a system \
             entry writes a copy to ~/.config/autostart that says so; the system file is never changed.",
        ),
    );
    let systemd = systemd_runs_autostart();
    let run = switch(
        ctx,
        "CLS starts these apps",
        if systemd {
            "systemd already starts them in this session (xdg-desktop-autostart.target), so CLS will not"
        } else {
            "Hyprland does not start them on its own. Once per login; restarting the shell does not repeat it"
        },
        |c| c.autostart.run,
        |c, v| c.autostart.run = v,
    );
    g.add(&run);
    g.add(&spin(
        ctx,
        "Delay",
        "Milliseconds after the shell starts, so the tray is ready",
        (0.0, 30_000.0, 250.0),
        0,
        |c| f64::from(c.autostart.delay_ms),
        |c, v| c.autostart.delay_ms = v as u32,
    ));

    let entries = read_entries();
    if entries.is_empty() {
        g.add(&adw::ActionRow::builder().title("No autostart apps").build());
    }
    for entry in entries {
        g.add(&autostart_row(ctx, entry));
    }

    let add_app = gtk::MenuButton::builder()
        .label("Add app…")
        .valign(gtk::Align::Center)
        .build();
    {
        let ctx = ctx.clone();
        add_app.set_create_popup_func(move |button| {
            if button.popover().is_none() {
                let ctx = ctx.clone();
                button.set_popover(Some(&app_picker(move |id| {
                    match add_app_to_autostart(&id) {
                        Ok(()) => ctx.reload_ui(),
                        Err(e) => ctx.toast(&format!("Could not add it: {e}")),
                    }
                })));
            }
        });
    }
    let add_cmd = gtk::Button::builder().label("Add command…").valign(gtk::Align::Center).build();
    {
        let ctx = ctx.clone();
        add_cmd.connect_clicked(move |_| add_command_dialog(&ctx));
    }
    let row = adw::ActionRow::builder().title("Add").build();
    row.add_suffix(&add_app);
    row.add_suffix(&add_cmd);
    g.add(&row);
    g
}

fn autostart_row(ctx: &Ctx, e: AutostartEntry) -> adw::ActionRow {
    let mut subtitle = e.detail.clone();
    if e.other_desktop {
        subtitle = format!("Not for this desktop · {subtitle}");
    }
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&e.name).as_str())
        .subtitle(glib::markup_escape_text(&subtitle).as_str())
        .subtitle_lines(1)
        .build();
    row.set_tooltip_text(Some(&e.path.to_string_lossy()));
    let image = gtk::Image::from_gicon(&crate_icon(e.icon.as_deref()));
    image.set_pixel_size(32);
    row.add_prefix(&image);

    let toggle = gtk::Switch::builder().active(e.enabled).valign(gtk::Align::Center).build();
    {
        let ctx = ctx.clone();
        let (file, path, is_user) = (e.file.clone(), e.path.clone(), e.is_user);
        toggle.connect_active_notify(move |s| {
            if let Err(e) = set_enabled(&file, &path, is_user, s.is_active()) {
                ctx.toast(&format!("Could not change it: {e}"));
            }
        });
    }
    if e.is_user {
        let (icon, tip) = if e.overrides_system {
            ("edit-undo-symbolic", "Go back to the system's version")
        } else {
            ("user-trash-symbolic", "Remove from autostart")
        };
        let remove = gtk::Button::builder().icon_name(icon).tooltip_text(tip).valign(gtk::Align::Center).css_classes(["flat"]).build();
        let ctx = ctx.clone();
        let path = e.path.clone();
        remove.connect_clicked(move |_| {
            let file = gio::File::for_path(&path);
            // To the trash where possible, so a mistake can be undone.
            let result = file.trash(gio::Cancellable::NONE).or_else(|_| file.delete(gio::Cancellable::NONE));
            match result {
                Ok(()) => ctx.reload_ui(),
                Err(e) => ctx.toast(&format!("Could not remove it: {e}")),
            }
        });
        row.add_suffix(&remove);
    }
    row.add_suffix(&toggle);
    row.set_activatable_widget(Some(&toggle));
    row
}

fn crate_icon(icon: Option<&str>) -> gio::Icon {
    match icon {
        Some(i) if i.starts_with('/') => gio::FileIcon::new(&gio::File::for_path(i)).upcast(),
        // Checked by hand: a themed icon with a fallback name would let the current theme's
        // generic icon win over an app icon that only hicolor has.
        Some(i) if gtk::gdk::Display::default().is_some_and(|d| gtk::IconTheme::for_display(&d).has_icon(i)) => {
            gio::ThemedIcon::new(i).upcast()
        }
        Some(_) => gio::ThemedIcon::new("application-x-executable").upcast(),
        None => gio::ThemedIcon::new("application-x-executable").upcast(),
    }
}

fn user_dir() -> PathBuf {
    cls_config::autostart_dirs().0
}

/// Turn an entry on or off. A system entry gets a user copy that says so.
fn set_enabled(file: &str, path: &Path, is_user: bool, on: bool) -> Result<(), String> {
    let kf = glib::KeyFile::new();
    kf.load_from_file(path, glib::KeyFileFlags::KEEP_COMMENTS | glib::KeyFileFlags::KEEP_TRANSLATIONS)
        .map_err(|e| e.to_string())?;
    kf.set_boolean(GROUP, "Hidden", !on);
    if on && kf.has_key(GROUP, "X-GNOME-Autostart-enabled").unwrap_or(false) {
        kf.set_boolean(GROUP, "X-GNOME-Autostart-enabled", true);
    }
    let target = if is_user { path.to_path_buf() } else { user_dir().join(file) };
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    kf.save_to_file(&target).map_err(|e| e.to_string())
}

/// Copy an installed app's desktop file into the user's autostart folder.
fn add_app_to_autostart(id: &str) -> Result<(), String> {
    let info = DesktopAppInfo::new(&desktop_id(id)).ok_or("the app is not installed")?;
    let source = info.filename().ok_or("the app has no desktop file")?;
    let kf = glib::KeyFile::new();
    kf.load_from_file(&source, glib::KeyFileFlags::KEEP_COMMENTS | glib::KeyFileFlags::KEEP_TRANSLATIONS)
        .map_err(|e| e.to_string())?;
    kf.set_boolean(GROUP, "Hidden", false);
    let dir = user_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    kf.save_to_file(dir.join(desktop_id(id))).map_err(|e| e.to_string())
}

fn add_command_dialog(ctx: &Ctx) {
    let dialog = adw::AlertDialog::new(Some("Start a command when you log in"), None);
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let name = adw::EntryRow::builder().title("Name").build();
    let command = adw::EntryRow::builder().title("Command").build();
    list.append(&name);
    list.append(&command);
    dialog.set_extra_child(Some(&list));
    dialog.add_responses(&[("cancel", "Cancel"), ("add", "Add")]);
    dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("add"));
    let ctx2 = ctx.clone();
    dialog.connect_response(None, move |_, response| {
        if response != "add" {
            return;
        }
        let (n, c) = (name.text().trim().to_owned(), command.text().trim().to_owned());
        if c.is_empty() {
            ctx2.toast("Enter a command");
            return;
        }
        let n = if n.is_empty() { c.split_whitespace().next().unwrap_or("command").to_owned() } else { n };
        match write_command_entry(&n, &c) {
            Ok(()) => ctx2.reload_ui(),
            Err(e) => ctx2.toast(&format!("Could not add it: {e}")),
        }
    });
    dialog.present(Some(&ctx.window()));
}

fn write_command_entry(name: &str, command: &str) -> Result<(), String> {
    let kf = glib::KeyFile::new();
    kf.set_string(GROUP, "Type", "Application");
    kf.set_string(GROUP, "Name", name);
    kf.set_string(GROUP, "Exec", command);
    kf.set_string(GROUP, "Comment", command);
    kf.set_boolean(GROUP, "X-CLS-Added", true);
    let dir = user_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let mut path = dir.join(format!("cls-{stem}.desktop"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("cls-{stem}-{n}.desktop"));
        n += 1;
    }
    kf.save_to_file(&path).map_err(|e| e.to_string())
}

fn systemd_runs_autostart() -> bool {
    std::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "xdg-desktop-autostart.target"])
        .status()
        .is_ok_and(|s| s.success())
}

// ---------------------------------------------------------------------------------------
// Per-app launch options
// ---------------------------------------------------------------------------------------

fn launch_options(ctx: &Ctx) -> adw::PreferencesGroup {
    let g = group(
        "App options",
        Some(
            "Change how an app looks and starts in the launcher, the dock and autostart: another name or icon, \
             extra arguments, environment variables, a prefix like gamemoderun, or the discrete GPU.",
        ),
    );
    let add = gtk::MenuButton::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add an app")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    {
        let ctx = ctx.clone();
        add.set_create_popup_func(move |button| {
            if button.popover().is_none() {
                let ctx = ctx.clone();
                button.set_popover(Some(&app_picker(move |id| {
                    ctx.edit(|c| {
                        c.apps.entry(desktop_id(&id)).or_default();
                    });
                    ctx.reload_ui();
                })));
            }
        });
    }
    g.set_header_suffix(Some(&add));
    let ids: Vec<String> = ctx.get(|c| c.apps.keys().cloned().collect());
    if ids.is_empty() {
        g.add(&adw::ActionRow::builder().title("No app has options yet").subtitle("Add one with +").build());
    }
    for id in ids {
        g.add(&app_row(ctx, &id));
    }
    g
}

fn app_row(ctx: &Ctx, id: &str) -> adw::ExpanderRow {
    let info = DesktopAppInfo::new(&desktop_id(id));
    let title = info.as_ref().map(|a| a.display_name().to_string()).unwrap_or_else(|| id.to_owned());
    let subtitle = if info.is_some() { id.to_owned() } else { format!("{id} · not installed") };
    let row = adw::ExpanderRow::builder()
        .title(glib::markup_escape_text(&title).as_str())
        .subtitle(glib::markup_escape_text(&subtitle).as_str())
        .build();
    let image = match info.as_ref().and_then(|a| a.icon()) {
        Some(icon) => gtk::Image::from_gicon(&icon),
        None => gtk::Image::from_icon_name("application-x-executable"),
    };
    image.set_pixel_size(32);
    row.add_prefix(&image);

    let key = id.to_owned();
    let edit = {
        let ctx = ctx.clone();
        Rc::new(move |f: &dyn Fn(&mut AppOverride)| {
            ctx.edit(|c| f(c.apps.entry(key.clone()).or_default()));
        })
    };
    let get = |f: fn(&AppOverride) -> String| ctx.get(|c| c.apps.get(id).map(f).unwrap_or_default());
    let text_row = |title: &str, value: String, set: fn(&mut AppOverride, String)| {
        let r = adw::EntryRow::builder().title(title).text(&value).build();
        let edit = edit.clone();
        r.connect_changed(move |r| {
            let v = r.text().to_string();
            edit(&|o| set(o, v.clone()));
        });
        r
    };
    row.add_row(&text_row("Name (empty: the app's own)", get(|o| o.name.clone()), |o, v| o.name = v));
    row.add_row(&text_row("Icon name or image path", get(|o| o.icon.clone()), |o, v| o.icon = v));
    row.add_row(&text_row("Extra arguments", get(|o| o.args.clone()), |o, v| o.args = v));
    row.add_row(&text_row("Prefix, e.g. gamemoderun or mangohud", get(|o| o.prefix.clone()), |o, v| o.prefix = v));
    let env_text = ctx.get(|c| {
        c.apps.get(id).map(|o| o.env.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")).unwrap_or_default()
    });
    row.add_row(&text_row("Environment: NAME=value NAME2=value", env_text, |o, v| o.env = parse_env(&v)));

    let toggle = |title: &str, subtitle: &str, value: bool, set: fn(&mut AppOverride, bool)| {
        let r = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(value).build();
        let edit = edit.clone();
        r.connect_active_notify(move |r| {
            let v = r.is_active();
            edit(&|o| set(o, v));
        });
        r
    };
    let (gpu, hidden) = ctx.get(|c| c.apps.get(id).map(|o| (o.discrete_gpu, o.hidden)).unwrap_or_default());
    row.add_row(&toggle("Use the discrete GPU", "Through switcheroo-control, or DRI_PRIME=1", gpu, |o, v| o.discrete_gpu = v));
    row.add_row(&toggle("Hide from the launcher", "", hidden, |o, v| o.hidden = v));

    let ctx2 = ctx.clone();
    let key = id.to_owned();
    row.add_row(&button_row("Remove these options", "", "Remove", move || {
        ctx2.edit(|c| {
            c.apps.remove(&key);
        });
        ctx2.reload_ui();
    }));
    row
}

/// `A=1 B=two` into variables; words without `=` are ignored.
fn parse_env(text: &str) -> std::collections::BTreeMap<String, String> {
    text.split_whitespace()
        .filter_map(|w| w.split_once('='))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

// ---------------------------------------------------------------------------------------
// Icon rules
// ---------------------------------------------------------------------------------------

fn icon_rules(ctx: &Ctx) -> adw::PreferencesGroup {
    let g = group(
        "Window icons",
        Some(
            "Icons for windows whose app CLS cannot find (games, scripts), in the docks and Alt-Tab. The class \
             may use * and ?, e.g. steam_app_*.",
        ),
    );
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add an icon rule")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    {
        let ctx = ctx.clone();
        add.connect_clicked(move |_| {
            ctx.edit(|c| c.icon_rules.push(IconRule::default()));
            ctx.reload_ui();
        });
    }
    g.set_header_suffix(Some(&add));
    let count = ctx.get(|c| c.icon_rules.len());
    if count == 0 {
        g.add(&adw::ActionRow::builder().title("No icon rules").build());
    }
    for i in 0..count {
        let rule = ctx.get(|c| c.icon_rules[i].clone());
        let row = adw::ExpanderRow::builder()
            .title(if rule.class.is_empty() { "New rule".to_owned() } else { glib::markup_escape_text(&rule.class).to_string() })
            .subtitle(glib::markup_escape_text(&rule.icon).as_str())
            .expanded(rule.class.is_empty())
            .build();
        let preview = gtk::Image::builder().pixel_size(32).build();
        if !rule.icon.trim().is_empty() {
            preview.set_from_gicon(&crate_icon(Some(rule.icon.trim())));
        }
        row.add_prefix(&preview);
        let class = adw::EntryRow::builder().title("Window class").text(&rule.class).build();
        {
            let (ctx, row) = (ctx.clone(), row.clone());
            class.connect_changed(move |e| {
                let v = e.text().to_string();
                row.set_title(&glib::markup_escape_text(&v));
                ctx.edit(|c| {
                    if let Some(r) = c.icon_rules.get_mut(i) {
                        r.class = v.clone();
                    }
                });
            });
        }
        let icon = adw::EntryRow::builder().title("Icon name or image path").text(&rule.icon).build();
        {
            let (ctx, row, preview) = (ctx.clone(), row.clone(), preview.clone());
            icon.connect_changed(move |e| {
                let v = e.text().to_string();
                row.set_subtitle(&glib::markup_escape_text(&v));
                preview.set_from_gicon(&crate_icon(Some(v.trim())));
                ctx.edit(|c| {
                    if let Some(r) = c.icon_rules.get_mut(i) {
                        r.icon = v.clone();
                    }
                });
            });
        }
        row.add_row(&class);
        row.add_row(&icon);
        let ctx2 = ctx.clone();
        row.add_row(&button_row("Remove this rule", "", "Remove", move || {
            ctx2.edit(|c| {
                if i < c.icon_rules.len() {
                    c.icon_rules.remove(i);
                }
            });
            ctx2.reload_ui();
        }));
        g.add(&row);
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_and_list_files() {
        let env = parse_env("A=1  B=two=2 junk =x");
        assert_eq!(env.get("A").map(String::as_str), Some("1"));
        assert_eq!(env.get("B").map(String::as_str), Some("two=2"));
        assert_eq!(env.len(), 2);

        let dir = std::env::temp_dir().join(format!("cls-test-{}", std::process::id()));
        let path = dir.join("xdg-terminals.list");
        put_first(&path, "foot.desktop").unwrap();
        put_first(&path, "kitty.desktop").unwrap();
        put_first(&path, "foot.desktop").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "foot.desktop\nkitty.desktop\n");
        let _ = std::fs::remove_dir_all(dir);
    }
}
