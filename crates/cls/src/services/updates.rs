//! Waiting package updates: the system's package manager (`checkupdates` on Arch, dnf, apt,
//! zypper), the AUR through paru or yay, and Flatpak. Checks run in a worker thread, and only
//! while a bar shows the `updates` widget. Nothing here installs anything: "Update all"
//! opens your terminal with the command, where you see and confirm what happens.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::Listeners;

/// A check that takes longer than this (a hanging mirror) is given up.
const COMMAND_TIMEOUT: &str = "180";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    System,
    Aur,
    Flatpak,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::System => "System",
            Source::Aur => "AUR",
            Source::Flatpak => "Flatpak",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub name: String,
    /// Installed version; empty when the tool does not say.
    pub from: String,
    pub to: String,
    pub source: Source,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub updates: Vec<Update>,
    pub checking: bool,
    /// When the last check finished (seconds since the epoch).
    pub checked: Option<i64>,
    /// What went wrong in the last check ("checkupdates is not installed", ...).
    pub errors: Vec<String>,
}

impl State {
    pub fn count(&self, source: Source) -> usize {
        self.updates.iter().filter(|u| u.source == source).count()
    }
}

pub struct Service {
    this: Weak<Service>,
    config: RefCell<cls_config::Updates>,
    state: RefCell<State>,
    listeners: Listeners<State>,
    timer: RefCell<Option<glib::SourceId>>,
    /// The count at the last check, to notify only when it grows.
    last_count: Cell<usize>,
}

thread_local! {
    static SERVICE: OnceCell<Rc<Service>> = const { OnceCell::new() };
}

pub fn get() -> Rc<Service> {
    SERVICE.with(|s| {
        s.get_or_init(|| {
            Rc::new_cyclic(|this| Service {
                this: this.clone(),
                config: RefCell::new(cls_config::Updates::default()),
                state: RefCell::default(),
                listeners: Listeners::default(),
                timer: RefCell::new(None),
                last_count: Cell::new(0),
            })
        })
        .clone()
    })
}

impl Service {
    /// Follow the state; the first listener starts the checks.
    pub fn subscribe(&self, f: impl Fn(&State) -> bool + 'static) {
        let current = self.state.borrow().clone();
        self.listeners.add(&current, f);
        self.ensure_timer();
    }

    pub fn set_config(&self, config: &cls_config::Updates) {
        if *self.config.borrow() == *config {
            return;
        }
        let interval_changed = self.config.borrow().interval_minutes != config.interval_minutes;
        *self.config.borrow_mut() = config.clone();
        if interval_changed && let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
        if self.state.borrow().checked.is_some() {
            self.check_now();
        }
        self.ensure_timer();
    }

    fn ensure_timer(&self) {
        if self.timer.borrow().is_some() {
            return;
        }
        if self.state.borrow().checked.is_none() && !self.state.borrow().checking {
            // Not right at login, when the network may not be up yet.
            let weak = self.this.clone();
            glib::timeout_add_local_once(Duration::from_secs(20), move || {
                if let Some(s) = weak.upgrade()
                    && s.state.borrow().checked.is_none()
                {
                    s.check_now();
                }
            });
        }
        let minutes = self.config.borrow().interval_minutes.max(15);
        let weak = self.this.clone();
        let timer = glib::timeout_add_local(Duration::from_secs(u64::from(minutes) * 60), move || {
            let Some(s) = weak.upgrade() else { return glib::ControlFlow::Break };
            // Drop listeners whose widgets are gone; with none left, stop checking.
            let state = s.state.borrow().clone();
            s.listeners.emit(&state);
            if s.listeners.is_empty() {
                s.timer.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            if !crate::modes::is_background_paused() {
                s.check_now();
            }
            glib::ControlFlow::Continue
        });
        *self.timer.borrow_mut() = Some(timer);
    }

    pub fn check_now(&self) {
        if self.state.borrow().checking {
            return;
        }
        self.state.borrow_mut().checking = true;
        self.emit();
        let config = self.config.borrow().clone();
        let weak = self.this.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || check(&config)).await;
            let Some(s) = weak.upgrade() else { return };
            let (updates, errors) = result.unwrap_or_else(|_| (Vec::new(), vec!["The check crashed".into()]));
            let count = updates.len();
            {
                let mut state = s.state.borrow_mut();
                state.updates = updates;
                state.errors = errors;
                state.checking = false;
                state.checked = glib::DateTime::now_local().ok().map(|d| d.to_unix());
            }
            let before = s.last_count.replace(count);
            if count > before && s.config.borrow().notify {
                s.notify(count);
            }
            s.emit();
        });
    }

    fn emit(&self) {
        let state = self.state.borrow().clone();
        self.listeners.emit(&state);
    }

    fn notify(&self, count: usize) {
        let state = self.state.borrow();
        let mut names: Vec<&str> = state.updates.iter().take(6).map(|u| u.name.as_str()).collect();
        if state.updates.len() > names.len() {
            names.push("…");
        }
        let summary = if count == 1 { "1 update available".to_owned() } else { format!("{count} updates available") };
        send_notification(&summary, &names.join(", "));
    }

    /// Open the terminal running the update command; check again when it closes.
    pub fn update_all(&self, terminal: &str) {
        let config = self.config.borrow().clone();
        let command = if config.command.trim().is_empty() { auto_command(&config) } else { Some(config.command.trim().to_owned()) };
        let Some(command) = command else {
            send_notification("No update command", "Set one under Settings → Widgets → Updates");
            return;
        };
        let script = format!("{command}; echo; printf 'Done. Press Enter to close. '; read _");
        let line = format!("{terminal} sh -c {}", cls_hypr::lua::shell_quote(&script));
        let Some(argv) = glib::shell_parse_argv(&line).ok() else { return };
        let argv: Vec<&std::ffi::OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
        match gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
            Ok(child) => {
                let weak = self.this.clone();
                child.wait_async(gio::Cancellable::NONE, move |_| {
                    if let Some(s) = weak.upgrade() {
                        s.check_now();
                    }
                });
            }
            Err(e) => send_notification("Could not open the terminal", &e.to_string()),
        }
    }
}

