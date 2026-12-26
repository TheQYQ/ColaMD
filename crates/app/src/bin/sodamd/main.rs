//! SodaMD's application shell (egui).
//!
//! The layout follows a paper desk: a menu bar, an independent strip of open
//! documents, a sidebar with its own tabs and a centered sheet floating over
//! the desk, above a quiet footer.

// A GUI application: without this Windows opens a console window behind the
// editor. Redirected stderr still receives debug output.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod chrome;
mod commands;
mod dialogs;
mod editor;
mod fonts;
#[path = "../../i18n.rs"]
mod i18n;
mod icons;
mod menus;
#[path = "pdf_export.rs"]
mod pdf_export;
mod style;
mod tabs;
mod widgets;

use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::BTreeSet,
    ffi::OsStr,
    io,
    ops::{Range, RangeInclusive},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{self, AtomicBool},
        mpsc,
    },
};

use eframe::egui::{
    self, Align, Align2, Color32, Event, FontFamily, FontId, Key, Layout, Modifiers, Rect,
    RichText, Rounding, ScrollArea, Sense, Stroke, TextStyle, Theme, Ui, UiBuilder,
    ViewportCommand,
};
use i18n::{Lang, strings};
use menus::{menu_item, menu_separator};
use sodamd_document::history::{HistoryEntry, VersionHistory};
use sodamd_theme::Tokens;
use tabs::{Tab, TreeEntry};
use widgets::{
    TextInputOptions, dialog_copy, document_tab, icon_button, kbd, modal_backdrop, outline_row,
    overlay_header, overlay_title, page_column, page_width, palette_row, segmented_compact,
    text_input, tree_row, vertical_rule, window_buttons,
};

/// Hits the folder-wide search stops at.
const SEARCH_HITS: usize = 200;

/// Spaces one indent step adds; two matches a Markdown list's `- ` marker.
const INDENT: usize = 2;

/// Font-size bounds for the settings stepper.
const FONT_SIZE_RANGE: RangeInclusive<f32> = 8.0..=32.0;

fn clamp_font_size(size: f32) -> f32 {
    if !size.is_finite() {
        return 16.0;
    }
    size.clamp(*FONT_SIZE_RANGE.start(), *FONT_SIZE_RANGE.end())
}

/// Interface zoom bounds, as a multiple of the default scale.
const ZOOM_RANGE: RangeInclusive<f32> = 0.5..=2.0;

/// One keyboard zoom step, matching egui's own zoom increment.
const ZOOM_STEP: f32 = 0.1;

/// Rounding keeps repeated steps and wheel deltas from accumulating float noise.
fn clamp_zoom_factor(factor: f32) -> f32 {
    if !factor.is_finite() {
        return 1.0;
    }
    let clamped = factor.clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
    (clamped * 1000.0).round() / 1000.0
}

/// Converts raw ctrl+wheel and pinch events into discrete `ZOOM_STEP` counts.
///
/// Reading raw events bypasses egui's multi-frame wheel smoothing, which would
/// otherwise trigger dozens of fractional `set_zoom_factor` calls per notch.
fn wheel_zoom_steps(events: &[egui::Event], modifiers: egui::Modifiers, accum: &mut f32) -> i32 {
    let mut steps = 0i32;
    let mut saw_zoom = false;
    for event in events {
        match event {
            egui::Event::MouseWheel {
                unit,
                delta,
                modifiers: ev_mod,
            } if ev_mod.ctrl || ev_mod.mac_cmd || ev_mod.command => match unit {
                egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => {
                    if delta.y > 0.0 {
                        steps += 1;
                    } else if delta.y < 0.0 {
                        steps -= 1;
                    }
                    saw_zoom = true;
                }
                egui::MouseWheelUnit::Point => {
                    *accum += delta.y / 40.0;
                    saw_zoom = true;
                }
            },
            egui::Event::Zoom(factor) if factor.is_finite() && *factor > 0.0 => {
                *accum += factor.ln() / ZOOM_STEP;
                saw_zoom = true;
            }
            _ => {}
        }
    }
    let extra = accum.trunc() as i32;
    if extra != 0 {
        *accum -= extra as f32;
        steps += extra;
    }
    if !saw_zoom && !(modifiers.ctrl || modifiers.mac_cmd || modifiers.command) {
        *accum = 0.0;
    }
    steps
}

fn clamp_pref_line_height(value: f32) -> f32 {
    if !value.is_finite() {
        return sodamd_config::Preferences::default().line_height;
    }
    value.clamp(1.2, 2.4)
}

fn clamp_pref_content_width(value: f32) -> f32 {
    if !value.is_finite() {
        return sodamd_config::Preferences::default().content_width;
    }
    value.clamp(480.0, 1280.0)
}

fn clamp_window_size(size: Option<(f32, f32)>) -> egui::Vec2 {
    match size {
        Some((w, h)) if w.is_finite() && h.is_finite() => {
            egui::vec2(w.clamp(640.0, 7680.0), h.clamp(400.0, 4320.0))
        }
        _ => egui::vec2(1040.0, 807.0),
    }
}

