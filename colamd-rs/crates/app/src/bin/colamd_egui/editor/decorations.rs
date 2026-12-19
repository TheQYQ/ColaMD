//! Block chrome painted behind the editor text.
//!
//! The editor is one `TextEdit`, so a code block or a quote cannot be its own
//! widget. Instead the block spans become bands in the galley's coordinate
//! space, painted before the text so the text stays on top.

use std::ops::Range;

use colamd_theme::Tokens;
use eframe::egui::text::CCursor;
use eframe::egui::{Align2, Color32, FontId, Galley, Pos2, Rect, Rounding, Stroke, Ui, vec2};

use super::markdown::{Span, Style};
use crate::style;

/// The kinds of block chrome the editor draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    CodeBlock,
    BlockQuote,
    ThematicBreak,
    TableHeader,
    TableRule,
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
pub fn bands(galley: &Galley, spans: &[Span], width: f32, tokens: &Tokens) -> Vec<Band> {
    let mut bands = code_bands(galley, spans, width, tokens);
    for span in spans {
        let Some(rect) = span_rect(galley, span.range.clone(), width) else {
            continue;
        };
        for kind in kinds(span.style).into_iter().flatten() {
            match kind {
                Kind::CodeBlock | Kind::BlockQuote => {}
                Kind::ListBullet => bands.extend(bullet(galley, &span.range, rect)),
                Kind::TaskBox { checked } => {
                    bands.extend(task_box(galley, &span.range, rect, checked));
                }
                _ => bands.push(Band { kind, rect }),
            }
        }
    }
    bands.extend(quote_bands(galley, spans, width, tokens));
    bands.extend(table(galley, spans, width));
    bands
}

/// The horizontal room block chrome may take from the page padding: the
/// theme's gutter, capped so bands never paint outside the page.
fn band_padding(tokens: &Tokens) -> f32 {
    tokens.control.space_md.min(tokens.layout.content_pad_x)
}

/// The code block backdrops: every row of a block, widened into the gutter so
/// the text is not flush with the background's sides. Syntax highlighting
/// splits a block into many spans, so join their row rectangles into one
/// band per block instead of letting every row round and scallop its edges.
fn code_bands(galley: &Galley, spans: &[Span], width: f32, tokens: &Tokens) -> Vec<Band> {
    let pad = band_padding(tokens);
    let mut rects: Vec<Rect> = spans
        .iter()
        .filter(|span| span.style.code_block)
        .filter_map(|span| span_rect(galley, span.range.clone(), width))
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
    for span in spans.iter().filter(|span| span.style.block_quote) {
        let Some(rect) = span_rect(galley, span.range.clone(), width) else {
            continue;
        };
        for (index, row) in galley.rows.iter().enumerate() {
            let center = row.rect.center().y;
            if rect.top() <= center && center <= rect.bottom() {
                quoted[index] = true;
            }
        }
    }
    // The visual rows and the source lines behind them: a wrapped row keeps
    // its line's markers, and a lazy continuation keeps the depth above it.
    let text = galley.text();
    let line_depths = quote_line_depths(text, spans);
    let mut chars = text.chars();
    let mut line = 0usize;
    let mut last = 0usize;
    let mut depths = Vec::with_capacity(galley.rows.len());
    for (index, row) in galley.rows.iter().enumerate() {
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
        let mut run: Option<(f32, f32)> = None;
        for (index, depth) in depths.iter().enumerate() {
            let row = &galley.rows[index].rect;
            if *depth > level {
                run = Some(match run {
                    Some((top, _)) => (top, row.bottom()),
                    None => (row.top(), row.bottom()),
                });
            } else if let Some((top, bottom)) = run.take() {
                bands.push(Band {
                    kind: Kind::BlockQuote,
                    rect: Rect::from_min_max(Pos2::new(left, top), Pos2::new(width, bottom)),
                });
            }
        }
        if let Some((top, bottom)) = run {
            bands.push(Band {
                kind: Kind::BlockQuote,
                rect: Rect::from_min_max(Pos2::new(left, top), Pos2::new(width, bottom)),
            });
        }
    }
    bands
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
    /// Runs of cell spans on the row, in column order. Contiguous spans
    /// belong to the same cell.
    cells: Vec<Range<usize>>,
}

