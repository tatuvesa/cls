//! Give freed heap memory back to the system.
//!
//! glibc keeps freed memory around for reuse, so after dropping something big (the
//! launcher with all its icons, a decoded wallpaper) the process would still look just as
//! large. `malloc_trim` returns those pages. Elsewhere (musl, ...) this does nothing.

use std::time::Duration;

use gtk4::glib;

/// Call first thing in `main`, before any thread starts.
///
/// glibc gives every thread that allocates its own malloc arena. GTK loads icons and
/// images on a pool of worker threads, so opening the launcher once left ~25 MB spread over
/// a dozen arenas that could never be returned. Two arenas is plenty for a shell.
#[cfg(target_env = "gnu")]
pub fn limit_arenas() {
    const M_ARENA_MAX: i32 = -8;
    unsafe extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
    }
    // SAFETY: called before other threads exist; mallopt only changes allocator tuning.
    unsafe {
        mallopt(M_ARENA_MAX, 2);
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
