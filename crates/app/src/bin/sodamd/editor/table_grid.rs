//! In-place GFM table cells.
//!
//! Cells edit decoded content (`<br>` appears as a line break and `\|` as a
//! pipe). Widget events produce replacements of the original content byte
//! ranges, so padding, delimiters and every byte outside a cell stay intact.

use std::ops::Range;

use eframe::egui::TextBuffer;
use eframe::egui::text::{CCursor, LayoutJob, LayoutSection};
use eframe::egui::text_selection::CCursorRange;
use eframe::egui::widgets::text_edit::TextEditState;
use eframe::egui::{
    self, Align, Color32, FontFamily, FontId, Id, Key, Margin, Modifiers, Rect, Sense, Stroke,
    TextEdit, Ui, Vec2,
};
use sodamd_theme::Tokens;

use crate::commands::table_model::{
    CellLocation, TableBlock, TableCell, TableRow, escape_cell_input, tables,
};
use crate::style;

use super::view::{Found, char_index, edit_cursor_rects, paint_matches};
use super::{layout, markdown, math};

const CELL_PAD_X: f32 = 10.0;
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
    /// Segment and cell widget ids rendered in the current epoch, purged when
    /// the epoch advances or the tab closes so old `TextEditState`s do not leak.
    pub(super) tracked: Vec<Id>,
    /// Document-level undo stack for segmented views. Each step is a byte-range
    /// delta with the document-char selections before and after it.
    pub(super) undo: Vec<DocumentEdit>,
    pub(super) redo: Vec<DocumentEdit>,
}

/// Selects per-tab document history, matching egui's per-widget bound.
const MAX_DOCUMENT_HISTORY: usize = 100;

/// One document-level edit: `removed` at byte range `start..end` was replaced
/// by `inserted`, with the document-char selection on either side.
#[derive(Clone, Debug)]
pub(super) struct DocumentEdit {
    start: usize,
    removed: String,
    inserted: String,
    before: Range<usize>,
    after: Range<usize>,
}

fn push_document_edit(grid: &mut GridState, edit: DocumentEdit) {
    grid.undo.push(edit);
    if grid.undo.len() > MAX_DOCUMENT_HISTORY {
        grid.undo.remove(0);
    }
    grid.redo.clear();
}

/// Records a whole-document text change (external rewrite) as one undo step.
pub(super) fn record_text_change(
    grid: &mut GridState,
    before_text: &str,
    before_selection: Range<usize>,
    after_text: &str,
    after_selection: Range<usize>,
) {
    if before_text == after_text {
        return;
    }
    let mut prefix = 0;
    for (a, b) in before_text.chars().zip(after_text.chars()) {
        if a == b {
            prefix += a.len_utf8();
        } else {
            break;
        }
    }
    let mut suffix = 0;
    for (a, b) in before_text[prefix..]
        .chars()
        .rev()
        .zip(after_text[prefix..].chars().rev())
    {
        if a == b {
            suffix += a.len_utf8();
        } else {
            break;
        }
    }
    let before_end = before_text.len() - suffix;
    let after_end = after_text.len() - suffix;
    push_document_edit(
        grid,
        DocumentEdit {
            start: prefix,
            removed: before_text[prefix..before_end].to_owned(),
            inserted: after_text[prefix..after_end].to_owned(),
            before: before_selection,
            after: after_selection,
        },
    );
}

/// Records non-overlapping source replacements as one undo step.
pub(super) fn record_replacements(
    grid: &mut GridState,
    text: &str,
    replacements: &[(Range<usize>, String)],
    before_selection: Range<usize>,
    after_selection: Range<usize>,
) {
    if replacements.is_empty() {
        return;
    }
    let mut sorted: Vec<&(Range<usize>, String)> = replacements.iter().collect();
    sorted.sort_by_key(|(range, _)| range.start);
    let Some(first) = sorted.first() else {
        return;
    };
    let Some(last) = sorted.last() else {
        return;
    };
    let (start, end) = (first.0.start, last.0.end);
    if start > end
        || end > text.len()
        || !text.is_char_boundary(start)
        || !text.is_char_boundary(end)
    {
        return;
    }
    let mut inserted = String::new();
    let mut at = start;
    for entry in &sorted {
        let (range, new_text) = *entry;
        if range.start < at
            || range.end > end
            || range.start > range.end
            || text.get(range.clone()).is_none()
        {
            return;
        }
        inserted.push_str(&text[at..range.start]);
        inserted.push_str(new_text);
        at = range.end;
    }
    inserted.push_str(&text[at..end]);
    let removed = text[start..end].to_owned();
    if removed == inserted {
        return;
    }
    push_document_edit(
        grid,
        DocumentEdit {
            start,
            removed,
            inserted,
            before: before_selection,
            after: after_selection,
        },
    );
}

/// Whether the segmented document history has undo/redo steps.
pub(super) fn document_history_available(ctx: &egui::Context, id: Id) -> (bool, bool) {
    let grid = load_state(ctx, id);
    (!grid.undo.is_empty(), !grid.redo.is_empty())
}

