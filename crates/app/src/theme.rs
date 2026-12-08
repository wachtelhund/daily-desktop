//! Daily design system (v0.2.0 "premium synthwave"): every design token lives
//! here (COMMON.md, "v0.2.0 REDESIGN"). No other module may hard-code a colour,
//! radius, spacing, font size or glow value; use these tokens, the style
//! functions below and the widgets in `ui/widgets.rs`.
//!
//! Rules encoded here:
//! - Dark only: near-black purple base, panels a step lighter, gradient edges
//!   (violet -> magenta -> cyan at low alpha). Hot orange only for urgent/errors.
//! - Glow ONLY on focus, active/selected, status dots, key numbers and CTAs:
//!   a soft outer shadow in the accent colour at low alpha. Never on body text
//!   or whole cards.
//! - Hover is a discreet colour/border change. No lift, no scale, no stagger.
//! - Numbers, times, dates, counters and shortcuts use [`MONO`]; UI text [`SANS`].
//! - Text meets WCAG AA (>= 4.5:1) on every surface (tested below).
//! - 8 px grid: spacing 4/8/12/16/24/32/48; card radius 14.

#![allow(dead_code)] // design-system kit: pages adopt it progressively

use iced::gradient::Linear;
use iced::widget::{button, container};
use iced::{Background, Border, Color, Font, Gradient, Radians, Shadow, Theme, Vector, font};

// ---------------------------------------------------------------------------
// Colour tokens
// ---------------------------------------------------------------------------

