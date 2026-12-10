//! Formatted agent messages (v0.8.2): chat replies, the Act summary's
//! "Latest from your agent" and Activity details.
//!
//! A message has a `format`: `markdown` (the default when absent), `text` or
//! `html`. All three parse into one small document model ([`Block`] /
//! [`Span`]) that renders as native widgets, so nothing is ever loaded from
//! the network and no markup is interpreted beyond what is listed here.
//!
//! - markdown: CommonMark plus tables, strikethrough and task lists.
//! - html: an allowlist (p, br, ul, ol, li, strong, em, b, i, code, pre,
//!   h1-h4, a, table, thead, tbody, tr, th, td, blockquote). Every other tag
//!   is dropped (its text kept); script, style and similar lose their content
//!   too. The only attribute kept is `href` on `a`, and only for http, https
//!   and mailto. Images are never fetched.
//! - text: literal; only the legacy bullet heuristic applies (inline "•"
//!   separators, " - " runs and line-start "- " become a list).
//!
//! Links open in the system browser (only what [`crate::jobs::is_openable`]
//! allows is clickable; anything else shows its address).

use super::Message;
use crate::theme::{self, color, space};
use crate::ui::widgets::text;
use iced::widget::{Column, Row, column, container, rich_text, row, scrollable, span};
use iced::{Alignment, Color, Element, Font, Length, font};

/// How a message's text is to be read (dd-link's wire field; absent is
/// markdown). HTML is already sanitized when stored; it is parsed through
/// the allowlist here again regardless.
pub use daily_core::format::MessageFormat as Format;

/// A run of inline text with its styling.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Para(Vec<Span>),
    /// Level 1-4 (5 and 6 render as 4).
    Heading(u8, Vec<Span>),
    /// `start`: the first number of an ordered list.
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Code(String),
    Quote(Vec<Block>),
    Table {
        head: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    Rule,
}

/// Parse `src` as `format`.
pub fn parse(src: &str, format: Format) -> Vec<Block> {
    match format {
        Format::Markdown => match one_line_list(src) {
            Some(l) => markdown(&l.to_markdown()),
            None => markdown(&bulletize(src, true)),
        },
        Format::Text => match one_line_list(src) {
            Some(l) => l.to_blocks(),
            None => text_blocks(src),
        },
        Format::Html => html(src),
    }
}

// --- The builder (shared by markdown and html) --------------------------------------

#[derive(Debug)]
enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Item(Vec<Block>),
    /// `implicit`: opened by loose inline text (tight list items, html).
    Para(Vec<Span>, bool),
    Heading(u8, Vec<Span>),
    Code(String),
    Table {
        head: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
        row: Vec<Vec<Span>>,
        in_head: bool,
    },
    Cell(Vec<Span>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Quote,
    List(Option<u64>),
    Item,
    Para,
    Heading(u8),
    Code,
    Table,
    Head,
    Row,
    Cell,
}

struct Builder {
    stack: Vec<Frame>,
    bold: u32,
    italic: u32,
    strike: u32,
    code: u32,
    links: Vec<Option<String>>,
}

impl Builder {
    fn new() -> Self {
        Self {
            stack: vec![Frame::Root(Vec::new())],
            bold: 0,
            italic: 0,
            strike: 0,
            code: 0,
            links: Vec::new(),
        }
    }

    fn close_implicit(&mut self) {
        if matches!(self.stack.last(), Some(Frame::Para(_, true))) {
            self.pop();
        }
    }

    fn open(&mut self, o: Open) {
        if !matches!(o, Open::Cell | Open::Row | Open::Head) {
            self.close_implicit();
        }
        let f = match o {
            Open::Quote => Frame::Quote(Vec::new()),
            Open::List(start) => Frame::List {
                start,
                items: Vec::new(),
            },
            Open::Item => {
                // An item outside a list (stray html <li>): give it one.
                if !matches!(self.stack.last(), Some(Frame::List { .. })) {
                    self.open(Open::List(None));
                }
                Frame::Item(Vec::new())
            }
            Open::Para => Frame::Para(Vec::new(), false),
            Open::Heading(l) => Frame::Heading(l.clamp(1, 4), Vec::new()),
            Open::Code => Frame::Code(String::new()),
            Open::Table => Frame::Table {
                head: Vec::new(),
                rows: Vec::new(),
                row: Vec::new(),
                in_head: false,
            },
            Open::Head => {
                if let Some(Frame::Table { in_head, .. }) = self.stack.last_mut() {
                    *in_head = true;
                }
                return;
            }
            Open::Row => return,
            Open::Cell => {
                if !matches!(self.stack.last(), Some(Frame::Table { .. })) {
                    return;
                }
                Frame::Cell(Vec::new())
            }
        };
        self.stack.push(f);
    }

    /// Close the innermost frame of this kind (and anything left open in it).
    fn close(&mut self, o: Open) {
        match o {
            Open::Head | Open::Row => {
                self.close_implicit();
                if matches!(self.stack.last(), Some(Frame::Cell(_))) {
                    self.pop();
                }
                if let Some(Frame::Table {
                    head,
                    rows,
                    row,
                    in_head,
                }) = self.stack.last_mut()
                {
                    let r = std::mem::take(row);
                    if *in_head || (head.is_empty() && rows.is_empty() && o == Open::Head) {
                        if !r.is_empty() {
                            *head = r;
                        }
                        if o == Open::Head {
                            *in_head = false;
                        }
                    } else if !r.is_empty() {
                        rows.push(r);
                    }
                }
                return;
            }
            _ => {}
        }
        let matches = |f: &Frame| {
            matches!(
                (o, f),
                (Open::Quote, Frame::Quote(_))
                    | (Open::List(_), Frame::List { .. })
                    | (Open::Item, Frame::Item(_))
                    | (Open::Para, Frame::Para(..))
                    | (Open::Heading(_), Frame::Heading(..))
                    | (Open::Code, Frame::Code(_))
                    | (Open::Table, Frame::Table { .. })
                    | (Open::Cell, Frame::Cell(_))
            )
        };
        let Some(at) = self.stack.iter().rposition(matches) else {
            return;
        };
        if at == 0 {
            return;
        }
        while self.stack.len() > at {
            self.pop();
        }
    }