/// Applies one undo or redo step to `text`, returning the restored document
/// selection. Leaves the history stacks consistent with the restored text.
pub(super) fn step_document_history(
    ctx: &egui::Context,
    id: Id,
    text: &mut String,
    redo: bool,
) -> Option<Range<usize>> {
    let mut grid = load_state(ctx, id);
    let edit = if redo {
        grid.redo.last()?.clone()
    } else {
        grid.undo.last()?.clone()
    };
    let (range, replacement, selection) = if redo {
        let end = edit.start.checked_add(edit.removed.len())?;
        if text.get(edit.start..end)? != edit.removed {
            return None;
        }
        (edit.start..end, edit.inserted.clone(), edit.after.clone())
    } else {
        let end = edit.start.checked_add(edit.inserted.len())?;
        if text.get(edit.start..end)? != edit.inserted {
            return None;
        }
        (edit.start..end, edit.removed.clone(), edit.before.clone())
    };
    text.replace_range(range, &replacement);
    if redo {
        grid.redo.pop();
        grid.undo.push(edit);
    } else {
        grid.undo.pop();
        grid.redo.push(edit);
    }
    grid.selection = Some(selection.clone());
    grid.pending = Some(PendingSelection {
        range: selection.clone(),
        focus: true,
    });
    store_state(ctx, id, grid);
    Some(selection)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableToolbarAction {
    AddRow,
    DeleteRow,
    AddColumn,
    DeleteColumn,
    Align(crate::commands::ColumnAlign),
}

#[derive(Default)]
pub struct TableOutput {
    pub edits: Vec<CellEdit>,
    pub handled: bool,
    pub scroll: Option<Rect>,
    pub action: Option<TableToolbarAction>,
    /// Screen-space selection and caret rectangles of the focused cell.
    pub selection_rect: Option<Rect>,
    pub caret_rect: Option<Rect>,
    /// Whole-document character offset of the focused cell's caret.
    pub caret_char: Option<usize>,
}

fn state_id(id: Id) -> Id {
    id.with("table-grid-state")
}

pub fn load_state(ctx: &egui::Context, id: Id) -> GridState {
    ctx.data(|data| data.get_temp::<GridState>(state_id(id)))
        .unwrap_or_default()
}

pub(super) fn history_key(ctx: &egui::Context, id: Id) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let state = load_state(ctx, id);
    state.epoch.hash(&mut hasher);
    state.active_segment.hash(&mut hasher);
    state
        .active_cell
        .map(|cell| (cell.table, cell.row, cell.col))
        .hash(&mut hasher);
    state.undo.len().hash(&mut hasher);
    state.redo.len().hash(&mut hasher);
    hasher.finish()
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

pub(super) fn track_widget(state: &mut GridState, widget: Id) {
    if !state.tracked.contains(&widget) {
        state.tracked.push(widget);
    }
}

fn purge_tracked(ctx: &egui::Context, tracked: Vec<Id>) {
    if tracked.is_empty() {
        return;
    }
    ctx.data_mut(|data| {
        for widget in tracked {
            data.remove::<TextEditState>(widget);
        }
    });
}

/// Removes all persisted table/segment state and tracked widget buffers for `id`.
pub fn clear(ctx: &egui::Context, id: Id) {
    let tracked = ctx
        .data_mut(|data| data.get_temp::<GridState>(state_id(id)))
        .map(|state| state.tracked)
        .unwrap_or_default();
    purge_tracked(ctx, tracked);
    ctx.data_mut(|data| data.remove::<GridState>(state_id(id)));
}

/// Invalidates widget ids after a command changed the table's shape or source.
pub fn invalidate(ctx: &egui::Context, id: Id, selection: Option<Range<usize>>) {
    let mut state = load_state(ctx, id);
    let tracked = std::mem::take(&mut state.tracked);
    purge_tracked(ctx, tracked);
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
    let prev = load_state(ctx, id);
    purge_tracked(ctx, prev.tracked);
    let epoch = prev.epoch.wrapping_add(1);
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
    lang: crate::Lang,
    found: Option<&Found>,
    focus_mode: bool,
    links: &[markdown::Link],
) -> TableOutput {
    let mut output = TableOutput::default();
    let columns = block.column_count().max(1);
    let column_width = width / columns as f32;
    ui.add_space(tokens.control.space_xs);

    if !readonly
        && state
            .active_cell
            .is_some_and(|cell| cell.table == table_index)
    {
        let s = crate::strings(lang);
        let muted = style::color(tokens.colors.text_muted);
        let mut action = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = tokens.control.space_xs;
            let btn = |ui: &mut Ui, label: &str| {
                ui.add(
                    eframe::egui::Button::new(
                        eframe::egui::RichText::new(label).small().color(muted),
                    )
                    .frame(false),
                )
                .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
                .clicked()
            };
            if btn(ui, s.item_table_row) {
                action = Some(TableToolbarAction::AddRow);
            }
            if btn(ui, s.item_table_row_delete) {
                action = Some(TableToolbarAction::DeleteRow);
            }
            if btn(ui, s.item_table_column) {
                action = Some(TableToolbarAction::AddColumn);
            }
            if btn(ui, s.item_table_column_delete) {
                action = Some(TableToolbarAction::DeleteColumn);
            }
            ui.label(
                eframe::egui::RichText::new("|")
                    .small()
                    .color(style::color(tokens.colors.divider)),
            );
            if btn(ui, s.item_align_left) {
                action = Some(TableToolbarAction::Align(
                    crate::commands::ColumnAlign::Left,
                ));
            }
            if btn(ui, s.item_align_center) {
                action = Some(TableToolbarAction::Align(
                    crate::commands::ColumnAlign::Center,
                ));
            }
            if btn(ui, s.item_align_right) {
                action = Some(TableToolbarAction::Align(
                    crate::commands::ColumnAlign::Right,
                ));
            }
        });
        output.action = action;
    }

    let mut cursor_byte = 0usize;
    let mut cursor_char = 0usize;
    let mut char_at = |byte: usize| -> usize {
        if byte >= cursor_byte {
            cursor_char += source[cursor_byte..byte].chars().count();
        } else {
            cursor_char = source[..byte].chars().count();
        }
        cursor_byte = byte;
        cursor_char
    };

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
                let cell_start = char_at(cell.range.start);
                let base_char = char_at(cell.content.start);
                let cell_end = char_at(cell.range.end);
                let (rect, handled, scroll) = show_cell(
                    ui,
                    id,
                    source,
                    location,
                    cell,
                    base_char,
                    cell_start..cell_end,
                    block.alignments.get(col).copied().flatten(),
                    header,
                    tokens,
                    font_size,
                    column_width,
                    state,
                    pending,
                    readonly,
                    found,
                    focus_mode,
                    links,
                    &mut output,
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
        let divider = Stroke::new(
            tokens.control.border_width,
            style::color(tokens.colors.divider),
        );
        let header_rule = Stroke::new(
            tokens.control.border_width,
            style::color(tokens.colors.border),
        );
        let painter = ui.painter();
        if header {
            painter.hline(left..=right, top, divider);
            painter.hline(left..=right, bottom, header_rule);
        } else {
            painter.hline(left..=right, bottom, divider);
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
    base_char: usize,
    cell_chars: Range<usize>,
    align: Option<crate::commands::ColumnAlign>,
    header: bool,
    tokens: &Tokens,
    font_size: f32,
    column_width: f32,
    state: &mut GridState,
    pending: Option<&PendingSelection>,
    readonly: bool,
    found: Option<&Found>,
    focus_mode: bool,
    links: &[markdown::Link],
    output: &mut TableOutput,
) -> (Rect, bool, Option<Rect>) {
    let widget_id = cell_id(id, state.epoch, location);
    let encoded = &source[cell.content.clone()];
    let (mut raw, map) = decode(encoded);
    let pending = pending.cloned();
    let mut handled = false;
    let mut scroll = None;

    if let Some(pending) = pending.filter(|pending| {
        cell_chars.start <= pending.range.start && pending.range.end <= cell_chars.end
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
        style::color(tokens.colors.table_header)
    } else {
        Color32::TRANSPARENT
    };
    let frame = egui::Frame::none()
        .fill(fill)
        .inner_margin(Margin::symmetric(CELL_PAD_X, CELL_PAD_Y));
    let shown = frame.show(ui, |ui| {
        ui.set_width(inner_width);
        // A cell is one visual line: only the formula the caret or selection
        // actually touches shows its source; other formulas stay rendered
        // while the cell has focus. Unfocused cells never reveal sources.
        let focused = ui.memory(|memory| memory.has_focus(widget_id));
        let selection = if focused {
            TextEditState::load(ui.ctx(), widget_id)
                .and_then(|state| state.cursor.char_range())
                .map(|range| {
                    let [start, end] = range.sorted();
                    start.index..end.index
                })
                .unwrap_or(0..0)
        } else {
            0..0
        };
        let presentation = cell_text(ui, &raw, tokens, font_size, selection, focused);
        let original = raw.clone();
        let mut layouter = |ui: &Ui, text: &str, width: f32| {
            let fallback;
            let presentation = if text == original.as_str() {
                &presentation
            } else {
                // TextEdit applies input and lays the new buffer out again
                // before this frame reports `changed`; reserved formula rows
                // refer to the old byte offsets, so that one frame falls back
                // to plain source.
                fallback = CellText::default();
                &fallback
            };
            let job = cell_job(
                ui,
                text,
                presentation,
                tokens,
                font_size,
                width,
                header,
                focus_mode && !focused,
            );
            ui.fonts(|fonts| fonts.layout_job(job))
        };
        // Read-only cells keep their selection and copying but drop edits.
        let mut readonly_text = raw.as_str();
        let text: &mut dyn TextBuffer = if readonly {
            &mut readonly_text
        } else {
            &mut raw
        };
        track_widget(state, widget_id);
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
            .layouter(&mut layouter)
            .show(ui);
        let changed = response.response.changed();
        if let Some(pointer) = ui.ctx().pointer_hover_pos()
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
            if let Some(link) = cell_link(links, encoded, cell.content.start, &map, local) {
                super::view::show_link_tooltip(
                    ui,
                    response.response.id.with("link-url"),
                    &link.target,
                );
                if ui.input(|input| input.modifiers.command) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }
        }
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
            if let Some(link) = cell_link(links, encoded, cell.content.start, &map, local) {
                ui.ctx().open_url(egui::OpenUrl::same_tab(link.target));
            }
        }
        if !changed {
            draw_cell_formulas(
                ui,
                &response.galley,
                response.galley_pos,
                &presentation.formulas,
                tokens,
                font_size,
            );
            if let Some(found) = found
                && let Some(local) = cell_local_found(found, encoded, &cell.content, &map, &raw)
            {
                paint_matches(ui, response.galley_pos, &response.galley, &local, tokens);
            }
        }
        let (caret, selection, cursor_index) = edit_cursor_rects(
            response.response.has_focus(),
            response.cursor_range,
            &response.galley,
            response.galley_pos,
            ui.clip_rect(),
        );
        if let Some(caret) = caret {
            output.caret_rect = Some(caret);
        }
        if let Some(selection) = selection {
            output.selection_rect = Some(selection);
        }
        if let Some(local) = cursor_index {
            output.caret_char = Some(base_char + map.source_for_local(local));
        }
        let edited_text = (!readonly && changed).then(|| escape_cell_input(&raw));
        if let Some(edited) = &edited_text {
            output.edits.push(CellEdit {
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
/// boundary goes back through the cell map and the cached document link list
/// is searched by byte offset. `local` may sit just past the label when the
/// press landed on the right half of its final glyph, so the boundary before
/// it is tried too.
fn cell_link(
    links: &[markdown::Link],
    encoded: &str,
    content_start: usize,
    map: &CellMap,
    local: usize,
) -> Option<markdown::Link> {
    let at = |local: usize| {
        let source_char = map.source_for_local(local);
        let byte = content_start + byte_at(encoded, source_char);
        markdown::link_at_in(links, byte)
    };
    at(local)
        .or_else(|| local.checked_sub(1).and_then(at))
        .filter(|link| markdown::openable(&link.target))
}

/// A formula drawn in place of its hidden source in a table cell.
struct CellFormula {
    source: Range<usize>,
    layout: math::MathLayout,
}

/// What one cell should read as this frame: inline-styled spans, the rows
/// reserved by rendered formulas, and the source range revealed for editing.
struct CellText {
    spans: Vec<markdown::Span>,
    rows: Vec<layout::Reserve>,
    formulas: Vec<CellFormula>,
    reveal: Range<usize>,
}

impl Default for CellText {
    fn default() -> Self {
        Self {
            spans: Vec::new(),
            rows: Vec::new(),
            formulas: Vec::new(),
            reveal: 0..0,
        }
    }
}

/// Builds the styled spans and formula placements for a cell's decoded text.
///
/// Only the Markdown inline constructs that fit a table cell are applied.
/// Block constructs would otherwise hide or resize parts of the raw source a
/// GFM table does not treat as blocks. Images and multiline or unparsable
/// formulas keep their source visible in full.
///
/// `selection` is in the decoded character indices egui's cursor uses;
/// formula spans and the returned reveal range are in source bytes.
fn cell_text(
    ui: &Ui,
    text: &str,
    tokens: &Tokens,
    font_size: f32,
    selection: Range<usize>,
    focused: bool,
) -> CellText {
    let spans = markdown::spans(text);
    let selection = byte_at(text, selection.start)..byte_at(text, selection.end);
    let reveal = cell_reveal(text, &spans, selection, focused);
    let color = style::color(tokens.colors.text);
    let mut cell = CellText {
        reveal,
        ..Default::default()
    };
    let mut handled_to = 0usize;
    for (index, span) in spans.iter().enumerate() {
        if span.style.math {
            if span.style.marker || span.range.start < handled_to {
                continue;
            }
            let Some(source) = math_source(text, &spans, index) else {
                continue;
            };
            handled_to = source.end;
            if text[source.clone()].contains(['\n', '\r']) {
                continue;
            }
            let tex = &text[span.range.clone()];
            // Pulldown treats `$ $` as inline math; an all-whitespace body
            // has nothing to draw, so leave the dollars visible.
            if tex.trim().is_empty() {
                continue;
            }
            let Some(layout) = math::layout(ui, tex, font_size, color) else {
                continue;
            };
            if source.start < cell.reveal.end && cell.reveal.start < source.end {
                continue;
            }
            // Only rendered math keeps its spans here: markers must stay
            // visible when parsing failed or when the formula is multiline and
            // therefore left as source.
            for keep in &spans {
                if source.start <= keep.range.start && keep.range.end <= source.end {
                    cell.spans.push(cell_span(keep));
                }
            }
            cell.rows.push(layout::Reserve {
                source: source.clone(),
                size: Vec2::new(layout.size.x, layout.size.y),
            });
            cell.formulas.push(CellFormula { source, layout });
        } else if renders_in_cell(&span.style) {
            cell.spans.push(cell_span(span));
        }
    }
    cell
}

fn byte_at(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The byte range to show as source: only while the cell has focus, the
/// selection itself plus every formula whose full source it touches (a
/// collapsed caret counts only strictly inside the delimiters). Unfocused
/// cells reveal nothing, so leaving a cell immediately restores its rendering.
fn cell_reveal(
    text: &str,
    spans: &[markdown::Span],
    selection: Range<usize>,
    focused: bool,
) -> Range<usize> {
    if !focused {
        return 0..0;
    }
    let caret = selection.start == selection.end;
    let mut reveal = selection.clone();
    for (index, span) in spans.iter().enumerate() {
        if !span.style.math || span.style.marker {
            continue;
        }
        let Some(source) = math_source(text, spans, index) else {
            continue;
        };
        let touched = if caret {
            source.start < selection.start && selection.start < source.end
        } else {
            source.start < selection.end && selection.start < source.end
        };
        if touched {
            reveal.start = reveal.start.min(source.start);
            reveal.end = reveal.end.max(source.end);
        }
    }
    reveal
}

/// The full source range of the formula whose content span sits at `index`,
/// including both delimiter markers. Marker spans are tested for covering
/// the delimiter bytes rather than for an exact range: back-to-back formulas
/// (`$x$$y$`) have adjacent `$` markers which `spans` coalesces into one run.
fn math_source(text: &str, spans: &[markdown::Span], index: usize) -> Option<Range<usize>> {
    let content = spans.get(index)?;
    if !content.style.math || content.style.marker {
        return None;
    }
    let delimiter = if content.style.math_display { 2 } else { 1 };
    let start = content.range.start.checked_sub(delimiter)?;
    let end = content.range.end.checked_add(delimiter)?;
    let covered_by_marker = |range: Range<usize>| {
        spans.iter().any(|span| {
            span.style.math
                && span.style.marker
                && span.style.math_display == content.style.math_display
                && span.range.start <= range.start
                && range.end <= span.range.end
        })
    };
    if !covered_by_marker(start..content.range.start) || !covered_by_marker(content.range.end..end)
    {
        return None;
    }
    text.get(start..end).map(|_| start..end)
}

/// Whether a span belongs to markup a table cell should render, rather than
/// block structure which must stay visible in its raw form.
fn renders_in_cell(style: &markdown::Style) -> bool {
    style.heading.is_none()
        && !style.code_block
        && !style.image
        && !style.block_quote
        && !style.list_marker
        && style.task.is_none()
        && !style.thematic_break
        && !style.table_header
        && !style.table_cell
        && !style.footnote_definition
}

fn cell_span(span: &markdown::Span) -> markdown::Span {
    let mut style = span.style;
    // Inline code in a table is monospace without the page chip background;
    // marking the span as table-cell content suppresses that background.
    style.table_cell = true;
    markdown::Span {
        range: span.range.clone(),
        style,
    }
}

/// Lays out a cell's text with the inline styling and formula rows of
/// `presentation`. Passing an empty presentation (as the edited fallback
/// does) yields plain source.
#[allow(clippy::too_many_arguments)]
fn cell_job(
    ui: &Ui,
    text: &str,
    cell: &CellText,
    tokens: &Tokens,
    font_size: f32,
    width: f32,
    header: bool,
    dim: bool,
) -> LayoutJob {
    let mut job = layout::job_revealing(text, &cell.spans, tokens, font_size, width, &cell.reveal);
    if header {
        // Header cells are bold as a whole; inline code keeps its monospace
        // family instead of becoming bold.
        for section in &mut job.sections {
            if section.format.font_id.family == FontFamily::Proportional {
                section.format.font_id.family = FontFamily::Name(crate::fonts::BOLD.into());
            }
        }
    }
    if dim {
        layout::dim_outside(&mut job, &(0..0), tokens);
    }
    if cell.rows.is_empty() {
        return job;
    }
    // `image_rows` spreads a hidden row's width over the gaps it finds inside
    // one section, but epaint ignores extra letter spacing across section
    // boundaries. Merge the marker and content spans of every formula into
    // one section first so the whole source stretches as a single run.
    let mut rows = cell.rows.clone();
    let mut merged = Vec::with_capacity(job.sections.len());
    let mut index = 0;
    while index < job.sections.len() {
        let section = &job.sections[index];
        let row_index = rows.iter().position(|row| {
            row.source.start <= section.byte_range.start && section.byte_range.end <= row.source.end
        });
        let Some(row_index) = row_index else {
            merged.push(section.clone());
            index += 1;
            continue;
        };
        let start = section.byte_range.start;
        let source = rows[row_index].source.clone();
        let end = source.end;
        let mut last = index;
        while last + 1 < job.sections.len() && job.sections[last].byte_range.end < end {
            let next = &job.sections[last + 1];
            if next.byte_range.start != job.sections[last].byte_range.end
                || next.byte_range.end > end
            {
                break;
            }
            last += 1;
        }
        if start == source.start && job.sections[last].byte_range.end == end {
            let format = job.sections[index].format.clone();
            let piece = &text[source.clone()];
            let glyphs = piece.chars().count() as f32;
            let gaps = (glyphs - 1.0).max(1.0);
            let target = rows[row_index].size.x;
            let spacing = fit_formula_spacing(ui, piece, &format, target);
            // `image_rows` derives the letter spacing from this width. Giving
            // it the spacing found by the probe makes its hidden run exactly
            // as wide as the formula painted in its place.
            rows[row_index].size.x = glyphs + gaps * spacing;
            merged.push(LayoutSection {
                leading_space: job.sections[index].leading_space,
                byte_range: start..end,
                format,
            });
            index = last + 1;
        } else {
            merged.push(section.clone());
            index += 1;
        }
    }
    job.sections = merged;
    layout::image_rows(&mut job, &rows);
    job
}

/// Letter spacing for a formula's 1pt hidden source that makes the laid-out
/// run at least `target` wide. epaint rounds its cursor to whole pixels after
/// every glyph, so the width is not linear in the spacing; probe the real
/// layout and binary-search the spacing that reaches the formula's width.
fn fit_formula_spacing(
    ui: &Ui,
    piece: &str,
    format: &eframe::egui::TextFormat,
    target: f32,
) -> f32 {
    let glyphs = piece.chars().count() as f32;
    let gaps = (glyphs - 1.0).max(1.0);
    let probe = |spacing: f32| {
        let mut hidden = format.clone();
        hidden.font_id.size = 1.0;
        hidden.extra_letter_spacing = spacing;
        hidden.italics = false;
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        job.append(piece, 0.0, hidden);
        ui.fonts(|fonts| fonts.layout_job(job)).size().x
    };
    let base = probe(0.0);
    if base >= target {
        return 0.0;
    }
    let mut low = ((target - base) / gaps).max(0.0);
    let mut high = low;
    while probe(high) < target {
        low = high;
        high += 1.0;
    }
    for _ in 0..6 {
        let mid = (low + high) / 2.0;
        if probe(mid) >= target {
            high = mid;
        } else {
            low = mid;
        }
    }
    high
}

/// Paints each rendered formula in the row space its hidden source occupies.
fn draw_cell_formulas(
    ui: &Ui,
    galley: &egui::Galley,
    galley_pos: egui::Pos2,
    formulas: &[CellFormula],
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
        let y = cell_row_baseline(galley, at, font_size).map_or_else(
            // No real text on this row: the reserved row is the formula's
            // height, so start it at the top.
            || at.top() + (at.height() - formula.layout.size.y) / 2.0,
            |baseline| baseline - formula.layout.baseline,
        );
        let origin = egui::pos2(at.left() + galley_pos.x, y + galley_pos.y);
        math::paint(painter, origin, &formula.layout, color);
    }
}

/// Maps document-byte find matches to byte ranges of a cell's decoded text.
fn cell_local_found(
    found: &Found,
    encoded: &str,
    content: &Range<usize>,
    map: &CellMap,
    raw: &str,
) -> Option<Found> {
    let mut matches = Vec::new();
    let mut current = None;
    for (index, range) in found.matches.iter().enumerate() {
        if range.start < content.start || range.end > content.end {
            continue;
        }
        let start_char = char_index(encoded, range.start - content.start);
        let end_char = char_index(encoded, range.end - content.start);
        let start = byte_at(raw, map.local_for_source(start_char));
        let end = byte_at(raw, map.local_for_source(end_char));
        if start >= end {
            continue;
        }
        if found.current == Some(index) {
            current = Some(matches.len());
        }
        matches.push(start..end);
    }
    (!matches.is_empty()).then_some(Found { matches, current })
}

/// The text baseline of the galley row at `at`, in galley space. The 1pt
/// glyphs hiding formula sources are not text: the tallest real glyph wins.
fn cell_row_baseline(galley: &egui::Galley, at: Rect, font_size: f32) -> Option<f32> {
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
            .rect_filled(rect, 0.0, style::color(tokens.colors.table_header));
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
    let mut source_chars = 0usize;
    let bytes = encoded.as_bytes();
    let mut index = 0;
    while index < encoded.len() {
        let (source_len, source_step, text) =
            if bytes[index] == b'\\' && bytes.get(index + 1) == Some(&b'|') {
                (2, 2, "|")
            } else if encoded[index..].starts_with("<br>") {
                (4, 4, "\n")
            } else {
                let ch = encoded[index..].chars().next().expect("char boundary");
                (
                    ch.len_utf8(),
                    1,
                    encoded.get(index..index + ch.len_utf8()).unwrap_or(""),
                )
            };
        raw.push_str(text);
        source_chars += source_step;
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
    use super::{CellText, Found, cell_job, cell_link, cell_local_found, cell_text, decode};
    use crate::commands::table_model::tables;
    use crate::editor::view::char_index;
    use eframe::egui::{self, FontFamily};
    use sodamd_theme::Tokens;
    use std::ops::Range;
    use std::sync::Arc;

    const CELL_FONT_SIZE: f32 = 16.0;
    const CELL_WIDTH: f32 = 240.0;

    fn with_cell_ui<R>(f: impl FnOnce(&egui::Ui) -> R) -> R {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut f = Some(f);
        let mut result = None;
        let _ = ctx.run(Default::default(), |_| {});
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                result = Some((f.take().expect("ui runs once"))(ui));
            });
        });
        result.expect("egui frame should produce a ui")
    }

    fn present_cell(
        ui: &egui::Ui,
        raw: &str,
        selection: Range<usize>,
        focused: bool,
        header: bool,
    ) -> (Arc<egui::Galley>, CellText) {
        let tokens = Tokens::light();
        let cell = cell_text(ui, raw, &tokens, CELL_FONT_SIZE, selection, focused);
        let job = cell_job(
            ui,
            raw,
            &cell,
            &tokens,
            CELL_FONT_SIZE,
            CELL_WIDTH,
            header,
            false,
        );
        let galley = ui.fonts(|fonts| fonts.layout_job(job));
        (galley, cell)
    }

    fn visible_glyphs(galley: &egui::Galley) -> usize {
        galley
            .rows
            .iter()
            .flat_map(|row| row.glyphs.iter())
            .filter(|glyph| glyph.font_impl_ascent > CELL_FONT_SIZE * 0.5)
            .count()
    }

    /// The openable target when the first character of `at` is clicked in the
    /// decoded text of the cell at `row`.
    fn cell_target(source: &str, row: usize, at: &str) -> Option<String> {
        let blocks = tables(source);
        let cell = blocks.first()?.row(row)?.cells.first()?;
        let encoded = &source[cell.content.clone()];
        let (raw, map) = decode(encoded);
        let byte = raw.find(at).expect("clicked text is shown in the cell");
        let local = char_index(&raw, byte);
        let links = super::super::markdown::links(source);
        cell_link(&links, encoded, cell.content.start, &map, local).map(|link| link.target)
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
        let links = super::super::markdown::links(source);
        let local = |at: &str| char_index(&raw, raw.find(at).expect("shown in the cell"));
        let target = |local: usize| cell_link(&links, encoded, cell.content.start, &map, local);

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
            ("[a](https://e.com) $x$", "a", Some("https://e.com")),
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

    #[test]
    fn rendered_formulas_hide_their_source_without_changing_the_galley_text() {
        with_cell_ui(|ui| {
            for (raw, source) in [("$x^2$", 0..5), ("a $x$ b", 2..5), ("$$x^2$$", 0..7)] {
                let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
                assert_eq!(galley.text(), raw, "{raw:?}");
                assert_eq!(cell.formulas.len(), 1, "{raw:?}");
                assert_eq!(cell.formulas[0].source, source, "{raw:?}");
                assert_eq!(cell.rows.len(), 1, "{raw:?}");
                assert_eq!(cell.rows[0].source, source, "{raw:?}");
                let size = cell.formulas[0].layout.size;
                assert!(size.x > 0.0 && size.y > 0.0, "{raw:?}");
                assert!((cell.rows[0].size.x - size.x).abs() < 0.01, "{raw:?}");
                assert!((cell.rows[0].size.y - size.y).abs() < 0.01, "{raw:?}");
                assert!(galley.rows.len() == 1, "{raw:?}");
                assert!(
                    galley.rect.width() + 0.5 >= size.x,
                    "{raw:?}: galley width {} vs formula width {}",
                    galley.rect.width(),
                    size.x
                );
                assert!(galley.rows[0].rect.height() + 0.5 >= size.y, "{raw:?}");
                let plain = raw.chars().count() - raw[source.clone()].chars().count();
                assert_eq!(visible_glyphs(&galley), plain, "{raw:?}");
                if let Some(next) = raw[source.end..].chars().find(|chr| !chr.is_whitespace()) {
                    let before = raw[..source.start].chars().count();
                    let left = galley
                        .pos_from_ccursor(egui::text::CCursor::new(before))
                        .left();
                    let glyph = galley.rows[0]
                        .glyphs
                        .iter()
                        .find(|glyph| glyph.chr == next)
                        .expect("the text after the formula");
                    assert!(
                        glyph.pos.x + 0.5 >= left + size.x,
                        "{raw:?}: text after the formula starts at {} but the formula ends at {}",
                        glyph.pos.x,
                        left + size.x
                    );
                }
            }
        });
    }

    #[test]
    fn only_the_formula_touched_by_the_caret_or_selection_reveals_its_source() {
        with_cell_ui(|ui| {
            let raw = "$x$ and $y$";
            let first = 0..3;
            let second = 8..11;
            let check = |selection: Range<usize>,
                         focused: bool,
                         expected: &[Range<usize>],
                         reveal: Range<usize>| {
                let (galley, cell) = present_cell(ui, raw, selection, focused, false);
                assert_eq!(galley.text(), raw);
                let sources: Vec<_> = cell.formulas.iter().map(|f| f.source.clone()).collect();
                assert_eq!(sources, expected);
                assert_eq!(cell.reveal, reveal);
            };
            let both = [first.clone(), second.clone()];
            // Unfocused cells never show source, even with a pending selection.
            check(0..11, false, &both, 0..0);
            // A caret at a delimiter boundary belongs to the surrounding text.
            check(0..0, true, &both, 0..0);
            check(3..3, true, &both, 3..3);
            check(11..11, true, &both, 11..11);
            check(5..5, true, &both, 5..5);
            // Only the formula containing the caret reveals.
            check(1..1, true, std::slice::from_ref(&second), 0..3);
            check(9..9, true, std::slice::from_ref(&first), 8..11);
            // Selections reveal just the formulas they touch.
            check(1..3, true, std::slice::from_ref(&second), 0..3);
            check(3..8, true, &both, 3..8);
            check(1..9, true, &[], 0..11);

            let (galley, cell) = present_cell(ui, raw, 1..1, true, false);
            assert_eq!(cell.formulas.len(), 1);
            assert_eq!(visible_glyphs(&galley), raw.chars().count() - 3);

            // Back-to-back formulas put the closing `$` of one next to the
            // opening `$` of the next; each keeps its own source range.
            let adjacent = "$x$$y$";
            let (galley, cell) = present_cell(ui, adjacent, 1..1, true, false);
            assert_eq!(galley.text(), adjacent);
            assert_eq!(cell.reveal, 0..3);
            let sources: Vec<_> = cell.formulas.iter().map(|f| f.source.clone()).collect();
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0], 3..6);
            let (_, cell) = present_cell(ui, adjacent, 5..5, true, false);
            assert_eq!(cell.reveal, 3..6);
            let sources: Vec<_> = cell.formulas.iter().map(|f| f.source.clone()).collect();
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0], 0..3);
        });
    }

    #[test]
    fn unclosed_blank_escaped_and_code_dollars_are_not_formulas() {
        with_cell_ui(|ui| {
            for raw in [
                "$x", "$$x", "$", "$$", "$ $", "$  $", r"\$x\$", "`$x$`", r"`\$x\$`",
            ] {
                let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
                assert!(cell.formulas.is_empty(), "{raw:?}");
                assert!(cell.rows.is_empty(), "{raw:?}");
                assert!(cell.spans.iter().all(|span| !span.style.math), "{raw:?}");
                assert_eq!(galley.text(), raw, "{raw:?}");
                if !raw.contains('`') {
                    assert_eq!(visible_glyphs(&galley), raw.chars().count(), "{raw:?}");
                }
            }

            let raw = r"\$5 and $x$";
            let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
            assert_eq!(galley.text(), raw);
            assert_eq!(cell.formulas.len(), 1);
            assert_eq!(cell.formulas[0].source, 8..11);
            assert_eq!(visible_glyphs(&galley), raw.chars().count() - 3);

            let raw = "`a` $x$";
            let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
            assert_eq!(galley.text(), raw);
            assert_eq!(cell.formulas.len(), 1);
            assert_eq!(cell.formulas[0].source, 4..7);
            assert!(cell.spans.iter().any(|span| span.style.inline_code));
        });
    }

    #[test]
    fn cell_local_found_maps_escaped_pipes_through_the_cell_map() {
        let text = "| a \\| b | c |\n| --- | --- |\n| x | y |\n";
        let tables = tables(text);
        let cell = &tables[0].header.cells[0];
        let encoded = &text[cell.content.clone()];
        let (raw, map) = decode(encoded);
        let at = text.find("\\|").expect("escaped pipe");
        let found = Found {
            matches: std::iter::once(at..at + 2).collect(),
            current: Some(0),
        };
        let local = cell_local_found(&found, encoded, &cell.content, &map, &raw)
            .expect("match inside the cell");
        assert_eq!(&raw[local.matches[0].clone()], "|");
        assert_eq!(local.current, Some(0));

        let outside = Found {
            matches: std::iter::once(0..1).collect(),
            current: Some(0),
        };
        assert!(cell_local_found(&outside, encoded, &cell.content, &map, &raw).is_none());
    }

    #[test]
    fn decoded_pipes_breaks_and_cjk_selections_map_formulas_in_place() {
        with_cell_ui(|ui| {
            let (raw, _) = decode("$\\|x\\|$");
            assert_eq!(raw, "$|x|$");
            let (galley, cell) = present_cell(ui, &raw, 0..0, false, false);
            assert_eq!(galley.text(), raw);
            assert_eq!(cell.formulas.len(), 1);
            assert_eq!(cell.formulas[0].source, 0..raw.len());
            assert_eq!(visible_glyphs(&galley), 0);

            let raw = "$a$\n$b$";
            let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
            assert_eq!(galley.text(), raw);
            assert_eq!(galley.rows.len(), 2);
            let sources: Vec<_> = cell.formulas.iter().map(|f| f.source.clone()).collect();
            assert_eq!(sources, [0..3, 4..7]);
            assert_eq!(cell.rows.len(), 2);
            for (row, formula) in galley.rows.iter().zip(&cell.formulas) {
                assert!(row.rect.height() + 0.5 >= formula.layout.size.y);
            }
            assert_eq!(visible_glyphs(&galley), 0);
            let (galley, cell) = present_cell(ui, raw, 1..1, true, false);
            assert_eq!(cell.reveal, 0..3);
            let sources: Vec<_> = cell.formulas.iter().map(|f| f.source.clone()).collect();
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0], 4..7);
            assert_eq!(visible_glyphs(&galley), 3);
            let (_, cell) = present_cell(ui, raw, 5..5, true, false);
            assert_eq!(cell.reveal, 4..7);
            let sources: Vec<_> = cell.formulas.iter().map(|f| f.source.clone()).collect();
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0], 0..3);

            // Selections and carets reach `cell_text` in egui's character
            // indices, not as the byte offsets of spans and formula sources.
            let raw = "中 $x$ 文";
            let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
            assert_eq!(galley.text(), raw);
            assert_eq!(cell.formulas.len(), 1);
            let source = cell.formulas[0].source.clone();
            assert_eq!(&raw[source.clone()], "$x$");
            assert_eq!(source, 4..7);
            for caret in [3, 4] {
                let (_, cell) = present_cell(ui, raw, caret..caret, true, false);
                assert_eq!(cell.reveal, source, "caret {caret}");
                assert!(cell.formulas.is_empty(), "caret {caret}");
            }
            for (caret, expected) in [(2, 4..4), (5, 7..7)] {
                let (_, cell) = present_cell(ui, raw, caret..caret, true, false);
                assert_eq!(cell.reveal, expected, "caret {caret}");
                assert_eq!(cell.formulas.len(), 1, "caret {caret}");
            }
        });
    }

    #[test]
    fn tall_and_environment_formulas_reserve_their_height_or_fall_back_to_source() {
        with_cell_ui(|ui| {
            let tokens = Tokens::light();
            let color = crate::style::color(tokens.colors.text);
            let raw = r"$\frac{1}{\frac{1}{x}}$";
            let tex = &raw[1..raw.len() - 1];
            let formula = super::math::layout(ui, tex, CELL_FONT_SIZE, color)
                .expect("a fraction formula should lay out");
            assert!(
                formula.size.y > CELL_FONT_SIZE,
                "expected a tall formula, got {}",
                formula.size.y
            );
            let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
            assert_eq!(galley.text(), raw);
            assert_eq!(cell.formulas.len(), 1);
            assert_eq!(cell.formulas[0].source, 0..raw.len());
            assert_eq!(galley.rows.len(), 1);
            assert!(galley.rows[0].rect.height() + 0.5 >= formula.size.y);
            assert_eq!(visible_glyphs(&galley), 0);

            let raw = r"$\begin{pmatrix}a&b\\c&d\end{pmatrix}$";
            let tex = &raw[1..raw.len() - 1];
            let supported = super::math::layout(ui, tex, CELL_FONT_SIZE, color).is_some();
            let (galley, cell) = present_cell(ui, raw, 0..0, false, false);
            assert_eq!(galley.text(), raw);
            if supported {
                assert_eq!(cell.formulas.len(), 1);
                assert_eq!(cell.formulas[0].source, 0..raw.len());
                let size = cell.formulas[0].layout.size;
                assert!(galley.rows[0].rect.height() + 0.5 >= size.y);
                assert!(
                    galley.rect.width() + 0.5 >= size.x,
                    "pmatrix: galley width {} vs formula width {}",
                    galley.rect.width(),
                    size.x
                );
                assert_eq!(visible_glyphs(&galley), 0);
            } else {
                // While matrix environments are unsupported, the dollar
                // source must stay fully visible rather than lose markers.
                assert!(cell.formulas.is_empty());
                assert!(cell.rows.is_empty());
                assert!(cell.spans.iter().all(|span| !span.style.math));
                assert_eq!(visible_glyphs(&galley), raw.chars().count());
            }
        });
    }

    #[test]
    fn header_cells_stay_bold_and_leave_column_alignment_to_the_editor() {
        with_cell_ui(|ui| {
            let tokens = Tokens::light();
            let raw = "**粗体** plain $x^2$";
            let (_, cell) = present_cell(ui, raw, 0..0, false, true);
            assert_eq!(cell.formulas.len(), 1);
            let job = cell_job(
                ui,
                raw,
                &cell,
                &tokens,
                CELL_FONT_SIZE,
                CELL_WIDTH,
                true,
                false,
            );
            let bold = FontFamily::Name(crate::fonts::BOLD.into());
            assert!(
                job.sections
                    .iter()
                    .all(|section| section.format.font_id.family != FontFamily::Proportional),
                "a header cell must not leave ordinary sections proportional"
            );
            assert!(job.sections.iter().any(|section| {
                section.format.font_id.family == bold
                    && section.format.font_id.size > CELL_FONT_SIZE * 0.5
                    && section.format.color.a() > 0
            }));
            assert_eq!(job.halign, egui::Align::LEFT);

            let (_, cell) = present_cell(ui, raw, 0..0, false, false);
            let job = cell_job(
                ui,
                raw,
                &cell,
                &tokens,
                CELL_FONT_SIZE,
                CELL_WIDTH,
                false,
                false,
            );
            assert!(job.sections.iter().any(|section| {
                section.format.font_id.family == FontFamily::Proportional
                    && section.format.font_id.size > CELL_FONT_SIZE * 0.5
                    && section.format.color.a() > 0
            }));
            assert!(job.sections.iter().any(|section| {
                section.format.font_id.family == bold
                    && section.format.font_id.size > CELL_FONT_SIZE * 0.5
                    && section.format.color.a() > 0
            }));

            let raw = "`c` $x$";
            let (_, cell) = present_cell(ui, raw, 0..0, false, true);
            let job = cell_job(
                ui,
                raw,
                &cell,
                &tokens,
                CELL_FONT_SIZE,
                CELL_WIDTH,
                true,
                false,
            );
            assert!(job.sections.iter().any(|section| {
                section.format.font_id.family == FontFamily::Monospace
                    && section.format.font_id.size > CELL_FONT_SIZE * 0.5
                    && section.format.color.a() > 0
            }));
            assert!(
                job.sections
                    .iter()
                    .all(|section| section.format.font_id.family != FontFamily::Proportional)
            );
        });
    }

    #[test]
    fn clicking_inside_a_rendered_formula_targets_its_hidden_source_characters() {
        with_cell_ui(|ui| {
            let raw = "$x^2$";
            let count = raw.chars().count();
            // The caret after the closing dollar keeps the formula rendered.
            let (galley, cell) = present_cell(ui, raw, count..count, true, false);
            assert_eq!(galley.text(), raw);
            assert_eq!(cell.formulas.len(), 1);
            assert_eq!(cell.reveal, count..count);
            let row = &galley.rows[0];
            let y = row.rect.center().y;
            for fraction in [0.25_f32, 0.5, 0.75] {
                let pos = egui::vec2(row.rect.width() * fraction, y);
                let index = galley.cursor_from_pos(pos).ccursor.index;
                assert!(
                    index > 0 && index < count,
                    "clicking at {fraction} of the formula maps to {index}, not inside {raw:?}"
                );
            }
        });
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn bench_table_decode_long_cell() {
        let cell = "中文abc<br>x\\|y ".repeat(1_000);
        let _ = std::hint::black_box(super::decode(&cell));
        let mut samples_us = Vec::with_capacity(5);
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let _ = std::hint::black_box(super::decode(&cell));
            samples_us.push(start.elapsed().as_micros());
        }
        samples_us.sort_unstable();
        println!(
            "table_decode_long_cell (bytes={}): median={} us [min={}, max={}]",
            cell.len(),
            samples_us[2],
            samples_us[0],
            samples_us[4]
        );
    }
}
