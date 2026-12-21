//! Markdown source → semantic style spans.
//!
//! A span names the Markdown constructs covering one byte range of the source;
//! [`Style`] is the set of constructs, so nested ones (`**bold _and italic_**`)
//! add up instead of replacing each other. Spans are sorted, non-overlapping
//! and never cover a trailing newline, so a consumer can walk the text once.
//!
//! Delimiters that are not content (`#`, `**`, backticks, a link's brackets and
//! destination) get a span of their own with [`Style::marker`] set, so a
//! consumer can hide them without hiding the text they delimit.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// What a piece of code is, for syntax colouring.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CodeToken {
    Keyword,
    String,
    Comment,
    Number,
    Function,
    Type,
}

/// The Markdown constructs covering one stretch of text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    /// Heading level, 1 through 6.
    pub heading: Option<u8>,
    pub strong: bool,
    pub emphasis: bool,
    pub strikethrough: bool,
    /// Inline code; the backtick delimiters are markers too.
    pub inline_code: bool,
    /// A fenced or indented code block, fence lines included.
    pub code_block: bool,
    /// Link text (not the destination).
    pub link: bool,
    /// The alt text of an image (not the destination).
    pub image: bool,
    pub block_quote: bool,
    /// A list item's marker (`-`, `1.`) and the whitespace after it.
    pub list_marker: bool,
    /// A task list item's `[ ]` or `[x]`, and whether it is checked. The span
    /// covers the item's marker too, since the checkbox replaces the bullet.
    pub task: Option<bool>,
    /// A thematic break line (`---`, `***`, `___`).
    pub thematic_break: bool,
    /// A GFM table's header row. The delimiter row is a marker that carries it
    /// too, so the header's band covers the hidden row.
    pub table_header: bool,
    /// A table cell's content; the `|` around it are markers.
    pub table_cell: bool,
    /// A Markdown delimiter that is not content, like `#`, `**`, a backtick.
    pub marker: bool,
    /// A footnote reference (`[^1]`) in the text.
    pub footnote: bool,
    /// A footnote definition block (`[^1]: …`).
    pub footnote_definition: bool,
    /// Math content (`$…$`), drawn as a formula.
    pub math: bool,
    /// Display math (`$$…$$`), drawn centered on its line.
    pub math_display: bool,
    /// A marker on the caret's line: shown as source, still muted.
    pub revealed: bool,
    /// What kind of code this is, for syntax colouring inside a code block.
    pub code_token: Option<CodeToken>,
}

impl Style {
    /// Marks this style as a code token of `token`'s kind.
    pub fn code_token(mut self, token: CodeToken) -> Self {
        self.code_token = Some(token);
        self
    }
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
    // Tables are enabled because the `TableHead` spans below need their events;
    // footnotes so a reference and its definition are not just literal text.
    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if matches!(&tag, Tag::Item) {
                    push_list_marker(text, &frames, &mut raw, range.start);
                } else if let Some(open) = Open::from_tag(&tag) {
                    frames.push(Frame {
                        open,
                        start: range,
                        content: Vec::new(),
                    });
                }
            }
            Event::End(end) => {
                let block = match end {
                    TagEnd::Heading(_)
                    | TagEnd::BlockQuote(_)
                    | TagEnd::CodeBlock
                    | TagEnd::FootnoteDefinition
                    | TagEnd::TableHead => true,
                    TagEnd::Emphasis
                    | TagEnd::Strong
                    | TagEnd::Strikethrough
                    | TagEnd::Link
                    | TagEnd::Image
                    | TagEnd::TableCell
                    | TagEnd::TableRow => false,
                    _ => continue,
                };
                let Some(frame) = frames.pop() else {
                    continue;
                };
                let whole = frame.whole(&range);
                if block {
                    // Block ranges end after the line break that closes them.
                    push_trimmed(text, &mut raw, whole.clone(), frame.open.style());
                }
                // The delimiter row has no events of its own: hide it and let
                // the header's band cover it.
                if matches!(end, TagEnd::TableHead)
                    && let Some(range) = delimiter_row(text, whole.end)
                {
                    let mut style = frame.open.style();
                    style.marker = true;
                    raw.push((range, style));
                }
                // A table's `|` are delimiters too, and the row knows its cells.
                if matches!(end, TagEnd::TableHead | TagEnd::TableRow)
                    || frame.open.marks_delimiters()
                {
                    push_markers(text, &mut raw, &frame, &whole, &frames);
                }
                // The parent sees a child construct - delimiters included -
                // as content, so markers of different constructs never
                // overlap.
                if let Some(parent) = frames.last_mut() {
                    parent.content.push(whole);
                }
            }
            Event::Text(_) => {
                record_content(&mut frames, &range);
                raw.push((range, active(&frames)));
            }
            Event::Code(_) => {
                record_content(&mut frames, &range);
                push_code(text, &mut raw, range, active(&frames));
            }
            Event::FootnoteReference(_) => {
                record_content(&mut frames, &range);
                let mut style = active(&frames);
                style.footnote = true;
                raw.push((range, style));
            }
            Event::InlineMath(_) => {
                record_content(&mut frames, &range);
                push_math(&mut raw, range, false, active(&frames));
            }
            Event::DisplayMath(_) => {
                record_content(&mut frames, &range);
                push_math(&mut raw, range, true, active(&frames));
            }
            Event::Rule => {
                record_content(&mut frames, &range);
                let mut style = active(&frames);
                style.thematic_break = true;
                // The decorations draw the rule; its source is a marker.
                style.marker = true;
                push_trimmed(text, &mut raw, range, style);
            }
            // Breaks, HTML and everything else inside a construct is content:
            // only the delimiters around it are markers.
            _ => record_content(&mut frames, &range),
        }
    }
    let mut spans = sweep(text, &raw);
    // Front matter is metadata, not Markdown: one code block, no parsing.
    if let Some(front) = front_matter(text) {
        spans.retain(|span| !(front.start <= span.range.start && span.range.end <= front.end));
        spans.push(Span {
            range: front,
            style: Style {
                code_block: true,
                ..Style::default()
            },
        });
        spans.sort_by_key(|span| span.range.start);
    }
    spans
}

