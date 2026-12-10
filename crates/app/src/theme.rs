//! Daily design system: every design token lives here (COMMON.md, theme
//! section). No other module may hard-code a colour, radius, spacing, font
//! size or line weight; use these tokens, the style functions below and the
//! widgets in `ui/widgets.rs`.
//!
//! Rules encoded here (v0.5.2 "calm"; Linear / Things / Raycast restraint):
//! - Dark only, neutral greys (no hue cast). Flat surfaces, 1 px hairline
//!   borders ([`stroke`]). No gradients, no glow, no shadows: ever, for any
//!   widget status (`scripts/check-calm.sh` and the tests below enforce it).
//! - ONE accent ([`color::ACCENT.get()`], violet): primary action, selection, links,
//!   focus. State colours ([`color::OK.get()`], [`color::URGENT.get()`]) only as small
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

pub mod quest_style;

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

// ---------------------------------------------------------------------------
// Themes (v0.9.0): Classic (the calm dark look, unchanged) and Quest (opt-in)
// ---------------------------------------------------------------------------

/// The look. Classic is the default for everyone; Quest is opt-in
/// (Settings > Appearance) and applies at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Classic,
    Quest,
}

thread_local! {
    /// The look the UI thread draws with (each test thread has its own).
    static KIND: std::cell::Cell<Kind> = const { std::cell::Cell::new(Kind::Classic) };
    /// Building the Quest stone frame (sidebar, top bar): light text on stone.
    static STONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Build `f` on the Quest stone frame (sidebar, top bar): tokens read inside
/// resolve to their stone values (light text on dark stone). Classic: no-op.
pub fn on_stone<T>(f: impl FnOnce() -> T) -> T {
    let was = STONE.with(|c| c.replace(true));
    let out = f();
    STONE.with(|c| c.set(was));
    out
}

/// Draw with `k` from now on (the app sets it before every view).
pub fn set_kind(k: Kind) {
    KIND.with(|c| c.set(k));
}

/// The look being drawn.
pub fn kind() -> Kind {
    KIND.with(|c| c.get())
}

/// True while drawing the Quest look.
pub fn quest() -> bool {
    kind() == Kind::Quest
}

/// A colour token: its value in each look, read when it is used (so a
/// switch applies on the next frame, no restart).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tok {
    pub classic: Color,
    /// Quest, on parchment.
    pub quest: Color,
    /// Quest, on the stone frame ([`on_stone`]).
    pub stone: Color,
}

impl Tok {
    pub const fn new(classic: Color, quest: Color) -> Self {
        Self {
            classic,
            quest,
            stone: quest,
        }
    }

    pub const fn stone(classic: Color, quest: Color, stone: Color) -> Self {
        Self {
            classic,
            quest,
            stone,
        }
    }

    /// The colour in the look being drawn.
    pub fn get(self) -> Color {
        match kind() {
            Kind::Classic => self.classic,
            Kind::Quest if STONE.with(|c| c.get()) => self.stone,
            Kind::Quest => self.quest,
        }
    }
}

/// A font token: its face in each look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontTok {
    pub classic: Font,
    pub quest: Font,
}

impl FontTok {
    pub fn get(self) -> Font {
        match kind() {
            Kind::Classic => self.classic,
            Kind::Quest => self.quest,
        }
    }
}

impl From<FontTok> for Font {
    fn from(t: FontTok) -> Font {
        t.get()
    }
}

impl From<Tok> for Color {
    fn from(t: Tok) -> Color {
        t.get()
    }
}

impl From<Tok> for Background {
    fn from(t: Tok) -> Background {
        Background::Color(t.get())
    }
}

pub mod color {
    use super::*;

    /// Window background (near-black neutral grey).
    pub const BG: Tok = Tok::stone(hex(0x0e0e11), hex(0xd6a465), hex(0x1f1c18));
    /// Sidebar, top bar, sheets.
    pub const BG_RAISED: Tok = Tok::stone(hex(0x131316), hex(0xcea168), hex(0x2e2923));
    /// Cards and panels.
    pub const SURFACE: Tok = Tok::stone(hex(0x18181c), hex(0xdfb887), hex(0x2e2923));
    /// Insets inside a panel, inputs, raised rows.
    pub const SURFACE_2: Tok = Tok::stone(hex(0x1e1e23), hex(0xdbaf77), hex(0x36322b));
    /// Hovered rows / buttons (about +2-3 % lightness over `SURFACE_2`).
    pub const SURFACE_HOVER: Tok = Tok::stone(hex(0x232328), hex(0xd8a96e), hex(0x3a3630));
    /// Selected rows / pressed.
    pub const SURFACE_ACTIVE: Tok = Tok::stone(hex(0x28282e), hex(0xd09f62), hex(0x44403a));
    /// Hairline borders and dividers.
    pub const BORDER: Tok = Tok::stone(hex(0x2a2a30), hex(0x9a7648), hex(0x44403a));
    /// Hovered hairline: a slightly lighter neutral.
    pub const BORDER_HOVER: Tok = Tok::stone(hex(0x3a3a42), hex(0x845542), hex(0x767770));

    /// Primary text.
    pub const TEXT: Tok = Tok::stone(hex(0xededf0), hex(0x2b2013), hex(0xf0e2bf));
    /// Secondary text (AA on every surface).
    pub const TEXT_MUTED: Tok = Tok::stone(hex(0xa0a0ab), hex(0x31220d), hex(0xd8c7a2));
    /// Tertiary labels (small caps, hints); still AA on every surface.
    pub const TEXT_FAINT: Tok = Tok::stone(hex(0x8e8e99), hex(0x38270f), hex(0xc9b893));
    /// Text on an accent fill.
    pub const TEXT_ON_ACCENT: Tok = Tok::stone(hex(0x0e0e11), hex(0xebb600), hex(0x1f1c18));

