//! Text helpers shared by every crate and view.
//!
//! [`decode_entities`] turns HTML character references that leak from mail
//! snippets, subjects, calendar titles or GitHub titles (`&lt;`, `&#39;`,
//! `&amp;lt;` …) into plain text. Views call it defensively at render/derive
//! time; it borrows when there is nothing to decode, so clean text costs no
//! allocation.

use std::borrow::Cow;

/// Rounds of decoding for double-encoded input (`&amp;lt;` -> `&lt;` -> `<`).
const MAX_ROUNDS: usize = 3;

/// Decode HTML entities (named, decimal and hex numeric), including
/// double-encoded ones. Unknown or malformed references are left as is.
/// `&nbsp;` becomes a plain space.
pub fn decode_entities(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut cur: Cow<'_, str> = Cow::Borrowed(s);
    for _ in 0..MAX_ROUNDS {
        match decode_once(&cur) {
            Some(next) => cur = Cow::Owned(next),
            None => break,
        }
        if !cur.contains('&') {
            break;
        }
    }
    cur
}

/// One pass; `None` if nothing changed.
fn decode_once(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        // An entity is short: look for ';' within 12 bytes.
        let semi = tail
            .char_indices()
            .take(12)
            .find(|&(_, c)| c == ';')
            .map(|(i, _)| i);
        match semi.and_then(|i| lookup(&tail[1..i]).map(|c| (i, c))) {
            Some((i, c)) => {
                out.push(c);
                rest = &tail[i + 1..];
                changed = true;
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    changed.then_some(out)
}

fn lookup(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse::<u32>().ok()?,
        };
        return match char::from_u32(code)? {
            '\u{a0}' => Some(' '),
            c => Some(c),
        };
    }
    Some(match name {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "middot" => '·',
        "bull" => '•',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "euro" => '€',
        "deg" => '°',
        "times" => '×',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_and_numeric() {
        assert_eq!(
            decode_entities("a &lt;b&gt; &amp; &quot;c&quot; &nbsp;d"),
            "a <b> & \"c\"  d"
        );
        assert_eq!(decode_entities("it&#39;s"), "it's");
        assert_eq!(decode_entities("it&#x27;s &#X27;"), "it's '");
        assert_eq!(decode_entities("&#160;x"), " x");
        assert_eq!(decode_entities("Q1 &ndash; Q2&hellip;"), "Q1 – Q2…");
    }

    #[test]
    fn double_encoded() {
        assert_eq!(decode_entities("&amp;lt;div&amp;gt;"), "<div>");
        assert_eq!(decode_entities("Tom &amp;amp; Jerry"), "Tom & Jerry");
        assert_eq!(decode_entities("&amp;#39;"), "'");
    }

    #[test]
    fn leaves_plain_and_malformed_text() {
        assert!(matches!(decode_entities("plain"), Cow::Borrowed("plain")));
        assert_eq!(decode_entities("R&D & co"), "R&D & co");
        assert_eq!(
            decode_entities("&unknown; &#zz; &#99999999;"),
            "&unknown; &#zz; &#99999999;"
        );
        assert_eq!(decode_entities("trailing &"), "trailing &");
        assert_eq!(decode_entities("&lt"), "&lt");
        assert_eq!(decode_entities("café &amp; ok"), "café & ok");
        assert_eq!(decode_entities("5 & 6 &amp"), "5 & 6 &amp");
        assert_eq!(decode_entities("&apos;x&apos; &rsquo;"), "'x' \u{2019}");
    }

    #[test]
    fn rounds_are_bounded() {
        // Five layers of encoding: three rounds peel three, the rest stays visible.
        assert_eq!(decode_entities("&amp;amp;amp;amp;lt;"), "&amp;lt;");
        assert_eq!(decode_entities("&amp;#39;quoted&amp;#39;"), "'quoted'");
    }
}
