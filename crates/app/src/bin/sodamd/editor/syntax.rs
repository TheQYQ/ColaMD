//! Syntax token classification for code blocks.
//!
//! [`highlight`] refines the Markdown spans of a code block: syntect parses
//! the block's content and every stretch of it is tagged with a
//! [`CodeToken`], so the layout can colour keywords, strings and the like
//! without knowing anything about syntect.

use std::ops::Range;
use std::sync::OnceLock;

use syntect::parsing::{ParseState, ScopeStack, SyntaxSet};
use syntect::util::LinesWithEndings;

use super::markdown::{CodeToken, Span, Style};

/// One stretch of code content and the token kind covering it.
type Segment = (Range<usize>, Option<CodeToken>);

/// Marks code tokens with `CodeToken`s, leaving everything else alone.
pub fn highlight(text: &str, spans: Vec<Span>) -> Vec<Span> {
    if !spans.iter().any(|span| span.style.code_block) {
        return spans;
    }
    let syntaxes = syntax_set();
    let mut out = Vec::with_capacity(spans.len());
    let mut index = 0;
    while index < spans.len() {
        if !spans[index].style.code_block {
            out.push(spans[index].clone());
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        // A run is one code block: its spans tile the block's bytes without a
        // gap between them.
        while index < spans.len()
            && spans[index].style.code_block
            && spans[index].range.start == spans[index - 1].range.end
        {
            index += 1;
        }
        out.extend(highlight_run(text, &spans[start..index], syntaxes));
    }
    out
}

/// The default syntax definitions, loaded once for the whole program.
fn syntax_set() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// Re-tiles one code block's spans with code tokens, or returns them unchanged
/// when the block names no language syntect knows.
fn highlight_run(text: &str, run: &[Span], syntaxes: &SyntaxSet) -> Vec<Span> {
    let (Some(first), Some(last)) = (run.first(), run.last()) else {
        return Vec::new();
    };
    let block = first.range.start..last.range.end;
    let Some(source) = text.get(block.clone()) else {
        return run.to_vec();
    };
    // The first line of the run decides the language; without a fence there is
    // none, and an indented block is left alone.
    let line_len = source.find('\n').map_or(source.len(), |at| at + 1);
    let line = &source[..line_len];
    let fence = if line.starts_with("```") {
        b'`'
    } else if line.starts_with("~~~") {
        b'~'
    } else {
        return run.to_vec();
    };
    // ```rust -> the language is the first word of the info string.
    let info = line.trim_end_matches(['\r', '\n']);
    let Some(language) = info
        .trim_start_matches(fence as char)
        .split_whitespace()
        .next()
        .map(str::to_lowercase)
    else {
        return run.to_vec();
    };
    let Some(syntax) = syntaxes.find_syntax_by_token(&language) else {
        return run.to_vec();
    };

    let fence_len = line.bytes().take_while(|&b| b == fence).count().max(3);
    let content_start = block.start + line_len;
    let content_end = closing_fence(text, content_start, block.end, fence, fence_len);
    if content_start >= content_end {
        return run.to_vec();
    }
    let content = &text[content_start..content_end];

    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut segments: Vec<Segment> = Vec::new();
    let mut base = content_start;
    for line in LinesWithEndings::from(content) {
        let Ok(ops) = state.parse_line(line, syntaxes) else {
            return run.to_vec();
        };
        let mut offset = 0;
        for (at, op) in ops {
            if at > offset {
                push_segment(&mut segments, base + offset..base + at, token(&stack));
            }
            if stack.apply(&op).is_err() {
                return run.to_vec();
            }
            offset = at;
        }
        if offset < line.len() {
            push_segment(
                &mut segments,
                base + offset..base + line.len(),
                token(&stack),
            );
        }
        base += line.len();
    }

    // Syntect's offsets are char boundaries already; snap them if a syntax
    // ever reports one that is not, so every span can be sliced from `text`.
    let mut fixed: Vec<Segment> = Vec::with_capacity(segments.len());
    for (range, code_token) in segments {
        let start = fixed.last().map_or(content_start, |last| last.0.end);
        let mut end = range.end;
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        if end > start {
            fixed.push((start..end, code_token));
        }
    }

    // Keep everything outside the content, and put the tiling in its place.
    let mut out = Vec::with_capacity(run.len() + fixed.len());
    let mut content_spans = fixed.into_iter();
    let mut emitted = false;
    for span in run {
        let mut start = span.range.start;
        if start < content_start {
            let end = span.range.end.min(content_start);
            out.push(Span {
                range: start..end,
                style: span.style,
            });
            start = end;
        }
        if start == content_start && !emitted {
            for (range, code_token) in content_spans.by_ref() {
                let mut style = Style {
                    code_block: true,
                    ..Style::default()
                };
                if let Some(code_token) = code_token {
                    style = style.code_token(code_token);
                }
                out.push(Span { range, style });
            }
            emitted = true;
        }
        let tail = start.max(content_end);
        if tail < span.range.end {
            out.push(Span {
                range: tail..span.range.end,
                style: span.style,
            });
        }
    }
    out
}

/// Where the line closing the block starts: the last line of `from..to` that
/// matches a CommonMark closing fence (0..=3 leading spaces, at least
/// `fence_len` consecutive `fence` bytes, and only trailing whitespace), or
/// `to` when the fence is never closed.
fn closing_fence(text: &str, from: usize, to: usize, fence: u8, fence_len: usize) -> usize {
    let bytes = text.as_bytes();
    let mut closing = to;
    let mut at = from;
    while at < to {
        let line_end = text[at..to].find('\n').map_or(to, |offset| at + offset + 1);
        let mut cursor = at;
        let mut spaces = 0usize;
        while cursor < line_end && bytes[cursor] == b' ' && spaces < 3 {
            cursor += 1;
            spaces += 1;
        }
        let mut count = 0usize;
        while cursor < line_end && bytes[cursor] == fence {
            cursor += 1;
            count += 1;
        }
        let only_trailing_ws = bytes[cursor..line_end]
            .iter()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
        if count >= fence_len && only_trailing_ws {
            closing = at;
        }
        at = line_end;
    }
    closing
}

/// Appends one classified piece, merged with the previous one when the token
/// does not change.
fn push_segment(segments: &mut Vec<Segment>, range: Range<usize>, code_token: Option<CodeToken>) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = segments.last_mut()
        && last.0.end == range.start
        && last.1 == code_token
    {
        last.0.end = range.end;
        return;
    }
    segments.push((range, code_token));
}

