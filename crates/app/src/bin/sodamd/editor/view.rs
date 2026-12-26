//! The editable page: a document's text on the centered content column.
//!
//! Text editing, cursor, selection, IME and undo come from egui's
//! `TextEdit`; this module configures it (fonts, tokens, per-tab scroll and
//! focus) and feeds it the token layout.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::TextBuffer;
use eframe::egui::text::{CCursor, LayoutJob};
use eframe::egui::text_selection::CCursorRange;
use eframe::egui::widgets::text_edit::TextEditState;
use eframe::egui::{
    self, Align, Color32, FontFamily, FontId, Frame, Galley, Layout, Margin, Pos2, Rect, Stroke,
    TextEdit, Ui, UiBuilder, Vec2,
};
use sodamd_theme::Tokens;

use super::images::Images;
use super::table_grid::{self, GridState};
use super::{decorations, layout, markdown, math, syntax};
use crate::commands::table_model;
use crate::style;
use crate::tabs::Tab;

/// The widget id of a tab's text, stable while the tab lives.
pub fn edit_id(tab_id: u64) -> egui::Id {
    egui::Id::new(("editor", tab_id))
}

/// Where the page moves the caret to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Jump {
    /// The start of a 0-based line.
    Line(usize),
    /// A byte range to select and scroll to.
    Range(Range<usize>),
}

/// Search matches to highlight over the text, and which one is current.
pub struct Found {
    pub matches: Vec<Range<usize>>,
    pub current: Option<usize>,
}

/// Everything a page shows besides the text itself.
#[derive(Default)]
pub struct Page {
    /// Where to move the caret before drawing.
    pub jump: Option<Jump>,
    /// The find bar's matches to highlight.
    pub found: Option<Found>,
    /// Show the Markdown source instead of the styled text.
    pub source: bool,
    /// Fade every line but the caret's.
    pub focus: bool,
    /// Keep the caret's line in the middle of the view.
    pub typewriter: bool,
    /// Show the text but refuse edits; selection and copying still work.
    pub readonly: bool,
    /// Skip laying out segments and tables far outside the scroll viewport.
    pub virtualize: bool,
    /// UI language for inline editor controls (code copy button, table toolbar).
    pub lang: crate::Lang,
}

/// Draws the document on the page column: at most `content_max_width` wide,
/// centered, scrolled vertically. `page` moves the caret, highlights the find
/// bar's matches and switches to source mode; images are decoded and kept by
/// `images`.
pub fn show(
    ui: &mut Ui,
    tab: &mut Tab,
    tokens: &Tokens,
    font_size: f32,
    page: &Page,
    images: &mut Images,
) {
    let layout = &tokens.layout;
    let available = ui.available_size();
    let column = available.x.min(layout.content_max_width);
    let left = ui.min_rect().left() + (available.x - column) / 2.0;
    let padding = page_padding(available, tokens);
    ui.scope_builder(
        UiBuilder::new()
            .id_salt("page")
            .max_rect(Rect::from_min_size(
                egui::pos2(left, ui.min_rect().top()),
                egui::vec2(column, available.y),
            ))
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            Frame::none().inner_margin(padding).show(ui, |ui| {
                text_view(ui, tab, tokens, font_size, page, images);
            });
        },
    );
}

/// The spacing around the text for a page whose sheet is `available` big.
///
/// Wide pages keep the layout tokens. Below `content_max_width` the side
/// padding eases to `space_xl` so narrow windows, with or without
/// the sidebar open, give the extra width to the text instead of the margins.
/// Short windows do the same vertically: they keep about six body lines of
/// viewing room in place of a tall page's generous top and bottom rest.
pub fn page_padding(available: Vec2, tokens: &Tokens) -> Margin {
    let (layout, control) = (&tokens.layout, &tokens.control);
    let side = egui::remap_clamp(
        available.x,
        layout.content_max_width * 0.5..=layout.content_max_width,
        control.space_xl..=layout.content_pad_x,
    );
    let line = tokens.typography.body * tokens.typography.line_height_body;
    let rest = layout.content_pad_top + layout.content_pad_bottom;
    let air = egui::remap_clamp(
        available.y,
        (rest + 6.0 * line)..=(rest + 14.0 * line),
        0.0..=1.0,
    );
    Margin {
        left: side,
        right: side,
        top: egui::lerp(control.space_xl..=layout.content_pad_top, air),
        bottom: egui::lerp((control.space_xl * 2.0)..=layout.content_pad_bottom, air),
    }
}

fn parse_spans(text: &str, source_mode: bool) -> Vec<markdown::Span> {
    if source_mode {
        Vec::new()
    } else {
        syntax::highlight(text, markdown::spans(text))
    }
}

#[derive(Clone)]
struct CachedSpans {
    revision: u64,
    source_mode: bool,
    text: Arc<str>,
    spans: Arc<Vec<markdown::Span>>,
    links: Arc<Vec<markdown::Link>>,
}

/// Parsing depends only on the buffer, not on caret, width or theme. Keeping
/// it in egui memory avoids a full scan for every frame and layouter call.
fn document_spans(
    ctx: &egui::Context,
    id: egui::Id,
    tab: &Tab,
    source_mode: bool,
) -> Arc<CachedSpans> {
    let cache_id = id.with("markdown-spans");
    let cached = ctx.data(|data| data.get_temp::<Arc<CachedSpans>>(cache_id));
    if let Some(cached) = cached
        && cached.revision == tab.revision
        && cached.source_mode == source_mode
    {
        return cached;
    }
    let parsed = Arc::new(CachedSpans {
        revision: tab.revision,
        source_mode,
        text: Arc::from(tab.text.as_str()),
        spans: Arc::new(parse_spans(&tab.text, source_mode)),
        links: Arc::new(markdown::links(&tab.text)),
    });
    ctx.data_mut(|data| data.insert_temp(cache_id, parsed.clone()));
    parsed
}

/// Document shape cached per revision: tables, non-table segments and the
/// virtual item list. Building them parses/scans the whole buffer, so they
/// must not be rebuilt on every scroll or cursor frame.
#[derive(Clone)]
struct DocumentScan {
    revision: u64,
    tables: Arc<Vec<table_model::TableBlock>>,
    items: Arc<Vec<VirtualItem>>,
}

fn document_scan(ctx: &egui::Context, id: egui::Id, tab: &Tab) -> Arc<DocumentScan> {
    let cache_id = id.with("document-scan");
    if let Some(cached) = ctx.data(|data| data.get_temp::<Arc<DocumentScan>>(cache_id))
        && cached.revision == tab.revision
    {
        return cached;
    }
    let tables = table_model::tables(&tab.text);
    let ranges = segments_without_tables(tab.text.len(), &tables);
    let items = virtual_items(&tab.text, &ranges, &tables);
    let scan = Arc::new(DocumentScan {
        revision: tab.revision,
        tables: Arc::new(tables),
        items: Arc::new(items),
    });
    ctx.data_mut(|data| data.insert_temp(cache_id, scan.clone()));
    scan
}

/// Stores already-parsed spans produced by `TextEdit`'s layouter during a
/// keystroke frame so `parse_spans` and `syntax::highlight` do not run twice.
fn store_reparsed_spans(
    ctx: &egui::Context,
    id: egui::Id,
    tab: &Tab,
    source_mode: bool,
    spans: Vec<markdown::Span>,
) -> Arc<CachedSpans> {
    let parsed = Arc::new(CachedSpans {
        revision: tab.revision,
        source_mode,
        text: Arc::from(tab.text.as_str()),
        spans: Arc::new(spans),
        links: Arc::new(markdown::links(&tab.text)),
    });
    ctx.data_mut(|data| data.insert_temp(id.with("markdown-spans"), parsed.clone()));
    parsed
}

/// The openable link for a click at `char_index` in a widget's buffer.
///
/// `at` resolves one character boundary to the link covering it. A press on
/// the right half of a label's last glyph makes egui report the boundary just
/// past the label, where no link starts, so the character before it is tried
/// too. Relative targets and schemes [`markdown::openable`] rejects are not
/// followed, and do not fall back to a neighbouring link.
fn link_to_open(
    char_index: usize,
    at: impl Fn(usize) -> Option<markdown::Link>,
) -> Option<markdown::Link> {
    at(char_index)
        .or_else(|| char_index.checked_sub(1).and_then(at))
        .filter(|link| markdown::openable(&link.target))
}

/// The link under `pointer`, if it lands on the drawn text of a `TextEdit`
/// and inside an openable link label.
#[cfg(test)]
fn link_under_pointer(
    pointer: Pos2,
    galley: &Galley,
    galley_pos: Pos2,
    at: impl Fn(usize) -> Option<markdown::Link>,
) -> Option<markdown::Link> {
    if !galley
        .rect
        .translate(galley_pos.to_vec2())
        .contains(pointer)
    {
        return None;
    }
    let index = galley.cursor_from_pos(pointer - galley_pos).ccursor.index;
    link_to_open(index, at)
}

/// Resolves the openable link under `char_index_pos` along with its local
/// character range inside the displayed buffer (`global` narrows to a segment).
fn hovered_link_span(
    text: &str,
    links: &[markdown::Link],
    global: Option<&Range<usize>>,
    char_index_pos: usize,
) -> Option<(markdown::Link, Range<usize>)> {
    let (slice, offset) = match global {
        Some(range) => (text.get(range.clone())?, range.start),
        None => (text, 0),
    };
    let slice_end = offset + slice.len();
    let link = link_to_open(char_index_pos, |index| {
        markdown::link_at_in(links, offset + byte_at(slice, index))
    })?;
    let local_start_byte = link.text.start.max(offset) - offset;
    let local_end_byte = link.text.end.min(slice_end) - offset;
    let start = char_index(slice, local_start_byte);
    let end = start + slice.get(local_start_byte..local_end_byte)?.chars().count();
    Some((link, start..end))
}

/// Opens the link under a Ctrl/Cmd+click on a `TextEdit` output, on read-only
/// pages too. Plain clicks are left to the widget's caret and selection.
/// Hovering a link draws a subtle underline beneath its rendered characters.
fn open_clicked_link(
    ui: &Ui,
    response: &egui::Response,
    galley: &Galley,
    galley_pos: Pos2,
    resolve: impl Fn(usize) -> Option<(markdown::Link, Range<usize>)>,
) {
    if let Some(pointer) = ui.ctx().pointer_hover_pos()
        && galley
            .rect
            .translate(galley_pos.to_vec2())
            .contains(pointer)
        && let Some((link, range)) =
            resolve(galley.cursor_from_pos(pointer - galley_pos).ccursor.index)
    {
        let color = ui.visuals().hyperlink_color;
        let stroke = Stroke::new(1.0_f32, color);
        let total = galley.text().chars().count();
        let start = range.start.min(total);
        let end = range.end.min(total);
        let painter = ui.painter();
        let mut row_start = 0usize;
        for row in &galley.rows {
            let row_glyph_end = row_start + row.glyphs.len();
            let ov_start = start.max(row_start);
            let ov_end = end.min(row_glyph_end);
            if ov_start < ov_end {
                let first = &row.glyphs[ov_start - row_start];
                let last = &row.glyphs[ov_end - row_start - 1];
                let x0 = galley_pos.x + first.pos.x;
                let x1 = galley_pos.x + last.pos.x + last.advance_width;
                let y = galley_pos.y + row.rect.bottom() - 2.0;
                painter.hline(x0..=x1, y, stroke);
            }
            row_start = row_glyph_end + usize::from(row.ends_with_newline);
            if row_start >= end {
                break;
            }
        }
        show_link_tooltip(ui, response.id.with("link-url"), &link.target);
        if ui.input(|input| input.modifiers.command) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    if response.clicked()
        && ui.input(|input| input.modifiers.command)
        && let Some(pointer) = ui.ctx().pointer_interact_pos()
        && galley
            .rect
            .translate(galley_pos.to_vec2())
            .contains(pointer)
        && let Some((link, _)) = resolve(galley.cursor_from_pos(pointer - galley_pos).ccursor.index)
    {
        ui.ctx().open_url(egui::OpenUrl::same_tab(link.target));
    }
}

pub(super) fn show_link_tooltip(ui: &Ui, id: egui::Id, target: &str) {
    let display = if target.chars().count() > 96 {
        format!("{}…", target.chars().take(95).collect::<String>())
    } else {
        target.to_owned()
    };
    egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), id, |ui| {
        ui.label(egui::RichText::new(display).small());
    });
}

/// The link covering a character boundary of one displayed segment.
///
/// `global` is the segment's byte range in the whole `text`. Its widget uses
/// character indices, so the boundary is converted to a byte offset within
/// the segment and then shifted into the document.
#[cfg(test)]
fn segment_link(text: &str, global: &Range<usize>, char_index: usize) -> Option<markdown::Link> {
    let segment = text.get(global.clone())?;
    markdown::link_at(text, global.start + byte_at(segment, char_index))
}

