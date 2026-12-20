//! Syntax highlighting for code blocks using syntect.

use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

/// A syntax highlighter that produces colored line segments.
pub struct SyntaxHighlighter {
    syntax_set: SyntaxSet,
    theme: Theme,
}

/// A highlighted segment within a line.
pub struct HighlightSegment {
    pub start: usize,
    pub end: usize,
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl SyntaxHighlighter {
    /// Creates a highlighter with the default dark theme.
    pub fn new() -> Self {
        Self {
            syntax_set: SyntaxSet::load_defaults_newlines(),
            theme: ThemeSet::load_defaults().themes["base16-ocean.dark"].clone(),
        }
    }

    /// Highlights a code block and returns per-line segments.
    ///
    /// `language` is the fence language tag (e.g. "rust", "python").
    /// Returns one `Vec<HighlightSegment>` per line of code.
    pub fn highlight_block(
        &self,
        code: &str,
        language: Option<&str>,
    ) -> Vec<Vec<HighlightSegment>> {
        let syntax = language
            .and_then(|lang| self.syntax_set.find_syntax_by_token(lang))
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());

        let mut h = HighlightLines::new(syntax, &self.theme);
        let mut result = Vec::new();

        for line in LinesWithEndings::from(code) {
            let mut segments = Vec::new();
            if let Ok(ranges) = h.highlight_line(line, &self.syntax_set) {
                let mut offset = 0;
                for (style, text) in ranges {
                    let len = text.trim_end_matches(['\n', '\r']).len();
                    if len > 0 {
                        segments.push(HighlightSegment {
                            start: offset,
                            end: offset + len,
                            r: style.foreground.r as f32 / 255.0,
                            g: style.foreground.g as f32 / 255.0,
                            b: style.foreground.b as f32 / 255.0,
                        });
                    }
                    offset += text.len();
                }
            }
            result.push(segments);
        }

        result
    }
}

impl Default for SyntaxHighlighter {
    fn default() -> Self {
        Self::new()
    }
}
