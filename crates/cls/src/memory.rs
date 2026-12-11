//! Give freed heap memory back to the system.
//!
//! glibc keeps freed memory around for reuse, so after dropping something big (the
//! launcher with all its icons, a decoded wallpaper) the process would still look just as
//! large. `malloc_trim` returns those pages. Elsewhere (musl, ...) this does nothing.

use std::time::Duration;

use gtk4::glib;

/// Call first thing in `main`, before any thread starts.
///
/// glibc gives every thread that allocates its own malloc arena, and dynamically raises
/// `M_MMAP_THRESHOLD` up to 32 MB after large frees so transient buffers (decoded wallpapers,
/// PNG screenshots, launcher icons) stay trapped in `[heap]` instead of returning to the OS.
/// Bounding arenas to 2 and fixing the mmap/trim thresholds to 256 KB ensures large transient
/// allocations are `mmap`/`munmap`'d immediately on drop.
#[cfg(target_env = "gnu")]
pub fn limit_arenas() {
    const M_TRIM_THRESHOLD: i32 = -1;
    const M_MMAP_THRESHOLD: i32 = -3;
    const M_ARENA_MAX: i32 = -8;
    const THRESHOLD_BYTES: i32 = 256 * 1024;
    unsafe extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
    }
    // SAFETY: called before other threads exist; mallopt only changes allocator tuning.
    unsafe {
        mallopt(M_ARENA_MAX, 2);
        mallopt(M_MMAP_THRESHOLD, THRESHOLD_BYTES);
        mallopt(M_TRIM_THRESHOLD, THRESHOLD_BYTES);
    }
}

#[cfg(not(target_env = "gnu"))]
pub fn limit_arenas() {}

/// Trim soon, once GTK has finished tearing down whatever was just dropped.
pub fn trim_later() {
    glib::timeout_add_local_once(Duration::from_millis(600), trim);
}

#[cfg(target_env = "gnu")]
pub fn trim() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: malloc_trim only releases unused memory and is safe to call at any time.
    unsafe {
        malloc_trim(0);
    }
}

#[cfg(not(target_env = "gnu"))]
pub fn trim() {}
