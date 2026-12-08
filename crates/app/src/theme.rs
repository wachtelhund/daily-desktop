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
    /// Half-hour lines in the week grid (fainter).
    pub const GRID_HALF: Color = alpha(BORDER, 0.22);

    /// Per-calendar / per-sender accents (event blocks, avatars). Picked by a
    /// stable hash of the calendar or sender name; orange is never used here
    /// (reserved for urgent).
    pub const ACCENTS: [Color; 5] = [CYAN, MAGENTA, VIOLET_LIGHT, SKY, ROSE];
    /// Lighter violet that reads as text on dark surfaces.
    pub const VIOLET_LIGHT: Color = hex(0xb48cff);
    pub const SKY: Color = hex(0x5ea8ff);
    pub const ROSE: Color = hex(0xff7eb6);
}

/// Fixed layout metrics (virtualised lists and the week grid rely on them).
pub mod layout {
    /// One mail row in the virtualised list (px). Rows are exactly this tall.
    pub const MAIL_ROW: f32 = 84.0;
    /// Width of the mail list column.
    pub const MAIL_LIST: f32 = 384.0;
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
    /// Right column of the calendar page (mini month, agenda, detail).
    pub const CAL_SIDE: f32 = 304.0;
    /// One day cell in the mini month.
    pub const MINI_CELL: f32 = 34.0;
    /// Height of the "now" line in the week grid.
    pub const NOW_LINE: f32 = 2.0;
    /// Width of the accent bar on event blocks / unread rows.
    pub const ACCENT_BAR: f32 = 3.0;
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

#[allow(dead_code)]
pub mod size_extra {
    /// Small-caps section labels ("WHY IT MATTERS").
    pub const LABEL: f32 = 11.0;
    /// Big mono day number in the week header.
    pub const DAY_NUM: f32 = 22.0;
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

/// Hairline divider.
pub fn divider(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BORDER)),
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
    fn accents_are_readable_and_stable() {
        for c in color::ACCENTS {
            assert!(contrast(c, color::BG_RAISED) >= 4.5, "{c:?}");
            assert_ne!(c, color::ORANGE, "orange is reserved for urgent");
        }
        assert_eq!(accent_for("Work"), accent_for("Work"));
    }

    #[test]
    fn palette_matches_brief() {
        assert_eq!(color::BG, hex(0x0d0221));
        assert_eq!(color::MAGENTA, hex(0xff2bd6));
        assert_eq!(color::CYAN, hex(0x00f0ff));
        const { assert!(glow::ALPHA < 0.5) };
    }
}