/// The kind of code the scope stack describes: the deepest matching scope
/// wins, so a keyword inside a string stays a string.
fn token(stack: &ScopeStack) -> Option<CodeToken> {
    stack
        .as_slice()
        .iter()
        .rev()
        .find_map(|scope| classify(&scope.build_string()))
}

/// Maps a syntect scope name to a token kind by its prefix.
fn classify(scope: &str) -> Option<CodeToken> {
    // A declaration keyword (`fn`, `def`) is scoped as a storage type, so the
    // narrower prefix must come before plain `storage.type`.
    const PREFIXES: [(&str, CodeToken); 10] = [
        ("comment", CodeToken::Comment),
        ("string", CodeToken::String),
        ("keyword", CodeToken::Keyword),
        ("constant.numeric", CodeToken::Number),
        ("entity.name.function", CodeToken::Function),
        ("support.function", CodeToken::Function),
        ("storage.type.function", CodeToken::Keyword),
        ("storage.type", CodeToken::Type),
        ("support.type", CodeToken::Type),
        ("entity.name.type", CodeToken::Type),
    ];
    PREFIXES
        .iter()
        .find(|(prefix, _)| scope.starts_with(prefix))
        .map(|(_, code_token)| *code_token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::markdown;

    /// Runs the highlighter and checks the invariants every result must keep.
    fn highlighted(text: &str) -> Vec<Span> {
        let input = markdown::spans(text);
        let output = highlight(text, input.clone());
        assert_well_formed(text, &input, &output);
        output
    }

    /// The style covering `byte`.
    fn at(spans: &[Span], byte: usize) -> Option<Style> {
        spans
            .iter()
            .find(|span| span.range.contains(&byte))
            .map(|span| span.style)
    }

    /// The token kind at the first occurrence of `needle`.
    fn token_at(spans: &[Span], text: &str, needle: &str) -> Option<CodeToken> {
        let byte = text.find(needle).expect("needle in text");
        at(spans, byte).and_then(|style| style.code_token)
    }

    /// Sorted, non-overlapping, non-empty, in bounds, on char boundaries, and
    /// covering exactly the bytes the input covered.
    fn assert_well_formed(text: &str, input: &[Span], output: &[Span]) {
        let mut end = 0;
        for span in output {
            assert!(span.range.start >= end, "unsorted or overlapping: {span:?}");
            assert!(span.range.end > span.range.start, "empty span: {span:?}");
            assert!(span.range.end <= text.len(), "past the end: {span:?}");
            assert!(
                text.get(span.range.clone()).is_some(),
                "not on char boundaries: {span:?}"
            );
            end = span.range.end;
        }
        assert_eq!(covered(input), covered(output), "byte coverage changed");
    }

    /// The byte offsets `spans` cover.
    fn covered(spans: &[Span]) -> Vec<usize> {
        let len = spans.iter().map(|span| span.range.end).max().unwrap_or(0);
        let mut bytes = vec![false; len];
        for span in spans {
            for at in span.range.clone() {
                bytes[at] = true;
            }
        }
        bytes
            .iter()
            .enumerate()
            .filter(|(_, covered)| **covered)
            .map(|(at, _)| at)
            .collect()
    }

    #[test]
    fn rust_fence_classifies_keywords_and_functions() {
        let text = "```rust\nfn main() {}\n```\n";
        let input = markdown::spans(text);
        let output = highlighted(text);
        assert_eq!(token_at(&output, text, "fn"), Some(CodeToken::Keyword));
        assert_eq!(token_at(&output, text, "main"), Some(CodeToken::Function));
        // The fence is Markdown, not code: it keeps its original span.
        for span in input.iter().filter(|span| span.style.marker) {
            assert!(output.contains(span), "fence changed: {span:?}");
        }
    }

    #[test]
    fn unknown_language_is_left_alone() {
        let text = "```not-a-language\nlet x = 1;\n```\n";
        let input = markdown::spans(text);
        assert_eq!(highlight(text, input.clone()), input);
    }

    #[test]
    fn indented_block_without_a_fence_is_left_alone() {
        let text = "    let x = 1;\n";
        let input = markdown::spans(text);
        assert!(input.iter().any(|span| span.style.code_block));
        assert_eq!(highlight(text, input.clone()), input);
    }

    #[test]
    fn unclosed_fence_reaches_the_end() {
        let text = "```rust\nfn main() {}\nlet x = 1;\n";
        let output = highlighted(text);
        assert_eq!(token_at(&output, text, "fn"), Some(CodeToken::Keyword));
        assert_eq!(token_at(&output, text, "main"), Some(CodeToken::Function));
    }

    #[test]
    fn two_code_blocks_are_both_classified() {
        let text = "```rust\nfn main() {}\n```\n\n```rust\nfn other() {}\n```\n";
        let output = highlighted(text);
        assert_eq!(token_at(&output, text, "main"), Some(CodeToken::Function));
        let other = text.find("other").expect("other in the second block");
        assert_eq!(
            at(&output, other).and_then(|style| style.code_token),
            Some(CodeToken::Function)
        );
    }

    #[test]
    fn crlf_fence_is_classified() {
        let text = "```rust\r\nfn main() {}\r\n```\r\n";
        let output = highlighted(text);
        assert_eq!(token_at(&output, text, "fn"), Some(CodeToken::Keyword));
        assert_eq!(token_at(&output, text, "main"), Some(CodeToken::Function));
    }

    #[test]
    fn non_ascii_string_literal_stays_on_char_boundaries() {
        let text = "```rust\nlet s = \"中文\";\n```\n";
        let output = highlighted(text);
        let inside = text.find('中').expect("the string's first char");
        let style = at(&output, inside).expect("covered");
        assert_eq!(style.code_token, Some(CodeToken::String));
        assert!(style.code_block);
    }

    #[test]
    fn template_literal_and_inner_fence_do_not_close_outer_fence() {
        let js = "```js\n`hello`\nconst x = 1;\n```\n";
        let output = highlighted(js);
        assert_eq!(token_at(&output, js, "const"), Some(CodeToken::Type));
        assert_eq!(token_at(&output, js, "1"), Some(CodeToken::Number));

        let md = "````rust\n```\nfn after() {}\n````\n";
        let output = highlighted(md);
        assert_eq!(token_at(&output, md, "after"), Some(CodeToken::Function));
    }

    #[test]
    fn odd_input_does_not_panic() {
        for text in ["", "```", "```\n", "~~~\n```\n", "```rust\n```\n"] {
            highlighted(text);
        }
    }
}