fn text_view(
    ui: &mut Ui,
    tab: &mut Tab,
    tokens: &Tokens,
    font_size: f32,
    page: &Page,
    images: &mut Images,
) {
    let id = edit_id(tab.id);
    let target = page.jump.as_ref().map(|jump| match jump {
        Jump::Line(line) => {
            let start = line_start(&tab.text, *line);
            (start, start)
        }
        Jump::Range(range) => (
            char_index(&tab.text, range.start),
            char_index(&tab.text, range.end),
        ),
    });
    let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
    if let Some((start, end)) = target {
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(start),
            CCursor::new(end),
        )));
    } else if state.cursor.char_range().is_none() {
        // A page no one has edited yet starts at its first line; egui would
        // otherwise leave the caret at the end of the text.
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(0))));
    }
    // The caret's line keeps its Markdown source visible.
    let reveal = state
        .cursor
        .char_range()
        .map_or(tab.text.len()..tab.text.len(), |range| {
            line_at(&tab.text, range.primary.index)
        });
    state.store(ui.ctx(), id);

    // Block chrome is painted behind the text, so it must be laid out before
    // the TextEdit draws. The TextEdit lays the same text out again (egui
    // caches the job), and its galley starts exactly at the current cursor.
    let width = ui.available_width();
    let mut grid = table_grid::load_state(ui.ctx(), id);
    if grid.segmented
        && !page.readonly
        && !page.source
        && ui.input(|input| input.key_pressed(eframe::egui::Key::Tab))
    {
        let before_text = tab.text.clone();
        let before_selection = grid.selection.clone().unwrap_or(0..0);
        if let Some((changed, _)) = table_grid::consume_tab(ui.ctx(), id, &mut tab.text)
            && changed
        {
            let after_selection = table_grid::load_state(ui.ctx(), id)
                .selection
                .unwrap_or_else(|| before_selection.clone());
            tab.edited();
            feed_undo(
                ui.ctx(),
                id,
                &before_text,
                before_selection,
                &tab.text,
                after_selection,
            );
            grid = table_grid::load_state(ui.ctx(), id);
        }
    }
    let scan = document_scan(ui.ctx(), id, tab);
    if !page.source && !scan.tables.is_empty() {
        if !grid.segmented {
            // A selection requested before the first segmented frame, or the
            // whole-text caret, moves onto the segment or cell widget that
            // takes over; a freshly opened table document has no other way to
            // get a focused widget.
            let (range, focus) = match grid.pending.take() {
                Some(pending) => (pending.range, pending.focus),
                None => (
                    char_selection(ui.ctx(), id),
                    ui.memory(|memory| memory.has_focus(id)),
                ),
            };
            table_grid::invalidate(ui.ctx(), id, Some(range));
            grid = table_grid::load_state(ui.ctx(), id);
            if let Some(pending) = grid.pending.as_mut() {
                pending.focus = focus;
            }
        }
        grid.segmented = true;
        table_grid::store_state(ui.ctx(), id, grid.clone());
        segmented_view(ui, tab, tokens, font_size, page, images, width, scan, grid);
        return;
    }
    if grid.segmented {
        // The page TextEdit is the only editor again: keep the segmented
        // caret, then drop the segmented widget state.
        if let Some(range) = grid.selection.clone() {
            let chars = tab.text.chars().count();
            store_page_cursor(ui.ctx(), id, range.start.min(chars)..range.end.min(chars));
        }
        table_grid::invalidate(ui.ctx(), id, None);
        grid = table_grid::load_state(ui.ctx(), id);
        // A pending pick from the segmented widgets must not outrank the
        // caret in the plain page after a source-mode round trip.
        grid.pending = None;
    }
    grid.segmented = false;
    table_grid::store_state(ui.ctx(), id, grid);
    let origin = ui.cursor().min;
    // Source mode is the plain text: no spans, so nothing is hidden and no
    // image stands in for its source.
    let source = page.source;
    let spans = document_spans(ui.ctx(), id, tab, source);
    let pictures = if source {
        Pictures::default()
    } else {
        pictures_cached(
            ui.ctx(),
            &tab.text,
            tab.path.as_deref(),
            &image_cache(ui.ctx(), id, tab, &spans.spans),
            width,
            tokens,
            images,
            &reveal,
        )
    };
    let formulas = if source {
        Formulas::default()
    } else {
        formulas_cached(
            &formula_cache(ui, id, tab, &spans.spans, tokens, font_size),
            &reveal,
        )
    };
    let focus = page.focus;
    let mut reserved = pictures.rows.clone();
    reserved.extend(formulas.rows.iter().cloned());
    // Chrome and the widget must measure the same rows, so both hang the same
    // way: a hung row wraps at the width left beside its indent.
    let mut tables = None;
    let galley = layout::hang_fitted(width, &spans.spans, |wrap| {
        let mut job: LayoutJob =
            layout::job_revealing(&tab.text, &spans.spans, tokens, font_size, wrap, &reveal);
        tables = Some(layout::align_tables(
            &mut job,
            &spans.spans,
            tokens,
            &|piece, format| measure(ui, piece, format),
        ));
        layout::align_markers(&mut job, &spans.spans, &|piece, format| {
            measure(ui, piece, format)
        });
        layout::image_rows(&mut job, &reserved);
        ui.fonts(|fonts| fonts.layout_job(job))
    });
    let tables = tables.unwrap_or_default();
    // In focus mode the chrome off the caret's line fades with the text.
    let focus_line = focus.then(|| {
        let from = galley.pos_from_ccursor(CCursor::new(char_index(&tab.text, reveal.start)));
        let to = galley.pos_from_ccursor(CCursor::new(char_index(&tab.text, reveal.end)));
        from.union(to)
    });
    decorations::paint(
        ui,
        origin,
        &decorations::bands(&galley, &spans.spans, width, tokens, &tables),
        tokens,
        focus_line,
    );
    if let Some(found) = &page.found {
        paint_matches(ui, origin, &galley, found, tokens);
    }

    let rows = reserved;
    let layouter_spans = spans.clone();
    let mut reparsed: Option<(String, Vec<markdown::Span>)> = None;
    let mut layouter = |ui: &Ui, text: &str, width: f32| -> Arc<Galley> {
        let edited = text != &*layouter_spans.text;
        let spans = if edited {
            // TextEdit applies input before reporting `changed`; save the
            // reparsed spans so the caller reuses them after `show`.
            let parsed = parse_spans(text, source);
            reparsed = Some((text.to_owned(), parsed));
            reparsed
                .as_ref()
                .map_or(&[][..], |(_, spans)| spans.as_slice())
        } else {
            layouter_spans.spans.as_slice()
        };
        layout::hang_fitted(width, spans, |wrap| {
            let mut job: LayoutJob =
                layout::job_revealing(text, spans, tokens, font_size, wrap, &reveal);
            layout::align_tables(&mut job, spans, tokens, &|piece, format| {
                measure(ui, piece, format)
            });
            layout::align_markers(&mut job, spans, &|piece, format| measure(ui, piece, format));
            // Reserved image rows refer to byte offsets of the text they were
            // measured from, so they cannot be placed over a just-edited buffer.
            if !edited {
                layout::image_rows(&mut job, &rows);
            }
            if focus {
                layout::dim_outside(&mut job, &reveal, tokens);
            }
            ui.fonts(|fonts| fonts.layout_job(job))
        })
    };
    // A read-only page hands egui an immutable `&str` buffer: the widget stays
    // clickable (so text can be selected and copied) but every edit is a no-op.
    let mut readonly_text = tab.text.as_str();
    let text: &mut dyn TextBuffer = if page.readonly {
        &mut readonly_text
    } else {
        &mut tab.text
    };
    let view = TextEdit::multiline(text)
        .id(id)
        .font(FontId::new(font_size, FontFamily::Proportional))
        .desired_width(f32::INFINITY)
        .frame(false)
        .margin(Margin::ZERO)
        // Tab indents instead of moving the focus to the next widget.
        .lock_focus(true)
        .layouter(&mut layouter)
        .show(ui);
    drop(layouter);
    let changed = !page.readonly && view.response.changed();
    let mut spans = spans;
    if changed {
        tab.edited();
        // Reuse the spans the layouter already computed on this keystroke frame.
        spans = match reparsed {
            Some((text, parsed)) if text == tab.text => {
                store_reparsed_spans(ui.ctx(), id, tab, source, parsed)
            }
            _ => document_spans(ui.ctx(), id, tab, source),
        };
    }
    // Ctrl/Cmd+click opens the link under the pointer, including on read-only
    // pages. Clicks without the command modifier keep placing the caret.
    open_clicked_link(ui, &view.response, &view.galley, view.galley_pos, |index| {
        hovered_link_span(&tab.text, &spans.links, None, index)
    });
    // Typewriter mode: the caret's line stays in the middle of the view. Only
    // when the caret moved, so the view can still be scrolled by hand.
    let seen = egui::Id::new(("typewriter", id));
    if page.typewriter {
        let caret = TextEditState::load(ui.ctx(), id)
            .and_then(|state| state.cursor.char_range())
            .map(|range| range.primary.index);
        let last: Option<usize> = ui.data(|data| data.get_temp(seen));
        if let Some(at) = caret
            && last != Some(at)
        {
            ui.data_mut(|data| data.insert_temp(seen, at));
            let rect = view
                .galley
                .pos_from_ccursor(CCursor::new(at))
                .translate(view.galley_pos.to_vec2());
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
    } else {
        ui.data_mut(|data| data.remove::<usize>(seen));
    }
    if !changed {
        draw_pictures(
            ui,
            &view.galley,
            view.galley_pos,
            &pictures.drawn,
            width,
            tokens,
            images,
        );
        draw_formulas(
            ui,
            &view.galley,
            view.galley_pos,
            &formulas.drawn,
            width,
            tokens,
            font_size,
        );
        if !source {
            let s = crate::strings(page.lang);
            if let Some((block_start, new_lang)) = decorations::code_block_controls(
                ui,
                id,
                view.galley_pos,
                &view.galley,
                &spans.spans,
                width,
                tokens,
                s.copy_code,
                s.copied_code,
                s.code_language_plain,
                s.code_language_hint,
                page.readonly,
            ) && let Some(rewrite) =
                decorations::rewrite_fence_language(&tab.text, block_start, &new_lang)
            {
                let old_line = char_index(&tab.text, rewrite.line.start)
                    ..char_index(&tab.text, rewrite.line.end);
                let selection = char_selection(ui.ctx(), id);
                let adjusted = adjust_range_for_rewrite(
                    selection.clone(),
                    old_line,
                    rewrite.old_chars,
                    rewrite.new_chars,
                );
                let before_text = tab.text.clone();
                tab.text = rewrite.text;
                tab.edited();
                store_page_cursor(ui.ctx(), id, adjusted.clone());
                feed_undo(ui.ctx(), id, &before_text, selection, &tab.text, adjusted);
            }
        }
    }
    let clip = ui.clip_rect();
    let (caret, selection, _) = edit_cursor_rects(
        view.response.has_focus(),
        view.cursor_range,
        &view.galley,
        view.galley_pos,
        clip,
    );
    tab.caret_rect = caret;
    tab.selection_rect = selection;
    let top_char = view
        .galley
        .cursor_from_pos(egui::vec2(0.0, (clip.top() - view.galley_pos.y).max(0.0)))
        .ccursor
        .index;
    let bot_char = view
        .galley
        .cursor_from_pos(egui::vec2(
            0.0,
            (clip.bottom() - view.galley_pos.y).max(0.0),
        ))
        .ccursor
        .index;
    let top_line = line_number_at_byte(&tab.text, byte_at(&tab.text, top_char));
    let bot_line = line_number_at_byte(&tab.text, byte_at(&tab.text, bot_char));
    tab.visible_lines = Some(top_line..bot_line + 1);
    // A task item's box is chrome, not text: a click on it flips the source
    // instead of only placing the caret.
    if view.response.clicked()
        && !page.readonly
        && !changed
        && let Some(range) =
            clicked_task_box(ui, &view.galley, view.galley_pos, &spans.spans, &tab.text)
    {
        let before_text = tab.text.clone();
        let before_selection = char_selection(ui.ctx(), id);
        let checked = &tab.text[range.clone()] != "[ ]";
        tab.text
            .replace_range(range, if checked { "[ ]" } else { "[x]" });
        tab.edited();
        feed_undo(
            ui.ctx(),
            id,
            &before_text,
            before_selection.clone(),
            &tab.text,
            before_selection,
        );
    }
    if let Some((start, _)) = target {
        // pos_from_ccursor is in galley space; scroll_to_rect wants screen space.
        let rect = view
            .galley
            .pos_from_ccursor(CCursor::new(start))
            .translate(view.galley_pos.to_vec2());
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
}

/// Non-table byte ranges in source order, including their original newlines.
pub(crate) fn segments(text: &str) -> Vec<Range<usize>> {
    segments_without_tables(text.len(), &table_model::tables(text))
}

fn segments_without_tables(
    text_len: usize,
    tables: &[table_model::TableBlock],
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for table in tables {
        if at < table.range.start {
            out.push(at..table.range.start);
        }
        at = table.range.end;
    }
    if at < text_len {
        out.push(at..text_len);
    }
    out
}

/// Character ranges of every editable widget in a segmented document:
/// segments between tables and table cell contents, in document order.
fn widget_ranges(text: &str, tables: &[table_model::TableBlock]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = segments_without_tables(text.len(), tables)
        .into_iter()
        .map(|range| char_index(text, range.start)..char_index(text, range.end))
        .collect();
    for table in tables {
        for (_, _, cell) in table.editable_cells() {
            ranges.push(char_index(text, cell.content.start)..char_index(text, cell.content.end));
        }
    }
    ranges.sort_by_key(|range| range.start);
    ranges
}

/// The editable cell a table byte position belongs to, snapping positions on
/// pipes, the delimiter row or the table's final line ending.
fn table_cell_at_byte(
    text: &str,
    tables: &[table_model::TableBlock],
    byte: usize,
) -> Option<Range<usize>> {
    for table in tables {
        if byte < table.range.start || byte > table.range.end {
            continue;
        }
        let row = if table.header.range.contains(&byte) || table.delimiter.range.contains(&byte) {
            &table.header
        } else if let Some(row) = table.body.iter().find(|row| row.range.contains(&byte)) {
            row
        } else {
            table.body.last().unwrap_or(&table.header)
        };
        let at_end = byte >= row.range.end;
        let cell = if at_end {
            row.cells.last()
        } else {
            row.cells.first()
        };
        if let Some(cell) = cell {
            let at = char_index(text, cell.content.start);
            let end = char_index(text, cell.content.end);
            return Some(if at_end { end..end } else { at..at });
        }
    }
    None
}

/// Clamps a document-char range to one editable widget of a segmented view.
/// Positions outside every widget (table pipes, blank gaps, the document
/// edge) snap to the table cell or nearest widget a caret can live in.
fn snap_segmented_range(
    text: &str,
    tables: &[table_model::TableBlock],
    range: Range<usize>,
) -> Option<Range<usize>> {
    let widgets = widget_ranges(text, tables);
    if widgets.is_empty() {
        return None;
    }
    if widgets
        .iter()
        .any(|widget| widget.start <= range.start && range.end <= widget.end)
    {
        return Some(range);
    }
    let anchor = range.start.min(text.chars().count());
    if let Some(widget) = widgets
        .iter()
        .find(|widget| widget.start <= anchor && anchor <= widget.end)
    {
        let start = anchor.max(widget.start);
        let end = range.end.max(start).min(widget.end);
        return Some(start..end);
    }
    let byte = byte_at(text, anchor);
    if let Some(cell) = table_cell_at_byte(text, tables, byte) {
        return Some(cell.start..cell.start);
    }
    widgets
        .iter()
        .min_by_key(|widget| {
            if anchor < widget.start {
                widget.start - anchor
            } else {
                anchor - widget.end
            }
        })
        .map(|widget| {
            let at = anchor.clamp(widget.start, widget.end);
            at..at
        })
}

/// The widget a focus/select-all request should target in segmented mode.
fn segmented_target_widget(
    text: &str,
    tables: &[table_model::TableBlock],
    state: &table_grid::GridState,
) -> Option<Range<usize>> {
    let widgets = widget_ranges(text, tables);
    let anchor = state
        .active_range
        .as_ref()
        .map(|range| range.start)
        .or_else(|| state.selection.as_ref().map(|range| range.start));
    anchor
        .and_then(|anchor| {
            widgets
                .iter()
                .find(|widget| widget.start <= anchor && anchor <= widget.end)
                .cloned()
        })
        .or_else(|| widgets.first().cloned())
}

/// Adjusts a document-char range across a rewrite of `old_line` (chars) that
/// changes its character length from `old_chars` to `new_chars`.
fn adjust_range_for_rewrite(
    range: Range<usize>,
    old_line: Range<usize>,
    old_chars: usize,
    new_chars: usize,
) -> Range<usize> {
    let delta = new_chars as isize - old_chars as isize;
    let adjust = |index: usize| -> usize {
        if index < old_line.start {
            index
        } else if index >= old_line.end {
            (index as isize + delta).max(0) as usize
        } else {
            old_line.start + (index - old_line.start).min(new_chars)
        }
    };
    adjust(range.start)..adjust(range.end)
}

/// Caret and clipped selection rectangles of a focused `TextEdit`, and the
/// widget-local cursor index backing typewriter tracking.
pub(super) fn edit_cursor_rects(
    focused: bool,
    cursor_range: Option<eframe::egui::text_selection::CursorRange>,
    galley: &Galley,
    galley_pos: Pos2,
    clip: Rect,
) -> (Option<Rect>, Option<Rect>, Option<usize>) {
    if !focused {
        return (None, None, None);
    }
    let Some(cr) = cursor_range else {
        return (None, None, None);
    };
    let caret = galley
        .pos_from_ccursor(cr.primary.ccursor)
        .translate(galley_pos.to_vec2());
    let (lo, hi) = if cr.primary.ccursor.index <= cr.secondary.ccursor.index {
        (cr.primary, cr.secondary)
    } else {
        (cr.secondary, cr.primary)
    };
    let selection = if lo.ccursor.index < hi.ccursor.index {
        let rect = galley
            .pos_from_ccursor(lo.ccursor)
            .union(galley.pos_from_ccursor(hi.ccursor))
            .translate(galley_pos.to_vec2())
            .intersect(clip);
        rect.is_positive().then_some(rect)
    } else {
        None
    };
    (Some(caret), selection, Some(cr.primary.ccursor.index))
}

/// The `[ ]`/`[x]` byte range of a task box clicked in `galley`.
fn clicked_task_box(
    ui: &Ui,
    galley: &Galley,
    galley_pos: Pos2,
    spans: &[markdown::Span],
    text: &str,
) -> Option<Range<usize>> {
    let pointer = ui.ctx().pointer_interact_pos()?;
    let at = byte_at(
        text,
        galley.cursor_from_pos(pointer - galley_pos).ccursor.index,
    );
    let span = spans
        .iter()
        .find(|span| span.style.task.is_some() && span.range.contains(&at))?;
    let range = span.range.end.checked_sub(3)?..span.range.end;
    matches!(text.get(range.clone())?, "[ ]" | "[x]" | "[X]").then_some(range)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VirtualKind {
    Segment(usize),
    Table(usize),
}

struct VirtualItem {
    kind: VirtualKind,
    range: Range<usize>,
    char_start: usize,
    char_end: usize,
}

#[derive(Clone, Default)]
struct VirtualEntry {
    hash: u64,
    height: Option<f32>,
    estimate: f32,
}

#[derive(Clone, Default)]
struct VirtualCache {
    width: u32,
    font: u32,
    typography: u64,
    revision: u64,
    entries: Vec<VirtualEntry>,
    scroll: Option<VirtualScroll>,
}

impl VirtualCache {
    // These values are the view context for one frame; passing them through
    // avoids inventing a second state object duplicating `Page` and `Tokens`.
    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &mut self,
        text: &str,
        items: &[VirtualItem],
        tables: &[table_model::TableBlock],
        tokens: &Tokens,
        font_size: f32,
        width: f32,
        revision: u64,
    ) {
        let cache = self;
        let width_bits = width.to_bits();
        let font_bits = font_size.to_bits();
        let typography = typography_hash(tokens);
        let key_changed =
            cache.width != width_bits || cache.font != font_bits || cache.typography != typography;
        if key_changed || cache.revision != revision || cache.entries.len() != items.len() {
            let old = std::mem::take(&mut cache.entries);
            let reuse = !key_changed;
            cache.entries = items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let hash = virtual_hash(text, item);
                    if reuse
                        && let Some(previous) = old.get(index)
                        && previous.hash == hash
                    {
                        return previous.clone();
                    }
                    VirtualEntry {
                        hash,
                        height: None,
                        estimate: estimate_item_height(
                            text, item, tables, tokens, font_size, width,
                        ),
                    }
                })
                .collect();
        }
        cache.width = width_bits;
        cache.font = font_bits;
        cache.typography = typography;
        cache.revision = revision;
    }
}

/// Maximum correction frames before a virtual scroll jump gives up.
const MAX_VIRTUAL_SCROLL_FRAMES: u8 = 12;

/// A jump keeps correcting its offset while newly measured items above the
/// target change the virtual layout. It ends once the target has stayed
/// centered for a few frames, hits [`MAX_VIRTUAL_SCROLL_FRAMES`], or the user
/// takes over input.
#[derive(Clone)]
struct VirtualScroll {
    range: Range<usize>,
    last_y: Option<f32>,
    stable: u8,
    frames: u8,
    revision: u64,
    epoch: u64,
    pass: u64,
}

fn virtual_cache_id(id: egui::Id) -> egui::Id {
    id.with("editor-virtual-heights")
}

const FNV_OFFSET: u64 = 0xcbf29ce484222325;

fn fnv_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn typography_hash(tokens: &Tokens) -> u64 {
    let t = &tokens.typography;
    let mut hash = FNV_OFFSET;
    for value in [
        t.body,
        t.code,
        t.h1,
        t.h2,
        t.h3,
        t.h4,
        t.h5,
        t.h6,
        t.line_height_body,
        t.line_height_code,
        t.line_height_heading,
    ] {
        hash = fnv_bytes(hash, &value.to_bits().to_le_bytes());
    }
    for value in [
        tokens.control.space_xs,
        tokens.control.space_sm,
        tokens.control.space_md,
        tokens.control.space_lg,
    ] {
        hash = fnv_bytes(hash, &value.to_bits().to_le_bytes());
    }
    hash
}

fn virtual_items(
    text: &str,
    ranges: &[Range<usize>],
    tables: &[table_model::TableBlock],
) -> Vec<VirtualItem> {
    let mut items = Vec::with_capacity(ranges.len() + tables.len());
    let mut segment = 0;
    let mut table = 0;
    let mut chars = 0usize;
    if ranges.is_empty() && tables.is_empty() {
        items.push(VirtualItem {
            kind: VirtualKind::Segment(0),
            range: 0..0,
            char_start: 0,
            char_end: 0,
        });
    }
    loop {
        let next_segment = ranges.get(segment).map(|range| (range.start, 0u8));
        let next_table = tables.get(table).map(|table| (table.range.start, 1u8));
        let Some((_, kind)) = next_segment.into_iter().chain(next_table).min() else {
            break;
        };
        let (kind, range) = if kind == 0 {
            let range = ranges[segment].clone();
            segment += 1;
            (VirtualKind::Segment(segment - 1), range)
        } else {
            let range = tables[table].range.clone();
            table += 1;
            (VirtualKind::Table(table - 1), range)
        };
        let count = text[range.clone()].chars().count();
        let char_start = chars;
        chars += count;
        items.push(VirtualItem {
            kind,
            range,
            char_start,
            char_end: chars,
        });
    }
    items
}

fn virtual_hash(text: &str, item: &VirtualItem) -> u64 {
    let tag = match item.kind {
        VirtualKind::Segment(_) => 0u8,
        VirtualKind::Table(_) => 1u8,
    };
    let hash = fnv_bytes(FNV_OFFSET, &[tag]);
    fnv_bytes(hash, text[item.range.clone()].as_bytes())
}

fn estimated_line_width(line: &str, size: f32) -> f32 {
    let mut width = 0.0;
    for ch in line.chars() {
        width += match ch {
            '\t' => 2.0,
            ' ' => 0.33,
            c if c.is_ascii() => {
                if c.is_ascii_punctuation() {
                    0.38
                } else {
                    0.56
                }
            }
            c if (c as u32) >= 0x2e80 => 1.0,
            _ => 0.56,
        } * size;
    }
    width
}

fn estimate_segment_height(
    source: &str,
    font_size: f32,
    width: f32,
    tokens: &Tokens,
    tokens_typography: &sodamd_theme::Typography,
) -> f32 {
    let scale = font_size / tokens_typography.body;
    let usable = (width - 8.0).max(32.0);
    let mut height = 0.0;
    let mut in_code = false;
    for line in source.split('\n') {
        let trimmed = line.trim_start();
        let fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        if fence && !in_code {
            in_code = true;
            continue;
        }
        if fence && in_code {
            in_code = false;
            continue;
        }
        if in_code {
            let size = tokens_typography.code * scale;
            let rows = (estimated_line_width(line, size) / usable).ceil().max(1.0);
            height += rows * size * tokens_typography.line_height_code;
            continue;
        }
        if line.trim().is_empty() {
            height += tokens.control.space_lg;
            continue;
        }
        let heading = trimmed.chars().take_while(|ch| *ch == '#').count().min(6);
        let (size, line_height) = if heading > 0 && trimmed.chars().nth(heading) == Some(' ') {
            let size = match heading {
                1 => tokens_typography.h1,
                2 => tokens_typography.h2,
                3 => tokens_typography.h3,
                4 => tokens_typography.h4,
                5 => tokens_typography.h5,
                _ => tokens_typography.h6,
            } * scale;
            (size, tokens_typography.line_height_heading)
        } else {
            (font_size, tokens_typography.line_height_body)
        };
        let content = if heading > 0 && trimmed.chars().nth(heading) == Some(' ') {
            trimmed[heading + 1..].trim_end_matches('\r')
        } else {
            line.trim_end_matches('\r')
        };
        let rows = (estimated_line_width(content, size) / usable)
            .ceil()
            .max(1.0);
        height += rows * size * line_height;
        if trimmed.starts_with("![") && trimmed.contains("](") {
            height += 320.0;
        }
    }
    height
}

fn estimate_item_height(
    text: &str,
    item: &VirtualItem,
    tables: &[table_model::TableBlock],
    tokens: &Tokens,
    font_size: f32,
    width: f32,
) -> f32 {
    match item.kind {
        VirtualKind::Segment(_) => estimate_segment_height(
            &text[item.range.clone()],
            font_size,
            width,
            tokens,
            &tokens.typography,
        ),
        VirtualKind::Table(index) => {
            let block = &tables[index];
            let rows = 1 + block.body.len();
            let row_height = font_size * tokens.typography.line_height_body + 12.0;
            tokens.control.space_xs + tokens.control.space_sm + rows as f32 * row_height
        }
    }
}

fn item_has_pending(item: &VirtualItem, pending: &table_grid::PendingSelection) -> bool {
    if pending.range.is_empty() {
        item.char_start <= pending.range.start && pending.range.start <= item.char_end
    } else {
        item.char_start < pending.range.end && pending.range.start < item.char_end
    }
}

fn virtual_item_visible(
    top: f32,
    measured: Option<f32>,
    estimate: f32,
    clip: Rect,
    margin: f32,
) -> bool {
    let above = clip.top() - margin;
    let below = clip.bottom() + margin;
    if top > below {
        false
    } else if let Some(height) = measured {
        top + height >= above
    } else if top >= above {
        // Anything unmeasured below (or beside) the viewport is mounted, so an
        // underestimated offset cannot skip past a real block.
        true
    } else {
        // For an unmeasured block above, leave twice its estimate as a safety
        // margin before trusting an estimate to skip it.
        top + estimate * 2.0 + 64.0 >= above
    }
}

