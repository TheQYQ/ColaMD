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

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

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
    /// Document-leading YAML front matter metadata block (`--- ... ---`).
    pub front_matter: bool,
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
    // Front matter is metadata, not Markdown: structured spans for the card.
    if let Some(front) = front_matter(text) {
        spans.retain(|span| !(front.start <= span.range.start && span.range.end <= front.end));
        push_front_matter_spans(text, front, &mut spans);
        spans.sort_by_key(|span| span.range.start);
    }
    spans
}

/// The YAML front matter at the very start of a document: the opening `---`
/// line through the closing `---` or `...` line, like Typora.
pub fn front_matter(text: &str) -> Option<Range<usize>> {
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

/// Emits structured `front_matter` spans for the delimiter lines (`---`/`...`)
/// and inner YAML lines (highlighting keys and `#` comments).
fn push_front_matter_spans(text: &str, front: Range<usize>, spans: &mut Vec<Span>) {
    let mut offset = front.start;
    let slice = &text[front.clone()];
    let line_list: Vec<&str> = slice.split_inclusive('\n').collect();
    let last_idx = line_list.len().saturating_sub(1);
    for (idx, line) in line_list.into_iter().enumerate() {
        let start = offset;
        let end = offset + line.len();
        offset = end;
        if idx == 0 || idx == last_idx {
            spans.push(Span {
                range: start..end,
                style: Style {
                    front_matter: true,
                    marker: true,
                    ..Style::default()
                },
            });
            continue;
        }
        let body = line.trim_end_matches(['\r', '\n']);
        let body_end = start + body.len();
        let trimmed = body.trim_start();
        if trimmed.starts_with('#') {
            spans.push(Span {
                range: start..end,
                style: Style {
                    front_matter: true,
                    code_token: Some(CodeToken::Comment),
                    ..Style::default()
                },
            });
        } else if let Some(colon) = body.find(':')
            && !body[..colon].trim().is_empty()
            && !body[..colon].trim_start().starts_with('-')
        {
            let key_end = start + colon;
            spans.push(Span {
                range: start..key_end,
                style: Style {
                    front_matter: true,
                    code_token: Some(CodeToken::Keyword),
                    ..Style::default()
                },
            });
            spans.push(Span {
                range: key_end..end,
                style: Style {
                    front_matter: true,
                    ..Style::default()
                },
            });
        } else if start < body_end || start < end {
            spans.push(Span {
                range: start..end,
                style: Style {
                    front_matter: true,
                    ..Style::default()
                },
            });
        }
    }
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
        front_matter: a.front_matter || b.front_matter,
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
        // The alt text may hold brackets of its own (`![a [b](c)](d)`), so
        // the destination starts after the bracket that closes the alt.
        let Some(close) = alt_close(slice) else {
            continue;
        };
        // A title may follow the destination: `![alt](path "title")`.
        let Some(inner) = slice[close + 2..].strip_suffix(')') else {
            continue;
        };
        let Some(len) = image_target_len(inner) else {
            continue;
        };
        let at = range.start + close + 2;
        images.push(Image {
            source: range,
            target: at..at + len,
        });
    }
    images
}

/// The byte index of the `]` closing the alt text of the image at the start
/// of `slice` (`![...`), when a `(` follows it directly.
fn alt_close(slice: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut escaped = false;
    for (at, ch) in slice.char_indices().skip(2) {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return slice[at + 1..].starts_with('(').then_some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Length of the destination at the start of `inner`, the part of an inline
/// image between `](` and the closing `)`: an angle-wrapped target runs to its
/// unescaped `>`, so spaces and parentheses inside it stay part of the path;
/// a bare target runs to its title, keeping nested parentheses balanced.
/// Backslash escapes are kept as written; the caller trims `<` and `>`.
fn image_target_len(inner: &str) -> Option<usize> {
    if let Some(after) = inner.strip_prefix('<') {
        let mut escaped = false;
        for (at, c) in after.char_indices() {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '>' {
                return Some(1 + at + 1);
            }
        }
        return None;
    }
    let mut depth = 0usize;
    let mut escaped = false;
    let mut end = inner.len();
    for (at, c) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' if depth == 0 => {
                end = at;
                break;
            }
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                end = at;
                break;
            }
            _ => {}
        }
    }
    (end > 0).then_some(end)
}

