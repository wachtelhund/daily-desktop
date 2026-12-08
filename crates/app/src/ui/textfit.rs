//! Single-line ellipsis for iced 0.14 (which has none): cut a string to the
//! number of characters that fit a pixel width at a font size, ending in "…".
//! The estimate is deliberately conservative (wide average glyph), and callers
//! also clip the column, so text can never overlap its neighbour.

use std::borrow::Cow;

/// Average advance of a glyph, as a fraction of the font size. Inter UI text
/// averages ~0.5 em; JetBrains Mono is exactly 0.6 em.
pub const SANS_EM: f32 = 0.56;
pub const MONO_EM: f32 = 0.6;

/// HTML entities decoded (data may arrive raw), then [`fit`].
pub fn fit_decoded(s: &str, width: f32, size: f32, em: f32) -> Cow<'_, str> {
    match daily_core::text::decode_entities(s) {
        Cow::Borrowed(b) => fit(b, width, size, em),
        Cow::Owned(o) => Cow::Owned(fit(&o, width, size, em).into_owned()),
    }
}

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

/// [`fit`] for an owned mono string (repo#number lines).
pub fn fit_owned(s: String, width: f32, size: f32) -> String {
    match fit(&s, width, size, MONO_EM) {
        Cow::Borrowed(_) => s,
        Cow::Owned(o) => o,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_untouched() {
        assert!(matches!(
            fit("Short", 400.0, 15.0, SANS_EM),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn long_text_ends_in_ellipsis_within_budget() {
        let s = "A very long pull request title that never ends and keeps going on";
        let f = fit(s, 150.0, 15.0, SANS_EM);
        assert!(f.ends_with('…'));
        assert!(f.chars().count() as f32 * 15.0 * SANS_EM <= 150.0 + 15.0 * SANS_EM);
    }

    #[test]
    fn entities_are_decoded_before_fitting() {
        assert_eq!(
            fit_decoded("Fix &lt;Row&gt; &amp; it&#39;s", 400.0, 15.0, SANS_EM),
            "Fix <Row> & it's"
        );
    }

    #[test]
    fn char_safe_and_never_empty() {
        // 30 px / (15 px * 0.6) = 3 glyphs: two letters and the ellipsis.
        assert_eq!(fit("éééééé", 30.0, 15.0, MONO_EM), "éé…");
        assert!(!fit("anything", 0.0, 15.0, SANS_EM).is_empty());
    }
}
