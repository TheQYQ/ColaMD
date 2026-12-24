//! ColaMD's application shell (egui).
//!
//! The layout follows a paper desk: a menu bar, an independent strip of open
//! documents, a sidebar with its own tabs and a centered sheet floating over
//! the desk, above a quiet footer.

// A GUI application: without this Windows opens a console window behind the
// editor. Redirected stderr still receives debug output.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod chrome;
mod commands;
mod editor;
mod fonts;
#[path = "../../i18n.rs"]
mod i18n;
#[path = "pdf_export.rs"]
mod pdf_export;
mod style;
mod tabs;

use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::BTreeSet,
    ffi::OsStr,
    io,
    ops::{Range, RangeInclusive},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use colamd_document::{
    history::{HistoryEntry, VersionHistory},
    outline::Heading,
};
use colamd_theme::Tokens;
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    self, Align, Align2, Color32, Event, FontFamily, FontId, Key, Layout, Modifiers, Painter, Pos2,
    Rect, Response, RichText, Rounding, ScrollArea, Sense, Stroke, TextFormat, TextStyle, Theme,
    Ui, UiBuilder, ViewportCommand, Widget,
};
use i18n::{Lang, strings};
use tabs::{Tab, TreeEntry};

/// Hits the folder-wide search stops at.
const SEARCH_HITS: usize = 200;

/// Spaces one indent step adds; two matches a Markdown list's `- ` marker.
const INDENT: usize = 2;

/// Font-size bounds for the settings stepper.
const FONT_SIZE_RANGE: RangeInclusive<f32> = 8.0..=32.0;

fn clamp_font_size(size: f32) -> f32 {
    size.clamp(*FONT_SIZE_RANGE.start(), *FONT_SIZE_RANGE.end())
}

/// Interface zoom bounds, as a multiple of the default scale.
const ZOOM_RANGE: RangeInclusive<f32> = 0.5..=2.0;

/// One keyboard zoom step, matching egui's own zoom increment.
const ZOOM_STEP: f32 = 0.1;

/// Rounding keeps repeated steps and wheel deltas from accumulating float noise.
fn clamp_zoom_factor(factor: f32) -> f32 {
    let clamped = factor.clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
    (clamped * 1000.0).round() / 1000.0
}

/// The name field of the tree's new-file/new-folder/rename dialog.
const TREE_INPUT_ID: &str = "tree edit name";

/// A text command from the Paragraph or Format menus.
#[derive(Clone, Copy)]
enum TextCommand {
    /// Wrap the selection in these markers, or unwrap it (toggle).
    Wrap(&'static str, &'static str),
    /// Toggle a line prefix on the lines the selection touches.
    LinePrefix(&'static str),
    /// Set the heading level; `None` returns to a plain paragraph.
    Heading(Option<u8>),
    /// Turn the selection into a link.
    Link,
    /// Indent or outdent the touched lines.
    Indent,
    Outdent,
    /// Insert a table skeleton.
    Table,
    /// A row under the caret's row, or delete that row.
    TableRow,
    TableRowDelete,
    /// A column after the caret's cell, or delete that column.
    TableColumn,
    TableColumnDelete,
    /// Align the caret's table column.
    AlignColumn(commands::ColumnAlign),
    /// Tab (or Shift+Tab) to the next (or previous) table cell.
    TableCell(bool),
    /// Insert a block of Markdown on its own lines; the number is the caret's
    /// byte offset into it.
    InsertBlock(&'static str, usize),
    /// Raise (positive) or lower the heading level.
    ShiftHeading(i8),
    /// Move the touched lines up (true) or down.
    MoveLines(bool),
    /// Delete the touched lines.
    DeleteLine,
    /// Flip a task list marker.
    TaskStatus,
}

fn main() -> eframe::Result<()> {
    let mut prefs = colamd_config::load();
    prefs.zoom_factor = clamp_zoom_factor(prefs.zoom_factor);
    let (width, height) = prefs.window_size.unwrap_or((1040.0, 807.0));
    let zoom = prefs.zoom_factor;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            // eframe builds the window before the app exists. Scaling the
            // requested size here and applying `zoom` in the creator keeps the
            // restored window at the same physical size on screen.
            .with_inner_size([width * zoom, height * zoom])
            .with_min_inner_size([640.0, 400.0])
            // The system title bar is a light band that clashes with the
            // warm chrome, so the window draws its own controls instead.
            .with_decorations(false)
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "ColaMD",
        options,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            style::install(&cc.egui_ctx);
            // The zoom shortcuts are handled by the shell so they persist and
            // share the same bounds and steps as the menus and command palette.
            cc.egui_ctx
                .options_mut(|options| options.zoom_with_keyboard = false);
            cc.egui_ctx.set_zoom_factor(zoom);
            Ok(Box::new(Shell::new(prefs)) as Box<dyn eframe::App>)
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

/// Which list the sidebar shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Files,
    Outline,
}

/// What waits behind the unsaved-changes prompt.
#[derive(Clone, PartialEq, Eq)]
enum Pending {
    Close(usize),
    Quit,
    /// Delete this path once its unsaved tabs are settled.
    Delete(PathBuf),
    /// Read this tab's file again once its unsaved changes are settled.
    Reload(usize),
}

/// A tree change waiting for a name to be typed.
#[derive(Clone)]
enum TreeEdit {
    NewFile { dir: PathBuf, name: String },
    NewFolder { dir: PathBuf, name: String },
    Rename { path: PathBuf, name: String },
}

/// What the tree's context menu asked for, applied after the list is drawn.
enum TreeMenu {
    Edit(TreeEdit),
    Delete(PathBuf),
    Reveal(PathBuf),
}

/// A button of the unsaved-changes prompt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decision {
    Save,
    Discard,
    Cancel,
}

/// One entry of the command palette; the menus offer the same actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Undo,
    Redo,
    New,
    Open,
    OpenFolder,
    Save,
    SaveAs,
    ExportHtml,
    ExportPdf,
    Print,
    Find,
    Replace,
    SearchFolder,
    SourceMode,
    ToggleSidebar,
    Settings,
    About,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    LightTheme,
    DarkTheme,
    CloseTab,
    TableRow,
    TableColumn,
    TableRowDelete,
    TableColumnDelete,
    LineEnding,
    AlignLeft,
    AlignCenter,
    AlignRight,
    // Paragraph menu
    Heading(u8),
    Paragraph,
    HeadingUp,
    HeadingDown,
    BulletList,
    OrderedList,
    TaskList,
    TaskStatus,
    BlockQuote,
    CodeBlock,
    MathBlock,
    Table,
    HorizontalRule,
    TableOfContents,
    Indent,
    Outdent,
    // Format menu
    Bold,
    Italic,
    Underline,
    Strikethrough,
    InlineCode,
    InlineMath,
    Superscript,
    Subscript,
    Link,
    Image,
    CleanupAssets,
    Comment,
    // Edit menu
    Cut,
    Copy,
    SelectAll,
    MoveLineUp,
    MoveLineDown,
    DeleteLine,
    JumpTop,
    JumpBottom,
}

impl Command {
    /// Every command, in palette order.
    const ALL: [Command; 73] = [
        Command::Undo,
        Command::Redo,
        Command::New,
        Command::Open,
        Command::OpenFolder,
        Command::Save,
        Command::SaveAs,
        Command::ExportHtml,
        Command::ExportPdf,
        Command::Print,
        Command::Find,
        Command::Replace,
        Command::SearchFolder,
        Command::SourceMode,
        Command::ToggleSidebar,
        Command::Settings,
        Command::About,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::ZoomReset,
        Command::Fullscreen,
        Command::LightTheme,
        Command::DarkTheme,
        Command::CloseTab,
        Command::TableRow,
        Command::TableColumn,
        Command::TableRowDelete,
        Command::TableColumnDelete,
        Command::LineEnding,
        Command::AlignLeft,
        Command::AlignCenter,
        Command::AlignRight,
        Command::Heading(1),
        Command::Heading(2),
        Command::Heading(3),
        Command::Heading(4),
        Command::Heading(5),
        Command::Heading(6),
        Command::Paragraph,
        Command::HeadingUp,
        Command::HeadingDown,
        Command::BulletList,
        Command::OrderedList,
        Command::TaskList,
        Command::BlockQuote,
        Command::TaskStatus,
        Command::CodeBlock,
        Command::MathBlock,
        Command::Table,
        Command::HorizontalRule,
        Command::TableOfContents,
        Command::Indent,
        Command::Outdent,
        Command::Bold,
        Command::Italic,
        Command::Underline,
        Command::Strikethrough,
        Command::InlineCode,
        Command::InlineMath,
        Command::Superscript,
        Command::Subscript,
        Command::Link,
        Command::Image,
        Command::CleanupAssets,
        Command::Comment,
        Command::Cut,
        Command::Copy,
        Command::SelectAll,
        Command::MoveLineUp,
        Command::MoveLineDown,
        Command::DeleteLine,
        Command::JumpTop,
        Command::JumpBottom,
    ];

    /// What the palette lists it as.
    fn label(self, lang: Lang) -> Cow<'static, str> {
        let s = strings(lang);
        match self {
            Command::Undo => s.item_undo.into(),
            Command::Redo => s.item_redo.into(),
            Command::New => s.item_new_file.into(),
            Command::Open => s.item_open.into(),
            Command::OpenFolder => s.item_open_folder.into(),
            Command::Save => s.item_save.into(),
            Command::SaveAs => s.item_save_as.into(),
            Command::ExportHtml => s.item_export_html.into(),
            Command::ExportPdf => s.item_export_pdf.into(),
            Command::Print => s.item_print.into(),
            Command::Find => s.item_find.into(),
            Command::Replace => s.item_replace.into(),
            Command::SearchFolder => s.item_search_folder.into(),
            Command::SourceMode => s.item_source_mode.into(),
            Command::ToggleSidebar => s.item_toggle_sidebar.into(),
            Command::Settings => s.settings.into(),
            Command::About => s.item_about.into(),
            Command::ZoomIn => s.item_zoom_in.into(),
            Command::ZoomOut => s.item_zoom_out.into(),
            Command::ZoomReset => s.item_zoom_reset.into(),
            Command::Fullscreen => s.item_fullscreen.into(),
            Command::LightTheme => s.light.into(),
            Command::DarkTheme => s.dark.into(),
            Command::CloseTab => s.item_close_tab.into(),
            Command::TableRow => s.item_table_row.into(),
            Command::TableColumn => s.item_table_column.into(),
            Command::TableRowDelete => s.item_table_row_delete.into(),
            Command::TableColumnDelete => s.item_table_column_delete.into(),
            Command::LineEnding => s.item_line_ending.into(),
            Command::AlignLeft => s.item_align_left.into(),
            Command::AlignCenter => s.item_align_center.into(),
            Command::AlignRight => s.item_align_right.into(),
            Command::Heading(level) => s.heading(level).into(),
            Command::Paragraph => s.item_paragraph.into(),
            Command::HeadingUp => s.item_heading_up.into(),
            Command::HeadingDown => s.item_heading_down.into(),
            Command::BulletList => s.item_bullet_list.into(),
            Command::OrderedList => s.item_ordered_list.into(),
            Command::TaskList => s.item_task_list.into(),
            Command::TaskStatus => s.item_task_status.into(),
            Command::BlockQuote => s.item_block_quote.into(),
            Command::CodeBlock => s.item_code_block.into(),
            Command::MathBlock => s.item_math_block.into(),
            Command::Table => s.item_table.into(),
            Command::HorizontalRule => s.item_horizontal_rule.into(),
            Command::TableOfContents => s.item_toc.into(),
            Command::Indent => s.item_indent.into(),
            Command::Outdent => s.item_outdent.into(),
            Command::Bold => s.item_bold.into(),
            Command::Italic => s.item_italic.into(),
            Command::Underline => s.item_underline.into(),
            Command::Strikethrough => s.item_strikethrough.into(),
            Command::InlineCode => s.item_inline_code.into(),
            Command::InlineMath => s.item_inline_math.into(),
            Command::Superscript => s.item_superscript.into(),
            Command::Subscript => s.item_subscript.into(),
            Command::Link => s.item_link.into(),
            Command::Image => s.item_image.into(),
            Command::CleanupAssets => s.item_cleanup_assets.into(),
            Command::Comment => s.item_comment.into(),
            Command::Cut => s.item_cut.into(),
            Command::Copy => s.item_copy.into(),
            Command::SelectAll => s.item_select_all.into(),
            Command::MoveLineUp => s.item_move_line_up.into(),
            Command::MoveLineDown => s.item_move_line_down.into(),
            Command::DeleteLine => s.item_delete_line.into(),
            Command::JumpTop => s.item_jump_top.into(),
            Command::JumpBottom => s.item_jump_bottom.into(),
        }
    }
}

/// The find bar and what it found.
#[derive(Default)]
struct Find {
    open: bool,
    query: String,
    /// The replacement text, edited in the second row.
    replace: String,
    /// Whether the replacement row is shown.
    replacing: bool,
    /// Index of the match shown as current.
    current: usize,
    /// Asks for the keyboard focus after opening.
    focus: bool,
}

/// The command palette: every command, filtered by what was typed.
#[derive(Default)]
struct Palette {
    open: bool,
    query: String,
    /// Index into the filtered list.
    selected: usize,
    /// Asks for the keyboard focus after opening.
    focus: bool,
}

/// Search across every text file of the open folder.
#[derive(Default)]
struct FolderSearch {
    open: bool,
    query: String,
    /// Path, 0-based line and the line's text for each hit.
    hits: Vec<(PathBuf, usize, String)>,
    /// Asks for the keyboard focus after opening.
    focus: bool,
}

/// A document tab's parts: the whole tab and its close button.
struct Chip {
    response: Response,
    close: Option<Response>,
}

struct Shell {
    lang: Lang,
    /// The active design tokens, rebuilt by [`Shell::set_theme`].
    tokens: Tokens,
    /// Name of the theme whose egui style is installed, so a switch
    /// reinstalls it exactly once.
    applied_theme: Option<&'static str>,
    prefs: colamd_config::Preferences,
    tabs: Vec<Tab>,
    active: Option<usize>,
    next_id: u64,
    /// The folder the sidebar lists.
    folder: Option<PathBuf>,
    expanded: BTreeSet<PathBuf>,
    /// [`tabs::list_tree`] of `folder`, rebuilt when either one changes.
    tree: Vec<TreeEntry>,
    sidebar_visible: bool,
    sidebar_tab: SidebarTab,
    /// Whether the bottom status bar is drawn.
    statusbar: bool,
    /// Width of the sidebar as last drawn.
    sidebar_width: f32,
    /// Editor font size, independent of interface zoom.
    font_size: f32,
    /// Line height as a multiple of the font size.
    line_height: f32,
    /// Width of the document column.
    content_width: f32,
    /// Asks for the keyboard focus to move to the editor.
    focus: bool,
    /// Whether an IME composition (preedit) is live.
    ime_composing: bool,
    /// Where the editor moves the caret to.
    jump: Option<editor::Jump>,
    prompt: Option<Pending>,
    /// A failed file operation: the path and the error.
    error: Option<(PathBuf, String)>,
    /// A file changed on disk while its tab had unsaved edits.
    conflict: Option<PathBuf>,
    /// A tree change waiting for its name.
    tree_edit: Option<TreeEdit>,
    /// Asks for the keyboard focus in the tree edit dialog.
    tree_focus: bool,
    /// A path waiting for the delete confirmation.
    tree_delete: Option<PathBuf>,
    /// Unreferenced images found for the active document, awaiting confirmation.
    asset_cleanup: Option<editor::assets::AssetCleanup>,
    about: bool,
    /// Whether the shortcut sheet is open.
    shortcuts_help: bool,
    /// Whether the settings dialog is open.
    settings: bool,
    /// Id of the tab named in the window title.
    titled: Option<u64>,
    /// Decoded images, kept for the life of the app.
    images: editor::images::Images,
    /// The find bar.
    find: Find,
    /// The folder-wide search window.
    search: FolderSearch,
    /// The command palette.
    palette: Palette,
    /// Whether the page shows the Markdown source instead of the styled text.
    source: bool,
    /// Whether every line but the caret's fades.
    focus_mode: bool,
    /// Whether the view keeps the caret's line centered.
    typewriter: bool,
    /// Whether the page refuses edits (selection and copying still work).
    readonly: bool,
    /// Saved versions of files, on disk.
    history: VersionHistory,
    /// The active document's versions, newest first.
    versions: Vec<HistoryEntry>,
    /// Whether the version history window is open.
    versions_open: bool,
    /// Unsaved buffers found in the recovery folder at startup.
    recovered: Vec<tabs::Recovered>,
    /// The recovery snapshot exists but could not be read; keep it untouched.
    recovery_unreadable: bool,
    /// When the unsaved buffers were last written to the recovery folder.
    backup_at: std::time::Instant,
    /// When autosave last looked at the tabs.
    autosave_at: std::time::Instant,
    /// Last window size, saved on exit.
    window_size: egui::Vec2,
    /// Temporary print PDFs are removed on normal application exit.
    print_temps: Vec<PathBuf>,
    /// Short export status shown in the footer.
    export_status: Option<String>,
    /// The window edge the pointer is dragging, while the system resizes.
    resize: Option<egui::viewport::ResizeDirection>,
    /// Whether the native window chrome was applied; it needs a window.
    chrome_applied: bool,
}

impl Shell {
    fn new(prefs: colamd_config::Preferences) -> Self {
        let mut shell = Self::blank(prefs);
        let recovery_error = match tabs::recover(&recovery_root()) {
            Ok(entries) => {
                shell.recovered = entries;
                None
            }
            Err(error) => Some(error),
        };
        // A path on the command line wins over the last session's documents.
        if std::env::args_os().len() > 1 {
            shell.open_arguments();
        } else {
            shell.open_session();
        }
        if let Some(error) = recovery_error {
            shell.recovery_unreadable = true;
            shell.error = Some((
                recovery_root(),
                format!("{}\n{error}", strings(shell.lang).recovery_unreadable),
            ));
        }
        shell
    }

    /// A fresh shell with no documents; [`Shell::new`] restores the session.
    fn blank(mut prefs: colamd_config::Preferences) -> Self {
        prefs.zoom_factor = clamp_zoom_factor(prefs.zoom_factor);
        let tokens = Tokens::preset(&prefs.theme).unwrap_or_else(Tokens::light);
        let window_size = prefs
            .window_size
            .map_or(egui::vec2(1040.0, 807.0), |(w, h)| egui::vec2(w, h));
        let (font_size, line_height, content_width) =
            (prefs.font_size, prefs.line_height, prefs.content_width);
        Self {
            lang: if prefs.lang == "zh" {
                Lang::Zh
            } else {
                Lang::En
            },
            tokens,
            applied_theme: None,
            sidebar_visible: prefs.sidebar_visible,
            prefs,
            tabs: Vec::new(),
            active: None,
            next_id: 0,
            folder: None,
            expanded: BTreeSet::new(),
            tree: Vec::new(),
            sidebar_tab: SidebarTab::Files,
            statusbar: true,
            sidebar_width: tokens.layout.sidebar_width,
            font_size,
            line_height,
            content_width,
            focus: false,
            ime_composing: false,
            jump: None,
            prompt: None,
            error: None,
            conflict: None,
            tree_edit: None,
            tree_focus: false,
            tree_delete: None,
            asset_cleanup: None,
            about: false,
            shortcuts_help: false,
            settings: false,
            titled: None,
            images: editor::images::Images::default(),
            find: Find::default(),
            search: FolderSearch::default(),
            palette: Palette::default(),
            source: false,
            focus_mode: false,
            typewriter: false,
            readonly: false,
            history: VersionHistory::new(&history_root()),
            versions: Vec::new(),
            versions_open: false,
            recovered: Vec::new(),
            recovery_unreadable: false,
            backup_at: std::time::Instant::now(),
            autosave_at: std::time::Instant::now(),
            window_size,
            print_temps: Vec::new(),
            export_status: None,
            resize: None,
            chrome_applied: false,
        }
    }

    /// Reopens the documents of the last run, skipping ones that are gone.
    fn open_session(&mut self) {
        for path in self.prefs.session.clone() {
            let path = PathBuf::from(path);
            if path.is_file() {
                self.open_file(path);
            }
        }
    }

    fn tokens(&self) -> Tokens {
        let mut tokens = self.tokens;
        tokens.layout.content_max_width = self.content_width;
        tokens.typography.line_height_body = self.line_height;
        tokens
    }

    /// Whether the active theme is a dark one, judged by its page color.
    fn is_dark(&self) -> bool {
        self.tokens.colors.bg.luminance() < 0.5
    }

    fn untitled(&self) -> &'static str {
        strings(self.lang).untitled
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    fn persist(&self) {
        colamd_config::save(&self.prefs);
    }