/// A link in the text. All ranges are byte offsets into the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The whole construct, syntax included.
    pub source: Range<usize>,
    /// The clickable part: the label between `[` and `]` (inline markup and
    /// nested images included), or the URL of an autolink or GFM literal.
    pub text: Range<usize>,
    /// The destination, decoded the way the HTML exporter does: entities and
    /// backslash escapes resolved, any title left out, and a bare email
    /// autolink prefixed with `mailto:`. Every scheme is returned; the caller
    /// decides which ones may be opened.
    pub target: String,
}

/// Every link of `text` in source order: inline, reference and shortcut
/// links, `<…>` autolinks, and GFM autolink literals (`https://…`, `www.…`,
/// email addresses).
///
/// Images are not links, and links inside image alt text are ignored. Code,
/// math, escaped brackets and YAML front matter never produce links either.
/// Only top-level links are reported: an autolink nested in another link's
/// label belongs to the outer link.
pub fn links(text: &str) -> Vec<Link> {
    let mut links = Vec::new();
    let mut run: Option<TextRun> = None;
    let mut last: Option<char> = None;
    let mut open: Option<OpenLink> = None;
    let mut link_depth = 0usize;
    let mut image_depth = 0usize;
    let mut code_depth = 0usize;
    // The same extensions as `spans`, so what is styled as a link and what is
    // clickable agree. GFM autolink literals have no parser option: like the
    // HTML exporter, they are scanned from the text events.
    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        // A link's label spans every event between its Start and its own End.
        if let Some(link) = open.as_mut()
            && !(matches!(event, Event::End(TagEnd::Link)) && link_depth == 1)
        {
            link.cover(&range);
        }
        match event {
            Event::Start(tag) => {
                flush_run(&mut run, &mut last, &mut links);
                last = None;
                match tag {
                    Tag::Link {
                        link_type,
                        dest_url,
                        ..
                    } => {
                        if link_depth == 0 && image_depth == 0 {
                            open = Some(OpenLink {
                                link_type,
                                source: range,
                                label: None,
                                target: link_target(&dest_url, link_type),
                            });
                        }
                        link_depth += 1;
                    }
                    Tag::Image { .. } => image_depth += 1,
                    Tag::CodeBlock(_) => code_depth += 1,
                    _ => {}
                }
            }
            Event::End(end) => {
                flush_run(&mut run, &mut last, &mut links);
                last = None;
                match end {
                    TagEnd::Link => {
                        link_depth = link_depth.saturating_sub(1);
                        if link_depth == 0
                            && let Some(pending) = open.take()
                            && let Some(link) = pending.finish(text, &range)
                        {
                            links.push(link);
                        }
                    }
                    TagEnd::Image => image_depth = image_depth.saturating_sub(1),
                    TagEnd::CodeBlock => code_depth = code_depth.saturating_sub(1),
                    _ => {}
                }
            }
            Event::Text(content) => {
                if open.is_none() && image_depth == 0 && code_depth == 0 {
                    run.get_or_insert_with(|| TextRun {
                        text: String::new(),
                        sources: Vec::new(),
                    })
                    .push(text, &content, range);
                } else {
                    flush_run(&mut run, &mut last, &mut links);
                    last = content.chars().next_back();
                }
            }
            // A soft or hard line break is a word boundary: a URL starting
            // the next line is a literal even when the previous line ended
            // with a letter, as the GFM preview renders it.
            Event::SoftBreak | Event::HardBreak => {
                flush_run(&mut run, &mut last, &mut links);
                last = None;
            }
            _ => flush_run(&mut run, &mut last, &mut links),
        }
    }
    flush_run(&mut run, &mut last, &mut links);
    // Front matter is metadata, not Markdown, just as in `spans`.
    if let Some(front) = front_matter(text) {
        links.retain(|link| !(front.start <= link.source.start && link.source.end <= front.end));
    }
    links.sort_by_key(|link| link.source.start);
    links
}

