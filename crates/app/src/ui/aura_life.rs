//! The life of the Quest aura (v0.10.6): what makes the glow round a card
//! breathe and wander instead of standing still. Pure math, no drawing:
//! `aura.rs` turns it into light.
//!
//! Two things move, organically and (v0.10.7) unmistakably:
//! - the whole bloom breathes in intensity, deeply, over a few seconds: a
//!   sum of three sines whose periods have irrational ratios, pushed toward
//!   its ends so it fills and empties, and never repeats;
//! - a few soft lobes (swellings of light on the frame's edge) each fade in
//!   and out on their own incommensurate rhythm and drift a little along the
//!   edge around a home spot. They never orbit and never sweep round.
//!
//! Every card gets its own phase from its matter id, so cards do not breathe
//! in step. Under Reduce motion everything is constant (a still, soft glow).
//! Common has no living glow, except a faint ember while its matter needs
//! you or works (`aura.rs` decides).
//! Tokens: `theme::quest_style::aura`.

use crate::theme::quest_style::aura as qa;
#[cfg(test)]
use daily_core::matters::Rarity;
use std::f32::consts::TAU;

/// Lobes per living card.
pub const LOBES: usize = 3;

/// A card's phase seed in [0, 1) from its matter id (FNV-1a: stable across
/// runs and platforms, unlike the std hasher).
pub fn seed(id: &str) -> f32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in id.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    // Avalanche (murmur3's finaliser): ids that differ in their last
    // character land far apart, not in neighbouring phases.
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    // 24 bits fit an f32 exactly.
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Three incommensurate sines in [0, 1] at time `t` (s). `periods` are in
/// seconds; `phase` (0..1) shifts each by a different fraction of a turn.
fn wave(t: f32, periods: [f32; 3], phase: f32) -> f32 {
    // Weights fall off so the slowest swell leads and the others ripple it.
    const W: [f32; 3] = [1.0, 0.62, 0.38];
    // Different multiples of the seed for each sine: the same seed never
    // lines the three up the same way twice.
    const K: [f32; 3] = [1.0, 2.718_281_7, 4.236_068];
    let mut s = 0.0;
    for i in 0..3 {
        // `t / p` in f64-free form: keep the argument small for precision.
        let turns = (t / periods[i] + phase * K[i]).fract();
        s += W[i] * (TAU * turns).sin();
    }
    (0.5 + 0.5 * s / (W[0] + W[1] + W[2])).clamp(0.0, 1.0)
}

/// How strong a rarity's glow is at its brightest (its widest bloom
/// layer, which carries the glow): Legendary the richest, then Epic, Rare;
/// Common's is its faint ember (shown only while it needs you or works).
#[cfg(test)]
pub fn strength(r: Rarity) -> f32 {
    match r {
        Rarity::Common => qa::EMBER_BLOOM[0],
        _ => qa::layers(r).bloom[0],
    }
}

