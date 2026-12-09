//! Daily design system: every design token lives here (COMMON.md, theme
//! section). No other module may hard-code a colour, radius, spacing, font
//! size or line weight; use these tokens, the style functions below and the
//! widgets in `ui/widgets.rs`.
//!
//! Rules encoded here (v0.5.2 "calm"; Linear / Things / Raycast restraint):
//! - Dark only, neutral greys (no hue cast). Flat surfaces, 1 px hairline
//!   borders ([`stroke`]). No gradients, no glow, no shadows: ever, for any
//!   widget status (`scripts/check-calm.sh` and the tests below enforce it).
//! - ONE accent ([`color::ACCENT`], violet): primary action, selection, links,
//!   focus. State colours ([`color::OK`], [`color::URGENT`]) only as small
//!   text and pill tints ([`tone`]).
//! - Hover: a small lightness step (`SURFACE_HOVER`) and/or a lighter neutral
//!   border (`BORDER_HOVER`). Press: a tint. Nothing moves, grows or lifts.
//! - Three type sizes ([`size`]): hierarchy by weight and colour. One radius
//!   scale 4 / 6 / 8 ([`radius`]). Spacing on the 4 px scale ([`space`]).
//! - No decorative glyphs or icons; only functional marks (disclosure, check).
//! - Numbers, times, dates, counters and shortcuts use [`MONO`]; UI text [`SANS`].
//! - Text meets WCAG AA (>= 4.5:1) on every surface (tested below).

use iced::widget::{button, container};
use iced::{Background, Border, Color, Font, Shadow, Theme, font};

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

    /// Window background (near-black neutral grey).
    pub const BG: Color = hex(0x0e0e11);
    /// Sidebar, top bar, sheets.
    pub const BG_RAISED: Color = hex(0x131316);
    /// Cards and panels.
    pub const SURFACE: Color = hex(0x18181c);
    /// Insets inside a panel, inputs, raised rows.
    pub const SURFACE_2: Color = hex(0x1e1e23);
    /// Hovered rows / buttons (about +2-3 % lightness over `SURFACE_2`).
    pub const SURFACE_HOVER: Color = hex(0x232328);
    /// Selected rows / pressed.
    pub const SURFACE_ACTIVE: Color = hex(0x28282e);
    /// Hairline borders and dividers.
    pub const BORDER: Color = hex(0x2a2a30);
    /// Hovered hairline: a slightly lighter neutral.
    pub const BORDER_HOVER: Color = hex(0x3a3a42);

    /// Primary text.
    pub const TEXT: Color = hex(0xededf0);
    /// Secondary text (AA on every surface).
    pub const TEXT_MUTED: Color = hex(0xa0a0ab);
    /// Tertiary labels (small caps, hints); still AA on every surface.
    pub const TEXT_FAINT: Color = hex(0x8e8e99);
    /// Text on an accent fill.
    pub const TEXT_ON_ACCENT: Color = hex(0x0e0e11);

    /// THE accent (v0.5.2: one accent, violet): primary action, selection,
    /// links, focus, "needs you". AA as text on every surface and as a fill
    /// under `TEXT_ON_ACCENT`.
    pub const ACCENT: Color = hex(0x9d8cff);
    /// State: ok / active / done / synced. Small text and pill tints only.
    pub const OK: Color = hex(0x56c596);
    /// State: blocked / urgent / errors. Small text and pill tints only.
    pub const URGENT: Color = hex(0xe5884a);

    /// Dimmed backdrop behind modal sheets (palette, AI sheet, help).
    pub const BACKDROP: Color = alpha(BG, 0.78);

    /// Matter rarity (v0.8.2), WoW style. Only as the soft glow under an
    /// Ongoing card ([`super::card_glow`]), never as text or fills.
    /// Same values as `daily_core::matters::Rarity::hex` (a test checks).
    pub const RARITY_COMMON: Color = hex(0xe8e8e8);
    pub const RARITY_RARE: Color = hex(0x0070dd);
    pub const RARITY_EPIC: Color = hex(0xa335ee);
    pub const RARITY_LEGENDARY: Color = hex(0xff8000);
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
    /// Source-name column in Settings > Sources.
    pub const SOURCE_LABEL: f32 = 160.0;
    /// Tallest "Latest from your agent" text when expanded (it scrolls inside).
    pub const LATEST_MAX: f32 = 260.0;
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
    /// Edge thickness of panels.
    pub const EDGE: f32 = 1.0;
    /// Matter progress bar height.
    pub const PROGRESS_H: f32 = 4.0;
    /// Next-step checkbox.
    pub const CHECK: f32 = 18.0;
    /// Empty-state copy width.
    pub const EMPTY_W: f32 = 460.0;
    /// First-run logo tile.
    pub const HERO_LOGO: f32 = 64.0;
}

