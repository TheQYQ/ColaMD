//! Markdown parsing and serialization.
//!
//! Round-trip: `markdown → parse() → Vec<Block> → serialize() → markdown`.

pub mod export;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use sodamd_document::{Block, ListItem};

/// The GFM extensions: tables, strikethrough, task lists and blockquote alerts.
pub(crate) fn gfm_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
}

/// Parses markdown text into a block tree.
pub fn parse(markdown: &str) -> Vec<Block> {
    let events: Vec<Event> = Parser::new_ext(markdown, gfm_options()).collect();
    build_blocks(&events)
}

/// Serializes a block tree back to markdown text.
pub fn serialize(blocks: &[Block]) -> String {
    let mut out = render_blocks(blocks);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Builds blocks from pulldown-cmark events using a stack.
fn build_blocks(events: &[Event]) -> Vec<Block> {
    let mut root: Vec<Block> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();

    for event in events {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => stack.push(Frame::Paragraph(String::new())),
                Tag::Heading { level, .. } => {
                    stack.push(Frame::Heading {
                        level: *level as u8,
                        text: String::new(),
                    });
                }
                Tag::CodeBlock(kind) => {
                    let language = match kind {
                        CodeBlockKind::Fenced(lang) if !lang.is_empty() => Some(lang.to_string()),
                        _ => None,
                    };
                    stack.push(Frame::CodeBlock {
                        language,
                        code: String::new(),
                    });
                }
                Tag::BlockQuote(_) => stack.push(Frame::BlockQuote(Vec::new())),
                Tag::List(start) => stack.push(Frame::List {
                    ordered: start.is_some(),
                    start: start.unwrap_or(1),
                    items: Vec::new(),
                }),
                Tag::Item => stack.push(Frame::ListItem(Vec::new())),
                Tag::Table(alignments) => stack.push(Frame::Table {
                    alignments: alignments.clone(),
                    head: Vec::new(),
                    rows: Vec::new(),
                }),
                Tag::TableRow => stack.push(Frame::TableRow(Vec::new())),
                Tag::TableCell => stack.push(Frame::TableCell(String::new())),
                _ => {}
            },
            Event::End(tag) => {
                // Inline end tags (emphasis, links, strikethrough, …) have no
                // frame of their own; popping on them would end the block that
                // contains them.
                if !stack.last().is_some_and(|frame| frame.closes(tag)) {
                    continue;
                }
                let frame = stack.pop().expect("frame checked above");
                match frame {
                    // Items belong to their parent list, not to the block tree.
                    Frame::ListItem(children) => {
                        if let Some(Frame::List { items, .. }) = stack.last_mut() {
                            items.push(ListItem { children });
                        }
                    }
                    Frame::TableCell(text) => {
                        match stack.last_mut() {
                            Some(Frame::TableRow(cells)) => cells.push(text),
                            // The header row has no TableRow frame of its own.
                            Some(Frame::Table { head, .. }) => head.push(text),
                            _ => {}
                        }
                    }
                    Frame::TableRow(cells) => {
                        if let Some(Frame::Table { head, rows, .. }) = stack.last_mut() {
                            if head.is_empty() {
                                *head = cells;
                            } else {
                                rows.push(cells);
                            }
                        }
                    }
                    frame => {
                        if let Some(block) = frame.into_block() {
                            if let Some(parent) = stack.last_mut() {
                                parent.push_child(block);
                            } else {
                                root.push(block);
                            }
                        }
                    }
                }
            }
            Event::Rule => push_block(&mut root, &mut stack, Block::ThematicBreak),
            Event::Text(text) => {
                if let Some(frame) = stack.last_mut() {
                    frame.push_text(text);
                }
            }
            Event::Code(code) => {
                // Inline code has no block-level representation; keep the
                // delimiters in the text so the content itself survives.
                if let Some(frame) = stack.last_mut() {
                    frame.push_text(&format!("`{code}`"));
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(frame) = stack.last_mut() {
                    frame.push_text("\n");
                }
            }
            _ => {}
        }
    }

    root
}

