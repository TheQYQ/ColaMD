//! Text commands behind the Edit, Paragraph and Format menus.
//!
//! Every command is a pure function from `(text, selection)` to the new text
//! and selection, measured in chars like egui's `CCursor` - so they are tested
//! without a window and applied by the menu code afterwards.
//!
//! Shared conventions:
//!
//! - Selections are clamped to the text and ordered, so a stale or reversed
//!   menu selection cannot panic.
//! - Lines are the spans between `\n`s; a trailing `\n` opens a last empty
//!   line. A line is touched when its span, newline included, intersects the
//!   selection, so a selection ending exactly at a line start does not touch
//!   that line. An empty selection touches the line its caret is on.
//! - Line commands return a selection covering the touched lines from the
//!   first line's start to the last line's end, without the trailing newline.

use std::ops::Range;

// The grid editor consumes this source model; keep its complete API for that
// integration even where the keyboard commands do not use it.
#[allow(dead_code)]
pub mod table_model;

/// What a command leaves behind: the new text and the new selection in chars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub text: String,
    pub selection: Range<usize>,
}

/// Wraps the selection in `prefix`/`suffix`, or unwraps it when it is already
/// wrapped. With an empty selection the markers are inserted and the cursor
/// is put between them.
///
/// Unwrapping only happens when the text right before the selection ends with
/// `prefix` and the text right after it starts with `suffix`; the selection
/// then shrinks by the prefix length, so wrapping twice restores the original
/// selection.
pub fn toggle_wrap(text: &str, selection: Range<usize>, prefix: &str, suffix: &str) -> Outcome {
    let selection = clamped(text, selection);
    let (start, end) = (byte_of(text, selection.start), byte_of(text, selection.end));
    let prefix_len = prefix.chars().count();

    if selection.is_empty() {
        let mut out = String::with_capacity(text.len() + prefix.len() + suffix.len());
        out.push_str(&text[..start]);
        out.push_str(prefix);
        out.push_str(suffix);
        out.push_str(&text[start..]);
        let caret = selection.start + prefix_len;
        return Outcome {
            text: out,
            selection: caret..caret,
        };
    }

    if text[..start].ends_with(prefix) && text[end..].starts_with(suffix) {
        let mut out = String::with_capacity(text.len() - prefix.len() - suffix.len());
        out.push_str(&text[..start - prefix.len()]);
        out.push_str(&text[start..end]);
        out.push_str(&text[end + suffix.len()..]);
        let start = selection.start - prefix_len;
        let end = selection.end - prefix_len;
        return Outcome {
            text: out,
            selection: start..end,
        };
    }

    let mut out = String::with_capacity(text.len() + prefix.len() + suffix.len());
    out.push_str(&text[..start]);
    out.push_str(prefix);
    out.push_str(&text[start..end]);
    out.push_str(suffix);
    out.push_str(&text[end..]);
    Outcome {
        text: out,
        selection: selection.start + prefix_len..selection.end + prefix_len,
    }
}

/// Toggles `prefix` on every line the selection touches.
///
/// A line matches the family of the prefix rather than its spelling: any
/// ordered number for an ordered list, any bullet character, a task box for
/// a bullet, one `>` level for a quote. The prefix is removed when every
/// touched line matches; otherwise the missing lines get it, and a marker of
/// another list kind is replaced instead of stacking a second one.
pub fn toggle_line_prefix(text: &str, selection: Range<usize>, prefix: &str) -> Outcome {
    let selection = clamped(text, selection);
    let (first, last) = touched(text, &selection);
    let lines = lines(text);
    let remove =
        (first..=last).all(|i| block_prefix_range(&text[lines[i].0..lines[i].1], prefix).is_some());

    edit_lines(text, first, last, |line| {
        match block_prefix_range(line, prefix) {
            Some(range) if remove => format!("{}{}", &line[..range.start], &line[range.end..]),
            Some(_) => line.to_string(),
            None if prefix.trim_end() != ">" => match LIST_PREFIXES
                .iter()
                .find_map(|kind| block_prefix_range(line, kind))
            {
                Some(range) => format!("{}{prefix}{}", &line[..range.start], &line[range.end..]),
                None => format!("{prefix}{line}"),
            },
            None => format!("{prefix}{line}"),
        }
    })
}

/// The list prefixes a line can carry, in the order a conversion checks them.
const LIST_PREFIXES: [&str; 3] = ["- ", "1. ", "- [ ] "];

/// The byte range of the block prefix `prefix` names when `line` opens with
/// it. A quote prefix covers one `>` level; a list prefix covers its marker
/// (and, for a bullet, a task box) after any indentation and quote markers.
fn block_prefix_range(line: &str, prefix: &str) -> Option<Range<usize>> {
    if prefix.trim_end() == ">" {
        let indent = line.bytes().take_while(|byte| *byte == b' ').count();
        if indent > 3 || !line[indent..].starts_with('>') {
            return None;
        }
        let mut end = indent + 1;
        if line[end..].starts_with(' ') {
            end += 1;
        }
        return Some(indent..end);
    }
    let mut at = 0;
    loop {
        let spaces = line[at..]
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        at += spaces;
        let Some(after) = line[at..].strip_prefix('>') else {
            break;
        };
        at = line.len() - after.len();
        if line[at..].starts_with(' ') {
            at += 1;
        }
    }
    let task = prefix.contains("[ ]");
    let mut rest = &line[at..];
    if prefix.starts_with(|ch: char| ch.is_ascii_digit()) {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || !matches!(rest.as_bytes().get(digits), Some(b'.' | b')')) {
            return None;
        }
        rest = skip_marker_space(&rest[digits + 1..])?;
    } else {
        if !rest.starts_with(['-', '*', '+']) {
            return None;
        }
        rest = skip_marker_space(&rest[1..])?;
        if !task && let Some(after_box) = strip_task_box(rest) {
            rest = after_box;
        }
    }
    if task {
        rest = strip_task_box(rest)?;
    }
    Some(at..line.len() - rest.len())
}

/// Drops the whitespace after a list marker; `None` when there is none.
fn skip_marker_space(rest: &str) -> Option<&str> {
    let spaces = rest
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    (spaces > 0).then_some(&rest[spaces..])
}

/// Drops a task checkbox (`[ ]`, `[x]` or `[X]`) and the whitespace after it.
fn strip_task_box(rest: &str) -> Option<&str> {
    let bytes = rest.as_bytes();
    if bytes.len() < 3
        || bytes[0] != b'['
        || !matches!(bytes[1], b' ' | b'x' | b'X')
        || bytes[2] != b']'
    {
        return None;
    }
    let after = &rest[3..];
    if after.is_empty() {
        return Some(after);
    }
    if !after.starts_with([' ', '\t']) {
        return None;
    }
    Some(after.trim_start_matches([' ', '\t']))
}

/// Sets the heading level of the lines the selection touches; `None` makes
/// them plain paragraphs again.
///
/// An existing ATX marker (`#` repeated 1-6 times followed by a space) is
/// replaced, not stacked: `##  x` becomes `# x` at level 1 and `x` at `None`.
pub fn set_heading(text: &str, selection: Range<usize>, level: Option<u8>) -> Outcome {
    let selection = clamped(text, selection);
    let (first, last) = touched(text, &selection);
    let lines = lines(text);
    if first == last
        && let Some((title, _)) = setext_pair(text, &lines, first)
    {
        return rewrite_setext(text, &lines, title, level);
    }

    edit_lines(text, first, last, |line| match level {
        Some(level) => format!("{} {}", "#".repeat(level as usize), heading_content(line)),
        None => heading_content(line).to_string(),
    })
}

/// The single-line setext heading line `index` belongs to: the title line and
/// its level (`=` underlines level 1, `-` level 2). `index` may be the title
/// line or the underline directly below it.
fn setext_pair(text: &str, lines: &[(usize, usize)], index: usize) -> Option<(usize, u8)> {
    let line = |at: usize| &text[lines[at].0..lines[at].1];
    if index > 0
        && let Some(level) = setext_underline(line(index))
        && is_setext_title(line(index - 1))
    {
        return Some((index - 1, level));
    }
    if index + 1 < lines.len()
        && let Some(level) = setext_underline(line(index + 1))
        && is_setext_title(line(index))
    {
        return Some((index, level));
    }
    None
}

/// The level an underline line (`===` or `---`) sets, if it is one.
fn setext_underline(line: &str) -> Option<u8> {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if line.starts_with('\t') || indent > 3 {
        return None;
    }
    let rest = line[indent..].trim_end();
    if rest.is_empty() {
        return None;
    }
    if rest.bytes().all(|byte| byte == b'=') {
        Some(1)
    } else if rest.bytes().all(|byte| byte == b'-') {
        Some(2)
    } else {
        None
    }
}

