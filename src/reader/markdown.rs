//! Handoff bodies are markdown written by agents, some of which read mail and
//! web pages. Rendering treats them as hostile: raw HTML becomes text, images
//! are never emitted (an image URL is a read receipt), and a link survives
//! only with an http, https or mailto destination. Output size and table cell
//! counts are bounded so a compact body cannot expand into megabytes of HTML
//! inside the server process.

use std::collections::VecDeque;

use pulldown_cmark::{
    html, Alignment, CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd,
};

/// Upper bound on rendered HTML per handoff body. Generous for real markdown
/// (including tables and code blocks) while blocking entity-expansion and
/// table-padding amplification bombs inside a memory-capped container.
pub const MAX_RENDER_BYTES: usize = 128 * 1024;
/// Upper bound on table cells emitted per body. `pulldown-cmark` pads short
/// GFM rows to the header width (up to 262,144 cells from ~3 KB of input);
/// stopping early prevents multi-megabyte HTML and CPU amplification.
const MAX_TABLE_CELLS: usize = 2_000;
/// Upper bound on parser events inspected while building a plain-text list
/// snippet, so an empty-cell table cannot spin the parser for hundreds of
/// thousands of empty events.
const MAX_SNIPPET_EVENTS: usize = 4_096;
/// Minimum remaining budget before slicing a large text/code event instead of
/// cutting straight to the truncation notice.
const MIN_TEXT_SLICE_BYTES: usize = 64;

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH
}

fn safe_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn escaped_body_char_len(c: char) -> usize {
    match c {
        '&' => 5,       // &amp;
        '<' | '>' => 4, // &lt; / &gt;
        _ => c.len_utf8(),
    }
}

fn escaped_body_len(s: &str) -> usize {
    s.chars().map(escaped_body_char_len).sum()
}

fn escaped_attr_len(s: &str) -> usize {
    s.chars()
        .map(|c| match c {
            '&' => 5,       // &amp;
            '<' | '>' => 4, // &lt; / &gt;
            '"' => 6,       // &quot;
            '\'' => 5,      // &#39;
            _ => c.len_utf8(),
        })
        .sum()
}

fn escaped_href_len(s: &str) -> usize {
    s.bytes()
        .map(|b| match b {
            b'&' => 5,  // &amp;
            b'\'' => 6, // &#x27;
            b'a'..=b'z'
            | b'A'..=b'Z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'!'
            | b'$'
            | b'('
            | b')'
            | b'*'
            | b'+'
            | b','
            | b';'
            | b'='
            | b':'
            | b'@'
            | b'/'
            | b'?'
            | b'#'
            | b'%' => 1,
            _ => 3, // %XX percent-encoding (including non-ASCII UTF-8 bytes)
        })
        .sum()
}

fn take_escaped_prefix(s: &str, budget: usize) -> &str {
    let mut used = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let cost = escaped_body_char_len(ch);
        if used + cost > budget {
            break;
        }
        used += cost;
        end = idx + ch.len_utf8();
    }
    &s[..end]
}

fn start_tag_budget(tag: &Tag<'_>) -> usize {
    match tag {
        Tag::Link {
            dest_url, title, ..
        } => 32 + escaped_href_len(dest_url) + escaped_attr_len(title),
        Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
            let lang = info.split(' ').next().unwrap_or("");
            48 + escaped_attr_len(lang)
        }
        Tag::Table(_) => 96,
        Tag::TableHead => 0,
        _ => 32,
    }
}

fn leaf_event_budget(event: &Event<'_>) -> usize {
    match event {
        Event::Rule => 8,
        Event::SoftBreak | Event::HardBreak => 8,
        Event::TaskListMarker(_) => 48,
        Event::FootnoteReference(s) => 32 + escaped_attr_len(s),
        _ => 16,
    }
}

