//! Laptop camera enable/disable watcher for the OSD.
//!
//! Hardware camera kill-switches work differently across laptop vendors on Linux:
//! 1. UVC E-shutter (`V4L2_CID_PRIVACY` on `/dev/video*`) — instant wake via `POLLPRI` +
//!    `VIDIOC_SUBSCRIBE_EVENT` (`V4L2_EVENT_CTRL`).
//! 2. Platform ACPI sysfs (`camera_power`, e.g. `ideapad_acpi` on Lenovo Legion / IdeaPad).
//! 3. USB hardware disconnect (`/sys/class/video4linux/video*` disappearing and reappearing).
//!
//! We monitor all three without spawning external tools, track per-signal deltas so one
//! static signal never masks another, and deduplicate simultaneous transitions.

use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use gtk4::glib;

use crate::osd::Osd;

// Verified against <linux/videodev2.h> on Linux (x86_64/aarch64):
const V4L2_CID_PRIVACY: u32 = 0x009a_0910;
const V4L2_EVENT_CTRL: u32 = 3;
const VIDIOC_G_CTRL: usize = 0xc008_561b;
const VIDIOC_SUBSCRIBE_EVENT: usize = 0x4020_565a;
const VIDIOC_DQEVENT: usize = 0x8088_5659;

const O_NONBLOCK: i32 = 0x800;
const POLLPRI: i16 = 0x0002;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

#[repr(C)]
struct V4l2Control {
    id: u32,
    value: i32,
}