/// Whether `line` can be the title of a setext heading: plain paragraph text,
/// not a heading, quote, list item, fence or thematic break.
fn is_setext_title(line: &str) -> bool {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if line.starts_with('\t') || indent > 3 {
        return false;
    }
    let rest = line[indent..].trim_end();
    if rest.is_empty() {
        return false;
    }
    let first = rest.as_bytes()[0];
    if matches!(first, b'>' | b'#') {
        return false;
    }
    if matches!(first, b'-' | b'*' | b'+')
        && (rest.len() == 1 || rest[1..].starts_with([' ', '\t']))
    {
        return false;
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && matches!(rest.as_bytes().get(digits), Some(b'.' | b')'))
        && rest[digits + 1..].starts_with([' ', '\t'])
    {
        return false;
    }
    !rest
        .bytes()
        .all(|byte| matches!(byte, b'-' | b'*' | b'_' | b' ' | b'\t'))
}

/// Replaces a setext heading (title line plus underline) with one ATX line,
/// or plain text when `level` is `None`.
fn rewrite_setext(
    text: &str,
    lines: &[(usize, usize)],
    title: usize,
    level: Option<u8>,
) -> Outcome {
    let (title_start, title_end) = lines[title];
    let content = text[title_start..title_end].trim();
    let replacement = match level {
        Some(level) => format!("{} {}", "#".repeat(level as usize), content),
        None => content.to_owned(),
    };
    // The underline goes, its line break stays to end the new line.
    let end = lines[title + 1].1;
    let mut out = String::with_capacity(text.len() - (end - title_start) + replacement.len());
    out.push_str(&text[..title_start]);
    out.push_str(&replacement);
    out.push_str(&text[end..]);
    let start = char_of(&out, title_start);
    let stop = start + replacement.chars().count();
    Outcome {
        text: out,
        selection: start..stop,
    }
}

/// Turns the selection into a link and selects the placeholder URL.
///
/// A non-empty selection becomes `[selected](url)`; an empty one becomes
/// `[](url)` with the cursor between the brackets.
pub fn link(text: &str, selection: Range<usize>) -> Outcome {
    let selection = clamped(text, selection);
    let (start, end) = (byte_of(text, selection.start), byte_of(text, selection.end));

    let mut out = String::with_capacity(text.len() + 7);
    out.push_str(&text[..start]);
    out.push('[');
    out.push_str(&text[start..end]);
    out.push_str("](url)");
    out.push_str(&text[end..]);

    let selection = if selection.is_empty() {
        let caret = selection.start + 1;
        caret..caret
    } else {
        selection.end + 3..selection.end + 6
    };
    Outcome {
        text: out,
        selection,
    }
}

/// Indents the touched lines by `width` spaces; empty lines stay empty.
pub fn indent(text: &str, selection: Range<usize>, width: usize) -> Outcome {
    let selection = clamped(text, selection);
    let (first, last) = touched(text, &selection);
    // A single empty line (the caret's) still takes the indent: that is how a
    // new list level is started. Empty lines inside a range stay empty.
    let single = first == last;
    let mut out = edit_lines(text, first, last, |line| {
        if line.is_empty() && !single {
            line.to_string()
        } else {
            format!("{}{line}", " ".repeat(width))
        }
    });
    // A caret stays a caret, past the added spaces, so typing follows them.
    if selection.is_empty() {
        out.selection = out.selection.end..out.selection.end;
    }
    out
}

/// Inserts `block` on its own lines in place of the selection; the caret
/// lands `caret` bytes into it, so a `$$` block opens on its TeX line.
pub fn insert_block(text: &str, selection: Range<usize>, block: &str, caret: usize) -> Outcome {
    let selection = clamped(text, selection);
    let (start, end) = (byte_of(text, selection.start), byte_of(text, selection.end));
    let mut out = String::with_capacity(text.len() + block.len() + 2);
    out.push_str(&text[..start]);
    let mut prefix = 0;
    if start > 0 && !text[..start].ends_with('\n') {
        out.push('\n');
        prefix += 1;
    }
    out.push_str(block);
    if end < text.len() && !text[end..].starts_with('\n') {
        out.push('\n');
    }
    let caret = char_of(&out, start + prefix + block[..caret.min(block.len())].len());
    out.push_str(&text[end..]);
    Outcome {
        text: out,
        selection: caret..caret,
    }
}

/// Inserts `block` isolated by blank lines from neighbouring blocks, keeping
/// empty documents free of stray padding newlines.
pub fn insert_isolated_block(
    text: &str,
    selection: Range<usize>,
    block: &str,
    caret: usize,
) -> Outcome {
    let selection = clamped(text, selection);
    let (start, end) = (byte_of(text, selection.start), byte_of(text, selection.end));
    let mut out = String::with_capacity(text.len() + block.len() + 4);
    out.push_str(&text[..start]);
    if start > 0 {
        if text[..start].ends_with("\n\n") {
            // Already separated from the block above.
        } else if text[..start].ends_with('\n') {
            out.push('\n');
        } else {
            out.push_str("\n\n");
        }
    }
    let block_start = out.len();
    out.push_str(block);
    if end < text.len() {
        if text[end..].starts_with("\n\n") {
            // Already separated from the block below.
        } else if text[end..].starts_with('\n') {
            out.push('\n');
        } else {
            out.push_str("\n\n");
        }
    }
    let caret = char_of(&out, block_start + block[..caret.min(block.len())].len());
    out.push_str(&text[end..]);
    Outcome {
        text: out,
        selection: caret..caret,
    }
}

/// Raises (`delta` > 0) or lowers the heading level of the touched lines.
///
/// A plain paragraph rises to level 1; a heading stops at level 6 and falls
/// back to a paragraph below level 1.
pub fn shift_heading(text: &str, selection: Range<usize>, delta: i8) -> Outcome {
    let selection = clamped(text, selection);
    let (first, last) = touched(text, &selection);
    let lines = lines(text);
    if first == last
        && let Some((_, level)) = setext_pair(text, &lines, first)
    {
        let next = (level as i8 + delta).clamp(0, 6);
        return set_heading(text, selection, (next > 0).then_some(next as u8));
    }
    let (start, end) = lines[first];
    let hashes = text[start..end]
        .bytes()
        .take_while(|&byte| byte == b'#')
        .count();
    let level = if (1..=6).contains(&hashes) && text[start + hashes..end].starts_with(' ') {
        hashes as i8
    } else {
        0
    };
    match (level + delta).clamp(0, 6) {
        0 => set_heading(text, selection, None),
        next => set_heading(text, selection, Some(next as u8)),
    }
}

/// Moves the touched lines one line up or down; `None` at the text's edge.
pub fn move_lines(text: &str, selection: Range<usize>, up: bool) -> Option<Outcome> {
    let selection = clamped(text, selection);
    let lines = lines(text);
    let (first, last) = touched(text, &selection);
    if up && first == 0 || !up && last + 1 >= lines.len() {
        return None;
    }
    let block_start = lines[first].0;
    let block_end = lines
        .get(last + 1)
        .map_or(lines[last].1, |&(start, _)| start);
    let block = &text[block_start..block_end];
    let mut out = String::with_capacity(text.len());
    if up {
        let (prev_start, prev_end) = lines[first - 1];
        out.push_str(&text[..prev_start]);
        if block.ends_with('\n') {
            out.push_str(block);
            out.push_str(&text[prev_start..prev_end]);
            out.push('\n');
        } else {
            out.push_str(block);
            out.push('\n');
            out.push_str(&text[prev_start..prev_end]);
        }
        out.push_str(&text[block_end..]);
    } else {
        let (next_start, next_end) = lines[last + 1];
        out.push_str(&text[..block_start]);
        out.push_str(&text[next_start..next_end]);
        out.push('\n');
        out.push_str(block.strip_suffix('\n').unwrap_or(block));
        out.push_str(&text[next_end..]);
    }
    // Keep the moved lines selected so a repeated move keeps moving them.
    let moved_start = if up {
        lines[first - 1].0
    } else {
        block_start + (lines[last + 1].1 - lines[last + 1].0) + 1
    };
    let moved_end = moved_start + block.strip_suffix('\n').unwrap_or(block).len();
    Some(Outcome {
        selection: char_of(&out, moved_start)..char_of(&out, moved_end),
        text: out,
    })
}

/// Deletes the touched lines, with the line break that follows them.
pub fn delete_lines(text: &str, selection: Range<usize>) -> Outcome {
    let selection = clamped(text, selection);
    let (first, last) = touched(text, &selection);
    let lines = lines(text);
    let start = lines[first].0;
    let end = lines.get(last + 1).map_or(lines[last].1, |&(next, _)| next);
    let mut out = String::with_capacity(text.len() - (end - start));
    out.push_str(&text[..start]);
    out.push_str(&text[end..]);
    let caret = char_of(&out, start);
    Outcome {
        text: out,
        selection: caret..caret,
    }
}

/// Flips a task list marker on the touched lines: `[ ]` becomes `[x]` and
/// `[x]` (or `[X]`) becomes `[ ]`. Only the checkbox that opens a task list
/// item flips; brackets elsewhere in the line are text.
pub fn toggle_task(text: &str, selection: Range<usize>) -> Outcome {
    let selection = clamped(text, selection);
    let (first, last) = touched(text, &selection);
    edit_lines(text, first, last, |line| match task_box(line) {
        Some(range) => {
            let mark = if line[range.clone()].starts_with("[ ]") {
                "x"
            } else {
                " "
            };
            format!("{}[{mark}]{}", &line[..range.start], &line[range.end..])
        }
        None => line.to_string(),
    })
}

/// The byte range of the task checkbox opening `line`: a bullet and its
/// space after any indentation and blockquote markers, then `[ ]`/`[x]`/`[X]`.
fn task_box(line: &str) -> Option<Range<usize>> {
    let mut at = 0;
    loop {
        let spaces = line[at..]
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        at += spaces;
        let Some(after) = line[at..].strip_prefix('>') else {
            break;
        };
        at = line.len() - after.len();
        if line[at..].starts_with(' ') {
            at += 1;
        }
    }
    let rest = &line[at..];
    if !rest.starts_with(['-', '*', '+']) {
        return None;
    }
    let after = skip_marker_space(&rest[1..])?;
    let box_start = line.len() - after.len();
    let bytes = after.as_bytes();
    if bytes.len() < 3
        || bytes[0] != b'['
        || !matches!(bytes[1], b' ' | b'x' | b'X')
        || bytes[2] != b']'
    {
        return None;
    }
    let after_box = &after[3..];
    if !(after_box.is_empty() || after_box.starts_with([' ', '\t'])) {
        return None;
    }
    Some(box_start..box_start + 3)
}

/// Removes up to `width` leading spaces, or one tab, from the touched lines.
pub fn outdent(text: &str, selection: Range<usize>, width: usize) -> Outcome {
    let selection = clamped(text, selection);
    let (first, last) = touched(text, &selection);
    let mut out = edit_lines(text, first, last, |line| {
        if let Some(rest) = line.strip_prefix('\t') {
            return rest.to_string();
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        line[spaces.min(width)..].to_string()
    });
    if selection.is_empty() {
        out.selection = out.selection.end..out.selection.end;
    }
    out
}

/// Inserts a 3-column GFM table skeleton at the caret, on its own lines, and
/// puts the caret in its first header cell.
pub fn table(text: &str, selection: Range<usize>) -> Outcome {
    const SKELETON: &str = "|  |  |  |\n| --- | --- | --- |\n|  |  |  |";
    let selection = clamped(text, selection);
    let (start, end) = (byte_of(text, selection.start), byte_of(text, selection.end));
    let mut out = String::with_capacity(text.len() + SKELETON.len() + 2);
    out.push_str(&text[..start]);
    // The table sits on its own lines, apart from the text around it.
    let mut prefix = 0;
    if start > 0 && !text[..start].ends_with('\n') {
        out.push('\n');
        prefix += 1;
    }
    out.push_str(SKELETON);
    if end < text.len() && !text[end..].starts_with('\n') {
        out.push('\n');
    }
    let caret = char_of(&out, start + prefix + 2);
    out.push_str(&text[end..]);
    Outcome {
        text: out,
        selection: caret..caret,
    }
}

/// One edit to the GFM table under the caret.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TableEdit {
    /// A new row under the caret's row.
    RowBelow,
    /// The caret's row, unless it is the header or its delimiter.
    DeleteRow,
    /// A new column after the caret's cell.
    ColumnAfter,
    /// The caret's column, unless it is the last one.
    DeleteColumn,
}

/// Applies `edit` to the table around `selection`; `None` when there is no
/// table there, or when the edit would break it.
pub fn table_edit(text: &str, selection: Range<usize>, edit: TableEdit) -> Option<Outcome> {
    let selection = clamped(text, selection);
    let caret = byte_of(text, selection.start);
    let lines = lines(text);
    let (first, last, current) = table_rows(text, caret)?;

    let row = current - first;
    let line = &text[lines[current].0..lines[current].1];
    let in_line = caret - lines[current].0;
    let column = cells(line)
        .iter()
        .position(|range| range.start <= in_line && in_line <= range.end)
        .unwrap_or(0);
    let placed = |out: String, caret: usize| {
        let at = char_of(&out, caret);
        Outcome {
            text: out,
            selection: at..at,
        }
    };

    match edit {
        TableEdit::RowBelow => {
            let columns = cells(line).len().max(1);
            let new_row = format!("|{}", "  |".repeat(columns));
            // The row below the header is its delimiter; a body row goes
            // under the delimiter, never between the two.
            let below = if row == 0 { current + 1 } else { current };
            let (_, end) = lines[below];
            let mut out = String::with_capacity(text.len() + new_row.len() + 1);
            out.push_str(&text[..end]);
            out.push('\n');
            out.push_str(&new_row);
            out.push_str(&text[end..]);
            Some(placed(out, end + 2))
        }
        TableEdit::DeleteRow => {
            // The header and its delimiter are the table's shape.
            if row < 2 {
                return None;
            }
            let (start, end) = lines[current];
            let remove = start..if end < text.len() { end + 1 } else { end };
            let mut out = String::with_capacity(text.len() - remove.len());
            out.push_str(&text[..remove.start]);
            out.push_str(&text[remove.end..]);
            Some(placed(out, start))
        }
        TableEdit::ColumnAfter => {
            let mut out = text.to_owned();
            let mut shift = 0;
            // Bottom up: an edit never moves the lines above it.
            for index in (first..=last).rev() {
                let (start, end) = lines[index];
                let line = &text[start..end];
                let Some(range) = cells(line).get(column).cloned() else {
                    continue;
                };
                let at = if line.as_bytes().get(range.end) == Some(&b'|') {
                    range.end + 1
                } else {
                    line.len()
                };
                // The delimiter row needs a cell that is still a delimiter.
                let fill = if index == first + 1 { "---|" } else { "  |" };
                out.replace_range(start + at..start + at, fill);
                if index < current {
                    shift += fill.len();
                }
            }
            Some(placed(out, caret + shift))
        }
        TableEdit::DeleteColumn => {
            if cells(&text[lines[first].0..lines[first].1]).len() < 2 {
                return None;
            }
            let mut out = text.to_owned();
            let mut caret_after = caret;
            for index in (first..=last).rev() {
                let (start, end) = lines[index];
                let line = &text[start..end];
                let Some(range) = cells(line).get(column).cloned() else {
                    continue;
                };
                let (prefix, _) = table_model::row_content_start(line);
                let leading_pipe = line[prefix..].trim_start().starts_with('|');
                // The pipe before the cell goes with it, or the one after.
                // A row without a leading pipe keeps the pipe that follows
                // when its first column is deleted, so a one-column table
                // still starts with a pipe instead of losing its only cell
                // separator (and a list marker stays outside the cells).
                let remove = if column == 0 && !leading_pipe {
                    range.clone()
                } else if range.start > 0 && line.as_bytes()[range.start - 1] == b'|' {
                    range.start - 1..range.end
                } else if line.as_bytes().get(range.end) == Some(&b'|') {
                    range.start..range.end + 1
                } else {
                    range.clone()
                };
                out.replace_range(start + remove.start..start + remove.end, "");
                if index == current {
                    caret_after = if caret >= start + remove.end {
                        caret - remove.len()
                    } else {
                        (start + remove.start).min(caret)
                    };
                } else if index < current {
                    caret_after -= remove.len();
                }
            }
            Some(placed(out, caret_after))
        }
    }
}

/// The rows of the table around `caret`: the first and last line indexes and
/// the caret's line. `None` where there is no table.
///
/// The table is the one the source model finds, so the keyboard commands and
/// the rendered grid agree on what a table is.
fn table_rows(text: &str, caret: usize) -> Option<(usize, usize, usize)> {
    let lines = lines(text);
    let block = table_model::tables(text)
        .into_iter()
        .find(|block| block.range.contains(&caret))?;
    let current = line_at(&lines, caret);
    // The table's rows: the header, its delimiter row and the body.
    let first = line_at(&lines, block.row(0)?.range.start);
    let last = line_at(&lines, block.row(1 + block.body.len())?.range.start);
    Some((first, last, current))
}

/// Whether `selection` is inside a GFM table.
pub fn in_table(text: &str, selection: Range<usize>) -> bool {
    let selection = clamped(text, selection);
    table_rows(text, byte_of(text, selection.start)).is_some()
}

/// How a table column's cells are aligned, set by the delimiter row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColumnAlign {
    Left,
    Center,
    Right,
}

/// Rewrites the delimiter row's cell for the caret's column, which is what
/// aligns that column. `None` outside a table.
pub fn align_column(text: &str, selection: Range<usize>, align: ColumnAlign) -> Option<Outcome> {
    let selection = clamped(text, selection);
    let caret = byte_of(text, selection.start);
    let (first, _, current) = table_rows(text, caret)?;
    let lines = lines(text);
    let (start, end) = lines[first + 1];
    let row = &text[start..end];
    // The caret's column, read from its own row.
    let (line_start, line_end) = lines[current];
    let in_line = caret.saturating_sub(line_start).min(line_end - line_start);
    let line = &text[line_start..line_end];
    let column = cells(line)
        .iter()
        .position(|range| range.start <= in_line && in_line <= range.end)
        .unwrap_or(0);
    let range = cells(row).get(column).cloned()?;
    let cell = &row[range.clone()];
    let marker = match align {
        ColumnAlign::Left => ":---",
        ColumnAlign::Center => ":---:",
        ColumnAlign::Right => "---:",
    };
    let trimmed = cell.trim();
    let new = if trimmed.is_empty() {
        format!(" {marker} ")
    } else {
        let lead = cell.len() - cell.trim_start().len();
        let trail = cell.len() - cell.trim_end().len();
        format!("{}{marker}{}", &cell[..lead], &cell[cell.len() - trail..])
    };
    let mut out = text.to_owned();
    out.replace_range(start + range.start..start + range.end, &new);
    // The selection is in chars: a longer delimiter cell moves what follows.
    let delta = new.chars().count() as isize - cell.chars().count() as isize;
    let shift = if current > first + 1 { delta } else { 0 };
    let moved = |at: usize| at.saturating_add_signed(shift);
    Some(Outcome {
        text: out,
        selection: moved(selection.start)..moved(selection.end),
    })
}