fn push_block(root: &mut Vec<Block>, stack: &mut [Frame], block: Block) {
    if let Some(parent) = stack.last_mut() {
        parent.push_child(block);
    } else {
        root.push(block);
    }
}

/// Internal stack frame during parsing.
enum Frame {
    Paragraph(String),
    Heading {
        level: u8,
        text: String,
    },
    CodeBlock {
        language: Option<String>,
        code: String,
    },
    BlockQuote(Vec<Block>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
    },
    ListItem(Vec<Block>),
    Table {
        alignments: Vec<Alignment>,
        head: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    TableRow(Vec<String>),
    TableCell(String),
}

impl Frame {
    /// Whether this frame is the one `end` closes.
    fn closes(&self, end: &TagEnd) -> bool {
        matches!(
            (self, end),
            (Frame::Paragraph(_), TagEnd::Paragraph)
                | (Frame::Heading { .. }, TagEnd::Heading(_))
                | (Frame::CodeBlock { .. }, TagEnd::CodeBlock)
                | (Frame::BlockQuote(_), TagEnd::BlockQuote(_))
                | (Frame::List { .. }, TagEnd::List(_))
                | (Frame::ListItem(_), TagEnd::Item)
                | (Frame::Table { .. }, TagEnd::Table)
                | (Frame::TableRow(_), TagEnd::TableRow)
                | (Frame::TableCell(_), TagEnd::TableCell)
        )
    }

    fn push_text(&mut self, text: &str) {
        match self {
            Frame::Paragraph(s) | Frame::Heading { text: s, .. } => s.push_str(text),
            Frame::CodeBlock { code, .. } => code.push_str(text),
            // Cells are single lines: a soft break inside one becomes a space.
            Frame::TableCell(cell) => cell.push_str(&text.replace('\n', " ")),
            // Tight list items have no Paragraph frame around their text, so
            // collect it into one here; loose items get the same shape.
            Frame::ListItem(children) => match children.last_mut() {
                Some(Block::Paragraph { text: t }) => t.push_str(text),
                _ => children.push(Block::Paragraph {
                    text: text.to_string(),
                }),
            },
            Frame::BlockQuote(_)
            | Frame::List { .. }
            | Frame::Table { .. }
            | Frame::TableRow(_) => {}
        }
    }

    fn push_child(&mut self, block: Block) {
        match self {
            Frame::BlockQuote(children) | Frame::ListItem(children) => children.push(block),
            _ => {}
        }
    }