// The editor passes its current view context straight through; grouping these
// values into another struct would only duplicate the state owned by the page.
#[allow(clippy::too_many_arguments)]
fn segmented_view(
    ui: &mut Ui,
    tab: &mut Tab,
    tokens: &Tokens,
    font_size: f32,
    page: &Page,
    images: &mut Images,
    width: f32,
    scan: Arc<DocumentScan>,
    mut grid: GridState,
) {
    let id = edit_id(tab.id);
    let spans = document_spans(ui.ctx(), id, tab, false);
    let tables = scan.tables.as_slice();
    let items = scan.items.as_slice();
    let revision = tab.revision;
    let pass = ui.ctx().cumulative_pass_nr();
    let mut replacements: Vec<(Range<usize>, String)> = Vec::new();
    let document_spans = spans;
    let mut cache = ui
        .data(|data| data.get_temp::<VirtualCache>(virtual_cache_id(id)))
        .unwrap_or_default();
    cache.prepare(&tab.text, items, tables, tokens, font_size, width, revision);
    let jump = page.jump.as_ref().and_then(|jump| {
        let range = match jump {
            Jump::Line(line) => {
                let start = line_start(&tab.text, *line);
                start..start
            }
            Jump::Range(range) => {
                char_index(&tab.text, range.start)..char_index(&tab.text, range.end)
            }
        };
        let range = snap_segmented_range(&tab.text, tables, range)?;
        Some(table_grid::PendingSelection {
            range,
            focus: page.found.is_none(),
        })
    });
    if let Some(jump) = jump {
        cache.scroll = Some(VirtualScroll {
            range: jump.range.clone(),
            last_y: None,
            stable: 0,
            frames: 0,
            revision,
            epoch: grid.epoch,
            pass,
        });
        grid.pending = Some(jump);
    } else if let Some(scroll) = cache.scroll.clone() {
        // A command's pending selection outranks the correction pass, and a
        // correction only belongs to the document state that started it.
        let stale = grid.pending.is_some()
            || !page.virtualize
            || scroll.revision != revision
            || scroll.epoch != grid.epoch
            || pass.saturating_sub(scroll.pass) > 1;
        // A held key or button may be what triggered this jump (Enter in the
        // find bar, a click in the outline). Only new input takes over; key
        // repeats belong to the key that is already down.
        let manual = ui.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Text(_)
                        | egui::Event::Key {
                            pressed: true,
                            repeat: false,
                            ..
                        }
                        | egui::Event::PointerButton { pressed: true, .. }
                        | egui::Event::MouseWheel { .. }
                        | egui::Event::Ime(_)
                        | egui::Event::Touch { .. }
                )
            })
        });
        if stale || manual {
            cache.scroll = None;
        } else {
            grid.pending = Some(table_grid::PendingSelection {
                range: scroll.range,
                focus: false,
            });
        }
    }
    let clip = ui.clip_rect();
    let margin = (clip.height() * 0.5).max(120.0);
    let mut target_rect = None;
    let mut table_action: Option<(usize, table_grid::TableToolbarAction)> = None;
    let mut visible_range: Option<(usize, usize)> = None;
    let mut selection_rect: Option<Rect> = None;
    let mut caret_rect: Option<Rect> = None;
    let mut caret_char: Option<usize> = None;
    let selection_before = grid.selection.clone().unwrap_or(0..0);
    let render_key = id.with("segment-render-caches");
    let mut render_caches = ui
        .data(|data| data.get_temp::<SegmentRenderCaches>(render_key))
        .unwrap_or_default();
    if render_caches.revision != revision {
        render_caches = SegmentRenderCaches {
            revision,
            ..SegmentRenderCaches::default()
        };
    }

    for (index, item) in items.iter().enumerate() {
        let top = ui.cursor().top();
        let entry = &cache.entries[index];
        let estimate = entry.height.unwrap_or(entry.estimate);
        let pending = grid.pending.clone();
        let pending = pending
            .as_ref()
            .is_some_and(|pending| item_has_pending(item, pending));
        // Only a widget that still owns focus may pin its off-screen item in
        // the layout; the last active index alone goes stale when focus leaves.
        let focused = match item.kind {
            VirtualKind::Segment(segment) => {
                grid.active_segment == Some(segment)
                    && grid.active_cell.is_none()
                    && ui.memory(|memory| {
                        memory.has_focus(table_grid::segment_id(id, grid.epoch, segment))
                    })
            }
            VirtualKind::Table(table) => grid
                .active_cell
                .filter(|cell| cell.table == table)
                .is_some_and(|cell| {
                    ui.memory(|memory| memory.has_focus(table_grid::cell_id(id, grid.epoch, cell)))
                }),
        };
        let visible = !page.virtualize
            || virtual_item_visible(top, entry.height, entry.estimate, clip, margin);
        if !pending && !focused && !visible {
            ui.add_space(estimate.max(1.0));
            continue;
        }

        match item.kind {
            VirtualKind::Segment(segment_index) => {
                if let Some(rect) = segment_editor(
                    ui,
                    tab,
                    id,
                    &item.range,
                    segment_index,
                    &document_spans.spans,
                    &document_spans.links,
                    images,
                    tokens,
                    font_size,
                    width,
                    page,
                    &mut grid,
                    &mut replacements,
                    &mut selection_rect,
                    &mut caret_rect,
                    &mut caret_char,
                    revision,
                    &mut render_caches,
                ) {
                    target_rect = Some(rect);
                }
            }
            VirtualKind::Table(table_index) => {
                let table = &tables[table_index];
                let pending = grid.pending.clone();
                let output = table_grid::show_table(
                    ui,
                    id,
                    &tab.text,
                    table_index,
                    table,
                    tokens,
                    font_size,
                    width,
                    &mut grid,
                    pending.as_ref(),
                    page.readonly,
                    page.lang,
                    page.found.as_ref(),
                    page.focus,
                    &document_spans.links,
                );
                if let Some(action) = output.action {
                    table_action = Some((table.range.start, action));
                }
                selection_rect = selection_rect.or(output.selection_rect);
                caret_rect = caret_rect.or(output.caret_rect);
                caret_char = caret_char.or(output.caret_char);
                for edit in output.edits {
                    replacements.push((edit.range, edit.encoded));
                }
                if output.handled {
                    grid.pending = None;
                    if let Some(rect) = output.scroll {
                        ui.scroll_to_rect(rect, Some(Align::Center));
                        target_rect = Some(rect);
                    }
                }
            }
        }
        let measured = (ui.cursor().top() - top).max(1.0);
        cache.entries[index].height = Some(measured);
        if top + measured >= clip.top() && top <= clip.bottom() {
            visible_range = Some(match visible_range {
                None => (item.range.start, item.range.end),
                Some((start, _)) => (start, item.range.end),
            });
        }
    }

    let edited = !replacements.is_empty();
    if edited {
        let after_selection = grid
            .selection
            .clone()
            .unwrap_or_else(|| selection_before.clone());
        table_grid::record_replacements(
            &mut grid,
            &tab.text,
            &replacements,
            selection_before.clone(),
            after_selection,
        );
    }
    replacements.sort_by(|a, b| b.0.start.cmp(&a.0.start).then(b.0.end.cmp(&a.0.end)));
    for (range, text) in replacements {
        if tab.text.get(range.clone()).is_some() {
            tab.text.replace_range(range, &text);
        }
    }
    if tab.revision == revision && edited {
        tab.edited();
    }
    // A pending selection belongs to this frame's widgets; clear it before a
    // toolbar action may request a fresh one through `invalidate`.
    grid.pending = None;
    if let Some((table_start, action)) = table_action {
        table_grid::store_state(ui.ctx(), id, grid.clone());
        let fallback = char_index(&tab.text, table_start);
        let sel = grid.selection.clone().unwrap_or(fallback..fallback);
        let outcome = match action {
            table_grid::TableToolbarAction::AddRow => crate::commands::table_edit(
                &tab.text,
                sel.clone(),
                crate::commands::TableEdit::RowBelow,
            ),
            table_grid::TableToolbarAction::DeleteRow => crate::commands::table_edit(
                &tab.text,
                sel.clone(),
                crate::commands::TableEdit::DeleteRow,
            ),
            table_grid::TableToolbarAction::AddColumn => crate::commands::table_edit(
                &tab.text,
                sel.clone(),
                crate::commands::TableEdit::ColumnAfter,
            ),
            table_grid::TableToolbarAction::DeleteColumn => crate::commands::table_edit(
                &tab.text,
                sel.clone(),
                crate::commands::TableEdit::DeleteColumn,
            ),
            table_grid::TableToolbarAction::Align(align) => {
                crate::commands::align_column(&tab.text, sel.clone(), align)
            }
        };
        if let Some(outcome) = outcome {
            let before_text = tab.text.clone();
            tab.text = outcome.text;
            tab.edited();
            table_grid::invalidate(ui.ctx(), id, Some(outcome.selection.clone()));
            feed_undo(
                ui.ctx(),
                id,
                &before_text,
                sel,
                &tab.text,
                outcome.selection,
            );
            grid = table_grid::load_state(ui.ctx(), id);
        }
    }
    tab.visible_lines = visible_range.map(|(start, end)| {
        let top_line = line_number_at_byte(&tab.text, start);
        let bot_line = line_number_at_byte(&tab.text, end);
        top_line..bot_line + 1
    });
    tab.selection_rect = selection_rect;
    tab.caret_rect = caret_rect;
    if page.typewriter {
        let seen = egui::Id::new(("typewriter", id));
        if let (Some(rect), Some(at)) = (caret_rect, caret_char) {
            let last: Option<usize> = ui.data(|data| data.get_temp(seen));
            if last != Some(at) {
                ui.data_mut(|data| data.insert_temp(seen, at));
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
        }
    } else {
        ui.data_mut(|data| data.remove::<usize>(egui::Id::new(("typewriter", id))));
    }
    let mut keep_scrolling = false;
    if let Some(rect) = target_rect
        && let Some(scroll) = cache.scroll.as_mut()
    {
        scroll.frames = scroll.frames.saturating_add(1);
        let y = rect.center().y;
        if scroll
            .last_y
            .is_some_and(|last_y| (last_y - y).abs() <= 0.5)
        {
            scroll.stable += 1;
        } else {
            scroll.stable = 0;
            scroll.last_y = Some(y);
        }
        keep_scrolling = scroll.stable < 2 && scroll.frames < MAX_VIRTUAL_SCROLL_FRAMES;
    }
    if keep_scrolling {
        if let Some(scroll) = cache.scroll.as_mut() {
            scroll.pass = ui.ctx().cumulative_pass_nr();
        }
        ui.ctx().request_repaint();
    } else {
        cache.scroll = None;
    }
    ui.data_mut(|data| data.insert_temp(virtual_cache_id(id), cache));
    ui.data_mut(|data| data.insert_temp(render_key, render_caches));
    table_grid::store_state(ui.ctx(), id, grid);
}

// Kept alongside the segmented loop it serves; the parameters mirror that loop.
#[allow(clippy::too_many_arguments)]
fn segment_editor(
    ui: &mut Ui,
    tab: &Tab,
    id: egui::Id,
    global: &Range<usize>,
    index: usize,
    all_spans: &[markdown::Span],
    all_links: &[markdown::Link],
    images: &mut Images,
    tokens: &Tokens,
    font_size: f32,
    width: f32,
    page: &Page,
    grid: &mut GridState,
    replacements: &mut Vec<(Range<usize>, String)>,
    selection_rect: &mut Option<Rect>,
    caret_rect: &mut Option<Rect>,
    caret_char: &mut Option<usize>,
    revision: u64,
    render_caches: &mut SegmentRenderCaches,
) -> Option<Rect> {
    let original = &tab.text[global.clone()];
    let global_start = char_index(&tab.text, global.start);
    let widget_id = table_grid::segment_id(id, grid.epoch, index);
    let mut local = original.to_owned();
    let mut state = TextEditState::load(ui.ctx(), widget_id).unwrap_or_default();
    let target = grid.pending.as_ref().and_then(|pending| {
        let start = pending.range.start.checked_sub(global_start)?;
        let end = pending.range.end.checked_sub(global_start)?;
        let local_chars = original.chars().count();
        (start <= local_chars && end <= local_chars && pending.range.start >= global_start)
            .then_some(start..end)
    });
    if let Some(range) = target.clone() {
        let range = if range.is_empty() {
            CCursorRange::one(CCursor::new(range.start))
        } else {
            CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end))
        };
        state.cursor.set_char_range(Some(range));
        state.clone().store(ui.ctx(), widget_id);
        if grid.pending.as_ref().is_some_and(|pending| pending.focus) {
            ui.memory_mut(|memory| memory.request_focus(widget_id));
        }
        grid.active_segment = Some(index);
        grid.active_cell = None;
        grid.selection =
            Some((global_start + range.primary.index)..(global_start + range.primary.index));
    } else if state.cursor.char_range().is_none() {
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(0))));
        state.clone().store(ui.ctx(), widget_id);
    }

    let span_start = all_spans.partition_point(|span| span.range.end <= global.start);
    let local_spans: Vec<_> = all_spans[span_start..]
        .iter()
        .take_while(|span| span.range.start < global.end)
        .filter(|span| global.start < span.range.end)
        .filter_map(|span| {
            Some(markdown::Span {
                range: span.range.start.saturating_sub(global.start)
                    ..span.range.end.min(global.end).checked_sub(global.start)?,
                style: span.style,
            })
        })
        .collect();
    // Only the segment holding the caret may reveal its Markdown source. A
    // segment's stored cursor survives blur, so reading it unconditionally
    // would keep media on that old line in source mode.
    let pending_focus =
        target.is_some() && grid.pending.as_ref().is_some_and(|pending| pending.focus);
    let focused = pending_focus || ui.memory(|memory| memory.has_focus(widget_id));
    let reveal = if focused {
        state
            .cursor
            .char_range()
            .map_or(original.len()..original.len(), |range| {
                line_at(original, range.primary.index)
            })
    } else {
        original.len()..original.len()
    };
    let segment_key = (global.start, global.end);
    let image_cache_entry = render_caches
        .images
        .entry(segment_key)
        .or_insert_with(|| Arc::new(build_image_cache(original, &local_spans, revision)))
        .clone();
    let tokens_hash = render_token_hash(tokens);
    let formula_cache_entry = match render_caches.formulas.get(&segment_key) {
        Some(cached)
            if cached.revision == revision
                && cached.font_size == font_size.to_bits()
                && cached.tokens_hash == tokens_hash =>
        {
            cached.clone()
        }
        _ => {
            let built = Arc::new(build_formula_cache(
                ui,
                original,
                &local_spans,
                tokens,
                font_size,
                revision,
            ));
            render_caches.formulas.insert(segment_key, built.clone());
            built
        }
    };
    let pictures = pictures_cached(
        ui.ctx(),
        original,
        tab.path.as_deref(),
        &image_cache_entry,
        width,
        tokens,
        images,
        &reveal,
    );
    let formulas = formulas_cached(&formula_cache_entry, &reveal);
    let focus = page.focus;
    let mut picture_rows = pictures.rows.clone();
    picture_rows.extend(formulas.rows.iter().cloned());
    let build = |ui: &Ui,
                 text: &str,
                 width: f32,
                 spans: &[markdown::Span],
                 reserve_rows: bool|
     -> LayoutJob {
        let mut job = layout::job_revealing(text, spans, tokens, font_size, width, &reveal);
        if reserve_rows {
            layout::image_rows(&mut job, &picture_rows);
        }
        layout::align_markers(&mut job, spans, &|piece, format| measure(ui, piece, format));
        if focus {
            layout::dim_outside(&mut job, &reveal, tokens);
        }
        job
    };
    // Block chrome is painted behind the text, so lay the segment out before
    // the TextEdit draws; egui's job cache serves the TextEdit the same galley.
    let origin = ui.cursor().min;
    // Build outside the font lock: `align_markers` measures through
    // `ui.fonts`, and re-entering the lock from inside it deadlocks.
    let galley = layout::hang_fitted(width, &local_spans, |wrap| {
        let job = build(ui, &local, wrap, &local_spans, true);
        ui.fonts(|fonts| fonts.layout_job(job))
    });
    let focus_line = focus.then(|| {
        let from = galley.pos_from_ccursor(CCursor::new(char_index(original, reveal.start)));
        let to = galley.pos_from_ccursor(CCursor::new(char_index(original, reveal.end)));
        from.union(to)
    });
    decorations::paint(
        ui,
        origin,
        &decorations::bands(&galley, &local_spans, width, tokens, &[]),
        tokens,
        focus_line,
    );
    let mut layouter = |ui: &Ui, text: &str, width: f32| {
        let fallback;
        // A keystroke is applied to the segment inside TextEdit before it is
        // written back to the document. Spans and reserved rows measured from
        // the old slice no longer cover that buffer, so lay out this one frame
        // from the edited text alone; the next frame reparses the document.
        let (spans, reserve_rows) = if text == original {
            (local_spans.as_slice(), true)
        } else {
            fallback = parse_spans(text, false);
            (fallback.as_slice(), false)
        };
        layout::hang_fitted(width, spans, |wrap| {
            let job = build(ui, text, wrap, spans, reserve_rows);
            ui.fonts(|fonts| fonts.layout_job(job))
        })
    };
    // Same read-only buffer as the plain page: selectable but uneditable.
    let mut readonly_text = local.as_str();
    let text: &mut dyn TextBuffer = if page.readonly {
        &mut readonly_text
    } else {
        &mut local
    };
    table_grid::track_widget(grid, widget_id);
    let output = TextEdit::multiline(text)
        .id(widget_id)
        .font(FontId::new(font_size, FontFamily::Proportional))
        .desired_width(f32::INFINITY)
        .desired_rows(1)
        .frame(false)
        .margin(Margin::ZERO)
        .lock_focus(true)
        .layouter(&mut layouter)
        .show(ui);
    let edited = !page.readonly && output.response.changed();
    // A segment widget counts characters in its own text: map the clicked
    // character back into the document before resolving the link there.
    if !edited {
        open_clicked_link(
            ui,
            &output.response,
            &output.galley,
            output.galley_pos,
            |index| hovered_link_span(&tab.text, all_links, Some(global), index),
        );
        draw_pictures(
            ui,
            &output.galley,
            output.galley_pos,
            &pictures.drawn,
            width,
            tokens,
            images,
        );
        draw_formulas(
            ui,
            &output.galley,
            output.galley_pos,
            &formulas.drawn,
            width,
            tokens,
            font_size,
        );
    }
    let s = crate::strings(page.lang);
    let picked_lang = if edited {
        None
    } else {
        decorations::code_block_controls(
            ui,
            widget_id,
            output.galley_pos,
            &output.galley,
            &local_spans,
            width,
            tokens,
            s.copy_code,
            s.copied_code,
            s.code_language_plain,
            s.code_language_hint,
            page.readonly,
        )
    };
    let task_box = (!edited && !page.readonly && output.response.clicked())
        .then(|| {
            clicked_task_box(
                ui,
                &output.galley,
                output.galley_pos,
                &local_spans,
                original,
            )
        })
        .flatten();
    let mut changed_now = edited || task_box.is_some();
    let mut rewrote_fence = false;
    if edited {
        replacements.push((global.clone(), local.clone()));
    } else if let Some(range) = task_box {
        let checked = &original[range.clone()] != "[ ]";
        let mut updated = original.to_owned();
        updated.replace_range(range, if checked { "[ ]" } else { "[x]" });
        replacements.push((global.clone(), updated));
    } else if let Some((local_start, new_lang)) = picked_lang
        && let Some(rewrite) = decorations::rewrite_fence_language(original, local_start, &new_lang)
    {
        changed_now = true;
        rewrote_fence = true;
        let old_line =
            char_index(original, rewrite.line.start)..char_index(original, rewrite.line.end);
        if let Some(selection) = output
            .cursor_range
            .map(|cursor| cursor.as_sorted_char_range())
        {
            let adjusted =
                adjust_range_for_rewrite(selection, old_line, rewrite.old_chars, rewrite.new_chars);
            table_grid::store_cursor(ui.ctx(), widget_id, adjusted.clone());
            grid.selection = Some(global_start + adjusted.start..global_start + adjusted.end);
        }
        let end_char = global_start + rewrite.text.chars().count();
        grid.active_range = Some(global_start..end_char);
        grid.history = Some(table_grid::HistoryAnchor {
            widget: widget_id,
            range: global_start..end_char,
            text: rewrite.text.clone(),
        });
        replacements.push((global.clone(), rewrite.text));
    }
    let (caret, selection, cursor_index) = edit_cursor_rects(
        output.response.has_focus(),
        output.cursor_range,
        &output.galley,
        output.galley_pos,
        ui.clip_rect(),
    );
    if let Some(caret) = caret {
        *caret_rect = Some(caret);
    }
    if let Some(selection) = selection {
        *selection_rect = Some(selection);
    }
    if let Some(local_cursor) = cursor_index {
        *caret_char = Some(global_start + local_cursor);
    }
    if output.response.has_focus() {
        grid.active_segment = Some(index);
        grid.active_cell = None;
        if !rewrote_fence {
            let end_char = global_start + local.chars().count();
            grid.active_range = Some(global_start..end_char);
            grid.history = Some(table_grid::HistoryAnchor {
                widget: widget_id,
                range: global_start..end_char,
                text: local.clone(),
            });
            if let Some(range) = output
                .cursor_range
                .map(|cursor| cursor.as_sorted_char_range())
            {
                grid.selection = Some(global_start + range.start..global_start + range.end);
            }
        }
    }
    if !changed_now && let Some(found) = &page.found {
        let mut matches = Vec::new();
        let mut current = None;
        // Matches are sorted by byte range; skip everything before this
        // segment instead of walking the whole document for each segment.
        let first = found
            .matches
            .partition_point(|range| range.end <= global.start);
        for (index, range) in found.matches.iter().enumerate().skip(first) {
            if range.start >= global.end {
                break;
            }
            if range.start < global.start || range.end > global.end {
                continue;
            }
            if Some(index) == found.current {
                current = Some(matches.len());
            }
            matches.push((range.start - global.start)..(range.end - global.start));
        }
        let local_found = Found { matches, current };
        paint_matches(ui, output.galley_pos, &output.galley, &local_found, tokens);
    }
    target.as_ref().map(|range| {
        let caret = range.start;
        let rect = output
            .galley
            .pos_from_ccursor(CCursor::new(caret))
            .translate(output.galley_pos.to_vec2());
        ui.scroll_to_rect(rect, Some(Align::Center));
        rect
    })
}

