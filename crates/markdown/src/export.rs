//! Self-contained HTML export.
//!
//! [`to_html`] renders a GFM fragment, [`to_html_document`] wraps it in a
//! standalone document with a built-in light/dark stylesheet, and
//! [`to_html_themed`] lets the caller supply the application's palette.

use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd, html};

/// Colour palette for themed HTML export.
///
/// Each value is a CSS colour (for example `#1f2328` or `rgb(31 35 40)`) and is
/// injected as one custom property: `--bg`, `--fg`, `--accent` and `--code-bg`.
#[derive(Debug, Clone, Copy)]
pub struct HtmlPalette {
    /// Page background (`--bg`).
    pub background: &'static str,
    /// Body text (`--fg`).
    pub text: &'static str,
    /// Links and blockquote rules (`--accent`).
    pub accent: &'static str,
    /// Inline code and code blocks (`--code-bg`).
    pub code_background: &'static str,
}

impl Default for HtmlPalette {
    fn default() -> Self {
        Self {
            background: "#ffffff",
            text: "#1f2328",
            accent: "#0969da",
            code_background: "#f6f8fa",
        }
    }
}

/// Renders markdown as an HTML fragment with GFM tables, strikethrough, task
/// lists, and GitHub-style blockquote alerts.
pub fn to_html_gfm(markdown: &str) -> String {
    let mut out = String::new();
    push_body_with_options(&mut out, markdown, gfm_options());
    out
}

/// Renders markdown as an HTML fragment with the export extensions, including
/// footnotes in addition to GFM.
pub fn to_html(markdown: &str) -> String {
    let mut out = String::new();
    push_body(&mut out, markdown);
    out
}

/// Renders markdown as a standalone HTML5 document.
///
/// The embedded stylesheet uses the default light palette and switches colours
/// with `@media (prefers-color-scheme: dark)`.
pub fn to_html_document(markdown: &str, title: &str) -> String {
    document(markdown, title, &HtmlPalette::default(), true)
}

/// Renders markdown as a standalone HTML5 document using `palette`.
///
/// Unlike [`to_html_document`] there is no automatic dark-mode override: the
/// caller already picked the colours, so the palette always wins.
pub fn to_html_themed(markdown: &str, title: &str, palette: &HtmlPalette) -> String {
    document(markdown, title, palette, false)
}

fn gfm_options() -> Options {
    crate::gfm_options()
}

fn export_options() -> Options {
    gfm_options() | Options::ENABLE_FOOTNOTES
}

fn push_body(out: &mut String, markdown: &str) {
    push_body_with_options(out, markdown, export_options());
}

