//! ColaMD's egui shell.
//!
//! It is built module by module next to the iced binary in `src/main.rs`,
//! which remains the default `colamd` until this one reaches feature parity.

mod fonts;
// The string table is shared with the iced binary; this shell grows into it
// module by module, so most entries are unread here until then.
#[path = "../../i18n.rs"]
#[allow(dead_code)]
mod i18n;
mod style;

use std::sync::Arc;

use colamd_theme::Tokens;
use eframe::egui::{
    self, Align, FontFamily, FontId, Layout, Margin, RichText, Stroke, TextStyle, Theme, UiBuilder,
    ViewportCommand,
};
use i18n::{Lang, Strings, strings};

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1040.0, 807.0])
            .with_min_inner_size([640.0, 400.0])
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "ColaMD",
        options,
        Box::new(|cc| {
            fonts::install(&cc.egui_ctx);
            style::install(&cc.egui_ctx);
            Ok(Box::new(Shell::new()) as Box<dyn eframe::App>)
        }),
    )
}

fn window_icon() -> Arc<egui::IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/icons/icon.png"
    )))
    .expect("assets/icons/icon.png is embedded, so it decodes")
    .into()
}

struct Shell {
    lang: Lang,
    dark: bool,
}

impl Shell {
    fn new() -> Self {
        let prefs = colamd_config::load();
        Self {
            lang: if prefs.lang == "zh" {
                Lang::Zh
            } else {
                Lang::En
            },
            dark: prefs.theme == "Dark",
        }
    }

    fn tokens(&self) -> Tokens {
        if self.dark {
            Tokens::dark()
        } else {
            Tokens::light()
        }
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
        let s = strings(self.lang);
        let colors = &self.tokens().colors;
        ui.menu_button(s.menu_view, |ui| {
            ui.add(egui::Label::new(
                RichText::new(s.theme)
                    .text_style(TextStyle::Small)
                    .color(style::color(colors.text_tertiary)),
            ));
            if ui.radio(!self.dark, s.light).clicked() {
                self.dark = false;
            }
            if ui.radio(self.dark, s.dark).clicked() {
                self.dark = true;
            }
        });
    }
}

impl eframe::App for Shell {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The window follows the appearance too: SetTheme is what turns the
        // system title bar dark on platforms that support it.
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        if ctx.theme() != theme {
            ctx.set_theme(theme);
            ctx.send_viewport_cmd(ViewportCommand::SetTheme(if self.dark {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            }));
        }

        let tokens = self.tokens();
        let colors = &tokens.colors;
        let control = &tokens.control;
        let frame_style = ctx.style();
        egui::TopBottomPanel::top("menubar")
            .exact_height(tokens.layout.menubar_height)
            .frame(
                egui::Frame::side_top_panel(frame_style.as_ref())
                    .fill(style::color(colors.surface))
                    .inner_margin(Margin::symmetric(control.space_sm, 0.0)),
            )
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| self.view_menu(ui));
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom(),
                    Stroke::new(control.border_width, style::color(colors.border)),
                );
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(frame_style.as_ref())
                    .fill(style::color(colors.bg))
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| empty_state(ui, &tokens, strings(self.lang)));
    }
}

/// The page shown while no document is open.
fn empty_state(ui: &mut egui::Ui, tokens: &Tokens, s: &Strings) {
    let (layout, typography, colors) = (&tokens.layout, &tokens.typography, &tokens.colors);
    // The same column the editor will use: at most `content_max_width` wide,
    // centered, with `content_pad_x` of air on both sides.
    let available = ui.available_size();
    let column = available.x.min(layout.content_max_width);
    let left = ui.min_rect().left() + (available.x - column) / 2.0 + layout.content_pad_x;
    let width = column - 2.0 * layout.content_pad_x;
    // Title line, gap, caption line: stacked in the vertical middle.
    let title = typography.h1 * typography.line_height_heading;
    let caption = typography.ui * typography.line_height_ui;
    let gap = tokens.control.space_lg;
    let height = title + gap + caption;
    let band = egui::Rect::from_min_size(
        egui::pos2(left, ui.min_rect().top() + (available.y - height) / 2.0),
        egui::vec2(width, height),
    );
    let mut page = ui.new_child(
        UiBuilder::new()
            .id_salt("empty state")
            .max_rect(band)
            .layout(Layout::top_down(Align::Center)),
    );
    page.add(egui::Label::new(RichText::new(s.about_title).font(
        FontId::new(typography.h1, FontFamily::Name(fonts::BOLD.into())),
    )));
    page.add_space(gap);
    page.add(egui::Label::new(
        RichText::new(s.empty_state_title).color(style::color(colors.text_secondary)),
    ));
}
