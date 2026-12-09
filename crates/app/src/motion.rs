//! Motion: the one place for animation timing. Lives next to `theme`.
//!
//! Rules (COMMON.md, MOTION):
//! - Animations are overlays on already-correct state: data is never delayed.
//! - One frame clock: `App::clock` advances on `window::frames()` only while
//!   something animates ([`Clock::animating`]); idle = zero redraws.
//! - Everything is a pure function of elapsed time, so any frame can be
//!   rendered deterministically (`scripts/snap.sh --frames`) and retargeting
//!   is cheap.
//! - All durations and curves are the tokens below.
//! - Reduce motion ([`set_reduced`], also seeded from macOS): every motion
//!   becomes instant, except fades which shorten to [`dur::FADE_REDUCED`].
//! - Calm (v0.5.2): plain ease-out, 150-200 ms, nothing overshoots or
//!   bounces (no springs), nothing scales, nothing reacts to hover by moving.
//!
//! Building blocks: [`ease`] curves,
//! [`Tween`] (start + duration + curve), [`Animated<T>`] (a value that moves
//! to new targets), [`stagger`] (cascades), [`pulse`] (decaying pulse),
//! [`Clock`] (frame clock and keep-alive deadline). Widgets that apply them
//! (enter, veil, strike...) are in `ui/anim.rs`.

#![allow(dead_code)] // shared kit: pages adopt it progressively

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Duration tokens.
pub mod dur {
    use std::time::Duration;
    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    /// Hover / focus colour and border changes.
    pub const HOVER: Duration = ms(120);
    /// Small state changes (chips, toggles).
    pub const FAST: Duration = ms(160);
    /// Card entrance (fade + rise).
    pub const ENTER: Duration = ms(180);
    /// Gap between cascaded entrances.
    pub const STAGGER: Duration = ms(30);
    /// View transition (shared-axis slide + fade).
    pub const VIEW: Duration = ms(180);
    /// Side panels (AI, Activity) and the palette in/out.
    pub const PANEL: Duration = ms(200);
    /// Next-step checkbox fill.
    pub const CHECK: Duration = ms(150);
    /// Next-step strike-through drawing across the text.
    pub const STRIKE: Duration = ms(180);
    /// Action status change (chip colour, progress in/out).
    pub const STATUS: Duration = ms(180);
    /// Cards moving to their new place after a push (layout animation).
    pub const REORDER: Duration = ms(200);
    /// A finished state ("Synced", "Sent") holds its check this long.
    pub const DONE_HOLD: Duration = ms(1400);
    /// Boot scanline sweep, total (spec: <= 600 ms).
    pub const BOOT: Duration = ms(560);
    /// New-item pulse decay.
    pub const PULSE: Duration = ms(900);
    /// Count-up of stats.
    pub const COUNT: Duration = ms(700);
    /// Palette open (fade).
    pub const PALETTE: Duration = ms(160);
    /// Setup dot "pop" + ring burst.
    pub const POP: Duration = ms(300);
    /// Waiting-dot breathing period.
    pub const BREATHE: Duration = ms(1600);
    /// A working card's rarity glow: one calm in-out breath (v0.8.2).
    pub const GLOW: Duration = ms(2400);
    /// Active-card border flow: one full rotation.
    pub const FLOW: Duration = ms(6000);
    /// Ambient grid drift: one grid cell.
    pub const DRIFT: Duration = ms(4000);
    /// A card leaving the list (fades in place).
    pub const EXIT: Duration = ms(160);
    /// Fades under Reduce motion.
    pub const FADE_REDUCED: Duration = ms(120);
}

/// Distance tokens (logical px).
pub mod dist {
    /// Height of one Ongoing card row plus its gap, used only when a card
    /// was never drawn (cards are measured where they are drawn).
    pub const CARD_ROW: f32 = 212.0;
    /// Side panel (AI, Activity) slide in/out.
    pub const PANEL: f32 = 48.0;
    /// View transition slide.
    pub const SLIDE: f32 = 24.0;
    /// Streamed-in item slide.
    pub const STREAM: f32 = 16.0;
    /// Palette start scale (spec: scale + fade).
    pub const PALETTE_SCALE: f32 = 0.96;
}

/// Easing curves, `t` in 0..=1.
pub mod ease {
    pub type Curve = fn(f32) -> f32;