/// A table's chrome: the rule under its header and the lines between its
/// columns, which the layout has already aligned.
fn table(galley: &Galley, spans: &[Span], width: f32) -> Vec<Band> {
    let mut rows: Vec<TableRow> = Vec::new();
    for span in spans {
        if !(span.style.table_header || span.style.table_cell) {
            continue;
        }
        let Some(rect) = span_rect(galley, span.range.clone(), width) else {
            continue;
        };
        let row = match rows.last_mut() {
            Some(row) if (row.rect.top() - rect.top()).abs() < 0.5 => row,
            _ => {
                rows.push(TableRow {
                    rect,
                    header: false,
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

    // Rows of one table are contiguous; a blank line between them splits.
    let mut bands = Vec::new();
    let mut group: Vec<&TableRow> = Vec::new();
    let bounds = glyph_bounds(galley);
    for row in &rows {
        if let Some(last) = group.last()
            && row.rect.top() > last.rect.bottom() + 0.5
        {
            table_chrome(&mut bands, &group, galley.text(), &bounds);
            group.clear();
        }
        group.push(row);
    }
    table_chrome(&mut bands, &group, galley.text(), &bounds);
    bands
}

/// One table's rule and column lines, from its rows.
fn table_chrome(
    bands: &mut Vec<Band>,
    rows: &[&TableRow],
    text: &str,
    glyphs: &[Option<(f32, f32)>],
) {
    let Some(first) = rows.first() else {
        return;
    };
    let top = first.rect.top();
    let bottom = rows.last().map_or(top, |row| row.rect.bottom());
    // The header closes with a rule under its delimiter row.
    for (index, row) in rows.iter().enumerate() {
        let next_is_header = rows.get(index + 1).is_some_and(|next| next.header);
        if row.header && !next_is_header {
            bands.push(Band {
                kind: Kind::TableRule,
                rect: Rect::from_min_max(
                    Pos2::new(0.0, row.rect.top()),
                    Pos2::new(row.rect.right(), row.rect.bottom()),
                ),
            });
        }
    }
    // The box each aligned column fills, from the glyphs actually drawn: its
    // leftmost and rightmost edge over all rows. The layout aligns cells to
    // the same start, end or centre, so the boxes stay clear of each other;
    // the line goes in the air between two neighbouring boxes.
    let columns = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
    let mut boxes = vec![None::<(f32, f32)>; columns];
    for row in rows {
        for (column, range) in row.cells.iter().enumerate() {
            let Some((left, right)) = cell_bounds(text, glyphs, range) else {
                continue;
            };
            boxes[column] = Some(match boxes[column] {
                Some((old_left, old_right)) => (old_left.min(left), old_right.max(right)),
                None => (left, right),
            });
        }
    }
    for pair in boxes.windows(2) {
        let [Some(left), Some(right)] = pair else {
            continue;
        };
        let air = right.0 - left.1;
        if air <= 0.0 {
            continue;
        }
        let x = left.1 + air / 2.0;
        bands.push(Band {
            kind: Kind::TableColumn,
            rect: Rect::from_min_max(Pos2::new(x, top), Pos2::new(x, bottom)),
        });
    }
}

/// Each character's laid-out horizontal extent, parallel to `text.chars()`;
/// line breaks have no glyph.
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

/// The dot of a bullet list marker, at the start of its text. Ordered list
/// numbers stay as text, so they get no band.
fn bullet(galley: &Galley, range: &Range<usize>, row: Rect) -> Option<Band> {
    let text = galley.text();
    if !text.get(range.clone())?.starts_with(['-', '*', '+']) {
        return None;
    }
    let start = text.get(..range.start)?.chars().count();
    let x = galley.pos_from_ccursor(CCursor::new(start)).left();
    Some(Band {
        kind: Kind::ListBullet,
        rect: Rect::from_min_size(Pos2::new(x, row.top()), vec2(0.0, row.height())),
    })
}

/// The checkbox of a task item, at the start of its hidden marker.
fn task_box(galley: &Galley, range: &Range<usize>, row: Rect, checked: bool) -> Option<Band> {
    let start = galley.text().get(..range.start)?.chars().count();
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
                // A little breathing room and rounded corners, like Typora's
                // code blocks; the text's own rows no longer paint a background.
                let rect = rect.expand2(vec2(0.0, tokens.control.space_xs));
                painter.rect_filled(
                    rect,
                    Rounding::same(tokens.control.radius_small),
                    tint(style::color(colors.code_bg)),
                );
            }
            Kind::BlockQuote => {
                let width = tokens.control.border_width * 3.0;
                let bar = Rect::from_min_max(
                    rect.left_top(),
                    Pos2::new(rect.left() + width, rect.bottom()),
                );
                painter.rect_filled(
                    bar,
                    Rounding::ZERO,
                    tint(style::color(colors.border_strong)),
                );
            }
            Kind::ThematicBreak => {
                painter.hline(
                    rect.x_range(),
                    rect.center().y,
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.border)),
                    ),
                );
            }
            Kind::TableHeader => {
                painter.rect_filled(
                    rect,
                    Rounding::ZERO,
                    tint(style::color(colors.table_header)),
                );
            }
            Kind::TableRule => {
                painter.hline(
                    rect.x_range(),
                    rect.bottom(),
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.border_strong)),
                    ),
                );
            }
            Kind::TableColumn => {
                painter.vline(
                    rect.left(),
                    rect.y_range(),
                    Stroke::new(
                        tokens.control.border_width,
                        tint(style::color(colors.border)),
                    ),
                );
            }
            Kind::ListBullet => {
                // The layout reserves `space_lg` for the marker's room; the
                // dot sits in the middle of it, where the `-` used to be.
                let radius = tokens.typography.body * 0.15;
                painter.circle_filled(
                    Pos2::new(
                        rect.left() + tokens.control.space_xs + radius,
                        rect.center().y,
                    ),
                    radius,
                    tint(style::color(colors.text_secondary)),
                );
            }
            Kind::TaskBox { checked } => {
                // The layout reserves a bullet's room for the hidden marker;
                // the box sits centered in it.
                let size = tokens.typography.body;
                let room = tokens.control.space_lg + tokens.control.space_xs;
                let rect = Rect::from_center_size(
                    Pos2::new(rect.left() + room / 2.0, rect.center().y),
                    vec2(size, size),
                );
                let rounding = Rounding::same(tokens.control.radius_small);
                let width = tokens.control.border_width * 1.5;
                if checked {
                    painter.rect_filled(rect, rounding, tint(style::color(colors.accent)));
                    // A check mark in the page's own color, on the accent.
                    let inset = rect.shrink(rect.width() * 0.28);
                    let pen = Stroke::new(width, tint(style::color(colors.on_accent)));
                    let low = Pos2::new(inset.left(), inset.center().y);
                    let corner = Pos2::new(inset.center().x, inset.bottom());
                    painter.line_segment([low, corner], pen);
                    painter.line_segment([corner, Pos2::new(inset.right(), inset.top())], pen);
                } else {
                    painter.rect_stroke(
                        rect,
                        rounding,
                        Stroke::new(width, tint(style::color(colors.text_tertiary))),
                    );
                }
            }
        }
    }
}

