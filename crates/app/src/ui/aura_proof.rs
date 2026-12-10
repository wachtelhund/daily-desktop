//! Proof that the Quest glow lives (v0.10.7): the Quest Log is rendered
//! headlessly (the snap infra, tiny-skia) at moments seconds apart and the
//! pixels in the band round each card are measured. The glow must change
//! visibly over time and stand out clearly against the parchment.

use super::snap::{SIZE, demo_app, settings};
use super::*;
use daily_core::matters::Rarity;
use std::collections::HashMap;
use std::time::Duration;

/// An RGBA frame (physical px, @2x).
struct Frame {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Frame {
    fn rgb(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.w + x) * 4;
        [
            f32::from(self.px[i]),
            f32::from(self.px[i + 1]),
            f32::from(self.px[i + 2]),
        ]
    }
}

/// Render `a` (after one draw that records where the cards are) and read
/// the pixels back.
fn render(a: &App, tag: &str) -> Frame {
    draw_twice_then_read(a, tag)
}

fn draw_twice_then_read(a: &App, tag: &str) -> Frame {
    let mut sim = iced_test::Simulator::with_size(settings(), SIZE, view(a));
    let _ = sim.snapshot(&theme::theme());
    drop(sim);
    let dir = std::env::temp_dir().join(format!("daily-aura-proof-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = super::snap::render_el(view(a), &dir, tag, SIZE);
    let dec = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("open png"),
    ));
    let mut r = dec.read_info().expect("png info");
    let mut buf = vec![0; r.output_buffer_size().expect("size")];
    let info = r.next_frame(&mut buf).expect("png frame");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    // Keep a copy to look at when asked (AURA_PROOF_DIR); else clean up.
    if let Ok(keep) = std::env::var("AURA_PROOF_DIR") {
        let _ = std::fs::create_dir_all(&keep);
        let _ = std::fs::copy(
            &path,
            std::path::Path::new(&keep).join(format!("{tag}.png")),
        );
    }
    let _ = std::fs::remove_file(&path);
    Frame {
        w: info.width as usize,
        h: info.height as usize,
        px: buf,
    }
}

/// The Quest Log with the first cards one per rarity, its glow clock at
/// `life` seconds.
fn quest_log(life: Duration) -> (App, HashMap<String, Rarity>) {
    let mut a = demo_app(demo::snapshot());
    a.look = theme::Kind::Quest;
    theme::set_kind(theme::Kind::Quest);
    super::snap_ui3::rarity_four(&mut a);
    // Long settled: no entrance motion, only the living glow.
    let t0 = a.clock.boot + Duration::from_secs(600);
    a.clock.boot = t0 - life;
    a.page_since = t0 - Duration::from_secs(300);
    a.cards_since = t0 - Duration::from_secs(300);
    a.modal_since = t0 - Duration::from_secs(300);
    a.clock.now = t0;
    let rar = a
        .snap
        .matters
        .iter()
        .map(|m| (m.id.clone(), m.rarity))
        .collect();
    (a, rar)
}

/// Where the cards were drawn (logical px), after a render.
fn card_rects(a: &App) -> Vec<(String, iced::Rectangle)> {
    super::snap::draw_once(a);
    a.card_rects
        .borrow()
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect()
}

/// The pixels (physical) in the band just outside card `r`, `reach`
/// logical px wide, not inside any card.
fn band(r: iced::Rectangle, reach: f32, all: &[iced::Rectangle], f: &Frame) -> Vec<(usize, usize)> {
    let s = 2.0;
    let inside = |x: f32, y: f32, c: &iced::Rectangle| {
        x >= c.x && x < c.x + c.width && y >= c.y && y < c.y + c.height
    };
    let x0 = ((r.x - reach) * s).max(0.0) as usize;
    let y0 = ((r.y - reach) * s).max(0.0) as usize;
    let x1 = (((r.x + r.width + reach) * s) as usize).min(f.w);
    let y1 = (((r.y + r.height + reach) * s) as usize).min(f.h);
    let mut v = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let (lx, ly) = ((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
            if !all.iter().any(|c| inside(lx, ly, c)) {
                v.push((x, y));
            }
        }
    }
    v
}