/// Moves the selection to the next (`backward == false`) or previous cell of
/// the table around `selection`, skipping the delimiter row and adding a row
/// after the last cell. `None` outside a table.
pub fn table_next_cell(text: &str, selection: Range<usize>, backward: bool) -> Option<Outcome> {
    let selection = clamped(text, selection);
    let caret = byte_of(text, selection.start);
    let (first, last, current) = table_rows(text, caret)?;
    let lines = lines(text);
    let line = &text[lines[current].0..lines[current].1];
    let in_line = caret.saturating_sub(lines[current].0).min(line.len());
    let ranges = cells(line);
    let column = ranges
        .iter()
        .position(|range| range.start <= in_line && in_line <= range.end)
        .unwrap_or(0);
    // The delimiter row is the table's shape, never a stop.
    let next_row = |row: usize, forward: bool| -> Option<usize> {
        let mut step = if forward {
            row + 1
        } else {
            row.checked_sub(1)?
        };
        if step == first + 1 {
            step = if forward {
                step + 1
            } else {
                step.checked_sub(1)?
            };
        }
        (first..=last).contains(&step).then_some(step)
    };
    let target = if backward {
        if column > 0 {
            Some((current, column - 1))
        } else {
            next_row(current, false).map(|row| {
                let cells = cells(&text[lines[row].0..lines[row].1]);
                (row, cells.len().saturating_sub(1))
            })
        }
    } else if column + 1 < ranges.len() {
        Some((current, column + 1))
    } else {
        next_row(current, true).map(|row| (row, 0))
    };
    let Some((row, column)) = target else {
        if backward {
            return Some(select_cell(text, &lines, current, column));
        }
        // Past the last cell: a row is added and its first cell is selected.
        let (_, end) = lines[last];
        let columns = cells(&text[lines[last].0..lines[last].1]).len().max(1);
        let new_row = format!("|{}", "  |".repeat(columns));
        let mut out = String::with_capacity(text.len() + new_row.len() + 1);
        out.push_str(&text[..end]);
        out.push('\n');
        out.push_str(&new_row);
        out.push_str(&text[end..]);
        let at = char_of(&out, end + 1);
        return Some(Outcome {
            text: out,
            selection: at..at,
        });
    };
    Some(select_cell(text, &lines, row, column))
}

/// The selection of one cell's content, without its padding spaces.
fn select_cell(text: &str, lines: &[(usize, usize)], row: usize, column: usize) -> Outcome {
    let (start, end) = lines[row];
    let line = &text[start..end];
    let ranges = cells(line);
    let range = ranges.get(column).cloned().unwrap_or(0..0);
    let cell = &line[range.clone()];
    let lead = cell.len() - cell.trim_start().len();
    let trail = cell.len() - cell.trim_end().len();
    let from = char_of(text, start + range.start + lead);
    let to = char_of(text, start + range.end - trail);
    Outcome {
        text: text.to_owned(),
        selection: from..to,
    }
}

/// Whether a line is a GFM delimiter row: every cell is `:?-+:?`.
fn is_delimiter(line: &str) -> bool {
    let ranges = cells(line);
    !ranges.is_empty()
        && ranges.iter().all(|range| {
            let cell = line[range.clone()].trim();
            let body = cell.trim_start_matches(':').trim_end_matches(':');
            !body.is_empty() && body.bytes().all(|byte| byte == b'-')
        })
}

/// The byte positions of a row's unescaped `|`.
fn pipes(line: &str) -> Vec<usize> {
    let bytes = line.as_bytes();
    let mut pipes = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 1,
            b'|' => pipes.push(index),
            _ => {}
        }
        index += 1;
    }
    pipes
}

/// The byte ranges of a row's cells, between its pipes.
///
/// Leading and trailing pipes act as outer borders when nothing non-blank sits
/// outside them, while interior empty cells (`||`) are preserved so indices
/// match GFM column counts.
fn cells(line: &str) -> Vec<Range<usize>> {
    let (prefix, _) = table_model::row_content_start(line);
    let content = &line[prefix..];
    let positions = pipes(content);
    if positions.is_empty() {
        return if line.is_empty() {
            Vec::new()
        } else {
            std::iter::once(0..line.len()).collect()
        };
    }
    let mut cells = Vec::new();
    let first = positions[0];
    if !content[..first].trim().is_empty() {
        cells.push(prefix..prefix + first);
    }
    for pair in positions.windows(2) {
        cells.push((prefix + pair[0] + 1)..(prefix + pair[1]));
    }
    let last = *positions.last().unwrap_or(&first);
    if !content[last + 1..].trim().is_empty() {
        cells.push((prefix + last + 1)..(prefix + content.len()));
    }
    cells
}

/// Byte offset of a char offset; the text length for the end of the text.
fn byte_of(text: &str, char: usize) -> usize {
    text.char_indices()
        .nth(char)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Char offset of a byte offset.
fn char_of(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

/// Clamps a selection into `text` and orders it.
fn clamped(text: &str, selection: Range<usize>) -> Range<usize> {
    let len = text.chars().count();
    let start = selection.start.min(len);
    let end = selection.end.min(len);
    start.min(end)..start.max(end)
}

/// The `(start, end)` byte bounds of every line, `end` excluding the `\n`.
fn lines(text: &str) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            lines.push((start, i));
            start = i + 1;
        }
    }
    lines.push((start, text.len()));
    lines
}

/// Index of the line holding a byte position.
fn line_at(lines: &[(usize, usize)], byte: usize) -> usize {
    lines
        .iter()
        .rposition(|&(start, _)| start <= byte)
        .unwrap_or(0)
}

/// The first and last line a selection touches, both inclusive.
fn touched(text: &str, selection: &Range<usize>) -> (usize, usize) {
    let lines = lines(text);
    let start = byte_of(text, selection.start);
    let end = byte_of(text, selection.end);
    let first = line_at(&lines, start);
    let last = if start == end {
        first
    } else {
        line_at(&lines, end - 1)
    };
    (first, last)
}

/// Rewrites the lines in `first..=last` with `edit` and selects the result.
fn edit_lines(
    text: &str,
    first: usize,
    last: usize,
    mut edit: impl FnMut(&str) -> String,
) -> Outcome {
    let lines = lines(text);
    let mut out = String::with_capacity(text.len());
    let mut selection_start = 0;
    let mut selection_end = 0;
    for (i, &(line_start, line_end)) in lines.iter().enumerate() {
        if i == first {
            selection_start = out.len();
        }
        if (first..=last).contains(&i) {
            out.push_str(&edit(&text[line_start..line_end]));
        } else {
            out.push_str(&text[line_start..line_end]);
        }
        if i == last {
            selection_end = out.len();
        }
        if i + 1 < lines.len() {
            out.push('\n');
        }
    }
    let selection = char_of(&out, selection_start)..char_of(&out, selection_end);
    Outcome {
        text: out,
        selection,
    }
}

/// A line without its ATX heading marker, if it has one.
fn heading_content(line: &str) -> &str {
    let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
    if !(1..=6).contains(&hashes) {
        return line;
    }
    line[hashes..]
        .strip_prefix(' ')
        .map_or(line, |rest| rest.trim_start_matches(' '))
}

/// The prefix a block line opens and the prefix its continuation repeats.
struct LinePrefix {
    /// Byte offset in the line where the content after the prefix starts.
    content: usize,
    /// The prefix (indentation, quote markers and list marker) of the next
    /// line, without its line break.
    next: String,
    /// Whether CommonMark lets the line interrupt a paragraph: blockquotes
    /// always can; list items only when they are non-empty, and ordered ones
    /// only when they are numbered 1.
    interrupts: bool,
    /// Number of blockquote markers around the content.
    quotes: usize,
}

/// Continues a bullet, ordered or task list item, a blockquote, or a list
/// nested in a blockquote when Enter is pressed at or inside its content.
///
/// A non-empty item gets a line break and the next prefix inserted at the
/// caret: ordered numbers advance (keeping `)` and zero padding), task boxes
/// restart unchecked, and a split mid-line keeps the tail on the new item.
/// An item with no content left before or after the caret loses its prefix
/// instead, leaving an empty line to leave the list. Returns `None` for
/// everything else - including non-empty selections, fenced code blocks and
/// carets inside the prefix - so the caller lets the editor insert a newline.
pub fn continue_block(text: &str, selection: Range<usize>) -> Option<Outcome> {
    let selection = clamped(text, selection);
    if !selection.is_empty() {
        return None;
    }
    let caret = byte_of(text, selection.start);
    let lines = lines(text);
    let index = line_at(&lines, caret);
    let (line_start, line_end) = lines[index];
    if in_fenced_code(text, &lines, index) {
        return None;
    }
    let raw = &text[line_start..line_end];
    let (line, crlf) = match raw.strip_suffix('\r') {
        Some(line) => (line, true),
        None => (raw, false),
    };
    let prev_nonblank = (0..index)
        .rev()
        .map(|i| text[lines[i].0..lines[i].1].trim_end_matches('\r'))
        .find(|line| !line.trim().is_empty());
    let prefix = block_prefix(line, prev_nonblank)?;
    if !prefix.interrupts && paragraph_before(text, &lines, index, prefix.quotes) {
        return None;
    }
    let caret_in_line = (caret - line_start).min(line.len());
    if caret_in_line < prefix.content {
        return None;
    }
    let before = &line[prefix.content..caret_in_line];
    let after = &line[caret_in_line..];
    if before.trim().is_empty() && after.trim().is_empty() {
        let mut out = String::with_capacity(text.len() - raw.len());
        out.push_str(&text[..line_start]);
        out.push_str(&text[line_end..]);
        let caret = char_of(&out, line_start);
        return Some(Outcome {
            text: out,
            selection: caret..caret,
        });
    }
    let (line_break, chars) = if crlf { ("\r\n", 2) } else { ("\n", 1) };
    let insertion = format!("{line_break}{}", prefix.next);
    let at = line_start + caret_in_line;
    let mut out = String::with_capacity(text.len() + insertion.len());
    out.push_str(&text[..at]);
    out.push_str(&insertion);
    out.push_str(&text[at..]);
    let caret = char_of(text, at) + chars + prefix.next.chars().count();
    Some(Outcome {
        text: out,
        selection: caret..caret,
    })
}

/// Reads the blockquote chain and list marker opening `line`, if any.
/// `prev_nonblank` is the closest earlier line with content; it decides
/// whether four columns of indentation continue a list item or open an
/// indented code block.
fn block_prefix(line: &str, prev_nonblank: Option<&str>) -> Option<LinePrefix> {
    let indent_len = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let indent = indent_columns(&line[..indent_len]);
    if indent >= 4 {
        // Four columns at the top level are an indented code block. They stay
        // list indentation only when the previous line opened a list item
        // whose content begins fewer than four columns to the left.
        let nested = prev_nonblank
            .and_then(list_item_content_indent)
            .is_some_and(|content| indent >= content && indent - content < 4);
        if !nested {
            return None;
        }
        let mut list = list_prefix(&line[indent_len..])?;
        list.content += indent_len;
        list.next = format!("{}{}", &line[..indent_len], list.next);
        list.quotes = 0;
        return Some(list);
    }
    let mut at = indent_len;
    let mut quote = String::new();
    quote.push_str(&line[..indent_len]);
    let mut depth = 0;
    if line[at..].starts_with('>') {
        loop {
            if !line[at..].starts_with('>') {
                break;
            }
            at += 1;
            if line[at..].starts_with(' ') {
                at += 1;
            }
            quote.push_str("> ");
            depth += 1;
            let spaces = line[at..]
                .bytes()
                .take_while(|&byte| byte == b' ')
                .count()
                .min(3);
            if line[at + spaces..].starts_with('>') {
                at += spaces;
            } else {
                break;
            }
        }
    }
    let rest = &line[at..];
    if indent_columns(rest) >= 4 {
        // Inside a blockquote four columns are an indented code block too,
        // unless they are still in the content of a list item opened above.
        let nested = prev_nonblank
            .and_then(|prev| strip_quotes(prev, depth))
            .and_then(list_item_content_indent)
            .is_some_and(|content| {
                let indent = indent_columns(rest);
                indent >= content && indent - content < 4
            });
        if !nested {
            return None;
        }
        let mut list = list_prefix(rest)?;
        list.content += at;
        list.next = format!("{quote}{}", list.next);
        list.quotes = depth;
        return Some(list);
    }
    if let Some(mut list) = list_prefix(rest) {
        list.content += at;
        list.next = format!("{quote}{}", list.next);
        list.quotes = depth;
        return Some(list);
    }
    if depth == 0 {
        return None;
    }
    let spaces = rest
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    Some(LinePrefix {
        content: at + spaces,
        next: quote,
        interrupts: true,
        quotes: depth,
    })
}

/// Columns of leading spaces and tabs, with tab stops every four columns.
fn indent_columns(text: &str) -> usize {
    let mut columns = 0;
    for byte in text.bytes() {
        match byte {
            b' ' => columns += 1,
            b'\t' => columns += 4 - columns % 4,
            _ => break,
        }
    }
    columns
}

/// Strips `depth` blockquote markers from `line`, or `None` when the line is
/// not inside that many blockquotes.
fn strip_quotes(line: &str, depth: usize) -> Option<&str> {
    let mut at = 0;
    for _ in 0..depth {
        let spaces = line[at..].bytes().take_while(|&byte| byte == b' ').count();
        if spaces > 3 || !line[at + spaces..].starts_with('>') {
            return None;
        }
        at += spaces + 1;
        if line[at..].starts_with(' ') {
            at += 1;
        }
    }
    Some(&line[at..])
}

/// How many blockquote markers enclose `line`.
fn quote_depth(line: &str) -> usize {
    let mut depth = 0;
    while strip_quotes(line, depth + 1).is_some() {
        depth += 1;
    }
    depth
}

