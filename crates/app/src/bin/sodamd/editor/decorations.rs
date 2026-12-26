//! Block chrome painted behind the editor text.
//!
//! The editor is one `TextEdit`, so a code block or a quote cannot be its own
//! widget. Instead the block spans become bands in the galley's coordinate
//! space, painted before the text so the text stays on top.

use std::ops::Range;

use eframe::egui::text::CCursor;
use eframe::egui::{Align2, Color32, FontId, Galley, Pos2, Rect, Rounding, Stroke, Ui, vec2};
use sodamd_theme::Tokens;

use super::layout::TableColumns;
use super::markdown::{Span, Style};
use crate::style;

/// GitHub-flavored alert callout kinds inside blockquotes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

/// The kinds of block chrome the editor draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    CodeBlock,
    FrontMatter,
    BlockQuote,
    Alert(AlertKind),
    HeadingRule,
    InlineCode,
    ThematicBreak,
    TableHeader,
    TableColumn,
    ListBullet,
    /// A task list item's checkbox, checked or not.
    TaskBox {
        checked: bool,
    },
}

/// One block decoration in galley space.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    pub kind: Kind,
    pub rect: Rect,
}

/// The bands for the block spans in `spans`, in galley space: the text origin
/// is (0, 0). Code and quote bands use the left gutter beside the text, so
/// their rects may begin left of 0; they stay inside the page padding.
/// `tables` is the column geometry [`super::layout::align_tables`] laid out for
/// the same text: the table lines come from it, not from the drawn glyphs.
pub fn bands(
    galley: &Galley,
    spans: &[Span],
    width: f32,
    tokens: &Tokens,
    tables: &[TableColumns],
) -> Vec<Band> {
    let mut bands = front_matter_bands(galley, spans, width, tokens);
    bands.extend(code_bands(galley, spans, width, tokens));
    bands.extend(quote_bands(galley, spans, width, tokens));
    let mut cursor = ByteCursor::new(galley.text());
    for span in spans {
        if !(span.style.thematic_break || span.style.list_marker || span.style.task.is_some()) {
            continue;
        }
        let Some((rect, start)) =
            span_rect_and_start(galley, &mut cursor, span.range.clone(), width)
        else {
            continue;
        };
        for kind in kinds(span.style).into_iter().flatten() {
            match kind {
                Kind::CodeBlock | Kind::BlockQuote => {}
                Kind::ListBullet => bands.extend(bullet(galley, &span.range, start, rect)),
                Kind::TaskBox { checked } => {
                    bands.extend(task_box(start, galley, rect, checked));
                }
                _ => bands.push(Band { kind, rect }),
            }
        }
    }
    bands.extend(heading_rule_bands(galley, spans, width));
    bands.extend(table(galley, spans, width, tables));
    bands.extend(inline_code_bands(galley, spans));
    bands
}

/// Subtle bottom divider bands for H1 headings, one per heading block.
fn heading_rule_bands(galley: &Galley, spans: &[Span], width: f32) -> Vec<Band> {
    let mut cursor = ByteCursor::new(galley.text());
    let mut rects: Vec<Rect> = spans
        .iter()
        .filter(|span| span.style.heading == Some(1) && !span.style.marker)
        .filter_map(|span| span_rect_with(galley, &mut cursor, span.range.clone(), width))
        .collect();
    rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let mut bands: Vec<Band> = Vec::new();
    for rect in rects {
        if let Some(last) = bands
            .last_mut()
            .filter(|band| rect.top() <= band.rect.bottom() + 0.5)
        {
            last.rect.max.y = last.rect.max.y.max(rect.bottom());
            continue;
        }
        bands.push(Band {
            kind: Kind::HeadingRule,
            rect,
        });
    }
    bands
}

/// Rounded pill bands for inline code spans outside code blocks and tables.
fn inline_code_bands(galley: &Galley, spans: &[Span]) -> Vec<Band> {
    let mut cursor = ByteCursor::new(galley.text());
    let mut bands = Vec::new();
    let mut row_idx = 0usize;
    let mut row_start = 0usize;
    for span in spans.iter().filter(|span| {
        span.style.inline_code
            && !span.style.marker
            && !span.style.table_cell
            && !span.style.code_block
            && !span.style.front_matter
    }) {
        let Some(start) = cursor.char_at(span.range.start) else {
            continue;
        };
        let Some(end) = cursor.char_at(span.range.end) else {
            continue;
        };
        if end <= start {
            continue;
        }
        if start < row_start {
            row_idx = 0;
            row_start = 0;
        }
        while row_idx < galley.rows.len() {
            let row = &galley.rows[row_idx];
            let next_start = row_start + row.glyphs.len() + usize::from(row.ends_with_newline);
            if next_start <= start {
                row_start = next_start;
                row_idx += 1;
            } else {
                break;
            }
        }
        let mut idx = row_idx;
        let mut cur_start = row_start;
        while idx < galley.rows.len() {
            let row = &galley.rows[idx];
            let row_glyph_end = cur_start + row.glyphs.len();
            let ov_start = start.max(cur_start);
            let ov_end = end.min(row_glyph_end);
            if ov_start < ov_end {
                let g_start = ov_start - cur_start;
                let g_end = ov_end - cur_start;
                let first = &row.glyphs[g_start];
                let last = &row.glyphs[g_end - 1];
                let x_min = first.pos.x;
                let x_max = last.pos.x + last.advance_width;
                if x_max > x_min {
                    let pad_x = 3.0_f32;
                    let min_gap = 1.5_f32;
                    let is_visible_neighbor = |g: &&eframe::egui::epaint::text::Glyph| {
                        !g.chr.is_whitespace() && !(g.chr == '`' && g.advance_width <= 2.0)
                    };
                    let left = row.glyphs[..g_start]
                        .iter()
                        .rev()
                        .find(is_visible_neighbor)
                        .map_or_else(
                            || (x_min - pad_x).max(row.rect.left()),
                            |prev| {
                                let prev_right = prev.pos.x + prev.advance_width;
                                (x_min - pad_x)
                                    .max(prev_right + min_gap)
                                    .min(x_min.max(prev_right))
                            },
                        );
                    let right = row.glyphs[g_end..].iter().find(is_visible_neighbor).map_or(
                        x_max + pad_x,
                        |next| {
                            (x_max + pad_x)
                                .min(next.pos.x - min_gap)
                                .max(x_max.min(next.pos.x))
                        },
                    );
                    let mut y_top = f32::INFINITY;
                    let mut y_bot = f32::NEG_INFINITY;
                    for glyph in &row.glyphs[g_start..g_end] {
                        if glyph.font_height > 0.0 {
                            let top = glyph.pos.y - glyph.font_ascent;
                            y_top = y_top.min(top);
                            y_bot = y_bot.max(top + glyph.font_height);
                        }
                    }
                    let (top, bottom) = if y_top.is_finite() && y_bot.is_finite() {
                        let top = (y_top - 1.5).max(row.rect.top() + 2.5);
                        let bottom = (y_bot + 1.5).min(row.rect.bottom() - 2.5);
                        if top < bottom {
                            (top, bottom)
                        } else {
                            (row.rect.top() + 2.0, row.rect.bottom() - 2.0)
                        }
                    } else {
                        (row.rect.top() + 2.0, row.rect.bottom() - 2.0)
                    };
                    if right > left {
                        bands.push(Band {
                            kind: Kind::InlineCode,
                            rect: Rect::from_min_max(
                                Pos2::new(left, top),
                                Pos2::new(right, bottom),
                            ),
                        });
                    }
                }
            }
            cur_start = row_glyph_end + usize::from(row.ends_with_newline);
            if cur_start >= end {
                break;
            }
            idx += 1;
        }
    }
    bands
}

/// The horizontal room block chrome may take from the page padding: the
/// theme's gutter, capped so bands never paint outside the page.
fn band_padding(tokens: &Tokens) -> f32 {
    tokens.control.space_md.min(tokens.layout.content_pad_x)
}

