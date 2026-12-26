//! The modal dialogs the shell shows above the page.
//!
//! Every dialog is one function here: it draws its own surface and answers
//! with a decision. `Shell::dialogs` only decides which one is open and in
//! what order they stack.

use eframe::egui::{self, Align, FontFamily, FontId, Key, Layout, Modifiers, RichText, Sense, Ui};
use sodamd_theme::Tokens;

use super::widgets::{
    TextInputOptions, dialog_copy, dialog_footer, kbd, overlay_dialog, search_result_row,
    segmented, text_input, version_row,
};
use super::{
    Decision, FONT_SIZE_RANGE, Pending, Shell, TREE_INPUT_ID, TreeEdit, editor, fonts, icons, size,
    style, tabs, time_ago,
};
use crate::i18n::{Lang, strings};

/// Draws every open dialog. `escape` is the frame's Escape press, which every
/// dialog but the unsaved prompt treats as "cancel".
///
/// The recovery prompt is drawn last, after the overlay windows, so it stays
/// on top of them.
pub fn show(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    unsaved_prompt(shell, ctx, tokens, escape);
    error(shell, ctx, tokens, escape);
    conflict(shell, ctx, tokens, escape);
    about(shell, ctx, tokens, escape);
    shortcuts(shell, ctx, tokens, escape);
    settings(shell, ctx, tokens, escape);
    tree_edit(shell, ctx, tokens, escape);
    tree_delete(shell, ctx, tokens, escape);
    asset_cleanup(shell, ctx, tokens, escape);
}

/// The document has unsaved changes and something wants to close it.
fn unsaved_prompt(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, _escape: bool) {
    let s = strings(shell.lang);
    let Some(index) = shell.prompted() else {
        return;
    };
    // Escape answers "cancel".
    let mut decision = ctx
        .input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        .then_some(Decision::Cancel);
    let name = shell.tabs[index].name(s.untitled).to_owned();
    let shown = overlay_dialog(
        ctx,
        tokens,
        "unsaved changes",
        s.unsaved_title,
        s.close,
        tokens.layout.sidebar_width * 1.6,
        |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(name.as_str())
                        .font(FontId::new(
                            tokens.typography.body,
                            FontFamily::Name(fonts::BOLD.into()),
                        ))
                        .color(style::color(tokens.colors.text)),
                )
                .truncate(),
            )
            .on_hover_text(name.clone());
            ui.add_space(tokens.control.space_xs);
            dialog_copy(ui, tokens, s.unsaved_body);
            dialog_footer(ui, tokens, |ui| {
                if style::primary_button(ui, tokens, s.save, egui::Vec2::ZERO).clicked() {
                    decision = Some(Decision::Save);
                }
                if style::secondary_button(ui, tokens, s.dont_save, egui::Vec2::ZERO).clicked() {
                    decision = Some(Decision::Discard);
                }
                if style::ghost_button(ui, tokens, s.cancel, egui::Vec2::ZERO).clicked() {
                    decision = Some(Decision::Cancel);
                }
            });
        },
    );
    if shown.is_some_and(|(_, closed)| closed) {
        decision = Some(Decision::Cancel);
    }
    match decision {
        Some(Decision::Cancel) => {
            shell.prompt = None;
            shell.discarded_prompt_tabs.clear();
        }
        Some(Decision::Discard) => {
            let id = shell.tabs[index].id;
            match shell.prompt {
                Some(Pending::Close(_))
                | Some(Pending::CloseOthers { .. })
                | Some(Pending::Reload(_)) => shell.resolve_prompt(ctx),
                Some(Pending::Quit) | Some(Pending::Delete(_)) => {
                    // Keep the tab dirty: if the remaining flow is cancelled
                    // or fails, its edits must still be treated as unsaved.
                    shell.discarded_prompt_tabs.insert(id);
                    shell.resolve_prompt(ctx);
                }
                None => {}
            }
        }
        Some(Decision::Save) => shell.save_prompted(ctx, index),
        None => {}
    }
}

