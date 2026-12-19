//! Self-contained HTML export.
//!
//! [`to_html`] renders a GFM fragment, [`to_html_document`] wraps it in a
//! standalone document with a built-in light/dark stylesheet, and
//! [`to_html_themed`] lets the caller supply the application's palette.

use pulldown_cmark::{Options, Parser, html};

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

/// Renders markdown as a GFM HTML fragment (tables, strikethrough, task lists,
/// footnotes).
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

/// GFM extensions rendered by every export entry point.
fn gfm_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
}

fn push_body(out: &mut String, markdown: &str) {
    let parser = Parser::new_ext(markdown, gfm_options());
    html::push_html(out, parser);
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
        assert!(html.contains("type=\"checkbox\" checked"), "{html}");
        assert!(html.contains("type=\"checkbox\"/"), "{html}");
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
}