fn send_notification(summary: &str, body: &str) {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let args = (
        "CLS",
        0u32,
        "software-update-available-symbolic",
        summary,
        body,
        Vec::<String>::new(),
        HashMap::<String, glib::Variant>::new(),
        8000i32,
    )
        .to_variant();
    conn.call(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&args),
        Some(glib::VariantTy::new("(u)").expect("valid type")),
        gio::DBusCallFlags::NO_AUTO_START,
        2000,
        gio::Cancellable::NONE,
        |_| {},
    );
}

// ---- the checks (worker thread) ----

fn which(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(bin)).find(|p| p.is_file())
}

/// Run a command with a time limit; its stdout, unless it could not run at all.
fn run(args: &[&str]) -> Result<(i32, String), String> {
    let mut command = if which("timeout").is_some() {
        let mut c = Command::new("timeout");
        c.arg(COMMAND_TIMEOUT).args(args);
        c
    } else {
        let mut c = Command::new(args[0]);
        c.args(&args[1..]);
        c
    };
    // Plain, untranslated output to parse.
    command.env("LC_ALL", "C").env("NO_COLOR", "1").stdin(std::process::Stdio::null());
    let out = command.output().map_err(|e| format!("{}: {e}", args[0]))?;
    let code = out.status.code().unwrap_or(-1);
    if code == 124 {
        return Err(format!("{} took too long", args[0]));
    }
    Ok((code, String::from_utf8_lossy(&out.stdout).into_owned()))
}

fn check(config: &cls_config::Updates) -> (Vec<Update>, Vec<String>) {
    let mut updates = Vec::new();
    let mut errors = Vec::new();
    let mut system = |result: Result<Vec<Update>, String>| match result {
        Ok(found) => updates.extend(found),
        Err(e) => errors.push(e),
    };
    if which("checkupdates").is_some() {
        // 0: updates, 2: none, anything else: failed (offline, ...).
        system(run(&["checkupdates", "--nocolor"]).and_then(|(code, out)| match code {
            0 | 2 => Ok(parse_arrows(&out, Source::System)),
            _ => Err("checkupdates failed (offline?)".into()),
        }));
    } else if which("pacman").is_some() {
        system(Err("Install pacman-contrib for checkupdates".into()));
    } else if which("dnf").is_some() {
        // 100: updates, 0: none.
        system(run(&["dnf", "check-update", "-q"]).and_then(|(code, out)| match code {
            0 | 100 => Ok(parse_dnf(&out)),
            _ => Err("dnf check-update failed".into()),
        }));
    } else if which("apt").is_some() {
        system(run(&["apt", "list", "--upgradable"]).map(|(_, out)| parse_apt(&out)));
    } else if which("zypper").is_some() {
        system(run(&["zypper", "--quiet", "--non-interactive", "list-updates"]).map(|(_, out)| parse_zypper(&out)));
    }
    if config.aur {
        let helper = ["paru", "yay"].into_iter().find(|h| which(h).is_some());
        if let Some(helper) = helper {
            match run(&[helper, "-Qua"]) {
                Ok((_, out)) => updates.extend(parse_arrows(&out, Source::Aur)),
                Err(e) => errors.push(e),
            }
        }
    }
    if config.flatpak && which("flatpak").is_some() {
        match run(&["flatpak", "remote-ls", "--updates", "--columns=application,version"]) {
            Ok((0, out)) => updates.extend(parse_flatpak(&out)),
            Ok(_) => errors.push("flatpak remote-ls failed (offline?)".into()),
            Err(e) => errors.push(e),
        }
    }
    updates.retain(|u| !config.ignore.iter().any(|i| i.trim() == u.name));
    updates.sort_by(|a, b| (a.source, &a.name).cmp(&(b.source, &b.name)));
    updates.dedup_by(|a, b| a.source == b.source && a.name == b.name);
    (updates, errors)
}