/// A file operation failed.
fn error(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    let s = strings(shell.lang);
    let Some((path, error)) = &shell.error else {
        return;
    };
    let mut close = escape;
    let path = path.to_string_lossy().into_owned();
    let shown = overlay_dialog(
        ctx,
        tokens,
        "error",
        s.error_title,
        s.close,
        tokens.layout.sidebar_width * 1.6,
        |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(path.as_str())
                        .monospace()
                        .color(style::color(tokens.colors.text_secondary)),
                )
                .wrap(),
            );
            ui.add_space(tokens.control.space_xs);
            ui.add(
                egui::Label::new(
                    RichText::new(error.as_str())
                        .font(FontId::proportional(tokens.typography.ui))
                        .color(style::color(tokens.colors.error_text)),
                )
                .wrap(),
            );
            dialog_footer(ui, tokens, |ui| {
                if style::ghost_button(ui, tokens, s.close, egui::Vec2::ZERO).clicked() {
                    close = true;
                }
            });
        },
    );
    if shown.is_some_and(|(_, closed)| closed) {
        close = true;
    }
    if close {
        shell.error = None;
    }
}

/// The file changed on disk while its tab held unsaved edits.
///
/// Reload and Keep mine are the only ways out: Escape and the title-bar close
/// button are ignored so neither can silently pick "keep mine" by accident.
fn conflict(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, _escape: bool) {
    let s = strings(shell.lang);
    // A failed reload keeps the conflict pending; show its error first so
    // the user can dismiss it before choosing again.
    if shell.error.is_some() {
        return;
    }
    let Some(path) = shell.conflict.clone() else {
        return;
    };
    let (mut reload, mut keep) = (false, false);
    let _ = overlay_dialog(
        ctx,
        tokens,
        "file conflict",
        s.conflict_title,
        "",
        tokens.layout.sidebar_width * 1.7,
        |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(path.to_string_lossy().into_owned())
                        .monospace()
                        .color(style::color(tokens.colors.text_secondary)),
                )
                .wrap(),
            );
            ui.add_space(tokens.control.space_xs);
            dialog_copy(ui, tokens, s.conflict_body);
            dialog_footer(ui, tokens, |ui| {
                if style::primary_button(ui, tokens, s.reload, egui::Vec2::ZERO).clicked() {
                    reload = true;
                }
                if style::secondary_button(ui, tokens, s.keep_mine, egui::Vec2::ZERO).clicked() {
                    keep = true;
                }
            });
        },
    );
    if reload || keep {
        shell.conflict = None;
        if let Some(index) = shell
            .tabs
            .iter()
            .position(|tab| tab.path.as_deref() == Some(path.as_path()))
        {
            if reload {
                if !shell.reload(index, ctx) {
                    // Keep the conflict so autosave stays blocked and the
                    // user can retry after the error is dismissed.
                    shell.conflict = Some(path);
                    return;
                }
            } else {
                // Keep the edits; watch for the next change.
                shell.tabs[index].rearm();
            }
        }
        shell.promote_next_conflict();
    }
}

/// The about box: the brand mark, the version and the tagline.
fn about(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    let s = strings(shell.lang);
    if !shell.about {
        return;
    }
    let mut close = escape;
    let shown = overlay_dialog(
        ctx,
        tokens,
        "about",
        s.item_about,
        s.close,
        tokens.layout.sidebar_width * 1.5,
        |ui| {
            ui.add_space(tokens.control.space_xs);
            ui.vertical_centered(|ui| {
                let side = tokens.control.space_xl * 2.25;
                let (mark, _) = ui.allocate_exact_size(egui::vec2(side, side), Sense::hover());
                icons::brand_mark(ui.painter(), mark, tokens);
                ui.add_space(tokens.control.space_md);
                ui.label(
                    RichText::new(s.about_title)
                        .font(FontId::new(
                            tokens.typography.h2,
                            FontFamily::Name(fonts::BOLD.into()),
                        ))
                        .color(style::color(tokens.colors.text)),
                );
                ui.add_space(tokens.control.space_xs);
                ui.label(
                    RichText::new(s.about_subtitle)
                        .font(FontId::proportional(tokens.typography.ui))
                        .color(style::color(tokens.colors.text_secondary)),
                );
                ui.add_space(tokens.control.space_lg);
                ui.add(
                    egui::Label::new(
                        RichText::new(s.about_tagline)
                            .font(FontId::proportional(tokens.typography.body))
                            .color(style::color(tokens.colors.text_secondary)),
                    )
                    .wrap(),
                );
                ui.add_space(tokens.control.space_sm);
                ui.label(
                    RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                        .font(FontId::monospace(tokens.typography.caption))
                        .color(style::color(tokens.colors.text_tertiary)),
                );
            });
            dialog_footer(ui, tokens, |ui| {
                if style::ghost_button(ui, tokens, s.close, egui::Vec2::ZERO).clicked() {
                    close = true;
                }
            });
        },
    );
    if shown.is_some_and(|(_, closed)| closed) {
        close = true;
    }
    if close {
        shell.about = false;
    }
}