fn push_body_with_options(out: &mut String, markdown: &str, options: Options) {
    let parser = Parser::new_ext(markdown, options);
    let mut events = Vec::new();
    let mut alignments = Vec::new();
    let mut table_cell = 0;
    let mut table_head = false;
    let mut table_body = false;
    let mut in_image_alt = false;

    for event in parser {
        match event {
            Event::Start(Tag::Table(table_alignments)) => {
                alignments = table_alignments;
                table_cell = 0;
                table_head = true;
                table_body = false;
                events.push(raw_event("<table>\n"));
            }
            Event::Start(Tag::TableHead) => {
                table_cell = 0;
                events.push(raw_event("<thead>\n<tr>\n"));
            }
            Event::Start(Tag::TableRow) => {
                table_cell = 0;
                if table_head {
                    events.push(raw_event("<tr>\n"));
                } else {
                    if !table_body {
                        table_body = true;
                        events.push(raw_event("<tbody>\n"));
                    }
                    events.push(raw_event("<tr>\n"));
                }
            }
            Event::Start(Tag::TableCell) => {
                let tag = if table_head { "th" } else { "td" };
                let mut html = format!("<{tag}");
                let alignment = alignments
                    .get(table_cell)
                    .and_then(|alignment| match alignment {
                        Alignment::Left => Some("left"),
                        Alignment::Center => Some("center"),
                        Alignment::Right => Some("right"),
                        Alignment::None => None,
                    });
                if let Some(alignment) = alignment {
                    html.push_str(&format!(" align=\"{alignment}\""));
                }
                html.push('>');
                events.push(raw_event(html));
            }
            Event::End(TagEnd::TableCell) => {
                let tag = if table_head { "th" } else { "td" };
                events.push(raw_event(format!("</{tag}>\n")));
                table_cell += 1;
            }
            Event::End(TagEnd::TableRow) => events.push(raw_event("</tr>\n")),
            Event::End(TagEnd::TableHead) => {
                table_head = false;
                events.push(raw_event("</tr>\n</thead>\n"));
            }
            Event::End(TagEnd::Table) => {
                if table_body {
                    events.push(raw_event("</tbody>\n"));
                }
                events.push(raw_event("</table>\n"));
            }
            event @ Event::Start(Tag::HtmlBlock) => {
                if matches!(events.last(), Some(Event::Start(Tag::Item))) {
                    events.push(raw_event("\n"));
                }
                events.push(event);
            }
            Event::TaskListMarker(checked) => {
                let input = if checked {
                    "<input checked=\"\" disabled=\"\" type=\"checkbox\"> "
                } else {
                    "<input disabled=\"\" type=\"checkbox\"> "
                };
                events.push(raw_event(input));
            }
            Event::Code(code) if !in_image_alt && code.contains('"') => {
                events.push(raw_event("<code>"));
                events.push(raw_event(escape_gfm_text(&code)));
                events.push(raw_event("</code>"));
            }
            event @ Event::Start(Tag::Image { .. }) => {
                in_image_alt = true;
                events.push(event);
            }
            event @ Event::End(TagEnd::Image) => {
                in_image_alt = false;
                events.push(event);
            }
            event => events.push(event),
        }
    }

    html::push_html(out, finish_events(events).into_iter());
}

fn raw_event<'a>(html: impl Into<String>) -> Event<'a> {
    Event::InlineHtml(html.into().into())
}