    // ── Text commands ────────────────────────────────────────────────

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        let index = self.active?;
        self.tabs.get_mut(index)
    }

    /// Applies a Paragraph or Format command to the active editor's
    /// selection and leaves the caret on the command's result.
    fn apply_command(&mut self, ctx: &egui::Context, command: TextCommand) {
        if self.readonly || self.source || self.palette.open || self.modal_open() {
            return;
        }
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = editor::edit_id(tab.id);
        let selection = editor::selection(ctx, id);
        let outcome = match command {
            TextCommand::Wrap(prefix, suffix) => {
                Some(commands::toggle_wrap(&tab.text, selection, prefix, suffix))
            }
            TextCommand::LinePrefix(prefix) => {
                Some(commands::toggle_line_prefix(&tab.text, selection, prefix))
            }
            TextCommand::Heading(level) => Some(commands::set_heading(&tab.text, selection, level)),
            TextCommand::Link => Some(commands::link(&tab.text, selection)),
            TextCommand::Indent => Some(commands::indent(&tab.text, selection, INDENT)),
            TextCommand::Outdent => Some(commands::outdent(&tab.text, selection, INDENT)),
            TextCommand::Table => Some(commands::table(&tab.text, selection)),
            TextCommand::TableRow => {
                commands::table_edit(&tab.text, selection, commands::TableEdit::RowBelow)
            }
            TextCommand::TableRowDelete => {
                commands::table_edit(&tab.text, selection, commands::TableEdit::DeleteRow)
            }
            TextCommand::TableColumn => {
                commands::table_edit(&tab.text, selection, commands::TableEdit::ColumnAfter)
            }
            TextCommand::TableColumnDelete => {
                commands::table_edit(&tab.text, selection, commands::TableEdit::DeleteColumn)
            }
            TextCommand::AlignColumn(align) => commands::align_column(&tab.text, selection, align),
            TextCommand::TableCell(backward) => {
                commands::table_next_cell(&tab.text, selection, backward)
            }
            TextCommand::InsertBlock(block, caret) => {
                Some(commands::insert_block(&tab.text, selection, block, caret))
            }
            TextCommand::ShiftHeading(delta) => {
                Some(commands::shift_heading(&tab.text, selection, delta))
            }
            TextCommand::MoveLines(up) => commands::move_lines(&tab.text, selection, up),
            TextCommand::DeleteLine => Some(commands::delete_lines(&tab.text, selection)),
            TextCommand::TaskStatus => Some(commands::toggle_task(&tab.text, selection)),
        };
        self.apply_outcome(ctx, id, outcome);
    }

    /// Writes a text command's outcome into the active tab and tells the
    /// editor and its undo history about the edit made outside the TextEdit.
    fn apply_outcome(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        outcome: Option<commands::Outcome>,
    ) {
        let Some(outcome) = outcome else {
            return;
        };
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        tab.text = outcome.text;
        tab.edited();
        editor::select_chars(ctx, id, outcome.selection, true);
        editor::text_replaced(ctx, id, None);
        // The edit came from outside the TextEdit; tell its undo history.
        editor::feed_undo(ctx, id, &tab.text);
    }

    /// Whether an image may be inserted into the active editor right now.
    fn can_insert_image(&self) -> bool {
        self.active.is_some()
            && !self.readonly
            && !self.source
            && !self.palette.open
            && !self.modal_open()
    }

    /// Scans the workspace for references to this document's images and offers
    /// to move the unreferenced ones into the asset folder's quarantine.
    fn request_asset_cleanup(&mut self) {
        let Some((path, text)) = self
            .active_tab()
            .and_then(|tab| tab.path.clone().map(|path| (path, tab.text.clone())))
        else {
            return;
        };
        let open: Vec<(Option<&Path>, &str)> = self
            .tabs
            .iter()
            .map(|tab| (tab.path.as_deref(), tab.text.as_str()))
            .collect();
        let result = colamd_fs::list_images(&path).and_then(|images| {
            editor::assets::plan_cleanup(&path, &images, &text, &open, self.folder.as_deref())
        });
        match result {
            Ok(plan) if plan.orphans.is_empty() => {
                self.export_status = Some(strings(self.lang).asset_cleanup_none.into());
            }
            Ok(plan) => self.asset_cleanup = Some(plan),
            Err(error) => self.error = Some((path, error.to_string())),
        }
    }

    /// Reports an image import failure for `path`.
    fn image_error(&mut self, path: PathBuf, error: impl Into<String>) {
        self.error = Some((path, error.into()));
    }

    /// A picker-chosen image is copied beside the document and inserted as a
    /// relative Markdown reference. An unsaved document has no place to put
    /// the copy, so it is refused instead of writing an absolute path.
    fn insert_image(&mut self, ctx: &egui::Context) {
        if !self.can_insert_image() {
            return;
        }
        let Some((id, document)) = self
            .active_tab()
            .map(|tab| (editor::edit_id(tab.id), tab.path.clone()))
        else {
            return;
        };
        if document.is_none() {
            let message = strings(self.lang).image_requires_save;
            self.image_error(PathBuf::from("image"), message);
            return;
        }
        let Some(image) = rfd::FileDialog::new()
            .add_filter(strings(self.lang).image_filter, colamd_fs::IMAGE_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        if !image.is_file() {
            return;
        }
        let image = tabs::plain(&image);
        self.insert_image_from(ctx, id, document, &image);
    }

    /// Copies `source` into the active document's asset folder and inserts its
    /// Markdown reference. The tab is checked again after the file dialog or
    /// clipboard read, so a tab switch in between cannot write into the wrong
    /// document.
    fn insert_image_from(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        document: Option<PathBuf>,
        source: &Path,
    ) {
        if self.active_tab().map(|tab| editor::edit_id(tab.id)) != Some(id) {
            return;
        }
        let Some(document) = document else {
            let message = strings(self.lang).image_requires_save;
            self.image_error(source.to_path_buf(), message);
            return;
        };
        let saved = match colamd_fs::import_image(&document, source) {
            Ok(saved) => saved,
            Err(error) => {
                self.image_error(source.to_path_buf(), error.to_string());
                return;
            }
        };
        self.insert_local_image(ctx, id, &document, &saved);
    }

    /// Inserts a reference to an image already copied into the document's
    /// asset folder, leaving the copy orphaned if the tab changed meanwhile.
    fn insert_local_image(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        document: &Path,
        saved: &Path,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if editor::edit_id(tab.id) != id {
            return;
        }
        let markdown = image_markdown(Some(document), saved);
        let selection = editor::selection(ctx, id);
        let outcome = insert_at(&tab.text, selection, &markdown);
        self.apply_outcome(ctx, id, Some(outcome));
    }

    /// Ctrl+V with an image-only clipboard saves a PNG beside the document and
    /// inserts it. Text on the clipboard always wins so ordinary paste keeps
    /// working; Ctrl+Shift+V is left to the editor's plain-text paste.
    /// `egui-winit` 0.29 consumes Ctrl+V keydown in order to emit
    /// `Event::Paste(text)`, but drops it entirely when the clipboard has no
    /// text. Image-only clipboard paste therefore only leaves the V keyup.
    fn is_image_paste_release(event: &Event) -> bool {
        matches!(
            event,
            Event::Key {
                key: Key::V,
                pressed: false,
                modifiers,
                ..
            } if modifiers.command && !modifiers.shift && !modifiers.alt
        )
    }

    fn paste_image(&mut self, ctx: &egui::Context) {
        if !self.can_insert_image() || self.ime_composing {
            return;
        }
        let Some((id, document)) = self
            .active_tab()
            .map(|tab| (editor::edit_id(tab.id), tab.path.clone()))
        else {
            return;
        };
        let focused = editor::has_text_focus(ctx, id);
        if !focused {
            return;
        }
        if !ctx.input(|input| input.events.iter().any(Self::is_image_paste_release)) {
            return;
        }
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            return;
        };
        let text = clipboard.get_text();
        if text.ok().is_some_and(|text| !text.is_empty()) {
            return;
        }
        let image = clipboard.get_image();
        let Ok(image) = image else {
            return;
        };
        let Some(document) = document else {
            let message = strings(self.lang).image_requires_save;
            self.image_error(PathBuf::from("image"), message);
            return;
        };
        let Ok(rgba) = image::RgbaImage::from_raw(
            u32::try_from(image.width).unwrap_or(0),
            u32::try_from(image.height).unwrap_or(0),
            image.bytes.into_owned(),
        )
        .ok_or(()) else {
            self.image_error(document, strings(self.lang).image_read_failed);
            return;
        };
        let mut png = std::io::Cursor::new(Vec::new());
        if let Err(error) =
            image::DynamicImage::ImageRgba8(rgba).write_to(&mut png, image::ImageFormat::Png)
        {
            self.image_error(document, error.to_string());
            return;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        match colamd_fs::save_image(&document, &format!("pasted-{stamp}.png"), png.get_ref()) {
            Ok(saved) => self.insert_local_image(ctx, id, &document, &saved),
            Err(error) => self.image_error(document, error.to_string()),
        }
    }

    /// Copies the active editor's selection to the clipboard; with `cut`,
    /// also deletes it.
    fn copy_selection(&mut self, ctx: &egui::Context, cut: bool) {
        if cut && self.readonly {
            return;
        }
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = editor::edit_id(tab.id);
        let selection = editor::selection(ctx, id);
        if selection.is_empty() {
            return;
        }
        let bytes = byte_range(&tab.text, selection.clone());
        ctx.copy_text(tab.text[bytes.clone()].to_owned());
        if cut {
            tab.text.replace_range(bytes, "");
            tab.edited();
            editor::select_chars(ctx, id, selection.start..selection.start, true);
            editor::text_replaced(ctx, id, None);
            // The cut came from outside the TextEdit; tell its undo history.
            editor::feed_undo(ctx, id, &tab.text);
        }
    }

    fn select_all(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = editor::edit_id(tab.id);
        // In segmented mode the whole document is split across editors, so
        // "all" means the focused cell or text segment.
        if let Some(range) = editor::active_range(ctx, id) {
            editor::select_chars(ctx, id, range, true);
            return;
        }
        let chars = tab.text.chars().count();
        editor::select_chars(ctx, id, 0..chars, true);
    }

    /// Switches the active tab between LF and CRLF; read-only mode leaves the
    /// document alone.
    fn toggle_line_ending(&mut self) {
        if self.readonly {
            return;
        }
        if let Some(tab) = self.active_tab_mut() {
            tab.toggle_line_ending();
        }
    }

    // ── Documents ─────────────────────────────────────────────────────

    /// `colamd [folder] [file…]` lists the folder in the sidebar and
    /// opens the files.
    fn open_arguments(&mut self) {
        for arg in std::env::args_os().skip(1) {
            let path = PathBuf::from(arg);
            if path.is_dir() {
                self.list_folder(path);
            } else {
                self.open_file(path);
            }
        }
    }

    fn pick_file(&mut self) {
        let dialog = rfd::FileDialog::new().add_filter("Markdown", &["md", "markdown", "txt"]);
        if let Some(path) = dialog.pick_file() {
            self.open_file(path);
        }
    }

    fn pick_folder(&mut self) {
        if let Some(path) = rfd::FileDialog::new().pick_folder() {
            self.list_folder(path);
        }
    }

    /// Makes `path` the folder the sidebar lists, and shows the sidebar.
    fn list_folder(&mut self, path: PathBuf) {
        let path = tabs::plain(&path);
        if self.folder.as_ref() != Some(&path) {
            self.expanded.clear();
        }
        self.folder = Some(path);
        self.refresh_tree();
        self.sidebar_tab = SidebarTab::Files;
        self.set_sidebar(true);
    }

    fn refresh_tree(&mut self) {
        let Some(root) = &self.folder else {
            return;
        };
        self.tree = tabs::list_tree(root, &self.expanded);
    }

    /// Opens `path` in a new tab, or brings the tab that has it to the front.
    fn open_file(&mut self, path: PathBuf) {
        let path = tabs::plain(&path);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.path.as_ref() == Some(&path))
        {
            self.activate(index);
            return;
        }
        let tab = match Tab::open(self.next_id, path.clone()) {
            Ok(tab) => tab,
            Err(error) => {
                let message = if error.kind() == io::ErrorKind::InvalidData {
                    strings(self.lang).not_text.to_owned()
                } else {
                    error.to_string()
                };
                self.error = Some((path, message));
                return;
            }
        };
        self.next_id += 1;
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1);
        self.remember(path);
    }

    /// Keeps `path` first among the recent files, of which ten are kept.
    fn remember(&mut self, path: PathBuf) {
        let text = path.to_string_lossy().into_owned();
        let recent = &mut self.prefs.recent_files;
        recent.retain(|entry| !entry.eq_ignore_ascii_case(&text));
        recent.insert(0, text);
        recent.truncate(10);
        self.persist();
    }

    /// Takes in files that changed on disk: a tab without edits reloads, a
    /// tab with edits asks first.
    fn check_external_change(&mut self, ctx: &egui::Context) {
        for index in 0..self.tabs.len() {
            if !self.tabs[index].externally_modified() {
                continue;
            }
            if self.tabs[index].is_dirty() {
                self.conflict = self.tabs[index].path.clone();
            } else {
                self.reload(index, ctx);
            }
            return;
        }
    }

    /// Reads a tab's file again, replacing its text.
    fn reload(&mut self, index: usize, ctx: &egui::Context) {
        let Some(path) = self.tabs[index].path.clone() else {
            return;
        };
        let id = self.tabs[index].id;
        match Tab::open(id, path.clone()) {
            Ok(mut tab) => {
                // Widget memory is keyed by the stable tab id; never let a
                // replacement buffer reuse the previous revision's spans.
                tab.revision = self.tabs[index].revision.wrapping_add(1);
                self.tabs[index] = tab;
                // The old cursor pointed into text that no longer exists.
                editor::reset_state(ctx, editor::edit_id(id));
            }
            Err(error) => self.error = Some((path, error.to_string())),
        }
    }

    /// Reads the active tab's file again, asking first when it has edits.
    fn reload_active(&mut self, ctx: &egui::Context) {
        let Some(index) = self.active else {
            return;
        };
        if self.tabs[index].is_dirty() {
            self.prompt = Some(Pending::Reload(index));
        } else {
            self.reload(index, ctx);
        }
    }

    /// Saves every tab that has both a path and unsaved changes.
    fn save_all(&mut self) {
        let dirty: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.is_dirty() && tab.path.is_some())
            .map(|(index, _)| index)
            .collect();
        for index in dirty {
            if let Some(path) = self.tabs[index].path.clone() {
                self.save_to(index, path);
            }
        }
    }

    /// Shows the active tab's file in the system file manager.
    fn reveal_active(&mut self) {
        let Some(path) = self.active_tab().and_then(|tab| tab.path.clone()) else {
            return;
        };
        if let Err(error) = colamd_fs::reveal_in_explorer(&path) {
            self.error = Some((path, error.to_string()));
        }
    }

    /// Puts the caret at the start or the end of the active document.
    fn jump(&mut self, ctx: &egui::Context, end: bool) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let id = editor::edit_id(tab.id);
        let caret = if end { tab.text.chars().count() } else { 0 };
        editor::select_chars(ctx, id, caret..caret, true);
        self.focus = true;
    }

    fn activate(&mut self, index: usize) {
        self.active = Some(index);
        self.focus = true;
    }

    fn new_file(&mut self) {
        self.tabs.push(Tab::new(self.next_id));
        self.next_id += 1;
        self.activate(self.tabs.len() - 1);
    }

    /// Starts another copy of the editor in its own window.
    fn new_window(&mut self) {
        let result = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(&exe).spawn().map(|_| exe));
        if let Err(error) = result {
            self.error = Some((PathBuf::from("colamd"), error.to_string()));
        }
    }

    /// Closes a tab; one with unsaved changes asks first.
    fn close_tab(&mut self, index: usize) {
        if self.tabs.get(index).is_some_and(Tab::is_dirty) {
            self.prompt = Some(Pending::Close(index));
            return;
        }
        self.remove_tab(index);
    }

    fn remove_tab(&mut self, index: usize) {
        self.tabs.remove(index);
        self.active = self.active.and_then(|active| match active.cmp(&index) {
            Ordering::Greater => Some(active - 1),
            Ordering::Equal if self.tabs.is_empty() => None,
            Ordering::Equal => Some(index.min(self.tabs.len() - 1)),
            Ordering::Less => Some(active),
        });
        self.focus = self.active.is_some();
    }

    /// Saves the active tab, asking where to put one that was never saved.
    fn save(&mut self) {
        let Some(index) = self.active else {
            return;
        };
        let path = self.tabs.get(index).and_then(|tab| tab.path.clone());
        match path {
            Some(path) => self.save_to(index, path),
            None => self.save_as(index),
        }
    }

    fn save_to(&mut self, index: usize, path: PathBuf) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if let Err(error) = tab.save(path.clone()) {
            self.error = Some((path, error.to_string()));
            return;
        }
        // Every save leaves a version behind, so the history can go back.
        let _ = self.history.record(&path, &tab.text, None);
        self.remember(path);
        // A new file may have appeared in the listed folder.
        self.refresh_tree();
    }

    fn save_as_active(&mut self) {
        if let Some(index) = self.active {
            self.save_as(index);
        }
    }

    fn save_as(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let mut dialog = rfd::FileDialog::new().add_filter("Markdown", &["md"]);
        dialog = match &tab.path {
            Some(path) => dialog
                .set_directory(path.parent().unwrap_or(path))
                .set_file_name(tab.name(self.untitled())),
            None => dialog.set_file_name("untitled.md"),
        };
        let Some(path) = dialog.save_file() else {
            return;
        };
        self.titled = None;
        self.save_to(index, path);
    }

    fn export_html(&mut self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let title = tab.name(self.untitled()).to_owned();
        let markdown = tab.text.clone();
        let document = tab.path.clone();
        let dialog = rfd::FileDialog::new()
            .add_filter("HTML", &["html"])
            .set_file_name(format!("{title}.html"));
        let Some(path) = dialog.save_file() else {
            return;
        };
        let base = document.as_deref().and_then(Path::parent);
        let (html, images) =
            colamd_markdown::export::to_html_document_with_local_images(&markdown, &title, base);
        if let Err(error) = colamd_fs::atomic_write(&path, html.as_bytes()) {
            self.image_error(path, error.to_string());
            return;
        }
        let strings = strings(self.lang);
        self.export_status = Some(strings.html_exported(images.embedded));
        if !images.missing.is_empty() {
            let message = strings.html_missing_images(&images.missing);
            self.image_error(path, message);
        }
    }

    fn export_pdf(&mut self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let title = tab.name(self.untitled()).to_owned();
        let markdown = tab.text.clone();
        let source = tab.path.clone();
        let default_name = title
            .strip_suffix(".md")
            .or_else(|| title.strip_suffix(".markdown"))
            .unwrap_or(&title);
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .set_file_name(format!("{default_name}.pdf"))
            .save_file()
        else {
            return;
        };
        match pdf_export::write_pdf(&markdown, &title, &path, source.as_deref()) {
            Ok(()) => {
                self.export_status = Some(format!("PDF: {}", path.display()));
            }
            Err(error) => self.error = Some((path, error)),
        }
    }

    fn print_pdf(&mut self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let title = tab.name(self.untitled()).to_owned();
        let markdown = tab.text.clone();
        let source = tab.path.clone();
        let path = std::env::temp_dir().join(format!(
            "colamd-print-{}-{}-{}.pdf",
            std::process::id(),
            self.active.unwrap_or(0),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis())
                .unwrap_or(0)
        ));
        if let Err(error) = pdf_export::write_pdf(&markdown, &title, &path, source.as_deref()) {
            self.error = Some((path, error));
            return;
        }
        if chrome::print_pdf(&path).is_err() {
            let message = strings(self.lang).print_failed.to_string();
            self.error = Some((path.clone(), message));
        }
        self.print_temps.push(path);
    }

    // ── Unsaved changes ───────────────────────────────────────────────

    /// The dirty tab the prompt asks about, if any is left.
    fn prompted(&self) -> Option<usize> {
        match self.prompt.as_ref()? {
            Pending::Close(index) => self
                .tabs
                .get(*index)
                .filter(|tab| tab.is_dirty())
                .map(|_| *index),
            Pending::Quit => self.tabs.iter().position(Tab::is_dirty),
            Pending::Delete(path) => self.tabs.iter().position(|tab| {
                tab.is_dirty() && tab.path.as_ref().is_some_and(|open| open.starts_with(path))
            }),
            Pending::Reload(index) => self
                .tabs
                .get(*index)
                .filter(|tab| tab.is_dirty())
                .map(|_| *index),
        }
    }

    /// Carries out what the prompt was waiting for.
    fn resolve_prompt(&mut self, ctx: &egui::Context) {
        match self.prompt.take() {
            Some(Pending::Close(index)) => self.remove_tab(index),
            Some(Pending::Quit) => ctx.send_viewport_cmd(ViewportCommand::Close),
            Some(Pending::Delete(path)) => self.delete_tree_path(path),
            Some(Pending::Reload(index)) => self.reload(index, ctx),
            None => {}
        }
    }

    /// Applies a named tree change: creates the file or folder, or renames.
    fn apply_tree_edit(&mut self, edit: TreeEdit, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        match edit {
            TreeEdit::NewFile { dir, .. } => {
                let path = dir.join(name);
                match colamd_fs::create_file(&path) {
                    Ok(()) => {
                        self.refresh_tree();
                        self.open_file(path);
                    }
                    Err(error) => self.error = Some((path, error.to_string())),
                }
            }
            TreeEdit::NewFolder { dir, .. } => {
                let path = dir.join(name);
                if let Err(error) = colamd_fs::create_dir(&path) {
                    self.error = Some((path, error.to_string()));
                }
                self.refresh_tree();
            }
            TreeEdit::Rename { path, .. } => {
                let Some(parent) = path.parent() else {
                    return;
                };
                let to = parent.join(name);
                if to == path {
                    return;
                }
                match colamd_fs::rename_path(&path, &to) {
                    Ok(()) => {
                        for tab in &mut self.tabs {
                            if tab.path.as_deref() == Some(path.as_path()) {
                                tab.moved_to(to.clone());
                            }
                        }
                        let from = path.to_string_lossy().into_owned();
                        let into = to.to_string_lossy().into_owned();
                        for recent in &mut self.prefs.recent_files {
                            if *recent == from {
                                *recent = into.clone();
                            }
                        }
                        self.refresh_tree();
                    }
                    Err(error) => self.error = Some((path, error.to_string())),
                }
            }
        }
    }

    /// Deletes a path from the folder tree and closes the tabs it held.
    fn delete_tree_path(&mut self, path: PathBuf) {
        self.tree_delete = None;
        match colamd_fs::delete_path(&path) {
            Ok(()) => {
                for index in (0..self.tabs.len()).rev() {
                    if self.tabs[index]
                        .path
                        .as_ref()
                        .is_some_and(|open| open.starts_with(&path))
                    {
                        self.remove_tab(index);
                    }
                }
                self.prefs
                    .recent_files
                    .retain(|entry| !Path::new(entry).starts_with(&path));
                self.refresh_tree();
            }
            Err(error) => self.error = Some((path, error.to_string())),
        }
    }

    /// A close request only goes through when no tab has unsaved changes;
    /// otherwise it is canceled and the prompt takes over.
    fn close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|input| input.viewport().close_requested()) {
            return;
        }
        if self.tabs.iter().any(Tab::is_dirty) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.prompt.is_none() {
                self.prompt = Some(Pending::Quit);
            }
        }
    }

    fn save_prompted(&mut self, ctx: &egui::Context, index: usize) {
        match self.tabs.get(index).and_then(|tab| tab.path.clone()) {
            Some(path) => self.save_to(index, path),
            None => self.save_as(index),
        }
        if self.prompted().is_none() {
            self.resolve_prompt(ctx);
        }
    }

    /// Saves edited documents in the background; untitled ones wait for a path.
    /// The version history is left alone, so autosave does not bury the
    /// versions the user saved by hand.
    fn autosave(&mut self) {
        if !self.prefs.autosave || self.conflict.is_some() || self.prompt.is_some() {
            return;
        }
        if self.autosave_at.elapsed() < std::time::Duration::from_secs(2) {
            return;
        }
        self.autosave_at = std::time::Instant::now();
        for index in 0..self.tabs.len() {
            let path = match &self.tabs[index] {
                tab if tab.is_dirty() => tab.path.clone(),
                _ => None,
            };
            let Some(path) = path else {
                continue;
            };
            let Some(tab) = self.tabs.get_mut(index) else {
                continue;
            };
            if let Err(error) = tab.save(path.clone()) {
                self.error = Some((path, error.to_string()));
            }
        }
    }

    // ── Preferences ───────────────────────────────────────────────────

    fn set_sidebar(&mut self, visible: bool) {
        self.sidebar_visible = visible;
        self.prefs.sidebar_visible = visible;
        self.persist();
    }

    /// Toggles the sidebar's outline, showing the sidebar if needed.
    fn toggle_outline(&mut self) {
        let shown = self.sidebar_visible && self.sidebar_tab == SidebarTab::Outline;
        self.sidebar_tab = SidebarTab::Outline;
        self.set_sidebar(!shown);
    }

    fn set_dark(&mut self, dark: bool) {
        self.set_theme(if dark { "Dark" } else { "Light" });
    }

    fn set_font_size(&mut self, size: f32) {
        let size = clamp_font_size(size);
        if size == self.font_size && size == self.prefs.font_size {
            return;
        }
        self.font_size = size;
        self.prefs.font_size = size;
        self.persist();
    }

    fn set_line_height(&mut self, height: f32) {
        self.line_height = height.clamp(1.0, 3.0);
        self.prefs.line_height = self.line_height;
        self.persist();
    }

    fn set_content_width(&mut self, width: f32) {
        self.content_width = width.clamp(320.0, 1600.0);
        self.prefs.content_width = self.content_width;
        self.persist();
    }

    fn set_autosave(&mut self, on: bool) {
        self.prefs.autosave = on;
        self.persist();
    }

    /// Switches to the named theme preset and remembers it for the next run.
    fn set_theme(&mut self, name: &str) {
        let Some(tokens) = Tokens::preset(name) else {
            return;
        };
        self.tokens = tokens;
        self.prefs.theme = name.to_owned();
        self.persist();
    }

    fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        self.prefs.lang = if lang == Lang::Zh { "zh" } else { "en" }.to_owned();
        self.persist();
    }

    /// Rescales the whole interface and remembers the factor for next launch.
    ///
    /// The native window keeps its physical size, so its logical size changes
    /// in the opposite direction; tracking that here keeps both the window
    /// size saved during zoom (including while maximized) and startup intact.
    fn set_zoom(&mut self, ctx: &egui::Context, factor: f32) {
        let factor = clamp_zoom_factor(factor);
        let previous = self.prefs.zoom_factor;
        if factor == previous {
            return;
        }
        self.window_size *= previous / factor;
        self.prefs.window_size = Some((self.window_size.x, self.window_size.y));
        self.prefs.zoom_factor = factor;
        ctx.set_zoom_factor(factor);
        self.persist();
    }

    /// Applies one keyboard zoom step.
    fn zoom(&mut self, ctx: &egui::Context, step: f32) {
        self.set_zoom(ctx, self.prefs.zoom_factor + step);
    }

    /// Back to 100%.
    fn reset_zoom(&mut self, ctx: &egui::Context) {
        self.set_zoom(ctx, 1.0);
    }

    /// Applies ctrl+wheel and pinch factors accumulated by egui this frame.
    fn wheel_zoom(&mut self, ctx: &egui::Context) {
        let delta = ctx.input(|input| input.zoom_delta());
        if delta != 1.0 {
            self.set_zoom(ctx, self.prefs.zoom_factor * delta);
        }
    }

    // ── Input ─────────────────────────────────────────────────────────

    /// Takes the keys the candidate window uses while a composition is live:
    /// Enter/Tab/Escape/arrows would otherwise also continue lists, indent,
    /// close or commit overlays. egui's `TextEdit` keeps that state across
    /// frames because a candidate window can take an arrow without an IME
    /// event reaching us, so this does too.
    ///
    /// Runs on the raw input before egui sees it (`raw_input_hook`): egui's
    /// focus handling consumes Escape and moves focus on Tab at the start of
    /// the frame, so filtering inside `update` would come too late and the
    /// field would lose focus (and with it the composition) before the
    /// widget could apply it.
    ///
    /// Reading `ImeEvent::Enabled` as "composition started" follows
    /// egui-winit's Windows/macOS mapping. Linux egui-winit 0.29 drops IME
    /// events entirely (winit's X11/Wayland `Ime::Enabled` only means the
    /// field accepts IME), so this state machine covers Windows/macOS only;
    /// revisit it before wiring Linux IME.
    fn filter_ime_input(&mut self, events: &mut Vec<egui::Event>, focused: bool) {
        const KEYS: [Key; 7] = [
            Key::Enter,
            Key::Tab,
            Key::Escape,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ];
        let was_composing = self.ime_composing;
        let mut composing = was_composing;
        let mut ime_frame = was_composing;
        for event in events.iter() {
            match event {
                Event::Ime(egui::ImeEvent::Enabled | egui::ImeEvent::Preedit(_)) => {
                    composing = true;
                    ime_frame = true;
                }
                Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled) => {
                    composing = false;
                    ime_frame = true;
                }
                _ => {}
            }
        }
        if !focused {
            let ended = events.iter().any(|event| {
                matches!(
                    event,
                    Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled)
                )
            });
            if (was_composing || composing) && !ended {
                // Losing the window ends the composition without an IME event
                // here, but egui's `TextEdit` still has the preedit selected.
                // Drop the unfinished preedit and clear egui's IME state so the
                // next ordinary key behaves normally again; a Commit arriving
                // later still lands at the preedit start.
                events.push(Event::Ime(egui::ImeEvent::Preedit(String::new())));
                events.push(Event::Ime(egui::ImeEvent::Disabled));
            }
            composing = false;
        }
        self.ime_composing = composing;
        if !ime_frame {
            return;
        }
        // Presses only: a release still has to reach egui so `keys_down` does
        // not keep the key held after this frame.
        events.retain(|event| {
            !matches!(
                event,
                Event::Key {
                    key,
                    pressed: true,
                    ..
                } if KEYS.contains(key)
            )
        });
    }
    fn shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        // Most specific first: `consume_key` ignores extra Shift and Alt.
        let (
            save_as,
            export,
            open,
            save,
            new,
            new_tab,
            close,
            sidebar,
            fullscreen,
            zoom_in,
            zoom_out,
            zoom_reset,
            search,
            find,
            source,
            replace,
            print,
            palette,
            indent,
            outdent,
            bold,
            italic,
            link,
            math_block,
            move_up,
            move_down,
        ) = ctx.input_mut(|input| {
            (
                input.consume_key(cmd | Modifiers::SHIFT, Key::S),
                input.consume_key(cmd | Modifiers::SHIFT, Key::E),
                input.consume_key(cmd, Key::O),
                input.consume_key(cmd, Key::S),
                input.consume_key(cmd, Key::N),
                input.consume_key(cmd, Key::T),
                input.consume_key(cmd, Key::W),
                input.consume_key(cmd | Modifiers::SHIFT, Key::B),
                input.consume_key(Modifiers::NONE, Key::F11),
                input.consume_key(cmd, Key::Equals) || input.consume_key(cmd, Key::Plus),
                input.consume_key(cmd, Key::Minus),
                input.consume_key(cmd, Key::Num0),
                input.consume_key(cmd | Modifiers::SHIFT, Key::F),
                input.consume_key(cmd, Key::F),
                input.consume_key(cmd, Key::Slash),
                input.consume_key(cmd, Key::H),
                input.consume_key(cmd | Modifiers::SHIFT | Modifiers::ALT, Key::P),
                input.consume_key(cmd | Modifiers::SHIFT, Key::P),
                input.consume_key(cmd, Key::CloseBracket),
                input.consume_key(cmd, Key::OpenBracket),
                input.consume_key(cmd, Key::B),
                input.consume_key(cmd, Key::I),
                input.consume_key(cmd, Key::K),
                input.consume_key(cmd | Modifiers::SHIFT, Key::M),
                input.consume_key(Modifiers::ALT, Key::ArrowUp),
                input.consume_key(Modifiers::ALT, Key::ArrowDown),
            )
        });
        if save_as {
            self.save_as_active();
        }
        if export {
            self.export_html();
        }
        if print {
            self.print_pdf();
        }
        if open {
            self.pick_file();
        }
        if save {
            self.save();
        }
        if new || new_tab {
            self.new_file();
        }
        if close && let Some(index) = self.active {
            self.close_tab(index);
        }
        if sidebar {
            self.set_sidebar(!self.sidebar_visible);
        }
        if fullscreen {
            toggle_fullscreen(ctx);
        }
        if zoom_in {
            self.zoom(ctx, ZOOM_STEP);
        }
        if zoom_out {
            self.zoom(ctx, -ZOOM_STEP);
        }
        if zoom_reset {
            self.reset_zoom(ctx);
        }
        if find {
            self.open_find();
        }
        if search {
            self.open_search();
        }
        if source {
            self.source = !self.source;
        }
        if replace {
            self.open_replace();
        }
        if palette {
            self.open_palette();
        }
        if indent {
            self.apply_command(ctx, TextCommand::Indent);
        }
        if outdent {
            self.apply_command(ctx, TextCommand::Outdent);
        }
        if bold {
            self.apply_command(ctx, TextCommand::Wrap("**", "**"));
        }
        if italic {
            self.apply_command(ctx, TextCommand::Wrap("*", "*"));
        }
        if link {
            self.apply_command(ctx, TextCommand::Link);
        }
        if math_block {
            self.apply_command(ctx, TextCommand::InsertBlock("$$\n\n$$", 3));
        }
        if move_up {
            self.apply_command(ctx, TextCommand::MoveLines(true));
        }
        if move_down {
            self.apply_command(ctx, TextCommand::MoveLines(false));
        }
        self.handle_tab(ctx);
        self.handle_enter(ctx);
        if ctx.input_mut(|input| input.consume_key(cmd, Key::Comma)) {
            self.settings = true;
        }
    }

    /// Tab indents with spaces, or walks a table's cells; Shift+Tab undoes
    /// both. Only while the editor has the focus, so fields and menus keep
    /// their own meaning for the key.
    fn handle_tab(&mut self, ctx: &egui::Context) {
        if self.readonly || self.source || self.palette.open || self.modal_open() {
            return;
        }
        let Some(index) = self.active else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let id = editor::edit_id(tab.id);
        let segmented = editor::is_segmented(ctx, id);
        let focused = if segmented {
            editor::has_editor_focus(ctx, id)
        } else {
            ctx.memory(|memory| memory.has_focus(id))
        };
        if !focused {
            return;
        }
        let backward = ctx.input_mut(|input| input.consume_key(Modifiers::SHIFT, Key::Tab));
        let forward =
            !backward && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Tab));
        if !(backward || forward) {
            return;
        }
        if segmented
            && !self.readonly
            && let Some(changed) = editor::navigate_table(ctx, id, &mut tab.text, backward)
        {
            if changed {
                tab.edited();
                editor::feed_undo(ctx, id, &tab.text);
            }
            return;
        }
        let selection = editor::selection(ctx, id);
        let table = commands::in_table(&tab.text, selection);
        if segmented && table {
            self.apply_command(ctx, TextCommand::TableCell(backward));
        } else {
            self.apply_command(
                ctx,
                if backward {
                    TextCommand::Outdent
                } else {
                    TextCommand::Indent
                },
            );
        }
    }

    /// Enter on a list item, task or blockquote line continues its marker on
    /// the next line, and clears an empty item to leave the block. Runs before
    /// the editor draws, so the TextEdit sees the final text and cursor.
    fn handle_enter(&mut self, ctx: &egui::Context) {
        if self.readonly || self.source || self.palette.open || self.modal_open() {
            return;
        }
        let Some(index) = self.active else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let id = editor::edit_id(tab.id);
        if editor::is_segmented(ctx, id) || !ctx.memory(|memory| memory.has_focus(id)) {
            return;
        }
        // `consume_key` ignores extra Shift/Alt, so require plain Enter and no
        // IME composition first; an IME uses Enter to accept its candidate.
        let plain = ctx.input(|input| {
            input.modifiers == Modifiers::NONE
                && input.key_pressed(Key::Enter)
                && !input
                    .events
                    .iter()
                    .any(|event| matches!(event, Event::Ime(_)))
        });
        if !plain {
            return;
        }
        let selection = editor::selection(ctx, id);
        let Some(outcome) = commands::continue_block(&tab.text, selection) else {
            return;
        };
        if !ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter)) {
            return;
        }
        tab.text = outcome.text;
        tab.edited();
        editor::select_chars(ctx, id, outcome.selection, true);
        // The edit came from outside the TextEdit; tell its undo history.
        editor::feed_undo(ctx, id, &tab.text);
    }

    fn open_palette(&mut self) {
        self.palette.open = true;
        self.palette.focus = true;
        self.palette.query.clear();
        self.palette.selected = 0;
    }

    /// Opens what was dropped on the window, with a hint while it hovers.
    fn dropped_files(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        for file in dropped {
            let Some(path) = file.path else {
                continue;
            };
            if path.is_dir() {
                self.list_folder(path);
            } else if colamd_fs::is_image_file(&path) {
                let Some((id, document)) = self
                    .active_tab()
                    .map(|tab| (editor::edit_id(tab.id), tab.path.clone()))
                else {
                    let message = strings(self.lang).image_requires_save;
                    self.image_error(PathBuf::from("image"), message);
                    continue;
                };
                if !self.can_insert_image() {
                    continue;
                }
                let path = tabs::plain(&path);
                self.insert_image_from(ctx, id, document, &path);
            } else {
                self.open_file(path);
            }
        }
        if ctx.input(|input| input.raw.hovered_files.is_empty()) {
            return;
        }
        let screen = ctx.screen_rect();
        let painter = ctx.debug_painter();
        let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
        let stroke = Stroke::new(control.border_width * 2.0, style::color(colors.accent));
        painter.rect_stroke(
            screen.shrink(control.space_lg),
            control.radius_large,
            stroke,
        );
        let galley = painter.layout_no_wrap(
            strings(self.lang).drop_hint.to_owned(),
            FontId::proportional(typography.h3),
            style::color(colors.text),
        );
        let rect = Rect::from_center_size(
            screen.center(),
            galley.size() + egui::vec2(control.space_xl, control.space_lg),
        );
        painter.rect_filled(rect, control.radius_large, style::color(colors.overlay));
        painter.rect_stroke(
            rect,
            control.radius_large,
            Stroke::new(control.border_width, style::color(colors.border)),
        );
        painter.galley(
            rect.center() - galley.size() / 2.0,
            galley,
            style::color(colors.text),
        );
    }

    fn open_find(&mut self) {
        if self.active.is_some() {
            self.find.open = true;
            self.find.focus = true;
        }
    }

    fn open_replace(&mut self) {
        self.open_find();
        self.find.replacing = true;
    }

    /// Opens the folder-wide search window.
    fn open_search(&mut self) {
        self.search.open = true;
        self.search.focus = true;
    }

    /// Fills the search window with every hit of the query in the folder.
    fn run_search(&mut self) {
        self.search.hits.clear();
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let query = self.search.query.to_lowercase();
        if query.is_empty() {
            return;
        }
        for path in files_under(&folder) {
            let text_file = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| matches!(extension, "md" | "markdown" | "txt"));
            if !text_file {
                continue;
            }
            let Ok(file) = colamd_fs::read_text_file(&path) else {
                continue;
            };
            for (number, line) in file.text.lines().enumerate() {
                if line.to_lowercase().contains(&query) {
                    self.search
                        .hits
                        .push((path.clone(), number, line.trim().to_owned()));
                    if self.search.hits.len() >= SEARCH_HITS {
                        return;
                    }
                }
            }
        }
    }

    /// The folder-wide search window: query, then the hits.
    fn folder_search(&mut self, ctx: &egui::Context, tokens: &Tokens) {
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
                            leading: Some(search_icon),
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
                if self.search.query.trim().is_empty() {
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
            self.open_file(path);
            self.jump = Some(editor::Jump::Line(line));
        }
    }

    fn close_find(&mut self, ctx: &egui::Context) {
        self.find.open = false;
        self.find.focus = false;
        if let Some(tab) = self.active_tab() {
            editor::focus(ctx, editor::edit_id(tab.id));
        }
    }

    /// Installs the active theme's style once per switch: the egui appearance
    /// follows the page's lightness, and the tokens replace that appearance's
    /// default style.
    fn sync_theme(&mut self, ctx: &egui::Context) {
        let tokens = self.tokens;
        if self.applied_theme == Some(tokens.name) {
            return;
        }
        self.applied_theme = Some(tokens.name);
        let dark = self.is_dark();
        let theme = if dark { Theme::Dark } else { Theme::Light };
        ctx.set_style_of(theme, style::style(&tokens));
        ctx.set_theme(theme);
        ctx.send_viewport_cmd(ViewportCommand::SetTheme(if dark {
            egui::SystemTheme::Dark
        } else {
            egui::SystemTheme::Light
        }));
    }

    /// A frameless window has no system grip, so the app hands the edge to
    /// the system as soon as the pointer takes hold of it.
    fn window_resize(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        let screen = ctx.screen_rect();
        let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        if ctx.input(|i| i.pointer.any_released()) {
            self.resize = None;
        }
        // The window controls own their corner; a grip there would fight them.
        let controls = Rect::from_min_max(
            egui::pos2(
                screen.right() - tokens.layout.window_button_width * 3.0,
                screen.top(),
            ),
            egui::pos2(screen.right(), screen.top() + tokens.layout.menubar_height),
        );
        if controls.contains(pointer) {
            return;
        }
        let edge = tokens.layout.resize_edge;
        let left = pointer.x < screen.left() + edge;
        let right = pointer.x > screen.right() - edge;
        let top = pointer.y < screen.top() + edge;
        let bottom = pointer.y > screen.bottom() - edge;
        let direction = match (left, right, top, bottom) {
            (true, _, true, _) => Some(egui::viewport::ResizeDirection::NorthWest),
            (_, true, true, _) => Some(egui::viewport::ResizeDirection::NorthEast),
            (true, _, _, true) => Some(egui::viewport::ResizeDirection::SouthWest),
            (_, true, _, true) => Some(egui::viewport::ResizeDirection::SouthEast),
            (true, _, _, _) => Some(egui::viewport::ResizeDirection::West),
            (_, true, _, _) => Some(egui::viewport::ResizeDirection::East),
            (_, _, true, _) => Some(egui::viewport::ResizeDirection::North),
            (_, _, _, true) => Some(egui::viewport::ResizeDirection::South),
            _ => None,
        };
        let Some(direction) = direction else {
            return;
        };
        ctx.set_cursor_icon(match direction {
            egui::viewport::ResizeDirection::NorthWest => egui::CursorIcon::ResizeNorthWest,
            egui::viewport::ResizeDirection::North => egui::CursorIcon::ResizeNorth,
            egui::viewport::ResizeDirection::NorthEast => egui::CursorIcon::ResizeNorthEast,
            egui::viewport::ResizeDirection::West => egui::CursorIcon::ResizeWest,
            egui::viewport::ResizeDirection::East => egui::CursorIcon::ResizeEast,
            egui::viewport::ResizeDirection::SouthWest => egui::CursorIcon::ResizeSouthWest,
            egui::viewport::ResizeDirection::South => egui::CursorIcon::ResizeSouth,
            egui::viewport::ResizeDirection::SouthEast => egui::CursorIcon::ResizeSouthEast,
        });
        if self.resize.is_none() && ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
            self.resize = Some(direction);
        }
    }

    /// Names the active document in the window title, when it changes.
    fn sync_title(&mut self, ctx: &egui::Context) {
        let id = self.active_tab().map(|tab| tab.id);
        if id == self.titled {
            return;
        }
        self.titled = id;
        let title = match self.active_tab() {
            Some(tab) => format!("{} - ColaMD", tab.name(self.untitled())),
            None => "ColaMD".to_owned(),
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
    }

    // ── Menus ─────────────────────────────────────────────────────────

    fn menu_bar(&mut self, ui: &mut Ui) {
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
        let (undo, redo) = match self.active_tab() {
            Some(tab) if !self.readonly => {
                editor::history_available(ui.ctx(), editor::edit_id(tab.id), &tab.text)
            }
            _ => (false, false),
        };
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
            self.apply_command(ui.ctx(), TextCommand::MoveLines(true));
        }
        if ui
            .add_enabled(active, menu_item(s.item_move_line_down, "Alt+↓"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::MoveLines(false));
        }
        if ui
            .add_enabled(active, menu_item(s.item_delete_line, ""))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::DeleteLine);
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

    /// Undoes or redoes one step in the focused editor widget.
    fn history(&mut self, ctx: &egui::Context, redo: bool) {
        if self.readonly {
            return;
        }
        let Some(tab) = self.active.and_then(|index| self.tabs.get_mut(index)) else {
            return;
        };
        let id = editor::edit_id(tab.id);
        if !editor::history_step(ctx, id, &mut tab.text, redo) {
            return;
        }
        tab.edited();
        let selection = editor::selection(ctx, id);
        self.jump = Some(editor::Jump::Range(byte_range(&tab.text, selection)));
        self.focus = true;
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
                self.apply_command(ui.ctx(), TextCommand::Heading(Some(level)));
            }
        }
        if ui
            .add_enabled(active, menu_item(s.item_paragraph, "").marker("¶"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::Heading(None));
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_heading_up, "").marker("↑"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::ShiftHeading(1));
        }
        if ui
            .add_enabled(active, menu_item(s.item_heading_down, "").marker("↓"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::ShiftHeading(-1));
        }
        menu_separator(ui);
        let prefixes = [
            (s.item_bullet_list, "- ", "•"),
            (s.item_ordered_list, "1. ", "1."),
            (s.item_task_list, "- [ ] ", "[ ]"),
            (s.item_block_quote, "> ", ">"),
        ];
        for (label, prefix, marker) in prefixes {
            if ui
                .add_enabled(active, menu_item(label, "").marker(marker))
                .clicked()
            {
                self.apply_command(ui.ctx(), TextCommand::LinePrefix(prefix));
            }
        }
        if ui
            .add_enabled(active, menu_item(s.item_task_status, "").marker("[x]"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::TaskStatus);
        }
        if ui
            .add_enabled(active, menu_item(s.item_code_block, "").marker("</>"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::Wrap("```\n", "\n```"));
        }
        if ui
            .add_enabled(
                active,
                menu_item(s.item_math_block, "Ctrl+Shift+M").marker("$$"),
            )
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::InsertBlock("$$\n\n$$", 3));
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_table, "").marker("T"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::Table);
        }
        for (label, command) in [
            (s.item_table_row, TextCommand::TableRow),
            (s.item_table_column, TextCommand::TableColumn),
            (s.item_table_row_delete, TextCommand::TableRowDelete),
            (s.item_table_column_delete, TextCommand::TableColumnDelete),
        ] {
            if ui.add_enabled(active, menu_item(label, "")).clicked() {
                self.apply_command(ui.ctx(), command);
            }
        }
        for (label, align) in [
            (s.item_align_left, commands::ColumnAlign::Left),
            (s.item_align_center, commands::ColumnAlign::Center),
            (s.item_align_right, commands::ColumnAlign::Right),
        ] {
            if ui.add_enabled(active, menu_item(label, "")).clicked() {
                self.apply_command(ui.ctx(), TextCommand::AlignColumn(align));
            }
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_horizontal_rule, "").marker("---"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::InsertBlock("---", 3));
        }
        if ui
            .add_enabled(active, menu_item(s.item_toc, "").marker("TOC"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::InsertBlock("[TOC]", 5));
        }
        menu_separator(ui);
        if ui
            .add_enabled(active, menu_item(s.item_indent, "Ctrl+]"))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::Indent);
        }
        if ui
            .add_enabled(active, menu_item(s.item_outdent, "Ctrl+["))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::Outdent);
        }
    }

    fn format_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        let active = self.active.is_some();
        let items = [
            (s.item_bold, "Ctrl+B", "B", TextCommand::Wrap("**", "**")),
            (s.item_italic, "Ctrl+I", "I", TextCommand::Wrap("*", "*")),
            (s.item_underline, "", "U", TextCommand::Wrap("<u>", "</u>")),
            (s.item_strikethrough, "", "S", TextCommand::Wrap("~~", "~~")),
            (s.item_inline_code, "", "</>", TextCommand::Wrap("`", "`")),
            (s.item_inline_math, "", "$$", TextCommand::Wrap("$", "$")),
            (
                s.item_superscript,
                "",
                "x²",
                TextCommand::Wrap("<sup>", "</sup>"),
            ),
            (
                s.item_subscript,
                "",
                "x₂",
                TextCommand::Wrap("<sub>", "</sub>"),
            ),
            (s.item_link, "Ctrl+K", "→", TextCommand::Link),
        ];
        for (label, shortcut, marker, command) in items {
            if ui
                .add_enabled(active, menu_item(label, shortcut).marker(marker))
                .clicked()
            {
                self.apply_command(ui.ctx(), command);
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
            self.apply_command(ui.ctx(), TextCommand::Wrap("<!-- ", " -->"));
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
        for theme in colamd_theme::Theme::presets().into_iter().skip(2) {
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

    // ── Row under the menu bar ────────────────────────────────────────

    /// The strip above the document pane: open documents, then the new-tab
    /// button, so a lone document does not strand it at the far right edge.
    fn tab_row(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let s = strings(self.lang);
        let control = &tokens.control;
        let row = ui.max_rect();
        // The strip shares the page's column so the first tab starts at the
        // sheet's left edge instead of floating off in the desk's gutter.
        let column = page_column(row, tokens);

        let mut strip = ui.new_child(
            UiBuilder::new()
                .id_salt("documents")
                .max_rect(Rect::from_min_max(
                    egui::pos2(column.left() - control.space_xs, row.top()),
                    egui::pos2(row.right() - control.space_md, row.bottom()),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        strip.spacing_mut().item_spacing.x = control.space_xs;
        let (active, tabs) = (self.active, self.tabs.as_slice());
        let (mut activated, mut closing, mut new): (Option<usize>, Option<usize>, bool) =
            (None, None, false);
        ScrollArea::horizontal()
            .auto_shrink([false; 2])
            .show(&mut strip, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    for (index, tab) in tabs.iter().enumerate() {
                        let tab_chip = document_tab(
                            ui,
                            tab.name(s.untitled),
                            Some(index) == active,
                            tab.is_dirty(),
                            tokens,
                        );
                        if tab_chip.close.is_some_and(|close| close.clicked()) {
                            closing = Some(index);
                        } else if tab_chip.response.middle_clicked() {
                            // Middle click closes a tab, like every tabbed app.
                            closing = Some(index);
                        } else if tab_chip.response.clicked() {
                            activated = Some(index);
                        }
                        // The active tab stays in view however many are open.
                        if Some(index) == active
                            && !ui.clip_rect().contains_rect(tab_chip.response.rect)
                        {
                            tab_chip.response.scroll_to_me(Some(Align::Center));
                        }
                    }
                    new = icon_button(ui, tokens, plus_icon)
                        .on_hover_text(s.item_new_file)
                        .clicked();
                });
            });
        if let Some(index) = closing {
            self.close_tab(index);
        }
        if let Some(index) = activated {
            self.activate(index);
        }
        if new {
            self.new_file();
        }
    }

    // ── Sidebar ───────────────────────────────────────────────────────

    /// The sidebar's own view switches, kept under the document strip.
    fn sidebar_tabs(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let s = strings(self.lang);
        let height = tokens.layout.tab_height + tokens.control.space_sm;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
        // The strip's hairline runs the whole width; an active tab paints its
        // own rule over its half.
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - tokens.control.border_width / 2.0,
            Stroke::new(
                tokens.control.border_width,
                style::color(tokens.colors.divider),
            ),
        );
        let mut tabs = ui.new_child(
            UiBuilder::new()
                .id_salt("sidebar tabs")
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        tabs.spacing_mut().item_spacing.x = 0.0;
        let mut switch = None;
        let width = rect.width() / 2.0;
        for (tab, label) in [
            (SidebarTab::Files, s.menu_file),
            (SidebarTab::Outline, s.outline),
        ] {
            if sidebar_tab(&mut tabs, label, self.sidebar_tab == tab, tokens, width).clicked() {
                switch = Some(tab);
            }
        }
        if let Some(tab) = switch {
            self.sidebar_tab = tab;
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, tokens: &Tokens) {
        self.sidebar_tabs(ui, tokens);
        ui.add_space(tokens.control.space_sm);
        match self.sidebar_tab {
            SidebarTab::Files => self.file_tree(ui, tokens),
            SidebarTab::Outline => self.outline(ui, tokens),
        }
        // Keep the panel as wide as it was given, however short the list is.
        ui.expand_to_include_rect(ui.max_rect());
    }

    fn file_tree(&mut self, ui: &mut Ui, tokens: &Tokens) {
        if self.folder.is_none() {
            hint(ui, tokens, strings(self.lang).no_folder_open);
            return;
        }
        let s = strings(self.lang);
        let open = self.active_tab().and_then(|tab| tab.path.as_deref());
        let mut clicked = None;
        let mut menu = None;
        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (index, entry) in self.tree.iter().enumerate() {
                    let selected = open == Some(entry.path.as_path());
                    let row = tree_row(ui, entry, selected, tokens);
                    if row.clicked() {
                        clicked = Some(index);
                    }
                    row.context_menu(|ui| {
                        // A new entry goes next to the click: inside a folder,
                        // or beside a file.
                        let dir = if entry.dir {
                            entry.path.clone()
                        } else {
                            entry.path.parent().unwrap_or(&entry.path).to_path_buf()
                        };
                        if ui.add(menu_item(s.item_new_file, "")).clicked() {
                            menu = Some(TreeMenu::Edit(TreeEdit::NewFile {
                                dir: dir.clone(),
                                name: "untitled.md".to_string(),
                            }));
                            ui.close_menu();
                        }
                        if ui.add(menu_item(s.item_new_folder, "")).clicked() {
                            menu = Some(TreeMenu::Edit(TreeEdit::NewFolder {
                                dir,
                                name: "new-folder".to_string(),
                            }));
                            ui.close_menu();
                        }
                        if ui.add(menu_item(s.item_rename, "")).clicked() {
                            let name = entry
                                .path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            menu = Some(TreeMenu::Edit(TreeEdit::Rename {
                                path: entry.path.clone(),
                                name,
                            }));
                            ui.close_menu();
                        }
                        if ui.add(menu_item(s.item_delete, "")).clicked() {
                            menu = Some(TreeMenu::Delete(entry.path.clone()));
                            ui.close_menu();
                        }
                        if ui.add(menu_item(s.item_reveal, "")).clicked() {
                            menu = Some(TreeMenu::Reveal(entry.path.clone()));
                            ui.close_menu();
                        }
                    });
                }
            });
        // Clicking a folder folds or unfolds it, clicking a document opens it.
        if let Some(index) = clicked
            && let Some(entry) = self.tree.get(index)
        {
            let (path, dir) = (entry.path.clone(), entry.dir);
            if dir {
                if !self.expanded.remove(&path) {
                    self.expanded.insert(path);
                }
                self.refresh_tree();
            } else {
                self.open_file(path);
            }
        }
        match menu {
            Some(TreeMenu::Edit(edit)) => {
                self.tree_edit = Some(edit);
                self.tree_focus = true;
            }
            Some(TreeMenu::Delete(path)) => {
                // A tab with unsaved edits asks before its file goes.
                let dirty = self.tabs.iter().any(|tab| {
                    tab.is_dirty()
                        && tab
                            .path
                            .as_ref()
                            .is_some_and(|open| open.starts_with(&path))
                });
                if dirty {
                    self.prompt = Some(Pending::Delete(path));
                } else {
                    self.tree_delete = Some(path);
                }
            }
            Some(TreeMenu::Reveal(path)) => {
                if let Err(error) = colamd_fs::reveal_in_explorer(&path) {
                    self.error = Some((path, error.to_string()));
                }
            }
            None => {}
        }
    }

    fn outline(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let Some(headings) = self.active_tab().map(|tab| tab.outline.as_slice()) else {
            return;
        };
        if headings.is_empty() {
            hint(ui, tokens, strings(self.lang).outline_empty);
            return;
        }
        // The section the caret is in: its heading is the last one above it.
        let line = self.active_tab().map_or(0, |tab| {
            let caret = editor::selection(ui.ctx(), editor::edit_id(tab.id)).start;
            tab.text
                .chars()
                .take(caret)
                .filter(|char| *char == '\n')
                .count()
        });
        let current = headings
            .iter()
            .rfind(|heading| heading.line <= line)
            .map(|heading| heading.line);
        let mut jump: Option<editor::Jump> = None;
        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The rows are close enough to read as one list.
                ui.spacing_mut().item_spacing.y = 0.0;
                for heading in headings {
                    let active = Some(heading.line) == current;
                    if outline_row(ui, heading, tokens, active).clicked() {
                        jump = Some(editor::Jump::Line(heading.line));
                    }
                }
            });
        self.jump = jump;
    }

    // ── Page and footer ───────────────────────────────────────────────

    fn content(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let (colors, control) = (&tokens.colors, &tokens.control);
        // Without a document there is no page: an empty sheet the size of the
        // window is a big blank, so the invitation sits on the desk instead.
        if !self.active.is_some_and(|index| index < self.tabs.len()) {
            self.empty_state(ui, tokens);
            return;
        }
        // A single sheet of paper floats over the desk. Its width is readable,
        // never a full-width pane, and its height fills the shelf below the docs.
        // Its top hangs from the document strip with square corners, so the
        // active tab reads as attached to the page rather than a separate chip.
        let area = ui.max_rect();
        let margin_y = control.space_md;
        let sheet_width = page_width(area.width(), tokens);
        let sheet_min_height = (area.height() - margin_y).max(1.0);
        let sheet_frame = || {
            egui::Frame::none()
                .fill(style::color(colors.bg))
                .stroke(Stroke::new(
                    control.border_width,
                    style::color(colors.border),
                ))
                .rounding(Rounding {
                    nw: 0.0,
                    ne: 0.0,
                    sw: control.radius_large,
                    se: control.radius_large,
                })
                .shadow(style::shadow(tokens))
        };

        let (jump, font_size) = (self.jump.take(), self.font_size);
        let found = if self.find.open {
            self.active_tab().map(|tab| {
                let matches = editor::find::all(&tab.text, &self.find.query);
                let current =
                    (!matches.is_empty()).then(|| self.find.current.min(matches.len() - 1));
                editor::Found { matches, current }
            })
        } else {
            None
        };
        let tab = self.active.and_then(|index| self.tabs.get_mut(index));
        if let Some(tab) = tab {
            // Find matches jump while the query field keeps the keyboard.
            if jump.is_some() && !self.find.open {
                editor::focus(ui.ctx(), editor::edit_id(tab.id));
            }
            let page = editor::Page {
                jump,
                found,
                source: self.source,
                focus: self.focus_mode,
                typewriter: self.typewriter,
                readonly: self.readonly,
                virtualize: true,
            };
            let images = &mut self.images;
            // The whole sheet, margins and all, moves through one viewport so
            // its top can leave the window like a document page.
            egui::ScrollArea::vertical()
                .id_salt(("editor scroll", tab.id))
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    let side = ((ui.available_width() - sheet_width) * 0.5).max(0.0);
                    sheet_frame()
                        .outer_margin(egui::Margin {
                            left: side,
                            right: side,
                            top: 0.0,
                            bottom: margin_y,
                        })
                        .show(ui, |ui| {
                            ui.set_width(sheet_width);
                            editor::show(ui, tab, tokens, font_size, &page, images);
                            let sheet = ui.min_rect();
                            let bottom = (sheet.top() + sheet_min_height).max(sheet.bottom());
                            ui.expand_to_include_rect(Rect::from_min_max(
                                sheet.left_top(),
                                egui::pos2(sheet.right(), bottom),
                            ));
                        });
                });
            self.find_bar(ui, tokens);
            return;
        }
        let sheet = Rect::from_min_size(
            egui::pos2(area.center().x - sheet_width / 2.0, area.top()),
            egui::vec2(sheet_width, sheet_min_height),
        );
        ui.painter().add(sheet_frame().paint(sheet));
        let mut sheet_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("page sheet")
                .max_rect(sheet)
                .layout(Layout::top_down(Align::Min)),
        );
        sheet_ui.set_clip_rect(sheet);
        self.empty_state(&mut sheet_ui, tokens);
    }

    /// The floating find bar at the top right of the page.
    fn find_bar(&mut self, ui: &mut Ui, tokens: &Tokens) {
        if !self.find.open {
            return;
        }
        let s = strings(self.lang);
        let matches = self
            .active_tab()
            .map(|tab| editor::find::all(&tab.text, &self.find.query))
            .unwrap_or_default();
        let (count, current, replacing) = (matches.len(), self.find.current, self.find.replacing);
        let focus = std::mem::take(&mut self.find.focus);
        let query = &mut self.find.query;
        let replacement = &mut self.find.replace;
        let (mut next, mut prev, mut close, mut changed) = (false, false, false, false);
        let (mut once, mut every) = (false, false);
        let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
        let muted = style::color(colors.text_tertiary);
        let shown = if count == 0 {
            0
        } else {
            current.min(count - 1) + 1
        };
        let counter = format!("{shown}/{count}");
        let counter_width = ui
            .painter()
            .layout_no_wrap(
                counter.clone(),
                FontId::new(typography.caption, FontFamily::Monospace),
                muted,
            )
            .size()
            .x;
        let page = ui.max_rect();
        let bar_width = (tokens.layout.sidebar_width * 1.65)
            .min((page.width() - 2.0 * control.space_md).max(control.hit_min * 4.0));
        let field_width = (bar_width
            - 2.0 * control.hit_min
            - counter_width
            - 8.0 * control.space_xs
            - control.border_width)
            .max(control.hit_min * 4.0);
        // Fixed to the editor's top-right corner, above the scrolled sheet.
        let top = page.top() - ui.ctx().screen_rect().top() + control.space_sm;
        let right = ui.ctx().screen_rect().right() - page.right() + control.space_md;
        egui::Area::new(egui::Id::new("find bar"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, egui::vec2(-right, top))
            .show(ui.ctx(), |ui| {
                style::overlay_frame(tokens, control.space_md).show(ui, |ui| {
                    ui.set_width(bar_width);
                    ui.vertical(|ui| {
                        close = overlay_header(
                            ui,
                            tokens,
                            if replacing {
                                s.item_replace
                            } else {
                                s.item_find
                            },
                            s.close,
                        );
                        ui.add_space(control.space_xs);
                        ui.spacing_mut().item_spacing.x = control.space_xs;
                        ui.horizontal(|ui| {
                            let field = text_input(
                                ui,
                                tokens,
                                query,
                                TextInputOptions {
                                    id: "find query",
                                    hint: s.find_hint,
                                    width: field_width,
                                    font_size: typography.ui,
                                    leading: Some(search_icon),
                                },
                            );
                            if focus {
                                field.request_focus();
                            }
                            changed = field.changed();
                            if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
                            {
                                if ui.input(|input| input.modifiers.shift) {
                                    prev = true;
                                } else {
                                    next = true;
                                }
                                field.request_focus();
                            }
                            let counter_color = if count == 0 && !query.is_empty() {
                                colors.error_text
                            } else {
                                colors.text_tertiary
                            };
                            ui.add_space(control.space_xs);
                            ui.label(
                                RichText::new(counter)
                                    .font(FontId::new(typography.caption, FontFamily::Monospace))
                                    .color(style::color(counter_color)),
                            );
                            vertical_rule(ui, tokens);
                            if icon_button(ui, tokens, find_prev_icon).clicked() {
                                prev = true;
                            }
                            if icon_button(ui, tokens, find_next_icon).clicked() {
                                next = true;
                            }
                        });
                        if replacing {
                            ui.add_space(control.space_sm);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = control.space_sm;
                                text_input(
                                    ui,
                                    tokens,
                                    replacement,
                                    TextInputOptions {
                                        id: "replace text",
                                        hint: s.replace_hint,
                                        width: field_width,
                                        font_size: typography.ui,
                                        leading: None,
                                    },
                                );
                                let has = count > 0;
                                if ui
                                    .add_enabled(
                                        has,
                                        egui::Button::new(s.replace)
                                            .frame(false)
                                            .min_size(egui::vec2(0.0, control.button_height)),
                                    )
                                    .clicked()
                                {
                                    once = true;
                                }
                                if has {
                                    if style::primary_button(
                                        ui,
                                        tokens,
                                        s.replace_all,
                                        egui::vec2(0.0, control.button_height),
                                    )
                                    .clicked()
                                    {
                                        every = true;
                                    }
                                } else {
                                    ui.add_enabled(
                                        false,
                                        egui::Button::new(s.replace_all)
                                            .min_size(egui::vec2(0.0, control.button_height)),
                                    );
                                }
                            });
                        }
                    });
                });
            });
        if close || ui.input(|input| input.key_pressed(Key::Escape)) {
            self.close_find(ui.ctx());
            return;
        }
        if once || every {
            self.replace_matches(ui.ctx(), every);
            return;
        }
        if !(changed || next || prev) {
            return;
        }
        // The bar edits the query this frame, so the matches made above can
        // be one keystroke old: search again before moving the caret.
        if changed {
            self.find.current = 0;
        }
        let count = self.matches().len();
        if next && count > 0 {
            self.find.current = (self.find.current + 1) % count;
        }
        if prev && count > 0 {
            self.find.current = (self.find.current + count - 1) % count;
        }
        self.jump_to_match();
    }

    /// The find bar's matches in the active tab.
    fn matches(&self) -> Vec<Range<usize>> {
        self.active_tab()
            .map(|tab| editor::find::all(&tab.text, &self.find.query))
            .unwrap_or_default()
    }

    /// Selects the current match and scrolls it into view.
    fn jump_to_match(&mut self) {
        let matches = self.matches();
        if matches.is_empty() {
            return;
        }
        self.find.current = self.find.current.min(matches.len() - 1);
        self.jump = Some(editor::Jump::Range(matches[self.find.current].clone()));
    }

    /// Replaces the current match, or every match when `every` is set, and
    /// stays on the same index so the next match follows a single replace.
    fn replace_matches(&mut self, ctx: &egui::Context, every: bool) {
        if self.readonly {
            return;
        }
        if let Some(tab) = self.active.and_then(|index| self.tabs.get_mut(index)) {
            let matches = editor::find::all(&tab.text, &self.find.query);
            let ranges: Vec<Range<usize>> = if every {
                matches
            } else {
                match matches.get(self.find.current) {
                    Some(range) => vec![range.clone()],
                    None => return,
                }
            };
            if editor::find::replace(&mut tab.text, &ranges, &self.find.replace) == 0 {
                return;
            }
            tab.edited();
            editor::text_replaced(ctx, editor::edit_id(tab.id), None);
            editor::feed_undo(ctx, editor::edit_id(tab.id), &tab.text);
        }
        if every {
            self.find.current = 0;
        }
        self.jump_to_match();
    }

    /// The page shown while no document is open.
    fn empty_state(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let s = strings(self.lang);
        let (layout, typography, colors) = (&tokens.layout, &tokens.typography, &tokens.colors);
        // The same column and breathing room the editor uses, so switching
        // between an open tab and this empty page does not move the text.
        let available = ui.available_size();
        let column = available.x.min(layout.content_max_width);
        let padding = editor::page_padding(available, tokens);
        let left = ui.min_rect().left() + (available.x - column) / 2.0 + padding.left;
        let width = column - padding.left - padding.right;
        // Title, caption and the buttons, stacked in the vertical middle.
        let gap = tokens.control.space_lg;
        let height = typography.h1 * typography.line_height_heading
            + gap
            + typography.ui * typography.line_height_ui
            + gap
            + tokens.control.button_height * 2.0
            + tokens.control.space_sm;
        let band = Rect::from_min_size(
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
        page.add_space(gap);
        // Stacked, not side by side: a horizontal layout fills the page's
        // width and would sit on the left instead of under the title. Both
        // buttons are as wide as the wider label, so they line up.
        let font = FontId::new(typography.ui, FontFamily::Proportional);
        let widest = [s.new_file, s.open_file]
            .into_iter()
            .map(|label| {
                page.fonts(|fonts| {
                    fonts
                        .layout_no_wrap(label.to_owned(), font.clone(), Color32::PLACEHOLDER)
                        .size()
                        .x
                })
            })
            .fold(0.0_f32, f32::max);
        let size = egui::vec2(widest + 2.0 * tokens.control.space_md, 0.0);
        let new = style::primary_button(&mut page, tokens, s.new_file, size).clicked();
        page.add_space(tokens.control.space_sm);
        let open = style::secondary_button(&mut page, tokens, s.open_file, size).clicked();
        if new {
            self.new_file();
        }
        if open {
            self.pick_file();
        }
    }

    fn footer(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let s = strings(self.lang);
        let (rect, control) = (ui.max_rect(), &tokens.control);
        let mut counts = ui.new_child(
            UiBuilder::new()
                .id_salt("counts")
                .max_rect(Rect::from_min_max(
                    egui::pos2(rect.left() + control.space_lg, rect.top()),
                    egui::pos2(rect.center().x, rect.bottom()),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        counts.spacing_mut().item_spacing.x = control.space_lg;
        if let Some(tab) = self.active_tab() {
            let muted = style::color(tokens.colors.text_tertiary);
            let count = |text: &str| {
                egui::Label::new(
                    RichText::new(text)
                        .text_style(TextStyle::Small)
                        .color(muted),
                )
            };
            counts.add(count(&s.lines(tab.lines)));
            counts.add(count(&s.words(tab.words)));
            counts.add(count(tab.encoding_name()));
            counts.add(count(tab.line_ending_name()));
            if let Some(status) = &self.export_status {
                counts.add(count(status));
            }
            // Hovering the counts gives the rest of the numbers.
            let chars = tab.text.chars().count();
            let tight = tab.text.chars().filter(|c| !c.is_whitespace()).count();
            let details = [
                s.lines(tab.lines),
                s.words(tab.words),
                s.characters(chars),
                s.characters_no_spaces(tight),
            ]
            .join("\n");
            let response = counts.interact(
                counts.min_rect(),
                egui::Id::new("counts details"),
                Sense::hover(),
            );
            response.on_hover_text(details);
        }
        let mut corner = ui.new_child(
            UiBuilder::new()
                .id_salt("footer corner")
                .max_rect(Rect::from_min_max(
                    egui::pos2(rect.center().x, rect.top()),
                    egui::pos2(rect.right() - control.space_xs, rect.bottom()),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        let toggle =
            icon_button(&mut corner, tokens, sidebar_icon).on_hover_text(s.item_toggle_sidebar);
        if toggle.clicked() {
            self.set_sidebar(!self.sidebar_visible);
        }
    }

    // ── Dialogs ───────────────────────────────────────────────────────

    /// The active document's saved versions, with a way back.
    fn versions(&mut self, ctx: &egui::Context, tokens: &Tokens) {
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

    /// Loads the active document's versions and opens the window on them.
    fn open_versions(&mut self) {
        self.versions = self
            .active
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| tab.path.clone())
            .map(|path| self.history.list(&path))
            .unwrap_or_default();
        self.versions_open = true;
    }

    /// Puts a saved version back into the active tab, keeping the text it
    /// replaces as a version of its own.
    fn restore_version(&mut self, id: &str, ctx: &egui::Context) {
        let Some(index) = self.active else {
            return;
        };
        let Some(path) = self.tabs[index].path.clone() else {
            return;
        };
        let Ok(text) = self.history.read(&path, id) else {
            return;
        };
        let _ = self.history.record(&path, &self.tabs[index].text, None);
        let tab = &mut self.tabs[index];
        tab.text = text;
        tab.edited();
        // The old cursor points into text that no longer exists.
        editor::reset_state(ctx, editor::edit_id(tab.id));
        self.versions = self.history.list(&path);
        self.focus = true;
    }

    /// Whether a modal dialog is covering the editor, so shortcuts that edit
    /// the document must not reach the view behind it.
    fn modal_open(&self) -> bool {
        self.prompted().is_some()
            || self.error.is_some()
            || self.conflict.is_some()
            || self.about
            || self.shortcuts_help
            || self.settings
            || self.versions_open
            || self.search.open
            || self.tree_edit.is_some()
            || self.tree_delete.is_some()
            || self.asset_cleanup.is_some()
            || !self.recovered.is_empty()
    }

    fn dialogs(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        let s = strings(self.lang);
        let any_modal = self.modal_open();
        if any_modal {
            modal_backdrop(ctx, tokens, "dialog backdrop");
        }
        let escape = ctx.input(|input| input.key_pressed(Key::Escape));

        if let Some(index) = self.prompted() {
            // Escape answers "cancel".
            let mut decision = ctx
                .input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
                .then_some(Decision::Cancel);
            let name = self.tabs[index].name(s.untitled).to_owned();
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
                        if style::secondary_button(ui, tokens, s.dont_save, egui::Vec2::ZERO)
                            .clicked()
                        {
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
                Some(Decision::Cancel) => self.prompt = None,
                Some(Decision::Discard) => {
                    self.tabs[index].discard();
                    self.resolve_prompt(ctx);
                }
                Some(Decision::Save) => self.save_prompted(ctx, index),
                None => {}
            }
        }

        if let Some((path, error)) = &self.error {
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
                self.error = None;
            }
        }

        if let Some(path) = self.conflict.clone() {
            let mut dismiss = escape;
            let (mut reload, mut keep) = (false, false);
            let shown = overlay_dialog(
                ctx,
                tokens,
                "file conflict",
                s.conflict_title,
                s.close,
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
                        if style::secondary_button(ui, tokens, s.keep_mine, egui::Vec2::ZERO)
                            .clicked()
                        {
                            keep = true;
                        }
                    });
                },
            );
            if shown.is_some_and(|(_, closed)| closed) {
                dismiss = true;
            }
            if reload || keep || dismiss {
                self.conflict = None;
                if let Some(index) = self
                    .tabs
                    .iter()
                    .position(|tab| tab.path.as_deref() == Some(path.as_path()))
                {
                    if reload {
                        self.reload(index, ctx);
                    } else {
                        // Keep the edits; watch for the next change.
                        self.tabs[index].rearm();
                    }
                }
            }
        }

        if self.about {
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
                        let side = tokens.control.space_xl * 2.0;
                        let (mark, _) =
                            ui.allocate_exact_size(egui::vec2(side, side), Sense::hover());
                        let painter = ui.painter();
                        painter.rect_filled(
                            mark,
                            Rounding::same(tokens.control.radius_large),
                            style::color(tokens.colors.accent_fill),
                        );
                        painter.text(
                            mark.center(),
                            Align2::CENTER_CENTER,
                            "C",
                            FontId::new(tokens.typography.h2, FontFamily::Name(fonts::BOLD.into())),
                            style::color(tokens.colors.on_accent),
                        );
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
                self.about = false;
            }
        }

        if self.shortcuts_help {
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
                        (s.menu_file, ""),
                        (s.new_file, "Ctrl+N"),
                        (s.open_file, "Ctrl+O"),
                        (s.save, "Ctrl+S"),
                        (s.item_save_as, "Ctrl+Shift+S"),
                        (s.item_export_html, "Ctrl+Shift+E"),
                        (s.item_export_pdf, ""),
                        (s.item_print, "Ctrl+Shift+Alt+P"),
                        (s.item_close_tab, "Ctrl+W"),
                        (s.settings, "Ctrl+,"),
                        (s.menu_edit, ""),
                        (s.item_find, "Ctrl+F"),
                        (s.replace, "Ctrl+H"),
                        (s.item_search_folder, "Ctrl+Shift+F"),
                        (s.command_palette, "Ctrl+Shift+P"),
                        (s.item_undo, "Ctrl+Z"),
                        (s.item_redo, "Ctrl+Y"),
                    ];
                    let right = [
                        (s.menu_paragraph, ""),
                        (s.item_indent, "Ctrl+]"),
                        (s.item_outdent, "Ctrl+["),
                        (s.item_math_block, "Ctrl+Shift+M"),
                        (s.menu_format, ""),
                        (s.item_bold, "Ctrl+B"),
                        (s.item_italic, "Ctrl+I"),
                        (s.item_link, "Ctrl+K"),
                        (s.menu_view, ""),
                        (s.item_toggle_sidebar, "Ctrl+Shift+B"),
                        (s.item_source_mode, "Ctrl+/"),
                        (s.item_zoom_in, "Ctrl+="),
                        (s.item_zoom_out, "Ctrl+-"),
                        (s.item_zoom_reset, "Ctrl+0"),
                        (s.item_fullscreen, "F11"),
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
                self.shortcuts_help = false;
            }
        }

        if self.settings {
            let (mut lang, mut dark, mut sidebar) =
                (self.lang, self.is_dark(), self.sidebar_visible);
            let (mut font_size, mut line_height, mut content_width) =
                (self.font_size, self.line_height, self.content_width);
            let mut autosave = self.prefs.autosave;
            let mut close = escape;
            let shown = overlay_dialog(
                ctx,
                tokens,
                "settings",
                s.settings,
                s.close,
                tokens.layout.sidebar_width * 1.65,
                |ui| {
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
            if lang != self.lang {
                self.set_lang(lang);
            }
            if dark != self.is_dark() {
                self.set_dark(dark);
            }
            if sidebar != self.sidebar_visible {
                self.set_sidebar(sidebar);
            }
            if font_size != self.font_size {
                self.set_font_size(font_size);
            }
            if line_height != self.line_height {
                self.set_line_height(line_height);
            }
            if content_width != self.content_width {
                self.set_content_width(content_width);
            }
            if autosave != self.prefs.autosave {
                self.set_autosave(autosave);
            }
            if close {
                self.settings = false;
            }
        }
        if let Some(edit) = &self.tree_edit {
            let (id, title, name) = match edit {
                TreeEdit::NewFile { name, .. } => ("new file", s.item_new_file, name),
                TreeEdit::NewFolder { name, .. } => ("new folder", s.item_new_folder, name),
                TreeEdit::Rename { name, .. } => ("rename", s.item_rename, name),
            };
            let mut name = name.clone();
            let (mut commit, mut cancel) = (false, escape);
            let mut focus = self.tree_focus;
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
                        if style::primary_button(ui, tokens, s.confirm, egui::Vec2::ZERO).clicked()
                        {
                            commit = true;
                        }
                        if style::ghost_button(ui, tokens, s.cancel, egui::Vec2::ZERO).clicked() {
                            cancel = true;
                        }
                    });
                },
            );
            self.tree_focus = focus;
            if shown.is_some_and(|(_, closed)| closed) {
                cancel = true;
            }
            if commit {
                if let Some(edit) = self.tree_edit.take() {
                    self.apply_tree_edit(edit, &name);
                }
            } else if cancel {
                self.tree_edit = None;
            } else if let Some(edit) = self.tree_edit.as_mut() {
                match edit {
                    TreeEdit::NewFile { name: current, .. }
                    | TreeEdit::NewFolder { name: current, .. }
                    | TreeEdit::Rename { name: current, .. } => *current = name,
                }
            }
        }

        if let Some(path) = self.tree_delete.clone() {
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
                        if style::primary_button(ui, tokens, s.confirm_delete, egui::Vec2::ZERO)
                            .clicked()
                        {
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
                self.delete_tree_path(path);
            } else if cancel {
                self.tree_delete = None;
            }
        }

        if let Some(plan) = self.asset_cleanup.clone() {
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
                        if style::primary_button(
                            ui,
                            tokens,
                            s.asset_cleanup_confirm,
                            egui::Vec2::ZERO,
                        )
                        .clicked()
                        {
                            confirm = true;
                        }
                        if style::secondary_button(ui, tokens, s.cancel, egui::Vec2::ZERO).clicked()
                        {
                            cancel = true;
                        }
                    });
                },
            );
            if shown.is_some_and(|(_, closed)| closed) {
                cancel = true;
            }
            if confirm {
                match colamd_fs::quarantine_images(&plan.document, &plan.orphans) {
                    Ok(done) => {
                        self.export_status =
                            Some(strings(self.lang).assets_quarantined(done.moved.len()));
                    }
                    Err(error) => {
                        self.error = Some((plan.document.clone(), error.to_string()));
                    }
                }
                self.asset_cleanup = None;
            } else if cancel {
                self.asset_cleanup = None;
            }
        }

        self.versions(ctx, tokens);
        self.folder_search(ctx, tokens);

        if !self.recovered.is_empty() {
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
                            for entry in &self.recovered {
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
                        if style::primary_button(ui, tokens, s.restore, egui::Vec2::ZERO).clicked()
                        {
                            restore = true;
                        }
                        if style::secondary_button(ui, tokens, s.discard, egui::Vec2::ZERO)
                            .clicked()
                        {
                            discard = true;
                        }
                    });
                },
            );
            if restore {
                for entry in std::mem::take(&mut self.recovered) {
                    self.restore(entry);
                }
                let _ = std::fs::remove_dir_all(recovery_root());
            } else if discard {
                self.recovered.clear();
                let _ = std::fs::remove_dir_all(recovery_root());
            }
        }
    }

    /// Reopens a buffer from the recovery folder: in its file when that still
    /// exists, as a new document otherwise.
    fn restore(&mut self, entry: tabs::Recovered) {
        if let Some(path) = entry.path.filter(|path| path.is_file()) {
            self.open_file(path);
            if let Some(tab) = self.active_tab_mut() {
                tab.text = entry.text;
                tab.edited();
            }
            return;
        }
        let mut tab = Tab::new(self.next_id);
        self.next_id += 1;
        tab.text = entry.text;
        tab.edited();
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1);
    }
    // ── Command palette ───────────────────────────────────────────────

    /// The command palette: a query field over the filtered commands.
    fn palette(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        if !self.palette.open {
            return;
        }
        let s = strings(self.lang);
        let query = self.palette.query.to_lowercase();
        let matches: Vec<Command> = Command::ALL
            .into_iter()
            .filter(|command| command.label(self.lang).to_lowercase().contains(&query))
            .collect();
        let last = matches.len().saturating_sub(1);
        // The arrows move the selection before the list is drawn.
        ctx.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                self.palette.selected = (self.palette.selected + 1).min(last);
            }
            if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                self.palette.selected = self.palette.selected.saturating_sub(1);
            }
        });
        self.palette.selected = self.palette.selected.min(last);
        let mut run = None;
        let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
        let screen = ctx.screen_rect();
        let padding = control.space_lg;
        let width = tokens.layout.palette_width.min(
            (screen.width() - 2.0 * (control.space_lg + padding)).max(control.space_xl * 12.0),
        );
        let outside = modal_backdrop(ctx, tokens, "palette backdrop").clicked();
        egui::Area::new(egui::Id::new("command palette"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_TOP, egui::vec2(0.0, typography.h1 * 1.8))
            .show(ctx, |ui| {
                style::overlay_frame(tokens, padding).show(ui, |ui| {
                    ui.set_width(width);
                    overlay_title(ui, tokens, s.command_palette);
                    ui.add_space(control.space_sm);
                    let field = text_input(
                        ui,
                        tokens,
                        &mut self.palette.query,
                        TextInputOptions {
                            id: "palette query",
                            hint: s.palette_hint,
                            width: width - 2.0 * control.space_md,
                            font_size: typography.h4,
                            leading: Some(search_icon),
                        },
                    );
                    if std::mem::take(&mut self.palette.focus) {
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        run = matches.get(self.palette.selected).copied();
                    }
                    ui.add_space(control.space_sm);
                    if matches.is_empty() {
                        ui.add_space(control.space_xl);
                        ui.vertical_centered(|ui| {
                            dialog_copy(ui, tokens, s.palette_empty);
                        });
                        ui.add_space(control.space_xl);
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("palette matches")
                            .max_height(control.button_height * 8.0 + control.space_xs * 16.0)
                            .show(ui, |ui| {
                                // Rows read as one list, not as spaced paragraphs.
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for (index, command) in matches.iter().enumerate() {
                                    let selected = index == self.palette.selected;
                                    if palette_row(ui, tokens, &command.label(self.lang), selected)
                                        .clicked()
                                    {
                                        run = Some(*command);
                                    }
                                }
                            });
                    }
                    ui.add_space(control.space_sm);
                    let (rule, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), control.border_width),
                        Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(rule, Rounding::ZERO, style::color(colors.border));
                    ui.add_space(control.space_sm);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = control.space_xs;
                        kbd(ui, tokens, "↑↓");
                        ui.label(
                            RichText::new(s.palette_select)
                                .font(FontId::proportional(typography.caption))
                                .color(style::color(colors.text_tertiary)),
                        );
                        ui.add_space(control.space_sm);
                        kbd(ui, tokens, "Enter");
                        ui.label(
                            RichText::new(s.palette_run)
                                .font(FontId::proportional(typography.caption))
                                .color(style::color(colors.text_tertiary)),
                        );
                        ui.add_space(control.space_sm);
                        kbd(ui, tokens, "Esc");
                        ui.label(
                            RichText::new(s.close)
                                .font(FontId::proportional(typography.caption))
                                .color(style::color(colors.text_tertiary)),
                        );
                    });
                });
            });
        if outside || ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.close_palette(ctx);
            return;
        }
        if let Some(command) = run {
            self.close_palette(ctx);
            self.run_command(command, ctx);
        }
    }

    /// Closes the palette and gives the keyboard back to the editor.
    fn close_palette(&mut self, ctx: &egui::Context) {
        self.palette.open = false;
        self.palette.focus = false;
        if let Some(tab) = self.active_tab() {
            editor::focus(ctx, editor::edit_id(tab.id));
        }
    }

    /// Runs a palette command; the menus offer the same actions.
    fn run_command(&mut self, command: Command, ctx: &egui::Context) {
        match command {
            Command::Undo => self.history(ctx, false),
            Command::Redo => self.history(ctx, true),
            Command::New => self.new_file(),
            Command::Open => self.pick_file(),
            Command::OpenFolder => self.pick_folder(),
            Command::Save => self.save(),
            Command::SaveAs => self.save_as_active(),
            Command::ExportHtml => self.export_html(),
            Command::ExportPdf => self.export_pdf(),
            Command::Print => self.print_pdf(),
            Command::Find => self.open_find(),
            Command::Replace => self.open_replace(),
            Command::SearchFolder => self.open_search(),
            Command::SourceMode => self.source = !self.source,
            Command::ToggleSidebar => self.set_sidebar(!self.sidebar_visible),
            Command::Settings => self.settings = true,
            Command::About => self.about = true,
            Command::ZoomIn => self.zoom(ctx, ZOOM_STEP),
            Command::ZoomOut => self.zoom(ctx, -ZOOM_STEP),
            Command::ZoomReset => self.reset_zoom(ctx),
            Command::Fullscreen => toggle_fullscreen(ctx),
            Command::LightTheme => self.set_dark(false),
            Command::DarkTheme => self.set_dark(true),
            Command::CloseTab => {
                if let Some(index) = self.active {
                    self.close_tab(index);
                }
            }
            Command::TableRow => self.apply_command(ctx, TextCommand::TableRow),
            Command::TableColumn => self.apply_command(ctx, TextCommand::TableColumn),
            Command::TableRowDelete => self.apply_command(ctx, TextCommand::TableRowDelete),
            Command::TableColumnDelete => self.apply_command(ctx, TextCommand::TableColumnDelete),
            Command::LineEnding => {
                self.toggle_line_ending();
            }
            Command::AlignLeft => {
                self.apply_command(ctx, TextCommand::AlignColumn(commands::ColumnAlign::Left));
            }
            Command::AlignCenter => {
                self.apply_command(ctx, TextCommand::AlignColumn(commands::ColumnAlign::Center));
            }
            Command::AlignRight => {
                self.apply_command(ctx, TextCommand::AlignColumn(commands::ColumnAlign::Right));
            }
            Command::Heading(level) => {
                self.apply_command(ctx, TextCommand::Heading(Some(level)));
            }
            Command::Paragraph => self.apply_command(ctx, TextCommand::Heading(None)),
            Command::HeadingUp => self.apply_command(ctx, TextCommand::ShiftHeading(1)),
            Command::HeadingDown => self.apply_command(ctx, TextCommand::ShiftHeading(-1)),
            Command::BulletList => self.apply_command(ctx, TextCommand::LinePrefix("- ")),
            Command::OrderedList => self.apply_command(ctx, TextCommand::LinePrefix("1. ")),
            Command::TaskList => self.apply_command(ctx, TextCommand::LinePrefix("- [ ] ")),
            Command::TaskStatus => self.apply_command(ctx, TextCommand::TaskStatus),
            Command::BlockQuote => self.apply_command(ctx, TextCommand::LinePrefix("> ")),
            Command::CodeBlock => self.apply_command(ctx, TextCommand::Wrap("```\n", "\n```")),
            Command::MathBlock => self.apply_command(ctx, TextCommand::InsertBlock("$$\n\n$$", 3)),
            Command::Table => self.apply_command(ctx, TextCommand::Table),
            Command::HorizontalRule => {
                self.apply_command(ctx, TextCommand::InsertBlock("---", 3));
            }
            Command::TableOfContents => {
                self.apply_command(ctx, TextCommand::InsertBlock("[TOC]", 5));
            }
            Command::Indent => self.apply_command(ctx, TextCommand::Indent),
            Command::Outdent => self.apply_command(ctx, TextCommand::Outdent),
            Command::Bold => self.apply_command(ctx, TextCommand::Wrap("**", "**")),
            Command::Italic => self.apply_command(ctx, TextCommand::Wrap("*", "*")),
            Command::Underline => self.apply_command(ctx, TextCommand::Wrap("<u>", "</u>")),
            Command::Strikethrough => self.apply_command(ctx, TextCommand::Wrap("~~", "~~")),
            Command::InlineCode => self.apply_command(ctx, TextCommand::Wrap("`", "`")),
            Command::InlineMath => self.apply_command(ctx, TextCommand::Wrap("$", "$")),
            Command::Superscript => {
                self.apply_command(ctx, TextCommand::Wrap("<sup>", "</sup>"));
            }
            Command::Subscript => {
                self.apply_command(ctx, TextCommand::Wrap("<sub>", "</sub>"));
            }
            Command::Link => self.apply_command(ctx, TextCommand::Link),
            Command::Image => self.insert_image(ctx),
            Command::CleanupAssets => self.request_asset_cleanup(),
            Command::Comment => self.apply_command(ctx, TextCommand::Wrap("<!-- ", " -->")),
            Command::Cut => self.copy_selection(ctx, true),
            Command::Copy => self.copy_selection(ctx, false),
            Command::SelectAll => self.select_all(ctx),
            Command::MoveLineUp => self.apply_command(ctx, TextCommand::MoveLines(true)),
            Command::MoveLineDown => self.apply_command(ctx, TextCommand::MoveLines(false)),
            Command::DeleteLine => self.apply_command(ctx, TextCommand::DeleteLine),
            Command::JumpTop => self.jump(ctx, true),
            Command::JumpBottom => self.jump(ctx, false),
        }
    }
}

