//! Semantic spans → the egui text job the editor draws.
//!
//! Every byte of the text ends up in exactly one section, so the cursor
//! positions egui computes on the galley line up with the source string.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::text::{LayoutJob, LayoutSection, TextFormat};
use eframe::egui::{Align, Color32, FontFamily, FontId, Galley, Rect, Stroke, Vec2};
use sodamd_theme::Tokens;

use super::markdown::{CodeToken, Span, Style};
use crate::fonts::BOLD;
use crate::style;

/// Lays `text` out with `spans` applied, wrapping at `width`. The delimiters
/// overlapping `reveal` stay visible: the line the caret is on shows its
/// Markdown source, the way Typora does.
pub fn job_revealing(
    text: &str,
    spans: &[Span],
    tokens: &Tokens,
    font_size: f32,
    width: f32,
    reveal: &Range<usize>,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;

    // The style can only change at a span edge, so cut the text at 0, every
    // span start/end and text.len(); each piece then has exactly one style.
    let mut edges = Vec::with_capacity(spans.len() * 2 + 2);
    edges.push(0);
    for span in spans {
        edges.push(span.range.start);
        edges.push(span.range.end);
    }
    edges.push(text.len());
    edges.sort_unstable();
    edges.dedup();

    // Spans are sorted and non-overlapping, so one forward cursor finds the
    // span covering the current piece; gaps fall back to body text.
    let front_end = spans
        .iter()
        .take_while(|span| span.style.front_matter)
        .last()
        .map(|span| span.range.end);
    let front_revealed = front_end.is_some_and(|end| reveal.start < end);
    let mut covering = 0;
    for pair in edges.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start == end {
            continue;
        }
        while covering < spans.len() && spans[covering].range.end <= start {
            covering += 1;
        }
        let span = spans.get(covering).filter(|span| span.range.start <= start);
        let mut style = span.map_or_else(Style::default, |span| span.style);
        // A marker on the caret's line (or inside front matter) is source to
        // be edited, not chrome.
        let revealed = span.is_some_and(|span| {
            (span.range.start < reveal.end && reveal.start < span.range.end)
                || (front_revealed && span.style.front_matter)
        });
        if revealed {
            style.revealed = true;
        }
        let piece = &text[start..end];
        let mut format = text_format(tokens, font_size, style);
        if style.list_marker && piece.starts_with(['-', '*', '+']) {
            format = bullet(format, piece, tokens);
        } else if style.task.is_some() {
            format = checkbox(format, piece, tokens);
        }
        job.append(piece, 0.0, format);
    }
    shrink_blank_rows(&mut job, text, spans, tokens, font_size, reveal);
    job
}

/// Compact line-height multiplier for a blank line holding the caret: tall
/// enough to show the caret clearly without punching down into the next line.
const CARET_BLANK_LINE_HEIGHT: f32 = 1.25;

/// A blank line is source structure, not content: its row shrinks to the
/// spacing between the blocks around it, so paragraphs read as spaced text
/// instead of rows of nothing. Blank lines inside a code block or front matter
/// are content and keep their height. A blank line holding the caret uses a
/// compact height (`font_size * 1.25`) so the caret does not look oversized or
/// press into the next line.
fn shrink_blank_rows(
    job: &mut LayoutJob,
    text: &str,
    spans: &[Span],
    tokens: &Tokens,
    font_size: f32,
    reveal: &Range<usize>,
) {
    let bytes = text.as_bytes();
    // The newline that opens an empty paragraph: the previous byte is a
    // newline too. The code block ranges are walked alongside the bytes;
    // asking every span about every byte is quadratic on a large document.
    let code: Vec<Range<usize>> = spans
        .iter()
        .filter(|span| span.style.code_block || span.style.front_matter)
        .map(|span| span.range.clone())
        .collect();
    let mut blank = Vec::new();
    let mut inside = 0;
    for (at, &byte) in bytes.iter().enumerate() {
        while inside < code.len() && code[inside].end <= at {
            inside += 1;
        }
        let in_code = code.get(inside).is_some_and(|range| range.start <= at);
        if byte == b'\n' && (at == 0 || bytes[at - 1] == b'\n') && !in_code {
            blank.push(at);
        }
    }

    // Consecutive blank lines are one gap, shared between their rows: a
    // second empty line does not stack another full gap into the page.
    let mut rows: Vec<(usize, f32)> = Vec::with_capacity(blank.len());
    let mut first = 0;
    while first < blank.len() {
        let mut last = first;
        while last + 1 < blank.len() && blank[last + 1] == blank[last] + 1 {
            last += 1;
        }
        let start = blank[first];
        let end = blank[last] + 1;
        // A run that reaches either edge of the document is not between two
        // blocks; it keeps a row the caret can be put on.
        let prev = (start > 0).then(|| {
            let line_end = start - 1;
            let line_start = text[..line_end].rfind('\n').map_or(0, |at| at + 1);
            block_at(spans, line_start..line_end)
        });
        let next = (end < bytes.len()).then(|| {
            let line_end = text[end..].find('\n').map_or(bytes.len(), |at| end + at);
            block_at(spans, end..line_end)
        });
        let gap = gap_between(prev, next, tokens);
        let each = (gap / (last - first + 1) as f32).max(tokens.control.space_xs);
        for &at in &blank[first..=last] {
            rows.push((at, each));
        }
        first = last + 1;
    }

    let mut sections = Vec::with_capacity(job.sections.len());
    let mut row = 0;
    for section in job.sections.drain(..) {
        let mut edges = vec![section.byte_range.start, section.byte_range.end];
        let from = rows.partition_point(|&(at, _)| at < section.byte_range.start);
        let to = rows.partition_point(|&(at, _)| at < section.byte_range.end);
        for &(at, _) in &rows[from..to] {
            edges.push(at);
            edges.push(at + 1);
        }
        edges.sort_unstable();
        edges.dedup();
        for pair in edges.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            if start == end {
                continue;
            }
            let mut format = section.format.clone();
            while row < rows.len() && rows[row].0 < start {
                row += 1;
            }
            if row < rows.len() && rows[row].0 == start && end == start + 1 {
                let has_caret = reveal.start == start && reveal.end == start;
                format.line_height = Some(if has_caret {
                    font_size * CARET_BLANK_LINE_HEIGHT
                } else {
                    rows[row].1
                });
                row += 1;
            }
            sections.push(LayoutSection {
                leading_space: if start == section.byte_range.start {
                    section.leading_space
                } else {
                    0.0
                },
                byte_range: start..end,
                format,
            });
        }
    }
    job.sections = sections;
}

/// The kind of block a line belongs to, as far as the blank lines around it
/// are concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Heading(u8),
    Item,
    Rule,
    Other,
}

/// The kind of block `line` is, from the spans covering it. Spans are sorted
/// and do not overlap, so one forward scan from the first overlapping span is
/// enough.
fn block_at(spans: &[Span], line: Range<usize>) -> Block {
    let mut index = spans.partition_point(|span| span.range.end <= line.start);
    let mut item = false;
    while let Some(span) = spans.get(index) {
        if span.range.start >= line.end {
            break;
        }
        if let Some(level) = span.style.heading {
            return Block::Heading(level);
        }
        if span.style.thematic_break {
            return Block::Rule;
        }
        if span.style.list_marker || span.style.task.is_some() {
            item = true;
        }
        index += 1;
    }
    if item { Block::Item } else { Block::Other }
}

/// The gap a run of blank lines leaves between the blocks before and after
/// it. Headings are set off the text above them by their rank and sit close
/// to what they introduce; rules keep generous breathing room on both sides;
/// loose list items keep less distance than paragraphs do.
fn gap_between(prev: Option<Block>, next: Option<Block>, tokens: &Tokens) -> f32 {
    let space = &tokens.control;
    match (prev, next) {
        (None, _) | (_, None) => space.space_md,
        (Some(Block::Rule), _) | (_, Some(Block::Rule)) => space.space_xl,
        (_, Some(Block::Heading(level))) => above_heading(level, tokens),
        (Some(Block::Heading(level)), _) => below_heading(level, tokens),
        (Some(Block::Item), Some(Block::Item)) => space.space_sm,
        _ => space.space_md,
    }
}

/// Air above a heading, stepping down with the headline: the big titles get
/// room to open a section, the small ones read as labels.
fn above_heading(level: u8, tokens: &Tokens) -> f32 {
    let space = &tokens.control;
    match level {
        1 => space.space_xl + space.space_sm,
        2 => space.space_xl,
        3 => space.space_lg + space.space_xs,
        4 => space.space_lg,
        5 => space.space_md + 2.0,
        _ => space.space_md,
    }
}

/// A heading belongs to the text it introduces: h1 keeps room for its subtle
/// bottom divider, h2 gets a comfortable breath, deeper headings sit tight.
fn below_heading(level: u8, tokens: &Tokens) -> f32 {
    let space = &tokens.control;
    match level {
        1 => space.space_lg,
        2 => space.space_sm + 2.0,
        3 => space.space_sm,
        _ => space.space_xs,
    }
}

/// One table's columns as laid out: where each column starts and how wide its
/// widest cell is, in text x space. The decorations draw the table's column
/// lines from this geometry instead of from the air between glyphs, so a line
/// stays put even when a column is empty or the window is narrow.
#[derive(Debug, Clone, PartialEq)]
pub struct TableColumns {
    /// Source lines of the table's first and last rows that hold cells.
    pub first_line: usize,
    pub last_line: usize,
    /// Left edge of each column: where a left-aligned cell starts.
    pub starts: Vec<f32>,
    /// Width of each column: its widest cell.
    pub widths: Vec<f32>,
}

impl TableColumns {
    /// The x of the line between `column` and the next: midway between the
    /// widest cell of each, so it has air on both sides by construction.
    pub fn separator(&self, column: usize) -> Option<f32> {
        let start = *self.starts.get(column)?;
        let width = *self.widths.get(column)?;
        let next = *self.starts.get(column + 1)?;
        Some((start + width + next) / 2.0)
    }
}