/// The YAML front matter at the very start of a document: the opening `---`
/// line through the closing `---` or `...` line, like Typora.
fn front_matter(text: &str) -> Option<Range<usize>> {
    let mut offset = 0;
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    offset += first.len();
    for line in lines {
        offset += line.len();
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            return Some(0..offset);
        }
    }
    None
}

/// A construct opened by a `Start` event and not closed yet.
struct Frame {
    open: Open,
    /// The `Start` event's range. Block constructs keep it because their
    /// markers (`#`, fences, `>`) are not covered by any child event.
    start: Range<usize>,
    /// The ranges of the events directly inside this construct. Everything
    /// else in its `Start`..`End` range is a marker.
    content: Vec<Range<usize>>,
}

impl Frame {
    /// The construct's whole range. pulldown-cmark 0.13.6 reports the same
    /// complete range on both the `Start` and the `End` event; the union
    /// keeps that true if either ever shrinks to just the delimiter.
    fn whole(&self, end: &Range<usize>) -> Range<usize> {
        self.start.start.min(end.start)..self.start.end.max(end.end)
    }
}

/// The constructs whose nesting `spans` tracks.
#[derive(Clone, Copy)]
enum Open {
    Heading(u8),
    Emphasis,
    Strong,
    Strikethrough,
    Link,
    Image,
    BlockQuote,
    CodeBlock,
    Footnote,
    TableHead,
    TableRow,
    TableCell,
}

impl Open {
    fn from_tag(tag: &Tag<'_>) -> Option<Self> {
        match tag {
            Tag::Heading { level, .. } => Some(Self::Heading(*level as u8)),
            Tag::Emphasis => Some(Self::Emphasis),
            Tag::Strong => Some(Self::Strong),
            Tag::Strikethrough => Some(Self::Strikethrough),
            Tag::Link { .. } => Some(Self::Link),
            Tag::Image { .. } => Some(Self::Image),
            Tag::BlockQuote(_) => Some(Self::BlockQuote),
            Tag::CodeBlock(_) => Some(Self::CodeBlock),
            Tag::FootnoteDefinition(_) => Some(Self::Footnote),
            Tag::TableHead => Some(Self::TableHead),
            Tag::TableRow => Some(Self::TableRow),
            Tag::TableCell => Some(Self::TableCell),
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
            Self::Image => style.image = true,
            Self::BlockQuote => style.block_quote = true,
            Self::CodeBlock => style.code_block = true,
            Self::Footnote => style.footnote_definition = true,
            Self::TableHead => style.table_header = true,
            Self::TableRow => {}
            Self::TableCell => style.table_cell = true,
        }
        style
    }