/// The shortcut sheet.
fn shortcuts(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    let s = strings(shell.lang);
    if !shell.shortcuts_help {
        return;
    }
    let mut close = escape;
    let list_max_height = (ctx.screen_rect().height()
        - tokens.control.space_xl * 5.0
        - tokens.typography.h4 * 2.0
        - tokens.control.button_height)
        .max(tokens.control.space_xl * 6.0);
    let shown = overlay_dialog(
        ctx,
        tokens,
        "shortcuts",
        s.item_shortcuts,
        s.close,
        tokens.layout.sidebar_width * 2.2,
        |ui| {
            let left = [
                ShortcutRow::Section(s.menu_file),
                ShortcutRow::Action(s.new_file, "Ctrl+N"),
                ShortcutRow::Action(s.open_file, "Ctrl+O"),
                ShortcutRow::Action(s.save, "Ctrl+S"),
                ShortcutRow::Action(s.item_save_as, "Ctrl+Shift+S"),
                ShortcutRow::Action(s.item_export_html, "Ctrl+Shift+E"),
                ShortcutRow::Action(s.item_export_pdf, ""),
                ShortcutRow::Action(s.item_print, "Ctrl+Shift+Alt+P"),
                ShortcutRow::Action(s.item_close_tab, "Ctrl+W"),
                ShortcutRow::Action(s.item_next_tab, "Ctrl+Tab"),
                ShortcutRow::Action(s.item_prev_tab, "Ctrl+Shift+Tab"),
                ShortcutRow::Action(s.settings, "Ctrl+,"),
                ShortcutRow::Section(s.menu_edit),
                ShortcutRow::Action(s.item_find, "Ctrl+F"),
                ShortcutRow::Action(s.replace, "Ctrl+H"),
                ShortcutRow::Action(s.item_search_folder, "Ctrl+Shift+F"),
                ShortcutRow::Action(s.command_palette, "Ctrl+Shift+P"),
                ShortcutRow::Action(s.item_undo, "Ctrl+Z"),
                ShortcutRow::Action(s.item_redo, "Ctrl+Y"),
            ];
            let right = [
                ShortcutRow::Section(s.menu_paragraph),
                ShortcutRow::Action(s.item_indent, "Ctrl+]"),
                ShortcutRow::Action(s.item_outdent, "Ctrl+["),
                ShortcutRow::Action(s.item_math_block, "Ctrl+Shift+M"),
                ShortcutRow::Section(s.menu_format),
                ShortcutRow::Action(s.item_bold, "Ctrl+B"),
                ShortcutRow::Action(s.item_italic, "Ctrl+I"),
                ShortcutRow::Action(s.item_link, "Ctrl+K"),
                ShortcutRow::Section(s.menu_view),
                ShortcutRow::Action(s.item_toggle_sidebar, "Ctrl+Shift+B"),
                ShortcutRow::Action(s.item_source_mode, "Ctrl+/"),
                ShortcutRow::Action(s.item_zoom_in, "Ctrl+="),
                ShortcutRow::Action(s.item_zoom_out, "Ctrl+-"),
                ShortcutRow::Action(s.item_zoom_reset, "Ctrl+0"),
                ShortcutRow::Action(s.item_fullscreen, "F11"),
            ];
            egui::ScrollArea::vertical()
                .id_salt("shortcut list")
                .max_height(list_max_height)
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        shortcut_grid(ui, tokens, "shortcuts", &left);
                        ui.add_space(tokens.control.space_xl);
                        shortcut_grid(ui, tokens, "shortcuts right", &right);
                    });
                });
            dialog_footer(ui, tokens, |ui| {
                if style::ghost_button(ui, tokens, s.close, egui::Vec2::ZERO).clicked() {
                    close = true;
                }
            });
        },
    );
    if shown.is_some_and(|(_, closed)| closed) {
        close = true;
    }
    if close {
        shell.shortcuts_help = false;
    }
}