const fn hex(rgb: u32) -> Color {
    Color {
        r: ((rgb >> 16) & 0xff) as f32 / 255.0,
        g: ((rgb >> 8) & 0xff) as f32 / 255.0,
        b: (rgb & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

pub const fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

pub mod color {
    use super::*;

    /// Window background (near-black purple).
    pub const BG: Color = hex(0x0a0414);
    /// Sidebar, top bar, sheets.
    pub const BG_RAISED: Color = hex(0x100620);
    /// Cards and panels.
    pub const SURFACE: Color = hex(0x170a2e);
    /// Insets inside a panel, inputs, raised rows.
    pub const SURFACE_2: Color = hex(0x1d0f3a);
    /// Hovered rows / buttons.
    pub const SURFACE_HOVER: Color = hex(0x241347);
    /// Selected rows / pressed.
    pub const SURFACE_ACTIVE: Color = hex(0x2b1756);
    /// Hairline borders and dividers.
    pub const BORDER: Color = hex(0x2a1a4d);
    pub const BORDER_HOVER: Color = hex(0x4a2f85);

    /// Primary text.
    pub const TEXT: Color = hex(0xf2eaff);
    /// Secondary text (AA on every surface).
    pub const TEXT_MUTED: Color = hex(0xb9a8d9);
    /// Tertiary labels (small caps, hints); still AA on every surface.
    pub const TEXT_FAINT: Color = hex(0x9a88bf);
    /// Text on a magenta/cyan fill.
    pub const TEXT_ON_ACCENT: Color = hex(0x0a0414);

    /// Neon magenta: primary action, key accent, "needs you".
    pub const MAGENTA: Color = hex(0xff2bd6);
    /// Cyan: numbers, focus, ok/live.
    pub const CYAN: Color = hex(0x00f0ff);
    /// Electric violet: selection, secondary accent (never text).
    pub const VIOLET: Color = hex(0x8a2bff);
    /// Hot orange: urgent and errors only.
    pub const ORANGE: Color = hex(0xff7a1a);
    /// Lighter violet usable as text/fills on dark (calendar colours).
    pub const VIOLET_LIGHT: Color = hex(0xb18cff);
    /// Mint (calendar colours only).
    pub const MINT: Color = hex(0x5cffb0);

    /// Dimmed backdrop behind modal sheets (palette, AI sheet, help).
    pub const BACKDROP: Color = alpha(BG, 0.78);
    /// Hour lines in the week grid.
    pub const GRID: Color = alpha(BORDER, 0.7);
    /// Half-hour lines in the week grid (fainter).
    pub const GRID_HALF: Color = alpha(BORDER, 0.22);

    /// Per-calendar / per-sender accents (event blocks, avatars). Picked by a
    /// stable hash of the calendar or sender name; orange is never used here
    /// (reserved for urgent).
    pub const ACCENTS: [Color; 5] = [VIOLET_LIGHT, MAGENTA, ROSE, SKY, CYAN];
    pub const SKY: Color = hex(0x5ea8ff);
    pub const ROSE: Color = hex(0xff7eb6);
}

/// Fixed layout metrics (virtualised lists and the week grid rely on them).
pub mod layout {
    /// Strike-through line thickness over a ticked step.
    pub const STRIKE: f32 = 1.5;
    /// One mail row in the virtualised list (px). Rows are exactly this tall.
    pub const MAIL_ROW: f32 = 84.0;
    /// Width of the mail list column.
    pub const MAIL_LIST: f32 = 384.0;
    /// Narrowest the mail list gets in the two-pane (narrow window) layout.
    pub const MAIL_LIST_MIN: f32 = 280.0;
    /// Narrowest reader column before the mail page drops to two panes.
    pub const READ_MIN: f32 = 440.0;
    /// Width of the AI insight panel (mail page, right).
    pub const INSIGHT_W: f32 = 340.0;
    /// Readable measure for the mail body.
    pub const READ_W: f32 = 720.0;
    /// Avatar circle (initials) in mail rows / thread header.
    pub const AVATAR: f32 = 32.0;
    pub const AVATAR_LG: f32 = 40.0;
    /// One hour in the week grid (px).
    pub const HOUR: f32 = 56.0;
    /// Width of the hour labels left of the week grid.
    pub const HOUR_LABEL: f32 = 52.0;
    /// Narrowest week grid (7 days) before the calendar shows one day.
    pub const CAL_WEEK_MIN: f32 = 700.0;
    /// Right column of the calendar page (mini month, agenda, detail).
    pub const CAL_SIDE: f32 = 304.0;
    /// One day cell in the mini month.
    pub const MINI_CELL: f32 = 34.0;
    /// Height of the "now" line in the week grid.
    pub const NOW_LINE: f32 = 2.0;
    /// Width of the accent bar on event blocks / unread rows.
    pub const ACCENT_BAR: f32 = 3.0;
    /// Fixed slot for the unread dot in mail rows (keeps its glow off the name).
    pub const UNREAD_SLOT: f32 = 12.0;
    /// Fixed date/time column in the mail reader header.
    pub const DATE_COL: f32 = 132.0;
    /// Command palette / AI sheet / help widths.
    pub const PALETTE_W: f32 = 640.0;
    pub const SHEET_W: f32 = 480.0;
    pub const HELP_W: f32 = 520.0;
    /// Detail panel beside the week grid and the GitHub lists.
    pub const DETAIL_W: f32 = 340.0;
    /// Rows shown in the palette at most.
    pub const PALETTE_ROWS: usize = 9;
    /// Width of the leading time/number column in item rows.
    pub const LEAD: f32 = 56.0;
    /// Height of the reply-draft editor.
    pub const EDITOR_H: f32 = 160.0;
    /// Diameter of a neon status dot.
    pub const DOT: f32 = 8.0;
    /// Height of the AI sheet's "anything to add" editor.
    pub const EXTRA_H: f32 = 96.0;
    /// Sidebar width.
    pub const SIDEBAR: f32 = 232.0;
    /// Top bar height.
    pub const TOPBAR: f32 = 60.0;
    /// Search trigger width in the top bar.
    pub const SEARCH_W: f32 = 420.0;
    /// Widest the page content grows (centred beyond it).
    pub const CONTENT_MAX: f32 = 1240.0;
    /// Selected-nav accent bar.
    pub const ACCENT_BAR_W: f32 = 3.0;
    pub const ACCENT_BAR_H: f32 = 18.0;
    /// Underline under big stat numbers.
    pub const STAT_BAR_W: f32 = 28.0;
    pub const STAT_BAR_H: f32 = 3.0;
    /// Gradient edge thickness of panels.
    pub const EDGE: f32 = 1.0;
    /// Do-next source icon tile.
    pub const KIND_ICON: f32 = 28.0;
    /// Matter progress bar height.
    pub const PROGRESS_H: f32 = 4.0;
    /// Next-step checkbox.
    pub const CHECK: f32 = 18.0;
    /// Empty-state copy width.
    pub const EMPTY_W: f32 = 460.0;
    /// Do-next right-aligned time column.
    pub const WHEN_W: f32 = 104.0;
    /// First-run logo tile.
    pub const HERO_LOGO: f32 = 64.0;
    /// Boot scanline thickness.
    pub const SCANLINE: f32 = 2.0;
    /// Dot ring: resting gap and burst growth.
    pub const RING_MIN: f32 = 3.0;
    pub const RING_GROW: f32 = 7.0;
}

// ---------------------------------------------------------------------------
// Size tokens
// ---------------------------------------------------------------------------

#[allow(dead_code)] // complete token set; not every token is used yet
pub mod radius {
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 10.0;
    /// Cards and panels.
    pub const LG: f32 = 14.0;
    /// Sheets.
    pub const XL: f32 = 18.0;
    pub const PILL: f32 = 999.0;
}

#[allow(dead_code)]
pub mod space {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
    pub const XXXL: f32 = 48.0;
    /// Width of the navigation rail (alias of `layout::SIDEBAR`).
    pub const RAIL: f32 = super::layout::SIDEBAR;
    /// Width of the first-run setup checklist.
    pub const CHECKLIST: f32 = 480.0;
    /// Source-name column in that checklist.
    pub const CHECKLIST_LABEL: f32 = 96.0;
}

#[allow(dead_code)]
pub mod size {
    /// Small-caps section labels.
    pub const LABEL: f32 = 11.0;
    pub const CAPTION: f32 = 12.0;
    pub const SMALL: f32 = 13.0;
    pub const BODY: f32 = 14.0;
    pub const SUBTITLE: f32 = 16.0;
    pub const TITLE: f32 = 18.0;
    pub const HEADLINE: f32 = 22.0;
    /// Page titles.
    pub const PAGE: f32 = 30.0;
    pub const DISPLAY: f32 = 40.0;
    /// Big stat numbers (mono).
    pub const KPI: f32 = 36.0;
}

#[allow(dead_code)]
pub mod size_extra {
    /// Small-caps section labels ("WHY IT MATTERS").
    pub const LABEL: f32 = 11.0;
    /// Big mono day number in the week header.
    pub const DAY_NUM: f32 = 22.0;
}

pub mod glow {
    /// Tight glow for dots inside dense rows.
    pub const BLUR_TIGHT: f32 = 5.0;
    /// Outer glow blur radius for focus/active/key accents.
    pub const BLUR: f32 = 16.0;
    /// Small elements (dots, bars) glow tighter.
    pub const BLUR_SM: f32 = 8.0;
    /// Glow alpha (low; never loud).
    pub const ALPHA: f32 = 0.35;
    /// Stronger alpha for the single primary call to action.
    pub const ALPHA_STRONG: f32 = 0.55;
    /// Status dots and stat bars.
    pub const ALPHA_DOT: f32 = 0.7;
    /// Border width that carries the glow.
    pub const BORDER_WIDTH: f32 = 1.0;
    /// Alphas of the panel gradient edge (violet, magenta, cyan).
    pub const EDGE_ALPHA: [f32; 3] = [0.45, 0.22, 0.35];
}

#[allow(dead_code)]
pub mod motion {
    /// Hover colour/border change duration (ms). iced 0.14 switches styles
    /// per status instantly; keep any future animation within 100-150 ms and
    /// skip it under reduced motion.
    pub const HOVER_MS: u64 = 120;
}

// ---------------------------------------------------------------------------
// Fonts (bundled, SIL Open Font License; see assets/fonts/OFL-*.txt)
// ---------------------------------------------------------------------------

pub const FONT_FILES: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
];

/// UI text.
pub const SANS: Font = Font::with_name("Inter");
pub const SANS_SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..SANS
};
pub const SANS_BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..SANS
};
/// Numbers, times, timestamps, counts, shortcuts.
pub const MONO: Font = Font::with_name("JetBrains Mono");
pub const MONO_BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..MONO
};

// ---------------------------------------------------------------------------
// iced theme + style functions
// ---------------------------------------------------------------------------

pub fn theme() -> Theme {
    Theme::custom(
        "Daily Synthwave",
        iced::theme::Palette {
            background: color::BG,
            text: color::TEXT,
            primary: color::MAGENTA,
            success: color::CYAN,
            warning: color::ORANGE,
            danger: color::ORANGE,
        },
    )
}