/// Normalizes the event stream to what the GFM reference output expects:
///
/// - directly nested `<strong>` tags collapse into one (`****foo****`),
/// - plain text gains GitHub's autolink literals,
/// - raw HTML passes through the tagfilter (`<title>` is escaped).
fn finish_events(events: Vec<Event<'_>>) -> Vec<Event<'_>> {
    // pulldown-cmark splits text at potential delimiters; the reference
    // renderer sees one text node, and autolink boundaries depend on that.
    let mut merged: Vec<Event<'_>> = Vec::with_capacity(events.len());
    for event in events {
        if let Event::Text(text) = &event
            && let Some(Event::Text(previous)) = merged.last_mut()
        {
            let mut combined = previous.to_string();
            combined.push_str(text);
            *previous = combined.into();
        } else {
            merged.push(event);
        }
    }
    let events = merged;
    let mut out = Vec::with_capacity(events.len());
    let mut link_depth = 0usize;
    let mut code_depth = 0usize;
    let mut in_image_alt = false;
    // The GFM reference renderer never nests `<strong>`: `****foo****` renders
    // as one `<strong>foo</strong>`, while nested `<em>` stays nested. Only a
    // direct `<strong>` parent collapses, so `<strong><em><strong>` is kept.
    let mut strong_stack: Vec<bool> = Vec::new();
    // Adjacent `Text` events were merged above, so each remaining one is a
    // whole text node. GitHub's literal autolinks are scanned per text node:
    // any other event (line break, inline code/HTML, a table cell's rewritten
    // tags) ends the previous node, so the next text starts at a boundary.
    for event in events {
        match &event {
            Event::Start(tag) => {
                let strong = matches!(tag, Tag::Strong);
                let nested = strong && strong_stack.last() == Some(&true);
                strong_stack.push(strong);
                if nested {
                    continue;
                }
            }
            Event::End(TagEnd::Strong) => {
                let nested = strong_stack.pop() == Some(true) && strong_stack.last() == Some(&true);
                if nested {
                    continue;
                }
            }
            Event::End(_) => {
                strong_stack.pop();
            }
            _ => {}
        }
        match event {
            Event::Start(Tag::Link { .. }) => {
                link_depth += 1;
                out.push(event);
            }
            Event::End(TagEnd::Link) => {
                link_depth = link_depth.saturating_sub(1);
                out.push(event);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                code_depth += 1;
                out.push(event);
            }
            Event::End(TagEnd::CodeBlock) => {
                code_depth = code_depth.saturating_sub(1);
                out.push(event);
            }
            Event::Start(Tag::Image { .. }) => {
                in_image_alt = true;
                out.push(event);
            }
            Event::End(TagEnd::Image) => {
                in_image_alt = false;
                out.push(event);
            }
            Event::Text(text) if link_depth == 0 && code_depth == 0 && !in_image_alt => {
                push_autolinks(&mut out, &text);
            }
            Event::Text(text) => {
                if text.contains('"') {
                    out.push(raw_event(escape_gfm_text(&text)));
                } else {
                    out.push(Event::Text(text));
                }
            }
            Event::Html(html) => out.push(Event::Html(tagfilter(&html).into())),
            Event::InlineHtml(html) => {
                let html = tagfilter(&html);
                out.push(Event::InlineHtml(html.into()));
            }
            event => out.push(event),
        }
    }
    out
}

/// Tags GitHub's tagfilter escapes wherever they appear as raw HTML.
const FILTERED_TAGS: [&str; 9] = [
    "title",
    "textarea",
    "style",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "script",
    "plaintext",
];

/// Escapes the opening `<` of disallowed raw HTML tags, keeping the rest.
fn tagfilter(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut rest = 0;
    while let Some(open) = lower[rest..].find('<').map(|at| at + rest) {
        out.push_str(&html[rest..open]);
        let after = &lower[open + 1..];
        let filtered = FILTERED_TAGS.iter().any(|tag| {
            after.strip_prefix(tag).is_some_and(|tail| {
                tail.chars()
                    .next()
                    .is_some_and(|next| next.is_whitespace() || matches!(next, '>' | '/'))
            })
        });
        out.push_str(if filtered { "&lt;" } else { "<" });
        rest = open + 1;
    }
    out.push_str(&html[rest..]);
    out
}

/// Pushes text, escaping quotes the way the reference renderer does.
fn push_text<'a>(out: &mut Vec<Event<'a>>, text: &str) {
    if text.is_empty() {
        return;
    }
    if text.contains('"') {
        out.push(raw_event(escape_gfm_text(text)));
    } else {
        out.push(Event::Text(text.to_string().into()));
    }
}

/// Splits one text event into plain text and GFM autolink literals.
fn push_autolinks<'a>(out: &mut Vec<Event<'a>>, text: &str) {
    let mut prev: Option<char> = None;
    let mut rest = text;
    while let Some(link) = next_autolink(rest, prev) {
        push_text(out, &rest[..link.start]);
        out.push(raw_event(format!(
            "<a href=\"{}\">",
            escape_gfm_text(&link.href)
        )));
        push_text(out, &rest[link.start..link.end]);
        out.push(raw_event("</a>"));
        prev = rest[..link.end].chars().next_back();
        rest = &rest[link.end..];
    }
    push_text(out, rest);
}

struct AutoLink {
    start: usize,
    end: usize,
    href: String,
}

/// Finds the next autolink literal: `www.`, `http(s)://`, `ftp://` or an email.
fn next_autolink(text: &str, mut prev: Option<char>) -> Option<AutoLink> {
    for (at, c) in text.char_indices() {
        let boundary = prev.is_none_or(|p| p.is_whitespace() || matches!(p, '*' | '_' | '~' | '('));
        prev = Some(c);
        if !boundary {
            continue;
        }
        let rest = &text[at..];
        let Some(link) = match_url(rest, &["www."], true)
            .or_else(|| match_url(rest, &["http://", "https://", "ftp://"], false))
            .or_else(|| email_at(rest))
        else {
            continue;
        };
        return Some(AutoLink {
            start: at + link.start,
            end: at + link.end,
            href: link.href,
        });
    }
    None
}