// ---------------------------------------------------------------------------
// Size tokens
// ---------------------------------------------------------------------------

/// One radius scale (v0.5.2): 4 / 6 / 8. `ROUND` is for circles only
/// (status dots, rings, avatars, progress caps), never for buttons or badges.
pub mod radius {
    /// Badges, pills, key caps, small tiles.
    pub const SM: f32 = 4.0;
    /// Buttons, chips, inputs, rows.
    pub const MD: f32 = 6.0;
    /// Cards, panels, sheets.
    pub const LG: f32 = 8.0;
    /// Circles only.
    pub const ROUND: f32 = 999.0;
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

/// Type scale (v0.5.2): three sizes. Hierarchy comes from weight and
/// colour, not from more sizes; a view uses at most these three.
pub mod size {
    /// Labels, captions, metadata, timestamps, badges.
    pub const SMALL: f32 = 12.0;
    /// Body text, rows, card titles (titles are semibold).
    pub const BODY: f32 = 14.0;
    /// Page titles.
    pub const PAGE: f32 = 24.0;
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
            primary: color::ACCENT,
            success: color::OK,
            warning: color::URGENT,
            danger: color::URGENT,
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

// --- First run -------------------------------------------------------------------

/// The large logo tile on the first-run screen: solid accent.
pub fn logo_hero(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::ACCENT)),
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

/// The logo mark: a small solid accent tile.
pub fn logo_mark(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::ACCENT)),
        border: none(radius::SM),
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// The selected nav item's accent bar: one of the two lit accents (flat).
pub fn accent_bar(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: none(radius::ROUND),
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
        background: Some(Background::Color(color::SURFACE_2)),
        border: none(radius::SM),
        ..Default::default()
    }
}

// --- Small elements ------------------------------------------------------------

/// Status pill / badge; `c` is the accent for the state.
pub fn pill(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, tone::FILL))),
        border: border(alpha(c, tone::EDGE), radius::SM),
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
            radius: radius::ROUND.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// Counter chip ("0/4", key numbers): neutral chip, accent text.
pub fn counter(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2)),
        border: border(color::BORDER, radius::SM),
        shadow: Shadow::default(),
        text_color: Some(color::ACCENT),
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
        button::Status::Active => color::ACCENT,
        button::Status::Hovered => mix(color::ACCENT, color::TEXT, 0.12),
        button::Status::Pressed => mix(color::ACCENT, color::BG, 0.15),
        button::Status::Disabled => alpha(color::ACCENT, 0.35),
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
        button::Status::Hovered => (color::SURFACE_HOVER, color::ACCENT, color::TEXT),
        button::Status::Pressed => (color::SURFACE_ACTIVE, color::ACCENT, color::TEXT),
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
        background: done.then_some(Background::Color(color::ACCENT)),
        border: Border {
            color: if done {
                color::ACCENT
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
            color::ACCENT,
            if hovered { 0.18 } else { tone::FILL },
        ))),
        text_color: color::ACCENT,
        border: border(alpha(color::ACCENT, tone::EDGE), radius::MD),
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
            color::ACCENT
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
            border: border(edge, radius::MD),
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
        color::ACCENT
    } else if hovered {
        color::BORDER_HOVER
    } else {
        color::BORDER
    };
    (border(edge, radius::MD), alpha(color::ACCENT, 0.45))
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
        selection: alpha(color::ACCENT, 0.45),
    }
}

