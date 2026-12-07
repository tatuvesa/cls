//! The notes on disk.
//!
//! `$XDG_STATE_HOME/cls/notepad/` (readable only by you) holds `session.toml`, the tab list,
//! and `<id>.txt` for every scratch note. A file tab with unsaved changes gets an `<id>.txt`
//! copy too, so nothing typed is lost when the shell stops before you save.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Files bigger than this are not opened (a text view slows down long before).
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;

const UNTITLED: &str = "Untitled";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    id: u64,
    /// Empty for a scratch note named after its first line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "is_false")]
    dirty: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    cursor: i32,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Session {
    #[serde(default)]
    current: usize,
    #[serde(default)]
    tabs: Vec<Entry>,
}

#[derive(Debug, Clone)]
pub struct Tab {
    pub id: u64,
    /// A name given by hand; empty means "named after the first line" (scratch notes) or
    /// after the file.
    pub name: String,
    /// The file a file tab edits; `None` for a scratch note.
    pub path: Option<PathBuf>,
    pub text: String,
    /// A file tab whose text is not in the file yet.
    pub dirty: bool,
    /// Cursor offset in characters.
    pub cursor: i32,
    /// When the file was last read or written by us, to notice changes made elsewhere.
    pub mtime: Option<SystemTime>,
}

impl Tab {
    pub fn is_scratch(&self) -> bool {
        self.path.is_none()
    }

    /// The label on the tab, given the start of its text.
    pub fn title(&self, head: &str) -> String {
        if self.name.is_empty() { self.default_title(head) } else { self.name.clone() }
    }

    /// The label without a name of its own.
    pub fn default_title(&self, head: &str) -> String {
        if let Some(path) = &self.path {
            return path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| UNTITLED.into());
        }
        auto_title(head)
    }
}

/// A scratch note is called after its first line with text.
pub fn auto_title(text: &str) -> String {
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return UNTITLED.into();
    };
    let line = line.trim_start_matches(['#', '-', '*', '>', ' ']).trim();
    let line = if line.is_empty() { UNTITLED } else { line };
    const MAX: usize = 28;
    if line.chars().count() > MAX {
        let cut: String = line.chars().take(MAX - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_owned()
    }
}

pub struct Store {
    dir: PathBuf,
    pub tabs: Vec<Tab>,
    pub current: usize,
}

impl Store {
    /// The notes saved under `dir`; at least one (empty) tab.
    pub fn load(dir: PathBuf) -> Self {
        let session: Session = fs::read_to_string(dir.join("session.toml"))
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        let mut store = Store { dir, tabs: Vec::new(), current: 0 };
        let mut current = session.current;
        for (i, entry) in session.tabs.into_iter().enumerate() {
            let saved = fs::read_to_string(store.note_path(entry.id)).ok();
            let tab = match entry.path {
                None => Tab {
                    id: entry.id,
                    name: entry.title,
                    path: None,
                    text: saved.unwrap_or_default(),
                    dirty: false,
                    cursor: entry.cursor,
                    mtime: None,
                },
                Some(path) => {
                    let mtime = modified(&path);
                    match (entry.dirty, saved) {
                        // Unsaved changes from last time win over the file.
                        (true, Some(text)) => Tab {
                            id: entry.id,
                            name: entry.title,
                            path: Some(path),
                            text,
                            dirty: true,
                            cursor: entry.cursor,
                            mtime,
                        },
                        _ => match read_text(&path) {
                            Ok(text) => Tab {
                                id: entry.id,
                                name: entry.title,
                                path: Some(path),
                                text,
                                dirty: false,
                                cursor: entry.cursor,
                                mtime,
                            },
                            // Deleted or moved since: drop the tab.
                            Err(_) => {
                                if i < session.current {
                                    current = current.saturating_sub(1);
                                }
                                continue;
                            }
                        },
                    }
                }
            };
            store.tabs.push(tab);
        }
        if store.tabs.is_empty() {
            store.add_scratch();
        }
        store.current = current.min(store.tabs.len() - 1);
        store
    }

