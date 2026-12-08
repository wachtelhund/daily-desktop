//! CYBERPUNK theme: every design token lives here (COMMON.md, "Theme").
//!
//! No other module may hard-code a colour, radius, spacing, font size or glow
//! value; use these tokens and the style functions below.
//!
//! Rules encoded here:
//! - Dark only: deep-purple base, synthwave accents (magenta, cyan, violet),
//!   hot orange only for warnings/urgent.
//! - Glow ONLY on focus and active/selected elements and key accents: a soft
//!   outer shadow in the accent colour at low alpha. Never on body text or
//!   whole cards.
//! - Hover is a discreet colour/border change. No lift, no scale, no stagger.
//! - Numbers, times, counts and shortcuts use [`MONO`]; UI text uses [`SANS`].
//! - Body text meets WCAG AA (≥ 4.5:1) on every surface (tested below).

use iced::widget::{button, container};
use iced::{Background, Border, Color, Font, Shadow, Theme, Vector, font};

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

const fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

pub mod color {
    use super::*;

    /// Window background.
    pub const BG: Color = hex(0x0d0221);
    /// Rails, headers, raised regions.
    pub const BG_RAISED: Color = hex(0x150734);
    /// Cards and panels.
    pub const SURFACE: Color = hex(0x1f0f45);
    /// Hovered rows / buttons.
    pub const SURFACE_HOVER: Color = hex(0x2a1659);
    /// Selected rows / pressed.
    pub const SURFACE_ACTIVE: Color = hex(0x2f1862);
    /// Hairline borders.
    pub const BORDER: Color = hex(0x3a2370);
    pub const BORDER_HOVER: Color = hex(0x5a3a9e);

    /// Primary text.
    pub const TEXT: Color = hex(0xf4ecff);
    /// Secondary text (still AA on every surface).
    pub const TEXT_MUTED: Color = hex(0xb9a8e0);
    /// Text on a magenta/cyan fill.
    pub const TEXT_ON_ACCENT: Color = hex(0x0d0221);

    /// Neon magenta: primary action, key accent.
    pub const MAGENTA: Color = hex(0xff2bd6);
    /// Cyan: numbers, focus, "ok/live".
    pub const CYAN: Color = hex(0x00f0ff);
    /// Electric violet: selection, secondary accent.
    pub const VIOLET: Color = hex(0x8a2bff);
    /// Hot orange: warnings and urgent only.
    pub const ORANGE: Color = hex(0xff7a1a);

    /// Dimmed backdrop behind modal sheets (palette, AI sheet, help).
    pub const BACKDROP: Color = alpha(BG, 0.72);
    /// Hour lines in the week grid.
    pub const GRID: Color = alpha(BORDER, 0.55);
}

/// Fixed layout metrics (virtualised lists and the week grid rely on them).
pub mod layout {
    /// One mail row in the virtualised list (px). Rows are exactly this tall.
    pub const MAIL_ROW: f32 = 68.0;
    /// Width of the mail list column.
    pub const MAIL_LIST: f32 = 380.0;
    /// One hour in the week grid (px).
    pub const HOUR: f32 = 48.0;
    /// Width of the hour labels left of the week grid.
    pub const HOUR_LABEL: f32 = 48.0;
    /// Command palette / AI sheet / help widths.
    pub const PALETTE_W: f32 = 620.0;
    pub const SHEET_W: f32 = 460.0;
    pub const HELP_W: f32 = 520.0;
    /// Detail panel beside the week grid and the GitHub lists.
    pub const DETAIL_W: f32 = 320.0;
    /// Rows shown in the palette at most.
    pub const PALETTE_ROWS: usize = 12;
    /// Width of the leading time/number column in item rows.
    pub const LEAD: f32 = 56.0;
    /// Height of the reply-draft editor.
    pub const EDITOR_H: f32 = 160.0;
    /// Diameter of a neon status dot (first-run checklist).
    pub const DOT: f32 = 8.0;
    /// Height of the AI sheet's "anything to add" editor.
    pub const EXTRA_H: f32 = 96.0;
}

// ---------------------------------------------------------------------------
// Size tokens
// ---------------------------------------------------------------------------

#[allow(dead_code)] // complete token set; not every token is used yet
pub mod radius {
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 10.0;
    pub const LG: f32 = 16.0;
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
    /// Width of the navigation rail.
    pub const RAIL: f32 = 200.0;
    /// Width of the first-run setup checklist.
    pub const CHECKLIST: f32 = 460.0;
    /// Source-name column in that checklist.
    pub const CHECKLIST_LABEL: f32 = 90.0;
}

