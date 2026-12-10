//! Single-line ellipsis for iced 0.14 (which has none): cut a string to the
//! number of characters that fit a pixel width at a font size, ending in "…".
//! The estimate is deliberately conservative (wide average glyph), and callers
//! also clip the column, so text can never overlap its neighbour.

use std::borrow::Cow;

pub const MONO_EM: f32 = 0.6;
/// A conservative average glyph width of the UI fonts (Inter, the Quest serif).
pub const SANS_EM: f32 = 0.5;

/// `s` shortened with "…" so it fits `width` px at `size` px (`em` per glyph).
pub fn fit(s: &str, width: f32, size: f32, em: f32) -> Cow<'_, str> {
    let max = (width / (size * em)).floor().max(1.0) as usize;
    if s.chars().count() <= max {
        return Cow::Borrowed(s);
    }
    let keep = max.saturating_sub(1);
    let cut = s.char_indices().nth(keep).map_or(s.len(), |(i, _)| i);
    Cow::Owned(format!("{}…", s[..cut].trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_untouched() {
        assert!(matches!(
            fit("Short", 400.0, 15.0, MONO_EM),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn long_text_ends_in_ellipsis_within_budget() {
        let s = "A very long pull request title that never ends and keeps going on";
        let f = fit(s, 150.0, 15.0, MONO_EM);
        assert!(f.ends_with('…'));
        assert!(f.chars().count() as f32 * 15.0 * MONO_EM <= 150.0 + 15.0 * MONO_EM);
    }

    #[test]
    fn char_safe_and_never_empty() {
        // 30 px / (15 px * 0.6) = 3 glyphs: two letters and the ellipsis.
        assert_eq!(fit("éééééé", 30.0, 15.0, MONO_EM), "éé…");
        assert!(!fit("anything", 0.0, 15.0, MONO_EM).is_empty());
    }
}
