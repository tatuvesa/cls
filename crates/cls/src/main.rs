//! CLS — Coasting Larp Shell.
//!
//! One binary: `cls run` starts the shell, the other subcommands are small tools that
//! talk to it (over D-Bus) or to Hyprland, or edit the config.

mod apps;
mod autostart;
mod backdrop;
mod clipboard;
mod control_center;
mod dock;
mod flyout;
mod greeter;
mod identify;
mod launcher;
mod matugen;
mod memory;
mod modes;
mod notifications;
mod osd;
mod overview;
mod power_menu;
mod power_transition;
mod proc_stats;
mod screenshot;
mod dash;
mod hypr_sync;
mod notepad;
mod process_monitor;
mod services;
mod shell;
mod state;
mod style;
mod switcher;
mod theme_mode;
mod zones;
mod wallpaper;
mod widgets;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use cls_config::Config;
use gtk4::gio;
use gtk4::prelude::*;

const HELP: &str = "\
cls — Coasting Larp Shell, a Hyprland shell that coasts along on very little RAM

USAGE:
    cls [run] [--no-setup]           Start the shell (bars, launcher, wallpaper).
    cls setup                        Launch the guided first-time setup wizard.
    cls settings                     Open the settings app.
    cls ipc launcher [toggle|open|close] [--at POS] [--monitor NAME]
                                     Show or hide the app launcher.
    cls ipc launcher search TEXT     Open the launcher with TEXT typed in.
    cls launcher [ACTION]            Run the launcher as its own process (used when
                                     launcher.unload_on_close is on).
    cls ipc switcher next|prev|app|confirm|cancel
                                     Drive the Alt-Tab switcher (normally done by the
                                     keys cls.lua binds).
    cls ipc dock [toggle|show|hide]  Show auto-hiding docks (or let them hide again).
    cls ipc zones pick|next|prev|unsnap|N|N-M|cancel
                                     Place the focused window (opt in under Settings → Zones).
    cls ipc displays identify        Show each output's name on it for a few seconds.
    cls ipc notifications [toggle|open|close|dnd|dnd-on|dnd-off|clear|dismiss]
                                     Show or hide the notification history, switch Do Not
                                     Disturb, dismiss everything or the newest popup.
    cls ipc clipboard [toggle|open|close|clear]
                                     Show or hide the clipboard history, or forget it
                                     (pinned entries stay).
    cls ipc control-center [toggle|open|close]
                                     Show or hide the control center.
    cls ipc power-menu [toggle|open|close]
                                     Show or hide the standalone power menu (SUPER + X).
    cls ipc processes [toggle|open|close]
                                     Show or hide the process monitor (SUPER + M).
    cls ipc notepad [toggle|open|close|import-dms]
                                     Show or hide the notepad (SUPER + SHIFT + N), or bring
                                     over the notes from DMS's notepad.
    cls ipc dash [toggle|open|close] [wallpapers|media]
                                     Show or hide the dash (SUPER + Y), on a given page.
    cls ipc audio up|down|mute|mute-on|mute-off|PERCENT
                                     Output volume (step and limit from the volume widget).
    cls ipc brightness up|down|PERCENT
                                     Screen brightness (5% step for up/down).
    cls ipc touchpad toggle|on|off   Toggle or set laptop touchpad enabled state with OSD.
    cls ipc power-profile <power-saver|balanced|performance|cycle>
                                     Switch the active power profile.
    cls ipc mode <low-power|gaming|normal|off|toggle-low-power|toggle-gaming|status>
                                     Switch between Normal, Low Power, and Gaming modes.
    cls ipc osd test                 Show a sample OSD pill.
    cls ipc theme matugen            Re-generate wallpaper colours with matugen.
    cls ipc media play-pause|play|pause|next|previous|stop
                                     The current media player.
    cls ipc reload                   Re-read config.toml and style.css.
    cls ipc quit                     Stop the shell.
    cls gen [--stdout]               Write ~/.config/cls/hypr/cls.lua (or print it).
                                     Never touches your hyprland.lua.
    cls gen --loader                 Print the lines to add to hyprland.lua.
    cls theme link [--terminal NAME] Export CLS colours and link GTK4, GTK3 (polkit-gnome),
                                     and terminal (ghostty/kitty/foot) configs.
    cls greeter sync|preview|config  Sync CLS theme/wallpaper to greetd's cls-greeter, preview
                                     it live, or print /etc/greetd + Hyprland greeter configs.
    cls screenshot [region|full]     Capture a screenshot to the clipboard and prompt to save.
    cls wallpaper set <image> [--monitor <name>]
    cls wallpaper next|prev|random [--monitor <name>]
    cls wallpaper list | get
    cls config init                  Write the default config (refuses to overwrite).
    cls config show                  Print the effective config (defaults included).
    cls config check                 Validate ~/.config/cls/config.toml.
    cls ws focus|move|move-silent <N>
                                     Workspace N of the focused monitor.
    cls --version | --help