#[allow(dead_code)]
pub mod size {
    pub const CAPTION: f32 = 12.0;
    pub const SMALL: f32 = 13.0;
    pub const BODY: f32 = 15.0;
    pub const TITLE: f32 = 18.0;
    pub const HEADLINE: f32 = 26.0;
    pub const DISPLAY: f32 = 34.0;
    /// KPI numbers (mono).
    pub const KPI: f32 = 30.0;
}

pub mod glow {
    /// Outer glow blur radius for focus/active/key accents.
    pub const BLUR: f32 = 14.0;
    /// Glow alpha (low; never loud).
    pub const ALPHA: f32 = 0.35;
    /// Stronger alpha for the single primary call to action.
    pub const ALPHA_STRONG: f32 = 0.55;
    /// Border width that carries the glow.
    pub const BORDER_WIDTH: f32 = 1.0;
}

#[allow(dead_code)]
pub mod motion {
    /// Hover colour/border change duration (ms). iced 0.14 switches styles
    /// per status instantly; keep any future animation at or under this.
    pub const HOVER_MS: u64 = 100;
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
        "Daily Cyberpunk",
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

fn glow(c: Color, a: f32) -> Shadow {
    Shadow {
        color: alpha(c, a),
        offset: Vector::ZERO,
        blur_radius: glow::BLUR,
    }
}

fn border(c: Color, r: f32) -> Border {
    Border {
        color: c,
        width: 1.0,
        radius: r.into(),
    }
}

/// Whole-window background.
pub fn app_bg(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG)),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Navigation rail / header region.
pub fn rail(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG_RAISED)),
        border: Border {
            color: color::BORDER,
            width: 0.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

/// Card: surface + hairline border. Never glows.
pub fn card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(color::BORDER, radius::LG),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Brief card: same surface, accent border (key accent, no glow on the card).
pub fn card_accent(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE)),
        border: border(alpha(color::MAGENTA, 0.6), radius::LG),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Small status pill; `c` is the accent for the state.
pub fn pill(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(c, 0.12))),
        border: border(alpha(c, 0.55), radius::PILL),
        text_color: Some(c),
        ..Default::default()
    }
}

/// The update-ready indicator: a key accent, so it carries a soft glow.
pub fn indicator(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::CYAN, 0.10))),
        border: border(color::CYAN, radius::PILL),
        shadow: glow(color::CYAN, glow::ALPHA),
        text_color: Some(color::CYAN),
        ..Default::default()
    }
}

/// The primary call to action (e.g. "Connect your local agent").
pub fn button_primary(_: &Theme, status: button::Status) -> button::Style {
    let (bg, a) = match status {
        button::Status::Active => (color::MAGENTA, glow::ALPHA),
        button::Status::Hovered | button::Status::Pressed => (color::MAGENTA, glow::ALPHA_STRONG),
        button::Status::Disabled => (alpha(color::MAGENTA, 0.4), 0.0),
    };
    let edge = match status {
        button::Status::Hovered | button::Status::Pressed => color::TEXT,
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

/// Quiet button (secondary actions): hover = border/colour change only.
pub fn button_ghost(_: &Theme, status: button::Status) -> button::Style {
    let (bg, edge, text) = match status {
        button::Status::Active => (color::SURFACE, color::BORDER, color::TEXT),
        button::Status::Hovered => (color::SURFACE_HOVER, color::BORDER_HOVER, color::TEXT),
        button::Status::Pressed => (color::SURFACE_ACTIVE, color::VIOLET, color::TEXT),
        button::Status::Disabled => (color::SURFACE, color::BORDER, color::TEXT_MUTED),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: border(edge, radius::MD),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Navigation item; the selected one is "active" and glows softly in violet.
pub fn nav_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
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
                alpha(color::BG_RAISED, 0.0),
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

/// A clickable list row (mail, PRs, palette results). Selected = violet edge +
/// soft glow (active element); hover = colour change only.
pub fn row_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, shadow) = if selected {
            (
                color::SURFACE_ACTIVE,
                color::VIOLET,
                glow(color::VIOLET, glow::ALPHA),
            )
        } else if hovered {
            (color::SURFACE_HOVER, color::BORDER_HOVER, Shadow::default())
        } else {
            (
                alpha(color::SURFACE, 0.0),
                alpha(color::BORDER, 0.0),
                Shadow::default(),
            )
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

/// A calendar block in the week grid, tinted by its accent colour.
pub fn event_block(c: Color, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = if selected || hovered { 0.30 } else { 0.18 };
        button::Style {
            background: Some(Background::Color(alpha(c, fill))),
            text_color: color::TEXT,
            border: Border {
                color: if selected { c } else { alpha(c, 0.7) },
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

/// Segmented filter / tab chip.
pub fn chip(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, text) = if selected {
            (alpha(color::CYAN, 0.12), color::CYAN, color::CYAN)
        } else if hovered {
            (color::SURFACE_HOVER, color::BORDER_HOVER, color::TEXT)
        } else {
            (color::SURFACE, color::BORDER, color::TEXT_MUTED)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: text,
            border: border(edge, radius::PILL),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// Keyboard key cap ("⌘", "K", "g").
pub fn kbd(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG_RAISED)),
        border: border(color::BORDER, radius::SM),
        text_color: Some(color::TEXT_MUTED),
        ..Default::default()
    }
}

/// Dimmed full-window backdrop behind a modal.
pub fn backdrop(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BACKDROP)),
        ..Default::default()
    }
}

/// A modal sheet (palette, AI sheet, help). Raised surface; the sheet itself is
/// the active element, so its edge carries the soft magenta glow.
pub fn sheet(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG_RAISED)),
        border: border(alpha(color::MAGENTA, 0.6), radius::LG),
        shadow: glow(color::MAGENTA, glow::ALPHA),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// Inset panel inside a card (AI insight, reading pane).
pub fn inset(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BG_RAISED)),
        border: border(color::BORDER, radius::MD),
        text_color: Some(color::TEXT),
        ..Default::default()
    }
}