/// Returns `true` when `byte` falls inside document-leading YAML front matter
/// or a fenced code block, where block slash triggers should stay inactive.
pub fn byte_in_code_or_front_matter(text: &str, byte: usize) -> bool {
    if markdown::front_matter(text).is_some_and(|range| byte < range.end) {
        return true;
    }
    let mut open_fence: Option<(char, usize)> = None;
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let start = offset;
        let end = offset + line.len();
        offset = end;
        let trimmed = line.trim_start();
        let fence = trimmed
            .chars()
            .next()
            .filter(|ch| *ch == '`' || *ch == '~')
            .map(|ch| {
                let len = trimmed.chars().take_while(|c| *c == ch).count();
                (ch, len)
            })
            .filter(|&(_, len)| len >= 3);
        let in_this_line = match open_fence {
            Some((ch, len)) => {
                if let Some((fch, flen)) = fence
                    && fch == ch
                    && flen >= len
                    && trimmed[flen..].chars().all(char::is_whitespace)
                {
                    open_fence = None;
                }
                true
            }
            None => {
                if let Some(f) = fence {
                    open_fence = Some(f);
                    true
                } else {
                    false
                }
            }
        };
        if byte >= start && byte < end {
            return in_this_line;
        }
    }
    open_fence.is_some()
}

/// Current selection in whole-document character offsets.
pub fn selection(ctx: &egui::Context, id: egui::Id) -> Range<usize> {
    let state = table_grid::load_state(ctx, id);
    if state.segmented {
        return state.selection.unwrap_or(0..0);
    }
    char_selection(ctx, id)
}

/// Requests a whole-document character selection in the grid or a segment.
pub fn select_chars(ctx: &egui::Context, id: egui::Id, range: Range<usize>, focus: bool) {
    if table_grid::load_state(ctx, id).segmented {
        table_grid::request_selection(ctx, id, range, focus);
    } else {
        store_char_selection(ctx, id, range);
    }
}

/// Focuses the active cell/segment rather than the hidden whole-text widget.
pub fn focus(ctx: &egui::Context, tab: &Tab) {
    let id = edit_id(tab.id);
    let state = table_grid::load_state(ctx, id);
    if !state.segmented {
        ctx.memory_mut(|memory| memory.request_focus(id));
        return;
    }
    let tables = table_model::tables(&tab.text);
    let widgets = widget_ranges(&tab.text, &tables);
    let target = state
        .selection
        .clone()
        .filter(|range| {
            widgets
                .iter()
                .any(|widget| widget.start <= range.start && range.end <= widget.end)
        })
        .or_else(|| {
            let anchor = state
                .active_range
                .as_ref()
                .map(|range| range.start)
                .unwrap_or(0);
            let widget = widgets
                .iter()
                .find(|widget| widget.start <= anchor && anchor <= widget.end)
                .or_else(|| widgets.first())?;
            let at = anchor.clamp(widget.start, widget.end);
            Some(at..at)
        });
    if let Some(range) = target {
        table_grid::request_selection(ctx, id, range, true);
    }
}

/// Selects the whole active widget in segmented mode, or the whole document
/// otherwise.
pub fn select_all(ctx: &egui::Context, tab: &Tab) {
    let id = edit_id(tab.id);
    let state = table_grid::load_state(ctx, id);
    if state.segmented {
        let tables = table_model::tables(&tab.text);
        if let Some(range) = segmented_target_widget(&tab.text, &tables, &state) {
            table_grid::request_selection(ctx, id, range, true);
        }
        return;
    }
    let chars = tab.text.chars().count();
    select_chars(ctx, id, 0..chars, true);
}

/// Invalidates per-cell cursor state after a whole-text replacement.
pub fn text_replaced(ctx: &egui::Context, id: egui::Id, selection: Option<Range<usize>>) {
    if table_grid::load_state(ctx, id).segmented {
        table_grid::invalidate(ctx, id, selection);
    }
}

pub fn reset_state(ctx: &egui::Context, id: egui::Id) {
    table_grid::reset(ctx, id);
}

/// Removes every egui memory entry associated with a closed tab so its undo
/// snapshots, cached spans, virtual heights, and segment/cell widgets are freed.
pub fn clear_state(ctx: &egui::Context, id: egui::Id) {
    table_grid::clear(ctx, id);
    ctx.data_mut(|data| {
        data.remove::<TextEditState>(id);
        data.remove::<Arc<CachedSpans>>(id.with("markdown-spans"));
        data.remove::<Arc<DocumentScan>>(id.with("document-scan"));
        data.remove::<Arc<ImageCache>>(id.with("image-cache"));
        data.remove::<Arc<FormulaCache>>(id.with("formula-cache"));
        data.remove::<SegmentRenderCaches>(id.with("segment-render-caches"));
        data.remove::<VirtualCache>(virtual_cache_id(id));
        data.remove::<usize>(egui::Id::new(("typewriter", id)));
    });
}

pub fn is_segmented(ctx: &egui::Context, id: egui::Id) -> bool {
    table_grid::load_state(ctx, id).segmented
}

pub fn has_editor_focus(ctx: &egui::Context, id: egui::Id) -> bool {
    let state = table_grid::load_state(ctx, id);
    if let Some(cell) = state.active_cell {
        return ctx.memory(|memory| memory.has_focus(table_grid::cell_id(id, state.epoch, cell)));
    }
    state.active_segment.is_some_and(|index| {
        ctx.memory(|memory| memory.has_focus(table_grid::segment_id(id, state.epoch, index)))
    })
}

/// Whether the body text editor, rather than a table cell or some other
/// widget, currently owns keyboard focus.
pub fn has_text_focus(ctx: &egui::Context, id: egui::Id) -> bool {
    let state = table_grid::load_state(ctx, id);
    if !state.segmented {
        return ctx.memory(|memory| memory.has_focus(id));
    }
    state.active_cell.is_none() && has_editor_focus(ctx, id)
}

pub fn navigate_table(
    ctx: &egui::Context,
    id: egui::Id,
    text: &mut String,
    backward: bool,
) -> Option<bool> {
    table_grid::navigate(ctx, id, text, backward)
}

fn char_selection(ctx: &egui::Context, id: egui::Id) -> Range<usize> {
    TextEditState::load(ctx, id)
        .and_then(|state| state.cursor.char_range())
        .map_or(0..0, |range| {
            let (a, b) = (range.primary.index, range.secondary.index);
            a.min(b)..a.max(b)
        })
}

fn store_char_selection(ctx: &egui::Context, id: egui::Id, selection: Range<usize>) {
    store_page_cursor(ctx, id, selection);
    ctx.memory_mut(|memory| memory.request_focus(id));
}

/// Stores a whole-document character selection in the page TextEdit state
/// without asking for focus.
fn store_page_cursor(ctx: &egui::Context, id: egui::Id, selection: Range<usize>) {
    let range = if selection.is_empty() {
        CCursorRange::one(CCursor::new(selection.start))
    } else {
        CCursorRange::two(CCursor::new(selection.start), CCursor::new(selection.end))
    };
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
}

/// Records an edit made outside the TextEdit in its undo history, so undoing
/// it steps back over the changed text instead of a stale state.
///
/// Whole-page documents keep egui's undoer on the page widget; segmented
/// documents record a document-level delta because their widget states are
/// rebuilt whenever the epoch advances.
pub fn feed_undo(
    ctx: &egui::Context,
    id: egui::Id,
    before_text: &str,
    before_selection: Range<usize>,
    after_text: &str,
    after_selection: Range<usize>,
) {
    let mut grid = table_grid::load_state(ctx, id);
    if grid.segmented {
        table_grid::record_text_change(
            &mut grid,
            before_text,
            before_selection,
            after_text,
            after_selection,
        );
        table_grid::store_state(ctx, id, grid);
        return;
    }
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let range = state
        .cursor
        .char_range()
        .unwrap_or_else(|| CCursorRange::one(CCursor::new(0)));
    let mut undoer = state.undoer();
    undoer.feed_state(
        ctx.input(|input| input.time),
        &(range, after_text.to_owned()),
    );
    state.set_undoer(undoer);
    state.store(ctx, id);
}

/// The widget whose undo history stands for the page right now.
struct HistoryEdit {
    widget: egui::Id,
    text: String,
    scope: HistoryScope,
}

enum HistoryScope {
    Page,
    Segment { global: Range<usize> },
    Cell { location: table_model::CellLocation },
}

/// Binds the focused segmented widget to the document text it was drawn from.
/// Any mismatch (stale layout, an external edit, structural changes) means
/// its local history cannot be mapped back safely.
fn history_edit(ctx: &egui::Context, id: egui::Id, text: &str) -> Option<HistoryEdit> {
    let grid = table_grid::load_state(ctx, id);
    if !grid.segmented {
        return Some(HistoryEdit {
            widget: id,
            text: text.to_owned(),
            scope: HistoryScope::Page,
        });
    }
    let anchor = grid.history.clone()?;
    let (widget, local, range, scope) = if let Some(location) = grid.active_cell {
        let (widget, raw, range) = table_grid::cell_history(id, grid.epoch, text, location)?;
        (widget, raw, range, HistoryScope::Cell { location })
    } else {
        let index = grid.active_segment?;
        let global = segments(text).get(index)?.clone();
        let local = text.get(global.clone())?.to_owned();
        let range = char_index(text, global.start)..char_index(text, global.end);
        (
            table_grid::segment_id(id, grid.epoch, index),
            local,
            range,
            HistoryScope::Segment { global },
        )
    };
    if anchor.widget != widget || anchor.range != range || anchor.text != local {
        return None;
    }
    Some(HistoryEdit {
        widget,
        text: local,
        scope,
    })
}

fn history_current(state: &TextEditState, text: &str) -> (CCursorRange, String) {
    let range = state
        .cursor
        .char_range()
        .unwrap_or_else(|| CCursorRange::one(CCursor::new(0)));
    (range, text.to_owned())
}

fn clamp_cursor(range: &CCursorRange, text: &str) -> CCursorRange {
    let max = text.chars().count();
    CCursorRange {
        primary: CCursor::new(range.primary.index.min(max)),
        secondary: CCursor::new(range.secondary.index.min(max)),
    }
}

/// Lightweight key identifying the active editor widget whose undo/redo
/// availability [`history_available`] reports, without cloning its undoer.
pub fn history_key(ctx: &egui::Context, id: egui::Id) -> u64 {
    table_grid::history_key(ctx, id)
}

/// Whether the page's undo and redo histories are non-empty right now.
pub fn history_available(ctx: &egui::Context, id: egui::Id, text: &str) -> (bool, bool) {
    let grid = table_grid::load_state(ctx, id);
    if grid.segmented {
        let document = table_grid::document_history_available(ctx, id);
        if document.0 || document.1 {
            return document;
        }
    }
    let Some(edit) = history_edit(ctx, id, text) else {
        return (false, false);
    };
    let state = TextEditState::load(ctx, edit.widget).unwrap_or_default();
    let current = history_current(&state, &edit.text);
    let undoer = state.undoer();
    (undoer.has_undo(&current), undoer.has_redo(&current))
}

/// Steps the page's focused widget (or the segmented document) through its
/// undo or redo history and writes the restored text back into `text`.
/// Returns whether text changed.
pub fn history_step(ctx: &egui::Context, id: egui::Id, text: &mut String, redo: bool) -> bool {
    let grid = table_grid::load_state(ctx, id);
    if grid.segmented {
        let available = if redo {
            !grid.redo.is_empty()
        } else {
            !grid.undo.is_empty()
        };
        if available {
            let Some(selection) = table_grid::step_document_history(ctx, id, text, redo) else {
                return false;
            };
            table_grid::invalidate(ctx, id, Some(selection));
            return true;
        }
    }
    let Some(edit) = history_edit(ctx, id, text) else {
        return false;
    };
    let mut state = TextEditState::load(ctx, edit.widget).unwrap_or_default();
    let current = history_current(&state, &edit.text);
    let mut undoer = state.undoer();
    let next = if redo {
        undoer.redo(&current)
    } else {
        undoer.undo(&current)
    };
    let Some((recorded, restored)) = next.cloned() else {
        return false;
    };
    let cursor = clamp_cursor(&recorded, &restored);
    match edit.scope {
        HistoryScope::Page => {
            *text = restored;
            state.cursor.set_char_range(Some(cursor));
            state.set_undoer(undoer);
            state.store(ctx, edit.widget);
        }
        HistoryScope::Segment { global } => {
            if text.get(global.clone()).is_none() {
                return false;
            }
            let start = char_index(text, global.start);
            text.replace_range(global, &restored);
            let mut grid = table_grid::load_state(ctx, id);
            let end = start + restored.chars().count();
            grid.selection = Some(
                start + cursor.primary.index.min(cursor.secondary.index)
                    ..start + cursor.primary.index.max(cursor.secondary.index),
            );
            grid.history = Some(table_grid::HistoryAnchor {
                widget: edit.widget,
                range: start..end,
                text: restored,
            });
            state.cursor.set_char_range(Some(cursor));
            state.set_undoer(undoer);
            state.store(ctx, edit.widget);
            table_grid::store_state(ctx, id, grid);
        }
        HistoryScope::Cell { location } => {
            let mut grid = table_grid::load_state(ctx, id);
            let local = cursor.primary.index.min(cursor.secondary.index)
                ..cursor.primary.index.max(cursor.secondary.index);
            let Some((widget, selection, anchor)) =
                table_grid::restore_cell(id, grid.epoch, text, location, &restored, local)
            else {
                return false;
            };
            grid.selection = Some(selection);
            grid.history = Some(anchor);
            state.cursor.set_char_range(Some(cursor));
            state.set_undoer(undoer);
            state.store(ctx, widget);
            table_grid::store_state(ctx, id, grid);
        }
    }
    true
}

/// The byte offset of a char index, or the text's length past its end.
pub(super) fn byte_at(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(at, _)| at)
}

/// The width `text` takes when drawn with `format`.
fn measure(ui: &Ui, text: &str, format: &eframe::egui::TextFormat) -> f32 {
    ui.fonts(|fonts| {
        fonts
            .layout_no_wrap(text.to_owned(), format.font_id.clone(), format.color)
            .size()
            .x
    })
}

/// Character offset (what `CCursor` counts) where the 0-based `line` starts.
fn line_start(text: &str, line: usize) -> usize {
    text.split_inclusive('\n')
        .take(line)
        .map(|piece| piece.chars().count())
        .sum()
}

/// Byte range of the line holding the character at `index`.
fn line_at(text: &str, index: usize) -> Range<usize> {
    let byte = text
        .char_indices()
        .nth(index)
        .map_or(text.len(), |(byte, _)| byte);
    let start = text[..byte].rfind('\n').map_or(0, |line| line + 1);
    let end = text[byte..]
        .find('\n')
        .map_or(text.len(), |line| byte + line);
    start..end
}

/// Zero-based line index containing `byte`.
fn line_number_at_byte(text: &str, byte: usize) -> usize {
    let clamped = byte.min(text.len());
    text.as_bytes()[..clamped]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
}

/// Character offset (what `CCursor` counts) of a byte offset.
pub(super) fn char_index(text: &str, byte: usize) -> usize {
    text.get(..byte).map_or(0, |before| before.chars().count())
}

/// Paints the find bar's matches behind the text: a soft band for every
/// match, a stronger band with a ring for the current one.
pub(super) fn paint_matches(
    ui: &Ui,
    origin: Pos2,
    galley: &Galley,
    found: &Found,
    tokens: &Tokens,
) {
    let (control, colors) = (&tokens.control, &tokens.colors);
    let painter = ui.painter();
    let shift = origin.to_vec2();
    let text = galley.text();
    let mut cursor = (0usize, 0usize);
    for (index, range) in found.matches.iter().enumerate() {
        let start_char = char_at_byte(text, range.start, &mut cursor);
        let end_char = char_at_byte(text, range.end, &mut cursor);
        let start = galley.pos_from_ccursor(CCursor::new(start_char));
        let end = galley.pos_from_ccursor(CCursor::new(end_char));
        let mut band = Rect::from_min_max(start.min, egui::pos2(end.min.x, start.max.y));
        if end.min.y != start.min.y {
            // The match wraps: its band ends at the right edge of the row.
            band.max.x = galley.rect.right();
        }
        let band = band.translate(shift).expand2(egui::vec2(1.0, 0.0));
        let current = found.current == Some(index);
        let fill = if current {
            colors.accent_soft_hover
        } else {
            colors.accent_soft
        };
        painter.rect_filled(band, control.radius_small, style::color(fill));
        if current {
            painter.rect_stroke(
                band,
                control.radius_small,
                Stroke::new(control.border_width, style::color(colors.accent)),
            );
        }
    }
}

/// Byte offset to char offset with a cursor that only walks forward through
/// sorted ranges, so a frame with many matches scans the text once.
fn char_at_byte(text: &str, byte: usize, cursor: &mut (usize, usize)) -> usize {
    let byte = byte.min(text.len());
    if byte >= cursor.0 && text.is_char_boundary(byte) {
        cursor.1 += text[cursor.0..byte].chars().count();
        cursor.0 = byte;
    } else {
        cursor.0 = byte;
        cursor.1 = text[..byte].chars().count();
    }
    cursor.1
}

/// Per-segment image/formula caches for a segmented document, reset whenever
/// the tab revision changes.
#[derive(Clone, Default)]
struct SegmentRenderCaches {
    revision: u64,
    images: std::collections::HashMap<(usize, usize), Arc<ImageCache>>,
    formulas: std::collections::HashMap<(usize, usize), Arc<FormulaCache>>,
}

/// The tallest an image is drawn; taller pictures scroll with the page.
const IMAGE_MAX_HEIGHT: f32 = 480.0;

/// An image, ready to draw.
struct Picture {
    /// The file the image comes from.
    path: PathBuf,
    /// The range of the image's source in the text.
    source: Range<usize>,
    /// The size it is drawn at.
    size: Vec2,
    /// Centered in the column (an image alone on its line) or in place.
    centered: bool,
}

/// What the page does with the images of a document.
#[derive(Default)]
struct Pictures {
    /// Source ranges and the space each takes, for the text layout.
    rows: Vec<layout::Reserve>,
    /// The images to paint over their hidden source.
    drawn: Vec<Picture>,
}

/// One image position parsed from the document; cached by revision so the
/// Markdown parser only runs when the text changes.
#[derive(Clone)]
struct CachedImage {
    source: Range<usize>,
    target: Range<usize>,
    line: Range<usize>,
    centered: bool,
}

struct ImageCache {
    revision: u64,
    images: Vec<CachedImage>,
}

fn build_image_cache(text: &str, spans: &[markdown::Span], revision: u64) -> ImageCache {
    let mut images = Vec::new();
    for image in markdown::images(text) {
        let line = line_at(text, char_index(text, image.source.start));
        // A line of a code block or front matter is raw text, even when it looks like an image.
        if spans.iter().any(|span| {
            (span.style.code_block || span.style.front_matter)
                && span.range.start < line.end
                && line.start < span.range.end
        }) {
            continue;
        }
        let centered = text[line.clone()].trim() == text[image.source.clone()].trim();
        images.push(CachedImage {
            source: image.source,
            target: image.target,
            line,
            centered,
        });
    }
    ImageCache { revision, images }
}

fn image_cache(
    ctx: &egui::Context,
    id: egui::Id,
    tab: &Tab,
    spans: &[markdown::Span],
) -> Arc<ImageCache> {
    let cache_id = id.with("image-cache");
    if let Some(cached) = ctx.data(|data| data.get_temp::<Arc<ImageCache>>(cache_id))
        && cached.revision == tab.revision
    {
        return cached;
    }
    let cache = Arc::new(build_image_cache(&tab.text, spans, tab.revision));
    ctx.data_mut(|data| data.insert_temp(cache_id, cache.clone()));
    cache
}

/// Draws the cached images that are not on the caret line. A file that cannot
/// be read keeps its text; the destination stays hidden.
#[allow(clippy::too_many_arguments)]
fn pictures_cached(
    ctx: &egui::Context,
    text: &str,
    document_path: Option<&Path>,
    cache: &ImageCache,
    width: f32,
    tokens: &Tokens,
    images: &mut Images,
    reveal: &Range<usize>,
) -> Pictures {
    let mut pictures = Pictures::default();
    let base = document_path
        .and_then(|path| path.parent())
        .map(Path::to_path_buf);
    let margin = tokens.control.space_md;
    for image in &cache.images {
        if image.line.start <= reveal.end && reveal.start < image.line.end {
            continue;
        }
        let Some(path) = resolve(base.as_deref(), &text[image.target.clone()]) else {
            continue;
        };
        let Some(natural) = images.size(ctx, &path) else {
            continue;
        };
        let size = fitted(natural, Vec2::new(width, IMAGE_MAX_HEIGHT));
        let source = if image.centered {
            pictures.rows.push(layout::Reserve {
                source: image.line.clone(),
                size: Vec2::new(0.0, size.y + 2.0 * margin),
            });
            image.line.clone()
        } else {
            pictures.rows.push(layout::Reserve {
                source: image.source.clone(),
                size,
            });
            image.source.clone()
        };
        pictures.drawn.push(Picture {
            path,
            source,
            size,
            centered: image.centered,
        });
    }
    pictures
}

