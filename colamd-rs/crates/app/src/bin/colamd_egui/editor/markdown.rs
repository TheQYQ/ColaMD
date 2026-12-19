//! Markdown source → semantic style spans.
//!
//! A span names the Markdown constructs covering one byte range of the source;
//! [`Style`] is the set of constructs, so nested ones (`**bold _and italic_**`)
//! add up instead of replacing each other. Spans are sorted, non-overlapping
//! and never cover a trailing newline, so a consumer can walk the text once.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// The Markdown constructs covering one stretch of text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    /// Heading level, 1 through 6.
    pub heading: Option<u8>,
    pub strong: bool,
    pub emphasis: bool,
    pub strikethrough: bool,
    /// Inline code, backtick delimiters included.
    pub inline_code: bool,
    /// A fenced or indented code block, fence lines included.
    pub code_block: bool,
    /// Link text (not the destination).
    pub link: bool,
    pub block_quote: bool,
    /// A list item's marker (`-`, `1.`) and the whitespace after it.
    pub list_marker: bool,
    /// A thematic break line (`---`, `***`, `___`).
    pub thematic_break: bool,
    /// A GFM table's header row; the delimiter row is not included.
    pub table_header: bool,
}

/// A styled byte range of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}

/// The styled spans of `text`, sorted and non-overlapping.
pub fn spans(text: &str) -> Vec<Span> {
    let mut frames: Vec<Frame> = Vec::new();
    let mut raw: Vec<(Range<usize>, Style)> = Vec::new();
    // Tables are enabled because the `TableHead` spans below need their events.
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if matches!(&tag, Tag::Item) {
                    push_list_marker(text, &frames, &mut raw, range.start);
                } else if let Some(open) = Open::from_tag(&tag) {
                    frames.push(Frame { open, start: range });
                }
            }
            Event::End(end) => {
                let block = match end {
                    TagEnd::Heading(_)
                    | TagEnd::BlockQuote(_)
                    | TagEnd::CodeBlock
                    | TagEnd::TableHead => true,
                    TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                        false
                    }
                    _ => continue,
                };
                let Some(frame) = frames.pop() else {
                    continue;
                };
                if block {
                    push_block(text, &mut raw, frame, range);
                }
            }
            Event::Text(_) => raw.push((range, active(&frames))),
            Event::Code(_) => {
                let mut style = active(&frames);
                style.inline_code = true;
                raw.push((range, style));
            }
            Event::Rule => {
                let mut style = active(&frames);
                style.thematic_break = true;
                push_trimmed(text, &mut raw, range, style);
            }
            _ => {}
        }
    }
    sweep(text, &raw)
}

/// A construct opened by a `Start` event and not closed yet.
struct Frame {
    open: Open,
    /// The `Start` event's range. Block constructs keep it because their
    /// markers (`#`, fences, `>`) are not covered by any child event.
    start: Range<usize>,
}

/// The constructs whose nesting `spans` tracks.
#[derive(Clone, Copy)]
enum Open {
    Heading(u8),
    Emphasis,
    Strong,
    Strikethrough,
    Link,
    BlockQuote,
    CodeBlock,
    TableHead,
}

impl Open {
    fn from_tag(tag: &Tag<'_>) -> Option<Self> {
        match tag {
            Tag::Heading { level, .. } => Some(Self::Heading(*level as u8)),
            Tag::Emphasis => Some(Self::Emphasis),
            Tag::Strong => Some(Self::Strong),
            Tag::Strikethrough => Some(Self::Strikethrough),
            Tag::Link { .. } => Some(Self::Link),
            Tag::BlockQuote(_) => Some(Self::BlockQuote),
            Tag::CodeBlock(_) => Some(Self::CodeBlock),
            Tag::TableHead => Some(Self::TableHead),
            _ => None,
        }
    }

    /// What this construct adds to the style of the text it contains.
    fn style(self) -> Style {
        let mut style = Style::default();
        match self {
            Self::Heading(level) => style.heading = Some(level),
            Self::Emphasis => style.emphasis = true,
            Self::Strong => style.strong = true,
            Self::Strikethrough => style.strikethrough = true,
            Self::Link => style.link = true,
            Self::BlockQuote => style.block_quote = true,
            Self::CodeBlock => style.code_block = true,
            Self::TableHead => style.table_header = true,
        }
        style
    }
}

/// The style of every construct currently open.
fn active(frames: &[Frame]) -> Style {
    frames.iter().fold(Style::default(), |style, frame| {
        merge(style, frame.open.style())
    })
}

/// The union of two construct sets; a heading level is kept, not replaced.
fn merge(a: Style, b: Style) -> Style {
    Style {
        heading: a.heading.or(b.heading),
        strong: a.strong || b.strong,
        emphasis: a.emphasis || b.emphasis,
        strikethrough: a.strikethrough || b.strikethrough,
        inline_code: a.inline_code || b.inline_code,
        code_block: a.code_block || b.code_block,
        link: a.link || b.link,
        block_quote: a.block_quote || b.block_quote,
        list_marker: a.list_marker || b.list_marker,
        thematic_break: a.thematic_break || b.thematic_break,
        table_header: a.table_header || b.table_header,
    }
}