    pub fn linear(t: f32) -> f32 {
        t
    }
    pub fn out_cubic(t: f32) -> f32 {
        1.0 - (1.0 - t).powi(3)
    }
    pub fn in_out_cubic(t: f32) -> f32 {
        if t < 0.5 {
            4.0 * t * t * t
        } else {
            1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
        }
    }
    pub fn out_expo(t: f32) -> f32 {
        if t >= 1.0 {
            1.0
        } else {
            1.0 - 2f32.powf(-10.0 * t)
        }
    }
}

static REDUCED: AtomicBool = AtomicBool::new(false);

/// Global Reduce motion switch.
pub fn set_reduced(on: bool) {
    REDUCED.store(on, Ordering::Relaxed);
}

pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// macOS "Reduce motion" (Accessibility > Display). Reads the user default;
/// no permission needed. Run off the UI thread (spawns `defaults`).
pub fn system_reduce_motion() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

/// How a motion behaves under Reduce motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Movement / scale: instant when reduced.
    Move,
    /// Opacity: a short linear fade when reduced.
    Fade,
}

/// Curve of a [`Tween`].
#[derive(Debug, Clone, Copy)]
pub enum Curve {
    Ease(ease::Curve),
}

/// A one-shot animation: progress 0..=1 from `start`.
#[derive(Debug, Clone, Copy)]
pub struct Tween {
    pub start: Instant,
    pub delay: Duration,
    pub dur: Duration,
    pub curve: Curve,
    pub kind: Kind,
}

impl Tween {
    pub fn new(start: Instant, dur: Duration, curve: ease::Curve) -> Self {
        Self {
            start,
            delay: Duration::ZERO,
            dur,
            curve: Curve::Ease(curve),
            kind: Kind::Move,
        }
    }

    pub fn delay(mut self, d: Duration) -> Self {
        self.delay = d;
        self
    }

    pub fn fade(mut self) -> Self {
        self.kind = Kind::Fade;
        self
    }

    fn effective(&self) -> (Duration, Option<Curve>) {
        if !reduced() {
            return (self.delay + self.dur, Some(self.curve));
        }
        match self.kind {
            Kind::Move => (Duration::ZERO, None),
            Kind::Fade => (dur::FADE_REDUCED, Some(Curve::Ease(ease::linear))),
        }
    }

    /// Progress at `now` (0..=1).
    pub fn at(&self, now: Instant) -> f32 {
        let (total, curve) = self.effective();
        let Some(curve) = curve else { return 1.0 };
        let elapsed = now.saturating_duration_since(self.start);
        let (delay, dur) = if reduced() {
            (Duration::ZERO, total)
        } else {
            (self.delay, self.dur)
        };
        let Some(t) = elapsed.checked_sub(delay) else {
            return 0.0;
        };
        match curve {
            Curve::Ease(f) => {
                if dur.is_zero() || t >= dur {
                    1.0
                } else {
                    f(t.as_secs_f32() / dur.as_secs_f32())
                }
            }
        }
    }

    /// When it is finished.
    pub fn end(&self) -> Instant {
        self.start + self.effective().0
    }

    pub fn done(&self, now: Instant) -> bool {
        now >= self.end()
    }
}

/// Linear interpolation for animatable values.
pub trait Lerp: Copy {
    fn lerp(self, to: Self, t: f32) -> Self;
}

impl Lerp for f32 {
    fn lerp(self, to: f32, t: f32) -> f32 {
        self + (to - self) * t
    }
}

impl Lerp for iced::Color {
    fn lerp(self, to: Self, t: f32) -> Self {
        iced::Color {
            r: self.r.lerp(to.r, t),
            g: self.g.lerp(to.g, t),
            b: self.b.lerp(to.b, t),
            a: self.a.lerp(to.a, t),
        }
    }
}

/// A value that animates toward new targets; retargeting starts from where
/// it currently is, so interrupted motion never jumps.
#[derive(Debug, Clone, Copy)]
pub struct Animated<T: Lerp> {
    from: T,
    to: T,
    tween: Tween,
}

impl<T: Lerp + PartialEq> Animated<T> {
    /// Already at `v` (no motion).
    pub fn new(v: T, now: Instant) -> Self {
        Self {
            from: v,
            to: v,
            tween: Tween::new(now, Duration::ZERO, ease::linear),
        }
    }

    /// Animate from `from` to `to`.
    pub fn from_to(from: T, to: T, tween: Tween) -> Self {
        Self { from, to, tween }
    }

    pub fn value(&self, now: Instant) -> T {
        self.from.lerp(self.to, self.tween.at(now))
    }