/// The preferences: language, theme, editor metrics and autosave.
fn settings(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    let s = strings(shell.lang);
    if !shell.settings {
        return;
    }
    let (mut lang, mut dark, mut sidebar) = (shell.lang, shell.is_dark(), shell.sidebar_visible);
    let (mut font_size, mut line_height, mut content_width) =
        (shell.font_size, shell.line_height, shell.content_width);
    let mut autosave = shell.prefs.autosave;
    let mut close = escape;
    let body_max_height = (ctx.screen_rect().height()
        - tokens.control.space_xl * 5.0
        - tokens.typography.h4 * 2.0
        - tokens.control.button_height)
        .max(tokens.control.space_xl * 6.0);
    let shown = overlay_dialog(
        ctx,
        tokens,
        "settings",
        s.settings,
        s.close,
        tokens.layout.sidebar_width * 1.65,
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("settings scroll")
                .max_height(body_max_height)
                .show(ui, |ui| {
                    settings_label(ui, tokens, s.language);
                    if let Some(index) = segmented(
                        ui,
                        tokens,
                        &[Lang::Zh.native_name(), Lang::En.native_name()],
                        usize::from(lang != Lang::Zh),
                    ) {
                        lang = if index == 0 { Lang::Zh } else { Lang::En };
                    }
                    ui.add_space(tokens.control.space_lg);
                    settings_label(ui, tokens, s.theme);
                    if let Some(index) =
                        segmented(ui, tokens, &[s.light, s.dark], usize::from(dark))
                    {
                        dark = index == 1;
                    }
                    ui.add_space(tokens.control.space_lg);
                    stepper_row(
                        ui,
                        tokens,
                        s.font_size,
                        &mut font_size,
                        FONT_SIZE_RANGE,
                        1.0,
                        0,
                    );
                    ui.add_space(tokens.control.space_lg);
                    stepper_row(
                        ui,
                        tokens,
                        s.line_height,
                        &mut line_height,
                        1.2..=2.4,
                        0.05,
                        2,
                    );
                    ui.add_space(tokens.control.space_lg);
                    stepper_row(
                        ui,
                        tokens,
                        s.page_width,
                        &mut content_width,
                        480.0..=1280.0,
                        40.0,
                        0,
                    );
                    ui.add_space(tokens.control.space_lg);
                    switch_row(ui, tokens, s.show_sidebar, &mut sidebar);
                    ui.add_space(tokens.control.space_lg);
                    switch_row(ui, tokens, s.autosave, &mut autosave);
                });
            dialog_footer(ui, tokens, |ui| {
                if style::ghost_button(ui, tokens, s.close, egui::Vec2::ZERO).clicked() {
                    close = true;
                }
            });
        },
    );
    if shown.is_some_and(|(_, closed)| closed) {
        close = true;
    }
    if lang != shell.lang {
        shell.set_lang(lang);
    }
    if dark != shell.is_dark() {
        shell.set_dark(dark);
    }
    if sidebar != shell.sidebar_visible {
        shell.set_sidebar(sidebar);
    }
    if font_size != shell.font_size {
        shell.set_font_size(font_size);
    }
    if line_height != shell.line_height {
        shell.set_line_height(line_height);
    }
    if content_width != shell.content_width {
        shell.set_content_width(content_width);
    }
    if autosave != shell.prefs.autosave {
        shell.set_autosave(autosave);
    }
    if close {
        shell.settings = false;
    }
}