    /// Pop the top frame into its parent.
    fn pop(&mut self) {
        let Some(f) = self.stack.pop() else {
            return;
        };
        if self.stack.is_empty() {
            self.stack.push(f);
            return;
        }
        let block = match f {
            Frame::Root(_) => return,
            Frame::Quote(b) => (!b.is_empty()).then_some(Block::Quote(b)),
            Frame::List { start, items } => {
                (!items.is_empty()).then_some(Block::List { start, items })
            }
            Frame::Item(b) => {
                if let Some(Frame::List { items, .. }) = self.stack.last_mut() {
                    items.push(b);
                }
                return;
            }
            Frame::Para(s, _) => {
                let s = tidy(s);
                (!s.is_empty()).then_some(Block::Para(s))
            }
            Frame::Heading(l, s) => {
                let s = tidy(s);
                (!s.is_empty()).then_some(Block::Heading(l, s))
            }
            Frame::Code(c) => {
                let c = c.trim_end_matches('\n').to_owned();
                (!c.is_empty()).then_some(Block::Code(c))
            }
            Frame::Table {
                head, rows, row, ..
            } => {
                let mut rows = rows;
                if !row.is_empty() {
                    rows.push(row);
                }
                (!head.is_empty() || !rows.is_empty()).then_some(Block::Table { head, rows })
            }
            Frame::Cell(s) => {
                if let Some(Frame::Table { row, .. }) = self.stack.last_mut() {
                    row.push(tidy(s));
                }
                return;
            }
        };
        let Some(block) = block else {
            return;
        };
        match self.stack.last_mut() {
            Some(Frame::Root(v) | Frame::Quote(v) | Frame::Item(v)) => v.push(block),
            // A block inside inline content (html): flatten into the parent.
            _ => {
                self.stack.push(Frame::Root(vec![block]));
                self.pop_flatten();
            }
        }
    }

    /// Rare: a block ended up inside a paragraph / heading / cell (bad
    /// html). Its text joins the inline content.
    fn pop_flatten(&mut self) {
        if let Some(Frame::Root(v)) = self.stack.pop() {
            let t = plain(&v);
            self.inline(&t);
        }
    }

