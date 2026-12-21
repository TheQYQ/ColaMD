//! In-place GFM table cells.
//!
//! Cells edit decoded content (`<br>` appears as a line break and `\|` as a
//! pipe). Widget events produce replacements of the original content byte
//! ranges, so padding, delimiters and every byte outside a cell stay intact.

use std::ops::Range;

use colamd_theme::Tokens;
use eframe::egui::TextBuffer;
use eframe::egui::text::CCursor;
use eframe::egui::text_selection::CCursorRange;
use eframe::egui::widgets::text_edit::TextEditState;
use eframe::egui::{
    self, Align, Color32, FontFamily, FontId, Id, Key, Margin, Modifiers, Rect, Sense, Stroke,
    TextEdit, Ui, Vec2,
};

use crate::commands::table_model::{
    CellLocation, TableBlock, TableCell, TableRow, escape_cell_input, tables,
};
use crate::style;

use super::markdown;
use super::view::char_index;

const CELL_PAD_X: f32 = 8.0;
const CELL_PAD_Y: f32 = 5.0;

/// A selection in whole-document character offsets.
#[derive(Clone, Debug)]
pub struct PendingSelection {
    pub range: Range<usize>,
    pub focus: bool,
}

/// Per-tab table state stored in egui memory.
#[derive(Clone, Default)]
pub struct GridState {
    pub(super) epoch: u64,
    pub segmented: bool,
    pub selection: Option<Range<usize>>,
    pub pending: Option<PendingSelection>,
    pub active_cell: Option<CellLocation>,
    pub active_segment: Option<usize>,
    /// Document char range of the focused widget's content; only widgets drawn
    /// this frame may hold focus, so requests route through this range.
    pub active_range: Option<Range<usize>>,
    /// What the active widget's own undo history was last drawn against.
    pub(super) history: Option<HistoryAnchor>,
}

/// The widget text and document span an undo history belongs to.
///
/// Segmented widgets are rebuilt from the one document every frame, so a
/// history state may only be applied while the widget still names the same
/// text at the same span.
#[derive(Clone, Debug)]
pub(super) struct HistoryAnchor {
    pub widget: Id,
    pub range: Range<usize>,
    pub text: String,
}

/// One cell's new source content and its original document byte range.
#[derive(Clone, Debug)]
pub struct CellEdit {
    pub range: Range<usize>,
    pub encoded: String,
}

#[derive(Default)]
pub struct TableOutput {
    pub edits: Vec<CellEdit>,
    pub handled: bool,
    pub scroll: Option<Rect>,
}

fn state_id(id: Id) -> Id {
    id.with("table-grid-state")
}

pub fn load_state(ctx: &egui::Context, id: Id) -> GridState {
    ctx.data(|data| data.get_temp::<GridState>(state_id(id)))
        .unwrap_or_default()
}

pub fn store_state(ctx: &egui::Context, id: Id, state: GridState) {
    ctx.data_mut(|data| data.insert_temp(state_id(id), state));
}

pub fn request_selection(ctx: &egui::Context, id: Id, range: Range<usize>, focus: bool) {
    let mut state = load_state(ctx, id);
    state.selection = Some(range.clone());
    state.pending = Some(PendingSelection { range, focus });
    store_state(ctx, id, state);
}

/// Invalidates widget ids after a command changed the table's shape or source.
pub fn invalidate(ctx: &egui::Context, id: Id, selection: Option<Range<usize>>) {
    let mut state = load_state(ctx, id);
    state.epoch = state.epoch.wrapping_add(1);
    state.active_cell = None;
    state.active_segment = None;
    state.active_range = None;
    state.history = None;
    if let Some(range) = selection {
        state.selection = Some(range.clone());
        state.pending = Some(PendingSelection { range, focus: true });
    }
    store_state(ctx, id, state);
}

pub fn reset(ctx: &egui::Context, id: Id) {
    let epoch = load_state(ctx, id).epoch.wrapping_add(1);
    store_state(
        ctx,
        id,
        GridState {
            epoch,
            ..GridState::default()
        },
    );
    TextEditState::default().store(ctx, id);
}

