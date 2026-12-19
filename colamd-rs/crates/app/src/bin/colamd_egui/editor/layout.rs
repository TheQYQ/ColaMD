//! Semantic spans → the egui text job the editor draws.
//!
//! Every byte of the text ends up in exactly one section, so the cursor
//! positions egui computes on the galley line up with the source string.

use std::ops::Range;

use colamd_theme::Tokens;
use eframe::egui::text::{LayoutJob, LayoutSection, TextFormat};
use eframe::egui::{Align, Color32, FontFamily, FontId, Stroke, Vec2};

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
        // A marker on the caret's line is source to be edited, not chrome.
        let revealed =
            span.is_some_and(|span| span.range.start < reveal.end && reveal.start < span.range.end);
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
    shrink_blank_rows(&mut job, text, spans, tokens);
    job
}

/// A blank line is source structure, not content: its row shrinks to the
/// spacing between blocks, so paragraphs read as spaced text instead of rows
/// of nothing. Blank lines inside a code block are content and keep their
/// height.
fn shrink_blank_rows(job: &mut LayoutJob, text: &str, spans: &[Span], tokens: &Tokens) {
    let bytes = text.as_bytes();
    // The code block ranges, walked alongside the bytes: asking every span
    // about every byte is quadratic on a large document.
    let code: Vec<Range<usize>> = spans
        .iter()
        .filter(|span| span.style.code_block)
        .map(|span| span.range.clone())
        .collect();
    let mut inside = 0;
    let mut sections = Vec::with_capacity(job.sections.len());
    for section in job.sections.drain(..) {
        let mut edges = vec![section.byte_range.start, section.byte_range.end];
        for at in section.byte_range.clone() {
            while inside < code.len() && code[inside].end <= at {
                inside += 1;
            }
            let in_code = code.get(inside).is_some_and(|range| range.start <= at);
            let blank = bytes[at] == b'\n' && (at == 0 || bytes[at - 1] == b'\n');
            if blank && !in_code {
                edges.push(at);
                edges.push(at + 1);
            }
        }
        edges.sort_unstable();
        edges.dedup();
        for pair in edges.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            if start == end {
                continue;
            }
            let mut format = section.format.clone();
            if bytes[start] == b'\n' && end == start + 1 {
                // A heading gets more air above it than a paragraph.
                let next = span_at(spans, start + 1);
                let height = match next {
                    Some(span) if span.style.heading.is_some() => tokens.control.space_xl,
                    _ => tokens.control.space_lg,
                };
                format.line_height = Some(height);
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

/// The span covering `at`, by binary search: spans are sorted and do not
/// overlap, so there is at most one.
fn span_at(spans: &[Span], at: usize) -> Option<&Span> {
    let index = spans.partition_point(|span| span.range.start <= at);
    spans
        .get(index.checked_sub(1)?)
        .filter(|span| span.range.end > at)
}

/// Pads every table cell so that a column starts at the same x on every row.
///
/// The widths come from `measure`, the same font the text is drawn with, and
/// the cells are the runs of [`Style::table_cell`] spans (a cell with inline
/// formatting is several spans in a row).
pub fn align_tables(
    job: &mut LayoutJob,
    spans: &[Span],
    tokens: &Tokens,
    measure: &dyn Fn(&str, &TextFormat) -> f32,
) {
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
        return;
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
    }

    // Apply: a cell's first section is padded.
    let mut next = 0;
    for section in &mut job.sections {
        if next < cells.len() && cells[next].0.start == section.byte_range.start {
            section.leading_space = pads[row_of[next]][cells[next].2];
            next += 1;
        }
    }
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

/// Pads ordered list markers so that an item's text starts at the same x
/// whether its number is `1.` or `10.`. Bullets are drawn as dots, so they
/// already align.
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
    let widths: Vec<(usize, f32, f32)> = ordered
        .iter()
        .map(|index| {
            let section = &job.sections[*index];
            let piece = &job.text[section.byte_range.clone()];
            (
                *index,
                measure(piece, &section.format),
                piece.chars().count() as f32,
            )
        })
        .collect();
    let room = widths
        .iter()
        .map(|(_, width, _)| *width)
        .fold(0.0_f32, f32::max);
    for (index, width, glyphs) in widths {
        // Letter spacing is added between glyphs, not after the last one.
        let gaps = (glyphs - 1.0).max(1.0);
        let section = &mut job.sections[index];
        section.format.extra_letter_spacing += ((room - width) / gaps).max(0.0);
    }
}

/// The egui format of one styled stretch.
fn text_format(tokens: &Tokens, font_size: f32, markdown: Style) -> TextFormat {
    let t = &tokens.typography;
    let c = &tokens.colors;
    // Spans are laid out at `font_size`, not at the token default, so every
    // size derived from the type scale is scaled by the same factor.
    let scale = font_size / t.body;
    let heading_size = markdown.heading.map(|level| {
        let size = match level {
            1 => t.h1,
            2 => t.h2,
            3 => t.h3,
            4 => t.h4,
            5 => t.h5,
            _ => t.h6,
        };
        size * scale
    });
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
    if let Some(size) = heading_size {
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
        let size = heading_size.unwrap_or(code_size);
        format.font_id = FontId::new(size, FontFamily::Monospace);
        format.background = style::color(c.inline_code_bg);
    }
    if markdown.code_block {
        format.font_id = FontId::new(code_size, FontFamily::Monospace);
        format.line_height = Some(code_size * t.line_height_code);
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
        format.color = style::color(c.text_secondary);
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
        format.color = style::color(c.text_secondary);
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
            if !markdown.code_block {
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

/// The colour of a code token: the accent marks keywords and numbers, the
/// rest is graded neutral, so the editor keeps its one hue.
fn code_color(colors: &colamd_theme::Colors, token: CodeToken) -> Color32 {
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

    use eframe::egui::Color32;

    use super::*;
    use crate::editor::markdown;

    /// Shorthand for tests that are not about the caret's line.
    fn job(text: &str, spans: &[Span], tokens: &Tokens, font_size: f32, width: f32) -> LayoutJob {
        job_revealing(text, spans, tokens, font_size, width, &(0..0))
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
        align_tables(&mut laid_out, &spans, &theme, &measured);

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

        // Where each item's content starts, as drawn.
        let mut xs = Vec::new();
        let mut x = 0.0;
        for section in &laid_out.sections {
            let piece = &laid_out.text[section.byte_range.clone()];
            x += drawn(piece, &section.format);
            if piece.starts_with(|char: char| char.is_ascii_digit()) && piece.ends_with(' ') {
                xs.push(x);
            }
            if piece.contains('\n') {
                x = 0.0;
            }
        }
        assert_eq!(xs.len(), 2, "one marker on each item");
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
        assert_eq!(blank.format.line_height, Some(theme.control.space_lg));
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
        assert_eq!(before.format.line_height, Some(theme.control.space_xl));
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
        assert_ne!(inside.format.line_height, Some(theme.control.space_lg));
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
        let theme = tokens();
        let format = one(
            "code",
            Style {
                inline_code: true,
                ..Style::default()
            },
        );
        assert_eq!(format.font_id.family, FontFamily::Monospace);
        assert_eq!(format.background, style::color(theme.colors.inline_code_bg));
        assert_ne!(format.background, Color32::TRANSPARENT);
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
        assert_eq!(quote.color, style::color(theme.colors.text_secondary));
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
        assert_eq!(marker.color, style::color(theme.colors.text_secondary));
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
}