/// Creating or renaming a tree entry.
fn tree_edit(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    let s = strings(shell.lang);
    let Some(edit) = &shell.tree_edit else {
        return;
    };
    let (id, title, name) = match edit {
        TreeEdit::NewFile { name, .. } => ("new file", s.item_new_file, name),
        TreeEdit::NewFolder { name, .. } => ("new folder", s.item_new_folder, name),
        TreeEdit::Rename { name, .. } => ("rename", s.item_rename, name),
    };
    let mut name = name.clone();
    let (mut commit, mut cancel) = (false, escape);
    let mut focus = shell.tree_focus;
    let shown = overlay_dialog(
        ctx,
        tokens,
        id,
        title,
        s.cancel,
        tokens.layout.sidebar_width * 1.6,
        |ui| {
            let field = text_input(
                ui,
                tokens,
                &mut name,
                TextInputOptions {
                    id: TREE_INPUT_ID,
                    hint: "",
                    width: ui.available_width() - 2.0 * tokens.control.space_md,
                    font_size: tokens.typography.ui,
                    leading: None,
                },
            );
            if focus {
                field.request_focus();
                focus = false;
            }
            if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                commit = true;
            }
            dialog_footer(ui, tokens, |ui| {
                if style::primary_button(ui, tokens, s.confirm, egui::Vec2::ZERO).clicked() {
                    commit = true;
                }
                if style::ghost_button(ui, tokens, s.cancel, egui::Vec2::ZERO).clicked() {
                    cancel = true;
                }
            });
        },
    );
    shell.tree_focus = focus;
    if shown.is_some_and(|(_, closed)| closed) {
        cancel = true;
    }
    if commit {
        if let Some(edit) = shell.tree_edit.take() {
            shell.apply_tree_edit(edit, &name);
        }
    } else if cancel {
        shell.tree_edit = None;
    } else if let Some(edit) = shell.tree_edit.as_mut() {
        match edit {
            TreeEdit::NewFile { name: current, .. }
            | TreeEdit::NewFolder { name: current, .. }
            | TreeEdit::Rename { name: current, .. } => *current = name,
        }
    }
}

/// Confirming the deletion of a tree entry.
fn tree_delete(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    let s = strings(shell.lang);
    let Some(path) = shell.tree_delete.clone() else {
        return;
    };
    let mut confirm = false;
    let mut cancel = escape;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let shown = overlay_dialog(
        ctx,
        tokens,
        "delete",
        s.item_delete,
        s.cancel,
        tokens.layout.sidebar_width * 1.6,
        |ui| {
            dialog_copy(ui, tokens, &name);
            ui.add_space(tokens.control.space_xs);
            dialog_copy(ui, tokens, s.delete_body);
            dialog_footer(ui, tokens, |ui| {
                if style::danger_button(ui, tokens, s.confirm_delete, egui::Vec2::ZERO).clicked() {
                    confirm = true;
                }
                if style::ghost_button(ui, tokens, s.cancel, egui::Vec2::ZERO).clicked() {
                    cancel = true;
                }
            });
        },
    );
    if shown.is_some_and(|(_, closed)| closed) {
        cancel = true;
    }
    if confirm {
        shell.delete_tree_path(path);
    } else if cancel {
        shell.tree_delete = None;
        shell.discarded_prompt_tabs.clear();
    }
}

/// Quarantining the images no document refers to.
fn asset_cleanup(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens, escape: bool) {
    let s = strings(shell.lang);
    let Some(plan) = shell.asset_cleanup.clone() else {
        return;
    };
    let (mut confirm, mut cancel) = (false, escape);
    let shown = overlay_dialog(
        ctx,
        tokens,
        "asset cleanup",
        s.asset_cleanup_title,
        "",
        tokens.layout.sidebar_width * 2.0,
        |ui| {
            let body = s.asset_cleanup_body(plan.orphans.len());
            dialog_copy(ui, tokens, &body);
            ui.add_space(tokens.control.space_sm);
            egui::ScrollArea::vertical()
                .id_salt("unused images")
                .max_height(tokens.layout.sidebar_width * 0.9)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = tokens.control.space_xs;
                    for path in &plan.orphans {
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        ui.add(
                            egui::Label::new(
                                RichText::new(name)
                                    .font(FontId::monospace(tokens.typography.caption))
                                    .color(style::color(tokens.colors.text_secondary)),
                            )
                            .truncate(),
                        );
                    }
                });
            ui.add_space(tokens.control.space_sm);
            dialog_copy(ui, tokens, s.asset_cleanup_hint);
            dialog_footer(ui, tokens, |ui| {
                if style::primary_button(ui, tokens, s.asset_cleanup_confirm, egui::Vec2::ZERO)
                    .clicked()
                {
                    confirm = true;
                }
                if style::secondary_button(ui, tokens, s.cancel, egui::Vec2::ZERO).clicked() {
                    cancel = true;
                }
            });
        },
    );
    if shown.is_some_and(|(_, closed)| closed) {
        cancel = true;
    }
    if confirm {
        match sodamd_fs::quarantine_images(&plan.document, &plan.orphans) {
            Ok(done) => {
                shell.export_status =
                    Some(strings(shell.lang).assets_quarantined(done.moved.len()));
            }
            Err(error) => {
                shell.error = Some((plan.document.clone(), error.to_string()));
            }
        }
        shell.asset_cleanup = None;
    } else if cancel {
        shell.asset_cleanup = None;
    }
}