    /// Whether this construct's delimiters become marker spans. Inline syntax
    /// (`*`, `~~`, brackets, backticks) is what an editor hides; block markers
    /// (`>`, fences) are already part of their block's span.
    fn marks_delimiters(self) -> bool {
        matches!(
            self,
            Self::Heading(_)
                | Self::Emphasis
                | Self::Strong
                | Self::Strikethrough
                | Self::Link
                | Self::Image
                | Self::BlockQuote
                | Self::CodeBlock
        )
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
        image: a.image || b.image,
        block_quote: a.block_quote || b.block_quote,
        list_marker: a.list_marker || b.list_marker,
        thematic_break: a.thematic_break || b.thematic_break,
        table_header: a.table_header || b.table_header,
        table_cell: a.table_cell || b.table_cell,
        marker: a.marker || b.marker,
        footnote: a.footnote || b.footnote,
        footnote_definition: a.footnote_definition || b.footnote_definition,
        math: a.math || b.math,
        math_display: a.math_display || b.math_display,
        revealed: a.revealed || b.revealed,
        task: a.task.or(b.task),
        code_token: a.code_token.or(b.code_token),
    }
}

/// Adds `range` to the content of the innermost open construct.
fn record_content(frames: &mut [Frame], range: &Range<usize>) {
    if let Some(frame) = frames.last_mut() {
        frame.content.push(range.clone());
    }
}

/// Records the markers of `frame`: its whole range minus its content.
///
/// The rule is generic: a construct's range is the union of its `Start` and
/// `End` ranges, and its content is the union of the ranges of the events
/// directly inside it - text, code and breaks, plus nested constructs, whose
/// ranges include their own delimiters. Every byte of the construct that no
/// child covers is a delimiter, so nested markers never overlap.
fn push_markers(
    text: &str,
    raw: &mut Vec<(Range<usize>, Style)>,
    frame: &Frame,
    whole: &Range<usize>,
    parent: &[Frame],
) {
    let Some(slice) = text.get(whole.clone()) else {
        return;
    };
    let whole = whole.start..whole.start + slice.trim_end().len();
    let mut style = merge(active(parent), frame.open.style());
    style.marker = true;
    for range in subtract(whole, &frame.content) {
        let range = trim_newlines(text, range);
        if range.start < range.end {
            raw.push((range, style));
        }
    }
}

/// The parts of `whole` that no range in `cut` covers.
fn subtract(whole: Range<usize>, cut: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut pieces = vec![whole];
    for cut in cut {
        let mut next = Vec::with_capacity(pieces.len() + 1);
        for piece in pieces {
            if cut.end <= piece.start || cut.start >= piece.end {
                next.push(piece);
                continue;
            }
            if piece.start < cut.start {
                next.push(piece.start..cut.start);
            }
            if cut.end < piece.end {
                next.push(cut.end..piece.end);
            }
        }
        pieces = next;
    }
    pieces
}

/// `range` without line breaks at either end: a construct's range can start on
/// the break before its content, as a setext heading's does (`para\n---` is one
/// heading over both lines).
fn trim_newlines(text: &str, range: Range<usize>) -> Range<usize> {
    let Some(slice) = text.get(range.clone()) else {
        return range;
    };
    let start = range.start + slice.len() - slice.trim_start_matches(['\r', '\n']).len();
    let end = range.end - (slice.len() - slice.trim_end_matches(['\r', '\n']).len());
    start..end.max(start)
}

/// Records an inline code event split into its backtick delimiters and its
/// content. The content keeps `inline_code`; the markers carry it too so the
/// whole run stays in the code font and background.
fn push_code(
    text: &str,
    raw: &mut Vec<(Range<usize>, Style)>,
    range: Range<usize>,
    mut style: Style,
) {
    let content = code_content(text, &range);
    style.inline_code = true;
    let mut marker = style;
    marker.marker = true;
    if range.start < content.start {
        raw.push((range.start..content.start, marker));
    }
    if content.start < content.end {
        raw.push((content.clone(), style));
    }
    if content.end < range.end {
        raw.push((content.end..range.end, marker));
    }
}

