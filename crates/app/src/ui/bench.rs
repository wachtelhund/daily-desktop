//! `--bench-scroll`: scroll the mail list one step per frame and record frame
//! intervals and mail-page `view` build times; print one line and exit.

use super::{App, Message, mail};
use iced::Task;
use std::time::Instant;

/// Frames measured by `--bench-scroll`.
const BENCH_FRAMES: usize = 300;
/// Scroll step per frame (px): fast, continuous scrolling.
const BENCH_STEP: f32 = 37.0;

pub static VIEW_MS: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());

#[derive(Debug, Default)]
pub struct ScrollBench {
    last: Option<Instant>,
    intervals_ms: Vec<f64>,
}

pub fn frame(app: &mut App, t: Instant) -> Task<Message> {
    let rows = app.snap.mail.len();
    let Some(b) = app.scroll_bench.as_mut() else {
        return Task::none();
    };
    if let Some(last) = b.last {
        b.intervals_ms.push((t - last).as_secs_f64() * 1000.0);
    }
    b.last = Some(t);
    if b.intervals_ms.len() >= BENCH_FRAMES {
        let views = VIEW_MS.lock().map(|v| v.clone()).unwrap_or_default();
        println!("{}", report(&b.intervals_ms, &views, rows));
        return iced::exit();
    }
    iced::widget::operation::scroll_by(
        mail::LIST_ID,
        iced::widget::scrollable::AbsoluteOffset {
            x: 0.0,
            y: BENCH_STEP,
        },
    )
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// One machine-readable line: frame interval and view-build percentiles.
pub fn report(intervals: &[f64], views: &[f64], rows: usize) -> String {
    let mut i = intervals.to_vec();
    i.sort_by(f64::total_cmp);
    let mut v = views.to_vec();
    v.sort_by(f64::total_cmp);
    let over = intervals.iter().filter(|x| **x > 17.5).count();
    format!(
        "rows={rows} frames={} frame_p50_ms={:.2} frame_p95_ms={:.2} frame_max_ms={:.2} frames_over_17_5ms={over} view_p50_ms={:.3} view_p95_ms={:.3} view_max_ms={:.3}",
        i.len(),
        pct(&i, 0.5),
        pct(&i, 0.95),
        pct(&i, 1.0),
        pct(&v, 0.5),
        pct(&v, 0.95),
        pct(&v, 1.0),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn report_line_shape() {
        let l = super::report(&[16.0, 17.0, 20.0], &[0.5], 5000);
        assert!(l.starts_with("rows=5000 frames=3 frame_p50_ms=17.00"));
        assert!(l.contains("frames_over_17_5ms=1"));
    }
}