    /// THE accent (v0.5.2: one accent, violet): primary action, selection,
    /// links, focus, "needs you". AA as text on every surface and as a fill
    /// under `TEXT_ON_ACCENT`.
    pub const ACCENT: Tok = Tok::stone(hex(0x9d8cff), hex(0x5d0000), hex(0xebb600));
    /// State: ok / active / done / synced. Small text and pill tints only.
    pub const OK: Tok = Tok::stone(hex(0x56c596), hex(0x0a360b), hex(0x7ccf7c));
    /// State: blocked / urgent / errors. Small text and pill tints only.
    pub const URGENT: Tok = Tok::stone(hex(0xe5884a), hex(0x5a1800), hex(0xff9a4a));

    /// Page titles: Classic = primary text, Quest = the dark brown heading ink.
    pub const HEADING: Tok = Tok::stone(hex(0xededf0), hex(0x481a08), hex(0xd6b610));

    /// Dimmed backdrop behind modal sheets (palette, AI sheet, help).
    pub const BACKDROP: Tok = Tok::new(alpha(BG.classic, 0.78), alpha(hex(0x090c08), 0.62));

    /// Matter rarity (v0.8.2), classic fantasy-game colours: the aura behind an Ongoing card
    /// (ui/aura.rs) and the rarity badge.
    /// Common: a cool, near-pure white (v0.8.3: not grey).
    pub const RARITY_COMMON: Tok = Tok::new(hex(0xf2f8ff), hex(0xffffff));
    pub const RARITY_RARE: Tok = Tok::new(hex(0x0070dd), hex(0x0070dd));
    pub const RARITY_EPIC: Tok = Tok::new(hex(0xa335ee), hex(0xa335ee));
    pub const RARITY_LEGENDARY: Tok = Tok::new(hex(0xff8000), hex(0xff8000));
    /// Legendary's warm hot core (some of its aura's lights).
    pub const RARITY_LEGENDARY_CORE: Tok = Tok::new(hex(0xffb347), hex(0xffb347));
}

/// Quest-only colours (v0.9.0, Hampus's spec A): the stone frame, the gold,
/// the red buttons, the parchment edge and the quest markers. Classic never
/// reads these.
#[allow(
    dead_code,
    reason = "the Quest kit: views adopt it (markers, windows, close X)"
)]
pub mod quest {
    use super::*;

    // v0.9.1: sampled from the reference (median over patches); the table
    // with coordinates is docs/quest-theme-colours.md. "derived" = not in the
    // reference, made from the sampled values.

    /// Parchment: centre (= `color::BG` in Quest), a deeper tone (top bar,
    /// sheets) and the torn rim.
    pub const PARCHMENT: Color = hex(0xd6a465);
    pub const PARCHMENT_DEEP: Color = hex(0xcea168);
    pub const PARCHMENT_EDGE: Color = hex(0x845542);
    /// The darker rim of the parchment vignette (used at low alpha).
    pub const VIGNETTE: Color = hex(0x895642);
    /// Body ink.
    pub const INK: Color = hex(0x2b2013);
    /// Headings: dark red-brown (v0.9.1 expanded brief), a red shift of the
    /// sampled heading brown #48310e (still >= 6:1 on the parchment).
    pub const HEADING: Color = hex(0x481a08);
    pub const HEADING_DEEP: Color = hex(0x3a2a0c);
    /// The stone / metal frame and its bevel; STONE_LIGHT is derived (the
    /// selected sidebar plate).
    pub const STONE: Color = hex(0x2e2923);
    pub const STONE_LIGHT: Color = hex(0x44403a);
    pub const BEVEL_LIGHT: Color = hex(0x767770);
    pub const BEVEL_DARK: Color = hex(0x090c08);
    /// The title banner: plate and title text.
    pub const BANNER: Color = hex(0x292829);
    pub const BANNER_TEXT: Color = hex(0xf1f0f0);
    /// Gold: button text, selected items.
    pub const GOLD: Color = hex(0xebb600);
    /// Brighter gold (the close X glyph); and a derived dark gold trim.
    pub const GOLD_TRIM: Color = hex(0xd6b610);
    pub const GOLD_TRIM_DARK: Color = hex(0x6a5200);
    /// Buttons: dark red, top to bottom; RED_LIGHT is the close X's red.
    pub const RED: Color = hex(0x5d0000);
    pub const RED_DEEP: Color = hex(0x520000);
    pub const RED_LIGHT: Color = hex(0x730000);
    /// Button frame: a black edge with a grey metal bevel.
    pub const BUTTON_EDGE: Color = hex(0x000000);
    pub const BUTTON_BEVEL: Color = hex(0x737173);
    /// The close X: red plate, gold glyph.
    pub const CLOSE: Color = hex(0x730000);
    pub const CLOSE_GLYPH: Color = hex(0xd6b610);
    /// Scrollbar: black track, grey stone thumb with a near-black edge.
    pub const SCROLL_TRACK: Color = hex(0x000000);
    pub const SCROLL_THUMB: Color = hex(0x525047);
    pub const SCROLL_EDGE: Color = hex(0x0d0d0b);
    /// Quest markers (not in the reference; spec A values): yellow, its
    /// outline, and the grey "working / waiting" variant.
    pub const MARKER: Color = hex(0xffd100);
    pub const MARKER_OUTLINE: Color = hex(0x1a1000);
    pub const MARKER_GREY: Color = hex(0x9d9d9d);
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
    /// The search field in the Ongoing header (v0.10.0).
    pub const FIND_W: f32 = 280.0;
    /// The keyboard focus ring around an Ongoing card (v0.10.0).
    pub const FOCUS_RING: f32 = 2.0;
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
/// Type sizes per look (v0.9.1): Classic 12 / 14 / 24 (unchanged), Quest
/// 14 / 16 / 26 (the serif faces need the room, and the look is read like a
/// page). A size reads the look when used, like a colour token.
pub mod size {
    use super::{Kind, kind};

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct SizeTok {
        pub classic: f32,
        pub quest: f32,
    }

