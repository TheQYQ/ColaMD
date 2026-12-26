//! Design tokens mapped onto an `egui::Style`. Widgets never carry a color or
//! size of their own: they read `ui.visuals()`, `ui.spacing()` or the text
//! styles, all of which are set here.

use eframe::egui::{
    self, Color32, FontFamily, FontId, Frame, Margin, Response, Rounding, Stroke, Style, TextStyle,
    Theme, Ui, Visuals, WidgetText,
};
use sodamd_theme::{Rgba8, Tokens};

use super::fonts::BOLD;

/// Token color as egui understands it (unmultiplied alpha).
pub fn color(c: Rgba8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

/// A token color blended toward another, for hover and selection fades.
pub fn blend(from: Rgba8, to: Rgba8, t: f32) -> Color32 {
    color(from.mix(to, t.clamp(0.0, 1.0)))
}

/// A token color with its alpha scaled by an animation progress.
pub fn fade(c: Rgba8, t: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r,
        c.g,
        c.b,
        (c.a as f32 * t.clamp(0.0, 1.0)).round() as u8,
    )
}

/// An egui color with its alpha scaled by an animation progress.
pub fn fade_color(c: Color32, t: f32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (a as f32 * t.clamp(0.0, 1.0)).round() as u8)
}

/// A smooth 0..1 hover/focus transition driven by egui's animation manager.
/// The id must be stable for the widget across frames.
pub fn motion(ctx: &egui::Context, id: egui::Id, active: bool, tokens: &Tokens) -> f32 {
    ctx.animate_bool_with_time_and_easing(
        id.with("motion"),
        active,
        tokens.motion.fast,
        egui::emath::easing::cubic_out,
    )
}

/// The one action a dialog or page is about. It carries the brand accent, so
/// the app's colour is where the user acts, not only where something is
/// selected; the darker `error` keeps the alert meaning to itself.
pub fn primary_button(
    ui: &mut Ui,
    tokens: &Tokens,
    text: impl Into<WidgetText>,
    min_size: egui::Vec2,
) -> Response {
    let c = &tokens.colors;
    // Swapped for this button only.
    let plain = ui.visuals().clone();
    let widgets = &mut ui.visuals_mut().widgets;
    for (state, fill) in [
        (&mut widgets.inactive, c.accent_fill),
        (&mut widgets.hovered, c.accent_fill_hover),
        (&mut widgets.active, c.accent_fill_active),
    ] {
        state.weak_bg_fill = color(fill);
        state.bg_fill = color(fill);
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0_f32, color(c.on_accent));
    }
    let response = ui.add(egui::Button::new(text).min_size(min_size));
    *ui.visuals_mut() = plain;
    response
}

/// A destructive confirmation button filled with the error color.
pub fn danger_button(
    ui: &mut Ui,
    tokens: &Tokens,
    text: impl Into<WidgetText>,
    min_size: egui::Vec2,
) -> Response {
    let c = &tokens.colors;
    let base = color(c.error_text);
    let plain = ui.visuals().clone();
    let widgets = &mut ui.visuals_mut().widgets;
    for (state, fill) in [
        (&mut widgets.inactive, base),
        (&mut widgets.hovered, base.linear_multiply(0.9)),
        (&mut widgets.active, base.linear_multiply(0.8)),
    ] {
        state.weak_bg_fill = fill;
        state.bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0_f32, color(c.on_accent));
    }
    let response = ui.add(egui::Button::new(text).min_size(min_size));
    *ui.visuals_mut() = plain;
    response
}

