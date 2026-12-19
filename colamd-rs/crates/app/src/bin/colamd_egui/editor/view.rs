//! The editable page: a document's text on the centered content column.
//!
//! Text editing, cursor, selection, IME and undo come from egui's
//! `TextEdit`; this module configures it (fonts, tokens, per-tab scroll and
//! focus) and feeds it the token layout.

use std::ops::Range;
use std::sync::Arc;

use colamd_theme::Tokens;
use eframe::egui::text::{CCursor, LayoutJob};
use eframe::egui::text_selection::CCursorRange;
use eframe::egui::widgets::text_edit::TextEditState;
use eframe::egui::{
    self, Align, FontFamily, FontId, Frame, Galley, Layout, Margin, Rect, ScrollArea, TextEdit, Ui,
    UiBuilder,
};

use super::{decorations, layout, markdown, syntax};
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
    // The caret's line keeps its Markdown source visible.
    let reveal = TextEditState::load(ui.ctx(), id)
        .and_then(|state| state.cursor.char_range())
        .map_or(0..0, |range| line_at(&tab.text, range.primary.index));

    // Block chrome is painted behind the text, so it must be laid out before
    // the TextEdit draws. The TextEdit lays the same text out again (egui
    // caches the job), and its galley starts exactly at the current cursor.
    let width = ui.available_width();
    let origin = ui.cursor().min;
    let spans = syntax::highlight(&tab.text, markdown::spans(&tab.text));
    let mut job: LayoutJob =
        layout::job_revealing(&tab.text, &spans, tokens, font_size, width, &reveal);
    layout::align_tables(&mut job, &spans, tokens, &|piece, format| {
        measure(ui, piece, format)
    });
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    decorations::paint(
        ui,
        origin,
        &decorations::bands(&galley, &spans, width),
        tokens,
    );
    decorations::language_labels(ui, origin, &galley, &spans, width, tokens);

    let mut layouter = move |ui: &Ui, text: &str, width: f32| -> Arc<Galley> {
        let spans = syntax::highlight(text, markdown::spans(text));
        let mut job: LayoutJob =
            layout::job_revealing(text, &spans, tokens, font_size, width, &reveal);
        layout::align_tables(&mut job, &spans, tokens, &|piece, format| {
            measure(ui, piece, format)
        });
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

#[cfg(test)]
mod tests {
    use super::line_at;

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
}