/// The content of an inline code event: its range minus the backtick runs at
/// both ends. A backtick inside the content (double backticks around one)
/// stays, because only the ends are stripped.
fn code_content(text: &str, range: &Range<usize>) -> Range<usize> {
    let bytes = text.as_bytes();
    let mut start = range.start;
    while start < range.end && bytes.get(start) == Some(&b'`') {
        start += 1;
    }
    let mut end = range.end;
    while end > start && bytes.get(end - 1) == Some(&b'`') {
        end -= 1;
    }
    start..end
}

/// Records a math event: the `$` delimiters become markers, the TeX between
/// them keeps a math style so the view can draw the formula over its source.
fn push_math(
    raw: &mut Vec<(Range<usize>, Style)>,
    range: Range<usize>,
    display: bool,
    mut style: Style,
) {
    let delimiter = if display { 2 } else { 1 };
    let start = (range.start + delimiter).min(range.end);
    let end = range.end.saturating_sub(delimiter).max(start);
    style.math = true;
    style.math_display = display;
    let mut marker = style;
    marker.marker = true;
    if range.start < start {
        raw.push((range.start..start, marker));
    }
    if start < end {
        raw.push((start..end, style));
    }
    if end < range.end {
        raw.push((end..range.end, marker));
    }
}

/// An image in the text: the range of its whole source (`![alt](target)`) and
/// the range of its destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub source: Range<usize>,
    pub target: Range<usize>,
}

/// Every image of `text`, in order, the ones inside code blocks included: the
/// caller decides which of them to draw.
pub fn images(text: &str) -> Vec<Image> {
    let mut images = Vec::new();
    for (event, range) in Parser::new(text).into_offset_iter() {
        if !matches!(event, Event::Start(Tag::Image { .. })) {
            continue;
        }
        let Some(slice) = text.get(range.clone()) else {
            continue;
        };
        let Some(close) = slice.find("](") else {
            continue;
        };
        // A title may follow the destination: `![alt](path "title")`.
        let Some(inner) = slice[close + 2..].strip_suffix(')') else {
            continue;
        };
        let len = inner.find(char::is_whitespace).unwrap_or(inner.len());
        if len == 0 {
            continue;
        }
        let at = range.start + close + 2;
        images.push(Image {
            source: range,
            target: at..at + len,
        });
    }
    images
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
/// taken from the event range. A task item's checkbox is drawn in place of
/// the bullet, so one span covers both.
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
    if let Some((task, checked)) = task_marker(text, marker.end) {
        style.task = Some(checked);
        // A bullet is replaced by the box; a number stays, as it carries order.
        if text
            .get(marker.clone())
            .is_some_and(|text| text.starts_with(['-', '*', '+']))
        {
            raw.push((marker.start..task.end, style));
        } else {
            let mut number = style;
            number.task = None;
            number.list_marker = true;
            raw.push((marker, number));
            raw.push((task, style));
        }
    } else {
        style.list_marker = true;
        raw.push((marker, style));
    }
}