/// One clean metadata card band for document-leading YAML front matter.
fn front_matter_bands(galley: &Galley, spans: &[Span], width: f32, tokens: &Tokens) -> Vec<Band> {
    let pad = band_padding(tokens);
    let mut range: Option<Range<usize>> = None;
    for span in spans.iter().filter(|span| span.style.front_matter) {
        range = Some(match range {
            Some(cur) => cur.start.min(span.range.start)..cur.end.max(span.range.end),
            None => span.range.clone(),
        });
    }
    let Some(range) = range else {
        return Vec::new();
    };
    let trimmed_end = galley.text().get(range.clone()).map_or(range.end, |s| {
        range.start + s.trim_end_matches(['\r', '\n']).len()
    });
    let mut cursor = ByteCursor::new(galley.text());
    let Some(rect) = span_rect_with(galley, &mut cursor, range.start..trimmed_end, width) else {
        return Vec::new();
    };
    vec![Band {
        kind: Kind::FrontMatter,
        rect: Rect::from_min_max(
            Pos2::new(-pad, rect.top()),
            Pos2::new(width + pad, rect.bottom()),
        ),
    }]
}

/// The code block backdrops: every row of a block, widened into the gutter so
/// the text is not flush with the background's sides. Syntax highlighting
/// splits a block into many spans, so join their row rectangles into one
/// band per block instead of letting every row round and scallop its edges.
fn code_bands(galley: &Galley, spans: &[Span], width: f32, tokens: &Tokens) -> Vec<Band> {
    let pad = band_padding(tokens);
    let mut cursor = ByteCursor::new(galley.text());
    let mut merged: Vec<Range<usize>> = Vec::new();
    for span in spans.iter().filter(|span| span.style.code_block) {
        if let Some(last) = merged
            .last_mut()
            .filter(|prev| span.range.start <= prev.end)
        {
            last.end = last.end.max(span.range.end);
        } else {
            merged.push(span.range.clone());
        }
    }
    let mut rects: Vec<Rect> = merged
        .into_iter()
        .filter_map(|range| span_rect_with(galley, &mut cursor, range, width))
        .collect();
    rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let mut bands: Vec<Band> = Vec::new();
    for rect in rects {
        if let Some(last) = bands
            .last_mut()
            .filter(|band| rect.top() <= band.rect.bottom() + 0.5)
        {
            last.rect.max.y = last.rect.max.y.max(rect.bottom());
            continue;
        }
        bands.push(Band {
            kind: Kind::CodeBlock,
            rect: Rect::from_min_max(
                Pos2::new(-pad, rect.top()),
                Pos2::new(width + pad, rect.bottom()),
            ),
        });
    }
    bands
}

/// The bars of every block quote: one per nesting level, each in the left
/// gutter, merged over consecutive rows. Deeper levels step further left;
/// levels that would leave the page padding are skipped.
fn quote_bands(galley: &Galley, spans: &[Span], width: f32, tokens: &Tokens) -> Vec<Band> {
    if !spans.iter().any(|span| span.style.block_quote) {
        return Vec::new();
    }
    let mut quoted = vec![false; galley.rows.len()];
    let mut cursor = ByteCursor::new(galley.text());
    for span in spans.iter().filter(|span| span.style.block_quote) {
        let Some(rect) = span_rect_with(galley, &mut cursor, span.range.clone(), width) else {
            continue;
        };
        let first = galley
            .rows
            .partition_point(|row| row.rect.center().y < rect.top());
        for (index, row) in galley.rows.iter().enumerate().skip(first) {
            let center = row.rect.center().y;
            if center > rect.bottom() {
                break;
            }
            quoted[index] = true;
        }
    }
    // The visual rows and the source lines behind them: a wrapped row keeps
    // its line's markers, and a lazy continuation keeps the depth above it.
    let text = galley.text();
    let source_lines: Vec<&str> = text.split('\n').collect();
    let line_depths = quote_line_depths(text, spans);
    let mut chars = text.chars();
    let mut line = 0usize;
    let mut last = 0usize;
    let mut depths = Vec::with_capacity(galley.rows.len());
    let mut row_lines = Vec::with_capacity(galley.rows.len());
    for (index, row) in galley.rows.iter().enumerate() {
        row_lines.push(line);
        let depth = line_depths.get(line).copied().unwrap_or(0);
        let depth = if quoted[index] {
            let depth = if depth == 0 { last.max(1) } else { depth };
            last = depth;
            depth
        } else {
            last = 0;
            0
        };
        depths.push(depth);
        for _ in &row.glyphs {
            chars.next();
        }
        if row.ends_with_newline {
            for ch in chars.by_ref() {
                if ch == '\n' {
                    line += 1;
                    break;
                }
            }
        }
    }

    let bar = tokens.control.border_width * 3.0;
    let step = bar + tokens.control.space_xs;
    let gutter = band_padding(tokens);
    let mut bands = Vec::new();
    for level in 0usize.. {
        let left = -(gutter + level as f32 * step);
        if left < -tokens.layout.content_pad_x {
            break;
        }
        let kind_for = |start_line: usize| {
            if level == 0
                && let Some(alert) = source_lines
                    .get(start_line)
                    .and_then(|src| parse_alert_kind(src))
            {
                Kind::Alert(alert)
            } else {
                Kind::BlockQuote
            }
        };
        let mut run: Option<(f32, f32, usize)> = None;
        for (index, depth) in depths.iter().enumerate() {
            let row = &galley.rows[index].rect;
            if *depth > level {
                run = Some(match run {
                    Some((top, _, start_line)) => (top, row.bottom(), start_line),
                    None => (row.top(), row.bottom(), row_lines[index]),
                });
            } else if let Some((top, bottom, start_line)) = run.take() {
                bands.push(Band {
                    kind: kind_for(start_line),
                    rect: Rect::from_min_max(Pos2::new(left, top), Pos2::new(width, bottom)),
                });
            }
        }
        if let Some((top, bottom, start_line)) = run {
            bands.push(Band {
                kind: kind_for(start_line),
                rect: Rect::from_min_max(Pos2::new(left, top), Pos2::new(width, bottom)),
            });
        }
    }
    bands
}

/// Parses a GFM alert marker (`> [!NOTE]`, etc.) at the start of a blockquote.
fn parse_alert_kind(line: &str) -> Option<AlertKind> {
    let stripped = line.trim_start().strip_prefix('>')?.trim();
    if stripped.eq_ignore_ascii_case("[!NOTE]") {
        Some(AlertKind::Note)
    } else if stripped.eq_ignore_ascii_case("[!TIP]") {
        Some(AlertKind::Tip)
    } else if stripped.eq_ignore_ascii_case("[!IMPORTANT]") {
        Some(AlertKind::Important)
    } else if stripped.eq_ignore_ascii_case("[!WARNING]") {
        Some(AlertKind::Warning)
    } else if stripped.eq_ignore_ascii_case("[!CAUTION]") {
        Some(AlertKind::Caution)
    } else {
        None
    }
}

/// How many quote markers open each line of `text`, read from the quote
/// marker spans so a `>` inside quoted code is not mistaken for a marker.
fn quote_line_depths(text: &str, spans: &[Span]) -> Vec<usize> {
    let breaks: Vec<usize> = text.match_indices('\n').map(|(at, _)| at).collect();
    let mut depths = vec![0usize; breaks.len() + 1];
    for span in spans
        .iter()
        .filter(|span| span.style.block_quote && span.style.marker)
    {
        let Some(slice) = text.get(span.range.clone()) else {
            continue;
        };
        for (offset, _) in slice.match_indices('>') {
            let line = breaks.partition_point(|&newline| newline < span.range.start + offset);
            depths[line] += 1;
        }
    }
    depths
}

/// A table row as the layout sees it.
struct TableRow {
    rect: Rect,
    header: bool,
    /// The source line the row is on.
    line: usize,
    /// Whether the row's text ran over more than one visual line.
    wrapped: bool,
    /// Runs of cell spans on the row, in column order. Contiguous spans
    /// belong to the same cell.
    cells: Vec<Range<usize>>,
}

