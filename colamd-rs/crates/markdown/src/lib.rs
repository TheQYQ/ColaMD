//! Markdown parsing and serialization.
//!
//! Round-trip: `markdown → parse() → Vec<Block> → serialize() → markdown`.

pub mod export;

use colamd_document::{Block, ListItem};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// Parses markdown text into a block tree.
pub fn parse(markdown: &str) -> Vec<Block> {
    let opts = Options::empty();
    let events: Vec<Event> = Parser::new_ext(markdown, opts).collect();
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
                _ => {}
            },
            Event::End(tag) => {
                let frame = stack.pop();
                let Some(frame) = frame else { continue };
                if *tag == TagEnd::Item {
                    // Items belong to their parent list, not to the block tree.
                    let Frame::ListItem(children) = frame else {
                        continue;
                    };
                    if let Some(Frame::List { items, .. }) = stack.last_mut() {
                        items.push(ListItem { children });
                    }
                } else if let Some(block) = frame.into_block() {
                    if let Some(parent) = stack.last_mut() {
                        parent.push_child(block);
                    } else {
                        root.push(block);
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
}

impl Frame {
    fn push_text(&mut self, text: &str) {
        match self {
            Frame::Paragraph(s) | Frame::Heading { text: s, .. } => s.push_str(text),
            Frame::CodeBlock { code, .. } => code.push_str(text),
            // Tight list items have no Paragraph frame around their text, so
            // collect it into one here; loose items get the same shape.
            Frame::ListItem(children) => match children.last_mut() {
                Some(Block::Paragraph { text: t }) => t.push_str(text),
                _ => children.push(Block::Paragraph {
                    text: text.to_string(),
                }),
            },
            Frame::BlockQuote(_) | Frame::List { .. } => {}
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
            Frame::ListItem(_) => None,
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
            format!("{}.", start + i as u64)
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
}
