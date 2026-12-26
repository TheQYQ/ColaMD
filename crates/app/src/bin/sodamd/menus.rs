//! The menu bar and the menus it opens.
//!
//! Every menu item goes through `Shell::run_command`, the one place that
//! maps an application command to what it does to the buffer, so a menu and
//! the command palette can never drift apart.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, Modifiers, Response, RichText, Sense, TextStyle, Ui, Widget};

use super::{
    Command, HEADING_MARKERS, Shell, SidebarTab, ZOOM_STEP, byte_range, commands, editor, icons,
    strings, style, toggle_fullscreen,
};
use sodamd_theme::Tokens;

/// Temporary id holding the active `menu_frame`'s per-pass navigation state.
const ACTIVE_MENU_NAV: &str = "sodamd-active-menu-nav";

#[derive(Clone, Default)]
struct MenuNav {
    items: Vec<egui::Id>,
    selected: Option<usize>,
}

#[derive(Clone, Default)]
struct ActiveMenuNav {
    items: Vec<egui::Id>,
    selected: Option<usize>,
    moved: bool,
    hovered: Option<usize>,
}

/// One entry of a dropdown menu: a full-width row with a marker gutter, the
/// label and a right-aligned shortcut. Menus draw these instead of buttons so
/// every entry lines up, rows stay compact and shortcuts share one edge.
pub(crate) struct MenuRow<'a> {
    label: &'a str,
    shortcut: &'a str,
    marker: &'a str,
    checked: bool,
    active: bool,
    close_on_click: bool,
}

impl MenuRow<'_> {
    /// Puts a short glyph (`H1`, `•`, `$$`, ...) in the left gutter.
    fn marker(mut self, marker: &'static str) -> Self {
        self.marker = marker;
        self
    }

    /// Highlights the row as active (e.g. an open submenu trigger or selected slash row).
    fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Leaves the enclosing popup open when clicked.
    fn keep_open(mut self) -> Self {
        self.close_on_click = false;
        self
    }
}

impl Widget for MenuRow<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let spacing = ui.spacing().clone();
        let height = spacing.interact_size.y;
        let enabled = ui.is_enabled();
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), height), sense);
        let response = if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        let label_text = self.label.to_owned();
        let checked = self.checked;
        response.widget_info(move || {
            if checked {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    enabled,
                    checked,
                    &label_text,
                )
            } else {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &label_text)
            }
        });
        let mut is_selected = false;
        let mut scroll_now = false;
        if enabled {
            let active_id = egui::Id::new(ACTIVE_MENU_NAV);
            let hovered = response.hovered();
            ui.ctx().data_mut(|data| {
                if let Some(mut active) = data.get_temp::<ActiveMenuNav>(active_id) {
                    let my_idx = active.items.len();
                    active.items.push(response.id);
                    if active.selected == Some(my_idx) {
                        is_selected = true;
                        scroll_now = active.moved;
                    }
                    if hovered {
                        active.hovered = Some(my_idx);
                    }
                    data.insert_temp(active_id, active);
                }
            });
        }
        let highlighted =
            enabled && (response.hovered() || response.has_focus() || is_selected || self.active);
        if scroll_now {
            response.scroll_to_me(None);
        }
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let visuals = ui.visuals().clone();
        let highlight_t = ui.ctx().animate_bool_with_time_and_easing(
            response.id.with("menu-motion"),
            highlighted,
            ui.style().animation_time,
            egui::emath::easing::cubic_out,
        );
        if highlight_t > 0.0 {
            ui.painter().rect_filled(
                rect,
                visuals.widgets.hovered.rounding,
                style::fade_color(visuals.widgets.hovered.weak_bg_fill, highlight_t),
            );
        }
        let text_color = if enabled {
            visuals.widgets.inactive.fg_stroke.color
        } else {
            visuals.weak_text_color()
        };
        let muted = visuals.weak_text_color();
        let (label_font, small_font) = (
            TextStyle::Button.resolve(ui.style()),
            TextStyle::Small.resolve(ui.style()),
        );
        // Wide enough for a three-character marker (`[ ]`, `</>`, `TOC`)
        // while keeping every label on one column.
        let gutter = spacing.interact_size.y;
        let left = rect.left() + spacing.button_padding.x;
        let middle = rect.center().y;
        let painter = ui.painter();
        if self.checked {
            icons::check(painter, egui::pos2(left + gutter / 2.0, middle), text_color);
        } else if !self.marker.is_empty() {
            let marker = painter.layout_no_wrap(self.marker.to_owned(), small_font.clone(), muted);
            painter.galley(
                egui::pos2(
                    left + (gutter - marker.size().x) / 2.0,
                    middle - marker.size().y / 2.0,
                ),
                marker,
                muted,
            );
        }
        let shortcut_galley = (!self.shortcut.is_empty())
            .then(|| painter.layout_no_wrap(self.shortcut.to_owned(), small_font, muted));
        let label_right = shortcut_galley
            .as_ref()
            .map_or(rect.right() - spacing.button_padding.x, |shortcut| {
                rect.right() - spacing.button_padding.x * 2.0 - shortcut.size().x
            });
        let avail = (label_right - (left + gutter)).max(0.0);
        let mut label_job = egui::text::LayoutJob::single_section(
            self.label.to_owned(),
            egui::text::TextFormat::simple(label_font, text_color),
        );
        label_job.wrap = egui::text::TextWrapping::truncate_at_width(avail);
        let label = painter.layout_job(label_job);
        painter.galley(
            egui::pos2(left + gutter, middle - label.size().y / 2.0),
            label,
            text_color,
        );
        if let Some(shortcut) = shortcut_galley {
            painter.galley(
                egui::pos2(
                    rect.right() - spacing.button_padding.x - shortcut.size().x,
                    middle - shortcut.size().y / 2.0,
                ),
                shortcut,
                muted,
            );
        }
        if response.clicked() && self.close_on_click {
            ui.close_menu();
        }
        response
    }
}

pub(crate) fn menu_item<'a>(label: &'a str, shortcut: &'a str) -> MenuRow<'a> {
    MenuRow {
        label,
        shortcut,
        marker: "",
        checked: false,
        active: false,
        close_on_click: true,
    }
}