/// A table's chrome: the background of its header, the lines between its
/// columns, and the inline code inside its cells.
fn table(galley: &Galley, spans: &[Span], width: f32, tables: &[TableColumns]) -> Vec<Band> {
    let text = galley.text();
    let mut cursor = ByteCursor::new(text);
    let mut line_byte = 0usize;
    let mut line_count = 0usize;
    let mut rows: Vec<TableRow> = Vec::new();
    for span in spans {
        if !(span.style.table_header || span.style.table_cell) {
            continue;
        }
        let Some(rect) = span_rect_with(galley, &mut cursor, span.range.clone(), width) else {
            continue;
        };
        if span.range.start >= line_byte {
            line_count += text[line_byte..span.range.start].matches('\n').count();
        } else {
            line_count = text[..span.range.start].matches('\n').count();
        }
        line_byte = span.range.start;
        let line = line_count;
        let row = match rows.last_mut() {
            Some(row) if (row.rect.top() - rect.top()).abs() < 0.5 => row,
            _ => {
                rows.push(TableRow {
                    rect,
                    header: false,
                    line,
                    wrapped: false,
                    cells: Vec::new(),
                });
                rows.last_mut().expect("the row was just pushed")
            }
        };
        row.rect.max.y = row.rect.max.y.max(rect.bottom());
        row.header |= span.style.table_header;
        if span.style.table_cell {
            match row.cells.last_mut() {
                Some(cell) if cell.end == span.range.start => cell.end = span.range.end,
                _ => row.cells.push(span.range.clone()),
            }
        }
    }

    // A wrapped row continues at the left margin, outside every column, so its
    // column lines are skipped: they would run straight through the text. A
    // wrapped source line shows up either as a row whose rect covers several
    // visual lines or as several rows sharing one source line.
    for index in 0..rows.len() {
        let (top, bottom) = (rows[index].rect.top(), rows[index].rect.bottom());
        let lines = galley
            .rows
            .iter()
            .filter(|line| line.rect.top() < bottom - 0.5 && line.rect.bottom() > top + 0.5)
            .count();
        let line = rows[index].line;
        let shared = (index > 0 && rows[index - 1].line == line)
            || rows.get(index + 1).is_some_and(|next| next.line == line);
        rows[index].wrapped = lines > 1 || shared;
    }

    // Rows of one table are contiguous; a blank line between them splits.
    let mut bands = Vec::new();
    let mut group: Vec<&TableRow> = Vec::new();
    for row in &rows {
        if let Some(last) = group.last()
            && row.rect.top() > last.rect.bottom() + 0.5
        {
            bands.extend(table_chrome(&group, table_columns(tables, &group)));
            group.clear();
        }
        group.push(row);
    }
    bands.extend(table_chrome(&group, table_columns(tables, &group)));
    bands
}

/// The geometry of the table a group of rows belongs to: the one whose cell
/// lines overlap the group's.
fn table_columns<'a>(tables: &'a [TableColumns], rows: &[&TableRow]) -> Option<&'a TableColumns> {
    let first = rows.first()?.line;
    let last = rows.last()?.line;
    tables
        .iter()
        .find(|table| table.first_line <= last && first <= table.last_line)
}

/// One table's chrome: the background of its header and the lines between
/// its columns, each at the x the column geometry gives it.
fn table_chrome(rows: &[&TableRow], columns: Option<&TableColumns>) -> Vec<Band> {
    if rows.is_empty() {
        return Vec::new();
    }
    let mut bands = Vec::new();
    // The header's background is the height of the header row alone: the
    // delimiter row under it belongs to the table, not to the header, so
    // the header reads as a band and not as a box of its own.
    if let Some(row) = rows.iter().find(|row| row.header && !row.cells.is_empty()) {
        bands.push(Band {
            kind: Kind::TableHeader,
            rect: row.rect,
        });
    }
    // The lines sit between the column boxes, not between the glyphs: each
    // column has a definite x range, so the line exists even when a column is
    // empty or the window squeezes the cells together. A wrapped row breaks
    // the run, because its continuation belongs to no column.
    if let Some(columns) = columns {
        let mut runs: Vec<(f32, f32)> = Vec::new();
        let mut run: Option<(f32, f32)> = None;
        for row in rows {
            if row.wrapped {
                runs.extend(run.take());
            } else {
                let start = run.map_or(row.rect.top(), |run| run.0);
                run = Some((start, row.rect.bottom()));
            }
        }
        runs.extend(run);
        for (run_top, run_bottom) in runs {
            for column in 0..columns.starts.len().saturating_sub(1) {
                let Some(x) = columns.separator(column) else {
                    continue;
                };
                bands.push(Band {
                    kind: Kind::TableColumn,
                    rect: Rect::from_min_max(Pos2::new(x, run_top), Pos2::new(x, run_bottom)),
                });
            }
        }
    }
    bands
}

/// The dot of a bullet list marker, at the start of its text. Ordered list
/// numbers stay as text, so they get no band.
fn bullet(galley: &Galley, range: &Range<usize>, start: usize, row: Rect) -> Option<Band> {
    if !galley
        .text()
        .get(range.clone())?
        .starts_with(['-', '*', '+'])
    {
        return None;
    }
    let x = galley.pos_from_ccursor(CCursor::new(start)).left();
    Some(Band {
        kind: Kind::ListBullet,
        rect: Rect::from_min_size(Pos2::new(x, row.top()), vec2(0.0, row.height())),
    })
}

/// The checkbox of a task item, at the start of its hidden marker.
fn task_box(start: usize, galley: &Galley, row: Rect, checked: bool) -> Option<Band> {
    let x = galley.pos_from_ccursor(CCursor::new(start)).left();
    Some(Band {
        kind: Kind::TaskBox { checked },
        rect: Rect::from_min_size(Pos2::new(x, row.top()), vec2(0.0, row.height())),
    })
}

/// Paints `bands` behind text drawn at `origin`; in focus mode the chrome off
/// `caret_line` fades with the text.
pub fn paint(ui: &Ui, origin: Pos2, bands: &[Band], tokens: &Tokens, caret_line: Option<Rect>) {
    let painter = ui.painter();
    let colors = &tokens.colors;
    let caret_line = caret_line.map(|line| line.translate(origin.to_vec2()));
    for band in bands {
        let rect = band.rect.translate(origin.to_vec2());
        let faded = caret_line.is_some_and(|line| !line.intersects(rect));
        let tint = |color: Color32| {
            if faded {
                color.lerp_to_gamma(style::color(colors.surface), 0.7)
            } else {
                color
            }
        };
        match band.kind {
            Kind::CodeBlock => {
                // Rounded 8px corners and a crisp hairline border kept inside
                // the block's galley rows so adjacent lines are never covered.
                let rounding = Rounding::same(tokens.control.radius_medium);
                painter.rect_filled(rect, rounding, tint(style::color(colors.code_bg)));
                painter.rect_stroke(
                    rect,
                    rounding,
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.border)),
                    ),
                );
            }
            Kind::FrontMatter => {
                let rounding = Rounding::same(tokens.control.radius_medium);
                painter.rect_filled(
                    rect,
                    rounding,
                    tint(style::color(colors.bg.mix(colors.surface_alt, 0.55))),
                );
                painter.rect_stroke(
                    rect,
                    rounding,
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.border)),
                    ),
                );
                let accent_bar = Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() + tokens.control.space_xs),
                    Pos2::new(rect.left() + 3.0, rect.bottom() - tokens.control.space_xs),
                );
                painter.rect_filled(
                    accent_bar,
                    Rounding::same(1.5),
                    tint(style::color(colors.accent.mix(colors.border, 0.55))),
                );
                painter.text(
                    Pos2::new(
                        rect.right() - tokens.control.space_sm,
                        rect.top() + tokens.control.space_xs,
                    ),
                    Align2::RIGHT_TOP,
                    "YAML",
                    FontId::monospace((tokens.typography.caption * 0.9).max(9.0)),
                    tint(style::color(colors.text_tertiary)),
                );
            }
            Kind::BlockQuote => {
                let pad = band_padding(tokens);
                if (band.rect.left() + pad).abs() < 0.5 {
                    let bg = Rect::from_min_max(
                        Pos2::new(rect.left(), rect.top() - tokens.control.space_xs),
                        Pos2::new(rect.right() + pad, rect.bottom() + tokens.control.space_xs),
                    );
                    painter.rect_filled(
                        bg,
                        Rounding::same(tokens.control.radius_small),
                        tint(style::color(colors.quote_bg)),
                    );
                }
                let bar = Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() - 2.0),
                    Pos2::new(rect.left() + 3.0, rect.bottom() + 2.0),
                );
                painter.rect_filled(
                    bar,
                    Rounding::same(1.5),
                    tint(style::color(colors.border_strong)),
                );
            }
            Kind::Alert(alert) => {
                let accent_rgba = match alert {
                    AlertKind::Note => colors.accent,
                    AlertKind::Tip => colors.success,
                    AlertKind::Important => colors.accent_active,
                    AlertKind::Warning => colors.warning,
                    AlertKind::Caution => colors.error,
                };
                let pad = band_padding(tokens);
                let bg = Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() - tokens.control.space_xs),
                    Pos2::new(rect.right() + pad, rect.bottom() + tokens.control.space_xs),
                );
                painter.rect_filled(
                    bg,
                    Rounding::same(tokens.control.radius_small),
                    tint(style::color(colors.bg.mix(accent_rgba, 0.07))),
                );
                let bar = Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() - 2.0),
                    Pos2::new(rect.left() + 3.0, rect.bottom() + 2.0),
                );
                painter.rect_filled(bar, Rounding::same(1.5), tint(style::color(accent_rgba)));
            }
            Kind::HeadingRule => {
                painter.hline(
                    rect.x_range(),
                    rect.bottom() + 6.0,
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.divider)),
                    ),
                );
            }
            Kind::InlineCode => {
                painter.rect_filled(
                    rect,
                    Rounding::same(4.0),
                    tint(style::color(colors.inline_code_bg)),
                );
            }
            Kind::ThematicBreak => {
                painter.hline(
                    rect.x_range(),
                    rect.center().y,
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.divider)),
                    ),
                );
            }
            Kind::TableHeader => {
                painter.rect_filled(
                    rect,
                    Rounding::ZERO,
                    tint(style::color(colors.table_header)),
                );
                painter.hline(
                    rect.x_range(),
                    rect.bottom(),
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.border)),
                    ),
                );
            }
            Kind::TableColumn => {
                // Horizontal-only table aesthetic: column bands remain in
                // `bands()` for alignment geometry tests without heavy grids.
            }
            Kind::ListBullet => {
                // The layout reserves `space_lg` for the marker's room; the
                // dot sits in the middle of it, where the `-` used to be.
                let radius = tokens.typography.body * 0.135;
                painter.circle_filled(
                    Pos2::new(
                        rect.left() + tokens.control.space_xs + radius,
                        rect.center().y,
                    ),
                    radius,
                    tint(style::color(colors.text_muted)),
                );
            }
            Kind::TaskBox { checked } => {
                // Crisp 14px rounded square centered in the marker room, with
                // breathing room before the item label.
                let size = (tokens.typography.body * 0.875).round();
                let room = tokens.control.space_lg + tokens.control.space_xs;
                let rect = Rect::from_center_size(
                    Pos2::new(rect.left() + (room - 3.0) / 2.0, rect.center().y),
                    vec2(size, size),
                );
                let rounding = Rounding::same(3.5);
                let width = tokens.control.border_width * 1.5;
                if checked {
                    painter.rect_filled(rect, rounding, tint(style::color(colors.accent)));
                    // A check mark in the page's own color, on the accent.
                    let inset = rect.shrink(rect.width() * 0.25);
                    let pen = Stroke::new(width, tint(style::color(colors.on_accent)));
                    let low = Pos2::new(inset.left(), inset.center().y + 0.3);
                    let corner = Pos2::new(inset.center().x - 0.5, inset.bottom());
                    painter.line_segment([low, corner], pen);
                    painter.line_segment([corner, Pos2::new(inset.right(), inset.top())], pen);
                } else {
                    painter.rect_stroke(
                        rect,
                        rounding,
                        Stroke::new(width, tint(style::color(colors.text_muted))),
                    );
                }
            }
        }
    }
}

