//! Stateless egui widgets and layout helpers shared by the shell and dialogs.

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Layout, Painter, Pos2, Rect, Response,
    RichText, Rounding, Sense, Stroke, TextFormat, Ui, UiBuilder, ViewportCommand,
};
use sodamd_document::outline::Heading;
use sodamd_theme::Tokens;

use super::{fonts, icons, style, tabs::TreeEntry};

/// A document tab's parts: the whole tab and its close button.
pub(crate) struct Chip {
    pub(crate) response: Response,
    pub(crate) close: Option<Response>,
}

/// A hairline that separates groups inside a horizontal toolbar.
pub(crate) fn vertical_rule(ui: &mut Ui, tokens: &Tokens) {
    let height = tokens.typography.ui + tokens.control.space_sm;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(tokens.control.border_width, height),
        Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, Rounding::ZERO, style::color(tokens.colors.border));
}

/// One hit of the folder search: a bold file name, its line number and a
/// muted snippet on one line. Hover lifts only the text, never a border.
pub(crate) fn search_result_row(
    ui: &mut Ui,
    tokens: &Tokens,
    name: &str,
    line: usize,
    snippet: &str,
) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(
            ui.available_width(),
            control.button_height + control.space_sm,
        ),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover_t = style::motion(ui.ctx(), response.id, response.hovered(), tokens);
    if hover_t > 0.0 {
        let inset = if colors.bg.luminance() < 0.5 {
            colors.border
        } else {
            colors.surface_alt
        };
        ui.painter().rect_filled(
            rect,
            Rounding::same(control.radius_small),
            style::fade(inset, hover_t),
        );
    }
    let inner_width = rect.width() - 2.0 * control.space_md;
    let name_color = style::blend(colors.text, colors.accent_text, hover_t);
    let file = row_text(
        ui,
        name,
        FontId::new(typography.ui, FontFamily::Name(fonts::BOLD.into())),
        name_color,
        inner_width * 0.48,
    );
    let number = row_text(
        ui,
        &format!(":{}", line + 1),
        FontId::new(typography.caption, FontFamily::Monospace),
        style::color(colors.text_tertiary),
        inner_width * 0.2,
    );
    let prefix = file.size().x + control.space_xs + number.size().x;
    let snippet = row_text(
        ui,
        snippet.trim(),
        FontId::proportional(typography.ui),
        style::color(colors.text_secondary),
        (inner_width - prefix - control.space_md).max(control.space_xl),
    );
    let painter = ui.painter();
    let left = rect.left() + control.space_md;
    let middle = rect.center().y;
    painter.galley(
        egui::pos2(left, middle - file.size().y / 2.0),
        file.clone(),
        name_color,
    );
    let number_x = left + file.size().x + control.space_xs;
    painter.galley(
        egui::pos2(number_x, middle - number.size().y / 2.0),
        number.clone(),
        style::color(colors.text_tertiary),
    );
    painter.galley(
        egui::pos2(
            number_x + number.size().x + control.space_md,
            middle - snippet.size().y / 2.0,
        ),
        snippet,
        style::color(colors.text_secondary),
    );
    response
}

/// A full-width row of the command palette.
pub(crate) fn palette_row(ui: &mut Ui, tokens: &Tokens, label: &str, selected: bool) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let size = egui::vec2(
        ui.available_width(),
        control.button_height + control.space_xs,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let enabled = ui.is_enabled();
    let label_owned = label.to_owned();
    response.widget_info(move || {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            enabled,
            selected,
            &label_owned,
        )
    });
    let selected_t = style::motion(ui.ctx(), response.id.with("selected"), selected, tokens);
    let hover_t = style::motion(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered() && !selected,
        tokens,
    );
    if selected_t > 0.0 {
        ui.painter().rect_filled(
            rect,
            control.radius_small,
            style::fade(colors.accent_soft, selected_t),
        );
        let left = rect.left();
        let bar_rect = egui::Rect::from_min_size(
            egui::pos2(left, rect.top() + control.space_sm),
            egui::vec2(
                control.border_width * 2.0,
                rect.height() - 2.0 * control.space_sm,
            ),
        );
        ui.painter().rect_filled(
            bar_rect,
            Rounding::same(control.border_width),
            style::fade(colors.accent, selected_t),
        );
    }
    if hover_t > 0.0 {
        ui.painter().rect_filled(
            rect,
            control.radius_small,
            style::fade(colors.accent_soft_hover, hover_t),
        );
    }
    let color = style::blend(colors.text, colors.accent_text, selected_t);
    let font = if selected {
        FontId::new(typography.ui, FontFamily::Name(fonts::BOLD.into()))
    } else {
        FontId::proportional(typography.ui)
    };
    ui.painter().text(
        rect.left_center() + egui::vec2(control.space_md, 0.0),
        Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    response
}