    fn note_path(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.txt"))
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn new_id(&self) -> u64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64);
        let max = self.tabs.iter().map(|t| t.id).max().unwrap_or(0);
        now.max(max + 1)
    }

    /// A new empty note after the current tab; returns its index.
    pub fn add_scratch(&mut self) -> usize {
        self.insert(Tab {
            id: self.new_id(),
            name: String::new(),
            path: None,
            text: String::new(),
            dirty: false,
            cursor: 0,
            mtime: None,
        })
    }

    fn insert(&mut self, tab: Tab) -> usize {
        let at = if self.tabs.is_empty() { 0 } else { (self.current + 1).min(self.tabs.len()) };
        self.tabs.insert(at, tab);
        self.current = at;
        at
    }

    /// Open `path` in a tab (the existing one if it is open already); returns its index.
    pub fn open_file(&mut self, path: &Path) -> Result<usize, String> {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref() == Some(path.as_path())) {
            self.current = i;
            return Ok(i);
        }
        let text = read_text(&path)?;
        // A fresh empty note in front is just replaced.
        if let Some(tab) = self.tabs.get(self.current)
            && tab.is_scratch()
            && tab.text.is_empty()
            && tab.name.is_empty()
            && self.tabs.len() == 1
        {
            let id = tab.id;
            self.tabs.clear();
            let _ = fs::remove_file(self.note_path(id));
        }
        Ok(self.insert(Tab {
            id: self.new_id(),
            name: String::new(),
            mtime: modified(&path),
            path: Some(path),
            text,
            dirty: false,
            cursor: 0,
        }))
    }

    /// Close a tab, deleting a scratch note's text. A new empty note replaces the last tab.
    pub fn close(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(index);
        let _ = fs::remove_file(self.note_path(tab.id));
        if self.tabs.is_empty() {
            self.current = 0;
            self.add_scratch();
            return;
        }
        if self.current > index || self.current >= self.tabs.len() {
            self.current = self.current.saturating_sub(1);
        }
    }

    pub fn rename(&mut self, index: usize, name: &str) {
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.name = name.trim().to_owned();
        }
    }

    /// Keep what is typed: a scratch note's text, or a copy of a file tab's unsaved text.
    pub fn save_note(&self, index: usize) -> io::Result<()> {
        let Some(tab) = self.tabs.get(index) else { return Ok(()) };
        let note = self.note_path(tab.id);
        if tab.is_scratch() || tab.dirty {
            self.ensure_dir()?;
            write_private(&note, tab.text.as_bytes())
        } else {
            match fs::remove_file(&note) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        }
    }

    /// Write a file tab's text to its file.
    pub fn save_file(&mut self, index: usize) -> io::Result<()> {
        let Some(tab) = self.tabs.get(index) else { return Ok(()) };
        let Some(path) = tab.path.clone() else { return Ok(()) };
        // In place, so the file keeps its permissions, owner, links.
        fs::write(&path, tab.text.as_bytes())?;
        let tab = &mut self.tabs[index];
        tab.dirty = false;
        tab.mtime = modified(&path);
        self.save_note(index)
    }

    /// Write the tab's text to `path` and make it a file tab for that file.
    pub fn save_as(&mut self, index: usize, path: &Path) -> io::Result<()> {
        let Some(tab) = self.tabs.get(index) else { return Ok(()) };
        fs::write(path, tab.text.as_bytes())?;
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let _ = fs::remove_file(self.note_path(tab.id));
        let tab = &mut self.tabs[index];
        tab.mtime = modified(&path);
        tab.path = Some(path);
        tab.name.clear();
        tab.dirty = false;
        Ok(())
    }

    /// Read a file tab's file again, dropping unsaved changes.
    pub fn reload(&mut self, index: usize) -> Result<(), String> {
        let Some(path) = self.tabs.get(index).and_then(|t| t.path.clone()) else { return Ok(()) };
        let text = read_text(&path)?;
        let tab = &mut self.tabs[index];
        tab.text = text;
        tab.dirty = false;
        tab.mtime = modified(&path);
        self.save_note(index).map_err(|e| e.to_string())
    }

    pub fn save_session(&self) -> io::Result<()> {
        let session = Session {
            current: self.current,
            tabs: self
                .tabs
                .iter()
                .map(|t| Entry {
                    id: t.id,
                    title: t.name.clone(),
                    path: t.path.clone(),
                    dirty: t.dirty,
                    cursor: t.cursor,
                })
                .collect(),
        };
        let text = toml::to_string(&session).map_err(io::Error::other)?;
        self.ensure_dir()?;
        write_private(&self.dir.join("session.toml"), text.as_bytes())
    }

    fn ensure_dir(&self) -> io::Result<()> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir)
    }

    /// Bring over the tabs of DMS's notepad (its `notepad-session.json` under `dms_dir`):
    /// its scratch notes become notes here, its files file tabs. Notes and files that are
    /// here already are skipped. Returns how many tabs were added.
    pub fn import_dms(&mut self, dms_dir: &Path) -> Result<usize, String> {
        let json = fs::read_to_string(dms_dir.join("notepad-session.json"))
            .map_err(|e| format!("No DMS notes found ({e})"))?;
        let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| format!("Unreadable DMS notes: {e}"))?;
        let Some(tabs) = value.get("tabs").and_then(|t| t.as_array()) else {
            return Err("No DMS notes found".into());
        };
        let mut added = 0;
        for tab in tabs {
            let Some(file) = tab.get("filePath").and_then(|p| p.as_str()).filter(|p| !p.is_empty()) else {
                continue;
            };
            let temporary = tab.get("isTemporary").and_then(|t| t.as_bool()).unwrap_or(false);
            let title = tab.get("title").and_then(|t| t.as_str()).unwrap_or("").trim();
            if temporary {
                // Relative to DMS's state folder; never follow it out of there.
                if Path::new(file).is_absolute() || file.split('/').any(|c| c == "..") {
                    continue;
                }
                let Ok(text) = read_text(&dms_dir.join(file)) else { continue };
                if text.trim().is_empty() || self.tabs.iter().any(|t| t.is_scratch() && t.text == text) {
                    continue;
                }
                let name = if title.is_empty() || title == UNTITLED || title == auto_title(&text) {
                    String::new()
                } else {
                    title.to_owned()
                };
                self.push(Tab {
                    id: self.new_id(),
                    name,
                    path: None,
                    text,
                    dirty: false,
                    cursor: 0,
                    mtime: None,
                });
            } else {
                let path = Path::new(file);
                let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
                if self.tabs.iter().any(|t| t.path.as_deref() == Some(path.as_path())) {
                    continue;
                }
                let Ok(text) = read_text(&path) else { continue };
                self.push(Tab {
                    id: self.new_id(),
                    name: String::new(),
                    mtime: modified(&path),
                    path: Some(path),
                    text,
                    dirty: false,
                    cursor: 0,
                });
            }
            added += 1;
        }
        if added > 0 {
            // An untouched empty note is not worth keeping next to the imported ones.
            if let Some(i) = self.tabs.iter().position(|t| t.is_scratch() && t.text.is_empty() && t.name.is_empty()) {
                self.close(i);
            }
            for i in 0..self.tabs.len() {
                self.save_note(i).map_err(|e| e.to_string())?;
            }
            self.save_session().map_err(|e| e.to_string())?;
        }
        Ok(added)
    }

    fn push(&mut self, tab: Tab) {
        self.tabs.push(tab);
        self.current = self.tabs.len() - 1;
    }
}

