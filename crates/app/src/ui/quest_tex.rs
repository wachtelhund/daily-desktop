//! Quest textures (v0.9.1), generated in code, once, then cached. No image
//! file, no third-party asset: value noise from an integer hash, mixed with
//! the sampled Quest colours (`theme::quest`).
//!
//! - Parchment base: the smooth large-scale part (warm centre, mottling,
//!   blotches). Smooth, so it may stretch over a page.
//! - Grain tile: seamless fine grain and fibres as a darkening overlay, drawn
//!   tiled at a fixed scale ([`TILE`] logical px), never stretched.
//! - Stone tile: seamless grain, specks and faint cracks, tiled the same way.
//!
//! The parchment's ragged burnt rim is drawn as geometry at a fixed width
//! (`ui/quest_draw.rs`). Each buffer sits behind an `image::Handle` in a
//! `OnceLock`: generated on first use, then only drawn.

use crate::theme::quest as q;
use iced::Color;
use iced::widget::image;
use std::sync::OnceLock;

/// Parchment base size (px); smooth, stretched.
pub const PARCHMENT: (u32, u32) = (384, 288);
/// Tile buffers (px, square) and the logical size they are drawn at (2 px
/// per logical px: crisp on Retina).
pub const TILE_PX: u32 = 512;
pub const TILE: f32 = 256.0;

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Value noise in 0..1 at (x, y) (cells of 1.0).
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    noise_p(x, y, (0, 0), seed)
}

/// Value noise that repeats every `period` cells (0 = never), so a tile
/// built from it is seamless.
fn noise_p(x: f32, y: f32, period: (i32, i32), seed: u32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(x - x0), smooth(y - y0));
    let (ix, iy) = (x0 as i32, y0 as i32);
    let wrap = |v: i32, p: i32| if p > 0 { v.rem_euclid(p) } else { v };
    let (px, py) = period;
    let (x1, y1) = (wrap(ix + 1, px), wrap(iy + 1, py));
    let (ix, iy) = (wrap(ix, px), wrap(iy, py));
    let a = hash(ix, iy, seed);
    let b = hash(x1, iy, seed);
    let c = hash(ix, y1, seed);
    let d = hash(x1, y1, seed);
    let top = a + (b - a) * fx;
    let bottom = c + (d - c) * fx;
    top + (bottom - top) * fy
}

/// Seamless fractal noise over the unit square: `cells` across at the first
/// octave (each octave doubles it), repeating at 1.0.
fn fbm_tile(u: f32, v: f32, cells: (i32, i32), octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    let (mut cx, mut cy) = cells;
    for o in 0..octaves {
        sum += noise_p(u * cx as f32, v * cy as f32, (cx, cy), seed + o) * amp;
        norm += amp;
        amp *= 0.5;
        cx *= 2;
        cy *= 2;
    }
    sum / norm
}

/// Fractal noise, `octaves` layers, in 0..1.
fn fbm(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0, 1.0, 0.0, 1.0);
    for o in 0..octaves {
        sum += noise(x * f, y * f, seed + o) * amp;
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

fn lerp(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
}

fn scale(c: Color, k: f32) -> Color {
    Color {
        r: (c.r * k).clamp(0.0, 1.0),
        g: (c.g * k).clamp(0.0, 1.0),
        b: (c.b * k).clamp(0.0, 1.0),
        a: 1.0,
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    smooth(((x - e0) / (e1 - e0)).clamp(0.0, 1.0))
}

/// The parchment base colour at (u, v) in 0..1: warm centre, mottling,
/// blotches (the grain is the tile on top, the rim is drawn).
fn parchment_at(u: f32, v: f32) -> Color {
    // Derived from the sampled centre: a lighter warm middle and darker
    // orange-brown blotches.
    let light = Color::from_rgb8(0xe6, 0xbf, 0x86);
    let blotch = Color::from_rgb8(0xb8, 0x80, 0x48);
    let (dx, dy) = (u - 0.5, v - 0.5);
    let centre = 1.0 - (dx * dx + dy * dy).sqrt() * 1.6;
    let mottle = fbm(u * 5.0, v * 4.0, 3, 11);
    let c = lerp(
        q::PARCHMENT,
        light,
        centre.max(0.0) * 0.55 + (mottle - 0.5) * 0.5,
    );
    let b = smoothstep(0.60, 0.78, fbm(u * 3.2 + 7.0, v * 2.6 + 3.0, 3, 29));
    lerp(c, blotch, b * 0.30)
}

/// The grain tile's darkening at (u, v) in 0..1 (seamless): 0..~0.2.
fn grain_at(u: f32, v: f32) -> f32 {
    let grain = fbm_tile(u, v, (96, 96), 2, 41);
    // Fibres run along the sheet (horizontal), long and faint.
    let fibre = fbm_tile(u, v, (4, 40), 3, 53);
    let speck = noise_p(u * 160.0, v * 160.0, (160, 160), 59);
    let dark_speck = smoothstep(0.88, 0.97, speck) * 0.18;
    ((0.5 - grain) * 0.18 + (0.5 - fibre) * 0.12 + dark_speck).clamp(0.0, 0.22)
}

/// The grain overlay colour (alpha = how much it darkens).
pub const GRAIN: Color = Color::from_rgb(
    0x4a as f32 / 255.0,
    0x2c as f32 / 255.0,
    0x14 as f32 / 255.0,
);

fn parchment_rgba() -> Vec<u8> {
    let (w, h) = PARCHMENT;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            out.extend_from_slice(&rgba(parchment_at(u, v), 1.0));
        }
    }
    out
}