/// The band kinds a span calls for, in painting order (later kinds draw on
/// top, so a quote's bar stays visible on a code block inside it).
fn kinds(style: Style) -> [Option<Kind>; 6] {
    [
        style.code_block.then_some(Kind::CodeBlock),
        style.block_quote.then_some(Kind::BlockQuote),
        style.table_header.then_some(Kind::TableHeader),
        style.thematic_break.then_some(Kind::ThematicBreak),
        style.list_marker.then_some(Kind::ListBullet),
        style.task.map(|checked| Kind::TaskBox { checked }),
    ]
}

/// Draws the language of each fenced code block at its top right, where the
/// hidden fence line used to spell it out.
pub fn language_labels(
    ui: &Ui,
    origin: Pos2,
    galley: &Galley,
    spans: &[Span],
    width: f32,
    tokens: &Tokens,
) {
    let text = galley.text();
    let painter = ui.painter();
    for span in spans {
        if !span.style.code_block {
            continue;
        }
        let Some(row) = span_rect(galley, span.range.clone(), width) else {
            continue;
        };
        let Some(language) = text.get(span.range.clone()).and_then(fence_language) else {
            continue;
        };
        let pos = language_pos(row, width, tokens);
        painter.text(
            Pos2::new(origin.x + pos.x, origin.y + pos.y),
            Align2::RIGHT_TOP,
            language,
            FontId::monospace(tokens.typography.caption),
            style::color(tokens.colors.text_tertiary),
        );
    }
}