/// The buffers the recovery folder still holds.
pub fn recovery(shell: &mut Shell, ctx: &egui::Context, tokens: &Tokens) {
    let s = strings(shell.lang);
    if shell.recovered.is_empty() {
        return;
    }
    let (mut restore, mut discard) = (false, false);
    overlay_dialog(
        ctx,
        tokens,
        "recovery",
        s.recovery_title,
        "",
        tokens.layout.sidebar_width * 2.0,
        |ui| {
            dialog_copy(ui, tokens, s.recovery_body);
            ui.add_space(tokens.control.space_sm);
            egui::ScrollArea::vertical()
                .id_salt("recovered files")
                .max_height(tokens.layout.sidebar_width * 0.9)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = tokens.control.space_xs;
                    for entry in &shell.recovered {
                        let name = entry.path.as_ref().map_or_else(
                            || entry.name.clone(),
                            |path| path.to_string_lossy().into_owned(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(name)
                                    .font(FontId::monospace(tokens.typography.caption))
                                    .color(style::color(tokens.colors.text_secondary)),
                            )
                            .truncate(),
                        );
                    }
                });
            dialog_footer(ui, tokens, |ui| {
                if style::primary_button(ui, tokens, s.restore, egui::Vec2::ZERO).clicked() {
                    restore = true;
                }
                if style::secondary_button(ui, tokens, s.discard, egui::Vec2::ZERO).clicked() {
                    discard = true;
                }
            });
        },
    );
    if restore {
        for entry in std::mem::take(&mut shell.recovered) {
            shell.restore(entry, ctx);
        }
        super::tabs::clear_recovered(
            &super::recovery_root(),
            &shell.recovered_files,
            shell.recovered_legacy,
        );
        shell.recovered_files.clear();
        shell.recovered_legacy = false;
    } else if discard {
        shell.recovered.clear();
        super::tabs::clear_recovered(
            &super::recovery_root(),
            &shell.recovered_files,
            shell.recovered_legacy,
        );
        shell.recovered_files.clear();
        shell.recovered_legacy = false;
    }
}

/// Small bold label above a settings control.
fn settings_label(ui: &mut Ui, tokens: &Tokens, label: &str) {
    ui.add(egui::Label::new(
        RichText::new(label)
            .font(FontId::new(
                tokens.typography.ui,
                FontFamily::Name(fonts::BOLD.into()),
            ))
            .color(style::color(tokens.colors.text)),
    ));
}

/// A settings row with its switch pushed to the trailing edge.
fn switch_row(ui: &mut Ui, tokens: &Tokens, label: &str, on: &mut bool) {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, control.button_height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add(egui::Label::new(
                RichText::new(label)
                    .font(FontId::proportional(typography.ui))
                    .color(style::color(colors.text)),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if toggle_switch(ui, tokens, label, *on).clicked() {
                    *on = !*on;
                }
            });
        },
    );
}

/// A settings row with a label and a `− value +` stepper at the trailing edge.
fn stepper_row(
    ui: &mut Ui,
    tokens: &Tokens,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    decimals: usize,
) {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, control.button_height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add(egui::Label::new(
                RichText::new(label)
                    .font(FontId::proportional(typography.ui))
                    .color(style::color(colors.text)),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let size = egui::vec2(control.hit_min, control.hit_min);
                // Steps land on clean numbers, not on float drift.
                let quantize = |value: f32| {
                    let scale = 10f32.powi(decimals as i32);
                    (value * scale).round() / scale
                };
                if style::ghost_button(ui, tokens, "+", size).clicked() {
                    *value = quantize((*value + step).min(*range.end()));
                }
                ui.add_sized(
                    [control.space_xl * 2.0, control.button_height],
                    egui::Label::new(
                        RichText::new(format!("{value:.decimals$}"))
                            .font(FontId::new(
                                typography.ui,
                                FontFamily::Name(fonts::BOLD.into()),
                            ))
                            .color(style::color(colors.text_secondary)),
                    ),
                );
                if style::ghost_button(ui, tokens, "−", size).clicked() {
                    *value = quantize((*value - step).max(*range.start()));
                }
            });
        },
    );
}