/// The band kinds a span calls for, in painting order (later kinds draw on
/// top, so a quote's bar stays visible on a code block inside it).
///
/// The table's header and its columns are not among them: they are drawn
/// from the table's own geometry, where the cells and their columns are
/// known.
fn kinds(style: Style) -> [Option<Kind>; 5] {
    [
        style.code_block.then_some(Kind::CodeBlock),
        style.block_quote.then_some(Kind::BlockQuote),
        style.thematic_break.then_some(Kind::ThematicBreak),
        style.list_marker.then_some(Kind::ListBullet),
        style.task.map(|checked| Kind::TaskBox { checked }),
    ]
}

/// One fenced code block's source range, optional language tag, and inner body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FencedCodeBlock {
    pub range: Range<usize>,
    pub language: Option<String>,
    pub code: String,
}

/// Extracts fenced code blocks (` ``` ` / ` ~~~ `) with their language label
/// and inner source body (excluding opening and closing fence lines).
pub(crate) fn fenced_code_blocks(text: &str, spans: &[Span]) -> Vec<FencedCodeBlock> {
    let mut merged: Vec<Range<usize>> = Vec::new();
    let mut open_fence: Option<(char, usize)> = None;
    for span in spans.iter().filter(|span| span.style.code_block) {
        let mut closed = false;
        let should_merge = merged.last().is_some_and(|prev| {
            if span.range.start <= prev.end {
                return true;
            }
            // pulldown-cmark leaves the newline before a closing fence outside
            // the span; merge that closing fence back into its opening block.
            if let Some((fence_ch, fence_len)) = open_fence
                && let Some(gap) = text.get(prev.end..span.range.start)
                && matches!(gap, "\n" | "\r\n")
                && let Some(piece) = text.get(span.range.clone())
            {
                let t = piece.trim_start();
                let n = t.chars().take_while(|c| *c == fence_ch).count();
                if n >= fence_len && t[n..].chars().all(char::is_whitespace) {
                    closed = true;
                    return true;
                }
            }
            false
        });
        if should_merge {
            if let Some(last) = merged.last_mut() {
                last.end = last.end.max(span.range.end);
            }
            if closed {
                open_fence = None;
            }
        } else {
            open_fence = text.get(span.range.clone()).and_then(|piece| {
                let first = piece.split('\n').next().unwrap_or(piece).trim_start();
                let ch = first.chars().next().filter(|c| *c == '`' || *c == '~')?;
                let len = first.chars().take_while(|c| *c == ch).count();
                (len >= 3).then_some((ch, len))
            });
            merged.push(span.range.clone());
        }
    }
    let mut blocks = Vec::new();
    for range in merged {
        let Some(slice) = text.get(range.clone()) else {
            continue;
        };
        let (first_line, rest) = match slice.find('\n') {
            Some(nl) => (&slice[..nl], &slice[nl + 1..]),
            None => (slice, ""),
        };
        let trimmed = first_line.trim_start();
        let Some(fence_ch) = trimmed.chars().next().filter(|ch| *ch == '`' || *ch == '~') else {
            continue;
        };
        let fence_len = trimmed.chars().take_while(|ch| *ch == fence_ch).count();
        if fence_len < 3 {
            continue;
        }
        let language = fence_language(first_line).map(str::to_owned);
        let mut body = rest;
        let without_trailing_nl = body.strip_suffix('\n').unwrap_or(body);
        let without_trailing_cr = without_trailing_nl
            .strip_suffix('\r')
            .unwrap_or(without_trailing_nl);
        let (before_last, last_line) = match without_trailing_cr.rfind('\n') {
            Some(nl) => (&without_trailing_cr[..=nl], &without_trailing_cr[nl + 1..]),
            None => ("", without_trailing_cr),
        };
        let last_trim = last_line.trim_start();
        let close_len = last_trim.chars().take_while(|ch| *ch == fence_ch).count();
        let is_closing =
            close_len >= fence_len && last_trim[close_len..].chars().all(char::is_whitespace);
        if is_closing {
            body = before_last;
        }
        let code = body.strip_suffix('\n').unwrap_or(body);
        let code = code.strip_suffix('\r').unwrap_or(code).to_owned();
        blocks.push(FencedCodeBlock {
            range,
            language,
            code,
        });
    }
    blocks
}

const CODE_LANGUAGES: &[&str] = &[
    "",
    "rust",
    "python",
    "javascript",
    "typescript",
    "bash",
    "powershell",
    "json",
    "yaml",
    "toml",
    "sql",
    "html",
    "css",
    "c",
    "cpp",
    "go",
    "java",
    "markdown",
];

/// The result of rewriting a fenced code block's opening line.
pub(crate) struct FenceRewrite {
    /// The whole text after the rewrite.
    pub text: String,
    /// The rewritten opening line without its line ending.
    pub line: Range<usize>,
    /// Character count of the old opening line.
    pub old_chars: usize,
    /// Character count of the new opening line.
    pub new_chars: usize,
}