/// Single-line form fields (Settings > Behavior): the editor's look.
pub fn field(
    _: &Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    use iced::widget::text_input::Status as S;
    let (b, selection) = field_border(
        matches!(status, S::Focused { .. }),
        matches!(status, S::Hovered | S::Focused { is_hovered: true }),
    );
    iced::widget::text_input::Style {
        background: Background::Color(color::BG),
        border: b,
        icon: color::TEXT_MUTED,
        placeholder: color::TEXT_FAINT,
        value: color::TEXT,
        selection,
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
        border: none(radius::ROUND),
        scroller: Scroller {
            background: Background::Color(if active {
                alpha(color::ACCENT, 0.6)
            } else {
                alpha(color::BORDER_HOVER, 0.6)
            }),
            border: none(radius::ROUND),
        },
    };
    Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: AutoScroll {
            background: Background::Color(color::SURFACE_2),
            border: border(color::BORDER, radius::ROUND),
            shadow: Shadow::default(),
            icon: color::TEXT_MUTED,
        },
    }
}

// --- Domain colours -----------------------------------------------------------------

/// Accent colour for an AI priority.
pub fn priority_color(p: daily_core::Priority) -> Color {
    match p {
        daily_core::Priority::Urgent => color::URGENT,
        daily_core::Priority::High => color::ACCENT,
        daily_core::Priority::Normal => color::TEXT_MUTED,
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
    pub const GLASS: Color = color::BG_RAISED;
    /// Inner field of the palette input.
    pub const FIELD: Color = color::BG;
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
/// thin accent hairline; the one accent besides the selected nav item).
pub fn input_focus(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(overlay::FIELD)),
        border: border(alpha(color::ACCENT, 0.6), radius::MD),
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

/// The AI result panel: inset, with a magenta hairline while streaming (active).
pub fn result_panel(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(color::BG, 0.65))),
        border: border(
            if active {
                alpha(color::ACCENT, tone::EDGE_LIVE)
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

/// Initials avatar: neutral tinted disc with a hairline.
pub fn avatar(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.16))),
        border: border(alpha(c, tone::EDGE), radius::ROUND),
        text_color: Some(c),
        ..Default::default()
    }
}

/// Quoted history in the reader: a violet hairline on the left only.
pub fn quote_rail(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::ACCENT, 0.06))),
        border: Border {
            color: alpha(color::ACCENT, 0.4),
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
        border: border(Color::TRANSPARENT, radius::ROUND),
        ..Default::default()
    }
}

/// An action's progress track at opacity `a` (fades out once done).
pub fn progress_track(a: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(color::ACCENT, 0.18 * a))),
        border: border(Color::TRANSPARENT, radius::ROUND),
        ..Default::default()
    }
}

/// The agent "working" track and its travelling segment.
pub fn agent_track(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::ACCENT, 0.18))),
        border: border(Color::TRANSPARENT, radius::ROUND),
        ..Default::default()
    }
}

/// Progress / working fill: one flat, calm accent (no neon sweep).
pub fn agent_segment(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::ACCENT)),
        border: border(Color::TRANSPARENT, radius::ROUND),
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
            border: border(alpha(c, tone::EDGE), radius::MD),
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
        background: Some(Background::Color(color::ACCENT)),
        border: none(radius::ROUND),
        text_color: Some(color::TEXT_ON_ACCENT),
        ..Default::default()
    }
}

/// Keyboard focus ring around a list row: a thin accent hairline, no fill.
pub fn focus_ring(_: &Theme) -> container::Style {
    container::Style {
        border: border(alpha(color::ACCENT, 0.6), radius::MD),
        ..Default::default()
    }
}

/// The glow colour of a matter's rarity (v0.8.2).
pub fn rarity_color(r: daily_core::matters::Rarity) -> Color {
    use daily_core::matters::Rarity as R;
    match r {
        R::Common => color::RARITY_COMMON,
        R::Rare => color::RARITY_RARE,
        R::Epic => color::RARITY_EPIC,
        R::Legendary => color::RARITY_LEGENDARY,
    }
}