/// Where a code block's language label sits in galley space: inside the top
/// right corner of the widened band, with the theme's inset from its edge.
fn language_pos(row: Rect, width: f32, tokens: &Tokens) -> Pos2 {
    let pad = band_padding(tokens);
    let inset = tokens.control.space_sm.min(pad);
    Pos2::new(width + pad - inset, row.top() + tokens.control.space_xs)
}

/// The language of a fence line: "```rust" gives "rust".
fn fence_language(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let rest = line
        .strip_prefix("```")
        .or_else(|| line.strip_prefix("~~~"))?;
    rest.split_whitespace().next()
}

/// The full-width rectangle covering the rows of a byte range, or `None` when
/// the range is empty or off the text.
fn span_rect(galley: &Galley, range: Range<usize>, width: f32) -> Option<Rect> {
    let text = galley.text();
    let start = text.get(..range.start)?.chars().count();
    let end = text.get(..range.end)?.chars().count();
    if end <= start {
        return None;
    }
    let top = galley.pos_from_ccursor(CCursor::new(start)).top();
    // A cursor at the span's end sits on the next row when the span ends on a
    // line break, so measure the last covered character instead.
    let bottom = galley.pos_from_ccursor(CCursor::new(end - 1)).bottom();
    Some(Rect::from_min_max(
        Pos2::new(0.0, top),
        Pos2::new(width, bottom),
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

    #[test]
    fn no_block_spans_no_bands() {
        let text = "plain words\n";
        assert!(bands(&galley(text), &[], WIDTH, &tokens()).is_empty());
        let inline = Style {
            strong: true,
            ..Style::default()
        };
        assert!(
            bands(
                &galley(text),
                &[span(text, "words", inline)],
                WIDTH,
                &tokens()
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
        let bands = bands(&galley, &spans, WIDTH, &tokens());
        let code: Vec<&Band> = bands
            .iter()
            .filter(|band| band.kind == Kind::CodeBlock)
            .collect();
        assert_eq!(code.len(), 1, "one backdrop for the whole block");
        let expected = 4.0 * row_height(&galley);
        assert!((code[0].rect.height() - expected).abs() < 0.5);
    }

    #[test]
    fn language_label_sits_inside_the_top_right_corner() {
        let tokens = tokens();
        let row = Rect::from_min_max(Pos2::new(0.0, 10.0), Pos2::new(WIDTH, 30.0));
        let pos = language_pos(row, WIDTH, &tokens);
        let pad = tokens.control.space_md.min(tokens.layout.content_pad_x);
        assert!(pos.x <= WIDTH + pad);
        assert!(pos.x >= WIDTH);
        assert_eq!(pos.y, row.top() + tokens.control.space_xs);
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
        let bands = bands(&galley(text), &[quote], WIDTH, &tokens());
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
        let quotes: Vec<Band> = bands(&galley, &spans, WIDTH, &tokens)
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
        super::super::layout::align_tables(&mut job, &spans, &tokens, &|piece, format| {
            context.fonts(|fonts| {
                fonts
                    .layout_no_wrap(piece.to_owned(), format.font_id.clone(), format.color)
                    .size()
                    .x
            })
        });
        let galley = context.fonts(|fonts| fonts.layout_job(job));
        let bands = bands(&galley, &spans, WIDTH, &tokens);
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
    fn break_and_table_header_get_their_own_bands() {
        let text = "---\n\n| a | b |\n|---|---|\n";
        let span = Span {
            range: 0..3,
            style: Style {
                thematic_break: true,
                ..Style::default()
            },
        };
        let header = Span {
            range: 5..14,
            style: Style {
                table_header: true,
                ..Style::default()
            },
        };
        let bands = bands(&galley(text), &[span, header], WIDTH, &tokens());
        let kinds: Vec<Kind> = bands.iter().map(|band| band.kind).collect();
        // The header's row also closes with a rule.
        assert_eq!(
            kinds,
            [Kind::ThematicBreak, Kind::TableHeader, Kind::TableRule]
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
        let bands = bands(&galley, &[bullet, number], WIDTH, &tokens());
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
        assert!(bands(&galley, &[empty], WIDTH, &tokens()).is_empty());
        let past_the_end = Span {
            range: 0..99,
            style: code_block(),
        };
        assert!(bands(&galley, &[past_the_end], WIDTH, &tokens()).is_empty());
    }
}