/// A dialog's button row, right-aligned: a bare right-to-left layout would
/// take the rest of the dialog's height and stretch the window.
pub(crate) fn button_row(ui: &mut Ui, tokens: &Tokens, buttons: impl FnOnce(&mut Ui)) {
    let size = egui::vec2(ui.available_width(), tokens.control.button_height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), buttons);
}

/// Dims the shell and takes its pointer input while a modal surface is up.
pub(crate) fn modal_backdrop(ctx: &egui::Context, tokens: &Tokens, id: &str) -> Response {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .movable(false)
        .interactable(true)
        .constrain(false)
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, Rounding::ZERO, style::color(tokens.colors.scrim));
            response
        })
        .inner
}

/// The name of a floating surface: an accent tick and the title.
pub(crate) fn overlay_title(ui: &mut Ui, tokens: &Tokens, title: &str) {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    ui.horizontal(|ui| {
        let height = typography.h4 * typography.line_height_heading;
        let (mark, _) = ui.allocate_exact_size(
            egui::vec2(control.focus_ring_width + control.space_xs, height),
            Sense::hover(),
        );
        ui.painter().rect_filled(
            Rect::from_center_size(
                mark.center(),
                egui::vec2(control.focus_ring_width, height * 0.78),
            ),
            Rounding::same(control.focus_ring_width / 2.0),
            style::color(colors.accent),
        );
        ui.add(egui::Label::new(
            RichText::new(title)
                .font(FontId::new(
                    typography.h4,
                    FontFamily::Name(fonts::BOLD.into()),
                ))
                .color(style::color(colors.text)),
        ));
    });
}

/// A borderless title bar: the name of the surface and one quiet close button.
/// Returns whether that button was clicked.
pub(crate) fn overlay_header(ui: &mut Ui, tokens: &Tokens, title: &str, close_hint: &str) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        overlay_title(ui, tokens, title);
        if !close_hint.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = icon_button(ui, tokens, icons::close)
                    .on_hover_text(close_hint)
                    .clicked();
            });
        }
    });
    close
}

/// The shared modal window: no egui title bar, the floating overlay surface,
/// centered, and clamped so a narrow window keeps it on screen.
pub(crate) fn overlay_dialog<R>(
    ctx: &egui::Context,
    tokens: &Tokens,
    id: &str,
    title: &str,
    close_hint: &str,
    width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<(R, bool)> {
    let control = &tokens.control;
    let max_width = (ctx.screen_rect().width() - 2.0 * (control.space_xl + control.space_lg))
        .max(control.space_xl * 8.0);
    egui::Window::new(title)
        .id(egui::Id::new(id))
        .title_bar(false)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(style::overlay_frame(tokens, control.space_xl))
        .show(ctx, |ui| {
            let width = width.min(max_width);
            ui.set_width(width);
            let close = overlay_header(ui, tokens, title, close_hint);
            ui.add_space(control.space_md);
            let result = add_contents(ui);
            (result, close)
        })
        .and_then(|inner| inner.inner)
}

/// A hairline and the right-aligned actions that close every dialog.
pub(crate) fn dialog_footer(ui: &mut Ui, tokens: &Tokens, buttons: impl FnOnce(&mut Ui)) {
    let control = &tokens.control;
    ui.add_space(control.space_lg);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control.border_width),
        Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, Rounding::ZERO, style::color(tokens.colors.border));
    ui.add_space(control.space_md);
    button_row(ui, tokens, buttons);
}