    impl SizeTok {
        pub fn get(self) -> f32 {
            match kind() {
                Kind::Classic => self.classic,
                Kind::Quest => self.quest,
            }
        }
    }

    impl From<SizeTok> for iced::Pixels {
        fn from(s: SizeTok) -> iced::Pixels {
            iced::Pixels(s.get())
        }
    }

    impl From<SizeTok> for f32 {
        fn from(s: SizeTok) -> f32 {
            s.get()
        }
    }

    impl std::ops::Mul<f32> for SizeTok {
        type Output = f32;
        fn mul(self, o: f32) -> f32 {
            self.get() * o
        }
    }

    impl std::ops::Mul<SizeTok> for f32 {
        type Output = f32;
        fn mul(self, o: SizeTok) -> f32 {
            self * o.get()
        }
    }

    impl std::ops::Add<f32> for SizeTok {
        type Output = f32;
        fn add(self, o: f32) -> f32 {
            self.get() + o
        }
    }

    impl std::ops::Add<SizeTok> for f32 {
        type Output = f32;
        fn add(self, o: SizeTok) -> f32 {
            self + o.get()
        }
    }

    impl std::ops::Sub<f32> for SizeTok {
        type Output = f32;
        fn sub(self, o: f32) -> f32 {
            self.get() - o
        }
    }

    impl std::ops::Sub<SizeTok> for f32 {
        type Output = f32;
        fn sub(self, o: SizeTok) -> f32 {
            self - o.get()
        }
    }

    impl std::ops::Div<f32> for SizeTok {
        type Output = f32;
        fn div(self, o: f32) -> f32 {
            self.get() / o
        }
    }

    impl std::ops::Div<SizeTok> for f32 {
        type Output = f32;
        fn div(self, o: SizeTok) -> f32 {
            self / o.get()
        }
    }