/// The column where a list item's content starts when `line` opens one (after
/// its blockquote prefix has been stripped), or `None` for other blocks.
fn list_item_content_indent(line: &str) -> Option<usize> {
    let indent_len = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let indent = indent_columns(&line[..indent_len]);
    let body = &line[indent_len..];
    if body.is_empty() || body.starts_with('>') || thematic_break(body) {
        return None;
    }
    let bytes = body.as_bytes();
    let marker = if let Some(&(b'-' | b'+' | b'*')) = bytes.first() {
        if bytes.len() > 1 && !matches!(bytes[1], b' ' | b'\t') {
            return None;
        }
        1
    } else {
        let digits = bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if !(1..=9).contains(&digits) {
            return None;
        }
        let delim = *bytes.get(digits)?;
        if !matches!(delim, b'.' | b')') {
            return None;
        }
        if bytes.len() > digits + 1 && !matches!(bytes[digits + 1], b' ' | b'\t') {
            return None;
        }
        digits + 1
    };
    let mut column = indent + marker;
    let mut at = marker;
    let mut spaces = 0;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b' ' => {
                column += 1;
                spaces += 1;
                at += 1;
            }
            b'\t' => {
                let width = 4 - column % 4;
                column += width;
                spaces += width;
                at += 1;
            }
            _ => break,
        }
    }
    if spaces == 0 {
        Some(indent + marker)
    } else if spaces <= 4 {
        Some(indent + marker + spaces)
    } else {
        // Five or more spaces after a marker count as one space of padding.
        Some(indent + marker + 1)
    }
}

/// Reads a list marker (with its following space and task box, if any) and
/// builds the marker the next item should carry.
fn list_prefix(rest: &str) -> Option<LinePrefix> {
    let indent_len = rest
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let indent = &rest[..indent_len];
    let body = &rest[indent_len..];
    if thematic_break(body) {
        return None;
    }
    let bytes = body.as_bytes();
    let (marker, may_interrupt) = if let Some(&byte @ (b'-' | b'+' | b'*')) = bytes.first() {
        if bytes.len() > 1 && !matches!(bytes[1], b' ' | b'\t') {
            return None;
        }
        (format!("{} ", byte as char), true)
    } else {
        let digits = bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if !(1..=9).contains(&digits) {
            return None;
        }
        let delim = *bytes.get(digits)?;
        if !matches!(delim, b'.' | b')') {
            return None;
        }
        if bytes.len() > digits + 1 && !matches!(bytes[digits + 1], b' ' | b'\t') {
            return None;
        }
        let number: u64 = body[..digits].parse().ok()?;
        let next = number.checked_add(1)?;
        // CommonMark ordered markers have at most nine digits.
        if next > 999_999_999 {
            return None;
        }
        let width = if digits > 1 && body.starts_with('0') {
            digits
        } else {
            0
        };
        (
            format!("{:0width$}{} ", next, delim as char, width = width),
            number == 1,
        )
    };
    let mut content = indent_len + marker.len() - 1;
    while matches!(rest.as_bytes().get(content), Some(b' ' | b'\t')) {
        content += 1;
    }
    let tail = &rest[content..];
    let mut task = false;
    if matches!(tail.get(..3), Some("[ ]" | "[x]" | "[X]")) {
        match rest.as_bytes().get(content + 3) {
            None => {
                task = true;
                content += 3;
            }
            Some(byte) if byte.is_ascii_whitespace() => {
                task = true;
                content += 4;
            }
            _ => {}
        }
    }
    let interrupts = may_interrupt && !rest[content..].trim().is_empty();
    let mut next = format!("{indent}{marker}");
    if task {
        next.push_str("[ ] ");
    }
    Some(LinePrefix {
        content,
        next,
        interrupts,
        quotes: 0,
    })
}

/// Whether a line is a thematic break (`---`, `* * *`, ...), which takes
/// precedence over an unordered list marker.
fn thematic_break(body: &str) -> bool {
    let mut chars = body.bytes().filter(|byte| !matches!(byte, b' ' | b'\t'));
    let Some(first) = chars.next() else {
        return false;
    };
    if !matches!(first, b'*' | b'-' | b'_') {
        return false;
    }
    let mut count = 1;
    for byte in chars {
        if byte != first {
            return false;
        }
        count += 1;
    }
    count >= 3
}

/// An opening code fence line, after its container prefix.
#[derive(Clone, Copy)]
struct OpenFence {
    ch: u8,
    count: usize,
    quotes: usize,
}

/// A fence opening `line` itself: its character and run length.
fn fence_open(line: &str) -> Option<(u8, usize)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let Some(&ch @ (b'`' | b'~')) = trimmed.as_bytes().first() else {
        return None;
    };
    let count = trimmed.bytes().take_while(|&byte| byte == ch).count();
    if count < 3 {
        return None;
    }
    // A backtick fence's info string cannot contain backticks.
    if ch == b'`' && trimmed[count..].contains('`') {
        return None;
    }
    Some((ch, count))
}

/// Whether `line` (with its containers stripped) closes the fence.
fn fence_closes(line: &str, ch: u8, count: usize) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return false;
    }
    let run = trimmed.bytes().take_while(|&byte| byte == ch).count();
    run >= count && trimmed[run..].trim().is_empty()
}

/// A fence opened directly inside a list item (`- ````, `1. ~~~`).
fn list_fence(line: &str) -> Option<(u8, usize)> {
    let body = line.trim_start_matches([' ', '\t']);
    let bytes = body.as_bytes();
    let marker = if let Some(&(b'-' | b'+' | b'*')) = bytes.first() {
        if bytes.len() > 1 && !matches!(bytes[1], b' ' | b'\t') {
            return None;
        }
        1
    } else {
        let digits = bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if !(1..=9).contains(&digits) {
            return None;
        }
        let delim = *bytes.get(digits)?;
        if !matches!(delim, b'.' | b')') {
            return None;
        }
        if bytes.len() > digits + 1 && !matches!(bytes[digits + 1], b' ' | b'\t') {
            return None;
        }
        digits + 1
    };
    let mut at = marker;
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    if at == marker {
        return None;
    }
    fence_open(&body[at..])
}

/// A fence opened at `line`'s own blockquote depth, either directly or in a
/// list item of that depth.
fn fence_opening(line: &str) -> Option<(u8, usize, usize)> {
    let quotes = quote_depth(line);
    let rest = strip_quotes(line, quotes)?;
    let (ch, count) = fence_open(rest).or_else(|| list_fence(rest))?;
    Some((ch, count, quotes))
}

/// Whether the line at `index` is inside a fenced code block opened on an
/// earlier line. Fences are matched by their own character, minimum length
/// and blockquote depth, so a longer run or another container is content.
fn in_fenced_code(text: &str, lines: &[(usize, usize)], index: usize) -> bool {
    let mut fence: Option<OpenFence> = None;
    for &(start, end) in &lines[..index] {
        let line = text[start..end].trim_end_matches('\r');
        if let Some(open) = fence {
            if let Some(rest) = strip_quotes(line, open.quotes) {
                if fence_closes(rest, open.ch, open.count) {
                    fence = None;
                }
                continue;
            }
            // The blockquote ended, so it contains no further content.
            fence = None;
        }
        if let Some((ch, count, quotes)) = fence_opening(line) {
            fence = Some(OpenFence { ch, count, quotes });
        }
    }
    fence.is_some()
}

/// Whether `line` (after its blockquote prefix is stripped) is an ATX heading.
fn atx_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
    (1..=6).contains(&hashes)
        && (line.len() == hashes || matches!(line.as_bytes()[hashes], b' ' | b'\t'))
}

/// Whether the indented line at `line_index` is content of a list item opened
/// earlier at the same blockquote depth. The previous line of a multi-line
/// list item's paragraph does not anchor a top-level paragraph.
fn list_item_continuation(
    text: &str,
    lines: &[(usize, usize)],
    line_index: usize,
    quotes: usize,
    indent: usize,
) -> bool {
    for i in (0..line_index).rev() {
        let line = text[lines[i].0..lines[i].1].trim_end_matches('\r');
        let Some(rest) = strip_quotes(line, quotes) else {
            return false;
        };
        if rest.trim().is_empty() {
            return false;
        }
        if indent_columns(rest) >= indent {
            continue;
        }
        let Some(content) = list_item_content_indent(rest) else {
            return false;
        };
        return content <= indent;
    }
    false
}

/// The cells of a row the way GFM counts them: a leading or trailing pipe is
/// only a border, interior empty cells still count. This is what a table
/// header and its delimiter row are compared by.
fn table_cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (index, byte) in line.bytes().enumerate() {
        match byte {
            b'\\' if !escaped => escaped = true,
            b'|' if !escaped => {
                cells.push(&line[start..index]);
                start = index + 1;
            }
            _ => escaped = false,
        }
    }
    cells.push(&line[start..]);
    if line.starts_with('|') {
        cells.remove(0);
    }
    if line.ends_with('|') && cells.last().is_some_and(|cell| cell.is_empty()) {
        cells.pop();
    }
    cells
}

/// Block-level HTML tag names pulldown-cmark recognises in its type-6 rule
/// (ASCII lowercase, compared case-insensitively).
const HTML_BLOCK_TAGS: [&str; 62] = [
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

/// Horizontal ASCII whitespace as pulldown-cmark's HTML scanner counts it.
fn html_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | 0x0b | 0x0c)
}

/// One HTML attribute starting at `i`; returns the index just after it.
fn html_attribute(data: &[u8], mut i: usize) -> Option<usize> {
    let first = *data.get(i)?;
    if !(first.is_ascii_alphabetic() || matches!(first, b'_' | b':')) {
        return None;
    }
    i += 1;
    i += data[i..]
        .iter()
        .take_while(|byte| {
            byte.is_ascii_alphanumeric() || matches!(**byte, b'_' | b'.' | b':' | b'-')
        })
        .count();
    let name_end = i;
    i += data[i..]
        .iter()
        .take_while(|byte| html_space(**byte))
        .count();
    if data.get(i) != Some(&b'=') {
        // Leave whitespace for the next attribute.
        return Some(name_end);
    }
    i += 1;
    i += data[i..]
        .iter()
        .take_while(|byte| html_space(**byte))
        .count();
    match *data.get(i)? {
        quote @ (b'"' | b'\'') => {
            i += 1;
            loop {
                if *data.get(i)? == quote {
                    return Some(i + 1);
                }
                i += 1;
            }
        }
        b' ' | b'=' | b'>' | b'<' | b'`' | b'\n' | b'\r' => None,
        _ => {
            i += data[i..]
                .iter()
                .take_while(|byte| {
                    !matches!(
                        **byte,
                        b'\'' | b'"' | b' ' | b'=' | b'>' | b'<' | b'`' | b'\n' | b'\r'
                    )
                })
                .count();
            Some(i)
        }
    }
}

/// Whether `line` is one complete HTML tag followed only by whitespace:
/// pulldown-cmark's type-7 HTML block start (the line may carry attributes
/// whose quoted or unquoted values contain the table pipes).
fn html_tag_only_line(line: &str) -> bool {
    let data = line.as_bytes();
    if data.first() != Some(&b'<') {
        return false;
    }
    let mut i = 1;
    let closing = data.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let letters = data[i..]
        .iter()
        .take_while(|byte| byte.is_ascii_alphabetic())
        .count();
    if letters == 0 {
        return false;
    }
    i += letters;
    i += data[i..]
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'-')
        .count();
    if !closing {
        loop {
            let before = i;
            i += data[i..]
                .iter()
                .take_while(|byte| html_space(**byte))
                .count();
            if i >= data.len() {
                return false;
            }
            if matches!(data[i], b'/' | b'>') {
                break;
            }
            if i == before {
                return false;
            }
            let Some(next) = html_attribute(data, i) else {
                return false;
            };
            i = next;
        }
    }
    i += data[i..]
        .iter()
        .take_while(|byte| html_space(**byte))
        .count();
    if !closing {
        i += usize::from(data.get(i) == Some(&b'/'));
    }
    if data.get(i) != Some(&b'>') {
        return false;
    }
    data[i + 1..].iter().all(|byte| html_space(*byte))
}

/// Whether `rest` (the line after `<`) starts with a type-6 block tag name,
/// optionally closing, followed by whitespace, `>`, `/>` or the line end.
fn html_block_tag(rest: &[u8]) -> bool {
    let name = rest.strip_prefix(b"/").unwrap_or(rest);
    let len = name
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .count();
    if len == 0
        || !HTML_BLOCK_TAGS
            .iter()
            .any(|tag| tag.len() == len && name[..len].eq_ignore_ascii_case(tag.as_bytes()))
    {
        return false;
    }
    let tail = &name[len..];
    tail.is_empty()
        || matches!(tail[0], b' ' | b'\t' | b'\r' | b'\n' | b'>')
        || tail.starts_with(b"/>")
}

/// Whether `line` (without its leading indentation) opens an HTML block in
/// pulldown-cmark 0.13.6: raw-text tags, comments/PIs/declarations/CDATA,
/// block-level tag names, or a lone complete tag. Inline HTML does not count,
/// so a header like `<b>a</b> | b` still starts a GFM table.
fn html_block_start(line: &str) -> bool {
    let Some(rest) = line.as_bytes().strip_prefix(b"<") else {
        return false;
    };
    if rest.starts_with(b"!--")
        || rest.starts_with(b"?")
        || rest.starts_with(b"![CDATA[")
        || (rest.starts_with(b"!") && rest.get(1).is_some_and(u8::is_ascii_alphabetic))
    {
        return true;
    }
    let raw = ["pre", "style", "script", "textarea"].iter().any(|tag| {
        rest.len() >= tag.len()
            && rest[..tag.len()].eq_ignore_ascii_case(tag.as_bytes())
            && (rest.len() == tag.len()
                || rest[tag.len()] == b'>'
                || rest[tag.len()] == b' '
                || (0x09..=0x0d).contains(&rest[tag.len()]))
    });
    raw || html_block_tag(rest) || html_tag_only_line(line)
}

/// The HTML block kind whose end condition is a closing sequence rather than
/// a blank line: raw-text tags (1), comments (2), processing instructions
/// (3), declarations (4) and CDATA (5).
fn html_open_kind(line: &str) -> Option<u8> {
    let rest = line.strip_prefix('<')?;
    if rest.starts_with("!--") {
        return Some(2);
    }
    if rest.starts_with('?') {
        return Some(3);
    }
    if rest.starts_with("![CDATA[") {
        return Some(5);
    }
    if rest.starts_with('!') && rest.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic) {
        return Some(4);
    }
    for tag in ["pre", "script", "style", "textarea"] {
        if rest.len() >= tag.len()
            && rest.as_bytes()[..tag.len()].eq_ignore_ascii_case(tag.as_bytes())
            && (rest.len() == tag.len()
                || matches!(
                    rest.as_bytes()[tag.len()],
                    b' ' | b'\t' | b'>' | b'\r' | b'\n' | 0x0b | 0x0c
                ))
        {
            return Some(1);
        }
    }
    None
}

