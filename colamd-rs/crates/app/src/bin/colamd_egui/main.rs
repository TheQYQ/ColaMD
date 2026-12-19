//! ColaMD's egui shell.
//!
//! It is built module by module next to the iced binary in `src/main.rs`,
//! which remains the default `colamd` until this one reaches feature parity.
//!
//! The layout follows Typora: a menu bar; one row with the sidebar's tabs on
//! the left and the open documents on the right; the sidebar and the centered
//! page column; and a thin footer.

mod commands;
mod editor;
mod fonts;
// The string table is shared with the iced binary; this shell grows into it
// module by module, so most entries are unread here until then.
#[path = "../../i18n.rs"]
#[allow(dead_code)]
mod i18n;
mod style;
mod tabs;

use std::{
    cmp::Ordering,
    collections::BTreeSet,
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use colamd_document::{
    history::{HistoryEntry, VersionHistory},
    outline::Heading,
};
use colamd_theme::Tokens;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::widgets::text_edit::TextEditState;
use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Key, Layout, Modifiers, Painter, Pos2, Rect,
    Response, RichText, Rounding, ScrollArea, Sense, Stroke, TextFormat, TextStyle, Theme, Ui,
    UiBuilder, ViewportCommand,
};
use i18n::{Lang, strings};
use tabs::{Tab, TreeEntry};

/// The close glyph of a tab.
const CLOSE: &str = "\u{00D7}";

/// Hits the folder-wide search stops at.
const SEARCH_HITS: usize = 200;

/// Spaces one indent step adds; two matches a Markdown list's `- ` marker.
const INDENT: usize = 2;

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
}

fn main() -> eframe::Result<()> {
    let prefs = colamd_config::load();
    let (width, height) = prefs.window_size.unwrap_or((1040.0, 807.0));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([width, height])
            .with_min_inner_size([640.0, 400.0])
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "ColaMD",
        options,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            style::install(&cc.egui_ctx);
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
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Close(usize),
    Quit,
}

/// A button of the unsaved-changes prompt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decision {
    Save,
    Discard,
    Cancel,
}

/// One entry of the command palette; the menus offer the same actions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    New,
    Open,
    OpenFolder,
    Save,
    SaveAs,
    ExportHtml,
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
}

impl Command {
    /// Every command, in palette order.
    const ALL: [Command; 28] = [
        Command::New,
        Command::Open,
        Command::OpenFolder,
        Command::Save,
        Command::SaveAs,
        Command::ExportHtml,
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
    ];

    /// What the palette lists it as.
    fn label(self, lang: Lang) -> &'static str {
        let s = strings(lang);
        match self {
            Command::New => s.item_new_file,
            Command::Open => s.item_open,
            Command::OpenFolder => s.item_open_folder,
            Command::Save => s.item_save,
            Command::SaveAs => s.item_save_as,
            Command::ExportHtml => s.item_export_html,
            Command::Find => s.item_find,
            Command::Replace => s.item_replace,
            Command::SearchFolder => s.item_search_folder,
            Command::SourceMode => s.item_source_mode,
            Command::ToggleSidebar => s.item_toggle_sidebar,
            Command::Settings => s.settings,
            Command::About => s.item_about,
            Command::ZoomIn => s.item_zoom_in,
            Command::ZoomOut => s.item_zoom_out,
            Command::ZoomReset => s.item_zoom_reset,
            Command::Fullscreen => s.item_fullscreen,
            Command::LightTheme => s.light,
            Command::DarkTheme => s.dark,
            Command::CloseTab => s.item_close_tab,
            Command::TableRow => s.item_table_row,
            Command::TableColumn => s.item_table_column,
            Command::TableRowDelete => s.item_table_row_delete,
            Command::TableColumnDelete => s.item_table_column_delete,
            Command::LineEnding => s.item_line_ending,
            Command::AlignLeft => s.item_align_left,
            Command::AlignCenter => s.item_align_center,
            Command::AlignRight => s.item_align_right,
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

/// A chip's parts: the whole chip and, when closable, its close button.
struct Chip {
    response: Response,
    close: Option<Response>,
}

struct Shell {
    lang: Lang,
    dark: bool,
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
    /// Width of the sidebar as last drawn.
    sidebar_width: f32,
    /// Editor font size; zoom changes it.
    font_size: f32,
    /// Asks for the keyboard focus to move to the editor.
    focus: bool,
    /// Where the editor moves the caret to.
    jump: Option<editor::Jump>,
    prompt: Option<Pending>,
    /// A failed file operation: the path and the error.
    error: Option<(PathBuf, String)>,
    /// A file changed on disk while its tab had unsaved edits.
    conflict: Option<PathBuf>,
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
    /// Saved versions of files, on disk.
    history: VersionHistory,
    /// The active document's versions, newest first.
    versions: Vec<HistoryEntry>,
    /// Whether the version history window is open.
    versions_open: bool,
    /// Unsaved buffers found in the recovery folder at startup.
    recovered: Vec<tabs::Recovered>,
    /// When the unsaved buffers were last written to the recovery folder.
    backup_at: std::time::Instant,
    /// Last window size, saved on exit.
    window_size: egui::Vec2,
}

impl Shell {
    fn new(prefs: colamd_config::Preferences) -> Self {
        let light = Tokens::light();
        let window_size = prefs
            .window_size
            .map_or(egui::vec2(1040.0, 807.0), |(w, h)| egui::vec2(w, h));
        let mut shell = Self {
            lang: if prefs.lang == "zh" {
                Lang::Zh
            } else {
                Lang::En
            },
            dark: prefs.theme == "Dark",
            sidebar_visible: prefs.sidebar_visible,
            prefs,
            tabs: Vec::new(),
            active: None,
            next_id: 0,
            folder: None,
            expanded: BTreeSet::new(),
            tree: Vec::new(),
            sidebar_tab: SidebarTab::Files,
            sidebar_width: light.layout.sidebar_width,
            font_size: light.typography.body,
            focus: false,
            jump: None,
            prompt: None,
            error: None,
            conflict: None,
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
            history: VersionHistory::new(&history_root()),
            versions: Vec::new(),
            versions_open: false,
            recovered: tabs::recover(&recovery_root()),
            backup_at: std::time::Instant::now(),
            window_size,
        };
        // A path on the command line wins over the last session's documents.
        if std::env::args_os().len() > 1 {
            shell.open_arguments();
        } else {
            shell.open_session();
        }
        shell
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
        if self.dark {
            Tokens::dark()
        } else {
            Tokens::light()
        }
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
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = editor::edit_id(tab.id);
        let selection = char_selection(ctx, id);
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
        };
        let Some(outcome) = outcome else {
            return;
        };
        tab.text = outcome.text;
        tab.edited();
        store_selection(ctx, id, outcome.selection);
        // The edit came from outside the TextEdit; tell its undo history.
        editor::feed_undo(ctx, id, &tab.text);
    }

    /// Copies the active editor's selection to the clipboard; with `cut`,
    /// also deletes it.
    fn copy_selection(&mut self, ctx: &egui::Context, cut: bool) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let id = editor::edit_id(tab.id);
        let selection = char_selection(ctx, id);
        if selection.is_empty() {
            return;
        }
        let bytes = byte_range(&tab.text, selection.clone());
        ctx.copy_text(tab.text[bytes.clone()].to_owned());
        if cut {
            tab.text.replace_range(bytes, "");
            tab.edited();
            store_selection(ctx, id, selection.start..selection.start);
        }
    }