pub fn cell_id(id: Id, epoch: u64, location: CellLocation) -> Id {
    id.with((
        "table-cell",
        epoch,
        location.table,
        location.row,
        location.col,
    ))
}

pub fn segment_id(id: Id, epoch: u64, index: usize) -> Id {
    id.with(("document-segment", epoch, index))
}

pub fn focus_editor(ctx: &egui::Context, id: Id) {
    let state = load_state(ctx, id);
    if !state.segmented {
        ctx.memory_mut(|memory| memory.request_focus(id));
        return;
    }
    // Only a widget drawn in this frame can take focus. The whole-text widget
    // is hidden in segmented mode, so a direct request would leave the
    // accessibility tree with a focused id it cannot resolve.
    if let Some(range) = state.selection {
        request_selection(ctx, id, range, true);
    }
}

/// Moves to the next/previous editable cell. The last cell appends a row and
/// a missing cell in a ragged row is padded before navigation.
pub fn consume_tab(ctx: &egui::Context, id: Id, text: &mut String) -> Option<(bool, bool)> {
    let state = load_state(ctx, id);
    let active = state.active_cell?;
    if !ctx.memory(|memory| memory.has_focus(cell_id(id, state.epoch, active)))
        || ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Ime(egui::ImeEvent::Preedit(text)) if !text.is_empty()
                )
            })
        })
    {
        return None;
    }
    let backward = ctx.input_mut(|input| input.consume_key(Modifiers::SHIFT, Key::Tab));
    let forward = !backward && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Tab));
    if !(backward || forward) {
        return None;
    }
    navigate(ctx, id, text, backward).map(|changed| (changed, true))
}

pub fn navigate(ctx: &egui::Context, id: Id, text: &mut String, backward: bool) -> Option<bool> {
    let mut state = load_state(ctx, id);
    let active = state.active_cell?;
    if !ctx.memory(|memory| memory.has_focus(cell_id(id, state.epoch, active))) {
        return None;
    }
    let block = tables(text).get(active.table).cloned()?;
    let rows = editable_rows(&block);
    let position = rows
        .iter()
        .position(|(row, col)| *row == active.row && *col == active.col)?;

    let mut changed = false;
    let target = if backward {
        position.checked_sub(1).map(|at| rows[at])
    } else if position + 1 < rows.len() {
        Some(rows[position + 1])
    } else {
        let last = block.body.last().map_or(1, |row| {
            block
                .body
                .iter()
                .position(|candidate| candidate == row)
                .map_or(1, |index| index + 2)
        });
        append_row(text, active.table, block.column_count());
        changed = true;
        Some((last + 1, 0))
    };
    let Some((row, col)) = target else {
        return Some(false);
    };
    changed |= ensure_cell(text, active.table, row, col);

    let target = CellLocation { row, col, ..active };
    if let Some(range) = cell_char_range(text, target) {
        state.selection = Some(range.clone());
        state.pending = Some(PendingSelection { range, focus: true });
    }
    state.active_cell = Some(target);
    state.active_segment = None;
    store_state(ctx, id, state);
    Some(changed)
}

fn ensure_cell(text: &mut String, table: usize, row: usize, col: usize) -> bool {
    let Some(block) = tables(text).get(table).cloned() else {
        return false;
    };
    let Some(line) = block.row(row) else {
        return false;
    };
    if col < line.cells.len() {
        return false;
    }
    let trailing_outer = line
        .cells
        .last()
        .is_some_and(|cell| cell.range.end < line.range.end);
    let missing = col + 1 - line.cells.len();
    let addition = if trailing_outer {
        "  |".repeat(missing)
    } else {
        " |  ".repeat(missing)
    };
    text.insert_str(line.range.end, &addition);
    true
}

fn append_row(text: &mut String, table: usize, columns: usize) {
    let Some(block) = tables(text).get(table).cloned() else {
        return;
    };
    let last = block.body.last().unwrap_or(&block.delimiter);
    let eol = if text[last.range.end..].starts_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let row = format!("|{}", "  |".repeat(columns.max(1)));
    text.insert_str(last.range.end, &format!("{eol}{row}"));
}