#[repr(C)]
struct V4l2EventSubscription {
    type_: u32,
    id: u32,
    flags: u32,
    reserved: [u32; 5],
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn ioctl(fd: i32, request: usize, ...) -> i32;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

/// Start the background camera kill-switch watcher and route changes to `osd`.
pub fn start(osd: Rc<Osd>) {
    let (tx, rx) = async_channel::unbounded::<bool>();
    let _ = thread::Builder::new().name("cls-camera".into()).spawn(move || watch_loop(tx));

    let weak = Rc::downgrade(&osd);
    glib::spawn_future_local(async move {
        while let Ok(enabled) = rx.recv().await {
            let Some(osd) = weak.upgrade() else { break };
            osd.show_camera(enabled);
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Snapshot {
    has_video: bool,
    /// `Some(true)` = privacy shutter closed (camera disabled), `Some(false)` = open (enabled).
    v4l2_privacy: Option<bool>,
    /// `Some(true)` = ACPI `camera_power` on, `Some(false)` = off.
    acpi_power: Option<bool>,
}

struct CameraTracker {
    prev: Option<Snapshot>,
    last_emitted: Option<(bool, Instant)>,
}

impl CameraTracker {
    fn new() -> Self {
        Self { prev: None, last_emitted: None }
    }

    fn step(&mut self, snap: Snapshot, now: Instant) -> Option<bool> {
        let Some(prev) = self.prev else {
            self.prev = Some(snap);
            return None;
        };
        self.prev = Some(snap);

        // Evaluate independent hardware signals in priority order.
        let changed = match (prev.v4l2_privacy, snap.v4l2_privacy) {
            (Some(old), Some(new)) if old != new => Some(!new),
            _ => match (prev.acpi_power, snap.acpi_power) {
                (Some(old), Some(new)) if old != new => Some(new),
                _ if prev.has_video != snap.has_video => Some(snap.has_video),
                _ => None,
            },
        }?;

        if let Some((last_val, at)) = self.last_emitted
            && last_val == changed
            && now.duration_since(at) < Duration::from_millis(600)
        {
            return None;
        }
        self.last_emitted = Some((changed, now));
        Some(changed)
    }
}

struct PrivacyHandle {
    file: File,
    subscribed: bool,
}

impl PrivacyHandle {
    fn open_any(devices: &[PathBuf]) -> Option<Self> {
        for dev in devices {
            let Ok(file) = OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(dev) else {
                continue;
            };
            if read_v4l2_privacy(&file).is_none() {
                continue;
            }
            let subscribed = subscribe_v4l2_privacy(&file);
            return Some(Self { file, subscribed });
        }
        None
    }

    fn read(&self) -> Option<bool> {
        read_v4l2_privacy(&self.file)
    }
}

fn read_v4l2_privacy(file: &File) -> Option<bool> {
    let mut ctrl = V4l2Control { id: V4L2_CID_PRIVACY, value: 0 };
    let rc = unsafe { ioctl(file.as_raw_fd(), VIDIOC_G_CTRL, &mut ctrl) };
    (rc == 0).then_some(ctrl.value != 0)
}

fn subscribe_v4l2_privacy(file: &File) -> bool {
    let sub = V4l2EventSubscription {
        type_: V4L2_EVENT_CTRL,
        id: V4L2_CID_PRIVACY,
        flags: 0,
        reserved: [0; 5],
    };
    unsafe { ioctl(file.as_raw_fd(), VIDIOC_SUBSCRIBE_EVENT, &sub) == 0 }
}

fn drain_v4l2_events(file: &File) {
    let mut buf = [0u8; 136];
    for _ in 0..8 {
        let rc = unsafe { ioctl(file.as_raw_fd(), VIDIOC_DQEVENT, buf.as_mut_ptr()) };
        if rc != 0 {
            break;
        }
    }
}

fn watch_loop(tx: async_channel::Sender<bool>) {
    let power_paths = find_camera_power_paths();
    let mut tracker = CameraTracker::new();
    let mut privacy_handle: Option<PrivacyHandle> = None;

    loop {
        let devices = list_video_devices();
        let has_video = !devices.is_empty();

        if !has_video {
            privacy_handle = None;
        } else if privacy_handle.is_none() {
            privacy_handle = PrivacyHandle::open_any(&devices);
        }

        let v4l2_privacy = privacy_handle.as_ref().and_then(PrivacyHandle::read);
        if has_video && privacy_handle.is_some() && v4l2_privacy.is_none() {
            // Device handle went stale (e.g. after suspend/resume or USB replug).
            privacy_handle = None;
        }

        let acpi_power = read_camera_power(&power_paths);
        let snap = Snapshot { has_video, v4l2_privacy, acpi_power };

        if let Some(enabled) = tracker.step(snap, Instant::now())
            && tx.send_blocking(enabled).is_err()
        {
            break;
        }

        // Wait for instant V4L2 privacy events when subscribed, otherwise sleep lightly.
        let wait_ms = if has_video || !power_paths.is_empty() { 500 } else { 1500 };
        if let Some(ref handle) = privacy_handle
            && handle.subscribed
        {
            let mut pfd = PollFd { fd: handle.file.as_raw_fd(), events: POLLPRI, revents: 0 };
            let rc = unsafe { poll(&mut pfd, 1, wait_ms) };
            if rc > 0 {
                if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                    privacy_handle = None;
                } else if (pfd.revents & POLLPRI) != 0 {
                    drain_v4l2_events(&handle.file);
                }
            }
        } else {
            thread::sleep(Duration::from_millis(wait_ms as u64));
        }
    }
}

fn list_video_devices() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir("/sys/class/video4linux") else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("video"))
        .collect();
    names.sort_by_key(|n| n.trim_start_matches("video").parse::<u32>().unwrap_or(u32::MAX));
    names.into_iter().map(|n| Path::new("/dev").join(n)).filter(|p| p.exists()).collect()
}

fn find_camera_power_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(drivers) = fs::read_dir("/sys/bus/platform/drivers") {
        for drv in drivers.flatten() {
            if let Ok(devs) = fs::read_dir(drv.path()) {
                for dev in devs.flatten() {
                    let candidate = dev.path().join("camera_power");
                    if candidate.is_file() {
                        paths.push(candidate);
                    }
                }
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

fn read_camera_power(paths: &[PathBuf]) -> Option<bool> {
    for p in paths {
        if let Ok(text) = fs::read_to_string(p) {
            match text.trim() {
                "0" => return Some(false),
                "1" => return Some(true),
                _ => {}
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_emits_only_on_transitions_and_deduplicates() {
        let mut t = CameraTracker::new();
        let t0 = Instant::now();

        // Initial baseline never pops an OSD.
        assert_eq!(t.step(Snapshot { has_video: true, v4l2_privacy: Some(false), acpi_power: Some(false) }, t0), None);

        // V4L2 privacy shutter closes (0 -> 1) even if acpi_power stays 0.
        assert_eq!(
            t.step(Snapshot { has_video: true, v4l2_privacy: Some(true), acpi_power: Some(false) }, t0 + Duration::from_secs(1)),
            Some(false)
        );
        // Same state does not re-emit.
        assert_eq!(
            t.step(Snapshot { has_video: true, v4l2_privacy: Some(true), acpi_power: Some(false) }, t0 + Duration::from_secs(2)),
            None
        );
        // V4L2 privacy shutter opens (1 -> 0).
        assert_eq!(
            t.step(Snapshot { has_video: true, v4l2_privacy: Some(false), acpi_power: Some(false) }, t0 + Duration::from_secs(3)),
            Some(true)
        );

        // ACPI camera_power toggle (0 -> 1 -> 0).
        assert_eq!(
            t.step(Snapshot { has_video: true, v4l2_privacy: Some(false), acpi_power: Some(true) }, t0 + Duration::from_secs(5)),
            Some(true)
        );
        // Duplicate "disabled" from ACPI + USB disconnect within 600ms emits once.
        assert_eq!(
            t.step(Snapshot { has_video: true, v4l2_privacy: Some(false), acpi_power: Some(false) }, t0 + Duration::from_secs(6)),
            Some(false)
        );
        assert_eq!(
            t.step(Snapshot { has_video: false, v4l2_privacy: None, acpi_power: Some(false) }, t0 + Duration::from_millis(6200)),
            None
        );
        // USB reconnect later emits enabled.
        assert_eq!(
            t.step(Snapshot { has_video: true, v4l2_privacy: Some(false), acpi_power: Some(false) }, t0 + Duration::from_secs(8)),
            Some(true)
        );
    }
}