/// A neon status dot. `filled = false` draws a ring (waiting). `active` (a
/// source syncing right now) is the one dot that glows.
pub fn status_dot(c: Color, filled: bool, active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: filled.then_some(Background::Color(c)),
        border: Border {
            color: c,
            width: glow::BORDER_WIDTH,
            radius: radius::PILL.into(),
        },
        shadow: if active {
            glow(c, glow::ALPHA)
        } else {
            Shadow::default()
        },
        ..Default::default()
    }
}

/// The setup progress counter ("0/4"): a key accent, so it carries a soft cyan glow.
pub fn counter(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::CYAN, 0.10))),
        border: border(color::CYAN, radius::PILL),
        shadow: glow(color::CYAN, glow::ALPHA),
        text_color: Some(color::CYAN),
        ..Default::default()
    }
}

/// The "now" line in the week grid.
pub fn now_line(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::CYAN)),
        shadow: glow(color::CYAN, glow::ALPHA),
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

/// The palette's search field: borderless, sits inside the sheet.
pub fn input_bare(
    _: &Theme,
    _: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    iced::widget::text_input::Style {
        background: Background::Color(alpha(color::BG, 0.0)),
        border: border(alpha(color::BORDER, 0.0), radius::MD),
        icon: color::TEXT_MUTED,
        placeholder: color::TEXT_MUTED,
        value: color::TEXT,
        selection: alpha(color::VIOLET, 0.45),
    }
}

/// Multi-line editors (reply draft, AI extra context).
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
        placeholder: color::TEXT_MUTED,
        value: color::TEXT,
        selection,
    }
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

    /// Glass panel fill: the raised surface at high alpha over the dimmed app.
    pub const GLASS: Color = alpha(hex(0x170a2e), 0.94);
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
    /// Max height of the palette results.
    pub const PALETTE_RESULTS_H: f32 = 440.0;
    /// Top offset of the palette from the window edge.
    pub const PALETTE_TOP: f32 = 120.0;
}

fn edge_gradient(a: f32) -> Background {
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
        background: Some(edge_gradient(overlay::EDGE_ALPHA)),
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

/// Skeleton bar for loading states (static; never a spinner).
pub fn skeleton(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(overlay::SKELETON)),
        border: border(alpha(color::BORDER, 0.0), radius::PILL),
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
            color::SURFACE_HOVER,
            color::SURFACE_ACTIVE,
        ] {
            for fg in [
                color::TEXT,
                color::TEXT_MUTED,
                color::CYAN,
                color::MAGENTA,
                color::ORANGE,
            ] {
                assert!(
                    contrast(fg, bg) >= 4.5,
                    "contrast {fg:?} on {bg:?} = {}",
                    contrast(fg, bg)
                );
            }
        }
        assert!(contrast(color::TEXT_ON_ACCENT, color::MAGENTA) >= 4.5);
    }

    #[test]
    fn palette_matches_brief() {
        assert_eq!(color::BG, hex(0x0d0221));
        assert_eq!(color::MAGENTA, hex(0xff2bd6));
        assert_eq!(color::CYAN, hex(0x00f0ff));
        const { assert!(glow::ALPHA < 0.5) };
    }
}