/// Whether `line` satisfies the end condition of an HTML block opened as
/// `kind`. Kinds 1-5 end on a closing sequence; `HTML_UNTIL_BLANK` ends on a
/// blank line. Kind 1 matches the lowercase closing tags pulldown-cmark 0.13
/// itself looks for (the CommonMark text calls them case-insensitive).
fn html_block_end(kind: u8, line: &str) -> bool {
    match kind {
        1 => ["</pre>", "</script>", "</style>", "</textarea>"]
            .iter()
            .any(|end| line.contains(end)),
        2 => line.contains("-->"),
        3 => line.contains("?>"),
        4 => line.contains('>'),
        HTML_UNTIL_BLANK => line.trim().is_empty(),
        _ => line.contains("]]>"),
    }
}

/// Type 6/7 HTML blocks end at the next blank line instead of a closing
/// sequence; the tracker stores this sentinel for them.
const HTML_UNTIL_BLANK: u8 = 0;

/// Whether lines above `index` leave an HTML block open at blockquote depth
/// `quotes`. Kinds 1-5 end on their closing sequence, so a declaration can
/// swallow the following lines (the header then sits inside the block); types
/// 6/7 end at the next blank line; fenced code is literal.
fn html_block_open_before(
    text: &str,
    lines: &[(usize, usize)],
    index: usize,
    quotes: usize,
) -> bool {
    let mut html: Option<u8> = None;
    let mut fence: Option<OpenFence> = None;
    for &(start, end) in &lines[..index] {
        let raw = text[start..end].trim_end_matches('\r');
        let Some(line) = strip_quotes(raw, quotes) else {
            // Leaving the blockquote closes the blocks it contained.
            html = None;
            fence = None;
            continue;
        };
        if let Some(kind) = html {
            if html_block_end(kind, line) {
                html = None;
            }
            continue;
        }
        if let Some(open) = fence {
            if let Some(rest) = strip_quotes(line, open.quotes) {
                if fence_closes(rest, open.ch, open.count) {
                    fence = None;
                }
                continue;
            }
            fence = None;
        }
        if let Some((ch, count, fence_quotes)) = fence_opening(line) {
            fence = Some(OpenFence {
                ch,
                count,
                quotes: fence_quotes,
            });
            continue;
        }
        let body = line.trim_start_matches(' ');
        if line.len() - body.len() <= 3 {
            if let Some(kind) = html_open_kind(body) {
                // An opener that also carries its closing sequence ends there.
                if !html_block_end(kind, body) {
                    html = Some(kind);
                }
            } else if html_block_start(body) {
                // Types 6 and 7 end at a blank line.
                html = Some(HTML_UNTIL_BLANK);
            }
        }
    }
    html.is_some()
}

/// Whether a line after its blockquote prefix is ordinary paragraph text:
/// headings, fences, HTML blocks, code and delimiter rows are not.
fn paragraph_line(mut rest: &str) -> bool {
    loop {
        let trimmed = rest.trim();
        if trimmed.is_empty() || indent_columns(rest) >= 4 {
            return false;
        }
        if trimmed.starts_with('>')
            || atx_heading(trimmed)
            || thematic_break(trimmed)
            || fence_open(trimmed).is_some()
            || html_block_start(trimmed)
            || is_delimiter(rest)
        {
            return false;
        }
        let underline = trimmed.trim_end_matches([' ', '\t']);
        if !underline.is_empty() && underline.bytes().all(|byte| matches!(byte, b'=' | b'-')) {
            return false;
        }
        let Some(prefix) = list_prefix(rest) else {
            return true;
        };
        // The marker is not paragraph text; the item's content decides.
        rest = &rest[prefix.content..];
    }
}

/// The innermost list item still open just above `index`, as its content
/// column and whether the item's own paragraph is open. A table header inside
/// an item is a block start; an outdented or light line is a lazy
/// continuation of the item's paragraph when that paragraph is open.
fn open_list_item_above(
    text: &str,
    lines: &[(usize, usize)],
    index: usize,
    quotes: usize,
) -> Option<(usize, bool)> {
    let mut min_indent = usize::MAX;
    for i in (0..index).rev() {
        let raw = text[lines[i].0..lines[i].1].trim_end_matches('\r');
        if quote_depth(raw) != quotes {
            return None;
        }
        let rest = strip_quotes(raw, quotes)?;
        if rest.trim().is_empty() {
            return None;
        }
        if let Some(content) = list_item_content_indent(rest) {
            if content <= min_indent {
                let open =
                    list_prefix(rest).is_some_and(|prefix| paragraph_line(&rest[prefix.content..]));
                return Some((content, open));
            }
            return None;
        }
        if !paragraph_line(rest) {
            return None;
        }
        min_indent = min_indent.min(indent_columns(rest));
    }
    None
}

/// Whether `header` merely continues a paragraph above it. GFM cannot start a
/// table on a lazy line, except that a heavy row (starting with `|`) may
/// interrupt a paragraph inside the same list item or blockquote.
fn header_continues_paragraph(
    text: &str,
    lines: &[(usize, usize)],
    index: usize,
    quotes: usize,
    heavy: bool,
    list_marker_interrupts: Option<bool>,
) -> bool {
    if index == 0 {
        return false;
    }
    let cur_raw = text[lines[index].0..lines[index].1].trim_end_matches('\r');
    let prev_raw = text[lines[index - 1].0..lines[index - 1].1].trim_end_matches('\r');
    if prev_raw.trim().is_empty() {
        return false;
    }
    let cur_quotes = quote_depth(cur_raw);
    let prev_quotes = quote_depth(prev_raw);
    if prev_quotes > cur_quotes {
        // Dropping out of a blockquote lazily continues its paragraph.
        return strip_quotes(prev_raw, prev_quotes).is_some_and(paragraph_line);
    }
    if prev_quotes < cur_quotes {
        return false;
    }
    let (Some(cur_rest), Some(prev_rest)) = (
        strip_quotes(cur_raw, quotes),
        strip_quotes(prev_raw, quotes),
    ) else {
        return false;
    };
    let cur_indent = indent_columns(cur_rest);
    let item = open_list_item_above(text, lines, index, quotes);
    let prev_paragraph = paragraph_line(prev_rest);
    if let Some(can_interrupt) = list_marker_interrupts {
        if can_interrupt {
            return false;
        }
        return match item {
            Some((content, open)) if cur_indent >= content => open || prev_paragraph,
            _ => prev_paragraph,
        };
    }
    match item {
        Some((content, open)) if cur_indent >= content => !heavy && (prev_paragraph || open),
        Some((_, open)) => open,
        None => prev_paragraph && !heavy,
    }
}

/// Whether the line at `line_index` is a row of a GFM table at blockquote
/// depth `quotes`: a run of pipe rows whose first line is a valid header (not
/// another block, not a lazy paragraph continuation, and as many cells as its
/// delimiter row).
fn table_row_at(text: &str, lines: &[(usize, usize)], line_index: usize, quotes: usize) -> bool {
    let row = |i: usize| -> Option<&str> {
        let line = text[lines[i].0..lines[i].1].trim_end_matches('\r');
        strip_quotes(line, quotes).filter(|rest| !pipes(rest).is_empty())
    };
    if row(line_index).is_none() {
        return false;
    }
    let mut first = line_index;
    while first > 0 && row(first - 1).is_some() {
        first -= 1;
    }
    if first == line_index {
        return false;
    }
    let Some(header) = row(first) else {
        return false;
    };
    let Some(delimiter) = row(first + 1) else {
        return false;
    };
    if !is_delimiter(delimiter.trim_start_matches([' ', '\t'])) || indent_columns(header) >= 4 {
        return false;
    }
    let header_text = header.trim_start_matches([' ', '\t']);
    let delimiter_indent = indent_columns(delimiter);
    // A table may also be the first block of a list item; its delimiter row
    // must then be indented to the item's content column.
    let (header_body, list_interrupts) =
        match (list_prefix(header), list_item_content_indent(header)) {
            (Some(prefix), Some(column)) => {
                if delimiter_indent < column || delimiter_indent >= column + 4 {
                    return false;
                }
                (
                    header[prefix.content..].trim_start_matches([' ', '\t']),
                    Some(prefix.interrupts),
                )
            }
            _ => {
                if delimiter_indent >= 4 {
                    return false;
                }
                (header_text, None)
            }
        };
    if atx_heading(header_text)
        || fence_open(header_text).is_some()
        || (list_interrupts.is_some()
            && (atx_heading(header_body) || fence_open(header_body).is_some()))
    {
        return false;
    }
    // Only HTML blocks hide the table; inline HTML (`<b>a</b> | b`) is a
    // valid header. A leading pipe always starts a table row, even with HTML
    // in its first cell.
    if html_block_start(header_body)
        || html_block_open_before(text, lines, first, quotes)
        || table_cells(header).len() != table_cells(delimiter).len()
    {
        return false;
    }
    let heavy = header_body.starts_with('|');
    !header_continues_paragraph(text, lines, first, quotes, heavy, list_interrupts)
}