/// One dropdown's body: rows sit flush (each keeps its own hit area), the
/// popup has a stable width, and a menu taller than the window scrolls instead
/// of running off the screen.
fn menu_frame(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let nav_id = ui.id().with("menu-nav");
    let holder = ui.interact(
        egui::Rect::NOTHING,
        nav_id,
        Sense::focusable_noninteractive(),
    );
    let mut nav = ui
        .ctx()
        .data(|data| data.get_temp::<MenuNav>(nav_id))
        .unwrap_or_default();
    let mut moved = false;
    let mut activate = false;
    if !nav.items.is_empty() {
        let (down, up, enter) = ui.ctx().input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::ArrowDown),
                input.consume_key(Modifiers::NONE, Key::ArrowUp),
                input.key_pressed(Key::Enter) || input.key_pressed(Key::Space),
            )
        });
        if down {
            nav.selected = Some(nav.selected.map_or(0, |i| (i + 1) % nav.items.len()));
            moved = true;
        } else if up {
            nav.selected = Some(nav.selected.map_or(nav.items.len() - 1, |i| {
                (i + nav.items.len() - 1) % nav.items.len()
            }));
            moved = true;
        }
        activate = enter;
    }
    if activate
        && let Some(idx) = nav.selected
        && let Some(&row_id) = nav.items.get(idx)
    {
        // Let the targeted MenuRow's Sense::click() handle Enter/Space natively.
        ui.memory_mut(|memory| memory.request_focus(row_id));
    } else {
        ui.memory_mut(|memory| {
            if !memory.has_focus(holder.id) {
                memory.request_focus(holder.id);
            }
            memory.set_focus_lock_filter(
                holder.id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    let active_id = egui::Id::new(ACTIVE_MENU_NAV);
    let saved = ui
        .ctx()
        .data_mut(|data| data.get_temp::<ActiveMenuNav>(active_id));
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            active_id,
            ActiveMenuNav {
                items: Vec::new(),
                selected: nav.selected,
                moved,
                hovered: None,
            },
        );
    });

    let screen = ui.ctx().screen_rect();
    let width = (screen.width() / 4.0).clamp(220.0, 320.0);
    ui.set_min_width(width);
    ui.set_max_width(width);
    let height = (screen.height() - 90.0).max(200.0);
    // A popup starts as a small default Area on its first frame; without
    // growing the body the scroll area would measure against that first guess
    // and the Area would keep the same size forever.
    ui.set_max_height(ui.available_height().max(height));
    egui::ScrollArea::vertical()
        .max_height(height)
        .show(ui, add);

    let active = ui
        .ctx()
        .data_mut(|data| data.get_temp::<ActiveMenuNav>(active_id))
        .unwrap_or_default();
    if let Some(hovered) = active.hovered
        && !moved
    {
        nav.selected = Some(hovered);
    }
    nav.items = active.items;
    if nav.items.is_empty() {
        nav.selected = None;
    } else if let Some(sel) = nav.selected {
        nav.selected = Some(sel.min(nav.items.len() - 1));
    }
    ui.ctx().data_mut(|data| data.insert_temp(nav_id, nav));
    ui.ctx().data_mut(|data| match saved {
        Some(prev) => data.insert_temp(active_id, prev),
        None => data.remove::<ActiveMenuNav>(active_id),
    });
}

#[cfg(test)]
pub(crate) fn test_menu_frame(ui: &mut Ui, add: impl FnOnce(&mut Ui)) -> Option<usize> {
    let nav_id = ui.id().with("menu-nav");
    menu_frame(ui, add);
    ui.ctx()
        .data(|data| data.get_temp::<MenuNav>(nav_id))
        .and_then(|nav| nav.selected)
}

/// A group divider with its own breathing room, since rows sit flush.
pub(crate) fn menu_separator(ui: &mut Ui) {
    ui.add(egui::Separator::default().spacing(ui.spacing().interact_size.y * 0.4));
}

/// A toggling menu entry: a plain check mark in the gutter when `checked`,
/// with no box around it. Returns whether it was clicked.
fn check_item(ui: &mut Ui, checked: bool, label: &str, shortcut: &str) -> bool {
    let row = MenuRow {
        label,
        shortcut,
        marker: "",
        checked,
        active: false,
        close_on_click: true,
    };
    ui.add(row).clicked()
}

impl Shell {
    pub(crate) fn menu_bar(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        ui.menu_button(s.menu_file, |ui| {
            menu_frame(ui, |ui| self.file_menu_items(ui))
        });
        ui.menu_button(s.menu_edit, |ui| menu_frame(ui, |ui| self.edit_menu(ui)));
        ui.menu_button(s.menu_paragraph, |ui| {
            menu_frame(ui, |ui| self.paragraph_menu(ui))
        });
        ui.menu_button(s.menu_format, |ui| {
            menu_frame(ui, |ui| self.format_menu(ui))
        });
        ui.menu_button(s.menu_view, |ui| menu_frame(ui, |ui| self.view_menu(ui)));
        ui.menu_button(s.theme, |ui| menu_frame(ui, |ui| self.theme_menu(ui)));
        ui.menu_button(s.menu_help, |ui| menu_frame(ui, |ui| self.help_menu(ui)));
    }