/// A soft outer glow in an accent colour (focus, active, key accents only).
pub fn glow(c: Color, a: f32) -> Shadow {
    Shadow {
        color: alpha(c, a),
        offset: Vector::ZERO,
        blur_radius: glow::BLUR,
    }
}

fn glow_sm(c: Color) -> Shadow {
    Shadow {
        color: alpha(c, glow::ALPHA_DOT),
        offset: Vector::ZERO,
        blur_radius: glow::BLUR_SM,
    }
}

fn border(c: Color, r: f32) -> Border {
    Border {
        color: c,
        width: 1.0,
        radius: r.into(),
    }
}

fn none(r: f32) -> Border {
    Border {
        color: Color::TRANSPARENT,
        width: 0.0,
        radius: r.into(),
    }
}

/// The signature edge: violet -> magenta -> cyan at low alpha.
pub fn edge_gradient() -> Background {
    let [v, m, c] = glow::EDGE_ALPHA;
    Background::Gradient(Gradient::Linear(
        Linear::new(Radians(std::f32::consts::FRAC_PI_4 * 3.0))
            .add_stop(0.0, alpha(color::VIOLET, v))
            .add_stop(0.5, alpha(color::MAGENTA, m))
            .add_stop(1.0, alpha(color::CYAN, c)),
    ))
}

/// The edge gradient rotated by `phase` (0..1 = one turn): the active card.
pub fn panel_edge_flow(phase: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let a = std::f32::consts::TAU * phase;
        container::Style {
            background: Some(Background::Gradient(Gradient::Linear(
                Linear::new(Radians(a))
                    .add_stop(0.0, alpha(color::VIOLET, 0.9))
                    .add_stop(0.5, alpha(color::MAGENTA, 0.8))
                    .add_stop(1.0, alpha(color::CYAN, 0.9)),
            ))),
            border: none(radius::LG),
            shadow: glow(color::MAGENTA, glow::ALPHA * 0.6),
            ..Default::default()
        }
    }
}

/// Rotating gradient edge with radius `r` (the first-run button).
pub fn edge_flow(phase: f32, r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let a = std::f32::consts::TAU * phase;
        container::Style {
            background: Some(Background::Gradient(Gradient::Linear(
                Linear::new(Radians(a))
                    .add_stop(0.0, color::VIOLET)
                    .add_stop(0.5, color::MAGENTA)
                    .add_stop(1.0, color::CYAN),
            ))),
            border: none(r),
            shadow: glow(color::MAGENTA, glow::ALPHA_STRONG),
            ..Default::default()
        }
    }
}

// --- First-run horizon ------------------------------------------------------------

/// Top to bottom (gradient stops run from offset 0 at the top).
const DOWN: Radians = Radians(std::f32::consts::PI);

/// Sky above the horizon: base at the top, violet/magenta haze at the horizon.
pub fn horizon_sky(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(DOWN)
                .add_stop(0.0, color::BG)
                .add_stop(0.55, hex(0x140828))
                .add_stop(0.85, hex(0x2a0f4a))
                .add_stop(1.0, hex(0x4a1260)),
        ))),
        ..Default::default()
    }
}

/// Floor below the horizon: a magenta wash that fades into the base.
pub fn horizon_floor(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(DOWN)
                .add_stop(0.0, hex(0x24082e))
                .add_stop(0.5, hex(0x12051f))
                .add_stop(1.0, color::BG),
        ))),
        ..Default::default()
    }
}

/// The horizon line: hot magenta with a wide glow.
pub fn horizon_line(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::MAGENTA)),
        shadow: Shadow {
            color: alpha(color::MAGENTA, 0.8),
            offset: Vector::ZERO,
            blur_radius: glow::BLUR * 2.0,
        },
        ..Default::default()
    }
}

/// The large logo tile on the first-run screen.
pub fn logo_hero(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(Radians(std::f32::consts::FRAC_PI_4 * 3.0))
                .add_stop(0.0, color::MAGENTA)
                .add_stop(1.0, color::VIOLET),
        ))),
        border: none(radius::LG),
        shadow: Shadow {
            color: alpha(color::MAGENTA, glow::ALPHA_STRONG),
            offset: Vector::ZERO,
            blur_radius: glow::BLUR * 2.0,
        },
        ..Default::default()
    }
}

// --- Motion overlays ------------------------------------------------------------

/// A flat veil (fades, washes). Never captures input.
pub fn veil(c: Color, a: f32, r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, a))),
        border: none(r),
        ..Default::default()
    }
}

/// The boot scanline: bright cyan with a wide glow.
pub fn scanline(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::CYAN)),
        shadow: Shadow {
            color: alpha(color::CYAN, glow::ALPHA_STRONG),
            offset: Vector::ZERO,
            blur_radius: glow::BLUR * 1.5,
        },
        ..Default::default()
    }
}

/// Decaying neon ring around a streamed-in item; `a` 0..1.
pub fn pulse_ring(c: Color, a: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        border: Border {
            color: alpha(c, 0.9 * a),
            width: glow::BORDER_WIDTH,
            radius: radius::MD.into(),
        },
        shadow: Shadow {
            color: alpha(c, glow::ALPHA_STRONG * a),
            offset: Vector::ZERO,
            blur_radius: glow::BLUR,
        },
        ..Default::default()
    }
}

/// Ring around a status dot (waiting pulse / ok burst); `a` 0..1.
pub fn ring(c: Color, a: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        border: Border {
            color: alpha(c, 0.8 * a),
            width: glow::BORDER_WIDTH,
            radius: radius::PILL.into(),
        },
        shadow: Shadow {
            color: alpha(c, glow::ALPHA * a),
            offset: Vector::ZERO,
            blur_radius: glow::BLUR_SM,
        },
        ..Default::default()
    }
}

// --- Shell ------------------------------------------------------------------

/// Whole-window background.
pub fn app_bg(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG)),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Sidebar: raised base with a hairline right edge (drawn by `divider_v`).
pub fn rail(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG_RAISED)),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Top bar.
pub fn topbar(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::BG_RAISED, 0.6))),
        ..Default::default()
    }
}

/// 1 px divider line (horizontal or vertical).
pub fn divider(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BORDER)),
        ..Default::default()
    }
}