    fn style(&self, t: &str) -> Span {
        Span {
            text: t.to_owned(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code: self.code > 0,
            link: self.links.iter().rev().find_map(Clone::clone),
        }
    }

    /// Inline text into the current paragraph-like frame (opening one when
    /// the text sits directly in a list item, quote or the root).
    fn inline(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        if let Some(Frame::Code(c)) = self.stack.last_mut() {
            c.push_str(t);
            return;
        }
        if matches!(
            self.stack.last(),
            Some(
                Frame::Root(_)
                    | Frame::Quote(_)
                    | Frame::Item(_)
                    | Frame::List { .. }
                    | Frame::Table { .. }
            )
        ) {
            if t.trim().is_empty() {
                return;
            }
            if matches!(self.stack.last(), Some(Frame::List { .. })) {
                self.stack.push(Frame::Item(Vec::new()));
            }
            if matches!(self.stack.last(), Some(Frame::Table { .. })) {
                return;
            }
            self.stack.push(Frame::Para(Vec::new(), true));
        }
        let s = self.style(t);
        if let Some(Frame::Para(v, _) | Frame::Heading(_, v) | Frame::Cell(v)) =
            self.stack.last_mut()
        {
            match v.last_mut() {
                Some(last)
                    if Span {
                        text: String::new(),
                        ..last.clone()
                    } == Span {
                        text: String::new(),
                        ..s.clone()
                    } =>
                {
                    last.text.push_str(&s.text);
                }
                _ => v.push(s),
            }
        }
    }

    fn finish(mut self) -> Vec<Block> {
        while self.stack.len() > 1 {
            self.pop();
        }
        match self.stack.pop() {
            Some(Frame::Root(v)) => v,
            _ => Vec::new(),
        }
    }
}

/// Trim the paragraph's outer whitespace; drop empty spans.
fn tidy(mut v: Vec<Span>) -> Vec<Span> {
    if let Some(f) = v.first_mut() {
        f.text = f.text.trim_start().to_owned();
    }
    if let Some(l) = v.last_mut() {
        l.text = l.text.trim_end().to_owned();
    }
    v.retain(|s| !s.text.is_empty());
    v
}

/// The text of blocks without formatting (excerpts, the collapsed Activity row).
pub fn plain(blocks: &[Block]) -> String {
    fn spans(v: &[Span]) -> String {
        v.iter().map(|s| s.text.as_str()).collect()
    }
    let mut out: Vec<String> = Vec::new();
    for b in blocks {
        match b {
            Block::Para(s) | Block::Heading(_, s) => out.push(spans(s)),
            Block::List { items, .. } => {
                for it in items {
                    out.push(format!("• {}", plain(it)));
                }
            }
            Block::Code(c) => out.push(c.clone()),
            Block::Quote(b) => out.push(plain(b)),
            Block::Table { head, rows } => {
                for r in std::iter::once(head).chain(rows) {
                    out.push(r.iter().map(|c| spans(c)).collect::<Vec<_>>().join(" · "));
                }
            }
            Block::Rule => {}
        }
    }
    out.retain(|s| !s.trim().is_empty());
    out.join("\n")
}

// --- Markdown ---------------------------------------------------------------------

fn markdown(src: &str) -> Vec<Block> {
    use pulldown_cmark::{Event as E, HeadingLevel as H, Options, Parser, Tag as T, TagEnd as X};
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let level = |l: H| match l {
        H::H1 => 1,
        H::H2 => 2,
        H::H3 => 3,
        _ => 4,
    };
    let mut b = Builder::new();
    for ev in Parser::new_ext(src, opts) {
        match ev {
            E::Start(t) => match t {
                T::Paragraph => b.open(Open::Para),
                T::Heading { level: l, .. } => b.open(Open::Heading(level(l))),
                T::BlockQuote(_) => b.open(Open::Quote),
                T::CodeBlock(_) => b.open(Open::Code),
                T::List(start) => b.open(Open::List(start)),
                T::Item => b.open(Open::Item),
                T::Table(_) => b.open(Open::Table),
                T::TableHead => b.open(Open::Head),
                T::TableRow => b.open(Open::Row),
                T::TableCell => b.open(Open::Cell),
                T::Emphasis => b.italic += 1,
                T::Strong => b.bold += 1,
                T::Strikethrough => b.strike += 1,
                T::Link { dest_url, .. } => b.links.push(safe_href(&dest_url)),
                // Never loaded: the alt text stands in.
                T::Image { .. } => b.links.push(None),
                _ => {}
            },
            E::End(t) => match t {
                X::Paragraph => b.close(Open::Para),
                X::Heading(_) => b.close(Open::Heading(0)),
                X::BlockQuote(_) => b.close(Open::Quote),
                X::CodeBlock => b.close(Open::Code),
                X::List(_) => b.close(Open::List(None)),
                X::Item => b.close(Open::Item),
                X::Table => b.close(Open::Table),
                X::TableHead => b.close(Open::Head),
                X::TableRow => b.close(Open::Row),
                X::TableCell => b.close(Open::Cell),
                X::Emphasis => b.italic = b.italic.saturating_sub(1),
                X::Strong => b.bold = b.bold.saturating_sub(1),
                X::Strikethrough => b.strike = b.strike.saturating_sub(1),
                X::Link | X::Image => {
                    b.links.pop();
                }
                _ => {}
            },
            E::Text(t) => b.inline(&t),
            E::Code(t) => {
                b.code += 1;
                b.inline(&t);
                b.code -= 1;
            }
            E::SoftBreak => b.inline(" "),
            E::HardBreak => b.inline("\n"),
            E::Rule => {
                b.close_implicit();
                if let Some(Frame::Root(v) | Frame::Quote(v) | Frame::Item(v)) = b.stack.last_mut()
                {
                    v.push(Block::Rule);
                }
            }
            E::TaskListMarker(done) => b.inline(if done { "☑ " } else { "☐ " }),
            // Raw html inside markdown: only a line break means anything here.
            E::InlineHtml(h) | E::Html(h)
                if h.trim().eq_ignore_ascii_case("<br>")
                    || h.trim().eq_ignore_ascii_case("<br/>") =>
            {
                b.inline("\n");
            }
            _ => {}
        }
    }
    b.finish()
}

/// Only http, https and mailto links are kept.
fn safe_href(h: &str) -> Option<String> {
    let h = h.trim();
    let lower = h.to_ascii_lowercase();
    let ok = (lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:"))
        && !h.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| h.to_owned())
}

// --- Legacy bullets and plain text ---------------------------------------------------

/// One line as list items, if it uses inline bullets: "A • B • C", or a
/// " - " run that starts with "- " ("- a - b - c"). `None`: not a list line.
fn split_bullets(line: &str) -> Option<(Option<String>, Vec<String>)> {
    let l = line.trim();
    if l.matches('•').count() >= 2 || (l.starts_with('•') && l.matches('•').count() >= 1) {
        let mut parts = l.split('•').map(str::trim);
        let lead = parts.next().filter(|p| !p.is_empty()).map(str::to_owned);
        let items: Vec<String> = parts.filter(|p| !p.is_empty()).map(str::to_owned).collect();
        if items.len() >= 2 || (lead.is_none() && !items.is_empty()) {
            return Some((lead, items));
        }
    }
    if let Some(rest) = l.strip_prefix("- ")
        && rest.contains(" - ")
    {
        let items: Vec<String> = rest
            .split(" - ")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect();
        if items.len() >= 2 {
            return Some((None, items));
        }
    }
    None
}

/// A message sent without line breaks that still is a list: an intro, then
/// items behind inline markers.
#[derive(Debug, PartialEq)]
struct InlineList {
    lead: Option<String>,
    items: Vec<String>,
    numbered: bool,
}

impl InlineList {
    fn to_markdown(&self) -> String {
        let mut out = String::new();
        if let Some(l) = &self.lead {
            out.push_str(l);
            out.push_str("\n\n");
        }
        for (i, it) in self.items.iter().enumerate() {
            if self.numbered {
                out.push_str(&format!("{}. ", i + 1));
            } else {
                out.push_str("- ");
            }
            out.push_str(it);
            out.push('\n');
        }
        out
    }