// ── Small parts ────────────────────────────────────────────────────────

/// One entry of a dropdown menu: a full-width row with a marker gutter, the
/// label and a right-aligned shortcut. Menus draw these instead of buttons so
/// every entry lines up, rows stay compact and shortcuts share one edge.
struct MenuRow<'a> {
    label: &'a str,
    shortcut: &'a str,
    marker: &'a str,
    checked: bool,
}

impl MenuRow<'_> {
    /// Puts a short glyph (`H1`, `•`, `$$`, ...) in the left gutter.
    fn marker(mut self, marker: &'static str) -> Self {
        self.marker = marker;
        self
    }
}

impl Widget for MenuRow<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let spacing = ui.spacing().clone();
        let height = spacing.interact_size.y;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let visuals = ui.visuals().clone();
        let enabled = ui.is_enabled();
        if enabled && response.hovered() {
            ui.painter().rect_filled(
                rect,
                visuals.widgets.hovered.rounding,
                visuals.widgets.hovered.weak_bg_fill,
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
            check_mark(
                painter,
                egui::pos2(left + gutter / 2.0, middle),
                Stroke::new(spacing.interact_size.y / 16.0, text_color),
            );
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
        let label = painter.layout_no_wrap(self.label.to_owned(), label_font, text_color);
        painter.galley(
            egui::pos2(left + gutter, middle - label.size().y / 2.0),
            label,
            text_color,
        );
        if !self.shortcut.is_empty() {
            let shortcut = painter.layout_no_wrap(self.shortcut.to_owned(), small_font, muted);
            painter.galley(
                egui::pos2(
                    rect.right() - spacing.button_padding.x - shortcut.size().x,
                    middle - shortcut.size().y / 2.0,
                ),
                shortcut,
                muted,
            );
        }
        if response.clicked() {
            ui.close_menu();
        }
        response
    }
}