/// The link whose clickable label covers `byte`, a byte offset into `text`.
/// The syntax around the label (brackets, destination) is not part of a link.
#[cfg(test)]
pub fn link_at(text: &str, byte: usize) -> Option<Link> {
    link_at_in(&links(text), byte)
}

/// The link in a pre-parsed sorted slice whose clickable label covers `byte`.
pub fn link_at_in(links: &[Link], byte: usize) -> Option<Link> {
    let idx = links.partition_point(|link| link.text.end <= byte);
    links
        .get(idx)
        .filter(|link| link.text.start <= byte && byte < link.text.end)
        .cloned()
}

/// [`link_at`] for egui's cursor indices: `char_index` counts `char`s from the
/// start of `text`, the way `CCursor::index` does.
#[cfg(test)]
pub fn link_at_char(text: &str, char_index: usize) -> Option<Link> {
    let byte = text
        .char_indices()
        .nth(char_index)
        .map_or(text.len(), |(at, _)| at);
    link_at(text, byte)
}

/// Whether `target` is an absolute URL a browser can open: `http://`,
/// `https://` or `mailto:`, in any letter case. Relative targets and other
/// schemes (`file:`, `javascript:`, …) are rejected.
pub fn openable(target: &str) -> bool {
    ["http://", "https://", "mailto:"].iter().any(|scheme| {
        target
            .get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })
}

/// A `Start(Link)` whose `End(Link)` has not been seen yet.
struct OpenLink {
    link_type: LinkType,
    source: Range<usize>,
    label: Option<Range<usize>>,
    target: String,
}

impl OpenLink {
    /// Widens the label to cover one event inside the link.
    fn cover(&mut self, range: &Range<usize>) {
        match &mut self.label {
            Some(label) => {
                label.start = label.start.min(range.start);
                label.end = label.end.max(range.end);
            }
            None => self.label = Some(range.clone()),
        }
    }

    fn finish(mut self, text: &str, end: &Range<usize>) -> Option<Link> {
        // A link without label text has nothing to click.
        let label = self.label?;
        // pulldown's range for `[label][]` stops before the trailing `[]`.
        if self.link_type == LinkType::Collapsed
            && text
                .get(end.end..)
                .is_some_and(|tail| tail.starts_with("[]"))
        {
            self.source.end = end.end + 2;
        }
        Some(Link {
            source: self.source,
            text: label,
            target: self.target,
        })
    }
}

fn link_target(dest: &str, link_type: LinkType) -> String {
    // pulldown strips `mailto:` from `<user@example.com>` autolinks.
    if link_type == LinkType::Email && !dest.starts_with("mailto:") {
        format!("mailto:{dest}")
    } else {
        dest.to_owned()
    }
}

/// Directly adjacent text events merged back into one decoded string, with
/// the source range of every char: pulldown splits text at entities and at
/// potential emphasis delimiters, while autolink boundaries span the joined
/// text (the exporter merges the same way).
struct TextRun {
    text: String,
    sources: Vec<Range<usize>>,
}

impl TextRun {
    fn push(&mut self, source: &str, text: &str, range: Range<usize>) {
        self.text.push_str(text);
        let raw = source.get(range.clone()).unwrap_or_default();
        if text == raw {
            self.sources.extend(
                text.char_indices()
                    .map(|(at, c)| range.start + at..range.start + at + c.len_utf8()),
            );
        } else {
            // An HTML entity (`&amp;` → `&`) spans more source bytes than
            // decoded ones; the whole entity is the source of each char.
            self.sources
                .extend(std::iter::repeat_n(range, text.chars().count()));
        }
    }

    /// Maps a byte range of `self.text` back to the source.
    fn source_range(&self, range: Range<usize>) -> Range<usize> {
        let chars_before = |at: usize| self.text[..at].chars().count();
        let first = chars_before(range.start);
        let last = chars_before(range.end) - 1;
        self.sources[first].start..self.sources[last].end
    }
}

/// Emits the links of a finished text run, then folds its last char into the
/// autolink boundary state.
fn flush_run(run: &mut Option<TextRun>, last: &mut Option<char>, links: &mut Vec<Link>) {
    let Some(run) = run.take() else {
        return;
    };
    for auto in literal_links(&run.text, *last) {
        let range = run.source_range(auto.start..auto.end);
        links.push(Link {
            source: range.clone(),
            text: range,
            target: auto.href,
        });
    }
    *last = run.text.chars().next_back();
}