fn grain_rgba() -> Vec<u8> {
    let n = TILE_PX;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let a = grain_at(x as f32 / n as f32, y as f32 / n as f32);
            out.extend_from_slice(&rgba(GRAIN, a));
        }
    }
    out
}

fn stone_rgba() -> Vec<u8> {
    let n = TILE_PX;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            let grain = fbm_tile(u, v, (48, 48), 3, 101);
            let speck = noise_p(u * 220.0, v * 220.0, (220, 220), 113);
            // Cracks: thin dark ridges where a noise field crosses 0.5.
            let crack = 1.0 - smoothstep(0.0, 0.02, (fbm_tile(u, v, (5, 5), 3, 127) - 0.5).abs());
            let k = 1.0 + (grain - 0.5) * 0.30 + (speck - 0.5) * 0.18 - crack * 0.14;
            out.extend_from_slice(&rgba(scale(q::STONE, k), 1.0));
        }
    }
    out
}

fn rgba(c: Color, a: f32) -> [u8; 4] {
    let to = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [to(c.r), to(c.g), to(c.b), to(a)]
}

/// Ragged-edge profile in 0..1 along an edge at position `t` (px), for
/// edge `seed`: the burnt rim's depth varies with it.
pub fn ragged(t: f32, seed: u32) -> f32 {
    fbm(t * 0.045, seed as f32 * 13.7, 3, 71 + seed)
}

/// The parchment, generated on first use and kept for the process.
pub fn parchment() -> image::Handle {
    static H: OnceLock<image::Handle> = OnceLock::new();
    H.get_or_init(|| image::Handle::from_rgba(PARCHMENT.0, PARCHMENT.1, parchment_rgba()))
        .clone()
}

/// The seamless grain tile (darkening overlay for the parchment).
pub fn grain() -> image::Handle {
    static H: OnceLock<image::Handle> = OnceLock::new();
    H.get_or_init(|| image::Handle::from_rgba(TILE_PX, TILE_PX, grain_rgba()))
        .clone()
}

/// The seamless stone tile.
pub fn stone() -> image::Handle {
    static H: OnceLock<image::Handle> = OnceLock::new();
    H.get_or_init(|| image::Handle::from_rgba(TILE_PX, TILE_PX, stone_rgba()))
        .clone()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn lum(c: Color) -> f32 {
        let f = |v: f32| {
            if v <= 0.039_28 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    }

    pub fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn over(c: Color, a: f32) -> Color {
        lerp(c, GRAIN, a)
    }

    /// Where text sits: body ink is >= 7:1 on the mean parchment (base plus
    /// grain) and >= 4.5:1 even on the darkest 1 % of it.
    #[test]
    fn ink_reads_on_the_parchment() {
        let mut shades: Vec<f32> = Vec::new();
        let (mut r, mut g, mut b, mut n) = (0.0, 0.0, 0.0, 0.0);
        for j in 0..120 {
            for i in 0..120 {
                let (u, v) = (0.05 + 0.9 * i as f32 / 120.0, 0.05 + 0.9 * j as f32 / 120.0);
                // The tile repeats; sample it at a different phase.
                let c = over(
                    parchment_at(u, v),
                    grain_at((u * 3.7).fract(), (v * 2.9).fract()),
                );
                shades.push(lum(c));
                r += c.r;
                g += c.g;
                b += c.b;
                n += 1.0;
            }
        }
        let mean = Color::from_rgb(r / n, g / n, b / n);
        assert!(contrast(q::INK, mean) >= 7.0, "{}", contrast(q::INK, mean));
        shades.sort_by(f32::total_cmp);
        let dark = shades[shades.len() / 100];
        let c = (dark + 0.05) / (lum(q::INK) + 0.05);
        assert!(c >= 4.5, "darkest 1 %: {c}");
    }

    /// The tiles are seamless: opposite edges match.
    #[test]
    fn tiles_are_seamless() {
        for i in 0..64 {
            let t = i as f32 / 64.0;
            assert!((grain_at(0.0, t) - grain_at(1.0, t)).abs() < 1e-4);
            assert!((grain_at(t, 0.0) - grain_at(t, 1.0)).abs() < 1e-4);
            let s = |u, v| fbm_tile(u, v, (48, 48), 3, 101);
            assert!((s(0.0, t) - s(1.0, t)).abs() < 1e-4);
        }
    }

    #[test]
    fn textures_are_generated_once() {
        let a = parchment();
        let b = parchment();
        assert_eq!(a.id(), b.id());
        assert_eq!(grain().id(), grain().id());
        let s = stone();
        assert_eq!(s.id(), stone().id());
    }
}