    fn select_all(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let chars = tab.text.chars().count();
        store_selection(ctx, editor::edit_id(tab.id), 0..chars);
    }

    // ── Documents ─────────────────────────────────────────────────────

    /// `colamd_egui [folder] [file…]` lists the folder in the sidebar and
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
            Ok(tab) => {
                self.tabs[index] = tab;
                // The old cursor pointed into text that no longer exists.
                TextEditState::default().store(ctx, editor::edit_id(id));
            }
            Err(error) => self.error = Some((path, error.to_string())),
        }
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
        let html = colamd_markdown::export::to_html_document(&tab.text, &title);
        let dialog = rfd::FileDialog::new()
            .add_filter("HTML", &["html"])
            .set_file_name(format!("{title}.html"));
        let Some(path) = dialog.save_file() else {
            return;
        };
        if let Err(error) = colamd_fs::atomic_write(&path, html.as_bytes()) {
            self.error = Some((path, error.to_string()));
        }
    }

    // ── Unsaved changes ───────────────────────────────────────────────

    /// The dirty tab the prompt asks about, if any is left.
    fn prompted(&self) -> Option<usize> {
        match self.prompt? {
            Pending::Close(index) => self
                .tabs
                .get(index)
                .filter(|tab| tab.is_dirty())
                .map(|_| index),
            Pending::Quit => self.tabs.iter().position(Tab::is_dirty),
        }
    }

    /// Carries out what the prompt was waiting for.
    fn resolve_prompt(&mut self, ctx: &egui::Context) {
        match self.prompt.take() {
            Some(Pending::Close(index)) => self.remove_tab(index),
            Some(Pending::Quit) => ctx.send_viewport_cmd(ViewportCommand::Close),
            None => {}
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
        self.dark = dark;
        self.prefs.theme = if dark { "Dark" } else { "Light" }.to_owned();
        self.persist();
    }

    fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        self.prefs.lang = if lang == Lang::Zh { "zh" } else { "en" }.to_owned();
        self.persist();
    }

    fn zoom(&mut self, step: f32) {
        // The bounds the iced shell has always used.
        self.font_size = (self.font_size + step).clamp(8.0, 32.0);
    }

    fn reset_zoom(&mut self) {
        self.font_size = self.tokens().typography.body;
    }

    // ── Input ─────────────────────────────────────────────────────────

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        // Most specific first: `consume_key` ignores extra Shift and Alt.
        let (
            save_as,
            export,
            open,
            save,
            new,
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
            palette,
            indent,
            outdent,
            bold,
            italic,
            link,
        ) = ctx.input_mut(|input| {
            (
                input.consume_key(cmd | Modifiers::SHIFT, Key::S),
                input.consume_key(cmd | Modifiers::SHIFT, Key::E),
                input.consume_key(cmd, Key::O),
                input.consume_key(cmd, Key::S),
                input.consume_key(cmd, Key::N),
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
                input.consume_key(cmd | Modifiers::SHIFT, Key::P),
                input.consume_key(cmd, Key::CloseBracket),
                input.consume_key(cmd, Key::OpenBracket),
                input.consume_key(cmd, Key::B),
                input.consume_key(cmd, Key::I),
                input.consume_key(cmd, Key::K),
            )
        });
        if save_as {
            self.save_as_active();
        }
        if export {
            self.export_html();
        }
        if open {
            self.pick_file();
        }
        if save {
            self.save();
        }
        if new {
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
            self.zoom(1.0);
        }
        if zoom_out {
            self.zoom(-1.0);
        }
        if zoom_reset {
            self.reset_zoom();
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
        self.handle_tab(ctx);
        if ctx.input_mut(|input| input.consume_key(cmd, Key::Comma)) {
            self.settings = true;
        }
    }

    /// Tab indents with spaces, or walks a table's cells; Shift+Tab undoes
    /// both. Only while the editor has the focus, so fields and menus keep
    /// their own meaning for the key.
    fn handle_tab(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let id = editor::edit_id(tab.id);
        if !ctx.memory(|memory| memory.has_focus(id)) {
            return;
        }
        let selection = char_selection(ctx, id);
        let table = commands::in_table(&tab.text, selection);
        let backward = ctx.input_mut(|input| input.consume_key(Modifiers::SHIFT, Key::Tab));
        let forward =
            !backward && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Tab));
        if !(backward || forward) {
            return;
        }
        self.apply_command(
            ctx,
            match (table, backward) {
                (true, backward) => TextCommand::TableCell(backward),
                (false, true) => TextCommand::Outdent,
                (false, false) => TextCommand::Indent,
            },
        );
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
        let mut open = true;
        let (mut run, mut opened) = (false, None);
        egui::Window::new(s.item_search_folder)
            .order(egui::Order::Foreground)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(tokens.layout.sidebar_width * 2.0);
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.search.query)
                            .hint_text(s.search_placeholder),
                    );
                    if self.search.focus {
                        field.request_focus();
                        self.search.focus = false;
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        run = true;
                    }
                    if ui.button(s.item_find).clicked() {
                        run = true;
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(tokens.layout.sidebar_width * 2.0)
                    .show(ui, |ui| {
                        if self.search.hits.is_empty() {
                            ui.label(s.no_results);
                        }
                        for (path, line, text) in &self.search.hits {
                            let name = path.file_name().map_or_else(String::new, |name| {
                                name.to_string_lossy().into_owned()
                            });
                            let label = format!("{}:{}  {text}", name, line + 1);
                            if ui.selectable_label(false, label).clicked() {
                                opened = Some((path.clone(), *line));
                            }
                        }
                    });
            });
        self.search.open = open;
        if run {
            self.run_search();
        }
        if let Some((path, line)) = opened {
            self.open_file(path);
            self.jump = Some(editor::Jump::Line(line));
        }
    }

    fn close_find(&mut self, ctx: &egui::Context) {
        self.find.open = false;
        self.find.focus = false;
        if let Some(tab) = self.active_tab() {
            ctx.memory_mut(|memory| memory.request_focus(editor::edit_id(tab.id)));
        }
    }

    /// The window follows the appearance too: SetTheme is what turns the
    /// system title bar dark on platforms that support it.
    fn sync_theme(&mut self, ctx: &egui::Context) {
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        if ctx.theme() != theme {
            ctx.set_theme(theme);
            ctx.send_viewport_cmd(ViewportCommand::SetTheme(if self.dark {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            }));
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
        ui.menu_button(s.menu_file, |ui| self.file_menu(ui));
        ui.menu_button(s.menu_edit, |ui| self.edit_menu(ui));
        ui.menu_button(s.menu_paragraph, |ui| self.paragraph_menu(ui));
        ui.menu_button(s.menu_format, |ui| self.format_menu(ui));
        ui.menu_button(s.menu_view, |ui| self.view_menu(ui));
        ui.menu_button(s.theme, |ui| self.theme_menu(ui));
        ui.menu_button(s.menu_help, |ui| self.help_menu(ui));
    }

    fn file_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        let muted = style::color(self.tokens().colors.text_tertiary);
        let (active, tabs) = (self.active.is_some(), !self.tabs.is_empty());
        if ui.add(menu_item(s.item_new_file, "Ctrl+N")).clicked() {
            self.new_file();
        }
        if ui.add(menu_item(s.item_open, "Ctrl+O")).clicked() {
            self.pick_file();
        }
        if ui.add(menu_item(s.item_open_folder, "")).clicked() {
            self.pick_folder();
        }
        ui.separator();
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
        if ui
            .add_enabled(active, menu_item(s.item_export_html, "Ctrl+Shift+E"))
            .clicked()
        {
            self.export_html();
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
        ui.separator();
        if ui.add(menu_item(s.settings, "Ctrl+,")).clicked() {
            self.settings = true;
        }
        if !self.prefs.recent_files.is_empty() {
            ui.separator();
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
        let tokens = self.tokens();
        // A gutter for the check marks, so a toggle and a plain entry keep
        // their labels in one column (egui's checkbox pushes toggles right).
        ui.spacing_mut().button_padding.x += tokens.control.space_lg;
        if ui.add(menu_item(s.item_zoom_in, "Ctrl+=")).clicked() {
            self.zoom(1.0);
        }
        if ui.add(menu_item(s.item_zoom_out, "Ctrl+-")).clicked() {
            self.zoom(-1.0);
        }
        if ui.add(menu_item(s.item_zoom_reset, "Ctrl+0")).clicked() {
            self.reset_zoom();
        }
        if ui.add(menu_item(s.item_fullscreen, "F11")).clicked() {
            toggle_fullscreen(ui.ctx());
        }
        ui.separator();
        if check_item(
            ui,
            &tokens,
            self.sidebar_visible,
            s.item_toggle_sidebar,
            "Ctrl+Shift+B",
        ) {
            self.set_sidebar(!self.sidebar_visible);
        }
        let outline = self.sidebar_visible && self.sidebar_tab == SidebarTab::Outline;
        if check_item(ui, &tokens, outline, s.outline, "") {
            self.toggle_outline();
        }
        let source = self.source;
        if check_item(ui, &tokens, source, s.item_source_mode, "Ctrl+/") {
            self.source = !source;
        }
        let focus = self.focus_mode;
        if check_item(ui, &tokens, focus, s.item_focus_mode, "") {
            self.focus_mode = !focus;
        }
        let typewriter = self.typewriter;
        if check_item(ui, &tokens, typewriter, s.item_typewriter_mode, "") {
            self.typewriter = !typewriter;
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
        ui.separator();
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
            let label = format!("{} {level}", s.item_heading);
            if ui.add_enabled(active, menu_item(&label, "")).clicked() {
                self.apply_command(ui.ctx(), TextCommand::Heading(Some(level)));
            }
        }
        if ui
            .add_enabled(active, menu_item(s.item_paragraph, ""))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::Heading(None));
        }
        ui.separator();
        let prefixes = [
            (s.item_bullet_list, "- "),
            (s.item_ordered_list, "1. "),
            (s.item_block_quote, "> "),
        ];
        for (label, prefix) in prefixes {
            if ui.add_enabled(active, menu_item(label, "")).clicked() {
                self.apply_command(ui.ctx(), TextCommand::LinePrefix(prefix));
            }
        }
        if ui
            .add_enabled(active, menu_item(s.item_code_block, ""))
            .clicked()
        {
            self.apply_command(ui.ctx(), TextCommand::Wrap("```\n", "\n```"));
        }
        if ui
            .add_enabled(active, menu_item(s.item_table, ""))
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
        ui.separator();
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
            (s.item_bold, "Ctrl+B", TextCommand::Wrap("**", "**")),
            (s.item_italic, "Ctrl+I", TextCommand::Wrap("*", "*")),
            (s.item_strikethrough, "", TextCommand::Wrap("~~", "~~")),
            (s.item_inline_code, "", TextCommand::Wrap("`", "`")),
            (s.item_link, "Ctrl+K", TextCommand::Link),
        ];
        for (label, shortcut, command) in items {
            if ui.add_enabled(active, menu_item(label, shortcut)).clicked() {
                self.apply_command(ui.ctx(), command);
            }
        }
        ui.separator();
        if ui
            .add_enabled(active, menu_item(s.item_line_ending, ""))
            .clicked()
            && let Some(tab) = self.active_tab_mut()
        {
            tab.toggle_line_ending();
        }
    }

    fn theme_menu(&mut self, ui: &mut Ui) {
        let s = strings(self.lang);
        if ui.radio(!self.dark, s.light).clicked() {
            self.set_dark(false);
        }
        if ui.radio(self.dark, s.dark).clicked() {
            self.set_dark(true);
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

    /// The row under the menu bar: the sidebar's tabs over the sidebar's
    /// width, then the open documents.
    fn tab_row(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let s = strings(self.lang);
        let control = &tokens.control;
        let row = ui.max_rect();
        let sidebar = if self.sidebar_visible {
            self.sidebar_width
        } else {
            0.0
        };

        if sidebar > 0.0 {
            let mut tabs = ui.new_child(
                UiBuilder::new()
                    .id_salt("sidebar tabs")
                    .max_rect(Rect::from_min_size(
                        egui::pos2(row.left() + control.space_sm, row.top()),
                        egui::vec2(sidebar - 2.0 * control.space_sm, row.height()),
                    ))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let mut switch = None;
            for (tab, label) in [
                (SidebarTab::Files, s.menu_file),
                (SidebarTab::Outline, s.outline),
            ] {
                let selected = self.sidebar_tab == tab;
                if chip(&mut tabs, label, selected, false, false, tokens)
                    .response
                    .clicked()
                {
                    switch = Some(tab);
                }
                tabs.add_space(control.space_xs);
            }
            if let Some(tab) = switch {
                self.sidebar_tab = tab;
            }
        }

        // The "+" is pinned to the right edge; only the tabs scroll.
        let plus = control.hit_min;
        let mut strip = ui.new_child(
            UiBuilder::new()
                .id_salt("documents")
                .max_rect(Rect::from_min_max(
                    egui::pos2(row.left() + sidebar + control.space_sm, row.top()),
                    egui::pos2(
                        row.right() - control.space_sm - plus - control.space_xs,
                        row.bottom(),
                    ),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let (active, tabs) = (self.active, self.tabs.as_slice());
        let (mut activated, mut closing): (Option<usize>, Option<usize>) = (None, None);
        ScrollArea::horizontal()
            .auto_shrink([false; 2])
            .show(&mut strip, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    for (index, tab) in tabs.iter().enumerate() {
                        let tab_chip = chip(
                            ui,
                            tab.name(s.untitled),
                            Some(index) == active,
                            tab.is_dirty(),
                            true,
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
                        ui.add_space(control.space_xs);
                    }
                });
            });
        let mut corner = ui.new_child(
            UiBuilder::new()
                .id_salt("new tab")
                .max_rect(Rect::from_min_max(
                    egui::pos2(row.right() - control.space_sm - plus, row.top()),
                    egui::pos2(row.right() - control.space_sm, row.bottom()),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let new = icon_button(&mut corner, tokens, plus_icon)
            .on_hover_text(s.item_new_file)
            .clicked();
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

    fn sidebar(&mut self, ui: &mut Ui, tokens: &Tokens) {
        ui.add_space(tokens.control.space_xs);
        match self.sidebar_tab {
            SidebarTab::Files => self.file_tree(ui, tokens),
            SidebarTab::Outline => self.outline(ui, tokens),
        }
        // The separator against the page.
        let rect = ui.max_rect();
        // Keep the panel as wide as it was given, however short the list is.
        ui.expand_to_include_rect(rect);
        let stroke = Stroke::new(
            tokens.control.border_width,
            style::color(tokens.colors.border),
        );
        ui.painter()
            .vline(rect.right() - stroke.width * 0.5, rect.y_range(), stroke);
    }

    fn file_tree(&mut self, ui: &mut Ui, tokens: &Tokens) {
        if self.folder.is_none() {
            hint(ui, tokens, strings(self.lang).no_folder_open);
            return;
        }
        let open = self.active_tab().and_then(|tab| tab.path.as_deref());
        let mut clicked = None;
        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (index, entry) in self.tree.iter().enumerate() {
                    let selected = open == Some(entry.path.as_path());
                    if tree_row(ui, entry, selected, tokens).clicked() {
                        clicked = Some(index);
                    }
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
            TextEditState::load(ui.ctx(), editor::edit_id(tab.id))
                .and_then(|state| state.cursor.char_range())
                .map_or(0, |range| {
                    tab.text
                        .chars()
                        .take(range.primary.index)
                        .filter(|char| *char == '\n')
                        .count()
                })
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
            if jump.is_some() {
                ui.ctx()
                    .memory_mut(|memory| memory.request_focus(editor::edit_id(tab.id)));
            }
            let page = editor::Page {
                jump,
                found,
                source: self.source,
                focus: self.focus_mode,
                typewriter: self.typewriter,
            };
            editor::show(ui, tab, tokens, font_size, &page, &mut self.images);
            self.find_bar(ui, tokens);
            return;
        }
        self.empty_state(ui, tokens);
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
        let muted = style::color(tokens.colors.text_tertiary);
        // Just under the page's top edge, hugging the right side.
        let page = ui.max_rect();
        let top = page.top() - ui.ctx().screen_rect().top() + tokens.control.space_sm;
        egui::Area::new(egui::Id::new("find bar"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, egui::vec2(-tokens.control.space_lg, top))
            .show(ui.ctx(), |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let field = ui.add(
                                egui::TextEdit::singleline(query)
                                    .id(egui::Id::new("find query"))
                                    .hint_text(s.find_hint)
                                    .desired_width(160.0),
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
                            let shown = if count == 0 {
                                0
                            } else {
                                current.min(count - 1) + 1
                            };
                            ui.label(RichText::new(format!("{shown}/{count}")).color(muted));
                            if icon_button(ui, tokens, find_prev_icon).clicked() {
                                prev = true;
                            }
                            if icon_button(ui, tokens, find_next_icon).clicked() {
                                next = true;
                            }
                            if icon_button(ui, tokens, close_icon).clicked() {
                                close = true;
                            }
                        });
                        if replacing {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(replacement)
                                        .id(egui::Id::new("replace text"))
                                        .hint_text(s.replace_hint)
                                        .desired_width(160.0),
                                );
                                let has = count > 0;
                                if ui.add_enabled(has, egui::Button::new(s.replace)).clicked() {
                                    once = true;
                                }
                                if ui
                                    .add_enabled(has, egui::Button::new(s.replace_all))
                                    .clicked()
                                {
                                    every = true;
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
        // The same column the editor uses: at most `content_max_width` wide,
        // centered, with `content_pad_x` of air on both sides.
        let available = ui.available_size();
        let column = available.x.min(layout.content_max_width);
        let left = ui.min_rect().left() + (available.x - column) / 2.0 + layout.content_pad_x;
        let width = column - 2.0 * layout.content_pad_x;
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
        let open = page
            .add(egui::Button::new(s.open_file).min_size(size))
            .clicked();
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
                    egui::pos2(rect.left() + control.space_md, rect.top()),
                    egui::pos2(rect.center().x, rect.bottom()),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        counts.spacing_mut().item_spacing.x = control.space_lg;
        if let Some(tab) = self.active_tab() {
            let muted = style::color(tokens.colors.text_secondary);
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
        let mut open = true;
        let mut restore = None;
        egui::Window::new(s.version_history)
            .order(egui::Order::Foreground)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(tokens.layout.sidebar_width);
                ui.spacing_mut().item_spacing.y = tokens.control.space_xs;
                if self.versions.is_empty() {
                    ui.label(s.no_history);
                }
                let time_width = tokens.layout.sidebar_width - tokens.control.space_xl;
                for entry in &self.versions {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [time_width, tokens.control.menu_item_height],
                            egui::Label::new(time_ago(entry.timestamp, self.lang)),
                        );
                        ui.label(size(entry.bytes));
                        if ui.button(s.restore).clicked() {
                            restore = Some(entry.id.clone());
                        }
                    });
                }
            });
        self.versions_open = open;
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
        tab.refresh();
        // The old cursor points into text that no longer exists.
        TextEditState::default().store(ctx, editor::edit_id(tab.id));
        self.versions = self.history.list(&path);
        self.focus = true;
    }

    fn dialogs(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        let s = strings(self.lang);
        // Kept above menus and popups.
        let dialog = |title: &'static str| {
            egui::Window::new(title)
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
        };

        if let Some(index) = self.prompted() {
            // Escape answers "cancel".
            let mut decision = ctx
                .input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
                .then_some(Decision::Cancel);
            let name = self.tabs[index].name(s.untitled).to_owned();
            dialog(s.unsaved_title).show(ctx, |ui| {
                ui.add(egui::Label::new(RichText::new(name).font(FontId::new(
                    tokens.typography.ui,
                    FontFamily::Name(fonts::BOLD.into()),
                ))));
                ui.label(s.unsaved_body);
                button_row(ui, tokens, |ui| {
                    if style::primary_button(ui, tokens, s.save, egui::Vec2::ZERO).clicked() {
                        decision = Some(Decision::Save);
                    }
                    if ui.button(s.dont_save).clicked() {
                        decision = Some(Decision::Discard);
                    }
                    if ui.button(s.cancel).clicked() {
                        decision = Some(Decision::Cancel);
                    }
                });
            });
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
            let mut close = false;
            dialog(s.error_title).show(ctx, |ui| {
                ui.label(path.to_string_lossy().into_owned());
                ui.label(error.as_str());
                button_row(ui, tokens, |ui| {
                    close = ui.button(s.close).clicked();
                });
            });
            if close {
                self.error = None;
            }
        }

        if let Some(path) = self.conflict.clone() {
            let mut open = true;
            let (mut reload, mut keep) = (false, false);
            dialog(s.conflict_title).open(&mut open).show(ctx, |ui| {
                ui.label(path.to_string_lossy().into_owned());
                ui.label(s.conflict_body);
                button_row(ui, tokens, |ui| {
                    if style::primary_button(ui, tokens, s.reload, egui::Vec2::ZERO).clicked() {
                        reload = true;
                    }
                    if ui.button(s.keep_mine).clicked() {
                        keep = true;
                    }
                });
            });
            if reload || keep || !open {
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
            let (mut open, mut close) = (true, false);
            dialog(s.about_title).open(&mut open).show(ctx, |ui| {
                ui.add(egui::Label::new(RichText::new(s.about_title).font(
                    FontId::new(tokens.typography.h2, FontFamily::Name(fonts::BOLD.into())),
                )));
                ui.label(s.about_subtitle);
                button_row(ui, tokens, |ui| {
                    close = ui.button(s.close).clicked();
                });
            });
            self.about = open && !close;
        }

        if self.shortcuts_help {
            let (mut open, mut close) = (true, false);
            dialog(s.item_shortcuts).open(&mut open).show(ctx, |ui| {
                let left = [
                    (s.menu_file, ""),
                    (s.new_file, "Ctrl+N"),
                    (s.open_file, "Ctrl+O"),
                    (s.save, "Ctrl+S"),
                    (s.item_save_as, "Ctrl+Shift+S"),
                    (s.item_export_html, "Ctrl+Shift+E"),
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
                ui.horizontal_top(|ui| {
                    shortcut_grid(ui, tokens, "shortcuts", &left);
                    ui.add_space(tokens.control.space_xl);
                    shortcut_grid(ui, tokens, "shortcuts right", &right);
                });
                button_row(ui, tokens, |ui| {
                    close = ui.button(s.close).clicked();
                });
            });
            self.shortcuts_help = open && !close;
        }

        if self.settings {
            let (mut open, mut close) = (true, false);
            let (mut lang, mut dark, mut sidebar) = (self.lang, self.dark, self.sidebar_visible);
            dialog(s.settings).open(&mut open).show(ctx, |ui| {
                ui.label(s.language);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut lang, Lang::Zh, Lang::Zh.native_name());
                    ui.add_space(tokens.control.space_md);
                    ui.radio_value(&mut lang, Lang::En, Lang::En.native_name());
                });
                ui.add_space(tokens.control.space_sm);
                ui.label(s.theme);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut dark, false, s.light);
                    ui.add_space(tokens.control.space_md);
                    ui.radio_value(&mut dark, true, s.dark);
                });
                ui.add_space(tokens.control.space_sm);
                ui.checkbox(&mut sidebar, s.item_toggle_sidebar);
                ui.add_space(tokens.control.space_sm);
                button_row(ui, tokens, |ui| {
                    close = ui.button(s.close).clicked();
                });
            });
            if lang != self.lang {
                self.set_lang(lang);
            }
            if dark != self.dark {
                self.set_dark(dark);
            }
            if sidebar != self.sidebar_visible {
                self.set_sidebar(sidebar);
            }
            self.settings = open && !close;
        }
        self.versions(ctx, tokens);
        self.folder_search(ctx, tokens);

        if !self.recovered.is_empty() {
            let (mut restore, mut discard) = (false, false);
            dialog(s.recovery_title).show(ctx, |ui| {
                ui.label(s.recovery_body);
                for entry in &self.recovered {
                    let name = entry.path.as_ref().map_or_else(
                        || entry.name.clone(),
                        |path| path.to_string_lossy().into_owned(),
                    );
                    ui.add(egui::Label::new(name).truncate());
                }
                button_row(ui, tokens, |ui| {
                    if style::primary_button(ui, tokens, s.restore, egui::Vec2::ZERO).clicked() {
                        restore = true;
                    }
                    if ui.button(s.discard).clicked() {
                        discard = true;
                    }
                });
            });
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
        let (control, typography) = (&tokens.control, &tokens.typography);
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
        let width = tokens.layout.palette_width;
        egui::Area::new(egui::Id::new("command palette"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_TOP, egui::vec2(0.0, typography.h1 * 2.0))
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(width);
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.palette.query)
                            .id(egui::Id::new("palette query"))
                            .hint_text(s.palette_hint)
                            .desired_width(width),
                    );
                    if std::mem::take(&mut self.palette.focus) {
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        run = matches.get(self.palette.selected).copied();
                    }
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(control.menu_item_height * 8.0)
                        .show(ui, |ui| {
                            // Rows read as one list, not as spaced paragraphs.
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (index, command) in matches.iter().enumerate() {
                                let selected = index == self.palette.selected;
                                if palette_row(ui, tokens, command.label(self.lang), selected)
                                    .clicked()
                                {
                                    run = Some(*command);
                                }
                            }
                        });
                });
            });
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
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
            ctx.memory_mut(|memory| memory.request_focus(editor::edit_id(tab.id)));
        }
    }

    /// Runs a palette command; the menus offer the same actions.
    fn run_command(&mut self, command: Command, ctx: &egui::Context) {
        match command {
            Command::New => self.new_file(),
            Command::Open => self.pick_file(),
            Command::OpenFolder => self.pick_folder(),
            Command::Save => self.save(),
            Command::SaveAs => self.save_as_active(),
            Command::ExportHtml => self.export_html(),
            Command::Find => self.open_find(),
            Command::Replace => self.open_replace(),
            Command::SearchFolder => self.open_search(),
            Command::SourceMode => self.source = !self.source,
            Command::ToggleSidebar => self.set_sidebar(!self.sidebar_visible),
            Command::Settings => self.settings = true,
            Command::About => self.about = true,
            Command::ZoomIn => self.zoom(1.0),
            Command::ZoomOut => self.zoom(-1.0),
            Command::ZoomReset => self.reset_zoom(),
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
                if let Some(tab) = self.active_tab_mut() {
                    tab.toggle_line_ending();
                }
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
        }
    }
}