/// Whether the line before `index` is paragraph text that a lazy line can
/// continue. Inside `quotes` blockquotes only that container's lines count.
fn paragraph_before(text: &str, lines: &[(usize, usize)], index: usize, quotes: usize) -> bool {
    if index == 0 {
        return false;
    }
    let (start, end) = lines[index - 1];
    let prev = text[start..end].trim_end_matches('\r');
    if prev.trim().is_empty() {
        return false;
    }
    let Some(rest) = strip_quotes(prev, quotes) else {
        return false;
    };
    let indent = indent_columns(rest);
    if rest.trim().is_empty() || indent >= 4 {
        return false;
    }
    // Indented lines can be content of a list item rather than a top-level
    // paragraph; that item's paragraph ends when the list does.
    if indent > 0 && list_item_continuation(text, lines, index - 1, quotes, indent) {
        return false;
    }
    if table_row_at(text, lines, index - 1, quotes) {
        return false;
    }
    let body = rest.trim_start_matches([' ', '\t']);
    let underline = body.trim_end_matches([' ', '\t']);
    let underline =
        !underline.is_empty() && underline.bytes().all(|byte| matches!(byte, b'=' | b'-'));
    !(body.starts_with('>')
        || atx_heading(body)
        || thematic_break(body)
        || underline
        || is_delimiter(rest)
        || fence_open(rest).is_some()
        || list_item_content_indent(rest).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_empty_selection_inserts_a_pair() {
        let out = toggle_wrap("hello", 2..2, "<", ">");
        assert_eq!(out.text, "he<>llo");
        assert_eq!(out.selection, 3..3);
    }

    #[test]
    fn wrap_selection_adds_markers_and_keeps_the_content_selected() {
        let out = toggle_wrap("hello", 1..3, "**", "**");
        assert_eq!(out.text, "h**el**lo");
        assert_eq!(out.selection, 3..5);
    }

    #[test]
    fn wrap_multiline_selection() {
        let out = toggle_wrap("aa\nbb", 1..4, "<", ">");
        assert_eq!(out.text, "a<a\nb>b");
        assert_eq!(out.selection, 2..5);
    }

    #[test]
    fn wrap_twice_restores_the_text() {
        let first = toggle_wrap("hello world", 6..11, "*", "_");
        assert_eq!(first.text, "hello *world_");
        assert_eq!(first.selection, 7..12);
        let second = toggle_wrap(&first.text, first.selection, "*", "_");
        assert_eq!(second.text, "hello world");
        assert_eq!(second.selection, 6..11);
    }

    #[test]
    fn wrap_cjk() {
        let out = toggle_wrap("你好世界", 1..3, "**", "**");
        assert_eq!(out.text, "你**好世**界");
        assert_eq!(out.selection, 3..5);
    }

    #[test]
    fn wrap_clamps_and_orders_the_selection() {
        assert_eq!(toggle_wrap("abc", 2..9, "[", "]").text, "ab[c]");
        // Built field by field: a literal reversed range is a lint error.
        let reversed = Range { start: 2, end: 1 };
        assert_eq!(toggle_wrap("abc", reversed, "[", "]").text, "a[b]c");
    }

    #[test]
    fn prefix_empty_selection_edits_the_caret_line() {
        let out = toggle_line_prefix("one\ntwo", 1..1, "> ");
        assert_eq!(out.text, "> one\ntwo");
        assert_eq!(out.selection, 0..5);
    }

    #[test]
    fn prefix_selection_edits_every_touched_line() {
        let out = toggle_line_prefix("one\ntwo", 2..5, "- ");
        assert_eq!(out.text, "- one\n- two");
        assert_eq!(out.selection, 0..11);
    }

    #[test]
    fn prefix_multiline_selection() {
        let out = toggle_line_prefix("a\nb\nc", 0..5, "> ");
        assert_eq!(out.text, "> a\n> b\n> c");
        assert_eq!(out.selection, 0..11);
    }

    #[test]
    fn prefix_twice_restores_the_text() {
        let first = toggle_line_prefix("one\ntwo\nthree", 1..12, "- ");
        assert_eq!(first.text, "- one\n- two\n- three");
        let second = toggle_line_prefix(&first.text, first.selection, "- ");
        assert_eq!(second.text, "one\ntwo\nthree");
        assert_eq!(second.selection, 0..13);
    }

    #[test]
    fn prefix_removes_only_when_every_touched_line_has_it() {
        let out = toggle_line_prefix("> a\nb", 0..5, "> ");
        assert_eq!(out.text, "> a\n> b");
        assert_eq!(out.selection, 0..7);
    }

    #[test]
    fn prefix_selection_ending_at_a_line_start_leaves_that_line_alone() {
        let out = toggle_line_prefix("one\ntwo", 0..4, "- ");
        assert_eq!(out.text, "- one\ntwo");
        assert_eq!(out.selection, 0..5);
    }

    #[test]
    fn prefix_multibyte_lines() {
        let out = toggle_line_prefix("你好\n世界", 1..4, "- ");
        assert_eq!(out.text, "- 你好\n- 世界");
        assert_eq!(out.selection, 0..9);
    }

    #[test]
    fn prefix_empty_line_at_the_end() {
        let out = toggle_line_prefix("a\n", 2..2, "> ");
        assert_eq!(out.text, "a\n> ");
        assert_eq!(out.selection, 2..4);
    }

    #[test]
    fn prefix_toggles_off_every_marker_of_the_same_kind() {
        // Ordered lists toggle off whatever their numbering.
        assert_eq!(toggle_line_prefix("1. a\n2. b", 0..9, "1. ").text, "a\nb");
        assert_eq!(toggle_line_prefix("3. b", 0..0, "1. ").text, "b");
        assert_eq!(toggle_line_prefix("10. a", 0..0, "1. ").text, "a");
        // Bullets toggle off with any bullet character, nested too.
        assert_eq!(toggle_line_prefix("* star", 0..0, "- ").text, "star");
        assert_eq!(toggle_line_prefix("+ plus", 0..0, "- ").text, "plus");
        assert_eq!(toggle_line_prefix("- a\n  - b", 0..9, "- ").text, "a\n  b");
        // Tasks toggle off from either state.
        assert_eq!(
            toggle_line_prefix("- [x] done", 0..0, "- [ ] ").text,
            "done"
        );
        // A quote prefix removes one level.
        assert_eq!(toggle_line_prefix("> > deep", 0..0, "> ").text, "> deep");
        // Indentation and quotes before a list marker stay.
        assert_eq!(toggle_line_prefix("> - item", 0..0, "- ").text, "> item");
    }

    #[test]
    fn prefix_converts_another_list_kind_in_place() {
        assert_eq!(
            toggle_line_prefix("- item", 0..0, "- [ ] ").text,
            "- [ ] item"
        );
        assert_eq!(toggle_line_prefix("1. one", 0..0, "- ").text, "- one");
        assert_eq!(toggle_line_prefix("- one", 0..0, "1. ").text, "1. one");
        assert_eq!(
            toggle_line_prefix("- [x] done", 0..0, "1. ").text,
            "1. done"
        );
        // A quote wraps a list item instead of replacing its marker.
        assert_eq!(toggle_line_prefix("- item", 0..0, "> ").text, "> - item");
    }

    #[test]
    fn heading_empty_selection_sets_the_caret_line() {
        let out = set_heading("hello", 0..0, Some(2));
        assert_eq!(out.text, "## hello");
        assert_eq!(out.selection, 0..8);
    }

    #[test]
    fn heading_selection_sets_touched_lines() {
        let out = set_heading("hello\nworld", 1..4, Some(1));
        assert_eq!(out.text, "# hello\nworld");
        assert_eq!(out.selection, 0..7);
    }

    #[test]
    fn heading_multiline_selection() {
        let out = set_heading("a\nb\nc", 0..5, Some(3));
        assert_eq!(out.text, "### a\n### b\n### c");
        assert_eq!(out.selection, 0..17);
    }

    #[test]
    fn heading_replaces_an_existing_level() {
        let out = set_heading("##  x", 0..5, Some(1));
        assert_eq!(out.text, "# x");
        assert_eq!(out.selection, 0..3);
    }

    #[test]
    fn heading_none_removes_the_marker() {
        let out = set_heading("## x", 0..4, None);
        assert_eq!(out.text, "x");
        assert_eq!(out.selection, 0..1);
    }

    #[test]
    fn heading_none_removes_every_touched_marker() {
        let out = set_heading("## a\n### b", 0..8, None);
        assert_eq!(out.text, "a\nb");
        assert_eq!(out.selection, 0..3);
    }

    #[test]
    fn heading_ignores_a_hash_without_a_space() {
        let out = set_heading("##x", 0..3, Some(1));
        assert_eq!(out.text, "# ##x");
        assert_eq!(out.selection, 0..5);
    }

    #[test]
    fn heading_selection_ending_at_a_line_start_leaves_that_line_alone() {
        let out = set_heading("a\nb", 0..2, Some(1));
        assert_eq!(out.text, "# a\nb");
        assert_eq!(out.selection, 0..3);
    }

    #[test]
    fn heading_multibyte_lines() {
        let out = set_heading("你好\n世界", 0..4, Some(2));
        assert_eq!(out.text, "## 你好\n## 世界");
        assert_eq!(out.selection, 0..11);
    }

    #[test]
    fn link_empty_selection_inserts_an_empty_link() {
        let out = link("hello", 2..2);
        assert_eq!(out.text, "he[](url)llo");
        assert_eq!(out.selection, 3..3);
    }

    #[test]
    fn link_selection_wraps_it_and_selects_the_url() {
        let out = link("hello", 1..4);
        assert_eq!(out.text, "h[ell](url)o");
        assert_eq!(out.selection, 7..10);
    }

    #[test]
    fn link_multiline_selection() {
        let out = link("a\nb", 0..3);
        assert_eq!(out.text, "[a\nb](url)");
        assert_eq!(out.selection, 6..9);
    }

    #[test]
    fn link_cjk() {
        let out = link("你好", 0..2);
        assert_eq!(out.text, "[你好](url)");
        assert_eq!(out.selection, 5..8);
    }

    #[test]
    fn link_clamps_the_selection() {
        let out = link("abc", 1..9);
        assert_eq!(out.text, "a[bc](url)");
        assert_eq!(out.selection, 6..9);
    }

    #[test]
    fn indent_adds_spaces_to_the_touched_lines() {
        let out = indent("a\nb", 0..3, 2);
        assert_eq!(out.text, "  a\n  b");
        assert_eq!(out.selection, 0..7);
    }

    #[test]
    fn indent_skips_empty_lines() {
        let out = indent("a\n\nb", 0..4, 2);
        assert_eq!(out.text, "  a\n\n  b");
    }

    #[test]
    fn indent_on_an_empty_line_inserts_spaces() {
        let out = indent("", 0..0, 2);
        assert_eq!(out.text, "  ");
        assert_eq!(out.selection, 2..2);
    }

    #[test]
    fn indent_then_outdent_restores_the_text() {
        let first = indent("a\nb", 0..3, 2);
        let second = outdent(&first.text, first.selection, 2);
        assert_eq!(second.text, "a\nb");
    }

    #[test]
    fn outdent_removes_up_to_the_width() {
        let out = outdent("    a\n  b\nc", 0..11, 2);
        assert_eq!(out.text, "  a\nb\nc");
    }

    #[test]
    fn outdent_takes_one_tab() {
        assert_eq!(outdent("\ta", 0..2, 2).text, "a");
    }

    #[test]
    fn table_on_an_empty_page() {
        let out = table("", 0..0);
        assert_eq!(out.text, "|  |  |  |\n| --- | --- | --- |\n|  |  |  |");
        assert_eq!(out.selection, 2..2);
    }

    #[test]
    fn table_breaks_away_from_surrounding_text() {
        let out = table("ab", 1..1);
        assert_eq!(
            out.text,
            "a\n|  |  |  |\n| --- | --- | --- |\n|  |  |  |\nb"
        );
        assert_eq!(out.selection, 4..4);
    }

    #[test]
    fn table_at_a_line_start_needs_no_leading_break() {
        let out = table("a\nb", 2..2);
        assert_eq!(
            out.text,
            "a\n|  |  |  |\n| --- | --- | --- |\n|  |  |  |\nb"
        );
    }

    #[test]
    fn table_replaces_the_selection() {
        let out = table("ab", 0..2);
        assert_eq!(out.text, "|  |  |  |\n| --- | --- | --- |\n|  |  |  |");
    }

    #[test]
    fn tab_walks_a_table_and_adds_a_row_at_the_end() {
        let text = "| a | b |\n|---|---|\n| c | d |\n";
        // Forward within a row.
        assert_eq!(table_next_cell(text, 2..2, false).unwrap().selection, 6..7);
        // The delimiter row is skipped.
        assert_eq!(
            table_next_cell(text, 6..6, false).unwrap().selection,
            22..23
        );
        // Backward crosses rows too.
        assert_eq!(table_next_cell(text, 22..22, true).unwrap().selection, 6..7);
        // The first cell stays put.
        assert_eq!(table_next_cell(text, 2..2, true).unwrap().selection, 2..3);
        // Past the last cell a row is added.
        let out = table_next_cell(text, 26..26, false).unwrap();
        assert_eq!(out.text, "| a | b |\n|---|---|\n| c | d |\n|  |  |\n");
        assert_eq!(out.selection, 30..30);
        // Outside a table nothing happens.
        assert!(table_next_cell("para", 0..0, false).is_none());
        assert!(!in_table("para", 0..0));
        assert!(in_table(text, 2..2));
    }

    #[test]
    fn in_table_stops_at_the_line_after_the_last_row() {
        let text = "| a | b |\n| --- | --- |\n| c | d |\nafter\n";
        let last_row_end = text.rfind("\nafter").expect("line after the table");
        assert!(in_table(text, last_row_end..last_row_end));
        assert!(!in_table(text, last_row_end + 1..last_row_end + 1));
    }

    #[test]
    fn tab_selects_whole_characters() {
        let text = "| 一 | 二 |\n|---|---|\n";
        let out = table_next_cell(text, 2..2, false).unwrap();
        assert_eq!(out.selection, 6..7);
    }

    #[test]
    fn column_alignment_rewrites_the_delimiter_cell() {
        let text = "| a | b |\n| --- | --- |\n| c | d |\n";
        let caret = text.find('c').unwrap();
        let out = align_column(text, caret..caret, ColumnAlign::Center).unwrap();
        assert_eq!(out.text, "| a | b |\n| :---: | --- |\n| c | d |\n");
        // The caret moves with the longer delimiter cell.
        assert_eq!(out.selection, caret + 2..caret + 2);
        // The second column, from its own cell.
        let caret = text.find('d').unwrap();
        let out = align_column(text, caret..caret, ColumnAlign::Right).unwrap();
        assert_eq!(out.text, "| a | b |\n| --- | ---: |\n| c | d |\n");
        // Outside a table there is nothing to align.
        assert!(align_column("para", 0..0, ColumnAlign::Left).is_none());
    }

    #[test]
    fn table_edit_inserts_a_row_under_the_caret() {
        let text = "intro\n\n| a | b |\n| --- | --- |\n| c | d |\n";
        let caret = text.find('c').unwrap();
        let out = table_edit(text, caret..caret, TableEdit::RowBelow).expect("in a table");
        assert_eq!(
            out.text,
            "intro\n\n| a | b |\n| --- | --- |\n| c | d |\n|  |  |\n"
        );
        assert_eq!(out.selection, 42..42);
    }

    #[test]
    fn table_edit_row_below_the_header_inserts_under_the_delimiter() {
        let text = "| a | b |\n| --- | --- |\n| c | d |\n";
        let out = table_edit(text, 2..2, TableEdit::RowBelow).expect("in a table");
        assert_eq!(out.text, "| a | b |\n| --- | --- |\n|  |  |\n| c | d |\n");
        assert_eq!(out.selection, 25..25);
        let tables = table_model::tables(&out.text);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].body.len(), 2);
        let header: Vec<&str> = tables[0]
            .header
            .cells
            .iter()
            .map(|cell| &out.text[cell.content.clone()])
            .collect();
        assert_eq!(header, ["a", "b"]);
    }

    #[test]
    fn table_edit_deletes_a_body_row_only() {
        let text = "| a | b |\n| --- | --- |\n| c | d |\n";
        let caret = text.find('c').unwrap();
        let out = table_edit(text, caret..caret, TableEdit::DeleteRow).expect("in a table");
        assert_eq!(out.text, "| a | b |\n| --- | --- |\n");
        assert_eq!(out.selection, 24..24);
        // The header and its delimiter are the table's shape.
        assert!(table_edit(text, 2..2, TableEdit::DeleteRow).is_none());
        assert!(table_edit(text, 12..12, TableEdit::DeleteRow).is_none());
    }

    #[test]
    fn table_edit_inserts_a_column_after_the_caret_cell() {
        let text = "| a | b |\n| --- | --- |\n| c | d |\n";
        let caret = text.find('c').unwrap();
        let out = table_edit(text, caret..caret, TableEdit::ColumnAfter).expect("in a table");
        assert_eq!(out.text, "| a |  | b |\n| --- |---| --- |\n| c |  | d |\n");
        assert_eq!(out.selection, 33..33);
    }

    #[test]
    fn table_edit_deletes_the_caret_column() {
        let text = "| a | b |\n| --- | --- |\n| c | d |\n";
        let caret = text.find('c').unwrap();
        let out = table_edit(text, caret..caret, TableEdit::DeleteColumn).expect("in a table");
        assert_eq!(out.text, "| b |\n| --- |\n| d |\n");
        assert_eq!(out.selection, 14..14);
        // One column is not a table.
        assert!(table_edit("| a |\n| --- |\n", 2..2, TableEdit::DeleteColumn).is_none());
    }

    #[test]
    fn table_edit_needs_a_table() {
        assert!(table_edit("hello", 0..0, TableEdit::RowBelow).is_none());
        // Rows without a delimiter row are not a table.
        assert!(table_edit("| a | b |\n| c | d |\n", 2..2, TableEdit::RowBelow).is_none());
    }

    #[test]
    fn table_commands_need_a_structurally_valid_table() {
        // The header and its delimiter row declare different column counts.
        let ragged = "| a | b | c |\n| --- | --- |\n| d | e | f |\n";
        // A table inside a fenced code block is code, not a table.
        let fenced = "```\n| a | b |\n| --- | --- |\n| c | d |\n```\n";
        // A delimiter row cell must be made of dashes.
        let bad_delimiter = "| a | b |\n| --- | --x |\n| c | d |\n";
        for (text, caret) in [
            (ragged, 2),
            (fenced, fenced.find("| c").unwrap()),
            (bad_delimiter, bad_delimiter.find("| c").unwrap()),
        ] {
            assert!(!in_table(text, caret..caret), "{text:?}");
            assert!(
                table_edit(text, caret..caret, TableEdit::RowBelow).is_none(),
                "{text:?}"
            );
            assert!(
                align_column(text, caret..caret, ColumnAlign::Left).is_none(),
                "{text:?}"
            );
            assert!(
                table_next_cell(text, caret..caret, false).is_none(),
                "{text:?}"
            );
        }

        // A well-formed table is still a table.
        let text = "| a | b |\n| --- | --- |\n| c | d |\n";
        let caret = text.find("| c").unwrap();
        assert!(in_table(text, caret..caret));
        assert!(table_edit(text, caret..caret, TableEdit::RowBelow).is_some());
        assert!(align_column(text, caret..caret, ColumnAlign::Left).is_some());
        assert!(table_next_cell(text, caret..caret, false).is_some());
    }

    #[test]
    fn insert_block_sits_on_its_own_lines() {
        let out = insert_block("x", 0..0, "---", 3);
        assert_eq!(out.text, "---\nx");
        assert_eq!(out.selection, 3..3);
        // Between two paragraphs the block gets a line on each side.
        let out = insert_block("a\nb", 2..2, "$$", 2);
        assert_eq!(out.text, "a\n$$\nb");
        assert_eq!(out.selection, 4..4);
    }

    #[test]
    fn shift_heading_raises_and_lowers_the_level() {
        assert_eq!(shift_heading("x", 0..0, 1).text, "# x");
        assert_eq!(shift_heading("# x", 0..0, 1).text, "## x");
        // Six is the last level, and one below the first is a paragraph.
        assert_eq!(shift_heading("###### x", 0..0, 1).text, "###### x");
        assert_eq!(shift_heading("# x", 0..0, -1).text, "x");
        assert_eq!(shift_heading("x", 0..0, -1).text, "x");
    }

    #[test]
    fn heading_commands_rewrite_a_setext_heading() {
        let text = "Title\n=====";
        // The caret on the title or on the underline finds the same heading.
        for caret in [0..0, 7..7] {
            assert_eq!(set_heading(text, caret.clone(), Some(2)).text, "## Title");
            assert_eq!(set_heading(text, caret.clone(), Some(1)).text, "# Title");
            assert_eq!(set_heading(text, caret.clone(), None).text, "Title");
            assert_eq!(shift_heading(text, caret.clone(), 1).text, "## Title");
            assert_eq!(shift_heading(text, caret.clone(), -1).text, "Title");
        }
        // A `-` underline is level 2, and the lines around stay.
        let text = "a\nTitle\n-----\nb";
        let out = shift_heading(text, 2..2, 1);
        assert_eq!(out.text, "a\n### Title\nb");
        assert_eq!(out.selection, 2..11);
        // A list item above `---` is not a setext title.
        assert_eq!(shift_heading("- item\n---", 0..0, 1).text, "# - item\n---");
    }

    #[test]
    fn move_lines_swaps_with_the_neighbour_and_keeps_them_selected() {
        let out = move_lines("a\nb\nc", 2..3, true).expect("b can move up");
        assert_eq!(out.text, "b\na\nc");
        assert_eq!(out.selection, 0..1);
        let out = move_lines("a\nb\nc", 0..1, false).expect("a can move down");
        assert_eq!(out.text, "b\na\nc");
        assert_eq!(out.selection, 2..3);
        // The last line has no trailing newline.
        let out = move_lines("a\nb", 0..1, false).expect("a can move down");
        assert_eq!(out.text, "b\na");
        assert!(move_lines("a\nb", 0..1, true).is_none());
        assert!(move_lines("a\nb", 2..3, false).is_none());
        // Moving down a selection ending in an empty line keeps that blank line.
        let out = move_lines("a\n\nb", 0..3, false).expect("block can move down");
        assert_eq!(out.text, "b\na\n");
    }

    #[test]
    fn delete_lines_removes_the_break_too() {
        let out = delete_lines("a\nb\nc", 2..3);
        assert_eq!(out.text, "a\nc");
        assert_eq!(out.selection, 2..2);
        // The last line has no break of its own to remove.
        let out = delete_lines("a\nb", 2..3);
        assert_eq!(out.text, "a\n");
        assert_eq!(out.selection, 2..2);
    }

    #[test]
    fn toggle_task_flips_the_marker() {
        assert_eq!(toggle_task("- [ ] buy milk", 6..6).text, "- [x] buy milk");
        assert_eq!(toggle_task("- [x] done", 6..6).text, "- [ ] done");
        // A line without a marker is left alone.
        assert_eq!(toggle_task("plain", 0..0).text, "plain");
        // Brackets in the text are not the marker.
        assert_eq!(
            toggle_task("- [x] fix [ ] handling", 0..0).text,
            "- [ ] fix [ ] handling"
        );
        assert_eq!(toggle_task("pick [ ] one", 0..0).text, "pick [ ] one");
        // Nested and quoted task items flip too.
        assert_eq!(toggle_task("  - [ ] nested", 0..0).text, "  - [x] nested");
        assert_eq!(toggle_task("> - [x] quoted", 0..0).text, "> - [ ] quoted");
        // A bare checkbox without a bullet is text.
        assert_eq!(toggle_task("[ ] box", 0..0).text, "[ ] box");
    }

    #[test]
    fn enter_continues_lists_and_advances_ordered_markers() {
        assert_eq!(
            continue_block("- one", 5..5),
            Some(Outcome {
                text: "- one\n- ".into(),
                selection: 8..8,
            })
        );
        assert_eq!(
            continue_block("1. one", 6..6),
            Some(Outcome {
                text: "1. one\n2. ".into(),
                selection: 10..10,
            })
        );
        // The delimiter and zero padding survive the increment.
        assert_eq!(
            continue_block("09) x", 5..5),
            Some(Outcome {
                text: "09) x\n10) ".into(),
                selection: 10..10,
            })
        );
        // Indentation is kept, and a split mid-line leaves the tail on the
        // newly started item.
        assert_eq!(
            continue_block("  * two", 7..7),
            Some(Outcome {
                text: "  * two\n  * ".into(),
                selection: 12..12,
            })
        );
        assert_eq!(
            continue_block("- hello", 4..4),
            Some(Outcome {
                text: "- he\n- llo".into(),
                selection: 7..7,
            })
        );
        // More than four spaces of padding still reach the content.
        assert_eq!(
            continue_block("-   spaced", 10..10).map(|out| out.text),
            Some("-   spaced\n- ".into())
        );
    }

    #[test]
    fn enter_restarts_task_boxes_unchecked() {
        assert_eq!(
            continue_block("- [x] done", 10..10),
            Some(Outcome {
                text: "- [x] done\n- [ ] ".into(),
                selection: 17..17,
            })
        );
        assert_eq!(
            continue_block("1. [X] task", 11..11),
            Some(Outcome {
                text: "1. [X] task\n2. [ ] ".into(),
                selection: 19..19,
            })
        );
        // A bare checkbox is an empty task item, so Enter exits the list.
        assert_eq!(
            continue_block("- [ ]", 5..5),
            Some(Outcome {
                text: String::new(),
                selection: 0..0,
            })
        );
    }

    #[test]
    fn enter_on_an_empty_item_leaves_the_list() {
        for line in [
            "- ", "-", "-   ", "1. ", "* [ ] ", "  + ", "> ", "> > ", "> - ",
        ] {
            let caret = line.chars().count();
            let out = continue_block(line, caret..caret).expect(line);
            assert_eq!(out.text, "", "{line:?}");
            assert_eq!(out.selection, 0..0, "{line:?}");
        }
        // Only the caret's line is cleared; the lines around it stay.
        // A heading is not paragraph text, so the empty item can still exit.
        let text = "# intro\n- \nend";
        let out = continue_block(text, 10..10).unwrap();
        assert_eq!(out.text, "# intro\n\nend");
        assert_eq!(out.selection, 8..8);
        // Trailing spaces after the prefix are an empty item too.
        assert_eq!(
            continue_block("-   ", 4..4).map(|out| out.text),
            Some(String::new())
        );
    }

    #[test]
    fn enter_continues_blockquotes_and_lists_inside_them() {
        assert_eq!(
            continue_block("> quote", 7..7),
            Some(Outcome {
                text: "> quote\n> ".into(),
                selection: 10..10,
            })
        );
        assert_eq!(
            continue_block("> > deep", 8..8),
            Some(Outcome {
                text: "> > deep\n> > ".into(),
                selection: 13..13,
            })
        );
        assert_eq!(
            continue_block("> - item", 8..8),
            Some(Outcome {
                text: "> - item\n> - ".into(),
                selection: 13..13,
            })
        );
        // A list inside a quote keeps advancing and restarts its task box.
        assert_eq!(
            continue_block("> 2. [x] task", 13..13).map(|out| (out.text, out.selection)),
            Some(("> 2. [x] task\n> 3. [ ] ".into(), 23..23))
        );
    }

    #[test]
    fn enter_leaves_non_items_fences_and_selections_alone() {
        for (text, caret) in [
            ("hello", 5),
            ("1.5 is a number", 15),
            ("1.a", 3),
            ("1234567890. x", 13),
            ("---", 3),
            ("* * *", 5),
            ("- one", 0),
            ("- one", 1),
            ("```\n- one", 9),
            ("~~~\n- one", 9),
            ("```\n- one\n```\nplain", 19),
        ] {
            assert_eq!(continue_block(text, caret..caret), None, "{text:?}@{caret}");
        }
        // A non-empty selection is replaced by the editor's own Enter.
        assert_eq!(continue_block("- one", 2..4), None);
        // After the fence closed, a real list is continued again.
        let text = "```\n- one\n```\n- two";
        let caret = text.chars().count();
        assert_eq!(
            continue_block(text, caret..caret).map(|out| out.text),
            Some("```\n- one\n```\n- two\n- ".into())
        );
        // A shorter backtick run inside a longer fence is content.
        let text = "````\n```\n- one";
        let caret = text.chars().count();
        assert_eq!(continue_block(text, caret..caret), None);
    }

    #[test]
    fn enter_keeps_crlf_line_endings() {
        let out = continue_block("- one\r\nnext", 5..5).unwrap();
        assert_eq!(out.text, "- one\r\n- \r\nnext");
        assert_eq!(out.selection, 9..9);
    }

    fn enter_at_end(text: &str) -> Option<Outcome> {
        let caret = text.chars().count();
        continue_block(text, caret..caret)
    }

    #[test]
    fn enter_rejects_indented_code_blocks_but_keeps_nested_lists() {
        for text in [
            "    - x",
            "\t- x",
            "    > q",
            ">     code",
            "text\n    - x",
            "text\n\t- x",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        let text = "- a\n  - b\n    - c";
        let out = enter_at_end(text).unwrap();
        assert_eq!(out.text, "- a\n  - b\n    - c\n    - ");
        assert_eq!(
            out.selection,
            out.text.chars().count()..out.text.chars().count()
        );
        let out = enter_at_end("- a\n    - b").unwrap();
        assert_eq!(out.text, "- a\n    - b\n    - ");
        let out = enter_at_end("> - a\n>     - b").unwrap();
        assert_eq!(out.text, "> - a\n>     - b\n>     - ");
    }

    #[test]
    fn enter_task_boxes_follow_the_renderer_whitespace() {
        let out = enter_at_end("- [ ]\ttab").unwrap();
        assert_eq!(out.text, "- [ ]\ttab\n- [ ] ");
        assert_eq!(out.selection, 16..16);
        // Only one whitespace separator belongs to the checkbox.
        let out = enter_at_end("- [ ]  two").unwrap();
        assert_eq!(out.text, "- [ ]  two\n- [ ] ");
        assert_eq!(out.selection, 17..17);
        for line in ["- [ ]\t", "- [ ]", "- [x]", "- [X]", "1. [ ]\t", "* [x]"] {
            let caret = line.chars().count();
            let out = continue_block(line, caret..caret).expect(line);
            assert_eq!(out.text, "", "{line:?}");
            assert_eq!(out.selection, 0..0, "{line:?}");
        }
        // No whitespace after the box: ordinary list text.
        assert_eq!(
            enter_at_end("- [x]done").map(|out| out.text),
            Some("- [x]done\n- ".into())
        );
    }

    #[test]
    fn enter_does_not_overflow_ordered_markers() {
        for text in ["999999999. x", "999999999) x"] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        assert_eq!(
            enter_at_end("999999998. x").map(|out| out.text),
            Some("999999998. x\n999999999. ".into())
        );
        assert_eq!(
            enter_at_end("099999999. x").map(|out| out.text),
            Some("099999999. x\n100000000. ".into())
        );
    }

    #[test]
    fn enter_does_not_interrupt_paragraphs() {
        for text in [
            "text\n2. x",
            "text\n- ",
            "text\n1. ",
            "text\n2) x",
            "text\n- [ ] ",
            "text\n- [ ]\t",
            "> text\n> 2. x",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        assert_eq!(
            enter_at_end("text\n1. x").map(|out| out.text),
            Some("text\n1. x\n2. ".into())
        );
        assert_eq!(
            enter_at_end("text\n- x").map(|out| out.text),
            Some("text\n- x\n- ".into())
        );
        assert_eq!(
            enter_at_end("text\n- [ ] x").map(|out| out.text),
            Some("text\n- [ ] x\n- [ ] ".into())
        );
        assert_eq!(
            enter_at_end("text\n\n2. x").map(|out| out.text),
            Some("text\n\n2. x\n3. ".into())
        );
        assert_eq!(
            enter_at_end("# heading\n2. x").map(|out| out.text),
            Some("# heading\n2. x\n3. ".into())
        );
        assert_eq!(
            enter_at_end("> quote\n2. x").map(|out| out.text),
            Some("> quote\n2. x\n3. ".into())
        );
        assert_eq!(
            enter_at_end("- one\n2. x").map(|out| out.text),
            Some("- one\n2. x\n3. ".into())
        );
        assert_eq!(
            enter_at_end("> text\n> 1. x").map(|out| out.text),
            Some("> text\n> 1. x\n> 2. ".into())
        );
        assert_eq!(
            enter_at_end("text\n\n- ").map(|out| out.text),
            Some("text\n\n".into())
        );
        assert_eq!(
            enter_at_end("- one\n- ").map(|out| out.text),
            Some("- one\n".into())
        );
    }

    #[test]
    fn enter_respects_fences_inside_quotes_and_lists() {
        let quoted = "> ```\n> - not a list\n> ```\n> - yes";
        let caret = "> ```\n> - not a list".chars().count();
        assert_eq!(continue_block(quoted, caret..caret), None);
        let out = enter_at_end(quoted).unwrap();
        assert_eq!(out.text, "> ```\n> - not a list\n> ```\n> - yes\n> - ");
        for text in [
            "> ````\n> ```\n> - x",
            "> ~~~\n> - x",
            "> ```js\n> - x",
            "> ~~~\n> - x\n> ```",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        assert_eq!(enter_at_end("```\n> ```\n- one"), None);
        // A fence in a quote does not leak into top-level content.
        assert_eq!(
            enter_at_end("> ```\n> code\n\n- x").map(|out| out.text),
            Some("> ```\n> code\n\n- x\n- ".into())
        );
        for text in ["> - ```\n> - code\n> ```", "- ```\n- code\n```"] {
            let caret = text.rfind('\n').unwrap();
            assert_eq!(continue_block(text, caret..caret), None, "{text:?}");
        }
        let text = "- ```\n  code\n  - not a list\n  ```\n- next";
        let middle = text.find("  - not a list").unwrap();
        assert_eq!(continue_block(text, middle..middle), None);
        let out = enter_at_end(text).unwrap();
        assert_eq!(out.text, "- ```\n  code\n  - not a list\n  ```\n- next\n- ");
    }

    #[test]
    fn enter_continues_lists_after_multiline_items_and_table_rows() {
        let text = "1. item\n   more\n2. item";
        let out = enter_at_end(text).unwrap();
        assert_eq!(out.text, "1. item\n   more\n2. item\n3. ");
        assert_eq!(
            out.selection,
            out.text.chars().count()..out.text.chars().count()
        );
        assert_eq!(
            enter_at_end("1. item\n   more\n   still\n2. item").map(|out| out.text),
            Some("1. item\n   more\n   still\n2. item\n3. ".into())
        );
        assert_eq!(
            enter_at_end("> 1. item\n>    more\n> 2. item").map(|out| out.text),
            Some("> 1. item\n>    more\n> 2. item\n> 3. ".into())
        );
        // Unindented text after a list is a paragraph again.
        assert_eq!(enter_at_end("1. item\n\nmore\n2. item"), None);
        assert_eq!(enter_at_end("text\n   more\n2. item"), None);

        let table = "| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item";
        let out = enter_at_end(table).unwrap();
        assert_eq!(
            out.text,
            "| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item\n3. "
        );
        assert_eq!(
            enter_at_end("> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> 2. item")
                .map(|out| out.text),
            Some("> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> 2. item\n> 3. ".into())
        );
        // Pipe text that is not a table is still a paragraph.
        assert_eq!(enter_at_end("text | more\n2. item"), None);
        assert_eq!(enter_at_end("| not | a table |\n2. item"), None);
    }

    #[test]
    fn enter_ignores_malformed_and_non_table_headers() {
        assert_eq!(
            enter_at_end("text | more\n| --- |\n| 1 | 2 |\n2. item"),
            None
        );
        for text in [
            "# Heading | x\n| - | - |\n| 1 | 2 |\n2. item",
            "<!-- c | x -->\n| - | - |\n| 1 | 2 |\n2. item",
            "<div>|x\n| - | - |\n| 1 | 2 |\n2. item",
            "```|x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "- a | b\n| --- | --- |\n| 1 | 2 |\n2. item",
            "1. a | b\n| --- | --- |\n| 1 | 2 |\n2. item",
            "    text | x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "> # H | x\n> | - | - |\n> | 1 | 2 |\n> 2. item",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        for text in [
            "   text | x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "a \\| b | c\n| --- | --- |\n| 1 | 2 |\n2. item",
            "| | |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "|| a |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "a | b ||\n| --- | --- | --- |\n| 1 | 2 | 3 |\n2. item",
        ] {
            assert_eq!(
                enter_at_end(text).map(|out| out.text),
                Some(format!("{text}\n3. ")),
                "{text:?}"
            );
        }
    }

    #[test]
    fn enter_rejects_html_block_headers_but_accepts_inline_html() {
        for header in [
            "<div> | x",
            "<DIV> | x",
            "<div class=\"a\"> | x",
            "<div | x",
            "<p>a | b",
            "</div> | x",
            "<script> | x",
            "<style> | x",
            "<pre> | x",
            "<textarea> | x",
            "<script src=\"a.js\"> | x",
            "<!-- c | x -->",
            "<?php | x",
            "<!DOCTYPE html> | x",
            "<![CDATA[ | x",
            "<details> | x",
            "</pre>",
        ] {
            let columns = if header == "</pre>" { 1 } else { 2 };
            let delimiter = format!("| {} |", vec!["---"; columns].join(" | "));
            let text = format!("{header}\n{delimiter}\n| 1 | 2 |\n2. item");
            assert_eq!(enter_at_end(&text), None, "{header:?}");
        }
        // A declaration swallows lines until its `>`, so the line after it is
        // not a header either.
        assert_eq!(
            enter_at_end("<!DOCTYPE\nhtml> | x\n| --- | --- |\n| 1 | 2 |\n2. item"),
            None
        );
        for header in [
            "<b>a</b> | b",
            "<span> | x",
            "<custom> | x",
            "</span> | x",
            "<b> | x",
            "<br> | x",
            "<img src=\"x.png\"> | x",
            "<span>a | b",
            "<x> | y",
            "<x/> | y",
            "<a href=\"x\">link</a> | y",
            "<custom-tag> | x",
            "<sPaN> | x",
            "<svg> | x",
            "<x a=\"b\" /> | y",
            "</pre> | x",
        ] {
            let text = format!("{header}\n| --- | --- |\n| 1 | 2 |\n2. item");
            assert_eq!(
                enter_at_end(&text).map(|out| out.text),
                Some(format!("{text}\n3. ")),
                "{header:?}"
            );
        }
    }

    #[test]
    fn enter_checks_delimiter_cells_and_indentation() {
        for text in [
            "| | |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "|| a |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "a \\| b | c\n| --- | --- |\n| 1 | 2 |\n2. item",
            "a | b\n|:--- | ---:|\n| 1 | 2 |\n2. item",
            "   a | b\n   | --- | --- |\n| 1 | 2 |\n2. item",
        ] {
            assert_eq!(
                enter_at_end(text).map(|out| out.text),
                Some(format!("{text}\n3. ")),
                "{text:?}"
            );
        }
        for text in [
            "| a | b |\n|---|\n| 1 | 2 |\n2. item",
            "a | b\n| --- | --- | --- |\n| 1 | 2 |\n2. item",
            "a | b\n| -- | nope |\n| 1 | 2 |\n2. item",
            "a | b\n    | --- | --- |\n| 1 | 2 |\n2. item",
            "| a | b\n| --- |\n| 1 | 2 |\n2. item",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
    }

    #[test]
    fn enter_checks_table_headers_against_paragraphs_and_quotes() {
        for text in [
            "text\n<b>a</b> | b\n| --- | --- |\n| 1 | 2 |\n2. item",
            "text\n<span> | x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "text\na | b\n| --- | --- |\n| 1 | 2 |\n2. item",
            "text\n- x\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "text\n- x\n| <span> | x\n| --- | --- |\n| 1 | 2 |\n2. item",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        for text in [
            "text\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "text\nmore\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "text\n| <span> | x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "text\n\n<span> | x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "# heading\n<span> | x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "```\ncode\n```\n<span> | x\n| --- | --- |\n| 1 | 2 |\n2. item",
            "para\n<b>a</b> | b\n| --- | --- |\n| 1 | 2 |\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            // The quote's light rows are paragraph text, not a table; the
            // unquoted `2. item` is still a top-level list item.
            "> quote\n> <span> | x\n> | --- | --- |\n> | 1 | 2 |\n2. item",
        ] {
            assert_eq!(
                enter_at_end(text).map(|out| out.text),
                Some(format!("{text}\n3. ")),
                "{text:?}"
            );
        }
        // A heavy row interrupts a paragraph inside a blockquote, and the
        // continued list item keeps the quote prefix.
        let text = "> quote\n> | <span> | x\n> | --- | --- |\n> | 1 | 2 |\n> 2. item";
        assert_eq!(
            enter_at_end(text).map(|out| out.text),
            Some(format!("{text}\n> 3. "))
        );
    }

    #[test]
    fn tables_in_list_items_need_an_indented_delimiter() {
        for header in ["- <b>a</b> | b", "- <span> | x", "- <custom> | x"] {
            let doc = format!("{header}\n  | --- | --- |\n  | 1 | 2 |");
            let rows = lines(&doc);
            assert!(table_row_at(&doc, &rows, 1, 0), "{header}");
            assert!(table_row_at(&doc, &rows, 2, 0), "{header}");
        }
        // The delimiter must sit inside the item's content indentation.
        for doc in [
            "- <span> | x\n| --- | --- |\n| 1 | 2 |",
            "- <span> | x\n | --- | --- |\n | 1 | 2 |",
            "- <span> | x\n      | --- | --- |\n      | 1 | 2 |",
            "- <div> | x\n  | --- | --- |\n  | 1 | 2 |",
        ] {
            let rows = lines(doc);
            assert!(!table_row_at(doc, &rows, 1, 0), "{doc:?}");
        }
        // Five columns still belong to the two-space-wide item.
        let doc = "- <b>a</b> | b\n     | --- | --- |\n     | 1 | 2 |";
        let rows = lines(doc);
        assert!(table_row_at(doc, &rows, 1, 0));
    }

    #[test]
    fn enter_tracks_html_blocks_in_quotes_lists_and_until_blank() {
        // HTML blocks inside a blockquote hide the table too.
        for text in [
            "> <script>\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> 2. item",
            "> <div>\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> 2. item",
            "> <script>\n> x\n> </SCRIPT>\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> 2. item",
            "> quote\n> <div>\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> 2. item",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        // Once the quote's HTML block closes, its table is real again.
        let text =
            "> <script>\n> x\n> </script>\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n> 2. item";
        assert_eq!(
            enter_at_end(text).map(|out| out.text),
            Some(format!("{text}\n> 3. "))
        );

        // Types 6 and 7 end at the next blank line, not at a closing tag.
        for text in [
            "<div>\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "<span>\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "<div>\npara\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "<div>\n2. item",
        ] {
            assert_eq!(enter_at_end(text), None, "{text:?}");
        }
        for text in [
            "<div>\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "<span>\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
        ] {
            assert_eq!(
                enter_at_end(text).map(|out| out.text),
                Some(format!("{text}\n3. ")),
                "{text:?}"
            );
        }

        // A list item whose content is an HTML block leaves no open
        // paragraph, so the column-0 table below it is real.
        for text in [
            "- <div>\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "- <span>\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
            "- <script>\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item",
        ] {
            assert_eq!(
                enter_at_end(text).map(|out| out.text),
                Some(format!("{text}\n3. ")),
                "{text:?}"
            );
        }
        // Pulldown has no table here (the `<div>` block swallows the rows),
        // but `2. item` still starts a top-level list after the first list
        // ends, so Enter continues it.
        let text = "- item\n  <div>\n  | a | b |\n  | --- | --- |\n  | 1 | 2 |\n2. item";
        assert_eq!(
            enter_at_end(text).map(|out| out.text),
            Some(format!("{text}\n3. "))
        );

        // pulldown-cmark closes a type-1 block only with the lowercase end
        // tag; `</SCRIPT>` leaves it open (the CommonMark text says
        // case-insensitive, so this follows the parser).
        assert_eq!(
            enter_at_end("<script>\nx\n</SCRIPT>\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item"),
            None
        );
        let text = "<script>\nx\n</script>\n| a | b |\n| --- | --- |\n| 1 | 2 |\n2. item";
        assert_eq!(
            enter_at_end(text).map(|out| out.text),
            Some(format!("{text}\n3. "))
        );
    }

    #[test]
    fn deleting_the_first_column_of_a_list_item_table_keeps_the_marker() {
        let text = "- a | b\n  | --- | --- |\n  | 1 | 2 |\n";
        let at = char_of(text, text.find('a').unwrap());
        let out = table_edit(text, at..at, TableEdit::DeleteColumn).expect("table edit");
        assert!(out.text.starts_with("- "), "{:?}", out.text);
        let blocks = table_model::tables(&out.text);
        assert_eq!(blocks.len(), 1, "after delete: {:?}", out.text);
        let block = &blocks[0];
        assert_eq!(&out.text[block.header.cells[0].content.clone()], "b");
        assert_eq!(&out.text[block.delimiter.cells[0].content.clone()], "---");
        assert_eq!(&out.text[block.body[0].cells[0].content.clone()], "2");
    }

    #[test]
    fn cells_preserve_interior_empty_cells() {
        assert_eq!(cells("| a | | b |").len(), 3);
        assert_eq!(cells("|a||b|"), vec![1..2, 3..3, 4..5]);
        assert_eq!(cells("||"), vec![1..1]);
        assert_eq!(cells("a | | b"), vec![0..2, 3..4, 5..7]);
        assert_eq!(cells("  | a | b |  "), vec![3..6, 7..10]);

        let table = "| a | b | c |\n| --- | --- | --- |\n| x || z |";
        // Put the caret on 'x' (byte 38, char 38) and Tab into the empty middle cell.
        let x = table.find('x').unwrap();
        let next = table_next_cell(table, x..x, false).expect("tab to middle cell");
        let mid_pipe = table.rfind("||").unwrap() + 1;
        assert_eq!(next.selection, mid_pipe..mid_pipe);
        assert_eq!(next.text, table);
    }
}
