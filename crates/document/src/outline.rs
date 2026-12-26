//! Document outline (table of contents) extraction for the sidebar.
//!
//! Headings are scanned line by line instead of through a full block parse:
//! the sidebar only needs a level, a plain-text title and the source line, and
//! [`Block`](crate::Block) keeps no source positions. Lines that cannot hold a
//! heading are skipped: a leading YAML front-matter block, fenced code,
//! indented code and HTML blocks.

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
    let mut html: Option<HtmlBlock> = None;
    let mut in_table = false;
    let mut paragraph_start: Option<usize> = None;
    let mut i = front_matter_end(&lines);

    while i < lines.len() {
        let raw = lines[i];
        // Container prefixes (`>`, list markers) hide the block start from the
        // line scanner, so heading, fence, HTML and table checks run on the
        // content after them. Paragraph/setext tracking stays on the raw line
        // so `- item\n---` is still not a setext heading.
        let line = strip_container_prefix(raw);

        if let Some(open) = fence {
            if open.closes(line) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(block) = html {
            let closed = match block {
                HtmlBlock::Until(close) => contains_ignore_ascii_case(line, close),
                HtmlBlock::UntilBlankLine => line.trim().is_empty(),
            };
            if closed {
                html = None;
            }
            i += 1;
            continue;
        }
        if in_table {
            if is_table_body_row(raw) {
                i += 1;
                continue;
            }
            in_table = false;
        }
        if let Some(open) = opening_fence(line) {
            fence = Some(open);
            paragraph_start = None;
            i += 1;
            continue;
        }
        if let Some(block) = opening_html_block(line) {
            // The opening line can also hold the terminator (`<!-- x -->`).
            let closed = match block {
                HtmlBlock::Until(close) => contains_ignore_ascii_case(line, close),
                HtmlBlock::UntilBlankLine => false,
            };
            if !closed {
                html = Some(block);
            }
            paragraph_start = None;
            i += 1;
            continue;
        }
        if line.trim().is_empty() {
            paragraph_start = None;
            i += 1;
            continue;
        }
        if let Some((level, title)) = atx_heading(line) {
            headings.push(Heading {
                level,
                title,
                line: i,
            });
            paragraph_start = None;
            i += 1;
            continue;
        }
        if paragraph_start.is_none()
            && is_table_row(raw)
            && lines.get(i + 1).is_some_and(|next| {
                is_table_delimiter(next) && table_cells(next).len() == table_cells(raw).len()
            })
        {
            // A GFM table starts at its header row, which cannot interrupt a
            // paragraph and must have as many cells as the delimiter row. The
            // rows run until a line without a pipe.
            paragraph_start = None;
            in_table = true;
            i += 2;
            continue;
        }
        if ends_paragraph(raw, paragraph_start.is_some()) {
            paragraph_start = None;
            i += 1;
            continue;
        }
        if can_be_setext_text(raw) {
            let start = paragraph_start.unwrap_or(i);
            if let Some((level, title)) = setext_heading(&lines, start, i) {
                headings.push(Heading {
                    level,
                    title,
                    line: start,
                });
                paragraph_start = None;
                // The underline line is part of the heading.
                i += 2;
                continue;
            }
            paragraph_start = Some(start);
        } else {
            paragraph_start = None;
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

/// Block-level HTML tag names (CommonMark HTML block type 6), sorted.
const BLOCK_TAGS: [&str; 62] = [
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// Raw-text HTML tags (CommonMark HTML block type 1) and the closing tag that
/// ends the block.
const RAW_TAGS: [(&str, &str); 4] = [
    ("script", "</script>"),
    ("pre", "</pre>"),
    ("style", "</style>"),
    ("textarea", "</textarea>"),
];

/// How an open block-level HTML construct ends.
#[derive(Debug, Clone, Copy)]
enum HtmlBlock {
    /// Ends on the line containing this terminator (ASCII case-insensitive).
    Until(&'static str),
    /// Ends at the next blank line.
    UntilBlankLine,
}

/// The block-level HTML construct opened by `line`, if any: comment,
/// processing instruction, declaration, CDATA, raw-text tag or block-level tag
/// (CommonMark HTML block types 1–6). A lone complete tag (type 7) is not
/// recognized.
fn opening_html_block(line: &str) -> Option<HtmlBlock> {
    let indent = indent_width(line);
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    if rest.starts_with("<!--") {
        return Some(HtmlBlock::Until("-->"));
    }
    if rest.starts_with("<?") {
        return Some(HtmlBlock::Until("?>"));
    }
    if rest.starts_with("<![CDATA[") {
        return Some(HtmlBlock::Until("]]>"));
    }
    if rest.starts_with("<!") && rest.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic) {
        return Some(HtmlBlock::Until(">"));
    }
    if !rest.starts_with('<') {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    for (open, close) in RAW_TAGS {
        if let Some(after) = lower
            .strip_prefix('<')
            .and_then(|text| text.strip_prefix(open))
            && (after.is_empty() || after.starts_with([' ', '\t', '>']))
        {
            return Some(HtmlBlock::Until(close));
        }
    }
    let tag = match lower.strip_prefix("</") {
        Some(tag) => tag,
        None => lower.strip_prefix('<')?,
    };
    let name_end = tag.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let name = &tag[..name_end];
    if BLOCK_TAGS.binary_search(&name).is_ok() {
        let after = &tag[name_end..];
        if after.is_empty() || after.starts_with([' ', '\t', '>']) || after.starts_with("/>") {
            return Some(HtmlBlock::UntilBlankLine);
        }
    }
    None
}

/// ASCII case-insensitive `contains` for the fixed HTML block terminators.
fn contains_ignore_ascii_case(text: &str, needle: &str) -> bool {
    text.len() >= needle.len()
        && text
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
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

/// Parses a setext heading: the paragraph lines `start..=i` underlined by `=`
/// (level 1) or `-` (level 2). Every paragraph line is part of the title.
fn setext_heading(lines: &[&str], start: usize, i: usize) -> Option<(u8, String)> {
    let level = setext_underline_level(lines.get(i + 1)?)?;
    let text = lines[start..=i]
        .iter()
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join(" ");
    Some((level, strip_inline(&text)))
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

/// Strips leading blockquote and list-item container markers from `line`,
/// returning the block content inside them.
fn strip_container_prefix(mut line: &str) -> &str {
    loop {
        let spaces = line.bytes().take_while(|b| *b == b' ').count();
        if spaces > 3 {
            return line;
        }
        let rest = &line[spaces..];
        if let Some(after) = rest.strip_prefix('>') {
            line = after
                .strip_prefix(' ')
                .or_else(|| after.strip_prefix('\t'))
                .unwrap_or(after);
            continue;
        }
        if let Some(after) = strip_list_marker(rest) {
            line = after;
            continue;
        }
        return line;
    }
}

/// Strips a bullet or ordered list marker plus one following space/tab.
fn strip_list_marker(rest: &str) -> Option<&str> {
    let bytes = rest.as_bytes();
    let marker_len = match bytes.first()? {
        b'-' | b'*' | b'+' => 1,
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits == 0 || digits > 9 || !matches!(bytes.get(digits), Some(b'.' | b')')) {
                return None;
            }
            digits + 1
        }
        _ => return None,
    };
    let after = rest.get(marker_len..)?;
    let after = after
        .strip_prefix(' ')
        .or_else(|| after.strip_prefix('\t'))?;
    Some(after)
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
// Blocks the scanner does not model
// ---------------------------------------------------------------------------

/// Whether `line` can be a GFM table row: after at most three spaces it has
/// an unescaped pipe and is not a blockquote or list item.
fn is_table_row(line: &str) -> bool {
    if line.starts_with('\t') {
        return false;
    }
    let indent = indent_width(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    !rest.starts_with('>') && !is_list_item(rest) && has_unescaped_pipe(rest)
}

/// Whether `line` continues a table body. A line that opens another block
/// (ATX heading, fenced code, HTML block) ends the table even when it has a
/// pipe, just as GFM breaks a table at the next block-level structure.
fn is_table_body_row(line: &str) -> bool {
    is_table_row(line)
        && atx_heading(line).is_none()
        && opening_fence(line).is_none()
        && opening_html_block(line).is_none()
}

fn has_unescaped_pipe(text: &str) -> bool {
    let mut escaped = false;
    for byte in text.bytes() {
        match byte {
            b'\\' if !escaped => escaped = true,
            b'|' if !escaped => return true,
            _ => escaped = false,
        }
    }
    false
}

/// Splits a GFM table row into cells: an unescaped pipe separates cells and
/// one optional leading or trailing pipe is dropped. Empty cells are kept so
/// the header and delimiter rows can be compared by cell count.
fn table_cells(line: &str) -> Vec<&str> {
    let rest = line.trim();
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (index, byte) in rest.bytes().enumerate() {
        match byte {
            b'\\' if !escaped => escaped = true,
            b'|' if !escaped => {
                cells.push(&rest[start..index]);
                start = index + 1;
            }
            _ => escaped = false,
        }
    }
    cells.push(&rest[start..]);
    if rest.starts_with('|') {
        cells.remove(0);
    }
    if rest.ends_with('|') && cells.last().is_some_and(|cell| cell.is_empty()) {
        cells.pop();
    }
    cells
}

/// Whether `line` is a GFM table delimiter row: one or more cells made of
/// hyphens with optional alignment colons, separated by pipes.
fn is_table_delimiter(line: &str) -> bool {
    if line.starts_with('\t') {
        return false;
    }
    let indent = indent_width(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    if !rest.contains('|') {
        return false;
    }
    let cells = table_cells(rest);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let cell = cell.trim();
            let body = cell.strip_prefix(':').unwrap_or(cell);
            let body = body.strip_suffix(':').unwrap_or(body);
            !body.is_empty() && body.bytes().all(|b| b == b'-')
        })
}

/// Whether `line` opens a block the scanner does not model but which still
/// ends the current paragraph: a `$$` display-math delimiter, a link
/// reference or GFM footnote definition, or a lone complete HTML tag
/// (CommonMark type 7). Definitions and type-7 tags cannot interrupt a
/// paragraph, so they only count when no paragraph is open.
fn ends_paragraph(line: &str, paragraph_open: bool) -> bool {
    if line.starts_with('\t') {
        return false;
    }
    let indent = indent_width(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    if rest.starts_with("$$") {
        return true;
    }
    if paragraph_open {
        return false;
    }
    is_definition(rest) || is_type7_html_block(rest)
}

/// Whether `rest` starts a link reference definition (`[label]: destination`)
/// or a GFM footnote definition (`[^label]: text`).
fn is_definition(rest: &str) -> bool {
    let Some(after) = rest.strip_prefix('[') else {
        return false;
    };
    let Some(close) = after.find("]:") else {
        return false;
    };
    let label = &after[..close];
    if label.is_empty() || label.trim().is_empty() || label.contains(['[', ']']) {
        return false;
    }
    // A footnote definition may have an empty body; a link reference
    // definition needs a destination after the colon.
    label.starts_with('^') || !after[close + 2..].trim().is_empty()
}

/// Whether `rest` is one complete HTML open or closing tag followed only by
/// whitespace (CommonMark HTML block type 7, such as a lone `<span>`).
fn is_type7_html_block(rest: &str) -> bool {
    let trimmed = rest.trim_end();
    let Some(inner) = trimmed
        .strip_prefix('<')
        .and_then(|text| text.strip_suffix('>'))
    else {
        return false;
    };
    let (inner, closing) = match inner.strip_prefix('/') {
        Some(tag) => (tag, true),
        None => (inner, false),
    };
    if !inner
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
    {
        return false;
    }
    let name_len = inner
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
        .count();
    let after = &inner[name_len..];
    if closing {
        return after.trim().is_empty();
    }
    // Anything after the first `>` means the line holds more than one tag
    // (e.g. `<a href="x">y</a>`), which is inline HTML, not a type-7 block.
    after
        .find('>')
        .is_none_or(|end| after[end + 1..].trim().is_empty())
}

// ---------------------------------------------------------------------------
// Inline plain text
// ---------------------------------------------------------------------------

/// Best-effort plain text for a heading title: inline code, emphasis and
/// link syntax are reduced to their content. Code span content is kept
/// verbatim, so link or emphasis syntax inside it survives.
fn strip_inline(text: &str) -> String {
    let text = strip_html_comments(text);
    let text = strip_links(&text);
    let text = strip_pairs(&text, "**");
    let text = strip_pairs(&text, "*");
    strip_code_markers(&text).trim().to_string()
}

/// Removes `<!-- ... -->` spans, including an unterminated one at the end.
/// A `<!--` inside a code span is text and stays.
fn strip_html_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = 0;
    while let Some(open) = find_outside_code(text, rest, "<!--") {
        out.push_str(&text[rest..open]);
        match text[open + 4..].find("-->") {
            Some(close) => rest = open + 4 + close + 3,
            None => return out,
        }
    }
    out.push_str(&text[rest..]);
    out
}

/// Replaces `[label](target)` with `label` (and `![alt](src)` with `alt`).
fn strip_links(text: &str) -> String {
    if !text.contains('[') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let brackets = build_delim_matches(bytes, b'[', b']');
    let parens = build_delim_matches(bytes, b'(', b')');
    let mut out = String::with_capacity(text.len());
    // Explicit range stack avoids call-stack overflow on deeply nested links.
    let mut work: Vec<(usize, usize)> = vec![(0, text.len())];
    while let Some((mut i, end)) = work.pop() {
        while i < end {
            if bytes[i] == b'`' {
                let run = bytes[i..end].iter().take_while(|b| **b == b'`').count();
                if let Some((_, after)) = code_span_bounds(&text[..end], i, run) {
                    out.push_str(&text[i..after]);
                    i = after;
                } else {
                    out.push_str(&text[i..i + run]);
                    i += run;
                }
                continue;
            }
            if bytes[i] == b'[' {
                let label_end = brackets[i];
                if label_end < end
                    && label_end + 1 < end
                    && bytes[label_end + 1] == b'('
                    && parens[label_end + 1] < end
                {
                    let close = parens[label_end + 1];
                    if out.ends_with('!') {
                        out.pop();
                    }
                    if close + 1 < end {
                        work.push((close + 1, end));
                    }
                    if i + 1 < label_end {
                        work.push((i + 1, label_end));
                    }
                    break;
                }
            }
            let Some(ch) = text[i..end].chars().next() else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Precomputes the matching closing byte index for every opening delimiter in
/// linear time (`usize::MAX` when unmatched), skipping backslash escapes inside
/// an open delimiter pair to match the previous `link_bounds` scan.
fn build_delim_matches(bytes: &[u8], open: u8, close: u8) -> Vec<usize> {
    let mut matches = vec![usize::MAX; bytes.len()];
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !stack.is_empty() && bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == open {
            stack.push(i);
        } else if bytes[i] == close
            && let Some(start) = stack.pop()
        {
            matches[start] = i;
        }
        i += 1;
    }
    matches
}

/// For a backtick run of `run` characters at `open`, returns the byte range of
/// the code span content and the index just past the closing run. An unmatched
/// run is not a code span.
fn code_span_bounds(text: &str, open: usize, run: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = open + run;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let len = bytes[i..].iter().take_while(|b| **b == b'`').count();
            if len == run {
                return Some((i, i + len));
            }
            i += len;
        } else {
            i += 1;
        }
    }
    None
}

/// Like `str::find`, but skips code spans so markers inside them do not count.
fn find_outside_code(text: &str, from: usize, marker: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|b| **b == b'`').count();
            if let Some((_, after)) = code_span_bounds(text, i, run) {
                i = after;
                continue;
            }
            i += run;
            continue;
        }
        if bytes[i..].starts_with(marker.as_bytes()) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Replaces each `` `code` `` span with its content, verbatim.
fn strip_code_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text.as_bytes()[i] == b'`' {
            let run = text[i..].bytes().take_while(|b| *b == b'`').count();
            if let Some((content_end, after)) = code_span_bounds(text, i, run) {
                out.push_str(&text[i + run..content_end]);
                i = after;
                continue;
            }
            out.push_str(&text[i..i + run]);
            i += run;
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

/// Drops matched `marker ... marker` pairs outside code spans, keeping what
/// is between them. An unmatched marker is kept literally.
fn strip_pairs(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = 0;
    while let Some(open) = find_outside_code(text, rest, marker) {
        out.push_str(&text[rest..open]);
        let after_open = open + marker.len();
        match find_outside_code(text, after_open, marker) {
            Some(close) => {
                out.push_str(&text[after_open..close]);
                rest = close + marker.len();
            }
            None => {
                out.push_str(marker);
                rest = after_open;
            }
        }
    }
    out.push_str(&text[rest..]);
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
    fn headings_inside_blockquotes_and_lists_are_found() {
        let text = concat!(
            "> # Quoted\n",
            "\n",
            "- # In list\n",
            "\n",
            "1. ## Ordered\n",
            "\n",
            "> - ### Nested\n",
            "\n",
            "  - #### Indented nested\n",
            "\n",
            "> * ##### Starred\n"
        );
        assert_eq!(
            outline(text),
            vec![
                heading(1, "Quoted", 0),
                heading(1, "In list", 2),
                heading(2, "Ordered", 4),
                heading(3, "Nested", 6),
                heading(4, "Indented nested", 8),
                heading(5, "Starred", 10),
            ]
        );
    }

    #[test]
    fn containers_hide_fenced_code_and_html_headings() {
        let text = concat!(
            "> ```\n",
            "> # hidden fence\n",
            "> ```\n",
            "> # shown quote heading\n",
            "\n",
            "- ```md\n",
            "  # hidden list fence\n",
            "  ```\n",
            "  # shown list heading\n",
            "\n",
            "> <div>\n",
            "> # hidden html\n",
            "> </div>\n",
            ">\n",
            "> # shown after html\n"
        );
        assert_eq!(
            outline(text),
            vec![
                heading(1, "shown quote heading", 3),
                heading(1, "shown list heading", 8),
                heading(1, "shown after html", 14),
            ]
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
    fn a_comment_opener_inside_a_code_span_is_kept() {
        assert_eq!(
            titles("# `<!--` and more\n"),
            vec!["<!-- and more".to_string()]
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

    #[test]
    fn multi_line_setext_paragraph_is_one_heading() {
        let text = "First line\nsecond line\n============\n\nAfter\n---\n";
        assert_eq!(
            outline(text),
            vec![
                heading(1, "First line second line", 0),
                heading(2, "After", 4),
            ]
        );
    }

    #[test]
    fn setext_heading_only_spans_its_own_paragraph() {
        assert_eq!(
            outline("paragraph\n\nHeading\n===\n"),
            vec![heading(1, "Heading", 2)]
        );
        assert_eq!(
            outline("# ATX\nHeading\n===\n"),
            vec![heading(1, "ATX", 0), heading(1, "Heading", 1)]
        );
    }

    #[test]
    fn html_blocks_hide_markdown_headings() {
        let text = "<div align=\"center\">\n# not a heading\n</div>\n\n# Real\n";
        assert_eq!(outline(text), vec![heading(1, "Real", 4)]);

        let text = "<pre>\n# code\n</pre>\n# Real\n";
        assert_eq!(outline(text), vec![heading(1, "Real", 3)]);

        let text = "<details>\n<summary>More</summary>\n\n## Inside\n</details>\n";
        assert_eq!(outline(text), vec![heading(2, "Inside", 3)]);
    }

    #[test]
    fn code_spans_keep_their_link_and_emphasis_syntax() {
        assert_eq!(
            titles("# Use `[text](https://example.com)` for links\n"),
            vec!["Use [text](https://example.com) for links".to_string()]
        );
        assert_eq!(
            titles("# `**bold**` and **bold**\n"),
            vec!["**bold** and bold".to_string()]
        );
        assert_eq!(
            titles("# `code` and [link](https://example.com)\n"),
            vec!["code and link".to_string()]
        );
    }

    #[test]
    fn table_rows_before_a_setext_heading_are_not_swallowed() {
        let text = "| a | b |\n| - | - |\n| 1 | 2 |\nHeading\n---\n";
        assert_eq!(outline(text), vec![heading(2, "Heading", 3)]);

        let text = "a | b\n- | -\n1 | 2\nHeading\n---\n";
        assert_eq!(outline(text), vec![heading(2, "Heading", 3)]);

        // Without a delimiter row a pipe is ordinary paragraph text.
        assert_eq!(
            outline("First line\na | b\n===\n"),
            vec![heading(1, "First line a | b", 0)]
        );
    }

    #[test]
    fn link_reference_definition_is_not_swallowed_by_a_setext_heading() {
        assert_eq!(
            outline("[foo]: /url\nHeading\n===\n"),
            vec![heading(1, "Heading", 1)]
        );
        // A definition cannot interrupt a paragraph, so it stays heading text.
        assert_eq!(
            outline("First line\n[foo]: /url\n===\n"),
            vec![heading(1, "First line [foo]: /url", 0)]
        );
    }

    #[test]
    fn display_math_block_is_not_swallowed_by_a_setext_heading() {
        assert_eq!(
            outline("$$\nx\n$$\nHeading\n===\n"),
            vec![heading(1, "Heading", 3)]
        );
    }

    #[test]
    fn footnote_definition_is_not_swallowed_by_a_setext_heading() {
        assert_eq!(
            outline("[^1]: note\nHeading\n===\n"),
            vec![heading(1, "Heading", 1)]
        );
    }

    #[test]
    fn standalone_html_tag_is_not_swallowed_by_a_setext_heading() {
        assert_eq!(
            outline("<span>\nHeading\n===\n"),
            vec![heading(1, "Heading", 1)]
        );
        assert_eq!(
            outline("<span class=\"note\">\nHeading\n===\n"),
            vec![heading(1, "Heading", 1)]
        );
        assert_eq!(
            outline("</span>\nHeading\n===\n"),
            vec![heading(1, "Heading", 1)]
        );
        // Type 7 HTML cannot interrupt a paragraph.
        assert_eq!(
            outline("First line\n<span>\n===\n"),
            vec![heading(1, "First line <span>", 0)]
        );
    }

    #[test]
    fn atx_headings_with_pipes_end_a_table() {
        assert_eq!(
            outline("| a | b |\n| - | - |\n| 1 | 2 |\n# Title | pipe\n"),
            vec![heading(1, "Title | pipe", 3)]
        );
        assert_eq!(
            outline("| a | b |\n| - | - |\n| 1 | 2 |\n## H2 | x\n"),
            vec![heading(2, "H2 | x", 3)]
        );
        assert_eq!(
            outline("| a |\n| - |\n| b |\n# H | x\n"),
            vec![heading(1, "H | x", 3)]
        );
    }

    #[test]
    fn fenced_code_and_html_blocks_with_pipes_end_a_table() {
        let text = "| a | b |\n| - | - |\n| 1 | 2 |\n```rust | x\n# hidden\n```\n# real\n";
        assert_eq!(outline(text), vec![heading(1, "real", 6)]);

        let text =
            "| a | b |\n| - | - |\n| 1 | 2 |\n<div class=\"a|b\">\n# hidden\n</div>\n\n# real\n";
        assert_eq!(outline(text), vec![heading(1, "real", 7)]);
    }

    #[test]
    fn a_table_header_must_match_the_delimiter_cell_count() {
        assert_eq!(
            outline("a | b | c\n--- | ---\nHeading\n===\n"),
            vec![heading(1, "a | b | c --- | --- Heading", 0)]
        );
        assert_eq!(
            outline("| a |\n| - | - |\nHeading\n===\n"),
            vec![heading(1, "| a | | - | - | Heading", 0)]
        );
    }

    #[test]
    fn a_table_does_not_interrupt_a_paragraph() {
        assert_eq!(
            outline("First line\na | b\n--- | ---\nHeading\n===\n"),
            vec![heading(1, "First line a | b --- | --- Heading", 0)]
        );
        // After a blank line the same lines do form a table.
        assert_eq!(
            outline("First line\n\na | b\n--- | ---\n| 1 | 2 |\nHeading\n===\n"),
            vec![heading(1, "Heading", 5)]
        );
    }

    #[test]
    fn deeply_nested_links_do_not_overflow_stack() {
        let depth = 15_000;
        let text = format!("# {}inner{}\n", "[".repeat(depth), "](x)".repeat(depth));
        assert_eq!(titles(&text), vec!["inner".to_string()]);
    }

    #[test]
    fn unmatched_backticks_and_brackets_are_linear() {
        let ticks = "`".repeat(40_000);
        assert_eq!(titles(&format!("# {ticks}\n")), vec![ticks.clone()]);

        let ticks_with_bracket = format!("{ticks} [");
        assert_eq!(
            titles(&format!("# {ticks_with_bracket}\n")),
            vec![ticks_with_bracket]
        );

        let brackets = "[".repeat(40_000);
        assert_eq!(titles(&format!("# {brackets}\n")), vec![brackets.clone()]);

        let bracket_close = format!("{brackets}]");
        assert_eq!(titles(&format!("# {bracket_close}\n")), vec![bracket_close]);
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn bench_outline_pathological_headings() {
        fn bench(label: &str, text: &str) {
            let _ = std::hint::black_box(outline(text));
            let mut samples_us = Vec::with_capacity(5);
            for _ in 0..5 {
                let start = std::time::Instant::now();
                let _ = std::hint::black_box(outline(text));
                samples_us.push(start.elapsed().as_micros());
            }
            samples_us.sort_unstable();
            println!(
                "{label}: median={} us [min={}, max={}]",
                samples_us[2], samples_us[0], samples_us[4]
            );
        }

        let ticks = format!("# {}\n", "`".repeat(20_000));
        let brackets = format!("# {}\n", "[".repeat(20_000));
        bench("unmatched_backticks_20k", &ticks);
        bench("unmatched_brackets_20k", &brackets);
    }
}