/// How far the rarity glow spreads (soft, not an edge).
pub const GLOW_BLUR: f32 = 28.0;

/// The soft glow beneath and around an Ongoing card of rarity `r`
/// (v0.8.2, the one shadow calm allows): low alpha, blurred, static. `k`
/// is its strength, 1 at rest; a working card breathes it a little.
pub fn rarity_glow(r: daily_core::matters::Rarity, k: f32) -> Shadow {
    use daily_core::matters::Rarity as R;
    let a = match r {
        R::Common => 0.05,
        R::Rare => 0.22,
        R::Epic => 0.25,
        R::Legendary => 0.28,
    };
    Shadow {
        color: alpha(rarity_color(r), (a * k).clamp(0.0, 0.45)),
        offset: iced::Vector::new(0.0, 6.0),
        blur_radius: GLOW_BLUR,
    }
}

/// Card style `base` with the rarity glow under it (no hover change: the
/// card's hover is its 1px edge, see ui/press.rs).
pub fn card_glow(
    base: fn(&Theme) -> container::Style,
    r: daily_core::matters::Rarity,
    k: f32,
) -> impl Fn(&Theme) -> container::Style {
    move |t| container::Style {
        shadow: rarity_glow(r, k),
        ..base(t)
    }
}

#[cfg(test)]
mod tests {