/// Secondary explanatory copy inside a dialog.
pub(crate) fn dialog_copy(ui: &mut Ui, tokens: &Tokens, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(FontId::proportional(tokens.typography.ui))
                .color(style::color(tokens.colors.text_secondary)),
        )
        .wrap(),
    );
}

/// A quiet input surface shared by the find bar, folder search and palette:
/// a tinted field without an outline until it owns the keyboard.
pub(crate) struct TextInputOptions<'a> {
    pub(crate) id: &'a str,
    pub(crate) hint: &'a str,
    pub(crate) width: f32,
    pub(crate) font_size: f32,
    pub(crate) leading: Option<fn(&Painter, Pos2, Color32)>,
}

pub(crate) fn text_input(
    ui: &mut Ui,
    tokens: &Tokens,
    text: &mut String,
    options: TextInputOptions<'_>,
) -> Response {
    let TextInputOptions {
        id,
        hint,
        width,
        font_size,
        leading,
    } = options;
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let mut response = None;
    let output = egui::Frame::none()
        .fill(style::inset(tokens))
        .stroke(Stroke::new(
            control.border_width,
            style::color(colors.border),
        ))
        .rounding(Rounding::same(control.radius_small))
        .inner_margin(egui::Margin::symmetric(control.space_md, control.space_xs))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                if let Some(icon) = leading {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(control.space_lg, typography.body),
                        Sense::hover(),
                    );
                    icon(ui.painter(), rect.center(), style::color(colors.text_muted));
                }
                let field = ui.add(
                    egui::TextEdit::singleline(text)
                        .id(egui::Id::new(id))
                        .frame(false)
                        .desired_width(ui.available_width())
                        .hint_text(hint)
                        .font(FontId::proportional(font_size))
                        .margin(egui::Margin::symmetric(0.0, control.space_xs)),
                );
                response = Some(field);
            });
        });
    let focused = response.as_ref().is_some_and(Response::has_focus);
    if focused {
        ui.painter().rect_stroke(
            output.response.rect,
            Rounding::same(control.radius_small),
            Stroke::new(control.focus_ring_width, style::color(colors.focus_ring)),
        );
    }
    response.expect("the input is always drawn")
}

/// One side of a segmented control. The selected segment gets an elevated
/// surface pill with a hairline border and bold text; unselected stays quiet.
pub(crate) fn choice_button(
    ui: &mut Ui,
    tokens: &Tokens,
    label: &str,
    selected: bool,
    width: f32,
    height: f32,
) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width.max(control.hit_min), height),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let enabled = ui.is_enabled();
    let label_owned = label.to_owned();
    response.widget_info(move || {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            enabled,
            selected,
            &label_owned,
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let rounding = Rounding::same(control.radius_small);
    let selected_t = style::motion(ui.ctx(), response.id.with("selected"), selected, tokens);
    let hover_t = style::motion(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered() && !selected,
        tokens,
    );
    if selected_t > 0.0 {
        ui.painter()
            .rect_filled(rect, rounding, style::fade(colors.overlay, selected_t));
        ui.painter().rect_stroke(
            rect,
            rounding,
            Stroke::new(control.border_width, style::fade(colors.border, selected_t)),
        );
    }
    if hover_t > 0.0 {
        ui.painter()
            .rect_filled(rect, rounding, style::fade(colors.border, hover_t));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            rounding,
            Stroke::new(1.5_f32, style::color(colors.accent)),
        );
    }
    let family = if selected {
        FontFamily::Name(fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let color = style::blend(colors.text_secondary, colors.text, selected_t.max(hover_t));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(typography.ui, family),
        color,
    );
    response
}

fn segmented_inner(
    ui: &mut Ui,
    tokens: &Tokens,
    labels: &[&str],
    selected: usize,
    margin: f32,
    height: f32,
) -> Option<usize> {
    let control = &tokens.control;
    let gap = 3.0;
    let width = ui.available_width() - 2.0 * margin;
    let mut clicked = None;
    egui::Frame::none()
        .fill(style::inset(tokens))
        .rounding(Rounding::same(control.radius_medium))
        .inner_margin(egui::Margin::same(margin))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.x = gap;
            ui.horizontal(|ui| {
                let count = labels.len().max(1) as f32;
                let each = (width - gap * (count - 1.0)) / count;
                ui.set_width(width);
                for (index, label) in labels.iter().enumerate() {
                    if choice_button(ui, tokens, label, index == selected, each, height).clicked() {
                        clicked = Some(index);
                    }
                }
            });
        });
    clicked
}

