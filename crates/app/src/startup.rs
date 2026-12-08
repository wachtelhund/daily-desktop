//! Cold-start path: timing trace, parallel prewarming, and the first-frame gate.
//!
//! Budget: < 150 ms from process start to first frame. Rules:
//! - Nothing that can wait runs before the first frame. Background workers
//!   block on [`wait_first_frame`] before their first pass.
//! - Expensive one-time initialisations that the first frame *needs* run in
//!   parallel on helper threads, started as early as possible in `main`:
//!   * font database: cosmic-text scans every system font on first use
//!     (`load_system_fonts`), which is slow on a cold disk cache; we trigger
//!     it (plus our bundled fonts) on a thread while winit/wgpu start up.
//!   * cache snapshot: opened and read on a thread; `boot` only joins it.
//!
//! `DAILY_TRACE_STARTUP=1` prints a millisecond timeline to stderr.

use daily_core::Snapshot;
use std::borrow::Cow;
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();
static TRACE: OnceLock<bool> = OnceLock::new();
static FIRST_FRAME: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static SNAPSHOT: Mutex<Option<JoinHandle<Result<Snapshot, String>>>> = Mutex::new(None);

/// Call first thing in `main`.
pub fn begin() {
    START.get_or_init(Instant::now);
    TRACE.get_or_init(|| std::env::var_os("DAILY_TRACE_STARTUP").is_some());
}

pub fn elapsed_ms() -> f64 {
    START
        .get()
        .map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0)
}

/// Print a timeline mark when tracing is on.
pub fn mark(label: &str) {
    if *TRACE.get().unwrap_or(&false) {
        eprintln!("startup: {:>7.1} ms  {label}", elapsed_ms());
    }
}

/// Start the font database and the snapshot read on helper threads.
pub fn prewarm() {
    let _ = std::thread::Builder::new()
        .name("daily-fonts".into())
        .spawn(|| {
            let t = Instant::now();
            let mut fs = iced_graphics::text::font_system()
                .write()
                .expect("font system lock");
            for f in crate::theme::FONT_FILES {
                // Same `&'static` address as `Application::font`, so iced dedupes it later.
                fs.load_font(Cow::Borrowed(f));
            }
            drop(fs);
            mark(&format!(
                "fonts ready ({:.1} ms on helper thread)",
                t.elapsed().as_secs_f64() * 1000.0
            ));
        });
    let handle = std::thread::Builder::new()
        .name("daily-snapshot".into())
        .spawn(|| {
            let r = daily_store::Store::open(&daily_store::default_path())
                .and_then(|s| s.load_snapshot())
                .map_err(|e| e.to_string());
            mark("snapshot loaded");
            r
        });
    if let (Ok(h), Ok(mut slot)) = (handle, SNAPSHOT.lock()) {
        *slot = Some(h);
    }
}

/// Join the prewarmed snapshot (or read it now if prewarm was not called).
pub fn take_snapshot() -> Result<Snapshot, String> {
    let handle = SNAPSHOT.lock().ok().and_then(|mut g| g.take());
    match handle {
        Some(h) => h
            .join()
            .unwrap_or_else(|_| Err("snapshot thread panicked".into())),
        None => daily_store::Store::open(&daily_store::default_path())
            .and_then(|s| s.load_snapshot())
            .map_err(|e| e.to_string()),
    }
}

/// Called from the first `view`; releases the background workers.
pub fn first_frame() {
    let (lock, cv) = &FIRST_FRAME;
    if let Ok(mut done) = lock.lock()
        && !*done
    {
        *done = true;
        cv.notify_all();
        drop(done);
        mark("first view");
    }
}

/// Block a worker until the first frame (or `max`, so a hidden window never stalls sync).
pub fn wait_first_frame(max: Duration) {
    let (lock, cv) = &FIRST_FRAME;
    if let Ok(done) = lock.lock() {
        let _ = cv.wait_timeout_while(done, max, |d| !*d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_releases_waiters() {
        begin();
        let t = std::thread::spawn(|| {
            let s = Instant::now();
            wait_first_frame(Duration::from_secs(5));
            s.elapsed()
        });
        std::thread::sleep(Duration::from_millis(20));
        first_frame();
        assert!(t.join().unwrap() < Duration::from_secs(4));
        // Already open: returns at once.
        let s = Instant::now();
        wait_first_frame(Duration::from_secs(5));
        assert!(s.elapsed() < Duration::from_secs(1));
    }
}