/// A `www.`/scheme URL starting at the beginning of `text`, if any.
fn match_url(text: &str, prefixes: &[&str], scheme_less: bool) -> Option<AutoLink> {
    let prefix = prefixes.iter().find(|prefix| text.starts_with(**prefix))?;
    let length = text
        .find(|c: char| c.is_whitespace() || c == '<')
        .unwrap_or(text.len());
    let url = trim_url(&text[..length]);
    if url.len() <= prefix.len() {
        return None;
    }
    Some(AutoLink {
        start: 0,
        end: url.len(),
        href: if scheme_less {
            format!("http://{url}")
        } else {
            url.to_string()
        },
    })
}

/// An email address at the beginning of `text`, if any.
fn email_at(text: &str) -> Option<AutoLink> {
    let local = text
        .find(|c: char| !matches!(c, '.' | '-' | '_' | '+') && !c.is_ascii_alphanumeric())
        .unwrap_or(text.len());
    let domain_start = text[local..].strip_prefix('@')?;
    let domain = domain_start
        .find(|c: char| !matches!(c, '.' | '-' | '_') && !c.is_ascii_alphanumeric())
        .unwrap_or(domain_start.len());
    if domain_start[..domain].ends_with(['-', '_']) {
        return None;
    }
    let email = trim_url(&text[..local + 1 + domain]);
    let domain = &email[local + 1..];
    if local == 0 || !domain.contains('.') || domain.starts_with('.') {
        return None;
    }
    Some(AutoLink {
        start: 0,
        end: email.len(),
        href: format!("mailto:{email}"),
    })
}

/// Trims trailing punctuation, unbalanced `)` and a trailing entity.
fn trim_url(url: &str) -> &str {
    let mut end = url.len();
    loop {
        let slice = &url[..end];
        let Some(last) = slice.chars().next_back() else {
            break;
        };
        if matches!(last, '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~') {
            end -= last.len_utf8();
        } else if last == ')' && slice.matches(')').count() > slice.matches('(').count() {
            end -= 1;
        } else if last == ';'
            && let Some(ampersand) = slice.rfind('&')
            && {
                let entity = &slice[ampersand + 1..slice.len() - 1];
                !entity.is_empty()
                    && entity
                        .trim_start_matches('#')
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric())
            }
        {
            end = ampersand;
        } else {
            break;
        }
    }
    &url[..end]
}

fn escape_gfm_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Wraps the rendered body in a document.
///
/// `auto_dark` adds the `prefers-color-scheme` override on top of `palette`.
fn document(markdown: &str, title: &str, palette: &HtmlPalette, auto_dark: bool) -> String {
    let title = escape_html(title);
    let mut out = String::with_capacity(markdown.len() + 4096);
    out.push_str("<!DOCTYPE html>\n<html>\n<head>\n");
    out.push_str("  <meta charset=\"utf-8\">\n");
    out.push_str("  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str(&format!("  <title>{title}</title>\n"));
    push_style(&mut out, palette, auto_dark);
    out.push_str("</head>\n<body>\n");
    push_body(&mut out, markdown);
    out.push_str("</body>\n</html>\n");
    out
}

fn push_style(out: &mut String, palette: &HtmlPalette, auto_dark: bool) {
    out.push_str("  <style>\n    :root {\n");
    if auto_dark {
        out.push_str("      color-scheme: light dark;\n");
    }
    for (name, value) in [
        ("--bg", palette.background),
        ("--fg", palette.text),
        ("--accent", palette.accent),
        ("--code-bg", palette.code_background),
    ] {
        let value = css_value(value);
        out.push_str(&format!("      {name}: {value};\n"));
    }
    out.push_str("    }\n");
    if auto_dark {
        out.push_str(DARK_SCHEME);
    }
    out.push_str(BASE_CSS);
    out.push_str("  </style>\n");
}

/// Escapes text for HTML element content and quoted attributes.
fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Keeps a palette value inside its custom-property declaration.
///
/// Only characters used by ordinary CSS colour tokens survive, so a value can
/// never close the declaration, the rule or the `<style>` element.
fn css_value(value: &str) -> String {
    value
        .chars()
        .filter(|&c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '#' | '(' | ')' | ',' | '.' | '%' | '-' | '_' | ' ' | '/')
        })
        .collect()
}