";

fn main() -> ExitCode {
    memory::limit_arenas();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] | ["run"] => shell::run(false),
        ["run", "--no-setup"] | ["--no-setup"] => shell::run(true),
        ["setup"] => settings(&["--setup"]),
        ["settings"] => settings(&[]),
        ["settings", page] => settings(&["--page", page]),
        ["launcher", ..] => {
            return match load_config() {
                Ok(config) => launcher::run_process(config).into(),
                Err(e) => {
                    eprintln!("cls: {e:#}");
                    ExitCode::FAILURE
                }
            };
        }
        ["ipc", "launcher", "search", words @ ..] => {
            let query = format!("search:{}", words.join(" "));
            ipc(&["launcher", &query])
        }
        ["ipc", rest @ ..] if !rest.is_empty() => ipc(rest),
        ["gen"] => generate(false),
        ["gen", "--stdout"] => generate(true),
        ["gen", "--loader"] => {
            print!("{}", cls_hypr::lua::LOADER);
            Ok(())
        }
        ["theme", "link"] => theme_link(None),
        ["theme", "link", "--terminal", term] => theme_link(Some(term)),
        ["greeter", rest @ ..] => {
            let sibling = self_exe().parent().map(|d| d.join("cls-greeter"));
            load_config().and_then(|config| greeter::run_subcommand(rest, &config, sibling))
        }
        ["screenshot"] | ["screenshot", "region"] => {
            load_config().and_then(|config| screenshot::run(screenshot::CaptureMode::Region, config))
        }
        ["screenshot", "full"] => {
            load_config().and_then(|config| screenshot::run(screenshot::CaptureMode::Full, config))
        }
        ["wallpaper", rest @ ..] => wallpaper(rest),
        ["config", "init"] => config_init(),
        ["config", "show"] => config_show(),
        ["config", "check"] => config_check(),
        ["ws", action, n] => workspace(action, n),
        ["-h" | "--help" | "help"] => {
            print!("{HELP}");
            Ok(())
        }
        ["-V" | "--version" | "version"] => {
            println!("cls {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cls: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Load the user's config, printing any warnings.
pub fn load_config() -> Result<Config> {
    let path = cls_config::config_path();
    let (config, warnings) = Config::load(&path)?;
    for w in warnings {
        eprintln!("cls: warning: {w}");
    }
    apps::set_config(&config);
    Ok(config)
}

/// Ask the running shell to do something, over D-Bus (GApplication actions).
fn ipc(args: &[&str]) -> Result<()> {
    let action = args.first().copied().unwrap_or("");
    let arg = args.get(1).copied();
    let (name, param): (&str, Option<String>) = match action {
        "launcher" => {
            if let Some(s) = arg.filter(|a| a.starts_with("search:")) {
                ("launcher", Some(s.to_owned()))
            } else {
                let verb = match arg.unwrap_or("toggle") {
                    v @ ("toggle" | "open" | "close") => v,
                    other => bail!("usage: cls ipc launcher [toggle|open|close] [--at POS] [--monitor NAME] (got {other:?})"),
                };
                let mut at: Option<&str> = None;
                let mut mon: Option<&str> = None;
                let mut i = 2;
                while i < args.len() {
                    match args[i] {
                        "--at" if i + 1 < args.len() => {
                            at = Some(args[i + 1]);
                            i += 2;
                        }
                        "--monitor" if i + 1 < args.len() => {
                            mon = Some(args[i + 1]);
                            i += 2;
                        }
                        other => bail!("unknown launcher flag {other:?}"),
                    }
                }
                let encoded = match (at, mon) {
                    (Some(p), Some(m)) => format!("{verb}@{p}@{m}"),
                    (Some(p), None) => format!("{verb}@{p}"),
                    (None, Some(m)) => format!("{verb}@@{m}"),
                    (None, None) => verb.to_owned(),
                };
                ("launcher", Some(encoded))
            }
        }
        "switcher" => match arg {
            Some(step) if switcher::Step::parse(step).is_some() => ("switcher", Some(step.to_owned())),
            _ => bail!("usage: cls ipc switcher next|prev|app|confirm|cancel"),
        },
        "zones" => match args {
            ["zones", a @ ("drag-cancel" | "cancel")] => ("zones", Some((*a).to_owned())),
            ["zones", a @ ("drag-move" | "drag-drop"), rest @ ..] if rest.len() == 4 => {
                ("zones", Some(format!("{a} {}", rest.join(" "))))
            }
            ["zones", a]
                if cls_config::ZONE_ACTIONS.iter().any(|(k, _)| *k == *a)
                    || cls_hypr::zones::parse_span(a).is_some() =>
            {
                ("zones", Some((*a).to_owned()))
            }
            _ => bail!("usage: cls ipc zones pick|next|prev|unsnap|N|N-M|cancel"),
        },
        "dock" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "show" | "hide") => ("dock", Some(a.to_owned())),
            _ => bail!("usage: cls ipc dock [toggle|show|hide]"),
        },
        "displays" => match args {
            ["displays", "identify"] => ("displays", Some("identify".to_owned())),
            ["displays", "profile", name @ ..] if !name.is_empty() => {
                ("displays", Some(format!("profile:{}", name.join(" "))))
            }
            _ => bail!("usage: cls ipc displays identify | profile <name>"),
        },
        "notifications" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "open" | "close" | "dnd" | "dnd-on" | "dnd-off" | "clear" | "dismiss") => {
                ("notifications", Some(a.to_owned()))
            }
            _ => bail!("usage: cls ipc notifications [toggle|open|close|dnd|dnd-on|dnd-off|clear|dismiss]"),
        },
        "clipboard" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "open" | "close" | "clear") => ("clipboard", Some(a.to_owned())),
            _ => bail!("usage: cls ipc clipboard [toggle|open|close|clear]"),
        },
        "control-center" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "open" | "close") => ("control-center", Some(a.to_owned())),
            _ => bail!("usage: cls ipc control-center [toggle|open|close]"),
        },
        "power-menu" => match args {
            ["power-menu"] | ["power-menu", "toggle"] => ("power-menu", Some("toggle".to_owned())),
            ["power-menu", a @ ("open" | "close")] => ("power-menu", Some((*a).to_owned())),
            ["power-menu", "preview"] => ("power-menu", Some("preview:poweroff".to_owned())),
            ["power-menu", "preview", kind]
                if power_transition::TransitionKind::parse(kind).is_some() =>
            {
                ("power-menu", Some(format!("preview:{kind}")))
            }
            _ => bail!("usage: cls ipc power-menu [toggle|open|close|preview [poweroff|reboot|reboot-uefi|logout|suspend|hibernate|lock]]"),
        },
        "processes" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "open" | "close") => ("processes", Some(a.to_owned())),
            _ => bail!("usage: cls ipc processes [toggle|open|close]"),
        },
        "dash" => {
            let usage = "usage: cls ipc dash [toggle|open|close] [wallpapers|media]";
            let tab = |t: &str| cls_config::DashTab::parse(t).map(|t| t.as_str()).ok_or_else(|| anyhow::anyhow!(usage));
            let param = match &args[1..] {
                [] => "toggle".to_owned(),
                [v @ ("toggle" | "open" | "close")] => (*v).to_owned(),
                [t] => format!("toggle {}", tab(t)?),
                [v @ ("toggle" | "open"), t] => format!("{v} {}", tab(t)?),
                _ => bail!(usage),
            };
            ("dash", Some(param))
        }
        "notepad" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "open" | "close" | "import-dms") => ("notepad", Some(a.to_owned())),
            _ => bail!("usage: cls ipc notepad [toggle|open|close|import-dms]"),
        },
        "audio" => match arg {
            Some(a @ ("up" | "down" | "mute" | "mute-on" | "mute-off" | "mic-mute")) => ("audio", Some(a.to_owned())),
            Some(n) if n.parse::<u32>().is_ok_and(|n| n <= 150) => ("audio", Some(n.to_owned())),
            _ => bail!("usage: cls ipc audio up|down|mute|mute-on|mute-off|mic-mute|PERCENT"),
        },
        "brightness" => match arg {
            Some(a @ ("up" | "down")) => ("brightness", Some(a.to_owned())),
            Some(n) if n.parse::<u32>().is_ok_and(|n| n <= 100) => ("brightness", Some(n.to_owned())),
            _ => bail!("usage: cls ipc brightness up|down|PERCENT"),
        },
        "touchpad" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "on" | "off") => ("touchpad", Some(a.to_owned())),
            _ => bail!("usage: cls ipc touchpad [toggle|on|off]"),
        },
        "power-profile" => match arg {
            Some(a @ ("power-saver" | "balanced" | "performance" | "cycle")) => ("power-profile", Some(a.to_owned())),
            _ => bail!("usage: cls ipc power-profile <power-saver|balanced|performance|cycle>"),
        },
        "osd" => match args {
            ["osd", "test"] => ("osd", Some("test".to_owned())),
            ["osd", "camera", "on"] => ("osd", Some("camera-on".to_owned())),
            ["osd", "camera", "off"] => ("osd", Some("camera-off".to_owned())),
            ["osd", "airplane", "on"] => ("osd", Some("airplane-on".to_owned())),
            ["osd", "airplane", "off"] => ("osd", Some("airplane-off".to_owned())),
            ["osd", "touchpad", "on"] => ("osd", Some("touchpad-on".to_owned())),
            ["osd", "touchpad", "off"] => ("osd", Some("touchpad-off".to_owned())),
            ["osd", "caps-lock", "on"] => ("osd", Some("caps-on".to_owned())),
            ["osd", "caps-lock", "off"] => ("osd", Some("caps-off".to_owned())),
            ["osd", "fn-lock", "on"] => ("osd", Some("fn-on".to_owned())),
            ["osd", "fn-lock", "off"] => ("osd", Some("fn-off".to_owned())),
            ["osd", "kbd-backlight", n] if n.parse::<i32>().is_ok() => ("osd", Some(format!("kbd:{n}"))),
            _ => bail!("usage: cls ipc osd test | camera on|off | airplane on|off | touchpad on|off | caps-lock on|off | fn-lock on|off | kbd-backlight <level>"),
        },
        "night-light" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "on" | "off" | "status") => ("night-light", Some(a.to_owned())),
            _ => bail!("usage: cls ipc night-light [toggle|on|off|status]"),
        },
        "mode" => match arg.unwrap_or("status") {
            a @ ("normal" | "off" | "low-power" | "gaming" | "toggle-low-power" | "toggle-gaming" | "status") => {
                ("mode", Some(a.to_owned()))
            }
            _ => bail!("usage: cls ipc mode low-power|gaming|normal|off|toggle-low-power|toggle-gaming|status"),
        },
        "theme" => match args {
            ["theme", "matugen"] => ("theme", Some("matugen".to_owned())),
            ["theme", "mode", m @ ("system" | "auto" | "dark" | "light" | "toggle")] => {
                ("theme", Some(format!("mode:{m}")))
            }
            _ => bail!("usage: cls ipc theme matugen | mode <system|auto|dark|light|toggle>"),
        },
        "media" => match arg {
            Some(a @ ("play-pause" | "play" | "pause" | "next" | "previous" | "stop")) => ("media", Some(a.to_owned())),
            _ => bail!("usage: cls ipc media play-pause|play|pause|next|previous|stop"),
        },
        "overview" => match arg.unwrap_or("toggle") {
            a @ ("toggle" | "open" | "close") => ("overview", Some(a.to_owned())),
            _ => bail!("usage: cls ipc overview [toggle|open|close]"),
        },
        "reload" | "quit" => (action, None),
        other => bail!(
            "unknown ipc action {other:?} (expected launcher, overview, switcher, zones, dock, displays, notifications, clipboard, control-center, audio, brightness, touchpad, power-profile, mode, osd, night-light, theme, media, power-menu, processes, notepad, dash, reload or quit)"
        ),
    };
    let app = gio::Application::new(Some(shell::APP_ID), gio::ApplicationFlags::IS_LAUNCHER);
    app.register(gio::Cancellable::NONE).context("connecting to the session bus")?;
    if !app.is_remote() {
        bail!("the shell is not running (start it with `cls run`)");
    }
    app.activate_action(name, param.as_deref().map(|p| p.to_variant()).as_ref());
    if let Some(connection) = app.dbus_connection() {
        connection.flush_sync(gio::Cancellable::NONE).context("sending the request")?;
    }
    Ok(())
}

