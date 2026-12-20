//! The editable page: a document's text on the centered content column.
//!
//! Text editing, cursor, selection, IME and undo come from egui's
//! `TextEdit`; this module configures it (fonts, tokens, per-tab scroll and
//! focus) and feeds it the token layout.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use colamd_theme::Tokens;
use eframe::egui::style::ScrollStyle;
use eframe::egui::text::{CCursor, LayoutJob};
use eframe::egui::text_selection::CCursorRange;
use eframe::egui::widgets::text_edit::TextEditState;
use eframe::egui::{
    self, Align, Color32, FontFamily, FontId, Frame, Galley, Layout, Margin, Pos2, Rect,
    ScrollArea, Stroke, TextEdit, Ui, UiBuilder, Vec2,
};

use super::images::Images;
use super::{decorations, layout, markdown, syntax};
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
    let mut column = ui.new_child(
        UiBuilder::new()
            .id_salt("page")
            .max_rect(Rect::from_min_size(
                egui::pos2(left, ui.min_rect().top()),
                egui::vec2(column, available.y),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    let padding = page_padding(available, tokens);
    // The floating bar is painted over the scroll area, not reserved beside
    // it, so take its gutter out of the frame's right margin and the text's
    // width below rather than letting it sit on the last characters. Keeping
    // the gutter inside the padding also keeps the text block centered.
    let gutter = scroll_gutter(&ui.spacing().scroll);
    let frame = Frame::none().inner_margin(Margin {
        left: padding.left,
        right: (padding.right - gutter).max(0.0),
        top: padding.top,
        bottom: padding.bottom,
    });
    frame.show(&mut column, |ui| {
        ScrollArea::vertical()
            // Each tab keeps its own scroll position.
            .id_salt(("editor scroll", tab.id))
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                // `text_view` and `TextEdit` both take their width from
                // `ui.available_width()`, so constrain this one and they
                // cannot disagree about where a line wraps.
                let width = ui.available_width() - gutter;
                ui.set_max_width(width.max(1.0));
                text_view(ui, tab, tokens, font_size, page, images);
            });
    });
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

/// Horizontal room the vertical scroll bar needs on top of what `ScrollArea`
/// already takes out of its content width.
///
/// A solid bar is part of the scroll area's allocated width, but a floating
/// bar only accounts for `floating_allocated_width` (zero in the shell style)
/// and is otherwise painted over the content's right edge. Reserving the
/// difference here keeps text, tables and images clear of it without changing
/// the shell's floating bar look.
fn scroll_gutter(scroll: &ScrollStyle) -> f32 {
    if scroll.floating {
        (scroll.bar_width + scroll.bar_inner_margin - scroll.floating_allocated_width).max(0.0)
    } else {
        0.0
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
    });
    ctx.data_mut(|data| data.insert_temp(cache_id, parsed.clone()));
    parsed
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
        .map_or(0..0, |range| line_at(&tab.text, range.primary.index));
    state.store(ui.ctx(), id);

    // Block chrome is painted behind the text, so it must be laid out before
    // the TextEdit draws. The TextEdit lays the same text out again (egui
    // caches the job), and its galley starts exactly at the current cursor.
    let width = ui.available_width();
    let origin = ui.cursor().min;
    // Source mode is the plain text: no spans, so nothing is hidden and no
    // image stands in for its source.
    let source = page.source;
    let spans = document_spans(ui.ctx(), id, tab, source);
    let pictures = if source {
        Pictures::default()
    } else {
        pictures(ui.ctx(), tab, &spans.spans, width, tokens, images, &reveal)
    };
    let focus = page.focus;
    let mut job: LayoutJob =
        layout::job_revealing(&tab.text, &spans.spans, tokens, font_size, width, &reveal);
    let tables = layout::align_tables(&mut job, &spans.spans, tokens, &|piece, format| {
        measure(ui, piece, format)
    });
    layout::align_markers(&mut job, &spans.spans, &|piece, format| {
        measure(ui, piece, format)
    });
    layout::image_rows(&mut job, &pictures.rows);
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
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
    decorations::language_labels(ui, origin, &galley, &spans.spans, width, tokens);

    let rows = pictures.rows.clone();
    let layouter_spans = spans.clone();
    let mut layouter = move |ui: &Ui, text: &str, width: f32| -> Arc<Galley> {
        let fallback;
        let spans = if text == &*layouter_spans.text {
            layouter_spans.spans.as_slice()
        } else {
            // TextEdit applies input before reporting `changed`; only that
            // one input frame needs parsing against the new buffer.
            fallback = parse_spans(text, source);
            fallback.as_slice()
        };
        let mut job: LayoutJob =
            layout::job_revealing(text, spans, tokens, font_size, width, &reveal);
        layout::align_tables(&mut job, spans, tokens, &|piece, format| {
            measure(ui, piece, format)
        });
        layout::align_markers(&mut job, spans, &|piece, format| measure(ui, piece, format));
        layout::image_rows(&mut job, &rows);
        if focus {
            layout::dim_outside(&mut job, &reveal, tokens);
        }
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
    draw_pictures(
        ui,
        &view.galley,
        view.galley_pos,
        &pictures.drawn,
        width,
        tokens,
        images,
    );
    // A task item's box is chrome, not text: a click on it flips the source
    // instead of only placing the caret.
    if view.response.clicked()
        && let Some(pointer) = ui.ctx().pointer_interact_pos()
    {
        let at = byte_at(
            &tab.text,
            view.galley
                .cursor_from_pos(pointer - view.galley_pos)
                .ccursor
                .index,
        );
        if let Some(span) = spans
            .spans
            .iter()
            .find(|span| span.style.task.is_some() && span.range.contains(&at))
            && let Some(checked) = tab
                .text
                .get(span.range.end - 3..span.range.end)
                .and_then(|box_| matches!(box_, "[ ]" | "[x]" | "[X]").then_some(box_ != "[ ]"))
        {
            let range = span.range.end - 3..span.range.end;
            tab.text
                .replace_range(range, if checked { "[ ]" } else { "[x]" });
            tab.edited();
            feed_undo(ui.ctx(), id, &tab.text);
        }
    }
    if let Some((start, _)) = target {
        // pos_from_ccursor is in galley space; scroll_to_rect wants screen space.
        let rect = view
            .galley
            .pos_from_ccursor(CCursor::new(start))
            .translate(view.galley_pos.to_vec2());
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    if view.response.changed() {
        tab.edited();
        // Publish the new revision for the task-box click later in this frame.
        document_spans(ui.ctx(), id, tab, source);
    }
}

/// Records an edit made outside the TextEdit in its undo history, so undoing
/// it steps back over the changed text instead of a stale state.
pub fn feed_undo(ctx: &egui::Context, id: egui::Id, text: &str) {
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let range = state
        .cursor
        .char_range()
        .unwrap_or_else(|| CCursorRange::one(CCursor::new(0)));
    let mut undoer = state.undoer();
    undoer.feed_state(ctx.input(|input| input.time), &(range, text.to_owned()));
    state.set_undoer(undoer);
    state.store(ctx, id);
}

/// The byte offset of a char index, or the text's length past its end.
fn byte_at(text: &str, index: usize) -> usize {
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

/// Character offset (what `CCursor` counts) of a byte offset.
fn char_index(text: &str, byte: usize) -> usize {
    text.get(..byte).map_or(0, |before| before.chars().count())
}

/// Paints the find bar's matches behind the text: a soft band for every
/// match, a stronger band with a ring for the current one.
fn paint_matches(ui: &Ui, origin: Pos2, galley: &Galley, found: &Found, tokens: &Tokens) {
    let (control, colors) = (&tokens.control, &tokens.colors);
    let painter = ui.painter();
    let shift = origin.to_vec2();
    for (index, range) in found.matches.iter().enumerate() {
        let start = galley.pos_from_ccursor(CCursor::new(char_index(galley.text(), range.start)));
        let end = galley.pos_from_ccursor(CCursor::new(char_index(galley.text(), range.end)));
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

/// Finds the images of a document and loads them. A file that cannot be read
/// keeps its text: the alt text is then the fallback, and the destination
/// stays hidden. The line holding the caret, `reveal`, shows its source
/// instead, so the image can be edited.
fn pictures(
    ctx: &egui::Context,
    tab: &Tab,
    spans: &[markdown::Span],
    width: f32,
    tokens: &Tokens,
    images: &mut Images,
    reveal: &Range<usize>,
) -> Pictures {
    let mut pictures = Pictures::default();
    let base = tab
        .path
        .as_ref()
        .and_then(|path| path.parent())
        .map(Path::to_path_buf);
    let margin = tokens.control.space_md;
    for image in markdown::images(&tab.text) {
        let line = line_at(&tab.text, char_index(&tab.text, image.source.start));
        if line.start <= reveal.end && reveal.start < line.end {
            continue;
        }
        // A line of a code block is code, even when it looks like an image.
        if spans.iter().any(|span| {
            span.style.code_block && span.range.start < line.end && line.start < span.range.end
        }) {
            continue;
        }
        let Some(path) = resolve(base.as_deref(), &tab.text[image.target]) else {
            continue;
        };
        let Some(natural) = images.size(ctx, &path) else {
            continue;
        };
        let size = fitted(natural, Vec2::new(width, IMAGE_MAX_HEIGHT));
        // Alone on its line, the image is centered in the column; inside a
        // paragraph it sits where its source is.
        let centered = tab.text[line.clone()].trim() == tab.text[image.source.clone()].trim();
        let source = if centered {
            pictures.rows.push(layout::Reserve {
                source: line.clone(),
                size: Vec2::new(0.0, size.y + 2.0 * margin),
            });
            line
        } else {
            pictures.rows.push(layout::Reserve {
                source: image.source.clone(),
                size,
            });
            image.source
        };
        pictures.drawn.push(Picture {
            path,
            source,
            size,
            centered,
        });
    }
    pictures
}

/// The file an image destination names. Remote URLs are not files.
fn resolve(base: Option<&Path>, destination: &str) -> Option<PathBuf> {
    let destination = destination.trim_matches(['<', '>']);
    if destination.contains("://") {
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

#[cfg(test)]
mod tests {
    use super::{fitted, line_at, page_padding, resolve, scroll_gutter};
    use colamd_theme::Tokens;
    use eframe::egui::Vec2;
    use eframe::egui::style::ScrollStyle;
    use std::path::{Path, PathBuf};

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
    fn scroll_bar_gutter_is_reserved_only_for_a_floating_bar() {
        let floating = ScrollStyle {
            floating: true,
            bar_width: 8.0,
            bar_inner_margin: 4.0,
            floating_allocated_width: 0.0,
            ..ScrollStyle::floating()
        };
        assert_eq!(scroll_gutter(&floating), 12.0);
        // What egui already withholds is not reserved twice.
        let partly = ScrollStyle {
            floating_allocated_width: 5.0,
            ..floating
        };
        assert_eq!(scroll_gutter(&partly), 7.0);
        assert_eq!(scroll_gutter(&ScrollStyle::solid()), 0.0);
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
}