    /// Labels, captions, metadata, timestamps, badges.
    pub const SMALL: SizeTok = SizeTok {
        classic: 12.0,
        quest: 14.0,
    };
    /// Body text, rows, card titles (titles are semibold).
    pub const BODY: SizeTok = SizeTok {
        classic: 14.0,
        quest: 16.0,
    };
    /// Page titles.
    pub const PAGE: SizeTok = SizeTok {
        classic: 24.0,
        quest: 26.0,
    };
    /// Muted and faint helper text: Classic as [`SMALL`], Quest a step up
    /// (helper lines sit on textured parchment).
    pub const HELPER: SizeTok = SizeTok {
        classic: 12.0,
        quest: 15.0,
    };
    /// Quest section labels (Cinzel).
    pub const LABEL_QUEST: f32 = 15.0;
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

/// The matter action bar's button hierarchy (v0.10.2): how far the flat
/// fills and rims move from their base colour. Calm: no gradient, no shadow;
/// depth is a lighter rim over the fill (the "inner highlight").
pub mod cta {
    /// Primary rim: the accent lifted towards white.
    pub const RIM: f32 = 0.38;
    /// Primary hover: fill lifted towards white.
    pub const HOVER: f32 = 0.14;
    /// Primary hover rim.
    pub const HOVER_RIM: f32 = 0.55;
    /// Primary pressed: fill sunk towards the background.
    pub const PRESSED: f32 = 0.22;
    /// Disabled primary: fill / rim opacity.
    pub const DISABLED: f32 = 0.28;
    /// Secondary rim: a border tinted this much with the accent.
    pub const SECONDARY_RIM: f32 = 0.45;
    /// Secondary hover / pressed fill: the surface tinted with the accent.
    pub const SECONDARY_HOVER: f32 = 0.12;
    pub const SECONDARY_PRESSED: f32 = 0.22;
    /// Disabled secondary text opacity (still legible, clearly not live).
    pub const DISABLED_TEXT: f32 = 0.6;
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
// Fonts (bundled, SIL Open Font License; see assets/fonts/OFL-*.txt and
// docs/THIRD-PARTY.md)
// ---------------------------------------------------------------------------

pub const FONT_FILES: [&[u8]; 11] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    // Quest (v0.9.0): Alegreya (body) and Cinzel (titles), both OFL.
    include_bytes!("../assets/fonts/Alegreya-Regular.ttf"),
    include_bytes!("../assets/fonts/Alegreya-Medium.ttf"),
    include_bytes!("../assets/fonts/Alegreya-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Alegreya-Bold.ttf"),
    include_bytes!("../assets/fonts/Cinzel-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Cinzel-Bold.ttf"),
];

const INTER: Font = Font::with_name("Inter");
const JETBRAINS: Font = Font::with_name("JetBrains Mono");
/// Quest body face (readable serif).
const ALEGREYA: Font = Font::with_name("Alegreya");
/// Quest title face (display serif): banners and page titles.
pub const CINZEL: Font = Font::with_name("Cinzel");

const fn weight(f: Font, w: font::Weight) -> Font {
    Font { weight: w, ..f }
}

/// The default face for text with no font of its own (the app's default
/// font): Classic Inter. Quest text picks its face through the tokens below.
pub const DEFAULT_FONT: Font = INTER;

/// UI text.
/// (Quest: Alegreya Medium, sturdier on the textured parchment.)
pub const SANS: FontTok = FontTok {
    classic: INTER,
    quest: weight(ALEGREYA, font::Weight::Medium),
};
pub const SANS_SEMIBOLD: FontTok = FontTok {
    classic: weight(INTER, font::Weight::Semibold),
    quest: weight(ALEGREYA, font::Weight::Semibold),
};
pub const SANS_BOLD: FontTok = FontTok {
    classic: weight(INTER, font::Weight::Bold),
    quest: weight(ALEGREYA, font::Weight::Bold),
};
/// Numbers, times, timestamps, counts, shortcuts (Quest: the body serif).
pub const MONO: FontTok = FontTok {
    classic: JETBRAINS,
    quest: weight(ALEGREYA, font::Weight::Medium),
};
pub const MONO_BOLD: FontTok = FontTok {
    classic: weight(JETBRAINS, font::Weight::Bold),
    quest: weight(ALEGREYA, font::Weight::Bold),
};
/// Page titles and banners: Classic Inter Bold, Quest Cinzel Bold.
pub const HEADING: FontTok = FontTok {
    classic: weight(INTER, font::Weight::Bold),
    quest: weight(CINZEL, font::Weight::Bold),
};

// ---------------------------------------------------------------------------
// iced theme + style functions
// ---------------------------------------------------------------------------

pub fn theme() -> Theme {
    Theme::custom(
        "Quest! Dark",
        iced::theme::Palette {
            background: color::BG.get(),
            text: color::TEXT.get(),
            primary: color::ACCENT.get(),
            success: color::OK.get(),
            warning: color::URGENT.get(),
            danger: color::URGENT.get(),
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
    Background::Color(color::BORDER.get())
}

// --- First run -------------------------------------------------------------------

/// The large logo tile on the first-run screen: solid accent.
pub fn logo_hero(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::ACCENT.get())),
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
        background: Some(Background::Color(color::BG.get())),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Sidebar: raised base with a hairline right edge (drawn by `divider_v`).
pub fn rail(_: &Theme) -> container::Style {
    if quest() {
        return quest_style::rail();
    }
    container::Style {
        background: Some(Background::Color(color::BG_RAISED.get())),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Top bar.
pub fn topbar(_: &Theme) -> container::Style {
    if quest() {
        return quest_style::topbar();
    }
    container::Style {
        background: Some(Background::Color(alpha(color::BG_RAISED.get(), 0.6))),
        ..Default::default()
    }
}

/// 1 px divider line (horizontal or vertical).
pub fn divider(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BORDER.get())),
        ..Default::default()
    }
}

/// The logo mark: a small solid accent tile.
pub fn logo_mark(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::ACCENT.get())),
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
        if quest() {
            return quest_style::nav_item(selected, status);
        }
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, text) = if selected {
            (alpha(color::SURFACE_ACTIVE.get(), 0.9), color::TEXT.get())
        } else if hovered {
            (color::SURFACE_HOVER.get(), color::TEXT.get())
        } else {
            (Color::TRANSPARENT, color::TEXT_MUTED.get())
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
    if quest() {
        return quest_style::search_trigger(status);
    }
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(if hovered {
            color::SURFACE_HOVER.get()
        } else {
            alpha(color::SURFACE.get(), 0.8)
        })),
        text_color: color::TEXT_MUTED.get(),
        border: border(
            if hovered {
                color::BORDER_HOVER.get()
            } else {
                color::BORDER.get()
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
        background: Some(Background::Color(color::SURFACE.get())),
        border: none(radius::LG - layout::EDGE),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Card: surface + hairline border.
pub fn card(_: &Theme) -> container::Style {
    if quest() {
        return quest_style::card();
    }
    container::Style {
        background: Some(Background::Color(color::SURFACE.get())),
        border: border(color::BORDER.get(), radius::LG),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Hero card (AI brief): a flat, slightly raised surface, hairline edge.
pub fn card_accent(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2.get())),
        border: border(color::BORDER.get(), radius::LG),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Inset panel inside a card (AI insight, reading pane).
pub fn inset(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2.get())),
        border: border(color::BORDER.get(), radius::MD),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Skeleton placeholder bar (loading state; no spinner).
pub fn skeleton(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2.get())),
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
        background: Some(Background::Color(color::SURFACE_2.get())),
        border: border(color::BORDER.get(), radius::SM),
        shadow: Shadow::default(),
        text_color: Some(color::ACCENT.get()),
        ..Default::default()
    }
}

/// Keyboard key cap ("⌘", "K", "g").
pub fn kbd(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2.get())),
        border: border(color::BORDER_HOVER.get(), radius::SM),
        text_color: Some(color::TEXT_MUTED.get()),
        ..Default::default()
    }
}

// --- Buttons ------------------------------------------------------------------