/// The logo mark: a small magenta tile with a soft glow (key accent).
pub fn logo_mark(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(Radians(std::f32::consts::FRAC_PI_4 * 3.0))
                .add_stop(0.0, color::MAGENTA)
                .add_stop(1.0, color::VIOLET),
        ))),
        border: none(radius::SM),
        shadow: glow(color::MAGENTA, glow::ALPHA),
        ..Default::default()
    }
}

/// The selected nav item's accent bar: magenta with a tight glow.
pub fn accent_bar(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: none(radius::PILL),
        shadow: glow_sm(c),
        ..Default::default()
    }
}

/// Navigation item; the selected one is active: raised fill, bright text
/// (its glow is the accent bar next to it).
pub fn nav_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, text) = if selected {
            (alpha(color::SURFACE_ACTIVE, 0.9), color::TEXT)
        } else if hovered {
            (color::SURFACE_HOVER, color::TEXT)
        } else {
            (Color::TRANSPARENT, color::TEXT_MUTED)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: text,
            border: none(radius::MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The search / palette trigger in the top bar: a glass field.
pub fn search_trigger(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(if hovered {
            color::SURFACE_HOVER
        } else {
            alpha(color::SURFACE, 0.8)
        })),
        text_color: color::TEXT_MUTED,
        border: border(
            if hovered {
                color::BORDER_HOVER
            } else {
                color::BORDER
            },
            radius::MD,
        ),
        shadow: Shadow::default(),
        snap: true,
    }
}

// --- Panels -----------------------------------------------------------------

/// Outer layer of a panel: the gradient edge (see `widgets::panel`).
pub fn panel_edge(_: &Theme) -> container::Style {
    container::Style {
        background: Some(edge_gradient()),
        border: none(radius::LG),
        ..Default::default()
    }
}

/// Inner layer of a panel. Never glows.
pub fn panel_body(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: none(radius::LG - layout::EDGE),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Card: surface + hairline border (plain panels). Never glows.
pub fn card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(color::BORDER, radius::LG),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Hero card (AI brief): magenta-tinted surface + accent edge. No glow.
pub fn card_accent(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(Radians(std::f32::consts::FRAC_PI_2))
                .add_stop(0.0, color::SURFACE_2)
                .add_stop(1.0, color::SURFACE),
        ))),
        border: border(alpha(color::MAGENTA, 0.45), radius::LG),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Inset panel inside a card (AI insight, reading pane).
pub fn inset(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2)),
        border: border(color::BORDER, radius::MD),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Skeleton placeholder bar (loading state; no spinner).
pub fn skeleton(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(Radians(0.0))
                .add_stop(0.0, color::SURFACE_2)
                .add_stop(0.5, color::SURFACE_HOVER)
                .add_stop(1.0, color::SURFACE_2),
        ))),
        border: none(radius::SM),
        ..Default::default()
    }
}

// --- Small elements ------------------------------------------------------------

/// Status pill / badge; `c` is the accent for the state.
pub fn pill(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.12))),
        border: border(alpha(c, 0.45), radius::PILL),
        text_color: Some(c),
        ..Default::default()
    }
}

/// The update indicator: a key accent, so it carries a soft glow.
pub fn indicator(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::CYAN, 0.08))),
        border: border(alpha(color::CYAN, 0.8), radius::MD),
        shadow: glow(color::CYAN, glow::ALPHA),
        text_color: Some(color::CYAN),
        ..Default::default()
    }
}

/// A neon status dot. `filled = false` draws a ring (waiting); `lit` adds the glow.
pub fn status_dot(c: Color, filled: bool, lit: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: filled.then_some(Background::Color(c)),
        border: Border {
            color: c,
            width: glow::BORDER_WIDTH,
            radius: radius::PILL.into(),
        },
        shadow: if lit { glow_sm(c) } else { Shadow::default() },
        ..Default::default()
    }
}

/// Glowing counter chip ("0/4", key numbers).
pub fn counter(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::CYAN, 0.08))),
        border: border(alpha(color::CYAN, 0.8), radius::PILL),
        shadow: glow(color::CYAN, glow::ALPHA),
        text_color: Some(color::CYAN),
        ..Default::default()
    }
}

/// Keyboard key cap ("⌘", "K", "g").
pub fn kbd(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2)),
        border: border(color::BORDER_HOVER, radius::SM),
        text_color: Some(color::TEXT_MUTED),
        ..Default::default()
    }
}

// --- Buttons ------------------------------------------------------------------

/// The primary call to action (magenta fill, soft glow).
pub fn button_primary(_: &Theme, status: button::Status) -> button::Style {
    let (bg, a) = match status {
        button::Status::Active => (color::MAGENTA, glow::ALPHA),
        button::Status::Hovered | button::Status::Pressed => (color::MAGENTA, glow::ALPHA_STRONG),
        button::Status::Disabled => (alpha(color::MAGENTA, 0.35), 0.0),
    };
    let edge = match status {
        button::Status::Hovered | button::Status::Pressed => alpha(color::TEXT, 0.8),
        _ => color::MAGENTA,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: color::TEXT_ON_ACCENT,
        border: Border {
            color: edge,
            width: glow::BORDER_WIDTH,
            radius: radius::MD.into(),
        },
        shadow: glow(color::MAGENTA, a),
        snap: true,
    }
}

/// Secondary button: outlined; hover = border/colour change only.
pub fn button_ghost(_: &Theme, status: button::Status) -> button::Style {
    let (bg, edge, text) = match status {
        button::Status::Active => (color::SURFACE_2, color::BORDER_HOVER, color::TEXT),
        button::Status::Hovered => (color::SURFACE_HOVER, color::VIOLET, color::TEXT),
        button::Status::Pressed => (color::SURFACE_ACTIVE, color::VIOLET, color::TEXT),
        button::Status::Disabled => (color::SURFACE, color::BORDER, color::TEXT_FAINT),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: border(edge, radius::MD),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// The per-item "Fix" button: neon magenta outline; fills and glows on hover.
/// Next-step checkbox: outlined; filled magenta with a glow when done.
/// The strike-through line over a ticked step.
pub fn strike(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        ..Default::default()
    }
}

pub fn checkbox(done: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: done.then_some(Background::Color(color::MAGENTA)),
        border: Border {
            color: if done {
                color::MAGENTA
            } else {
                color::BORDER_HOVER
            },
            width: 1.5,
            radius: radius::SM.into(),
        },
        shadow: if done {
            glow(color::MAGENTA, glow::ALPHA)
        } else {
            Shadow::default()
        },
        ..Default::default()
    }
}