    fn into_block(self) -> Option<Block> {
        match self {
            // Empty paragraphs are parser artifacts (e.g. a line made only of
            // inline HTML); they cannot be represented in markdown again.
            Frame::Paragraph(text) => (!text.is_empty()).then_some(Block::Paragraph { text }),
            Frame::Heading { level, text } => Some(Block::Heading { level, text }),
            Frame::CodeBlock { language, code } => Some(Block::CodeBlock { language, code }),
            Frame::BlockQuote(children) => Some(Block::BlockQuote { children }),
            Frame::List {
                ordered,
                start,
                items,
            } => Some(Block::List {
                ordered,
                start,
                tight: true,
                items,
            }),
            Frame::Table {
                alignments,
                head,
                rows,
            } => Some(Block::Raw {
                text: render_table(&alignments, &head, &rows),
            }),
            Frame::ListItem(_) | Frame::TableRow(_) | Frame::TableCell(_) => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Serialization
// ---------------------------------------------------------------------------

/// Renders blocks as markdown, separated by blank lines.
fn render_blocks(blocks: &[Block]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        // Two lists of the same kind in a row would merge into one on re-parse;
        // an HTML comment is an invisible separator that ends the first list.
        if i > 0
            && matches!(blocks[i - 1], Block::List { .. })
            && matches!(block, Block::List { .. })
        {
            parts.push("<!-- -->".to_string());
        }
        parts.push(render_block(block));
    }
    parts.join("\n\n")
}

fn render_block(block: &Block) -> String {
    match block {
        Block::Paragraph { text } => escape_text(text),
        Block::Heading { level, text } => {
            let hashes = "#".repeat(*level as usize);
            let text = escape_text(text);
            if text.is_empty() {
                hashes
            } else {
                format!("{hashes} {text}")
            }
        }
        Block::CodeBlock { language, code } => render_code_block(language.as_deref(), code),
        Block::ThematicBreak => "---".to_string(),
        Block::BlockQuote { children } => render_block_quote(children),
        Block::List {
            ordered,
            start,
            items,
            ..
        } => render_list(*ordered, *start, items),
        Block::Raw { text } => text.clone(),
    }
}

fn render_block_quote(children: &[Block]) -> String {
    let inner = render_blocks(children);
    if inner.is_empty() {
        return ">".to_string();
    }
    inner
        .lines()
        .map(|line| {
            if line.is_empty() {
                ">".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_list(ordered: bool, start: u64, items: &[ListItem]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let marker = if ordered {
            format!("{}.", start.saturating_add(i as u64))
        } else {
            "-".to_string()
        };
        let indent = " ".repeat(marker.len() + 1);
        let inner = render_blocks(&item.children);
        if inner.is_empty() {
            parts.push(marker);
            continue;
        }
        // The marker sits alone on its line and the content is indented under
        // it: appending content to the marker can fuse into other block
        // syntax (e.g. `- - -` is a thematic break).
        let mut rendered = marker;
        for line in inner.lines() {
            rendered.push('\n');
            if !line.is_empty() {
                rendered.push_str(&indent);
                rendered.push_str(line);
            }
        }
        parts.push(rendered);
    }
    parts.join("\n\n")
}

fn render_code_block(language: Option<&str>, code: &str) -> String {
    // A backtick fence forbids backticks in the info string; tildes work for
    // any info string, so only fall back to them when required.
    let fence_char = if language.is_some_and(|lang| lang.contains('`')) {
        '~'
    } else {
        '`'
    };
    let longest_run = code
        .chars()
        .fold((0usize, 0usize), |(longest, run), c| {
            if c == fence_char {
                (longest.max(run + 1), run + 1)
            } else {
                (longest, 0)
            }
        })
        .0;
    let fence = fence_char.to_string().repeat((longest_run + 1).max(3));
    let mut out = String::new();
    out.push_str(&fence);
    if let Some(lang) = language {
        out.push_str(lang);
    }
    out.push('\n');
    out.push_str(code);
    if !code.is_empty() && !code.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&fence);
    out
}

/// Renders a parsed table back as a GFM pipe table.
fn render_table(alignments: &[Alignment], head: &[String], rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    push_table_row(&mut out, head);
    out.push('\n');
    let delimiters: Vec<String> = alignments
        .iter()
        .map(|alignment| match alignment {
            Alignment::None => "---".to_string(),
            Alignment::Left => ":--".to_string(),
            Alignment::Center => ":-:".to_string(),
            Alignment::Right => "--:".to_string(),
        })
        .collect();
    push_table_row(&mut out, &delimiters);
    for row in rows {
        out.push('\n');
        // GFM pads short rows and drops cells past the header width.
        let cells: Vec<String> = (0..head.len())
            .map(|i| row.get(i).cloned().unwrap_or_default())
            .collect();
        push_table_row(&mut out, &cells);
    }
    out
}

fn push_table_row(out: &mut String, cells: &[String]) {
    out.push('|');
    for cell in cells {
        out.push(' ');
        out.push_str(&cell.replace('|', "\\|"));
        out.push_str(" |");
    }
}

/// Escapes plain text so that parsing it yields exactly the same text back.
///
/// Every ASCII punctuation character is backslash-escaped (that keeps list
/// markers, headings, emphasis, links, code spans, HTML, entities and fences
/// from being interpreted), newlines and tabs become numeric character
/// references (a raw newline could start new blocks), and edge whitespace is
/// encoded so it is not trimmed by the parser.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let first = chars.iter().position(|c| !c.is_ascii_whitespace());
    let last = chars.iter().rposition(|c| !c.is_ascii_whitespace());
    for (i, &c) in chars.iter().enumerate() {
        let leading = first.is_none_or(|f| i < f);
        let trailing = last.is_none_or(|l| i > l);
        match c {
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            ' ' if leading || trailing => out.push_str("&#32;"),
            c if c.is_ascii_punctuation() => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(md: &str) -> Vec<Block> {
        let blocks = parse(md);
        let serialized = serialize(&blocks);
        let reparsed = parse(&serialized);
        assert_eq!(
            blocks, reparsed,
            "round-trip failed for {md:?}\nserialized: {serialized:?}"
        );
        blocks
    }

    #[test]
    fn parse_paragraph() {
        let blocks = parse("Hello world");
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            blocks[0],
            Block::Paragraph {
                text: "Hello world".to_string()
            }
        );
    }

    #[test]
    fn parse_heading() {
        let blocks = parse("# Title");
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            blocks[0],
            Block::Heading {
                level: 1,
                text: "Title".to_string()
            }
        );
    }

    #[test]
    fn parse_code_block() {
        let blocks = parse("```rust\nfn main() {}\n```");
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            blocks[0],
            Block::CodeBlock {
                language: Some("rust".to_string()),
                code: "fn main() {}\n".to_string()
            }
        );
    }

    #[test]
    fn parse_list() {
        let blocks = parse("- a\n- b");
        assert_eq!(blocks.len(), 1);
        match &blocks[0] {
            Block::List { ordered, items, .. } => {
                assert!(!ordered);
                assert_eq!(items.len(), 2);
                assert_eq!(
                    items[0].children,
                    vec![Block::Paragraph {
                        text: "a".to_string()
                    }]
                );
            }
            other => panic!("expected List, got {other:?}"),
        }
    }

    #[test]
    fn parse_blockquote() {
        let blocks = parse("> quoted");
        assert_eq!(blocks.len(), 1);
        match &blocks[0] {
            Block::BlockQuote { children } => {
                assert_eq!(children.len(), 1);
            }
            other => panic!("expected BlockQuote, got {other:?}"),
        }
    }

    #[test]
    fn parse_thematic_break() {
        let blocks = parse("---");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0], Block::ThematicBreak);
    }

