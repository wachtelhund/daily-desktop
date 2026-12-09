//! Message format (v0.8.2): how an agent's text (result summary/draft/proposal, thread turns)
//! is meant to be read. `markdown` is the default; `html` is accepted but always passes
//! [`sanitize_html`] before it is stored, so nothing unsafe ever reaches a view.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageFormat {
    #[default]
    Markdown,
    /// Literal text (the legacy bullet heuristic may still split "•" runs into a list).
    Text,
    /// Sanitized HTML (see [`ALLOWED_TAGS`]).
    Html,
}

impl MessageFormat {
    pub fn is_markdown(&self) -> bool {
        *self == Self::Markdown
    }

    /// `"markdown" | "text" | "html"` (case-insensitive); anything else is `None`.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "markdown" | "md" => Some(Self::Markdown),
            "text" | "plain" => Some(Self::Text),
            "html" => Some(Self::Html),
            _ => None,
        }
    }

    /// The text as it may be stored: HTML sanitized, the rest unchanged.
    pub fn clean(self, s: &str) -> String {
        match self {
            Self::Html => sanitize_html(s),
            _ => s.to_owned(),
        }
    }
}

/// The only elements kept. Everything else loses its tag (its text stays), except
/// [`DROP_WITH_CONTENT`], which vanish with everything inside them.
pub const ALLOWED_TAGS: &[&str] = &[
    "p",
    "br",
    "ul",
    "ol",
    "li",
    "strong",
    "em",
    "b",
    "i",
    "code",
    "pre",
    "h1",
    "h2",
    "h3",
    "h4",
    "a",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "blockquote",
];

/// Removed together with their content.
const DROP_WITH_CONTENT: &[&str] = &[
    "script", "style", "iframe", "object", "embed", "noscript", "template", "svg", "math", "head",
    "title", "textarea", "select", "frameset", "frame", "applet", "audio", "video",
];