    fn to_blocks(&self) -> Vec<Block> {
        let mut out = Vec::new();
        if let Some(l) = &self.lead {
            out.push(Block::Para(vec![lit(l)]));
        }
        out.push(Block::List {
            start: self.numbered.then_some(1),
            items: self
                .items
                .iter()
                .map(|i| vec![Block::Para(vec![lit(i)])])
                .collect(),
        });
        out
    }
}

/// Where a marker stands and where its item text starts (byte offsets).
type Cut = (usize, usize);

/// Unordered markers " - ", " * ", " • " followed by text (not a space), and
/// one at the very start. Hyphens inside words or ranges ("e-post", "2-3")
/// have no spaces around them, so they never count.
fn bullet_cuts(l: &str, m: char) -> Vec<Cut> {
    let lead = format!("{m} ");
    let pat = format!(" {m} ");
    let starts_text = |i: usize| l[i..].chars().next().is_some_and(|c| !c.is_whitespace());
    let mut cuts = Vec::new();
    if l.starts_with(&lead) && starts_text(lead.len()) {
        cuts.push((0, lead.len()));
    }
    cuts.extend(
        l.match_indices(&pat)
            .map(|(i, _)| (i, i + pat.len()))
            .filter(|&(_, j)| starts_text(j)),
    );
    cuts
}

/// A numbered run "1. … 2. … 3. …" (each number once, in order).
fn number_cuts(l: &str) -> Vec<Cut> {
    let mut cuts = Vec::new();
    let mut from = 0;
    for n in 1.. {
        let mark = format!("{n}. ");
        let found = if n == 1 && l.starts_with(&mark) {
            Some((0, mark.len()))
        } else {
            l[from..]
                .find(&format!(" {mark}"))
                .map(|i| (from + i, from + i + 1 + mark.len()))
        };
        match found.filter(|&(_, j)| l[j..].chars().next().is_some_and(|c| !c.is_whitespace())) {
            Some(c) => {
                from = c.1;
                cuts.push(c);
            }
            None => break,
        }
    }
    cuts
}

/// A one-line message (no line break at all) with 2+ inline list markers:
/// "Intro: - **24 nov:** a - **1 dec:** b" is an intro and two items. A
/// single " - " is a dash, not a list.
fn one_line_list(src: &str) -> Option<InlineList> {
    let l = src.trim();
    if l.contains('\n') || l.contains("```") {
        return None;
    }
    let numbered = number_cuts(l);
    let (cuts, numbered) = if numbered.len() >= 2 {
        (numbered, true)
    } else {
        let best = ['-', '*', '•']
            .into_iter()
            .map(|m| bullet_cuts(l, m))
            .max_by_key(Vec::len)?;
        (best, false)
    };
    if cuts.len() < 2 {
        return None;
    }
    let lead = Some(l[..cuts[0].0].trim())
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let items: Vec<String> = cuts
        .iter()
        .enumerate()
        .map(|(i, &(_, from))| {
            let to = cuts.get(i + 1).map_or(l.len(), |c| c.0);
            l[from..to].trim().to_owned()
        })
        .filter(|t| !t.is_empty())
        .collect();
    (items.len() >= 2).then_some(InlineList {
        lead,
        items,
        numbered,
    })
}

/// Rewrite inline bullets as markdown list lines (`for_markdown`), leaving
/// everything else untouched.
fn bulletize(src: &str, for_markdown: bool) -> String {
    let mut out = String::with_capacity(src.len());
    let mut in_fence = false;
    for line in src.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        match (!in_fence).then(|| split_bullets(line)).flatten() {
            Some((lead, items)) if for_markdown => {
                if let Some(l) = lead {
                    out.push_str(&l);
                    out.push_str("\n\n");
                }
                for it in items {
                    out.push_str("- ");
                    out.push_str(&it);
                    out.push('\n');
                }
                out.push('\n');
            }
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

fn lit(t: &str) -> Span {
    Span {
        text: t.to_owned(),
        ..Default::default()
    }
}

/// Plain text: paragraphs on blank lines, line breaks kept, nothing else
/// interpreted; bullet lines (inline "•", " - " runs, line-start "- "/"• ")
/// become lists.
fn text_blocks(src: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut items: Vec<String> = Vec::new();
    let flush_para = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(vec![lit(para.join("\n").trim())]));
            para.clear();
        }
    };
    let flush_list = |items: &mut Vec<String>, out: &mut Vec<Block>| {
        if !items.is_empty() {
            out.push(Block::List {
                start: None,
                items: items
                    .drain(..)
                    .map(|i| vec![Block::Para(vec![lit(&i)])])
                    .collect(),
            });
        }
    };
    for line in src.lines() {
        let t = line.trim();
        if t.is_empty() {
            flush_para(&mut para, &mut out);
            flush_list(&mut items, &mut out);
            continue;
        }
        if let Some((lead, its)) = split_bullets(t) {
            flush_list(&mut items, &mut out);
            if let Some(l) = lead {
                para.push(line.trim_end().split('•').next().unwrap_or_default());
                let _ = l;
            }
            flush_para(&mut para, &mut out);
            items.extend(its);
            flush_list(&mut items, &mut out);
            continue;
        }
        if let Some(it) = t.strip_prefix("- ").or_else(|| t.strip_prefix("• ")) {
            flush_para(&mut para, &mut out);
            items.push(it.trim().to_owned());
            continue;
        }
        flush_list(&mut items, &mut out);
        para.push(line.trim_end());
    }
    flush_para(&mut para, &mut out);
    flush_list(&mut items, &mut out);
    out
}

// --- HTML (allowlist) --------------------------------------------------------------

/// Tags whose content is dropped along with the tag.
const DROP: [&str; 12] = [
    "script", "style", "iframe", "object", "embed", "noscript", "template", "head", "title", "svg",
    "math", "textarea",
];

fn html(src: &str) -> Vec<Block> {
    let mut b = Builder::new();
    let mut pre = 0u32;
    let mut drop: Option<String> = None;
    let mut rest = src;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            if drop.is_none() {
                text_html(&mut b, rest, pre > 0);
            }
            break;
        };
        if lt > 0 && drop.is_none() {
            text_html(&mut b, &rest[..lt], pre > 0);
        }
        rest = &rest[lt..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |i| &r[i + 3..]);
            continue;
        }
        let Some(gt) = tag_end(rest) else {
            // A lone "<": text.
            if drop.is_none() {
                text_html(&mut b, "<", pre > 0);
            }
            rest = &rest[1..];
            continue;
        };
        let raw = &rest[1..gt];
        rest = &rest[gt + 1..];
        let closing = raw.starts_with('/');
        let body = raw.trim_start_matches('/');
        let name: String = body
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        if let Some(d) = &drop {
            if closing && name == *d {
                drop = None;
            }
            continue;
        }
        if DROP.contains(&name.as_str()) {
            if !closing && !raw.trim_end().ends_with('/') {
                drop = Some(name);
            }
            continue;
        }
        let open = !closing;
        match name.as_str() {
            "p" => toggle(&mut b, open, Open::Para),
            "br" => b.inline("\n"),
            "ul" => toggle(&mut b, open, Open::List(None)),
            "ol" => toggle(&mut b, open, Open::List(Some(1))),
            "li" => toggle(&mut b, open, Open::Item),
            "strong" | "b" => {
                b.bold = if open {
                    b.bold + 1
                } else {
                    b.bold.saturating_sub(1)
                }
            }
            "em" | "i" => {
                b.italic = if open {
                    b.italic + 1
                } else {
                    b.italic.saturating_sub(1)
                }
            }
            "code" if pre == 0 => {
                b.code = if open {
                    b.code + 1
                } else {
                    b.code.saturating_sub(1)
                }
            }
            "pre" => {
                if open {
                    pre += 1;
                    b.open(Open::Code);
                } else {
                    pre = pre.saturating_sub(1);
                    b.close(Open::Code);
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let l = name[1..].parse::<u8>().unwrap_or(4);
                toggle(&mut b, open, Open::Heading(l));
            }
            "a" => {
                if open {
                    b.links.push(attr(body, "href").and_then(|h| safe_href(&h)));
                } else {
                    b.links.pop();
                }
            }
            "table" => toggle(&mut b, open, Open::Table),
            "thead" => toggle(&mut b, open, Open::Head),
            "tr" => toggle(&mut b, open, Open::Row),
            "th" | "td" => toggle(&mut b, open, Open::Cell),
            "blockquote" => toggle(&mut b, open, Open::Quote),
            // div / section / tbody / span / img / anything else: the tag goes, text stays.
            _ => {}
        }
    }
    b.finish()
}