/// Where DMS keeps its state (`$XDG_STATE_HOME/dms`).
pub fn dms_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    base.join("dms")
}

/// Text of a file, refusing big and binary files.
pub fn read_text(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a file".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("Too big to open here ({} MB)", meta.len() / (1024 * 1024)));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| "Not a text file".into())
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Replace a file of ours whole, readable only by you.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_data()?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cls-notepad-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn starts_with_one_empty_note() {
        let dir = temp_dir();
        let store = Store::load(dir.join("notepad"));
        assert_eq!(store.tabs.len(), 1);
        assert!(store.tabs[0].is_scratch());
        assert_eq!(store.tabs[0].title(""), "Untitled");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn notes_survive_a_restart() {
        let dir = temp_dir();
        let notes = dir.join("notepad");
        let mut store = Store::load(notes.clone());
        store.tabs[0].text = "shopping\nmilk".into();
        let i = store.add_scratch();
        store.tabs[i].text = "second".into();
        store.rename(i, "  Ideas ");
        store.tabs[i].cursor = 3;
        for i in 0..store.tabs.len() {
            store.save_note(i).unwrap();
        }
        store.save_session().unwrap();
        let mode = fs::metadata(notes.join("session.toml")).unwrap().permissions();
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777, 0o600);

        let store = Store::load(notes);
        assert_eq!(store.tabs.len(), 2);
        assert_eq!(store.current, 1);
        assert_eq!(store.tabs[0].text, "shopping\nmilk");
        assert_eq!(store.tabs[0].title(&store.tabs[0].text), "shopping");
        assert_eq!(store.tabs[1].title(""), "Ideas");
        assert_eq!(store.tabs[1].cursor, 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_the_last_tab_leaves_an_empty_note() {
        let dir = temp_dir();
        let notes = dir.join("notepad");
        let mut store = Store::load(notes.clone());
        store.tabs[0].text = "gone".into();
        store.save_note(0).unwrap();
        let id = store.tabs[0].id;
        store.close(0);
        assert_eq!(store.tabs.len(), 1);
        assert!(store.tabs[0].text.is_empty());
        assert!(!notes.join(format!("{id}.txt")).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_open_once_and_unsaved_changes_are_kept() {
        let dir = temp_dir();
        let notes = dir.join("notepad");
        let file = dir.join("todo.md");
        fs::write(&file, "- one\n").unwrap();
        let mut store = Store::load(notes.clone());
        let i = store.open_file(&file).unwrap();
        // The empty note it started with was replaced.
        assert_eq!(store.tabs.len(), 1);
        assert_eq!(store.open_file(&file).unwrap(), i);
        assert_eq!(store.tabs[i].title(""), "todo.md");

        store.tabs[i].text = "- one\n- two\n".into();
        store.tabs[i].dirty = true;
        store.save_note(i).unwrap();
        store.save_session().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "- one\n");

        let mut store = Store::load(notes.clone());
        assert!(store.tabs[0].dirty);
        assert_eq!(store.tabs[0].text, "- one\n- two\n");
        store.save_file(0).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "- one\n- two\n");
        assert!(!notes.join(format!("{}.txt", store.tabs[0].id)).exists());

        // A file deleted since is dropped, leaving an empty note.
        store.save_session().unwrap();
        fs::remove_file(&file).unwrap();
        let store = Store::load(notes);
        assert_eq!(store.tabs.len(), 1);
        assert!(store.tabs[0].is_scratch());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_turns_a_note_into_a_file() {
        let dir = temp_dir();
        let notes = dir.join("notepad");
        let mut store = Store::load(notes.clone());
        store.tabs[0].text = "hello".into();
        store.save_note(0).unwrap();
        let id = store.tabs[0].id;
        let target = dir.join("hello.txt");
        store.save_as(0, &target).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "hello");
        assert!(!store.tabs[0].is_scratch());
        assert!(!notes.join(format!("{id}.txt")).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_binary_and_huge_files() {
        let dir = temp_dir();
        let bin = dir.join("x.bin");
        fs::write(&bin, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(read_text(&bin).unwrap_err(), "Not a text file");
        let big = dir.join("big.txt");
        let f = fs::File::create(&big).unwrap();
        f.set_len(MAX_FILE_BYTES + 1).unwrap();
        assert!(read_text(&big).unwrap_err().starts_with("Too big"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_dms_notes_once() {
        let dir = temp_dir();
        let dms = dir.join("dms");
        fs::create_dir_all(dms.join("notepad-files")).unwrap();
        fs::write(dms.join("notepad-files/untitled-1.txt"), "first note\nmore").unwrap();
        fs::write(dms.join("notepad-files/untitled-2.txt"), "").unwrap();
        fs::write(dms.join("notepad-files/untitled-3.txt"), "named").unwrap();
        let file = dir.join("plan.md");
        fs::write(&file, "# plan").unwrap();
        let outside = dir.join("secret.txt");
        fs::write(&outside, "nope").unwrap();
        let session = serde_json::json!({
            "currentTabIndex": 0,
            "tabs": [
                {"id": 1, "title": "Untitled", "filePath": "notepad-files/untitled-1.txt", "isTemporary": true},
                {"id": 2, "title": "Untitled", "filePath": "notepad-files/untitled-2.txt", "isTemporary": true},
                {"id": 3, "title": "Groceries", "filePath": "notepad-files/untitled-3.txt", "isTemporary": true},
                {"id": 4, "title": "plan.md", "filePath": file.to_str().unwrap(), "isTemporary": false},
                {"id": 5, "title": "x", "filePath": "../secret.txt", "isTemporary": true},
                {"id": 6, "title": "gone", "filePath": "/nonexistent/cls-test", "isTemporary": false}
            ]
        });
        fs::write(dms.join("notepad-session.json"), session.to_string()).unwrap();

        let notes = dir.join("notepad");
        let mut store = Store::load(notes.clone());
        assert_eq!(store.import_dms(&dms).unwrap(), 3);
        // The empty starting note made room for them.
        assert_eq!(store.tabs.len(), 3);
        assert_eq!(store.tabs[0].title(&store.tabs[0].text), "first note");
        assert_eq!(store.tabs[1].title(&store.tabs[1].text), "Groceries");
        assert_eq!(store.tabs[2].title(""), "plan.md");
        assert_eq!(store.import_dms(&dms).unwrap(), 0);

        let store = Store::load(notes);
        assert_eq!(store.tabs.len(), 3);
        assert_eq!(store.tabs[1].text, "named");
        assert!(Store::load(dir.join("other")).import_dms(&dir.join("missing")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn auto_titles() {
        assert_eq!(auto_title(""), "Untitled");
        assert_eq!(auto_title("\n\n  # Heading  \nbody"), "Heading");
        assert_eq!(auto_title("- item"), "item");
        let long = auto_title("a very long first line that keeps going and going");
        assert!(long.ends_with('…') && long.chars().count() <= 28);
    }
}