/// Start `cls-settings` with optional arguments: next to this binary first, then from PATH.
fn settings(extra_args: &[&str]) -> Result<()> {
    let sibling = self_exe().parent().map(|d| d.join("cls-settings"));
    let program = sibling.filter(|p| p.exists()).unwrap_or_else(|| PathBuf::from("cls-settings"));
    let err = exec(&program, extra_args);
    Err(err).with_context(|| format!("starting {}", program.display()))
}

/// Spawn `cls-settings` in the background (non-blocking), optionally jumping straight to a tab.
pub fn spawn_settings(page: Option<&str>) {
    let sibling = self_exe().parent().map(|d| d.join("cls-settings"));
    let program = sibling.filter(|p| p.exists()).unwrap_or_else(|| PathBuf::from("cls-settings"));
    let mut cmd = std::process::Command::new(program);
    if let Some(p) = page {
        cmd.args(["--page", p]);
    }
    let _ = cmd.spawn();
}

fn exec(program: &Path, args: &[&str]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(program).args(args).exec()
}

/// How Hyprland should start this binary in keybinds.
/// Path of this binary for starting another copy of it. After an update replaced the file
/// while the shell runs, Linux reports "<path> (deleted)"; the new file at the same path is
/// what we want then. Falls back to `cls` from PATH.
pub fn self_exe() -> PathBuf {
    match std::env::current_exe() {
        Ok(path) if path.exists() => path,
        Ok(path) => path
            .to_str()
            .and_then(|s| s.strip_suffix(" (deleted)"))
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("cls")),
        Err(_) => PathBuf::from("cls"),
    }
}