fn toggle(b: &mut Builder, open: bool, o: Open) {
    if open {
        b.open(o);
    } else {
        b.close(o);
    }
}

/// The `>` ending the tag at the start of `s`, skipping quoted values.
fn tag_end(s: &str) -> Option<usize> {
    let mut q: Option<char> = None;
    for (i, c) in s.char_indices().skip(1) {
        match (q, c) {
            (None, '"' | '\'') => q = Some(c),
            (Some(o), c) if c == o => q = None,
            (None, '>') => return Some(i),
            (None, '<') => return None,
            _ => {}
        }
    }
    None
}

/// A quoted or bare attribute value (entities decoded).
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before_ok = at == 0 || lower[..at].ends_with(char::is_whitespace);
        let after = lower[from..].trim_start();
        if !before_ok || !after.starts_with('=') {
            continue;
        }
        let v = tag[tag.len() - after.len() + 1..].trim_start();
        let val = match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or_default(),
            _ => v
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .unwrap_or_default(),
        };
        return Some(daily_core::text::decode_entities(val).into_owned());
    }
    None
}

fn text_html(b: &mut Builder, t: &str, pre: bool) {
    let t = daily_core::text::decode_entities(t);
    if pre {
        b.inline(&t);
        return;
    }
    let mut s = String::with_capacity(t.len());
    let mut ws = false;
    for c in t.chars() {
        if c.is_whitespace() {
            if !ws {
                s.push(' ');
            }
            ws = true;
        } else {
            s.push(c);
            ws = false;
        }
    }
    b.inline(&s);
}

// --- Excerpts ----------------------------------------------------------------------

/// The first blocks of a message up to about `max` chars of text: whole
/// blocks while they fit, the last one cut with "…". Tables and code are
/// shown as their plain text.
pub fn excerpt(blocks: &[Block], max: usize) -> Vec<Block> {
    let mut left = max;
    let mut out = Vec::new();
    for b in blocks {
        if left == 0 {
            break;
        }
        let spans = match b {
            Block::Para(s) | Block::Heading(_, s) => s.clone(),
            Block::Rule => continue,
            other => vec![lit(&plain(std::slice::from_ref(other)).replace('\n', " · "))],
        };
        let (cut, used, done) = cut_spans(spans, left);
        if !cut.is_empty() {
            out.push(Block::Para(cut));
        }
        left -= used;
        if done {
            break;
        }
    }
    out
}

/// Spans up to `max` chars; (spans, chars used, was cut).
fn cut_spans(spans: Vec<Span>, max: usize) -> (Vec<Span>, usize, bool) {
    let mut out = Vec::new();
    let mut used = 0;
    for mut s in spans {
        let t = s.text.replace('\n', " ");
        let n = t.chars().count();
        if used + n <= max {
            used += n;
            s.text = t;
            out.push(s);
            continue;
        }
        let keep = max.saturating_sub(used).saturating_sub(1);
        s.text = t
            .chars()
            .take(keep)
            .collect::<String>()
            .trim_end()
            .to_owned()
            + "…";
        out.push(s);
        return (out, max, true);
    }
    (out, used, false)
}

// --- View --------------------------------------------------------------------------

fn italic(f: Font) -> Font {
    Font {
        style: font::Style::Italic,
        ..f
    }
}

fn spans_view<'a>(v: &[Span], size: f32, c: Color, base: Font) -> Element<'a, Message> {
    rich_text(styled(v, size, c, base))
        .on_link_click(Message::OpenLink)
        .size(size)
        .line_height(1.5)
        .width(Length::Fill)
        .into()
}

/// The styled iced spans of `v` (bold, italic, code, strike, links).
fn styled<'a>(
    v: &[Span],
    size: f32,
    c: Color,
    base: Font,
) -> Vec<iced::widget::text::Span<'a, String, Font>> {
    let mut out: Vec<iced::widget::text::Span<'a, String, Font>> = Vec::new();
    for s in v {
        let mut font = if s.code {
            theme::MONO.get()
        } else if s.bold {
            Font {
                weight: font::Weight::Bold,
                ..base
            }
        } else {
            base
        };
        if s.italic && !s.code {
            font = italic(font);
        }
        let mut sp = span(s.text.clone()).font(font).color(c);
        if s.code {
            sp = sp
                .color(color::TEXT)
                .size(size * 0.92)
                .background(color::SURFACE_HOVER.get())
                .padding([0.0, 3.0]);
        }
        if s.strike {
            sp = sp.strikethrough(true);
        }
        match s.link.as_deref() {
            Some(u) if crate::jobs::is_openable(u) => {
                sp = sp.color(color::ACCENT).underline(true).link(u.to_owned());
            }
            Some(u) if !s.text.contains(u.trim_start_matches("mailto:")) => {
                // Not clickable here: the address stays visible.
                out.push(sp);
                sp = span(format!(" ({u})")).font(base).color(color::TEXT_MUTED);
            }
            _ => {}
        }
        out.push(sp);
    }
    out
}