    #[test]
    fn parse_drops_empty_paragraphs() {
        // A line holding only inline HTML parses to no blocks at all.
        assert_eq!(parse("<span></span>"), Vec::new());
        assert_eq!(parse("<!-- comment -->"), Vec::new());
    }

    #[test]
    fn roundtrip_paragraph() {
        roundtrip("Hello world");
    }

    #[test]
    fn roundtrip_heading() {
        roundtrip("## Subtitle");
    }

    #[test]
    fn roundtrip_code_block() {
        roundtrip("```python\nprint('hi')\n```");
    }

    #[test]
    fn roundtrip_setext_multiline_heading() {
        // Regression: heading text spanning lines used to serialize as an ATX
        // heading and lose the second line.
        let blocks = roundtrip("Foo\nbar\n===\n");
        assert_eq!(
            blocks[0],
            Block::Heading {
                level: 1,
                text: "Foo\nbar".to_string()
            }
        );
    }

    #[test]
    fn roundtrip_escapable_text() {
        // Regression: escape characters were lost, so text that looks like
        // block syntax was re-interpreted on the next parse.
        for md in [
            "\\## foo\n",
            "\\* not a list\n",
            "1\\. not a list\n",
            "\\> not a quote\n",
            "a \\* b \\_ c \\[ d \\] e\n",
            "foo\n    # bar\n",
            "foo\n    ***\n",
            "foo&#10;&#10;bar\n",
            "&#9;foo\n",
        ] {
            roundtrip(md);
        }
    }

    #[test]
    fn roundtrip_indented_code() {
        // Regression: indented code blocks used to serialize with broken
        // boundaries.
        let blocks = roundtrip("    aaa\n    bbb\n");
        assert_eq!(
            blocks[0],
            Block::CodeBlock {
                language: None,
                code: "aaa\nbbb\n".to_string()
            }
        );
    }

