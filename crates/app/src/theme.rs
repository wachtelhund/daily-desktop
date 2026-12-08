//! Daily design system: every design token lives here (COMMON.md, theme
//! section). No other module may hard-code a colour, radius, spacing, font
//! size or line weight; use these tokens, the style functions below and the
//! widgets in `ui/widgets.rs`.
//!
//! Rules encoded here (v0.5.1 "calm", replacing the v0.2.0 synthwave glow):
//! - Dark only: near-black purple base, panels a step lighter, flat surfaces
//!   with 1 px hairline borders ([`stroke`]). Hot orange only for urgent/errors.
//! - No glow: no box shadows, no neon or gradient borders. Accent colours
//!   carry meaning only (state, urgency) and tint at most [`tone::EDGE`] /
//!   [`tone::FILL`]. The only lit accents: the selected nav item's bar and the
//!   focus ring.
//! - Hover is a discreet colour/border change. No lift, no scale, no stagger.
//! - Numbers, times, dates, counters and shortcuts use [`MONO`]; UI text [`SANS`].
//! - Text meets WCAG AA (>= 4.5:1) on every surface (tested below).
//! - 8 px grid: spacing 4/8/12/16/24/32/48; card radius 14.

use iced::gradient::Linear;
use iced::widget::{button, container};
use iced::{Background, Border, Color, Font, Gradient, Radians, Shadow, Theme, font};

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

/// `a` moved `t` (0..1) of the way to `b`, opaque (hover/press shades).
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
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

    /// Magenta: primary action, key accent, "needs you".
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
    /// Readable measure for the mail body.
    pub const READ_W: f32 = 720.0;
    pub const AVATAR_LG: f32 = 40.0;
    /// Fixed date/time column in the mail reader header.
    pub const DATE_COL: f32 = 132.0;
    pub const HELP_W: f32 = 520.0;
    /// Rows shown in the palette at most.
    pub const PALETTE_ROWS: usize = 9;
    /// Width of the leading time/number column in item rows.
    pub const LEAD: f32 = 56.0;
    /// Diameter of a status dot.
    pub const DOT: f32 = 8.0;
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
    /// Matter progress bar height.
    pub const PROGRESS_H: f32 = 4.0;
    /// Next-step checkbox.
    pub const CHECK: f32 = 18.0;
    /// Empty-state copy width.
    pub const EMPTY_W: f32 = 460.0;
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

/// Accent restraint (v0.5.1): how strongly a state colour may tint a
/// border or fill. Accents are for meaning (state, urgency), never decoration.
pub mod tone {
    /// Tinted fill behind a state badge / pill.
    pub const FILL: f32 = 0.10;
    /// Border of a state badge / pill / chip.
    pub const EDGE: f32 = 0.28;
    /// Border of the element that is working right now (a live card).
    pub const EDGE_LIVE: f32 = 0.45;
}

/// Lines. v0.5.1: no glow anywhere; surfaces are flat with 1 px borders.
pub mod stroke {
    /// Every border and outline.
    pub const HAIRLINE: f32 = 1.0;
    /// Checkbox outline (reads as a control, still thin).
    pub const CONTROL: f32 = 1.5;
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
        "Nod Dark",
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

/// The panel edge: a flat 1 px hairline (v0.5.1; was a neon gradient).
pub fn edge_gradient() -> Background {
    Background::Color(color::BORDER)
}

/// The active card's edge: a slightly brighter flat hairline (no motion,
/// no colour sweep; `phase` is kept for callers).
pub fn panel_edge_flow(_phase: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color::BORDER_HOVER)),
        border: none(radius::LG),
        ..Default::default()
    }
}

/// Flat hairline edge with radius `r` (the first-run button).
pub fn edge_flow(_phase: f32, r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color::BORDER_HOVER)),
        border: none(r),
        ..Default::default()
    }
}

// --- First-run horizon ------------------------------------------------------------

/// Top to bottom (gradient stops run from offset 0 at the top).
const DOWN: Radians = Radians(std::f32::consts::PI);

/// First-run backdrop tokens (v0.5.1: a quiet violet haze, no neon).
pub mod horizon {
    use super::*;
    /// Floor grid line colour.
    pub const GRID: Color = color::VIOLET;
    /// Scales the grid's per-line alphas (1.0 was the v0.2.0 neon grid).
    pub const GRID_ALPHA: f32 = 0.45;
    /// The horizon line.
    pub const LINE: Color = alpha(color::VIOLET, 0.45);
}

/// Sky above the horizon: base at the top, a faint violet haze at the horizon.
pub fn horizon_sky(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(DOWN)
                .add_stop(0.0, color::BG)
                .add_stop(0.55, hex(0x110724))
                .add_stop(0.85, hex(0x190c32))
                .add_stop(1.0, hex(0x23103f)),
        ))),
        ..Default::default()
    }
}