fn menu_item<'a>(label: &'a str, shortcut: &'a str) -> MenuRow<'a> {
    MenuRow {
        label,
        shortcut,
        marker: "",
        checked: false,
    }
}

/// One dropdown's body: rows sit flush (each keeps its own hit area), the
/// popup has a stable width, and a menu taller than the window scrolls instead
/// of running off the screen.
fn menu_frame(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing.y = 0.0;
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
}

/// A group divider with its own breathing room, since rows sit flush.
fn menu_separator(ui: &mut Ui) {
    ui.add(egui::Separator::default().spacing(ui.spacing().interact_size.y * 0.4));
}

/// Gutter markers for the six heading levels.
const HEADING_MARKERS: [&str; 6] = ["H1", "H2", "H3", "H4", "H5", "H6"];

/// A hairline that separates groups inside a horizontal toolbar.
fn vertical_rule(ui: &mut Ui, tokens: &Tokens) {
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
fn search_result_row(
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
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            Rounding::same(control.radius_small),
            style::inset(tokens),
        );
    }
    let inner_width = rect.width() - 2.0 * control.space_md;
    let name_color = style::color(if response.hovered() {
        colors.accent_text
    } else {
        colors.text
    });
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
fn palette_row(ui: &mut Ui, tokens: &Tokens, label: &str, selected: bool) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let size = egui::vec2(
        ui.available_width(),
        control.button_height + control.space_xs,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if selected || response.hovered() {
        let fill = if selected {
            colors.accent_soft
        } else {
            colors.accent_soft_hover
        };
        ui.painter()
            .rect_filled(rect, control.radius_small, style::color(fill));
        if selected {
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
                style::color(colors.accent),
            );
        }
    }
    let color = if selected {
        colors.accent_text
    } else {
        colors.text
    };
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
        style::color(color),
    );
    response
}