    /// v0.8.2: rarity colours as specified; the glow is faint for common,
    /// rises with rarity, stays low-alpha even at the top of a breath, and
    /// is blurred (soft), not an edge.
    #[test]
    fn rarity_glow_colours_and_strength() {
        use daily_core::matters::Rarity as R;
        assert_eq!(rarity_color(R::Rare), hex(0x0070dd));
        assert_eq!(rarity_color(R::Epic), hex(0xa335ee));
        assert_eq!(rarity_color(R::Legendary), hex(0xff8000));
        assert_eq!(rarity_color(R::Common), hex(0xe8e8e8));
        // One source of truth with core's Rarity::hex.
        for r in [R::Common, R::Rare, R::Epic, R::Legendary] {
            let h = u32::from_str_radix(r.hex().trim_start_matches('#'), 16).unwrap();
            assert_eq!(rarity_color(r), hex(h), "{r:?}");
        }
        let a = |r, k| rarity_glow(r, k).color.a;
        assert!(a(R::Common, 1.0) <= 0.06);
        assert!(a(R::Common, 1.0) < a(R::Rare, 1.0));
        assert!(a(R::Rare, 1.0) < a(R::Epic, 1.0));
        assert!(a(R::Epic, 1.0) < a(R::Legendary, 1.0));
        const { assert!(GLOW_BLUR >= 20.0) };
        for r in [R::Common, R::Rare, R::Epic, R::Legendary] {
            let g = rarity_glow(r, 1.0 + crate::motion::GLOW_SWING);
            assert!(g.color.a <= 0.45);
            let rgb = |c: Color| (c.r, c.g, c.b);
            assert_eq!(rgb(g.color), rgb(rarity_color(r)));
            // The card style keeps its fill and border; only the glow is added.
            let s = card_glow(card, r, 1.0)(&Theme::Dark);
            assert_eq!(
                (s.background, s.border),
                (card(&Theme::Dark).background, card(&Theme::Dark).border)
            );
            assert_eq!(s.shadow, rarity_glow(r, 1.0));
        }
    }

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
                color::ACCENT,
                color::ACCENT,
                color::URGENT,
                color::ACCENT,
                color::OK,
            ] {
                assert!(
                    contrast(fg, bg) >= 4.5,
                    "contrast {fg:?} on {bg:?} = {}",
                    contrast(fg, bg)
                );
            }
        }
        assert!(contrast(color::TEXT_ON_ACCENT, color::ACCENT) >= 4.5);
    }

    #[test]
    fn palette_matches_brief() {
        assert_eq!(color::BG, hex(0x0e0e11));
        assert_eq!(color::SURFACE, hex(0x18181c));
        assert_eq!(color::ACCENT, hex(0x9d8cff));
        assert_eq!(color::TEXT, hex(0xededf0));
    }

    /// v0.5.2: the base is neutral grey (no hue cast) and hover is a small
    /// lightness step, not a colour jump.
    #[test]
    fn surfaces_are_neutral_and_hover_is_subtle() {
        for c in [
            color::BG,
            color::BG_RAISED,
            color::SURFACE,
            color::SURFACE_2,
            color::SURFACE_HOVER,
            color::SURFACE_ACTIVE,
            color::BORDER,
            color::BORDER_HOVER,
        ] {
            let spread = c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
            assert!(spread <= 0.04, "{c:?} is not neutral");
        }
        let step = lum(color::SURFACE_HOVER) - lum(color::SURFACE_2);
        assert!(step > 0.0 && step < 0.01, "hover step {step}");
    }

    #[test]
    fn accents_stay_restrained() {
        const { assert!(tone::EDGE < tone::EDGE_LIVE && tone::EDGE_LIVE < 0.5) };
        const { assert!(tone::FILL <= 0.12) };
        // State styles draw no shadow.
        let t = theme();
        assert_eq!(pill(color::URGENT)(&t).shadow, Shadow::default());
        assert_eq!(card(&t).shadow, Shadow::default());
        let b = button_primary(&t, button::Status::Hovered);
        assert_eq!(b.shadow, Shadow::default());
        // Every border is a hairline.
        assert_eq!(card(&t).border.width, stroke::HAIRLINE);
        assert!(matches!(
            card_accent(&t).background,
            Some(Background::Color(_))
        ));
    }

    /// v0.5.2 calm: no button style draws a shadow in ANY status, and hover /
    /// press only shift colour (never more than a small lightness step).
    #[test]
    fn no_status_draws_a_shadow() {
        let t = theme();
        let all = [
            button::Status::Active,
            button::Status::Hovered,
            button::Status::Pressed,
            button::Status::Disabled,
        ];
        type ButtonStyle = Box<dyn Fn(&Theme, button::Status) -> button::Style>;
        let styles: Vec<ButtonStyle> = vec![
            Box::new(nav_item(false)),
            Box::new(nav_item(true)),
            Box::new(search_trigger),
            Box::new(button_primary),
            Box::new(button_ghost),
            Box::new(button_fix),
            Box::new(button_link),
            Box::new(row_item(false)),
            Box::new(row_item(true)),
            Box::new(chip(false)),
            Box::new(chip(true)),
            Box::new(button_pill(color::OK)),
            Box::new(thread_stub),
            Box::new(activity_pill(color::ACCENT)),
        ];
        for (n, f) in styles.iter().enumerate() {
            for st in all {
                let b = f(&t, st);
                assert_eq!(
                    b.shadow,
                    Shadow::default(),
                    "style #{n} {st:?} has a shadow"
                );
                assert!(
                    b.border.width <= stroke::CONTROL,
                    "style #{n} {st:?} border {}",
                    b.border.width
                );
                assert!(
                    matches!(b.background, None | Some(Background::Color(_))),
                    "style #{n} {st:?} is not a flat colour"
                );
            }
        }
        let st = iced::widget::scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered: true,
            is_vertical_scrollbar_hovered: true,
            is_horizontal_scrollbar_disabled: false,
            is_vertical_scrollbar_disabled: false,
        };
        assert_eq!(scrollbar(&t, st).container.shadow, Shadow::default());
    }

    /// One radius scale and three type sizes (v0.5.2).
    #[test]
    fn scales_are_tight() {
        const { assert!(radius::SM < radius::MD && radius::MD < radius::LG && radius::LG <= 8.0) };
        const { assert!(size::SMALL < size::BODY && size::BODY < size::PAGE) };
    }

    /// The calm source check (no shadow / transform on hover or press, no
    /// gradients) passes and its own self-test catches each bad sample.
    #[test]
    fn calm_check_passes() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        for args in [vec![], vec!["--self-test"]] {
            let out = std::process::Command::new(format!("{root}/scripts/check-calm.sh"))
                .args(&args)
                .output()
                .expect("run scripts/check-calm.sh");
            assert!(
                out.status.success(),
                "check-calm {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
