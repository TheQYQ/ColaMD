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
/// is (0, 0) and every band is `width` wide.
pub fn bands(galley: &Galley, spans: &[Span], width: f32, tokens: &Tokens) -> Vec<Band> {
    let mut bands = Vec::new();
    for span in spans {
        let Some(rect) = span_rect(galley, span.range.clone(), width) else {
            continue;
        };
        for kind in kinds(span.style).into_iter().flatten() {
            match kind {
                Kind::ListBullet => bands.extend(bullet(galley, &span.range, rect)),
                Kind::TaskBox { checked } => {
                    bands.extend(task_box(galley, &span.range, rect, checked));
                }
                _ => bands.push(Band { kind, rect }),
            }
        }
    }
    bands.extend(table(galley, spans, width, tokens));
    bands
}

/// A table's chrome: the rule under its header and the lines between its
/// columns, which the layout has already aligned.
fn table(galley: &Galley, spans: &[Span], width: f32, tokens: &Tokens) -> Vec<Band> {
    // Rows in text order: their rect, whether they are header, and where
    // their `|` sit.
    let mut rows: Vec<(Rect, bool, Vec<f32>)> = Vec::new();
    for span in spans {
        if !(span.style.table_header || span.style.table_cell) {
            continue;
        }
        let Some(rect) = span_rect(galley, span.range.clone(), width) else {
            continue;
        };
        if span.style.marker && !span.style.table_cell && span.range.len() == 1 {
            let x = pos_of(galley, span.range.start);
            if let Some(row) = rows.last_mut() {
                row.2.push(x);
            }
            continue;
        }
        match rows.last_mut() {
            Some((row, header, _)) if (row.top() - rect.top()).abs() < 0.5 => {
                row.max.y = row.max.y.max(rect.bottom());
                *header |= span.style.table_header;
            }
            _ => rows.push((rect, span.style.table_header, Vec::new())),
        }
    }

    // Rows of one table are contiguous; a blank line between them splits.
    let mut bands = Vec::new();
    let mut group: Vec<&(Rect, bool, Vec<f32>)> = Vec::new();
    for row in &rows {
        if let Some(last) = group.last()
            && row.0.top() > last.0.bottom() + 0.5
        {
            table_chrome(&mut bands, &group, tokens);
            group.clear();
        }
        group.push(row);
    }
    table_chrome(&mut bands, &group, tokens);
    bands
}

/// One table's rule and column lines, from its rows.
fn table_chrome(bands: &mut Vec<Band>, rows: &[&(Rect, bool, Vec<f32>)], tokens: &Tokens) {
    let Some(first) = rows.first() else {
        return;
    };
    let top = first.0.top();
    let bottom = rows.last().map_or(top, |row| row.0.bottom());
    // The header closes with a rule under its delimiter row.
    for (index, row) in rows.iter().enumerate() {
        let next_is_header = rows.get(index + 1).is_some_and(|next| next.1);
        if row.1 && !next_is_header {
            bands.push(Band {
                kind: Kind::TableRule,
                rect: Rect::from_min_max(
                    Pos2::new(0.0, row.0.top()),
                    Pos2::new(row.0.right(), row.0.bottom()),
                ),
            });
        }
    }
    // Column lines: the header's `|` between cells, not the outer ones.
    let mut pipes = first.2.clone();
    pipes.pop();
    pipes.dedup_by(|a, b| (*a - *b).abs() < 2.0);
    for x in pipes {
        // The cells are pushed off the `|` by the layout's padding; the line
        // sits halfway, with air on both sides.
        let x = x + tokens.control.space_sm / 2.0;
        bands.push(Band {
            kind: Kind::TableColumn,
            rect: Rect::from_min_max(Pos2::new(x, top), Pos2::new(x, bottom)),
        });
    }
}

/// The x where `at` starts, in galley space.
fn pos_of(galley: &Galley, at: usize) -> f32 {
    let Some(text) = galley.text().get(..at) else {
        return 0.0;
    };
    galley
        .pos_from_ccursor(CCursor::new(text.chars().count()))
        .left()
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
        painter.text(
            Pos2::new(
                origin.x + width - tokens.control.space_xs,
                origin.y + row.top() + tokens.control.space_xs,
            ),
            Align2::RIGHT_TOP,
            language,
            FontId::monospace(tokens.typography.caption),
            style::color(tokens.colors.text_tertiary),
        );
    }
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
        assert_eq!(band.rect.left(), 0.0);
        assert_eq!(band.rect.right(), WIDTH);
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
