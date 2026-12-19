//! Document outline (table of contents) extraction for the sidebar.
//!
//! Headings are scanned line by line instead of through a full block parse:
//! the sidebar only needs a level, a plain-text title and the source line, and
//! [`Block`](crate::Block) keeps no source positions. Lines that cannot hold a
//! heading are skipped: a leading YAML front-matter block, fenced code,
//! indented code and HTML comments.

/// A heading found in the source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// Heading level, 1 through 6.
    pub level: u8,
    /// Plain-text title, without ATX markers or inline markup.
    pub title: String,
    /// 0-based source line of the heading text. For setext headings this is
    /// the text line, not the `===` / `---` underline.
    pub line: usize,
}

/// Extracts every markdown heading from `text`, in document order.
pub fn outline(text: &str) -> Vec<Heading> {
    let lines: Vec<&str> = text.lines().collect();
    let mut headings = Vec::new();
    let mut fence: Option<Fence> = None;
    let mut in_comment = false;
    let mut i = front_matter_end(&lines);

    while i < lines.len() {
        let line = lines[i];

        if let Some(open) = fence {
            if open.closes(line) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if in_comment {
            if line.contains("-->") {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if let Some(open) = opening_fence(line) {
            fence = Some(open);
            i += 1;
            continue;
        }
        if starts_html_comment(line) {
            // A block-level comment runs to the line holding `-->`; the rest
            // of the opening line belongs to the same HTML block.
            if !line.contains("-->") {
                in_comment = true;
            }
            i += 1;
            continue;
        }
        if let Some((level, title)) = atx_heading(line) {
            headings.push(Heading {
                level,
                title,
                line: i,
            });
            i += 1;
            continue;
        }
        if let Some((level, title)) = setext_heading(&lines, i) {
            headings.push(Heading {
                level,
                title,
                line: i,
            });
            // The underline line is part of the heading.
            i += 2;
            continue;
        }
        i += 1;
    }

    headings
}

/// Counts headings per level: index 0 is level 1, index 5 is level 6.
pub fn flatten_counts(headings: &[Heading]) -> [usize; 6] {
    let mut counts = [0; 6];
    for heading in headings {
        let index = usize::from(heading.level.clamp(1, 6) - 1);
        counts[index] += 1;
    }
    counts
}

// ---------------------------------------------------------------------------
// Block-level scanning
// ---------------------------------------------------------------------------

/// An open fenced code block: its marker character and run length.
#[derive(Debug, Clone, Copy)]
struct Fence {
    marker: u8,
    len: usize,
}

impl Fence {
    /// A closing fence uses the same marker, is at least as long as the
    /// opening one, and carries no info string.
    fn closes(self, line: &str) -> bool {
        let indent = indent_width(line);
        if indent > 3 {
            return false;
        }
        let rest = &line[indent..];
        let len = rest.bytes().take_while(|b| *b == self.marker).count();
        len >= self.len && rest[len..].trim().is_empty()
    }
}

/// Opening fence: three or more backticks or tildes, indented at most three
/// spaces. A backtick fence's info string may not contain a backtick.
fn opening_fence(line: &str) -> Option<Fence> {
    let indent = indent_width(line);
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = *rest.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = rest.bytes().take_while(|b| *b == marker).count();
    if len < 3 {
        return None;
    }
    if marker == b'`' && rest[len..].contains('`') {
        return None;
    }
    Some(Fence { marker, len })
}

/// True when the line opens a block-level HTML comment (`<!--` after at most
/// three spaces of indent).
fn starts_html_comment(line: &str) -> bool {
    let indent = indent_width(line);
    indent <= 3 && line[indent..].starts_with("<!--")
}

/// First line after a leading YAML front-matter block, or 0 when there is
/// none. An unterminated block is not front matter.
fn front_matter_end(lines: &[&str]) -> usize {
    let Some(first) = lines.first() else {
        return 0;
    };
    if first.trim_end() != "---" {
        return 0;
    }
    for (i, line) in lines.iter().enumerate().skip(1) {
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            return i + 1;
        }
    }
    0
}

/// Number of leading spaces. Tabs are not counted here; callers that care
/// about tab-indented code check for them explicitly.
fn indent_width(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}

fn starts_with_space_or_tab(text: &str) -> bool {
    text.starts_with(' ') || text.starts_with('\t')
}

// ---------------------------------------------------------------------------
// Headings
// ---------------------------------------------------------------------------

/// Parses an ATX heading: one through six `#` characters followed by
/// whitespace or the end of the line. Seven or more hashes is a paragraph,
/// per CommonMark. The level is clamped to the 1-6 range of [`Heading`].
fn atx_heading(line: &str) -> Option<(u8, String)> {
    let indent = indent_width(line);
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let after = &rest[hashes..];
    if !after.is_empty() && !starts_with_space_or_tab(after) {
        return None;
    }
    let level = (hashes as u8).clamp(1, 6);
    Some((level, strip_inline(trim_closing_hashes(after.trim()))))
}

/// Drops an optional closing sequence of `#`s. It only counts as a closing
/// sequence when preceded by whitespace (or when it is the whole content).
fn trim_closing_hashes(content: &str) -> &str {
    let trimmed = content.trim_end();
    let title_end = trimmed.trim_end_matches('#').len();
    if title_end == trimmed.len() {
        return trimmed;
    }
    let rest = &trimmed[..title_end];
    if title_end == 0 || rest.ends_with(' ') || rest.ends_with('\t') {
        rest.trim_end()
    } else {
        trimmed
    }
}

/// Parses a setext heading: a paragraph line underlined by `=` (level 1) or
/// `-` (level 2).
fn setext_heading(lines: &[&str], i: usize) -> Option<(u8, String)> {
    let text = lines[i];
    let level = setext_underline_level(lines.get(i + 1)?)?;
    if text.trim().is_empty() || !can_be_setext_text(text) {
        return None;
    }
    Some((level, strip_inline(text.trim())))
}

/// Level of a setext underline line (`===` is 1, `---` is 2), if it is one.
fn setext_underline_level(line: &str) -> Option<u8> {
    let indent = indent_width(line);
    if indent > 3 {
        return None;
    }
    let rest = line[indent..].trim_end();
    if rest.is_empty() {
        return None;
    }
    if rest.bytes().all(|b| b == b'=') {
        Some(1)
    } else if rest.bytes().all(|b| b == b'-') {
        Some(2)
    } else {
        None
    }
}

/// Whether a line can be the text of a setext heading. List items,
/// blockquotes, indented code and thematic breaks cannot: the `---` after
/// them starts a new block instead of underlining the line.
fn can_be_setext_text(line: &str) -> bool {
    if line.starts_with('\t') {
        return false;
    }
    let indent = indent_width(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    !rest.starts_with('>') && !is_list_item(rest) && !is_thematic_break(rest)
}

/// A bullet or ordered list marker followed by whitespace or the end of the
/// line.
fn is_list_item(rest: &str) -> bool {
    let after_marker = match rest.as_bytes().first() {
        Some(b'-' | b'*' | b'+') => &rest[1..],
        Some(b'0'..=b'9') => {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 9 {
                return false;
            }
            let after_digits = &rest[digits..];
            match after_digits.as_bytes().first() {
                Some(b'.' | b')') => &after_digits[1..],
                _ => return false,
            }
        }
        _ => return false,
    };
    after_marker.is_empty() || starts_with_space_or_tab(after_marker)
}

/// Three or more of `*`, `-` or `_`, optionally separated by spaces or tabs.
fn is_thematic_break(rest: &str) -> bool {
    let trimmed = rest.trim_end();
    for marker in ['*', '-', '_'] {
        let mut count = 0;
        let mut only_marker = true;
        for c in trimmed.chars() {
            if c == marker {
                count += 1;
            } else if c != ' ' && c != '\t' {
                only_marker = false;
                break;
            }
        }
        if only_marker && count >= 3 {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Inline plain text
// ---------------------------------------------------------------------------

/// Best-effort plain text for a heading title: inline code, emphasis and
/// link syntax are reduced to their content.
fn strip_inline(text: &str) -> String {
    let text = strip_html_comments(text);
    let text = strip_links(&text);
    let text = strip_pairs(&text, "`");
    let text = strip_pairs(&text, "**");
    strip_pairs(&text, "*").trim().to_string()
}

/// Removes `<!-- ... -->` spans, including an unterminated one at the end.
fn strip_html_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("<!--") {
        out.push_str(&rest[..open]);
        match rest[open + 4..].find("-->") {
            Some(close) => rest = &rest[open + 4 + close + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Replaces `[label](target)` with `label` (and `![alt](src)` with `alt`).
fn strip_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text.as_bytes()[i] == b'['
            && let Some((label_end, close)) = link_bounds(text, i)
        {
            if out.ends_with('!') {
                out.pop();
            }
            out.push_str(&strip_links(&text[i + 1..label_end]));
            i = close + 1;
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// For a `[` at byte `open`, the byte index of its `]` and of the `)` closing
/// the following `(...)`, if the link is well formed.
fn link_bounds(text: &str, open: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();

    let mut depth = 0;
    let mut label_end = None;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    label_end = Some(i);
                    break;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    let label_end = label_end?;

    if bytes.get(label_end + 1) != Some(&b'(') {
        return None;
    }
    let mut depth = 0;
    let mut i = label_end + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((label_end, i));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// Drops matched `marker ... marker` pairs, keeping what is between them.
/// An unmatched marker is kept literally.
fn strip_pairs(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(marker) {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + marker.len()..];
        match after_open.find(marker) {
            Some(close) => {
                out.push_str(&after_open[..close]);
                rest = &after_open[close + marker.len()..];
            }
            None => {
                out.push_str(marker);
                rest = after_open;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(level: u8, title: &str, line: usize) -> Heading {
        Heading {
            level,
            title: title.to_string(),
            line,
        }
    }

    fn levels(text: &str) -> Vec<u8> {
        outline(text).iter().map(|h| h.level).collect()
    }

    fn titles(text: &str) -> Vec<String> {
        outline(text).iter().map(|h| h.title.clone()).collect()
    }

    #[test]
    fn simple_atx_headings() {
        let text = "# One\n## Two\n### Three\n";
        assert_eq!(
            outline(text),
            vec![
                heading(1, "One", 0),
                heading(2, "Two", 1),
                heading(3, "Three", 2),
            ]
        );
    }

    #[test]
    fn setext_headings() {
        let text = "Title\n=====\n\nSub\n---\n";
        assert_eq!(
            outline(text),
            vec![heading(1, "Title", 0), heading(2, "Sub", 3)]
        );
    }

    #[test]
    fn headings_inside_fenced_code_blocks_are_ignored() {
        let text =
            "# Real\n```md\n# not a heading\n## neither\n```\n~~~\n# nor this\n~~~\n## Again\n";
        assert_eq!(
            outline(text),
            vec![heading(1, "Real", 0), heading(2, "Again", 8)]
        );
    }

    #[test]
    fn a_fence_is_only_closed_by_its_own_marker() {
        let text = "```\n# code\n~~~\n# still code\n```\n# heading\n";
        assert_eq!(titles(text), vec!["heading".to_string()]);
    }

    #[test]
    fn an_unclosed_fence_hides_the_rest() {
        assert_eq!(outline("# before\n```\n# inside\n").len(), 1);
    }

    #[test]
    fn backtick_info_string_with_backtick_is_not_a_fence() {
        // A backtick fence's info string cannot contain backticks, so the
        // first line is inline code and the heading below it is real.
        assert_eq!(levels("``` `x`\n# heading\n"), vec![1]);
    }

    #[test]
    fn front_matter_is_ignored() {
        let text = "---\ntitle: Doc\n# looks like a heading\n---\n# Real\n";
        assert_eq!(outline(text), vec![heading(1, "Real", 4)]);
    }

    #[test]
    fn unterminated_front_matter_is_ordinary_content() {
        let text = "---\n# heading\n";
        assert_eq!(outline(text), vec![heading(1, "heading", 1)]);
    }

    #[test]
    fn hash_without_space_is_not_a_heading() {
        assert!(outline("#hashtag\n").is_empty());
        assert!(outline("######hashtag\n").is_empty());
        assert_eq!(levels("#\tTabbed\n"), vec![1]);
    }

    #[test]
    fn trailing_hashes_are_trimmed() {
        assert_eq!(titles("## Title ##\n"), vec!["Title".to_string()]);
        assert_eq!(titles("## Title#\n"), vec!["Title#".to_string()]);
        assert_eq!(titles("## C#\n"), vec!["C#".to_string()]);
        assert_eq!(titles("## ##\n"), vec![String::new()]);
    }

    #[test]
    fn empty_heading_titles_are_allowed() {
        assert_eq!(
            outline("#\n##\n"),
            vec![heading(1, "", 0), heading(2, "", 1)]
        );
    }

    #[test]
    fn levels_are_listed_in_order() {
        let text = "# a\n## b\n### c\n#### d\n##### e\n###### f\n";
        assert_eq!(levels(text), vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn indented_code_is_ignored() {
        let text = "    # not a heading\n    code\n# real\n";
        assert_eq!(outline(text), vec![heading(1, "real", 2)]);
        // A `---` after indented code is a thematic break, not an underline.
        assert!(outline("    code\n---\n").is_empty());
        // A tab-indented line is code too.
        assert!(outline("\t# nope\n").is_empty());
    }

    #[test]
    fn dash_line_after_list_item_or_quote_is_not_setext() {
        assert!(outline("- item\n---\n").is_empty());
        assert!(outline("> quote\n---\n").is_empty());
    }

    #[test]
    fn html_comments_are_ignored() {
        let text = "<!--\n# hidden\n-->\n# shown\n<!-- # inline -->\n## also shown\n";
        assert_eq!(
            outline(text),
            vec![heading(1, "shown", 3), heading(2, "also shown", 5)]
        );
    }

    #[test]
    fn inline_markup_is_flattened() {
        assert_eq!(
            titles("# **Bold** and *em*\n"),
            vec!["Bold and em".to_string()]
        );
        assert_eq!(
            titles("# `code` and [link](https://example.com)\n"),
            vec!["code and link".to_string()]
        );
        assert_eq!(titles("# [**nested**](u)\n"), vec!["nested".to_string()]);
        assert_eq!(titles("# Title <!-- note -->\n"), vec!["Title".to_string()]);
        // Underscores are left alone so identifiers survive.
        assert_eq!(
            titles("# snake_case_name\n"),
            vec!["snake_case_name".to_string()]
        );
    }

    #[test]
    fn three_spaces_of_indent_still_heading() {
        assert_eq!(outline("   # heading\n"), vec![heading(1, "heading", 0)]);
    }

    #[test]
    fn crlf_line_endings_keep_line_numbers() {
        let text = "# One\r\n\r\ntext\r\n## Two\r\n";
        let lines: Vec<usize> = outline(text).iter().map(|h| h.line).collect();
        assert_eq!(lines, vec![0, 3]);
    }

    #[test]
    fn flatten_counts_counts_per_level() {
        let headings = outline("# a\n## b\n## c\n###### d\n");
        assert_eq!(flatten_counts(&headings), [1, 2, 0, 0, 0, 1]);
        assert_eq!(flatten_counts(&[]), [0; 6]);
    }

    #[test]
    fn empty_text_has_no_headings() {
        assert!(outline("").is_empty());
    }
}