/// Records a block construct from its `Start` to its `End` range, markers
/// included, without the trailing whitespace both ranges carry.
fn push_block(text: &str, raw: &mut Vec<(Range<usize>, Style)>, frame: Frame, end: Range<usize>) {
    let start = frame.start.start.min(end.start);
    let end = frame.start.end.max(end.end);
    push_trimmed(text, raw, start..end, frame.open.style());
}

/// Records `range` with `style`, trimmed of trailing whitespace: the offset
/// ranges of block constructs end after the line break that closes them.
fn push_trimmed(
    text: &str,
    raw: &mut Vec<(Range<usize>, Style)>,
    range: Range<usize>,
    style: Style,
) {
    let Some(slice) = text.get(range.clone()) else {
        return;
    };
    let end = range.start + slice.trim_end().len();
    if end > range.start {
        raw.push((range.start..end, style));
    }
}

/// Records a list item's marker: `Start(Item)` covers the whole item, content
/// included, so the marker is measured from the item's first byte instead of
/// taken from the event range. A task-list checkbox (`[x]`) is item content,
/// not marker, so it stays unmarked.
fn push_list_marker(
    text: &str,
    frames: &[Frame],
    raw: &mut Vec<(Range<usize>, Style)>,
    start: usize,
) {
    let Some(marker) = list_marker(text, start) else {
        return;
    };
    let mut style = active(frames);
    style.list_marker = true;
    raw.push((marker, style));
}

/// The range of the list marker at `start`: leading indentation, the bullet or
/// number with its delimiter, and the whitespace before the content.
fn list_marker(text: &str, start: usize) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let mut at = start;
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    match bytes.get(at) {
        Some(b'-' | b'+' | b'*') => at += 1,
        Some(b'0'..=b'9') => {
            while matches!(bytes.get(at), Some(b'0'..=b'9')) {
                at += 1;
            }
            if !matches!(bytes.get(at), Some(b'.' | b')')) {
                return None;
            }
            at += 1;
        }
        _ => return None,
    }
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    Some(start..at)
}

/// Splits the raw ranges at every boundary, ORs the styles covering each
/// piece and merges equal neighbours. Raw ranges overlap (bold inside a
/// heading, a code block around its text), so no single range owns its bytes.
fn sweep(text: &str, raw: &[(Range<usize>, Style)]) -> Vec<Span> {
    // One edge per range end; the boolean marks an opening edge.
    let mut edges: Vec<(usize, bool, Style)> = Vec::with_capacity(raw.len() * 2);
    for (range, style) in raw {
        edges.push((range.start, true, *style));
        edges.push((range.end, false, *style));
    }
    edges.sort_unstable_by_key(|&(at, _, _)| at);

    let mut spans: Vec<Span> = Vec::new();
    let mut covering: Vec<(Style, usize)> = Vec::new();
    let mut previous: Option<usize> = None;
    let mut index = 0;
    while index < edges.len() {
        let at = edges[index].0;
        if let Some(start) = previous {
            let style = covering
                .iter()
                .fold(Style::default(), |style, entry| merge(style, entry.0));
            if at > start && style != Style::default() {
                push_span(&mut spans, start..at, style);
            }
        }
        while index < edges.len() && edges[index].0 == at {
            let (_, opens, style) = edges[index];
            if opens {
                hold(&mut covering, style);
            } else {
                release(&mut covering, style);
            }
            index += 1;
        }
        previous = Some(at);
    }
    // Text events in a code block can end on the block's last newline, while
    // the block range itself was already trimmed; cut it only once the pieces
    // are merged, so internal newlines stay inside the block's span.
    for span in &mut spans {
        while span.range.end > span.range.start
            && matches!(text.as_bytes()[span.range.end - 1], b'\n' | b'\r')
        {
            span.range.end -= 1;
        }
    }
    spans.retain(|span| !span.range.is_empty());
    spans
}

/// Appends one piece, merged with the previous span when they meet with the
/// same style.
fn push_span(spans: &mut Vec<Span>, range: Range<usize>, style: Style) {
    if let Some(last) = spans.last_mut()
        && last.range.end == range.start
        && last.style == style
    {
        last.range.end = range.end;
        return;
    }
    spans.push(Span { range, style });
}

fn hold(covering: &mut Vec<(Style, usize)>, style: Style) {
    if let Some(entry) = covering.iter_mut().find(|entry| entry.0 == style) {
        entry.1 += 1;
    } else {
        covering.push((style, 1));
    }
}