/// The command "Update all" runs when none is set.
fn auto_command(config: &cls_config::Updates) -> Option<String> {
    let system = if which("paru").is_some() {
        Some("paru -Syu")
    } else if which("yay").is_some() {
        Some("yay -Syu")
    } else if which("pacman").is_some() {
        Some("sudo pacman -Syu")
    } else if which("dnf").is_some() {
        Some("sudo dnf upgrade")
    } else if which("apt").is_some() {
        Some("sudo apt update && sudo apt upgrade")
    } else if which("zypper").is_some() {
        Some("sudo zypper update")
    } else {
        None
    };
    let flatpak = (config.flatpak && which("flatpak").is_some()).then_some("flatpak update");
    match (system, flatpak) {
        (Some(s), Some(f)) => Some(format!("{s}; {f}")),
        (s, f) => s.or(f).map(str::to_owned),
    }
}

fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `name old -> new` (checkupdates, paru -Qua, yay -Qua).
fn parse_arrows(out: &str, source: Source) -> Vec<Update> {
    out.lines()
        .filter_map(|line| {
            let line = strip_ansi(line);
            let mut words = line.split_whitespace();
            let (name, from, arrow, to) = (words.next()?, words.next()?, words.next()?, words.next()?);
            if arrow != "->" || words.next().is_some_and(|w| w.contains("ignored")) {
                return None;
            }
            Some(Update { name: name.into(), from: from.into(), to: to.into(), source })
        })
        .collect()
}

/// `name.arch  version  repo` until a blank line (dnf check-update).
fn parse_dnf(out: &str) -> Vec<Update> {
    out.lines()
        .map(str::trim)
        .skip_while(|l| l.is_empty())
        .take_while(|l| !l.is_empty() && !l.starts_with("Obsoleting"))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (name, version, _repo) = (words.next()?, words.next()?, words.next()?);
            let name = name.rsplit_once('.').map_or(name, |(n, _)| n);
            Some(Update { name: name.into(), from: String::new(), to: version.into(), source: Source::System })
        })
        .collect()
}

/// `name/suite version arch [upgradable from: old]` (apt list --upgradable).
fn parse_apt(out: &str) -> Vec<Update> {
    out.lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once('/')?;
            let mut words = rest.split_whitespace();
            let (_suite, version) = (words.next()?, words.next()?);
            let from = line.split("upgradable from: ").nth(1).map(|s| s.trim_end_matches(']').trim().to_owned()).unwrap_or_default();
            Some(Update { name: name.into(), from, to: version.into(), source: Source::System })
        })
        .collect()
}

/// `v | repo | name | current | available | arch` (zypper list-updates).
fn parse_zypper(out: &str) -> Vec<Update> {
    out.lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split('|').map(str::trim).collect();
            if cols.len() < 6 || cols[0] != "v" {
                return None;
            }
            Some(Update { name: cols[2].into(), from: cols[3].into(), to: cols[4].into(), source: Source::System })
        })
        .collect()
}

/// `app.id<TAB>version` (flatpak remote-ls --updates --columns=application,version).
fn parse_flatpak(out: &str) -> Vec<Update> {
    out.lines()
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let name = cols.next()?.trim();
            if name.is_empty() || name.eq_ignore_ascii_case("application id") {
                return None;
            }
            let to = cols.next().unwrap_or("").trim();
            Some(Update { name: name.into(), from: String::new(), to: to.into(), source: Source::Flatpak })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pacman_style() {
        let out = "linux 6.9.1.arch1-1 -> 6.9.2.arch1-1\n\x1b[1mmesa\x1b[0m 1:24.1.0-1 -> 1:24.1.1-1\nfoo 1 -> 2 [ignored]\n\nbroken line\n";
        let u = parse_arrows(out, Source::System);
        assert_eq!(u.len(), 2);
        assert_eq!(u[1], Update { name: "mesa".into(), from: "1:24.1.0-1".into(), to: "1:24.1.1-1".into(), source: Source::System });
    }

    #[test]
    fn parses_dnf() {
        let out = "\nfirefox.x86_64   126.0-1.fc40   updates\nkernel.x86_64  6.8.10-300.fc40  updates\n\nObsoleting Packages\nold.noarch 1 updates\n";
        let u = parse_dnf(out);
        assert_eq!(u.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(), ["firefox", "kernel"]);
        assert_eq!(u[0].to, "126.0-1.fc40");
    }

    #[test]
    fn parses_apt() {
        let out = "Listing...\nlibc6/noble-updates 2.39-0ubuntu8.2 amd64 [upgradable from: 2.39-0ubuntu8.1]\n";
        let u = parse_apt(out);
        assert_eq!(u, [Update { name: "libc6".into(), from: "2.39-0ubuntu8.1".into(), to: "2.39-0ubuntu8.2".into(), source: Source::System }]);
    }

    #[test]
    fn parses_zypper_and_flatpak() {
        let z = "S | Repository | Name | Current Version | Available Version | Arch\n--+---\nv | Main | vim | 9.0 | 9.1 | x86_64\n";
        assert_eq!(parse_zypper(z)[0].name, "vim");
        let f = "Application ID\tVersion\norg.mozilla.firefox\t126.0\ncom.valvesoftware.Steam\t\n";
        let u = parse_flatpak(f);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].to, "126.0");
        assert_eq!(u[1].source, Source::Flatpak);
    }
}