/// Pads every table cell so that a column starts at the same x on every row,
/// and reports the columns it laid out.
///
/// The widths come from `measure`, the same font the text is drawn with, and
/// the cells are the runs of [`Style::table_cell`] spans (a cell with inline
/// formatting is several spans in a row).
pub fn align_tables(
    job: &mut LayoutJob,
    spans: &[Span],
    tokens: &Tokens,
    measure: &dyn Fn(&str, &TextFormat) -> f32,
) -> Vec<TableColumns> {
    // Cells, in text order: a run of contiguous cell spans, on one line.
    let mut cells: Vec<(Range<usize>, usize, usize)> = Vec::new();
    for span in spans.iter().filter(|span| span.style.table_cell) {
        let line = job.text[..span.range.start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        match cells.last_mut() {
            Some((range, last_line, _)) if *last_line == line && range.end == span.range.start => {
                range.end = span.range.end;
            }
            Some((_, last_line, last_column)) if *last_line == line => {
                let column = *last_column + 1;
                cells.push((span.range.clone(), line, column));
            }
            _ => cells.push((span.range.clone(), line, 0)),
        }
    }
    if cells.is_empty() {
        return Vec::new();
    }

    // Where each cell starts as the text stands, and how wide it is.
    let mut starts = vec![0.0_f32; cells.len()];
    let mut widths = vec![0.0_f32; cells.len()];
    let mut x = 0.0;
    let mut next = 0;
    let mut current: Option<usize> = None;
    for section in &job.sections {
        if next < cells.len() && cells[next].0.start == section.byte_range.start {
            starts[next] = x;
            current = Some(next);
            next += 1;
        }
        let piece = &job.text[section.byte_range.clone()];
        let width = measure(piece, &section.format);
        if piece.contains('\n') {
            x = 0.0;
            current = None;
        } else {
            x += width;
            if let Some(index) = current {
                if cells[index].0.contains(&section.byte_range.start) {
                    widths[index] += width;
                } else {
                    current = None;
                }
            }
        }
    }

    // One row per table line, each holding its cells by column.
    let mut rows: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut row_lines: Vec<usize> = Vec::new();
    let mut row_of: Vec<usize> = Vec::with_capacity(cells.len());
    let mut line = usize::MAX;
    for ((_, cell_line, column), (start, width)) in cells.iter().zip(starts.iter().zip(&widths)) {
        if *cell_line != line {
            rows.push(Vec::new());
            row_lines.push(*cell_line);
            line = *cell_line;
        }
        let index = rows.len() - 1;
        row_of.push(index);
        let row = &mut rows[index];
        row.resize(*column + 1, (0.0, 0.0));
        row[*column] = (*start, *width);
    }

    // Rows of one table are consecutive lines, with the delimiter row (which
    // has no cells) between the header and the body. A gap that is not the
    // delimiter row starts another table, which gets its own columns.
    let delimiter_lines: Vec<usize> = spans
        .iter()
        .filter(|span| span.style.table_header && span.style.marker && !span.style.table_cell)
        .map(|span| job.text[..span.range.start].matches('\n').count())
        .collect();
    let mut tables: Vec<Vec<usize>> = Vec::new();
    for (index, line) in row_lines.iter().enumerate() {
        let continues = tables.last().is_some_and(|table| {
            let previous = row_lines[*table.last().expect("a table has rows")];
            *line == previous + 1
                || (*line == previous + 2 && delimiter_lines.contains(&(previous + 1)))
        });
        if continues {
            tables.last_mut().expect("checked above").push(index);
        } else {
            tables.push(vec![index]);
        }
    }

    // Pads: every row is pushed to its column's start, one column at a time,
    // so a row's later cells count the pads of its earlier ones.
    let gap = tokens.control.space_lg + tokens.control.space_xs;
    let mut pads: Vec<Vec<f32>> = rows.iter().map(|row| vec![0.0; row.len()]).collect();
    let mut geometry = Vec::with_capacity(tables.len());
    for table in &tables {
        // Column starts: a column begins where its widest row would begin, but
        // never closer than a gap to the previous column. Every column but the
        // first is pushed off its `|` so the column line has air on both sides.
        let columns = table
            .iter()
            .map(|&index| rows[index].len())
            .max()
            .unwrap_or(0);
        let mut starts = Vec::with_capacity(columns);
        let mut widths: Vec<f32> = Vec::with_capacity(columns);
        for column in 0..columns {
            let cells = || table.iter().filter_map(|&index| rows[index].get(column));
            let widest = cells().fold(0.0_f32, |width, cell| width.max(cell.1));
            let natural = cells().fold(0.0_f32, |start, cell| start.max(cell.0));
            let floor = starts
                .last()
                .zip(widths.last())
                .map_or(0.0, |(start, width)| start + width + gap);
            let pad = if column == 0 {
                0.0
            } else {
                tokens.control.space_sm
            };
            starts.push(natural.max(floor) + pad);
            widths.push(widest);
        }
        // GFM alignment markers: `:---` left, `---:` right, `:---:` center.
        let aligns = delimiter_lines
            .iter()
            .find(|line| **line == row_lines[table[0]] + 1)
            .map_or_else(Vec::new, |line| {
                column_alignments(line_text(&job.text, *line))
            });
        let mut pushed = vec![0.0_f32; table.len()];
        for column in 0..columns {
            for (position, &index) in table.iter().enumerate() {
                if let Some((start, width)) = rows[index].get(column) {
                    let pad = match aligns.get(column) {
                        Some(Align::Max) => {
                            starts[column] + widths[column] - (start + width + pushed[position])
                        }
                        Some(Align::Center) => {
                            starts[column] + widths[column] / 2.0
                                - (start + width / 2.0 + pushed[position])
                        }
                        _ => starts[column] - (start + pushed[position]),
                    };
                    pads[index][column] = pad.max(0.0);
                    pushed[position] += pads[index][column];
                }
            }
        }
        geometry.push(TableColumns {
            first_line: row_lines[table[0]],
            last_line: row_lines[*table.last().expect("a table has rows")],
            starts: starts.clone(),
            widths: widths.clone(),
        });
    }

    // Apply: a cell's first section is padded.
    let mut next = 0;
    for section in &mut job.sections {
        if next < cells.len() && cells[next].0.start == section.byte_range.start {
            section.leading_space = pads[row_of[next]][cells[next].2];
            next += 1;
        }
    }
    geometry
}

/// The alignment of each column of a table, from its delimiter row.
fn column_alignments(line: &str) -> Vec<Align> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (false, true) => Align::Max,
                _ => Align::Min,
            }
        })
        .collect()
}

/// The `line`th line of `text`, counting from 0, without its line break.
fn line_text(text: &str, line: usize) -> &str {
    text.split('\n').nth(line).unwrap_or_default()
}

/// Fades every line but the one the caret is on, for focus mode. Sections are
/// split at the line's edges, since a section can span several lines.
pub fn dim_outside(job: &mut LayoutJob, line: &Range<usize>, tokens: &Tokens) {
    let background = style::color(tokens.colors.surface);
    let dim = |format: &mut TextFormat| {
        format.color = format.color.lerp_to_gamma(background, 0.7);
    };
    let mut sections = Vec::with_capacity(job.sections.len());
    for section in job.sections.drain(..) {
        let range = section.byte_range.clone();
        if range.end <= line.start || line.end <= range.start {
            let mut dimmed = section;
            dim(&mut dimmed.format);
            sections.push(dimmed);
        } else if line.start <= range.start && range.end <= line.end {
            sections.push(section);
        } else {
            // Straddles the caret's line: before it and after it fade.
            let mut at = range.start;
            for (to, faded) in [
                (line.start.clamp(at, range.end), true),
                (line.end.clamp(at, range.end), false),
                (range.end, true),
            ] {
                if to > at {
                    let mut piece = section.clone();
                    piece.byte_range = at..to;
                    if faded {
                        dim(&mut piece.format);
                    }
                    sections.push(piece);
                }
                at = to;
            }
        }
    }
    job.sections = sections;
}

/// A bullet list's `-` is drawn as a dot by the decorations: its glyphs
/// vanish, but their advance grows to the marker's room so the item's text
/// stays where it was.
fn bullet(mut format: TextFormat, piece: &str, tokens: &Tokens) -> TextFormat {
    let glyphs = piece.chars().count() as f32;
    let room = tokens.control.space_lg + tokens.control.space_xs;
    format.font_id.size = 1.0;
    format.color = Color32::TRANSPARENT;
    // Letter spacing is added between glyphs, not after the last one.
    let gaps = (glyphs - 1.0).max(1.0);
    format.extra_letter_spacing = ((room - glyphs) / gaps).max(0.0);
    format
}

/// A task item's `- [ ]` is drawn as a checkbox by the decorations: its
/// glyphs vanish and their advance grows to the same room as a bullet's.
fn checkbox(mut format: TextFormat, piece: &str, tokens: &Tokens) -> TextFormat {
    let glyphs = piece.chars().count() as f32;
    let room = tokens.control.space_lg + tokens.control.space_xs;
    format.font_id.size = 1.0;
    format.color = Color32::TRANSPARENT;
    let gaps = (glyphs - 1.0).max(1.0);
    // At size 1 a glyph is about half a pixel wide; the rest is spacing.
    format.extra_letter_spacing = ((room - glyphs * 0.5) / gaps).max(0.0);
    format
}

/// The space an image takes in the text: its source range and the size it is
/// drawn at. A zero width leaves the hidden source at its natural width - an
/// image alone on its line is centered by the painter instead.
#[derive(Debug, Clone)]
pub struct Reserve {
    pub source: Range<usize>,
    pub size: Vec2,
}