pub fn button_fix(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(if hovered {
            color::MAGENTA
        } else {
            alpha(color::MAGENTA, 0.10)
        })),
        text_color: if hovered {
            color::TEXT_ON_ACCENT
        } else {
            color::MAGENTA
        },
        border: border(alpha(color::MAGENTA, 0.7), radius::PILL),
        shadow: if hovered {
            glow(color::MAGENTA, glow::ALPHA)
        } else {
            Shadow::default()
        },
        snap: true,
    }
}

/// Text-only button (links, "View all").
pub fn button_link(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: None,
        text_color: if hovered {
            color::CYAN
        } else {
            color::TEXT_MUTED
        },
        border: none(radius::SM),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A clickable list row (mail, PRs, palette results). Selected = violet edge +
/// soft glow (active element); hover = colour change only.
pub fn row_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, shadow) = if selected {
            (
                color::SURFACE_ACTIVE,
                alpha(color::VIOLET, 0.9),
                glow(color::VIOLET, glow::ALPHA),
            )
        } else if hovered {
            (color::SURFACE_HOVER, color::BORDER, Shadow::default())
        } else {
            (Color::TRANSPARENT, Color::TRANSPARENT, Shadow::default())
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: color::TEXT,
            border: border(edge, radius::MD),
            shadow,
            snap: true,
        }
    }
}

/// A calendar block in the week grid, tinted by its calendar colour.
pub fn event_block(c: Color, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = if selected || hovered { 0.30 } else { 0.16 };
        button::Style {
            background: Some(Background::Color(alpha(c, fill))),
            text_color: color::TEXT,
            border: Border {
                color: if selected { c } else { alpha(c, 0.6) },
                width: glow::BORDER_WIDTH,
                radius: radius::SM.into(),
            },
            shadow: if selected {
                glow(c, glow::ALPHA)
            } else {
                Shadow::default()
            },
            snap: true,
        }
    }
}

/// Segmented filter / tab chip; the selected one is lit cyan.
pub fn chip(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, text, shadow) = if selected {
            (
                alpha(color::CYAN, 0.10),
                alpha(color::CYAN, 0.8),
                color::CYAN,
                glow(color::CYAN, glow::ALPHA * 0.6),
            )
        } else if hovered {
            (
                color::SURFACE_HOVER,
                color::BORDER_HOVER,
                color::TEXT,
                Shadow::default(),
            )
        } else {
            (
                color::SURFACE_2,
                color::BORDER,
                color::TEXT_MUTED,
                Shadow::default(),
            )
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: text,
            border: border(edge, radius::PILL),
            shadow,
            snap: true,
        }
    }
}

// --- Overlays -----------------------------------------------------------------

/// Dimmed full-window backdrop behind a modal.
pub fn backdrop(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BACKDROP)),
        ..Default::default()
    }
}

/// A modal sheet (palette, AI sheet, help): glass surface; the sheet is the
/// active element, so its edge carries the soft magenta glow.
pub fn sheet(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::BG_RAISED, 0.97))),
        border: border(alpha(color::MAGENTA, 0.55), radius::XL),
        shadow: glow(color::MAGENTA, glow::ALPHA),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

// --- Calendar -------------------------------------------------------------------

/// The "now" line in the week grid.
pub fn now_line(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::CYAN)),
        shadow: glow_sm(color::CYAN),
        ..Default::default()
    }
}

/// A grid hour line.
pub fn grid_line(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::GRID)),
        ..Default::default()
    }
}

/// Today's column in the week grid: a faint cyan wash.
pub fn today_column(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::CYAN, 0.04))),
        ..Default::default()
    }
}

// --- Fields -----------------------------------------------------------------------

fn field_border(focused: bool, hovered: bool) -> (Border, Color) {
    let edge = if focused {
        color::CYAN
    } else if hovered {
        color::BORDER_HOVER
    } else {
        color::BORDER
    };
    (border(edge, radius::MD), alpha(color::VIOLET, 0.45))
}

/// The palette's search field: borderless, sits inside the glass sheet.
pub fn input_bare(
    _: &Theme,
    _: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    iced::widget::text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: none(radius::MD),
        icon: color::TEXT_MUTED,
        placeholder: color::TEXT_FAINT,
        value: color::TEXT,
        selection: alpha(color::VIOLET, 0.45),
    }
}

/// Multi-line editors (reply draft, AI extra context). Focus = cyan edge.
pub fn editor(
    _: &Theme,
    status: iced::widget::text_editor::Status,
) -> iced::widget::text_editor::Style {
    use iced::widget::text_editor::Status as S;
    let (b, selection) = field_border(
        matches!(status, S::Focused { .. }),
        matches!(status, S::Hovered | S::Focused { is_hovered: true }),
    );
    iced::widget::text_editor::Style {
        background: Background::Color(color::BG),
        border: b,
        placeholder: color::TEXT_FAINT,
        value: color::TEXT,
        selection,
    }
}

/// Scrollbars: thin, quiet, violet when dragged.
pub fn scrollbar(
    _: &Theme,
    status: iced::widget::scrollable::Status,
) -> iced::widget::scrollable::Style {
    use iced::widget::scrollable::{AutoScroll, Rail, Scroller, Status, Style};
    let active = matches!(status, Status::Dragged { .. } | Status::Hovered { .. });
    let rail = Rail {
        background: None,
        border: none(radius::PILL),
        scroller: Scroller {
            background: Background::Color(if active {
                alpha(color::VIOLET, 0.6)
            } else {
                alpha(color::BORDER_HOVER, 0.6)
            }),
            border: none(radius::PILL),
        },
    };
    Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: AutoScroll {
            background: Background::Color(color::SURFACE_2),
            border: border(color::BORDER, radius::PILL),
            shadow: Shadow::default(),
            icon: color::TEXT_MUTED,
        },
    }
}

// --- Domain colours -----------------------------------------------------------------

/// Calendar colour for a calendar name (stable: same name, same colour).
pub fn calendar_color(name: &str) -> Color {
    const PALETTE: [Color; 4] = [
        color::CYAN,
        color::MAGENTA,
        color::VIOLET_LIGHT,
        color::MINT,
    ];
    let h = name
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    PALETTE[(h % PALETTE.len() as u32) as usize]
}