fn release(covering: &mut Vec<(Style, usize)>, style: Style) {
    if let Some(index) = covering.iter().position(|entry| entry.0 == style) {
        covering[index].1 -= 1;
        if covering[index].1 == 0 {
            covering.swap_remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The contract every result must keep, whatever the source.
    fn assert_well_formed(text: &str, spans: &[Span]) {
        let mut end = 0;
        for span in spans {
            assert!(span.range.start >= end, "overlap or unsorted: {span:?}");
            assert!(span.range.end > span.range.start, "empty span: {span:?}");
            assert!(span.range.end <= text.len(), "past the end: {span:?}");
            assert!(
                text.is_char_boundary(span.range.start) && text.is_char_boundary(span.range.end),
                "not on a char boundary: {span:?}"
            );
            end = span.range.end;
        }
    }

    /// An expected span with `set` applied to a default style.
    fn styled(range: Range<usize>, set: impl FnOnce(&mut Style)) -> Span {
        let mut style = Style::default();
        set(&mut style);
        Span { range, style }
    }

    fn assert_spans(text: &str, expected: &[Span]) {
        let actual = spans(text);
        assert_eq!(actual, expected, "spans of {text:?}");
        assert_well_formed(text, &actual);
    }

    #[test]
    fn plain_text_has_no_spans() {
        assert!(spans("just words").is_empty());
        assert_well_formed("just words", &spans("just words"));
    }

    #[test]
    fn heading_covers_the_marker_line() {
        assert_spans(
            "# Title\n\nbody",
            &[styled(0..7, |style| style.heading = Some(1))],
        );
    }

    #[test]
    fn strong_covers_its_content() {
        assert_spans("**bold**", &[styled(2..6, |style| style.strong = true)]);
    }

    #[test]
    fn emphasis_covers_its_content() {
        assert_spans("*em*", &[styled(1..3, |style| style.emphasis = true)]);
    }

    #[test]
    fn nested_strong_and_emphasis_add_up() {
        assert_spans(
            "**_both_**",
            &[styled(3..7, |style| {
                style.strong = true;
                style.emphasis = true;
            })],
        );
    }

    #[test]
    fn inline_code_includes_the_backticks() {
        assert_spans("`code`", &[styled(0..6, |style| style.inline_code = true)]);
    }

    #[test]
    fn fenced_code_block_includes_the_fences() {
        assert_spans(
            "```rust\nfn main() {}\n```\n",
            &[styled(0..24, |style| style.code_block = true)],
        );
    }

    #[test]
    fn block_quote_includes_the_markers() {
        assert_spans(
            "> quote\n",
            &[styled(0..7, |style| style.block_quote = true)],
        );
    }

    #[test]
    fn link_styles_the_text_not_the_destination() {
        assert_spans(
            "[link](https://example.com)",
            &[styled(1..5, |style| style.link = true)],
        );
    }

    #[test]
    fn strikethrough_covers_its_content() {
        assert_spans(
            "~~strike~~",
            &[styled(2..8, |style| style.strikethrough = true)],
        );
    }

    #[test]
    fn mixed_chinese_english_document_is_well_formed() {
        let text = "# 标题 Heading\n\n中文 **加粗 bold** 与 *斜体* 还有 `代码 code`。\n\n\
                    > 引用 quote\n\n```rust\nfn 主() {}\n```\n\n\
                    - [链接 link](https://example.com)\n";
        let result = spans(text);
        assert_well_formed(text, &result);
        assert!(!result.is_empty());
    }

    #[test]
    fn odd_input_is_well_formed() {
        for text in ["", "\u{feff}bom", "# h\r\n\r\npara\r\n", "```\nunclosed\n"] {
            assert_well_formed(text, &spans(text));
        }
    }

    #[test]
    fn list_marker_covers_the_bullet_and_its_space() {
        assert_spans("- one", &[styled(0..2, |style| style.list_marker = true)]);
    }

    #[test]
    fn ordered_list_marker_covers_the_number_and_its_space() {
        assert_spans("1. one", &[styled(0..3, |style| style.list_marker = true)]);
    }

    #[test]
    fn nested_list_markers_are_each_marked() {
        assert_spans(
            "- a\n  - b",
            &[
                styled(0..2, |style| style.list_marker = true),
                styled(6..8, |style| style.list_marker = true),
            ],
        );
    }

    #[test]
    fn task_list_checkbox_is_content_not_marker() {
        assert_spans(
            "- [x] done",
            &[styled(0..2, |style| style.list_marker = true)],
        );
    }

    #[test]
    fn thematic_break_covers_the_rule_line() {
        assert_spans(
            "para\n\n---\n\npara",
            &[styled(6..9, |style| style.thematic_break = true)],
        );
    }

    #[test]
    fn setext_heading_is_not_a_thematic_break() {
        assert_spans(
            "para\n---",
            &[styled(0..8, |style| style.heading = Some(2))],
        );
    }

    #[test]
    fn asterisk_thematic_break() {
        assert_spans("***", &[styled(0..3, |style| style.thematic_break = true)]);
    }

    #[test]
    fn table_header_covers_the_header_row_only() {
        assert_spans(
            "| a | b |\n|---|---|\n| 1 | 2 |\n",
            &[styled(0..9, |style| style.table_header = true)],
        );
    }
}