/// Hides the source of images and gives their rows the height of the image
/// drawn in their place.
///
/// The text stays in the buffer and keeps its byte offsets; only its sections
/// shrink to nothing. An inline image also stretches its hidden source to the
/// image's width, so the text around it makes room for the picture.
pub fn image_rows(job: &mut LayoutJob, rows: &[Reserve]) {
    if rows.is_empty() {
        return;
    }
    let text = &job.text;
    let mut sections = Vec::with_capacity(job.sections.len());
    for section in job.sections.drain(..) {
        let range = section.byte_range.clone();
        let mut edges = vec![range.start, range.end];
        for row in rows {
            for at in [row.source.start, row.source.end] {
                if range.start < at && at < range.end {
                    edges.push(at);
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        for pair in edges.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let mut format = section.format.clone();
            if let Some(row) = rows
                .iter()
                .find(|row| row.source.start <= start && end <= row.source.end)
            {
                // One hidden glyph per character, the width spread over the
                // gaps between them.
                let glyphs = text
                    .get(row.source.clone())
                    .map_or(0, |slice| slice.chars().count()) as f32;
                let gaps = (glyphs - 1.0).max(1.0);
                format.font_id.size = 1.0;
                format.color = Color32::TRANSPARENT;
                format.background = Color32::TRANSPARENT;
                format.line_height = Some(row.size.y);
                format.extra_letter_spacing = ((row.size.x - glyphs) / gaps).max(0.0);
                format.italics = false;
                format.underline = Stroke::NONE;
                format.strikethrough = Stroke::NONE;
            }
            sections.push(LayoutSection {
                leading_space: if start == range.start {
                    section.leading_space
                } else {
                    0.0
                },
                byte_range: start..end,
                format,
            });
        }
    }
    job.sections = sections;
}

/// Right-aligns ordered list markers so that an item's text starts at the same
/// x whether its number is `1.` or `10.`. The padding sits in front of the
/// number instead of between its glyphs, so the numbers line up and keep their
/// natural spacing. Bullets are drawn as dots, so they already align.
pub fn align_markers(
    job: &mut LayoutJob,
    spans: &[Span],
    measure: &dyn Fn(&str, &TextFormat) -> f32,
) {
    let ordered: Vec<usize> = job
        .sections
        .iter()
        .enumerate()
        .filter(|(_, section)| {
            let piece = &job.text[section.byte_range.clone()];
            piece.starts_with(|char: char| char.is_ascii_digit())
                && spans.iter().any(|span| {
                    span.style.list_marker
                        && span.range.start == section.byte_range.start
                        && span.range.end == section.byte_range.end
                })
        })
        .map(|(index, _)| index)
        .collect();
    if ordered.is_empty() {
        return;
    }
    let widths: Vec<(usize, f32)> = ordered
        .iter()
        .map(|index| {
            let section = &job.sections[*index];
            let piece = &job.text[section.byte_range.clone()];
            (*index, measure(piece, &section.format))
        })
        .collect();
    let room = widths
        .iter()
        .map(|(_, width)| *width)
        .fold(0.0_f32, f32::max);
    for (index, width) in widths {
        job.sections[index].leading_space += (room - width).max(0.0);
    }
}

/// Hangs the soft-wrapped continuation rows of list items, task boxes and
/// block quotes: each one's left edge moves to the x where the item's first
/// content character sits, so a wrapped item reads as one indented block. The
/// first row stays where epaint put it, and a galley with nothing to move is
/// returned without copying it.
///
/// Cursors, selection and hit-testing read `rows`, `rect` and glyph positions,
/// while the painted glyphs come from each row's mesh, so both move together.
pub fn hang(mut galley: Arc<Galley>, spans: &[Span]) -> Arc<Galley> {
    if galley.elided || !spans.iter().any(|span| is_prefix(&span.style)) {
        return galley;
    }
    let text = galley.text();
    let rows = &galley.rows;
    let mut shifts: Vec<(usize, f32)> = Vec::new();
    let mut line_start = 0usize;
    let mut chars_before = 0usize;
    let mut row = 0usize;
    while row < rows.len() {
        let first = row;
        while row + 1 < rows.len() && !rows[row].ends_with_newline {
            row += 1;
        }
        let last = row;
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |at| line_start + at);
        if last > first
            && let Some(at) = prefix_end(text, spans, line_start, line_end)
        {
            // The same rule as `Galley::from_ccursor`: a character on a row
            // boundary belongs to the end of the previous row. A word pushed
            // to the next row therefore hangs from where it would have
            // started after the marker, not from x=0.
            let content = chars_before + text[line_start..at].chars().count();
            let mut before = chars_before;
            for (offset, row) in rows[first..=last].iter().enumerate() {
                let end = before + row.glyphs.len();
                if content <= end {
                    let column = content - before;
                    let x = if column < row.glyphs.len() {
                        row.glyphs[column].pos.x
                    } else {
                        row.rect.right()
                    };
                    if x > 0.0 {
                        let anchor = first + offset;
                        shifts.extend((anchor + 1..=last).map(|target| (target, x)));
                    }
                    break;
                }
                before = end;
            }
        }
        let chars: usize = rows[first..=last]
            .iter()
            .map(|row| row.glyphs.len() + usize::from(row.ends_with_newline))
            .sum();
        chars_before += chars;
        line_start = text[line_start..]
            .char_indices()
            .nth(chars)
            .map_or(text.len(), |(at, _)| line_start + at);
        row += 1;
    }
    if shifts.is_empty() {
        return galley;
    }
    let shifted = Arc::make_mut(&mut galley);
    for (index, x) in shifts {
        let row = &mut shifted.rows[index];
        // A continuation row normally starts at 0 in its own coordinates, but
        // after epaint's empty first row (an ordered marker's leading space
        // followed by a word too long for the row) it starts at -leading:
        // `line_break` subtracts the leading space from `row_start_x` twice.
        // Anchoring the row's left edge at x also puts that word back at the
        // content column instead of leaving it left of the marker.
        let dx = x - row.rect.min.x;
        for glyph in &mut row.glyphs {
            glyph.pos.x += dx;
        }
        row.rect.min.x += dx;
        row.rect.max.x += dx;
        for vertex in &mut row.visuals.mesh.vertices {
            vertex.pos.x += dx;
        }
        row.visuals.mesh_bounds.min.x += dx;
        row.visuals.mesh_bounds.max.x += dx;
    }
    shifted.rect.max.x = shifted
        .rows
        .iter()
        .fold(shifted.rect.max.x, |max, row| max.max(row.rect.max.x));
    // The only row that could reach left of zero was the quirk row above,
    // and it now hangs at x; drop its stale negative edge from the rect.
    shifted.rect.min.x = shifted
        .rows
        .iter()
        .fold(0.0, |min, row| min.min(row.rect.min.x));
    shifted.mesh_bounds = shifted.rows.iter().fold(Rect::NOTHING, |bounds, row| {
        bounds.union(row.visuals.mesh_bounds)
    });
    galley
}

/// How many times a layout whose hung rows overflow `width` may be wrapped
/// again. One retry normally fits: wrapping at `wrap - shift` leaves exactly
/// the hanging indent free, so another retry only matters when the rows that
/// overflow hang from different columns.
const HANG_RETRIES: usize = 4;

/// A retry never wraps narrower than this, egui's own `MIN_WIDTH` for a text
/// edit: below it the content column could not hold a word anyway.
const MIN_HANG_WRAP: f32 = 24.0;

/// Lays a job out, hangs its continuation rows, and keeps them inside `width`.
///
/// epaint wraps every row at the job's `max_width`, and [`hang`] then moves
/// the continuation rows of a prefixed line right by the width of its prefix:
/// a wrapped list item, task or quote ends at `width + content_x`, where the
/// widget clips it. Wrapping the job at `width - shift` instead leaves room
/// for the indent, so the hung rows end at `width` again. `layout` builds the
/// job for a given wrap width. A galley with nothing to hang, or whose hung
/// rows already fit, is returned after one layout. Otherwise the job is laid
/// out again at `width - shift`, where `shift` is the rightmost content
/// column of the rows that overflow; the retries stop as soon as the overflow
/// stops shrinking or the wrap width would fall below [`MIN_HANG_WRAP`].
pub fn hang_fitted(
    width: f32,
    spans: &[Span],
    mut layout: impl FnMut(f32) -> Arc<Galley>,
) -> Arc<Galley> {
    let raw = layout(width);
    let hung = hang(raw.clone(), spans);
    if Arc::ptr_eq(&raw, &hung) {
        return hung;
    }
    let mut best = hung;
    let mut best_over = hang_overflow(&raw, &best, width);
    let mut wrap = width;
    let mut shift = hang_shift(&raw, &best, width);
    for _ in 0..HANG_RETRIES {
        if best_over <= 0.0 || shift <= 0.0 {
            break;
        }
        let next = wrap - shift;
        if next < MIN_HANG_WRAP || next >= wrap {
            break;
        }
        let raw = layout(next);
        let candidate = hang(raw.clone(), spans);
        let over = hang_overflow(&raw, &candidate, width);
        if over >= best_over {
            // A layout that does not get any narrower would only take room
            // from the rows that do fit.
            break;
        }
        best = candidate;
        best_over = over;
        wrap = next;
        shift = hang_shift(&raw, &best, width);
    }
    best
}

/// How far the rows [`hang`] moved end past `width` (negative when they fit).
fn hang_overflow(raw: &Galley, hung: &Galley, width: f32) -> f32 {
    raw.rows
        .iter()
        .zip(&hung.rows)
        .filter(|(raw, row)| row.rect.min.x != raw.rect.min.x)
        .map(|(_, row)| row.rect.max.x - width)
        .fold(f32::NEG_INFINITY, f32::max)
}

/// The rightmost content column among the rows [`hang`] moved past `width`:
/// wrapping the job `shift` narrower leaves room for their indent.
fn hang_shift(raw: &Galley, hung: &Galley, width: f32) -> f32 {
    raw.rows
        .iter()
        .zip(&hung.rows)
        .filter(|(raw, row)| row.rect.min.x != raw.rect.min.x && row.rect.max.x > width)
        .map(|(_, row)| row.rect.min.x)
        .fold(0.0, f32::max)
}

/// Whether a span is a structural line prefix: a list marker, a task box, or
/// a block quote's `>`. Delimiters of inline constructs inside a quote also
/// carry `block_quote` and `marker`; those are content syntax, and treating
/// `**` as a prefix would hang the row from inside the first word.
fn is_prefix(style: &Style) -> bool {
    style.list_marker
        || style.task.is_some()
        || (style.block_quote
            && style.marker
            && style.heading.is_none()
            && !style.strong
            && !style.emphasis
            && !style.strikethrough
            && !style.inline_code
            && !style.link
            && !style.image
            && !style.code_block
            && !style.front_matter
            && !style.thematic_break
            && !style.table_header
            && !style.table_cell
            && !style.math
            && !style.math_display)
}

/// The byte just past the prefixes that open the source line starting at
/// `line_start`, or `None` when the line does not open with one. Spans are
/// sparse, so a gap before the next span ends the walk.
fn prefix_end(text: &str, spans: &[Span], line_start: usize, line_end: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = line_start;
    let mut prefixed = false;
    loop {
        while at < line_end && matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        }
        let index = spans.partition_point(|span| span.range.start < at);
        let Some(span) = spans.get(index) else {
            break;
        };
        if span.range.start != at
            || span.range.end > line_end
            || !text.is_char_boundary(span.range.end)
            || !is_prefix(&span.style)
        {
            break;
        }
        at = span.range.end;
        prefixed = true;
    }
    prefixed.then_some(at)
}

/// The egui format of one styled stretch.
fn text_format(tokens: &Tokens, font_size: f32, markdown: Style) -> TextFormat {
    let t = &tokens.typography;
    let c = &tokens.colors;
    // Spans are laid out at `font_size`, not at the token default, so every
    // size derived from the type scale is scaled by the same factor.
    let scale = font_size / t.body;
    let heading = markdown
        .heading
        .map(|level| heading_size(tokens, font_size, level));
    let code_size = t.code * scale;

    let mut format = TextFormat {
        font_id: FontId::new(font_size, FontFamily::Proportional),
        color: style::color(c.text),
        line_height: Some(font_size * t.line_height_body),
        ..Default::default()
    };

    // Precedence: code wins the family, background and line height over a
    // heading or strong; a heading still decides inline code's size.
    // Color: a link beats a block quote, which beats body text.
    if let Some(size) = heading {
        format.font_id = FontId::new(size, FontFamily::Name(BOLD.into()));
        format.line_height = Some(size * t.line_height_heading);
    }
    if markdown.strong || markdown.table_header {
        format.font_id.family = FontFamily::Name(BOLD.into());
    }
    if markdown.emphasis {
        // egui has no italic faces; it slants the upright font.
        format.italics = true;
    }
    if markdown.inline_code {
        let size = heading.unwrap_or(code_size);
        format.font_id = FontId::new(size, FontFamily::Monospace);
        // Rounded 4px pills are painted by decorations behind the text so they
        // stay crisp without altering layout metrics.
    }
    if markdown.code_block {
        format.font_id = FontId::new(code_size, FontFamily::Monospace);
        format.line_height = Some(code_size * t.line_height_code);
    }
    if markdown.front_matter {
        format.font_id = FontId::new(code_size, FontFamily::Monospace);
        format.line_height = Some(code_size * t.line_height_code);
        format.color = style::color(c.text_secondary);
    }
    if let Some(token) = markdown.code_token {
        format.color = code_color(c, token);
        if token == CodeToken::Comment {
            format.italics = true;
        }
    }
    if markdown.link {
        format.color = style::color(c.accent_text);
    } else if markdown.block_quote {
        format.color = style::color(c.quote_text);
    }
    if markdown.footnote {
        // A reference reads as a superscript: small and in the accent.
        format.font_id.size = (t.caption * scale).max(1.0);
        format.color = style::color(c.accent_text);
    }
    if markdown.footnote_definition {
        format.color = style::color(c.text_secondary);
    }
    if markdown.list_marker {
        format.color = style::color(c.text_muted);
    }
    if markdown.thematic_break {
        format.color = style::color(c.text_tertiary);
    }
    // A list's `-` is shown as its bullet, even when it is also a delimiter
    // of the construct around it (a quote's `> - item`).
    if markdown.marker && !markdown.list_marker {
        // A delimiter that is not content shrinks to nothing, so the page
        // reads like the rendered document while the buffer stays editable.
        // The row keeps the body height: hiding a whole line (a rule) must
        // not collapse the document. A code fence is the exception: its row
        // closes up, so the block's band hugs the code.
        //
        // On the caret's line the delimiter is shown to be edited, but it is
        // still syntax: it stays muted and loses the inline code's chip.
        format.color = style::color(c.text_tertiary);
        format.background = Color32::TRANSPARENT;
        if !markdown.revealed {
            format.font_id.size = 1.0;
            format.color = Color32::TRANSPARENT;
            if markdown.front_matter {
                format.line_height = Some(tokens.control.space_xs);
            } else if !markdown.code_block {
                format.line_height = Some(t.body * t.line_height_body);
            }
        }
    }
    // Decorations use the final color so they stay legible on links.
    if markdown.strikethrough {
        format.strikethrough = Stroke::new(1.0_f32, format.color);
    }
    format
}

/// The size of a heading of `level`, scaled from the body size like every
/// other derived size.
pub fn heading_size(tokens: &Tokens, font_size: f32, level: u8) -> f32 {
    let t = &tokens.typography;
    let size = match level {
        1 => t.h1,
        2 => t.h2,
        3 => t.h3,
        4 => t.h4,
        5 => t.h5,
        _ => t.h6,
    };
    size * font_size / t.body
}