    fn file_menu_items(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        let muted = style::color(self.tokens().colors.text_tertiary);
        let (active, tabs) = (self.active.is_some(), !self.tabs.is_empty());
        let can_cleanup = self.active_tab().is_some_and(|tab| tab.path.is_some());
        if ui.add(menu_item(s.item_new_file, "Ctrl+N")).clicked() {
            self.new_file();
        }
        if ui.add(menu_item(s.item_open, "Ctrl+O")).clicked() {
            self.pick_file();
        }
        if ui.add(menu_item(s.item_open_folder, "")).clicked() {
            self.pick_folder();
        }
        if ui.add(menu_item(s.item_new_window, "")).clicked() {
            self.new_window();
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_save, "Ctrl+S"))
            .clicked()
        {
            self.save();
        }
        if ui
            .add_enabled(active, menu_item(s.item_save_as, "Ctrl+Shift+S"))
            .clicked()
        {
            self.save_as_active();
        }
        let unsaved = self
            .tabs
            .iter()
            .any(|tab| tab.is_dirty() && tab.path.is_some());
        if ui
            .add_enabled(unsaved, menu_item(s.item_save_all, ""))
            .clicked()
        {
            self.save_all();
        }
        menu_separator(ui);
        if ui
            .add_enabled(can_cleanup, menu_item(s.item_cleanup_assets, ""))
            .clicked()
        {
            self.request_asset_cleanup();
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_reload, ""))
            .clicked()
        {
            self.reload_active(ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_open_location, ""))
            .clicked()
        {
            self.reveal_active();
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_export_html, "Ctrl+Shift+E"))
            .clicked()
        {
            self.export_html();
        }
        if ui
            .add_enabled(active, menu_item(s.item_export_pdf, ""))
            .clicked()
        {
            self.export_pdf();
        }
        if ui
            .add_enabled(active, menu_item(s.item_print, "Ctrl+Shift+Alt+P"))
            .clicked()
        {
            self.print_pdf();
        }
        if ui
            .add_enabled(active, menu_item(s.version_history, ""))
            .clicked()
        {
            self.open_versions();
        }
        if ui
            .add_enabled(tabs, menu_item(s.item_close_tab, "Ctrl+W"))
            .clicked()
            && let Some(index) = self.active
        {
            self.close_tab(index);
        }
        menu_separator(ui);
        if ui.add(menu_item(s.settings, "Ctrl+,")).clicked() {
            self.settings = true;
        }
        if !self.prefs.recent_files.is_empty() {
            menu_separator(ui);
            ui.add(egui::Label::new(
                RichText::new(s.recent_files)
                    .text_style(TextStyle::Small)
                    .color(muted),
            ));
            let recent = self.prefs.recent_files.clone();
            for entry in recent.iter().take(6) {
                let name = Path::new(entry)
                    .file_name()
                    .map(|name| name.to_string_lossy())
                    .unwrap_or_default();
                if ui.add(menu_item(&name, "")).clicked() {
                    self.open_file(PathBuf::from(entry));
                }
            }
            if ui.add(menu_item(s.clear_recent, "")).clicked() {
                self.prefs.recent_files.clear();
                self.persist();
            }
        }
    }

    fn view_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        if ui.add(menu_item(s.item_new_tab, "Ctrl+T")).clicked() {
            self.new_file();
        }
        menu_separator(ui);
        if ui.add(menu_item(s.item_zoom_in, "Ctrl+=")).clicked() {
            self.zoom(ui.ctx(), ZOOM_STEP);
        }
        if ui.add(menu_item(s.item_zoom_out, "Ctrl+-")).clicked() {
            self.zoom(ui.ctx(), -ZOOM_STEP);
        }
        if ui.add(menu_item(s.item_zoom_reset, "Ctrl+0")).clicked() {
            self.reset_zoom(ui.ctx());
        }
        if ui.add(menu_item(s.item_fullscreen, "F11")).clicked() {
            toggle_fullscreen(ui.ctx());
        }
        menu_separator(ui);
        if check_item(
            ui,
            self.sidebar_visible,
            s.item_toggle_sidebar,
            "Ctrl+Shift+B",
        ) {
            self.set_sidebar(!self.sidebar_visible);
        }
        let outline = self.sidebar_visible && self.sidebar_tab == SidebarTab::Outline;
        if check_item(ui, outline, s.outline, "") {
            self.toggle_outline();
        }
        let source = self.source;
        if check_item(ui, source, s.item_source_mode, "Ctrl+/") {
            self.source = !source;
        }
        let focus = self.focus_mode;
        if check_item(ui, focus, s.item_focus_mode, "") {
            self.focus_mode = !focus;
        }
        let typewriter = self.typewriter;
        if check_item(ui, typewriter, s.item_typewriter_mode, "") {
            self.typewriter = !typewriter;
        }
        let readonly = self.readonly;
        if check_item(ui, readonly, s.item_readonly_mode, "") {
            self.readonly = !readonly;
        }
        let statusbar = self.statusbar;
        if check_item(ui, statusbar, s.item_status_bar, "") {
            self.statusbar = !statusbar;
        }
        if ui
            .add(menu_item(s.command_palette, "Ctrl+Shift+P"))
            .clicked()
        {
            self.open_palette();
        }
    }

    fn edit_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        let active = self.active.is_some();
        let (undo, redo) = self.edit_history_available(ui.ctx());
        if ui
            .add_enabled(undo, menu_item(s.item_undo, "Ctrl+Z"))
            .clicked()
        {
            self.history(ui.ctx(), false);
        }
        if ui
            .add_enabled(redo, menu_item(s.item_redo, "Ctrl+Y"))
            .clicked()
        {
            self.history(ui.ctx(), true);
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_copy, "Ctrl+C"))
            .clicked()
        {
            self.copy_selection(ui.ctx(), false);
        }
        if ui
            .add_enabled(active, menu_item(s.item_cut, "Ctrl+X"))
            .clicked()
        {
            self.copy_selection(ui.ctx(), true);
        }
        if ui
            .add_enabled(active && !self.readonly, menu_item(s.item_paste, "Ctrl+V"))
            .clicked()
        {
            self.paste_clipboard(ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_select_all, "Ctrl+A"))
            .clicked()
        {
            self.select_all(ui.ctx());
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_move_line_up, "Alt+↑"))
            .clicked()
        {
            self.run_command(Command::MoveLineUp, ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_move_line_down, "Alt+↓"))
            .clicked()
        {
            self.run_command(Command::MoveLineDown, ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_delete_line, ""))
            .clicked()
        {
            self.run_command(Command::DeleteLine, ui.ctx());
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_jump_top, "Ctrl+Home"))
            .clicked()
        {
            self.jump(ui.ctx(), false);
        }
        if ui
            .add_enabled(active, menu_item(s.item_jump_bottom, "Ctrl+End"))
            .clicked()
        {
            self.jump(ui.ctx(), true);
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_find, "Ctrl+F"))
            .clicked()
        {
            self.open_find();
        }
        if ui
            .add_enabled(active, menu_item(s.item_replace, "Ctrl+H"))
            .clicked()
        {
            self.open_replace();
        }
        if ui
            .add_enabled(
                self.folder.is_some(),
                menu_item(s.item_search_folder, "Ctrl+Shift+F"),
            )
            .clicked()
        {
            self.open_search();
        }
    }

    fn paragraph_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        let active = self.active.is_some();
        for level in 1..=6u8 {
            let label = s.heading(level);
            if ui
                .add_enabled(
                    active,
                    menu_item(&label, "").marker(HEADING_MARKERS[level as usize - 1]),
                )
                .clicked()
            {
                self.run_command(Command::Heading(level), ui.ctx());
            }
        }
        if ui
            .add_enabled(active, menu_item(s.item_paragraph, "").marker("¶"))
            .clicked()
        {
            self.run_command(Command::Paragraph, ui.ctx());
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_heading_up, "").marker("↑"))
            .clicked()
        {
            self.run_command(Command::HeadingUp, ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_heading_down, "").marker("↓"))
            .clicked()
        {
            self.run_command(Command::HeadingDown, ui.ctx());
        }
        menu_separator(ui);
        let prefixes = [
            (s.item_bullet_list, Command::BulletList, "•"),
            (s.item_ordered_list, Command::OrderedList, "1."),
            (s.item_task_list, Command::TaskList, "[ ]"),
            (s.item_block_quote, Command::BlockQuote, ">"),
        ];
        for (label, command, marker) in prefixes {
            if ui
                .add_enabled(active, menu_item(label, "").marker(marker))
                .clicked()
            {
                self.run_command(command, ui.ctx());
            }
        }
        if ui
            .add_enabled(active, menu_item(s.item_task_status, "").marker("[x]"))
            .clicked()
        {
            self.run_command(Command::TaskStatus, ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_code_block, "").marker("</>"))
            .clicked()
        {
            self.run_command(Command::CodeBlock, ui.ctx());
        }
        if ui
            .add_enabled(
                active,
                menu_item(s.item_math_block, "Ctrl+Shift+M").marker("$$"),
            )
            .clicked()
        {
            self.run_command(Command::MathBlock, ui.ctx());
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_table, "").marker("T"))
            .clicked()
        {
            self.run_command(Command::Table, ui.ctx());
        }
        for (label, command) in [
            (s.item_table_row, Command::TableRow),
            (s.item_table_column, Command::TableColumn),
            (s.item_table_row_delete, Command::TableRowDelete),
            (s.item_table_column_delete, Command::TableColumnDelete),
        ] {
            if ui.add_enabled(active, menu_item(label, "")).clicked() {
                self.run_command(command, ui.ctx());
            }
        }
        for (label, command) in [
            (s.item_align_left, Command::AlignLeft),
            (s.item_align_center, Command::AlignCenter),
            (s.item_align_right, Command::AlignRight),
        ] {
            if ui.add_enabled(active, menu_item(label, "")).clicked() {
                self.run_command(command, ui.ctx());
            }
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_horizontal_rule, "").marker("---"))
            .clicked()
        {
            self.run_command(Command::HorizontalRule, ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_toc, "").marker("TOC"))
            .clicked()
        {
            self.run_command(Command::TableOfContents, ui.ctx());
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_indent, "Ctrl+]"))
            .clicked()
        {
            self.run_command(Command::Indent, ui.ctx());
        }
        if ui
            .add_enabled(active, menu_item(s.item_outdent, "Ctrl+["))
            .clicked()
        {
            self.run_command(Command::Outdent, ui.ctx());
        }
    }

    fn format_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        let active = self.active.is_some();
        let items = [
            (s.item_bold, "Ctrl+B", "B", Command::Bold),
            (s.item_italic, "Ctrl+I", "I", Command::Italic),
            (s.item_underline, "", "U", Command::Underline),
            (s.item_strikethrough, "", "S", Command::Strikethrough),
            (s.item_inline_code, "", "</>", Command::InlineCode),
            (s.item_inline_math, "", "$$", Command::InlineMath),
            (s.item_superscript, "", "x²", Command::Superscript),
            (s.item_subscript, "", "x₂", Command::Subscript),
            (s.item_link, "Ctrl+K", "→", Command::Link),
        ];
        for (label, shortcut, marker, command) in items {
            if ui
                .add_enabled(active, menu_item(label, shortcut).marker(marker))
                .clicked()
            {
                self.run_command(command, ui.ctx());
            }
        }
        if ui
            .add_enabled(active, menu_item(s.item_image, "").marker("img"))
            .clicked()
        {
            self.insert_image(ui.ctx());
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_comment, ""))
            .clicked()
        {
            self.run_command(Command::Comment, ui.ctx());
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_line_ending, ""))
            .clicked()
        {
            self.toggle_line_ending();
        }
    }

    fn theme_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        let current = self.prefs.theme.as_str();
        let mut chosen = None;
        if check_item(ui, current == "Light", s.light, "") {
            chosen = Some("Light");
        }
        if check_item(ui, current == "Dark", s.dark, "") {
            chosen = Some("Dark");
        }
        menu_separator(ui);
        // The menu frame already scrolls, so the preset catalog just flows.
        for theme in sodamd_theme::Theme::presets().into_iter().skip(2) {
            if check_item(ui, current == theme.name, theme.name, "") {
                chosen = Some(theme.name);
            }
        }
        if let Some(name) = chosen {
            self.set_theme(name);
        }
    }

    fn help_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        if ui.add(menu_item(s.item_shortcuts, "")).clicked() {
            self.shortcuts_help = true;
        }
        if ui.add(menu_item(s.item_about, "")).clicked() {
            self.about = true;
        }
    }

    /// Context menu shown on right-click inside the editor pane.
    pub(crate) fn editor_context_menu(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        const CONTEXT_MENU_WIDTH: f32 = 220.0;
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum ContextSubmenu {
            Insert,
            Format,
            Table,
        }
        #[derive(Clone)]
        struct ContextSubmenuState {
            menu_pos: egui::Pos2,
            open: Option<ContextSubmenu>,
        }
        let submenu_state_id = egui::Id::new("editor-context-submenu");

        let Some(pos) = self.editor_menu else {
            ctx.data_mut(|data| data.remove::<ContextSubmenuState>(submenu_state_id));
            return;
        };
        if self.modal_open() || self.active.is_none() {
            self.editor_menu = None;
            ctx.data_mut(|data| data.remove::<ContextSubmenuState>(submenu_state_id));
            return;
        }
        if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
            self.editor_menu = None;
            ctx.data_mut(|data| data.remove::<ContextSubmenuState>(submenu_state_id));
            return;
        }

        enum EditorMenuAction {
            Cut,
            Copy,
            Paste,
            SelectAll,
            Image,
            Cmd(Command),
        }

        let s = strings(self.lang);
        let readonly = self.readonly;
        let (has_selection, in_table) = self.active_tab().map_or((false, false), |tab| {
            let sel = editor::selection(ctx, editor::edit_id(tab.id));
            (
                !sel.is_empty(),
                commands::in_table(&tab.text, sel.start..sel.start),
            )
        });
        let mut open = ctx
            .data(|data| data.get_temp::<ContextSubmenuState>(submenu_state_id))
            .filter(|state| state.menu_pos == pos)
            .and_then(|state| state.open);
        if readonly || (open == Some(ContextSubmenu::Table) && !in_table) {
            open = None;
        }
        let mut trigger_rect: Option<egui::Rect> = None;
        let mut action = None;

        let area_resp = egui::Area::new(egui::Id::new("editor context menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .constrain(true)
            .show(ctx, |ui| {
                style::overlay_frame(tokens, tokens.control.space_xs).show(ui, |ui| {
                    ui.set_min_width(CONTEXT_MENU_WIDTH);
                    ui.set_max_width(CONTEXT_MENU_WIDTH);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let cut = ui.add_enabled(
                        !readonly && has_selection,
                        menu_item(s.item_cut, "Ctrl+X").keep_open(),
                    );
                    if cut.hovered() {
                        open = None;
                    }
                    if cut.clicked() {
                        action = Some(EditorMenuAction::Cut);
                    }
                    let copy =
                        ui.add_enabled(has_selection, menu_item(s.item_copy, "Ctrl+C").keep_open());
                    if copy.hovered() {
                        open = None;
                    }
                    if copy.clicked() {
                        action = Some(EditorMenuAction::Copy);
                    }
                    let paste =
                        ui.add_enabled(!readonly, menu_item(s.item_paste, "Ctrl+V").keep_open());
                    if paste.hovered() {
                        open = None;
                    }
                    if paste.clicked() {
                        action = Some(EditorMenuAction::Paste);
                    }
                    let select_all = ui.add(menu_item(s.item_select_all, "Ctrl+A").keep_open());
                    if select_all.hovered() {
                        open = None;
                    }
                    if select_all.clicked() {
                        action = Some(EditorMenuAction::SelectAll);
                    }
                    menu_separator(ui);
                    ui.add_enabled_ui(!readonly, |ui| {
                        let insert_resp = ui.add(
                            menu_item(s.menu_insert, "▸")
                                .active(open == Some(ContextSubmenu::Insert))
                                .keep_open(),
                        );
                        if !readonly && (insert_resp.hovered() || insert_resp.clicked()) {
                            open = Some(ContextSubmenu::Insert);
                        }
                        if open == Some(ContextSubmenu::Insert) {
                            trigger_rect = Some(insert_resp.rect);
                        }

                        let format_resp = ui.add(
                            menu_item(s.menu_format, "▸")
                                .active(open == Some(ContextSubmenu::Format))
                                .keep_open(),
                        );
                        if !readonly && (format_resp.hovered() || format_resp.clicked()) {
                            open = Some(ContextSubmenu::Format);
                        }
                        if open == Some(ContextSubmenu::Format) {
                            trigger_rect = Some(format_resp.rect);
                        }

                        if in_table {
                            menu_separator(ui);
                            let table_resp = ui.add(
                                menu_item(s.item_table, "▸")
                                    .active(open == Some(ContextSubmenu::Table))
                                    .keep_open(),
                            );
                            if !readonly && (table_resp.hovered() || table_resp.clicked()) {
                                open = Some(ContextSubmenu::Table);
                            }
                            if open == Some(ContextSubmenu::Table) {
                                trigger_rect = Some(table_resp.rect);
                            }
                        }
                    });
                });
            });

        let parent_rect = area_resp.response.rect;
        if !readonly
            && let Some(sub) = open
            && let Some(trigger) = trigger_rect
        {
            let screen = ctx.screen_rect();
            let sub_x = if parent_rect.right() + CONTEXT_MENU_WIDTH + 8.0 <= screen.right() {
                parent_rect.right() - 2.0
            } else {
                (parent_rect.left() - CONTEXT_MENU_WIDTH + 2.0).max(4.0)
            };
            let sub_y = (trigger.top() - tokens.control.space_xs).max(4.0);
            egui::Area::new(egui::Id::new("editor context submenu"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(sub_x, sub_y))
                .constrain(true)
                .show(ctx, |ui| {
                    style::overlay_frame(tokens, tokens.control.space_xs).show(ui, |ui| {
                        ui.set_min_width(CONTEXT_MENU_WIDTH);
                        ui.set_max_width(CONTEXT_MENU_WIDTH);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        match sub {
                            ContextSubmenu::Insert => {
                                if ui
                                    .add(menu_item(s.item_table, "").marker("T").keep_open())
                                    .clicked()
                                {
                                    action = Some(EditorMenuAction::Cmd(Command::Table));
                                }
                                if ui
                                    .add(menu_item(s.item_code_block, "").marker("</>").keep_open())
                                    .clicked()
                                {
                                    action = Some(EditorMenuAction::Cmd(Command::CodeBlock));
                                }
                                if ui
                                    .add(
                                        menu_item(s.item_math_block, "Ctrl+Shift+M")
                                            .marker("$$")
                                            .keep_open(),
                                    )
                                    .clicked()
                                {
                                    action = Some(EditorMenuAction::Cmd(Command::MathBlock));
                                }
                                if ui
                                    .add(menu_item(s.item_image, "").marker("img").keep_open())
                                    .clicked()
                                {
                                    action = Some(EditorMenuAction::Image);
                                }
                                if ui
                                    .add(
                                        menu_item(s.item_horizontal_rule, "")
                                            .marker("---")
                                            .keep_open(),
                                    )
                                    .clicked()
                                {
                                    action = Some(EditorMenuAction::Cmd(Command::HorizontalRule));
                                }
                                if ui
                                    .add(menu_item(s.item_toc, "").marker("TOC").keep_open())
                                    .clicked()
                                {
                                    action = Some(EditorMenuAction::Cmd(Command::TableOfContents));
                                }
                                menu_separator(ui);
                                for level in 1..=3u8 {
                                    let label = s.heading(level);
                                    if ui
                                        .add(
                                            menu_item(&label, "")
                                                .marker(HEADING_MARKERS[level as usize - 1])
                                                .keep_open(),
                                        )
                                        .clicked()
                                    {
                                        action =
                                            Some(EditorMenuAction::Cmd(Command::Heading(level)));
                                    }
                                }
                                for (label, cmd, marker) in [
                                    (s.item_bullet_list, Command::BulletList, "•"),
                                    (s.item_ordered_list, Command::OrderedList, "1."),
                                    (s.item_task_list, Command::TaskList, "[ ]"),
                                    (s.item_block_quote, Command::BlockQuote, ">"),
                                ] {
                                    if ui
                                        .add(menu_item(label, "").marker(marker).keep_open())
                                        .clicked()
                                    {
                                        action = Some(EditorMenuAction::Cmd(cmd));
                                    }
                                }
                            }
                            ContextSubmenu::Format => {
                                for (label, shortcut, marker, cmd) in [
                                    (s.item_bold, "Ctrl+B", "B", Command::Bold),
                                    (s.item_italic, "Ctrl+I", "I", Command::Italic),
                                    (s.item_inline_code, "", "</>", Command::InlineCode),
                                    (s.item_strikethrough, "", "S", Command::Strikethrough),
                                    (s.item_underline, "", "U", Command::Underline),
                                    (s.item_inline_math, "", "$$", Command::InlineMath),
                                    (s.item_link, "Ctrl+K", "→", Command::Link),
                                ] {
                                    if ui
                                        .add(menu_item(label, shortcut).marker(marker).keep_open())
                                        .clicked()
                                    {
                                        action = Some(EditorMenuAction::Cmd(cmd));
                                    }
                                }
                            }
                            ContextSubmenu::Table => {
                                for (label, cmd) in [
                                    (s.item_table_row, Command::TableRow),
                                    (s.item_table_column, Command::TableColumn),
                                    (s.item_table_row_delete, Command::TableRowDelete),
                                    (s.item_table_column_delete, Command::TableColumnDelete),
                                ] {
                                    if ui.add(menu_item(label, "").keep_open()).clicked() {
                                        action = Some(EditorMenuAction::Cmd(cmd));
                                    }
                                }
                                menu_separator(ui);
                                for (label, cmd) in [
                                    (s.item_align_left, Command::AlignLeft),
                                    (s.item_align_center, Command::AlignCenter),
                                    (s.item_align_right, Command::AlignRight),
                                ] {
                                    if ui.add(menu_item(label, "").keep_open()).clicked() {
                                        action = Some(EditorMenuAction::Cmd(cmd));
                                    }
                                }
                            }
                        }
                    });
                });
        }

        if let Some(action) = action {
            self.editor_menu = None;
            ctx.data_mut(|data| data.remove::<ContextSubmenuState>(submenu_state_id));
            match action {
                EditorMenuAction::Cut => self.copy_selection(ctx, true),
                EditorMenuAction::Copy => self.copy_selection(ctx, false),
                EditorMenuAction::Paste => self.paste_clipboard(ctx),
                EditorMenuAction::SelectAll => self.select_all(ctx),
                EditorMenuAction::Image => self.insert_image(ctx),
                EditorMenuAction::Cmd(cmd) => self.run_command(cmd, ctx),
            }
            return;
        }
        let pressed_outside = ctx.input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.interact_pos())
                .flatten()
        });
        if let Some(point) = pressed_outside
            && ctx
                .layer_id_at(point)
                .is_none_or(|layer| layer.order != egui::Order::Foreground)
        {
            self.editor_menu = None;
            ctx.data_mut(|data| data.remove::<ContextSubmenuState>(submenu_state_id));
            return;
        }
        ctx.data_mut(|data| {
            data.insert_temp(
                submenu_state_id,
                ContextSubmenuState {
                    menu_pos: pos,
                    open,
                },
            );
        });
    }

    /// Floating inline-format strip centered above a non-empty text selection.
    pub(crate) fn selection_toolbar(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        if self.readonly
            || self.source
            || self.modal_open()
            || self.palette.open
            || self.editor_menu.is_some()
            || self.find.open
            || self.ime_composing
        {
            return;
        }
        if ctx.input(|input| input.pointer.primary_down()) {
            return;
        }
        let Some(sel_rect) = self.active_tab().and_then(|tab| tab.selection_rect) else {
            return;
        };
        let s = strings(self.lang);
        let bar_w = 216.0_f32;
        let x = (sel_rect.center().x - bar_w * 0.5).max(8.0);
        let y = if sel_rect.top() > 96.0 {
            sel_rect.top() - 36.0
        } else {
            sel_rect.bottom() + 6.0
        };
        let mut chosen = None;
        egui::Area::new(egui::Id::new("selection format toolbar"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(x, y))
            .constrain(true)
            .show(ctx, |ui| {
                style::overlay_frame(tokens, tokens.control.space_xs).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (marker, label, cmd) in [
                            ("B", s.item_bold, Command::Bold),
                            ("I", s.item_italic, Command::Italic),
                            ("S", s.item_strikethrough, Command::Strikethrough),
                            ("</>", s.item_inline_code, Command::InlineCode),
                            ("$$", s.item_inline_math, Command::InlineMath),
                            ("→", s.item_link, Command::Link),
                        ] {
                            let btn = egui::Button::new(
                                RichText::new(marker)
                                    .small()
                                    .color(style::color(tokens.colors.text)),
                            )
                            .frame(false)
                            .min_size(egui::vec2(28.0, 22.0));
                            if ui
                                .add(btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(label)
                                .clicked()
                            {
                                chosen = Some(cmd);
                            }
                        }
                    });
                });
            });
        if let Some(cmd) = chosen {
            self.run_command(cmd, ctx);
        }
    }

    /// Consumes navigation/commit/dismiss keys for an active `/` slash popup
    /// before shortcuts and `TextEdit` process them.
    pub(crate) fn handle_slash_keys(&mut self, ctx: &egui::Context) {
        if self.ime_composing
            || ctx.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Ime(_)))
            })
        {
            return;
        }
        let Some((tab_id, trigger, matches)) = self.active_slash(ctx) else {
            return;
        };
        let (escape, down, up, enter) = ctx.input_mut(|input| {
            let esc = input.consume_key(Modifiers::NONE, Key::Escape);
            if esc {
                return (true, false, false, false);
            }
            let down = input.consume_key(Modifiers::NONE, Key::ArrowDown);
            let up = input.consume_key(Modifiers::NONE, Key::ArrowUp);
            let plain_enter = input.modifiers == Modifiers::NONE
                && input.key_pressed(Key::Enter)
                && input.consume_key(Modifiers::NONE, Key::Enter);
            (false, down, up, plain_enter)
        });
        if escape {
            self.slash.dismissed = Some((tab_id, trigger.slash_char));
            return;
        }
        if down {
            self.slash.selected = (self.slash.selected + 1) % matches.len();
        } else if up {
            self.slash.selected = (self.slash.selected + matches.len() - 1) % matches.len();
        } else if enter && let Some(item) = matches.get(self.slash.selected) {
            self.execute_slash(ctx, &trigger, item.action);
        }
    }

    /// Compact block quick-insert popup triggered by `/` at line start.
    pub(crate) fn slash_menu(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        const SLASH_MENU_WIDTH: f32 = 232.0;
        let Some((tab_id, trigger, matches)) = self.active_slash(ctx) else {
            return;
        };
        let Some(caret_rect) = self.active_tab().and_then(|tab| tab.caret_rect) else {
            return;
        };
        let s = strings(self.lang);
        let row_h = tokens.control.menu_item_height;
        let est_h = row_h * (matches.len() as f32 + 1.0) + tokens.control.space_sm * 2.0;
        let screen = ctx.screen_rect();
        let x = caret_rect
            .left()
            .clamp(8.0, (screen.right() - SLASH_MENU_WIDTH - 8.0).max(8.0));
        let y = if caret_rect.bottom() + 4.0 + est_h <= screen.bottom() {
            caret_rect.bottom() + 4.0
        } else {
            (caret_rect.top() - est_h - 4.0).max(8.0)
        };
        let mut chosen: Option<SlashAction> = None;
        let selected = self.slash.selected.min(matches.len() - 1);
        let mut next_selected = selected;

        egui::Area::new(egui::Id::new("slash insert menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(x, y))
            .constrain(true)
            .show(ctx, |ui| {
                style::overlay_frame(tokens, tokens.control.space_xs).show(ui, |ui| {
                    ui.set_min_width(SLASH_MENU_WIDTH);
                    ui.set_max_width(SLASH_MENU_WIDTH);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(s.slash_insert_title)
                                .text_style(TextStyle::Small)
                                .color(style::color(tokens.colors.text_tertiary)),
                        )
                        .selectable(false),
                    );
                    ui.add_space(2.0);
                    for (idx, item) in matches.iter().enumerate() {
                        let resp = ui.add(
                            menu_item(&item.label, item.hint)
                                .marker(item.marker)
                                .active(idx == selected)
                                .keep_open(),
                        );
                        if resp.hovered() {
                            next_selected = idx;
                        }
                        if resp.clicked() {
                            chosen = Some(item.action);
                        }
                    }
                });
            });
        self.slash.selected = next_selected;
        if let Some(action) = chosen {
            self.execute_slash(ctx, &trigger, action);
            return;
        }
        let pressed_outside = ctx.input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.interact_pos())
                .flatten()
        });
        if let Some(point) = pressed_outside
            && ctx
                .layer_id_at(point)
                .is_none_or(|layer| layer.order != egui::Order::Foreground)
        {
            self.slash.dismissed = Some((tab_id, trigger.slash_char));
        }
    }

    fn active_slash(&mut self, ctx: &egui::Context) -> Option<(u64, SlashTrigger, Vec<SlashItem>)> {
        if self.readonly
            || self.source
            || self.modal_open()
            || self.palette.open
            || self.find.open
            || self.editor_menu.is_some()
            || self.ime_composing
        {
            return None;
        }
        let (tab_id, text) = self.active_tab().map(|tab| (tab.id, tab.text.clone()))?;
        let id = editor::edit_id(tab_id);
        if !editor::has_text_focus(ctx, id) {
            return None;
        }
        let trigger = slash_trigger(&text, editor::selection(ctx, id))?;
        if self.slash.dismissed == Some((tab_id, trigger.slash_char)) {
            return None;
        }
        if self.slash.dismissed.is_some() {
            self.slash.dismissed = None;
        }
        let matches = slash_matches(self.lang, &trigger.query);
        if matches.is_empty() {
            return None;
        }
        if self.slash.last_query != trigger.query {
            self.slash.selected = 0;
            self.slash.last_query = trigger.query.clone();
        }
        self.slash.selected = self.slash.selected.min(matches.len() - 1);
        Some((tab_id, trigger, matches))
    }

    fn execute_slash(&mut self, ctx: &egui::Context, trigger: &SlashTrigger, action: SlashAction) {
        let Some(tab_id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        let id = editor::edit_id(tab_id);
        self.slash.selected = 0;
        self.slash.last_query.clear();
        self.slash.dismissed = None;
        if action == SlashAction::Image {
            let outcome = self.active_tab().map(|tab| {
                let mut text = tab.text.clone();
                text.replace_range(trigger.range_bytes.clone(), "");
                commands::Outcome {
                    text,
                    selection: trigger.slash_char..trigger.slash_char,
                }
            });
            self.apply_outcome(ctx, id, outcome);
            self.insert_image(ctx);
            return;
        }
        let outcome = self
            .active_tab()
            .and_then(|tab| apply_slash_text(&tab.text, trigger, action));
        self.apply_outcome(ctx, id, outcome);
    }
}