/// Accent colour for a calendar event by attendance.
pub fn attendance_color(a: &daily_core::Attendance) -> Color {
    match a {
        daily_core::Attendance::NeedsAction => color::MAGENTA,
        daily_core::Attendance::Tentative | daily_core::Attendance::Declined => color::TEXT_MUTED,
        daily_core::Attendance::Accepted | daily_core::Attendance::Organizer => color::CYAN,
    }
}

/// Accent colour for an AI priority.
pub fn priority_color(p: daily_core::Priority) -> Color {
    match p {
        daily_core::Priority::Urgent => color::ORANGE,
        daily_core::Priority::High => color::MAGENTA,
        daily_core::Priority::Normal => color::CYAN,
        daily_core::Priority::Low => color::TEXT_MUTED,
    }
}

// ---------------------------------------------------------------------------
// GitHub page, command palette, AI sheet, update pill (owner: daily-ui3)
// ---------------------------------------------------------------------------

/// Tokens for the overlay surfaces (palette, AI sheet) and the GitHub page.
pub mod overlay {
    use super::*;

    /// Panel fill for the palette and AI sheet: fully OPAQUE. iced has no
    /// backdrop blur, so any alpha lets the page behind bleed through.
    pub const GLASS: Color = hex(0x170a2e);
    /// Inner field of the palette input.
    pub const FIELD: Color = alpha(hex(0x0a0414), 0.85);
    /// Gradient edge stops (violet -> magenta -> cyan) at low alpha.
    pub const EDGE_ALPHA: f32 = 0.55;
    /// Width of the gradient edge.
    pub const EDGE_W: f32 = 1.0;
    /// Skeleton bar fill (loading state, no spinner).
    pub const SKELETON: Color = alpha(hex(0x3a2370), 0.55);
    /// Skeleton bar height.
    pub const SKELETON_H: f32 = 10.0;
    /// Height of a list section rule.
    pub const RULE: f32 = 1.0;
    /// Width of the AI side sheet.
    pub const SIDE_SHEET_W: f32 = 520.0;
    /// Height of the AI prompt editor.
    pub const PROMPT_H: f32 = 84.0;
    /// Width of the tab count badge column.
    pub const ICON_W: f32 = 28.0;
    /// Width of the PR number column.
    pub const NUMBER_W: f32 = 52.0;
    /// Palette panel width.
    pub const PALETTE_W: f32 = 680.0;
    /// Page title size (28-32 px per the redesign spec).
    pub const PAGE_TITLE: f32 = 30.0;
    /// Top offset of the palette from the window edge.
    pub const PALETTE_TOP: f32 = 120.0;
}

fn edge_gradient_a(a: f32) -> Background {
    Background::Gradient(iced::Gradient::Linear(
        iced::gradient::Linear::new(iced::Radians(0.35))
            .add_stop(0.0, alpha(color::VIOLET, a))
            .add_stop(0.5, alpha(color::MAGENTA, a))
            .add_stop(1.0, alpha(color::CYAN, a)),
    ))
}

/// Outer shell that paints a violet->magenta->cyan gradient edge: wrap the
/// panel in a container with this style and `padding(overlay::EDGE_W)`.
/// `glow` adds the soft magenta outer glow (active overlays only).
pub fn gradient_edge(r: f32, glow_on: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(edge_gradient_a(overlay::EDGE_ALPHA)),
        border: Border {
            color: alpha(color::BORDER, 0.0),
            width: 0.0,
            radius: r.into(),
        },
        shadow: if glow_on {
            glow(color::MAGENTA, glow::ALPHA * 0.8)
        } else {
            Shadow::default()
        },
        ..Default::default()
    }
}

/// The glass body inside [`gradient_edge`].
pub fn glass(r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(overlay::GLASS)),
        border: Border {
            color: alpha(color::BORDER, 0.0),
            width: 0.0,
            radius: (r - overlay::EDGE_W).max(0.0).into(),
        },
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// The palette's search field: a focused input, so it glows cyan.
pub fn input_glow(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(overlay::FIELD)),
        border: border(alpha(color::CYAN, 0.85), radius::MD),
        shadow: glow(color::CYAN, glow::ALPHA),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Small-caps section label colour block (no background).
pub fn section_rule(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::BORDER, 0.6))),
        ..Default::default()
    }
}

/// A page tab with a count. Active: cyan underline-free pill with soft glow.
pub fn tab(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, text, shadow) = if selected {
            (
                color::SURFACE_ACTIVE,
                color::VIOLET,
                color::TEXT,
                glow(color::VIOLET, glow::ALPHA),
            )
        } else if hovered {
            (
                color::SURFACE_HOVER,
                color::BORDER_HOVER,
                color::TEXT,
                Shadow::default(),
            )
        } else {
            (
                alpha(color::SURFACE, 0.0),
                alpha(color::BORDER, 0.0),
                color::TEXT_MUTED,
                Shadow::default(),
            )
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: text,
            border: border(edge, radius::MD),
            shadow,
            snap: true,
        }
    }
}

/// The track that holds the tabs.
pub fn tab_track(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG_RAISED)),
        border: border(color::BORDER, radius::MD + space::XS),
        ..Default::default()
    }
}

/// Count badge inside a tab; `hot` (the active tab) is cyan.
pub fn count_badge(hot: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let c = if hot { color::CYAN } else { color::TEXT_MUTED };
        container::Style {
            background: Some(Background::Color(alpha(c, 0.12))),
            border: border(alpha(c, 0.35), radius::PILL),
            text_color: Some(c),
            ..Default::default()
        }
    }
}

/// CI state colour. Failing is the one urgent colour on the page.
pub fn ci_color(ci: &daily_core::CiState) -> Color {
    match ci {
        daily_core::CiState::Passing => color::CYAN,
        daily_core::CiState::Failing => color::ORANGE,
        daily_core::CiState::Pending => color::MAGENTA,
        daily_core::CiState::None => color::TEXT_MUTED,
    }
}

/// Whether a CI dot glows: only failing (urgent) and running (active).
pub fn ci_glows(ci: &daily_core::CiState) -> bool {
    matches!(
        ci,
        daily_core::CiState::Failing | daily_core::CiState::Pending
    )
}