/// A button that only answers with its label: the way out of a dialog, and
/// the other half of a pair that has one primary action. It stays quiet at
/// rest, takes a tinted well on hover and deepens on press.
pub fn ghost_button(
    ui: &mut Ui,
    tokens: &Tokens,
    text: impl Into<WidgetText>,
    min_size: egui::Vec2,
) -> Response {
    let c = &tokens.colors;
    let plain = ui.visuals().clone();
    let widgets = &mut ui.visuals_mut().widgets;
    for (state, fill) in [
        (&mut widgets.inactive, None),
        (&mut widgets.hovered, Some(inset(tokens))),
        (&mut widgets.active, Some(color(c.border_strong))),
    ] {
        let fill = fill.unwrap_or(Color32::TRANSPARENT);
        state.weak_bg_fill = fill;
        state.bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0_f32, color(c.text));
    }
    let response = ui.add(egui::Button::new(text).min_size(min_size));
    *ui.visuals_mut() = plain;
    response
}

/// A button beside the primary one: a filled well with an outline, so it
/// reads as an action without competing for the eye. Hover sharpens the
/// outline and press deepens the well.
pub fn secondary_button(
    ui: &mut Ui,
    tokens: &Tokens,
    text: impl Into<WidgetText>,
    min_size: egui::Vec2,
) -> Response {
    let c = &tokens.colors;
    let plain = ui.visuals().clone();
    let widgets = &mut ui.visuals_mut().widgets;
    for (state, fill, stroke) in [
        (&mut widgets.inactive, color(c.overlay), color(c.border)),
        (
            &mut widgets.hovered,
            color(c.surface_alt),
            color(c.border_strong),
        ),
        (&mut widgets.active, color(c.border), color(c.border_strong)),
    ] {
        state.weak_bg_fill = fill;
        state.bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0_f32, stroke);
        state.fg_stroke = Stroke::new(1.0_f32, color(c.text));
    }
    let response = ui.add(egui::Button::new(text).min_size(min_size));
    *ui.visuals_mut() = plain;
    response
}

/// Fill for a field, track or hovered row sitting on a floating surface. In
/// the dark palette `surface_alt` and `overlay` are almost the same, so the
/// next neutral step (`border`) keeps wells readable without adding a token.
pub fn inset(tokens: &Tokens) -> Color32 {
    let c = &tokens.colors;
    color(if c.bg.luminance() < 0.5 {
        c.border
    } else {
        c.surface_alt
    })
}

/// Installs both appearances so switching is a single `ctx.set_theme`.
pub fn install(ctx: &egui::Context) {
    ctx.set_style_of(Theme::Light, style(&Tokens::light()));
    ctx.set_style_of(Theme::Dark, style(&Tokens::dark()));
}