    #[test]
    fn roundtrip_code_containing_fence() {
        // Regression: code containing a fence line closed the block early.
        roundtrip("````\naaa\n```\n````\n");
        roundtrip("~~~\naaa\n```\n~~~\n");
    }

    #[test]
    fn roundtrip_empty_code_block() {
        // Regression: an extra newline turned empty code into "\n".
        assert_eq!(
            parse("```\n```"),
            vec![Block::CodeBlock {
                language: None,
                code: String::new()
            }]
        );
        roundtrip("```\n```\n");
        roundtrip("```rust\n```\n");
    }

    #[test]
    fn roundtrip_empty_blockquote() {
        assert_eq!(parse(">\n"), vec![Block::BlockQuote { children: vec![] }]);
        roundtrip(">\n");
    }

    #[test]
    fn roundtrip_list_item_blocks() {
        // Regression: nested blocks in a list item lost their indentation.
        roundtrip("1.  foo\n\n    ```\n    bar\n    ```\n\n    baz\n\n    > bam\n");
    }

    #[test]
    fn roundtrip_adjacent_lists() {
        roundtrip("- a\n- b\n\n+ c\n");
        roundtrip("1. a\n\n2) b\n");
    }

    #[test]
    fn roundtrip_trailing_space() {
        // Regression: trailing whitespace was trimmed, losing text.
        let blocks = roundtrip("Foo <span>\n");
        assert_eq!(
            blocks[0],
            Block::Paragraph {
                text: "Foo ".to_string()
            }
        );
    }

    #[test]
    fn inline_formatting_keeps_the_rest_of_the_paragraph() {
        // Regression: an inline end tag popped the paragraph frame, so
        // everything after the first emphasis was dropped.
        let blocks = roundtrip("**bold** and *italic* and [link](https://example.com) end");
        assert_eq!(
            blocks,
            vec![Block::Paragraph {
                text: "bold and italic and link end".to_string()
            }]
        );
    }

    #[test]
    fn parse_gfm_table_as_raw_markdown() {
        let blocks = roundtrip("| a | b |\n| --- | :-: |\n| 1 | 2 |");
        assert_eq!(
            blocks,
            vec![Block::Raw {
                text: "| a | b |\n| --- | :-: |\n| 1 | 2 |".to_string()
            }]
        );
    }

    #[test]
    fn parse_gfm_table_inside_a_quote() {
        let blocks = roundtrip("> | a | b |\n> | - | - |\n> | 1 | 2 |");
        let [Block::BlockQuote { children }] = blocks.as_slice() else {
            panic!("expected one block quote, got {blocks:?}");
        };
        assert_eq!(
            children,
            &vec![Block::Raw {
                text: "| a | b |\n| --- | --- |\n| 1 | 2 |".to_string()
            }]
        );
    }

    #[test]
    fn parse_gfm_table_keeps_escaped_pipes() {
        let blocks = roundtrip("| f\\|oo |\n| --- |\n| x |");
        assert_eq!(
            blocks,
            vec![Block::Raw {
                text: "| f\\|oo |\n| --- |\n| x |".to_string()
            }]
        );
    }

    #[test]
    fn render_ordered_list_saturates_at_u64_max() {
        let doc = vec![Block::List {
            ordered: true,
            start: u64::MAX,
            tight: true,
            items: vec![
                ListItem {
                    children: vec![Block::Paragraph {
                        text: "first".to_string(),
                    }],
                },
                ListItem {
                    children: vec![Block::Paragraph {
                        text: "second".to_string(),
                    }],
                },
            ],
        }];
        let rendered = render_blocks(&doc);
        assert!(rendered.contains(&format!("{}.", u64::MAX)));
        assert!(rendered.contains("second"));
    }

    #[test]
    fn parse_gfm_task_list_and_strikethrough() {
        let blocks = roundtrip("- [x] done\n- [ ] todo");
        let [Block::List { items, .. }] = blocks.as_slice() else {
            panic!("expected one list, got {blocks:?}");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(
            roundtrip("~~gone~~"),
            vec![Block::Paragraph {
                text: "gone".to_string()
            }]
        );
    }
}
