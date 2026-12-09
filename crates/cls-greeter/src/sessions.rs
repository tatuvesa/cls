//! Discovers Wayland (and X11) login sessions from standard freedesktop directories.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionKind {
    Wayland,
    X11,
}

impl SessionKind {
    pub fn xdg_type(self) -> &'static str {
        match self {
            SessionKind::Wayland => "wayland",
            SessionKind::X11 => "x11",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub exec: Vec<String>,
    pub desktop_names: Vec<String>,
    pub kind: SessionKind,
}

impl Session {
    /// Environment variables passed to greetd's `start_session`.
    pub fn env(&self) -> Vec<String> {
        let mut env = vec![format!("XDG_SESSION_TYPE={}", self.kind.xdg_type())];
        if !self.desktop_names.is_empty() {
            env.push(format!("XDG_CURRENT_DESKTOP={}", self.desktop_names.join(":")));
            env.push(format!("XDG_SESSION_DESKTOP={}", self.desktop_names[0]));
        }
        env
    }
}

/// Discover all runnable sessions on the system, preferring Hyprland first.
pub fn discover() -> Vec<Session> {
    let dirs = [
        (Path::new("/usr/local/share/wayland-sessions"), SessionKind::Wayland),
        (Path::new("/usr/share/wayland-sessions"), SessionKind::Wayland),
        (Path::new("/usr/local/share/xsessions"), SessionKind::X11),
        (Path::new("/usr/share/xsessions"), SessionKind::X11),
    ];
    let mut sessions = discover_in(&dirs, executable_exists);
    if sessions.is_empty() {
        let cmd = if executable_exists("/usr/bin/start-hyprland") {
            "/usr/bin/start-hyprland"
        } else {
            "Hyprland"
        };
        sessions.push(Session {
            id: "hyprland".into(),
            name: "Hyprland".into(),
            exec: vec![cmd.into()],
            desktop_names: vec!["Hyprland".into()],
            kind: SessionKind::Wayland,
        });
    }
    sessions
}

pub fn discover_in(dirs: &[(&Path, SessionKind)], has_exec: impl Fn(&str) -> bool) -> Vec<Session> {
    let mut out = Vec::new();
    let mut seen_names = HashSet::new();

    for &(dir, kind) in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
            .collect();
        paths.sort();

        for path in paths {
            let Ok(text) = fs::read_to_string(&path) else { continue };
            let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or("session").to_owned();
            if let Some(session) = parse_desktop(&id, &text, kind, &has_exec) {
                let key = (session.name.to_lowercase(), session.kind);
                if seen_names.insert(key) {
                    out.push(session);
                }
            }
        }
    }

    // Prefer plain Hyprland first, then other Wayland sessions, then X11.
    out.sort_by_key(|s| {
        let is_plain_hypr = s.kind == SessionKind::Wayland && s.name.eq_ignore_ascii_case("hyprland");
        let is_any_hypr = s.kind == SessionKind::Wayland && s.name.to_lowercase().contains("hyprland");
        let rank = if is_plain_hypr {
            0
        } else if is_any_hypr {
            1
        } else if s.kind == SessionKind::Wayland {
            2
        } else {
            3
        };
        (rank, s.name.to_lowercase())
    });
    out
}

pub fn parse_desktop(
    id: &str,
    text: &str,
    kind: SessionKind,
    has_exec: impl Fn(&str) -> bool,
) -> Option<Session> {
    let mut in_entry = false;
    let mut name = None;
    let mut exec = None;
    let mut try_exec = None;
    let mut desktop_names = Vec::new();
    let mut hidden = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "Name" => name = Some(v.to_owned()),
            "Exec" => exec = Some(v.to_owned()),
            "TryExec" => try_exec = Some(v.to_owned()),
            "DesktopNames" => {
                desktop_names = v.split(';').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
            }
            "Hidden" | "NoDisplay" => {
                if v.eq_ignore_ascii_case("true") {
                    hidden = true;
                }
            }
            _ => {}
        }
    }

    if hidden {
        return None;
    }
    if let Some(te) = try_exec.as_deref().filter(|s| !s.is_empty()) {
        if !has_exec(te) {
            return None;
        }
    }
    let cmd = split_exec(&exec?);
    if cmd.is_empty() {
        return None;
    }
    let name = name.unwrap_or_else(|| id.to_owned());
    Some(Session { id: id.to_owned(), name, exec: cmd, desktop_names, kind })
}

/// Split a freedesktop `Exec=` line into argv, stripping `%` field codes.
pub fn split_exec(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = input.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;

    while let Some(c) = chars.next() {
        match c {
            '\\' if !in_single => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            other => cur.push(other),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out.into_iter()
        .filter(|arg| !(arg.len() == 2 && arg.starts_with('%') && arg.as_bytes()[1].is_ascii_alphabetic()))
        .collect()
}

fn executable_exists(program: &str) -> bool {
    let p = Path::new(program);
    if p.is_absolute() || program.contains('/') {
        return is_executable(p);
    }
    let path_var = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    std::env::split_paths(&path_var).any(|dir| is_executable(&dir.join(program)))
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyprland_and_filters_missing_try_exec() {
        let hypr = "\
[Desktop Entry]
Name=Hyprland
Exec=/usr/bin/start-hyprland
Type=Application
DesktopNames=Hyprland
";
        let uwsm = "\
[Desktop Entry]
Name=Hyprland (uwsm-managed)
Exec=uwsm start -e -D Hyprland hyprland.desktop
TryExec=uwsm
DesktopNames=Hyprland
";
        let s = parse_desktop("hyprland", hypr, SessionKind::Wayland, |_| true).unwrap();
        assert_eq!(s.name, "Hyprland");
        assert_eq!(s.exec, vec!["/usr/bin/start-hyprland"]);
        assert_eq!(
            s.env(),
            vec![
                "XDG_SESSION_TYPE=wayland",
                "XDG_CURRENT_DESKTOP=Hyprland",
                "XDG_SESSION_DESKTOP=Hyprland",
            ]
        );
        assert!(parse_desktop("hyprland-uwsm", uwsm, SessionKind::Wayland, |p| p != "uwsm").is_none());
        assert!(parse_desktop("hyprland-uwsm", uwsm, SessionKind::Wayland, |_| true).is_some());
    }

    #[test]
    fn splits_quoted_exec_and_drops_field_codes() {
        assert_eq!(
            split_exec(r#"/usr/bin/env "FOO=bar baz" start-hyprland %u"#),
            vec!["/usr/bin/env", "FOO=bar baz", "start-hyprland"]
        );
    }
}