/// A row group card (repo group in the GitHub list): quiet, never glows.
pub fn group_card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(color::BORDER, radius::LG),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Empty-state glyph ring (designed empty state).
pub fn empty_ring(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.08))),
        border: border(alpha(c, 0.45), radius::PILL),
        text_color: Some(c),
        ..Default::default()
    }
}

/// The AI result panel: inset, with a magenta hairline while streaming (active).
pub fn result_panel(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(color::BG, 0.65))),
        border: border(
            if active {
                alpha(color::MAGENTA, 0.7)
            } else {
                color::BORDER
            },
            radius::MD,
        ),
        shadow: if active {
            glow(color::MAGENTA, glow::ALPHA * 0.6)
        } else {
            Shadow::default()
        },
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// One proposed action card in the AI sheet (never glows: nothing is active).
pub fn action_card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(color::BORDER, radius::MD),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// An action that must not be approved ("Already replied"): dimmed.
pub fn action_card_dim(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::SURFACE, 0.5))),
        border: border(alpha(color::BORDER, 0.5), radius::MD),
        text_color: Some(color::TEXT_FAINT),
        ..Default::default()
    }
}

/// Update pill by state accent; `glow_on` for the actionable "ready" state.
pub fn update_pill(c: Color, glow_on: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.10))),
        border: border(alpha(c, if glow_on { 1.0 } else { 0.5 }), radius::MD),
        shadow: if glow_on {
            glow(c, glow::ALPHA)
        } else {
            Shadow::default()
        },
        text_color: Some(c),
        ..Default::default()
    }
}

/// Small accent button inside the update pill ("Restart").
pub fn button_pill(c: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered { c } else { alpha(c, 0.85) })),
            text_color: color::TEXT_ON_ACCENT,
            border: border(c, radius::SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

// ---------------------------------------------------------------------------
// Mail & Calendar pages
// ---------------------------------------------------------------------------

/// A token colour at another alpha (fades of accents in views).
pub fn alpha_of(c: Color, a: f32) -> Color {
    alpha(c, a)
}

/// Stable accent for a name (sender, calendar): same name, same colour.
pub fn accent_for(name: &str) -> Color {
    // FNV-1a: tiny, stable across runs and platforms.
    let mut h: u32 = 0x811c_9dc5;
    for b in name.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    color::ACCENTS[(h as usize) % color::ACCENTS.len()]
}

/// Initials avatar: tinted disc with an accent hairline.
pub fn avatar(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.16))),
        border: border(alpha(c, 0.55), radius::PILL),
        text_color: Some(c),
        ..Default::default()
    }
}

/// A mail list row. Unread rows get a faint lift in surface colour; the
/// selected one is the active element (violet edge + soft glow).
pub fn mail_row(selected: bool, unread: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, status| {
        let mut s = row_item(selected)(t, status);
        if !selected
            && unread
            && !matches!(status, button::Status::Hovered | button::Status::Pressed)
        {
            s.background = Some(Background::Color(alpha(color::SURFACE, 0.55)));
        }
        s
    }
}

/// Thin vertical accent bar (unread marker, event edge).
pub fn bar(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: Border {
            radius: radius::PILL.into(),
            ..Default::default()
        },
        shadow: glow(c, glow::ALPHA),
        ..Default::default()
    }
}

/// Small glowing status dot (key accent).
pub fn dot(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: border(c, radius::PILL),
        shadow: glow(c, glow::ALPHA_STRONG),
        ..Default::default()
    }
}

/// Status dot for dense rows: small, tight glow that stays inside its slot.
pub fn dot_soft(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: border(c, radius::PILL),
        shadow: Shadow {
            color: alpha(c, glow::ALPHA),
            offset: Vector::ZERO,
            blur_radius: glow::BLUR_TIGHT,
        },
        ..Default::default()
    }
}

/// AI priority badge. Urgent/high are key accents and carry the glow.
pub fn priority_badge(p: daily_core::Priority) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let c = priority_color(p);
        let loud = p >= daily_core::Priority::High;
        container::Style {
            background: Some(Background::Color(alpha(c, if loud { 0.16 } else { 0.10 }))),
            border: border(alpha(c, if loud { 0.9 } else { 0.5 }), radius::PILL),
            shadow: if loud {
                glow(c, glow::ALPHA)
            } else {
                Shadow::default()
            },
            text_color: Some(c),
            ..Default::default()
        }
    }
}

/// Side panel (AI insight, calendar side column): raised, hairline left edge.
pub fn side_panel(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG_RAISED)),
        border: Border {
            color: color::BORDER,
            width: 1.0,
            radius: 0.0.into(),
        },
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// The AI insight card: inset surface with a magenta hairline (key accent).
pub fn insight_card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(alpha(color::MAGENTA, 0.45), radius::LG),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Quoted history in the reader: a violet hairline on the left only.
pub fn quote_rail(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::VIOLET, 0.06))),
        border: Border {
            color: alpha(color::VIOLET, 0.4),
            width: 1.0,
            radius: radius::SM.into(),
        },
        ..Default::default()
    }
}

/// Collapsed earlier message in a thread.
pub fn thread_stub(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(if hovered {
            color::SURFACE_HOVER
        } else {
            alpha(color::SURFACE, 0.6)
        })),
        text_color: color::TEXT,
        border: border(
            if hovered {
                color::BORDER_HOVER
            } else {
                color::BORDER
            },
            radius::MD,
        ),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Inline code chip (`daily ingest mail`).
pub fn code(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG)),
        border: border(alpha(color::CYAN, 0.35), radius::SM),
        text_color: Some(color::CYAN),
        ..Default::default()
    }
}

/// Empty-state emblem: a ringed glyph with a soft glow (key accent).
pub fn emblem(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.08))),
        border: border(alpha(c, 0.7), radius::PILL),
        shadow: glow(c, glow::ALPHA),
        text_color: Some(c),
        ..Default::default()
    }
}