/// A toggling menu entry: a plain check mark in the gutter when `checked`,
/// with no box around it. Returns whether it was clicked.
fn check_item(ui: &mut Ui, checked: bool, label: &str, shortcut: &str) -> bool {
    let row = MenuRow {
        label,
        shortcut,
        marker: "",
        checked,
    };
    ui.add(row).clicked()
}

/// A check mark centered on `center`: a short stroke down, a long one up.
fn check_mark(painter: &Painter, center: Pos2, stroke: Stroke) {
    let at = |x: f32, y: f32| center + egui::vec2(x, y);
    painter.line_segment([at(-4.0, 0.0), at(-1.0, 3.0)], stroke);
    painter.line_segment([at(-1.0, 3.0), at(4.0, -3.0)], stroke);
}

/// A dialog's button row, right-aligned: a bare right-to-left layout would
/// take the rest of the dialog's height and stretch the window.
fn button_row(ui: &mut Ui, tokens: &Tokens, buttons: impl FnOnce(&mut Ui)) {
    let size = egui::vec2(ui.available_width(), tokens.control.button_height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), buttons);
}

/// Dims the shell and takes its pointer input while a modal surface is up.
fn modal_backdrop(ctx: &egui::Context, tokens: &Tokens, id: &str) -> Response {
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
fn overlay_title(ui: &mut Ui, tokens: &Tokens, title: &str) {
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
fn overlay_header(ui: &mut Ui, tokens: &Tokens, title: &str, close_hint: &str) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        overlay_title(ui, tokens, title);
        if !close_hint.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = icon_button(ui, tokens, close_icon)
                    .on_hover_text(close_hint)
                    .clicked();
            });
        }
    });
    close
}