fn editable_rows(block: &TableBlock) -> Vec<(usize, usize)> {
    let mut rows: Vec<_> = (0..block.header.cells.len()).map(|col| (0, col)).collect();
    rows.extend(
        block
            .body
            .iter()
            .enumerate()
            .flat_map(|(index, row)| (0..row.cells.len()).map(move |col| (index + 2, col))),
    );
    rows
}

fn cell_char_range(text: &str, location: CellLocation) -> Option<Range<usize>> {
    let block = tables(text).get(location.table)?.clone();
    let cell = block.row(location.row)?.cells.get(location.col)?;
    Some(char_index(text, cell.content.start)..char_index(text, cell.content.end))
}

/// Draws the header and body of one table, skipping its delimiter source row.
// Every argument is part of one row's drawing context; bundling them into a
// struct would only rename the same fields at both call sites.
#[allow(clippy::too_many_arguments)]
pub fn show_table(
    ui: &mut Ui,
    id: Id,
    source: &str,
    table_index: usize,
    block: &TableBlock,
    tokens: &Tokens,
    font_size: f32,
    width: f32,
    state: &mut GridState,
    pending: Option<&PendingSelection>,
    readonly: bool,
) -> TableOutput {
    let mut output = TableOutput::default();
    let columns = block.column_count().max(1);
    let column_width = width / columns as f32;
    ui.add_space(tokens.control.space_xs);

    for (row_index, row) in table_rows(block) {
        let header = row_index == 0;
        let mut rects = Vec::with_capacity(columns);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for col in 0..columns {
                let location = CellLocation {
                    table: table_index,
                    row: row_index,
                    col,
                };
                let Some(cell) = row.cells.get(col) else {
                    rects.push(placeholder(ui, tokens, column_width, font_size, header));
                    continue;
                };
                let (rect, handled, scroll) = show_cell(
                    ui,
                    id,
                    source,
                    location,
                    cell,
                    block.alignments.get(col).copied().flatten(),
                    header,
                    tokens,
                    font_size,
                    column_width,
                    state,
                    pending,
                    &mut output.edits,
                    readonly,
                );
                output.handled |= handled;
                if let Some(rect) = scroll {
                    output.scroll = Some(rect);
                }
                rects.push(rect);
            }
        });

        let top = rects
            .iter()
            .map(|rect| rect.top())
            .fold(f32::INFINITY, f32::min);
        let bottom = rects.iter().map(|rect| rect.bottom()).fold(0.0, f32::max);
        let left = rects.first().map_or(0.0, |rect| rect.left());
        let right = rects.last().map_or(width, |rect| rect.right());
        let border = Stroke::new(
            tokens.control.border_width,
            style::color(tokens.colors.border),
        );
        let painter = ui.painter();
        for rect in &rects {
            painter.vline(rect.left(), top..=bottom, border);
        }
        painter.vline(right, top..=bottom, border);
        painter.hline(left..=right, bottom, border);
        if header {
            painter.hline(left..=right, top, border);
        }
    }
    ui.add_space(tokens.control.space_sm);
    output
}

