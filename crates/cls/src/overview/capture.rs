//! Live Wayland window thumbnail capture for the Workspace Overview.
//!
//! Uses the standard Wayland staging protocols supported by Hyprland 0.57:
//! - `ext-foreign-toplevel-list-v1` (enumerate open windows)
//! - `ext-image-capture-source-v1` (create capture source per toplevel)
//! - `ext-image-copy-capture-v1` (copy frames into anonymous `/dev/shm` `wl_shm` buffers)
//!
//! Runs on a dedicated background thread ONLY while the overview is open in `Live` mode,
//! downscales frames off the main thread, and sends compact RGBA thumbnails over an
//! `async_channel`. Zero `unsafe` code; all `/dev/shm` files are unlinked immediately.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_registry,
    wl_shm::{self, Format as ShmFormat, WlShm},
    wl_shm_pool::WlShmPool,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options as CaptureOptions},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

static SHM_SEQ: AtomicU64 = AtomicU64::new(1);
static TOPLEVEL_SEQ: AtomicU64 = AtomicU64::new(1);

/// Downscaled RGBA8 thumbnail for one toplevel window.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub identifier: String,
    pub app_id: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Handle to a running capture worker thread. Dropping it stops the worker cleanly.
pub struct CaptureWorker {
    stop: Arc<AtomicBool>,
}

impl Drop for CaptureWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Start capturing live thumbnails for all open Wayland toplevels.
/// `max_dim`: maximum width or height of downscaled thumbnails in pixels.
/// `fps`: refresh rate (`0` = capture once on open and stop; `1..=15` = live refresh).
pub fn start(max_dim: u32, fps: u32) -> (CaptureWorker, async_channel::Receiver<CapturedFrame>) {
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = async_channel::bounded(64);
    let stop_bg = stop.clone();
    std::thread::spawn(move || {
        if let Err(e) = run_worker(stop_bg, tx, max_dim.clamp(160, 720), fps.min(15)) {
            eprintln!("cls: overview live capture unavailable: {e}");
        }
    });
    (CaptureWorker { stop }, rx)
}