/// One row of the shortcut sheet: either a bold section title or an action.
enum ShortcutRow<'a> {
    Section(&'a str),
    Action(&'a str, &'a str),
}

/// One column of the shortcut sheet: a section name, then its actions.
fn shortcut_grid(ui: &mut Ui, tokens: &Tokens, id: &str, rows: &[ShortcutRow<'_>]) {
    let bold = FontId::new(tokens.typography.ui, FontFamily::Name(fonts::BOLD.into()));
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([tokens.control.space_xl, tokens.control.space_xs])
        .show(ui, |ui| {
            for row in rows {
                match row {
                    ShortcutRow::Section(label) => {
                        ui.label(RichText::new(*label).font(bold.clone()));
                    }
                    ShortcutRow::Action(label, keys) => {
                        ui.label(*label);
                        if keys.is_empty() {
                            ui.label(
                                RichText::new("—").color(style::color(tokens.colors.text_tertiary)),
                            );
                        } else {
                            kbd(ui, tokens, keys);
                        }
                    }
                }
                ui.end_row();
            }
        });
}

/// A compact on/off switch; the whole 40-point row is clickable.
fn toggle_switch(ui: &mut Ui, tokens: &Tokens, label: &str, on: bool) -> egui::Response {
    let control = &tokens.control;
    let track = egui::vec2(
        control.hit_min + control.space_sm,
        control.space_xl - control.space_xs,
    );
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(track.x, control.hit_min), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let enabled = ui.is_enabled();
    let label_owned = label.to_owned();
    response.widget_info(move || {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, on, &label_owned)
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let track_rect = egui::Rect::from_center_size(rect.center(), track);
    let on_t = style::motion(ui.ctx(), response.id, on, tokens);
    let color = tokens
        .colors
        .border_strong
        .mix(tokens.colors.accent_fill, on_t);
    ui.painter().rect_filled(
        track_rect,
        egui::Rounding::same(track.y / 2.0),
        style::color(color),
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            track_rect.expand(1.5),
            egui::Rounding::same(track.y / 2.0 + 1.5),
            egui::Stroke::new(1.5_f32, style::color(tokens.colors.accent)),
        );
    }
    let radius = (track.y - control.space_xs) / 2.0;
    let travel = track.x / 2.0 - track.y / 2.0;
    let x = rect.center().x + egui::lerp(-travel..=travel, on_t);
    ui.painter().circle_filled(
        egui::pos2(x, rect.center().y),
        radius,
        style::color(tokens.colors.on_accent),
    );
    response
}

// ── Overlay windows ────────────────────────────────────────────────────────

impl Shell {
    /// The folder-wide search window: query, then the hits.
    pub(crate) fn folder_search(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        if !self.search.open {
            return;
        }
        let s = strings(self.lang);
        let (mut run, mut opened, mut close) = (false, None, false);
        let shown = overlay_dialog(
            ctx,
            tokens,
            "folder search",
            s.item_search_folder,
            s.close,
            tokens.layout.sidebar_width * 2.2,
            |ui| {
                let (control, colors, typography) =
                    (&tokens.control, &tokens.colors, &tokens.typography);
                ui.horizontal(|ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let button_text_width = ui
                        .painter()
                        .layout_no_wrap(
                            s.item_find.to_owned(),
                            FontId::new(typography.ui, FontFamily::Proportional),
                            style::color(colors.on_accent),
                        )
                        .size()
                        .x;
                    let button_width =
                        (button_text_width + 2.0 * control.space_md).max(control.space_xl * 2.5);
                    let field_width =
                        (ui.available_width() - button_width - gap - 2.0 * control.space_md)
                            .max(control.hit_min * 3.0);
                    let field = text_input(
                        ui,
                        tokens,
                        &mut self.search.query,
                        TextInputOptions {
                            id: "folder search query",
                            hint: s.search_placeholder,
                            width: field_width,
                            font_size: typography.ui,
                            leading: Some(icons::search),
                        },
                    );
                    if self.search.focus {
                        field.request_focus();
                        self.search.focus = false;
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        run = true;
                        field.request_focus();
                    }
                    if style::primary_button(
                        ui,
                        tokens,
                        s.item_find,
                        egui::vec2(button_width, control.button_height),
                    )
                    .clicked()
                    {
                        run = true;
                    }
                });
                ui.add_space(control.space_sm);
                if self.search.searching {
                    ui.add_space(control.space_xl);
                    ui.vertical_centered(|ui| {
                        dialog_copy(ui, tokens, s.searching);
                    });
                    ui.add_space(control.space_xl);
                } else if self.search.query.trim().is_empty()
                    || self.search.searched.as_deref() != Some(self.search.query.trim())
                {
                    ui.add_space(control.space_xl);
                    ui.vertical_centered(|ui| {
                        dialog_copy(ui, tokens, s.folder_search_prompt);
                    });
                    ui.add_space(control.space_xl);
                } else if self.search.hits.is_empty() {
                    ui.add_space(control.space_xl);
                    ui.vertical_centered(|ui| {
                        dialog_copy(ui, tokens, s.no_results);
                    });
                    ui.add_space(control.space_xl);
                } else {
                    ui.label(
                        RichText::new(s.match_count(self.search.hits.len()))
                            .font(FontId::proportional(typography.caption))
                            .color(style::color(colors.text_tertiary)),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("folder search results")
                        .max_height(tokens.layout.sidebar_width * 1.65)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = control.space_xs;
                            for (path, line, text) in &self.search.hits {
                                let name = path.file_name().map_or_else(
                                    || String::from("?"),
                                    |name| name.to_string_lossy().into_owned(),
                                );
                                if search_result_row(ui, tokens, &name, *line, text).clicked() {
                                    opened = Some((path.clone(), *line));
                                }
                            }
                        });
                }
                dialog_footer(ui, tokens, |ui| {
                    if style::ghost_button(ui, tokens, s.close, egui::Vec2::ZERO).clicked() {
                        close = true;
                    }
                });
            },
        );
        if shown.is_some_and(|(_, closed)| closed)
            || ctx.input(|input| input.key_pressed(Key::Escape))
        {
            close = true;
        }
        if close {
            self.search.open = false;
        }
        if run {
            self.run_search();
        }
        if let Some((path, line)) = opened {
            self.search.open = false;
            self.open_file(path.clone());
            let plain = tabs::plain(&path);
            if self.active_tab().and_then(|tab| tab.path.as_deref()) == Some(plain.as_path()) {
                self.jump = Some(editor::Jump::Line(line));
            }
        }
    }

    /// The active document's saved versions, with a way back.
    pub(crate) fn versions(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        if !self.versions_open {
            return;
        }
        let s = strings(self.lang);
        let mut restore = None;
        let mut close = false;
        let shown = overlay_dialog(
            ctx,
            tokens,
            "version history",
            s.version_history,
            s.close,
            tokens.layout.sidebar_width * 1.8,
            |ui| {
                if self.versions.is_empty() {
                    ui.add_space(tokens.control.space_lg);
                    ui.vertical_centered(|ui| {
                        dialog_copy(ui, tokens, s.no_history);
                    });
                    ui.add_space(tokens.control.space_lg);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("version list")
                        .max_height(tokens.layout.sidebar_width * 1.7)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = tokens.control.space_xs;
                            for entry in &self.versions {
                                let when = time_ago(entry.timestamp, self.lang);
                                if version_row(ui, tokens, &when, &size(entry.bytes), s.restore) {
                                    restore = Some(entry.id.clone());
                                }
                            }
                        });
                }
                dialog_footer(ui, tokens, |ui| {
                    if style::ghost_button(ui, tokens, s.close, egui::Vec2::ZERO).clicked() {
                        close = true;
                    }
                });
            },
        );
        let header_closed = shown.is_some_and(|(_, closed)| closed);
        if close || header_closed || ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.versions_open = false;
        }
        if let Some(id) = restore {
            self.restore_version(&id, ctx);
        }
    }
}
