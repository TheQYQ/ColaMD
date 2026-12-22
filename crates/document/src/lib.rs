//! Document model: block tree (Rust equivalent of muya's TState).
//!
//! A markdown document is a flat list of top-level `Block`s. Container
//! blocks (blockquote, list) nest children recursively.

pub mod history;
pub mod outline;

/// A markdown block.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Plain paragraph.
    Paragraph { text: String },
    /// ATX heading (`# ...` through `###### ...`).
    Heading { level: u8, text: String },
    /// Fenced or indented code block.
    CodeBlock {
        language: Option<String>,
        code: String,
    },
    /// Thematic break (`---`, `***`, `___`).
    ThematicBreak,
    /// Block quote (`> ...`).
    BlockQuote { children: Vec<Block> },
    /// Bullet or ordered list.
    List {
        ordered: bool,
        start: u64,
        tight: bool,
        items: Vec<ListItem>,
    },
    /// Markdown the model cannot represent yet, kept as canonical markdown
    /// text (tables, footnote definitions).
    Raw { text: String },
}

/// A list item containing nested blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    pub children: Vec<Block>,
}

impl Block {
    /// Returns the plain text content of this block (for leaf blocks).
    pub fn text(&self) -> &str {
        match self {
            Block::Paragraph { text } => text,
            Block::Heading { text, .. } => text,
            Block::CodeBlock { code, .. } => code,
            Block::Raw { text } => text,
            _ => "",
        }
    }
}
