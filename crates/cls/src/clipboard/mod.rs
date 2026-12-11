//! Clipboard history: remembers what is copied (text and images), shows it in a panel
//! (SUPER + V), and puts a picked entry back on the clipboard.
//!
//! Copies a password manager marks as secret (`x-kde-passwordManagerHint`, used by
//! KeePassXC, Bitwarden and others) are never read. The history is kept in memory and, with
//! `clipboard.persist`, in `~/.local/state/cls/clipboard` (only readable by the user).

mod panel;
mod wl;

pub use panel::Panel;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use wayland_client::Proxy;
use wayland_client::backend::ObjectId;

use crate::services::Listeners;

/// Our own MIME type, so the shell can tell its own clipboard content from other apps'.
const OWN_MIME: &str = "application/x-cls-clipboard";
/// Set by password managers on copied secrets.
const SECRET_MIME: &str = "x-kde-passwordManagerHint";
/// Text types, best first.
const TEXT_MIMES: [&str; 6] = ["text/plain;charset=utf-8", "text/plain;charset=UTF-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
/// What text is offered as when the shell puts it back.
const OFFER_TEXT: [&str; 5] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
/// Images are kept in memory as their compressed bytes; beyond this, the oldest unpinned
/// images are forgotten.
const IMAGE_BUDGET: usize = 64 << 20;
/// A program that does not deliver what it offered within this time is ignored.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub enum ImageStorage {
    /// Held in RAM (newly copied before persisting, or when `persist = false` and unpinned).
    InMemory(glib::Bytes),
    /// Persisted in `~/.local/state/cls/clipboard/<id>.<ext>`; read on demand for paste or thumbnails.
    OnDisk(PathBuf),
}

#[derive(Debug, Clone)]
pub enum Content {
    Text(String),
    Image { mime: String, storage: ImageStorage, size: usize, hash: u64 },
}

impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Content::Text(a), Content::Text(b)) => a == b,
            (
                Content::Image { mime: m1, size: s1, hash: h1, .. },
                Content::Image { mime: m2, size: s2, hash: h2, .. },
            ) => m1 == m2 && s1 == s2 && h1 == h2,
            _ => false,
        }
    }
}

impl Content {
    fn size(&self) -> usize {
        match self {
            Content::Text(t) => t.len(),
            Content::Image { size, .. } => *size,
        }
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Content::Image { .. })
    }

    fn image_bytes(&self) -> Option<glib::Bytes> {
        let Content::Image { storage, .. } = self else { return None };
        match storage {
            ImageStorage::InMemory(bytes) => Some(bytes.clone()),
            ImageStorage::OnDisk(path) => std::fs::read(path).ok().map(glib::Bytes::from_owned),
        }
    }
}