pub(crate) fn cls_command(config: &Config) -> String {
    if !config.hyprland.cls_command.trim().is_empty() {
        return config.hyprland.cls_command.trim().to_owned();
    }
    let path = self_exe();
    cls_hypr::lua::shell_quote(&path.to_string_lossy())
}

fn theme_link(terminal: Option<&str>) -> Result<()> {
    let config = load_config()?;
    let linked = matugen::link_app_themes(&config, terminal).map_err(anyhow::Error::msg)?;
    for path in linked {
        println!("linked {}", path.display());
    }
    Ok(())
}

fn generate(stdout: bool) -> Result<()> {
    let config = load_config()?;
    let lua = cls_hypr::lua::generate(&config, &cls_command(&config));
    if stdout {
        print!("{lua}");
        return Ok(());
    }
    let dir = cls_config::hypr_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join("cls.lua");
    std::fs::write(&path, lua).with_context(|| format!("writing {}", path.display()))?;
    println!("wrote {}", path.display());
    println!("\nIf you have not yet, add these lines to ~/.config/hypr/hyprland.lua:\n");
    print!("{}", cls_hypr::lua::LOADER);
    Ok(())
}

fn wallpaper(args: &[&str]) -> Result<()> {
    let (args, monitor) = match args {
        [rest @ .., "--monitor", m] => (rest, Some(m.to_string())),
        _ => (args, None),
    };
    let path = cls_config::config_path();
    let mut config = load_config()?;
    let dir = cls_config::expand_home(&config.wallpaper.directory);
    let current = |config: &Config| -> Option<String> {
        match &monitor {
            Some(m) => config.wallpaper.for_monitor(m).map(String::from),
            None => Some(config.wallpaper.default.clone()).filter(|d| !d.is_empty()),
        }
    };
    let chosen: PathBuf = match args {
        ["list"] => {
            for image in cls_config::wallpaper_images(&dir) {
                println!("{}", image.display());
            }
            return Ok(());
        }
        ["get"] => {
            println!("default: {}", config.wallpaper.default);
            for (m, p) in &config.wallpaper.monitors {
                println!("{m}: {p}");
            }
            return Ok(());
        }
        ["set", image] => {
            let image = cls_config::expand_home(image);
            std::fs::canonicalize(&image).with_context(|| format!("{} does not exist", image.display()))?
        }
        [step @ ("next" | "prev" | "random")] => {
            let images = cls_config::wallpaper_images(&dir);
            if images.is_empty() {
                bail!("no images in {} (wallpaper.directory)", dir.display());
            }
            let now = current(&config).map(|c| cls_config::expand_home(&c));
            let pos = now.and_then(|n| images.iter().position(|i| *i == n));
            let index = match (*step, pos) {
                ("next", Some(p)) => (p + 1) % images.len(),
                ("prev", Some(p)) => (p + images.len() - 1) % images.len(),
                ("random", _) => {
                    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                    let mut i = nanos.subsec_nanos() as usize % images.len();
                    if Some(i) == pos && images.len() > 1 {
                        i = (i + 1) % images.len();
                    }
                    i
                }
                _ => 0,
            };
            images[index].clone()
        }
        _ => bail!("usage: cls wallpaper set <image> | next | prev | random | list | get [--monitor <name>]"),
    };
    let value = chosen.to_string_lossy().into_owned();
    match &monitor {
        Some(m) => {
            config.wallpaper.monitors.insert(m.clone(), value.clone());
        }
        None => config.wallpaper.default = value.clone(),
    }
    config.save(&path)?;
    println!("{value}");
    Ok(())
}