/// A timed event block: tinted fill, accent edge; selected glows. Declined /
/// tentative events are drawn quieter.
pub fn event_card(
    c: Color,
    selected: bool,
    quiet: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = match (selected, hovered, quiet) {
            (true, _, _) => 0.30,
            (_, true, _) => 0.24,
            (_, _, true) => 0.07,
            _ => 0.16,
        };
        let edge = if selected {
            c
        } else if quiet {
            alpha(c, 0.35)
        } else {
            alpha(c, 0.55)
        };
        button::Style {
            background: Some(Background::Color(alpha(c, fill))),
            text_color: color::TEXT,
            border: Border {
                color: edge,
                width: glow::BORDER_WIDTH,
                radius: radius::SM.into(),
            },
            shadow: if selected {
                glow(c, glow::ALPHA)
            } else {
                Shadow::default()
            },
            snap: true,
        }
    }
}

/// The today marker behind the day number in the week header.
pub fn today_badge(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::CYAN, 0.14))),
        border: border(color::CYAN, radius::MD),
        shadow: glow(color::CYAN, glow::ALPHA),
        text_color: Some(color::CYAN),
        ..Default::default()
    }
}

/// The "now" time label in the hour gutter.
pub fn now_tag(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::CYAN)),
        border: border(color::CYAN, radius::SM),
        shadow: glow(color::CYAN, glow::ALPHA),
        text_color: Some(color::TEXT_ON_ACCENT),
        ..Default::default()
    }
}

/// Half-hour grid line.
pub fn grid_line_half(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::GRID_HALF)),
        ..Default::default()
    }
}

/// A day in the mini month. Today = cyan ring with glow; the agenda day =
/// violet fill; days outside the month are dimmed.
pub fn mini_day(
    today: bool,
    selected: bool,
    in_month: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, text, shadow) = if selected {
            (
                alpha(color::VIOLET, 0.35),
                color::VIOLET,
                color::TEXT,
                glow(color::VIOLET, glow::ALPHA),
            )
        } else if today {
            (
                alpha(color::CYAN, 0.10),
                color::CYAN,
                color::CYAN,
                glow(color::CYAN, glow::ALPHA),
            )
        } else if hovered {
            (
                color::SURFACE_HOVER,
                color::BORDER_HOVER,
                color::TEXT,
                Shadow::default(),
            )
        } else {
            (
                alpha(color::SURFACE, 0.0),
                alpha(color::BORDER, 0.0),
                if in_month {
                    color::TEXT
                } else {
                    alpha(color::TEXT_MUTED, 0.55)
                },
                Shadow::default(),
            )
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: text,
            border: border(edge, radius::SM),
            shadow,
            snap: true,
        }
    }
}

/// Fix proposal card: accent hairline in the state colour; `live` glows
/// (the agent is working or an action is running).
pub fn fix_card(c: Color, live: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(alpha(c, if live { 0.75 } else { 0.35 }), radius::LG),
        shadow: if live {
            glow(c, glow::ALPHA * 0.7)
        } else {
            Shadow::default()
        },
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// The agent "working" track and its travelling neon segment.
/// The filled part of an action's progress track (flat, no glow).
pub fn progress_fill(c: Color, a: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, a))),
        border: border(Color::TRANSPARENT, radius::PILL),
        ..Default::default()
    }
}

/// An action's progress track at opacity `a` (fades out once done).
pub fn progress_track(a: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(color::VIOLET, 0.18 * a))),
        border: border(Color::TRANSPARENT, radius::PILL),
        ..Default::default()
    }
}

pub fn agent_track(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::VIOLET, 0.18))),
        border: border(Color::TRANSPARENT, radius::PILL),
        ..Default::default()
    }
}

pub fn agent_segment(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(iced::Gradient::Linear(
            iced::gradient::Linear::new(std::f32::consts::FRAC_PI_2)
                .add_stop(0.0, alpha(color::MAGENTA, 0.0))
                .add_stop(0.5, color::MAGENTA)
                .add_stop(1.0, color::CYAN),
        ))),
        border: border(Color::TRANSPARENT, radius::PILL),
        shadow: glow(color::MAGENTA, glow::ALPHA),
        ..Default::default()
    }
}

/// Inset preview of exactly what an action will do.
pub fn preview(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::BG, 0.7))),
        border: border(color::BORDER, radius::MD),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// The activity pill in the top bar, tinted by the most urgent state.
pub fn activity_pill(c: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(alpha(
                c,
                if hovered { 0.20 } else { 0.10 },
            ))),
            text_color: color::TEXT,
            border: border(alpha(c, 0.55), radius::PILL),
            shadow: if hovered {
                glow(c, glow::ALPHA * 0.6)
            } else {
                Shadow::default()
            },
            snap: true,
        }
    }
}

/// A small tooltip bubble.
pub fn tooltip(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2)),
        border: border(color::BORDER, radius::SM),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Unseen-count badge on the activity pill.
pub fn activity_badge(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::MAGENTA)),
        border: border(color::MAGENTA, radius::PILL),
        shadow: glow(color::MAGENTA, glow::ALPHA),
        text_color: Some(color::TEXT_ON_ACCENT),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color) -> f32 {
        let f = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn body_text_meets_wcag_aa_on_all_surfaces() {
        for bg in [
            color::BG,
            color::BG_RAISED,
            color::SURFACE,
            color::SURFACE_2,
            color::SURFACE_HOVER,
            color::SURFACE_ACTIVE,
        ] {
            for fg in [
                color::TEXT,
                color::TEXT_MUTED,
                color::TEXT_FAINT,
                color::CYAN,
                color::MAGENTA,
                color::ORANGE,
                color::VIOLET_LIGHT,
                color::MINT,
            ] {
                assert!(
                    contrast(fg, bg) >= 4.5,
                    "contrast {fg:?} on {bg:?} = {}",
                    contrast(fg, bg)
                );
            }
        }
        assert!(contrast(color::TEXT_ON_ACCENT, color::MAGENTA) >= 4.5);
        assert!(contrast(color::TEXT_ON_ACCENT, color::CYAN) >= 4.5);
    }

    #[test]
    fn palette_matches_brief() {
        assert_eq!(color::BG, hex(0x0a0414));
        assert_eq!(color::SURFACE, hex(0x170a2e));
        assert_eq!(color::MAGENTA, hex(0xff2bd6));
        assert_eq!(color::CYAN, hex(0x00f0ff));
        assert_eq!(color::TEXT, hex(0xf2eaff));
        const { assert!(glow::ALPHA < 0.5) };
    }

    #[test]
    fn calendar_colours_are_stable() {
        assert_eq!(calendar_color("Work"), calendar_color("Work"));
    }
}