#[allow(clippy::too_many_arguments)]
fn show_cell(
    ui: &mut Ui,
    id: Id,
    source: &str,
    location: CellLocation,
    cell: &TableCell,
    align: Option<crate::commands::ColumnAlign>,
    header: bool,
    tokens: &Tokens,
    font_size: f32,
    column_width: f32,
    state: &mut GridState,
    pending: Option<&PendingSelection>,
    edits: &mut Vec<CellEdit>,
    readonly: bool,
) -> (Rect, bool, Option<Rect>) {
    let widget_id = cell_id(id, state.epoch, location);
    let encoded = &source[cell.content.clone()];
    let (mut raw, map) = decode(encoded);
    let base_char = char_index(source, cell.content.start);
    let pending = pending.cloned();
    let mut handled = false;
    let mut scroll = None;

    if let Some(pending) = pending.filter(|pending| {
        let start = char_index(source, cell.range.start);
        let end = char_index(source, cell.range.end);
        start <= pending.range.start && pending.range.end <= end
    }) {
        let start = map.local_for_source(pending.range.start.saturating_sub(base_char));
        let end = map.local_for_source(pending.range.end.saturating_sub(base_char));
        store_cursor(ui.ctx(), widget_id, start..end);
        if pending.focus {
            ui.memory_mut(|memory| memory.request_focus(widget_id));
            state.active_cell = Some(location);
            state.active_segment = None;
        }
        state.selection = Some(pending.range.clone());
        handled = true;
    }

    let inner_width = (column_width - 2.0 * CELL_PAD_X).max(24.0);
    let font = if header {
        FontId::new(font_size, FontFamily::Name(crate::fonts::BOLD.into()))
    } else {
        FontId::new(font_size, FontFamily::Proportional)
    };
    let alignment = match align {
        Some(crate::commands::ColumnAlign::Center) => Align::Center,
        Some(crate::commands::ColumnAlign::Right) => Align::RIGHT,
        _ => Align::LEFT,
    };
    let fill = if header {
        style::color(tokens.colors.code_bg)
    } else {
        Color32::TRANSPARENT
    };
    let frame = egui::Frame::none()
        .fill(fill)
        .inner_margin(Margin::symmetric(CELL_PAD_X, CELL_PAD_Y));
    let shown = frame.show(ui, |ui| {
        ui.set_width(inner_width);
        // Read-only cells keep their selection and copying but drop edits.
        let mut readonly_text = raw.as_str();
        let text: &mut dyn TextBuffer = if readonly {
            &mut readonly_text
        } else {
            &mut raw
        };
        let response = TextEdit::multiline(text)
            .id(widget_id)
            .font(font)
            .text_color(style::color(tokens.colors.text))
            .desired_width(inner_width)
            .desired_rows(1)
            .frame(false)
            .margin(Margin::ZERO)
            .lock_focus(true)
            .horizontal_align(alignment)
            .show(ui);
        if response.response.clicked()
            && ui.input(|input| input.modifiers.command)
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
            && response
                .galley
                .rect
                .translate(response.galley_pos.to_vec2())
                .contains(pointer)
        {
            let local = response
                .galley
                .cursor_from_pos(pointer - response.galley_pos)
                .ccursor
                .index;
            if let Some(link) = cell_link(source, &map, base_char, local) {
                ui.ctx().open_url(egui::OpenUrl::same_tab(link.target));
            }
        }
        let edited_text =
            (!readonly && response.response.changed()).then(|| escape_cell_input(&raw));
        if let Some(edited) = &edited_text {
            edits.push(CellEdit {
                range: cell.content.clone(),
                encoded: edited.clone(),
            });
        }
        if response.response.has_focus() {
            state.active_cell = Some(location);
            state.active_segment = None;
            let next_text = match &edited_text {
                Some(edited) => decode(edited).0,
                None => raw.clone(),
            };
            let source_text = match &edited_text {
                Some(edited) => edited.as_str(),
                None => encoded,
            };
            let (range, anchor) = cell_anchor(widget_id, base_char, source_text, &next_text);
            state.active_range = Some(range);
            state.history = Some(anchor);
            if let Some(range) = response
                .cursor_range
                .map(|cursor| cursor.as_sorted_char_range())
            {
                let start = base_char + map.source_for_local(range.start);
                let end = base_char + map.source_for_local(range.end);
                state.selection = Some(start.min(end)..start.max(end));
            }
        }
        if handled {
            scroll = Some(response.response.rect);
        }
        response.response.rect
    });
    (shown.inner, handled, scroll)
}

/// The openable link under a click at `local`, a character boundary in the
/// cell's decoded text (egui's cursor space).
///
/// `\|` and `<br>` collapse into one displayed character each, so the decoded
/// boundary goes back through the cell map before the whole document is
/// queried. `local` may sit just past the label when the press landed on the
/// right half of its final glyph, so the boundary before it is tried too.
fn cell_link(
    source: &str,
    map: &CellMap,
    base_char: usize,
    local: usize,
) -> Option<markdown::Link> {
    let at = |local: usize| markdown::link_at_char(source, base_char + map.source_for_local(local));
    at(local)
        .or_else(|| local.checked_sub(1).and_then(at))
        .filter(|link| markdown::openable(&link.target))
}