/// The shared modal window: no egui title bar, the floating overlay surface,
/// centered, and clamped so a narrow window keeps it on screen.
fn overlay_dialog<R>(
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
fn dialog_footer(ui: &mut Ui, tokens: &Tokens, buttons: impl FnOnce(&mut Ui)) {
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
fn dialog_copy(ui: &mut Ui, tokens: &Tokens, text: &str) {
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
struct TextInputOptions<'a> {
    id: &'a str,
    hint: &'a str,
    width: f32,
    font_size: f32,
    leading: Option<fn(&Painter, Pos2, Stroke)>,
}

fn text_input(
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
        .rounding(Rounding::same(control.radius_medium))
        .inner_margin(egui::Margin::symmetric(control.space_md, control.space_xs))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                if let Some(icon) = leading {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(control.space_lg, typography.body),
                        Sense::hover(),
                    );
                    icon(
                        ui.painter(),
                        rect.center(),
                        Stroke::new(control.border_width, style::color(colors.text_tertiary)),
                    );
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
        // A neutral ring: the accent already means "the app's colour", and a
        // red outline on a field reads as a field that failed validation.
        ui.painter().rect_stroke(
            output.response.rect,
            Rounding::same(control.radius_medium),
            Stroke::new(control.border_width, style::color(colors.focus_ring)),
        );
    }
    response.expect("the input is always drawn")
}

/// One side of a segmented control. The selected segment gets the surface
/// color, an accent label and the bold face; the others stay quiet.
fn choice_button(
    ui: &mut Ui,
    tokens: &Tokens,
    label: &str,
    selected: bool,
    width: f32,
) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width.max(control.hit_min), control.button_height),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let rounding = Rounding::same(control.radius_small);
    if selected {
        ui.painter()
            .rect_filled(rect, rounding, style::color(colors.overlay));
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, rounding, style::color(colors.border));
    }
    let family = if selected {
        FontFamily::Name(fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let color = if selected {
        colors.accent_text
    } else if response.hovered() {
        colors.text
    } else {
        colors.text_secondary
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(typography.ui, family),
        style::color(color),
    );
    response
}

/// A segmented choice: equal-width options inside one rounded surface.
/// Returns the newly clicked index, if any.
fn segmented(ui: &mut Ui, tokens: &Tokens, labels: &[&str], selected: usize) -> Option<usize> {
    let control = &tokens.control;
    let margin = control.space_xs;
    let gap = control.space_xs;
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
                    if choice_button(ui, tokens, label, index == selected, each).clicked() {
                        clicked = Some(index);
                    }
                }
            });
        });
    clicked
}

/// A compact on/off switch; the whole 40-point row is clickable.
fn toggle_switch(ui: &mut Ui, tokens: &Tokens, on: bool) -> Response {
    let control = &tokens.control;
    let track = egui::vec2(
        control.hit_min + control.space_sm,
        control.space_xl - control.space_xs,
    );
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(track.x, control.hit_min), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let track_rect = Rect::from_center_size(rect.center(), track);
    let color = if on {
        tokens.colors.accent_fill
    } else {
        tokens.colors.border_strong
    };
    ui.painter().rect_filled(
        track_rect,
        Rounding::same(track.y / 2.0),
        style::color(color),
    );
    let radius = (track.y - control.space_xs) / 2.0;
    let travel = track.x / 2.0 - track.y / 2.0;
    let x = rect.center().x + if on { travel } else { -travel };
    ui.painter().circle_filled(
        egui::pos2(x, rect.center().y),
        radius,
        style::color(tokens.colors.on_accent),
    );
    response
}

/// A small keycap. Used for shortcut hints in the palette and shortcut sheet.
fn kbd(ui: &mut Ui, tokens: &Tokens, label: &str) {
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
fn version_row(ui: &mut Ui, tokens: &Tokens, age: &str, bytes: &str, restore: &str) -> bool {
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
                if toggle_switch(ui, tokens, *on).clicked() {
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

/// One column of the shortcut sheet: a section name, then its actions.
fn shortcut_grid(ui: &mut Ui, tokens: &Tokens, id: &str, rows: &[(&str, &str)]) {
    let bold = FontId::new(tokens.typography.ui, FontFamily::Name(fonts::BOLD.into()));
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([tokens.control.space_xl, tokens.control.space_xs])
        .show(ui, |ui| {
            for (label, keys) in rows {
                if keys.is_empty() {
                    ui.label(RichText::new(*label).font(bold.clone()));
                } else {
                    ui.label(*label);
                    kbd(ui, tokens, keys);
                }
                ui.end_row();
            }
        });
}

/// Flips the window between fullscreen and normal.
fn toggle_fullscreen(ctx: &egui::Context) {
    let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fullscreen));
}

/// Root of the per-document version history, next to the preferences.
fn history_root() -> PathBuf {
    colamd_config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("history")))
        .unwrap_or_else(|| PathBuf::from("history"))
}

/// Where unsaved buffers are kept between runs.
fn recovery_root() -> PathBuf {
    colamd_config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("recovery")))
        .unwrap_or_else(|| PathBuf::from("recovery"))
}

/// Every file under `root`, skipping hidden entries, in path order.
fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                Ok(kind) if kind.is_file() => files.push(entry.path()),
                _ => {}
            }
        }
    }
    files.sort();
    files
}

/// A millisecond timestamp as a relative age.
fn time_ago(ms: u64, lang: Lang) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let seconds = now.saturating_sub(ms) / 1000;
    match lang {
        Lang::Zh => match seconds {
            0..60 => "刚刚".to_string(),
            60..3600 => format!("{} 分钟前", seconds / 60),
            3600..86400 => format!("{} 小时前", seconds / 3600),
            _ => format!("{} 天前", seconds / 86400),
        },
        Lang::En => match seconds {
            0..60 => "just now".to_string(),
            60..3600 => format!("{} min ago", seconds / 60),
            3600..86400 => format!("{} h ago", seconds / 3600),
            _ => format!("{} d ago", seconds / 86400),
        },
    }
}

/// A byte count as `512 B` or `1.2 KB`.
fn size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f32 / 1024.0)
    }
}

/// The byte range of a char range.
fn byte_range(text: &str, chars: Range<usize>) -> Range<usize> {
    let byte_at = |index: usize| {
        text.char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(text.len()))
            .nth(index)
            .unwrap_or(text.len())
    };
    byte_at(chars.start)..byte_at(chars.end)
}

/// The Markdown image reference `![alt](target)` for `image`: `target` is
/// relative to the folder holding `document` when the two share a root, and
/// absolute otherwise (an unsaved document has no folder to be relative to).
fn image_markdown(document: Option<&Path>, image: &Path) -> String {
    let target = document
        .and_then(Path::parent)
        .and_then(|folder| relative_path(folder, image))
        .unwrap_or_else(|| slash_path(image));
    format!("![{}]({})", image_alt(image), markdown_destination(&target))
}

/// `target` relative to `base` with `/` separators, or `None` when one is
/// absolute and the other is not, or they do not share a root (another drive
/// on Windows).
fn relative_path(base: &Path, target: &Path) -> Option<String> {
    if base.is_absolute() != target.is_absolute() {
        return None;
    }
    let base: Vec<_> = base.components().collect();
    let target: Vec<_> = target.components().collect();
    let common = base
        .iter()
        .zip(&target)
        .take_while(|(a, b)| same_component(a, b))
        .count();
    if common == 0 {
        return None;
    }
    let mut parts: Vec<&str> = vec![".."; base.len() - common];
    for part in &target[common..] {
        match part {
            Component::Normal(name) => parts.push(name.to_str()?),
            // A root or a `.`/`..` in the rest means the paths are not in the
            // normalized form a document path has; absolute is always safe.
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// Whether two path components name the same place. Windows compares names
/// case-insensitively, the way its file system does.
fn same_component(a: &Component<'_>, b: &Component<'_>) -> bool {
    match (a, b) {
        (Component::Prefix(a), Component::Prefix(b)) => same_name(a.as_os_str(), b.as_os_str()),
        (Component::Normal(a), Component::Normal(b)) => same_name(a, b),
        (Component::RootDir, Component::RootDir)
        | (Component::CurDir, Component::CurDir)
        | (Component::ParentDir, Component::ParentDir) => true,
        _ => false,
    }
}

fn same_name(a: &OsStr, b: &OsStr) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

/// `path` with `/` separators, the form Markdown destinations use.
fn slash_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

/// A Markdown link destination: bare when it needs no protection, `<...>` when
/// it holds whitespace, parentheses or angle brackets that would end it early.
fn markdown_destination(target: &str) -> String {
    let plain = !target
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '(' | ')' | '<' | '>' | '\\'));
    if plain {
        return target.to_owned();
    }
    format!(
        "<{}>",
        target
            .replace('\\', r"\\")
            .replace('<', r"\<")
            .replace('>', r"\>")
    )
}

/// The alt text for an inserted image: the file name without extension, with
/// the characters that would end or nest the alt text escaped.
fn image_alt(image: &Path) -> String {
    let stem = image
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_default();
    let mut alt = String::new();
    for ch in stem.chars() {
        if matches!(ch, '\\' | '[' | ']') {
            alt.push('\\');
        }
        alt.push(ch);
    }
    if alt.is_empty() {
        "image".to_owned()
    } else {
        alt
    }
}

/// Replaces the selected chars with `insert` and leaves the caret after it.
fn insert_at(text: &str, selection: Range<usize>, insert: &str) -> commands::Outcome {
    let chars = text.chars().count();
    let start = selection.start.min(selection.end).min(chars);
    let end = selection.start.max(selection.end).min(chars);
    let bytes = byte_range(text, start..end);
    let mut text = text.to_owned();
    text.replace_range(bytes, insert);
    let caret = start + insert.chars().count();
    commands::Outcome {
        text,
        selection: caret..caret,
    }
}

/// A sidebar line that stands in for a list, indented like the list's rows.
fn hint(ui: &mut Ui, tokens: &Tokens, text: &str) {
    let muted = style::color(tokens.colors.text_tertiary);
    ui.horizontal(|ui| {
        ui.add_space(tokens.control.space_md + tokens.control.space_xs);
        ui.add(egui::Label::new(RichText::new(text).color(muted)));
    });
}

/// A sidebar view switch on a subtle selected surface.
fn sidebar_tab(ui: &mut Ui, label: &str, active: bool, tokens: &Tokens, width: f32) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let family = if active {
        FontFamily::Name(fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let font = FontId::new(typography.title, family);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, ui.available_height()), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    let color = style::color(if active || response.hovered() {
        colors.text
    } else {
        colors.text_secondary
    });
    let text_pos = egui::pos2(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(text_pos, galley.clone(), color);
    // Typora marks the active view with a rule under it, not a chip; the rule
    // covers the tab's whole half so the header reads like a tab bar.
    if active || response.hovered() {
        painter.hline(
            rect.x_range(),
            rect.bottom() - control.border_width / 2.0,
            Stroke::new(
                2.0_f32,
                style::color(if active { colors.text } else { colors.divider }),
            ),
        );
    }
    response
}

/// One line of text cut with an ellipsis at `max_width`; no wrapping, so the
/// row can paint it itself and still know exactly where it ends.
fn row_text(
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

/// The shared selected / hovered treatment for sidebar rows: a flush strip
/// across the row and a short accent rule on its leading edge.
fn row_surface(painter: &Painter, rect: Rect, active: bool, hovered: bool, tokens: &Tokens) {
    let control = &tokens.control;
    if active || hovered {
        painter.rect_filled(
            rect,
            Rounding::ZERO,
            style::color(tokens.colors.surface_alt),
        );
    }
    if active {
        let bar = Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() + control.space_xs),
            egui::pos2(
                rect.left() + control.focus_ring_width,
                rect.bottom() - control.space_xs,
            ),
        );
        painter.rect_filled(
            bar,
            Rounding::same(control.focus_ring_width / 2.0),
            style::color(tokens.colors.accent),
        );
    }
}

/// The width of the centered reading column that holds the document page.
fn page_width(area_width: f32, tokens: &Tokens) -> f32 {
    (area_width - 2.0 * tokens.control.space_lg)
        .max(1.0)
        .min(tokens.layout.content_max_width)
}

/// The centered reading column within `area`, full height and without gutters.
fn page_column(area: Rect, tokens: &Tokens) -> Rect {
    let width = page_width(area.width(), tokens);
    Rect::from_min_size(
        egui::pos2(area.center().x - width / 2.0, area.top()),
        egui::vec2(width, area.height()),
    )
}

/// An open document tab on a quiet contained surface, with its own close button.
fn document_tab(ui: &mut Ui, label: &str, selected: bool, dirty: bool, tokens: &Tokens) -> Chip {
    let (control, colors, typography, layout) = (
        &tokens.control,
        &tokens.colors,
        &tokens.typography,
        &tokens.layout,
    );
    let text_color = style::color(if selected {
        colors.text
    } else {
        colors.text_secondary
    });
    let dot = if dirty {
        typography.caption / 2.0 + control.space_xs
    } else {
        0.0
    };
    let close_width = 24.0;
    let left_pad = control.space_md;
    let max_text = (layout.tab_max_width - left_pad - dot - close_width).max(control.space_lg);
    let text = row_text(
        ui,
        label,
        FontId::new(typography.ui, FontFamily::Proportional),
        text_color,
        max_text,
    );
    let text_width = text.size().x;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(left_pad + text_width + dot + close_width, layout.tab_height),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut close = None;
    if !ui.is_rect_visible(rect) {
        return Chip { response, close };
    }

    let painter = ui.painter();
    // The active tab sits flush on the editor's edge so the strip reads as
    // one piece with the document below it; the others float as chips.
    let (tab_rect, rounding) = if selected {
        (
            Rect::from_min_max(
                egui::pos2(
                    rect.left() + control.space_xs,
                    rect.top() + control.space_xs,
                ),
                egui::pos2(rect.right() - control.space_xs, rect.bottom()),
            ),
            Rounding {
                nw: control.radius_small,
                ne: control.radius_small,
                sw: 0.0,
                se: 0.0,
            },
        )
    } else {
        (
            rect.shrink2(egui::vec2(control.space_xs, control.space_xs)),
            Rounding::same(control.radius_small),
        )
    };
    let fill = if selected {
        colors.bg
    } else if response.hovered() {
        colors.surface_alt
    } else {
        colors.surface
    };
    painter.rect_filled(tab_rect, rounding, style::color(fill));
    if selected {
        painter.hline(
            tab_rect.x_range(),
            tab_rect.bottom() - 1.0,
            Stroke::new(2.0_f32, style::color(colors.accent)),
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
    let hovered = close_response.hovered();
    if hovered {
        let hit = Rect::from_center_size(
            close_rect.center(),
            egui::vec2(control.space_xl, control.space_xl),
        );
        painter.rect_filled(
            hit,
            Rounding::same(control.radius_small),
            style::color(colors.surface_alt),
        );
    }
    let icon_color = style::color(if hovered {
        colors.text
    } else if selected {
        colors.text_secondary
    } else {
        colors.text_tertiary
    });
    close_icon(
        painter,
        close_rect.center(),
        Stroke::new(control.border_width, icon_color),
    );
    close = Some(close_response);
    let response = if elided {
        response.on_hover_text(label.to_owned())
    } else {
        response
    };
    Chip { response, close }
}

/// A `hit_min` square hit area around a vector icon.
fn icon_button(ui: &mut Ui, tokens: &Tokens, icon: fn(&Painter, Pos2, Stroke)) -> Response {
    let control = &tokens.control;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(control.hit_min, control.hit_min), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, control.radius_small, style::inset(tokens));
    }
    let color = style::color(if response.hovered() {
        tokens.colors.text
    } else {
        tokens.colors.text_secondary
    });
    icon(
        ui.painter(),
        rect.center(),
        Stroke::new(control.border_width, color),
    );
    response
}

// The numbers below are the icons' own geometry, in points.

/// A magnifier: the quiet leading mark of every search field.
fn search_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    let lens = center + egui::vec2(-1.0, -1.0);
    painter.circle_stroke(lens, 4.0, stroke);
    painter.line_segment(
        [lens + egui::vec2(3.0, 3.0), center + egui::vec2(5.0, 5.0)],
        stroke,
    );
}