const DARK_SCHEME: &str = r#"    @media (prefers-color-scheme: dark) {
      :root {
        --bg: #0d1117;
        --fg: #e6edf3;
        --accent: #58a6ff;
        --code-bg: #161b22;
      }
    }

"#;

const BASE_CSS: &str = r#"    * {
      box-sizing: border-box;
    }

    html {
      -webkit-text-size-adjust: 100%;
    }

    body {
      max-width: 46rem;
      margin: 0 auto;
      padding: 2rem 1.25rem 4rem;
      background: var(--bg);
      color: var(--fg);
      font-family: system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue",
        Arial, "Noto Sans", sans-serif;
      font-size: 16px;
      line-height: 1.65;
      overflow-wrap: break-word;
    }

    h1,
    h2,
    h3,
    h4,
    h5,
    h6 {
      margin: 1.8em 0 0.6em;
      line-height: 1.25;
    }

    h1 { font-size: 2em; }
    h2 { font-size: 1.5em; }
    h3 { font-size: 1.25em; }

    p, ul, ol, table, pre, blockquote { margin: 0 0 1rem; }

    a { color: var(--accent); }

    ul, ol { padding-left: 1.6em; }

    li { margin: 0.25em 0; }

    li:has(> input[type="checkbox"]) { list-style: none; }

    li > input[type="checkbox"] { margin-right: 0.5em; }

    blockquote {
      margin: 1.25rem 0;
      padding: 0.25rem 1rem;
      border-left: 0.25rem solid var(--accent);
      opacity: 0.9;
    }

    code, kbd, samp, pre {
      font-family: ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas,
        "Liberation Mono", monospace;
      font-size: 0.9em;
    }

    code {
      padding: 0.15em 0.35em;
      background: var(--code-bg);
      border-radius: 4px;
    }

    pre {
      padding: 1rem;
      background: var(--code-bg);
      border-radius: 8px;
      overflow-x: auto;
      line-height: 1.45;
    }

    pre code {
      padding: 0;
      background: none;
      font-size: 1em;
    }

    table {
      display: block;
      max-width: 100%;
      overflow-x: auto;
      border-collapse: collapse;
    }

    th, td {
      padding: 0.45rem 0.7rem;
      border: 1px solid var(--code-bg);
    }

    th {
      background: var(--code-bg);
      text-align: left;
    }

    img { max-width: 100%; height: auto; }

    hr {
      margin: 2rem 0;
      border: 0;
      border-top: 1px solid var(--code-bg);
    }

    .footnote-definition {
      margin-top: 2rem;
      font-size: 0.9em;
      opacity: 0.85;
    }
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_heading_paragraph_emphasis_and_link() {
        let html = to_html(
            "# Title\n\nA paragraph with *emphasis*, **strong** and [a link](https://example.com).",
        );
        assert!(html.contains("<h1>Title</h1>"), "{html}");
        assert!(
            html.contains("<p>A paragraph with <em>emphasis</em>"),
            "{html}"
        );
        assert!(html.contains("<strong>strong</strong>"), "{html}");
        assert!(
            html.contains("<a href=\"https://example.com\">a link</a>"),
            "{html}"
        );
    }

    #[test]
    fn renders_tables() {
        let html = to_html("| a | b |\n| --- | --- |\n| 1 | 2 |");
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("<th>a</th>"), "{html}");
        assert!(html.contains("<td>1</td>"), "{html}");
    }

    #[test]
    fn renders_task_lists() {
        let html = to_html("- [x] done\n- [ ] todo");
        assert!(
            html.contains("<input checked=\"\" disabled=\"\" type=\"checkbox\">"),
            "{html}"
        );
        assert!(
            html.contains("<input disabled=\"\" type=\"checkbox\">"),
            "{html}"
        );
    }

    #[test]
    fn renders_gfm_extensions() {
        assert!(to_html("~~gone~~").contains("<del>gone</del>"));
        let footnotes = to_html("Text[^1]\n\n[^1]: note");
        assert!(footnotes.contains("footnote-reference"), "{footnotes}");
        assert!(footnotes.contains("footnote-definition"), "{footnotes}");
    }

    #[test]
    fn document_is_standalone_html5() {
        let doc = to_html_document("hello", "Hello");
        assert!(doc.starts_with("<!DOCTYPE html>"), "{doc}");
        assert!(doc.contains("<meta charset=\"utf-8\">"), "{doc}");
        assert!(
            doc.contains("<meta name=\"viewport\" content=\"width=device-width"),
            "{doc}"
        );
        assert!(doc.contains("@media (prefers-color-scheme: dark)"), "{doc}");
        assert!(doc.contains("<p>hello</p>"), "{doc}");
    }

    #[test]
    fn escapes_document_title() {
        let doc = to_html_document("hi", "<b> & \"quoted\" 'single'");
        assert!(
            doc.contains("<title>&lt;b&gt; &amp; &quot;quoted&quot; &#39;single&#39;</title>"),
            "{doc}"
        );
        assert!(!doc.contains("<b>"), "{doc}");
    }

    #[test]
    fn injects_palette_as_css_variables() {
        let palette = HtmlPalette {
            background: "#101418",
            text: "#e8eaed",
            accent: "#8ab4f8",
            code_background: "#202428",
        };
        let doc = to_html_themed("text", "themed", &palette);
        for expected in [
            "--bg: #101418;",
            "--fg: #e8eaed;",
            "--accent: #8ab4f8;",
            "--code-bg: #202428;",
        ] {
            assert!(doc.contains(expected), "missing {expected} in {doc}");
        }
        assert!(doc.contains("<p>text</p>"), "{doc}");
    }

    #[test]
    fn palette_values_cannot_escape_the_style_element() {
        let palette = HtmlPalette {
            background: "red; } </style><script>alert(1)</script>",
            ..HtmlPalette::default()
        };
        let doc = to_html_themed("x", "t", &palette);
        assert!(!doc.contains("<script>"), "{doc}");
        assert!(!doc.contains("</style><script>"), "{doc}");
        assert!(doc.contains("--bg: red"), "{doc}");
    }

    #[test]
    fn escapes_code_blocks() {
        let html = to_html("```html\n<script>alert(\"x\")</script> & <b>\n```");
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(html.contains("&amp;"), "{html}");
        assert!(!html.contains("<script>"), "{html}");
    }

    #[test]
    fn autolinks_gfm_literals() {
        let html = to_html_gfm("Visit www.example.com or https://example.com/a?b=1&c=2.");
        assert!(
            html.contains("<a href=\"http://www.example.com\">www.example.com</a>"),
            "{html}"
        );
        assert!(
            html.contains("<a href=\"https://example.com/a?b=1&amp;c=2\">"),
            "{html}"
        );
    }

    #[test]
    fn autolinks_trim_trailing_punctuation_and_balance_parens() {
        let html = to_html_gfm("See (www.example.com/a(b)), ok.");
        assert!(
            html.contains("<a href=\"http://www.example.com/a(b)\">www.example.com/a(b)</a>"),
            "{html}"
        );
    }

    #[test]
    fn autolinks_emails() {
        let html = to_html_gfm("Mail me@example.com now");
        assert!(
            html.contains("<a href=\"mailto:me@example.com\">me@example.com</a>"),
            "{html}"
        );
    }

    #[test]
    fn autolinks_literals_after_soft_and_hard_breaks() {
        let cases = [
            (
                "line one\nhttps://next-line.example",
                "https://next-line.example",
            ),
            ("line one  \nhttps://hard.example", "https://hard.example"),
            (
                "- line one\n  www.in-list.example",
                "http://www.in-list.example",
            ),
            (
                "> line one\n> mail@quote.example",
                "mailto:mail@quote.example",
            ),
        ];
        for (markdown, href) in cases {
            let html = to_html_gfm(markdown);
            assert!(
                html.contains(&format!("<a href=\"{href}\">")),
                "{markdown:?} rendered as {html}"
            );
        }
        // A literal glued to preceding text in the same text node is still
        // rejected, while an inline code span ends that text node.
        let glued = to_html_gfm("wordhttps://glued.example");
        assert!(!glued.contains("<a "), "{glued}");
        let after_code = to_html_gfm("see `code`www.after-code.example");
        assert!(
            after_code.contains("<a href=\"http://www.after-code.example\">"),
            "{after_code}"
        );
    }

    #[test]
    fn autolinks_literals_inside_table_cells() {
        let markdown = "| https://head.example | b |\n| --- | --- |\n| https://literal.example | www.literal.example |\n| mail@cell.example | https://second-row.example |";
        let html = to_html_gfm(markdown);
        for href in [
            "https://head.example",
            "https://literal.example",
            "http://www.literal.example",
            "mailto:mail@cell.example",
            "https://second-row.example",
        ] {
            assert!(
                html.contains(&format!("<a href=\"{href}\">")),
                "missing {href} in {html}"
            );
        }
        assert!(
            to_html(markdown).contains("<a href=\"https://literal.example\">"),
            "{markdown}"
        );
    }

    #[test]
    fn autolinks_skip_code_and_link_text() {
        let html = to_html_gfm("`www.example.com` [www.example.com](https://target.example)");
        assert!(!html.contains("href=\"http://www.example.com\""), "{html}");
        assert!(
            html.contains("<a href=\"https://target.example\">www.example.com</a>"),
            "{html}"
        );
    }

    #[test]
    fn tagfilters_inline_html() {
        let html = to_html_gfm("a <title> b <script> c");
        assert!(html.contains("&lt;title>"), "{html}");
        assert!(html.contains("&lt;script>"), "{html}");
        assert!(!html.contains("<title>"), "{html}");
    }

    #[test]
    fn tagfilters_html_blocks() {
        let html = to_html_gfm(
            "<strong> <title> <style> <em>\n\n<blockquote>\n  <xmp> is disallowed.  <XMP> is also disallowed.\n</blockquote>\n",
        );
        assert_eq!(
            html,
            "<p><strong> &lt;title> &lt;style> <em></p>\n<blockquote>\n  &lt;xmp> is disallowed.  &lt;XMP> is also disallowed.\n</blockquote>\n"
        );
        assert_eq!(
            to_html_gfm("<script>alert(1)</script>\n"),
            "&lt;script>alert(1)</script>\n"
        );
    }

    #[test]
    fn collapses_directly_nested_strong_emphasis() {
        assert_eq!(to_html_gfm("****foo****"), "<p><strong>foo</strong></p>\n");
        assert_eq!(
            to_html_gfm("__foo, __bar__, baz__"),
            "<p><strong>foo, bar, baz</strong></p>\n"
        );
        // `<em>` stays nested, and a `<strong>` inside an `<em>` inside a
        // `<strong>` is not a direct child and is kept.
        assert_eq!(to_html_gfm("*_foo_*"), "<p><em><em>foo</em></em></p>\n");
        assert_eq!(
            to_html_gfm("**foo *bar **baz**\nbim* bop**"),
            "<p><strong>foo <em>bar <strong>baz</strong>\nbim</em> bop</strong></p>\n"
        );
    }
}