fn fnv1a_bytes(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn fnv1a_file(path: &std::path::Path) -> std::io::Result<(usize, u64)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut buf = [0u8; 32 * 1024];
    let mut total = 0usize;
    let mut h: u64 = 0xcbf29ce484222325;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n;
        for &b in &buf[..n] {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    Ok((total, h))
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u64,
    pub content: Rc<Content>,
    pub pinned: bool,
    /// When it was copied (Unix seconds).
    pub time: i64,
}

pub struct Service {
    this: Weak<Service>,
    config: RefCell<cls_config::Clipboard>,
    wl: RefCell<Option<Rc<wl::Wl>>>,
    watch: RefCell<Option<glib::SourceId>>,
    /// Newest first.
    entries: RefCell<Vec<Entry>>,
    next_id: Cell<u64>,
    /// The clipboard's current offer (destroyed when replaced).
    current: RefCell<Option<wl::Offer>>,
    /// What the shell itself has put on the clipboard, by source.
    serving: RefCell<HashMap<ObjectId, (wl::Source, Rc<Content>)>>,
    /// Bumped on every clipboard change, so a slow read of older content is dropped.
    generation: Cell<u64>,
    /// Small images for the panel, made on first show.
    thumbnails: RefCell<HashMap<u64, gdk::Texture>>,
    save_pending: Cell<bool>,
    restore_pending: Cell<bool>,
    listeners: Listeners<()>,
}

thread_local! {
    static SERVICE: OnceCell<Rc<Service>> = const { OnceCell::new() };
}

pub fn get() -> Rc<Service> {
    SERVICE.with(|s| {
        s.get_or_init(|| {
            Rc::new_cyclic(|this| Service {
                this: this.clone(),
                config: RefCell::new(cls_config::Clipboard { enabled: false, ..Default::default() }),
                wl: RefCell::default(),
                watch: RefCell::default(),
                entries: RefCell::default(),
                next_id: Cell::new(1),
                current: RefCell::default(),
                serving: RefCell::default(),
                generation: Cell::new(0),
                thumbnails: RefCell::default(),
                save_pending: Cell::new(false),
                restore_pending: Cell::new(false),
                listeners: Listeners::default(),
            })
        })
        .clone()
    })
}

impl Service {
    /// Apply the config: connect when enabled, disconnect (and forget) when not.
    pub fn set_config(&self, config: &cls_config::Clipboard) {
        let was = self.config.replace(config.clone());
        if config.enabled && !was.enabled {
            self.load();
            self.connect();
        } else if !config.enabled && was.enabled {
            self.disconnect();
            self.entries.borrow_mut().clear();
            self.thumbnails.borrow_mut().clear();
            self.changed();
            crate::memory::trim_later();
        } else if config.enabled {
            if was.persist != config.persist {
                self.queue_save();
            }
            self.trim();
        }
    }

    pub fn enabled(&self) -> bool {
        self.config.borrow().enabled
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.entries.borrow().clone()
    }

    /// Called after every change to the history.
    pub fn subscribe(&self, f: impl Fn(&()) -> bool + 'static) {
        self.listeners.add(&(), f);
    }

    fn changed(&self) {
        self.listeners.emit(&());
    }

    fn connect(&self) {
        if self.wl.borrow().is_some() {
            return;
        }
        let wl = match wl::Wl::connect() {
            Ok(wl) => Rc::new(wl),
            Err(e) => {
                eprintln!("cls: clipboard history is off: {e}");
                return;
            }
        };
        let weak = self.this.clone();
        let watch = glib_unix::unix_fd_add_local(wl.fd(), glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR, move |_, cond| {
            let Some(s) = weak.upgrade() else { return glib::ControlFlow::Break };
            if cond.intersects(glib::IOCondition::HUP | glib::IOCondition::ERR) {
                eprintln!("cls: the clipboard connection closed");
                s.watch.borrow_mut().take();
                s.disconnect();
                return glib::ControlFlow::Break;
            }
            s.pump();
            glib::ControlFlow::Continue
        });
        *self.wl.borrow_mut() = Some(wl);
        *self.watch.borrow_mut() = Some(watch);
        // Events may already be queued from connecting.
        let weak = self.this.clone();
        glib::idle_add_local_once(move || {
            if let Some(s) = weak.upgrade() {
                s.pump();
            }
        });
    }

    fn disconnect(&self) {
        if let Some(id) = self.watch.borrow_mut().take() {
            id.remove();
        }
        if let Some(offer) = self.current.borrow_mut().take() {
            offer.destroy();
        }
        for (_, (source, _)) in self.serving.borrow_mut().drain() {
            source.destroy();
        }
        self.wl.borrow_mut().take();
    }

    fn pump(&self) {
        let Some(wl) = self.wl.borrow().clone() else { return };
        let events = match wl.dispatch() {
            Ok(events) => events,
            Err(e) => {
                eprintln!("cls: clipboard: {e}");
                self.disconnect();
                return;
            }
        };
        for event in events {
            match event {
                wl::Event::Selection(selection) => self.selection(&wl, selection),
                wl::Event::Send(id, _mime, fd) => self.send(&id, fd),
                wl::Event::Cancelled(id) => {
                    if let Some((source, _)) = self.serving.borrow_mut().remove(&id) {
                        source.destroy();
                    }
                }
                wl::Event::Finished => {
                    eprintln!("cls: the compositor ended the clipboard connection");
                    self.disconnect();
                    return;
                }
            }
        }
        wl.flush();
    }

    fn selection(&self, wl: &Rc<wl::Wl>, selection: Option<(wl::Offer, Vec<String>)>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        if let Some(old) = self.current.borrow_mut().take() {
            old.destroy();
        }
        let Some((offer, mimes)) = selection else {
            // The app that owned the clipboard closed (or cleared it).
            self.restore_later();
            return;
        };
        let pick = pick_mime(&mimes, self.config.borrow().images);
        *self.current.borrow_mut() = Some(offer.clone());
        let Some((mime, image)) = pick else { return };
        let Some(fd) = wl.receive(&offer, &mime) else { return };
        let limit = self.config.borrow().max_entry_kb.max(1) as usize * 1024;
        let weak = self.this.clone();
        read_fd(fd, limit, move |data| {
            let (Some(s), Some(data)) = (weak.upgrade(), data) else { return };
            if s.generation.get() != generation || data.is_empty() {
                return;
            }
            let content = if image {
                let size = data.len();
                let hash = fnv1a_bytes(&data);
                Content::Image {
                    mime,
                    storage: ImageStorage::InMemory(glib::Bytes::from_owned(data)),
                    size,
                    hash,
                }
            } else {
                let text = String::from_utf8_lossy(&data).into_owned();
                if text.trim().is_empty() {
                    return;
                }
                Content::Text(text)
            };
            s.add(content);
        });
    }

    /// Put the newest entry back when the clipboard was emptied (`keep_on_close`). Waits a
    /// moment: a program that clears and then sets the clipboard should win.
    fn restore_later(&self) {
        if !self.config.borrow().keep_on_close || self.restore_pending.replace(true) {
            return;
        }
        let weak = self.this.clone();
        let generation = self.generation.get();
        glib::timeout_add_local_once(Duration::from_millis(150), move || {
            let Some(s) = weak.upgrade() else { return };
            s.restore_pending.set(false);
            if s.generation.get() != generation || s.current.borrow().is_some() {
                return;
            }
            let newest = s.entries.borrow().first().map(|e| e.content.clone());
            if let Some(content) = newest {
                s.offer(content);
            }
        });
    }

    /// Put `content` on the clipboard.
    fn offer(&self, content: Rc<Content>) {
        let Some(wl) = self.wl.borrow().clone() else { return };
        let mut mimes: Vec<&str> = match &*content {
            Content::Text(_) => OFFER_TEXT.to_vec(),
            Content::Image { mime, .. } => vec![mime.as_str()],
        };
        mimes.push(OWN_MIME);
        let source = wl.set_selection(&mimes);
        self.serving.borrow_mut().insert(source.id(), (source, content));
    }

    fn send(&self, id: &ObjectId, fd: OwnedFd) {
        let content = self.serving.borrow().get(id).map(|(_, c)| c.clone());
        let Some(content) = content else { return };
        let bytes = match &*content {
            Content::Text(t) => glib::Bytes::from(t.as_bytes()),
            Content::Image { .. } => {
                let Some(b) = content.image_bytes() else { return };
                b
            }
        };
        let stream = gio_unix::OutputStream::take_fd(fd);
        let keep = stream.clone();
        stream.write_all_async(bytes, glib::Priority::DEFAULT, gio::Cancellable::NONE, move |_| {
            let _ = keep.close(gio::Cancellable::NONE);
        });
    }

    fn add(&self, content: Content) {
        {
            let mut entries = self.entries.borrow_mut();
            // Copying something already in the history moves it to the top.
            let pinned = match entries.iter().position(|e| *e.content == content) {
                Some(i) => entries.remove(i).pinned,
                None => false,
            };
            let id = self.next_id.get();
            self.next_id.set(id + 1);
            entries.insert(0, Entry { id, content: Rc::new(content), pinned, time: glib::real_time() / 1_000_000 });
        }
        self.trim();
        self.queue_save();
        self.changed();
    }

    /// Drop the oldest unpinned entries over the limits.
    fn trim(&self) {
        let (max, budget) = (self.config.borrow().max_entries.max(1) as usize, IMAGE_BUDGET);
        let mut entries = self.entries.borrow_mut();
        let mut kept = 0;
        let mut image_bytes = 0;
        let before = entries.len();
        entries.retain(|e| {
            if e.pinned {
                return true;
            }
            kept += 1;
            if e.content.is_image() {
                image_bytes += e.content.size();
                if image_bytes > budget {
                    return false;
                }
            }
            kept <= max
        });
        if entries.len() != before {
            let ids: std::collections::HashSet<u64> = entries.iter().map(|e| e.id).collect();
            self.thumbnails.borrow_mut().retain(|id, _| ids.contains(id));
        }
    }

    /// Put an entry back on the clipboard and move it to the top.
    pub fn copy(&self, id: u64) {
        let content = {
            let mut entries = self.entries.borrow_mut();
            let Some(i) = entries.iter().position(|e| e.id == id) else { return };
            let mut entry = entries.remove(i);
            entry.time = glib::real_time() / 1_000_000;
            let content = entry.content.clone();
            entries.insert(0, entry);
            content
        };
        self.offer(content);
        self.queue_save();
        self.changed();
    }

    pub fn remove(&self, id: u64) {
        self.entries.borrow_mut().retain(|e| e.id != id);
        self.thumbnails.borrow_mut().remove(&id);
        self.queue_save();
        self.changed();
    }

    pub fn toggle_pin(&self, id: u64) {
        if let Some(e) = self.entries.borrow_mut().iter_mut().find(|e| e.id == id) {
            e.pinned = !e.pinned;
        }
        self.queue_save();
        self.changed();
    }

    /// Forget everything except pinned entries.
    pub fn clear(&self) {
        self.entries.borrow_mut().retain(|e| e.pinned);
        let ids: std::collections::HashSet<u64> = self.entries.borrow().iter().map(|e| e.id).collect();
        self.thumbnails.borrow_mut().retain(|id, _| ids.contains(id));
        self.queue_save();
        self.changed();
        crate::memory::trim_later();
    }

    /// Drop cached thumbnail textures (called when the clipboard panel closes).
    pub fn clear_thumbnails(&self) {
        self.thumbnails.borrow_mut().clear();
    }

    /// A small version of an image entry for the panel (made once while open, evicted on close).
    pub fn thumbnail(&self, entry: &Entry, max_w: u32, max_h: u32) -> Option<gdk::Texture> {
        if let Some(t) = self.thumbnails.borrow().get(&entry.id) {
            return Some(t.clone());
        }
        let data = entry.content.image_bytes()?;
        let full = gdk::Texture::from_bytes(&data).ok()?;
        let thumb = downscale(&full, max_w, max_h);
        self.thumbnails.borrow_mut().insert(entry.id, thumb.clone());
        Some(thumb)
    }

    // -----------------------------------------------------------------------------------
    // Saving
    // -----------------------------------------------------------------------------------

    fn dir() -> PathBuf {
        cls_config::state_dir().join("clipboard")
    }

    fn queue_save(&self) {
        if self.save_pending.replace(true) {
            return;
        }
        let weak = self.this.clone();
        glib::timeout_add_local_once(Duration::from_secs(2), move || {
            if let Some(s) = weak.upgrade() {
                s.save_pending.set(false);
                if let Err(e) = s.save() {
                    eprintln!("cls: saving the clipboard history failed: {e}");
                }
            }
        });
    }

    /// Everything (`persist`) or only pinned entries. Images are files next to the index.
    fn save(&self) -> std::io::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let persist = self.config.borrow().persist;
        let dir = Self::dir();
        let entries: Vec<Entry> = self.entries.borrow().iter().filter(|e| persist || e.pinned).cloned().collect();
        if entries.is_empty() && !dir.exists() {
            return Ok(());
        }
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let write = |path: &std::path::Path, bytes: &[u8]| -> std::io::Result<()> {
            let tmp = path.with_extension("tmp");
            let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
            std::io::Write::write_all(&mut f, bytes)?;
            std::fs::rename(&tmp, path)
        };
        let mut saved = SavedHistory::default();
        let mut images = std::collections::HashSet::new();
        let mut offloaded: Vec<(u64, PathBuf)> = Vec::new();
        for e in &entries {
            let mut s = SavedEntry { id: e.id, time: e.time, pinned: e.pinned, ..SavedEntry::default() };
            match &*e.content {
                Content::Text(t) => s.text = t.clone(),
                Content::Image { mime, storage, hash, .. } => {
                    let file = format!("{}.{}", e.id, mime.rsplit('/').next().unwrap_or("img").replace(|c: char| !c.is_ascii_alphanumeric(), ""));
                    let path = dir.join(&file);
                    match storage {
                        ImageStorage::InMemory(data) => {
                            if !path.exists() {
                                write(&path, data)?;
                            }
                            offloaded.push((e.id, path));
                        }
                        ImageStorage::OnDisk(src) => {
                            if !path.exists() && src.exists() {
                                std::fs::copy(src, &path)?;
                            }
                        }
                    }
                    images.insert(file.clone());
                    s.image = file;
                    s.mime = mime.clone();
                    s.hash = *hash;
                }
            }
            saved.entries.push(s);
        }
        // Keep any image file still actively being served on the Wayland selection.
        for (_, (_, c)) in self.serving.borrow().iter() {
            if let Content::Image { storage: ImageStorage::OnDisk(p), .. } = &**c
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
            {
                images.insert(name.to_owned());
            }
        }
        let text = toml::to_string(&saved).map_err(std::io::Error::other)?;
        write(&dir.join("history.toml"), text.as_bytes())?;
        // Replace persisted in-memory images with lazy disk-backed handles so idle clipboard
        // history doesn't hold tens of megabytes of PNGs in RAM.
        if !offloaded.is_empty() {
            let mut list = self.entries.borrow_mut();
            for (id, path) in offloaded {
                if let Some(entry) = list.iter_mut().find(|e| e.id == id)
                    && let Content::Image { mime, size, hash, storage: ImageStorage::InMemory(_) } = &*entry.content
                {
                    entry.content = Rc::new(Content::Image {
                        mime: mime.clone(),
                        storage: ImageStorage::OnDisk(path),
                        size: *size,
                        hash: *hash,
                    });
                }
            }
            crate::memory::trim_later();
        }
        // Images of forgotten entries.
        for f in std::fs::read_dir(&dir)?.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name != "history.toml" && !images.contains(&name) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        Ok(())
    }

    fn load(&self) {
        let dir = Self::dir();
        let Ok(text) = std::fs::read_to_string(dir.join("history.toml")) else { return };
        let Ok(saved) = toml::from_str::<SavedHistory>(&text) else {
            eprintln!("cls: the saved clipboard history could not be read; starting empty");
            return;
        };
        let mut entries = Vec::new();
        for s in saved.entries {
            let content = if !s.image.is_empty() {
                // Only plain file names; never follow a path out of the directory.
                if s.image.contains('/') {
                    continue;
                }
                let path = dir.join(&s.image);
                let (size, hash) = if s.hash != 0 {
                    let Ok(meta) = std::fs::metadata(&path) else { continue };
                    (meta.len() as usize, s.hash)
                } else {
                    let Ok(pair) = fnv1a_file(&path) else { continue };
                    pair
                };
                Content::Image {
                    mime: s.mime,
                    storage: ImageStorage::OnDisk(path),
                    size,
                    hash,
                }
            } else if !s.text.is_empty() {
                Content::Text(s.text)
            } else {
                continue;
            };
            entries.push(Entry { id: s.id, content: Rc::new(content), pinned: s.pinned, time: s.time });
        }
        let next = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        self.next_id.set(next.max(self.next_id.get()));
        *self.entries.borrow_mut() = entries;
        self.trim();
        self.changed();
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct SavedHistory {
    #[serde(default)]
    entries: Vec<SavedEntry>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SavedEntry {
    id: u64,
    time: i64,
    pinned: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    text: String,
    /// File name of the image, next to history.toml.
    #[serde(skip_serializing_if = "String::is_empty")]
    image: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    mime: String,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    hash: u64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// Which type to read: text if there is any, else an image (when `images`). None for
/// secrets, the shell's own content and types it cannot show.
fn pick_mime(mimes: &[String], images: bool) -> Option<(String, bool)> {
    if mimes.iter().any(|m| m == SECRET_MIME || m == OWN_MIME) {
        return None;
    }
    if let Some(m) = TEXT_MIMES.iter().find(|t| mimes.iter().any(|m| m == *t)) {
        return Some(((*m).to_owned(), false));
    }
    if !images {
        return None;
    }
    let image = mimes.iter().find(|m| *m == "image/png").or_else(|| mimes.iter().find(|m| m.starts_with("image/")))?;
    Some((image.clone(), true))
}

/// Read a pipe to the end without blocking the main loop. `done` gets None when the data
/// is larger than `limit`, the pipe fails, or the writer takes too long.
fn read_fd(fd: OwnedFd, limit: usize, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
    let stream = gio_unix::InputStream::take_fd(fd);
    let cancel = gio::Cancellable::new();
    let c = cancel.clone();
    // Firing after the read finished does nothing.
    glib::timeout_add_local_once(READ_TIMEOUT, move || c.cancel());
    fn step(stream: gio_unix::InputStream, mut buf: Vec<u8>, limit: usize, cancel: gio::Cancellable, done: Box<dyn FnOnce(Option<Vec<u8>>)>) {
        let c = cancel.clone();
        let s = stream.clone();
        stream.read_bytes_async(64 * 1024, glib::Priority::DEFAULT, Some(&cancel), move |result| match result {
            Ok(bytes) if bytes.is_empty() => done(Some(buf)),
            Ok(bytes) => {
                buf.extend_from_slice(&bytes);
                if buf.len() > limit {
                    done(None);
                } else {
                    step(s, buf, limit, c, done);
                }
            }
            Err(_) => done(None),
        });
    }
    step(stream, Vec::new(), limit, cancel, Box::new(done));
}

/// A copy of `texture` that fits in `max_w` x `max_h` (box filter). The full-size pixels
/// are only held while this runs.
fn downscale(texture: &gdk::Texture, max_w: u32, max_h: u32) -> gdk::Texture {
    let (w, h) = (texture.width().max(1) as u32, texture.height().max(1) as u32);
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64).min(1.0);
    if scale >= 1.0 {
        return texture.clone();
    }
    let (tw, th) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8Premultiplied);
    let (pixels, stride) = downloader.download_bytes();
    let out = box_filter(&pixels, w, h, stride, tw, th);
    gdk::MemoryTexture::new(tw as i32, th as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &glib::Bytes::from_owned(out), tw as usize * 4)
        .upcast()
}

/// Average the source pixels that fall into each target pixel (RGBA, 4 bytes per pixel).
fn box_filter(src: &[u8], w: u32, h: u32, stride: usize, tw: u32, th: u32) -> Vec<u8> {
    let mut out = vec![0u8; tw as usize * th as usize * 4];
    for ty in 0..th {
        let y0 = (ty as u64 * h as u64 / th as u64) as u32;
        let y1 = (((ty + 1) as u64 * h as u64).div_ceil(th as u64) as u32).clamp(y0 + 1, h);
        for tx in 0..tw {
            let x0 = (tx as u64 * w as u64 / tw as u64) as u32;
            let x1 = (((tx + 1) as u64 * w as u64).div_ceil(tw as u64) as u32).clamp(x0 + 1, w);
            let mut sum = [0u64; 4];
            for y in y0..y1 {
                let row = &src[y as usize * stride..];
                for x in x0..x1 {
                    let p = &row[x as usize * 4..x as usize * 4 + 4];
                    for c in 0..4 {
                        sum[c] += u64::from(p[c]);
                    }
                }
            }
            let n = u64::from((y1 - y0) * (x1 - x0));
            let o = (ty as usize * tw as usize + tx as usize) * 4;
            for c in 0..4 {
                out[o + c] = (sum[c] / n) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn picks_text_then_images_and_skips_secrets() {
        assert_eq!(pick_mime(&m(&["text/html", "text/plain", "UTF8_STRING"]), true), Some(("UTF8_STRING".into(), false)));
        assert_eq!(pick_mime(&m(&["text/plain;charset=utf-8", "text/plain"]), true), Some(("text/plain;charset=utf-8".into(), false)));
        assert_eq!(pick_mime(&m(&["text/html", "image/jpeg", "image/png"]), true), Some(("image/png".into(), true)));
        assert_eq!(pick_mime(&m(&["image/jpeg"]), false), None);
        assert_eq!(pick_mime(&m(&["text/plain", SECRET_MIME]), true), None);
        assert_eq!(pick_mime(&m(&["text/plain", OWN_MIME]), true), None);
        assert_eq!(pick_mime(&m(&["application/x-thing"]), true), None);
    }

    #[test]
    fn box_filter_averages() {
        // 2x2 -> 1x1: the average of four pixels.
        let src = [0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255];
        assert_eq!(box_filter(&src, 2, 2, 8, 1, 1), vec![127, 127, 127, 255]);
        // 3x1 -> 2x1 keeps every source pixel in some box.
        let src = [10, 0, 0, 0, 20, 0, 0, 0, 30, 0, 0, 0];
        assert_eq!(box_filter(&src, 3, 1, 12, 2, 1), vec![15, 0, 0, 0, 25, 0, 0, 0]);
    }
}