/// The `[ ]` or `[x]` of a task item after its list marker, and whether it is
/// checked. Like GFM, the box must be followed by whitespace.
fn task_marker(text: &str, at: usize) -> Option<(Range<usize>, bool)> {
    let mut bytes = text.get(at..)?.bytes();
    if bytes.next()? != b'[' {
        return None;
    }
    let checked = match bytes.next()? {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    if bytes.next()? != b']' {
        return None;
    }
    if !bytes.next().is_none_or(|byte| byte.is_ascii_whitespace()) {
        return None;
    }
    Some((at..at + 3, checked))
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

/// The GFM delimiter row that follows a table's header row, if `start` is at one.
fn delimiter_row(text: &str, start: usize) -> Option<Range<usize>> {
    let line = text.get(start..)?.split_inclusive('\n').next()?;
    let body = line.trim_end_matches(['\r', '\n']);
    let cells = body.trim();
    let cells = cells.strip_prefix('|').unwrap_or(cells);
    let cells = cells.strip_suffix('|').unwrap_or(cells);
    let mut count = 0;
    for cell in cells.split('|') {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        if cell.is_empty() || !cell.bytes().all(|byte| byte == b'-') {
            return None;
        }
        count += 1;
    }
    (count > 0).then(|| start..start + body.len())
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
    fn heading_marks_the_prefix_and_styles_the_text() {
        assert_spans(
            "# Title",
            &[
                styled(0..2, |style| {
                    style.heading = Some(1);
                    style.marker = true;
                }),
                styled(2..7, |style| style.heading = Some(1)),
            ],
        );
    }

    #[test]
    fn strong_marks_its_delimiters() {
        assert_spans(
            "**bold**",
            &[
                styled(0..2, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
                styled(2..6, |style| style.strong = true),
                styled(6..8, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn emphasis_marks_its_delimiters() {
        assert_spans(
            "*em*",
            &[
                styled(0..1, |style| {
                    style.emphasis = true;
                    style.marker = true;
                }),
                styled(1..3, |style| style.emphasis = true),
                styled(3..4, |style| {
                    style.emphasis = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn nested_strong_and_emphasis_add_up() {
        assert_spans(
            "**bold _and italic_**",
            &[
                styled(0..2, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
                styled(2..7, |style| style.strong = true),
                styled(7..8, |style| {
                    style.strong = true;
                    style.emphasis = true;
                    style.marker = true;
                }),
                styled(8..18, |style| {
                    style.strong = true;
                    style.emphasis = true;
                }),
                styled(18..19, |style| {
                    style.strong = true;
                    style.emphasis = true;
                    style.marker = true;
                }),
                styled(19..21, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn adjacent_nested_delimiters_do_not_overlap() {
        assert_spans(
            "**_both_**",
            &[
                styled(0..2, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
                styled(2..3, |style| {
                    style.strong = true;
                    style.emphasis = true;
                    style.marker = true;
                }),
                styled(3..7, |style| {
                    style.strong = true;
                    style.emphasis = true;
                }),
                styled(7..8, |style| {
                    style.strong = true;
                    style.emphasis = true;
                    style.marker = true;
                }),
                styled(8..10, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn inline_code_marks_the_backticks() {
        assert_spans(
            "`code`",
            &[
                styled(0..1, |style| {
                    style.inline_code = true;
                    style.marker = true;
                }),
                styled(1..5, |style| style.inline_code = true),
                styled(5..6, |style| {
                    style.inline_code = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn image_marks_its_delimiters() {
        assert_spans(
            "![alt](a.png)",
            &[
                styled(0..2, |style| {
                    style.image = true;
                    style.marker = true;
                }),
                styled(2..5, |style| style.image = true),
                styled(5..13, |style| {
                    style.image = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn images_finds_every_source_and_target() {
        let text = "see ![a](x.png) and ![b](y/z.jpg \"t\") here\n";
        let found = images(text);
        assert_eq!(found.len(), 2);
        assert_eq!(&text[found[0].source.clone()], "![a](x.png)");
        assert_eq!(&text[found[0].target.clone()], "x.png");
        assert_eq!(&text[found[1].source.clone()], "![b](y/z.jpg \"t\")");
        assert_eq!(&text[found[1].target.clone()], "y/z.jpg");
        assert!(images("no images\n").is_empty());
        // A link is not an image.
        assert!(images("a [link](x.md) only\n").is_empty());
    }

    #[test]
    fn fenced_code_block_includes_the_fences() {
        assert_spans(
            "```rust\nfn main() {}\n```\n",
            &[
                styled(0..7, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
                styled(7..20, |style| style.code_block = true),
                styled(21..24, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn block_quote_includes_the_markers() {
        assert_spans(
            "> quote\n",
            &[
                styled(0..2, |style| {
                    style.block_quote = true;
                    style.marker = true;
                }),
                styled(2..7, |style| style.block_quote = true),
            ],
        );
    }

    #[test]
    fn every_quote_line_prefix_is_a_marker() {
        let markers: Vec<_> = spans("> a\n> b\n")
            .into_iter()
            .filter(|span| span.style.marker)
            .map(|span| span.range)
            .collect();
        assert_eq!(markers, [0..2, 4..6]);
    }

    #[test]
    fn link_styles_the_text_not_the_destination() {
        assert_spans(
            "[text](url)",
            &[
                styled(0..1, |style| {
                    style.link = true;
                    style.marker = true;
                }),
                styled(1..5, |style| style.link = true),
                styled(5..11, |style| {
                    style.link = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn strikethrough_marks_its_delimiters() {
        assert_spans(
            "~~gone~~",
            &[
                styled(0..2, |style| {
                    style.strikethrough = true;
                    style.marker = true;
                }),
                styled(2..6, |style| style.strikethrough = true),
                styled(6..8, |style| {
                    style.strikethrough = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn multibyte_markers_stay_on_char_boundaries() {
        // 中文 **加粗** 与 `代码`
        assert_spans(
            "中文 **加粗** 与 `代码`",
            &[
                styled(7..9, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
                styled(9..15, |style| style.strong = true),
                styled(15..17, |style| {
                    style.strong = true;
                    style.marker = true;
                }),
                styled(22..23, |style| {
                    style.inline_code = true;
                    style.marker = true;
                }),
                styled(23..29, |style| style.inline_code = true),
                styled(29..30, |style| {
                    style.inline_code = true;
                    style.marker = true;
                }),
            ],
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
    fn task_list_items_mark_their_box_instead_of_the_bullet() {
        assert_spans(
            "- [ ] one",
            &[styled(0..5, |style| style.task = Some(false))],
        );
        assert_spans(
            "- [x] one",
            &[styled(0..5, |style| style.task = Some(true))],
        );
        assert_spans(
            "1. [X] one",
            &[
                styled(0..3, |style| style.list_marker = true),
                styled(3..6, |style| style.task = Some(true)),
            ],
        );
    }

    #[test]
    fn a_box_needs_whitespace_to_be_a_task() {
        assert_spans(
            "- [x]one",
            &[styled(0..2, |style| style.list_marker = true)],
        );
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
    fn thematic_break_covers_the_rule_line() {
        assert_spans(
            "para\n\n---\n\npara",
            &[styled(6..9, |style| {
                style.thematic_break = true;
                style.marker = true;
            })],
        );
    }

    #[test]
    fn front_matter_becomes_one_code_span() {
        assert_spans(
            "---\ntitle: Hi\n---\nbody\n",
            &[styled(0..18, |style| style.code_block = true)],
        );
        assert_spans(
            "---\na: 1\n...\nbody",
            &[styled(0..13, |style| style.code_block = true)],
        );
    }

    #[test]
    fn a_rule_at_the_start_is_not_front_matter_without_a_closing_line() {
        assert_spans(
            "---\n\npara",
            &[styled(0..3, |style| {
                style.thematic_break = true;
                style.marker = true;
            })],
        );
    }

    #[test]
    fn a_footnote_reference_and_its_definition_are_marked() {
        assert_spans(
            "text[^1]\n\n[^1]: note\n",
            &[
                styled(4..8, |style| style.footnote = true),
                styled(10..20, |style| style.footnote_definition = true),
            ],
        );
    }

    #[test]
    fn setext_heading_is_not_a_thematic_break() {
        assert_spans(
            "para\n---",
            &[
                styled(0..4, |style| style.heading = Some(2)),
                styled(5..8, |style| {
                    style.heading = Some(2);
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn asterisk_thematic_break() {
        assert_spans(
            "***",
            &[styled(0..3, |style| {
                style.thematic_break = true;
                style.marker = true;
            })],
        );
    }

    #[test]
    fn table_rows_hide_their_pipes_and_mark_their_cells() {
        let text = "| a | b |\n|---|---|\n| 1 | 2 |\n";
        let spans = spans(text);
        assert_well_formed(text, &spans);
        let at = |byte: usize| {
            spans
                .iter()
                .find(|span| span.range.contains(&byte))
                .map(|span| span.style)
                .expect("every byte is covered")
        };
        // The header's pipes and its cells.
        assert!(at(0).marker && at(0).table_header);
        assert!(at(2).table_cell && at(2).table_header);
        assert!(at(4).marker && at(4).table_header);
        // The delimiter row is hidden under the header's band.
        assert!(at(10).marker && at(10).table_header);
        // A body row: its pipes are markers, its cells are not header.
        assert!(at(20).marker && !at(20).table_header);
        assert!(at(22).table_cell && !at(22).table_header);
        assert!(at(24).marker);
    }

    #[test]
    fn math_marks_the_delimiters_and_styles_the_tex() {
        assert_spans(
            "$x^2$",
            &[
                styled(0..1, |style| {
                    style.math = true;
                    style.marker = true;
                }),
                styled(1..4, |style| style.math = true),
                styled(4..5, |style| {
                    style.math = true;
                    style.marker = true;
                }),
            ],
        );
        assert_spans(
            "$$E=mc^2$$",
            &[
                styled(0..2, |style| {
                    style.math = true;
                    style.math_display = true;
                    style.marker = true;
                }),
                styled(2..8, |style| {
                    style.math = true;
                    style.math_display = true;
                }),
                styled(8..10, |style| {
                    style.math = true;
                    style.math_display = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn dollars_in_prose_are_not_math() {
        assert_spans("costs $5 and $10", &[]);
    }
}