/// The colour of a code token: the accent marks keywords and numbers, the
/// rest is graded neutral, so the editor keeps its one hue.
fn code_color(colors: &sodamd_theme::Colors, token: CodeToken) -> Color32 {
    match token {
        CodeToken::Keyword | CodeToken::Number => style::color(colors.accent_text),
        CodeToken::String | CodeToken::Function | CodeToken::Type => {
            style::color(colors.text_secondary)
        }
        CodeToken::Comment => style::color(colors.text_tertiary),
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use eframe::egui::text::CCursor;
    use eframe::egui::{Color32, Context};

    use super::*;
    use crate::editor::markdown;

    /// Shorthand for tests that are not about the caret's line.
    fn job(text: &str, spans: &[Span], tokens: &Tokens, font_size: f32, width: f32) -> LayoutJob {
        job_revealing(
            text,
            spans,
            tokens,
            font_size,
            width,
            &(text.len()..text.len()),
        )
    }

    fn tokens() -> Tokens {
        Tokens::light()
    }

    fn span(range: Range<usize>, style: Style) -> Span {
        Span { range, style }
    }

    fn sections(job: &LayoutJob) -> Vec<(String, TextFormat)> {
        job.sections
            .iter()
            .map(|section| {
                let text = job.text[section.byte_range.clone()].to_owned();
                (text, section.format.clone())
            })
            .collect()
    }

    /// The format of `text` laid out with one span covering all of it.
    fn one(text: &str, style: Style) -> TextFormat {
        let laid_out = job(text, &[span(0..text.len(), style)], &tokens(), 16.0, 300.0);
        assert_eq!(laid_out.sections.len(), 1);
        laid_out.sections[0].format.clone()
    }

    #[test]
    fn table_cells_align_across_rows() {
        let theme = tokens();
        let text = "| ab | c |\n| --- | --- |\n| d | e |\n";
        let spans = markdown::spans(text);
        let mut laid_out = job(text, &spans, &theme, 16.0, 400.0);
        align_tables(&mut laid_out, &spans, &theme, &measured);

        let xs = cell_xs(&laid_out, &spans);
        assert_eq!(xs.len(), 4, "two cells on each of two rows");
        assert_eq!(xs[0], xs[2], "column 0 starts at one x");
        assert_eq!(xs[1], xs[3], "column 1 starts at one x");
    }

    #[test]
    fn column_geometry_puts_the_line_between_the_cells() {
        let theme = tokens();
        let text = "| a | b |\n| --- | --- |\n| a long cell | c |\n";
        let spans = markdown::spans(text);
        let mut laid_out = job(text, &spans, &theme, 16.0, 400.0);
        let tables = align_tables(&mut laid_out, &spans, &theme, &measured);

        assert_eq!(tables.len(), 1, "one table");
        let table = &tables[0];
        assert_eq!(table.starts.len(), 2, "two columns");
        let line = table.separator(0).expect("a line between two columns");
        assert!(
            line > table.starts[0] + table.widths[0],
            "air after the widest cell of column 0"
        );
        assert!(line < table.starts[1], "air before column 1");
        assert_eq!(table.separator(1), None, "no line after the last column");
    }

    /// The x where each table cell starts, in text order, as drawn.
    fn cell_xs(laid_out: &LayoutJob, spans: &[Span]) -> Vec<f32> {
        // A cell starts at the first span of a run of contiguous cell spans.
        let mut cells = Vec::new();
        let mut end = 0;
        for span in spans.iter().filter(|span| span.style.table_cell) {
            if cells.is_empty() || span.range.start > end {
                cells.push(span.range.start);
            }
            end = span.range.end;
        }
        let mut xs = Vec::new();
        let mut x = 0.0;
        for section in &laid_out.sections {
            let piece = &laid_out.text[section.byte_range.clone()];
            x += section.leading_space;
            if cells.contains(&section.byte_range.start) {
                xs.push(x);
            }
            if piece.contains('\n') {
                x = 0.0;
            } else {
                x += measured(piece, &section.format);
            }
        }
        xs
    }

    #[test]
    fn each_table_aligns_on_its_own() {
        let theme = tokens();
        let text =
            "| a wide one | b |\n| --- | --- |\n| x | y |\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n";
        let spans = markdown::spans(text);
        let mut laid_out = job(text, &spans, &theme, 16.0, 600.0);
        let tables = align_tables(&mut laid_out, &spans, &theme, &measured);
        assert_eq!(tables.len(), 2, "each table has its own columns");

        let xs = cell_xs(&laid_out, &spans);
        assert_eq!(xs.len(), 8, "two cells on each of four rows");
        // The second table's column 1 follows its own short column 0 instead
        // of the first table's wide one.
        assert!(xs[5] < xs[1], "{} < {}", xs[5], xs[1]);
        assert!(xs[7] < xs[3], "{} < {}", xs[7], xs[3]);
    }

    #[test]
    fn aligned_columns_follow_their_markers() {
        let theme = tokens();
        let text = "| left | right | center |\n| --- | ---: | :---: |\n| a | b | c |\n";
        let spans = markdown::spans(text);
        let mut laid_out = job(text, &spans, &theme, 16.0, 600.0);
        align_tables(&mut laid_out, &spans, &theme, &measured);

        // Header cells first, then the body's: ` b ` and ` c `.
        let xs = cell_xs(&laid_out, &spans);
        assert_eq!(xs.len(), 6);
        // Left: the body starts where the header does. Right and center: the
        // narrower body cell moves in, which a left-aligned column never does.
        assert_eq!(xs[3], xs[0]);
        assert!(xs[4] > xs[1], "{} > {}", xs[4], xs[1]);
        assert!(xs[5] > xs[2], "{} > {}", xs[5], xs[2]);
    }

    #[test]
    fn focus_mode_fades_the_lines_off_the_caret() {
        let theme = tokens();
        let text = "first\nsecond\n";
        let spans = markdown::spans(text);
        let mut laid_out = job_revealing(text, &spans, &theme, 16.0, 400.0, &(0..6));
        dim_outside(&mut laid_out, &(0..6), &theme);

        let background = style::color(theme.colors.surface);
        let faded = style::color(theme.colors.text).lerp_to_gamma(background, 0.7);
        let colors: Vec<_> = laid_out.sections.iter().map(|s| s.format.color).collect();
        assert_eq!(colors, vec![style::color(theme.colors.text), faded]);
    }

    /// A stand-in for the fonts: every character is 8px, a hidden marker 1px.
    fn measured(text: &str, format: &TextFormat) -> f32 {
        let each = if format.font_id.size <= 1.0 { 1.0 } else { 8.0 };
        text.chars().count() as f32 * each
    }

    /// What egui draws: the glyphs plus the spacing between them.
    fn drawn(text: &str, format: &TextFormat) -> f32 {
        let glyphs = text.chars().count() as f32;
        measured(text, format) + format.extra_letter_spacing * (glyphs - 1.0).max(1.0)
    }

    #[test]
    fn ordered_markers_align_their_text() {
        let theme = tokens();
        let text = "1. a\n10. b\n";
        let spans = markdown::spans(text);
        let mut laid_out = job(text, &spans, &theme, 16.0, 400.0);
        align_markers(&mut laid_out, &spans, &measured);

        // The short marker takes the padding; the wide one needs none.
        let markers: Vec<&LayoutSection> = laid_out
            .sections
            .iter()
            .filter(|section| {
                let piece = &laid_out.text[section.byte_range.clone()];
                piece.starts_with(|char: char| char.is_ascii_digit()) && piece.ends_with(' ')
            })
            .collect();
        assert_eq!(markers.len(), 2, "one marker on each item");
        assert_eq!(markers[0].leading_space, 8.0, "32px room minus 24px");
        assert_eq!(markers[1].leading_space, 0.0);
        for marker in &markers {
            assert_eq!(marker.format.extra_letter_spacing, 0.0, "digits stay tight");
        }

        // Where each item's content starts, as drawn.
        let mut xs = Vec::new();
        let mut x = 0.0;
        for section in &laid_out.sections {
            let piece = &laid_out.text[section.byte_range.clone()];
            x += section.leading_space;
            x += drawn(piece, &section.format);
            if piece.starts_with(|char: char| char.is_ascii_digit()) && piece.ends_with(' ') {
                xs.push(x);
            }
            if piece.contains('\n') {
                x = 0.0;
            }
        }
        assert_eq!(xs[0], xs[1], "content starts at one x");
    }

    #[test]
    fn blank_rows_shrink_but_code_keeps_theirs() {
        let theme = tokens();
        let laid_out = job("first\n\nsecond", &[], &theme, 16.0, 300.0);
        // The second newline ends the blank row; the first ends the paragraph.
        let blank = laid_out
            .sections
            .iter()
            .find(|section| section.byte_range == (6..7))
            .expect("the blank row's newline");
        assert_eq!(blank.format.line_height, Some(theme.control.space_md));
        // A heading after the blank row gets more air.
        let heading = job(
            "first\n\n# head",
            &[span(
                7..13,
                Style {
                    heading: Some(1),
                    ..Style::default()
                },
            )],
            &theme,
            16.0,
            300.0,
        );
        let before = heading
            .sections
            .iter()
            .find(|section| section.byte_range == (6..7))
            .expect("the blank row before the heading");
        assert_eq!(
            before.format.line_height,
            Some(theme.control.space_xl + theme.control.space_sm)
        );
        let body = laid_out
            .sections
            .iter()
            .find(|section| section.byte_range.contains(&5))
            .expect("the paragraph's newline");
        assert_eq!(
            body.format.line_height,
            Some(theme.typography.body * theme.typography.line_height_body)
        );

        let text = "```\na\n\nb\n```";
        let code = job(
            text,
            &[span(
                0..text.len(),
                Style {
                    code_block: true,
                    ..Style::default()
                },
            )],
            &theme,
            16.0,
            300.0,
        );
        let inside = code
            .sections
            .iter()
            .find(|section| section.byte_range.contains(&6))
            .expect("the code block's blank row");
        assert_ne!(inside.format.line_height, Some(theme.control.space_md));
    }

    fn line_height_at(job: &LayoutJob, at: usize) -> f32 {
        job.sections
            .iter()
            .find(|section| section.byte_range == (at..at + 1))
            .unwrap_or_else(|| panic!("no section for byte {at}"))
            .format
            .line_height
            .expect("blank rows carry an explicit line height")
    }

    /// Offsets of the newlines that open empty paragraphs.
    fn blank_newlines(text: &str) -> Vec<usize> {
        let bytes = text.as_bytes();
        (0..bytes.len())
            .filter(|&at| bytes[at] == b'\n' && (at == 0 || bytes[at - 1] == b'\n'))
            .collect()
    }

    #[test]
    fn heading_gaps_step_with_rank_and_stay_tight_below() {
        let theme = tokens();
        let space = &theme.control;
        let above = [
            space.space_xl + space.space_sm,
            space.space_xl,
            space.space_lg + space.space_xs,
            space.space_lg,
            space.space_md + 2.0,
            space.space_md,
        ];
        let below = [
            space.space_lg,
            space.space_sm + 2.0,
            space.space_sm,
            space.space_xs,
            space.space_xs,
            space.space_xs,
        ];
        for level in 1..=6 {
            let hashes = "#".repeat(level);
            let text = format!("intro\n\n{hashes} head\n\nafter\n");
            let spans = markdown::spans(&text);
            let laid_out = job(&text, &spans, &theme, 16.0, 600.0);
            let blank = blank_newlines(&text);
            assert_eq!(blank.len(), 2, "{text:?}");
            assert_eq!(
                line_height_at(&laid_out, blank[0]),
                above[level - 1],
                "h{level} above"
            );
            assert_eq!(
                line_height_at(&laid_out, blank[1]),
                below[level - 1],
                "h{level} below"
            );
        }
    }

    #[test]
    fn blank_runs_share_one_gap_and_lists_sit_closer() {
        let theme = tokens();
        let space = &theme.control;
        let paragraph = job("one\n\ntwo\n", &[], &theme, 16.0, 600.0);
        assert_eq!(line_height_at(&paragraph, 4), space.space_md);

        // Two empty lines share the paragraph gap instead of doubling it.
        let text = "one\n\n\n\ntwo\n";
        let laid_out = job(text, &[], &theme, 16.0, 600.0);
        let blank = blank_newlines(text);
        assert_eq!(blank, [4, 5, 6]);
        let heights: Vec<f32> = blank
            .iter()
            .map(|&at| line_height_at(&laid_out, at))
            .collect();
        assert!((heights.iter().sum::<f32>() - space.space_md).abs() < 0.01);
        assert!(heights.iter().all(|&height| height >= space.space_xs));

        // Below h1 the heading gap is shared the same way.
        let text = "intro\n\n\n\n# head\n\nafter\n";
        let spans = markdown::spans(text);
        let laid_out = job(text, &spans, &theme, 16.0, 600.0);
        let blank = blank_newlines(text);
        let heights: Vec<f32> = blank[..3]
            .iter()
            .map(|&at| line_height_at(&laid_out, at))
            .collect();
        assert!((heights.iter().sum::<f32>() - (space.space_xl + space.space_sm)).abs() < 0.01);
        assert_eq!(line_height_at(&laid_out, blank[3]), space.space_lg);

        // Leading and trailing blank lines still leave a caret row.
        let leading = job("\n\ntext\n", &[], &theme, 16.0, 600.0);
        let blank = blank_newlines("\n\ntext\n");
        assert_eq!(blank, [0, 1]);
        let sum: f32 = blank.iter().map(|&at| line_height_at(&leading, at)).sum();
        assert!((sum - space.space_md).abs() < 0.01);
        let text = "text\n\n\n";
        let trailing = job(text, &[], &theme, 16.0, 600.0);
        for at in blank_newlines(text) {
            assert!(line_height_at(&trailing, at) >= space.space_xs);
        }

        // Loose list items are closer than paragraphs, while the gaps around
        // the list still open up.
        let text = "intro\n\n- one\n\n- two\n\nafter\n";
        let spans = markdown::spans(text);
        let laid_out = job(text, &spans, &theme, 16.0, 600.0);
        let blank = blank_newlines(text);
        assert_eq!(blank.len(), 3);
        assert_eq!(
            line_height_at(&laid_out, blank[0]),
            space.space_md,
            "paragraph to list"
        );
        assert_eq!(
            line_height_at(&laid_out, blank[1]),
            space.space_sm,
            "item to item"
        );
        assert_eq!(
            line_height_at(&laid_out, blank[2]),
            space.space_md,
            "list to paragraph"
        );
    }

    #[test]
    fn blank_line_with_caret_uses_compact_line_height() {
        let theme = tokens();
        let text = "intro\n\n1. item\n";
        let spans = markdown::spans(text);
        let at = blank_newlines(text)[0];
        let body_height = 16.0 * theme.typography.line_height_body;

        let without_caret = job_revealing(text, &spans, &theme, 16.0, 600.0, &(0..5));
        assert_eq!(line_height_at(&without_caret, at), theme.control.space_md);

        let with_caret = job_revealing(text, &spans, &theme, 16.0, 600.0, &(at..at));
        let compact = line_height_at(&with_caret, at);
        assert_eq!(compact, 16.0 * CARET_BLANK_LINE_HEIGHT);
        assert!(compact >= 16.0 && compact < body_height);

        let larger = job_revealing(text, &spans, &theme, 20.0, 600.0, &(at..at));
        assert_eq!(line_height_at(&larger, at), 20.0 * CARET_BLANK_LINE_HEIGHT);

        let heading_text = "intro\n\n# Heading\n";
        let heading_spans = markdown::spans(heading_text);
        let heading_at = blank_newlines(heading_text)[0];
        let heading_caret = job_revealing(
            heading_text,
            &heading_spans,
            &theme,
            16.0,
            600.0,
            &(heading_at..heading_at),
        );
        assert_eq!(
            line_height_at(&heading_caret, heading_at),
            16.0 * CARET_BLANK_LINE_HEIGHT
        );
    }

    #[test]
    fn front_matter_collapses_delimiters_when_caret_is_outside() {
        let theme = tokens();
        let text = "---\ntitle: Hello\n---\nbody\n";
        let spans = markdown::spans(text);

        let outside = job_revealing(text, &spans, &theme, 16.0, 600.0, &(21..25));
        let open_outside = outside
            .sections
            .iter()
            .find(|s| s.byte_range == (0..4))
            .expect("opening fence section");
        assert_eq!(open_outside.format.color, Color32::TRANSPARENT);
        assert_eq!(
            open_outside.format.line_height,
            Some(theme.control.space_xs)
        );

        let inside = job_revealing(text, &spans, &theme, 16.0, 600.0, &(4..16));
        let open_inside = inside
            .sections
            .iter()
            .find(|s| s.byte_range == (0..4))
            .expect("opening fence section");
        assert_ne!(open_inside.format.color, Color32::TRANSPARENT);
        assert!(open_inside.format.font_id.size > 1.0);
    }

    #[test]
    fn image_rows_hide_the_source_and_take_the_height() {
        let theme = tokens();
        let text = "![a](b.png)\n\ntext\n";
        let spans = markdown::spans(text);
        let mut job = job(text, &spans, &theme, 16.0, 600.0);
        image_rows(
            &mut job,
            &[Reserve {
                source: 0..12,
                size: Vec2::new(0.0, 120.0),
            }],
        );
        for section in job
            .sections
            .iter()
            .filter(|section| section.byte_range.start < 12)
        {
            assert_eq!(section.format.line_height, Some(120.0), "{section:?}");
            assert_eq!(section.format.color, Color32::TRANSPARENT, "{section:?}");
            assert_eq!(section.format.font_id.size, 1.0, "{section:?}");
        }
        // The next line keeps the body layout.
        let next = job
            .sections
            .iter()
            .find(|section| section.byte_range.start == 12)
            .expect("the rest of the document");
        assert_eq!(next.format.font_id.size, 16.0);
    }

    #[test]
    fn an_inline_image_stretches_its_source_to_its_width() {
        let theme = tokens();
        let text = "see ![a](b.png) here\n";
        let spans = markdown::spans(text);
        let mut job = job(text, &spans, &theme, 16.0, 600.0);
        image_rows(
            &mut job,
            &[Reserve {
                source: 4..15,
                size: Vec2::new(80.0, 40.0),
            }],
        );
        let spacing: f32 = job
            .sections
            .iter()
            .filter(|section| section.byte_range.start < 15)
            .map(|section| section.format.extra_letter_spacing)
            .sum();
        assert!(spacing > 0.0, "the source is stretched");
    }

    #[test]
    fn plain_text_is_one_section_covering_everything() {
        let theme = tokens();
        let laid_out = job("plain words", &[], &theme, 16.0, 300.0);
        assert_eq!(laid_out.text, "plain words");
        assert_eq!(laid_out.wrap.max_width, 300.0);
        let sections = sections(&laid_out);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].0, "plain words");
        assert_eq!(sections[0].1.font_id.family, FontFamily::Proportional);
        assert_eq!(sections[0].1.color, style::color(theme.colors.text));
    }

    #[test]
    fn mixed_spans_stay_contiguous_and_cover_the_text() {
        let text = "plain **bold** and `code` end";
        let spans = [
            span(
                8..12,
                Style {
                    strong: true,
                    ..Style::default()
                },
            ),
            span(
                19..25,
                Style {
                    inline_code: true,
                    ..Style::default()
                },
            ),
        ];
        let laid_out = job(text, &spans, &tokens(), 16.0, 200.0);
        assert_eq!(laid_out.text, text);
        let mut at = 0;
        for section in &laid_out.sections {
            assert_eq!(
                section.byte_range.start, at,
                "gap or overlap: {:?}",
                section.byte_range
            );
            assert!(
                section.byte_range.end > section.byte_range.start,
                "empty section"
            );
            at = section.byte_range.end;
        }
        assert_eq!(at, text.len());
    }

    #[test]
    fn heading_is_larger_than_body_text() {
        let theme = tokens();
        let body = one("text", Style::default());
        let heading = one(
            "text",
            Style {
                heading: Some(1),
                ..Style::default()
            },
        );
        assert!(heading.font_id.size > body.font_id.size);
        assert_eq!(heading.font_id.size, theme.typography.h1);
    }

    #[test]
    fn strong_uses_the_bold_family() {
        let format = one(
            "bold",
            Style {
                strong: true,
                ..Style::default()
            },
        );
        assert_eq!(format.font_id.family, FontFamily::Name(BOLD.into()));
    }

    #[test]
    fn inline_code_is_monospace_with_a_background() {
        let format = one(
            "code",
            Style {
                inline_code: true,
                ..Style::default()
            },
        );
        assert_eq!(format.font_id.family, FontFamily::Monospace);
        // Rounded 4px inline-code pills are painted in decorations.rs instead
        // of egui's sharp per-glyph background fill.
        assert_eq!(format.background, Color32::TRANSPARENT);
    }

    #[test]
    fn inline_code_in_a_heading_keeps_the_heading_size() {
        let theme = tokens();
        let format = one(
            "code",
            Style {
                heading: Some(2),
                inline_code: true,
                ..Style::default()
            },
        );
        assert_eq!(format.font_id.size, theme.typography.h2);
        assert_eq!(format.font_id.family, FontFamily::Monospace);
    }

    #[test]
    fn code_block_uses_the_code_line_height() {
        let theme = tokens();
        let format = one(
            "fn main() {}",
            Style {
                code_block: true,
                ..Style::default()
            },
        );
        assert_eq!(
            format.line_height,
            Some(theme.typography.code * theme.typography.line_height_code)
        );
        // The block background is one decorated band behind the rows, not a
        // per-row format background.
        assert_eq!(format.background, Color32::TRANSPARENT);
    }

    #[test]
    fn link_uses_the_accent_color_without_an_underline() {
        let theme = tokens();
        let format = one(
            "link",
            Style {
                link: true,
                ..Style::default()
            },
        );
        let accent = style::color(theme.colors.accent_text);
        assert_eq!(format.color, accent);
        assert_eq!(format.underline, Stroke::NONE);
    }

    #[test]
    fn gaps_between_spans_get_the_body_format() {
        let theme = tokens();
        let text = "a b c";
        let laid_out = job(
            text,
            &[span(
                2..3,
                Style {
                    strong: true,
                    ..Style::default()
                },
            )],
            &theme,
            16.0,
            300.0,
        );
        let sections = sections(&laid_out);
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].0, "a ");
        assert_eq!(sections[1].0, "b");
        assert_eq!(sections[2].0, " c");
        for (_, format) in [&sections[0], &sections[2]] {
            assert_eq!(format.font_id.family, FontFamily::Proportional);
            assert_eq!(format.color, style::color(theme.colors.text));
        }
        assert_eq!(sections[1].1.font_id.family, FontFamily::Name(BOLD.into()));
    }

    #[test]
    fn emphasis_is_italic_and_strikethrough_strikes_the_text() {
        let theme = tokens();
        let emphasis = one(
            "em",
            Style {
                emphasis: true,
                ..Style::default()
            },
        );
        assert!(emphasis.italics);
        let struck = one(
            "gone",
            Style {
                strikethrough: true,
                ..Style::default()
            },
        );
        assert_eq!(struck.strikethrough.color, style::color(theme.colors.text));
        assert!(struck.strikethrough.width > 0.0);
    }

    #[test]
    fn block_quote_is_secondary_but_a_link_keeps_its_color() {
        let theme = tokens();
        let quote = one(
            "q",
            Style {
                block_quote: true,
                ..Style::default()
            },
        );
        assert_eq!(quote.color, style::color(theme.colors.quote_text));
        let link = one(
            "l",
            Style {
                link: true,
                block_quote: true,
                ..Style::default()
            },
        );
        assert_eq!(link.color, style::color(theme.colors.accent_text));
    }

    #[test]
    fn multibyte_ranges_stay_on_char_boundaries() {
        let text = "中文加粗";
        // Each CJK character is three bytes; the middle two are styled.
        let spans = [span(
            3..9,
            Style {
                strong: true,
                ..Style::default()
            },
        )];
        let laid_out = job(text, &spans, &tokens(), 16.0, 300.0);
        assert_eq!(laid_out.text, text);
        let texts: Vec<String> = sections(&laid_out)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(texts, ["中", "文加", "粗"]);
    }

    #[test]
    fn markers_breaks_and_table_headers_follow_the_tokens() {
        let theme = tokens();
        let marker = one(
            "1. ",
            Style {
                list_marker: true,
                ..Style::default()
            },
        );
        assert_eq!(marker.color, style::color(theme.colors.text_muted));
        // A bullet's glyphs are drawn as a dot by the decorations.
        let bullet = one(
            "- ",
            Style {
                list_marker: true,
                ..Style::default()
            },
        );
        assert_eq!(bullet.color, Color32::TRANSPARENT);
        assert!(bullet.extra_letter_spacing > 0.0);
        // A task item's box replaces the bullet, and takes the same room.
        let task = one(
            "- [ ] ",
            Style {
                task: Some(false),
                ..Style::default()
            },
        );
        assert_eq!(task.color, Color32::TRANSPARENT);
        assert!(task.extra_letter_spacing > 0.0);
        let rule = one(
            "---",
            Style {
                thematic_break: true,
                ..Style::default()
            },
        );
        assert_eq!(rule.color, style::color(theme.colors.text_tertiary));
        let header = one(
            "a",
            Style {
                table_header: true,
                ..Style::default()
            },
        );
        assert_eq!(header.font_id.family, FontFamily::Name(BOLD.into()));
        let delimiter = one(
            "**",
            Style {
                strong: true,
                marker: true,
                ..Style::default()
            },
        );
        assert_eq!(delimiter.font_id.size, 1.0);
        assert_eq!(delimiter.color, Color32::TRANSPARENT);
        assert_eq!(
            delimiter.line_height,
            Some(theme.typography.body * theme.typography.line_height_body)
        );
    }

    #[test]
    fn a_revealed_marker_keeps_its_text() {
        let theme = tokens();
        let spans = [span(
            0..2,
            Style {
                marker: true,
                ..Style::default()
            },
        )];
        let hidden = sections(&job("**a", &spans, &theme, 16.0, 300.0));
        assert_eq!(hidden[0].1.font_id.size, 1.0);
        let shown = sections(&job_revealing("**a", &spans, &theme, 16.0, 300.0, &(0..3)));
        assert_eq!(shown[0].0, "**");
        assert_eq!(shown[0].1.font_id.size, 16.0);
        // Shown, but still syntax: the muted color, not the body's.
        assert_eq!(shown[0].1.color, style::color(theme.colors.text_tertiary));
    }

    #[test]
    fn a_large_document_lays_out_quickly() {
        let mut text = String::new();
        for _ in 0..2000 {
            text.push_str(
                "## Section\n\nA paragraph with **bold**, *italic* and `code`.\n\n\
                 - item\n- item\n\n> quote\n\n```rust\nfn main() {}\n```\n\n",
            );
        }
        let theme = tokens();
        let started = std::time::Instant::now();
        let spans = markdown::spans(&text);
        let parsed = started.elapsed();
        let started = std::time::Instant::now();
        let coloured = crate::editor::syntax::highlight(&text, spans.clone());
        let highlighted = started.elapsed();
        let started = std::time::Instant::now();
        let _ = job_revealing(&text, &coloured, &theme, 16.0, 800.0, &(0..0));
        let laid_out = started.elapsed();
        eprintln!(
            "{} bytes, {} spans: parse {parsed:?}, highlight {highlighted:?}, job {laid_out:?}",
            text.len(),
            spans.len()
        );
        assert!(laid_out < std::time::Duration::from_secs(1), "{laid_out:?}");
    }

    /// A context with the app's embedded fonts, run once so the fonts exist.
    fn context() -> Context {
        let context = Context::default();
        crate::fonts::install(&context);
        let _ = context.run(Default::default(), |_| {});
        context
    }

    /// A galley from the real fonts, aligned like the view does before the
    /// TextEdit sees the job.
    fn laid_out(text: &str, spans: &[Span], width: f32) -> Arc<Galley> {
        let context = context();
        let theme = tokens();
        let mut job = job_revealing(text, spans, &theme, 16.0, width, &(0..0));
        align_markers(&mut job, spans, &|piece, format| {
            context.fonts(|fonts| {
                fonts
                    .layout_no_wrap(piece.to_owned(), format.font_id.clone(), format.color)
                    .size()
                    .x
            })
        });
        context.fonts(|fonts| fonts.layout_job(job))
    }

    /// The row and column that hold the character at `index`.
    fn row_column(galley: &Galley, index: usize) -> (usize, usize) {
        let mut before = 0;
        for (row, line) in galley.rows.iter().enumerate() {
            if index < before + line.glyphs.len() {
                return (row, index - before);
            }
            before += line.glyphs.len() + usize::from(line.ends_with_newline);
        }
        panic!("character {index} is not on the galley");
    }

    /// The rows that carry text. epaint adds an empty row after a trailing
    /// newline; it belongs to no paragraph.
    fn content_rows(galley: &Galley) -> usize {
        galley
            .rows
            .iter()
            .rposition(|row| !row.glyphs.is_empty())
            .map_or(0, |row| row + 1)
    }

    /// Whether every glyph, rect and mesh vertex of row `index` sits `dx`
    /// further right in `after` than in `before`.
    fn assert_shifted(before: &Galley, after: &Galley, index: usize, dx: f32) {
        let (old, new) = (&before.rows[index], &after.rows[index]);
        assert_eq!(new.glyphs.len(), old.glyphs.len());
        for (old, new) in old.glyphs.iter().zip(&new.glyphs) {
            assert_eq!(new.pos.x, old.pos.x + dx, "row {index} glyph {:?}", new.chr);
            assert_eq!(new.pos.y, old.pos.y);
        }
        assert_eq!(new.rect.min.x, old.rect.min.x + dx, "row {index} rect");
        assert_eq!(new.rect.max.x, old.rect.max.x + dx, "row {index} rect");
        assert_eq!(new.rect.min.y, old.rect.min.y);
        assert_eq!(new.rect.max.y, old.rect.max.y);
        assert_eq!(
            new.visuals.mesh.vertices.len(),
            old.visuals.mesh.vertices.len()
        );
        for (old, new) in old
            .visuals
            .mesh
            .vertices
            .iter()
            .zip(&new.visuals.mesh.vertices)
        {
            assert_eq!(new.pos.x, old.pos.x + dx, "row {index} mesh vertex");
            assert_eq!(new.pos.y, old.pos.y);
            assert_eq!(new.uv, old.uv);
            assert_eq!(new.color, old.color);
        }
        assert_eq!(new.visuals.mesh.indices, old.visuals.mesh.indices);
        assert_eq!(
            new.visuals.mesh_bounds.min.x,
            old.visuals.mesh_bounds.min.x + dx,
            "row {index} mesh bounds"
        );
        assert_eq!(
            new.visuals.mesh_bounds.max.x,
            old.visuals.mesh_bounds.max.x + dx,
            "row {index} mesh bounds"
        );
        assert_eq!(new.visuals.mesh_bounds.min.y, old.visuals.mesh_bounds.min.y);
        assert_eq!(new.visuals.mesh_bounds.max.y, old.visuals.mesh_bounds.max.y);
        assert_eq!(new.visuals.glyph_index_start, old.visuals.glyph_index_start);
        assert_eq!(
            new.visuals.glyph_vertex_range,
            old.visuals.glyph_vertex_range
        );
        assert_eq!(new.section_index_at_start, old.section_index_at_start);
        assert_eq!(new.ends_with_newline, old.ends_with_newline);
    }

    /// `hang` only shifts the continuation rows and moves their bounds with
    /// them; it leaves the wrap width alone, so the shifted rows can end past
    /// the width. Keeping them inside it is `hang_fitted`'s job, covered by
    /// the `hung_*_fit_the_available_width` tests below.
    #[test]
    fn hang_shifts_continuation_rows_and_their_paint() {
        let text = "- one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(text);
        let raw = laid_out(text, &spans, 150.0);
        assert!(raw.rows.len() >= 3, "{} rows", raw.rows.len());
        let content = text.find("one").unwrap();
        let (row, column) = row_column(&raw, text[..content].chars().count());
        assert_eq!((row, column), (0, 2), "the content starts after `- `");
        let x = raw.rows[0].glyphs[column].pos.x;
        assert!(x > 0.0, "{x}");
        assert_eq!(
            raw.rows[1].glyphs[0].pos.x, 0.0,
            "epaint starts the continuation at 0"
        );

        let hung = hang(raw.clone(), &spans);
        assert_eq!(hung.rows[0].glyphs[column].pos.x, x, "the first row stays");
        assert_eq!(hung.rows[0].rect, raw.rows[0].rect);
        for index in 1..content_rows(&raw) {
            assert_shifted(&raw, &hung, index, x);
        }
        assert_eq!(hung.text(), raw.text());
        assert_eq!(hung.num_vertices, raw.num_vertices);
        assert_eq!(hung.num_indices, raw.num_indices);
        let right = hung
            .rows
            .iter()
            .map(|row| row.rect.max.x)
            .fold(f32::MIN, f32::max);
        assert_eq!(
            hung.rect.max.x,
            raw.rect.max.x.max(right),
            "the galley covers the moved rows"
        );
        assert_eq!(hung.rect.min.x, raw.rect.min.x);
        assert_eq!(hung.rect.max.y, raw.rect.max.y);
        let bounds = hung.rows.iter().fold(Rect::NOTHING, |bounds, row| {
            bounds.union(row.visuals.mesh_bounds)
        });
        assert_eq!(hung.mesh_bounds, bounds);
        assert!(
            hung.mesh_bounds.max.x > raw.mesh_bounds.max.x,
            "the mesh follows the rows"
        );
        // Hit-testing and cursors read the same moved rows.
        let content_char = text[..content].chars().count();
        assert_eq!(hung.pos_from_ccursor(CCursor::new(content_char)).min.x, x);
        let cursor = hung.cursor_from_pos(Vec2::new(x + 1.0, hung.rows[1].rect.center().y));
        assert_eq!((cursor.rcursor.row, cursor.rcursor.column), (1, 0));
    }

    #[test]
    fn a_galley_with_nothing_to_hang_is_not_copied() {
        let list = "- one";
        let spans = markdown::spans(list);
        let raw = laid_out(list, &spans, 400.0);
        assert_eq!(raw.rows.len(), 1);
        assert!(
            Arc::ptr_eq(&raw, &hang(raw.clone(), &spans)),
            "nothing wraps"
        );

        let plain = "one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(plain);
        let raw = laid_out(plain, &spans, 150.0);
        assert!(raw.rows.len() > 1);
        assert!(
            Arc::ptr_eq(&raw, &hang(raw.clone(), &spans)),
            "no prefix spans"
        );

        let quote = "> one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(quote);
        let raw = laid_out(quote, &spans, 150.0);
        assert!(raw.rows.len() > 1);
        assert!(
            Arc::ptr_eq(&raw, &hang(raw.clone(), &[])),
            "no spans at all"
        );
    }

    #[test]
    fn nested_items_hang_from_their_own_content() {
        let text = "- outer item with enough words to wrap around the line\n  - inner item with enough words to wrap around too\n";
        let spans = markdown::spans(text);
        let raw = laid_out(text, &spans, 170.0);
        let outer = text.find("outer").unwrap();
        let inner = text.find("inner").unwrap();
        let (outer_row, outer_col) = row_column(&raw, text[..outer].chars().count());
        let (inner_row, inner_col) = row_column(&raw, text[..inner].chars().count());
        assert_eq!((outer_row, outer_col), (0, 2));
        assert!(inner_row > outer_row + 1, "the outer item wraps");
        assert_eq!(
            inner_col, 4,
            "two spaces, the bullet and its space come first"
        );
        assert!(content_rows(&raw) > inner_row + 1, "the inner item wraps");
        let outer_x = raw.rows[outer_row].glyphs[outer_col].pos.x;
        let inner_x = raw.rows[inner_row].glyphs[inner_col].pos.x;
        assert!(inner_x > outer_x, "{inner_x} > {outer_x}");
        assert_eq!(raw.rows[inner_row].glyphs[0].pos.x, 0.0);

        let hung = hang(raw.clone(), &spans);
        assert_eq!(hung.rows[outer_row].glyphs[outer_col].pos.x, outer_x);
        for index in outer_row + 1..inner_row {
            assert_shifted(&raw, &hung, index, outer_x);
        }
        assert_eq!(
            hung.rows[inner_row].glyphs[inner_col].pos.x, inner_x,
            "the inner first row stays"
        );
        for index in inner_row + 1..content_rows(&raw) {
            assert_shifted(&raw, &hung, index, inner_x);
        }
    }

    #[test]
    fn ordered_items_hang_after_their_padded_numbers() {
        let text = "1. alpha beta gamma delta epsilon zeta eta theta\n10. iota kappa lambda mu nu xi omicron pi\n";
        let spans = markdown::spans(text);
        let raw = laid_out(text, &spans, 170.0);
        let first = text.find("alpha").unwrap();
        let second = text.find("iota").unwrap();
        let (first_row, first_col) = row_column(&raw, text[..first].chars().count());
        let (second_row, second_col) = row_column(&raw, text[..second].chars().count());
        assert_eq!((first_row, first_col), (0, 3));
        assert_eq!(second_col, 4);
        assert!(second_row > first_row + 1, "the first item wraps");
        assert!(content_rows(&raw) > second_row + 1, "the second item wraps");
        let first_x = raw.rows[first_row].glyphs[first_col].pos.x;
        let second_x = raw.rows[second_row].glyphs[second_col].pos.x;
        assert!(
            (first_x - second_x).abs() < 0.01,
            "align_markers pads the shorter number: {first_x} vs {second_x}"
        );
        let hung = hang(raw.clone(), &spans);
        for index in first_row + 1..second_row {
            assert_shifted(&raw, &hung, index, first_x);
        }
        assert_eq!(hung.rows[second_row].glyphs[second_col].pos.x, second_x);
        for index in second_row + 1..content_rows(&raw) {
            assert_shifted(&raw, &hung, index, second_x);
        }
    }

    #[test]
    fn task_boxes_hang_from_their_text() {
        let text = "- [ ] an unchecked task with enough words to wrap over lines\n- [x] a checked task with enough words to wrap over lines\n";
        let spans = markdown::spans(text);
        let raw = laid_out(text, &spans, 180.0);
        let unchecked = text.find("an unchecked").unwrap();
        let checked = text.find("a checked").unwrap();
        let (first_row, first_col) = row_column(&raw, text[..unchecked].chars().count());
        let (second_row, second_col) = row_column(&raw, text[..checked].chars().count());
        assert_eq!((first_row, first_col), (0, 6), "after `- [ ] `");
        assert_eq!(second_col, 6, "after `- [x] `");
        assert!(second_row > first_row + 1, "the first task wraps");
        assert!(content_rows(&raw) > second_row + 1, "the second task wraps");
        let first_x = raw.rows[first_row].glyphs[first_col].pos.x;
        let second_x = raw.rows[second_row].glyphs[second_col].pos.x;
        let hung = hang(raw.clone(), &spans);
        for index in first_row + 1..second_row {
            assert_shifted(&raw, &hung, index, first_x);
        }
        assert_eq!(hung.rows[second_row].glyphs[second_col].pos.x, second_x);
        for index in second_row + 1..content_rows(&raw) {
            assert_shifted(&raw, &hung, index, second_x);
        }
    }

    #[test]
    fn quotes_hang_from_their_text_before_and_after_reveal() {
        let text = "> quoted words that are long enough to wrap over several lines\n";
        let spans = markdown::spans(text);
        let content = text.find("quoted").unwrap();
        let mut xs = Vec::new();
        for reveal in [0..0, 0..text.trim_end().len()] {
            let theme = tokens();
            let context = context();
            let job = job_revealing(text, &spans, &theme, 16.0, 160.0, &reveal);
            let raw = context.fonts(|fonts| fonts.layout_job(job));
            assert!(content_rows(&raw) >= 2);
            let (row, column) = row_column(&raw, text[..content].chars().count());
            assert_eq!((row, column), (0, 2));
            let x = raw.rows[0].glyphs[column].pos.x;
            assert!(x > 0.0);
            let hung = hang(raw.clone(), &spans);
            for index in 1..content_rows(&raw) {
                assert_shifted(&raw, &hung, index, x);
            }
            xs.push(x);
        }
        assert!(
            xs[1] > xs[0],
            "a revealed `> ` is wider than the hidden one: {xs:?}"
        );
    }

    #[test]
    fn inline_markers_in_a_quote_are_not_prefixes() {
        let text = "> **bold** words that are long enough to wrap over several lines\n";
        let spans = markdown::spans(text);
        let theme = tokens();
        let context = context();
        let reveal = 0..text.trim_end().len();
        let job = job_revealing(text, &spans, &theme, 16.0, 170.0, &reveal);
        let raw = context.fonts(|fonts| fonts.layout_job(job));
        assert!(content_rows(&raw) >= 2);
        assert_eq!(row_column(&raw, 2), (0, 2), "the first `*` of `**`");
        let x = raw.rows[0].glyphs[2].pos.x;
        let visible = raw.rows[0].glyphs[4].pos.x;
        assert!(
            visible > x,
            "the revealed `**` is wider than one glyph: {visible} vs {x}"
        );
        let hung = hang(raw.clone(), &spans);
        for index in 1..content_rows(&raw) {
            assert_shifted(&raw, &hung, index, x);
        }
    }

    #[test]
    fn a_word_pushed_after_the_marker_hangs_from_the_marker_end() {
        let text = "1. supercalifragilisticexpialidocious tail\n10. short\n";
        let spans = markdown::spans(text);
        let raw = laid_out(text, &spans, 120.0);
        let long = text.find("supercali").unwrap();
        let short = text.find("short").unwrap();
        let (word_row, word_col) = row_column(&raw, text[..long].chars().count());
        let (second_row, second_col) = row_column(&raw, text[..short].chars().count());
        assert_eq!(word_col, 0, "the long word starts its own row");
        assert!(second_row >= 3, "{second_row} rows before the second item");
        assert_eq!(raw.rows[0].glyphs.len(), 3, "`1. `");
        assert!(
            second_row > word_row + 1,
            "the word wraps before the next item"
        );
        let x = raw.rows[0].rect.right();
        assert!(x > 0.0);
        assert!(raw.rect.min.x < 0.0, "epaint's quirk row starts left of 0");
        let hung = hang(raw.clone(), &spans);
        assert_eq!(hung.rows[0].rect, raw.rows[0].rect, "the marker row stays");
        assert_eq!(hung.rect.min.x, 0.0, "the stale negative edge is gone");
        for index in 1..second_row {
            // epaint's empty first row leaves the word row at -leading, so
            // rows start at different x in the raw galley.
            let dx = x - raw.rows[index].rect.min.x;
            assert_shifted(&raw, &hung, index, dx);
        }
        assert_eq!(
            hung.rows[word_row].glyphs[word_col].pos.x, x,
            "the long word starts at the content column"
        );
        assert_eq!(
            hung.rows[second_row].glyphs[second_col].pos.x,
            raw.rows[second_row].glyphs[second_col].pos.x,
            "the next item is not moved"
        );
    }

    #[test]
    fn an_empty_first_row_is_not_the_anchor() {
        let text = "1. alpha beta gamma delta epsilon zeta\n10. eta theta iota kappa lambda\n";
        let spans = markdown::spans(text);
        let raw = laid_out(text, &spans, 24.0);
        assert!(
            raw.rows[0].glyphs.is_empty(),
            "epaint pushed an empty first row"
        );
        assert!(raw.rows[0].rect.min.x > 0.0, "at the leading space");
        let second = text.find("10.").unwrap();
        let (second_row, _) = row_column(&raw, text[..second].chars().count());
        assert!(second_row >= 3);
        let marker: String = raw.rows[1].glyphs.iter().map(|glyph| glyph.chr).collect();
        assert_eq!(marker, "1. ", "row 1 carries the marker");
        let x = raw.rows[1].rect.right();
        assert!(x > 0.0);
        let hung = hang(raw.clone(), &spans);
        assert_eq!(hung.rows[0].rect, raw.rows[0].rect, "the empty row stays");
        assert_eq!(hung.rows[1].rect, raw.rows[1].rect, "the marker row stays");
        for index in 2..second_row {
            assert_shifted(&raw, &hung, index, x);
        }
    }

    #[test]
    fn an_elided_galley_is_not_touched() {
        let text = "- one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(text);
        let theme = tokens();
        let context = context();
        let mut job = job_revealing(text, &spans, &theme, 16.0, 150.0, &(0..0));
        job.wrap.max_rows = 1;
        let raw = context.fonts(|fonts| fonts.layout_job(job));
        assert!(raw.elided, "the job fits one row");
        assert!(Arc::ptr_eq(&raw, &hang(raw.clone(), &spans)));
    }

    /// The galley the editor shows: laid out, hung, and wrapped again when
    /// the hanging indent would push a row past `width`.
    fn fitted(text: &str, spans: &[Span], width: f32, reveal: &Range<usize>) -> Arc<Galley> {
        let context = context();
        let theme = tokens();
        hang_fitted(width, spans, |wrap| {
            let mut job = job_revealing(text, spans, &theme, 16.0, wrap, reveal);
            align_markers(&mut job, spans, &|piece, format| {
                context.fonts(|fonts| {
                    fonts
                        .layout_no_wrap(piece.to_owned(), format.font_id.clone(), format.color)
                        .size()
                        .x
                })
            });
            context.fonts(|fonts| fonts.layout_job(job))
        })
    }

    /// Every row and the galley as a whole stay inside the available width.
    fn assert_fits(galley: &Galley, width: f32) {
        for (index, row) in galley.rows.iter().enumerate() {
            let line: String = row.glyphs.iter().map(|glyph| glyph.chr).collect();
            assert!(
                row.rect.max.x <= width + 0.01,
                "row {index} ends at {} past the {width} available: {line:?}",
                row.rect.max.x
            );
            assert!(
                row.visuals.mesh_bounds.max.x <= width + 0.01,
                "row {index} mesh ends at {} past {width}",
                row.visuals.mesh_bounds.max.x
            );
        }
        assert!(
            galley.rect.max.x <= width + 0.01,
            "the galley ends at {} past {width}",
            galley.rect.max.x
        );
        assert!(
            galley.mesh_bounds.max.x <= width + 0.01,
            "the galley mesh ends at {} past {width}",
            galley.mesh_bounds.max.x
        );
    }

    /// Every row in `rows` starts at `x`.
    fn assert_rows_start_at(galley: &Galley, rows: std::ops::Range<usize>, x: f32) {
        for (index, row) in galley
            .rows
            .iter()
            .enumerate()
            .take(rows.end)
            .skip(rows.start)
        {
            assert_eq!(row.rect.min.x, x, "row {index}");
        }
    }

    /// The paragraph `needle` sits in wraps, and every row after its first
    /// starts at the column `needle` sits at.
    fn assert_hangs(galley: &Galley, text: &str, needle: &str) {
        let at = text.find(needle).unwrap();
        let (row, column) = row_column(galley, text[..at].chars().count());
        let x = galley.rows[row].glyphs[column].pos.x;
        assert!(x > 0.0, "{needle} sits at {x}");
        let mut index = row + 1;
        while index < content_rows(galley) && !galley.rows[index - 1].ends_with_newline {
            assert_eq!(
                galley.rows[index].rect.min.x, x,
                "{needle}: row {index} hangs from its content"
            );
            assert_eq!(
                galley.rows[index].glyphs[0].pos.x, x,
                "{needle}: row {index} glyphs hang from its content"
            );
            index += 1;
        }
        assert!(index > row + 1, "{needle} did not wrap");
    }

    #[test]
    fn hung_list_rows_fit_the_available_width() {
        let text = "- one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(text);
        let width = 150.0;
        let raw = laid_out(text, &spans, width);
        let hung = hang(raw.clone(), &spans);
        let widest = hung
            .rows
            .iter()
            .map(|row| row.rect.max.x)
            .fold(f32::MIN, f32::max);
        assert!(
            widest > width,
            "the old layout: a hung row ends at {widest}, past {width}"
        );

        let galley = fitted(text, &spans, width, &(0..0));
        assert!(content_rows(&galley) >= 3, "{} rows", content_rows(&galley));
        assert_fits(&galley, width);
        assert_eq!(galley.text(), text);
        assert_hangs(&galley, text, "one");
        let content = text.find("one").unwrap();
        let (_, column) = row_column(&galley, text[..content].chars().count());
        assert_eq!(column, 2, "the content starts after `- `");
        let x = galley.rows[0].glyphs[column].pos.x;
        assert_eq!(x, raw.rows[0].glyphs[column].pos.x, "the first row stays");
        assert_eq!(galley.rows[0].rect.min.x, raw.rows[0].rect.min.x);
        // The galley still covers the rows that moved right...
        let right = galley
            .rows
            .iter()
            .map(|row| row.rect.max.x)
            .fold(f32::MIN, f32::max);
        assert_eq!(galley.rect.max.x, right, "the galley covers the moved rows");
        assert_eq!(galley.rect.min.x, 0.0);
        let bounds = galley.rows.iter().fold(Rect::NOTHING, |bounds, row| {
            bounds.union(row.visuals.mesh_bounds)
        });
        assert_eq!(galley.mesh_bounds, bounds);
        assert_eq!(galley.rect.max.y, raw.rect.max.y);
        // ...and stays inside the width the widget gives it.
        assert!(right <= width, "{right} > {width}");
        // Cursor geometry and hit-testing read the same moved rows.
        let content_char = text[..content].chars().count();
        assert_eq!(galley.pos_from_ccursor(CCursor::new(content_char)).min.x, x);
        let cursor = galley.cursor_from_pos(Vec2::new(x + 1.0, galley.rows[1].rect.center().y));
        assert_eq!((cursor.rcursor.row, cursor.rcursor.column), (1, 0));
    }

    #[test]
    fn hung_task_rows_fit_the_available_width() {
        let text = "- [ ] an unchecked task with enough words to wrap over lines\n\
                    - [x] a checked task with enough words to wrap over lines\n";
        let spans = markdown::spans(text);
        let width = 180.0;
        let galley = fitted(text, &spans, width, &(0..0));
        assert_fits(&galley, width);
        let (first_row, first_column) = row_column(&galley, text.find("an unchecked").unwrap());
        let (second_row, second_column) = row_column(&galley, text.find("a checked").unwrap());
        assert_eq!((first_row, first_column), (0, 6), "after `- [ ] `");
        assert_eq!(second_column, 6, "after `- [x] `");
        assert!(second_row > first_row + 1, "the first task wraps");
        assert!(
            content_rows(&galley) > second_row + 1,
            "the second task wraps"
        );
        let first_x = galley.rows[first_row].glyphs[first_column].pos.x;
        let second_x = galley.rows[second_row].glyphs[second_column].pos.x;
        assert!((first_x - second_x).abs() < 0.01);
        assert_rows_start_at(&galley, first_row + 1..second_row, first_x);
        assert_rows_start_at(&galley, second_row + 1..content_rows(&galley), second_x);
    }

    #[test]
    fn hung_quote_rows_fit_the_available_width_before_and_after_reveal() {
        let text = "> quoted words that are long enough to wrap over several lines\n";
        let spans = markdown::spans(text);
        let width = 160.0;
        let content = text.find("quoted").unwrap();
        for reveal in [0..0, 0..text.trim_end().len()] {
            let galley = fitted(text, &spans, width, &reveal);
            assert_fits(&galley, width);
            assert!(content_rows(&galley) >= 2);
            assert_eq!(row_column(&galley, text[..content].chars().count()), (0, 2));
            assert_hangs(&galley, text, "quoted");
        }
    }

    #[test]
    fn hung_ordered_rows_fit_the_available_width() {
        let text = "1. alpha beta gamma delta epsilon zeta eta theta\n\
                    10. iota kappa lambda mu nu xi omicron pi\n";
        let spans = markdown::spans(text);
        let width = 170.0;
        let galley = fitted(text, &spans, width, &(0..0));
        assert_fits(&galley, width);
        let (first_row, first_column) = row_column(&galley, text.find("alpha").unwrap());
        let (second_row, second_column) = row_column(&galley, text.find("iota").unwrap());
        assert_eq!((first_row, first_column), (0, 3));
        assert_eq!(second_column, 4);
        assert!(second_row > first_row + 1, "the first item wraps");
        assert!(
            content_rows(&galley) > second_row + 1,
            "the second item wraps"
        );
        let first_x = galley.rows[first_row].glyphs[first_column].pos.x;
        let second_x = galley.rows[second_row].glyphs[second_column].pos.x;
        assert!((first_x - second_x).abs() < 0.01);
        assert_rows_start_at(&galley, first_row + 1..second_row, first_x);
        assert_rows_start_at(&galley, second_row + 1..content_rows(&galley), second_x);
    }

    #[test]
    fn nested_hung_rows_fit_the_available_width() {
        let text = "- outer item with enough words to wrap around the line\n\
                    \x20 - inner item with enough words to wrap around too\n";
        let spans = markdown::spans(text);
        let width = 170.0;
        let galley = fitted(text, &spans, width, &(0..0));
        assert_fits(&galley, width);
        let (outer_row, outer_column) = row_column(&galley, text.find("outer").unwrap());
        let (inner_row, inner_column) = row_column(&galley, text.find("inner").unwrap());
        assert_eq!((outer_row, outer_column), (0, 2));
        assert_eq!(inner_column, 4);
        assert!(inner_row > outer_row + 1, "the outer item wraps");
        assert!(
            content_rows(&galley) > inner_row + 1,
            "the inner item wraps"
        );
        let outer_x = galley.rows[outer_row].glyphs[outer_column].pos.x;
        let inner_x = galley.rows[inner_row].glyphs[inner_column].pos.x;
        assert!(inner_x > outer_x);
        assert_rows_start_at(&galley, outer_row + 1..inner_row, outer_x);
        assert_rows_start_at(&galley, inner_row + 1..content_rows(&galley), inner_x);
    }

    #[test]
    fn a_mixed_document_fits_its_rows_without_losing_text() {
        let text = "- alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu\n\n\
                    A plain paragraph with enough words to wrap over more than one line.\n\n\
                    > a quoted line with enough words to wrap onto a second row\n\n\
                    1. first ordered item with enough words to wrap onto another row\n\
                    10. tenth ordered item with enough words to wrap too\n\n\
                    - [ ] task with enough words to wrap onto a second row\n";
        let spans = markdown::spans(text);
        let width = 150.0;
        let galley = fitted(text, &spans, width, &(0..0));
        assert_fits(&galley, width);
        assert_eq!(galley.text(), text);
        assert!(
            content_rows(&galley) >= 12,
            "{} rows",
            content_rows(&galley)
        );
        for needle in ["alpha", "a quoted", "first", "tenth", "task"] {
            assert_hangs(&galley, text, needle);
        }
    }

    #[test]
    fn fitting_only_relays_out_when_a_hung_row_overflows() {
        use std::cell::Cell;

        let context = context();
        let theme = tokens();
        let count = |text: &'static str, spans: &[Span], width: f32| -> (usize, Arc<Galley>) {
            let calls = Cell::new(0);
            let galley = hang_fitted(width, spans, |wrap| {
                calls.set(calls.get() + 1);
                let mut job = job_revealing(text, spans, &theme, 16.0, wrap, &(0..0));
                align_markers(&mut job, spans, &|piece, format| {
                    context.fonts(|fonts| {
                        fonts
                            .layout_no_wrap(piece.to_owned(), format.font_id.clone(), format.color)
                            .size()
                            .x
                    })
                });
                context.fonts(|fonts| fonts.layout_job(job))
            });
            (calls.get(), galley)
        };

        let plain = "one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(plain);
        let (calls, galley) = count(plain, &spans, 150.0);
        assert!(content_rows(&galley) > 1, "the paragraph wraps");
        assert_eq!(calls, 1, "no prefix to hang: one layout");

        let short = "- short";
        let spans = markdown::spans(short);
        let (calls, galley) = count(short, &spans, 150.0);
        assert_eq!(calls, 1, "nothing wraps: one layout");
        assert_eq!(galley.rows.len(), 1);

        let list = "- one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(list);
        let (calls, galley) = count(list, &spans, 150.0);
        assert_eq!(calls, 2, "one re-wrap leaves room for the indent");
        assert_fits(&galley, 150.0);
    }

    #[test]
    fn an_elided_job_is_laid_out_once_and_kept() {
        use std::cell::{Cell, RefCell};

        let context = context();
        let theme = tokens();
        let text = "- one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(text);
        let raw = RefCell::new(None);
        let calls = Cell::new(0);
        let galley = hang_fitted(150.0, &spans, |wrap| {
            calls.set(calls.get() + 1);
            let mut job = job_revealing(text, &spans, &theme, 16.0, wrap, &(0..0));
            job.wrap.max_rows = 1;
            let laid = context.fonts(|fonts| fonts.layout_job(job));
            *raw.borrow_mut() = Some(laid.clone());
            laid
        });
        assert!(galley.elided);
        assert_eq!(
            calls.get(),
            1,
            "an elided galley is never hung or re-wrapped"
        );
        assert!(
            Arc::ptr_eq(raw.borrow().as_ref().unwrap(), &galley),
            "the elided galley is returned without copying"
        );
    }

    #[test]
    fn a_long_word_without_spaces_is_wrapped_and_fits() {
        // epaint breaks an overlong word between glyphs when it has no space
        // to break at, so even this text can be wrapped beside the indent.
        let text = "- supercalifragilisticexpialidocious_and_a_very_long_tail_that_cannot_break";
        let spans = markdown::spans(text);
        let width = 120.0;
        let galley = fitted(text, &spans, width, &(0..0));
        assert_fits(&galley, width);
        assert_eq!(galley.text(), text);
        assert!(content_rows(&galley) >= 4, "{} rows", content_rows(&galley));
        assert_hangs(&galley, text, "supercalifragilisticexpialidocious");
    }

    #[test]
    fn a_layout_that_does_not_improve_ends_the_retries() {
        use std::cell::Cell;

        let text = "- one two three four five six seven eight nine ten eleven twelve";
        let spans = markdown::spans(text);
        let width = 150.0;
        let raw = laid_out(text, &spans, width);
        let calls = Cell::new(0);
        let galley = hang_fitted(width, &spans, |_wrap| {
            calls.set(calls.get() + 1);
            raw.clone()
        });
        assert_eq!(calls.get(), 2, "one retry, then the same overflow ends it");
        assert!(
            galley.rows.iter().any(|row| row.rect.max.x > width),
            "the best attempt is kept when no retry fits better"
        );
    }

    #[test]
    fn a_width_too_narrow_for_the_indent_keeps_the_first_layout() {
        use std::cell::Cell;

        let context = context();
        let theme = tokens();
        let text = "- one two three four five six seven eight nine ten";
        let spans = markdown::spans(text);
        let calls = Cell::new(0);
        let galley = hang_fitted(24.0, &spans, |wrap| {
            calls.set(calls.get() + 1);
            let job = job_revealing(text, &spans, &theme, 16.0, wrap, &(0..0));
            context.fonts(|fonts| fonts.layout_job(job))
        });
        assert_eq!(calls.get(), 1, "no wrap width below the minimum");
        assert_eq!(galley.text(), text);
        assert!(content_rows(&galley) > 1);
    }

    #[test]
    fn an_empty_list_item_does_not_hang_or_overflow() {
        let text = "- \n- an item with enough words to wrap around the available line\n";
        let spans = markdown::spans(text);
        let width = 150.0;
        let galley = fitted(text, &spans, width, &(0..0));
        assert_fits(&galley, width);
        assert_eq!(galley.text(), text);
        assert_eq!(galley.rows[0].rect.min.x, 0.0);
        assert_hangs(&galley, text, "an item");
    }

    #[test]
    fn a_hung_item_with_an_inline_image_keeps_its_height_and_fits() {
        let text = "- see ![a](b.png) and then enough words to wrap around the line\n";
        let spans = markdown::spans(text);
        let at = text.find("![a](b.png)").unwrap();
        let reserve = Reserve {
            source: at..at + "![a](b.png)".len(),
            size: Vec2::new(80.0, 40.0),
        };
        let context = context();
        let theme = tokens();
        let width = 170.0;
        let mut calls = 0;
        let galley = hang_fitted(width, &spans, |wrap| {
            calls += 1;
            let mut job = job_revealing(text, &spans, &theme, 16.0, wrap, &(0..0));
            align_markers(&mut job, &spans, &|piece, format| {
                context.fonts(|fonts| {
                    fonts
                        .layout_no_wrap(piece.to_owned(), format.font_id.clone(), format.color)
                        .size()
                        .x
                })
            });
            // The view rebuilds the job for every wrap width, so the image
            // reservation has to be applied to the retried job as well.
            image_rows(&mut job, std::slice::from_ref(&reserve));
            context.fonts(|fonts| fonts.layout_job(job))
        });
        assert!(calls >= 2, "the image row wraps and hangs again: {calls}");
        assert_fits(&galley, width);
        assert_eq!(galley.text(), text);
        assert_hangs(&galley, text, "see");
        let image_row = row_column(&galley, text[..at].chars().count()).0;
        let height = galley.rows[image_row].rect.height();
        assert!(height >= 40.0, "the image row is {height} high");
    }
}