/// Persistent UI state for the `/` slash quick-insert menu.
#[derive(Default)]
pub(crate) struct SlashMenu {
    pub(crate) selected: usize,
    pub(crate) dismissed: Option<(u64, usize)>,
    pub(crate) last_query: String,
}

/// Block insertion action offered by the `/` slash quick-insert menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlashAction {
    Heading(u8),
    Table,
    CodeBlock,
    MathBlock,
    Image,
    BlockQuote,
    TaskList,
    HorizontalRule,
}

/// One matched row of the `/` slash quick-insert menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlashItem {
    pub(crate) label: String,
    pub(crate) marker: &'static str,
    pub(crate) hint: &'static str,
    pub(crate) action: SlashAction,
}

/// Active line-start `/` trigger and its filter query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlashTrigger {
    pub(crate) slash_char: usize,
    pub(crate) range_bytes: std::ops::Range<usize>,
    pub(crate) query: String,
}

/// Detects a `/` slash quick-insert trigger when the caret sits on a line that
/// begins with `/` (followed only by a short query with no whitespace or `/`)
/// outside fenced code blocks and YAML front matter.
pub(crate) fn slash_trigger(text: &str, selection: std::ops::Range<usize>) -> Option<SlashTrigger> {
    if selection.start != selection.end {
        return None;
    }
    let caret_byte = byte_range(text, selection.clone()).start;
    let line_start = text[..caret_byte].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[caret_byte..]
        .find('\n')
        .map_or(text.len(), |at| caret_byte + at);
    let before = &text[line_start..caret_byte];
    let query = before.strip_prefix('/')?;
    if !text[caret_byte..line_end].trim().is_empty() {
        return None;
    }
    if query.chars().count() > 24 || query.chars().any(|ch| ch.is_whitespace() || ch == '/') {
        return None;
    }
    if editor::byte_in_code_or_front_matter(text, line_start) {
        return None;
    }
    let slash_char = text[..line_start].chars().count();
    Some(SlashTrigger {
        slash_char,
        range_bytes: line_start..caret_byte,
        query: query.to_owned(),
    })
}