/// The primary call to action (flat magenta fill).
pub fn button_primary(_: &Theme, status: button::Status) -> button::Style {
    if quest() {
        return quest_style::button_primary(status);
    }
    // Flat fill; hover/press only shift the fill a little (no glow, no
    // white outline).
    let bg = match status {
        button::Status::Active => color::ACCENT.get(),
        button::Status::Hovered => mix(color::ACCENT.get(), color::TEXT.get(), 0.12),
        button::Status::Pressed => mix(color::ACCENT.get(), color::BG.get(), 0.15),
        button::Status::Disabled => alpha(color::ACCENT.get(), 0.35),
    };
    let edge = bg;
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: color::TEXT_ON_ACCENT.get(),
        border: Border {
            color: edge,
            width: stroke::HAIRLINE,
            radius: radius::MD.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// The matter's primary action (v0.10.2: "Do it for me", or Act when there
/// is no offer, "Open" while it works): a rich accent fill, dark crisp text
/// and a lighter rim for depth; hover brightens, press sinks. Flat (calm).
/// Quest: the red plate.
pub fn button_cta(_: &Theme, status: button::Status) -> button::Style {
    if quest() {
        return quest_style::button_primary(status);
    }
    let a = color::ACCENT.get();
    let white = Color::WHITE;
    let (bg, rim, text) = match status {
        button::Status::Active => (a, mix(a, white, cta::RIM), color::TEXT_ON_ACCENT.get()),
        button::Status::Hovered => (
            mix(a, white, cta::HOVER),
            mix(a, white, cta::HOVER_RIM),
            color::TEXT_ON_ACCENT.get(),
        ),
        button::Status::Pressed => (
            mix(a, color::BG.get(), cta::PRESSED),
            mix(a, color::BG.get(), cta::PRESSED * 0.5),
            color::TEXT_ON_ACCENT.get(),
        ),
        button::Status::Disabled => (
            alpha(a, cta::DISABLED),
            alpha(a, cta::DISABLED),
            alpha(color::TEXT.get(), 0.45),
        ),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: border(rim, radius::MD),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// The matter's secondary action (v0.10.2: Act next to "Do it for me"): a
/// raised surface with an accent-tinted rim and full-strength text, so it
/// reads as live, never as disabled; hover tints it with the accent. Quest:
/// the parchment plate.
pub fn button_secondary(_: &Theme, status: button::Status) -> button::Style {
    if quest() {
        return quest_style::button_ghost(status);
    }
    let a = color::ACCENT.get();
    let base = color::SURFACE_2.get();
    let rim = mix(color::BORDER_HOVER.get(), a, cta::SECONDARY_RIM);
    let (bg, edge, text) = match status {
        button::Status::Active => (base, rim, color::TEXT.get()),
        button::Status::Hovered => (mix(base, a, cta::SECONDARY_HOVER), a, color::TEXT.get()),
        button::Status::Pressed => (mix(base, a, cta::SECONDARY_PRESSED), a, color::TEXT.get()),
        // Disabled: no fill, a plain dim line, dimmed text (unlike the live rim).
        button::Status::Disabled => (
            Color::TRANSPARENT,
            color::BORDER.get(),
            alpha(color::TEXT_FAINT.get(), cta::DISABLED_TEXT),
        ),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: border(edge, radius::MD),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Secondary button: outlined; hover = border/colour change only.
pub fn button_ghost(_: &Theme, status: button::Status) -> button::Style {
    if quest() {
        return quest_style::button_ghost(status);
    }
    let (bg, edge, text) = match status {
        button::Status::Active => (
            color::SURFACE_2.get(),
            color::BORDER_HOVER.get(),
            color::TEXT.get(),
        ),
        button::Status::Hovered => (
            color::SURFACE_HOVER.get(),
            color::ACCENT.get(),
            color::TEXT.get(),
        ),
        button::Status::Pressed => (
            color::SURFACE_ACTIVE.get(),
            color::ACCENT.get(),
            color::TEXT.get(),
        ),
        button::Status::Disabled => (
            color::SURFACE.get(),
            color::BORDER.get(),
            color::TEXT_FAINT.get(),
        ),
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
    move |_| {
        if quest() {
            return quest_style::checkbox(done);
        }
        checkbox_classic(done)
    }
}

fn checkbox_classic(done: bool) -> container::Style {
    container::Style {
        background: done.then_some(Background::Color(color::ACCENT.get())),
        border: Border {
            color: if done {
                color::ACCENT.get()
            } else {
                color::BORDER_HOVER.get()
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
            color::ACCENT.get(),
            if hovered { 0.18 } else { tone::FILL },
        ))),
        text_color: color::ACCENT.get(),
        border: border(alpha(color::ACCENT.get(), tone::EDGE), radius::MD),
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
            color::ACCENT.get()
        } else {
            color::TEXT_MUTED.get()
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
                color::SURFACE_ACTIVE.get(),
                color::BORDER_HOVER.get(),
                Shadow::default(),
            )
        } else if hovered {
            (
                color::SURFACE_HOVER.get(),
                color::BORDER.get(),
                Shadow::default(),
            )
        } else {
            (Color::TRANSPARENT, Color::TRANSPARENT, Shadow::default())
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: color::TEXT.get(),
            border: border(edge, radius::MD),
            shadow,
            snap: true,
        }
    }
}

/// Segmented filter / tab chip / source chip; selected = raised, no colour.
pub fn chip(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        if quest() {
            return quest_style::chip(selected, status);
        }
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, edge, text, shadow) = if selected {
            (
                color::SURFACE_ACTIVE.get(),
                color::BORDER_HOVER.get(),
                color::TEXT.get(),
                Shadow::default(),
            )
        } else if hovered {
            (
                color::SURFACE_HOVER.get(),
                color::BORDER_HOVER.get(),
                color::TEXT.get(),
                Shadow::default(),
            )
        } else {
            (
                color::SURFACE_2.get(),
                color::BORDER.get(),
                color::TEXT_MUTED.get(),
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

/// A selectable option card (Settings > Appearance): the chosen one has an
/// accent edge; hover = a lighter edge only.
pub fn choice(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let edge = if selected {
            color::ACCENT.get()
        } else if hovered {
            color::BORDER_HOVER.get()
        } else {
            color::BORDER.get()
        };
        button::Style {
            background: Some(Background::Color(color::SURFACE.get())),
            text_color: color::TEXT.get(),
            border: Border {
                color: edge,
                width: if selected {
                    stroke::CONTROL
                } else {
                    stroke::HAIRLINE
                },
                radius: radius::LG.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

// --- Overlays -----------------------------------------------------------------

/// Dimmed full-window backdrop behind a modal.
pub fn backdrop(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::BACKDROP.get())),
        ..Default::default()
    }
}

// --- Calendar -------------------------------------------------------------------

// --- Fields -----------------------------------------------------------------------

fn field_border(focused: bool, hovered: bool) -> (Border, Color) {
    let edge = if focused {
        color::ACCENT.get()
    } else if hovered {
        color::BORDER_HOVER.get()
    } else {
        color::BORDER.get()
    };
    (border(edge, radius::MD), alpha(color::ACCENT.get(), 0.45))
}

/// The palette's search field: borderless, sits inside the glass sheet.
pub fn input_bare(
    _: &Theme,
    _: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    iced::widget::text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: none(radius::MD),
        icon: color::TEXT_MUTED.get(),
        placeholder: color::TEXT_FAINT.get(),
        value: color::TEXT.get(),
        selection: alpha(color::ACCENT.get(), 0.45),
    }
}

/// Single-line form fields (Settings > Behavior): the editor's look.
pub fn field(
    _: &Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    if quest() {
        return quest_style::field(status);
    }
    use iced::widget::text_input::Status as S;
    let (b, selection) = field_border(
        matches!(status, S::Focused { .. }),
        matches!(status, S::Hovered | S::Focused { is_hovered: true }),
    );
    iced::widget::text_input::Style {
        background: Background::Color(color::BG.get()),
        border: b,
        icon: color::TEXT_MUTED.get(),
        placeholder: color::TEXT_FAINT.get(),
        value: color::TEXT.get(),
        selection,
    }
}

/// Multi-line editors (reply draft, AI extra context). Focus = cyan edge.
pub fn editor(
    _: &Theme,
    status: iced::widget::text_editor::Status,
) -> iced::widget::text_editor::Style {
    if quest() {
        return quest_style::editor(status);
    }
    use iced::widget::text_editor::Status as S;
    let (b, selection) = field_border(
        matches!(status, S::Focused { .. }),
        matches!(status, S::Hovered | S::Focused { is_hovered: true }),
    );
    iced::widget::text_editor::Style {
        background: Background::Color(color::BG.get()),
        border: b,
        placeholder: color::TEXT_FAINT.get(),
        value: color::TEXT.get(),
        selection,
    }
}

/// Scrollbars: thin, quiet, violet when dragged.
pub fn scrollbar(
    _: &Theme,
    status: iced::widget::scrollable::Status,
) -> iced::widget::scrollable::Style {
    if quest() {
        return quest_style::scrollbar(status);
    }
    use iced::widget::scrollable::{AutoScroll, Rail, Scroller, Status, Style};
    let active = matches!(status, Status::Dragged { .. } | Status::Hovered { .. });
    let rail = Rail {
        background: None,
        border: none(radius::ROUND),
        scroller: Scroller {
            background: Background::Color(if active {
                alpha(color::ACCENT.get(), 0.6)
            } else {
                alpha(color::BORDER_HOVER.get(), 0.6)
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
            background: Background::Color(color::SURFACE_2.get()),
            border: border(color::BORDER.get(), radius::ROUND),
            shadow: Shadow::default(),
            icon: color::TEXT_MUTED.get(),
        },
    }
}

// --- Domain colours -----------------------------------------------------------------

/// Accent colour for an AI priority.
pub fn priority_color(p: daily_core::Priority) -> Color {
    match p {
        daily_core::Priority::Urgent => color::URGENT.get(),
        daily_core::Priority::High => color::ACCENT.get(),
        daily_core::Priority::Normal => color::TEXT_MUTED.get(),
        daily_core::Priority::Low => color::TEXT_MUTED.get(),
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
    pub const GLASS: Tok = color::BG_RAISED;
    /// Inner field of the palette input.
    pub const FIELD: Tok = color::BG;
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
    Background::Color(color::BORDER_HOVER.get())
}

/// Outer shell that paints a flat 1 px edge: wrap the panel in a container
/// with this style and `padding(overlay::EDGE_W)`. No glow (v0.5.1).
pub fn gradient_edge(r: f32, _active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(edge_gradient_a(overlay::EDGE_ALPHA)),
        border: Border {
            color: alpha(color::BORDER.get(), 0.0),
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
        background: Some(Background::Color(overlay::GLASS.get())),
        border: Border {
            color: alpha(color::BORDER.get(), 0.0),
            width: 0.0,
            radius: (r - overlay::EDGE_W).max(0.0).into(),
        },
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// The palette's search field: focused, so it carries the focus ring (a
/// thin accent hairline; the one accent besides the selected nav item).
pub fn input_focus(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(overlay::FIELD.get())),
        border: border(alpha(color::ACCENT.get(), 0.6), radius::MD),
        shadow: Shadow::default(),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Small-caps section label colour block (no background).
pub fn section_rule(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::BORDER.get(), 0.6))),
        ..Default::default()
    }
}

/// The AI result panel: inset, with a magenta hairline while streaming (active).
pub fn result_panel(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(alpha(color::BG.get(), 0.65))),
        border: border(
            if active {
                alpha(color::ACCENT.get(), tone::EDGE_LIVE)
            } else {
                color::BORDER.get()
            },
            radius::MD,
        ),
        shadow: Shadow::default(),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// One proposed action card in the AI sheet.
pub fn action_card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE.get())),
        border: border(color::BORDER.get(), radius::MD),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// An action that must not be approved ("Already replied"): dimmed.
pub fn action_card_dim(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::SURFACE.get(), 0.5))),
        border: border(alpha(color::BORDER.get(), 0.5), radius::MD),
        text_color: Some(color::TEXT_FAINT.get()),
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
            text_color: color::TEXT_ON_ACCENT.get(),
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
        background: Some(Background::Color(alpha(color::ACCENT.get(), 0.06))),
        border: Border {
            color: alpha(color::ACCENT.get(), 0.4),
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
            color::SURFACE_HOVER.get()
        } else {
            alpha(color::SURFACE.get(), 0.6)
        })),
        text_color: color::TEXT.get(),
        border: border(
            if hovered {
                color::BORDER_HOVER.get()
            } else {
                color::BORDER.get()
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
        background: Some(Background::Color(color::SURFACE.get())),
        border: border(
            alpha(c, if live { tone::EDGE_LIVE } else { tone::EDGE }),
            radius::LG,
        ),
        shadow: Shadow::default(),
        text_color: Some(color::TEXT.get()),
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
        background: Some(Background::Color(alpha(color::ACCENT.get(), 0.18 * a))),
        border: border(Color::TRANSPARENT, radius::ROUND),
        ..Default::default()
    }
}

