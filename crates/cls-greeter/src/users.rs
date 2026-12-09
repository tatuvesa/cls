//! Discovers human login accounts from `/etc/passwd` and persists last-used user/session.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const CACHE_DIR: &str = "/var/cache/cls-greeter";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAccount {
    pub username: String,
    pub display_name: String,
    pub avatar: Option<PathBuf>,
}

impl UserAccount {
    pub fn initial(&self) -> String {
        self.display_name
            .chars()
            .next()
            .or_else(|| self.username.chars().next())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".into())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GreeterState {
    pub last_user: String,
    pub last_session: String,
}

impl GreeterState {
    pub fn path() -> PathBuf {
        PathBuf::from(CACHE_DIR).join("state.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        self.save_to(&Self::path());
    }

    pub fn save_to(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(text) = toml::to_string_pretty(self) {
            let tmp = path.with_extension("toml.tmp");
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(&tmp, path);
            }
        }
    }
}

pub fn discover() -> Vec<UserAccount> {
    let (uid_min, uid_max) = uid_bounds("/etc/login.defs");
    let text = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let mut users = parse_passwd(&text, uid_min, uid_max);
    for u in &mut users {
        u.avatar = find_avatar(&u.username);
    }
    users
}

fn find_avatar(username: &str) -> Option<PathBuf> {
    let candidates = [
        PathBuf::from(CACHE_DIR).join("avatars").join(username),
        PathBuf::from("/var/lib/AccountsService/icons").join(username),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn uid_bounds(login_defs_path: &str) -> (u32, u32) {
    let mut min = 1000u32;
    let mut max = 60000u32;
    let Ok(text) = fs::read_to_string(login_defs_path) else {
        return (min, max);
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        match (parts.next(), parts.next().and_then(|v| v.parse::<u32>().ok())) {
            (Some("UID_MIN"), Some(v)) => min = v,
            (Some("UID_MAX"), Some(v)) => max = v,
            _ => {}
        }
    }
    (min, max)
}

pub fn parse_passwd(text: &str, uid_min: u32, uid_max: u32) -> Vec<UserAccount> {
    let mut users = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 7 {
            continue;
        }
        let username = fields[0].trim();
        let Ok(uid) = fields[2].parse::<u32>() else { continue };
        let gecos = fields[4].split(',').next().unwrap_or("").trim();
        let shell = fields[6].trim();
        if username.is_empty() || username == "nobody" || username == "greeter" {
            continue;
        }
        if uid < uid_min || uid > uid_max {
            continue;
        }
        if shell.is_empty()
            || shell.ends_with("/nologin")
            || shell.ends_with("/false")
            || shell.ends_with("/halt")
            || shell.ends_with("/shutdown")
            || shell.ends_with("/sync")
        {
            continue;
        }
        let display_name = if gecos.is_empty() { username.to_owned() } else { gecos.to_owned() };
        users.push(UserAccount { username: username.to_owned(), display_name, avatar: None });
    }
    users.sort_by(|a, b| a.username.cmp(&b.username));
    users
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_system_accounts_and_parses_gecos() {
        let sample = "\
root:x:0:0:root:/root:/bin/bash
greeter:x:970:970:Greeter:/var/lib/greeter:/usr/bin/nologin
nobody:x:65534:65534:Nobody:/:/usr/bin/nologin
svc:x:1005:1005:Service:/srv:/sbin/nologin
alice:x:1000:1000:Alice Smith,Room 1,,:/home/alice:/bin/zsh
bob:x:1001:1001::/home/bob:/bin/bash
";
        let users = parse_passwd(sample, 1000, 60000);
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].username, "alice");
        assert_eq!(users[0].display_name, "Alice Smith");
        assert_eq!(users[0].initial(), "A");
        assert_eq!(users[1].username, "bob");
        assert_eq!(users[1].display_name, "bob");
    }

    #[test]
    fn state_round_trips() {
        let dir = std::env::temp_dir().join(format!("cls-greeter-state-{}", std::process::id()));
        let path = dir.join("state.toml");
        let st = GreeterState { last_user: "alice".into(), last_session: "hyprland".into() };
        st.save_to(&path);
        assert_eq!(GreeterState::load_from(&path), st);
        let _ = fs::remove_dir_all(dir);
    }
}