/// Returns slash menu entries matching `query` (case-insensitive against the
/// localized label and bilingual keywords).
pub(crate) fn slash_matches(lang: crate::Lang, query: &str) -> Vec<SlashItem> {
    let s = strings(lang);
    let needle = query.trim().to_lowercase();
    let entries: Vec<(
        String,
        &'static str,
        &'static str,
        &'static str,
        SlashAction,
    )> = vec![
        (
            s.heading(1),
            "H1",
            "#",
            "h1 heading title 标题 一级",
            SlashAction::Heading(1),
        ),
        (
            s.heading(2),
            "H2",
            "##",
            "h2 heading title 标题 二级",
            SlashAction::Heading(2),
        ),
        (
            s.heading(3),
            "H3",
            "###",
            "h3 heading title 标题 三级",
            SlashAction::Heading(3),
        ),
        (
            s.item_table.to_owned(),
            "T",
            "| |",
            "table grid 表格",
            SlashAction::Table,
        ),
        (
            s.item_code_block.to_owned(),
            "</>",
            "```",
            "code fence block 代码 代码块",
            SlashAction::CodeBlock,
        ),
        (
            s.item_math_block.to_owned(),
            "$$",
            "$$",
            "math formula latex 公式 公式块",
            SlashAction::MathBlock,
        ),
        (
            s.item_image.to_owned(),
            "img",
            "![]",
            "image img pic picture 图片",
            SlashAction::Image,
        ),
        (
            s.item_block_quote.to_owned(),
            ">",
            ">",
            "quote blockquote 引用",
            SlashAction::BlockQuote,
        ),
        (
            s.item_task_list.to_owned(),
            "[ ]",
            "- [ ]",
            "task todo checkbox 任务 待办",
            SlashAction::TaskList,
        ),
        (
            s.item_horizontal_rule.to_owned(),
            "---",
            "---",
            "hr rule divider line 分割线 水平线",
            SlashAction::HorizontalRule,
        ),
    ];
    entries
        .into_iter()
        .filter(|(label, _, _, keywords, _)| {
            needle.is_empty()
                || label.to_lowercase().contains(&needle)
                || keywords.to_lowercase().contains(&needle)
        })
        .map(|(label, marker, hint, _, action)| SlashItem {
            label,
            marker,
            hint,
            action,
        })
        .collect()
}