/// Returns `true` when `name` is a single normal path component with no separators.
fn valid_tree_name(name: &str) -> bool {
    if name.contains(['/', '\\']) {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

/// Remaps `entry` when it equals `from` or lives under directory `from`.
fn remap_path_prefix(entry: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    if entry == from {
        Some(to.to_path_buf())
    } else {
        entry.strip_prefix(from).ok().map(|rel| to.join(rel))
    }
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
    let mut prefs = sodamd_config::load();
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
        "SodaMD",
        options,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            style::install(&cc.egui_ctx);
            // The zoom shortcuts are handled by the shell so they persist and
            // share the same bounds and steps as the menus and command palette.
            cc.egui_ctx
                .options_mut(|options| options.zoom_with_keyboard = false);
            cc.egui_ctx.set_zoom_factor(zoom);
            let mut shell = Shell::new(prefs);
            let wake_ctx = cc.egui_ctx.clone();
            shell.set_repaint_wake(Arc::new(move || wake_ctx.request_repaint()));
            Ok(Box::new(shell) as Box<dyn eframe::App>)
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
    Close(u64),
    /// Close every tab but `keep`, prompting dirty ones one at a time.
    CloseOthers {
        keep: u64,
        id: u64,
    },
    Quit,
    /// Open the delete confirmation once this path's unsaved tabs are settled.
    Delete(PathBuf),
    /// Read this tab's file again once its unsaved changes are settled.
    Reload(u64),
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
    NextTab,
    PrevTab,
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
    const ALL: [Command; 75] = [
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
        Command::NextTab,
        Command::PrevTab,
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

    /// What this command does to the buffer, if anything.
    ///
    /// This is the one place that maps an application command to a text
    /// command, so the menus, the shortcuts and the command palette cannot
    /// drift apart.
    fn text_command(self) -> Option<TextCommand> {
        Some(match self {
            Command::TableRow => TextCommand::TableRow,
            Command::TableColumn => TextCommand::TableColumn,
            Command::TableRowDelete => TextCommand::TableRowDelete,
            Command::TableColumnDelete => TextCommand::TableColumnDelete,
            Command::AlignLeft => TextCommand::AlignColumn(commands::ColumnAlign::Left),
            Command::AlignCenter => TextCommand::AlignColumn(commands::ColumnAlign::Center),
            Command::AlignRight => TextCommand::AlignColumn(commands::ColumnAlign::Right),
            Command::Heading(level) => TextCommand::Heading(Some(level)),
            Command::Paragraph => TextCommand::Heading(None),
            Command::HeadingUp => TextCommand::ShiftHeading(1),
            Command::HeadingDown => TextCommand::ShiftHeading(-1),
            Command::BulletList => TextCommand::LinePrefix("- "),
            Command::OrderedList => TextCommand::LinePrefix("1. "),
            Command::TaskList => TextCommand::LinePrefix("- [ ] "),
            Command::TaskStatus => TextCommand::TaskStatus,
            Command::BlockQuote => TextCommand::LinePrefix("> "),
            Command::CodeBlock => TextCommand::Wrap("```\n", "\n```"),
            Command::MathBlock => TextCommand::InsertBlock("$$\n\n$$", 3),
            Command::Table => TextCommand::Table,
            Command::HorizontalRule => TextCommand::InsertBlock("---", 3),
            Command::TableOfContents => TextCommand::InsertBlock("[TOC]", 5),
            Command::Indent => TextCommand::Indent,
            Command::Outdent => TextCommand::Outdent,
            Command::Bold => TextCommand::Wrap("**", "**"),
            Command::Italic => TextCommand::Wrap("*", "*"),
            Command::Underline => TextCommand::Wrap("<u>", "</u>"),
            Command::Strikethrough => TextCommand::Wrap("~~", "~~"),
            Command::InlineCode => TextCommand::Wrap("`", "`"),
            Command::InlineMath => TextCommand::Wrap("$", "$"),
            Command::Superscript => TextCommand::Wrap("<sup>", "</sup>"),
            Command::Subscript => TextCommand::Wrap("<sub>", "</sub>"),
            Command::Link => TextCommand::Link,
            Command::Comment => TextCommand::Wrap("<!-- ", " -->"),
            Command::MoveLineUp => TextCommand::MoveLines(true),
            Command::MoveLineDown => TextCommand::MoveLines(false),
            Command::DeleteLine => TextCommand::DeleteLine,
            _ => return None,
        })
    }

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
            Command::NextTab => s.item_next_tab.into(),
            Command::PrevTab => s.item_prev_tab.into(),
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
    /// Cached match list keyed by `(tab_id, revision, query)`.
    cached_key: Option<(u64, u64, String)>,
    cached_matches: Vec<Range<usize>>,
}

impl Find {
    fn matches_for(&mut self, tab: &Tab) -> &[Range<usize>] {
        let hit = self
            .cached_key
            .as_ref()
            .is_some_and(|(id, rev, q)| *id == tab.id && *rev == tab.revision && q == &self.query);
        if !hit {
            self.cached_matches = editor::find::all(&tab.text, &self.query);
            self.cached_key = Some((tab.id, tab.revision, self.query.clone()));
        }
        &self.cached_matches
    }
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
struct FolderSearch {
    open: bool,
    query: String,
    /// Trimmed query that produced `hits`, so typing alone never shows "No results".
    searched: Option<String>,
    /// Path, 0-based line and the line's text for each hit.
    hits: Vec<(PathBuf, usize, String)>,
    /// Asks for the keyboard focus after opening.
    focus: bool,
    /// Monotonic id used to discard stale background search results.
    generation: u64,
    /// True while a background search thread is running.
    searching: bool,
    /// Cancellation flag shared with the active background search worker.
    cancel: Arc<AtomicBool>,
}

impl Default for FolderSearch {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            searched: None,
            hits: Vec::new(),
            focus: false,
            generation: 0,
            searching: false,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Completed work sent back from background threads to the UI thread.
enum BackgroundResult {
    FolderSearch {
        generation: u64,
        query: String,
        hits: Vec<(PathBuf, usize, String)>,
    },
    AssetCleanup {
        generation: u64,
        path: PathBuf,
        result: io::Result<editor::assets::AssetCleanup>,
    },
    PdfExport {
        path: PathBuf,
        result: Result<(), String>,
    },
    PrintPdf {
        path: PathBuf,
        result: Result<(), String>,
    },
}

#[derive(Clone, Copy)]
struct EditHistoryCache {
    key: (u64, u64, u64),
    available: (bool, bool),
}

struct Shell {
    lang: Lang,
    /// The active design tokens, rebuilt by [`Shell::set_theme`].
    tokens: Tokens,
    /// Name of the theme whose egui style is installed, so a switch
    /// reinstalls it exactly once.
    applied_theme: Option<&'static str>,
    prefs: sodamd_config::Preferences,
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
    /// Accumulated fractional wheel/pinch zoom steps not yet applied.
    zoom_accum: f32,
    /// Open position of the editor right-click context menu, if any.
    editor_menu: Option<egui::Pos2>,
    /// Persistent state for the `/` slash quick-insert popup.
    slash: menus::SlashMenu,
    /// Index of the tab currently being drag-reordered.
    dragging_tab: Option<usize>,
    /// Asks for the keyboard focus to move to the editor.
    focus: bool,
    /// Whether an IME composition (preedit) is live.
    ime_composing: bool,
    /// Where the editor moves the caret to.
    jump: Option<editor::Jump>,
    prompt: Option<Pending>,
    /// Tabs answered "Don't save" in the current prompt flow. They stay dirty
    /// (so a cancelled flow still protects their edits) and are skipped while
    /// the prompt walks through the other tabs.
    discarded_prompt_tabs: BTreeSet<u64>,
    /// A failed file operation: the path and the error.
    error: Option<(PathBuf, String)>,
    /// A file changed on disk while its tab had unsaved edits.
    conflict: Option<PathBuf>,
    /// Additional dirty tabs with disk conflicts waiting behind `conflict`.
    pending_conflicts: std::collections::VecDeque<PathBuf>,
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
    /// Snapshot files corresponding to `recovered` (deleted on restore/discard).
    recovered_files: Vec<PathBuf>,
    /// Whether legacy shared recovery files contributed to `recovered`.
    recovered_legacy: bool,
    /// Instance-scoped recovery snapshot name so multiple windows never clash.
    recovery_name: String,
    /// The recovery snapshot exists but could not be read; keep it untouched.
    recovery_unreadable: bool,
    /// When the unsaved buffers were last written to the recovery folder.
    backup_at: std::time::Instant,
    /// When autosave last looked at the tabs.
    autosave_at: std::time::Instant,
    /// Tab id and revision of a failed autosave; the tab is not retried until
    /// its text changes again, so one failure does not re-pop the error dialog.
    autosave_failed: std::collections::HashMap<u64, u64>,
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
    /// Closed tab ids whose egui memory entries will be purged on the next frame.
    evicted_tabs: Vec<u64>,
    /// Cached Edit-menu undo/redo flags keyed by `(tab_id, revision, history_key)`.
    edit_history_cache: Option<EditHistoryCache>,
    /// Repaint callback passed to file watchers so background disk changes wake idle UI.
    repaint_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Channel carrying completed background search, asset-scan, and PDF jobs.
    bg_tx: mpsc::Sender<BackgroundResult>,
    bg_rx: mpsc::Receiver<BackgroundResult>,
    /// Monotonic id used to ignore stale asset cleanup scans.
    asset_scan_gen: u64,
    /// True while an unused-image scan is running in the background.
    asset_scanning: bool,
}

impl Shell {
    fn new(prefs: sodamd_config::Preferences) -> Self {
        let mut shell = Self::blank(prefs);
        let recovery_error =
            match tabs::recover_stale(&recovery_root(), &shell.recovery_name, chrome::pid_alive) {
                Ok(stale) => {
                    shell.recovered = stale.entries;
                    shell.recovered_files = stale.files;
                    shell.recovered_legacy = stale.legacy;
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
    fn blank(mut prefs: sodamd_config::Preferences) -> Self {
        prefs.zoom_factor = clamp_zoom_factor(prefs.zoom_factor);
        prefs.font_size = clamp_font_size(prefs.font_size);
        prefs.line_height = clamp_pref_line_height(prefs.line_height);
        prefs.content_width = clamp_pref_content_width(prefs.content_width);
        let tokens = Tokens::preset(&prefs.theme).unwrap_or_else(Tokens::light);
        let window_size = clamp_window_size(prefs.window_size);
        let (font_size, line_height, content_width) =
            (prefs.font_size, prefs.line_height, prefs.content_width);
        let (bg_tx, bg_rx) = mpsc::channel();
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
            zoom_accum: 0.0,
            editor_menu: None,
            slash: menus::SlashMenu::default(),
            dragging_tab: None,
            focus: false,
            ime_composing: false,
            jump: None,
            prompt: None,
            discarded_prompt_tabs: BTreeSet::new(),
            error: None,
            conflict: None,
            pending_conflicts: std::collections::VecDeque::new(),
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
            recovered_files: Vec::new(),
            recovered_legacy: false,
            recovery_name: tabs::instance_snapshot_name(
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos() as u64),
            ),
            recovery_unreadable: false,
            backup_at: std::time::Instant::now(),
            autosave_at: std::time::Instant::now(),
            autosave_failed: std::collections::HashMap::new(),
            window_size,
            print_temps: Vec::new(),
            export_status: None,
            resize: None,
            chrome_applied: false,
            evicted_tabs: Vec::new(),
            edit_history_cache: None,
            repaint_wake: None,
            bg_tx,
            bg_rx,
            asset_scan_gen: 0,
            asset_scanning: false,
        }
    }

    fn set_repaint_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.repaint_wake = Some(Arc::clone(&wake));
        self.images.enable_async();
        for tab in &mut self.tabs {
            tab.set_wake(Arc::clone(&wake));
        }
    }

    /// Applies finished background search, asset-scan, and PDF results on the UI thread.
    fn poll_background(&mut self) {
        let mut results = Vec::new();
        while let Ok(item) = self.bg_rx.try_recv() {
            results.push(item);
        }
        for item in results {
            match item {
                BackgroundResult::FolderSearch {
                    generation,
                    query,
                    hits,
                } => {
                    if generation != self.search.generation {
                        continue;
                    }
                    self.search.searching = false;
                    self.search.searched = Some(query);
                    self.search.hits = hits;
                }
                BackgroundResult::AssetCleanup {
                    generation,
                    path,
                    result,
                } => {
                    if generation != self.asset_scan_gen {
                        continue;
                    }
                    self.asset_scanning = false;
                    match result {
                        Ok(plan) if plan.orphans.is_empty() => {
                            self.export_status = Some(strings(self.lang).asset_cleanup_none.into());
                        }
                        Ok(plan) => {
                            self.export_status = None;
                            self.asset_cleanup = Some(plan);
                        }
                        Err(error) => {
                            self.export_status = None;
                            self.error = Some((path, error.to_string()));
                        }
                    }
                }
                BackgroundResult::PdfExport { path, result } => match result {
                    Ok(()) => {
                        self.export_status = Some(format!("PDF: {}", path.display()));
                    }
                    Err(error) => {
                        self.export_status = None;
                        self.error = Some((path, error));
                    }
                },
                BackgroundResult::PrintPdf { path, result } => match result {
                    Ok(()) => {
                        self.export_status = None;
                        if chrome::print_pdf(&path).is_err() {
                            let message = strings(self.lang).print_failed.to_string();
                            self.error = Some((path.clone(), message));
                        }
                        self.print_temps.push(path);
                    }
                    Err(error) => {
                        self.export_status = None;
                        self.error = Some((path, error));
                    }
                },
            }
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
        sodamd_config::save(&self.prefs);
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
            TextCommand::Wrap("```\n", "\n```") if selection.is_empty() => Some(
                commands::insert_isolated_block(&tab.text, selection, "```\n\n```", 4),
            ),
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
        let before_selection = editor::selection(ctx, id);
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let before_text = tab.text.clone();
        let selection = outcome.selection;
        tab.text = outcome.text;
        tab.edited();
        editor::select_chars(ctx, id, selection.clone(), true);
        editor::text_replaced(ctx, id, None);
        // The edit came from outside the TextEdit; tell its undo history.
        editor::feed_undo(
            ctx,
            id,
            &before_text,
            before_selection,
            &tab.text,
            selection,
        );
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
        let open: Vec<(Option<PathBuf>, String)> = self
            .tabs
            .iter()
            .map(|tab| (tab.path.clone(), tab.text.clone()))
            .collect();
        let workspace = self.folder.clone();
        self.asset_scan_gen = self.asset_scan_gen.wrapping_add(1);
        let generation = self.asset_scan_gen;
        self.asset_scanning = true;
        self.export_status = Some(strings(self.lang).scanning_assets.into());
        let tx = self.bg_tx.clone();
        let wake = self.repaint_wake.clone();
        let spawned = std::thread::Builder::new()
            .name("sodamd-asset-scan".into())
            .spawn(move || {
                let refs: Vec<(Option<&Path>, &str)> = open
                    .iter()
                    .map(|(p, t)| (p.as_deref(), t.as_str()))
                    .collect();
                let result = sodamd_fs::list_images(&path).and_then(|images| {
                    editor::assets::plan_cleanup(&path, &images, &text, &refs, workspace.as_deref())
                });
                let _ = tx.send(BackgroundResult::AssetCleanup {
                    generation,
                    path,
                    result,
                });
                if let Some(wake) = wake {
                    wake();
                }
            });
        if let Err(error) = spawned {
            self.asset_scanning = false;
            self.export_status = None;
            self.error = Some((PathBuf::from("assets"), error.to_string()));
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
            .add_filter(strings(self.lang).image_filter, sodamd_fs::IMAGE_EXTENSIONS)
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
        let saved = match sodamd_fs::import_image(&document, source) {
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

    /// Wraps non-empty selections on delimiter typing or web URL paste.
    fn editor_text_hooks(&mut self, ctx: &egui::Context) {
        if self.readonly
            || self.source
            || self.modal_open()
            || self.palette.open
            || self.ime_composing
            || self.editor_menu.is_some()
        {
            return;
        }
        let Some(tab_id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        let id = editor::edit_id(tab_id);
        if !editor::has_text_focus(ctx, id) {
            return;
        }
        let selection = editor::selection(ctx, id);
        if selection.start >= selection.end {
            return;
        }
        let Some(text_snapshot) = self.active_tab().map(|tab| tab.text.clone()) else {
            return;
        };
        let outcome = ctx.input_mut(|input| {
            if let Some(pos) = input.events.iter().position(|event| {
                matches!(event, Event::Paste(pasted)
                    if paste_url_as_link(&text_snapshot, selection.clone(), pasted).is_some())
            }) && let Event::Paste(pasted) = input.events.remove(pos)
            {
                return paste_url_as_link(&text_snapshot, selection.clone(), &pasted);
            }
            if let Some(pos) = input
                .events
                .iter()
                .position(|event| matches!(event, Event::Text(ch) if wrap_pair(ch).is_some()))
                && let Event::Text(ch) = input.events.remove(pos)
                && let Some((open, close)) = wrap_pair(&ch)
            {
                return Some(wrap_selection_text(
                    &text_snapshot,
                    selection.clone(),
                    open,
                    close,
                ));
            }
            None
        });
        if let Some(outcome) = outcome
            && let Some(tab) = self.active_tab_mut()
        {
            let before_text = tab.text.clone();
            let after_selection = outcome.selection;
            tab.text = outcome.text;
            tab.edited();
            editor::select_chars(ctx, id, after_selection.clone(), true);
            editor::text_replaced(ctx, id, None);
            editor::feed_undo(ctx, id, &before_text, selection, &tab.text, after_selection);
        }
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
        self.save_clipboard_image(ctx, id, document, image);
    }

    fn save_clipboard_image(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        document: Option<PathBuf>,
        image: arboard::ImageData<'_>,
    ) {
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
        match sodamd_fs::save_image(&document, &format!("pasted-{stamp}.png"), png.get_ref()) {
            Ok(saved) => self.insert_local_image(ctx, id, &document, &saved),
            Err(error) => self.image_error(document, error.to_string()),
        }
    }

    /// Pastes clipboard text (or an image when there is no text) into the
    /// active editor selection, recording an undo step.
    pub(crate) fn paste_clipboard(&mut self, ctx: &egui::Context) {
        if self.readonly {
            return;
        }
        let Some((id, document)) = self
            .active_tab()
            .map(|tab| (editor::edit_id(tab.id), tab.path.clone()))
        else {
            return;
        };
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            return;
        };
        if let Ok(raw_text) = clipboard.get_text()
            && !raw_text.is_empty()
        {
            let normalized = raw_text.replace("\r\n", "\n");
            let selection = editor::selection(ctx, id);
            let source_mode = self.source;
            if let Some(tab) = self.active_tab_mut() {
                let before_text = tab.text.clone();
                let outcome = (!source_mode)
                    .then(|| paste_url_as_link(&tab.text, selection.clone(), &normalized))
                    .flatten()
                    .unwrap_or_else(|| insert_at(&tab.text, selection.clone(), &normalized));
                let after_selection = outcome.selection;
                tab.text = outcome.text;
                tab.edited();
                editor::select_chars(ctx, id, after_selection.clone(), true);
                editor::text_replaced(ctx, id, None);
                editor::feed_undo(ctx, id, &before_text, selection, &tab.text, after_selection);
            }
            return;
        }
        if self.can_insert_image()
            && let Ok(image) = clipboard.get_image()
        {
            self.save_clipboard_image(ctx, id, document, image);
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
            let before_text = tab.text.clone();
            let before_selection = selection.clone();
            tab.text.replace_range(bytes, "");
            tab.edited();
            let after_selection = selection.start..selection.start;
            editor::select_chars(ctx, id, after_selection.clone(), true);
            editor::text_replaced(ctx, id, None);
            // The cut came from outside the TextEdit; tell its undo history.
            editor::feed_undo(
                ctx,
                id,
                &before_text,
                before_selection,
                &tab.text,
                after_selection,
            );
        }
    }

    fn select_all(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        // In segmented mode the whole document is split across editors, so
        // "all" means the focused cell or text segment.
        editor::select_all(ctx, tab);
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

    /// `sodamd [folder] [file…]` lists the folder in the sidebar and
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
            self.search.cancel.store(true, atomic::Ordering::Relaxed);
            self.search.generation = self.search.generation.wrapping_add(1);
            self.search.searching = false;
            self.search.searched = None;
            self.search.hits.clear();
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
        let tab = match Tab::open_with_wake(self.next_id, path.clone(), self.repaint_wake.clone()) {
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

    /// Promotes the next queued conflict whose tab is still open and dirty.
    pub(crate) fn promote_next_conflict(&mut self) {
        while self.conflict.is_none() {
            let Some(next) = self.pending_conflicts.pop_front() else {
                break;
            };
            let still_dirty = self
                .tabs
                .iter()
                .any(|tab| tab.is_dirty() && tab.path.as_deref() == Some(next.as_path()));
            if still_dirty {
                self.conflict = Some(next);
            }
        }
    }

    /// Takes in files that changed on disk: a tab without edits reloads, a
    /// tab with edits asks first (queueing additional dirty conflicts).
    fn check_external_change(&mut self, ctx: &egui::Context) {
        for index in 0..self.tabs.len() {
            if !self.tabs[index].externally_modified() {
                continue;
            }
            if self.tabs[index].is_dirty() {
                if let Some(path) = self.tabs[index].path.clone()
                    && self.conflict.as_deref() != Some(path.as_path())
                    && !self.pending_conflicts.iter().any(|queued| queued == &path)
                {
                    self.pending_conflicts.push_back(path);
                }
            } else {
                self.reload(index, ctx);
            }
        }
        self.promote_next_conflict();
    }

    /// Reads a tab's file again, replacing its text.
    fn reload(&mut self, index: usize, ctx: &egui::Context) -> bool {
        let Some(path) = self.tabs[index].path.clone() else {
            return false;
        };
        let id = self.tabs[index].id;
        match Tab::open_with_wake(id, path.clone(), self.repaint_wake.clone()) {
            Ok(mut tab) => {
                // Widget memory is keyed by the stable tab id; never let a
                // replacement buffer reuse the previous revision's spans.
                tab.revision = self.tabs[index].revision.wrapping_add(1);
                self.tabs[index] = tab;
                // The old cursor pointed into text that no longer exists.
                editor::reset_state(ctx, editor::edit_id(id));
                true
            }
            Err(error) => {
                self.error = Some((path, error.to_string()));
                false
            }
        }
    }

    /// Reads the active tab's file again, asking first when it has edits.
    fn reload_active(&mut self, ctx: &egui::Context) {
        let Some(index) = self.active else {
            return;
        };
        if self.tabs[index].is_dirty() {
            self.prompt = Some(Pending::Reload(self.tabs[index].id));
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
        if let Err(error) = sodamd_fs::reveal_in_explorer(&path) {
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
        self.editor_menu = None;
        self.slash.dismissed = None;
        // A pending jump belongs to the tab that queued it.
        self.jump = None;
        self.focus = true;
    }

    fn new_file(&mut self) {
        let mut tab = Tab::new(self.next_id);
        if let Some(wake) = self.repaint_wake.clone() {
            tab.set_wake(wake);
        }
        self.tabs.push(tab);
        self.next_id += 1;
        self.activate(self.tabs.len() - 1);
    }

    /// Starts another copy of the editor in its own window.
    fn new_window(&mut self) {
        let result = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(&exe).spawn().map(|_| exe));
        if let Err(error) = result {
            self.error = Some((PathBuf::from("sodamd"), error.to_string()));
        }
    }

    /// Closes a tab; one with unsaved changes asks first.
    fn close_tab(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if tab.is_dirty() {
            self.prompt = Some(Pending::Close(tab.id));
            return;
        }
        self.remove_tab(index);
    }

    /// Closes every tab without unsaved changes.
    fn close_saved_tabs(&mut self) {
        for index in (0..self.tabs.len()).rev() {
            if !self.tabs[index].is_dirty() {
                self.remove_tab(index);
            }
        }
    }

    /// Closes all tabs except `keep_id`; dirty tabs still prompt before closing.
    fn close_other_tabs(&mut self, keep_id: u64) {
        for index in (0..self.tabs.len()).rev() {
            if self.tabs[index].id != keep_id && !self.tabs[index].is_dirty() {
                self.remove_tab(index);
            }
        }
        if let Some(id) = self
            .tabs
            .iter()
            .find(|tab| tab.id != keep_id && tab.is_dirty())
            .map(|tab| tab.id)
        {
            self.prompt = Some(Pending::CloseOthers { keep: keep_id, id });
        }
    }

    fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// Moves the active tab forward (`+1`) or backward (`-1`), wrapping around.
    fn cycle_tab(&mut self, delta: isize) {
        if self.tabs.len() < 2 {
            return;
        }
        let len = self.tabs.len() as isize;
        let current = self.active.unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(len) as usize;
        self.activate(next);
    }

    /// Reorders the tab at `from` to `to`, keeping the active tab selected.
    fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.active.map(|active| {
            if active == from {
                to
            } else if from < active && active <= to {
                active - 1
            } else if to <= active && active < from {
                active + 1
            } else {
                active
            }
        });
    }

    fn remove_tab(&mut self, index: usize) {
        self.dragging_tab = None;
        self.jump = None;
        let removed = self.tabs.remove(index);
        self.evicted_tabs.push(removed.id);
        self.autosave_failed.remove(&removed.id);
        self.active = self.active.and_then(|active| match active.cmp(&index) {
            Ordering::Greater => Some(active - 1),
            Ordering::Equal if self.tabs.is_empty() => None,
            Ordering::Equal => Some(index.min(self.tabs.len() - 1)),
            Ordering::Less => Some(active),
        });
        self.focus = self.active.is_some();
    }

    fn flush_evicted_tabs(&mut self, ctx: &egui::Context) {
        for id in self.evicted_tabs.drain(..) {
            editor::clear_state(ctx, editor::edit_id(id));
        }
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
        self.save_to_inner(index, path, false);
    }

    /// Save As may switch a legacy-encoded document to UTF-8 when the text
    /// grew characters its original encoding cannot represent.
    fn save_as_to(&mut self, index: usize, path: PathBuf) {
        self.save_to_inner(index, path, true);
    }

    fn save_to_inner(&mut self, index: usize, path: PathBuf, allow_utf8: bool) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let id = tab.id;
        let plain = tabs::plain(&path);
        if self
            .tabs
            .iter()
            .any(|other| other.id != id && other.path.as_deref() == Some(plain.as_path()))
        {
            self.error = Some((path, strings(self.lang).already_open.to_owned()));
            return;
        }
        if tab.unencodable() {
            if allow_utf8 {
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.use_utf8();
                }
            } else {
                self.error = Some((path, strings(self.lang).encoding_unmappable.to_owned()));
                return;
            }
        }
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if let Err(error) = tab.save(path.clone()) {
            self.error = Some((path, error.to_string()));
            return;
        }
        self.autosave_failed.remove(&id);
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
        self.save_as_to(index, path);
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
            sodamd_markdown::export::to_html_document_with_local_images(&markdown, &title, base);
        if let Err(error) = sodamd_fs::atomic_write(&path, html.as_bytes()) {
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
        self.export_status = Some(strings(self.lang).exporting_pdf.into());
        let tx = self.bg_tx.clone();
        let wake = self.repaint_wake.clone();
        let worker_path = path.clone();
        let spawned = std::thread::Builder::new()
            .name("sodamd-pdf-export".into())
            .spawn(move || {
                let result =
                    pdf_export::write_pdf(&markdown, &title, &worker_path, source.as_deref());
                let _ = tx.send(BackgroundResult::PdfExport {
                    path: worker_path,
                    result,
                });
                if let Some(wake) = wake {
                    wake();
                }
            });
        if let Err(error) = spawned {
            self.export_status = None;
            self.error = Some((path, error.to_string()));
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
            "sodamd-print-{}-{}-{}.pdf",
            std::process::id(),
            self.active.unwrap_or(0),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis())
                .unwrap_or(0)
        ));
        self.export_status = Some(strings(self.lang).exporting_pdf.into());
        let tx = self.bg_tx.clone();
        let wake = self.repaint_wake.clone();
        let worker_path = path.clone();
        let spawned = std::thread::Builder::new()
            .name("sodamd-pdf-print".into())
            .spawn(move || {
                let result =
                    pdf_export::write_pdf(&markdown, &title, &worker_path, source.as_deref());
                let _ = tx.send(BackgroundResult::PrintPdf {
                    path: worker_path,
                    result,
                });
                if let Some(wake) = wake {
                    wake();
                }
            });
        if let Err(error) = spawned {
            self.export_status = None;
            self.error = Some((path, error.to_string()));
        }
    }

    // ── Unsaved changes ───────────────────────────────────────────────

    /// The dirty tab the prompt asks about, if any is left.
    fn prompted(&self) -> Option<usize> {
        match self.prompt.as_ref()? {
            Pending::Close(id) | Pending::CloseOthers { id, .. } => self
                .tab_index(*id)
                .filter(|&index| self.tabs[index].is_dirty()),
            Pending::Quit => self
                .tabs
                .iter()
                .position(|tab| tab.is_dirty() && !self.discarded_prompt_tabs.contains(&tab.id)),
            Pending::Delete(path) => self
                .dirty_under(path)
                .find(|&index| !self.discarded_prompt_tabs.contains(&self.tabs[index].id)),
            Pending::Reload(id) => self
                .tab_index(*id)
                .filter(|&index| self.tabs[index].is_dirty()),
        }
    }

    /// Indexes of the unsaved tabs holding a file under `path`.
    fn dirty_under<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = usize> + 'a {
        self.tabs
            .iter()
            .enumerate()
            .filter_map(move |(index, tab)| {
                (tab.is_dirty() && tab.path.as_ref().is_some_and(|open| open.starts_with(path)))
                    .then_some(index)
            })
    }

    /// Whether any unsaved tab holds a file under `path`.
    fn has_dirty_under(&self, path: &Path) -> bool {
        self.dirty_under(path).next().is_some()
    }

    /// Carries out what the prompt was waiting for.
    fn resolve_prompt(&mut self, ctx: &egui::Context) {
        match self.prompt.take() {
            Some(Pending::Close(id)) => {
                if let Some(index) = self.tab_index(id) {
                    self.remove_tab(index);
                }
                self.discarded_prompt_tabs.remove(&id);
            }
            Some(Pending::CloseOthers { keep, id }) => {
                if let Some(index) = self.tab_index(id) {
                    self.remove_tab(index);
                }
                if let Some(next) = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id != keep && tab.is_dirty())
                    .map(|tab| tab.id)
                {
                    self.prompt = Some(Pending::CloseOthers { keep, id: next });
                }
            }
            Some(Pending::Quit) => {
                if self
                    .tabs
                    .iter()
                    .any(|tab| tab.is_dirty() && !self.discarded_prompt_tabs.contains(&tab.id))
                {
                    self.prompt = Some(Pending::Quit);
                } else {
                    self.discarded_prompt_tabs.clear();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Some(Pending::Delete(path)) => {
                // Each unsaved tab under the folder gets its own answer first.
                let remaining = self
                    .dirty_under(&path)
                    .any(|index| !self.discarded_prompt_tabs.contains(&self.tabs[index].id));
                if remaining {
                    self.prompt = Some(Pending::Delete(path));
                } else {
                    self.discarded_prompt_tabs.clear();
                    self.tree_delete = Some(path);
                }
            }
            Some(Pending::Reload(id)) => {
                self.discarded_prompt_tabs.clear();
                if let Some(index) = self.tab_index(id) {
                    self.reload(index, ctx);
                }
            }
            None => {}
        }
    }

    /// Applies a named tree change: creates the file or folder, or renames.
    fn apply_tree_edit(&mut self, edit: TreeEdit, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if !valid_tree_name(name) {
            let base = match &edit {
                TreeEdit::NewFile { dir, .. } | TreeEdit::NewFolder { dir, .. } => dir.clone(),
                TreeEdit::Rename { path, .. } => path.clone(),
            };
            self.error = Some((
                base,
                io::Error::new(io::ErrorKind::InvalidInput, format!("invalid name: {name}"))
                    .to_string(),
            ));
            return;
        }
        match edit {
            TreeEdit::NewFile { dir, .. } => {
                let path = dir.join(name);
                match sodamd_fs::create_file(&path) {
                    Ok(()) => {
                        self.refresh_tree();
                        self.open_file(path);
                    }
                    Err(error) => self.error = Some((path, error.to_string())),
                }
            }
            TreeEdit::NewFolder { dir, .. } => {
                let path = dir.join(name);
                if let Err(error) = sodamd_fs::create_dir(&path) {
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
                let moving: Vec<(usize, PathBuf)> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter_map(|(index, tab)| {
                        tab.path
                            .as_deref()
                            .and_then(|open| remap_path_prefix(open, &path, &to))
                            .map(|moved| (index, moved))
                    })
                    .collect();
                let moved_history: Vec<(PathBuf, PathBuf)> = moving
                    .iter()
                    .filter_map(|(index, moved)| {
                        self.tabs[*index]
                            .path
                            .clone()
                            .map(|old| (old, moved.clone()))
                    })
                    .collect();
                // Windows directory watchers hold a handle inside watched folders,
                // blocking parent folder renames until dropped.
                for &(index, _) in &moving {
                    self.tabs[index].disarm();
                }
                match sodamd_fs::rename_path(&path, &to) {
                    Ok(()) => {
                        for (old, new) in moved_history {
                            let _ = self.history.relocate(&old, &new);
                        }
                        for (index, moved) in moving {
                            self.tabs[index].moved_to(moved);
                        }
                        // The file name is in the window title; let it refresh.
                        self.titled = None;
                        self.expanded = self
                            .expanded
                            .iter()
                            .map(|entry| {
                                remap_path_prefix(entry, &path, &to)
                                    .unwrap_or_else(|| entry.clone())
                            })
                            .collect();
                        let mut recent_changed = false;
                        for recent in &mut self.prefs.recent_files {
                            if let Some(moved) = remap_path_prefix(Path::new(recent), &path, &to) {
                                *recent = moved.to_string_lossy().into_owned();
                                recent_changed = true;
                            }
                        }
                        if recent_changed {
                            self.persist();
                        }
                        self.refresh_tree();
                    }
                    Err(error) => {
                        for (index, _) in moving {
                            self.tabs[index].rearm();
                        }
                        self.error = Some((path, error.to_string()));
                    }
                }
            }
        }
    }

    /// Deletes a path from the folder tree and closes the tabs it held.
    fn delete_tree_path(&mut self, path: PathBuf) {
        self.tree_delete = None;
        let affected: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| {
                tab.path
                    .as_ref()
                    .is_some_and(|open| open.starts_with(&path))
            })
            .map(|(index, _)| index)
            .collect();
        for &index in &affected {
            self.tabs[index].disarm();
        }
        match sodamd_fs::delete_path(&path) {
            Ok(()) => {
                for &index in affected.iter().rev() {
                    self.remove_tab(index);
                }
                self.prefs
                    .recent_files
                    .retain(|entry| !Path::new(entry).starts_with(&path));
                self.refresh_tree();
            }
            Err(error) => {
                for index in affected {
                    self.tabs[index].rearm();
                }
                self.error = Some((path, error.to_string()));
            }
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
            // A window-close request outranks a close/delete/reload prompt:
            // remember the quit intent so the window closes once the dirty
            // tabs are settled instead of letting them cancel it.
            if !matches!(self.prompt, Some(Pending::Quit)) {
                self.discarded_prompt_tabs.clear();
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

    /// Schedules a single wakeup for the next due backup/autosave when any tab
    /// is dirty, so timers still fire while the window is idle or unfocused.
    fn schedule_dirty_repaints(&self, ctx: &egui::Context) {
        if !self.tabs.iter().any(Tab::is_dirty) {
            return;
        }
        let mut next: Option<std::time::Duration> = None;
        if self.recovered.is_empty() && !self.recovery_unreadable {
            let rem = std::time::Duration::from_secs(5).saturating_sub(self.backup_at.elapsed());
            next = Some(rem);
        }
        if self.prefs.autosave
            && self.conflict.is_none()
            && self.prompt.is_none()
            && self
                .tabs
                .iter()
                .any(|tab| tab.is_dirty() && tab.path.is_some())
        {
            let rem = std::time::Duration::from_secs(2).saturating_sub(self.autosave_at.elapsed());
            next = Some(next.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(delay) = next {
            ctx.request_repaint_after(delay.max(std::time::Duration::from_millis(50)));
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
            let Some((id, revision)) = self
                .tabs
                .get(index)
                .filter(|tab| tab.is_dirty())
                .map(|tab| (tab.id, tab.revision))
            else {
                continue;
            };
            if self.autosave_failed.get(&id) == Some(&revision) {
                // This exact text already failed to save; wait for an edit.
                continue;
            }
            let Some(path) = self.tabs[index].path.clone() else {
                continue;
            };
            if self.tabs[index].unencodable() {
                self.autosave_failed.insert(id, revision);
                self.error = Some((path, strings(self.lang).encoding_unmappable.to_owned()));
                continue;
            }
            let Some(tab) = self.tabs.get_mut(index) else {
                continue;
            };
            match tab.save(path.clone()) {
                Ok(()) => {
                    self.autosave_failed.remove(&id);
                }
                Err(error) => {
                    self.autosave_failed.insert(id, revision);
                    self.error = Some((path, error.to_string()));
                }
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
        // The untitled name in the window title is localized; refresh it.
        self.titled = None;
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

    /// Applies one keyboard zoom step, snapped to the `ZOOM_STEP` grid.
    fn zoom(&mut self, ctx: &egui::Context, step: f32) {
        let snapped = ((self.prefs.zoom_factor + step) / ZOOM_STEP).round() * ZOOM_STEP;
        self.set_zoom(ctx, snapped);
    }

    /// Back to 100%.
    fn reset_zoom(&mut self, ctx: &egui::Context) {
        self.set_zoom(ctx, 1.0);
    }

    /// Applies discrete ctrl+wheel and pinch zoom steps from this frame's raw
    /// events so each wheel notch triggers one zoom change instead of dozens
    /// of fractional font-atlas rebuilds.
    fn wheel_zoom(&mut self, ctx: &egui::Context) {
        let steps = ctx.input(|input| {
            wheel_zoom_steps(&input.raw.events, input.modifiers, &mut self.zoom_accum)
        });
        if steps != 0 {
            self.zoom(ctx, steps as f32 * ZOOM_STEP);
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
                Event::Ime(egui::ImeEvent::Enabled) => {
                    composing = true;
                    ime_frame = true;
                }
                Event::Ime(egui::ImeEvent::Preedit(text)) => {
                    // Microsoft Pinyin often cancels composition (Esc or
                    // backspacing all letters) with `Preedit("")` and no
                    // trailing `Disabled`; clear composing so normal keys resume
                    // on the next frame while still filtering this frame.
                    composing = !text.is_empty();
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
        if self.modal_open() || self.palette.open {
            return;
        }
        let cmd = Modifiers::COMMAND;
        // Segmented widgets own document-level history; consuming the keys
        // here routes Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z through that stack instead
        // of letting egui undo only the focused cell.
        if !self.readonly
            && self.active_tab().is_some_and(|tab| {
                let id = editor::edit_id(tab.id);
                editor::is_segmented(ctx, id) && editor::has_editor_focus(ctx, id)
            })
        {
            let redo = ctx.input_mut(|input| {
                input.consume_key(cmd, Key::Y) || input.consume_key(cmd | Modifiers::SHIFT, Key::Z)
            });
            let undo = !redo && ctx.input_mut(|input| input.consume_key(cmd, Key::Z));
            if redo {
                self.history(ctx, true);
            } else if undo {
                self.history(ctx, false);
            }
        }
        // Most specific first: `consume_key` ignores extra Shift and Alt.
        let (
            save_as,
            export,
            open,
            save,
            new,
            new_tab,
            close,
            prev_tab,
            next_tab,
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
                input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab),
                input.consume_key(Modifiers::CTRL, Key::Tab),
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
        if prev_tab {
            self.cycle_tab(-1);
        }
        if next_tab {
            self.cycle_tab(1);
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
            self.run_command(Command::Indent, ctx);
        }
        if outdent {
            self.run_command(Command::Outdent, ctx);
        }
        if bold {
            self.run_command(Command::Bold, ctx);
        }
        if italic {
            self.run_command(Command::Italic, ctx);
        }
        if link {
            self.run_command(Command::Link, ctx);
        }
        if math_block {
            self.run_command(Command::MathBlock, ctx);
        }
        if move_up {
            self.run_command(Command::MoveLineUp, ctx);
        }
        if move_down {
            self.run_command(Command::MoveLineDown, ctx);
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
        if segmented && !self.readonly {
            let before_text = tab.text.clone();
            let before_selection = editor::selection(ctx, id);
            if let Some(changed) = editor::navigate_table(ctx, id, &mut tab.text, backward) {
                if changed {
                    let after_selection = editor::selection(ctx, id);
                    tab.edited();
                    editor::feed_undo(
                        ctx,
                        id,
                        &before_text,
                        before_selection,
                        &tab.text,
                        after_selection,
                    );
                }
                return;
            }
        }
        let selection = editor::selection(ctx, id);
        let table = commands::in_table(&tab.text, selection);
        if segmented && table {
            self.apply_command(ctx, TextCommand::TableCell(backward));
        } else {
            self.run_command(
                if backward {
                    Command::Outdent
                } else {
                    Command::Indent
                },
                ctx,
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
        let Some(outcome) = commands::continue_block(&tab.text, selection.clone()) else {
            return;
        };
        if !ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter)) {
            return;
        }
        let before_text = tab.text.clone();
        let after_selection = outcome.selection;
        tab.text = outcome.text;
        tab.edited();
        editor::select_chars(ctx, id, after_selection.clone(), true);
        // The edit came from outside the TextEdit; tell its undo history.
        editor::feed_undo(ctx, id, &before_text, selection, &tab.text, after_selection);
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
            } else if sodamd_fs::is_image_file(&path) {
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

    /// Searches every text file in the open folder on a background thread.
    fn run_search(&mut self) {
        self.search.cancel.store(true, atomic::Ordering::Relaxed);
        self.search.generation = self.search.generation.wrapping_add(1);
        self.search.hits.clear();
        self.search.searched = None;
        self.search.searching = false;
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let trimmed = self.search.query.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let generation = self.search.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.search.cancel = Arc::clone(&cancel);
        self.search.searching = true;
        let query = trimmed.to_lowercase();
        let tx = self.bg_tx.clone();
        let wake = self.repaint_wake.clone();
        let worker_folder = folder.clone();
        let spawned = std::thread::Builder::new()
            .name("sodamd-folder-search".into())
            .spawn(move || {
                let mut hits = Vec::new();
                for path in files_under(&worker_folder) {
                    if cancel.load(atomic::Ordering::Relaxed) {
                        return;
                    }
                    let text_file = path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| matches!(extension, "md" | "markdown" | "txt"));
                    if !text_file {
                        continue;
                    }
                    let Ok(file) = sodamd_fs::read_text_file(&path) else {
                        continue;
                    };
                    for (number, line) in file.text.lines().enumerate() {
                        if line.to_lowercase().contains(&query) {
                            hits.push((path.clone(), number, line.trim().to_owned()));
                            if hits.len() >= SEARCH_HITS {
                                break;
                            }
                        }
                    }
                    if hits.len() >= SEARCH_HITS {
                        break;
                    }
                }
                if cancel.load(atomic::Ordering::Relaxed) {
                    return;
                }
                let _ = tx.send(BackgroundResult::FolderSearch {
                    generation,
                    query: trimmed,
                    hits,
                });
                if let Some(wake) = wake {
                    wake();
                }
            });
        if let Err(error) = spawned {
            self.search.searching = false;
            self.error = Some((folder, error.to_string()));
        }
    }

    fn close_find(&mut self, ctx: &egui::Context) {
        self.find.open = false;
        self.find.focus = false;
        if let Some(tab) = self.active_tab() {
            editor::focus(ctx, tab);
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
            Some(tab) => format!("{} - SodaMD", tab.name(self.untitled())),
            None => "SodaMD".to_owned(),
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
    }

    // ── Menus ─────────────────────────────────────────────────────────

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
        enum TabMenu {
            Close(usize),
            CloseOthers(u64),
            CloseSaved,
            Reveal(PathBuf),
        }

        let (active, tabs) = (self.active, self.tabs.as_slice());
        let has_saved = tabs.iter().any(|tab| !tab.is_dirty());
        let has_others = tabs.len() > 1;
        let (mut activated, mut closing, mut new): (Option<usize>, Option<usize>, bool) =
            (None, None, false);
        let mut tab_menu: Option<TabMenu> = None;
        let mut tab_rects: Vec<Rect> = Vec::with_capacity(tabs.len());
        let mut drag_start: Option<usize> = None;
        ScrollArea::horizontal()
            .auto_shrink([false; 2])
            .show(&mut strip, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    for (index, tab) in tabs.iter().enumerate() {
                        let tab_chip = document_tab(
                            ui,
                            tab.name(s.untitled),
                            s.item_close_tab,
                            Some(index) == active,
                            tab.is_dirty(),
                            tokens,
                        );
                        let response = if let Some(path) = &tab.path {
                            tab_chip.response.on_hover_text(path.display().to_string())
                        } else {
                            tab_chip.response
                        };
                        tab_rects.push(response.rect);
                        if response.drag_started_by(egui::PointerButton::Primary) {
                            drag_start = Some(index);
                        }
                        let tab_id = tab.id;
                        let tab_path = tab.path.clone();
                        response.context_menu(|ui| {
                            if ui.add(menu_item(s.item_close_tab, "Ctrl+W")).clicked() {
                                tab_menu = Some(TabMenu::Close(index));
                            }
                            if ui
                                .add_enabled(has_others, menu_item(s.item_close_others, ""))
                                .clicked()
                            {
                                tab_menu = Some(TabMenu::CloseOthers(tab_id));
                            }
                            if ui
                                .add_enabled(has_saved, menu_item(s.item_close_saved, ""))
                                .clicked()
                            {
                                tab_menu = Some(TabMenu::CloseSaved);
                            }
                            menu_separator(ui);
                            if ui
                                .add_enabled(tab_path.is_some(), menu_item(s.item_copy_path, ""))
                                .clicked()
                                && let Some(path) = &tab_path
                            {
                                ui.ctx().copy_text(path.display().to_string());
                            }
                            if ui
                                .add_enabled(tab_path.is_some(), menu_item(s.item_reveal, ""))
                                .clicked()
                                && let Some(path) = tab_path.clone()
                            {
                                tab_menu = Some(TabMenu::Reveal(path));
                            }
                        });
                        if tab_chip.close.is_some_and(|close| close.clicked()) {
                            closing = Some(index);
                        } else if response.middle_clicked() {
                            // Middle click closes a tab, like every tabbed app.
                            closing = Some(index);
                        } else if response.clicked() {
                            activated = Some(index);
                        }
                        // The active tab stays in view however many are open.
                        if Some(index) == active && !ui.clip_rect().contains_rect(response.rect) {
                            response.scroll_to_me(Some(Align::Center));
                        }
                    }
                    new = icon_button(ui, tokens, icons::plus)
                        .on_hover_text(s.item_new_file)
                        .clicked();
                });
            });
        if let Some(index) = drag_start {
            self.dragging_tab = Some(index);
        }
        if let Some(from) = self.dragging_tab {
            if ui.input(|input| input.pointer.primary_down()) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if let Some(pos) = ui.ctx().pointer_interact_pos()
                    && let Some(to) = tab_rects
                        .iter()
                        .position(|rect| rect.x_range().contains(pos.x))
                    && to != from
                {
                    self.move_tab(from, to);
                    self.dragging_tab = Some(to);
                }
            } else {
                self.dragging_tab = None;
            }
        }
        match tab_menu {
            Some(TabMenu::Close(index)) => self.close_tab(index),
            Some(TabMenu::CloseOthers(id)) => self.close_other_tabs(id),
            Some(TabMenu::CloseSaved) => self.close_saved_tabs(),
            Some(TabMenu::Reveal(path)) => {
                if let Err(error) = sodamd_fs::reveal_in_explorer(&path) {
                    self.error = Some((path, error.to_string()));
                }
            }
            None => {}
        }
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

    /// The sidebar's own view switches, styled as a compact segmented control.
    fn sidebar_tabs(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let s = strings(self.lang);
        let control = &tokens.control;
        let selected = usize::from(self.sidebar_tab != SidebarTab::Files);
        let mut switch = None;
        egui::Frame::none()
            .inner_margin(egui::Margin::symmetric(control.space_md, control.space_sm))
            .show(ui, |ui| {
                if let Some(index) =
                    segmented_compact(ui, tokens, &[s.menu_file, s.outline], selected)
                {
                    switch = Some(if index == 0 {
                        SidebarTab::Files
                    } else {
                        SidebarTab::Outline
                    });
                }
            });
        if let Some(tab) = switch {
            self.sidebar_tab = tab;
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, tokens: &Tokens) {
        self.sidebar_tabs(ui, tokens);
        ui.add_space(tokens.control.space_xs);
        match self.sidebar_tab {
            SidebarTab::Files => self.file_tree(ui, tokens),
            SidebarTab::Outline => self.outline(ui, tokens),
        }
        // Keep the panel as wide as it was given, however short the list is.
        ui.expand_to_include_rect(ui.max_rect());
    }

    fn file_tree(&mut self, ui: &mut Ui, tokens: &Tokens) {
        if self.folder.is_none() {
            let s = strings(self.lang);
            let (control, colors, typography) =
                (&tokens.control, &tokens.colors, &tokens.typography);
            let mut open = false;
            ui.add_space(control.space_xl * 1.5);
            egui::Frame::none()
                .inner_margin(egui::Margin::symmetric(control.space_lg, 0.0))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        let badge_size = egui::vec2(44.0, 44.0);
                        let (badge, _) = ui.allocate_exact_size(badge_size, Sense::hover());
                        ui.painter().rect_filled(
                            badge,
                            Rounding::same(control.radius_large),
                            style::color(colors.surface_alt),
                        );
                        icons::folder_empty(
                            ui.painter(),
                            badge.center(),
                            style::color(colors.text_muted),
                        );
                        ui.add_space(control.space_md);
                        ui.add(egui::Label::new(
                            RichText::new(s.no_folder_open)
                                .font(FontId::proportional(typography.ui))
                                .color(style::color(colors.text_secondary)),
                        ));
                        ui.add_space(control.space_md);
                        if style::secondary_button(
                            ui,
                            tokens,
                            s.item_open_folder,
                            egui::vec2(0.0, control.button_height_small),
                        )
                        .clicked()
                        {
                            open = true;
                        }
                    });
                });
            if open {
                self.pick_folder();
            }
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
                // Tabs with unsaved edits ask before their files go.
                if self.has_dirty_under(&path) {
                    self.prompt = Some(Pending::Delete(path));
                } else {
                    self.tree_delete = Some(path);
                }
            }
            Some(TreeMenu::Reveal(path)) => {
                if let Err(error) = sodamd_fs::reveal_in_explorer(&path) {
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
            let (control, colors, typography) =
                (&tokens.control, &tokens.colors, &tokens.typography);
            ui.add_space(control.space_xl * 1.5);
            egui::Frame::none()
                .inner_margin(egui::Margin::symmetric(control.space_lg, 0.0))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        let (badge, _) =
                            ui.allocate_exact_size(egui::vec2(44.0, 44.0), Sense::hover());
                        ui.painter().rect_filled(
                            badge,
                            Rounding::same(control.radius_large),
                            style::color(colors.surface_alt),
                        );
                        icons::outline_empty(
                            ui.painter(),
                            badge.center(),
                            style::color(colors.text_muted),
                        );
                        ui.add_space(control.space_md);
                        ui.add(egui::Label::new(
                            RichText::new(strings(self.lang).outline_empty)
                                .font(FontId::proportional(typography.ui))
                                .color(style::color(colors.text_secondary)),
                        ));
                    });
                });
            return;
        }
        // The section the caret is in when visible, otherwise the top visible line.
        let line = self.active_tab().map_or(0, |tab| {
            let caret = editor::selection(ui.ctx(), editor::edit_id(tab.id)).start;
            let caret_line = tab
                .text
                .chars()
                .take(caret)
                .filter(|char| *char == '\n')
                .count();
            active_outline_line(caret_line, tab.visible_lines.as_ref())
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
        // An outline click is the only jump this frame can offer; a jump
        // queued by the find bar, folder search or undo/redo must survive.
        if jump.is_some() {
            self.jump = jump;
        }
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
        // A single sheet of paper floats over the desk with uniform rounding
        // and breathing room on all four sides.
        let area = ui.max_rect();
        let margin_y = control.space_md;
        let sheet_width = page_width(area.width(), tokens);
        let sheet_min_height = (area.height() - 2.0 * margin_y).max(1.0);
        let sheet_frame = || {
            egui::Frame::none()
                .fill(style::color(colors.bg))
                .stroke(Stroke::new(
                    control.border_width,
                    style::color(colors.paper_border),
                ))
                .rounding(Rounding::same(control.radius_paper))
                .shadow(style::paper_shadow(tokens))
        };

        let (jump, font_size) = (self.jump.take(), self.font_size);
        let found = if self.find.open {
            self.active
                .and_then(|index| self.tabs.get(index))
                .map(|tab| {
                    let matches = self.find.matches_for(tab).to_vec();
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
                editor::focus(ui.ctx(), tab);
            }
            let page = editor::Page {
                jump,
                found,
                source: self.source,
                focus: self.focus_mode,
                typewriter: self.typewriter,
                readonly: self.readonly,
                virtualize: true,
                lang: self.lang,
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
                            top: margin_y,
                            bottom: margin_y,
                        })
                        .show(ui, |ui| {
                            ui.set_width(sheet_width);
                            editor::show(ui, tab, tokens, font_size, &page, images);
                            let sheet = ui.min_rect();
                            let scroll_past_end = (area.height() * 0.45).max(160.0);
                            let bottom = (sheet.top() + sheet_min_height)
                                .max(sheet.bottom() + scroll_past_end);
                            ui.expand_to_include_rect(Rect::from_min_max(
                                sheet.left_top(),
                                egui::pos2(sheet.right(), bottom),
                            ));
                        });
                });
            if !self.modal_open()
                && ui.ctx().input(|input| input.pointer.secondary_clicked())
                && let Some(pos) = ui.ctx().input(|input| input.pointer.interact_pos())
                && area.contains(pos)
            {
                self.editor_menu = Some(pos);
            }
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
        let count = self
            .active
            .and_then(|index| self.tabs.get(index))
            .map_or(0, |tab| self.find.matches_for(tab).len());
        let (current, replacing) = (self.find.current, self.find.replacing);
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
                                    leading: Some(icons::search),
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
                            if icon_button(ui, tokens, icons::chevron_up).clicked() {
                                prev = true;
                            }
                            if icon_button(ui, tokens, icons::chevron_down).clicked() {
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

    /// The find bar's matches in the active tab, cached by revision and query.
    fn matches(&mut self) -> &[Range<usize>] {
        let Some(tab) = self.active.and_then(|index| self.tabs.get(index)) else {
            return &[];
        };
        self.find.matches_for(tab)
    }

    /// Selects the current match and scrolls it into view.
    fn jump_to_match(&mut self) {
        let current = self.find.current;
        let matches = self.matches();
        if matches.is_empty() {
            return;
        }
        let clamped = current.min(matches.len() - 1);
        let range = matches[clamped].clone();
        self.find.current = clamped;
        self.jump = Some(editor::Jump::Range(range));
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
            let id = editor::edit_id(tab.id);
            let before_text = tab.text.clone();
            let before_selection = editor::selection(ctx, id);
            if editor::find::replace(&mut tab.text, &ranges, &self.find.replace) == 0 {
                return;
            }
            tab.edited();
            editor::text_replaced(ctx, id, None);
            let after_selection = editor::selection(ctx, id);
            editor::feed_undo(
                ctx,
                id,
                &before_text,
                before_selection,
                &tab.text,
                after_selection,
            );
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
        let (rect, control, colors) = (ui.max_rect(), &tokens.control, &tokens.colors);
        let mut counts = ui.new_child(
            UiBuilder::new()
                .id_salt("counts")
                .max_rect(Rect::from_min_max(
                    egui::pos2(rect.left() + control.space_md, rect.top()),
                    egui::pos2(rect.center().x + rect.width() * 0.25, rect.bottom()),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        counts.spacing_mut().item_spacing.x = control.space_sm;
        if let Some(tab) = self.active_tab() {
            let muted = style::color(colors.text_muted);
            let sep = style::color(colors.text_disabled);
            let count = |text: &str| {
                egui::Label::new(
                    RichText::new(text)
                        .text_style(TextStyle::Small)
                        .color(muted),
                )
            };
            let dot = |ui: &mut Ui| {
                ui.add(egui::Label::new(
                    RichText::new("·").text_style(TextStyle::Small).color(sep),
                ));
            };
            let eol_name = tab.line_ending_name();
            let details = [
                s.lines(tab.lines),
                s.words(tab.words),
                s.characters(tab.chars),
                s.characters_no_spaces(tab.non_ws_chars),
            ]
            .join("\n");
            counts.add(count(&s.lines(tab.lines)));
            dot(&mut counts);
            counts.add(count(&s.words(tab.words)));
            dot(&mut counts);
            counts.add(count(tab.encoding_name()));
            dot(&mut counts);
            let eol_clicked = counts
                .add_enabled(
                    !self.readonly,
                    egui::Button::new(
                        RichText::new(eol_name)
                            .text_style(TextStyle::Small)
                            .color(muted),
                    )
                    .frame(false)
                    .min_size(egui::Vec2::ZERO),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(s.status_toggle_eol_hint)
                .clicked();
            if let Some(status) = &self.export_status {
                dot(&mut counts);
                counts.add(count(status));
            }
            // Hovering the counts gives the rest of the numbers.
            let response = counts.interact(
                counts.min_rect(),
                egui::Id::new("counts details"),
                Sense::hover(),
            );
            response.on_hover_text(details);
            if eol_clicked {
                self.toggle_line_ending();
            }
        }
        let mut corner = ui.new_child(
            UiBuilder::new()
                .id_salt("footer corner")
                .max_rect(Rect::from_min_max(
                    egui::pos2(rect.center().x, rect.top()),
                    egui::pos2(rect.right() - control.space_sm, rect.bottom()),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        corner.spacing_mut().item_spacing.x = control.space_xs;
        let (sidebar_rect, sidebar_toggle) =
            corner.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::click());
        let sidebar_toggle = sidebar_toggle.on_hover_text(s.item_toggle_sidebar);
        if sidebar_toggle.hovered() {
            corner.painter().rect_filled(
                sidebar_rect,
                Rounding::same(control.radius_small),
                style::color(colors.surface_alt),
            );
        }
        icons::sidebar(
            corner.painter(),
            sidebar_rect.center(),
            style::color(if sidebar_toggle.hovered() {
                colors.text
            } else {
                colors.text_muted
            }),
        );
        if sidebar_toggle.clicked() {
            self.set_sidebar(!self.sidebar_visible);
        }

        let dark = self.is_dark();
        let (theme_rect, theme_toggle) =
            corner.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::click());
        let theme_toggle = theme_toggle.on_hover_text(if dark { s.light } else { s.dark });
        if theme_toggle.hovered() {
            corner.painter().rect_filled(
                theme_rect,
                Rounding::same(control.radius_small),
                style::color(colors.surface_alt),
            );
        }
        let theme_color = style::color(if theme_toggle.hovered() {
            colors.text
        } else {
            colors.text_muted
        });
        if dark {
            icons::sun(corner.painter(), theme_rect.center(), theme_color);
        } else {
            icons::moon(corner.painter(), theme_rect.center(), theme_color);
        }
        if theme_toggle.clicked() {
            self.set_dark(!dark);
        }

        let zoom_pct = (self.prefs.zoom_factor * 100.0).round() as u32;
        let zoom_color = style::color(if zoom_pct != 100 {
            colors.accent_text
        } else {
            colors.text_muted
        });
        if corner
            .add(
                egui::Button::new(
                    RichText::new(format!("{zoom_pct}%"))
                        .text_style(TextStyle::Small)
                        .color(zoom_color),
                )
                .frame(false)
                .min_size(egui::Vec2::ZERO),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(s.status_reset_zoom_hint)
            .clicked()
        {
            self.reset_zoom(ui.ctx());
        }

        let modes = [
            (s.item_readonly_mode, self.readonly, 0u8),
            (s.item_typewriter_mode, self.typewriter, 1u8),
            (s.item_focus_mode, self.focus_mode, 2u8),
            (s.item_source_mode, self.source, 3u8),
        ];
        for (label, enabled, kind) in modes {
            if enabled
                && corner
                    .add(
                        egui::Button::new(
                            RichText::new(label)
                                .text_style(TextStyle::Small)
                                .color(style::color(colors.accent_text)),
                        )
                        .frame(false)
                        .min_size(egui::Vec2::ZERO),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                match kind {
                    0 => self.readonly = !self.readonly,
                    1 => self.typewriter = !self.typewriter,
                    2 => self.focus_mode = !self.focus_mode,
                    _ => self.source = !self.source,
                }
            }
        }
    }

    // ── Dialogs ───────────────────────────────────────────────────────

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

    /// Draws the modal dialogs and the overlay windows above the page.
    fn dialogs(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        if self.modal_open() {
            modal_backdrop(ctx, tokens, "dialog backdrop");
        }
        let escape = ctx.input(|input| input.key_pressed(Key::Escape));
        dialogs::show(self, ctx, tokens, escape);
        self.versions(ctx, tokens);
        self.folder_search(ctx, tokens);
        dialogs::recovery(self, ctx, tokens);
    }

    /// Reopens a buffer from the recovery folder: in its file when that still
    /// exists, as a new document otherwise.
    fn restore(&mut self, entry: tabs::Recovered, ctx: &egui::Context) {
        if let Some(path) = entry.path.filter(|path| path.is_file()) {
            let plain = tabs::plain(&path);
            self.open_file(path);
            // Only the tab holding this file may take the recovered text. A
            // failed open leaves another tab active (and reports why), so the
            // buffer falls through to a new document instead.
            if let Some(tab) = self
                .active_tab_mut()
                .filter(|tab| tab.path.as_deref() == Some(plain.as_path()))
            {
                tab.text = entry.text;
                tab.edited();
                let id = tab.id;
                // The old cursor, selection and undo history belong to the
                // pre-recovery buffer.
                editor::reset_state(ctx, editor::edit_id(id));
                return;
            }
        }
        let mut tab = Tab::new(self.next_id);
        if let Some(wake) = self.repaint_wake.clone() {
            tab.set_wake(wake);
        }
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
        let mut moved_by_key = false;
        // The arrows move the selection before the list is drawn.
        ctx.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                let next = (self.palette.selected + 1).min(last);
                moved_by_key = next != self.palette.selected;
                self.palette.selected = next;
            }
            if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                let next = self.palette.selected.saturating_sub(1);
                moved_by_key = next != self.palette.selected || moved_by_key;
                self.palette.selected = next;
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
                            leading: Some(icons::search),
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
                                    let row = palette_row(
                                        ui,
                                        tokens,
                                        &command.label(self.lang),
                                        selected,
                                    );
                                    if selected && moved_by_key {
                                        row.scroll_to_me(None);
                                    }
                                    if row.clicked() {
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
            editor::focus(ctx, tab);
        }
    }

    /// Cached undo/redo availability for the Edit menu so hovering it does not
    /// clone the full `TextEdit` undoer every frame.
    fn edit_history_available(&mut self, ctx: &egui::Context) -> (bool, bool) {
        if self.readonly {
            return (false, false);
        }
        let Some(tab_index) = self.active else {
            self.edit_history_cache = None;
            return (false, false);
        };
        let Some(tab) = self.tabs.get(tab_index) else {
            self.edit_history_cache = None;
            return (false, false);
        };
        let id = editor::edit_id(tab.id);
        let key = (tab.id, tab.revision, editor::history_key(ctx, id));
        if let Some(cached) = self.edit_history_cache
            && cached.key == key
        {
            return cached.available;
        }
        let available = editor::history_available(ctx, id, &tab.text);
        self.edit_history_cache = Some(EditHistoryCache { key, available });
        available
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
        self.edit_history_cache = None;
        tab.edited();
        let selection = editor::selection(ctx, id);
        self.jump = Some(editor::Jump::Range(byte_range(&tab.text, selection)));
        self.focus = true;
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
            Command::NextTab => self.cycle_tab(1),
            Command::PrevTab => self.cycle_tab(-1),
            Command::LineEnding => self.toggle_line_ending(),
            Command::Image => self.insert_image(ctx),
            Command::CleanupAssets => self.request_asset_cleanup(),
            Command::Cut => self.copy_selection(ctx, true),
            Command::Copy => self.copy_selection(ctx, false),
            Command::SelectAll => self.select_all(ctx),
            Command::JumpTop => self.jump(ctx, false),
            Command::JumpBottom => self.jump(ctx, true),
            // Everything else rewrites the buffer, and the mapping that says
            // how lives in one place: `Command::text_command`.
            command => {
                if let Some(text) = command.text_command() {
                    self.apply_command(ctx, text);
                }
            }
        }
    }
}

// ── Small parts ────────────────────────────────────────────────────────

/// Gutter markers for the six heading levels.
const HEADING_MARKERS: [&str; 6] = ["H1", "H2", "H3", "H4", "H5", "H6"];

/// Flips the window between fullscreen and normal.
fn toggle_fullscreen(ctx: &egui::Context) {
    let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fullscreen));
}

/// Root of the per-document version history, next to the preferences.
fn history_root() -> PathBuf {
    sodamd_config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("history")))
        .unwrap_or_else(|| PathBuf::from("history"))
}

/// Where unsaved buffers are kept between runs.
fn recovery_root() -> PathBuf {
    sodamd_config::config_path()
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

/// Returns the opening/closing delimiters when `ch` triggers selection auto-wrap.
fn wrap_pair(ch: &str) -> Option<(&'static str, &'static str)> {
    match ch {
        "`" => Some(("`", "`")),
        "*" => Some(("*", "*")),
        "~" => Some(("~", "~")),
        "$" => Some(("$", "$")),
        "\"" => Some(("\"", "\"")),
        "[" => Some(("[", "]")),
        "(" => Some(("(", ")")),
        _ => None,
    }
}

fn is_web_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() > 10
        && (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.chars().any(char::is_whitespace)
}

/// Wraps `selection` with `open` / `close` while keeping the inner text selected.
fn wrap_selection_text(
    text: &str,
    selection: Range<usize>,
    open: &str,
    close: &str,
) -> commands::Outcome {
    let chars = text.chars().count();
    let start = selection.start.min(selection.end).min(chars);
    let end = selection.start.max(selection.end).min(chars);
    let bytes = byte_range(text, start..end);
    let inner = &text[bytes.clone()];
    let replacement = format!("{open}{inner}{close}");
    let mut out = text.to_owned();
    out.replace_range(bytes, &replacement);
    let open_chars = open.chars().count();
    commands::Outcome {
        text: out,
        selection: (start + open_chars)..(end + open_chars),
    }
}

/// Turns pasting a web URL over a single-line non-URL selection into a Markdown link.
fn paste_url_as_link(
    text: &str,
    selection: Range<usize>,
    pasted: &str,
) -> Option<commands::Outcome> {
    if !is_web_url(pasted) {
        return None;
    }
    let chars = text.chars().count();
    let start = selection.start.min(selection.end).min(chars);
    let end = selection.start.max(selection.end).min(chars);
    if start >= end {
        return None;
    }
    let bytes = byte_range(text, start..end);
    let label = &text[bytes.clone()];
    if label.contains(['\n', '\r']) || is_web_url(label) {
        return None;
    }
    let url = pasted.trim();
    let replacement = format!("[{label}]({url})");
    let caret = start + replacement.chars().count();
    let mut out = text.to_owned();
    out.replace_range(bytes, &replacement);
    Some(commands::Outcome {
        text: out,
        selection: caret..caret,
    })
}

/// Uses the caret line when visible, otherwise the first line in the viewport.
fn active_outline_line(caret_line: usize, visible: Option<&Range<usize>>) -> usize {
    match visible {
        Some(vis) if !vis.contains(&caret_line) => vis.start,
        _ => caret_line,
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
        self.flush_evicted_tabs(ctx);
        self.images.poll(ctx);
        self.poll_background();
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
        // Unsaved buffers are written to this window's recovery snapshot so a
        // crash does not lose them without interfering with other windows.
        if self.backup_at.elapsed() > std::time::Duration::from_secs(5) {
            self.backup_at = std::time::Instant::now();
            let dir = recovery_root();
            if self.recovered.is_empty()
                && !self.recovery_unreadable
                && (self.tabs.iter().any(Tab::is_dirty) || dir.join(&self.recovery_name).exists())
            {
                let _ = tabs::backup_instance(&dir, &self.recovery_name, &self.tabs);
            }
        }
        self.sync_theme(ctx);
        self.close_request(ctx);
        if self.prompt.is_some() && self.prompted().is_none() {
            self.resolve_prompt(ctx);
        }
        self.check_external_change(ctx);
        self.autosave();
        self.schedule_dirty_repaints(ctx);
        self.handle_slash_keys(ctx);
        self.shortcuts(ctx);
        self.editor_text_hooks(ctx);
        self.paste_image(ctx);
        if self.focus && ctx.input(|input| input.focused) {
            if let Some(tab) = self.active_tab() {
                editor::focus(ctx, tab);
            }
            self.focus = false;
        }

        let tokens = self.tokens();
        if !cfg!(windows) || !self.chrome_applied {
            self.window_resize(ctx, &tokens);
        }
        self.dropped_files(ctx, &tokens);
        let (colors, control, layout) = (&tokens.colors, &tokens.control, &tokens.layout);

        egui::TopBottomPanel::top("menubar")
            .exact_height(layout.menubar_height)
            .frame(egui::Frame::none().fill(style::color(colors.surface)))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(control.border_width, style::color(colors.border)),
                );
                let controls = layout.window_button_width * 3.0;
                let mut menus = ui.new_child(
                    UiBuilder::new()
                        .id_salt("menu items")
                        .max_rect(Rect::from_min_max(
                            egui::pos2(rect.left() + control.space_md, rect.top()),
                            egui::pos2(rect.right() - controls, rect.bottom()),
                        ))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                // The bar's own buttons are quiet at rest, rounded on hover.
                let style = menus.style_mut();
                let item_rounding = Rounding::same(control.radius_small);
                style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                style.visuals.widgets.hovered.weak_bg_fill = style::color(colors.surface_alt);
                style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
                style.visuals.widgets.hovered.rounding = item_rounding;
                style.visuals.widgets.active.weak_bg_fill = style::color(colors.surface_alt);
                style.visuals.widgets.active.bg_stroke = Stroke::NONE;
                style.visuals.widgets.active.rounding = item_rounding;
                style.visuals.widgets.open = style.visuals.widgets.hovered;
                menus.spacing_mut().item_spacing.x = 2.0;
                menus.spacing_mut().button_padding = egui::vec2(10.0, control.space_xs);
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

                let ppp = ctx.pixels_per_point();
                let caption_left = menus.min_rect().right().min(rect.right() - controls);
                let caption_right = rect.right() - controls;
                let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                chrome::update_metrics(chrome::TitleBarMetrics {
                    menubar_height: (layout.menubar_height * ppp).round() as i32,
                    caption_left: (caption_left * ppp).round() as i32,
                    caption_right: (caption_right * ppp).round() as i32,
                    resize_border: (layout.resize_edge * ppp).round().max(6.0) as i32,
                    disable_caption: self.modal_open()
                        || self.palette.open
                        || self.editor_menu.is_some()
                        || ctx.memory(|m| m.any_popup_open()),
                    fullscreen,
                });

                // What the menus left free drags the window when native
                // `WM_NCHITTEST` caption handling is not active.
                if !cfg!(windows) || !self.chrome_applied {
                    let handle = Rect::from_min_max(
                        egui::pos2(caption_left, rect.top()),
                        egui::pos2(caption_right, rect.bottom()),
                    );
                    let drag =
                        ui.interact(handle, ui.id().with("window drag"), Sense::click_and_drag());
                    // A double click fills the window, the way the system title
                    // bar used to. egui counts clicks by time alone, so the
                    // pointer has to be over the handle to mean it.
                    if ctx.input(|i| {
                        i.pointer
                            .button_double_clicked(egui::PointerButton::Primary)
                    }) && handle
                        .contains(ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default())
                    {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                    }
                    if drag.drag_started() {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                }
            });

        if self.statusbar {
            egui::TopBottomPanel::bottom("footer")
                .exact_height(layout.statusbar_height)
                .frame(egui::Frame::none().fill(style::color(colors.canvas)))
                .show(ctx, |ui| {
                    let rect = ui.max_rect();
                    ui.painter().hline(
                        rect.x_range(),
                        rect.top() + 0.5,
                        Stroke::new(control.border_width, style::color(colors.divider)),
                    );
                    self.footer(ui, &tokens);
                });
        }

        if self.sidebar_visible {
            let panel = egui::SidePanel::left("sidebar")
                .default_width(layout.sidebar_width)
                .width_range(layout.sidebar_min_width..=layout.sidebar_max_width)
                .frame(egui::Frame::none().fill(style::color(colors.surface)))
                .show(ctx, |ui| {
                    let rect = ui.max_rect();
                    self.sidebar(ui, &tokens);
                    ui.painter().vline(
                        rect.right() - 0.5,
                        rect.y_range(),
                        Stroke::new(control.border_width, style::color(colors.border)),
                    );
                });
            self.sidebar_width = panel.response.rect.width();
        }

        egui::TopBottomPanel::top("tab row")
            .exact_height(layout.tab_height)
            .frame(egui::Frame::none().fill(style::color(colors.surface)))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(control.border_width, style::color(colors.border)),
                );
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

        self.selection_toolbar(ctx, &tokens);
        self.slash_menu(ctx, &tokens);
        self.editor_context_menu(ctx, &tokens);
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
        // Remove only this window's snapshot so other live windows keep theirs.
        if self.recovered.is_empty() && !self.recovery_unreadable {
            let dir = recovery_root();
            let _ = std::fs::remove_file(dir.join(&self.recovery_name));
            let _ = std::fs::remove_dir(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::Pos2;
    use sodamd_document::outline::Heading;

    use super::*;

    /// The one place that maps an application command to a text edit. The
    /// menus, the shortcuts and the command palette all read it, so a change
    /// here moves every entry point at once. This test locks the mapping.
    #[test]
    fn the_text_mapping_is_the_one_the_menus_use() {
        fn wrap(command: Command) -> (&'static str, &'static str) {
            match command.text_command() {
                Some(TextCommand::Wrap(prefix, suffix)) => (prefix, suffix),
                _ => panic!("{command:?} does not wrap the selection"),
            }
        }
        fn line_prefix(command: Command) -> &'static str {
            match command.text_command() {
                Some(TextCommand::LinePrefix(prefix)) => prefix,
                _ => panic!("{command:?} does not set a line prefix"),
            }
        }
        fn insert_block(command: Command) -> (&'static str, usize) {
            match command.text_command() {
                Some(TextCommand::InsertBlock(block, caret)) => (block, caret),
                _ => panic!("{command:?} does not insert a block"),
            }
        }

        assert_eq!(wrap(Command::Bold), ("**", "**"));
        assert_eq!(wrap(Command::Italic), ("*", "*"));
        assert_eq!(wrap(Command::Underline), ("<u>", "</u>"));
        assert_eq!(wrap(Command::Strikethrough), ("~~", "~~"));
        assert_eq!(wrap(Command::InlineCode), ("`", "`"));
        assert_eq!(wrap(Command::InlineMath), ("$", "$"));
        assert_eq!(wrap(Command::Superscript), ("<sup>", "</sup>"));
        assert_eq!(wrap(Command::Subscript), ("<sub>", "</sub>"));
        assert_eq!(wrap(Command::Comment), ("<!-- ", " -->"));
        assert_eq!(wrap(Command::CodeBlock), ("```\n", "\n```"));
        assert_eq!(line_prefix(Command::BulletList), "- ");
        assert_eq!(line_prefix(Command::OrderedList), "1. ");
        assert_eq!(line_prefix(Command::TaskList), "- [ ] ");
        assert_eq!(line_prefix(Command::BlockQuote), "> ");
        assert_eq!(insert_block(Command::MathBlock), ("$$\n\n$$", 3));
        assert_eq!(insert_block(Command::HorizontalRule), ("---", 3));
        assert_eq!(insert_block(Command::TableOfContents), ("[TOC]", 5));

        assert!(matches!(
            Command::Heading(2).text_command(),
            Some(TextCommand::Heading(Some(2)))
        ));
        assert!(matches!(
            Command::Paragraph.text_command(),
            Some(TextCommand::Heading(None))
        ));
        assert!(matches!(
            Command::HeadingUp.text_command(),
            Some(TextCommand::ShiftHeading(1))
        ));
        assert!(matches!(
            Command::HeadingDown.text_command(),
            Some(TextCommand::ShiftHeading(-1))
        ));
        assert!(matches!(
            Command::MoveLineUp.text_command(),
            Some(TextCommand::MoveLines(true))
        ));
        assert!(matches!(
            Command::MoveLineDown.text_command(),
            Some(TextCommand::MoveLines(false))
        ));
        assert!(matches!(
            Command::AlignLeft.text_command(),
            Some(TextCommand::AlignColumn(commands::ColumnAlign::Left))
        ));
        assert!(matches!(
            Command::AlignCenter.text_command(),
            Some(TextCommand::AlignColumn(commands::ColumnAlign::Center))
        ));
        assert!(matches!(
            Command::AlignRight.text_command(),
            Some(TextCommand::AlignColumn(commands::ColumnAlign::Right))
        ));

        // The mapped parameters are the ones the command functions expect.
        let outcome = commands::toggle_wrap("abc", 0..3, "**", "**");
        assert_eq!(outcome.text, "**abc**");
    }

    #[test]
    fn code_block_inserts_on_own_lines_when_empty_and_wraps_selection() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(40, "hello world");
        let mut images = editor::images::Images::default();
        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 5..5, true)
        });
        shell.apply_command(&ctx, Command::CodeBlock.text_command().unwrap());
        assert_eq!(shell.tabs[0].text, "hello\n\n```\n\n```\n\n world");
        let sel = editor::selection(&ctx, id);
        let caret_byte = byte_range(&shell.tabs[0].text, sel).start;
        assert_eq!(&shell.tabs[0].text[caret_byte..caret_byte + 1], "\n");

        let (mut shell_between, id_between) =
            shell_with_tab(42, "## 1. 线上服务地址\n\n- 项目目录");
        let caret_pos = "## 1. 线上服务地址\n".chars().count();
        editor_frame(&ctx, &mut shell_between, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id_between, caret_pos..caret_pos, true)
        });
        shell_between.apply_command(&ctx, Command::CodeBlock.text_command().unwrap());
        assert_eq!(
            shell_between.tabs[0].text,
            "## 1. 线上服务地址\n\n```\n\n```\n\n- 项目目录"
        );

        let (mut shell_empty, id_empty) = shell_with_tab(43, "");
        editor_frame(&ctx, &mut shell_empty, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id_empty, 0..0, true)
        });
        shell_empty.apply_command(&ctx, Command::CodeBlock.text_command().unwrap());
        assert_eq!(shell_empty.tabs[0].text, "```\n\n```");

        let (mut shell2, id2) = shell_with_tab(41, "let x = 1;");
        editor_frame(&ctx, &mut shell2, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id2, 0..10, true)
        });
        shell2.apply_command(&ctx, Command::CodeBlock.text_command().unwrap());
        assert_eq!(shell2.tabs[0].text, "```\nlet x = 1;\n```");
    }

    /// Every command is either mapped to a text edit or handled by
    /// `run_command` itself. None may be handled twice, and none may fall
    /// through both.
    #[test]
    fn every_command_is_handled_exactly_once() {
        const DIRECT: [Command; 34] = [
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
            Command::NextTab,
            Command::PrevTab,
            Command::LineEnding,
            Command::Image,
            Command::CleanupAssets,
            Command::Cut,
            Command::Copy,
            Command::SelectAll,
            Command::JumpTop,
            Command::JumpBottom,
        ];
        for command in Command::ALL {
            let mapped = command.text_command().is_some();
            let direct = DIRECT.contains(&command);
            assert_ne!(mapped, direct, "{command:?} is handled twice or not at all");
        }
    }

    /// Typing goes through the editor, not through a side channel: the
    /// characters land in the buffer, the document counts a new revision and
    /// the tab turns dirty.
    #[test]
    fn typed_characters_reach_the_buffer_and_mark_the_tab_dirty() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(21, "abc");
        let mut images = editor::images::Images::default();
        let before = shell.tabs[0].revision;

        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 3..3, true)
        });
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![egui::Event::Text("你好".into())],
            |_| {},
        );

        assert!(
            shell.tabs[0].text.contains("你好"),
            "the typed text is missing: {}",
            shell.tabs[0].text
        );
        assert!(
            shell.tabs[0].revision > before,
            "the document did not count a new revision"
        );
        assert!(shell.tabs[0].is_dirty(), "the tab is not dirty");
    }

    /// The candidate window's text is committed into the buffer. The IME
    /// guard in `filter_ime_input` swallows Enter and Tab while a
    /// composition is live, so the commit has to come from the IME event
    /// itself.
    #[test]
    fn a_committed_candidate_lands_in_the_buffer() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(22, "- item");
        let mut images = editor::images::Images::default();
        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 6..6, true)
        });
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("ni".into())),
                ime_event(egui::ImeEvent::Commit("你".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
            |_| {},
        );

        assert!(
            shell.tabs[0].text.contains("你"),
            "the committed candidate is missing: {}",
            shell.tabs[0].text
        );
        assert!(!shell.ime_composing, "the composition is still live");
    }

    /// A command rewrites the buffer, and the editor lays the new text out
    /// on the next frame: the revision is what invalidates the cached
    /// spans, so a stale layout would show the old text.
    #[test]
    fn a_command_rewrite_is_laid_out_again() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(24, "abc");
        let mut images = editor::images::Images::default();
        let before = shell.tabs[0].revision;

        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 0..3, true)
        });
        shell.apply_command(&ctx, TextCommand::Wrap("**", "**"));
        assert_eq!(shell.tabs[0].text, "**abc**");
        assert!(
            shell.tabs[0].revision > before,
            "the command did not count a new revision"
        );

        // The next frame lays the rewritten text out.
        editor_frame(&ctx, &mut shell, &mut images, vec![], |_| {});
        assert!(shell.tabs[0].text.contains("**abc**"));
    }

    /// The editor draws through a custom layouter, so it is worth asserting
    /// that the text still reaches the accessibility tree instead of assuming
    /// it does.
    #[test]
    fn the_editor_text_reaches_the_accessibility_tree() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        ctx.enable_accesskit();
        let (mut shell, _id) = shell_with_tab(23, "可访问的正文");
        let mut images = editor::images::Images::default();
        let tokens = sodamd_theme::Tokens::light();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let page = editor::Page {
                    jump: Some(editor::Jump::Range(0..0)),
                    ..editor::Page::default()
                };
                editor::show(ui, &mut shell.tabs[0], &tokens, 16.0, &page, &mut images);
            });
        });
        let Some(update) = output.platform_output.accesskit_update else {
            panic!("no accessibility tree was produced");
        };
        let dump = format!("{update:?}");
        assert!(
            dump.contains("MultilineTextInput"),
            "the editor is not in the accessibility tree: {dump}"
        );
        assert!(
            dump.contains("可访问的正文"),
            "the editor text is not in the accessibility tree: {dump}"
        );
    }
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
        assert_eq!(clamp_zoom_factor(f32::NAN), 1.0);
        assert_eq!(clamp_zoom_factor(f32::INFINITY), 1.0);
    }

    #[test]
    fn blank_shell_clamps_corrupt_preferences() {
        let defaults = sodamd_config::Preferences::default();
        let prefs = sodamd_config::Preferences {
            font_size: f32::NAN,
            line_height: 99.0,
            content_width: 10.0,
            zoom_factor: f32::NEG_INFINITY,
            window_size: Some((100.0, f32::NAN)),
            ..defaults.clone()
        };
        let shell = Shell::blank(prefs);
        assert_eq!(shell.font_size, 16.0);
        assert_eq!(shell.line_height, 2.4);
        assert_eq!(shell.content_width, 480.0);
        assert_eq!(shell.prefs.zoom_factor, 1.0);
        assert_eq!(shell.window_size, egui::vec2(1040.0, 807.0));
    }

    #[test]
    fn tree_edit_rejects_traversal_and_separators() {
        let root = std::env::temp_dir().join(format!("sodamd-tree-val-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        for bad in ["../evil.md", "a/b.md", "a\\b.md", ".", ".."] {
            shell.error = None;
            shell.apply_tree_edit(
                TreeEdit::NewFile {
                    dir: root.clone(),
                    name: String::new(),
                },
                bad,
            );
            assert!(shell.error.is_some(), "expected rejection for {bad:?}");
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_rename_remaps_descendant_tab_expanded_and_recent() {
        let root = std::env::temp_dir().join(format!("sodamd-tree-ren-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old_dir = root.join("old");
        let sub = old_dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let root = tabs::plain(&root);
        let old_dir = root.join("old");
        let sub = old_dir.join("sub");
        let doc = sub.join("note.md");
        std::fs::write(&doc, "hello").unwrap();

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.open_file(doc.clone());
        shell.expanded.insert(old_dir.clone());
        shell.expanded.insert(sub.clone());

        shell.apply_tree_edit(
            TreeEdit::Rename {
                path: old_dir.clone(),
                name: "old".into(),
            },
            "new",
        );
        let new_dir = root.join("new");
        let expected_doc = new_dir.join("sub").join("note.md");
        assert_eq!(shell.tabs[0].path.as_deref(), Some(expected_doc.as_path()));
        assert!(shell.expanded.contains(&new_dir));
        assert!(shell.expanded.contains(&new_dir.join("sub")));
        assert!(!shell.expanded.contains(&old_dir));
        assert_eq!(
            shell.prefs.recent_files.first().map(String::as_str),
            Some(expected_doc.to_string_lossy().as_ref())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn multiple_external_conflicts_queue_and_promote_in_order() {
        let root = std::env::temp_dir().join(format!("sodamd-conflict-q-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = tabs::plain(&root);
        let a = root.join("a.md");
        let b = root.join("b.md");
        std::fs::write(&a, "a1").unwrap();
        std::fs::write(&b, "b1").unwrap();

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.open_file(a.clone());
        shell.open_file(b.clone());
        shell.tabs[0].edited();
        shell.tabs[1].edited();

        shell.pending_conflicts.push_back(a.clone());
        shell.pending_conflicts.push_back(b.clone());
        shell.promote_next_conflict();
        assert_eq!(shell.conflict.as_deref(), Some(a.as_path()));

        shell.conflict = None;
        shell.promote_next_conflict();
        assert_eq!(shell.conflict.as_deref(), Some(b.as_path()));

        shell.conflict = None;
        shell.promote_next_conflict();
        assert_eq!(shell.conflict, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_search_runs_in_background_and_drops_stale_generation() {
        let root = std::env::temp_dir().join(format!("sodamd-bg-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let doc = root.join("note.md");
        std::fs::write(&doc, "hello needle\nsecond line\n").unwrap();

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.folder = Some(root.clone());
        shell.search.query = "needle".into();
        shell.run_search();
        assert!(shell.search.searching);

        // Inject a stale result from an earlier generation; poll must ignore it.
        let _ = shell.bg_tx.send(BackgroundResult::FolderSearch {
            generation: shell.search.generation.wrapping_sub(1),
            query: "stale".into(),
            hits: vec![(PathBuf::from("stale.md"), 0, "stale".into())],
        });

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while shell.search.searching && std::time::Instant::now() < deadline {
            shell.poll_background();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!shell.search.searching);
        assert_eq!(shell.search.searched.as_deref(), Some("needle"));
        assert_eq!(shell.search.hits.len(), 1);
        assert_eq!(shell.search.hits[0].2, "hello needle");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn asset_cleanup_runs_in_background_and_delivers_plan() {
        let root = std::env::temp_dir().join(format!("sodamd-bg-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let assets = root.join("note.assets");
        std::fs::create_dir_all(&assets).unwrap();
        let doc = root.join("note.md");
        std::fs::write(&doc, "no images here\n").unwrap();
        let orphan = assets.join("unused.png");
        std::fs::write(&orphan, b"png").unwrap();

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut tab = Tab::new(1);
        tab.path = Some(doc.clone());
        tab.text = "no images here\n".into();
        shell.tabs.push(tab);
        shell.active = Some(0);
        shell.folder = Some(root.clone());

        shell.request_asset_cleanup();
        assert!(shell.asset_scanning);
        assert_eq!(
            shell.export_status.as_deref(),
            Some(strings(shell.lang).scanning_assets)
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while shell.asset_scanning && std::time::Instant::now() < deadline {
            shell.poll_background();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!shell.asset_scanning);
        let plan = shell.asset_cleanup.expect("cleanup plan delivered");
        assert_eq!(plan.orphans.len(), 1);
        assert_eq!(plan.orphans[0], orphan);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pdf_export_and_print_background_results_update_shell_state() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let out_ok = PathBuf::from("report.pdf");
        let _ = shell.bg_tx.send(BackgroundResult::PdfExport {
            path: out_ok.clone(),
            result: Ok(()),
        });
        shell.poll_background();
        assert_eq!(shell.export_status.as_deref(), Some("PDF: report.pdf"));

        let out_err = PathBuf::from("broken.pdf");
        let _ = shell.bg_tx.send(BackgroundResult::PdfExport {
            path: out_err.clone(),
            result: Err("disk full".into()),
        });
        shell.poll_background();
        assert_eq!(shell.export_status, None);
        assert_eq!(shell.error, Some((out_err, "disk full".into())));

        let print_err = PathBuf::from("print.pdf");
        let _ = shell.bg_tx.send(BackgroundResult::PrintPdf {
            path: print_err.clone(),
            result: Err("render error".into()),
        });
        shell.poll_background();
        assert_eq!(shell.error, Some((print_err, "render error".into())));
    }

    #[test]
    fn headless_f23_dialogs_render_expected_states() {
        fn collect_text(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::epaint::Shape::Vec(shapes) => {
                    for s in shapes {
                        collect_text(s, out);
                    }
                }
                _ => {}
            }
        }
        fn run_two_frames(
            ctx: &egui::Context,
            input: &egui::RawInput,
            mut f: impl FnMut(&egui::Context),
        ) -> String {
            let _ = ctx.run(input.clone(), &mut f);
            let out = ctx.run(input.clone(), &mut f);
            let mut texts = Vec::new();
            for clipped in &out.shapes {
                collect_text(&clipped.shape, &mut texts);
            }
            texts.join("\n")
        }

        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1040.0, 807.0))),
            ..egui::RawInput::default()
        };

        // Settings dialog at 200% zoom renders with ScrollArea and Close button.
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        style::install(&ctx);
        let tokens = Tokens::light();
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.settings = true;
        let text = run_two_frames(&ctx, &input, |ctx| {
            ctx.set_zoom_factor(2.0);
            dialogs::show(&mut shell, ctx, &tokens, false);
        });
        assert!(text.contains(strings(Lang::En).language), "got: {text}");
        assert!(text.contains(strings(Lang::En).close), "got: {text}");

        // Shortcuts dialog keeps Export PDF as an action row with em-dash.
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        style::install(&ctx);
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.shortcuts_help = true;
        let text = run_two_frames(&ctx, &input, |ctx| {
            dialogs::show(&mut shell, ctx, &tokens, false);
        });
        assert!(
            text.contains(strings(Lang::En).item_export_pdf),
            "got: {text}"
        );
        assert!(text.contains('—'), "got: {text}");

        // Folder search: prompt -> searching -> no results.
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        style::install(&ctx);
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.search.open = true;
        shell.search.query = "needle".into();
        let prompt_text = run_two_frames(&ctx, &input, |ctx| {
            shell.folder_search(ctx, &tokens);
        });
        assert!(
            prompt_text.contains(strings(Lang::En).folder_search_prompt),
            "got: {prompt_text}"
        );
        assert!(!prompt_text.contains(strings(Lang::En).no_results));

        shell.search.searching = true;
        let searching_text = run_two_frames(&ctx, &input, |ctx| {
            shell.folder_search(ctx, &tokens);
        });
        assert!(
            searching_text.contains(strings(Lang::En).searching),
            "got: {searching_text}"
        );

        shell.search.searching = false;
        shell.search.searched = Some("needle".into());
        let empty_text = run_two_frames(&ctx, &input, |ctx| {
            shell.folder_search(ctx, &tokens);
        });
        assert!(
            empty_text.contains(strings(Lang::En).no_results),
            "got: {empty_text}"
        );
    }

    #[test]
    fn ctrl_tab_and_ctrl_shift_tab_cycle_tabs_wrapping() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        for id in 0..3 {
            shell.tabs.push(Tab::new(id));
        }
        shell.active = Some(0);
        let ctx = egui::Context::default();
        let tab_event = |shift| egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers {
                    ctrl: true,
                    command: true,
                    shift,
                    ..egui::Modifiers::NONE
                },
            }],
            ..egui::RawInput::default()
        };

        let _ = ctx.run(tab_event(false), |ctx| shell.shortcuts(ctx));
        assert_eq!(shell.active, Some(1));
        let _ = ctx.run(tab_event(false), |ctx| shell.shortcuts(ctx));
        assert_eq!(shell.active, Some(2));
        let _ = ctx.run(tab_event(false), |ctx| shell.shortcuts(ctx));
        assert_eq!(shell.active, Some(0));
        let _ = ctx.run(tab_event(true), |ctx| shell.shortcuts(ctx));
        assert_eq!(shell.active, Some(2));

        // Blocked while a modal dialog is open.
        shell.settings = true;
        let _ = ctx.run(tab_event(false), |ctx| shell.shortcuts(ctx));
        assert_eq!(shell.active, Some(2));
    }

    #[test]
    fn menu_arrow_keys_move_focus_and_expose_accesskit_labels() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        fonts::install(&ctx);
        style::install(&ctx);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical(|ui| {
                    let _ = ui.add(menus::menu_item("First Item", "Ctrl+1"));
                    ui.add_enabled(false, menus::menu_item("Disabled Item", ""));
                    let _ = ui.add(menus::menu_item("Second Item", "Ctrl+2"));
                });
            });
        });
        let dump = format!("{:?}", output.platform_output.accesskit_update.unwrap());
        assert!(dump.contains("First Item"), "missing First Item: {dump}");
        assert!(dump.contains("Second Item"), "missing Second Item: {dump}");

        // Use menu_frame to verify arrow-key cycling skips disabled items and Enter activates.
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        style::install(&ctx);
        let selected = std::cell::Cell::new(None);
        let alpha_clicked = std::cell::Cell::new(false);
        let beta_clicked = std::cell::Cell::new(false);
        let render = |ctx: &egui::Context| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let sel = menus::test_menu_frame(ui, |ui| {
                    if ui.add(menus::menu_item("Alpha", "")).clicked() {
                        alpha_clicked.set(true);
                    }
                    ui.add_enabled(false, menus::menu_item("Disabled", ""));
                    if ui.add(menus::menu_item("Beta", "")).clicked() {
                        beta_clicked.set(true);
                    }
                });
                selected.set(sel);
            });
        };
        let key_input = |key| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..egui::RawInput::default()
        };
        let _ = ctx.run(egui::RawInput::default(), render);
        assert_eq!(selected.get(), None);
        let _ = ctx.run(key_input(Key::ArrowDown), render);
        assert_eq!(selected.get(), Some(0));
        let _ = ctx.run(key_input(Key::ArrowDown), render);
        assert_eq!(selected.get(), Some(1));
        let _ = ctx.run(key_input(Key::ArrowDown), render);
        assert_eq!(selected.get(), Some(0));
        let _ = ctx.run(key_input(Key::ArrowUp), render);
        assert_eq!(selected.get(), Some(1));
        let _ = ctx.run(key_input(Key::Enter), render);
        assert!(!alpha_clicked.get());
        assert!(beta_clicked.get());
    }

    #[test]
    fn custom_widgets_expose_accesskit_labels() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        fonts::install(&ctx);
        style::install(&ctx);
        let tokens = Tokens::light();
        let entry = TreeEntry {
            path: PathBuf::from("notes.md"),
            depth: 0,
            dir: false,
            expanded: false,
        };
        let heading = Heading {
            level: 1,
            title: "Chapter One".into(),
            line: 0,
        };
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1040.0, 807.0))),
            ..egui::RawInput::default()
        };
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.settings = true;
        let mut run = |ctx: &egui::Context| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = document_tab(ui, "doc.md", "Close Tab", true, false, &tokens);
                let _ = segmented_compact(ui, &tokens, &["Files", "Outline"], 0);
                let _ = tree_row(ui, &entry, false, &tokens);
                let _ = outline_row(ui, &heading, &tokens, true);
                let _ = palette_row(ui, &tokens, "Quick Action", true);
            });
            dialogs::show(&mut shell, ctx, &tokens, false);
        };
        let _ = ctx.run(input.clone(), &mut run);
        let output = ctx.run(input, &mut run);
        let dump = format!("{:?}", output.platform_output.accesskit_update.unwrap());
        for expected in [
            "doc.md",
            "Close Tab: doc.md",
            "Files",
            "Outline",
            "notes.md",
            "Chapter One",
            "Quick Action",
            strings(Lang::En).autosave,
        ] {
            assert!(dump.contains(expected), "missing {expected:?} in {dump}");
        }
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
    fn close_saved_tabs_keeps_dirty_tabs_and_close_others_prompts() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut t0 = Tab::new(1);
        t0.text = "keep".into();
        let mut t1 = Tab::new(2);
        t1.text = "clean".into();
        let mut t2 = Tab::new(3);
        t2.text = "dirty".into();
        t2.edited();
        shell.tabs = vec![t0, t1, t2];
        shell.active = Some(0);

        shell.close_saved_tabs();
        let ids: Vec<u64> = shell.tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(ids, vec![3], "only dirty tab remains after close_saved");

        let mut clean_other = Tab::new(4);
        clean_other.text = "other clean".into();
        shell.tabs.push(clean_other);
        shell.active = Some(1);
        shell.close_other_tabs(4);
        let ids: Vec<u64> = shell.tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(ids, vec![3, 4], "dirty other tab is not dropped");
        assert!(matches!(
            shell.prompt,
            Some(Pending::CloseOthers { keep: 4, id: 3 })
        ));
    }

    #[test]
    fn close_others_prompts_every_dirty_tab() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut t0 = Tab::new(1);
        t0.text = "keep".into();
        let mut t1 = Tab::new(2);
        t1.text = "dirty one".into();
        t1.edited();
        let mut t2 = Tab::new(3);
        t2.text = "dirty two".into();
        t2.edited();
        shell.tabs = vec![t0, t1, t2];
        shell.active = Some(0);
        let ctx = egui::Context::default();

        shell.close_other_tabs(1);
        assert!(matches!(
            shell.prompt,
            Some(Pending::CloseOthers { keep: 1, id: 2 })
        ));
        shell.resolve_prompt(&ctx);
        assert!(matches!(
            shell.prompt,
            Some(Pending::CloseOthers { keep: 1, id: 3 })
        ));
        shell.resolve_prompt(&ctx);
        assert!(shell.prompt.is_none());
        assert_eq!(
            shell.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
            vec![1]
        );
    }

    #[test]
    fn editor_context_menu_opens_and_closes_on_escape() {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        style::install(&ctx);
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.new_file();
        shell.editor_menu = Some(egui::pos2(120.0, 120.0));
        let tokens = shell.tokens();

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            shell.editor_context_menu(ctx, &tokens);
        });
        assert!(shell.editor_menu.is_some());
        let rect = ctx
            .memory(|m| m.area_rect(egui::Id::new("editor context menu")))
            .expect("context menu area rect");
        assert!(
            (rect.width() - 220.0).abs() <= 16.0,
            "context menu width should stay fixed near 220px, got {}",
            rect.width()
        );

        let esc = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(esc, |ctx| {
            shell.editor_context_menu(ctx, &tokens);
        });
        assert!(shell.editor_menu.is_none());
    }

    #[test]
    fn slash_trigger_filters_and_applies_blocks() {
        let trig = menus::slash_trigger("/", 1..1).expect("bare slash triggers");
        assert_eq!(trig.query, "");
        assert_eq!(trig.slash_char, 0);

        assert!(menus::slash_trigger("hello /", 7..7).is_none());
        assert!(menus::slash_trigger("```\n/\n```", 5..5).is_none());
        assert!(menus::slash_trigger("---\ntitle: a\n/\n---\n", 14..14).is_none());
        assert!(menus::slash_trigger("/with space", 11..11).is_none());

        let zh = menus::slash_matches(Lang::Zh, "表格");
        assert_eq!(zh.len(), 1);
        assert_eq!(zh[0].action, menus::SlashAction::Table);

        let code = menus::slash_matches(Lang::En, "code");
        assert!(
            code.iter()
                .any(|i| i.action == menus::SlashAction::CodeBlock)
        );

        let trig_tbl = menus::slash_trigger("intro\n/ta", 9..9).expect("query trigger");
        let applied = menus::apply_slash_text("intro\n/ta", &trig_tbl, menus::SlashAction::Table)
            .expect("table outcome");
        assert!(applied.text.contains("| ") && !applied.text.contains("/ta"));

        let trig_h2 = menus::slash_trigger("/h2", 3..3).expect("h2 trigger");
        let h2 = menus::apply_slash_text("/h2", &trig_h2, menus::SlashAction::Heading(2))
            .expect("heading outcome");
        assert_eq!(h2.text, "## ");
        assert_eq!(h2.selection, 3..3);

        let trig_task = menus::slash_trigger("/todo", 5..5).expect("task trigger");
        let task = menus::apply_slash_text("/todo", &trig_task, menus::SlashAction::TaskList)
            .expect("task outcome");
        assert_eq!(task.text, "- [ ] ");
        assert_eq!(task.selection, 6..6);

        let trig_img = menus::slash_trigger("/img", 4..4).expect("img trigger");
        assert!(
            menus::apply_slash_text("/img", &trig_img, menus::SlashAction::Image).is_none(),
            "image action delegates to picker"
        );
    }

    #[test]
    fn wrap_selection_and_double_star_preserve_inner_selection() {
        let first = wrap_selection_text("hello world", 0..5, "*", "*");
        assert_eq!(first.text, "*hello* world");
        assert_eq!(first.selection, 1..6);
        let second = wrap_selection_text(&first.text, first.selection, "*", "*");
        assert_eq!(second.text, "**hello** world");
        assert_eq!(second.selection, 2..7);
    }

    #[test]
    fn paste_url_as_link_handles_valid_and_rejected_cases() {
        let linked = paste_url_as_link("click docs now", 6..10, "https://example.com/guide")
            .expect("should link");
        assert_eq!(linked.text, "click [docs](https://example.com/guide) now");
        assert_eq!(linked.selection.start, linked.selection.end);
        assert!(paste_url_as_link("docs", 0..4, "plain text").is_none());
        assert!(paste_url_as_link("a\nb", 0..3, "https://example.com").is_none());
        assert!(
            paste_url_as_link("https://a.example", 0..17, "https://b.example").is_none(),
            "do not wrap a URL with another URL"
        );
    }

    #[test]
    fn active_outline_line_tracks_scroll_when_caret_leaves_viewport() {
        assert_eq!(active_outline_line(5, Some(&(2..12))), 5);
        assert_eq!(active_outline_line(2, Some(&(10..30))), 10);
        assert_eq!(active_outline_line(40, Some(&(10..30))), 10);
        assert_eq!(active_outline_line(7, None), 7);
    }

    #[test]
    fn move_tab_reorders_tabs_and_preserves_active_tab() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.tabs = vec![Tab::new(1), Tab::new(2), Tab::new(3)];
        shell.active = Some(1);

        shell.move_tab(0, 2);
        let ids: Vec<u64> = shell.tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(ids, vec![2, 3, 1]);
        assert_eq!(shell.active, Some(0), "active tab id 2 moved from 1 to 0");

        shell.move_tab(0, 2);
        let ids: Vec<u64> = shell.tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(ids, vec![3, 1, 2]);
        assert_eq!(shell.active, Some(2), "active tab id 2 moved from 0 to 2");
    }

    #[test]
    fn wheel_zoom_steps_are_discrete_and_do_not_repeat() {
        let ctrl = egui::Modifiers::CTRL;
        let wheel = |unit, y, modifiers| egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, y),
            modifiers,
        };
        let mut accum = 0.0;
        assert_eq!(
            wheel_zoom_steps(
                &[wheel(egui::MouseWheelUnit::Line, 1.0, ctrl)],
                ctrl,
                &mut accum
            ),
            1
        );
        // Empty follow-up frame must not emit smoothed steps.
        assert_eq!(wheel_zoom_steps(&[], ctrl, &mut accum), 0);
        assert_eq!(
            wheel_zoom_steps(
                &[wheel(egui::MouseWheelUnit::Line, -1.0, ctrl)],
                ctrl,
                &mut accum
            ),
            -1
        );
        assert_eq!(
            wheel_zoom_steps(
                &[wheel(
                    egui::MouseWheelUnit::Line,
                    1.0,
                    egui::Modifiers::NONE
                )],
                egui::Modifiers::NONE,
                &mut accum,
            ),
            0
        );
        // Smooth point deltas accumulate until reaching one step threshold.
        assert_eq!(
            wheel_zoom_steps(
                &[wheel(egui::MouseWheelUnit::Point, 25.0, ctrl)],
                ctrl,
                &mut accum
            ),
            0
        );
        assert_eq!(
            wheel_zoom_steps(
                &[wheel(egui::MouseWheelUnit::Point, 20.0, ctrl)],
                ctrl,
                &mut accum
            ),
            1
        );
        // Releasing Ctrl clears any leftover fractional delta.
        assert_eq!(
            wheel_zoom_steps(
                &[wheel(egui::MouseWheelUnit::Point, 20.0, ctrl)],
                ctrl,
                &mut accum
            ),
            0
        );
        assert_eq!(wheel_zoom_steps(&[], egui::Modifiers::NONE, &mut accum), 0);
        assert_eq!(accum, 0.0);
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
            "sodamd-image-insert-{}-{unique}",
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
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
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
        let tokens = sodamd_theme::Tokens::light();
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
        let tokens = sodamd_theme::Tokens::light();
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
        let tokens = sodamd_theme::Tokens::light();
        let (mut shell, _) = shell_with_tab(15, "hello");
        shell.tree_edit = Some(TreeEdit::Rename {
            path: std::env::temp_dir().join("sodamd-ime-rename-test.md"),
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
        let tokens = sodamd_theme::Tokens::light();
        let (mut shell, _) = shell_with_tab(16, "hello");
        shell.tree_edit = Some(TreeEdit::Rename {
            path: std::env::temp_dir().join("sodamd-ime-rename-test.md"),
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
        let tokens = sodamd_theme::Tokens::light();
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

    /// One frame with slash key handling + shortcuts + editor + slash popup.
    fn slash_editor_frame(
        ctx: &egui::Context,
        shell: &mut Shell,
        images: &mut editor::images::Images,
        events: Vec<egui::Event>,
        prepare: impl Fn(&egui::Context),
    ) {
        let tokens = sodamd_theme::Tokens::light();
        let mut input = raw_input(events);
        shell.filter_ime_input(&mut input.events, input.focused);
        let _ = ctx.run(input, |ctx| {
            prepare(ctx);
            shell.handle_slash_keys(ctx);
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
            shell.slash_menu(ctx, &tokens);
        });
    }

    #[test]
    fn ime_ms_pinyin_candidate_arrow_and_enter_commit() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(30, "- ");
        let mut images = editor::images::Images::default();
        editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 2..2, false)
        });
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("nihao".into())),
            ],
            |_| {},
        );
        assert!(shell.ime_composing);
        // Selecting candidates with arrows stays inside IME.
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                key_press(egui::Key::ArrowDown),
                key_press(egui::Key::ArrowUp),
            ],
            |_| {},
        );
        assert!(shell.ime_composing);
        // Enter commits the chosen Chinese word without continuing the list.
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                key_press(egui::Key::Enter),
                ime_event(egui::ImeEvent::Commit("你好".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
            |_| {},
        );
        assert!(!shell.ime_composing);
        assert_eq!(shell.tabs[0].text, "- 你好");
        // Plain Enter afterwards resumes normal list continuation.
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![key_press(egui::Key::Enter)],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, "- 你好\n- ");
    }

    #[test]
    fn ime_ms_pinyin_esc_empty_preedit_without_disabled_clears_state() {
        let ctx = ime_test_ctx();
        let (mut shell, _) = shell_with_tab(31, "hello");
        shell.open_palette();
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(&ctx, &mut shell, vec![]);
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("pinyin".into())),
            ],
        );
        assert!(shell.ime_composing);
        // Microsoft Pinyin may emit Preedit("") without a trailing Disabled.
        palette_frame(
            &ctx,
            &mut shell,
            vec![
                key_press(egui::Key::Escape),
                ime_event(egui::ImeEvent::Preedit(String::new())),
            ],
        );
        assert!(shell.palette.open, "first Escape only cancels preedit");
        assert!(
            !shell.ime_composing,
            "empty preedit must clear composing state so future keys are not stuck"
        );
        palette_frame(&ctx, &mut shell, vec![key_press(egui::Key::Escape)]);
        assert!(!shell.palette.open, "next plain Escape closes the palette");
    }

    #[test]
    fn ime_continuous_sentence_commit_then_preedit_stays_composing() {
        let (mut shell, _) = shell_with_tab(32, "");
        let mut events = vec![
            ime_event(egui::ImeEvent::Enabled),
            ime_event(egui::ImeEvent::Commit("你".into())),
            ime_event(egui::ImeEvent::Preedit("hao".into())),
            key_press(egui::Key::Enter),
        ];
        shell.filter_ime_input(&mut events, true);
        assert!(shell.ime_composing);
        assert!(
            !events.iter().any(|e| matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                }
            )),
            "Enter must remain filtered while the next preedit is live"
        );
    }

    #[test]
    fn ime_ms_pinyin_does_not_conflict_with_slash_menu() {
        let ctx = ime_test_ctx();
        let (mut shell, id) = shell_with_tab(33, "/");
        shell.lang = Lang::Zh;
        let mut images = editor::images::Images::default();
        slash_editor_frame(&ctx, &mut shell, &mut images, vec![], |ctx| {
            editor::select_chars(ctx, id, 1..1, false)
        });
        slash_editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("biaoge".into())),
            ],
            |_| {},
        );
        assert!(shell.ime_composing);
        // Escape with empty preedit cancels IME only, without dismissing the slash menu.
        slash_editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                key_press(egui::Key::Escape),
                ime_event(egui::ImeEvent::Preedit(String::new())),
            ],
            |_| {},
        );
        assert!(!shell.ime_composing);
        assert!(shell.slash.dismissed.is_none());
        // Type pinyin again, press Enter to commit Chinese keyword; it must NOT insert yet.
        slash_editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                ime_event(egui::ImeEvent::Enabled),
                ime_event(egui::ImeEvent::Preedit("biaoge".into())),
            ],
            |_| {},
        );
        slash_editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![
                key_press(egui::Key::ArrowDown),
                key_press(egui::Key::Enter),
                ime_event(egui::ImeEvent::Commit("表格".into())),
                ime_event(egui::ImeEvent::Disabled),
            ],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, "/表格");
        // Now plain Enter inserts the Markdown table matched by "/表格".
        slash_editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![key_press(egui::Key::Enter)],
            |_| {},
        );
        assert!(
            shell.tabs[0].text.contains("| ") && !shell.tabs[0].text.contains("/表格"),
            "expected inserted table, got {:?}",
            shell.tabs[0].text
        );
    }

    #[test]
    fn selection_toolbar_is_suppressed_during_ime_composition() {
        let ctx = ime_test_ctx();
        let (mut shell, _) = shell_with_tab(34, "selected text");
        let tokens = sodamd_theme::Tokens::light();
        shell.tabs[0].selection_rect = Some(egui::Rect::from_min_size(
            egui::pos2(120.0, 160.0),
            egui::vec2(80.0, 20.0),
        ));
        shell.ime_composing = true;
        let _ = ctx.run(raw_input(vec![]), |ctx| {
            shell.selection_toolbar(ctx, &tokens);
        });
        assert!(
            ctx.memory(|m| m.area_rect(egui::Id::new("selection format toolbar")))
                .is_none(),
            "floating toolbar must stay hidden while IME is composing"
        );

        shell.ime_composing = false;
        let _ = ctx.run(raw_input(vec![]), |ctx| {
            shell.selection_toolbar(ctx, &tokens);
        });
        assert!(
            ctx.memory(|m| m.area_rect(egui::Id::new("selection format toolbar")))
                .is_some(),
            "floating toolbar appears once IME composition ends"
        );
    }

    #[test]
    fn pending_close_survives_earlier_tab_removal_without_panic() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let first = Tab::new(1);
        let mut second = Tab::new(2);
        second.text = "dirty".to_owned();
        second.edited();
        shell.tabs = vec![first, second];
        shell.active = Some(0);
        shell.next_id = 3;

        let ctx = egui::Context::default();
        shell.close_tab(1);
        // Closing tab 0 while the prompt for tab 1 is open shifts tab 1 down.
        shell.remove_tab(0);
        assert_eq!(shell.prompted(), Some(0));
        shell.resolve_prompt(&ctx);
        assert!(shell.tabs.is_empty());

        // Removing the prompted tab itself turns resolve_prompt into a no-op.
        let mut tab = Tab::new(3);
        tab.text = "dirty again".to_owned();
        tab.edited();
        shell.tabs.push(tab);
        shell.active = Some(0);
        shell.close_tab(0);
        shell.remove_tab(0);
        assert_eq!(shell.prompted(), None);
        shell.resolve_prompt(&ctx);
        assert!(shell.tabs.is_empty());
    }

    #[test]
    fn shortcuts_are_blocked_while_modal_is_open() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let first = Tab::new(1);
        let mut second = Tab::new(2);
        second.text = "dirty".to_owned();
        second.edited();
        shell.tabs = vec![first, second];
        shell.active = Some(0);
        shell.next_id = 3;
        shell.close_tab(1);
        assert!(shell.modal_open());

        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            shell.shortcuts(ctx);
        });
        assert_eq!(shell.tabs.len(), 2);
    }

    #[test]
    fn pending_delete_transitions_to_delete_confirmation() {
        let dir = std::env::temp_dir().join(format!(
            "sodamd-pending-delete-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("note.md");
        std::fs::write(&path, "original").expect("seed file");

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.open_file(path.clone());
        shell.tabs[0].text = "updated".to_owned();
        shell.tabs[0].edited();
        shell.prompt = Some(Pending::Delete(path.clone()));

        let ctx = egui::Context::default();
        shell.save_prompted(&ctx, 0);

        let exists = path.exists();
        let disk = std::fs::read_to_string(&path).ok();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(exists, "saving a dirty file must not delete it immediately");
        assert_eq!(disk.as_deref(), Some("updated"));
        assert!(shell.prompt.is_none());
        assert_eq!(shell.tree_delete, Some(path));
    }

    #[test]
    fn pending_delete_prompts_for_every_dirty_tab_under_the_folder() {
        let dir = std::env::temp_dir().join(format!(
            "sodamd-pending-delete-many-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let first = dir.join("one.md");
        let second = dir.join("two.md");
        std::fs::write(&first, "one").expect("seed file");
        std::fs::write(&second, "two").expect("seed file");
        let folder = tabs::plain(&dir);

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.open_file(first.clone());
        shell.open_file(second.clone());
        for tab in &mut shell.tabs {
            tab.text.push_str(" edited");
            tab.edited();
        }
        shell.prompt = Some(Pending::Delete(folder.clone()));
        let ctx = egui::Context::default();

        // "Don't save" on the first tab keeps the prompt for the second and
        // leaves the first tab dirty until the delete actually happens.
        let first_id = shell.tabs[0].id;
        shell.discarded_prompt_tabs.insert(first_id);
        shell.resolve_prompt(&ctx);
        assert!(shell.prompt == Some(Pending::Delete(folder.clone())));
        assert!(shell.tree_delete.is_none());
        assert!(
            shell.tabs[0].is_dirty(),
            "cancelling later keeps edits dirty"
        );

        let second_id = shell.tabs[1].id;
        shell.discarded_prompt_tabs.insert(second_id);
        shell.resolve_prompt(&ctx);
        assert!(shell.prompt.is_none());
        assert!(shell.tree_delete == Some(folder));
        assert!(shell.tabs.iter().all(Tab::is_dirty));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn conflict_dialog_requires_an_explicit_choice() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut tab = Tab::new(1);
        tab.path = Some(PathBuf::from("draft.md"));
        tab.text = "mine".into();
        tab.edited();
        shell.tabs.push(tab);
        shell.active = Some(0);
        shell.conflict = Some(PathBuf::from("draft.md"));
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        style::install(&ctx);
        let tokens = shell.tokens();
        dialogs_frame(&ctx, &mut shell, &tokens, vec![key_press(Key::Escape)]);
        assert_eq!(
            shell.conflict,
            Some(PathBuf::from("draft.md")),
            "Escape must not silently keep the local edits"
        );
    }

    #[test]
    fn switching_tabs_drops_a_pending_jump_and_language_refreshes_title() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.tabs = vec![Tab::new(1), Tab::new(2)];
        shell.active = Some(0);
        shell.jump = Some(editor::Jump::Range(0..1));
        shell.activate(1);
        assert!(shell.jump.is_none(), "a jump belongs to its tab");

        let id = shell.tabs[0].id;
        shell.titled = Some(id);
        shell.set_lang(crate::i18n::Lang::Zh);
        assert!(shell.titled.is_none(), "localized title refreshes");
    }

    #[test]
    fn outline_keeps_a_pending_jump() {
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut tab = Tab::new(1);
        tab.text = "# Alpha\n\ntext\n".to_owned();
        tab.edited();
        shell.tabs.push(tab);
        shell.active = Some(0);
        shell.sidebar_tab = SidebarTab::Outline;
        shell.jump = Some(editor::Jump::Line(0));

        let tokens = shell.tokens();
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                shell.outline(ui, &tokens);
            });
        });
        assert!(shell.jump.is_some(), "the pending jump must survive");
    }

    #[test]
    fn save_as_switches_an_unencodable_legacy_document_to_utf8() {
        let dir =
            std::env::temp_dir().join(format!("sodamd-encoding-save-as-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let gbk_path = dir.join("legacy.md");
        let bytes = sodamd_fs::encode_text("中文", encoding_rs::GBK, false);
        std::fs::write(&gbk_path, &bytes).expect("seed gbk");
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.open_file(gbk_path);
        assert_eq!(shell.tabs[0].encoding_name(), "GBK");
        shell.tabs[0].text.push('😀');
        shell.tabs[0].edited();

        // Saving in place refuses and keeps the legacy file untouched.
        shell.save_to(0, shell.tabs[0].path.clone().unwrap());
        assert!(shell.error.is_some());
        assert!(shell.tabs[0].is_dirty());

        // Save As converts the new copy to UTF-8 and succeeds.
        shell.error = None;
        let utf8_path = dir.join("utf8.md");
        shell.save_as_to(0, utf8_path.clone());
        assert!(shell.error.is_none());
        assert!(!shell.tabs[0].is_dirty());
        assert_eq!(shell.tabs[0].encoding_name(), "UTF-8");
        let saved = sodamd_fs::read_text_file(&utf8_path).expect("saved utf8");
        assert_eq!(saved.text, "中文😀");
        assert_eq!(saved.encoding, encoding_rs::UTF_8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_as_refuses_a_path_another_tab_already_has_open() {
        let dir =
            std::env::temp_dir().join(format!("sodamd-save-duplicate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let first = dir.join("first.md");
        std::fs::write(&first, "original").expect("seed");
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.open_file(first.clone());
        shell.new_file();
        if let Some(tab) = shell.tabs.get_mut(1) {
            tab.text = "second".into();
            tab.edited();
        }
        shell.save_to(1, first.clone());
        assert!(shell.error.is_some(), "saving onto an open path is refused");
        assert_eq!(shell.tabs[1].text, "second");
        assert!(shell.tabs[1].is_dirty());
        assert!(
            shell
                .tabs
                .get(1)
                .and_then(|tab| tab.path.as_ref())
                .is_none()
        );
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "original");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_the_active_file_refreshes_the_window_title() {
        let dir = std::env::temp_dir().join(format!("sodamd-rename-title-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        // The tree spells paths the way `tabs::plain` does; Windows can hand
        // out a short (8.3) temp path that canonicalization expands.
        let dir = tabs::plain(&dir);
        let old = dir.join("old.md");
        std::fs::write(&old, "text").expect("seed file");
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        shell.open_file(old.clone());
        shell.titled = Some(shell.tabs[0].id);
        shell.apply_tree_edit(
            TreeEdit::Rename {
                path: old.clone(),
                name: "old.md".to_owned(),
            },
            "new.md",
        );
        assert!(shell.titled.is_none());
        assert_eq!(shell.tabs[0].name("untitled"), "new.md");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn autosave_reports_a_failing_save_once_until_the_text_changes() {
        let dir = std::env::temp_dir().join(format!("sodamd-autosave-fail-{}", std::process::id()));
        let prefs = sodamd_config::Preferences {
            autosave: true,
            ..sodamd_config::Preferences::default()
        };
        let mut shell = Shell::blank(prefs);
        let mut tab = Tab::new(1);
        // The folder does not exist, so every save fails.
        tab.path = Some(dir.join("missing").join("note.md"));
        tab.text = "draft".to_owned();
        tab.edited();
        shell.tabs.push(tab);
        shell.active = Some(0);
        let due = || std::time::Instant::now() - std::time::Duration::from_secs(3);

        shell.autosave_at = due();
        shell.autosave();
        assert!(shell.error.is_some(), "the first failure is reported");

        shell.error = None;
        shell.autosave_at = due();
        shell.autosave();
        assert!(shell.error.is_none(), "the same text is not retried");
        assert!(shell.tabs[0].is_dirty());

        shell.tabs[0].edited();
        shell.autosave_at = due();
        shell.autosave();
        assert!(shell.error.is_some(), "an edit retries the save");
    }

    #[test]
    fn restore_keeps_unopenable_recovered_text_as_a_new_document() {
        let dir =
            std::env::temp_dir().join(format!("sodamd-restore-binary-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let binary = dir.join("binary.md");
        std::fs::write(&binary, b"a\0b").expect("seed binary");

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut open = Tab::new(1);
        open.text = "keep me".to_owned();
        shell.tabs.push(open);
        shell.active = Some(0);
        shell.next_id = 2;

        let ctx = egui::Context::default();
        shell.restore(
            tabs::Recovered {
                id: 7,
                path: Some(binary.clone()),
                name: "binary.md".to_owned(),
                text: "recovered text".to_owned(),
            },
            &ctx,
        );
        assert!(shell.error.is_some(), "the failed open is reported");
        assert_eq!(shell.tabs[0].text, "keep me");
        assert_eq!(shell.tabs.len(), 2);
        let tab = &shell.tabs[1];
        assert_eq!(tab.text, "recovered text");
        assert!(tab.path.is_none());
        assert!(tab.is_dirty());
        assert_eq!(shell.active, Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_puts_the_recovered_text_into_its_file() {
        let dir = std::env::temp_dir().join(format!("sodamd-restore-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("note.md");
        std::fs::write(&path, "on disk").expect("seed file");
        let plain = tabs::plain(&path);

        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let ctx = egui::Context::default();
        // The session may already have the file open with a caret and state.
        shell.open_file(path.clone());
        let id = editor::edit_id(shell.tabs[0].id);
        editor::select_chars(&ctx, id, 2..2, true);
        assert_eq!(editor::selection(&ctx, id), 2..2);
        shell.restore(
            tabs::Recovered {
                id: 7,
                path: Some(path.clone()),
                name: "note.md".to_owned(),
                text: "recovered".to_owned(),
            },
            &ctx,
        );
        assert_eq!(shell.tabs.len(), 1);
        assert_eq!(shell.tabs[0].text, "recovered");
        assert_eq!(shell.tabs[0].path.as_deref(), Some(plain.as_path()));
        assert!(shell.tabs[0].is_dirty());
        assert!(shell.error.is_none());
        assert_eq!(editor::selection(&ctx, id), 0..0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn segmented_external_rewrite_is_undoable_from_the_keyboard() {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        let original = "| a | b |\n| --- | --- |\n| c | d |\n";
        let (mut shell, id) = shell_with_tab(141, original);
        let mut images = editor::images::Images::default();
        editor_frame(&ctx, &mut shell, &mut images, vec![], |_| {});
        let c_char = original.chars().position(|ch| ch == 'c').unwrap();
        editor::select_chars(&ctx, id, c_char..c_char + 1, true);
        editor_frame(&ctx, &mut shell, &mut images, vec![], |_| {});
        assert_eq!(editor::selection(&ctx, id), c_char..c_char + 1);

        shell.apply_command(&ctx, TextCommand::Wrap("**", "**"));
        assert!(
            shell.tabs[0].text.contains("**c**"),
            "{}",
            shell.tabs[0].text
        );
        let changed = shell.tabs[0].text.clone();
        assert!(changed != original);
        // The rewritten cell gets focus on the next drawn frame.
        editor_frame(&ctx, &mut shell, &mut images, vec![], |_| {});

        let ctrl = |key: egui::Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![ctrl(egui::Key::Z)],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, original);
        editor_frame(
            &ctx,
            &mut shell,
            &mut images,
            vec![ctrl(egui::Key::Y)],
            |_| {},
        );
        assert_eq!(shell.tabs[0].text, changed);
    }

    #[test]
    fn remove_tab_schedules_and_flushes_editor_state_cleanup() {
        let ctx = egui::Context::default();
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let tab = Tab::new(77);
        let id = editor::edit_id(tab.id);
        shell.tabs.push(tab);
        shell.active = Some(0);
        egui::widgets::text_edit::TextEditState::default().store(&ctx, id);

        shell.remove_tab(0);
        assert_eq!(shell.evicted_tabs, vec![77]);
        shell.flush_evicted_tabs(&ctx);
        assert!(shell.evicted_tabs.is_empty());
        assert!(egui::widgets::text_edit::TextEditState::load(&ctx, id).is_none());
    }

    #[test]
    fn edit_history_cache_invalidates_on_revision_change() {
        let ctx = egui::Context::default();
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut tab = Tab::new(90);
        tab.text = "hello".to_owned();
        let id = editor::edit_id(tab.id);
        let mut state = egui::widgets::text_edit::TextEditState::default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(
            egui::text_selection::CCursorRange::one(egui::text::CCursor::new(0)),
            "old".to_owned(),
        ));
        state.set_undoer(undoer);
        state.store(&ctx, id);
        shell.tabs.push(tab);
        shell.active = Some(0);

        assert_eq!(shell.edit_history_available(&ctx), (true, false));
        // Replace undoer without bumping revision: cache serves the old value.
        egui::widgets::text_edit::TextEditState::default().store(&ctx, id);
        assert_eq!(shell.edit_history_available(&ctx), (true, false));
        // Bumping revision invalidates the cache and reads the new undoer.
        shell.tabs[0].edited();
        assert_eq!(shell.edit_history_available(&ctx), (false, false));
    }

    #[test]
    fn command_palette_jump_top_and_bottom_go_to_expected_ends() {
        let ctx = egui::Context::default();
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut tab = Tab::new(91);
        tab.text = "alpha\nbeta\ngamma".to_owned();
        let len = tab.text.chars().count();
        let id = editor::edit_id(tab.id);
        shell.tabs.push(tab);
        shell.active = Some(0);

        shell.run_command(Command::JumpBottom, &ctx);
        assert_eq!(editor::selection(&ctx, id), len..len);
        shell.run_command(Command::JumpTop, &ctx);
        assert_eq!(editor::selection(&ctx, id), 0..0);
    }

    #[test]
    fn find_cache_invalidates_on_revision_and_query_change() {
        let mut find = Find {
            open: true,
            query: "foo".to_owned(),
            ..Default::default()
        };
        let mut tab = Tab::new(92);
        tab.text = "foo bar foo".to_owned();
        tab.edited();
        assert_eq!(find.matches_for(&tab).len(), 2);

        tab.text = "foo bar foo foo".to_owned();
        tab.edited();
        assert_eq!(find.matches_for(&tab).len(), 3);

        find.query = "bar".to_owned();
        assert_eq!(find.matches_for(&tab).len(), 1);
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn bench_edit_menu_history_check() {
        let ctx = egui::Context::default();
        let mut shell = Shell::blank(sodamd_config::Preferences::default());
        let mut tab = Tab::new(88);
        tab.text = "a".repeat(500_000);
        let id = editor::edit_id(tab.id);
        let mut state = egui::widgets::text_edit::TextEditState::default();
        let mut undoer = state.undoer();
        for i in 0..50 {
            let mut snapshot = "a".repeat(500_000 - 4);
            snapshot.push_str(&format!("{i:04}"));
            undoer.add_undo(&(
                egui::text_selection::CCursorRange::one(egui::text::CCursor::new(0)),
                snapshot,
            ));
        }
        state.set_undoer(undoer);
        state.store(&ctx, id);
        shell.tabs.push(tab);
        shell.active = Some(0);

        let _ = std::hint::black_box(shell.edit_history_available(&ctx));
        let mut samples_us = Vec::with_capacity(5);
        for _ in 0..5 {
            let start = std::time::Instant::now();
            for _ in 0..60 {
                let _ = std::hint::black_box(shell.edit_history_available(&ctx));
            }
            samples_us.push(start.elapsed().as_micros());
        }
        samples_us.sort_unstable();
        println!(
            "edit_menu_history_60_frames (bytes=500000, undo_steps=50): median={} us [min={}, max={}]",
            samples_us[2], samples_us[0], samples_us[4]
        );
    }
}