/// The file an image destination names. Remote, UNC, and URI paths are not
/// treated as local files to avoid unintended network/NTLM requests.
fn resolve(base: Option<&Path>, destination: &str) -> Option<PathBuf> {
    let destination = destination.trim_matches(['<', '>']);
    let lower = destination.to_ascii_lowercase();
    if destination.contains("://")
        || destination.starts_with("//")
        || destination.starts_with(r"\\")
        || lower.starts_with(r"\\?\unc\")
        || lower.starts_with("data:")
        || lower.starts_with("file:")
    {
        return None;
    }
    let path = Path::new(destination);
    match base {
        Some(base) => Some(base.join(path)),
        None if path.is_absolute() => Some(path.to_path_buf()),
        None => None,
    }
}

/// The size an image is drawn at: at most `max`, keeping its aspect ratio.
fn fitted(size: Vec2, max: Vec2) -> Vec2 {
    if size.x <= 0.0 || size.y <= 0.0 {
        return Vec2::ZERO;
    }
    let scale = (max.x / size.x).min(max.y / size.y).min(1.0);
    size * scale
}

/// Paints each image over its hidden source: centered in `width` when it is
/// alone on its line, in place otherwise.
fn draw_pictures(
    ui: &Ui,
    galley: &Galley,
    galley_pos: Pos2,
    pictures: &[Picture],
    width: f32,
    tokens: &Tokens,
    images: &Images,
) {
    let painter = ui.painter();
    for picture in pictures {
        let Some(texture) = images.texture(&picture.path) else {
            continue;
        };
        let Some(before) = galley.text().get(..picture.source.start) else {
            continue;
        };
        let cursor = CCursor::new(before.chars().count());
        let at = galley.pos_from_ccursor(cursor);
        let (left, top) = if picture.centered {
            (
                galley_pos.x + (width - picture.size.x) / 2.0,
                at.top() + galley_pos.y + tokens.control.space_md,
            )
        } else {
            (at.left() + galley_pos.x, at.top() + galley_pos.y)
        };
        painter.image(
            texture.id(),
            Rect::from_min_size(egui::pos2(left, top), picture.size),
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

/// A formula drawn over its hidden source.
#[derive(Clone)]
struct Formula {
    source: Range<usize>,
    layout: math::MathLayout,
    centered: bool,
}

/// What the page does with the formulas of a document.
#[derive(Default)]
struct Formulas {
    /// Source ranges and the space each formula takes, for the text layout.
    rows: Vec<layout::Reserve>,
    /// The formulas to paint over their hidden source.
    drawn: Vec<Formula>,
}

/// One measured formula ready to be shown or hidden by `reveal`.
#[derive(Clone)]
struct PreparedFormula {
    source: Range<usize>,
    rows: Vec<layout::Reserve>,
    drawn: Formula,
}

struct FormulaCache {
    revision: u64,
    font_size: u32,
    tokens_hash: u64,
    formulas: Vec<PreparedFormula>,
}

fn render_token_hash(tokens: &Tokens) -> u64 {
    let mut hash = typography_hash(tokens);
    let c = tokens.colors.text;
    for byte in [c.r, c.g, c.b, c.a] {
        hash = fnv_bytes(hash, &[byte]);
    }
    hash = fnv_bytes(hash, &tokens.control.space_md.to_bits().to_le_bytes());
    hash
}

/// Measures every math span of `text` (without applying the caret reveal).
/// Parsing TeX and laying formulas out is expensive, so the result is cached
/// per revision, font size and text color.
fn build_formula_cache(
    ui: &Ui,
    text: &str,
    spans: &[markdown::Span],
    tokens: &Tokens,
    font_size: f32,
    revision: u64,
) -> FormulaCache {
    let margin = tokens.control.space_md;
    let color = style::color(tokens.colors.text);
    let mut formulas = Vec::new();
    for span in spans
        .iter()
        .filter(|span| span.style.math && !span.style.marker)
    {
        let Some(tex) = text.get(span.range.clone()) else {
            continue;
        };
        let first = line_at(text, char_index(text, span.range.start));
        // The end is the first byte of the closing `$$`, which may be on a
        // later line than the last TeX byte.
        let multiline = tex.contains('\n');
        // Multi-line math ends before the line break ahead of its closing `$$`.
        let closing = if text[span.range.end..].starts_with("\r\n") {
            span.range.end + 2
        } else if text[span.range.end..].starts_with('\n') {
            span.range.end + 1
        } else {
            span.range.end
        };
        let last = line_at(text, char_index(text, closing));
        // Display math alone on its line is centered like an image; otherwise
        // it sits where its source is. Multi-line display math is only
        // rendered when its delimiters own the first and last line.
        let centered = span.style.math_display
            && if multiline {
                text[first.clone()].trim() == "$$" && text[last.clone()].trim() == "$$"
            } else {
                let trimmed = text[first.clone()].trim();
                trimmed.starts_with("$$") && trimmed.ends_with("$$")
            };
        if multiline && !centered {
            continue;
        }
        // A centered display formula owns its whole block, so the caret on any
        // line of it reveals all of its source; single-line math only reveals
        // the line holding the TeX start.
        let source = if multiline {
            first.start..last.end
        } else {
            first.clone()
        };
        // A line of a code block or front matter is raw text, even when it looks like math.
        if spans.iter().any(|other| {
            (other.style.code_block || other.style.front_matter)
                && other.range.start < source.end
                && source.start < other.range.end
        }) {
            continue;
        }
        // A formula in a heading grows with it, like the text around it.
        let size = match span.style.heading {
            Some(level) => layout::heading_size(tokens, font_size, level),
            None => font_size,
        };
        let Some(layout) = math::layout(ui, tex, size, color) else {
            continue;
        };
        let mut rows = Vec::new();
        let drawn = if centered {
            let height = layout.size.y + 2.0 * margin;
            rows.push(layout::Reserve {
                source: first.clone(),
                size: Vec2::new(0.0, height),
            });
            if multiline {
                // The first line reserves the whole formula; the other lines
                // of the block collapse to zero height so the formula takes
                // only one line's space.
                let mut at = first.end + 1;
                while at <= last.end {
                    let line = line_at(text, char_index(text, at));
                    rows.push(layout::Reserve {
                        source: line.clone(),
                        size: Vec2::ZERO,
                    });
                    at = line.end + 1;
                }
            }
            Formula {
                source: source.clone(),
                layout,
                centered,
            }
        } else {
            // image_rows spreads `target - chars` over the gaps of the hidden
            // source, whose glyphs keep their natural advance at 1pt. Asking
            // for `formula + chars - natural` makes the source end up exactly
            // one formula wide.
            let natural = ui.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        tex.to_owned(),
                        FontId::new(1.0, FontFamily::Proportional),
                        Color32::WHITE,
                    )
                    .size()
                    .x
            });
            let chars = tex.chars().count() as f32;
            rows.push(layout::Reserve {
                source: span.range.clone(),
                size: Vec2::new(layout.size.x + chars - natural, layout.size.y),
            });
            Formula {
                source: span.range.clone(),
                layout,
                centered,
            }
        };
        formulas.push(PreparedFormula {
            source,
            rows,
            drawn,
        });
    }
    FormulaCache {
        revision,
        font_size: font_size.to_bits(),
        tokens_hash: render_token_hash(tokens),
        formulas,
    }
}

fn formula_cache(
    ui: &Ui,
    id: egui::Id,
    tab: &Tab,
    spans: &[markdown::Span],
    tokens: &Tokens,
    font_size: f32,
) -> Arc<FormulaCache> {
    let cache_id = id.with("formula-cache");
    let tokens_hash = render_token_hash(tokens);
    if let Some(cached) = ui
        .ctx()
        .data(|data| data.get_temp::<Arc<FormulaCache>>(cache_id))
        && cached.revision == tab.revision
        && cached.font_size == font_size.to_bits()
        && cached.tokens_hash == tokens_hash
    {
        return cached;
    }
    let cache = Arc::new(build_formula_cache(
        ui,
        &tab.text,
        spans,
        tokens,
        font_size,
        tab.revision,
    ));
    ui.ctx()
        .data_mut(|data| data.insert_temp(cache_id, cache.clone()));
    cache
}

/// Applies the caret line's reveal rule to cached formulas.
fn formulas_cached(cache: &FormulaCache, reveal: &Range<usize>) -> Formulas {
    let mut formulas = Formulas::default();
    for entry in &cache.formulas {
        if entry.source.start <= reveal.end && reveal.start < entry.source.end {
            continue;
        }
        formulas.rows.extend(entry.rows.iter().cloned());
        formulas.drawn.push(entry.drawn.clone());
    }
    formulas
}

/// Test helper: the formulas of `text` with `reveal` applied.
#[cfg(test)]
fn formulas(
    ui: &Ui,
    text: &str,
    spans: &[markdown::Span],
    tokens: &Tokens,
    font_size: f32,
    reveal: &Range<usize>,
) -> Formulas {
    let cache = build_formula_cache(ui, text, spans, tokens, font_size, 0);
    formulas_cached(&cache, reveal)
}

/// Paints each formula over its hidden source: centered in `width` for display
/// math, in place otherwise.
fn draw_formulas(
    ui: &Ui,
    galley: &Galley,
    galley_pos: Pos2,
    formulas: &[Formula],
    width: f32,
    tokens: &Tokens,
    font_size: f32,
) {
    let painter = ui.painter();
    let color = style::color(tokens.colors.text);
    for formula in formulas {
        let Some(before) = galley.text().get(..formula.source.start) else {
            continue;
        };
        let at = galley.pos_from_ccursor(CCursor::new(before.chars().count()));
        let origin = if formula.centered {
            egui::pos2(
                galley_pos.x + (width - formula.layout.size.x) / 2.0,
                at.top() + galley_pos.y + tokens.control.space_md,
            )
        } else {
            let y = row_baseline(galley, at, font_size).map_or_else(
                // No text on the row: center the formula in it.
                || at.top() + (at.height() - formula.layout.size.y) / 2.0,
                |baseline| baseline - formula.layout.baseline,
            );
            egui::pos2(at.left() + galley_pos.x, y + galley_pos.y)
        };
        math::paint(painter, origin, &formula.layout, color);
    }
}

/// The text baseline of the row holding the cursor rect `at`, in galley space.
///
/// Every glyph records its baseline in `pos.y`, but the 1pt glyphs that hide
/// markers and image sources are pushed around by the row's height; the
/// tallest glyph belongs to the real text.
fn row_baseline(galley: &Galley, at: Rect, font_size: f32) -> Option<f32> {
    let row = galley
        .rows
        .iter()
        .find(|row| (row.rect.top() - at.top()).abs() < 0.5)?;
    row.glyphs
        .iter()
        .filter(|glyph| glyph.font_impl_ascent > font_size * 0.5)
        .max_by(|a, b| a.font_impl_ascent.total_cmp(&b.font_impl_ascent))
        .map(|glyph| glyph.pos.y)
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    use eframe::egui::Rect;
    use eframe::egui::text::CCursor;
    use eframe::egui::text_selection::CCursorRange;
    use eframe::egui::widgets::text_edit::TextEditState;

    use super::table_grid;
    use super::{
        Images, Jump, Page, VirtualCache, VirtualScroll, char_index, edit_id, fitted,
        history_available, history_step, line_at, link_to_open, link_under_pointer, page_padding,
        resolve, segment_link, segments, virtual_cache_id, virtual_item_visible, virtual_items,
    };
    use crate::commands::table_model;
    use eframe::egui::Vec2;
    use sodamd_theme::Tokens;
    use std::path::{Path, PathBuf};

    fn formulas_in(text: &str, reveal: &std::ops::Range<usize>) -> super::Formulas {
        let spans = super::markdown::spans(text);
        let tokens = Tokens::light();
        let mut result = None;
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                result = Some(super::formulas(ui, text, &spans, &tokens, 16.0, reveal));
            });
        });
        result.expect("formulas should run")
    }

    #[test]
    fn multiline_display_math_is_one_centered_formula() {
        let text = "before\n$$\na=b\n$$\nafter";
        let formulas = formulas_in(text, &(text.len()..text.len()));
        assert_eq!(formulas.rows.len(), 3, "one reserved row per source line");
        assert_eq!(formulas.rows[0].source, 7..9);
        assert_eq!(formulas.rows[1].source, 10..13);
        assert_eq!(formulas.rows[2].source, 14..16);
        assert!(formulas.rows[0].size.y > 0.0);
        assert_eq!(formulas.rows[1].size, Vec2::ZERO);
        assert_eq!(formulas.rows[2].size, Vec2::ZERO);
        assert_eq!(formulas.drawn.len(), 1);
        assert!(formulas.drawn[0].centered);
        assert_eq!(formulas.drawn[0].source, 7..16);
    }

    #[test]
    fn a_caret_on_any_line_of_multiline_display_math_shows_its_source() {
        let text = "before\n$$\na=b\n$$\nafter";
        for reveal in [7..9, 10..13, 14..16] {
            let formulas = formulas_in(text, &reveal);
            assert!(formulas.rows.is_empty(), "{reveal:?}");
            assert!(formulas.drawn.is_empty(), "{reveal:?}");
        }
        // Lines around the block do not reveal it.
        for reveal in [0..6, 17..22] {
            let formulas = formulas_in(text, &reveal);
            assert_eq!(formulas.drawn.len(), 1, "{reveal:?}");
        }
    }

    #[test]
    fn multiline_math_not_fenced_by_own_lines_keeps_its_source() {
        let text = "before\n$$a\nb$$\nafter";
        let formulas = formulas_in(text, &(text.len()..text.len()));
        assert!(formulas.rows.is_empty());
        assert!(formulas.drawn.is_empty());

        let text = "before $a\nb$ after";
        let formulas = formulas_in(text, &(text.len()..text.len()));
        assert!(formulas.rows.is_empty());
        assert!(formulas.drawn.is_empty());
    }

    #[test]
    fn multiline_display_math_with_row_break_is_one_centered_formula() {
        let text = "before\n$$\na=b \\\\ c=d\n$$\nafter";
        let formulas = formulas_in(text, &(text.len()..text.len()));
        assert_eq!(formulas.rows.len(), 3);
        assert_eq!(formulas.rows[0].source, 7..9);
        assert_eq!(formulas.rows[1].source, 10..20);
        assert_eq!(formulas.rows[2].source, 21..23);
        assert!(formulas.rows[0].size.y > 0.0);
        assert_eq!(formulas.rows[1].size, Vec2::ZERO);
        assert_eq!(formulas.rows[2].size, Vec2::ZERO);
        assert_eq!(formulas.drawn.len(), 1);
        assert!(formulas.drawn[0].centered);
        assert_eq!(formulas.drawn[0].source, 7..23);
    }

    #[test]
    fn multiline_display_math_with_matrix_is_one_centered_formula() {
        let text = "before\n$$\n\\begin{pmatrix}\na & b \\\\\nc & d\n\\end{pmatrix}\n$$\nafter";
        let formulas = formulas_in(text, &(text.len()..text.len()));
        assert_eq!(formulas.rows.len(), 6);
        assert_eq!(formulas.drawn.len(), 1);
        assert!(formulas.drawn[0].centered);
        assert!(formulas.rows[0].size.y > 0.0);
        for row in &formulas.rows[1..] {
            assert_eq!(row.size, Vec2::ZERO);
        }
        let plain_text = "before\n$$\na=b\n$$\nafter";
        let plain = formulas_in(plain_text, &(plain_text.len()..plain_text.len()));
        assert!(formulas.rows[0].size.y > plain.rows[0].size.y);
    }

    #[test]
    fn single_line_display_math_still_centers_like_before() {
        let text = "before\n$$a=b$$\nafter";
        let formulas = formulas_in(text, &(text.len()..text.len()));
        assert_eq!(formulas.rows.len(), 1);
        assert_eq!(formulas.rows[0].source, 7..14);
        assert!(formulas.rows[0].size.y > 0.0);
        assert_eq!(formulas.drawn.len(), 1);
        assert!(formulas.drawn[0].centered);
        assert_eq!(formulas.drawn[0].source, 7..14);
    }

    #[test]
    fn multiline_display_math_accepts_crlf_line_endings() {
        let text = "before\r\n$$\r\na=b\r\n$$\r\nafter";
        let formulas = formulas_in(text, &(text.len()..text.len()));
        assert_eq!(formulas.rows.len(), 3);
        assert_eq!(formulas.rows[0].source, 8..11);
        assert_eq!(formulas.rows[1].source, 12..16);
        assert_eq!(formulas.rows[2].source, 17..20);
        assert_eq!(formulas.drawn.len(), 1);
        assert!(formulas.drawn[0].centered);
        assert_eq!(formulas.drawn[0].source, 8..20);
    }

    #[test]
    fn page_padding_breathes_out_and_gives_narrow_sheets_the_room() {
        let tokens = Tokens::light();
        let layout = &tokens.layout;
        let wide = page_padding(Vec2::new(layout.content_max_width, 900.0), &tokens);
        assert_eq!(wide.left, layout.content_pad_x);
        assert_eq!(wide.right, layout.content_pad_x);
        assert_eq!(wide.top, layout.content_pad_top);
        assert_eq!(wide.bottom, layout.content_pad_bottom);

        // The shortest window with the sidebar open.
        let narrow = page_padding(Vec2::new(356.0, 264.0), &tokens);
        assert_eq!(narrow.left, narrow.right);
        assert_eq!(narrow.left, tokens.control.space_xl);
        assert_eq!(narrow.top, tokens.control.space_xl);
        assert_eq!(narrow.bottom, tokens.control.space_xl * 2.0);

        // The side padding only rises as the sheet widens, and never past
        // the token.
        let mut last = 0.0;
        for width in [356.0, 480.0, 608.0, 700.0, 820.0] {
            let padding = page_padding(Vec2::new(width, 704.0), &tokens);
            assert_eq!(padding.left, padding.right);
            assert!(padding.left >= last, "{width}");
            assert!(padding.left <= layout.content_pad_x, "{width}");
            last = padding.left;
        }
        // 608 is a 640-wide window without the sidebar: the text is wider
        // than the fixed 2 * content_pad_x it used to get.
        let window = page_padding(Vec2::new(608.0, 704.0), &tokens);
        assert!(608.0 - window.left - window.right > 608.0 - 2.0 * layout.content_pad_x);
        // A short window trims the top and bottom rest, down to space_xl.
        let short = page_padding(Vec2::new(608.0, 264.0), &tokens);
        assert!(short.top >= tokens.control.space_xl && short.top < layout.content_pad_top);
        assert!(
            short.bottom >= tokens.control.space_xl * 2.0
                && short.bottom < layout.content_pad_bottom
        );
    }

    #[test]
    fn line_at_holds_the_whole_line_of_a_character() {
        let text = "ab\ncde\n中f";
        assert_eq!(line_at(text, 0), 0..2);
        assert_eq!(line_at(text, 2), 0..2);
        assert_eq!(line_at(text, 4), 3..6);
        // Character offsets, not bytes: 中 starts at byte 7.
        assert_eq!(line_at(text, 7), 7..11);
        assert_eq!(line_at(text, 9), 7..11);
    }

    #[test]
    fn relative_image_destinations_join_the_document_folder() {
        assert_eq!(
            resolve(Some(Path::new("C:/docs")), "a.png"),
            Some(PathBuf::from("C:/docs/a.png"))
        );
        assert_eq!(
            resolve(Some(Path::new("C:/docs")), "<b c.png>"),
            Some(PathBuf::from("C:/docs/b c.png"))
        );
        assert_eq!(resolve(None, "a.png"), None);
        // What counts as absolute is the platform's call: a drive letter is
        // absolute on Windows only, so the test asks its own platform.
        let absolute = if cfg!(windows) {
            "C:/pictures/a.png"
        } else {
            "/pictures/a.png"
        };
        assert_eq!(resolve(None, absolute), Some(PathBuf::from(absolute)));
        assert_eq!(resolve(Some(Path::new("C:/docs")), "https://x/a.png"), None);
    }

    #[test]
    fn images_shrink_to_fit_but_never_grow() {
        let max = Vec2::new(820.0, 480.0);
        assert_eq!(
            fitted(Vec2::new(1200.0, 600.0), max),
            Vec2::new(820.0, 410.0)
        );
        assert_eq!(fitted(Vec2::new(100.0, 50.0), max), Vec2::new(100.0, 50.0));
        // Tall images are bounded by the height, not the width.
        assert_eq!(
            fitted(Vec2::new(480.0, 960.0), max),
            Vec2::new(240.0, 480.0)
        );
        assert_eq!(fitted(Vec2::ZERO, max), Vec2::ZERO);
    }

    #[test]
    fn undo_history_steps_both_ways_and_clears_redo_on_edit() {
        use eframe::egui::util::undoer::Undoer;

        let mut undoer: Undoer<(CCursorRange, String)> = Undoer::default();
        let at =
            |index: usize, text: &str| (CCursorRange::one(CCursor::new(index)), text.to_owned());
        let a = at(1, "ab");
        let b = at(2, "abc");
        undoer.add_undo(&a);
        undoer.add_undo(&b);
        assert!(undoer.has_undo(&b));
        assert!(!undoer.has_redo(&b));
        let back = undoer.undo(&b).cloned().unwrap();
        assert_eq!(back, a);
        assert!(undoer.has_redo(&back));
        let forward = undoer.redo(&back).cloned().unwrap();
        assert_eq!(forward, b);
        let back = undoer.undo(&b).cloned().unwrap();
        assert_eq!(back, a);
        // An edit after undo starts a new branch and drops the redo states.
        let c = at(3, "abcd");
        undoer.feed_state(1.0, &c);
        assert!(!undoer.has_redo(&c));
        undoer.feed_state(2.5, &c);
        assert_eq!(undoer.undo(&c).cloned().unwrap(), a);
    }

    #[test]
    fn default_undoer_keeps_the_newest_hundred_full_text_points() {
        use eframe::egui::util::undoer::Undoer;

        let mut undoer: Undoer<(CCursorRange, String)> = Undoer::default();
        let at =
            |index: usize, text: &str| (CCursorRange::one(CCursor::new(index)), text.to_owned());
        for i in 0..150 {
            undoer.add_undo(&at(i, &format!("text {i}")));
        }

        let mut current = at(149, "text 149");
        let mut steps = 0;
        let mut oldest = current.clone();
        while let Some(previous) = undoer.undo(&current).cloned() {
            current = previous;
            oldest = current.clone();
            steps += 1;
        }
        // egui's default keeps 100 states, so the newest one has 99 steps back.
        assert_eq!(steps, 99);
        assert_eq!(oldest.1, "text 50");
        assert_eq!(undoer.redo(&current).cloned().expect("redo").1, "text 51");
    }

    #[test]
    fn page_history_restores_text_and_cursor() {
        let ctx = egui::Context::default();
        let id = edit_id(1);
        let mut text = "hello world".to_owned();
        let mut state = TextEditState::default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(CCursorRange::one(CCursor::new(0)), String::new()));
        undoer.add_undo(&(CCursorRange::one(CCursor::new(5)), "hello".to_owned()));
        undoer.add_undo(&(CCursorRange::one(CCursor::new(11)), text.clone()));
        state.set_undoer(undoer);
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(11))));
        state.store(&ctx, id);

        assert_eq!(history_available(&ctx, id, &text), (true, false));
        assert!(history_step(&ctx, id, &mut text, false));
        assert_eq!(text, "hello");
        let state = TextEditState::load(&ctx, id).unwrap();
        assert_eq!(state.cursor.char_range().unwrap().primary.index, 5);
        assert_eq!(history_available(&ctx, id, &text), (true, true));

        assert!(history_step(&ctx, id, &mut text, false));
        assert_eq!(text, "");
        assert_eq!(history_available(&ctx, id, &text), (false, true));
        assert!(!history_step(&ctx, id, &mut text, false));

        assert!(history_step(&ctx, id, &mut text, true));
        assert_eq!(text, "hello");
        assert!(history_step(&ctx, id, &mut text, true));
        assert_eq!(text, "hello world");
        assert_eq!(history_available(&ctx, id, &text), (true, false));
    }

    #[test]
    fn cell_history_writes_only_the_cell_content() {
        let ctx = egui::Context::default();
        let id = edit_id(2);
        let mut text = "intro\n\n| A | B |\n| - | - |\n| ab | cd |\n\noutro".to_owned();
        let before = text.clone();
        let blocks = table_model::tables(&text);
        let table = &blocks[0];
        let location = table_model::CellLocation {
            table: 0,
            row: 2,
            col: 0,
        };
        let content = table.row(2).unwrap().cells[0].content.clone();
        let base = char_index(&text, content.start);
        let widget = table_grid::cell_id(id, 7, location);
        let mut grid = table_grid::load_state(&ctx, id);
        grid.segmented = true;
        grid.epoch = 7;
        grid.active_cell = Some(location);
        grid.history = Some(table_grid::HistoryAnchor {
            widget,
            range: base..base + 2,
            text: "ab".to_owned(),
        });
        table_grid::store_state(&ctx, id, grid);

        let mut state = TextEditState::default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(CCursorRange::one(CCursor::new(1)), "a".to_owned()));
        undoer.add_undo(&(CCursorRange::one(CCursor::new(2)), "ab".to_owned()));
        state.set_undoer(undoer);
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(2))));
        state.store(&ctx, widget);

        assert_eq!(history_available(&ctx, id, &text), (true, false));
        assert!(history_step(&ctx, id, &mut text, false));
        assert_eq!(text, before.replacen("| ab | cd |", "| a | cd |", 1));
        assert_eq!(history_available(&ctx, id, &text), (false, true));
        let state = TextEditState::load(&ctx, widget).unwrap();
        assert_eq!(state.cursor.char_range().unwrap().primary.index, 1);

        assert!(history_step(&ctx, id, &mut text, true));
        assert_eq!(text, before);
    }

    #[test]
    fn segment_history_maps_local_cursor_back_to_the_document() {
        let ctx = egui::Context::default();
        let id = edit_id(3);
        let text0 = "alpha\n\n| A |\n| - |\n| x |\n\nbeta gamma\n";
        let mut text = text0.to_owned();
        let ranges = segments(&text);
        assert_eq!(ranges.len(), 2);
        let index = 1;
        let global = ranges[index].clone();
        let local = text[global.clone()].to_owned();
        let start = char_index(&text, global.start);
        let widget = table_grid::segment_id(id, 4, index);
        let grid = table_grid::GridState {
            segmented: true,
            epoch: 4,
            active_segment: Some(index),
            history: Some(table_grid::HistoryAnchor {
                widget,
                range: start..start + local.chars().count(),
                text: local.clone(),
            }),
            ..Default::default()
        };
        table_grid::store_state(&ctx, id, grid);

        let mut state = TextEditState::default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(
            CCursorRange::one(CCursor::new(1)),
            "beta gamma\n".to_owned(),
        ));
        undoer.add_undo(&(
            CCursorRange::one(CCursor::new(local.chars().count())),
            local.clone(),
        ));
        state.set_undoer(undoer);
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(local.chars().count()))));
        state.store(&ctx, widget);

        assert_eq!(history_available(&ctx, id, &text), (true, false));
        assert!(history_step(&ctx, id, &mut text, false));
        assert_eq!(text, format!("{}beta gamma\n", &text0[..global.start]));
        assert_eq!(super::selection(&ctx, id), start + 1..start + 1);
        // Two states only: this undo reached the oldest one.
        assert_eq!(history_available(&ctx, id, &text), (false, true));
        assert!(history_step(&ctx, id, &mut text, true));
        assert_eq!(text, text0);
    }

    #[test]
    fn stale_cell_history_is_refused_without_touching_text() {
        let ctx = egui::Context::default();
        let id = edit_id(4);
        let mut text = "| A |\n| - |\n| new |\n| ab |\n".to_owned();
        let location = table_model::CellLocation {
            table: 0,
            row: 2,
            col: 0,
        };
        let widget = table_grid::cell_id(id, 1, location);
        let grid = table_grid::GridState {
            segmented: true,
            epoch: 1,
            active_cell: Some(location),
            history: Some(table_grid::HistoryAnchor {
                widget,
                range: 14..16,
                text: "ab".to_owned(),
            }),
            ..Default::default()
        };
        table_grid::store_state(&ctx, id, grid);
        let mut state = TextEditState::default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(CCursorRange::one(CCursor::new(1)), "a".to_owned()));
        undoer.add_undo(&(CCursorRange::one(CCursor::new(2)), "ab".to_owned()));
        state.set_undoer(undoer);
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(2))));
        state.store(&ctx, widget);

        // A row was inserted without the editor being told: the anchor's span
        // and text no longer match, so the old local history must not apply.
        let before = text.clone();
        assert_eq!(history_available(&ctx, id, &text), (false, false));
        assert!(!history_step(&ctx, id, &mut text, false));
        assert_eq!(text, before);
        assert!(!history_step(&ctx, id, &mut text, true));
        assert_eq!(text, before);
    }

    #[test]
    fn click_maps_to_openable_link_text_only() {
        let text = concat!(
            "[inline](https://example.com) <https://auto.example> https://bare.example\n",
            "[ref][r] [shortcut] [mail](mailto:hi@example.com)\n",
            "[rel](./local.md) [anchor](#part) [js](javascript:alert(1))\n",
            "![alt](https://img.example) `[code](https://code.example)` $[math](https://math.example)$\n",
            "\n",
            "[r]: https://ref.example\n",
            "[shortcut]: https://shortcut.example\n",
        );
        let links = super::markdown::links(text);
        let mut targets: Vec<&str> = links.iter().map(|link| link.target.as_str()).collect();
        targets.sort_unstable();
        assert_eq!(
            targets,
            [
                "#part",
                "./local.md",
                "https://auto.example",
                "https://bare.example",
                "https://example.com",
                "https://ref.example",
                "https://shortcut.example",
                "javascript:alert(1)",
                "mailto:hi@example.com",
            ]
        );
        let at = |index| super::markdown::link_at_char(text, index);
        for link in &links {
            let first = char_index(text, link.text.start);
            let last = char_index(text, link.text.end) - 1;
            let edge = char_index(text, link.text.end);
            let openable =
                link.target.starts_with("https://") || link.target.starts_with("mailto:");
            for index in [first, last, edge] {
                assert_eq!(
                    link_to_open(index, at).map(|found| found.target),
                    openable.then(|| link.target.clone()),
                    "target {:?} at char {index}",
                    link.target
                );
            }
        }
        // Only the reference's visible label opens it, not the `[r]` suffix.
        let suffix = char_index(text, text.find("[ref][r]").unwrap() + "[ref]".len());
        for index in [suffix, suffix + 1, suffix + 3] {
            assert!(
                link_to_open(index, at).is_none(),
                "reference suffix {index}"
            );
        }
        let len = text.chars().count();
        for index in [0, len] {
            assert!(link_to_open(index, at).is_none(), "char {index}");
        }
        for needle in [
            "![alt]",
            "https://img.example",
            "[code]",
            "https://code.example",
            "[math]",
            "https://math.example",
            "[r]:",
            "https://ref.example",
            "[shortcut]:",
            "https://shortcut.example",
            "https://example.com)",
        ] {
            let index = char_index(text, text.find(needle).unwrap());
            assert!(
                link_to_open(index, at).is_none(),
                "{needle:?} must not open at char {index}"
            );
        }
    }

    #[test]
    fn relative_link_does_not_fall_back_to_a_previous_openable_link() {
        let link = |start: usize, end: usize, target: &str| super::markdown::Link {
            source: start..end,
            text: start..end,
            target: target.to_owned(),
        };
        let open = link(0, 1, "https://a.example");
        let relative = link(1, 2, "./b.md");
        let at = |index| match index {
            0 => Some(open.clone()),
            1 => Some(relative.clone()),
            _ => None,
        };
        assert_eq!(
            link_to_open(0, at).map(|found| found.target),
            Some("https://a.example".to_owned())
        );
        assert!(link_to_open(1, at).is_none());
        // Boundary retry is one character only, and a relative link there must
        // not let the openable link before it take over.
        assert!(link_to_open(2, at).is_none());
    }

    #[test]
    fn segment_click_maps_characters_back_to_document_bytes() {
        let text = concat!(
            "before [top](https://top.example)\n\n",
            "| A | B |\n| - | - |\n| 1 | 2 |\n\n",
            "中文 [段内](https://segment.example) tail\n",
        );
        let ranges = segments(text);
        assert_eq!(ranges.len(), 2);
        let links = super::markdown::links(text);
        for (range, target) in [
            (&ranges[0], "https://top.example"),
            (&ranges[1], "https://segment.example"),
        ] {
            let link = links.iter().find(|link| link.target == target).unwrap();
            let base = char_index(text, range.start);
            let first = char_index(text, link.text.start) - base;
            let last = char_index(text, link.text.end) - base - 1;
            let edge = char_index(text, link.text.end) - base;
            for index in [first, last, edge] {
                assert_eq!(
                    link_to_open(index, |i| segment_link(text, range, i)).map(|found| found.target),
                    Some(target.to_owned()),
                    "target {target:?} at local char {index}"
                );
            }
            let local_len = text[range.clone()].chars().count();
            assert!(link_to_open(0, |i| segment_link(text, range, i)).is_none());
            assert!(link_to_open(local_len, |i| segment_link(text, range, i)).is_none());
        }
        // The second segment's local index must not resolve against the first
        // segment, nor the other way around.
        let second = &ranges[1];
        let second_link = links
            .iter()
            .find(|link| link.target == "https://segment.example")
            .unwrap();
        let local = char_index(text, second_link.text.start) - char_index(text, second.start);
        assert!(link_to_open(local, |i| segment_link(text, &ranges[0], i)).is_none());
    }

    #[test]
    fn pointer_inside_a_link_label_opens_even_on_its_trailing_edge() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let text = "[链接 label](https://example.com) after";
        let target = "https://example.com";
        let galley = ctx.fonts(|fonts| {
            fonts.layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(16.0),
                egui::Color32::BLACK,
            )
        });
        let origin = egui::pos2(10.0, 20.0);
        let at = |index| super::markdown::link_at_char(text, index);
        let links = super::markdown::links(text);
        let link = links.iter().find(|link| link.target == target).unwrap();
        let first = char_index(text, link.text.start);
        let edge = char_index(text, link.text.end);
        let y = galley.pos_from_ccursor(CCursor::new(first)).center().y;
        let glyph = |index: usize| {
            let left = galley.pos_from_ccursor(CCursor::new(index)).left();
            let right = galley.pos_from_ccursor(CCursor::new(index + 1)).left();
            (left, right)
        };
        let click = |local_x: f32, local_y: f32| {
            link_under_pointer(
                egui::pos2(origin.x + local_x, origin.y + local_y),
                &galley,
                origin,
                at,
            )
            .map(|found| found.target)
        };

        let middle = first + 4;
        let (left, right) = glyph(middle);
        assert_eq!(
            click((left + right) / 2.0, y),
            Some(target.to_owned()),
            "a click inside the label opens the link"
        );

        let (left, right) = glyph(edge - 1);
        let trailing_x = left + (right - left) * 0.75;
        assert_eq!(
            galley
                .cursor_from_pos(egui::vec2(trailing_x, y))
                .ccursor
                .index,
            edge,
            "the trailing half of the last glyph maps past the label"
        );
        assert_eq!(
            click(trailing_x, y),
            Some(target.to_owned()),
            "the label's trailing boundary still opens it"
        );

        let after = char_index(text, text.find("after").unwrap());
        let (left, right) = glyph(after);
        assert_eq!(click((left + right) / 2.0, y), None);
        let destination = char_index(text, text.find("https://").unwrap() + 2);
        let (left, right) = glyph(destination);
        assert_eq!(click((left + right) / 2.0, y), None);

        // A galley ending in the link: egui clamps clicks right of it or below
        // it to the end of the text, where the boundary fallback would find the
        // label unless the hit test first requires the pointer inside the galley.
        let tight_text = "[链接 label](https://example.com)";
        let tight = ctx.fonts(|fonts| {
            fonts.layout_no_wrap(
                tight_text.to_owned(),
                egui::FontId::proportional(16.0),
                egui::Color32::BLACK,
            )
        });
        let tight_at = |index| super::markdown::link_at_char(tight_text, index);
        let tight_y = tight.pos_from_ccursor(CCursor::new(2)).center().y;
        let inside_x = (tight.pos_from_ccursor(CCursor::new(2)).left()
            + tight.pos_from_ccursor(CCursor::new(3)).left())
            / 2.0;
        let tight_click = |local_x: f32, local_y: f32| {
            link_under_pointer(
                egui::pos2(origin.x + local_x, origin.y + local_y),
                &tight,
                origin,
                tight_at,
            )
            .map(|found| found.target)
        };
        assert_eq!(tight_click(inside_x, tight_y), Some(target.to_owned()));
        assert_eq!(tight_click(tight.rect.right() + 5.0, tight_y), None);
        assert_eq!(tight_click(inside_x, tight.rect.bottom() + 5.0), None);
        assert_eq!(tight_click(-5.0, tight_y), None);
    }

    #[test]
    fn typing_in_a_segment_with_tables_lays_out_the_edited_text() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut tab = crate::tabs::Tab::new(77);
        tab.text = concat!(
            "第一段**中文**文字，继续写一些内容让它换行排版。\n\n",
            "| 列 | 值 |\n| --- | --- |\n| 甲 | 乙 |\n\n",
            "尾段中文。"
        )
        .to_owned();
        let tokens = Tokens::light();
        let mut images = Images::default();
        let page = Page {
            jump: Some(Jump::Range(0..0)),
            ..Page::default()
        };
        let input = |events: Vec<egui::Event>| egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..Default::default()
        };
        let frame = |tab: &mut crate::tabs::Tab, images: &mut Images, events: Vec<egui::Event>| {
            let _ = ctx.run(input(events), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    super::show(ui, tab, &tokens, 16.0, &page, images);
                });
            });
        };

        // The first frame places the caret in the paragraph before the table,
        // which is drawn by its own segment widget.
        frame(&mut tab, &mut images, Vec::new());
        // The widget edits its local buffer before writing it back. Laying the
        // result out with spans from the longer pre-edit text used to slice
        // inside a multi-byte character.
        frame(&mut tab, &mut images, vec![egui::Event::Text("x".into())]);
        frame(&mut tab, &mut images, Vec::new());
        assert_eq!(tab.text.matches('x').count(), 1, "{}", tab.text);
        assert!(tab.text.starts_with("x第一段**中文**文字"), "{}", tab.text);
        assert!(tab.text.contains("| 列 | 值 |"), "{}", tab.text);
    }

    #[test]
    fn outline_and_range_jumps_scroll_the_target_segment_into_view() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let heading = "### 阶段 1：检测盘点（不改代码）";
        let filler = "填充中文段落，把下面的标题推到首屏之外，确保跳转会滚动正文。\n\n";
        let tail = "目标行之后的正文。\n\n".repeat(8);
        let text = format!(
            "开头中文。\n\n| 列 | 值 |\n| --- | --- |\n| 甲 | 乙 |\n\n{}{heading}\n\n{tail}",
            filler.repeat(20)
        );
        let line = text.lines().position(|line| line == heading).unwrap();
        let heading_byte = text.find(heading).unwrap();
        let phrase = "检测盘点";
        let phrase_at = heading_byte + heading.find(phrase).unwrap();
        let phrase_bytes = phrase_at..phrase_at + phrase.len();
        let phrase_chars =
            char_index(&text, phrase_bytes.start)..char_index(&text, phrase_bytes.end);
        let expected_char = char_index(&text, heading_byte);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let run = |jump: Option<Jump>, tab: &mut crate::tabs::Tab, at: f64, images: &mut Images| {
            let page = Page {
                jump,
                ..Page::default()
            };
            let input = egui::RawInput {
                time: Some(at),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 800.0),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let scroll_id = ("editor scroll", tab.id);
                    egui::ScrollArea::vertical()
                        .id_salt(scroll_id)
                        .auto_shrink([false; 2])
                        .show(ui, |ui| {
                            super::show(ui, tab, &tokens, 16.0, &page, images);
                        });
                });
            });
            fn heading_pos(shape: &egui::Shape, heading: &str) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(t) => {
                        let at = t.galley.text().find(heading)?;
                        let chars = t.galley.text()[..at].chars().count();
                        Some(
                            t.galley
                                .pos_from_ccursor(CCursor::new(chars))
                                .translate(t.pos.to_vec2())
                                .left_top(),
                        )
                    }
                    egui::Shape::Vec(shapes) => {
                        shapes.iter().find_map(|shape| heading_pos(shape, heading))
                    }
                    _ => None,
                }
            }
            output
                .shapes
                .iter()
                .find_map(|clipped| heading_pos(&clipped.shape, heading))
        };

        let mut tab = crate::tabs::Tab::new(79);
        tab.text = text.clone();
        let before = run(None, &mut tab, 0.0, &mut images).expect("the target segment is painted");
        assert!(
            before.y > 800.0,
            "target starts below the viewport: {before:?}"
        );
        let _ = run(Some(Jump::Line(line)), &mut tab, 0.02, &mut images);
        assert_eq!(
            super::selection(&ctx, edit_id(tab.id)),
            expected_char..expected_char
        );
        let mut at = 0.04;
        let mut seen = Some(before);
        for _ in 0..40 {
            at += 0.02;
            if let Some(pos) = run(None, &mut tab, at, &mut images) {
                seen = Some(pos);
            }
        }
        let pos = seen.expect("the heading scrolls into view");
        assert!(
            (350.0..450.0).contains(&pos.y),
            "the target is centered in the viewport: {pos:?}"
        );

        let mut range_tab = crate::tabs::Tab::new(81);
        range_tab.text = text;
        let _ = run(
            Some(Jump::Range(phrase_bytes)),
            &mut range_tab,
            1.0,
            &mut images,
        );
        assert_eq!(super::selection(&ctx, edit_id(range_tab.id)), phrase_chars);
    }

    /// Paints `text` on a `width` wide page and returns the galleys the page
    /// drew, as the widget handed them to the painter.
    fn painted_galleys(text: &str, width: f32) -> Vec<std::sync::Arc<egui::Galley>> {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut tab = crate::tabs::Tab::new(78);
        tab.text = text.to_owned();
        let tokens = Tokens::light();
        let mut images = Images::default();
        let page = Page::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 800.0),
            )),
            ..Default::default()
        };
        let mut painted = Vec::new();
        for _ in 0..3 {
            let output = ctx.run(input(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    super::show(ui, &mut tab, &tokens, 16.0, &page, &mut images);
                });
            });
            painted.clear();
            for clipped in output.shapes {
                if let egui::Shape::Text(text) = clipped.shape {
                    painted.push(text.galley);
                }
            }
        }
        painted
    }

    /// Every row the widget painted stays inside the width it wrapped at.
    fn assert_painted_fits(galley: &egui::Galley, what: &str) {
        let wrap = galley.job.wrap.max_width;
        assert!(wrap > 0.0 && wrap.is_finite(), "{what}: wrap {wrap}");
        for (index, row) in galley.rows.iter().enumerate() {
            let line: String = row.glyphs.iter().map(|glyph| glyph.chr).collect();
            assert!(
                row.rect.max.x <= wrap + 0.01,
                "{what}: row {index} ends at {} past its {wrap} wrap: {line:?}",
                row.rect.max.x
            );
            assert!(
                row.visuals.mesh_bounds.max.x <= wrap + 0.01,
                "{what}: row {index} mesh ends at {} past {wrap}",
                row.visuals.mesh_bounds.max.x
            );
        }
        assert!(
            galley.rect.max.x <= wrap + 0.01,
            "{what}: the galley ends at {} past {wrap}",
            galley.rect.max.x
        );
    }

    /// The item's first row keeps its marker and text column, every row after
    /// it starts at that column, and at least one row continues it.
    fn assert_painted_hangs(galley: &egui::Galley, what: &str) -> f32 {
        let start = galley
            .rows
            .iter()
            .position(|row| !row.glyphs.is_empty())
            .expect("the item has rows");
        let first = &galley.rows[start];
        let content = first
            .glyphs
            .iter()
            .position(|glyph| !glyph.chr.is_whitespace() && glyph.chr != '-')
            .expect("the item has content");
        let column = first.glyphs[content].pos.x;
        assert!(column > 4.0, "{what}: the text column is {column}");
        let mut continued = 0;
        for (index, row) in galley.rows.iter().enumerate().skip(start + 1) {
            if row.glyphs.is_empty() || galley.rows[index - 1].ends_with_newline {
                continue;
            }
            assert_eq!(
                row.rect.min.x, column,
                "{what}: row {index} hangs from its content"
            );
            continued += 1;
        }
        assert!(continued >= 1, "{what}: the item wraps");
        column
    }

    #[test]
    fn a_narrow_page_wraps_a_long_list_item_inside_its_width() {
        let text = "- alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon\n";
        let galleys = painted_galleys(text, 320.0);
        let galley = galleys
            .iter()
            .find(|galley| galley.text() == text)
            .expect("the page paints the paragraph");
        assert!(
            galley.job.wrap.max_width < 320.0,
            "the page column is narrower than the window"
        );
        assert_painted_fits(galley, "list");
        assert_painted_hangs(galley, "list");
    }

    #[test]
    fn a_narrow_page_wraps_a_long_list_item_after_a_table_inside_its_width() {
        let text = concat!(
            "| 列 | 值 |\n| --- | --- |\n| 甲 | 乙 |\n\n",
            "- alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon\n"
        );
        let galleys = painted_galleys(text, 320.0);
        let galley = galleys
            .iter()
            .find(|galley| galley.text().contains("alpha beta") && galley.text().len() < text.len())
            .expect("the segment paints its paragraph");
        assert_painted_fits(galley, "segment");
        assert_painted_hangs(galley, "segment");
    }

    fn virtual_run(
        ctx: &egui::Context,
        tab: &mut crate::tabs::Tab,
        tokens: &Tokens,
        images: &mut Images,
        page: &Page,
        at: f64,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            time: Some(at),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("editor scroll", tab.id))
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        super::show(ui, tab, tokens, 16.0, page, images);
                    });
            });
        })
    }

    fn virtual_marker_pos(shape: &egui::Shape, marker: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) => {
                let at = text.galley.text().find(marker)?;
                let chars = text.galley.text()[..at].chars().count();
                Some(
                    text.galley
                        .pos_from_ccursor(CCursor::new(chars))
                        .translate(text.pos.to_vec2())
                        .left_top(),
                )
            }
            egui::Shape::Vec(shapes) => shapes
                .iter()
                .find_map(|shape| virtual_marker_pos(shape, marker)),
            _ => None,
        }
    }

    fn virtual_marker(output: &egui::FullOutput, marker: &str) -> Option<egui::Pos2> {
        output
            .shapes
            .iter()
            .find_map(|clipped| virtual_marker_pos(&clipped.shape, marker))
    }

    fn virtualization_text() -> String {
        let mut text = String::from("TOP_MARKER\n\n| k | v |\n| --- | --- |\n| a | b |\n\n");
        for index in 0..40 {
            text.push_str(&format!(
                "filler paragraph {index} with enough words to take one full line in the editor.\n\n| k | v |\n| --- | --- |\n| a | b |\n\n"
            ));
        }
        text.push_str("FAR_TARGET_HEADING\n\nAfter the far target.\n");
        for index in 0..20 {
            text.push_str(&format!(
                "trailing paragraph {index} leaves room below the target for a centered jump.\n\n"
            ));
        }
        text
    }

    #[test]
    fn virtualization_skips_far_segments_and_jumps_to_them() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let target_byte = text.find("FAR_TARGET_HEADING").unwrap();
        let target_char = char_index(&text, target_byte);
        let mut tab = crate::tabs::Tab::new(91);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let first = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.0, vec![]);
        assert!(virtual_marker(&first, "TOP_MARKER").is_some());
        assert!(
            virtual_marker(&first, "FAR_TARGET_HEADING").is_none(),
            "the first frame must not lay out far-away segments"
        );

        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let mut at = 0.02;
        let mut frame = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, at, vec![]);
        let mut seen = None;
        for _ in 0..60 {
            if let Some(pos) = virtual_marker(&frame, "FAR_TARGET_HEADING") {
                seen = Some(pos);
            }
            at += 0.02;
            frame = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, at, vec![]);
            if let Some(pos) = virtual_marker(&frame, "FAR_TARGET_HEADING") {
                seen = Some(pos);
            }
        }
        let pos = seen.expect("the target segment is mounted after the jump");
        assert!(
            (300.0..500.0).contains(&pos.y),
            "the target rests inside the viewport: {pos:?}"
        );
        assert_eq!(
            super::selection(&ctx, edit_id(tab.id)),
            target_char..target_char
        );
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));
    }

    #[test]
    fn virtualization_keeps_an_off_screen_focus_alive_while_scrolling() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let target_byte = text.find("FAR_TARGET_HEADING").unwrap();
        let target_char = char_index(&text, target_byte);
        let mut tab = crate::tabs::Tab::new(92);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let mut at = 0.02;
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, at, vec![]);
        for _ in 0..30 {
            at += 0.02;
            let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, at, vec![]);
        }
        assert_eq!(
            super::selection(&ctx, edit_id(tab.id)),
            target_char..target_char
        );
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));

        let mut frame = None;
        for _ in 0..20 {
            at += 0.02;
            let events = vec![
                egui::Event::PointerMoved(egui::pos2(500.0, 400.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 2000.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            frame = Some(virtual_run(
                &ctx,
                &mut tab,
                &tokens,
                &mut images,
                &initial,
                at,
                events,
            ));
        }
        let frame = frame.unwrap();
        let top = virtual_marker(&frame, "TOP_MARKER").expect("scrolled back to the top");
        assert!(
            top.y >= 0.0 && top.y < 800.0,
            "top marker is visible: {top:?}"
        );
        assert_eq!(
            super::selection(&ctx, edit_id(tab.id)),
            target_char..target_char
        );
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));
        at += 0.02;
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &initial,
            at,
            vec![egui::Event::Text("Z".to_owned())],
        );
        assert!(
            tab.text.contains("ZFAR_TARGET_HEADING"),
            "typing still reaches the focused off-screen segment"
        );
        assert_eq!(
            super::selection(&ctx, edit_id(tab.id)),
            (target_char + 1)..(target_char + 1)
        );
    }

    #[test]
    fn virtualization_finds_and_focuses_a_far_table_cell() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut text = String::new();
        for index in 0..30 {
            text.push_str(&format!(
                "paragraph {index} before the target table.\n\n| k | v |\n| --- | --- |\n| a | b |\n\n"
            ));
        }
        text.push_str(
            "target table:\n\n| name | note |\n| --- | --- |\n| CELL_TARGET_anchor | value |\n\n",
        );
        for index in 0..20 {
            text.push_str(&format!(
                "trailing paragraph {index} leaves room below the target table.\n\n"
            ));
        }
        let target_byte = text.find("CELL_TARGET").unwrap();
        let target_end = target_byte + "CELL_TARGET".len();
        let target_char = char_index(&text, target_byte);
        let target_end_char = char_index(&text, target_end);
        let mut tab = crate::tabs::Tab::new(93);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Range(target_byte..target_end)),
            virtualize: true,
            ..Page::default()
        };
        let mut at = 0.02;
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, at, vec![]);
        for _ in 0..60 {
            at += 0.02;
            let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, at, vec![]);
        }
        assert_eq!(
            super::selection(&ctx, edit_id(tab.id)),
            target_char..target_end_char
        );
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));

        for _ in 0..20 {
            at += 0.02;
            let events = vec![
                egui::Event::PointerMoved(egui::pos2(500.0, 400.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 2000.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, at, events);
        }
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));
        at += 0.02;
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &initial,
            at,
            vec![egui::Event::Text("Z".to_owned())],
        );
        assert!(
            tab.text.contains("Z_anchor"),
            "typing replaces the selected text in the off-screen cell"
        );
        assert_eq!(
            super::selection(&ctx, edit_id(tab.id)),
            (target_char + 1)..(target_char + 1)
        );
    }

    #[test]
    fn virtual_cache_reuses_heights_until_key_or_content_changes() {
        let tokens = Tokens::light();
        let mut text = String::from(
            "first paragraph.\n\n| k | v |\n| --- | --- |\n| a | b |\n\nlast paragraph.\n",
        );
        let tables = table_model::tables(&text);
        let ranges = segments(&text);
        let items = virtual_items(&text, &ranges, &tables);
        let mut cache = VirtualCache::default();
        cache.prepare(&text, &items, &tables, &tokens, 16.0, 500.0, 1);
        assert_eq!(cache.entries[0].height, None);
        cache.entries[0].height = Some(123.0);
        cache.prepare(&text, &items, &tables, &tokens, 16.0, 500.0, 2);
        assert_eq!(cache.entries[0].height, Some(123.0));

        text = text.replace("first", "other");
        let tables = table_model::tables(&text);
        let ranges = segments(&text);
        let items = virtual_items(&text, &ranges, &tables);
        cache.prepare(&text, &items, &tables, &tokens, 16.0, 500.0, 3);
        assert_eq!(cache.entries[0].height, None);
        cache.entries[0].height = Some(456.0);
        cache.prepare(&text, &items, &tables, &tokens, 16.0, 600.0, 3);
        assert_eq!(cache.entries[0].height, None);
    }

    fn virtual_scroll(ctx: &egui::Context, id: egui::Id) -> Option<VirtualScroll> {
        ctx.data(|data| data.get_temp::<VirtualCache>(virtual_cache_id(id)))
            .and_then(|cache| cache.scroll)
    }

    #[test]
    fn explicit_selection_outranks_virtual_scroll_correction() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(94);
        tab.text = text.clone();
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.0, vec![]);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_some());

        let marker = "TOP_MARKER";
        let start = char_index(&text, text.find(marker).unwrap());
        let range = start..start + marker.chars().count();
        table_grid::request_selection(&ctx, edit_id(tab.id), range.clone(), true);
        let frame = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.04, vec![]);
        assert_eq!(super::selection(&ctx, edit_id(tab.id)), range);
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));
        assert!(virtual_marker(&frame, marker).is_some());
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_none());
    }

    #[test]
    fn virtual_scroll_stops_at_max_frames_cap() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(96);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.0, vec![]);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        let id = edit_id(tab.id);
        ctx.data_mut(|data| {
            let cache = data.get_temp_mut_or_default::<VirtualCache>(virtual_cache_id(id));
            let scroll = cache.scroll.as_mut().expect("scroll active");
            scroll.stable = 0;
            scroll.last_y = Some(-10_000.0);
            scroll.frames = super::MAX_VIRTUAL_SCROLL_FRAMES - 1;
        });
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.04, vec![]);
        assert!(virtual_scroll(&ctx, id).is_none());
    }

    #[test]
    fn document_edit_cancels_virtual_scroll_correction() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(95);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.0, vec![]);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_some());

        tab.text.push_str("\nchanged while the jump settles");
        tab.edited();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.04, vec![]);
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_none());
    }

    #[test]
    fn leaving_the_editor_stops_pinning_the_focused_segment() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let mut tab = crate::tabs::Tab::new(96);
        tab.text = text.clone();
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let range = 0.."TOP_MARKER".chars().count();
        table_grid::request_selection(&ctx, edit_id(tab.id), range.clone(), true);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.0, vec![]);
        assert_eq!(super::selection(&ctx, edit_id(tab.id)), range);
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));

        let mut at = 0.02;
        for _ in 0..12 {
            let events = vec![
                egui::Event::PointerMoved(egui::pos2(500.0, 400.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -2000.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, at, events);
            at += 0.02;
        }
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("another-widget")));
        let frame = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, at, vec![]);
        assert!(
            virtual_marker(&frame, "TOP_MARKER").is_none(),
            "focus elsewhere must stop the stale active segment from being mounted"
        );
    }

    #[test]
    fn held_jump_key_does_not_cancel_virtual_scroll_correction() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(101);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        // The find bar takes Enter before the jump is dispatched to the page.
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &initial,
            0.0,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_some());
        // The find bar's Enter is still held on the frames after the jump.
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.04, vec![]);
        assert!(
            virtual_scroll(&ctx, edit_id(tab.id)).is_some(),
            "a held jump key must not cancel the correction"
        );
    }

    #[test]
    fn new_key_press_cancels_virtual_scroll_correction() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(102);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &initial,
            0.0,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &initial,
            0.04,
            vec![egui::Event::Key {
                key: egui::Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            virtual_scroll(&ctx, edit_id(tab.id)).is_none(),
            "a fresh navigation key takes over from the jump"
        );
    }

    #[test]
    fn key_repeat_does_not_cancel_virtual_scroll_correction() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(103);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &initial,
            0.0,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        // A read-only page keeps the held Enter from editing while we check
        // that its auto-repeat is not treated as a fresh manual takeover.
        let readonly = Page {
            virtualize: true,
            readonly: true,
            ..Page::default()
        };
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &readonly,
            0.04,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(ctx.input(|input| input.keys_down.contains(&egui::Key::Enter)));
        assert!(
            virtual_scroll(&ctx, edit_id(tab.id)).is_some(),
            "a repeat from the held jump key is not a new manual takeover"
        );
    }

    #[test]
    fn ime_input_cancels_the_virtual_scroll_correction() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(97);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.0, vec![]);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_some());
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &initial,
            0.04,
            vec![egui::Event::Ime(egui::ImeEvent::Enabled)],
        );
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_none());
    }

    #[test]
    fn a_missing_editor_pass_invalidates_the_virtual_scroll_correction() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let text = virtualization_text();
        let target_line = text
            .lines()
            .position(|line| line == "FAR_TARGET_HEADING")
            .unwrap();
        let mut tab = crate::tabs::Tab::new(98);
        tab.text = text;
        let initial = Page {
            virtualize: true,
            ..Page::default()
        };
        let jump = Page {
            jump: Some(Jump::Line(target_line)),
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.0, vec![]);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jump, 0.02, vec![]);
        let source = Page {
            source: true,
            virtualize: true,
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &source, 0.04, vec![]);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &initial, 0.06, vec![]);
        assert!(virtual_scroll(&ctx, edit_id(tab.id)).is_none());
    }

    fn for_each_painted_shape(output: &egui::FullOutput, mut visit: impl FnMut(&egui::Shape)) {
        fn walk(shape: &egui::Shape, visit: &mut impl FnMut(&egui::Shape)) {
            visit(shape);
            if let egui::Shape::Vec(shapes) = shape {
                for shape in shapes {
                    walk(shape, visit);
                }
            }
        }
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut visit);
        }
    }

    fn painted_text(output: &egui::FullOutput, text: &str) -> bool {
        let mut found = false;
        for_each_painted_shape(output, |shape| {
            if let egui::Shape::Text(it) = shape {
                found |= it.galley.text() == text;
            }
        });
        found
    }

    fn painted_texture(output: &egui::FullOutput, texture: egui::TextureId) -> bool {
        let mut found = false;
        for_each_painted_shape(output, |shape| {
            if let egui::Shape::Mesh(mesh) = shape {
                found |= mesh.texture_id == texture;
            }
        });
        found
    }

    fn source_is_hidden(output: &egui::FullOutput, source: &str) -> bool {
        let mut found = false;
        let mut hidden = true;
        for_each_painted_shape(output, |shape| {
            let egui::Shape::Text(text) = shape else {
                return;
            };
            let Some(at) = text.galley.text().find(source) else {
                return;
            };
            let end = at + source.len();
            for section in &text.galley.job.sections {
                if section.byte_range.end <= at || end <= section.byte_range.start {
                    continue;
                }
                found = true;
                hidden &= section.format.font_id.size <= 1.0
                    && section.format.color == egui::Color32::TRANSPARENT;
            }
        });
        found && hidden
    }

    fn temp_png(name: &str, width: u32, height: u32) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("sodamd-view-{}-{name}.png", std::process::id()));
        image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([x as u8, y as u8, 128, 255])
        })
        .save(&path)
        .expect("the temp directory is writable");
        path
    }

    #[test]
    fn a_blurred_segment_with_an_image_draws_the_preview() {
        let path = temp_png("blurred-image", 24, 16);
        let name = path.file_name().unwrap().to_string_lossy();
        let image_source = format!("![preview]({name})");
        let text = format!(
            "intro paragraph\n\n{image_source}\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\ntail paragraph\n"
        );
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(110);
        tab.text = text.clone();
        tab.path = Some(path.clone());
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        let texture = images.texture(&path).expect("the test image loads").id();
        let start = text.find(&image_source).unwrap();
        let range = start..start + image_source.chars().count();
        table_grid::request_selection(&ctx, edit_id(tab.id), range, true);

        let focused = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));
        assert!(
            !painted_texture(&focused, texture),
            "the focused image line should reveal its Markdown source"
        );
        assert!(!source_is_hidden(&focused, &image_source));

        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("another-widget")));
        let blurred = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.04, vec![]);
        assert!(!super::has_editor_focus(&ctx, edit_id(tab.id)));
        assert!(
            painted_texture(&blurred, texture),
            "a blurred segment should draw the image preview, not its Markdown source"
        );
        assert!(
            source_is_hidden(&blurred, &image_source),
            "a blurred segment should reserve the image's rows and hide its source"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_blurred_segment_with_a_formula_draws_the_preview() {
        let formula = "$$\\frac{p}{q}$$";
        let text = format!(
            "intro paragraph\n\n{formula}\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\ntail paragraph\n"
        );
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(111);
        tab.text = text.clone();
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        let start = text.find(formula).unwrap();
        let range = start..start + formula.chars().count();
        table_grid::request_selection(&ctx, edit_id(tab.id), range, true);

        let focused = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        assert!(super::has_editor_focus(&ctx, edit_id(tab.id)));
        assert!(
            !painted_text(&focused, "p") && !painted_text(&focused, "q"),
            "the focused formula line should reveal its Markdown source"
        );
        assert!(!source_is_hidden(&focused, formula));

        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("another-widget")));
        let blurred = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.04, vec![]);
        assert!(!super::has_editor_focus(&ctx, edit_id(tab.id)));
        assert!(
            painted_text(&blurred, "p") && painted_text(&blurred, "q"),
            "a blurred segment should paint the formula preview, not its Markdown source"
        );
        assert!(
            source_is_hidden(&blurred, formula),
            "a blurred segment should reserve the formula's row and hide its source"
        );
    }

    #[test]
    fn resolve_rejects_unc_and_network_paths() {
        let base = Path::new("docs");
        for blocked in [
            r"\\attacker\share\a.png",
            "//attacker/share/a.png",
            r"\\?\UNC\attacker\share\a.png",
            "https://example.com/a.png",
            "file://attacker/share/a.png",
            "DATA:image/png;base64,AAAA",
        ] {
            assert_eq!(resolve(Some(base), blocked), None, "should block {blocked}");
            assert_eq!(resolve(None, blocked), None, "should block {blocked}");
        }
    }

    #[test]
    fn unmeasured_blocks_use_a_conservative_skip_margin() {
        let clip = Rect::from_min_size(egui::pos2(0.0, 1000.0), egui::vec2(800.0, 600.0));
        let margin = 300.0;
        let estimate = 20.0;
        assert!(virtual_item_visible(600.0, None, estimate, clip, margin));
        assert!(!virtual_item_visible(500.0, None, estimate, clip, margin));
        assert!(virtual_item_visible(1400.0, None, estimate, clip, margin));
        assert!(virtual_item_visible(
            500.0,
            Some(250.0),
            estimate,
            clip,
            margin
        ));
        assert!(!virtual_item_visible(
            500.0,
            Some(150.0),
            estimate,
            clip,
            margin
        ));
    }

    #[test]
    fn clear_state_removes_tab_entries_from_egui_memory() {
        let ctx = egui::Context::default();
        let id = edit_id(99);
        let seg_id = table_grid::segment_id(id, 0, 0);
        let cell_id = table_grid::cell_id(
            id,
            0,
            table_model::CellLocation {
                table: 0,
                row: 0,
                col: 0,
            },
        );
        TextEditState::default().store(&ctx, id);
        TextEditState::default().store(&ctx, seg_id);
        TextEditState::default().store(&ctx, cell_id);
        let mut grid = table_grid::GridState::default();
        table_grid::track_widget(&mut grid, seg_id);
        table_grid::track_widget(&mut grid, cell_id);
        table_grid::store_state(&ctx, id, grid);
        ctx.data_mut(|data| {
            data.insert_temp(
                id.with("markdown-spans"),
                std::sync::Arc::new(super::CachedSpans {
                    revision: 1,
                    source_mode: false,
                    text: std::sync::Arc::from("x"),
                    spans: std::sync::Arc::new(Vec::new()),
                    links: std::sync::Arc::new(Vec::new()),
                }),
            );
            data.insert_temp(virtual_cache_id(id), super::VirtualCache::default());
            data.insert_temp(egui::Id::new(("typewriter", id)), 3usize);
        });

        super::clear_state(&ctx, id);

        assert!(TextEditState::load(&ctx, id).is_none());
        assert!(TextEditState::load(&ctx, seg_id).is_none());
        assert!(TextEditState::load(&ctx, cell_id).is_none());
        assert!(
            ctx.data(|data| data
                .get_temp::<std::sync::Arc<super::CachedSpans>>(id.with("markdown-spans")))
                .is_none()
        );
        assert!(
            ctx.data(|data| data.get_temp::<super::VirtualCache>(virtual_cache_id(id)))
                .is_none()
        );
        assert!(
            ctx.data(|data| data.get_temp::<usize>(egui::Id::new(("typewriter", id))))
                .is_none()
        );
    }

    #[test]
    fn invalidate_clears_previous_epoch_widget_states() {
        let ctx = egui::Context::default();
        let id = edit_id(100);
        let seg_id = table_grid::segment_id(id, 0, 1);
        TextEditState::default().store(&ctx, seg_id);
        let mut grid = table_grid::GridState::default();
        table_grid::track_widget(&mut grid, seg_id);
        table_grid::store_state(&ctx, id, grid);

        table_grid::invalidate(&ctx, id, None);

        let after = table_grid::load_state(&ctx, id);
        assert_eq!(after.epoch, 1);
        assert!(after.tracked.is_empty());
        assert!(TextEditState::load(&ctx, seg_id).is_none());
    }

    #[test]
    fn link_at_in_matches_link_at_on_cjk_and_front_matter() {
        let text = "---\ntitle: [ignored](https://front.example)\n---\n\n\
                    中文 [链接](https://a.example) 与 [two](https://b.example) end\n";
        let cached = super::markdown::links(text);
        for (byte, _) in text.char_indices() {
            assert_eq!(
                super::markdown::link_at_in(&cached, byte),
                super::markdown::link_at(text, byte),
                "mismatch at byte {byte}"
            );
        }
    }

    #[test]
    fn text_view_keystroke_publishes_updated_cached_spans_revision() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(42);
        tab.text = "hello [site](https://example.com)".to_owned();
        let page = Page::default();
        let raw = egui::RawInput {
            events: vec![egui::Event::Text("!".to_owned())],
            ..Default::default()
        };
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                super::show(
                    ui,
                    &mut tab,
                    &tokens,
                    tokens.typography.body,
                    &page,
                    &mut images,
                );
            });
            super::focus(ctx, &tab);
        });
        let before_rev = tab.revision;
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                super::show(
                    ui,
                    &mut tab,
                    &tokens,
                    tokens.typography.body,
                    &page,
                    &mut images,
                );
            });
        });
        assert!(tab.revision > before_rev);
        let cached = ctx
            .data(|data| {
                data.get_temp::<std::sync::Arc<super::CachedSpans>>(
                    edit_id(tab.id).with("markdown-spans"),
                )
            })
            .expect("cached spans published");
        assert_eq!(cached.revision, tab.revision);
        assert_eq!(&*cached.text, tab.text.as_str());
        assert_eq!(cached.links.len(), 1);
    }

    #[test]
    fn readonly_page_does_not_append_a_table_row_on_tab() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(120);
        tab.text = "| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let editable = Page::default();
        let readonly = Page {
            readonly: true,
            ..Page::default()
        };
        let tab_key = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        // First frame lays the table out as segmented widgets.
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &editable, 0.0, vec![]);
        assert!(super::is_segmented(&ctx, id));
        let d = tab.text.find('d').expect("d cell");
        table_grid::request_selection(&ctx, id, d..d + 1, true);
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &editable,
            0.02,
            vec![],
        );
        assert!(super::has_editor_focus(&ctx, id));

        // Read-only: Tab is ignored and the table keeps its three rows.
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &readonly,
            0.04,
            vec![tab_key.clone()],
        );
        assert_eq!(tab.text, "| a | b |\n| --- | --- |\n| c | d |\n");

        // Editable: the same Tab appends a row from the last cell.
        table_grid::request_selection(&ctx, id, d..d + 1, true);
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &editable,
            0.06,
            vec![],
        );
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &editable,
            0.08,
            vec![tab_key],
        );
        assert_eq!(tab.text, "| a | b |\n| --- | --- |\n| c | d |\n|  |  |\n");
    }

    #[test]
    fn a_find_jump_in_segmented_view_does_not_take_focus() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(121);
        tab.text = "alpha\n\n| a | b |\n| --- | --- |\n| c | d |\n\nalpha needle\n".to_owned();
        let id = edit_id(tab.id);
        let plain = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &plain, 0.0, vec![]);
        assert!(super::is_segmented(&ctx, id));
        let needle = tab.text.rfind("needle").expect("needle");
        let found = super::Found {
            matches: std::iter::once(needle..needle + 6).collect(),
            current: Some(0),
        };
        // With the find bar open the query field keeps the keyboard.
        let searching = Page {
            jump: Some(Jump::Range(needle..needle + 6)),
            found: Some(found),
            ..Page::default()
        };
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &searching,
            0.02,
            vec![],
        );
        assert!(!super::has_editor_focus(&ctx, id));

        // Without the find bar the same jump focuses the target segment.
        let jumping = Page {
            jump: Some(Jump::Range(needle..needle + 6)),
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &jumping, 0.04, vec![]);
        assert!(super::has_editor_focus(&ctx, id));
    }

    #[test]
    fn focus_in_segmented_view_targets_the_first_segment() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(122);
        tab.text = "intro\n\n| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        assert!(super::is_segmented(&ctx, id));
        assert!(!super::has_editor_focus(&ctx, id));

        super::focus(&ctx, &tab);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        assert!(super::has_editor_focus(&ctx, id));
    }

    #[test]
    fn source_mode_takes_the_segmented_caret_and_drops_the_widget_state() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(123);
        tab.text = "| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let rich = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &rich, 0.0, vec![]);
        assert!(super::is_segmented(&ctx, id));
        let epoch = table_grid::load_state(&ctx, id).epoch;
        let d = tab.text.find('d').expect("d cell");
        table_grid::request_selection(&ctx, id, d..d + 1, true);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &rich, 0.02, vec![]);
        assert_eq!(super::selection(&ctx, id), d..d + 1);

        let source = Page {
            source: true,
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &source, 0.04, vec![]);
        let state = table_grid::load_state(&ctx, id);
        assert!(!state.segmented);
        assert!(state.epoch > epoch, "the segmented widgets were retired");
        assert!(state.active_range.is_none());
        assert!(state.tracked.is_empty());
        assert!(state.pending.is_none());
        assert_eq!(super::selection(&ctx, id), d..d + 1);
    }

    #[test]
    fn segmented_jump_to_a_table_line_lands_on_its_first_cell() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        for (line, cell_marker) in [(0usize, 'a'), (2, 'c')] {
            let mut tab = crate::tabs::Tab::new(130 + line as u64);
            tab.text = "| a | b |\n| --- | --- |\n| c | d |\n\nafter\n".to_owned();
            let id = edit_id(tab.id);
            let expected = char_index(&tab.text, tab.text.find(cell_marker).unwrap());
            let page = Page {
                jump: Some(Jump::Line(line)),
                ..Page::default()
            };
            let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
            assert!(super::is_segmented(&ctx, id));
            assert_eq!(super::selection(&ctx, id), expected..expected);
            assert!(super::has_editor_focus(&ctx, id));
        }

        let mut tab = crate::tabs::Tab::new(133);
        tab.text = "| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let end = tab.text.chars().count();
        let last = char_index(&tab.text, tab.text.find('d').unwrap() + 1);
        let page = Page {
            jump: Some(Jump::Range(end..end)),
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        assert_eq!(super::selection(&ctx, edit_id(tab.id)), last..last);
    }

    #[test]
    fn select_all_in_segmented_view_targets_one_widget() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(134);
        tab.text = "intro\n\n| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        assert!(super::is_segmented(&ctx, id));

        // With a focused cell, Select All selects that cell's content.
        let d = tab.text.find('d').unwrap();
        let d_char = char_index(&tab.text, d);
        table_grid::request_selection(&ctx, id, d_char..d_char, true);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        super::select_all(&ctx, &tab);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.04, vec![]);
        assert_eq!(super::selection(&ctx, id), d_char..d_char + 1);
        assert!(super::has_editor_focus(&ctx, id));

        // Without any focus, Select All picks the first editable cell.
        let mut fresh = crate::tabs::Tab::new(135);
        fresh.text = "| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let fresh_id = edit_id(fresh.id);
        let _ = virtual_run(&ctx, &mut fresh, &tokens, &mut images, &page, 0.06, vec![]);
        let a = char_index(&fresh.text, fresh.text.find('a').unwrap());
        super::select_all(&ctx, &fresh);
        let _ = virtual_run(&ctx, &mut fresh, &tokens, &mut images, &page, 0.08, vec![]);
        assert_eq!(super::selection(&ctx, fresh_id), a..a + 1);
        assert!(super::has_editor_focus(&ctx, fresh_id));
    }

    #[test]
    fn focus_in_a_table_first_document_lands_on_a_cell() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(136);
        tab.text = "| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        assert!(!super::has_editor_focus(&ctx, id));
        super::focus(&ctx, &tab);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        let a = char_index(&tab.text, tab.text.find('a').unwrap());
        assert_eq!(super::selection(&ctx, id), a..a);
        assert!(super::has_editor_focus(&ctx, id));
    }

    #[test]
    fn task_box_click_toggles_in_a_segmented_document() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(137);
        tab.text = "intro\n\n| a | b |\n| --- | --- |\n| c | d |\n\n- [ ] task\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let first = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        assert!(super::is_segmented(&ctx, id));
        let marker = virtual_marker(&first, "[ ]").expect("the task box is drawn");
        let pos = marker + egui::vec2(3.0, 6.0);
        let button = |pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &page,
            0.02,
            vec![egui::Event::PointerMoved(pos), button(true)],
        );
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &page,
            0.04,
            vec![button(false)],
        );
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.06, vec![]);
        assert!(tab.text.contains("- [x] task"), "{}", tab.text);
        assert!(tab.text.contains("| a | b |"), "{}", tab.text);
    }

    /// The screen-space center of the first painted text containing `needle`.
    fn painted_text_center(output: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
        let mut found = None;
        for_each_painted_shape(output, |shape| {
            if found.is_none()
                && let egui::Shape::Text(text) = shape
                && text.galley.text().contains(needle)
            {
                found = Some(text.pos + text.galley.rect.center().to_vec2());
            }
        });
        found
    }

    #[test]
    fn table_toolbar_action_keeps_focus_on_the_result_cell() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(139);
        tab.text = "| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        let c = char_index(&tab.text, tab.text.find('c').unwrap());
        table_grid::request_selection(&ctx, id, c..c, true);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        assert!(super::has_editor_focus(&ctx, id));
        let focused = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.04, vec![]);
        let label = crate::strings(crate::Lang::En).item_table_row;
        let pos = painted_text_center(&focused, label).expect("table toolbar row is painted");
        let expected =
            crate::commands::table_edit(&tab.text, c..c, crate::commands::TableEdit::RowBelow)
                .expect("the toolbar action changes the table");
        let button = |pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &page,
            0.06,
            vec![egui::Event::PointerMoved(pos), button(true)],
        );
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &page,
            0.08,
            vec![button(false)],
        );
        for at in [0.10, 0.12] {
            let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, at, vec![]);
        }
        assert_eq!(tab.text, expected.text);
        let row_start = tab.text.rfind("|  |  |").expect("inserted row");
        let content_start = char_index(&tab.text, row_start + 3);
        assert_eq!(super::selection(&ctx, id), content_start..content_start);
        assert!(super::has_editor_focus(&ctx, id));
    }

    #[test]
    fn cell_selection_and_caret_rects_reach_the_page() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(138);
        tab.text = "| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        let d = char_index(&tab.text, tab.text.find('d').unwrap());
        table_grid::request_selection(&ctx, id, d..d + 1, true);
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        assert!(tab.selection_rect.is_some(), "cell selection rect");
        assert!(tab.caret_rect.is_some(), "cell caret rect");
    }

    #[test]
    fn segmented_typing_undoes_and_redoes_through_document_history() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let original = "intro\n\n| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let mut tab = crate::tabs::Tab::new(140);
        tab.text = original.clone();
        let id = edit_id(tab.id);
        let start = Page {
            jump: Some(Jump::Range(0..0)),
            ..Page::default()
        };
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &start, 0.0, vec![]);
        let _ = virtual_run(
            &ctx,
            &mut tab,
            &tokens,
            &mut images,
            &Page::default(),
            0.02,
            vec![egui::Event::Text("x".to_owned())],
        );
        assert!(tab.text.starts_with("xintro"), "{}", tab.text);
        assert_eq!(
            table_grid::document_history_available(&ctx, id),
            (true, false)
        );

        assert!(super::history_step(&ctx, id, &mut tab.text, false));
        assert_eq!(tab.text, original);
        assert_eq!(super::selection(&ctx, id), 0..0);
        assert_eq!(
            table_grid::document_history_available(&ctx, id),
            (false, true)
        );

        assert!(super::history_step(&ctx, id, &mut tab.text, true));
        assert!(tab.text.starts_with("xintro"), "{}", tab.text);
        assert_eq!(super::selection(&ctx, id), 1..1);
        assert_eq!(
            table_grid::document_history_available(&ctx, id),
            (true, false)
        );
    }

    #[test]
    fn rewrite_adjusts_caret_across_the_changed_fence_line() {
        let old_line = 6..13;
        assert_eq!(
            super::adjust_range_for_rewrite(15..15, old_line.clone(), 7, 9),
            17..17
        );
        assert_eq!(
            super::adjust_range_for_rewrite(8..8, old_line.clone(), 7, 9),
            8..8
        );
        assert_eq!(super::adjust_range_for_rewrite(5..5, old_line, 7, 9), 5..5);
    }

    #[test]
    fn snap_segmented_range_handles_table_pipes_and_the_document_end() {
        let text = "| a | b |\n| --- | --- |\n| c | d |\n";
        let tables = table_model::tables(text);
        let a = char_index(text, text.find('a').unwrap());
        assert_eq!(super::snap_segmented_range(text, &tables, 0..0), Some(a..a));
        let end = text.chars().count();
        let d_end = char_index(text, text.find('d').unwrap() + 1);
        assert_eq!(
            super::snap_segmented_range(text, &tables, end..end),
            Some(d_end..d_end)
        );
    }

    #[test]
    fn char_at_byte_walks_sorted_matches_once() {
        let text = "中文abc文";
        let mut cursor = (0, 0);
        assert_eq!(super::char_at_byte(text, 0, &mut cursor), 0);
        assert_eq!(super::char_at_byte(text, 3, &mut cursor), 1);
        assert_eq!(super::char_at_byte(text, 6, &mut cursor), 2);
        assert_eq!(super::char_at_byte(text, 9, &mut cursor), 5);
        // An out-of-order jump still resolves correctly.
        assert_eq!(super::char_at_byte(text, 3, &mut cursor), 1);
    }

    #[test]
    fn document_scan_and_render_caches_reuse_until_revision_changes() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(150);
        tab.text = "intro\n\n![alt](missing.png)\n\n$x^2$\n\nend\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        let scan = ctx
            .data(|data| {
                data.get_temp::<std::sync::Arc<super::DocumentScan>>(id.with("document-scan"))
            })
            .expect("scan cached");
        let image = ctx
            .data(|data| data.get_temp::<std::sync::Arc<super::ImageCache>>(id.with("image-cache")))
            .expect("image cache");
        let formula = ctx
            .data(|data| {
                data.get_temp::<std::sync::Arc<super::FormulaCache>>(id.with("formula-cache"))
            })
            .expect("formula cache");
        assert_eq!(scan.revision, tab.revision);
        assert_eq!(image.images.len(), 1);
        assert_eq!(formula.formulas.len(), 1);

        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        let scan2 = ctx
            .data(|data| {
                data.get_temp::<std::sync::Arc<super::DocumentScan>>(id.with("document-scan"))
            })
            .expect("scan cached");
        let image2 = ctx
            .data(|data| data.get_temp::<std::sync::Arc<super::ImageCache>>(id.with("image-cache")))
            .expect("image cache");
        let formula2 = ctx
            .data(|data| {
                data.get_temp::<std::sync::Arc<super::FormulaCache>>(id.with("formula-cache"))
            })
            .expect("formula cache");
        assert!(std::sync::Arc::ptr_eq(&scan, &scan2));
        assert!(std::sync::Arc::ptr_eq(&image, &image2));
        assert!(std::sync::Arc::ptr_eq(&formula, &formula2));

        tab.text.push_str("more\n");
        tab.edited();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.04, vec![]);
        let scan3 = ctx
            .data(|data| {
                data.get_temp::<std::sync::Arc<super::DocumentScan>>(id.with("document-scan"))
            })
            .expect("scan cached");
        assert_eq!(scan3.revision, tab.revision);
        assert!(!std::sync::Arc::ptr_eq(&scan, &scan3));
    }

    #[test]
    fn segment_render_cache_tracks_the_tab_revision() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let tokens = Tokens::light();
        let mut images = Images::default();
        let mut tab = crate::tabs::Tab::new(151);
        tab.text = "intro $x$\n\n| a | b |\n| --- | --- |\n| c | d |\n".to_owned();
        let id = edit_id(tab.id);
        let page = Page::default();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.0, vec![]);
        let caches = ctx
            .data(|data| {
                data.get_temp::<super::SegmentRenderCaches>(id.with("segment-render-caches"))
            })
            .expect("segment caches");
        assert_eq!(caches.revision, tab.revision);
        assert!(!caches.formulas.is_empty());
        tab.text.push_str("\nmore\n");
        tab.edited();
        let _ = virtual_run(&ctx, &mut tab, &tokens, &mut images, &page, 0.02, vec![]);
        let caches = ctx
            .data(|data| {
                data.get_temp::<super::SegmentRenderCaches>(id.with("segment-render-caches"))
            })
            .expect("segment caches");
        assert_eq!(caches.revision, tab.revision);
        assert!(!caches.formulas.is_empty());
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn bench_link_hover_lookup() {
        let block = "Paragraph with ordinary words and **emphasis** across the document.\n\n";
        let label = "a_forty_character_example_link_label_123";
        let target = "https://example.com/some/path";
        let mut text = String::new();
        for _ in 0..2000 {
            text.push_str(block);
        }
        let link_byte = text.len() + 1;
        text.push_str(&format!("[{label}]({target})\n\n"));
        for _ in 0..2000 {
            text.push_str(block);
        }
        let hit = char_index(&text, link_byte + 10);
        let cached_links = super::markdown::links(&text);
        let simulate = || {
            let (link, range) =
                super::hovered_link_span(&text, &cached_links, None, hit).expect("link under hit");
            (range.start, range.end, link.target)
        };
        let _ = std::hint::black_box(simulate());
        let mut samples_us = Vec::with_capacity(7);
        for _ in 0..7 {
            let start = std::time::Instant::now();
            let _ = std::hint::black_box(simulate());
            samples_us.push(start.elapsed().as_micros());
        }
        samples_us.sort_unstable();
        println!(
            "link_hover_lookup (bytes={}, label_chars={}): median={} us [min={}, max={}]",
            text.len(),
            label.len(),
            samples_us[3],
            samples_us[0],
            samples_us[6]
        );
    }
}