/// Applies a pure text slash action by stripping `trigger.range_bytes` and
/// inserting the corresponding Markdown construct. Returns `None` for `Image`,
/// which opens the file picker instead.
pub(crate) fn apply_slash_text(
    text: &str,
    trigger: &SlashTrigger,
    action: SlashAction,
) -> Option<commands::Outcome> {
    let mut clean = text.to_owned();
    clean.replace_range(trigger.range_bytes.clone(), "");
    let pos = trigger.slash_char;
    let outcome = match action {
        SlashAction::Heading(level) => {
            let prefix = format!("{} ", "#".repeat(level as usize));
            let byte = byte_range(&clean, pos..pos).start;
            clean.insert_str(byte, &prefix);
            let caret = pos + prefix.chars().count();
            commands::Outcome {
                text: clean,
                selection: caret..caret,
            }
        }
        SlashAction::BlockQuote => {
            let prefix = "> ";
            let byte = byte_range(&clean, pos..pos).start;
            clean.insert_str(byte, prefix);
            let caret = pos + prefix.chars().count();
            commands::Outcome {
                text: clean,
                selection: caret..caret,
            }
        }
        SlashAction::TaskList => {
            let prefix = "- [ ] ";
            let byte = byte_range(&clean, pos..pos).start;
            clean.insert_str(byte, prefix);
            let caret = pos + prefix.chars().count();
            commands::Outcome {
                text: clean,
                selection: caret..caret,
            }
        }
        SlashAction::Table => commands::table(&clean, pos..pos),
        SlashAction::CodeBlock => {
            commands::insert_isolated_block(&clean, pos..pos, "```\n\n```", 4)
        }
        SlashAction::MathBlock => commands::insert_block(&clean, pos..pos, "$$\n\n$$", 3),
        SlashAction::HorizontalRule => commands::insert_block(&clean, pos..pos, "---", 3),
        SlashAction::Image => return None,
    };
    Some(outcome)
}