/// The agent "working" track and its travelling segment.
pub fn agent_track(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::ACCENT.get(), 0.18))),
        border: border(Color::TRANSPARENT, radius::ROUND),
        ..Default::default()
    }
}

/// Progress / working fill: one flat, calm accent (no neon sweep).
pub fn agent_segment(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::ACCENT.get())),
        border: border(Color::TRANSPARENT, radius::ROUND),
        ..Default::default()
    }
}

/// Inset preview of exactly what an action will do.
pub fn preview(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::BG.get(), 0.7))),
        border: border(color::BORDER.get(), radius::MD),
        text_color: Some(color::TEXT.get()),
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
            text_color: color::TEXT.get(),
            border: border(alpha(c, tone::EDGE), radius::MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A small tooltip bubble.
pub fn tooltip(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::SURFACE_2.get())),
        border: border(color::BORDER.get(), radius::SM),
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// Unseen-count badge on the activity pill.
pub fn activity_badge(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::ACCENT.get())),
        border: none(radius::ROUND),
        text_color: Some(color::TEXT_ON_ACCENT.get()),
        ..Default::default()
    }
}

/// Keyboard focus ring around a list row: a thin accent hairline, no fill.
pub fn focus_ring(_: &Theme) -> container::Style {
    container::Style {
        border: border(alpha(color::ACCENT.get(), 0.6), radius::MD),
        ..Default::default()
    }
}