struct ToplevelInfo {
    handle: ExtForeignToplevelHandleV1,
    identifier: String,
    app_id: String,
    title: String,
    closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameStatus {
    Pending,
    Ready,
    Failed,
}

struct SessionSlot {
    _source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
    width: u32,
    height: u32,
    format: Option<ShmFormat>,
    configured: bool,
    stopped: bool,
    shm: Option<ShmBuf>,
}

struct ShmBuf {
    file: File,
    pool: WlShmPool,
    buffer: WlBuffer,
    width: u32,
    height: u32,
    format: ShmFormat,
}

impl Drop for ShmBuf {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

#[derive(Default)]
struct WlState {
    toplevels: HashMap<u64, ToplevelInfo>,
    sessions: HashMap<u64, SessionSlot>,
    frame_status: HashMap<u64, FrameStatus>,
}

fn run_worker(
    stop: Arc<AtomicBool>,
    tx: async_channel::Sender<CapturedFrame>,
    max_dim: u32,
    fps: u32,
) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("Wayland connect failed: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<WlState>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();

    let shm: WlShm = globals.bind(&qh, 1..=2, ()).map_err(|_| "wl_shm unavailable")?;
    let list: ExtForeignToplevelListV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "ext_foreign_toplevel_list_v1 unavailable")?;
    let src_mgr: ExtForeignToplevelImageCaptureSourceManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "ext_foreign_toplevel_image_capture_source_manager_v1 unavailable")?;
    let cap_mgr: ExtImageCopyCaptureManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "ext_image_copy_capture_manager_v1 unavailable")?;

    let mut state = WlState::default();
    // Two roundtrips receive all initial toplevel handles and their identifier/title/app_id events.
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;

    let mut raw_buf: Vec<u8> = Vec::new();
    let interval = if fps == 0 {
        Duration::from_secs(3600)
    } else {
        Duration::from_millis((1000 / u64::from(fps.max(1))).max(60))
    };

    loop {
        if stop.load(Ordering::Relaxed) || tx.is_closed() {
            break;
        }
        let pass_start = Instant::now();

        // Ensure every live toplevel has an active capture session.
        let ids: Vec<u64> = state
            .toplevels
            .iter()
            .filter(|(_, t)| !t.closed)
            .map(|(id, _)| *id)
            .collect();
        let mut created_any = false;
        for id in &ids {
            if state.sessions.contains_key(id) {
                continue;
            }
            if let Some(tl) = state.toplevels.get(id) {
                let source = src_mgr.create_source(&tl.handle, &qh, ());
                let session = cap_mgr.create_session(&source, CaptureOptions::empty(), &qh, *id);
                state.sessions.insert(
                    *id,
                    SessionSlot {
                        _source: source,
                        session,
                        width: 0,
                        height: 0,
                        format: None,
                        configured: false,
                        stopped: false,
                        shm: None,
                    },
                );
                created_any = true;
            }
        }
        if created_any {
            let _ = queue.roundtrip(&mut state);
        }

        // Prune closed/stopped sessions.
        let dead: Vec<u64> = state
            .sessions
            .iter()
            .filter(|(id, s)| s.stopped || state.toplevels.get(id).is_none_or(|t| t.closed))
            .map(|(id, _)| *id)
            .collect();
        for id in dead {
            if let Some(s) = state.sessions.remove(&id) {
                s.session.destroy();
            }
        }

        // Capture one frame per configured session.
        let active_ids: Vec<u64> = state
            .sessions
            .iter()
            .filter(|(_, s)| s.configured && !s.stopped && s.width > 0 && s.height > 0 && s.format.is_some())
            .map(|(id, _)| *id)
            .collect();

        for id in active_ids {
            if stop.load(Ordering::Relaxed) || tx.is_closed() {
                break;
            }
            let (w, h, fmt) = match state.sessions.get(&id) {
                Some(s) if s.configured && !s.stopped && s.width > 0 && s.height > 0 => {
                    let Some(f) = s.format else { continue };
                    (s.width, s.height, f)
                }
                _ => continue,
            };

            // (Re)allocate SHM buffer only when dimensions or format changed.
            let need_alloc = state
                .sessions
                .get(&id)
                .and_then(|s| s.shm.as_ref())
                .is_none_or(|b| b.width != w || b.height != h || b.format != fmt);
            if need_alloc {
                match alloc_shm_buf(&shm, &qh, w, h, fmt) {
                    Ok(buf) => {
                        if let Some(s) = state.sessions.get_mut(&id) {
                            s.shm = Some(buf);
                        }
                    }
                    Err(_) => continue,
                }
            }

            let frame = {
                let Some(slot) = state.sessions.get(&id) else { continue };
                let Some(ref shm_buf) = slot.shm else { continue };
                let frame = slot.session.create_frame(&qh, id);
                frame.attach_buffer(&shm_buf.buffer);
                frame.damage_buffer(0, 0, w as i32, h as i32);
                frame.capture();
                frame
            };
            state.frame_status.insert(id, FrameStatus::Pending);
            let _ = conn.flush();

            // Wait briefly for compositor to finish copying this window frame.
            let deadline = Instant::now() + Duration::from_millis(120);
            while state.frame_status.get(&id) == Some(&FrameStatus::Pending)
                && Instant::now() < deadline
                && !stop.load(Ordering::Relaxed)
            {
                if queue.dispatch_pending(&mut state).is_err() {
                    break;
                }
                if state.frame_status.get(&id) != Some(&FrameStatus::Pending) {
                    break;
                }
                if let Some(guard) = queue.prepare_read() {
                    let _ = guard.read();
                }
                let _ = queue.dispatch_pending(&mut state);
                if state.frame_status.get(&id) == Some(&FrameStatus::Pending) {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            frame.destroy();

            if state.frame_status.remove(&id) == Some(FrameStatus::Ready)
                && let Some(slot) = state.sessions.get_mut(&id)
                && let Some(ref mut shm_buf) = slot.shm
                && let Some(tl) = state.toplevels.get(&id)
            {
                let byte_len = (w as usize) * (h as usize) * 4;
                if raw_buf.len() != byte_len {
                    raw_buf.resize(byte_len, 0);
                }
                if shm_buf.file.seek(SeekFrom::Start(0)).is_ok()
                    && shm_buf.file.read_exact(&mut raw_buf).is_ok()
                {
                    let (tw, th, rgba) = downscale_to_rgba(&raw_buf, w, h, fmt, max_dim);
                    let _ = tx.try_send(CapturedFrame {
                        identifier: tl.identifier.clone(),
                        app_id: tl.app_id.clone(),
                        title: tl.title.clone(),
                        width: tw,
                        height: th,
                        rgba,
                    });
                }
            }
        }

        if fps == 0 {
            break;
        }

        // Sleep until next frame tick while remaining responsive to `stop`.
        while pass_start.elapsed() < interval && !stop.load(Ordering::Relaxed) && !tx.is_closed() {
            let _ = queue.dispatch_pending(&mut state);
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    for (_, s) in state.sessions.drain() {
        s.session.destroy();
    }
    for (_, t) in state.toplevels.drain() {
        t.handle.destroy();
    }
    list.stop();
    list.destroy();
    cap_mgr.destroy();
    src_mgr.destroy();
    let _ = conn.flush();
    Ok(())
}

fn alloc_shm_buf(
    shm: &WlShm,
    qh: &QueueHandle<WlState>,
    w: u32,
    h: u32,
    format: ShmFormat,
) -> Result<ShmBuf, String> {
    let stride = w.checked_mul(4).ok_or("stride overflow")?;
    let size = stride.checked_mul(h).ok_or("size overflow")?;
    let seq = SHM_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = PathBuf::from(format!("/dev/shm/cls-ov-{}-{seq}", std::process::id()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&path);
    file.set_len(u64::from(size)).map_err(|e| e.to_string())?;
    let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
    let buffer = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, qh, ());
    Ok(ShmBuf { file, pool, buffer, width: w, height: h, format })
}

fn pick_preferred_format(cur: Option<ShmFormat>, offered: ShmFormat) -> Option<ShmFormat> {
    let rank = |f: ShmFormat| match f {
        ShmFormat::Xrgb8888 => 4,
        ShmFormat::Argb8888 => 3,
        ShmFormat::Xbgr8888 => 2,
        ShmFormat::Abgr8888 => 1,
        _ => 0,
    };
    let r = rank(offered);
    if r == 0 {
        return cur;
    }
    match cur {
        Some(prev) if rank(prev) >= r => Some(prev),
        _ => Some(offered),
    }
}

/// Fast area-sampled downscale + pixel format conversion to RGBA8 (little-endian `[R, G, B, A]`).
pub(crate) fn downscale_to_rgba(
    src: &[u8],
    sw: u32,
    sh: u32,
    format: ShmFormat,
    max_dim: u32,
) -> (u32, u32, Vec<u8>) {
    let scale = (f64::from(max_dim) / f64::from(sw.max(sh).max(1))).min(1.0);
    let tw = ((f64::from(sw) * scale).round() as u32).max(1);
    let th = ((f64::from(sh) * scale).round() as u32).max(1);
    let mut out = vec![0u8; (tw * th * 4) as usize];

    let is_bgr = matches!(format, ShmFormat::Argb8888 | ShmFormat::Xrgb8888);
    let force_opaque = matches!(format, ShmFormat::Xrgb8888 | ShmFormat::Xbgr8888);

    let sx_ratio = f64::from(sw) / f64::from(tw);
    let sy_ratio = f64::from(sh) / f64::from(th);

    for ty in 0..th {
        let sy0 = ((f64::from(ty) * sy_ratio) as u32).min(sh - 1);
        let sy1 = (((f64::from(ty + 1) * sy_ratio) as u32).max(sy0 + 1)).min(sh);
        // Sample at most 2×2 points per destination pixel for blazing-fast crisp thumbnails.
        let y_mid = (sy0 + sy1 - 1) / 2;
        let ys = if sy1 - sy0 > 1 { [sy0, y_mid] } else { [sy0, sy0] };

        for tx in 0..tw {
            let sx0 = ((f64::from(tx) * sx_ratio) as u32).min(sw - 1);
            let sx1 = (((f64::from(tx + 1) * sx_ratio) as u32).max(sx0 + 1)).min(sw);
            let x_mid = (sx0 + sx1 - 1) / 2;
            let xs = if sx1 - sx0 > 1 { [sx0, x_mid] } else { [sx0, sx0] };

            let (mut r_acc, mut g_acc, mut b_acc, mut a_acc) = (0u32, 0u32, 0u32, 0u32);
            for &sy in &ys {
                let row = (sy as usize) * (sw as usize) * 4;
                for &sx in &xs {
                    let off = row + (sx as usize) * 4;
                    if off + 3 < src.len() {
                        if is_bgr {
                            b_acc += u32::from(src[off]);
                            g_acc += u32::from(src[off + 1]);
                            r_acc += u32::from(src[off + 2]);
                            a_acc += u32::from(src[off + 3]);
                        } else {
                            r_acc += u32::from(src[off]);
                            g_acc += u32::from(src[off + 1]);
                            b_acc += u32::from(src[off + 2]);
                            a_acc += u32::from(src[off + 3]);
                        }
                    }
                }
            }
            let dst = ((ty * tw + tx) * 4) as usize;
            out[dst] = (r_acc / 4) as u8;
            out[dst + 1] = (g_acc / 4) as u8;
            out[dst + 2] = (b_acc / 4) as u8;
            out[dst + 3] = if force_opaque { 255 } else { (a_acc / 4) as u8 };
        }
    }
    (tw, th, out)
}

// ---------------------------------------------------------------------------------------
// Wayland Dispatch implementations
// ---------------------------------------------------------------------------------------

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WlState {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {}
}

impl Dispatch<WlShm, ()> for WlState {
    fn event(_: &mut Self, _: &WlShm, _: wl_shm::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlShmPool, ()> for WlState {
    fn event(_: &mut Self, _: &WlShmPool, _: wayland_client::protocol::wl_shm_pool::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlBuffer, ()> for WlState {
    fn event(_: &mut Self, _: &WlBuffer, _: wayland_client::protocol::wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for WlState {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        _: wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {}
}

impl Dispatch<ExtImageCaptureSourceV1, ()> for WlState {
    fn event(
        _: &mut Self,
        _: &ExtImageCaptureSourceV1,
        _: wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {}
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for WlState {
    fn event(
        _: &mut Self,
        _: &ExtImageCopyCaptureManagerV1,
        _: wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {}
}

impl Dispatch<ExtForeignToplevelListV1, ()> for WlState {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            let id = toplevel.data::<u64>().copied().unwrap_or(0);
            if id != 0 {
                state.toplevels.insert(
                    id,
                    ToplevelInfo {
                        handle: toplevel,
                        identifier: String::new(),
                        app_id: String::new(),
                        title: String::new(),
                        closed: false,
                    },
                );
            }
        }
    }

    event_created_child!(WlState, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, TOPLEVEL_SEQ.fetch_add(1, Ordering::Relaxed)),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, u64> for WlState {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(tl) = state.toplevels.get_mut(id) else { return };
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => tl.identifier = identifier,
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => tl.app_id = app_id,
            ext_foreign_toplevel_handle_v1::Event::Title { title } => tl.title = title,
            ext_foreign_toplevel_handle_v1::Event::Closed => tl.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, u64> for WlState {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(slot) = state.sessions.get_mut(id) else { return };
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                slot.width = width;
                slot.height = height;
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat { format } => {
                if let WEnum::Value(fmt) = format {
                    slot.format = pick_preferred_format(slot.format, fmt);
                }
            }
            ext_image_copy_capture_session_v1::Event::Done => {
                slot.configured = true;
            }
            ext_image_copy_capture_session_v1::Event::Stopped => {
                slot.stopped = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, u64> for WlState {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => {
                state.frame_status.insert(*id, FrameStatus::Ready);
            }
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => {
                state.frame_status.insert(*id, FrameStatus::Failed);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscales_xrgb_to_opaque_rgba() {
        // 4×4 solid XRGB8888 pixel: B=0x30, G=0x60, R=0x90, X=0x00
        let mut src = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            src.extend_from_slice(&[0x30, 0x60, 0x90, 0x00]);
        }
        let (tw, th, rgba) = downscale_to_rgba(&src, 4, 4, ShmFormat::Xrgb8888, 2);
        assert_eq!((tw, th), (2, 2));
        assert_eq!(rgba.len(), 16);
        assert_eq!(&rgba[0..4], &[0x90, 0x60, 0x30, 255]);
    }
}
