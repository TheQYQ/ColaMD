//! The editable page: a document's text on the centered content column.
//!
//! Text editing, cursor, selection, IME and undo come from egui's
//! `TextEdit`; this module configures it (fonts, tokens, per-tab scroll and
//! focus) and feeds it the token layout.

use std::sync::Arc;

use colamd_theme::Tokens;
use eframe::egui::text::{CCursor, LayoutJob};
use eframe::egui::text_selection::CCursorRange;
use eframe::egui::widgets::text_edit::TextEditState;
use eframe::egui::{
    self, Align, FontFamily, FontId, Frame, Galley, Layout, Margin, Rect, ScrollArea, TextEdit, Ui,
    UiBuilder,
};

use super::{decorations, layout, markdown};
use crate::tabs::Tab;

/// The widget id of a tab's text, stable while the tab lives.
pub fn edit_id(tab_id: u64) -> egui::Id {
    egui::Id::new(("editor", tab_id))
}

/// Draws the document on the page column: at most `content_max_width` wide,
/// centered, scrolled vertically. `jump` moves the caret to a 0-based line.
pub fn show(ui: &mut Ui, tab: &mut Tab, tokens: &Tokens, font_size: f32, jump: Option<usize>) {
    let layout = &tokens.layout;
    let available = ui.available_size();
    let column = available.x.min(layout.content_max_width);
    let left = ui.min_rect().left() + (available.x - column) / 2.0;
    let mut page = ui.new_child(
        UiBuilder::new()
            .id_salt("page")
            .max_rect(Rect::from_min_size(
                egui::pos2(left, ui.min_rect().top()),
                egui::vec2(column, available.y),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    let frame = Frame::none().inner_margin(Margin {
        left: layout.content_pad_x,
        right: layout.content_pad_x,
        top: layout.content_pad_top,
        bottom: layout.content_pad_bottom,
    });
    frame.show(&mut page, |ui| {
        ScrollArea::vertical()
            // Each tab keeps its own scroll position.
            .id_salt(("editor scroll", tab.id))
            .auto_shrink([false; 2])
            .show(ui, |ui| text_view(ui, tab, tokens, font_size, jump));
    });
}

fn text_view(ui: &mut Ui, tab: &mut Tab, tokens: &Tokens, font_size: f32, jump: Option<usize>) {
    let id = edit_id(tab.id);
    let line = jump.map(|line| line_start(&tab.text, line));
    if let Some(index) = line {
        let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(index))));
        state.store(ui.ctx(), id);
    }

    // Block chrome is painted behind the text, so it must be laid out before
    // the TextEdit draws. The TextEdit lays the same text out again (egui
    // caches the job), and its galley starts exactly at the current cursor.
    let width = ui.available_width();
    let origin = ui.cursor().min;
    let spans = markdown::spans(&tab.text);
    let job: LayoutJob = layout::job(&tab.text, &spans, tokens, font_size, width);
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    decorations::paint(
        ui,
        origin,
        &decorations::bands(&galley, &spans, width),
        tokens,
    );

    let mut layouter = move |ui: &Ui, text: &str, width: f32| -> Arc<Galley> {
        let spans = markdown::spans(text);
        let job: LayoutJob = layout::job(text, &spans, tokens, font_size, width);
        ui.fonts(|fonts| fonts.layout_job(job))
    };
    let text = &mut tab.text;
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
    if let Some(index) = line {
        // pos_from_ccursor is in galley space; scroll_to_rect wants screen space.
        let rect = view
            .galley
            .pos_from_ccursor(CCursor::new(index))
            .translate(view.galley_pos.to_vec2());
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    if view.response.changed() {
        tab.edited();
    }
}

/// Character offset (what `CCursor` counts) where the 0-based `line` starts.
fn line_start(text: &str, line: usize) -> usize {
    text.split_inclusive('\n')
        .take(line)
        .map(|piece| piece.chars().count())
        .sum()
}