/// Binds the cell widget's undo history to the source characters it was drawn
/// from and the decoded text shown in it. The range is measured in the
/// escaped source form, so edits that add or remove escapes (`\|`, `<br>`)
/// still match the next frame's [cell_history] range only when the cell's
/// source span really is the one the history belongs to.
fn cell_anchor(
    widget: Id,
    base_char: usize,
    encoded: &str,
    raw: &str,
) -> (Range<usize>, HistoryAnchor) {
    let range = base_char..base_char + encoded.chars().count();
    (
        range.clone(),
        HistoryAnchor {
            widget,
            range,
            text: raw.to_owned(),
        },
    )
}

/// The active cell's widget id, decoded text, and whole-document char range.
pub(super) fn cell_history(
    id: Id,
    epoch: u64,
    text: &str,
    location: CellLocation,
) -> Option<(Id, String, Range<usize>)> {
    let blocks = tables(text);
    let block = blocks.get(location.table)?;
    let cell = block.row(location.row)?.cells.get(location.col)?;
    let encoded = text.get(cell.content.clone())?;
    let (raw, _) = decode(encoded);
    let start = char_index(text, cell.content.start);
    let end = char_index(text, cell.content.end);
    Some((cell_id(id, epoch, location), raw, start..end))
}

/// Writes a cell's decoded text back to the document and maps the undoer's
/// local char range to selected source characters.
pub(super) fn restore_cell(
    id: Id,
    epoch: u64,
    text: &mut String,
    location: CellLocation,
    raw: &str,
    local: Range<usize>,
) -> Option<(Id, Range<usize>, HistoryAnchor)> {
    let blocks = tables(text);
    let block = blocks.get(location.table)?;
    let content = block
        .row(location.row)?
        .cells
        .get(location.col)?
        .content
        .clone();
    let base_char = char_index(text, content.start);
    let encoded = escape_cell_input(raw);
    let (next_text, map) = decode(&encoded);
    let start = map.source_for_local(local.start);
    let end = map.source_for_local(local.end);
    text.get(content.clone())?;
    text.replace_range(content, &encoded);
    let widget = cell_id(id, epoch, location);
    let end_char = base_char + encoded.chars().count();
    let selection = base_char + start.min(end)..base_char + start.max(end);
    Some((
        widget,
        selection,
        HistoryAnchor {
            widget,
            range: base_char..end_char,
            text: next_text,
        },
    ))
}

fn placeholder(ui: &mut Ui, tokens: &Tokens, width: f32, font_size: f32, header: bool) -> Rect {
    let height = font_size * tokens.typography.line_height_body + 2.0 * CELL_PAD_Y;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    if header {
        ui.painter()
            .rect_filled(rect, 0.0, style::color(tokens.colors.code_bg));
    }
    if response.hovered() {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            0.0,
            Stroke::new(
                tokens.control.border_width,
                style::color(tokens.colors.accent),
            ),
        );
    }
    rect
}

pub fn store_cursor(ctx: &egui::Context, id: Id, range: Range<usize>) {
    let mut edit = TextEditState::load(ctx, id).unwrap_or_default();
    let range = if range.is_empty() {
        CCursorRange::one(CCursor::new(range.start))
    } else {
        CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end))
    };
    edit.cursor.set_char_range(Some(range));
    edit.store(ctx, id);
}

fn table_rows(block: &TableBlock) -> impl Iterator<Item = (usize, &TableRow)> {
    std::iter::once((0, &block.header)).chain(
        block
            .body
            .iter()
            .enumerate()
            .map(|(index, row)| (index + 2, row)),
    )
}

/// Decoded text plus source-character boundaries for cursor conversion.
fn decode(encoded: &str) -> (String, CellMap) {
    let mut raw = String::with_capacity(encoded.len());
    let mut source_to_local = vec![0];
    let mut local_to_source = vec![0];
    let mut local = 0usize;
    let bytes = encoded.as_bytes();
    let mut index = 0;
    while index < encoded.len() {
        let (source_len, text) = if bytes[index] == b'\\' && bytes.get(index + 1) == Some(&b'|') {
            (2, "|")
        } else if encoded[index..].starts_with("<br>") {
            (4, "\n")
        } else {
            let ch = encoded[index..].chars().next().expect("char boundary");
            (
                ch.len_utf8(),
                encoded.get(index..index + ch.len_utf8()).unwrap_or(""),
            )
        };
        raw.push_str(text);
        let source_chars = encoded[..index + source_len].chars().count();
        while source_to_local.len() <= source_chars {
            source_to_local.push(local + 1);
        }
        local += 1;
        local_to_source.push(source_chars);
        index += source_len;
    }
    (
        raw,
        CellMap {
            source_to_local,
            local_to_source,
        },
    )
}