// GFM autolink literals follow the rules the preview implements in
// `crates/markdown/src/export.rs`: the boundary is reset at every line break,
// so a literal the preview renders as an anchor is also the one Ctrl+Click
// opens.

struct AutoLink {
    start: usize,
    end: usize,
    href: String,
}

/// All autolink literals of one text run, as byte ranges of `text`.
fn literal_links(text: &str, mut prev: Option<char>) -> Vec<AutoLink> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(link) = next_autolink(&text[at..], prev) {
        let start = at + link.start;
        let end = at + link.end;
        prev = text[at..end].chars().next_back();
        at = end;
        found.push(AutoLink {
            start,
            end,
            href: link.href,
        });
    }
    found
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
    // the block range itself was already trimmed; trim trailing line breaks
    // only where a span does not continue immediately into another code-block
    // span, so empty/trailing blank lines inside a fenced block stay joined.
    for i in 0..spans.len() {
        let continues_code = spans[i].style.code_block
            && spans.get(i + 1).is_some_and(|next| {
                next.style.code_block && next.range.start == spans[i].range.end
            });
        if continues_code {
            continue;
        }
        let span = &mut spans[i];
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
    fn images_take_the_target_after_a_nested_alt() {
        let text = "![foo [bar](/url)](/url2)\n";
        let found = images(text);
        assert_eq!(found.len(), 1);
        assert_eq!(&text[found[0].target.clone()], "/url2");
    }

    #[test]
    fn images_keep_angle_targets_with_spaces_and_balance_bare_parentheses() {
        let text = concat!(
            "![a](<my pics/a (1).png>)\n",
            "![b](<my pics/b (2).png> \"title\")\n",
            "![c](pics/c(1).png)\n",
            "![d](pics/d.png \"title\")\n",
        );
        let found = images(text);
        let targets: Vec<&str> = found
            .iter()
            .map(|image| &text[image.target.clone()])
            .collect();
        assert_eq!(
            targets,
            [
                "<my pics/a (1).png>",
                "<my pics/b (2).png>",
                "pics/c(1).png",
                "pics/d.png",
            ]
        );
        assert_eq!(&text[found[0].source.clone()], "![a](<my pics/a (1).png>)");
        // What the preview's resolver sees after trimming the angle brackets.
        assert_eq!(
            text[found[0].target.clone()].trim_matches(['<', '>']),
            "my pics/a (1).png"
        );
        assert_eq!(
            text[found[1].target.clone()].trim_matches(['<', '>']),
            "my pics/b (2).png"
        );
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
                styled(7..21, |style| style.code_block = true),
                styled(21..24, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
            ],
        );
    }

    #[test]
    fn empty_and_trailing_blank_fenced_code_blocks_stay_contiguous() {
        assert_spans(
            "```\n\n```",
            &[
                styled(0..3, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
                styled(3..5, |style| style.code_block = true),
                styled(5..8, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
            ],
        );
        assert_spans(
            "```\ncode\n\n```\n",
            &[
                styled(0..3, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
                styled(3..10, |style| style.code_block = true),
                styled(10..13, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
            ],
        );
        assert_spans(
            "```\na\n```\n```\nb\n```",
            &[
                styled(0..3, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
                styled(3..6, |style| style.code_block = true),
                styled(6..9, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
                styled(10..13, |style| {
                    style.code_block = true;
                    style.marker = true;
                }),
                styled(13..16, |style| style.code_block = true),
                styled(16..19, |style| {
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
    fn front_matter_becomes_structured_metadata_spans() {
        assert_spans(
            "---\ntitle: Hi\n---\nbody\n",
            &[
                styled(0..4, |style| {
                    style.front_matter = true;
                    style.marker = true;
                }),
                styled(4..9, |style| {
                    style.front_matter = true;
                    style.code_token = Some(CodeToken::Keyword);
                }),
                styled(9..14, |style| style.front_matter = true),
                styled(14..18, |style| {
                    style.front_matter = true;
                    style.marker = true;
                }),
            ],
        );
        assert_spans(
            "---\na: 1\n...\nbody",
            &[
                styled(0..4, |style| {
                    style.front_matter = true;
                    style.marker = true;
                }),
                styled(4..5, |style| {
                    style.front_matter = true;
                    style.code_token = Some(CodeToken::Keyword);
                }),
                styled(5..9, |style| style.front_matter = true),
                styled(9..13, |style| {
                    style.front_matter = true;
                    style.marker = true;
                }),
            ],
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

    /// Checks every link's range contract and compares its source, label and
    /// target slices with the expected ones.
    fn assert_links(text: &str, expected: &[(&str, &str, &str)]) {
        let actual = links(text);
        for link in &actual {
            for range in [&link.source, &link.text] {
                assert!(
                    text.is_char_boundary(range.start)
                        && text.is_char_boundary(range.end)
                        && range.start < range.end
                        && range.end <= text.len(),
                    "not an in-bounds char range: {link:?}"
                );
            }
            assert!(
                link.source.start <= link.text.start && link.text.end <= link.source.end,
                "label outside source: {link:?}"
            );
        }
        let slices: Vec<(&str, &str, &str)> = actual
            .iter()
            .map(|link| {
                (
                    &text[link.source.clone()],
                    &text[link.text.clone()],
                    link.target.as_str(),
                )
            })
            .collect();
        assert_eq!(slices, expected, "links of {text:?}");
    }

    #[test]
    fn links_find_inline_autolinks_references_and_literals() {
        let text = concat!(
            "See [docs](https://example.com/docs), <https://auto.example>, <me@example.com>, ",
            "[manual][ref], [shortcut], [collapsed][], www.example.com and https://literal.example/x.\n\n",
            "[ref]: https://ref.example \"Title\"\n",
            "[shortcut]: https://short.example\n",
            "[collapsed]: https://collapsed.example\n",
        );
        assert_links(
            text,
            &[
                (
                    "[docs](https://example.com/docs)",
                    "docs",
                    "https://example.com/docs",
                ),
                (
                    "<https://auto.example>",
                    "https://auto.example",
                    "https://auto.example",
                ),
                (
                    "<me@example.com>",
                    "me@example.com",
                    "mailto:me@example.com",
                ),
                ("[manual][ref]", "manual", "https://ref.example"),
                ("[shortcut]", "shortcut", "https://short.example"),
                ("[collapsed][]", "collapsed", "https://collapsed.example"),
                (
                    "www.example.com",
                    "www.example.com",
                    "http://www.example.com",
                ),
                (
                    "https://literal.example/x",
                    "https://literal.example/x",
                    "https://literal.example/x",
                ),
            ],
        );
    }

    #[test]
    fn links_keep_nested_brackets_escapes_titles_and_balanced_urls() {
        let text = concat!(
            "[wiki](https://example.com/a_(b)_c \"A title\") ",
            "[nested [brackets] here](https://example.com/n) ",
            "[a\\]b \\[c](https://example.com/escaped) ",
            "[angle](<https://example.com/a b> 't') ",
            "[escaped paren](https://example.com/x\\)y)\n",
        );
        assert_links(
            text,
            &[
                (
                    "[wiki](https://example.com/a_(b)_c \"A title\")",
                    "wiki",
                    "https://example.com/a_(b)_c",
                ),
                (
                    "[nested [brackets] here](https://example.com/n)",
                    "nested [brackets] here",
                    "https://example.com/n",
                ),
                (
                    "[a\\]b \\[c](https://example.com/escaped)",
                    "a\\]b \\[c",
                    "https://example.com/escaped",
                ),
                (
                    "[angle](<https://example.com/a b> 't')",
                    "angle",
                    "https://example.com/a b",
                ),
                (
                    "[escaped paren](https://example.com/x\\)y)",
                    "escaped paren",
                    "https://example.com/x)y",
                ),
            ],
        );
    }

    #[test]
    fn links_cover_markup_and_images_in_labels_but_not_images_or_their_links() {
        assert_links(
            "[**bold** and `code`](https://example.com/formatted) [a ![img](i.png)](https://example.com/outer)",
            &[
                (
                    "[**bold** and `code`](https://example.com/formatted)",
                    "**bold** and `code`",
                    "https://example.com/formatted",
                ),
                (
                    "[a ![img](i.png)](https://example.com/outer)",
                    "a ![img](i.png)",
                    "https://example.com/outer",
                ),
            ],
        );
        assert_links("![alt](https://example.com/pic.png)", &[]);
        assert_links(
            "![alt https://literal.example/pic and [inner](https://inner.example)](https://example.com/pic.png)",
            &[],
        );
    }

    #[test]
    fn links_skip_code_math_and_escaped_brackets() {
        let text = concat!(
            "`[inline](https://code.example)` and https://after-code.example\n\n",
            "$[math](https://math.example)$\n\n",
            "$$\n[display](https://display.example)\n$$\n\n",
            "```\n[fenced](https://fenced.example)\n```\n\n",
            "    [indented](https://indented.example)\n\n",
            "[def]: https://definition.example\n",
        );
        assert_links(
            text,
            &[(
                "https://after-code.example",
                "https://after-code.example",
                "https://after-code.example",
            )],
        );
        // An escaped bracket is not a link; the bare URL in the parentheses
        // is still a GFM literal, exactly as the HTML exporter renders it.
        assert_links(
            "\\[escaped](https://escaped.example) and [x](https://real.example)",
            &[
                (
                    "https://escaped.example",
                    "https://escaped.example",
                    "https://escaped.example",
                ),
                ("[x](https://real.example)", "x", "https://real.example"),
            ],
        );
    }

    #[test]
    fn links_trim_literal_punctuation_and_decode_entities() {
        assert_links(
            "See (www.example.com/a(b)), ok.",
            &[(
                "www.example.com/a(b)",
                "www.example.com/a(b)",
                "http://www.example.com/a(b)",
            )],
        );
        assert_links(
            "https://example.com/x&amp;y and https://example.com/a_b_c",
            &[
                (
                    "https://example.com/x&amp;y",
                    "https://example.com/x&amp;y",
                    "https://example.com/x&y",
                ),
                (
                    "https://example.com/a_b_c",
                    "https://example.com/a_b_c",
                    "https://example.com/a_b_c",
                ),
            ],
        );
    }

    #[test]
    fn links_report_byte_ranges_and_lookup_accepts_bytes_or_chars() {
        let text = "前 [中 文](https://example.com/路径) 后 <https://b.example> 完";
        let found = links(text);
        assert_eq!(found.len(), 2, "{found:?}");
        let open = text.find('[').unwrap();
        let after_first = text.find(") 后").unwrap() + 1;
        let label = text.find('中').unwrap();
        let label_end = label + "中 文".len();
        assert_eq!(found[0].source, open..after_first);
        assert_eq!(
            &text[found[0].source.clone()],
            "[中 文](https://example.com/路径)"
        );
        assert_eq!(found[0].text, label..label_end);
        assert_eq!(found[0].target, "https://example.com/路径");

        let lt = text.find('<').unwrap();
        let gt = text.find("> 完").unwrap();
        assert_eq!(found[1].source, lt..gt + 1);
        assert_eq!(found[1].text, lt + 1..gt);
        assert_eq!(found[1].target, "https://b.example");

        // Only label bytes belong to the link: brackets and destination do not.
        assert_eq!(link_at(text, label), Some(found[0].clone()));
        assert_eq!(
            link_at(text, label_end - '文'.len_utf8()),
            Some(found[0].clone())
        );
        assert_eq!(link_at(text, label_end), None);
        assert_eq!(link_at(text, open), None);
        let destination = text.find("https://example.com/路径").unwrap();
        assert_eq!(link_at(text, destination), None);
        assert_eq!(link_at(text, lt + 1), Some(found[1].clone()));
        assert_eq!(link_at(text, gt), None);
        assert_eq!(link_at(text, text.len()), None);

        // egui's cursor counts chars; the helper converts before looking up.
        let label_char = text[..label].chars().count();
        let label_end_char = text[..label_end].chars().count();
        assert_eq!(link_at_char(text, label_char), Some(found[0].clone()));
        assert_eq!(
            link_at_char(text, label_end_char - 1),
            Some(found[0].clone())
        );
        assert_eq!(link_at_char(text, label_end_char), None);
        assert_eq!(link_at_char(text, 0), None);
        assert_eq!(link_at_char(text, text.chars().count()), None);
        assert_eq!(link_at_char(text, text.chars().count() + 10), None);
    }

    #[test]
    fn links_skip_front_matter_and_return_every_scheme() {
        let text = concat!(
            "---\n",
            "link: [meta](https://meta.example)\n",
            "---\n",
            "[local](docs/guide.md), [jump](#top), [script](javascript:alert(1)), ",
            "[mail](mailto:team@example.com)\n\n",
            "| col |\n| --- |\n| [cell](https://cell.example) |\n",
        );
        assert_links(
            text,
            &[
                ("[local](docs/guide.md)", "local", "docs/guide.md"),
                ("[jump](#top)", "jump", "#top"),
                (
                    "[script](javascript:alert(1))",
                    "script",
                    "javascript:alert(1)",
                ),
                (
                    "[mail](mailto:team@example.com)",
                    "mail",
                    "mailto:team@example.com",
                ),
                (
                    "[cell](https://cell.example)",
                    "cell",
                    "https://cell.example",
                ),
            ],
        );
    }

    #[test]
    fn links_report_only_the_outermost_link_for_a_click() {
        assert_links("[](https://empty.example)", &[]);
        assert_links(
            "[a <https://inside.example>](https://outer.example)",
            &[(
                "[a <https://inside.example>](https://outer.example)",
                "a <https://inside.example>",
                "https://outer.example",
            )],
        );
        // GFM literals inside an inline link's label are part of that link.
        assert_links(
            "[www.example.com](https://target.example)",
            &[(
                "[www.example.com](https://target.example)",
                "www.example.com",
                "https://target.example",
            )],
        );
    }

    #[test]
    fn openable_accepts_only_browser_schemes() {
        for target in [
            "http://a.example",
            "HTTPS://a.example",
            "MailTo:a@b.example",
        ] {
            assert!(openable(target), "{target}");
        }
        for target in [
            "",
            "https:/a",
            "www.a.example",
            "ftp://a.example",
            "javascript:x",
            "中https://a",
        ] {
            assert!(!openable(target), "{target}");
        }
    }

    #[test]
    fn links_find_literals_after_soft_and_hard_breaks() {
        assert_links(
            "line one\nhttps://next-line.example",
            &[(
                "https://next-line.example",
                "https://next-line.example",
                "https://next-line.example",
            )],
        );
        assert_links(
            "line one  \nhttps://hard.example",
            &[(
                "https://hard.example",
                "https://hard.example",
                "https://hard.example",
            )],
        );
        assert_links(
            "line one\\\nwww.hard-next.example",
            &[(
                "www.hard-next.example",
                "www.hard-next.example",
                "http://www.hard-next.example",
            )],
        );
        assert_links(
            "line one\nnext@example.com and https://second.example",
            &[
                (
                    "next@example.com",
                    "next@example.com",
                    "mailto:next@example.com",
                ),
                (
                    "https://second.example",
                    "https://second.example",
                    "https://second.example",
                ),
            ],
        );
        // Wrapped literals inside list items and block quotes.
        assert_links(
            "- item\n  https://list.example/a\n- next\n  www.list.example\n",
            &[
                (
                    "https://list.example/a",
                    "https://list.example/a",
                    "https://list.example/a",
                ),
                (
                    "www.list.example",
                    "www.list.example",
                    "http://www.list.example",
                ),
            ],
        );
        assert_links(
            "> quoted\n> https://quote.example\n",
            &[(
                "https://quote.example",
                "https://quote.example",
                "https://quote.example",
            )],
        );
    }

    #[test]
    fn links_ignore_code_and_math_after_line_breaks() {
        assert_links("line one\n`https://code.example`\n", &[]);
        assert_links("line one\n```\nhttps://fenced.example\n```\n", &[]);
        assert_links("line one\n$x https://math.example$\n", &[]);
    }
}