struct BoundedEvents<'a> {
    inner: Parser<'a>,
    dropped_links: Vec<bool>,
    open_tags: Vec<TagEnd>,
    pending: VecDeque<Event<'a>>,
    max_bytes: usize,
    used_bytes: usize,
    table_cells: usize,
    truncated: bool,
}

impl<'a> BoundedEvents<'a> {
    fn new(src: &'a str, max_bytes: usize) -> Self {
        Self {
            inner: Parser::new_ext(src, options()),
            dropped_links: Vec::new(),
            open_tags: Vec::new(),
            pending: VecDeque::new(),
            max_bytes,
            used_bytes: 0,
            table_cells: 0,
            truncated: false,
        }
    }

    fn begin_truncation(&mut self) {
        self.truncated = true;
        while let Some(end) = self.open_tags.pop() {
            self.pending.push_back(Event::End(end));
        }
        self.pending.push_back(Event::Start(Tag::Paragraph));
        self.pending.push_back(Event::Start(Tag::Emphasis));
        self.pending
            .push_back(Event::Text(CowStr::Borrowed("… (truncated for display)")));
        self.pending.push_back(Event::End(TagEnd::Emphasis));
        self.pending.push_back(Event::End(TagEnd::Paragraph));
    }
}

impl<'a> Iterator for BoundedEvents<'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(ev) = self.pending.pop_front() {
            return Some(ev);
        }
        if self.truncated {
            return None;
        }
        loop {
            let raw = self.inner.next()?;
            let event = match raw {
                Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
                Event::Start(Tag::Link {
                    link_type,
                    ref dest_url,
                    ..
                }) => {
                    // `<ops@example.com>` arrives as a bare address; the writer adds
                    // the `mailto:` itself.
                    let drop = link_type != LinkType::Email && !safe_url(dest_url);
                    self.dropped_links.push(drop);
                    if drop {
                        continue;
                    }
                    raw
                }
                Event::End(TagEnd::Link) => {
                    if self.dropped_links.pop().unwrap_or(true) {
                        continue;
                    }
                    raw
                }
                // Column alignment is written as an inline style, which the response
                // policy refuses; drop it rather than have the browser report it.
                Event::Start(Tag::Table(columns)) => {
                    Event::Start(Tag::Table(vec![Alignment::None; columns.len()]))
                }
                // The alt text between these two stays, as plain text.
                Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => continue,
                other => other,
            };

            if matches!(event, Event::Start(Tag::TableCell)) {
                if self.table_cells >= MAX_TABLE_CELLS {
                    self.begin_truncation();
                    return self.pending.pop_front();
                }
                self.table_cells += 1;
            }

            match event {
                Event::Text(t) => {
                    let cost = escaped_body_len(&t);
                    if self.used_bytes.saturating_add(cost) > self.max_bytes {
                        let remaining = self.max_bytes.saturating_sub(self.used_bytes);
                        if remaining >= MIN_TEXT_SLICE_BYTES {
                            let prefix = take_escaped_prefix(&t, remaining);
                            if !prefix.is_empty() {
                                self.pending
                                    .push_back(Event::Text(CowStr::from(prefix.to_string())));
                            }
                        }
                        self.begin_truncation();
                        return self.pending.pop_front();
                    }
                    self.used_bytes += cost;
                    return Some(Event::Text(t));
                }
                Event::Code(t) => {
                    let cost = 13 + escaped_body_len(&t);
                    if self.used_bytes.saturating_add(cost) > self.max_bytes {
                        let remaining = self.max_bytes.saturating_sub(self.used_bytes);
                        if remaining >= MIN_TEXT_SLICE_BYTES + 13 {
                            let prefix = take_escaped_prefix(&t, remaining - 13);
                            if !prefix.is_empty() {
                                self.pending
                                    .push_back(Event::Code(CowStr::from(prefix.to_string())));
                            }
                        }
                        self.begin_truncation();
                        return self.pending.pop_front();
                    }
                    self.used_bytes += cost;
                    return Some(Event::Code(t));
                }
                Event::Start(tag) => {
                    let cost = start_tag_budget(&tag);
                    if self.used_bytes.saturating_add(cost) > self.max_bytes {
                        self.begin_truncation();
                        return self.pending.pop_front();
                    }
                    self.used_bytes += cost;
                    self.open_tags.push(tag.to_end());
                    return Some(Event::Start(tag));
                }
                Event::End(end) => {
                    self.open_tags.pop();
                    return Some(Event::End(end));
                }
                other => {
                    let cost = leaf_event_budget(&other);
                    if self.used_bytes.saturating_add(cost) > self.max_bytes {
                        self.begin_truncation();
                        return self.pending.pop_front();
                    }
                    self.used_bytes += cost;
                    return Some(other);
                }
            }
        }
    }
}