/// Rewrites the language tag on a fenced code block's opening line.
pub(crate) fn rewrite_fence_language(
    text: &str,
    block_start: usize,
    new_lang: &str,
) -> Option<FenceRewrite> {
    if block_start > text.len() || !text.is_char_boundary(block_start) {
        return None;
    }
    let tail = &text[block_start..];
    let raw_len = tail.find('\n').unwrap_or(tail.len());
    let line_end = block_start + tail[..raw_len].strip_suffix('\r').map_or(raw_len, str::len);
    let line = &text[block_start..line_end];
    let indent_len = line.len() - line.trim_start().len();
    let after_indent = &line[indent_len..];
    let fence_ch = after_indent
        .chars()
        .next()
        .filter(|ch| *ch == '`' || *ch == '~')?;
    let fence_len = after_indent
        .chars()
        .take_while(|ch| *ch == fence_ch)
        .count();
    if fence_len < 3 {
        return None;
    }
    let indent = &line[..indent_len];
    let fence: String = std::iter::repeat_n(fence_ch, fence_len).collect();
    let replacement = format!("{indent}{fence}{}", new_lang.trim());
    let old_chars = line.chars().count();
    let new_chars = replacement.chars().count();
    let mut out = text.to_owned();
    out.replace_range(block_start..line_end, &replacement);
    Some(FenceRewrite {
        text: out,
        line: block_start..line_end,
        old_chars,
        new_chars,
    })
}

/// Draws top-right controls on each fenced code block: a clickable language
/// picker chip and a hover-revealed Copy button that flashes `copied_label`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn code_block_controls(
    ui: &mut Ui,
    scope: eframe::egui::Id,
    origin: Pos2,
    galley: &Galley,
    spans: &[Span],
    width: f32,
    tokens: &Tokens,
    copy_label: &str,
    copied_label: &str,
    plain_label: &str,
    lang_hint: &str,
    readonly: bool,
) -> Option<(usize, String)> {
    let text = galley.text();
    let mut cursor = ByteCursor::new(text);
    let font = FontId::monospace(tokens.typography.caption);
    let pad = band_padding(tokens);
    let inset = tokens.control.space_sm.min(pad);
    let padding = tokens.control.space_xs;
    let now = ui.input(|input| input.time);
    let hover_pos = ui.ctx().pointer_hover_pos();
    let mut chosen = None;

    for block in fenced_code_blocks(text, spans) {
        let Some(row) = span_rect_with(galley, &mut cursor, block.range.clone(), width) else {
            continue;
        };
        let block_screen = row.translate(origin.to_vec2()).expand2(vec2(pad, 0.0));
        let copied_id = scope.with(("code-copied", block.range.start));
        let just_copied = ui
            .ctx()
            .data(|data| data.get_temp::<f64>(copied_id))
            .is_some_and(|at| now - at < 1.5);
        if just_copied {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
        let copied_t = ui.ctx().animate_bool_with_time_and_easing(
            scope.with(("code-copied-motion", block.range.start)),
            just_copied,
            tokens.motion.normal,
            eframe::egui::emath::easing::cubic_out,
        );
        let block_hovered = hover_pos.is_some_and(|pos| block_screen.contains(pos));
        let top = origin.y + row.top() + tokens.control.space_xs;
        let mut cursor_right = origin.x + width + pad - inset;

        if block_hovered || copied_t > 0.0 {
            let showing_copied = just_copied || (!block_hovered && copied_t > 0.0);
            let label = if showing_copied {
                copied_label
            } else {
                copy_label
            };
            let text_size = ui.fonts(|fonts| {
                fonts
                    .layout_no_wrap(label.to_owned(), font.clone(), Color32::PLACEHOLDER)
                    .size()
            });
            let chip_size = vec2(text_size.x + padding * 2.0, text_size.y + padding * 2.0);
            let copy_rect =
                Rect::from_min_size(Pos2::new(cursor_right - chip_size.x, top), chip_size);
            let copy_id = scope.with(("code-copy", block.range.start));
            let response = ui
                .interact(copy_rect, copy_id, eframe::egui::Sense::click())
                .on_hover_cursor(eframe::egui::CursorIcon::PointingHand);
            let alpha = if block_hovered { 1.0 } else { copied_t };
            let bg = if response.hovered() {
                style::color(tokens.colors.surface_alt)
            } else {
                style::color(tokens.colors.inline_code_bg)
            };
            let fg = if showing_copied {
                style::color(tokens.colors.accent_text)
            } else if response.hovered() {
                style::color(tokens.colors.text)
            } else {
                style::color(tokens.colors.text_muted)
            };
            ui.painter()
                .rect_filled(copy_rect, Rounding::same(4.0), style::fade_color(bg, alpha));
            ui.painter().text(
                copy_rect.center(),
                Align2::CENTER_CENTER,
                label,
                font.clone(),
                style::fade_color(fg, alpha),
            );
            if response.clicked() {
                ui.ctx().copy_text(block.code.clone());
                ui.ctx().data_mut(|data| data.insert_temp(copied_id, now));
            }
            cursor_right = copy_rect.left() - tokens.control.space_xs;
        }

        let current_lang = block.language.as_deref().unwrap_or("");
        if block.language.is_some() || (!readonly && block_hovered) {
            let display = if current_lang.is_empty() {
                plain_label
            } else {
                current_lang
            };
            let color = style::color(tokens.colors.text_muted);
            let size = ui.fonts(|fonts| {
                fonts
                    .layout_no_wrap(display.to_owned(), font.clone(), color)
                    .size()
            });
            let chip_size = vec2(size.x + padding * 2.0, size.y + padding * 2.0);
            let chip = Rect::from_min_size(Pos2::new(cursor_right - chip_size.x, top), chip_size);
            if readonly {
                ui.painter().rect_filled(
                    chip,
                    Rounding::same(4.0),
                    style::color(tokens.colors.inline_code_bg),
                );
                ui.painter().text(
                    chip.center(),
                    Align2::CENTER_CENTER,
                    display,
                    font.clone(),
                    color,
                );
            } else {
                let lang_id = scope.with(("code-lang", block.range.start));
                let popup_id = scope.with(("code-lang-popup", block.range.start));
                let lang_resp = ui
                    .interact(chip, lang_id, eframe::egui::Sense::click())
                    .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
                    .on_hover_text(lang_hint);
                let bg = if lang_resp.hovered() {
                    style::color(tokens.colors.surface_alt)
                } else {
                    style::color(tokens.colors.inline_code_bg)
                };
                let fg = if lang_resp.hovered() {
                    style::color(tokens.colors.text)
                } else {
                    color
                };
                ui.painter().rect_filled(chip, Rounding::same(4.0), bg);
                ui.painter().text(
                    chip.center(),
                    Align2::CENTER_CENTER,
                    display,
                    font.clone(),
                    fg,
                );
                if lang_resp.clicked() {
                    ui.memory_mut(|memory| memory.toggle_popup(popup_id));
                }
                eframe::egui::popup_below_widget(
                    ui,
                    popup_id,
                    &lang_resp,
                    eframe::egui::PopupCloseBehavior::CloseOnClick,
                    |ui| {
                        ui.set_min_width(132.0);
                        eframe::egui::ScrollArea::vertical()
                            .max_height(220.0)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for &candidate in CODE_LANGUAGES {
                                    let label = if candidate.is_empty() {
                                        plain_label
                                    } else {
                                        candidate
                                    };
                                    let selected = current_lang.eq_ignore_ascii_case(candidate);
                                    if ui.selectable_label(selected, label).clicked() {
                                        chosen = Some((block.range.start, candidate.to_owned()));
                                    }
                                }
                            });
                    },
                );
            }
        }
    }
    chosen
}

/// The chip a code block's language label sits in: a small box in the top
/// right corner of the block, inset from its edge and padded around the
/// label, so it reads as a label and not as stray text.
#[cfg(test)]
fn language_chip(row: Rect, width: f32, tokens: &Tokens, size: eframe::egui::Vec2) -> Rect {
    let pad = band_padding(tokens);
    let inset = tokens.control.space_sm.min(pad);
    let padding = tokens.control.space_xs;
    // The block's backdrop reaches into the gutter on both sides, so its
    // corner is further out than the text's.
    let right = width + pad - inset;
    let top = row.top() + tokens.control.space_xs;
    Rect::from_min_size(
        Pos2::new(right - size.x - padding * 2.0, top),
        vec2(size.x + padding * 2.0, size.y + padding * 2.0),
    )
}

/// The language of a fence line: "```rust" gives "rust".
fn fence_language(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let rest = line
        .strip_prefix("```")
        .or_else(|| line.strip_prefix("~~~"))?;
    rest.split_whitespace().next()
}