/// A segmented choice: equal-width options inside one rounded surface.
/// Returns the newly clicked index, if any.
pub(crate) fn segmented(
    ui: &mut Ui,
    tokens: &Tokens,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
    segmented_inner(
        ui,
        tokens,
        labels,
        selected,
        tokens.control.space_xs,
        tokens.control.button_height,
    )
}

/// Compact segmented control for the sidebar header (`Files` / `Outline`).
pub(crate) fn segmented_compact(
    ui: &mut Ui,
    tokens: &Tokens,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
    segmented_inner(
        ui,
        tokens,
        labels,
        selected,
        3.0,
        tokens.control.button_height_small - 2.0,
    )
}

/// A small keycap. Used for shortcut hints in the palette and shortcut sheet.
pub(crate) fn kbd(ui: &mut Ui, tokens: &Tokens, label: &str) {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::new(typography.caption, FontFamily::Monospace),
        style::color(colors.text_secondary),
    );
    let padding = egui::vec2(control.space_xs + 1.0, control.space_xs / 2.0);
    let (rect, _) = ui.allocate_exact_size(galley.size() + 2.0 * padding, Sense::hover());
    let rounding = Rounding::same(control.radius_small);
    let painter = ui.painter();
    painter.rect_filled(rect, rounding, style::inset(tokens));
    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(control.border_width, style::color(colors.border)),
    );
    painter.galley(
        rect.center() - galley.size() / 2.0,
        galley,
        style::color(colors.text_secondary),
    );
}

/// One saved version: age and size on the left, a quiet accent action on the
/// right. The row gets a soft wash on hover instead of a surrounding box.
pub(crate) fn version_row(
    ui: &mut Ui,
    tokens: &Tokens,
    age: &str,
    bytes: &str,
    restore: &str,
) -> bool {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(
            ui.available_width(),
            control.button_height + control.space_sm,
        ),
        Sense::hover(),
    );
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            Rounding::same(control.radius_small),
            style::inset(tokens),
        );
    }
    let inner = rect.shrink2(egui::vec2(control.space_md, 0.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.add(egui::Label::new(
        RichText::new(age)
            .font(FontId::proportional(typography.ui))
            .color(style::color(colors.text)),
    ));
    child.add_space(control.space_sm);
    child.add(egui::Label::new(
        RichText::new(bytes)
            .font(FontId::new(typography.caption, FontFamily::Monospace))
            .color(style::color(colors.text_tertiary)),
    ));
    let mut clicked = false;
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        clicked = ui
            .add(
                egui::Button::new(
                    RichText::new(restore)
                        .font(FontId::proportional(typography.ui))
                        .color(style::color(colors.accent_text)),
                )
                .frame(false),
            )
            .clicked();
    });
    clicked
}

