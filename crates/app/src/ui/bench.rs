//! `--bench-anim`: keep motion running (page changes, palette, boot sweep),
//! record frame intervals and root-view build times; print one line and exit.

use super::{App, Message};
use iced::Task;
use std::time::Instant;

/// Frames measured by `--bench-anim`.
const ANIM_FRAMES: usize = 600;
/// Frames between motion triggers (page change / palette / boot sweep).
const ANIM_EVERY: usize = 20;

/// Root `view` build times while `--bench-anim` runs.
pub static ANIM_VIEW_MS: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());

#[derive(Debug, Default)]
pub struct AnimBench {
    last: Option<Instant>,
    intervals_ms: Vec<f64>,
    step: usize,
}

/// One `--bench-anim` frame: record, and every `ANIM_EVERY` frames start new
/// motion so something always animates.
pub fn anim_frame(app: &mut App, t: Instant) -> Task<Message> {
    let Some(b) = app.anim_bench.as_mut() else {
        return Task::none();
    };
    if let Some(last) = b.last {
        b.intervals_ms.push((t - last).as_secs_f64() * 1000.0);
    }
    b.last = Some(t);
    let n = b.intervals_ms.len();
    if n >= ANIM_FRAMES {
        let views = ANIM_VIEW_MS.lock().map(|v| v.clone()).unwrap_or_default();
        println!("{}", anim_report(&b.intervals_ms, &views));
        return iced::exit();
    }
    app.clock.keep_until(t + std::time::Duration::from_secs(1));
    if n % ANIM_EVERY != 0 {
        return Task::none();
    }
    b.step += 1;
    let step = b.step;
    match step % 4 {
        // Palette open (scale + fade) / close.
        1 => return app.open_palette(),
        2 => app.modal = None,
        // Boot sweep again.
        3 => app.clock.start_boot(t),
        _ => {
            // View transition + cascade to the next page.
            let all = [super::Page::Ongoing, super::Page::Settings, super::Page::Ai];
            let i = all.iter().position(|&p| p == app.page).unwrap_or(0);
            app.page = all[(i + 1) % all.len()];
        }
    }
    Task::none()
}

/// One machine-readable line: frame interval and root-view build percentiles.
pub fn anim_report(intervals: &[f64], views: &[f64]) -> String {
    let mut i = intervals.to_vec();
    i.sort_by(f64::total_cmp);
    let mut v = views.to_vec();
    v.sort_by(f64::total_cmp);
    format!(
        "anim frames={} frame_p50_ms={:.2} frame_p99_ms={:.2} frame_max_ms={:.2} view_p50_ms={:.3} view_p99_ms={:.3} budget_p99_ms=8",
        i.len(),
        pct(&i, 0.5),
        pct(&i, 0.99),
        pct(&i, 1.0),
        pct(&v, 0.5),
        pct(&v, 0.99),
    )
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

#[cfg(test)]
mod tests {
    #[test]
    fn anim_report_line_shape() {
        let l = super::anim_report(&[16.0, 17.0, 20.0], &[0.5]);
        assert!(l.contains("frames=3"), "{l}");
    }
}