struct CellMap {
    source_to_local: Vec<usize>,
    local_to_source: Vec<usize>,
}

impl CellMap {
    fn local_for_source(&self, source: usize) -> usize {
        self.source_to_local
            .get(source)
            .copied()
            .or_else(|| {
                source
                    .checked_sub(1)
                    .and_then(|at| self.source_to_local.get(at).copied())
            })
            .unwrap_or(self.local_to_source.len().saturating_sub(1))
    }

    fn source_for_local(&self, local: usize) -> usize {
        self.local_to_source
            .get(local)
            .copied()
            .unwrap_or_else(|| self.local_to_source.last().copied().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::{cell_link, decode};
    use crate::commands::table_model::tables;
    use crate::editor::view::char_index;

    /// The openable target when the first character of `at` is clicked in the
    /// decoded text of the cell at `row`.
    fn cell_target(source: &str, row: usize, at: &str) -> Option<String> {
        let blocks = tables(source);
        let cell = blocks.first()?.row(row)?.cells.first()?;
        let encoded = &source[cell.content.clone()];
        let (raw, map) = decode(encoded);
        let byte = raw.find(at).expect("clicked text is shown in the cell");
        let local = char_index(&raw, byte);
        let base_char = char_index(source, cell.content.start);
        cell_link(source, &map, base_char, local).map(|link| link.target)
    }

    #[test]
    fn decoded_cell_maps_cjk_escaped_pipes_and_breaks() {
        let encoded = "中 \\| 文<br>下";
        let (raw, map) = decode(encoded);
        assert_eq!(raw, "中 | 文\n下");
        assert_eq!(map.source_for_local(0), 0);
        assert_eq!(
            map.source_for_local(raw.chars().count()),
            encoded.chars().count()
        );
        assert_eq!(map.local_for_source(map.source_for_local(2)), 2);
        assert_eq!(map.local_for_source(99), raw.chars().count());
    }

    #[test]
    fn empty_cell_has_one_boundary() {
        let (raw, map) = decode("");
        assert!(raw.is_empty());
        assert_eq!(map.source_for_local(0), 0);
        assert_eq!(map.local_for_source(0), 0);
    }

    #[test]
    fn cell_history_round_trips_escaped_content() {
        use super::{cell_history, restore_cell};
        use crate::commands::table_model::{CellLocation, tables};
        use eframe::egui::Id;

        let id = Id::new("cell-history");
        let location = CellLocation {
            table: 0,
            row: 2,
            col: 0,
        };
        let mut text = "| H |\n| - |\n| a \\| b<br>c | z |\n".to_owned();
        let before = text.clone();
        let (widget, raw, range) = cell_history(id, 3, &text, location).unwrap();
        assert_eq!(raw, "a | b\nc");
        let (restored_widget, selection, anchor) =
            restore_cell(id, 3, &mut text, location, "x|y\nz", 1..1).unwrap();
        assert_eq!(restored_widget, widget);
        assert_eq!(text, before.replacen("a \\| b<br>c", "x\\|y<br>z", 1));
        assert_eq!(selection, range.start + 1..range.start + 1);
        assert_eq!(anchor.text, "x|y\nz");
        assert_eq!(anchor.widget, widget);
        let (_, after_raw, after_range) = cell_history(id, 3, &text, location).unwrap();
        assert_eq!(after_raw, "x|y\nz");
        assert_eq!(
            after_range,
            range.start..range.start + "x\\|y<br>z".chars().count()
        );
        // The live frame binds the widget to the escaped source width, not
        // the shorter decoded text, or history would vanish after an edit
        // that introduced `\|` or `<br>`.
        let (anchor_range, live) = super::cell_anchor(widget, range.start, "x\\|y<br>z", "x|y\nz");
        assert_eq!(anchor_range, after_range);
        assert_eq!(live.range, after_range);
        assert_eq!(live.text, after_raw);
        // Columns after the edited cell stay untouched.
        assert!(text.ends_with("| z |\n"));
        assert_eq!(tables(&text).len(), 1);
    }

    #[test]
    fn cell_links_map_decoded_text_through_escaped_pipes_and_breaks() {
        let source = "前言\n\n| 标题 |\n| - |\n| [a\\|b<br>c](https://example.com/a\\|b \"T\") |\n";
        let blocks = tables(source);
        let cell = &blocks[0].body[0].cells[0];
        let encoded = &source[cell.content.clone()];
        let (raw, map) = decode(encoded);
        assert_eq!(raw, "[a|b\nc](https://example.com/a|b \"T\")");
        let base_char = char_index(source, cell.content.start);
        let local = |at: &str| char_index(&raw, raw.find(at).expect("shown in the cell"));
        let target = |local: usize| cell_link(source, &map, base_char, local);

        // Every displayed label character, including the decoded pipe and
        // line break, maps back into the source label.
        let label = target(local("a|b")).expect("label start");
        assert_eq!(label.target, "https://example.com/a|b");
        assert_eq!(&source[label.text.clone()], "a\\|b<br>c");
        assert_eq!(&source[label.source.clone()], encoded);
        for at in ["|b", "b\nc", "\nc", "c](https"] {
            assert_eq!(
                target(local(at)).as_ref().map(|link| link.target.as_str()),
                Some("https://example.com/a|b"),
                "clicking at {at:?}"
            );
        }
        // The right half of `c` lands on the boundary of `]`, as does the
        // cursor when the press is just before it.
        assert_eq!(
            target(local("](https")).map(|link| link.target),
            Some("https://example.com/a|b".to_owned())
        );
        // Brackets, the destination (escaped pipe included) and the trailing
        // end boundary are not the clickable label.
        for at in ["[a|b", "(https", "|b \"T\"", "\"T\")"] {
            assert!(target(local(at)).is_none(), "clicking at {at:?}");
        }
        assert!(target(raw.chars().count()).is_none());
    }

    #[test]
    fn cell_links_resolve_references_and_only_open_web_targets() {
        let cells: &[(&str, &str, Option<&str>)] = &[
            (
                "[web](https://example.com)",
                "web",
                Some("https://example.com"),
            ),
            (
                "[upper](HTTPS://example.com/Up)",
                "upper",
                Some("HTTPS://example.com/Up"),
            ),
            (
                "[mail](mailto:dev@example.com)",
                "mail",
                Some("mailto:dev@example.com"),
            ),
            ("[js](javascript:alert(1))", "js", None),
            ("[rel](../guide.md)", "rel", None),
            ("[hash](#section)", "hash", None),
            ("[file](file:///C:/secret.txt)", "file", None),
            ("[ftp][other]", "ftp", None),
            ("[ref][guide]", "ref", Some("https://ref.example/guide")),
            ("[ref][guide]", "guide", None),
            ("[short]", "short", Some("https://short.example/s")),
            (
                "<https://autolink.example/x>",
                "https://autolink",
                Some("https://autolink.example/x"),
            ),
            ("<https://autolink.example/x>", "<https", None),
            (
                "<dev@example.com>",
                "dev@example",
                Some("mailto:dev@example.com"),
            ),
            (
                "https://literal.example/a_(b)",
                "literal",
                Some("https://literal.example/a_(b)"),
            ),
            ("www.example.com", "example", Some("http://www.example.com")),
            ("![alt](https://img.example/x.png)", "alt", None),
            ("`[code](https://code.example)`", "code", None),
            ("$[math](https://math.example)$", "math", None),
        ];
        let mut source = String::from("| 标题 |\n| - |\n");
        for (cell, _, _) in cells {
            source.push_str(&format!("| {cell} |\n"));
        }
        source.push_str(
            "\n[guide]: https://ref.example/guide\n[short]: https://short.example/s\n[other]: ftp://files.example/x\n",
        );
        for (index, (cell, at, expected)) in cells.iter().enumerate() {
            assert_eq!(
                cell_target(&source, index + 2, at).as_deref(),
                *expected,
                "cell {cell:?} clicked at {at:?}"
            );
        }
    }
}