// --- One line ----------------------------------------------------------------------

/// A message as one line of inline spans (v0.10.4: the cards' result line).
/// Inline styling is kept (bold, italic, code, strike, links); blocks are
/// joined with " · " and line breaks become spaces. Where styling cannot
/// apply on one line (lists, tables, code blocks) the plain text is used, and
/// a link that cannot open keeps only its text.
pub fn line(src: &str, format: Format) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for b in parse(src, format) {
        let spans = match b {
            Block::Para(s) | Block::Heading(_, s) => s,
            Block::Rule => continue,
            other => vec![lit(
                &plain(std::slice::from_ref(&other)).replace('\n', " · ")
            )],
        };
        let spans = tidy(spans);
        if spans.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(lit(" · "));
        }
        out.extend(spans.into_iter().map(|mut s| {
            s.text = s.text.replace('\n', " ");
            if s.link
                .as_deref()
                .is_some_and(|u| !crate::jobs::is_openable(u))
            {
                s.link = None;
            }
            s
        }));
    }
    out
}

/// [`line`]'s spans on one line filling the width, cut with "…" when they
/// do not fit (the same estimate as `widgets::fit`, and clipped).
pub fn fit_line<'a>(spans: Vec<Span>, size: f32, c: Color) -> Element<'a, Message> {
    use super::widgets::{LINE, chars_for};
    container(
        iced::widget::responsive(move |area| {
            let (cut, _, _) = cut_spans(spans.clone(), chars_for(area.width, size, false));
            rich_text(styled(&cut, size, c, theme::SANS.get()))
                .on_link_click(Message::OpenLink)
                .size(size)
                .wrapping(iced::widget::text::Wrapping::None)
                .into()
        })
        .height(Length::Fixed((size * LINE).ceil())),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

fn blocks_view<'a>(blocks: &[Block], size: f32, c: Color, depth: usize) -> Element<'a, Message> {
    let mut col = Column::new().spacing(space::SM).width(Length::Fill);
    for b in blocks {
        col = col.push(block_view(b, size, c, depth));
    }
    col.into()
}

fn block_view<'a>(b: &Block, size: f32, c: Color, depth: usize) -> Element<'a, Message> {
    match b {
        Block::Para(s) => spans_view(s, size, c, theme::SANS.get()),
        Block::Heading(l, s) => {
            let (sz, f) = match l {
                1 => (size + 4.0, theme::SANS_BOLD.get()),
                2 => (size + 2.0, theme::SANS_SEMIBOLD.get()),
                _ => (size, theme::SANS_SEMIBOLD.get()),
            };
            container(spans_view(s, sz, color::TEXT.get(), f))
                .padding(iced::Padding::ZERO.top(space::XS))
                .into()
        }
        Block::List { start, items } => {
            let mut col = Column::new().spacing(space::XS);
            for (i, it) in items.iter().enumerate() {
                let marker = match start {
                    Some(n) => format!("{}.", n + i as u64),
                    None => ["•", "◦", "▪"][depth.min(2)].to_owned(),
                };
                col = col.push(
                    row![
                        text(marker)
                            .size(size)
                            .font(if start.is_some() {
                                theme::MONO
                            } else {
                                theme::SANS
                            })
                            .color(color::TEXT_MUTED)
                            .width(Length::Fixed(size * 1.6)),
                        blocks_view(it, size, c, depth + 1),
                    ]
                    .align_y(Alignment::Start),
                );
            }
            col.into()
        }
        Block::Code(code) => container(
            scrollable(
                text(code.clone())
                    .font(theme::MONO)
                    .size(size * 0.92)
                    .color(color::TEXT)
                    .wrapping(text::Wrapping::None),
            )
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .style(theme::scrollbar),
        )
        .padding([space::SM, space::MD])
        .width(Length::Fill)
        .style(theme::inset)
        .into(),
        Block::Quote(inner) => row![
            container(iced::widget::space())
                .width(Length::Fixed(2.0))
                .height(Length::Fill)
                .style(theme::quote_rail),
            blocks_view(inner, size, color::TEXT_MUTED.get(), depth),
        ]
        .spacing(space::MD)
        .height(Length::Shrink)
        .into(),
        Block::Table { head, rows } => {
            let cols = head
                .len()
                .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            let cell = |s: Option<&Vec<Span>>, f: Font, tone: Color| -> Element<'a, Message> {
                container(spans_view(
                    s.map_or(&[][..], Vec::as_slice),
                    size * 0.95,
                    tone,
                    f,
                ))
                .width(Length::FillPortion(1))
                .into()
            };
            let mut col = Column::new().spacing(space::XS);
            if !head.is_empty() {
                let mut r = Row::new().spacing(space::MD);
                for i in 0..cols {
                    r = r.push(cell(
                        head.get(i),
                        theme::SANS_SEMIBOLD.get(),
                        color::TEXT_MUTED.get(),
                    ));
                }
                col = col.push(r).push(super::pages::hline());
            }
            for rw in rows {
                let mut r = Row::new().spacing(space::MD);
                for i in 0..cols {
                    r = r.push(cell(rw.get(i), theme::SANS.get(), c));
                }
                col = col.push(r);
            }
            container(col)
                .padding([space::SM, space::MD])
                .width(Length::Fill)
                .style(theme::inset)
                .into()
        }
        Block::Rule => super::pages::hline(),
    }
}

/// Render parsed blocks at `size` in body colour `c`.
pub fn view<'a>(blocks: &[Block], size: f32, c: Color) -> Element<'a, Message> {
    if blocks.is_empty() {
        return column![].into();
    }
    blocks_view(blocks, size, c, 0)
}

/// Parse and render.
pub fn render<'a>(src: &str, format: Format, size: f32, c: Color) -> Element<'a, Message> {
    view(&parse(src, format), size, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(t: &str) -> Block {
        Block::Para(vec![lit(t)])
    }

    fn md(s: &str) -> Vec<Block> {
        parse(s, Format::Markdown)
    }

    #[test]
    fn format_defaults_to_markdown() {
        assert_eq!(Format::default(), Format::Markdown);
        assert_eq!(Format::parse("TEXT"), Some(Format::Text));
    }

    #[test]
    fn markdown_inline_styles_and_links() {
        let b = md("Plain **bold** *it* `code` ~~gone~~ [site](https://example.com)");
        let Block::Para(s) = &b[0] else {
            panic!("{b:?}")
        };
        let find = |t: &str| {
            s.iter()
                .find(|x| x.text == t)
                .unwrap_or_else(|| panic!("{t}: {s:?}"))
        };
        assert!(find("bold").bold);
        assert!(find("it").italic);
        assert!(find("code").code);
        assert!(find("gone").strike);
        assert_eq!(find("site").link.as_deref(), Some("https://example.com"));
        // A javascript: link keeps its text, loses the link.
        let b = md("[x](javascript:alert(1))");
        assert_eq!(b, vec![p("x")]);
    }

    #[test]
    fn markdown_blocks() {
        let b = md(
            "# Title\n\n## Sub\n\n- a\n  - a1\n  - a2\n- b\n\n1. one\n2. two\n\n> quoted\n\n```\nlet x = 1;\n```\n\n---",
        );
        assert_eq!(b[0], Block::Heading(1, vec![lit("Title")]));
        assert_eq!(b[1], Block::Heading(2, vec![lit("Sub")]));
        assert_eq!(
            b[2],
            Block::List {
                start: None,
                items: vec![
                    vec![
                        p("a"),
                        Block::List {
                            start: None,
                            items: vec![vec![p("a1")], vec![p("a2")]]
                        }
                    ],
                    vec![p("b")],
                ]
            }
        );
        assert_eq!(
            b[3],
            Block::List {
                start: Some(1),
                items: vec![vec![p("one")], vec![p("two")]]
            }
        );
        assert_eq!(b[4], Block::Quote(vec![p("quoted")]));
        assert_eq!(b[5], Block::Code("let x = 1;".into()));
        assert_eq!(b[6], Block::Rule);
    }

    #[test]
    fn markdown_tables() {
        let b = md("| Site | kW |\n|---|---|\n| Harbor | 1200 |\n| Depot | **900** |");
        let Block::Table { head, rows } = &b[0] else {
            panic!("{b:?}")
        };
        assert_eq!(head, &vec![vec![lit("Site")], vec![lit("kW")]]);
        assert_eq!(rows.len(), 2);
        assert!(rows[1][1][0].bold);
    }

    #[test]
    fn html_is_sanitized() {
        let b = parse(
            r#"<p onclick="steal()">Hi <b>there</b><script>alert(1)</script></p>
               <style>p{color:red}</style>
               <a href="javascript:alert(1)">bad</a> <a href="https://ok.example">good</a>
               <a href="mailto:a@example.invalid">mail</a>
               <img src="https://tracker.example/pixel.gif" onerror="x()">
               <iframe src="https://evil.example">inner</iframe>"#,
            Format::Html,
        );
        let all = format!("{b:?}");
        for gone in [
            "alert",
            "steal",
            "color:red",
            "pixel",
            "tracker",
            "evil",
            "inner",
            "onclick",
            "onerror",
            "javascript",
        ] {
            assert!(!all.contains(gone), "{gone} survived: {all}");
        }
        let Block::Para(s) = &b[0] else {
            panic!("{b:?}")
        };
        assert!(s.iter().any(|x| x.text == "there" && x.bold));
        let links: Vec<&str> = b
            .iter()
            .flat_map(|b| match b {
                Block::Para(s) => s.iter().filter_map(|x| x.link.as_deref()).collect(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(links, ["https://ok.example", "mailto:a@example.invalid"]);
    }

    #[test]
    fn html_structure() {
        let b = parse(
            "<h2>Plan</h2><ul><li>One</li><li>Two<ol><li>a</li></ol></li></ul>\
             <pre><code>x  =  1</code></pre><blockquote>q</blockquote>\
             <table><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td>1</td><td>2</td></tr></tbody></table>",
            Format::Html,
        );
        assert_eq!(b[0], Block::Heading(2, vec![lit("Plan")]));
        assert!(
            matches!(&b[1], Block::List { items, .. } if items.len() == 2 && items[1].len() == 2)
        );
        assert_eq!(b[2], Block::Code("x  =  1".into()));
        assert_eq!(b[3], Block::Quote(vec![p("q")]));
        assert_eq!(
            b[4],
            Block::Table {
                head: vec![vec![lit("A")], vec![lit("B")]],
                rows: vec![vec![vec![lit("1")], vec![lit("2")]]]
            }
        );
    }

    #[test]
    fn bullet_heuristic() {
        let want = |items: &[&str]| Block::List {
            start: None,
            items: items.iter().map(|i| vec![p(i)]).collect(),
        };
        // Inline "•" separators, with a lead-in.
        let b = md("Next steps: • Call Anna • Send the diagram • Book the visit");
        assert_eq!(
            b,
            vec![
                p("Next steps:"),
                want(&["Call Anna", "Send the diagram", "Book the visit"])
            ]
        );
        // A " - " run starting with "- ".
        assert_eq!(
            md("- one - two - three"),
            vec![want(&["one", "two", "three"])]
        );
        // Same in text format; line-start "- " lines too.
        assert_eq!(
            parse("Done:\n- a\n- b", Format::Text),
            vec![p("Done:"), want(&["a", "b"])]
        );
        assert_eq!(
            parse("x • y • z", Format::Text),
            vec![p("x"), want(&["y", "z"])]
        );
        // An ordinary hyphen is not a list.
        assert_eq!(md("Oslo - Bergen trip"), vec![p("Oslo - Bergen trip")]);
    }

    #[test]
    fn text_stays_literal() {
        let b = parse(
            "**not bold** <b>nor this</b>\nline two\n\n# not a heading",
            Format::Text,
        );
        assert_eq!(
            b,
            vec![
                p("**not bold** <b>nor this</b>\nline two"),
                p("# not a heading")
            ]
        );
    }

    #[test]
    fn excerpts_cut_with_an_ellipsis() {
        let b = md("**Short** intro.\n\n- first point\n- second point");
        let e = excerpt(&b, 200);
        assert_eq!(plain(&e), "Short intro.\n• first point · • second point");
        let e = excerpt(&md(&"word ".repeat(100)), 40);
        let t = plain(&e);
        assert!(t.ends_with('…') && t.chars().count() <= 40, "{t}");
    }

    /// A summary with paragraphs and a list survives ingest, the store and
    /// the renderer as paragraphs and a list (nothing collapses whitespace).
    #[test]
    fn line_breaks_survive_ingest_store_and_render() {
        let mut v = daily_agentlink::ingest::sample_agent();
        v["items"][0]["summary"] = serde_json::json!(
            "This week:\n\n- **24 nov:** case opened\n- **1 dec:** diagram asked for\n\nNothing else."
        );
        let b = daily_agentlink::ingest::parse_agent(&v).unwrap();
        let summary = b.items[0].summary.clone().unwrap();
        let dir = std::env::temp_dir().join(format!("nod-rich-turns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = daily_store::memory::MemoryDb::open(&dir.join("memory.sqlite")).unwrap();
        db.upsert_agent_turn(
            "m",
            "r1",
            &summary,
            Format::Markdown,
            chrono::Utc::now(),
            50,
        )
        .unwrap();
        let t = db.turns("m").unwrap().remove(0);
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(t.text, summary);
        let blocks = parse(&t.text, t.format);
        assert_eq!(blocks.len(), 3, "{blocks:?}");
        assert!(matches!(&blocks[1], Block::List { items, .. } if items.len() == 2));
    }

    /// The exact shape one agent sent: no line breaks, inline " - **date:**".
    #[test]
    fn one_line_dash_list_becomes_intro_and_items() {
        let b = parse(
            "Intro text: - **24 nov:** a - **1 dec:** b - **3 dec:** c",
            Format::Markdown,
        );
        assert_eq!(b.len(), 2, "{b:?}");
        assert_eq!(plain(&b[..1]), "Intro text:");
        let Block::List { start: None, items } = &b[1] else {
            panic!("{b:?}")
        };
        assert_eq!(items.len(), 3);
        // Bold stays bold inside the items.
        let Block::Para(sp) = &items[0][0] else {
            panic!()
        };
        assert!(sp[0].bold && sp[0].text == "24 nov:", "{sp:?}");
        assert_eq!(plain(&items[2]), "3 dec: c");
        // Plain text splits the same way.
        let t = parse("Intro text: - a - b - c", Format::Text);
        assert!(matches!(&t[1], Block::List { items, .. } if items.len() == 3));
    }

    #[test]
    fn one_line_other_markers_and_numbers() {
        let b = parse(
            "Plan: 1. call Ada 2. send rev C 3. book the survey",
            Format::Markdown,
        );
        assert!(
            matches!(&b[1], Block::List { start: Some(1), items } if items.len() == 3),
            "{b:?}"
        );
        let b = parse("Left: • the diagram • the survey", Format::Markdown);
        assert!(
            matches!(&b[1], Block::List { items, .. } if items.len() == 2),
            "{b:?}"
        );
        let b = parse("Left: * the diagram * the survey", Format::Markdown);
        assert!(
            matches!(&b[1], Block::List { items, .. } if items.len() == 2),
            "{b:?}"
        );
    }

    #[test]
    fn hyphens_and_single_dashes_are_not_lists() {
        for s in [
            "Send the e-post in 2-3 days - the operator is slow.",
            "Pages 10-12 cover the re-test; see the follow-up.",
            "It costs 5 - 10 kr, that is all.",
            "Numbers 1. and nothing more",
        ] {
            let b = parse(s, Format::Markdown);
            assert!(matches!(&b[..], [Block::Para(_)]), "{s}: {b:?}");
        }
        // With line breaks the markdown itself decides.
        let b = parse("a - b - c\nd", Format::Markdown);
        assert!(!b.iter().any(|b| matches!(b, Block::List { .. })), "{b:?}");
    }

    /// v0.10.4: one line for the cards' result: inline styles kept, blocks
    /// joined, line breaks and list markers flattened, dead links plain.
    #[test]
    fn one_line_keeps_inline_styles_and_strips_the_rest() {
        let v = line(
            "**Sent** to *Lena*: `diff` [thread](https://example.com/t)\nsecond",
            Format::Markdown,
        );
        let text: String = v.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "Sent to Lena: diff thread second");
        assert!(!text.contains('*') && !text.contains('`') && !text.contains('['));
        assert!(v.iter().any(|s| s.bold && s.text == "Sent"));
        assert!(v.iter().any(|s| s.italic && s.text == "Lena"));
        assert!(v.iter().any(|s| s.code && s.text == "diff"));
        assert!(
            v.iter()
                .any(|s| s.link.as_deref() == Some("https://example.com/t"))
        );
        // Blocks join with " · "; a list flattens to its plain text.
        let v = line("Done.\n\n- one\n- two", Format::Markdown);
        let text: String = v.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "Done. · • one · • two");
        // A link that cannot open keeps its text only, no address.
        let v = line("[run](javascript:alert(1)) ok", Format::Markdown);
        assert!(v.iter().all(|s| s.link.is_none()));
        assert!(!v.iter().any(|s| s.text.contains("javascript")));
        // Plain text stays literal.
        let v = line("a **b**", Format::Text);
        let text: String = v.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "a **b**");
        // Cut to fit: styles survive, ends in "…".
        let (cut, _, done) = cut_spans(line("**Sent** to someone far away", Format::Markdown), 10);
        assert!(done && cut[0].bold);
        assert!(cut.last().is_some_and(|s| s.text.ends_with('…')));
    }
}