/// Decode the entities that can hide a URL scheme (`&#106;`, `&#x6a;`, `&colon;`, ...).
fn decode_for_scheme(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|&e| e <= 12);
        let Some(end) = end else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else if let Some(dec) = ent.strip_prefix('#') {
            dec.parse::<u32>().ok().and_then(char::from_u32)
        } else {
            match ent {
                "colon" => Some(':'),
                "amp" => Some('&'),
                "tab" => Some('\t'),
                "newline" => Some('\n'),
                _ => None,
            }
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A link target that may be opened: `http:`, `https:` or `mailto:` only (no relative or
/// protocol-relative URLs, no `javascript:`/`data:`/`file:`, entity tricks included).
pub fn safe_href(raw: &str) -> Option<String> {
    let decoded: String = decode_for_scheme(raw)
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect();
    let lower = decoded.to_ascii_lowercase();
    let ok = ["https://", "http://", "mailto:"]
        .iter()
        .any(|p| lower.starts_with(p) && lower.len() > p.len());
    ok.then(|| {
        decoded
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    })
}

/// Parse the attributes of a tag body (after the name) into `(name, value)` pairs.
fn attrs(mut s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if s.is_empty() {
            return out;
        }
        let name_end = s
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(s.len());
        let name = s[..name_end].to_ascii_lowercase();
        s = s[name_end..].trim_start();
        let mut value = String::new();
        if let Some(r) = s.strip_prefix('=') {
            let r = r.trim_start();
            if let Some(q @ ('"' | '\'')) = r.chars().next() {
                let body = &r[1..];
                let end = body.find(q).unwrap_or(body.len());
                value = body[..end].to_owned();
                s = body.get(end + 1..).unwrap_or("");
            } else {
                let end = r.find(char::is_whitespace).unwrap_or(r.len());
                value = r[..end].to_owned();
                s = &r[end..];
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        }
    }
}

/// The `>` that ends the tag starting at `s[0]`, outside quoted attribute values.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// Keep only [`ALLOWED_TAGS`], without attributes except a safe `href` on `<a>`. Comments,
/// doctypes, event handlers, styles, images and every other element are removed (the text of
/// unknown elements stays; [`DROP_WITH_CONTENT`] go with their content). Stray `<`/`>` are
/// escaped. The result loads nothing by itself.
pub fn sanitize_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    // Inside a dropped element: its name; everything until its end tag goes.
    let mut dropping: Option<String> = None;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            if dropping.is_none() {
                out.push_str(&rest.replace('>', "&gt;"));
            }
            break;
        };
        if dropping.is_none() {
            out.push_str(&rest[..lt].replace('>', "&gt;"));
        }
        rest = &rest[lt..];
        // Comments / doctype / CDATA: gone.
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |e| &rest[e + 1..]);
            continue;
        }
        let body_start = 1;
        let closing = rest[body_start..].starts_with('/');
        let name_from = body_start + usize::from(closing);
        let name_len = rest[name_from..]
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len() - name_from);
        if name_len == 0 {
            // Not a tag: a literal "<".
            if dropping.is_none() {
                out.push_str("&lt;");
            }
            rest = &rest[1..];
            continue;
        }
        let name = rest[name_from..name_from + name_len].to_ascii_lowercase();
        let Some(gt) = tag_end(rest) else {
            // Unterminated tag: drop the rest.
            break;
        };
        let tag_body = &rest[name_from + name_len..gt];
        rest = &rest[gt + 1..];
        if let Some(d) = &dropping {
            if closing && *d == name {
                dropping = None;
            }
            continue;
        }
        if DROP_WITH_CONTENT.contains(&name.as_str()) {
            if !closing && !tag_body.trim_end().ends_with('/') {
                dropping = Some(name);
            }
            continue;
        }
        if !ALLOWED_TAGS.contains(&name.as_str()) {
            continue;
        }
        if closing {
            if name != "br" {
                out.push_str(&format!("</{name}>"));
            }
            continue;
        }
        if name == "a" {
            let href = attrs(tag_body)
                .into_iter()
                .find(|(n, _)| n == "href")
                .and_then(|(_, v)| safe_href(&v));
            match href {
                Some(h) => out.push_str(&format!("<a href=\"{h}\">")),
                None => out.push_str("<a>"),
            }
        } else {
            out.push_str(&format!("<{name}>"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_parse_and_default() {
        assert_eq!(MessageFormat::default(), MessageFormat::Markdown);
        assert_eq!(MessageFormat::parse(" HTML "), Some(MessageFormat::Html));
        assert_eq!(MessageFormat::parse("text"), Some(MessageFormat::Text));
        assert_eq!(MessageFormat::parse("rtf"), None);
        assert_eq!(
            MessageFormat::Text.clean("<b>x</b>"),
            "<b>x</b>",
            "text stays literal"
        );
    }

    #[test]
    fn sanitizer_keeps_the_allowlist_only() {
        let s = sanitize_html(
            r#"<p class="x" style="color:red" onclick="steal()">Hi <strong>there</strong></p><script>alert(1)</script><ul><li>One</li><li><em>Two</em></li></ul><img src="https://tracker.example.invalid/p.png"><iframe src="https://example.invalid"></iframe><style>p{}</style><table><tr><th>A</th><td>1</td></tr></table><!-- c --><blockquote>q</blockquote><div>kept text</div>"#,
        );
        assert_eq!(
            s,
            "<p>Hi <strong>there</strong></p><ul><li>One</li><li><em>Two</em></li></ul><table><tr><th>A</th><td>1</td></tr></table><blockquote>q</blockquote>kept text"
        );
        for bad in [
            "script", "onclick", "style", "img", "iframe", "tracker", "alert", "<!--",
        ] {
            assert!(!s.contains(bad), "{bad}");
        }
    }

    #[test]
    fn links_only_http_https_mailto() {
        let a =
            |href: &str| sanitize_html(&format!(r#"<a href="{href}" onmouseover="x()">go</a>"#));
        assert_eq!(
            a("https://example.invalid/a?b=1&c=2"),
            r#"<a href="https://example.invalid/a?b=1&amp;c=2">go</a>"#
        );
        assert_eq!(
            a("mailto:ada@example.invalid"),
            r#"<a href="mailto:ada@example.invalid">go</a>"#
        );
        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            " java\tscript:alert(1)",
            "&#106;avascript:alert(1)",
            "&#x6A;avascript&colon;alert(1)",
            "data:text/html,<b>x</b>",
            "file:///etc/hosts",
            "//example.invalid/x",
            "/relative",
            "vbscript:x",
        ] {
            assert_eq!(a(bad), "<a>go</a>", "{bad}");
        }
        // Single quotes and unquoted values parse too.
        assert_eq!(sanitize_html("<a href='javascript:x'>y</a>"), "<a>y</a>");
        assert_eq!(
            sanitize_html("<a href=https://example.invalid>y</a>"),
            r#"<a href="https://example.invalid">y</a>"#
        );
    }

    #[test]
    fn sanitizer_edge_cases() {
        assert_eq!(sanitize_html("a < b > c"), "a &lt; b &gt; c");
        assert_eq!(sanitize_html("<SCRIPT>x</SCRIPT>after"), "after");
        assert_eq!(sanitize_html("<script>never closed"), "");
        assert_eq!(sanitize_html("<b>unterminated <i"), "<b>unterminated ");
        assert_eq!(sanitize_html("line<br/>next<br>"), "line<br>next<br>");
        assert_eq!(
            sanitize_html("<svg><a href=\"https://x.example\">s</a></svg>ok"),
            "ok"
        );
    }
}