/// Render a handoff body to HTML that carries no markup of its author's,
/// bounded to `MAX_RENDER_BYTES`.
pub fn render(src: &str) -> String {
    render_bounded(src, MAX_RENDER_BYTES)
}

/// Render a handoff body to HTML within a caller-supplied byte budget,
/// closing any open tags cleanly if the budget is reached.
pub fn render_bounded(src: &str, max_bytes: usize) -> String {
    let cap = (src.len() + src.len() / 2).min(max_bytes.saturating_add(256));
    let mut out = String::with_capacity(cap);
    html::push_html(&mut out, BoundedEvents::new(src, max_bytes));
    out
}

/// The first `max` characters of a body as plain text, for a list row.
pub fn snippet(src: &str, max: usize) -> String {
    let mut out = String::new();
    for event in Parser::new_ext(src, options()).take(MAX_SNIPPET_EVENTS) {
        match event {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::End(_)
                if !out.ends_with(' ') && !out.is_empty() =>
            {
                out.push(' ');
            }
            _ => {}
        }
        if out.chars().count() > max {
            break;
        }
    }
    let trimmed = out.trim_end();
    if trimmed.chars().count() <= max {
        return trimmed.to_string();
    }
    let mut cut: String = trimmed.chars().take(max).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_html_is_escaped_not_emitted() {
        let html = render("hello <script>alert(1)</script>\n\n<div onclick=\"x()\">block</div>");
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<div"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(html.contains("&lt;div"), "{html}");
    }

    #[test]
    fn script_and_data_links_lose_their_anchor_but_keep_their_text() {
        for dest in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            " javascript:alert(1)",
            "data:text/html,x",
            "vbscript:x",
            "/open",
            "#m-1",
        ] {
            let html = render(&format!("[click me]({dest})"));
            assert!(!html.contains("<a"), "{dest} kept an anchor: {html}");
            assert!(html.contains("click me"), "{html}");
        }
    }

    #[test]
    fn web_and_mail_links_survive() {
        let html = render(
            "[pr](https://example.com/pull/1), <mailto:ops@example.com> and <dev@example.com>",
        );
        assert!(html.contains(r#"href="mailto:dev@example.com""#), "{html}");
        assert!(
            html.contains(r#"<a href="https://example.com/pull/1">pr</a>"#),
            "{html}"
        );
        assert!(html.contains(r#"href="mailto:ops@example.com""#), "{html}");
    }

    #[test]
    fn images_are_never_emitted() {
        let html = render("![proof](https://tracker.example/pixel.png) [![a](https://x.example/i)](https://example.com)");
        assert!(!html.contains("<img"), "{html}");
        assert!(!html.contains("pixel.png"), "{html}");
        assert!(html.contains("proof"), "{html}");
        assert!(
            html.contains(r#"<a href="https://example.com">a</a>"#),
            "{html}"
        );
    }

    #[test]
    fn tables_and_code_render() {
        let html = render("| a | b |\n|:--|--:|\n| 1 | 2 |\n\n```\nlet x = \"<b>\";\n```");
        assert!(html.contains("<table>"), "{html}");
        assert!(!html.contains("style="), "{html}");
        assert!(html.contains("&lt;b&gt;"), "{html}");
    }

    #[test]
    fn table_amplification_is_bounded_with_balanced_tags() {
        // 512 header columns x 512 short rows would otherwise expand in
        // pulldown-cmark to 262,144 cells (~2.36 MB of HTML) from ~3 KB input.
        let header = format!("|{}\n", "a|".repeat(512));
        let sep = format!("|{}\n", "-|".repeat(512));
        let rows = "|x|\n".repeat(512);
        let bomb = format!("{header}{sep}{rows}");
        assert!(bomb.len() < 5000);

        let html = render(&bomb);
        assert!(
            html.contains("<table>"),
            "fixture must parse as a GFM table"
        );
        assert!(
            html.len() < 64 * 1024,
            "table bomb expanded to {} bytes",
            html.len()
        );
        assert!(html.contains("</table>"), "table must close cleanly");
        assert!(html.contains("truncated for display"));
        assert_eq!(
            html.matches("<table>").count(),
            html.matches("</table>").count()
        );
        assert_eq!(html.matches("<tr>").count(), html.matches("</tr>").count());
        assert_eq!(html.matches("<td>").count(), html.matches("</td>").count());
        assert_eq!(html.matches("<th>").count(), html.matches("</th>").count());

        // snippet() must also finish quickly on the same empty-cell table.
        let snip = snippet(&bomb, 160);
        assert!(!snip.is_empty());
    }

    #[test]
    fn entity_expansion_respects_byte_budget_and_closes_tags() {
        // 100 KB of '&' expands 5x into &amp; in body text if unbounded.
        let src = format!("**{}**", "&".repeat(100_000));
        let html = render(&src);
        assert!(
            html.len() <= MAX_RENDER_BYTES + 256,
            "expanded to {} bytes",
            html.len()
        );
        assert!(
            html.contains("</strong></p>"),
            "open tags must unwind cleanly"
        );
        assert!(html.contains("truncated for display"));

        // Caller-supplied tight budget (used for page-wide thread caps).
        let tight = render_bounded(&src, 1024);
        assert!(
            tight.len() <= 1024 + 256,
            "tight expanded to {}",
            tight.len()
        );
        assert!(tight.contains("</strong></p>"));
        assert!(tight.contains("truncated for display"));

        // Attribute and href escaping (apostrophes -> &#x27;/&#39;, non-ASCII
        // -> %XX) must also stay inside MAX_RENDER_BYTES.
        let apostrophe_href = format!("[x](https://example.com/{})", "'".repeat(90_000));
        let non_ascii_href = format!("[x](https://example.com/{})", "é".repeat(45_000));
        let apostrophe_title = format!("[x](https://example.com \"{}\")", "'".repeat(90_000));
        let apostrophe_lang = format!("```{}\ncode\n```", "'".repeat(90_000));
        for (label, case) in [
            ("apostrophe href", apostrophe_href),
            ("non-ASCII href", non_ascii_href),
            ("apostrophe title", apostrophe_title),
            ("apostrophe fenced lang", apostrophe_lang),
        ] {
            let rendered = render(&case);
            assert!(
                rendered.len() <= MAX_RENDER_BYTES + 256,
                "{label} expanded to {} bytes",
                rendered.len()
            );
            assert!(
                rendered.contains("truncated for display"),
                "{label} should hit truncation budget"
            );
        }
    }

    #[test]
    fn snippet_is_plain_text_and_bounded() {
        let s = snippet(
            "## Done so far\n\nI accepted `01a1d5cc`, **which** goes with [this](https://x.example).",
            40,
        );
        assert!(
            !s.contains('#') && !s.contains('*') && !s.contains('`'),
            "{s}"
        );
        assert!(s.starts_with("Done so far I accepted 01a1d5cc"), "{s}");
        assert!(s.ends_with('…') && s.chars().count() <= 41, "{s}");
        assert_eq!(snippet("short", 40), "short");
        assert_eq!(snippet("", 40), "");
    }
}