/// Floor below the horizon: a faint wash that fades into the base.
pub fn horizon_floor(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(DOWN)
                .add_stop(0.0, hex(0x160a26))
                .add_stop(0.5, hex(0x0f061c))
                .add_stop(1.0, color::BG),
        ))),
        ..Default::default()
    }
}

/// The horizon line: a thin, muted violet line (first run; no glow).
pub fn horizon_line(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(horizon::LINE)),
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
        shadow: Shadow::default(),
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

/// The boot scanline: a thin cyan line (no glow).
pub fn scanline(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::CYAN)),
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// Decaying hairline ring around a streamed-in item; `a` 0..1.
pub fn pulse_ring(c: Color, a: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        border: Border {
            color: alpha(c, tone::EDGE_LIVE * a),
            width: stroke::HAIRLINE,
            radius: radius::MD.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// Ring around a status dot (waiting pulse / ok burst); `a` 0..1.
pub fn ring(c: Color, a: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        border: Border {
            color: alpha(c, tone::EDGE_LIVE * a),
            width: stroke::HAIRLINE,
            radius: radius::PILL.into(),
        },
        shadow: Shadow::default(),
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

/// The logo mark: a small magenta tile.
pub fn logo_mark(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(Radians(std::f32::consts::FRAC_PI_4 * 3.0))
                .add_stop(0.0, color::MAGENTA)
                .add_stop(1.0, color::VIOLET),
        ))),
        border: none(radius::SM),
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// The selected nav item's accent bar: one of the two lit accents (flat).
pub fn accent_bar(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: none(radius::PILL),
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// Navigation item; the selected one is active: raised fill, bright text
/// (its accent is the bar next to it).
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

/// Inner layer of a panel.
pub fn panel_body(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: none(radius::LG - layout::EDGE),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Card: surface + hairline border.
pub fn card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(color::BORDER, radius::LG),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Hero card (AI brief): a flat, slightly raised surface, hairline edge.
pub fn card_accent(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2)),
        border: border(color::BORDER, radius::LG),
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
        background: Some(Background::Color(alpha(c, tone::FILL))),
        border: border(alpha(c, tone::EDGE), radius::PILL),
        text_color: Some(c),
        ..Default::default()
    }
}

/// A status dot. `filled = false` draws a ring (waiting).
pub fn status_dot(c: Color, filled: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: filled.then_some(Background::Color(c)),
        border: Border {
            color: c,
            width: stroke::HAIRLINE,
            radius: radius::PILL.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// Counter chip ("0/4", key numbers): neutral chip, accent text.
pub fn counter(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2)),
        border: border(color::BORDER, radius::PILL),
        shadow: Shadow::default(),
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

/// The primary call to action (flat magenta fill).
pub fn button_primary(_: &Theme, status: button::Status) -> button::Style {
    // Flat fill; hover/press only shift the fill a little (no glow, no
    // white outline).
    let bg = match status {
        button::Status::Active => color::MAGENTA,
        button::Status::Hovered => mix(color::MAGENTA, color::TEXT, 0.12),
        button::Status::Pressed => mix(color::MAGENTA, color::BG, 0.15),
        button::Status::Disabled => alpha(color::MAGENTA, 0.35),
    };
    let edge = bg;
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: color::TEXT_ON_ACCENT,
        border: Border {
            color: edge,
            width: stroke::HAIRLINE,
            radius: radius::MD.into(),
        },
        shadow: Shadow::default(),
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

/// The strike-through line over a ticked step.
pub fn strike(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        ..Default::default()
    }
}

/// Next-step checkbox: outlined; filled magenta when done.
pub fn checkbox(done: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: done.then_some(Background::Color(color::MAGENTA)),
        border: Border {
            color: if done {
                color::MAGENTA
            } else {
                color::BORDER_HOVER
            },
            width: stroke::CONTROL,
            radius: radius::SM.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// The per-item "Fix" button: a quiet magenta tint and hairline; hover deepens the tint.
pub fn button_fix(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(alpha(
            color::MAGENTA,
            if hovered { 0.18 } else { tone::FILL },
        ))),
        text_color: color::MAGENTA,
        border: border(alpha(color::MAGENTA, tone::EDGE), radius::PILL),
        shadow: Shadow::default(),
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
/// raised surface (active element); hover = colour change only.
pub fn row_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, shadow) = if selected {
            (
                color::SURFACE_ACTIVE,
                color::BORDER_HOVER,
                Shadow::default(),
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

/// Segmented filter / tab chip / source chip; selected = raised, no colour.
pub fn chip(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, text, shadow) = if selected {
            (
                color::SURFACE_ACTIVE,
                color::BORDER_HOVER,
                color::TEXT,
                Shadow::default(),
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

// --- Calendar -------------------------------------------------------------------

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
    /// Edge alpha (kept for callers; the edge is a flat hairline).
    pub const EDGE_ALPHA: f32 = 1.0;
    /// Width of the panel edge.
    pub const EDGE_W: f32 = 1.0;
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
    /// Palette panel width.
    pub const PALETTE_W: f32 = 680.0;
    /// Top offset of the palette from the window edge.
    pub const PALETTE_TOP: f32 = 120.0;
}

fn edge_gradient_a(_a: f32) -> Background {
    Background::Color(color::BORDER_HOVER)
}

/// Outer shell that paints a flat 1 px edge: wrap the panel in a container
/// with this style and `padding(overlay::EDGE_W)`. No glow (v0.5.1).
pub fn gradient_edge(r: f32, _active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(edge_gradient_a(overlay::EDGE_ALPHA)),
        border: Border {
            color: alpha(color::BORDER, 0.0),
            width: 0.0,
            radius: r.into(),
        },
        shadow: Shadow::default(),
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

/// The palette's search field: focused, so it carries the focus ring (a
/// thin cyan hairline; the one accent besides the selected nav item).
pub fn input_focus(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(overlay::FIELD)),
        border: border(alpha(color::CYAN, 0.6), radius::MD),
        shadow: Shadow::default(),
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

/// Empty-state glyph ring (designed empty state).
pub fn empty_ring(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.08))),
        border: border(alpha(c, tone::EDGE), radius::PILL),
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
                alpha(color::MAGENTA, tone::EDGE_LIVE)
            } else {
                color::BORDER
            },
            radius::MD,
        ),
        shadow: Shadow::default(),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// One proposed action card in the AI sheet.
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

/// Update pill by state accent; `live` (the actionable "ready" state) gets
/// the stronger hairline.
pub fn update_pill(c: Color, live: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.10))),
        border: border(
            alpha(c, if live { tone::EDGE_LIVE } else { tone::EDGE }),
            radius::MD,
        ),
        shadow: Shadow::default(),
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
        border: border(alpha(c, tone::EDGE), radius::PILL),
        text_color: Some(c),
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