/// Incremental byte-offset-to-char-index cursor so ordered spans avoid
/// rescanning from byte 0 on every call.
struct ByteCursor<'a> {
    text: &'a str,
    byte: usize,
    ch: usize,
}

impl<'a> ByteCursor<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            byte: 0,
            ch: 0,
        }
    }

    fn char_at(&mut self, byte: usize) -> Option<usize> {
        if byte > self.text.len() || !self.text.is_char_boundary(byte) {
            return None;
        }
        if byte >= self.byte {
            self.ch += self.text[self.byte..byte].chars().count();
        } else {
            self.ch = self.text[..byte].chars().count();
        }
        self.byte = byte;
        Some(self.ch)
    }
}

/// The full-width rectangle covering the rows of a byte range, or `None` when
/// the range is empty or off the text.
fn span_rect_with(
    galley: &Galley,
    cursor: &mut ByteCursor<'_>,
    range: Range<usize>,
    width: f32,
) -> Option<Rect> {
    span_rect_and_start(galley, cursor, range, width).map(|(rect, _)| rect)
}

fn span_rect_and_start(
    galley: &Galley,
    cursor: &mut ByteCursor<'_>,
    range: Range<usize>,
    width: f32,
) -> Option<(Rect, usize)> {
    let start = cursor.char_at(range.start)?;
    let end = cursor.char_at(range.end)?;
    if end <= start {
        return None;
    }
    let top = galley.pos_from_ccursor(CCursor::new(start)).top();
    // A cursor at the span's end sits on the next row when the span ends on a
    // line break, so measure the last covered character instead.
    let bottom = galley.pos_from_ccursor(CCursor::new(end - 1)).bottom();
    Some((
        Rect::from_min_max(Pos2::new(0.0, top), Pos2::new(width, bottom)),
        start,
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eframe::egui::text::LayoutJob;
    use eframe::egui::{Color32, Context, FontId};

    use super::*;

    const WIDTH: f32 = 600.0;

    #[test]
    fn fence_lines_name_their_language() {
        assert_eq!(fence_language("```rust"), Some("rust"));
        assert_eq!(fence_language("~~~python"), Some("python"));
        assert_eq!(fence_language("  ``` js"), Some("js"));
        assert_eq!(fence_language("```"), None);
        assert_eq!(fence_language("plain text"), None);
    }

    fn galley(text: &str) -> Arc<Galley> {
        let context = Context::default();
        // Fonts only exist after the context has run once.
        let _ = context.run(Default::default(), |_| {});
        let job = LayoutJob::simple(
            text.to_owned(),
            FontId::monospace(14.0),
            Color32::BLACK,
            WIDTH,
        );
        context.fonts(|fonts| fonts.layout_job(job))
    }

    fn tokens() -> Tokens {
        Tokens::light()
    }

    fn row_height(galley: &Galley) -> f32 {
        galley.rows[0].rect.height()
    }

    fn span(text: &str, needle: &str, style: Style) -> Span {
        let start = text.find(needle).expect("needle in text");
        Span {
            range: start..start + needle.len(),
            style,
        }
    }

    fn code_block() -> Style {
        Style {
            code_block: true,
            ..Style::default()
        }
    }

    fn quote() -> Style {
        Style {
            block_quote: true,
            ..Style::default()
        }
    }

    fn quote_marker() -> Style {
        Style {
            block_quote: true,
            marker: true,
            ..Style::default()
        }
    }

    /// Each character's laid-out horizontal extent, parallel to `text.chars()`;
    /// line breaks have no glyph. Test-only now: the table lines come from the
    /// column geometry, and this is how a test checks they clear the glyphs.
    fn glyph_bounds(galley: &Galley) -> Vec<Option<(f32, f32)>> {
        let mut glyphs = galley.rows.iter().flat_map(|row| row.glyphs.iter());
        galley
            .text()
            .chars()
            .map(|chr| {
                if chr == '\n' {
                    None
                } else {
                    glyphs
                        .next()
                        .map(|glyph| (glyph.pos.x, glyph.pos.x + glyph.advance_width))
                }
            })
            .collect()
    }

    /// The horizontal extent of the laid-out glyphs of `range`.
    fn cell_bounds(
        text: &str,
        glyphs: &[Option<(f32, f32)>],
        range: &Range<usize>,
    ) -> Option<(f32, f32)> {
        let start = text.get(..range.start)?.chars().count();
        let end = text.get(..range.end)?.chars().count();
        let mut left = f32::INFINITY;
        let mut right = f32::NEG_INFINITY;
        for (x0, x1) in glyphs.get(start..end)?.iter().flatten() {
            left = left.min(*x0);
            right = right.max(*x1);
        }
        (left <= right).then_some((left, right))
    }

    #[test]
    fn no_block_spans_no_bands() {
        let text = "plain words\n";
        assert!(bands(&galley(text), &[], WIDTH, &tokens(), &[]).is_empty());
        let inline = Style {
            strong: true,
            ..Style::default()
        };
        assert!(
            bands(
                &galley(text),
                &[span(text, "words", inline)],
                WIDTH,
                &tokens(),
                &[]
            )
            .is_empty()
        );
    }

    #[test]
    fn code_block_band_covers_all_of_its_rows() {
        let text = "intro\n\n```rust\nfn main() {}\n```\n\noutro\n";
        let block = "```rust\nfn main() {}\n```";
        let galley = galley(text);
        let bands = bands(
            &galley,
            &[span(text, block, code_block())],
            WIDTH,
            &tokens(),
            &[],
        );
        assert_eq!(bands.len(), 1);
        let band = &bands[0];
        assert_eq!(band.kind, Kind::CodeBlock);
        let expected = 3.0 * row_height(&galley);
        assert!(
            (band.rect.height() - expected).abs() < 0.5,
            "height {} != {expected}",
            band.rect.height()
        );
        let tokens = tokens();
        let pad = tokens.control.space_md.min(tokens.layout.content_pad_x);
        assert!(pad > 0.0);
        assert_eq!(band.rect.left(), -pad);
        assert_eq!(band.rect.right(), WIDTH + pad);
        assert!(-band.rect.left() <= tokens.layout.content_pad_x);
    }

    #[test]
    fn rows_split_by_syntax_highlighting_stay_one_code_band() {
        let text = "```rust\nlet x = 1;\nlet y = 2;\n```\n";
        let spans = [
            span(text, "```rust\n", code_block()),
            span(text, "let x = 1;\n", code_block()),
            span(text, "let y = 2;\n```\n", code_block()),
        ];
        let galley = galley(text);
        let bands = bands(&galley, &spans, WIDTH, &tokens(), &[]);
        let code: Vec<&Band> = bands
            .iter()
            .filter(|band| band.kind == Kind::CodeBlock)
            .collect();
        assert_eq!(code.len(), 1, "one backdrop for the whole block");
        let expected = 4.0 * row_height(&galley);
        assert!((code[0].rect.height() - expected).abs() < 0.5);
    }

    #[test]
    fn the_language_chip_sits_inside_the_top_right_corner() {
        let tokens = tokens();
        let row = Rect::from_min_max(Pos2::new(0.0, 10.0), Pos2::new(WIDTH, 30.0));
        let label = vec2(20.0, 16.0);
        let chip = language_chip(row, WIDTH, &tokens, label);
        let pad = tokens.control.space_md.min(tokens.layout.content_pad_x);
        assert!(chip.right() <= WIDTH + pad);
        assert!(chip.right() >= WIDTH);
        assert_eq!(chip.top(), row.top() + tokens.control.space_xs);
        // The label sits inside the chip, with room around it.
        let padding = tokens.control.space_xs;
        assert!((chip.width() - label.x - padding * 2.0).abs() < 0.01);
        assert!((chip.height() - label.y - padding * 2.0).abs() < 0.01);
    }

    #[test]
    fn span_ending_at_a_line_break_stops_on_its_row() {
        let text = "first\nsecond\n";
        let galley = galley(text);
        let bands = bands(
            &galley,
            &[span(text, "first\n", code_block())],
            WIDTH,
            &tokens(),
            &[],
        );
        let expected = row_height(&galley);
        assert!((bands[0].rect.height() - expected).abs() < 0.5);
    }

    #[test]
    fn multibyte_range_maps_to_its_rows() {
        let text = "中文一行\n第二行\n";
        let galley = galley(text);
        let bands = bands(
            &galley,
            &[span(text, "中文一行", code_block())],
            WIDTH,
            &tokens(),
            &[],
        );
        let expected = row_height(&galley);
        assert!((bands[0].rect.height() - expected).abs() < 0.5);
    }

    #[test]
    fn quote_and_code_emit_both_bands_in_painting_order() {
        let text = "> quote\n> \n> ```\n> code\n> ```\n";
        let quote = span(
            text,
            "> quote",
            Style {
                block_quote: true,
                code_block: true,
                ..Style::default()
            },
        );
        let bands = bands(&galley(text), &[quote], WIDTH, &tokens(), &[]);
        let kinds: Vec<Kind> = bands.iter().map(|band| band.kind).collect();
        assert_eq!(kinds, [Kind::CodeBlock, Kind::BlockQuote]);
    }

    #[test]
    fn quote_bars_use_the_left_gutter_and_step_for_nesting() {
        let text = "> one\n>> two\n> three\n\nplain\n";
        let spans = [
            Span {
                range: 0..2,
                style: quote_marker(),
            },
            span(text, "> one\n", quote()),
            Span {
                range: 6..9,
                style: quote_marker(),
            },
            span(text, ">> two\n", quote()),
            Span {
                range: 13..15,
                style: quote_marker(),
            },
            span(text, "> three\n", quote()),
        ];
        let galley = galley(text);
        let tokens = tokens();
        let quotes: Vec<Band> = bands(&galley, &spans, WIDTH, &tokens, &[])
            .into_iter()
            .filter(|band| band.kind == Kind::BlockQuote)
            .collect();
        assert_eq!(quotes.len(), 2, "two nesting levels have bars");
        let bar = tokens.control.border_width * 3.0;
        let step = bar + tokens.control.space_xs;
        let pad = tokens.control.space_md.min(tokens.layout.content_pad_x);
        assert_eq!(quotes[0].rect.left(), -pad);
        assert_eq!(quotes[1].rect.left(), -(pad + step));
        for band in &quotes {
            assert!(
                band.rect.left() + bar <= 0.0,
                "the bar stays left of the text"
            );
            assert!(band.rect.left() + bar >= -tokens.layout.content_pad_x);
        }
        assert_eq!(quotes[0].rect.top(), galley.rows[0].rect.top());
        assert_eq!(quotes[0].rect.bottom(), galley.rows[2].rect.bottom());
        assert_eq!(quotes[1].rect.top(), galley.rows[1].rect.top());
        assert_eq!(quotes[1].rect.bottom(), galley.rows[1].rect.bottom());
    }

    #[test]
    fn table_columns_sit_between_the_aligned_cells() {
        let text = "| 名称 | 说明 | 状态 |\n| :--- | ---: | :---: |\n| 正文 | 舒展的行距与清晰段落 | 完成 |\n| 表格 | 表头 | 检查中 |\n";
        let tokens = tokens();
        let spans = super::super::markdown::spans(text);
        let mut job = super::super::layout::job_revealing(
            text,
            &spans,
            &tokens,
            tokens.typography.body,
            WIDTH,
            &(0..0),
        );
        let context = Context::default();
        // Table headers are bold, which the app's embedded families provide.
        crate::fonts::install(&context);
        // Fonts only exist after the context has run once.
        let _ = context.run(Default::default(), |_| {});
        let tables =
            super::super::layout::align_tables(&mut job, &spans, &tokens, &|piece, format| {
                context.fonts(|fonts| {
                    fonts
                        .layout_no_wrap(piece.to_owned(), format.font_id.clone(), format.color)
                        .size()
                        .x
                })
            });
        let galley = context.fonts(|fonts| fonts.layout_job(job));
        let bands = bands(&galley, &spans, WIDTH, &tokens, &tables);
        let columns: Vec<f32> = bands
            .iter()
            .filter(|band| band.kind == Kind::TableColumn)
            .map(|band| band.rect.left())
            .collect();
        assert_eq!(columns.len(), 2, "three columns have two inner lines");
        let glyphs = glyph_bounds(&galley);
        let mut cells = 0;
        for span in spans.iter().filter(|span| span.style.table_cell) {
            let Some((left, right)) = cell_bounds(galley.text(), &glyphs, &span.range) else {
                continue;
            };
            cells += 1;
            for &x in &columns {
                assert!(
                    right <= x || x <= left,
                    "column line at {x} crosses cell {:?} at {left}..{right}",
                    span.range
                );
            }
        }
        assert!(cells >= 9, "the fixture lays out its cells");
    }

    #[test]
    fn the_inline_code_of_a_cell_has_no_background() {
        let text = "| crate | what |\n| --- | --- |\n| `app` | shell |\n";
        let tokens = tokens();
        let spans = super::super::markdown::spans(text);
        let job = super::super::layout::job_revealing(
            text,
            &spans,
            &tokens,
            tokens.typography.body,
            WIDTH,
            &(0..0),
        );
        let code = job
            .sections
            .iter()
            .find(|section| &job.text[section.byte_range.clone()] == "app")
            .expect("the cell has inline code");
        // The code of a cell is drawn as plain monospace text: a background
        // would spill over the line between the columns.
        assert_eq!(code.format.background, Color32::TRANSPARENT);
    }

    #[test]
    fn break_and_table_header_get_their_own_bands() {
        let text = "---\n\n| a | b |\n|---|---|\n";
        let spans = super::super::markdown::spans(text);
        let bands = bands(&galley(text), &spans, WIDTH, &tokens(), &[]);
        let kinds: Vec<Kind> = bands.iter().map(|band| band.kind).collect();
        // The table draws no rule of its own: the header is a band of the
        // table, not a box on top of it.
        assert_eq!(kinds, [Kind::ThematicBreak, Kind::TableHeader]);
    }

    #[test]
    fn the_header_band_covers_the_header_row_alone() {
        let text = "| a | b |\n|---|---|\n| c | d |\n";
        let spans = super::super::markdown::spans(text);
        let galley = galley(text);
        let bands = bands(&galley, &spans, WIDTH, &tokens(), &[]);
        let header: Vec<&Band> = bands
            .iter()
            .filter(|band| band.kind == Kind::TableHeader)
            .collect();
        assert_eq!(header.len(), 1, "one band for the header");
        // The delimiter row under the header is not part of it.
        let expected = row_height(&galley);
        assert!(
            (header[0].rect.height() - expected).abs() < 0.5,
            "the header covers {} rows",
            header[0].rect.height() / expected
        );
    }

    #[test]
    fn only_bullet_markers_get_a_dot() {
        let text = "a - one\n1. two\n";
        let marker = Style {
            list_marker: true,
            ..Style::default()
        };
        let bullet = span(text, "- ", marker);
        let number = span(text, "1. ", marker);
        let galley = galley(text);
        let bands = bands(&galley, &[bullet, number], WIDTH, &tokens(), &[]);
        assert_eq!(bands.len(), 1);
        assert_eq!(bands[0].kind, Kind::ListBullet);
    }

    #[test]
    fn empty_or_off_text_ranges_are_skipped() {
        let text = "abc\n";
        let galley = galley(text);
        let empty = Span {
            range: 2..2,
            style: code_block(),
        };
        assert!(bands(&galley, &[empty], WIDTH, &tokens(), &[]).is_empty());
        let past_the_end = Span {
            range: 0..99,
            style: code_block(),
        };
        assert!(bands(&galley, &[past_the_end], WIDTH, &tokens(), &[]).is_empty());
    }

    #[test]
    fn inline_code_gets_rounded_pill_band() {
        let context = Context::default();
        crate::fonts::install(&context);
        let _ = context.run(Default::default(), |_| {});
        let layout = |text: &str| {
            let job = LayoutJob::simple(
                text.to_owned(),
                FontId::monospace(14.0),
                Color32::BLACK,
                WIDTH,
            );
            context.fonts(|fonts| fonts.layout_job(job))
        };
        let text = "use `foo` here\n";
        let spans = super::super::markdown::spans(text);
        let laid_out = layout(text);
        let found: Vec<Band> = bands(&laid_out, &spans, WIDTH, &tokens(), &[])
            .into_iter()
            .filter(|band| band.kind == Kind::InlineCode)
            .collect();
        assert_eq!(found.len(), 1);
        assert!(found[0].rect.width() > 0.0);

        let table_text = "| col |\n| --- |\n| `foo` |\n";
        let table_spans = super::super::markdown::spans(table_text);
        let table_galley = layout(table_text);
        let in_table = bands(&table_galley, &table_spans, WIDTH, &tokens(), &[])
            .into_iter()
            .any(|band| band.kind == Kind::InlineCode);
        assert!(!in_table, "table cells omit inline-code pill bands");
    }

    #[test]
    fn inline_code_pills_do_not_overlap_neighbors_or_adjacent_lines() {
        let context = Context::default();
        crate::fonts::install(&context);
        let _ = context.run(Default::default(), |_| {});
        let text = "1. `/root/a.sh`\n2. `**llmsft**`（备注）\n";
        let spans = super::super::markdown::spans(text);
        let theme = tokens();
        let job = super::super::layout::job_revealing(
            text,
            &spans,
            &theme,
            16.0,
            WIDTH,
            &(text.len()..text.len()),
        );
        let laid_out = context.fonts(|fonts| fonts.layout_job(job));
        let pills: Vec<Band> = bands(&laid_out, &spans, WIDTH, &theme, &[])
            .into_iter()
            .filter(|band| band.kind == Kind::InlineCode)
            .collect();
        assert_eq!(pills.len(), 2);

        let dot1 = laid_out.rows[0]
            .glyphs
            .iter()
            .find(|g| g.chr == '.')
            .expect("list marker dot on line 1");
        assert!(
            pills[0].rect.left() >= dot1.pos.x + dot1.advance_width,
            "pill 1 ({:?}) should stay right of '.' ({})",
            pills[0].rect,
            dot1.pos.x + dot1.advance_width
        );

        let paren2 = laid_out.rows[1]
            .glyphs
            .iter()
            .find(|g| g.chr == '（')
            .expect("opening paren on line 2");
        assert!(
            pills[1].rect.right() <= paren2.pos.x,
            "pill 2 ({:?}) should stay left of '（' ({})",
            pills[1].rect,
            paren2.pos.x
        );

        assert!(
            pills[1].rect.top() - pills[0].rect.bottom() >= 5.0,
            "expected clear vertical gap between pills: {:?} vs {:?}",
            pills[0].rect,
            pills[1].rect
        );
    }

    #[test]
    fn fenced_code_blocks_extract_language_and_inner_body() {
        let text = "Intro\n\n```rust\nfn main() {}\n```\n\n~~~\nplain\n~~~\n";
        let spans = super::super::markdown::spans(text);
        let blocks = fenced_code_blocks(text, &spans);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].language.as_deref(), Some("rust"));
        assert_eq!(blocks[0].code, "fn main() {}");
        assert_eq!(blocks[1].language, None);
        assert_eq!(blocks[1].code, "plain");
    }

    #[test]
    fn gfm_alert_blockquotes_emit_alert_bands() {
        let alert_text = "> [!WARNING]\n> Watch out\n";
        let alert_spans = super::super::markdown::spans(alert_text);
        let alert_galley = galley(alert_text);
        let found = bands(&alert_galley, &alert_spans, WIDTH, &tokens(), &[]);
        assert!(
            found
                .iter()
                .any(|band| band.kind == Kind::Alert(AlertKind::Warning)),
            "expected warning alert band, got {found:?}"
        );

        let plain_text = "> Just a quote\n";
        let plain_spans = super::super::markdown::spans(plain_text);
        let plain_galley = galley(plain_text);
        let found = bands(&plain_galley, &plain_spans, WIDTH, &tokens(), &[]);
        assert!(found.iter().any(|band| band.kind == Kind::BlockQuote));
        assert!(
            !found.iter().any(|band| matches!(band.kind, Kind::Alert(_))),
            "plain blockquote should not be an alert"
        );
    }

    #[test]
    fn rewrite_fence_language_updates_adds_and_clears_language() {
        let tagged = "```rust\nfn main() {}\n```\n";
        let rewritten = rewrite_fence_language(tagged, 0, "python").expect("rewrite");
        assert_eq!(rewritten.text, "```python\nfn main() {}\n```\n");
        assert_eq!(rewritten.line, 0..7);
        assert_eq!((rewritten.old_chars, rewritten.new_chars), (7, 9));
        assert_eq!(
            rewrite_fence_language(tagged, 0, "").map(|rewrite| rewrite.text),
            Some("```\nfn main() {}\n```\n".to_owned())
        );
        let untagged = "  ~~~\nhi\n  ~~~\n";
        assert_eq!(
            rewrite_fence_language(untagged, 0, "bash").map(|rewrite| rewrite.text),
            Some("  ~~~bash\nhi\n  ~~~\n".to_owned())
        );
    }

    #[test]
    fn front_matter_emits_single_card_band() {
        let text = "---\ntitle: SodaMD\nauthor: Dev\n---\n\n# Body\n";
        let spans = super::super::markdown::spans(text);
        let galley = galley(text);
        let cards: Vec<Band> = bands(&galley, &spans, WIDTH, &tokens(), &[])
            .into_iter()
            .filter(|band| band.kind == Kind::FrontMatter)
            .collect();
        assert_eq!(cards.len(), 1);
        assert!(cards[0].rect.left() < 0.0);
        assert!(cards[0].rect.right() > WIDTH);
    }

    #[test]
    fn empty_fenced_code_block_emits_a_single_code_band() {
        for text in ["```\n\n```", "```\ncode\n\n```\n"] {
            let spans = super::super::markdown::spans(text);
            let galley = galley(text);
            let code: Vec<Band> = bands(&galley, &spans, WIDTH, &tokens(), &[])
                .into_iter()
                .filter(|band| band.kind == Kind::CodeBlock)
                .collect();
            assert_eq!(
                code.len(),
                1,
                "expected one contiguous code band for {text:?}, got {code:?}"
            );
            let last_row = galley.rows.len() - usize::from(text.ends_with('\n'));
            assert!(code[0].rect.top() <= galley.rows[0].rect.top() + 0.5);
            assert!(code[0].rect.bottom() >= galley.rows[last_row - 1].rect.bottom() - 0.5);
        }
    }

    #[test]
    fn code_block_band_does_not_overlap_following_list_item() {
        let text = "```\n\n```\n- 项目目录\n";
        let spans = super::super::markdown::spans(text);
        let galley = galley(text);
        let code: Vec<Band> = bands(&galley, &spans, WIDTH, &tokens(), &[])
            .into_iter()
            .filter(|band| band.kind == Kind::CodeBlock)
            .collect();
        assert_eq!(code.len(), 1);
        let list_row = galley.rows[3].rect;
        assert!(
            code[0].rect.bottom() <= list_row.top() + 0.01,
            "code block bottom {} overlaps list row top {}",
            code[0].rect.bottom(),
            list_row.top()
        );
    }

    #[test]
    fn h1_emits_a_heading_rule_band() {
        let text = "# Title\n\n## Subtitle\n";
        let spans = super::super::markdown::spans(text);
        let galley = galley(text);
        let rules: Vec<Band> = bands(&galley, &spans, WIDTH, &tokens(), &[])
            .into_iter()
            .filter(|band| band.kind == Kind::HeadingRule)
            .collect();
        assert_eq!(rules.len(), 1, "only H1 receives a subtle divider band");
        assert!(rules[0].rect.top() <= galley.rows[0].rect.bottom());
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn bench_decorations_code_heavy_doc() {
        let mut text = String::new();
        for i in 0..150 {
            text.push_str(&format!(
                "## Section {i}\n\n> Quote line with `inline_{i}` and **bold** text.\n\n\
                 ```rust\nfn item_{i}(value: usize) -> usize {{\n    let msg = \"hello world\";\n    if value > 0 {{ value + msg.len() }} else {{ 0 }}\n}}\n```\n\n"
            ));
        }
        let spans = super::super::syntax::highlight(&text, super::super::markdown::spans(&text));
        let galley = galley(&text);
        let tokens = tokens();
        // Warm up
        let _ = std::hint::black_box(bands(&galley, &spans, WIDTH, &tokens, &[]));
        let _ = std::hint::black_box(bands(&galley, &spans, WIDTH, &tokens, &[]));
        let mut samples_us = Vec::with_capacity(7);
        for _ in 0..7 {
            let start = std::time::Instant::now();
            let _ = std::hint::black_box(bands(&galley, &spans, WIDTH, &tokens, &[]));
            samples_us.push(start.elapsed().as_micros());
        }
        samples_us.sort_unstable();
        println!(
            "decorations_code_heavy (bytes={}, spans={}): median={} us [min={}, max={}]",
            text.len(),
            spans.len(),
            samples_us[3],
            samples_us[0],
            samples_us[6]
        );
    }
}
