//! Plain-text mail bodies -> readable blocks. Pure; no iced types.
//!
//! - `label <https://url>` becomes a link "label" (the `<url>` tail goes).
//! - Bare URLs become links with a short label (host + path, ellipsis).
//! - `*bold*` becomes bold; a `* ` bullet becomes `• `; stray `*` stay.
//! - Quoted history (`On … wrote:`, its Swedish form, `From:` (Swedish too)
//!   headers, `-----Original Message-----`, forwarded markers, `>` lines)
//!   is split off so the view can collapse it behind a toggle.
//! - A signature after a `-- ` line is split off (drawn dimmed).
//! - Runs of blank lines collapse to one paragraph break.

use daily_core::text::decode_entities;

/// The Swedish "From: " header in quoted history.
const SV_FROM: &str = "fr\u{e5}n: ";

/// Longest label shown for a bare URL.
const URL_LABEL_MAX: usize = 42;
/// Most words taken as the label in front of `<url>`.
const LABEL_WORDS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seg {
    Text(String),
    Bold(String),
    Link { label: String, url: String },
}

/// One paragraph: segments; `Text` may contain single newlines.
pub type Para = Vec<Seg>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rendered {
    pub main: Vec<Para>,
    pub signature: Vec<Para>,
    pub quoted: Vec<Para>,
}

impl Rendered {
    pub fn has_quoted(&self) -> bool {
        !self.quoted.is_empty()
    }
}

pub fn render(body: &str) -> Rendered {
    let decoded = decode_entities(body);
    let text = decoded.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.lines().collect();

    let q = quote_start(&lines).unwrap_or(lines.len());
    let (head, quoted) = lines.split_at(q);
    let sig = head
        .iter()
        .position(|l| *l == "-- " || l.trim_end() == "--")
        .unwrap_or(head.len());
    let (main, signature) = head.split_at(sig);
    let signature = signature.get(1..).unwrap_or(&[]);

    Rendered {
        main: paras(main),
        signature: paras(signature),
        quoted: paras(quoted),
    }
}

fn is_header_line(l: &str) -> bool {
    let t = l.trim();
    let lower = t.to_lowercase();
    t.starts_with('>')
        || lower.starts_with("-----original message-----")
        || lower.starts_with("-------- forwarded")
        || lower.starts_with("---------- forwarded")
        || lower.starts_with("begin forwarded message")
        || lower.starts_with("from: ")
        || lower.starts_with(SV_FROM)
        || (lower.starts_with("on ") && lower.ends_with("wrote:"))
        || (lower.starts_with("den ") && lower.contains(" skrev") && lower.ends_with(':')) // english-check: allow
}

/// Index of the first line of quoted history. `On … wrote:` may wrap onto a
/// second line; `From:` only counts when it is not the very first line.
fn quote_start(lines: &[&str]) -> Option<usize> {
    for (i, l) in lines.iter().enumerate() {
        let lower = l.trim().to_lowercase();
        if (lower.starts_with("from: ") || lower.starts_with(SV_FROM)) && i == 0 {
            continue;
        }
        if is_header_line(l) {
            return Some(i);
        }
        // "On Mon, 7 Dec 2026 at 09:14, Maya Chen <maya@example.com>" + "wrote:"
        if (lower.starts_with("on ") || lower.starts_with("den "))
            && let Some(next) = lines.get(i + 1)
        {
            let n = next.trim().to_lowercase();
            if n.ends_with("wrote:") || n.ends_with("skrev:") {
                // english-check: allow
                return Some(i);
            }
        }
    }
    None
}

/// Paragraphs split on blank lines (any run collapses to one break).
fn paras(lines: &[&str]) -> Vec<Para> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for l in lines {
        if l.trim().is_empty() {
            if !cur.is_empty() {
                out.push(inline(&cur.join("\n")));
                cur.clear();
            }
        } else {
            cur.push(l.trim_end());
        }
    }
    if !cur.is_empty() {
        out.push(inline(&cur.join("\n")));
    }
    out
}