/// Fix proposal card: accent hairline in the state colour; `live` (the agent
/// is working) uses the stronger hairline.
/// (the agent is working or an action is running).
pub fn fix_card(c: Color, live: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(
            alpha(c, if live { tone::EDGE_LIVE } else { tone::EDGE }),
            radius::LG,
        ),
        shadow: Shadow::default(),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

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

/// The agent "working" track and its travelling segment.
pub fn agent_track(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::VIOLET, 0.18))),
        border: border(Color::TRANSPARENT, radius::PILL),
        ..Default::default()
    }
}

/// Progress / working fill: one flat, calm accent (no neon sweep).
pub fn agent_segment(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::VIOLET)),
        border: border(Color::TRANSPARENT, radius::PILL),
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
                if hovered { 0.16 } else { tone::FILL },
            ))),
            text_color: color::TEXT,
            border: border(alpha(c, tone::EDGE), radius::PILL),
            shadow: Shadow::default(),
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
        border: none(radius::PILL),
        text_color: Some(color::TEXT_ON_ACCENT),
        ..Default::default()
    }
}

/// The soft glow under a hovered card.
pub fn hover_glow() -> Color {
    Color {
        a: 0.28,
        ..color::MAGENTA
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
    }

    #[test]
    fn accent_colours_are_stable() {
        assert_eq!(accent_for("Work"), accent_for("Work"));
    }

    #[test]
    fn accents_stay_restrained() {
        const { assert!(tone::EDGE < tone::EDGE_LIVE && tone::EDGE_LIVE < 0.5) };
        const { assert!(tone::FILL <= 0.12) };
        // State styles draw no shadow.
        let t = theme();
        assert_eq!(pill(color::ORANGE)(&t).shadow, Shadow::default());
        assert_eq!(card(&t).shadow, Shadow::default());
        let b = button_primary(&t, button::Status::Hovered);
        assert_eq!(b.shadow, Shadow::default());
        // Every border is a hairline; motion rings never outshine a live edge.
        assert_eq!(card(&t).border.width, stroke::HAIRLINE);
        assert!(pulse_ring(color::MAGENTA, 1.0)(&t).border.color.a <= tone::EDGE_LIVE);
        assert!(ring(color::CYAN, 1.0)(&t).border.color.a <= tone::EDGE_LIVE);
        assert!(matches!(
            card_accent(&t).background,
            Some(Background::Color(_))
        ));
    }
}