fn config_init() -> Result<()> {
    let path = cls_config::config_path();
    if path.exists() {
        bail!("{} already exists; not overwriting it", path.display());
    }
    Config::default().save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}

fn config_show() -> Result<()> {
    print!("{}", load_config()?.to_toml()?);
    Ok(())
}

fn config_check() -> Result<()> {
    let path = cls_config::config_path();
    let (_, warnings) = Config::load(&path)?;
    if warnings.is_empty() {
        println!("{}: ok", path.display());
        Ok(())
    } else {
        for w in &warnings {
            println!("warning: {w}");
        }
        bail!("{} warning(s) in {}", warnings.len(), path.display())
    }
}

fn workspace(action: &str, n: &str) -> Result<()> {
    let n: u32 = n.parse().with_context(|| format!("{n:?} is not a workspace number"))?;
    let config = load_config()?;
    if n == 0 || n > config.workspaces.count.max(1) {
        bail!("workspace {n} is out of range 1..={}", config.workspaces.count.max(1));
    }
    let monitors = cls_hypr::monitors_all()?;
    let focused = monitors.iter().find(|m| m.focused).context("no focused monitor")?;
    let map = cls_hypr::workspaces::WorkspaceMap::new(&config.workspaces, monitors.iter().map(|m| m.name.as_str()));
    let id = cls_hypr::lua_string(&map.global(&focused.name, n).to_string());
    let expr = match action {
        "focus" => format!("hl.dsp.focus({{ workspace = {id}, on_current_monitor = {} }})", map.per_monitor),
        "move" => format!("hl.dsp.window.move({{ workspace = {id}, follow = {} }})", config.workspaces.move_follows),
        "move-silent" => format!("hl.dsp.window.move({{ workspace = {id}, follow = false }})"),
        other => bail!("unknown workspace action {other:?} (expected focus, move or move-silent)"),
    };
    cls_hypr::dispatch(&expr)?;
    Ok(())
}