/// One line of text cut with an ellipsis at `max_width`; no wrapping, so the
/// row can paint it itself and still know exactly where it ends.
pub(crate) fn row_text(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<egui::Galley> {
    let mut job = LayoutJob {
        wrap: TextWrapping {
            max_width: max_width.max(1.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        },
        ..Default::default()
    };
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    ui.painter().layout_job(job)
}

/// The shared selected / hovered treatment for sidebar rows: a rounded pill
/// with `accent_soft` when active and a subtle left brand bar.
pub(crate) fn row_surface(
    painter: &Painter,
    rect: Rect,
    active_t: f32,
    hover_t: f32,
    tokens: &Tokens,
) {
    let control = &tokens.control;
    let pill = rect.shrink2(egui::vec2(control.space_sm, 1.0));
    let rounding = Rounding::same(control.radius_small);
    if active_t > 0.0 {
        painter.rect_filled(
            pill,
            rounding,
            style::fade(tokens.colors.accent_soft, active_t),
        );
        let bar = Rect::from_min_max(
            egui::pos2(pill.left() + 3.0, pill.top() + 6.0),
            egui::pos2(pill.left() + 5.0, pill.bottom() - 6.0),
        );
        painter.rect_filled(
            bar,
            Rounding::same(1.0),
            style::fade(tokens.colors.accent, active_t),
        );
    }
    if hover_t > 0.0 {
        painter.rect_filled(
            pill,
            rounding,
            style::fade(tokens.colors.surface_alt, hover_t),
        );
    }
}

/// The width of the centered reading column that holds the document page.
pub(crate) fn page_width(area_width: f32, tokens: &Tokens) -> f32 {
    (area_width - 2.0 * tokens.control.space_lg)
        .max(1.0)
        .min(tokens.layout.content_max_width)
}

/// The centered reading column within `area`, full height and without gutters.
pub(crate) fn page_column(area: Rect, tokens: &Tokens) -> Rect {
    let width = page_width(area.width(), tokens);
    Rect::from_min_size(
        egui::pos2(area.center().x - width / 2.0, area.top()),
        egui::vec2(width, area.height()),
    )
}

/// An open document tab on a quiet rounded pill, with a centered short brand
/// indicator when active and a close button that strengthens on hover.
pub(crate) fn document_tab(
    ui: &mut Ui,
    label: &str,
    close_label: &str,
    selected: bool,
    dirty: bool,
    tokens: &Tokens,
) -> Chip {
    let (control, colors, typography, layout) = (
        &tokens.control,
        &tokens.colors,
        &tokens.typography,
        &tokens.layout,
    );
    let family = if selected {
        FontFamily::Name(fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let dot = if dirty {
        typography.caption / 2.0 + control.space_xs
    } else {
        0.0
    };
    let close_width = 24.0;
    let left_pad = control.space_md;
    let max_text = (layout.tab_max_width - left_pad - dot - close_width).max(control.space_lg);
    let probe = row_text(
        ui,
        label,
        FontId::new(typography.ui, family.clone()),
        Color32::PLACEHOLDER,
        max_text,
    );
    let text_width = probe.size().x;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(left_pad + text_width + dot + close_width, layout.tab_height),
        Sense::click_and_drag(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut close = None;
    if !ui.is_rect_visible(rect) {
        return Chip { response, close };
    }

    let tab_hovered = response.hovered();
    let active_t = style::motion(ui.ctx(), response.id.with("active"), selected, tokens);
    let hover_t = style::motion(
        ui.ctx(),
        response.id.with("hover"),
        tab_hovered && !selected,
        tokens,
    );
    let text_color = style::blend(colors.text_secondary, colors.text, active_t.max(hover_t));
    let text = row_text(
        ui,
        label,
        FontId::new(typography.ui, family),
        text_color,
        max_text,
    );
    let tab_rect = rect.shrink2(egui::vec2(control.space_xs * 0.5, control.space_xs));
    let rounding = Rounding::same(control.radius_small);
    let painter = ui.painter();
    if hover_t > 0.0 {
        painter.rect_filled(tab_rect, rounding, style::fade(colors.surface_alt, hover_t));
    }
    if active_t > 0.0 {
        painter.rect_filled(tab_rect, rounding, style::fade(colors.overlay, active_t));
        painter.rect_stroke(
            tab_rect,
            rounding,
            Stroke::new(control.border_width, style::fade(colors.border, active_t)),
        );
        let indicator_w = 24.0_f32.min((tab_rect.width() - 20.0).max(12.0));
        let indicator = Rect::from_center_size(
            egui::pos2(tab_rect.center().x, tab_rect.bottom() - 2.0),
            egui::vec2(indicator_w, 2.0),
        );
        painter.rect_filled(
            indicator,
            Rounding::same(1.0),
            style::fade(colors.accent, active_t),
        );
    }
    let text_pos = egui::pos2(
        tab_rect.left() + left_pad,
        rect.center().y - text.size().y / 2.0,
    );
    let elided = text.elided;
    painter.galley(text_pos, text, text_color);
    if dirty {
        let radius = typography.caption / 4.0;
        painter.circle_filled(
            egui::pos2(
                text_pos.x + text_width + control.space_xs + radius,
                rect.center().y,
            ),
            radius,
            style::color(colors.accent),
        );
    }
    let close_rect = Rect::from_min_size(
        egui::pos2(text_pos.x + text_width + dot, tab_rect.top()),
        egui::vec2(close_width, tab_rect.height()),
    );
    let close_response = ui.interact(close_rect, response.id.with("close"), Sense::click());
    let close_response = close_response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let enabled = ui.is_enabled();
    let tab_label_owned = label.to_owned();
    let close_a11y = format!("{close_label}: {label}");
    response.widget_info(move || {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            enabled,
            selected,
            &tab_label_owned,
        )
    });
    close_response.widget_info(move || {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &close_a11y)
    });
    let close_hovered = close_response.hovered();
    if close_hovered {
        let hit = Rect::from_center_size(close_rect.center(), egui::vec2(20.0, 20.0));
        painter.rect_filled(hit, Rounding::same(4.0), style::color(colors.accent_soft));
        icons::close(
            painter,
            close_rect.center(),
            style::color(colors.accent_text),
        );
    } else if tab_hovered || selected {
        let icon_color = style::color(if tab_hovered {
            colors.text_secondary
        } else {
            colors.text_muted
        });
        icons::close(painter, close_rect.center(), icon_color);
    }
    close = Some(close_response);
    let response = if elided {
        response.on_hover_text(label.to_owned())
    } else {
        response
    };
    Chip { response, close }
}

/// A `hit_min` square hit area around a unified 1.5px vector icon.
pub(crate) fn icon_button(
    ui: &mut Ui,
    tokens: &Tokens,
    icon: fn(&Painter, Pos2, Color32),
) -> Response {
    let control = &tokens.control;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(control.hit_min, control.hit_min), Sense::click());
    let hover_t = style::motion(ui.ctx(), response.id, response.hovered(), tokens);
    if hover_t > 0.0 {
        let inset = if tokens.colors.bg.luminance() < 0.5 {
            tokens.colors.border
        } else {
            tokens.colors.surface_alt
        };
        ui.painter()
            .rect_filled(rect, control.radius_small, style::fade(inset, hover_t));
    }
    let color = style::blend(tokens.colors.text_secondary, tokens.colors.text, hover_t);
    icon(ui.painter(), rect.center(), color);
    response
}

/// The window controls of a frameless window. They sit at the end of the
/// menu bar, so the window keeps the row the system title bar used to take.
pub(crate) fn window_buttons(ui: &mut Ui, tokens: &Tokens, maximized: bool) {
    let colors = &tokens.colors;
    let width = tokens.layout.window_button_width;
    let height = ui.available_height();
    // The marks carry the ink of the interface's own letters.
    let ink = style::color(colors.text);

    // The row runs right to left, so the close button is allocated first.
    let (rect, close) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let over_close = style::motion(ui.ctx(), close.id.with("hover"), close.hovered(), tokens);
    if over_close > 0.0 {
        ui.painter()
            .rect_filled(rect, Rounding::ZERO, style::fade(colors.error, over_close));
    }
    icons::close_window(
        ui.painter(),
        rect.center(),
        style::blend(colors.text, colors.on_accent, over_close),
    );
    if close.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }

    let (rect, toggle) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let over_toggle = style::motion(ui.ctx(), toggle.id.with("hover"), toggle.hovered(), tokens);
    if over_toggle > 0.0 {
        ui.painter().rect_filled(
            rect,
            Rounding::ZERO,
            style::fade(colors.surface_alt, over_toggle),
        );
    }
    let surface = colors
        .surface
        .mix(colors.surface_alt, over_toggle.clamp(0.0, 1.0));
    if maximized {
        icons::restore(ui.painter(), rect.center(), ink, style::color(surface));
    } else {
        icons::maximize(ui.painter(), rect.center(), ink);
    }
    if toggle.clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }

    let (rect, minimize) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let over_minimize = style::motion(
        ui.ctx(),
        minimize.id.with("hover"),
        minimize.hovered(),
        tokens,
    );
    if over_minimize > 0.0 {
        ui.painter().rect_filled(
            rect,
            Rounding::ZERO,
            style::fade(colors.surface_alt, over_minimize),
        );
    }
    icons::minimize(ui.painter(), rect.center(), ink);
    if minimize.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// One file-tree row: a disclosure chevron + folder icon, or a file icon.
pub(crate) fn tree_row(
    ui: &mut Ui,
    entry: &TreeEntry,
    selected: bool,
    tokens: &Tokens,
) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control.button_height_small),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hovered = response.hovered();
    let hover_t = style::motion(
        ui.ctx(),
        response.id.with("hover"),
        hovered && !selected,
        tokens,
    );
    let active_t = style::motion(ui.ctx(), response.id.with("active"), selected, tokens);
    let painter = ui.painter();
    row_surface(painter, rect, active_t, hover_t, tokens);
    let base_x = rect.left() + control.space_lg + entry.depth as f32 * control.space_md;
    let cy = rect.center().y;
    let ink = colors
        .text_secondary
        .mix(colors.text, hover_t)
        .mix(colors.accent_text, active_t);
    let icon_color = style::color(ink);
    let text_left = if entry.dir {
        let chevron_color = style::color(colors.text_muted.mix(colors.text_secondary, hover_t));
        icons::chevron_disclosure(
            painter,
            egui::pos2(base_x, cy),
            entry.expanded,
            chevron_color,
        );
        let folder_pos = egui::pos2(base_x + control.space_md, cy);
        icons::folder(painter, folder_pos, entry.expanded, icon_color);
        folder_pos.x + control.space_md
    } else {
        let markdown = entry
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                matches!(extension.to_ascii_lowercase().as_str(), "md" | "markdown")
            });
        let accent = style::color(if selected {
            colors.accent_text
        } else {
            colors.accent
        });
        let file_pos = egui::pos2(base_x + control.space_md, cy);
        icons::file(painter, file_pos, icon_color, markdown.then_some(accent));
        file_pos.x + control.space_md
    };
    let name = entry
        .path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let enabled = ui.is_enabled();
    let name_owned = name.clone().into_owned();
    response.widget_info(move || {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            enabled,
            selected,
            &name_owned,
        )
    });
    let text_color = style::color(ink);
    let family = if selected {
        FontFamily::Name(fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let galley = row_text(
        ui,
        &name,
        FontId::new(typography.ui, family),
        text_color,
        rect.right() - control.space_lg - text_left,
    );
    let elided = galley.elided;
    painter.galley(
        egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
        galley,
        text_color,
    );
    if elided {
        response.on_hover_text(name.into_owned())
    } else {
        response
    }
}

/// One outline row: just the heading, stepped in by its level. Weight and ink
/// carry the hierarchy; selection gets a rounded brand wash and left bar.
pub(crate) fn outline_row(
    ui: &mut Ui,
    heading: &Heading,
    tokens: &Tokens,
    active: bool,
) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control.button_height_small),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let enabled = ui.is_enabled();
    let title_owned = heading.title.clone();
    response.widget_info(move || {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            enabled,
            active,
            &title_owned,
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hovered = response.hovered();
    let hover_t = style::motion(
        ui.ctx(),
        response.id.with("hover"),
        hovered && !active,
        tokens,
    );
    let active_t = style::motion(ui.ctx(), response.id.with("active"), active, tokens);
    let painter = ui.painter();
    row_surface(painter, rect, active_t, hover_t, tokens);
    let level = heading.level.max(1);
    // Each level steps further in, so the shape of the document reads.
    let indent = control.space_lg
        + control.space_xs
        + usize::from(level.saturating_sub(1)) as f32 * control.space_md;
    let text_left = rect.left() + indent;
    let bold = active || level == 1;
    let family = if bold {
        FontFamily::Name(fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let (size, base) = if active {
        (typography.ui, colors.accent_text)
    } else if level == 1 {
        (typography.ui, colors.text)
    } else if level == 2 {
        (typography.ui, colors.text_secondary)
    } else {
        (typography.caption, colors.text_tertiary)
    };
    let color = style::color(
        base.mix(colors.text, hover_t)
            .mix(colors.accent_text, active_t),
    );
    let galley = row_text(
        ui,
        heading.title.as_str(),
        FontId::new(size, family),
        color,
        rect.right() - control.space_lg - text_left,
    );
    let elided = galley.elided;
    painter.galley(
        egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    if elided {
        response.on_hover_text(heading.title.clone())
    } else {
        response
    }
}