    pub fn target(&self) -> T {
        self.to
    }

    /// Move to `to` with `tween` (started now); no-op if already heading there.
    pub fn set(&mut self, to: T, tween: Tween) {
        if to == self.to {
            return;
        }
        self.from = self.value(tween.start);
        self.to = to;
        self.tween = tween;
    }

    pub fn end(&self) -> Instant {
        self.tween.end()
    }
}

/// Cascade: progress of item `i` of an entrance started at `start`.
pub fn stagger(start: Instant, i: usize, now: Instant) -> f32 {
    Tween::new(start, dur::ENTER, ease::out_cubic)
        .delay(dur::STAGGER * i as u32)
        .at(now)
}

/// End of a cascade of `n` items.
pub fn stagger_end(start: Instant, n: usize) -> Instant {
    Tween::new(start, dur::ENTER, ease::out_cubic)
        .delay(dur::STAGGER * n.saturating_sub(1) as u32)
        .end()
}

/// Decaying pulse: 1 at `start`, 0 after `dur::PULSE` (0 when reduced).
pub fn pulse(start: Instant, now: Instant) -> f32 {
    if reduced() {
        return 0.0;
    }
    let t = now.saturating_duration_since(start).as_secs_f32() / dur::PULSE.as_secs_f32();
    if t >= 1.0 { 0.0 } else { (1.0 - t).powi(2) }
}

/// A repeating phase 0..1 with period `p` (breathing dots, border flow,
/// grid drift). Constant 0 when reduced.
pub fn cycle(origin: Instant, p: Duration, now: Instant) -> f32 {
    if reduced() {
        return 0.0;
    }
    let t = now.saturating_duration_since(origin).as_secs_f32();
    (t / p.as_secs_f32()).fract()
}

/// Breathing 0..1..0 (waiting dots).
pub fn breathe(origin: Instant, now: Instant) -> f32 {
    let c = cycle(origin, dur::BREATHE, now);
    0.5 - 0.5 * (c * std::f32::consts::TAU).cos()
}

/// The rarity glow strength of an Ongoing card (v0.8.2): 1 at rest; while
/// its matter is working, a calm low-amplitude breath (eased in and out over
/// [`dur::GLOW`]); under Reduce motion a static, slightly brighter glow.
pub fn glow_strength(working: bool, origin: Instant, now: Instant) -> f32 {
    glow_k(working, reduced(), cycle(origin, dur::GLOW, now))
}

/// [`glow_strength`] at breath phase `c` (0..1), pure.
pub fn glow_k(working: bool, reduced: bool, c: f32) -> f32 {
    if !working {
        return 1.0;
    }
    if reduced {
        return GLOW_STILL;
    }
    1.0 + GLOW_SWING * (0.5 - 0.5 * (c * std::f32::consts::TAU).cos())
}

/// How much brighter a working card's glow gets at the top of its breath.
pub const GLOW_SWING: f32 = 0.6;
/// A working card's glow under Reduce motion (static).
pub const GLOW_STILL: f32 = 1.3;

/// The frame clock. `now` advances only on frames; animations extend
/// `until`, and the frame subscription runs while `now < until` or while a
/// continuous animation is live (`continuous`).
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub now: Instant,
    /// The first frame (boot sequence origin).
    pub boot: Instant,
    until: Instant,
    /// Ambient/looping motion wanted (e.g. first-run grid, waiting dots).
    pub continuous: bool,
    /// Window focused; continuous motion pauses when not.
    pub focused: bool,
}

impl Clock {
    pub fn new(now: Instant) -> Self {
        Self {
            now,
            boot: now,
            until: now,
            continuous: false,
            focused: true,
        }
    }

    /// Keep frames coming until `t`.
    pub fn keep_until(&mut self, t: Instant) {
        if t > self.until {
            self.until = t;
        }
    }

    /// Start the boot sequence at `t` (the first frame).
    pub fn start_boot(&mut self, t: Instant) {
        self.now = t;
        self.boot = t;
        self.keep_until(t + dur::BOOT);
    }

    /// Advance to a frame time.
    pub fn tick(&mut self, t: Instant) {
        if t > self.now {
            self.now = t;
        }
    }

    pub fn animating(&self) -> bool {
        self.now < self.until || (self.continuous && self.focused && !reduced())
    }