/// New tab.
fn plus_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    let (across, along) = (egui::vec2(5.0, 0.0), egui::vec2(0.0, 5.0));
    painter.line_segment([center - across, center + across], stroke);
    painter.line_segment([center - along, center + along], stroke);
}

/// Previous match: a chevron pointing up.
fn find_prev_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    chevron_pointing(painter, center, true, stroke);
}

/// Next match: a chevron pointing down.
fn find_next_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    chevron_pointing(painter, center, false, stroke);
}

fn chevron_pointing(painter: &Painter, center: Pos2, up: bool, stroke: Stroke) {
    let tip = if up { -1.5 } else { 1.5 };
    painter.line_segment(
        [
            center + egui::vec2(-3.0, -tip),
            center + egui::vec2(0.0, tip),
        ],
        stroke,
    );
    painter.line_segment(
        [
            center + egui::vec2(0.0, tip),
            center + egui::vec2(3.0, -tip),
        ],
        stroke,
    );
}

/// The find bar's close button: a cross.
fn close_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    let d = egui::vec2(4.0, 4.0);
    painter.line_segment([center - d, center + d], stroke);
    painter.line_segment(
        [
            center + egui::vec2(d.x, -d.y),
            center + egui::vec2(-d.x, d.y),
        ],
        stroke,
    );
}

/// The window controls of a frameless window. They sit at the end of the
/// menu bar, so the window keeps the row the system title bar used to take.
fn window_buttons(ui: &mut Ui, tokens: &Tokens, maximized: bool) {
    let control = &tokens.control;
    let colors = &tokens.colors;
    let width = tokens.layout.window_button_width;
    let height = ui.available_height();
    // The marks carry the ink of the interface's own letters.
    let ink = Stroke::new(control.border_width, style::color(colors.text));

    // The row runs right to left, so the close button is allocated first.
    let (rect, close) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let over_close = close.hovered();
    if over_close {
        ui.painter()
            .rect_filled(rect, Rounding::ZERO, style::color(colors.error));
    }
    close_icon(
        ui.painter(),
        rect.center(),
        Stroke::new(
            control.border_width,
            style::color(if over_close {
                colors.on_accent
            } else {
                colors.text
            }),
        ),
    );
    if close.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }

    let (rect, toggle) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let over_toggle = toggle.hovered();
    if over_toggle {
        ui.painter()
            .rect_filled(rect, Rounding::ZERO, style::color(colors.surface_alt));
    }
    let surface = if over_toggle {
        colors.surface_alt
    } else {
        colors.surface
    };
    if maximized {
        restore_icon(ui.painter(), rect.center(), ink, style::color(surface));
    } else {
        maximize_icon(ui.painter(), rect.center(), ink);
    }
    if toggle.clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }

    let (rect, minimize) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    if minimize.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::ZERO, style::color(colors.surface_alt));
    }
    minimize_icon(ui.painter(), rect.center(), ink);
    if minimize.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// The line of the minimize button.
fn minimize_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    let across = egui::vec2(5.0, 0.0);
    painter.line_segment([center - across, center + across], stroke);
}

/// The square of the maximize button.
fn maximize_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    let d = egui::vec2(5.0, 5.0);
    painter.rect_stroke(
        Rect::from_center_size(center, d * 2.0),
        Rounding::same(1.5),
        stroke,
    );
}

/// Two squares: the window fills the screen and can be put back. The one in
/// front is filled with the button's own surface, so the pair reads as two
/// squares rather than one tangled outline.
fn restore_icon(painter: &Painter, center: Pos2, stroke: Stroke, fill: Color32) {
    let d = egui::vec2(4.5, 4.5);
    let off = egui::vec2(2.0, -2.0);
    painter.rect_stroke(
        Rect::from_center_size(center + off, d * 2.0),
        Rounding::same(1.5),
        stroke,
    );
    let front = Rect::from_center_size(center - off, d * 2.0);
    painter.rect_filled(front, Rounding::same(1.5), fill);
    painter.rect_stroke(front, Rounding::same(1.5), stroke);
}

/// The sidebar, with its divider.
fn sidebar_icon(painter: &Painter, center: Pos2, stroke: Stroke) {
    let rect = Rect::from_center_size(center, egui::vec2(14.0, 12.0));
    painter.rect_stroke(rect, Rounding::same(2.0), stroke);
    painter.vline(rect.left() + 5.0, rect.y_range(), stroke);
}

/// A folder's disclosure: pointing right when folded, down when open.
fn chevron_icon(painter: &Painter, at: Pos2, expanded: bool, stroke: Stroke) {
    let points = if expanded {
        [
            (
                egui::pos2(at.x - 3.0, at.y - 1.5),
                egui::pos2(at.x, at.y + 1.5),
            ),
            (
                egui::pos2(at.x, at.y + 1.5),
                egui::pos2(at.x + 3.0, at.y - 1.5),
            ),
        ]
    } else {
        [
            (
                egui::pos2(at.x - 1.5, at.y - 3.0),
                egui::pos2(at.x + 1.5, at.y),
            ),
            (
                egui::pos2(at.x + 1.5, at.y),
                egui::pos2(at.x - 1.5, at.y + 3.0),
            ),
        ]
    };
    for (from, to) in points {
        painter.line_segment([from, to], stroke);
    }
}

/// A document page with its corner folded.
fn page_icon(painter: &Painter, at: Pos2, stroke: Stroke, markdown: bool, accent: Color32) {
    let rect = Rect::from_center_size(at, egui::vec2(8.0, 10.0));
    let (left, right, top, bottom) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    let fold = 3.0;
    let outline = [
        egui::pos2(left, top),
        egui::pos2(right - fold, top),
        egui::pos2(right, top + fold),
        egui::pos2(right, bottom),
        egui::pos2(left, bottom),
        egui::pos2(left, top),
    ];
    let crease = [
        egui::pos2(right - fold, top),
        egui::pos2(right - fold, top + fold),
        egui::pos2(right, top + fold),
    ];
    for segment in outline.windows(2).chain(crease.windows(2)) {
        painter.line_segment([segment[0], segment[1]], stroke);
    }
    if markdown {
        let ink = Stroke::new(1.1_f32, accent);
        let y = rect.center().y + 1.2;
        let x = left + 1.7;
        let points = [
            egui::pos2(x, y + 1.7),
            egui::pos2(x, y - 1.4),
            egui::pos2(x + 1.5, y),
            egui::pos2(x + 3.0, y - 1.4),
            egui::pos2(x + 3.0, y + 1.7),
        ];
        for pair in points.windows(2) {
            painter.line_segment([pair[0], pair[1]], ink);
        }
        painter.line_segment(
            [
                egui::pos2(right - 2.7, y - 1.4),
                egui::pos2(right - 2.7, y + 1.6),
            ],
            ink,
        );
        let arrow = [
            egui::pos2(right - 3.7, y + 0.6),
            egui::pos2(right - 2.7, y + 1.7),
            egui::pos2(right - 1.7, y + 0.6),
        ];
        for pair in arrow.windows(2) {
            painter.line_segment([pair[0], pair[1]], ink);
        }
    }
}