/// The egui style for one appearance.
pub fn style(tokens: &Tokens) -> Style {
    let c = &tokens.colors;
    let t = &tokens.typography;
    let k = &tokens.control;
    let bold = FontFamily::Name(BOLD.into());
    let control_rounding = Rounding::same(k.radius_small);
    let border = || Stroke::new(k.border_width, color(c.border));

    let mut style = Style {
        visuals: if c.bg.luminance() < 0.5 {
            Visuals::dark()
        } else {
            Visuals::light()
        },
        ..Style::default()
    };
    style.text_styles = [
        (
            TextStyle::Small,
            FontId::new(t.caption, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(t.ui, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(t.ui, FontFamily::Proportional),
        ),
        (TextStyle::Heading, FontId::new(t.title, bold.clone())),
        (
            TextStyle::Monospace,
            FontId::new(t.code, FontFamily::Monospace),
        ),
        (TextStyle::Name("Strong".into()), FontId::new(t.ui, bold)),
    ]
    .into_iter()
    .collect();

    style.spacing.item_spacing = egui::vec2(k.space_sm, k.space_sm);
    style.spacing.button_padding = egui::vec2(k.space_md, k.space_xs);
    // Also the minimum height of buttons, menu entries and inputs.
    style.spacing.interact_size = egui::vec2(k.hit_min, k.menu_item_height);
    style.spacing.menu_margin = Margin::same(6.0);
    style.spacing.window_margin = Margin::same(k.space_lg);
    // Area fade-in and built-in widget animations share the motion token.
    style.animation_time = tokens.motion.normal;
    // A thin floating bar in the text color instead of egui's solid gray one.
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: k.space_sm,
        bar_inner_margin: k.space_xs,
        foreground_color: true,
        ..egui::style::ScrollStyle::floating()
    };

    let v = &mut style.visuals;
    // Let widget states choose their own ink; labels still fall back to `text`.
    v.override_text_color = None;
    v.panel_fill = color(c.surface);
    v.window_fill = color(c.overlay);
    v.window_stroke = border();
    v.window_rounding = Rounding::same(k.radius_large);
    v.menu_rounding = Rounding::same(k.radius_medium);
    v.faint_bg_color = color(c.surface_alt);
    v.extreme_bg_color = color(c.surface_alt);
    v.code_bg_color = color(c.code_bg);
    v.hyperlink_color = color(c.accent_text);
    v.warn_fg_color = color(c.warning_text);
    v.error_fg_color = color(c.error_text);
    v.selection.bg_fill = color(c.selection);
    v.selection.stroke = Stroke::NONE;
    v.window_shadow = shadow(tokens);
    v.popup_shadow = shadow(tokens);
    v.text_cursor.stroke = Stroke::new(k.caret_width, color(c.text));

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = color(c.surface);
    w.noninteractive.weak_bg_fill = color(c.surface);
    // egui draws the seam between two panels with this stroke, so it is the
    // hairline that separates the chrome from the canvas.
    w.noninteractive.bg_stroke = Stroke::new(k.border_width, color(c.divider));
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, color(c.text));
    w.noninteractive.rounding = control_rounding;
    w.inactive.bg_fill = color(c.surface_alt);
    w.inactive.weak_bg_fill = color(c.surface_alt);
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0_f32, color(c.text));
    w.inactive.rounding = control_rounding;
    w.hovered.weak_bg_fill = color(c.surface_alt);
    w.hovered.bg_fill = color(c.surface_alt);
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.0_f32, color(c.text));
    w.hovered.rounding = control_rounding;
    w.active.weak_bg_fill = color(c.border);
    w.active.bg_fill = color(c.border);
    w.active.bg_stroke = Stroke::NONE;
    w.active.fg_stroke = Stroke::new(1.0_f32, color(c.text));
    w.active.rounding = control_rounding;
    w.open = w.hovered;

    style
}

/// Soft, warm elevation shared by popups and dialogs.
pub fn shadow(tokens: &Tokens) -> egui::Shadow {
    let c = &tokens.colors;
    let mut shadow = egui::Shadow::NONE;
    shadow.offset = egui::vec2(0.0, c.shadow_offset);
    shadow.blur = c.shadow_blur;
    shadow.color = color(c.shadow);
    shadow
}

/// Ultra-light ambient shadow for the floating document sheet.
pub fn paper_shadow(tokens: &Tokens) -> egui::Shadow {
    let dark = tokens.colors.bg.luminance() < 0.5;
    let tint = if dark {
        Rgba8::hex_alpha(0x000000, 56)
    } else {
        Rgba8::hex_alpha(0x1F2328, 10)
    };
    egui::Shadow {
        offset: egui::vec2(0.0, 1.0),
        blur: if dark { 12.0 } else { 6.0 },
        spread: 0.0,
        color: color(tint),
    }
}

/// The one floating surface used by dialogs, the command palette and the
/// find bar. `padding` lets compact bars sit closer to their edges while
/// dialogs keep the same generous inset.
pub fn overlay_frame(tokens: &Tokens, padding: f32) -> Frame {
    let control = &tokens.control;
    Frame::none()
        .fill(color(tokens.colors.overlay))
        .stroke(Stroke::new(
            control.border_width,
            color(tokens.colors.border),
        ))
        .rounding(Rounding::same(control.radius_large))
        .inner_margin(Margin::same(padding))
        .shadow(shadow(tokens))
}
