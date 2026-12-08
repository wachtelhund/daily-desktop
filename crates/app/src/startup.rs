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
//! `DAILY_TRACE_STARTUP=1` prints a millisecond timeline to stderr;
//! `DAILY_TRACE_STARTUP=2` also timestamps iced/wgpu/winit log lines (debug
//! level), which shows where window and GPU setup spend their time.
//! `daily --bench-startup` prints the first-frame time and exits.

use daily_core::Snapshot;
use std::borrow::Cow;
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();
static TRACE: OnceLock<bool> = OnceLock::new();
static BENCH: OnceLock<bool> = OnceLock::new();
static BENCH_SCROLL: OnceLock<bool> = OnceLock::new();
static BENCH_ANIM: OnceLock<bool> = OnceLock::new();
static FIRST_FRAME: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static SNAPSHOT: Mutex<Option<JoinHandle<Result<Snapshot, String>>>> = Mutex::new(None);

/// macOS scheduling class for the calling thread.
#[derive(Clone, Copy)]
pub enum Qos {
    /// The UI thread (what LaunchServices gives an app's main thread).
    UserInteractive,
    /// Work the first frame waits for (fonts, snapshot).
    UserInitiated,
    /// Background workers (sync, update checks).
    Utility,
}

/// Set the calling thread's QoS so the scheduler favours the UI under load
/// (e.g. a terminal launch, or a busy machine). No-op off macOS.
pub fn set_qos(q: Qos) {
    #[cfg(target_os = "macos")]
    {
        // <sys/qos.h>
        let class: u32 = match q {
            Qos::UserInteractive => 0x21,
            Qos::UserInitiated => 0x19,
            Qos::Utility => 0x11,
        };
        #[allow(unsafe_code)]
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        // SAFETY: plain libSystem call on the current thread with a valid
        // QoS constant and relative priority 0; no pointers involved.
        #[allow(unsafe_code)]
        unsafe {
            pthread_set_qos_class_self_np(class, 0);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = q;
}

/// Call first thing in `main`, before any other thread exists.
pub fn begin() {
    START.get_or_init(Instant::now);
    if std::env::var_os("DAILY_NO_QOS").is_none() {
        set_qos(Qos::UserInteractive);
    }
    // GPU choice: wgpu/iced default to HighPerformance, which on Macs with a
    // discrete GPU powers it up (slow first frame, battery) for a light UI.
    // The integrated GPU is the right one; a user-set value still wins.
    if std::env::var_os("WGPU_POWER_PREF").is_none() {
        // SAFETY: called first thing in `main`, before any thread is spawned,
        // so nothing can read the environment concurrently.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("WGPU_POWER_PREF", "low");
        }
    }
    let level = std::env::var("DAILY_TRACE_STARTUP").unwrap_or_default();
    TRACE.get_or_init(|| !level.is_empty());
    if level == "2" {
        let _ = log::set_logger(&TRACE_LOGGER);
        log::set_max_level(log::LevelFilter::Debug);
    }
}

/// `--bench-startup`: print the first-frame time and exit.
pub fn set_bench(on: bool) {
    let _ = BENCH.set(on);
}

pub fn bench() -> bool {
    *BENCH.get().unwrap_or(&false)
}

/// `--bench-scroll`: open the Mail page, scroll it every frame, print frame stats, exit.
pub fn set_bench_scroll(on: bool) {
    let _ = BENCH_SCROLL.set(on);
}

pub fn bench_scroll() -> bool {
    *BENCH_SCROLL.get().unwrap_or(&false)
}

/// `--bench-anim`: keep motion running (view transitions, palette, boot sweep),
/// print frame-time stats, exit.
pub fn set_bench_anim(on: bool) {
    let _ = BENCH_ANIM.set(on);
}

pub fn bench_anim() -> bool {
    *BENCH_ANIM.get().unwrap_or(&false)
}

/// Machine-readable result line for `--bench-startup`. `first_frame_unix_us`
/// lets a launcher add the time before `main` (exec, dyld, page-in).
pub fn bench_line() -> String {
    let unix_us = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros());
    format!(
        "first_frame_ms={:.1} first_frame_unix_us={unix_us}",
        elapsed_ms()
    )
}

struct TraceLogger;
static TRACE_LOGGER: TraceLogger = TraceLogger;

impl log::Log for TraceLogger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        let t = m.target();
        m.level() <= log::Level::Debug
            && (t.starts_with("iced") || t.starts_with("wgpu") || t.starts_with("winit"))
    }

    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            let msg = r.args().to_string();
            let first = msg.lines().next().unwrap_or("");
            eprintln!(
                "startup: {:>7.1} ms    [{}] {first}",
                elapsed_ms(),
                r.target()
            );
        }
    }

    fn flush(&self) {}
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
            set_qos(Qos::UserInitiated);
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
            set_qos(Qos::UserInitiated);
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
