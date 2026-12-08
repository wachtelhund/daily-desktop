//! Small text helpers shared by ingest and rendering.

use std::borrow::Cow;

/// How many decoding passes [`decode_entities`] makes at most: enough for double-encoded text
/// (`&amp;lt;` → `&lt;` → `<`), bounded so a hostile string cannot loop.
const MAX_PASSES: usize = 3;

/// Decode HTML character references in plain text: `&lt; &gt; &amp; &quot; &apos; &nbsp;`, a few
/// typographic names, and numeric `&#39;` / `&#x27;`. Double-encoded text is decoded too.
/// `&nbsp;` becomes a plain space. Unknown or malformed references are kept as written.
pub fn decode_entities(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut cur = decode_once(s);
    for _ in 1..MAX_PASSES {
        if !cur.contains('&') {
            break;
        }
        let next = decode_once(&cur);
        if next == cur {
            break;
        }
        cur = next;
    }
    if cur == s {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(cur)
    }
}

fn decode_once(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // A reference is short: `&` + at most 10 chars + `;`.
        let semi = rest
            .char_indices()
            .take(12)
            .find(|&(_, c)| c == ';')
            .map(|(j, _)| j);
        if let Some(j) = semi
            && let Some(c) = reference(&rest[1..j])
        {
            out.push(c);
            rest = &rest[j + 1..];
            continue;
        }
        out.push('&');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

fn reference(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let n = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        let c = char::from_u32(n)?;
        // No NULs or control characters other than line breaks and tabs.
        return (!c.is_control() || matches!(c, '\n' | '\t')).then_some(if c == '\u{a0}' {
            ' '
        } else {
            c
        });
    }
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "euro" => '€',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::decode_entities as d;

    #[test]
    fn decodes_common_references() {
        assert_eq!(d("a &lt;b&gt; &amp; &quot;c&quot;"), "a <b> & \"c\"");
        assert_eq!(d("it&#39;s &#x27;x&#x27; &apos;y&apos;"), "it's 'x' 'y'");
        assert_eq!(d("one&nbsp;two&#160;three"), "one two three");
        assert_eq!(d("Q&amp;A &ndash; notes&hellip;"), "Q&A – notes…");
    }

    #[test]
    fn decodes_double_encoding() {
        assert_eq!(d("&amp;lt;div&amp;gt;"), "<div>");
        assert_eq!(d("Tom &amp;amp; Jerry"), "Tom & Jerry");
        assert_eq!(d("&amp;#39;quoted&amp;#39;"), "'quoted'");
    }

    #[test]
    fn leaves_plain_and_malformed_text_alone() {
        assert!(matches!(d("no refs here"), std::borrow::Cow::Borrowed(_)));
        assert_eq!(d("AT&T and R&D"), "AT&T and R&D");
        assert_eq!(
            d("&unknown; &lt &#xZZ; &#0; &"),
            "&unknown; &lt &#xZZ; &#0; &"
        );
        assert_eq!(d("5 & 6 &amp"), "5 & 6 &amp");
        assert_eq!(d("ä&amp;ö"), "ä&ö"); // english-check: allow (non-ASCII boundaries)
        assert_eq!(d("&amp;amp;amp;amp;lt;"), "&amp;lt;"); // three passes at most
    }
}
