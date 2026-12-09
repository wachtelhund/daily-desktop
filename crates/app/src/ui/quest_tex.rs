//! Quest textures (v0.9.1), generated in code, once, then cached: parchment
//! (mottling, fibres, blotches, a ragged burnt rim) and stone (grain, specks,
//! faint cracks). No image file, no third-party asset: value noise from an
//! integer hash, mixed with the sampled Quest colours (`theme::quest`).
//!
//! Each texture is one RGBA buffer behind an `image::Handle` (a `OnceLock`),
//! stretched over the panel it backs; drawing it is a single textured quad.

use crate::theme::quest as q;
use iced::Color;
use iced::widget::image;
use std::sync::OnceLock;

/// Parchment texture size (px). Stretched over a page; the grain is sized
/// for that.
pub const PARCHMENT: (u32, u32) = (768, 576);
/// Stone texture size (px); stone grain is fine, so a smaller buffer.
pub const STONE: (u32, u32) = (384, 384);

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
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(x - x0), smooth(y - y0));
    let (ix, iy) = (x0 as i32, y0 as i32);
    let a = hash(ix, iy, seed);
    let b = hash(ix + 1, iy, seed);
    let c = hash(ix, iy + 1, seed);
    let d = hash(ix + 1, iy + 1, seed);
    let top = a + (b - a) * fx;
    let bottom = c + (d - c) * fx;
    top + (bottom - top) * fy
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

/// The parchment colour at (u, v) in 0..1 (no rim: see [`rim`]).
fn parchment_at(u: f32, v: f32) -> Color {
    // Derived from the sampled centre: a lighter warm highlight toward the
    // middle and darker orange-brown blotches.
    let light = Color::from_rgb8(0xe6, 0xbf, 0x86);
    let blotch = Color::from_rgb8(0xb8, 0x80, 0x48);
    let (dx, dy) = (u - 0.5, v - 0.5);
    let centre = 1.0 - (dx * dx + dy * dy).sqrt() * 1.6;
    let mottle = fbm(u * 5.0, v * 4.0, 3, 11);
    let mut c = lerp(
        q::PARCHMENT,
        light,
        centre.max(0.0) * 0.55 + (mottle - 0.5) * 0.5,
    );
    let b = smoothstep(0.60, 0.78, fbm(u * 3.2 + 7.0, v * 2.6 + 3.0, 3, 29));
    c = lerp(c, blotch, b * 0.32);
    // Grain and fibres (fibres: noise stretched along the sheet).
    let grain = noise(u * 260.0, v * 200.0, 41);
    let fibre = fbm(u * 90.0, v * 9.0, 2, 53);
    scale(c, 1.0 + (grain - 0.5) * 0.07 + (fibre - 0.5) * 0.10)
}

/// How burnt the sheet is at (u, v): 0 inside, 1 at the ragged rim.
fn rim(u: f32, v: f32) -> f32 {
    let d = u.min(1.0 - u).min(v.min(1.0 - v));
    let ragged = d + (fbm(u * 26.0, v * 26.0, 3, 67) - 0.5) * 0.03;
    1.0 - smoothstep(0.0, 0.04, ragged)
}

fn parchment_rgba() -> Vec<u8> {
    let (w, h) = PARCHMENT;
    let burnt = Color::from_rgb8(0x5a, 0x34, 0x1f);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = parchment_at(u, v);
            let r = rim(u, v);
            c = lerp(c, q::PARCHMENT_EDGE, r * 0.9);
            c = lerp(c, burnt, smoothstep(0.75, 1.0, r));
            out.extend_from_slice(&rgba(c));
        }
    }
    out
}

fn stone_rgba() -> Vec<u8> {
    let (w, h) = STONE;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let grain = fbm(u * 70.0, v * 70.0, 3, 101);
            let speck = noise(u * 180.0, v * 180.0, 113);
            // Cracks: thin dark ridges where a noise field crosses 0.5.
            let crack = 1.0 - smoothstep(0.0, 0.025, (fbm(u * 6.0, v * 6.0, 3, 127) - 0.5).abs());
            let mut k = 1.0 + (grain - 0.5) * 0.28 + (speck - 0.5) * 0.16;
            k -= crack * 0.12;
            out.extend_from_slice(&rgba(scale(q::STONE, k)));
        }
    }
    out
}

fn rgba(c: Color) -> [u8; 4] {
    let to = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [to(c.r), to(c.g), to(c.b), 255]
}

/// The parchment, generated on first use and kept for the process.
pub fn parchment() -> image::Handle {
    static H: OnceLock<image::Handle> = OnceLock::new();
    H.get_or_init(|| image::Handle::from_rgba(PARCHMENT.0, PARCHMENT.1, parchment_rgba()))
        .clone()
}

/// The stone, generated on first use and kept for the process.
pub fn stone() -> image::Handle {
    static H: OnceLock<image::Handle> = OnceLock::new();
    H.get_or_init(|| image::Handle::from_rgba(STONE.0, STONE.1, stone_rgba()))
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

    /// Where text sits (inside the rim): body ink is >= 7:1 on the mean
    /// parchment and >= 4.5:1 even on the darkest 1 % of it.
    #[test]
    fn ink_reads_on_the_parchment() {
        let mut shades: Vec<f32> = Vec::new();
        let (mut r, mut g, mut b, mut n) = (0.0, 0.0, 0.0, 0.0);
        for y in (0..100).map(|i| 0.12 + 0.76 * i as f32 / 100.0) {
            for x in (0..100).map(|i| 0.10 + 0.80 * i as f32 / 100.0) {
                let c = parchment_at(x, y);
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

    #[test]
    fn the_rim_is_burnt_and_the_inside_is_not() {
        assert!(rim(0.5, 0.5) < 0.01);
        // Ragged: judged on average along each edge.
        let mean =
            |f: &dyn Fn(f32) -> f32| (0..200).map(|i| f(i as f32 / 200.0)).sum::<f32>() / 200.0;
        for edge in [
            &(|t| rim(0.0, t)) as &dyn Fn(f32) -> f32,
            &|t| rim(0.999, t),
            &|t| rim(t, 0.0),
            &|t| rim(t, 0.999),
        ] {
            assert!(mean(edge) > 0.6);
        }
    }

    #[test]
    fn textures_are_generated_once() {
        let a = parchment();
        let b = parchment();
        assert_eq!(a.id(), b.id());
        let s = stone();
        assert_eq!(s.id(), stone().id());
    }
}