/// One file-tree row: a chevron for a folder, a page for a document.
fn tree_row(ui: &mut Ui, entry: &TreeEntry, selected: bool, tokens: &Tokens) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control.hit_min),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hovered = response.hovered();
    let painter = ui.painter();
    row_surface(painter, rect, selected, hovered, tokens);
    let glyph = egui::pos2(
        rect.left() + control.space_lg + entry.depth as f32 * control.space_lg,
        rect.center().y,
    );
    let icon_color = style::color(if selected || hovered {
        colors.text
    } else {
        colors.text_secondary
    });
    let stroke = Stroke::new(control.border_width, icon_color);
    if entry.dir {
        chevron_icon(painter, glyph, entry.expanded, stroke);
    } else {
        let markdown = entry
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                matches!(extension.to_ascii_lowercase().as_str(), "md" | "markdown")
            });
        page_icon(
            painter,
            glyph,
            stroke,
            markdown,
            style::color(colors.accent),
        );
    }
    let name = entry
        .path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let text_left = glyph.x + control.space_md;
    let text_color = style::color(if selected || hovered {
        colors.text
    } else {
        colors.text_secondary
    });
    let galley = row_text(
        ui,
        &name,
        FontId::new(typography.ui, FontFamily::Proportional),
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
/// carry the hierarchy; selection gets an accent rule instead of a pill.
fn outline_row(ui: &mut Ui, heading: &Heading, tokens: &Tokens, active: bool) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control.hit_min),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hovered = response.hovered();
    let painter = ui.painter();
    row_surface(painter, rect, active, hovered, tokens);
    let level = heading.level.max(1);
    // Each level steps further in, so the shape of the document reads.
    let indent = control.space_lg
        + control.space_xs
        + usize::from(level.saturating_sub(1)) as f32 * control.space_lg;
    let text_left = rect.left() + indent;
    let bold = active || level == 1;
    let family = if bold {
        FontFamily::Name(fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let (size, color) = if active || level == 1 {
        (typography.ui, colors.text)
    } else if level == 2 {
        (
            typography.ui,
            if hovered {
                colors.text
            } else {
                colors.text_secondary
            },
        )
    } else {
        (
            typography.caption,
            if hovered {
                colors.text
            } else {
                colors.text_tertiary
            },
        )
    };
    let galley = row_text(
        ui,
        heading.title.as_str(),
        FontId::new(size, family),
        style::color(color),
        rect.right() - control.space_lg - text_left,
    );
    let elided = galley.elided;
    painter.galley(
        egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
        galley,
        style::color(color),
    );
    if elided {
        response.on_hover_text(heading.title.clone())
    } else {
        response
    }
}

/// Closing a clean window needs no prompt or save work, so the UI pass that
/// eframe runs for a close request can be skipped.
fn can_skip_ui_on_close(close_requested: bool, tabs: &[Tab]) -> bool {
    close_requested && !tabs.iter().any(Tab::is_dirty)
}

impl eframe::App for Shell {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.filter_ime_input(&mut raw_input.events, raw_input.focused);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // eframe renders a full UI frame to service a close request. Large
        // table pages can take seconds per frame, so skip building UI when
        // there is nothing to save or ask; `on_exit` still persists state.
        if can_skip_ui_on_close(
            ctx.input(|input| input.viewport().close_requested()),
            &self.tabs,
        ) {
            return;
        }
        if !self.chrome_applied {
            // The window is only shown after the first frame, so this retries.
            self.chrome_applied = chrome::apply();
        }
        // Remembered for the next run; a maximized window's size is not one
        // to restore.
        if let Some(rect) = ctx.input(|input| input.viewport().inner_rect) {
            let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
            if !maximized {
                self.window_size = rect.size();
            }
        }
        self.wheel_zoom(ctx);
        // Unsaved buffers are written to the recovery folder now and then, so
        // a crash does not lose them; a clean run clears it again.
        if self.backup_at.elapsed() > std::time::Duration::from_secs(5) {
            self.backup_at = std::time::Instant::now();
            let dir = recovery_root();
            if self.recovered.is_empty()
                && !self.recovery_unreadable
                && (self.tabs.iter().any(Tab::is_dirty) || dir.exists())
            {
                let _ = tabs::backup(&dir, &self.tabs);
            }
        }
        self.sync_theme(ctx);
        self.close_request(ctx);
        if self.prompt.is_some() && self.prompted().is_none() {
            self.resolve_prompt(ctx);
        }
        self.check_external_change(ctx);
        self.autosave();
        self.shortcuts(ctx);
        self.paste_image(ctx);
        if self.focus && ctx.input(|input| input.focused) {
            if let Some(tab) = self.active_tab() {
                let id = editor::edit_id(tab.id);
                editor::focus(ctx, id);
            }
            self.focus = false;
        }

        let tokens = self.tokens();
        self.window_resize(ctx, &tokens);
        self.dropped_files(ctx, &tokens);
        let (colors, control, layout) = (&tokens.colors, &tokens.control, &tokens.layout);

        egui::TopBottomPanel::top("menubar")
            .exact_height(layout.menubar_height)
            .frame(egui::Frame::none().fill(style::color(colors.surface)))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let controls = layout.window_button_width * 3.0;
                let mut menus = ui.new_child(
                    UiBuilder::new()
                        .id_salt("menu items")
                        .max_rect(Rect::from_min_max(
                            egui::pos2(rect.left() + control.space_lg, rect.top()),
                            egui::pos2(rect.right() - controls, rect.bottom()),
                        ))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                // The bar's own buttons are quiet: no fill, no border.
                let style = menus.style_mut();
                style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
                style.visuals.widgets.active.bg_stroke = Stroke::NONE;
                menus.spacing_mut().button_padding = egui::vec2(control.space_sm, control.space_xs);
                self.menu_bar(&mut menus);

                let mut chrome = ui.new_child(
                    UiBuilder::new()
                        .id_salt("window controls")
                        .max_rect(Rect::from_min_max(
                            egui::pos2(rect.right() - controls, rect.top()),
                            rect.max,
                        ))
                        .layout(Layout::right_to_left(Align::Center)),
                );
                // The controls sit shoulder to shoulder, the way the system
                // title bar had them.
                chrome.spacing_mut().item_spacing.x = 0.0;
                let maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
                window_buttons(&mut chrome, &tokens, maximized);

                // What the menus left free drags the window.
                let handle = Rect::from_min_max(
                    egui::pos2(
                        menus.min_rect().right().min(rect.right() - controls),
                        rect.top(),
                    ),
                    egui::pos2(rect.right() - controls, rect.bottom()),
                );
                let drag =
                    ui.interact(handle, ui.id().with("window drag"), Sense::click_and_drag());
                // A double click fills the window, the way the system title
                // bar used to. egui counts clicks by time alone, so the
                // pointer has to be over the handle to mean it.
                if ctx.input(|i| {
                    i.pointer
                        .button_double_clicked(egui::PointerButton::Primary)
                }) && handle.contains(ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default())
                {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                }
                if drag.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
            });

        if self.statusbar {
            egui::TopBottomPanel::bottom("footer")
                .exact_height(layout.statusbar_height)
                .frame(egui::Frame::none().fill(style::color(colors.surface)))
                .show(ctx, |ui| {
                    self.footer(ui, &tokens);
                });
        }

        if self.sidebar_visible {
            let panel = egui::SidePanel::left("sidebar")
                .default_width(layout.sidebar_width)
                .width_range(layout.sidebar_min_width..=layout.sidebar_max_width)
                .frame(egui::Frame::none().fill(style::color(colors.surface)))
                .show(ctx, |ui| self.sidebar(ui, &tokens));
            self.sidebar_width = panel.response.rect.width();
        }

        egui::TopBottomPanel::top("tab row")
            .exact_height(layout.tab_height)
            .frame(egui::Frame::none().fill(style::color(colors.surface)))
            .show(ctx, |ui| {
                self.tab_row(ui, &tokens);
            });

        // egui draws the seam between the chrome and the canvas itself; its
        // colour comes from `widgets.noninteractive.bg_stroke`.
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(style::color(colors.canvas)))
            .show(ctx, |ui| {
                self.content(ui, &tokens);
                // Without a system frame the window has no edge of its own.
                ui.painter().rect_stroke(
                    ctx.screen_rect().shrink(0.5),
                    Rounding::ZERO,
                    Stroke::new(control.border_width, style::color(colors.border)),
                );
            });

        self.dialogs(ctx, &tokens);
        self.palette(ctx, &tokens);
        self.sync_title(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        for path in std::mem::take(&mut self.print_temps) {
            let _ = std::fs::remove_file(path);
        }
        let size = (self.window_size.x, self.window_size.y);
        let session: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|tab| tab.path.as_ref())
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let changed = self.prefs.window_size != Some(size) || self.prefs.session != session;
        if changed {
            self.prefs.window_size = Some(size);
            self.prefs.session = session;
            self.persist();
        }
        // Answered or nothing to recover: the folder is stale now.
        if self.recovered.is_empty() && !self.recovery_unreadable {
            let _ = std::fs::remove_dir_all(recovery_root());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_size_is_clamped_to_the_settings_range() {
        assert_eq!(clamp_font_size(4.0), 8.0);
        assert_eq!(clamp_font_size(16.0), 16.0);
        assert_eq!(clamp_font_size(40.0), 32.0);
    }

    #[test]
    fn only_a_clean_close_request_skips_the_ui_pass() {
        let clean = [Tab::new(1)];
        let (mut dirty, _) = shell_with_tab(2, "changed");
        dirty.tabs[0].edited();

        assert!(can_skip_ui_on_close(true, &clean));
        assert!(!can_skip_ui_on_close(false, &clean));
        assert!(!can_skip_ui_on_close(true, &dirty.tabs));
    }

    #[test]
    fn dirty_close_request_still_prompts_and_cancels_the_close() {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let (mut shell, _) = shell_with_tab(1, "changed");
        shell.tabs[0].edited();

        let output = ctx.run(input, |ctx| shell.close_request(ctx));

        assert!(matches!(shell.prompt, Some(Pending::Quit)));
        let commands = &output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .unwrap()
            .commands;
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::CancelClose))
        );
    }

    #[test]
    fn zoom_factor_is_clamped_and_rounded() {
        assert_eq!(clamp_zoom_factor(0.25), 0.5);
        assert_eq!(clamp_zoom_factor(1.23456), 1.235);
        assert_eq!(clamp_zoom_factor(3.0), 2.0);
    }

    #[test]
    fn image_paste_recognizes_only_command_v_keyup() {
        let ctrl = egui::Modifiers {
            command: true,
            ..egui::Modifiers::CTRL
        };
        let key = |pressed, modifiers| egui::Event::Key {
            key: Key::V,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        assert!(Shell::is_image_paste_release(&key(false, ctrl)));
        assert!(!Shell::is_image_paste_release(&key(true, ctrl)));
        assert!(!Shell::is_image_paste_release(&key(
            false,
            egui::Modifiers::NONE
        )));
        assert!(!Shell::is_image_paste_release(&key(
            false,
            egui::Modifiers {
                shift: true,
                ..ctrl
            }
        )));
    }

    #[test]
    fn ctrl_wheel_reports_directional_zoom_deltas() {
        fn zoom_delta(modifiers: egui::Modifiers, scroll_y: f32) -> f32 {
            let input = egui::RawInput {
                modifiers,
                events: vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, scroll_y),
                    modifiers,
                }],
                ..Default::default()
            };
            let ctx = egui::Context::default();
            let mut zoom_delta = 1.0;
            let _ = ctx.run(input, |ctx| {
                zoom_delta = ctx.input(|input| input.zoom_delta());
            });
            zoom_delta
        }

        let ctrl = egui::Modifiers::CTRL;
        assert!(zoom_delta(ctrl, 1.0) > 1.0);
        assert!(zoom_delta(ctrl, -1.0) < 1.0);
        assert_eq!(zoom_delta(egui::Modifiers::NONE, 1.0), 1.0);
    }

    #[test]
    fn palette_lists_every_command_once_with_a_nonempty_label() {
        let mut seen = BTreeSet::new();
        for command in Command::ALL {
            assert!(
                seen.insert(format!("{command:?}")),
                "duplicate palette command: {command:?}"
            );
        }
        for lang in [Lang::En, Lang::Zh] {
            for command in Command::ALL {
                assert!(!command.label(lang).trim().is_empty());
            }
        }
    }

    #[test]
    fn palette_labels_are_unique_in_both_languages() {
        for lang in [Lang::En, Lang::Zh] {
            let mut seen = BTreeSet::new();
            for command in Command::ALL {
                let label = command.label(lang).to_lowercase();
                assert!(seen.insert(label.clone()), "duplicate label: {label}");
            }
        }
    }

    #[test]
    fn image_target_is_relative_to_the_document_folder() {
        let document = Path::new("/notes/doc.md");
        assert_eq!(
            image_markdown(Some(document), Path::new("/notes/pic.png")),
            "![pic](pic.png)"
        );
        assert_eq!(
            image_markdown(Some(document), Path::new("/notes/assets/pic.png")),
            "![pic](assets/pic.png)"
        );
        assert_eq!(
            image_markdown(Some(document), Path::new("/pictures/pic.png")),
            "![pic](../pictures/pic.png)"
        );
        assert_eq!(
            image_markdown(
                Some(Path::new("/notes/sub/doc.md")),
                Path::new("/notes/assets/pic.png")
            ),
            "![pic](../assets/pic.png)"
        );
    }

    #[test]
    fn image_target_falls_back_to_an_absolute_path_without_a_document() {
        assert_eq!(
            image_markdown(None, Path::new("/pictures/a.png")),
            "![a](/pictures/a.png)"
        );
        assert_eq!(
            image_markdown(
                Some(Path::new("/notes/doc.md")),
                Path::new("/pictures/a.png")
            ),
            "![a](../pictures/a.png)"
        );
    }

    #[test]
    fn local_image_insert_replaces_selection_with_a_relative_reference() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "colamd-image-insert-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("notes.assets")).unwrap();
        let document = dir.join("notes.md");
        let image = dir.join("notes.assets").join("pic.png");
        std::fs::write(&document, "before after").unwrap();
        std::fs::write(&image, [1, 2, 3]).unwrap();

        let ctx = egui::Context::default();
        let (mut shell, id) = shell_with_tab(70, "before after");
        shell.tabs[0].path = Some(document.clone());
        let _ = ctx.run(raw_input(Vec::new()), |ctx| {
            editor::select_chars(ctx, id, 7..12, false);
            shell.insert_local_image(ctx, id, &document, &image);
        });

        assert_eq!(shell.tabs[0].text, "before ![pic](notes.assets/pic.png)");
        assert!(shell.tabs[0].is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsaved_document_refuses_image_insert_with_a_localized_error() {
        let ctx = egui::Context::default();
        let (mut shell, id) = shell_with_tab(71, "hello");
        let source = PathBuf::from("/pictures/pic.png");
        let _ = ctx.run(raw_input(Vec::new()), |ctx| {
            shell.insert_image_from(ctx, id, None, &source);
        });

        assert_eq!(shell.tabs[0].text, "hello");
        let (path, message) = shell.error.as_ref().expect("an error should be shown");
        assert_eq!(path, &source);
        assert_eq!(message, strings(Lang::En).image_requires_save);
    }

    #[test]
    fn image_destination_protects_spaces_and_parentheses() {
        let document = Path::new("/notes/doc.md");
        assert_eq!(
            image_markdown(Some(document), Path::new("/notes/my pics/a (1).png")),
            "![a (1)](<my pics/a (1).png>)"
        );
        assert_eq!(markdown_destination("a.png"), "a.png");
        assert_eq!(markdown_destination("a b.png"), "<a b.png>");
        assert_eq!(markdown_destination("a(1).png"), "<a(1).png>");
        assert_eq!(markdown_destination("a<b>.png"), r"<a\<b\>.png>");
    }

    #[test]
    fn image_alt_escapes_brackets() {
        assert_eq!(image_alt(Path::new("/notes/a[b]c.png")), r"a\[b\]c");
        assert_eq!(image_alt(Path::new("/notes/.png")), ".png");
        assert_eq!(image_alt(Path::new("/")), "image");
    }

    #[cfg(windows)]
    #[test]
    fn image_target_uses_slashes_and_compares_windows_paths_by_name() {
        assert_eq!(
            image_markdown(
                Some(Path::new(r"C:\notes\doc.md")),
                Path::new(r"C:\notes\pics\a.png")
            ),
            "![a](pics/a.png)"
        );
        assert_eq!(
            image_markdown(
                Some(Path::new(r"c:\notes\doc.md")),
                Path::new(r"C:\Notes\Pics\A.PNG")
            ),
            "![A](Pics/A.PNG)"
        );
        assert_eq!(
            image_markdown(
                Some(Path::new(r"C:\notes\doc.md")),
                Path::new(r"D:\pics\a.png")
            ),
            "![a](D:/pics/a.png)"
        );
        assert_eq!(
            image_markdown(None, Path::new(r"C:\pics\a.png")),
            "![a](C:/pics/a.png)"
        );
    }

    #[test]
    fn inserted_image_markdown_parses_as_an_image() {
        let markdown = image_markdown(
            Some(Path::new("/notes/doc.md")),
            Path::new("/pictures/a b (1).png"),
        );
        assert_eq!(markdown, "![a b (1)](<../pictures/a b (1).png>)");
        let mut destination = None;
        for event in pulldown_cmark::Parser::new(&markdown) {
            if let pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image { dest_url, .. }) = event
            {
                destination = Some(dest_url.to_string());
            }
        }
        assert_eq!(destination.as_deref(), Some("../pictures/a b (1).png"));
    }

    #[test]
    fn insert_at_replaces_the_selection_and_leaves_the_caret_after() {
        let outcome = insert_at("hello world", 6..11, "![a](a.png)");
        assert_eq!(outcome.text, "hello ![a](a.png)");
        assert_eq!(outcome.selection, 17..17);

        let (start, end) = (11, 6);
        let outcome = insert_at("hello world", start..end, "![a](a.png)");
        assert_eq!(outcome.text, "hello ![a](a.png)");
        assert_eq!(outcome.selection, 17..17);

        let outcome = insert_at("hello world", 5..5, "![a](a.png)");
        assert_eq!(outcome.text, "hello![a](a.png) world");
        assert_eq!(outcome.selection, 16..16);

        let outcome = insert_at("你好世界", 1..3, "图");
        assert_eq!(outcome.text, "你图界");
        assert_eq!(outcome.selection, 2..2);

        let outcome = insert_at("ab", 5..9, "X");
        assert_eq!(outcome.text, "abX");
        assert_eq!(outcome.selection, 3..3);
    }

    #[test]
    fn image_menu_text_exists_in_both_languages() {
        let en = strings(Lang::En);
        let zh = strings(Lang::Zh);
        assert!(!en.item_image.trim().is_empty());
        assert!(!zh.item_image.trim().is_empty());
        assert_ne!(en.item_image, zh.item_image);
        assert!(!en.image_filter.trim().is_empty());
        assert!(!zh.image_filter.trim().is_empty());
    }

    fn key_event(key: egui::Key) -> egui::RawInput {
        egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        }
    }

    fn shell_with_tab(id: u64, text: &str) -> (Shell, egui::Id) {
        let mut shell = Shell::blank(colamd_config::Preferences::default());
        let mut tab = Tab::new(id);
        tab.text = text.to_owned();
        shell.tabs.push(tab);
        shell.active = Some(0);
        (shell, editor::edit_id(id))
    }

    #[test]
    fn enter_is_left_to_the_text_edit_when_no_marker_continues() {
        let ctx = egui::Context::default();
        let (mut shell, id) = shell_with_tab(1, "hello");
        let mut still_queued = false;
        let _ = ctx.run(key_event(egui::Key::Enter), |ctx| {
            ctx.memory_mut(|memory| memory.request_focus(id));
            shell.handle_enter(ctx);
            still_queued = ctx.input(|input| input.key_pressed(egui::Key::Enter));
        });
        assert!(
            still_queued,
            "ordinary paragraphs must keep Enter for the TextEdit"
        );
        assert_eq!(shell.tabs[0].text, "hello");
    }

    #[test]
    fn enter_continues_a_list_and_consumes_the_key() {
        let ctx = egui::Context::default();
        let (mut shell, id) = shell_with_tab(2, "- item");
        let mut still_queued = true;
        let _ = ctx.run(key_event(egui::Key::Enter), |ctx| {
            ctx.memory_mut(|memory| memory.request_focus(id));
            editor::select_chars(ctx, id, 6..6, false);
            shell.handle_enter(ctx);
            still_queued = ctx.input(|input| input.key_pressed(egui::Key::Enter));
        });
        assert!(
            !still_queued,
            "handled Enter must not also reach the TextEdit"
        );
        assert_eq!(shell.tabs[0].text, "- item\n- ");
        assert!(shell.tabs[0].is_dirty());
    }

    #[test]
    fn shortcuts_leave_keys_alone_under_a_dialog_or_in_source_mode() {
        let ctx = egui::Context::default();
        let (mut shell, id) = shell_with_tab(3, "- item");
        shell.about = true;
        let mut dialog_enter = true;
        let _ = ctx.run(key_event(egui::Key::Enter), |ctx| {
            ctx.memory_mut(|memory| memory.request_focus(id));
            editor::select_chars(ctx, id, 6..6, false);
            shell.handle_enter(ctx);
            dialog_enter = ctx.input(|input| input.key_pressed(egui::Key::Enter));
        });
        assert!(dialog_enter, "a dialog keeps Enter for its own controls");
        assert_eq!(shell.tabs[0].text, "- item");

        shell.about = false;
        shell.source = true;
        let mut source_tab = true;
        let _ = ctx.run(key_event(egui::Key::Tab), |ctx| {
            ctx.memory_mut(|memory| memory.request_focus(id));
            shell.handle_tab(ctx);
            source_tab = ctx.input(|input| input.key_pressed(egui::Key::Tab));
        });
        assert!(source_tab, "Tab in source mode belongs to the TextEdit");
        assert_eq!(shell.tabs[0].text, "- item");
    }

    fn ime_event(event: egui::ImeEvent) -> egui::Event {
        egui::Event::Ime(event)
    }

    fn ime_test_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        ctx
    }

    fn key_press(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn raw_input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            events,
            ..Default::default()
        }
    }

    /// One frame of the editing page: the shell's key handling first, then the
    /// editor, in the order `Shell::update` runs them.
    fn editor_frame(
        ctx: &egui::Context,
        shell: &mut Shell,
        images: &mut editor::images::Images,
        events: Vec<egui::Event>,
        prepare: impl Fn(&egui::Context),
    ) {
        let tokens = colamd_theme::Tokens::light();
        let mut input = raw_input(events);
        shell.filter_ime_input(&mut input.events, input.focused);
        let _ = ctx.run(input, |ctx| {
            prepare(ctx);
            shell.shortcuts(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                editor::show(
                    ui,
                    &mut shell.tabs[0],
                    &tokens,
                    16.0,
                    &editor::Page::default(),
                    images,
                );
            });
        });
    }

    fn palette_frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<egui::Event>) {
        let tokens = colamd_theme::Tokens::light();
        let mut input = raw_input(events);
        shell.filter_ime_input(&mut input.events, input.focused);
        let _ = ctx.run(input, |ctx| {
            shell.shortcuts(ctx);
            shell.palette(ctx, &tokens);
        });
    }

    fn dialogs_frame(
        ctx: &egui::Context,
        shell: &mut Shell,
        tokens: &Tokens,
        events: Vec<egui::Event>,
    ) {
        let mut input = raw_input(events);
        shell.filter_ime_input(&mut input.events, input.focused);
        let _ = ctx.run(input, |ctx| {
            shell.shortcuts(ctx);
            shell.dialogs(ctx, tokens);
        });
    }

    #[test]
    fn ime_enter_accepts_the_candidate_instead_of_continuing_the_list() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(10, "- item");
        let mut images = editor::images::Images::default();
        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 6..6, false)
        });
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("ni".into())),
            ],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, "- itemni");
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                key_press(egui::Key::Enter),
                ime_event(egui::ImeEvent::Commit("你".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
            |_| {},
        );
        assert_eq!(
            shell.tabs[0].text, "- item你",
            "Enter accepts the candidate; it must not also continue the list or insert a newline"
        );
        // Once the composition is over, Enter belongs to the editor again.
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![key_press(egui::Key::Enter)],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, "- item你\n- ");
    }

    #[test]
    fn ime_tab_accepts_the_candidate_instead_of_indenting_the_list() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(11, "- item");
        let mut images = editor::images::Images::default();
        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 6..6, false)
        });
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("ni".into())),
            ],
            |_| {},
        );
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                key_press(egui::Key::Tab),
                ime_event(egui::ImeEvent::Commit("你".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
            |_| {},
        );
        assert_eq!(
            shell.tabs[0].text, "- item你",
            "Tab picks a candidate while composing; it must not indent the item"
        );
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![key_press(egui::Key::Tab)],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, "  - item你");
    }

    #[test]
    fn ime_escape_cancels_the_composition_instead_of_closing_the_palette() {
        let ctx = ime_test_ctx();
        let (mut shell, _) = shell_with_tab(12, "hello");
        shell.open_palette();
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("source".into())),
            ],
        );
        assert_eq!(shell.palette.query, "source");
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                key_press(egui::Key::Escape),
                ime_event(egui::ImeEvent::Preedit(String::new())),
                ime_event(egui::ImeEvent::Disabled),
            ],
        );
        assert!(shell.palette.open, "Escape only cancels the composition");
        assert_eq!(shell.palette.query, "");
        palette_frame(&ctx, &mut shell, vec![key_press(egui::Key::Escape)]);
        assert!(
            !shell.palette.open,
            "a plain Escape still closes the palette"
        );
    }

    #[test]
    fn ime_enter_commits_the_palette_query_instead_of_running_the_command() {
        let ctx = ime_test_ctx();
        let (mut shell, _) = shell_with_tab(13, "hello");
        shell.lang = Lang::Zh;
        shell.open_palette();
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("shezhi".into())),
            ],
        );
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                key_press(egui::Key::Enter),
                ime_event(egui::ImeEvent::Commit("设置".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
        );
        assert!(
            shell.palette.open,
            "Enter accepted the candidate, it did not run the command"
        );
        assert_eq!(shell.palette.query, "设置");
        assert!(!shell.settings);
        // With the composition over, Enter runs the selected command.
        palette_frame(&ctx, &mut shell, vec![key_press(egui::Key::Enter)]);
        assert!(shell.settings);
        assert!(!shell.palette.open);
    }

    #[test]
    fn ime_arrows_choose_a_candidate_instead_of_moving_the_palette_selection() {
        let ctx = ime_test_ctx();
        let (mut shell, _) = shell_with_tab(14, "hello");
        shell.open_palette();
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("s".into())),
            ],
        );
        assert_eq!(shell.palette.query, "s");
        // The candidate window takes the arrow without an IME event of its own.
        palette_frame(&ctx, &mut shell, vec![key_press(egui::Key::ArrowDown)]);
        assert_eq!(
            shell.palette.selected, 0,
            "ArrowDown moved through candidates, not the palette"
        );
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                ime_event(egui::ImeEvent::Commit("s".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
        );
        palette_frame(&ctx, &mut shell, vec![key_press(egui::Key::ArrowDown)]);
        assert_eq!(
            shell.palette.selected, 1,
            "a plain ArrowDown moves the selection again"
        );
    }

    #[test]
    fn ime_escape_cancels_the_composition_before_the_rename_dialog_closes() {
        let ctx = ime_test_ctx();
        let tokens = colamd_theme::Tokens::light();
        let (mut shell, _) = shell_with_tab(15, "hello");
        shell.tree_edit = Some(TreeEdit::Rename {
            path: std::env::temp_dir().join("colamd-ime-rename-test.md"),
            name: "old".into(),
        });
        shell.tree_focus = true;
        dialogs_frame(&ctx, &mut shell, &tokens, vec![]);
        dialogs_frame(&ctx, &mut shell, &tokens, vec![]);
        dialogs_frame(
            &ctx,
            &mut shell,
            &tokens,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("xin".into())),
            ],
        );
        dialogs_frame(
            &ctx,
            &mut shell,
            &tokens,
            vec![
                key_press(egui::Key::Escape),
                ime_event(egui::ImeEvent::Preedit(String::new())),
                ime_event(egui::ImeEvent::Disabled),
            ],
        );
        let Some(TreeEdit::Rename { name, .. }) = shell.tree_edit.as_ref() else {
            panic!("Escape only cancelled the composition, the rename dialog stays open");
        };
        assert_eq!(name, "old");
        dialogs_frame(
            &ctx,
            &mut shell,
            &tokens,
            vec![key_press(egui::Key::Escape)],
        );
        assert!(shell.tree_edit.is_none(), "a plain Escape still cancels");
    }

    #[test]
    fn ime_enter_accepts_the_candidate_in_the_rename_dialog() {
        let ctx = ime_test_ctx();
        let tokens = colamd_theme::Tokens::light();
        let (mut shell, _) = shell_with_tab(16, "hello");
        shell.tree_edit = Some(TreeEdit::Rename {
            path: std::env::temp_dir().join("colamd-ime-rename-test.md"),
            name: "old".into(),
        });
        shell.tree_focus = true;
        dialogs_frame(&ctx, &mut shell, &tokens, vec![]);
        dialogs_frame(&ctx, &mut shell, &tokens, vec![]);
        dialogs_frame(
            &ctx,
            &mut shell,
            &tokens,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("xin".into())),
            ],
        );
        dialogs_frame(
            &ctx,
            &mut shell,
            &tokens,
            vec![
                key_press(egui::Key::Enter),
                ime_event(egui::ImeEvent::Commit("新".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
        );
        assert!(
            shell.error.is_none(),
            "Enter accepted the candidate, it must not commit the rename"
        );
        let Some(TreeEdit::Rename { name, .. }) = shell.tree_edit.as_ref() else {
            panic!("the rename dialog stays open after accepting a candidate");
        };
        assert_eq!(name, "old新");
    }

    #[test]
    fn ime_lost_focus_ends_the_composition() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(17, "- item");
        let mut images = editor::images::Images::default();
        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 6..6, false)
        });
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("ni".into())),
            ],
            |_| {},
        );
        assert!(shell.ime_composing);
        // The window loses focus mid-composition: the candidate window is
        // gone, so the next keys are ordinary editor keys again.
        let tokens = colamd_theme::Tokens::light();
        let mut input = raw_input(vec![]);
        input.focused = false;
        shell.filter_ime_input(&mut input.events, input.focused);
        let _ = ctx.run(input, |ctx| {
            shell.shortcuts(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                editor::show(
                    ui,
                    &mut shell.tabs[0],
                    &tokens,
                    16.0,
                    &editor::Page::default(),
                    &mut images,
                );
            });
        });
        assert!(!shell.ime_composing, "losing focus ends the composition");
        assert_eq!(shell.tabs[0].text, "- item");
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![key_press(egui::Key::Enter)],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, "- item\n- ");
    }

    #[test]
    fn ime_guard_keeps_key_releases_so_keys_down_is_cleared() {
        let (mut shell, _) = shell_with_tab(18, "hello");
        let mut events = vec![
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            key_press(egui::Key::Enter),
            ime_event(egui::ImeEvent::Enabled),
        ];
        shell.filter_ime_input(&mut events, true);
        assert!(shell.ime_composing);
        assert_eq!(
            events.len(),
            2,
            "only the press is taken, the release stays"
        );
        assert!(matches!(
            events[0],
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed: false,
                ..
            }
        ));
        assert!(matches!(events[1], egui::Event::Ime(_)));
    }
}