    /// Boot scanline progress 0..1 (1 = finished).
    pub fn boot_progress(&self) -> f32 {
        Tween::new(self.boot, dur::BOOT, ease::in_out_cubic).at(self.now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v0.8.2: the rarity glow is still unless the card works; then it
    /// breathes between 1 and 1 + swing, ending where it began; under Reduce
    /// motion it is static and slightly brighter.
    #[test]
    fn glow_breathes_only_while_working() {
        for c in [0.0, 0.1, 0.25, 0.5, 0.75, 0.99] {
            assert_eq!(glow_k(false, false, c), 1.0);
            assert_eq!(glow_k(false, true, c), 1.0);
            assert_eq!(glow_k(true, true, c), GLOW_STILL);
            let k = glow_k(true, false, c);
            assert!((1.0..=1.0 + GLOW_SWING + 1e-4).contains(&k), "{c}: {k}");
        }
        assert!((glow_k(true, false, 0.0) - 1.0).abs() < 1e-4);
        assert!((glow_k(true, false, 0.5) - (1.0 + GLOW_SWING)).abs() < 1e-4);
        const { assert!(GLOW_STILL > 1.0 && GLOW_STILL < 1.0 + GLOW_SWING) };
        assert_eq!(dur::GLOW, Duration::from_millis(2400));
    }

    #[test]
    fn curves_hit_their_ends() {
        for f in [
            ease::linear,
            ease::out_cubic,
            ease::in_out_cubic,
            ease::out_expo,
        ] {
            assert!(f(0.0).abs() < 1e-4);
            assert!((f(1.0) - 1.0).abs() < 1e-4);
        }
    }

    /// v0.5.2 calm: no curve overshoots its end (no bounce anywhere).
    #[test]
    fn no_curve_overshoots() {
        for f in [
            ease::linear,
            ease::out_cubic,
            ease::in_out_cubic,
            ease::out_expo,
        ] {
            let peak = (0..=100).map(|i| f(i as f32 / 100.0)).fold(0.0, f32::max);
            assert!(peak <= 1.0 + 1e-4);
        }
    }

    #[test]
    fn tween_delay_and_end() {
        let t0 = Instant::now();
        let tw = Tween::new(t0, Duration::from_millis(100), ease::linear)
            .delay(Duration::from_millis(50));
        assert_eq!(tw.at(t0), 0.0);
        assert_eq!(tw.at(t0 + Duration::from_millis(50)), 0.0);
        assert!((tw.at(t0 + Duration::from_millis(100)) - 0.5).abs() < 1e-3);
        assert_eq!(tw.at(t0 + Duration::from_millis(150)), 1.0);
        assert_eq!(tw.end(), t0 + Duration::from_millis(150));
    }

    #[test]
    fn animated_retargets_from_current_value() {
        let t0 = Instant::now();
        let mut a = Animated::new(0.0f32, t0);
        a.set(
            10.0,
            Tween::new(t0, Duration::from_millis(100), ease::linear),
        );
        let mid = t0 + Duration::from_millis(50);
        assert!((a.value(mid) - 5.0).abs() < 1e-3);
        a.set(
            0.0,
            Tween::new(mid, Duration::from_millis(100), ease::linear),
        );
        assert!((a.value(mid) - 5.0).abs() < 1e-3, "no jump");
        assert_eq!(a.value(mid + Duration::from_millis(100)), 0.0);
    }

    #[test]
    fn stagger_cascades() {
        let t0 = Instant::now();
        let at = t0 + Duration::from_millis(100);
        assert!(stagger(t0, 0, at) > stagger(t0, 1, at));
        assert!(stagger(t0, 1, at) > stagger(t0, 2, at));
        assert_eq!(stagger(t0, 3, stagger_end(t0, 4)), 1.0);
    }

    #[test]
    fn clock_idles_when_nothing_animates() {
        let t0 = Instant::now();
        let mut c = Clock::new(t0);
        assert!(!c.animating(), "idle = no frames");
        c.start_boot(t0);
        assert!(c.animating());
        c.tick(t0 + dur::BOOT);
        assert!(!c.animating());
        assert_eq!(c.boot_progress(), 1.0);
        c.continuous = true;
        assert!(c.animating());
        c.focused = false;
        assert!(!c.animating(), "paused when unfocused");
    }

    #[test]
    fn pulse_decays() {
        let t0 = Instant::now();
        assert_eq!(pulse(t0, t0), 1.0);
        assert!(pulse(t0, t0 + dur::PULSE / 2) < 0.5);
        assert_eq!(pulse(t0, t0 + dur::PULSE), 0.0);
    }
}