/// The breath's level in [0, 1] at time `t` for card seed `seed`: three
/// incommensurate sines, pushed toward the ends (`BREATH_CONTRAST`) and
/// smoothed there, so it fills and empties instead of idling in the
/// middle. 0.5 under `reduced`.
pub fn level(t: f32, seed: f32, reduced: bool) -> f32 {
    if reduced {
        return 0.5;
    }
    let w = wave(t, qa::BREATH_PERIODS, seed);
    let x = (0.5 + qa::BREATH_CONTRAST * (w - 0.5)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The breath as a factor on the bloom's alphas: from `1 - BREATH_DEPTH`
/// to 1 (deeper, and brighter by `NEEDS_YOU_GAIN`, when the matter needs
/// you). Constant under `reduced`.
pub fn breath(t: f32, seed: f32, needs_you: bool, reduced: bool) -> f32 {
    let (depth, k) = if needs_you {
        (qa::BREATH_DEPTH * qa::NEEDS_YOU_DEPTH, qa::NEEDS_YOU_GAIN)
    } else {
        (qa::BREATH_DEPTH, 1.0)
    };
    k * (1.0 - depth + depth * level(t, seed, reduced))
}

/// The glow's overall intensity for rarity `r` (its strength times the
/// breath).
#[cfg(test)]
pub fn intensity(r: Rarity, t: f32, seed: f32, needs_you: bool, reduced: bool) -> f32 {
    (strength(r) * breath(t, seed, needs_you, reduced)).clamp(0.0, 1.0)
}

/// One lobe: where it sits on the perimeter (0..1, clockwise from the top
/// left corner) and how lit it is (0..1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lobe {
    pub at: f32,
    pub level: f32,
}

/// The lobes of a card with seed `seed` at time `t`. Home spots are spread
/// evenly round the frame (rotated by the seed); each drifts a little round
/// its home and fades in and out on its own rhythm. Constant under `reduced`.
pub fn lobes(t: f32, seed: f32, reduced: bool) -> [Lobe; LOBES] {
    std::array::from_fn(|i| {
        let fi = i as f32;
        // Irrational steps between lobes: no two share a rhythm.
        let ph = (seed + fi * 0.618_034).fract();
        let home = (seed * 0.731 + fi / LOBES as f32 + 0.11 * (ph - 0.5)).rem_euclid(1.0);
        if reduced {
            return Lobe {
                at: home,
                level: 0.5,
            };
        }
        let stretch = 1.0 + fi * qa::LOBE_STRETCH;
        let p = qa::LOBE_PERIODS.map(|p| p * stretch);
        let d = qa::DRIFT_PERIODS.map(|p| p * stretch);
        let drift = qa::DRIFT
            * (0.6 * (TAU * (t / d[0] + ph).fract()).sin()
                + 0.4 * (TAU * (t / d[1] + ph * std::f32::consts::SQRT_2).fract()).sin());
        // Shape the level so a lobe rests faint most of the time and swells
        // softly now and then (never on/off).
        let w = wave(t, p, ph);
        let x = (0.5 + qa::BREATH_CONTRAST * (w - 0.5)).clamp(0.0, 1.0);
        Lobe {
            at: (home + drift).rem_euclid(1.0),
            level: x * x * (3.0 - 2.0 * x),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: [Rarity; 4] = [
        Rarity::Common,
        Rarity::Rare,
        Rarity::Epic,
        Rarity::Legendary,
    ];

    /// Everything the glow shows at `t`: the breath and every lobe.
    fn state(t: f32, s: f32) -> Vec<f32> {
        let mut v = vec![intensity(Rarity::Legendary, t, s, false, false)];
        for l in lobes(t, s, false) {
            v.extend([l.at, l.level]);
        }
        v
    }

    #[test]
    fn deterministic_given_time_and_seed() {
        let s = seed("matter-42");
        assert_eq!(s, seed("matter-42"));
        for k in 0..200 {
            let t = k as f32 * 0.731;
            assert_eq!(state(t, s), state(t, s));
        }
    }

    #[test]
    fn bounded_in_unit_range() {
        for id in ["a", "b", "matter-1", "a much longer matter id 9"] {
            let s = seed(id);
            assert!((0.0..1.0).contains(&s), "{id}: {s}");
            for k in 0..3000 {
                let t = k as f32 * 0.173;
                for r in R {
                    for ny in [false, true] {
                        let i = intensity(r, t, s, ny, false);
                        assert!((0.0..=1.0).contains(&i), "{r:?} {t} {i}");
                        let b = breath(t, s, ny, false);
                        assert!((0.3..=1.15).contains(&b), "breath {b}");
                    }
                }
                for l in lobes(t, s, false) {
                    assert!((0.0..1.0).contains(&l.at) && (0.0..=1.0).contains(&l.level));
                }
            }
        }
    }

    /// The glow never visibly loops: for every candidate period up to five
    /// minutes, shifting by it changes the state somewhere in a minute.
    #[test]
    fn never_loops_within_minutes() {
        let s = seed("loop-check");
        let base: Vec<Vec<f32>> = (0..120).map(|k| state(k as f32 * 0.5, s)).collect();
        let mut period = 0.5f32;
        while period <= 300.0 {
            let diff = (0..120)
                .map(|k| {
                    let a = &base[k];
                    let b = state(k as f32 * 0.5 + period, s);
                    a.iter()
                        .zip(&b)
                        .map(|(x, y)| {
                            // Positions wrap round the perimeter.
                            let d = (x - y).abs();
                            d.min(1.0 - d)
                        })
                        .fold(0.0, f32::max)
                })
                .fold(0.0, f32::max);
            assert!(diff > 0.02, "repeats after {period} s ({diff})");
            period += 0.25;
        }
    }

    #[test]
    fn reduce_motion_is_constant() {
        let s = seed("still");
        for r in R {
            let a = intensity(r, 0.0, s, false, true);
            for k in 1..100 {
                let t = k as f32 * 1.37;
                assert_eq!(intensity(r, t, s, false, true), a);
                assert_eq!(breath(t, s, true, true), breath(0.0, s, true, true));
                assert_eq!(lobes(t, s, true), lobes(0.0, s, true));
            }
        }
        // But alive otherwise.
        let a = intensity(Rarity::Epic, 0.0, s, false, false);
        assert!(
            (1..100).any(|k| (intensity(Rarity::Epic, k as f32, s, false, false) - a).abs() > 0.01)
        );
    }

    /// Rarer is brighter: Legendary > Epic > Rare > Common's ember, on
    /// average and at the peak, whatever the seed.
    #[test]
    fn rarity_ordering_holds() {
        for id in ["x", "y", "z"] {
            let s = seed(id);
            let stats = |r| {
                let v: Vec<f32> = (0..2000)
                    .map(|k| intensity(r, k as f32 * 0.29, s, false, false))
                    .collect();
                let mean = v.iter().sum::<f32>() / v.len() as f32;
                (mean, v.iter().copied().fold(0.0, f32::max))
            };
            let v = R.map(stats);
            for w in v.windows(2) {
                assert!(w[0].0 < w[1].0 && w[0].1 < w[1].1, "{id}: {v:?}");
            }
            assert!(v[0].1 <= 0.4, "Common's ember stays faint: {v:?}");
        }
    }

    /// The breath is deep (v0.10.7): it really fills and empties within
    /// seconds, not a few percent over half a minute.
    #[test]
    fn breath_is_deep_and_quick() {
        for id in ["m-1", "m-2", "m-3"] {
            let s = seed(id);
            // Over any 10 s window it swings by at least a third.
            for start in 0..30 {
                let v: Vec<f32> = (0..100)
                    .map(|k| breath(start as f32 * 10.0 + k as f32 * 0.1, s, false, false))
                    .collect();
                let (lo, hi) = v
                    .iter()
                    .fold((f32::MAX, 0.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
                assert!(hi - lo > 0.33, "{id} @{start}0 s: {lo}..{hi}");
            }
        }
    }

    #[test]
    fn needs_you_breathes_a_little_brighter() {
        let s = seed("ask");
        let peak = |ny| {
            (0..2000)
                .map(|k| intensity(Rarity::Rare, k as f32 * 0.1, s, ny, false))
                .fold(0.0, f32::max)
        };
        assert!(peak(true) > peak(false));
    }

    /// Different matters get different phases: cards do not breathe in step.
    #[test]
    fn seed_offsets_differ_per_matter() {
        let ids = ["m-1", "m-2", "m-3", "m-4", "inbox", "release"];
        let seeds: Vec<f32> = ids.iter().map(|i| seed(i)).collect();
        for i in 0..seeds.len() {
            for j in i + 1..seeds.len() {
                assert!((seeds[i] - seeds[j]).abs() > 1e-4, "{} {}", ids[i], ids[j]);
            }
        }
        let a = |s| intensity(Rarity::Epic, 3.0, s, false, false);
        assert!((a(seeds[0]) - a(seeds[1])).abs() > 1e-3);
        assert_ne!(lobes(3.0, seeds[0], false), lobes(3.0, seeds[1], false));
    }

    /// Lobes drift only a little round their home: they never travel round
    /// the frame (no spinning border).
    #[test]
    fn lobes_wander_but_never_orbit() {
        let s = seed("drift");
        let home = lobes(0.0, s, true);
        for k in 0..4000 {
            let now = lobes(k as f32 * 0.37, s, false);
            for (h, n) in home.iter().zip(now) {
                let d = (h.at - n.at).abs();
                assert!(d.min(1.0 - d) <= qa::DRIFT + 1e-4, "{d}");
            }
        }
        // And they do move.
        let a = lobes(0.0, s, false)[0].at;
        assert!((1..200).any(|k| (lobes(k as f32, s, false)[0].at - a).abs() > 0.005));
    }
}