/// The keyboard focus ring around an Ongoing card (v0.10.0): a 2 px accent
/// edge drawn over the card, no fill and no glow. Quest: gold (the card is
/// a window in a dark frame, where the red accent does not read), with the
/// Quest corner.
pub fn focus_card(_: &Theme) -> container::Style {
    let (c, r) = if quest() {
        (quest::GOLD, quest_style::R)
    } else {
        (color::ACCENT.get(), radius::LG)
    };
    container::Style {
        border: Border {
            color: c,
            width: layout::FOCUS_RING,
            radius: r.into(),
        },
        ..Default::default()
    }
}

/// A home filter chip tinted with a colour (the rarity chips, v0.10.0): the
/// name in the colour; selected = a low tint of it and an edge in it.
/// Untinted chips use [`chip`]. Quest: a stone plate like the rarity badge,
/// gold-edged when selected.
pub fn tint_chip(c: Color, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        if quest() {
            return quest_style::tint_chip(c, selected, hovered);
        }
        let (bg, edge) = if selected {
            (alpha(c, 0.18), c)
        } else if hovered {
            (alpha(c, 0.08), alpha(c, 0.7))
        } else {
            (color::SURFACE_2.get(), alpha(c, 0.4))
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: c,
            border: border(edge, radius::MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The colour of a matter's rarity (aura and badge).
pub fn rarity_color(r: daily_core::matters::Rarity) -> Color {
    use daily_core::matters::Rarity as R;
    match r {
        R::Common => color::RARITY_COMMON.get(),
        R::Rare => color::RARITY_RARE.get(),
        R::Epic => color::RARITY_EPIC.get(),
        R::Legendary => color::RARITY_LEGENDARY.get(),
    }
}

/// The rarity name on a matter's badge (v0.8.3).
pub fn rarity_label(r: daily_core::matters::Rarity) -> &'static str {
    use daily_core::matters::Rarity as R;
    match r {
        R::Common => "Common",
        R::Rare => "Rare",
        R::Epic => "Epic",
        R::Legendary => "Legendary",
    }
}

/// The rarity badge (v0.8.3): the name in the rarity colour on a low-alpha
/// tint of it, with a 1px border in the colour.
pub fn rarity_badge(r: daily_core::matters::Rarity) -> impl Fn(&Theme) -> container::Style {
    let c = rarity_color(r);
    move |_| {
        if quest() {
            return quest_style::rarity_badge(c);
        }
        rarity_badge_classic(c)
    }
}

fn rarity_badge_classic(c: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(c, 0.12))),
        border: Border {
            color: alpha(c, 0.85),
            width: stroke::HAIRLINE,
            radius: radius::SM.into(),
        },
        text_color: Some(c),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {

    /// v0.8.3: rarity colours (common a cool white, not grey) and the
    /// badge: label per rarity, text and border in the colour, a low tint.
    #[test]
    fn rarity_colours_and_badge() {
        use daily_core::matters::Rarity as R;
        assert_eq!(rarity_color(R::Rare), hex(0x0070dd));
        assert_eq!(rarity_color(R::Epic), hex(0xa335ee));
        assert_eq!(rarity_color(R::Legendary), hex(0xff8000));
        let w = rarity_color(R::Common);
        assert!(
            w.r > 0.9 && w.g > 0.9 && w.b >= w.r && w.b > 0.97,
            "white, not grey"
        );
        let labels = [R::Common, R::Rare, R::Epic, R::Legendary].map(rarity_label);
        assert_eq!(labels, ["Common", "Rare", "Epic", "Legendary"]);
        assert_eq!(rarity_label(R::default()), "Common");
        for r in [R::Common, R::Rare, R::Epic, R::Legendary] {
            let s = rarity_badge(r)(&Theme::Dark);
            let c = rarity_color(r);
            assert_eq!(s.text_color, Some(c));
            assert_eq!(s.border.width, stroke::HAIRLINE);
            let rgb = |x: Color| (x.r, x.g, x.b);
            assert_eq!(rgb(s.border.color), rgb(c));
            match s.background {
                Some(Background::Color(b)) => {
                    assert_eq!(rgb(b), rgb(c));
                    assert!(b.a <= 0.2);
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(s.shadow, Shadow::default());
        }
        // Quest: the name on a dark stone plate (white reads on parchment).
        set_kind(Kind::Quest);
        let s = rarity_badge(R::Common)(&Theme::Dark);
        let white = rarity_color(R::Common);
        set_kind(Kind::Classic);
        assert_eq!(s.background, Some(Background::Color(quest::STONE)));
        assert_eq!(s.text_color, Some(white));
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

    /// Accent buttons read on every surface, on stone too (gold fill there).
    #[test]
    fn text_on_accent_reads_in_every_look() {
        for (fill, ink) in [
            (color::ACCENT.classic, color::TEXT_ON_ACCENT.classic),
            (color::ACCENT.quest, color::TEXT_ON_ACCENT.quest),
            (color::ACCENT.stone, color::TEXT_ON_ACCENT.stone),
        ] {
            assert!(contrast(fill, ink) >= 4.5, "{}", contrast(fill, ink));
        }
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn body_text_meets_wcag_aa_on_all_surfaces() {
        // Both looks (v0.9.0): Classic, then Quest on parchment.
        for k in [Kind::Classic, Kind::Quest] {
            set_kind(k);
            aa_on_all_surfaces();
        }
        set_kind(Kind::Classic);
    }

    /// Quest's stone frame (sidebar) and its gold.
    #[test]
    fn quest_stone_text_meets_wcag_aa() {
        set_kind(Kind::Quest);
        on_stone(|| {
            for fg in [
                color::TEXT.get(),
                color::TEXT_MUTED.get(),
                color::TEXT_FAINT.get(),
            ] {
                for bg in [quest::STONE, quest::STONE_LIGHT, color::SURFACE_HOVER.get()] {
                    assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}");
                }
            }
        });
        assert!(contrast(quest::GOLD, quest::STONE_LIGHT) >= 4.5);
        assert!(contrast(quest::GOLD, quest::RED) >= 4.5);
        assert!(contrast(quest::HEADING, quest::PARCHMENT) >= 4.5);
        set_kind(Kind::Classic);
    }

    fn aa_on_all_surfaces() {
        for bg in [
            color::BG.get(),
            color::BG_RAISED.get(),
            color::SURFACE.get(),
            color::SURFACE_2.get(),
            color::SURFACE_HOVER.get(),
            color::SURFACE_ACTIVE.get(),
        ] {
            for fg in [
                color::TEXT.get(),
                color::TEXT_MUTED.get(),
                color::TEXT_FAINT.get(),
                color::ACCENT.get(),
                color::ACCENT.get(),
                color::URGENT.get(),
                color::ACCENT.get(),
                color::OK.get(),
            ] {
                assert!(
                    contrast(fg, bg) >= 4.5,
                    "contrast {fg:?} on {bg:?} = {}",
                    contrast(fg, bg)
                );
            }
        }
        assert!(contrast(color::TEXT_ON_ACCENT.get(), color::ACCENT.get()) >= 4.5);
    }

    #[test]
    fn palette_matches_brief() {
        assert_eq!(color::BG.get(), hex(0x0e0e11));
        assert_eq!(color::SURFACE.get(), hex(0x18181c));
        assert_eq!(color::ACCENT.get(), hex(0x9d8cff));
        assert_eq!(color::TEXT.get(), hex(0xededf0));
    }

    /// v0.5.2: the base is neutral grey (no hue cast) and hover is a small
    /// lightness step, not a colour jump.
    #[test]
    fn surfaces_are_neutral_and_hover_is_subtle() {
        for c in [
            color::BG.get(),
            color::BG_RAISED.get(),
            color::SURFACE.get(),
            color::SURFACE_2.get(),
            color::SURFACE_HOVER.get(),
            color::SURFACE_ACTIVE.get(),
            color::BORDER.get(),
            color::BORDER_HOVER.get(),
        ] {
            let spread = c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
            assert!(spread <= 0.04, "{c:?} is not neutral");
        }
        let step = lum(color::SURFACE_HOVER.get()) - lum(color::SURFACE_2.get());
        assert!(step > 0.0 && step < 0.01, "hover step {step}");
    }

    #[test]
    fn accents_stay_restrained() {
        const { assert!(tone::EDGE < tone::EDGE_LIVE && tone::EDGE_LIVE < 0.5) };
        const { assert!(tone::FILL <= 0.12) };
        // State styles draw no shadow.
        let t = theme();
        assert_eq!(pill(color::URGENT.get())(&t).shadow, Shadow::default());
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
            Box::new(button_pill(color::OK.get())),
            Box::new(thread_stub),
            Box::new(activity_pill(color::ACCENT.get())),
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
        for k in [Kind::Classic, Kind::Quest] {
            set_kind(k);
            assert!(size::SMALL.get() < size::BODY.get() && size::BODY.get() < size::PAGE.get());
        }
        set_kind(Kind::Classic);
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