fn push_text(out: &mut Para, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(Seg::Text(t)) = out.last_mut() {
        t.push_str(s);
    } else {
        out.push(Seg::Text(s.to_owned()));
    }
}

fn is_url_start(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// Short label for a bare URL: host + path, without scheme and `www.`.
pub fn short_url(url: &str) -> String {
    let s = url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("www.");
    let s = s
        .split(['?', '#'])
        .next()
        .unwrap_or(s)
        .trim_end_matches('/');
    if s.chars().count() <= URL_LABEL_MAX {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(URL_LABEL_MAX - 1).collect();
        t.push('…');
        t
    }
}

/// Inline pass over one paragraph: links, `<url>` tails, bold, bullets.
fn inline(p: &str) -> Para {
    // Bullets "* item" -> "• item" (line starts only).
    let p: String = p
        .split('\n')
        .map(|l| match l.strip_prefix("* ") {
            Some(rest) => format!("• {rest}"),
            None => l.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n");

    let mut out: Para = Vec::new();
    let mut rest = p.as_str();
    while !rest.is_empty() {
        // Next interesting char: '<' (url tail), 'h' (bare url), '*' (bold).
        let Some(i) = rest.find(['<', 'h', '*']) else {
            push_text(&mut out, rest);
            break;
        };
        let (before, tail) = rest.split_at(i);
        if let Some(url_part) = tail.strip_prefix('<')
            && is_url_start(url_part)
            && let Some(end) = url_part.find('>')
        {
            let url = &url_part[..end];
            // Label: the words right before, back to a boundary.
            push_text(&mut out, before);
            let mut label = String::new();
            if let Some(Seg::Text(t)) = out.last_mut() {
                let (keep, l) = split_label(t);
                let (keep_len, l) = (keep.len(), l.trim().to_owned());
                t.truncate(keep_len);
                label = l;
                if t.is_empty() {
                    out.pop();
                }
            }
            let label = if label.is_empty() {
                short_url(url)
            } else {
                label
            };
            out.push(Seg::Link {
                label,
                url: url.to_owned(),
            });
            rest = &url_part[end + 1..];
            continue;
        }
        if is_url_start(tail) && before.chars().last().is_none_or(|c| !c.is_alphanumeric()) {
            let end = tail
                .find(|c: char| c.is_whitespace() || c == '>' || c == '"' || c == ')')
                .unwrap_or(tail.len());
            let mut url = &tail[..end];
            // Trailing sentence punctuation is not part of the URL.
            while let Some(c) = url.chars().last()
                && matches!(c, '.' | ',' | ';' | ':' | '!' | '?')
            {
                url = &url[..url.len() - 1];
            }
            push_text(&mut out, before);
            out.push(Seg::Link {
                label: short_url(url),
                url: url.to_owned(),
            });
            rest = &tail[url.len()..];
            continue;
        }
        if let Some(inner) = tail.strip_prefix('*')
            && before.chars().last().is_none_or(|c| !c.is_alphanumeric())
            && let Some(end) = inner.find('*')
        {
            let b = &inner[..end];
            let after = inner[end + 1..].chars().next();
            if !b.is_empty()
                && !b.starts_with(' ')
                && !b.ends_with(' ')
                && !b.contains('\n')
                && after.is_none_or(|c| !c.is_alphanumeric())
            {
                push_text(&mut out, before);
                out.push(Seg::Bold(b.to_owned()));
                rest = &inner[end + 1..];
                continue;
            }
        }
        // Not special: emit up to and including this char.
        let ch = tail.chars().next().map_or(1, char::len_utf8);
        push_text(&mut out, &rest[..i + ch]);
        rest = &rest[i + ch..];
    }
    out
}

/// Split `before` into (text to keep, label) where the label is the last
/// words back to a boundary (line start, sentence punctuation, `|`, `>`).
fn split_label(before: &str) -> (&str, &str) {
    let trimmed = before.trim_end();
    let boundary = trimmed
        .rfind(['\n', '.', '!', '?', ':', '|', '>', '•', '(', ')'])
        .map(|i| i + trimmed[i..].chars().next().map_or(1, char::len_utf8))
        .unwrap_or(0);
    // Byte offsets of the words after the boundary; at most LABEL_WORDS.
    let words: Vec<usize> = trimmed[boundary..]
        .split_whitespace()
        .map(|w| w.as_ptr() as usize - trimmed.as_ptr() as usize)
        .collect();
    let start = match words.len() {
        0 => boundary,
        n => words[n.saturating_sub(LABEL_WORDS)],
    };
    let keep_end = trimmed[..start].len();
    // Keep the whitespace between kept text and the link.
    let keep = &before[..keep_end];
    let label = &trimmed[start..];
    if label.trim().is_empty() {
        (before, "")
    } else {
        (keep, label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(p: &Para) -> String {
        p.iter()
            .map(|s| match s {
                Seg::Text(t) => t.clone(),
                Seg::Bold(b) => format!("[b:{b}]"),
                Seg::Link { label, url } => format!("[{label}|{url}]"),
            })
            .collect()
    }

    #[test]
    fn label_then_url_tail_becomes_one_link() {
        let r = render("Please review the doc. Open the contract <https://example.com/c/7> today.");
        assert_eq!(
            text(&r.main[0]),
            "Please review the doc. [Open the contract|https://example.com/c/7] today."
        );
        let r = render("<https://example.com/a>");
        assert_eq!(text(&r.main[0]), "[example.com/a|https://example.com/a]");
    }

    #[test]
    fn bare_urls_are_shortened_links() {
        let r = render(
            "See https://www.example.com/some/very/long/path/that/goes/on/and/on?x=1, thanks",
        );
        let p = text(&r.main[0]);
        assert!(
            p.starts_with("See [example.com/some/very/long/path/that/goes…|https://www.example.com/some/very/long/path/that/goes/on/and/on?x=1]"),
            "{p}"
        );
        assert!(p.ends_with(", thanks"));
        // Not inside a word.
        assert_eq!(text(&render("xhttps://a.b").main[0]), "xhttps://a.b");
    }

    #[test]
    fn bold_bullets_and_stray_asterisks() {
        let r = render("This is *important* now.\n* first\n* second\n5 * 3 = 15");
        assert_eq!(
            text(&r.main[0]),
            "This is [b:important] now.\n• first\n• second\n5 * 3 = 15"
        );
        assert_eq!(text(&render("a*b*c").main[0]), "a*b*c");
    }

    #[test]
    fn quoted_history_is_split_off() {
        for q in [
            "On Mon, 7 Dec 2026 at 09:14, Maya Chen <maya@example.com> wrote:",
            "Den mån 7 dec. 2026 kl 09:14 skrev Maya Chen:", // english-check: allow-swedish-fixture
            "-----Original Message-----",
            "-------- Forwarded Message --------",
            "From: Maya Chen",
            "Från: Maya Chen", // english-check: allow-swedish-fixture
            "> earlier text",
        ] {
            let r = render(&format!("Thanks!\n\n{q}\nold stuff\n> more"));
            assert_eq!(r.main.len(), 1, "{q}");
            assert_eq!(text(&r.main[0]), "Thanks!");
            assert!(r.has_quoted(), "{q}");
        }
        // Wrapped attribution line.
        let r =
            render("Yes.\nOn Mon, 7 Dec 2026 at 09:14, Maya Chen <maya@example.com>\nwrote:\n> hi");
        assert_eq!(r.main.len(), 1);
        assert!(r.has_quoted());
        // A forwarded mail that starts with From: keeps its body.
        let r = render("From: Maya\nSubject: hi\n\nBody");
        assert!(!r.has_quoted());
    }

    #[test]
    fn signature_and_blank_runs() {
        let r = render("Hi\n\n\n\n\nThere\n-- \nMaya Chen\nCEO");
        assert_eq!(r.main.len(), 2);
        assert_eq!(text(&r.signature[0]), "Maya Chen\nCEO");
        assert!(!r.has_quoted());
    }

    #[test]
    fn entities_and_crlf() {
        let r = render("a &lt;b&gt;\r\nc &amp;amp; d");
        assert_eq!(text(&r.main[0]), "a <b>\nc & d");
    }
}