/// sRGB (0..255) to CIE L*a*b* (D65).
fn lab(c: [f32; 3]) -> [f32; 3] {
    let lin = |u: f32| {
        let u = u / 255.0;
        if u <= 0.04045 {
            u / 12.92
        } else {
            ((u + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b] = c.map(lin);
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f32| {
        if t > 0.008_856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn delta_e(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (lab(a), lab(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn luma(c: [f32; 3]) -> f32 {
    (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255.0
}

/// Change over time in one band: mean and max channel delta (0..255) and
/// the share of pixels that changed by more than 2 levels.
fn change(px: &[(usize, usize)], a: &Frame, b: &Frame) -> (f32, f32, f32) {
    let (mut sum, mut max, mut changed) = (0.0f32, 0.0f32, 0usize);
    for &(x, y) in px {
        let (p, q) = (a.rgb(x, y), b.rgb(x, y));
        let d = (0..3).map(|i| (p[i] - q[i]).abs()).fold(0.0, f32::max);
        sum += d;
        max = max.max(d);
        if d > 2.0 {
            changed += 1;
        }
    }
    let n = px.len().max(1) as f32;
    (sum / n, max, 100.0 * changed as f32 / n)
}

/// Peak contrast of the glow against the bare parchment in one band: the
/// brightest ring's delta E and luminance delta (the 98th percentile, so a
/// stray pixel does not decide it).
fn contrast(px: &[(usize, usize)], glow: &Frame, bare: &Frame) -> (f32, f32) {
    let mut de: Vec<f32> = px
        .iter()
        .map(|&(x, y)| delta_e(glow.rgb(x, y), bare.rgb(x, y)))
        .collect();
    let mut dl: Vec<f32> = px
        .iter()
        .map(|&(x, y)| (luma(glow.rgb(x, y)) - luma(bare.rgb(x, y))).abs())
        .collect();
    let p98 = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() * 98 / 100).copied().unwrap_or(0.0)
    };
    (p98(&mut de), p98(&mut dl))
}

/// The living Quest glow changes visibly over seconds and stands out from
/// the parchment. Numbers are printed (`--nocapture`) for the report.
#[test]
fn quest_glow_visibly_lives_on_parchment() {
    motion::set_reduced(false);
    let at = |s: f32, tag: &str| {
        let (a, rar) = quest_log(Duration::from_secs_f32(s));
        let rects = card_rects(&a);
        let f = render(&a, &format!("{tag}{}", (s * 10.0) as u32));
        (f, rects, rar)
    };
    // (Off screen the glow pauses; the window is on screen here.)
    let (t0, rects, rar) = at(30.0, "glow");
    let (t1, _, _) = at(31.5, "glow");
    let (t2, _, _) = at(34.0, "glow");
    // The bare parchment: the same Quest Log with no aura drawn.
    super::aura::OFF.with(|o| o.set(true));
    let (bare, _, _) = at(30.0, "bare");
    let (bare2, _, _) = at(34.0, "bare");
    super::aura::OFF.with(|o| o.set(false));
    theme::set_kind(theme::Kind::Classic);

    let all: Vec<iced::Rectangle> = rects.iter().map(|(_, r)| *r).collect();
    let reach = theme::quest_style::aura::REACH + 1.0;
    let mut seen = 0;
    let mut fails = Vec::new();
    for (id, r) in &rects {
        let rarity = rar[id];
        if rarity == Rarity::Common {
            continue;
        }
        seen += 1;
        let px = band(*r, reach, &all, &t0);
        let (m1, x1, p1) = change(&px, &t0, &t1);
        let (m2, x2, p2) = change(&px, &t0, &t2);
        let (de, dl) = contrast(&px, &t0, &bare);
        // The noise floor: the bare page over the same 4 s.
        let (_, floor, _) = change(&px, &bare, &bare2);
        assert!(floor <= 2.0, "only the glow moves in the band ({floor})");
        eprintln!(
            "aura proof {rarity:?}: 1.5 s apart: mean {m1:.2} max {x1:.0} changed {p1:.1}% | \
             4 s apart: mean {m2:.2} max {x2:.0} changed {p2:.1}% | \
             peak vs parchment: dE {de:.1}, luminance {:.1}%",
            dl * 100.0
        );
        // (v0.10.6 measured here: max 11-38 levels, mean 1-4, dE 50-97.)
        let checks = [
            (x1 >= 32.0, "the glow visibly changes within 1.5 s"),
            (x2 >= 24.0, "and is still moving 4 s on"),
            (m1 >= 8.0, "the whole band changes, not a few pixels"),
            (p1 >= 50.0 || p2 >= 50.0, "most of the band changes"),
            (de >= 36.0, "clearly visible on parchment"),
        ];
        fails.extend(
            checks
                .into_iter()
                .filter(|c| !c.0)
                .map(|c| format!("{rarity:?}: {}", c.1)),
        );
    }
    assert!(fails.is_empty(), "{fails:?}");
    assert!(seen >= 3, "rare, epic and legendary cards measured");
}

/// Frames really keep coming (v0.10.7): the whole Quest Log, driven through
/// iced's own `UserInterface` as the app's event loop drives it, keeps asking
/// for the glow's next frame at about `LIFE_FPS` on every redraw, also after
/// the window lost focus (another app in front, the window still visible).
/// Nothing in the tree (scrollable, mouse area, responsive) swallows it.
#[test]
fn living_glow_keeps_asking_for_frames_through_the_whole_tree() {
    use iced::window::RedrawRequest;
    use iced_graphics::core::renderer::Headless;
    use iced_test::runtime::user_interface::{self, UserInterface};
    motion::set_reduced(false);
    let (a, _) = quest_log(Duration::from_secs(30));
    // Loads the fonts and records where the cards are.
    super::snap::draw_once(&a);
    let mut renderer =
        iced_test::futures::futures::executor::block_on(<iced::Renderer as Headless>::new(
            theme::DEFAULT_FONT,
            theme::size::BODY.into(),
            Some("tiny-skia"),
        ))
        .expect("headless renderer");
    let th = theme::theme();
    let style = iced_graphics::core::renderer::Style {
        text_color: iced::Color::BLACK,
    };
    let cursor = iced::mouse::Cursor::Unavailable;
    let mut ui = UserInterface::build(
        view(&a),
        iced::Size::new(SIZE.0, SIZE.1),
        user_interface::Cache::default(),
        &mut renderer,
    );
    let mut msgs = Vec::new();
    // Let the hover edges' first ease (from their creation) settle: only
    // the glow may ask for frames then.
    std::thread::sleep(Duration::from_millis(2 * crate::theme::motion::HOVER_MS));
    let start = std::time::Instant::now();
    let frame = Duration::from_secs_f32(1.0 / theme::quest_style::aura::LIFE_FPS);
    let mut asked = 0;
    for k in 0..90u32 {
        let now = start + frame * k;
        let mut events = vec![iced::Event::Window(iced::window::Event::RedrawRequested(
            now,
        ))];
        // A third of the way in, another app takes focus.
        if k == 30 {
            events.insert(0, iced::Event::Window(iced::window::Event::Unfocused));
        }
        let (state, _) = ui.update(
            &events,
            cursor,
            &mut renderer,
            &mut iced_graphics::core::clipboard::Null,
            &mut msgs,
        );
        ui.draw(&mut renderer, &th, &style, cursor);
        if let user_interface::State::Updated { redraw_request, .. } = state {
            match redraw_request {
                RedrawRequest::At(at) if at > now && at <= now + frame * 2 => asked += 1,
                // The first frame puts the glow where the cards now are.
                RedrawRequest::NextFrame if k == 0 => asked += 1,
                other => panic!("frame {k}: no next frame asked ({other:?})"),
            }
        }
    }
    // Minimized / hidden / covered: the glow asks for no frames at all.
    drop(ui);
    let mut hidden = a;
    hidden.clock.visible = false;
    let mut ui = UserInterface::build(
        view(&hidden),
        iced::Size::new(SIZE.0, SIZE.1),
        user_interface::Cache::default(),
        &mut renderer,
    );
    std::thread::sleep(Duration::from_millis(2 * crate::theme::motion::HOVER_MS));
    let now = std::time::Instant::now();
    for k in 0..3 {
        let (state, _) = ui.update(
            &[iced::Event::Window(iced::window::Event::RedrawRequested(
                now + frame * k,
            ))],
            cursor,
            &mut renderer,
            &mut iced_graphics::core::clipboard::Null,
            &mut msgs,
        );
        ui.draw(&mut renderer, &th, &style, cursor);
        if k > 0
            && let user_interface::State::Updated { redraw_request, .. } = state
        {
            assert_eq!(redraw_request, RedrawRequest::Wait, "off screen: paused");
        }
    }
    theme::set_kind(theme::Kind::Classic);
    eprintln!(
        "aura frames: {asked}/90 redraws asked for the glow's next frame (60 of them unfocused)"
    );
    assert_eq!(asked, 90);
}