// ── Small parts ────────────────────────────────────────────────────────

/// A flat menu entry with its shortcut right-aligned.
fn menu_item<'a>(label: &'a str, shortcut: &'a str) -> egui::Button<'a> {
    egui::Button::new(label).shortcut_text(shortcut)
}

/// A full-width row of the command palette.
fn palette_row(ui: &mut Ui, tokens: &Tokens, label: &str, selected: bool) -> Response {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let size = egui::vec2(ui.available_width(), control.menu_item_height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if selected || response.hovered() {
        let fill = if selected {
            colors.accent_soft
        } else {
            colors.accent_soft_hover
        };
        ui.painter()
            .rect_filled(rect, control.radius_small, style::color(fill));
    }
    let color = if selected {
        colors.accent_text
    } else {
        colors.text
    };
    ui.painter().text(
        rect.left_center() + egui::vec2(control.space_md, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(typography.ui),
        style::color(color),
    );
    response
}

/// A toggling menu entry: a plain check mark in the gutter when `checked`,
/// with no box around it. Returns whether it was clicked.
fn check_item(ui: &mut Ui, tokens: &Tokens, checked: bool, label: &str, shortcut: &str) -> bool {
    let response = ui.add(menu_item(label, shortcut));
    if checked {
        let center = egui::pos2(
            response.rect.left() + tokens.control.space_md + tokens.control.space_lg / 2.0,
            response.rect.center().y,
        );
        check_mark(
            ui.painter(),
            center,
            Stroke::new(1.5_f32, style::color(tokens.colors.text)),
        );
    }
    response.clicked()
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

/// One column of the shortcut sheet: a section name, then its actions.
fn shortcut_grid(ui: &mut Ui, tokens: &Tokens, id: &str, rows: &[(&str, &str)]) {
    let bold = FontId::new(tokens.typography.ui, FontFamily::Name(fonts::BOLD.into()));
    let muted = style::color(tokens.colors.text_secondary);
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([tokens.control.space_xl, tokens.control.space_xs])
        .show(ui, |ui| {
            for (label, keys) in rows {
                if keys.is_empty() {
                    ui.label(RichText::new(*label).font(bold.clone()));
                } else {
                    ui.label(*label);
                    ui.label(RichText::new(*keys).monospace().color(muted));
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

/// The active editor's selection in chars, or an empty one at the start.
fn char_selection(ctx: &egui::Context, id: egui::Id) -> Range<usize> {
    TextEditState::load(ctx, id)
        .and_then(|state| state.cursor.char_range())
        .map_or(0..0, |range| {
            let (a, b) = (range.primary.index, range.secondary.index);
            a.min(b)..a.max(b)
        })
}

/// Stores a char selection for the editor and focuses it.
fn store_selection(ctx: &egui::Context, id: egui::Id, selection: Range<usize>) {
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let range = if selection.is_empty() {
        CCursorRange::one(CCursor::new(selection.start))
    } else {
        CCursorRange::two(CCursor::new(selection.start), CCursor::new(selection.end))
    };
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
    ctx.memory_mut(|memory| memory.request_focus(id));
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

/// A sidebar line that stands in for a list, indented like the list's rows.
fn hint(ui: &mut Ui, tokens: &Tokens, text: &str) {
    let muted = style::color(tokens.colors.text_tertiary);
    ui.horizontal(|ui| {
        ui.add_space(tokens.control.space_md + tokens.control.space_xs);
        ui.add(egui::Label::new(RichText::new(text).color(muted)));
    });
}

/// A hairline along an edge of `ui`, drawn just inside it so the panel's
/// clip keeps all of it.
fn bottom_rule(ui: &Ui, stroke: Stroke) {
    let rect = ui.max_rect();
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - stroke.width * 0.5, stroke);
}

fn top_rule(ui: &Ui, stroke: Stroke) {
    let rect = ui.max_rect();
    ui.painter()
        .hline(rect.x_range(), rect.top() + stroke.width * 0.5, stroke);
}

/// A rounded text chip, the shape Typora gives its tabs: the sidebar's and
/// the documents'. A closable chip's close button reaches at least `hit_min`
/// in both directions.
fn chip(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    dirty: bool,
    closable: bool,
    tokens: &Tokens,
) -> Chip {
    let (control, colors, typography) = (&tokens.control, &tokens.colors, &tokens.typography);
    let text_color = style::color(if selected {
        colors.text
    } else {
        colors.text_secondary
    });
    let close_text = {
        let painter = ui.painter();
        closable.then(|| {
            painter.layout_no_wrap(
                CLOSE.to_owned(),
                FontId::new(typography.caption, FontFamily::Proportional),
                style::color(colors.text_tertiary),
            )
        })
    };
    let close_width = close_text.as_ref().map_or(0.0, |galley| galley.size().x);
    // The unsaved dot, between the name and the close button.
    let dot = if dirty {
        typography.caption / 2.0 + control.space_xs
    } else {
        0.0
    };
    // Gap, glyph, padding.
    let close_room = if closable {
        (control.space_md + close_width + control.space_md).max(control.hit_min)
    } else {
        // The text is inset on the left, so the chip needs the same inset on
        // the right to keep it centered.
        control.space_md
    };
    // A long name is cut with an ellipsis instead of stretching the chip.
    let text = {
        let mut job = LayoutJob {
            wrap: TextWrapping {
                max_width: (tokens.layout.tab_max_width - control.space_md - dot - close_room)
                    .max(control.space_lg),
                max_rows: 1,
                break_anywhere: true,
                overflow_character: Some('…'),
            },
            ..Default::default()
        };
        job.append(
            label,
            0.0,
            TextFormat {
                font_id: FontId::new(typography.ui, FontFamily::Proportional),
                color: text_color,
                ..Default::default()
            },
        );
        ui.painter().layout_job(job)
    };
    let text_width = text.size().x;
    let size = egui::vec2(
        control.space_md + text_width + dot + close_room,
        typography.ui * typography.line_height_ui + 2.0 * control.space_xs,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let mut close = None;
    if !ui.is_rect_visible(rect) {
        return Chip { response, close };
    }

    let painter = ui.painter();
    let (fill, stroke) = if selected {
        (
            style::color(colors.bg),
            Stroke::new(control.border_width, style::color(colors.border_strong)),
        )
    } else if response.hovered() {
        (style::color(colors.surface_alt), Stroke::NONE)
    } else {
        (egui::Color32::TRANSPARENT, Stroke::NONE)
    };
    painter.rect(rect, control.radius_small, fill, stroke);
    let text_pos = egui::pos2(
        rect.left() + control.space_md,
        rect.center().y - text.size().y / 2.0,
    );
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

    if let Some(close_text) = close_text {
        // Spread past the chip so the hit area is `hit_min` tall like every button.
        let pad_y = (control.hit_min - rect.height()) / 2.0;
        let close_rect = Rect::from_min_max(
            egui::pos2(text_pos.x + text_width + dot, rect.top() - pad_y),
            egui::pos2(rect.right(), rect.bottom() + pad_y),
        );
        let close_response = ui.interact(close_rect, response.id.with("close"), Sense::click());
        let hovered = close_response.hovered();
        if hovered {
            // Inside the chip only, with the chip's own corner.
            let inside = Rect::from_min_max(
                egui::pos2(close_rect.left(), rect.top() + control.border_width),
                egui::pos2(
                    rect.right() - control.border_width,
                    rect.bottom() - control.border_width,
                ),
            );
            painter.rect_filled(
                inside,
                Rounding {
                    nw: 0.0,
                    sw: 0.0,
                    ..control.radius_small.into()
                },
                style::color(colors.accent_soft),
            );
        }
        let close_color = style::color(if hovered {
            colors.accent_text
        } else {
            colors.text_tertiary
        });
        let close_pos = close_rect.center() - close_text.size() / 2.0;
        painter.galley(close_pos, close_text, close_color);
        close = Some(close_response);
    }
    Chip { response, close }
}

/// A `hit_min` square hit area around a vector icon.
fn icon_button(ui: &mut Ui, tokens: &Tokens, icon: fn(&Painter, Pos2, Stroke)) -> Response {
    let control = &tokens.control;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(control.hit_min, control.hit_min), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            control.radius_small,
            style::color(tokens.colors.surface_alt),
        );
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
    let d = egui::vec2(3.5, 3.5);
    painter.line_segment([center - d, center + d], stroke);
    painter.line_segment(
        [
            center + egui::vec2(d.x, -d.y),
            center + egui::vec2(-d.x, d.y),
        ],
        stroke,
    );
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
fn page_icon(painter: &Painter, at: Pos2, stroke: Stroke) {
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
}

/// One file-tree row: a chevron for a folder, a page for a document.
fn tree_row(ui: &mut Ui, entry: &TreeEntry, selected: bool, tokens: &Tokens) -> Response {
    let (control, colors) = (&tokens.control, &tokens.colors);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control.hit_min),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        // Inset so the highlight does not touch the panel's edges.
        let highlight = Rect::from_min_max(
            egui::pos2(rect.left() + control.space_xs, rect.top()),
            egui::pos2(rect.right() - control.space_xs, rect.bottom()),
        );
        if selected {
            painter.rect_filled(
                highlight,
                control.radius_small,
                style::color(colors.accent_soft),
            );
        } else if response.hovered() {
            painter.rect_filled(
                highlight,
                control.radius_small,
                style::color(colors.surface_alt),
            );
        }
        let glyph = egui::pos2(
            highlight.left() + control.space_xs + entry.depth as f32 * control.space_lg,
            rect.center().y,
        );
        let stroke = Stroke::new(control.border_width, style::color(colors.text_secondary));
        if entry.dir {
            chevron_icon(painter, glyph, entry.expanded, stroke);
        } else {
            page_icon(painter, glyph, stroke);
        }
        let name = entry
            .path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        let text = Rect::from_min_max(
            egui::pos2(glyph.x + control.space_lg, rect.top()),
            egui::pos2(highlight.right() - control.space_xs, rect.bottom()),
        );
        let mut cell = ui.new_child(
            UiBuilder::new()
                .id_salt(&entry.path)
                .max_rect(text)
                .layout(Layout::left_to_right(Align::Center)),
        );
        cell.add(egui::Label::new(name).truncate());
    }
    response
}

/// One outline row: a dot and the heading, indented by its level.
fn outline_row(ui: &mut Ui, heading: &Heading, tokens: &Tokens, active: bool) -> Response {
    let (control, colors) = (&tokens.control, &tokens.colors);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control.hit_min),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if active || response.hovered() {
            let highlight = Rect::from_min_max(
                egui::pos2(rect.left() + control.space_xs, rect.top()),
                egui::pos2(rect.right() - control.space_xs, rect.bottom()),
            );
            painter.rect_filled(
                highlight,
                control.radius_small,
                style::color(if active {
                    colors.accent_soft
                } else {
                    colors.surface_alt
                }),
            );
        }
        let indent = usize::from(heading.level.saturating_sub(1)) as f32;
        let dot = egui::pos2(
            rect.left() + control.space_md + indent * control.space_lg,
            rect.center().y,
        );
        painter.circle_filled(
            dot,
            control.border_width,
            style::color(if active {
                colors.accent
            } else if heading.level == 1 {
                colors.text_secondary
            } else {
                colors.text_tertiary
            }),
        );
        let text = Rect::from_min_max(
            egui::pos2(dot.x + control.space_sm, rect.top()),
            egui::pos2(rect.right() - control.space_xs, rect.bottom()),
        );
        let mut cell = ui.new_child(
            UiBuilder::new()
                .id_salt(("outline", heading.line))
                .max_rect(text)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let label = if active {
            RichText::new(heading.title.as_str()).color(style::color(colors.accent_text))
        } else if heading.level == 1 {
            RichText::new(heading.title.as_str())
        } else {
            RichText::new(heading.title.as_str()).color(style::color(colors.text_secondary))
        };
        cell.add(egui::Label::new(label).truncate());
    }
    response
}

impl eframe::App for Shell {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Remembered for the next run; a maximized window's size is not one
        // to restore.
        if let Some(rect) = ctx.input(|input| input.viewport().inner_rect) {
            let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
            if !maximized {
                self.window_size = rect.size();
            }
        }
        // Unsaved buffers are written to the recovery folder now and then, so
        // a crash does not lose them; a clean run clears it again.
        if self.backup_at.elapsed() > std::time::Duration::from_secs(5) {
            self.backup_at = std::time::Instant::now();
            let dir = recovery_root();
            if self.recovered.is_empty() && (self.tabs.iter().any(Tab::is_dirty) || dir.exists()) {
                let _ = tabs::backup(&dir, &self.tabs);
            }
        }
        self.sync_theme(ctx);
        self.close_request(ctx);
        if self.prompt.is_some() && self.prompted().is_none() {
            self.resolve_prompt(ctx);
        }
        self.check_external_change(ctx);
        self.shortcuts(ctx);
        if self.focus && ctx.input(|input| input.focused) {
            if let Some(tab) = self.active_tab() {
                let id = editor::edit_id(tab.id);
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
            self.focus = false;
        }

        let tokens = self.tokens();
        self.dropped_files(ctx, &tokens);
        let (colors, control, layout) = (&tokens.colors, &tokens.control, &tokens.layout);
        let border = Stroke::new(control.border_width, style::color(colors.border));

        egui::TopBottomPanel::top("menubar")
            .exact_height(layout.menubar_height)
            .frame(egui::Frame::none().fill(style::color(colors.surface)))
            .show(ctx, |ui| {
                bottom_rule(ui, border);
                let rect = ui.max_rect();
                let mut bar = ui.new_child(
                    UiBuilder::new()
                        .id_salt("menu items")
                        .max_rect(Rect::from_min_max(
                            egui::pos2(rect.left() + control.space_sm, rect.top()),
                            rect.max,
                        ))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                egui::menu::bar(&mut bar, |ui| self.menu_bar(ui));
            });

        egui::TopBottomPanel::top("tab row")
            .exact_height(layout.tab_height)
            .frame(egui::Frame::none().fill(style::color(colors.bg)))
            .show(ctx, |ui| {
                self.tab_row(ui, &tokens);
                bottom_rule(ui, border);
            });

        egui::TopBottomPanel::bottom("footer")
            .exact_height(layout.statusbar_height)
            .frame(egui::Frame::none().fill(style::color(colors.surface)))
            .show(ctx, |ui| {
                top_rule(ui, border);
                self.footer(ui, &tokens);
            });

        if self.sidebar_visible {
            let panel = egui::SidePanel::left("sidebar")
                .default_width(layout.sidebar_width)
                .width_range(layout.sidebar_min_width..=layout.sidebar_max_width)
                .frame(egui::Frame::none().fill(style::color(colors.surface)))
                .show(ctx, |ui| self.sidebar(ui, &tokens));
            self.sidebar_width = panel.response.rect.width();
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(style::color(colors.bg)))
            .show(ctx, |ui| self.content(ui, &tokens));

        self.dialogs(ctx, &tokens);
        self.palette(ctx, &tokens);
        self.sync_title(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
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
        if self.recovered.is_empty() {
            let _ = std::fs::remove_dir_all(recovery_root());
        }
    }
}
