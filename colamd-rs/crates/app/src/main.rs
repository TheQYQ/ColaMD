//! ColaMD desktop application — Rust rewrite (iced + cosmic-text).

mod i18n;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use i18n::{Lang, strings};

use colamd_config::Preferences;
use colamd_document::history::{HistoryEntry, VersionHistory};
use colamd_document::outline::outline;
use colamd_editor::{
    Action, Content, EditorTheme, EditorWidget, History, SearchMatch, SearchOptions, find_all,
    replace_all, step,
};
use colamd_fs::{
    FileWatcher, atomic_write, create_dir, create_file, delete_path, encode_text, read_text_file,
    rename_path, reveal_in_explorer,
};
use colamd_markdown::export::to_html_document;
use colamd_theme::Theme;
use iced::advanced::text::editor::{Cursor, Edit, Editor as _, Position};
use iced::advanced::widget::Id;
use iced::keyboard::{self};
use iced::widget::{
    button, column, container, mouse_area, row, scrollable, stack, text, text_input,
};
use iced::{Color, Element, Length, Padding, Point, Size, Subscription, Task, clipboard, window};

/// Height reserved for the menu bar row.
const MENU_BAR_HEIGHT: f32 = 27.0;

/// Id of the inline tree rename/create field, so it can grab focus.
const TREE_INPUT_ID: Id = Id::new("tree-edit-input");

/// Id of the command palette input, so it can grab focus when opened.
const PALETTE_INPUT_ID: Id = Id::new("palette-input");

pub fn main() -> iced::Result {
    init_logging();
    let icon = iced::window::icon::from_file(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/icons/icon.png"
    ))
    .ok();

    iced::application(init_app, update, view)
        .title(App::title)
        .transparent(false)
        .window(iced::window::Settings {
            icon,
            // The window close button asks about unsaved tabs first.
            exit_on_close_request: false,
            ..Default::default()
        })
        .subscription(subscription)
        .run()
}

/// Appends a session marker and panic messages to a log file next to the
/// preferences, so a crash leaves a trace the user can hand over.
fn init_logging() {
    use std::io::Write as _;

    let Some(dir) = colamd_config::config_path()
        .and_then(|path| path.parent().map(|parent| parent.join("logs")))
    else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let log_path = dir.join("colamd.log");
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    else {
        return;
    };
    let _ = writeln!(file, "--- colamd {} started", env!("CARGO_PKG_VERSION"));
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(file, "panic: {info}");
        }
        eprintln!("panic: {info}");
    }));
}

/// Boots the app, honouring an optional file or folder argument.
fn init_app() -> App {
    let mut app = App::default();
    let Some(arg) = std::env::args_os().nth(1) else {
        return app;
    };
    let path = PathBuf::from(arg);
    if path.is_dir() {
        app.expanded_dirs.insert(path.clone());
        app.sidebar_root = Some(path);
        app.refresh_tree();
    } else if path.is_file() {
        open_file(&mut app, path);
    }
    app
}

// ── State ──────────────────────────────────────────────────────────────

struct Tab {
    content: Content,
    history: History,
    file_path: Option<PathBuf>,
    encoding: Option<&'static encoding_rs::Encoding>,
    had_bom: bool,
    dirty: bool,
    watcher: Option<FileWatcher>,
}

impl Tab {
    fn new() -> Self {
        Self {
            content: Content::new(""),
            history: History::new(),
            file_path: None,
            encoding: None,
            had_bom: false,
            dirty: false,
            watcher: None,
        }
    }

    fn title(&self, lang: Lang) -> String {
        self.file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| strings(lang).untitled.into())
    }
}

struct App {
    tabs: Vec<Tab>,
    active_tab: usize,
    sidebar_visible: bool,
    sidebar_root: Option<PathBuf>,
    sidebar_entries: Vec<TreeEntry>,
    expanded_dirs: BTreeSet<PathBuf>,
    active_menu: Option<MenuId>,
    show_about: bool,
    search_query: String,
    search_visible: bool,
    search_replace: String,
    search_matches: Vec<SearchMatch>,
    search_current: Option<usize>,
    search_case: bool,
    show_command_palette: bool,
    command_input: String,
    theme: Theme,
    show_settings: bool,
    font_size: f32,
    line_height: f32,
    lang: Lang,
    pending: Option<PendingAction>,
    conflict: Option<PathBuf>,
    recent: Vec<PathBuf>,
    source_mode: bool,
    history: VersionHistory,
    history_entries: Vec<HistoryEntry>,
    show_history: bool,
    tree_menu: Option<PathBuf>,
    tree_edit: Option<TreeEdit>,
    tree_delete: Option<PathBuf>,
    pointer: Point,
    window_size: Size,
    editor_menu: bool,
}

/// What the unsaved-changes prompt will do once the user decides.
#[derive(Debug, Clone)]
enum PendingAction {
    CloseTab(usize),
    OpenFile(PathBuf),
    CloseWindow(window::Id),
    DeletePath(PathBuf),
}

/// An in-progress rename or file/folder creation in the sidebar tree.
#[derive(Debug, Clone)]
enum TreeEdit {
    NewFile { dir: PathBuf, name: String },
    NewFolder { dir: PathBuf, name: String },
    Rename { path: PathBuf, name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuId {
    File,
    Edit,
    View,
    Help,
}

impl MenuId {
    fn label(self, lang: Lang) -> &'static str {
        let s = strings(lang);
        match self {
            MenuId::File => s.menu_file,
            MenuId::Edit => s.menu_edit,
            MenuId::View => s.menu_view,
            MenuId::Help => s.menu_help,
        }
    }
}

impl Default for App {
    fn default() -> Self {
        let has_saved_prefs = colamd_config::config_path().is_some_and(|p| p.exists());
        let prefs = colamd_config::load();
        let theme = Theme::presets()
            .iter()
            .find(|t| t.name == prefs.theme)
            .cloned()
            .unwrap_or_else(Theme::light);
        // A saved choice wins; on the very first run fall back to the locale.
        let lang = if has_saved_prefs {
            if prefs.lang == "zh" {
                Lang::Zh
            } else {
                Lang::En
            }
        } else {
            default_lang()
        };
        Self {
            tabs: vec![Tab::new()],
            active_tab: 0,
            sidebar_visible: prefs.sidebar_visible,
            sidebar_root: None,
            sidebar_entries: Vec::new(),
            expanded_dirs: BTreeSet::new(),
            active_menu: None,
            show_about: false,
            search_query: String::new(),
            search_visible: false,
            search_replace: String::new(),
            search_matches: Vec::new(),
            search_current: None,
            search_case: false,
            show_command_palette: false,
            command_input: String::new(),
            theme,
            show_settings: false,
            font_size: prefs.font_size.clamp(8.0, 32.0),
            line_height: prefs.line_height.clamp(1.0, 3.0),
            lang,
            pending: None,
            conflict: None,
            recent: prefs
                .recent_files
                .iter()
                .map(PathBuf::from)
                .filter(|p| p.exists())
                .collect(),
            source_mode: false,
            history: VersionHistory::new(&history_root()),
            history_entries: Vec::new(),
            show_history: false,
            tree_menu: None,
            tree_edit: None,
            tree_delete: None,
            pointer: Point::ORIGIN,
            window_size: Size::new(1040.0, 807.0),
            editor_menu: false,
        }
    }
}

/// Writes the user-visible settings back to disk (best effort).
fn persist(app: &App) {
    let lang = match app.lang {
        Lang::En => "en",
        Lang::Zh => "zh",
    };
    colamd_config::save(&Preferences {
        theme: app.theme.name.to_string(),
        font_size: app.font_size,
        line_height: app.line_height,
        lang: lang.to_string(),
        sidebar_visible: app.sidebar_visible,
        recent_files: app
            .recent
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
    });
}

/// Moves `path` to the front of the recent files list (deduplicated, capped).
fn remember_recent(app: &mut App, path: &Path) {
    let path = path.to_path_buf();
    app.recent.retain(|p| p != &path);
    app.recent.insert(0, path);
    app.recent.truncate(10);
    persist(app);
}

/// Root of the per-document version history, next to the preferences.
fn history_root() -> PathBuf {
    colamd_config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("history")))
        .unwrap_or_else(|| PathBuf::from("history"))
}

/// Picks the initial UI language from the environment locale (Chinese when it
/// mentions `zh`, English otherwise). The selector in Settings overrides it.
fn default_lang() -> Lang {
    let locale = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default()
        .to_lowercase();
    if locale.contains("zh") {
        Lang::Zh
    } else {
        Lang::En
    }
}

impl App {
    fn title(&self) -> String {
        let name = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.title(self.lang))
            .unwrap_or_else(|| strings(self.lang).untitled.into());
        let mark = self
            .tabs
            .get(self.active_tab)
            .map(|t| if t.dirty { " *" } else { "" })
            .unwrap_or("");
        format!("ColaMD — {name}{mark}")
    }

    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }

    fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active_tab)
    }

    /// Rebuilds the flattened sidebar tree from the root and the expanded set.
    fn refresh_tree(&mut self) {
        self.sidebar_entries.clear();
        if let Some(root) = self.sidebar_root.clone() {
            walk_tree(&root, 0, &self.expanded_dirs, &mut self.sidebar_entries);
        }
    }

    /// Every file of the sidebar tree, in display order.
    fn tree_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.sidebar_entries
            .iter()
            .filter(|e| !e.is_dir)
            .map(|e| &e.path)
    }
}

/// One row of the sidebar tree, already flattened for rendering.
#[derive(Debug, Clone)]
struct TreeEntry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    depth: usize,
    expanded: bool,
}

// ── Messages ───────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum Message {
    Edit(Action),
    Undo,
    Redo,
    OpenFile,
    OpenRecent(PathBuf),
    ClearRecent,
    SaveFile,
    SaveFileAs,
    ExportHtml,
    CheckExternalChange,
    CloseRequested(window::Id),
    ToggleSidebar,
    ToggleSearch,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleSourceMode,
    ToggleHistory,
    RestoreHistory(String),
    ToggleMenu(MenuId),
    CloseMenu,
    OpenFolder,
    OpenSidebarFile(PathBuf),
    SidebarToggleDir(PathBuf),
    GotoLine(usize),
    About,
    CloseAbout,
    SearchInput(String),
    ReplaceInput(String),
    SearchNext,
    SearchPrev,
    SearchReplace,
    SearchReplaceAll,
    ToggleSearchCase,
    NewFile,
    CloseTab,
    SwitchTab(usize),
    CloseTabByIndex(usize),
    ToggleCommandPalette,
    CommandInput(String),
    PaletteSubmit,
    SetTheme(usize),
    ToggleSettings,
    CloseSettings,
    SetFontSize(f32),
    SetLineHeight(f32),
    SetLang(Lang),
    UnsavedSave,
    UnsavedDiscard,
    UnsavedCancel,
    ConflictReload,
    ConflictKeep,
    DroppedFile(PathBuf),
    OpenLink(String),
    TreeContext(PathBuf),
    TreeNewFile(PathBuf),
    TreeNewFolder(PathBuf),
    TreeRename(PathBuf),
    TreeDelete(PathBuf),
    TreeReveal(PathBuf),
    TreeEditInput(String),
    TreeEditCommit,
    TreeEditCancel,
    TreeDeleteConfirm,
    TreeDeleteCancel,
    PointerMoved(Point),
    WindowResized(Size),
    EditorContextMenu,
    CtxCut,
    CtxCopy,
    CtxPaste,
    CtxPasteText(Option<String>),
    CtxSelectAll,
}

// ── Update ─────────────────────────────────────────────────────────────

fn update(app: &mut App, message: Message) -> Task<Message> {
    // Any interaction outside the menu bar dismisses an open dropdown. Neither
    // the background file-change poll nor pointer motion is an interaction:
    // the whole window reports PointerMoved, which would otherwise close a
    // dropdown before the pointer reaches its items.
    if !matches!(
        message,
        Message::ToggleMenu(_)
            | Message::PointerMoved(_)
            | Message::CloseMenu
            | Message::CheckExternalChange
    ) {
        app.active_menu = None;
    }
    // The editor context menu survives pointer motion (it is placed at the
    // pointer) but any other interaction dismisses it.
    if !matches!(
        message,
        Message::PointerMoved(_) | Message::EditorContextMenu | Message::CheckExternalChange
    ) {
        app.editor_menu = false;
    }

    match message {
        Message::Edit(action) => {
            let Some(t) = app.tab_mut() else {
                return Task::none();
            };
            if action.is_edit() {
                let snap = t.content.snapshot();
                t.history.record(snap);
                t.dirty = true;
            }
            t.content.perform(action);
        }
        Message::Undo => {
            let Some(t) = app.tab_mut() else {
                return Task::none();
            };
            let cur = t.content.snapshot();
            if let Some(s) = t.history.undo(cur) {
                t.content.restore(&s);
                t.dirty = true;
            }
        }
        Message::Redo => {
            let Some(t) = app.tab_mut() else {
                return Task::none();
            };
            let cur = t.content.snapshot();
            if let Some(s) = t.history.redo(cur) {
                t.content.restore(&s);
                t.dirty = true;
            }
        }
        Message::OpenFile => {
            app.active_menu = None;
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("Markdown", &["md", "markdown", "txt"])
                .pick_file()
            {
                open_file(app, p);
            }
        }
        Message::OpenRecent(path) => {
            app.active_menu = None;
            if path.exists() {
                open_file(app, path);
            } else {
                app.recent.retain(|p| p != &path);
                persist(app);
            }
        }
        Message::ClearRecent => {
            app.recent.clear();
            persist(app);
        }
        Message::ZoomIn => {
            app.font_size = (app.font_size + 1.0).clamp(8.0, 32.0);
            persist(app);
        }
        Message::ZoomOut => {
            app.font_size = (app.font_size - 1.0).clamp(8.0, 32.0);
            persist(app);
        }
        Message::ZoomReset => {
            app.font_size = 14.0;
            persist(app);
        }
        Message::ToggleSourceMode => app.source_mode = !app.source_mode,
        Message::ToggleHistory => {
            app.show_history = !app.show_history;
            if app.show_history {
                app.history_entries = app
                    .tab()
                    .and_then(|t| t.file_path.clone())
                    .map(|path| app.history.list(&path))
                    .unwrap_or_default();
            }
        }
        Message::RestoreHistory(id) => {
            let Some(path) = app.tab().and_then(|t| t.file_path.clone()) else {
                return Task::none();
            };
            let Ok(text) = app.history.read(&path, &id) else {
                return Task::none();
            };
            let current = app.tab().map(|t| t.content.text()).unwrap_or_default();
            let _ = app.history.record(&path, &current, Some("before restore"));
            let Some(t) = app.tab_mut() else {
                return Task::none();
            };
            t.content = Content::new(&text);
            t.dirty = true;
            let snap = t.content.snapshot();
            t.history.record(snap);
            app.history_entries = app.history.list(&path);
        }
        Message::NewFile => {
            app.active_menu = None;
            app.tabs.push(Tab::new());
            app.active_tab = app.tabs.len() - 1;
        }
        Message::CloseTab => {
            app.active_menu = None;
            close_tab(app, app.active_tab);
        }
        Message::CloseTabByIndex(i) => {
            close_tab(app, i);
        }
        Message::SwitchTab(i) => {
            if i < app.tabs.len() {
                app.active_tab = i;
            }
        }
        Message::SaveFile => {
            app.active_menu = None;
            let path = app.tab().and_then(|t| t.file_path.clone());
            if let Some(p) = path {
                save_file(app, p);
            } else if let Some(p) = rfd::FileDialog::new()
                .add_filter("Markdown", &["md"])
                .set_file_name("untitled.md")
                .save_file()
            {
                save_file(app, p);
            }
        }
        Message::SaveFileAs => {
            app.active_menu = None;
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("Markdown", &["md"])
                .save_file()
            {
                save_file(app, p);
            }
        }
        Message::ExportHtml => {
            app.active_menu = None;
            let Some(t) = app.tab() else {
                return Task::none();
            };
            let title = t.title(app.lang);
            let html = to_html_document(&t.content.text(), &title);
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("HTML", &["html"])
                .set_file_name(format!("{title}.html"))
                .save_file()
            {
                let _ = atomic_write(&p, html.as_bytes());
            }
        }
        Message::CheckExternalChange => {
            let changed = app.tab_mut().and_then(|t| {
                let modified = t.watcher.as_mut().is_some_and(|w| w.check_modified());
                modified.then(|| (t.file_path.clone(), t.dirty))
            });
            match changed {
                Some((Some(p), false)) => {
                    if let Some(t) = app.tab_mut() {
                        drop(t.watcher.take());
                    }
                    open_file_now(app, p);
                }
                // Never let the watcher throw away unsaved edits silently.
                Some((Some(p), true)) => app.conflict = Some(p),
                _ => {}
            }
        }
        Message::ToggleSidebar => {
            app.sidebar_visible = !app.sidebar_visible;
            app.active_menu = None;
            persist(app);
        }
        Message::ToggleSearch => {
            app.search_visible = !app.search_visible;
            app.active_menu = None;
            if app.search_visible {
                refresh_matches(app);
                return iced::widget::operation::focus(SEARCH_INPUT_ID);
            }
        }
        Message::ToggleMenu(id) => {
            app.active_menu = if app.active_menu == Some(id) {
                None
            } else {
                Some(id)
            };
        }
        Message::CloseMenu => {
            // Escape closes the search bar once nothing else is floating.
            if app.active_menu.is_none()
                && app.pending.is_none()
                && app.conflict.is_none()
                && app.search_visible
            {
                app.search_visible = false;
                app.search_matches.clear();
                app.search_current = None;
            }
            app.active_menu = None;
            app.pending = None;
            app.conflict = None;
            app.tree_menu = None;
            app.tree_edit = None;
            app.editor_menu = false;
        }
        Message::OpenFolder => {
            app.active_menu = None;
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                app.expanded_dirs.clear();
                app.expanded_dirs.insert(dir.clone());
                app.sidebar_root = Some(dir);
                app.refresh_tree();
            }
        }
        Message::SidebarToggleDir(path) => {
            if !app.expanded_dirs.remove(&path) {
                app.expanded_dirs.insert(path);
            }
            app.refresh_tree();
        }
        Message::GotoLine(line) => {
            if let Some(t) = app.tab_mut() {
                t.content.move_to(Cursor {
                    position: Position { line, column: 0 },
                    selection: None,
                });
            }
        }
        Message::OpenSidebarFile(p) => open_file(app, p),
        Message::About => {
            app.active_menu = None;
            app.show_about = true;
        }
        Message::CloseAbout => app.show_about = false,
        Message::SearchInput(q) => {
            app.search_query = q;
            refresh_matches(app);
        }
        Message::ReplaceInput(r) => app.search_replace = r,
        Message::SearchNext => step_match(app, true),
        Message::SearchPrev => step_match(app, false),
        Message::ToggleSearchCase => {
            app.search_case = !app.search_case;
            refresh_matches(app);
        }
        Message::SearchReplace => {
            let Some(i) = app.search_current else {
                return Task::none();
            };
            let Some(m) = app.search_matches.get(i).copied() else {
                return Task::none();
            };
            let replacement = app.search_replace.clone();
            let Some(t) = app.tab_mut() else {
                return Task::none();
            };
            select_range(&mut t.content, m.start, m.end);
            let action = Action::Edit(Edit::Paste(Arc::new(replacement)));
            let snap = t.content.snapshot();
            t.history.record(snap);
            t.dirty = true;
            t.content.perform(action);
            refresh_matches(app);
        }
        Message::SearchReplaceAll => {
            let text = app.tab().map(|t| t.content.text()).unwrap_or_default();
            let mut replaced = text;
            let count = replace_all(&mut replaced, &app.search_matches, &app.search_replace);
            if count > 0
                && let Some(t) = app.tab_mut()
            {
                t.content = Content::new(&replaced);
                let snap = t.content.snapshot();
                t.history.record(snap);
                t.dirty = true;
            }
            refresh_matches(app);
        }
        Message::ToggleCommandPalette => {
            app.show_command_palette = !app.show_command_palette;
            app.command_input.clear();
            if app.show_command_palette {
                return iced::widget::operation::focus(PALETTE_INPUT_ID);
            }
        }
        Message::CommandInput(q) => app.command_input = q,
        Message::PaletteSubmit => {
            if let Some((_, msg)) = palette_results(app).into_iter().next() {
                app.show_command_palette = false;
                return update(app, msg);
            }
        }
        Message::SetTheme(i) => {
            app.active_menu = None;
            if let Some(t) = Theme::presets().get(i) {
                app.theme = t.clone();
            }
            persist(app);
        }
        Message::ToggleSettings => {
            app.active_menu = None;
            app.show_settings = !app.show_settings;
        }
        Message::CloseSettings => app.show_settings = false,
        Message::SetFontSize(size) => {
            app.font_size = size.clamp(8.0, 32.0);
            persist(app);
        }
        Message::SetLineHeight(height) => {
            app.line_height = height.clamp(1.0, 3.0);
            persist(app);
        }
        Message::SetLang(lang) => {
            app.lang = lang;
            persist(app);
        }
        Message::UnsavedSave => {
            let Some(pending) = app.pending.clone() else {
                return Task::none();
            };
            let Some(index) = pending_tab(app) else {
                return Task::none();
            };
            let path = app.tabs.get(index).and_then(|t| t.file_path.clone());
            let path = match path {
                Some(p) => Some(p),
                None => rfd::FileDialog::new()
                    .add_filter("Markdown", &["md"])
                    .set_file_name("untitled.md")
                    .save_file(),
            };
            // A cancelled file dialog keeps the prompt open.
            let Some(p) = path else {
                return Task::none();
            };
            save_tab(app, index, p);
            if app.tabs.get(index).is_some_and(|t| t.dirty) {
                return Task::none();
            }
            match pending {
                PendingAction::CloseTab(i) => {
                    app.pending = None;
                    do_close_tab(app, i);
                }
                PendingAction::OpenFile(p) => {
                    app.pending = None;
                    open_file_now(app, p);
                }
                PendingAction::CloseWindow(id) => {
                    // Keep prompting until every modified tab is resolved.
                    if app.tabs.iter().all(|t| !t.dirty) {
                        app.pending = None;
                        return window::close(id);
                    }
                }
                PendingAction::DeletePath(p) => {
                    app.pending = None;
                    do_delete(app, p);
                }
            }
        }
        Message::UnsavedDiscard => {
            let Some(pending) = app.pending.clone() else {
                return Task::none();
            };
            match pending {
                PendingAction::CloseTab(i) => {
                    app.pending = None;
                    do_close_tab(app, i);
                }
                PendingAction::OpenFile(p) => {
                    app.pending = None;
                    open_file_now(app, p);
                }
                PendingAction::CloseWindow(id) => {
                    if let Some(i) = pending_tab(app) {
                        app.tabs[i].dirty = false;
                    }
                    if app.tabs.iter().all(|t| !t.dirty) {
                        app.pending = None;
                        return window::close(id);
                    }
                }
                PendingAction::DeletePath(p) => {
                    app.pending = None;
                    do_delete(app, p);
                }
            }
        }
        Message::UnsavedCancel => app.pending = None,
        Message::CloseRequested(id) => {
            if app.tabs.iter().any(|t| t.dirty) {
                app.pending = Some(PendingAction::CloseWindow(id));
            } else {
                return window::close(id);
            }
        }
        Message::ConflictReload => {
            if let Some(p) = app.conflict.take() {
                if let Some(t) = app.tab_mut() {
                    drop(t.watcher.take());
                }
                open_file_now(app, p);
            }
        }
        Message::ConflictKeep => {
            // Re-arm the watcher so the same change does not prompt again.
            if let Some(p) = app.conflict.take()
                && let Some(t) = app.tab_mut()
            {
                t.watcher = FileWatcher::new(&p).ok();
            }
        }
        Message::DroppedFile(path) => {
            if path.is_dir() {
                app.expanded_dirs.clear();
                app.expanded_dirs.insert(path.clone());
                app.sidebar_root = Some(path);
                app.refresh_tree();
            } else {
                open_file(app, path);
            }
        }
        Message::OpenLink(url) => open_url(&url),
        Message::TreeContext(p) => {
            app.tree_menu = if app.tree_menu.as_deref() == Some(p.as_path()) {
                None
            } else {
                Some(p)
            };
            app.tree_edit = None;
        }
        Message::TreeNewFile(dir) => {
            app.tree_menu = None;
            app.tree_edit = Some(TreeEdit::NewFile {
                dir,
                name: "untitled.md".to_string(),
            });
            return iced::widget::operation::focus(TREE_INPUT_ID);
        }
        Message::TreeNewFolder(dir) => {
            app.tree_menu = None;
            app.tree_edit = Some(TreeEdit::NewFolder {
                dir,
                name: "new-folder".to_string(),
            });
            return iced::widget::operation::focus(TREE_INPUT_ID);
        }
        Message::TreeRename(path) => {
            app.tree_menu = None;
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            app.tree_edit = Some(TreeEdit::Rename { path, name });
            return iced::widget::operation::focus(TREE_INPUT_ID);
        }
        Message::TreeDelete(path) => {
            app.tree_menu = None;
            if app
                .tabs
                .iter()
                .any(|t| t.dirty && t.file_path.as_deref() == Some(path.as_path()))
            {
                app.pending = Some(PendingAction::DeletePath(path));
            } else {
                app.tree_delete = Some(path);
            }
        }
        Message::TreeReveal(path) => {
            app.tree_menu = None;
            if let Err(e) = reveal_in_explorer(&path) {
                eprintln!("reveal {}: {e}", path.display());
            }
        }
        Message::TreeEditInput(value) => {
            if let Some(edit) = &mut app.tree_edit {
                match edit {
                    TreeEdit::NewFile { name, .. }
                    | TreeEdit::NewFolder { name, .. }
                    | TreeEdit::Rename { name, .. } => *name = value,
                }
            }
        }
        Message::TreeEditCommit => {
            if let Some(edit) = app.tree_edit.take() {
                match edit {
                    TreeEdit::NewFile { dir, name } => {
                        let path = dir.join(name.trim());
                        match create_file(&path) {
                            Ok(()) => {
                                app.refresh_tree();
                                open_file(app, path);
                            }
                            Err(e) => eprintln!("create file {}: {e}", path.display()),
                        }
                    }
                    TreeEdit::NewFolder { dir, name } => {
                        let path = dir.join(name.trim());
                        if let Err(e) = create_dir(&path) {
                            eprintln!("create dir {}: {e}", path.display());
                        }
                        app.refresh_tree();
                    }
                    TreeEdit::Rename { path, name } => {
                        let name = name.trim();
                        if !name.is_empty()
                            && let Some(parent) = path.parent()
                        {
                            let to = parent.join(name);
                            if to != path {
                                match rename_path(&path, &to) {
                                    Ok(()) => rename_open_tab(app, &path, &to),
                                    Err(e) => eprintln!("rename {}: {e}", path.display()),
                                }
                            }
                        }
                        app.refresh_tree();
                    }
                }
            }
        }
        Message::TreeEditCancel => app.tree_edit = None,
        Message::TreeDeleteConfirm => {
            if let Some(path) = app.tree_delete.take() {
                do_delete(app, path);
            }
        }
        Message::TreeDeleteCancel => app.tree_delete = None,
        Message::PointerMoved(p) => app.pointer = p,
        Message::WindowResized(size) => app.window_size = size,
        Message::EditorContextMenu => app.editor_menu = true,
        Message::CtxCopy => {
            if let Some(text) = app.tab().and_then(|tab| tab.content.editor().copy()) {
                return clipboard::write(text);
            }
        }
        Message::CtxCut => {
            if let Some(text) = app.tab().and_then(|tab| tab.content.editor().copy()) {
                let delete = update(app, Message::Edit(Action::Edit(Edit::Backspace)));
                return Task::batch([clipboard::write(text), delete]);
            }
        }
        Message::CtxPaste => return clipboard::read().map(Message::CtxPasteText),
        Message::CtxPasteText(Some(text)) => {
            return update(
                app,
                Message::Edit(Action::Edit(Edit::Paste(Arc::new(text)))),
            );
        }
        Message::CtxPasteText(None) => {}
        Message::CtxSelectAll => {
            if let Some(tab) = app.tab_mut() {
                let len = tab.content.text().len();
                select_range(&mut tab.content, 0, len);
            }
        }
    }
    Task::none()
}

/// Asks before closing a tab with unsaved edits.
fn close_tab(app: &mut App, index: usize) {
    if app.tabs.get(index).is_some_and(|t| t.dirty) {
        app.pending = Some(PendingAction::CloseTab(index));
        return;
    }
    do_close_tab(app, index);
}

fn do_close_tab(app: &mut App, index: usize) {
    if index >= app.tabs.len() {
        return;
    }
    app.tabs.remove(index);
    // Closing the last tab leaves no tabs at all; the editor area then shows
    // the empty state instead of silently resetting the document.
    if app.active_tab > index {
        app.active_tab -= 1;
    } else if app.active_tab >= app.tabs.len() {
        app.active_tab = app.tabs.len().saturating_sub(1);
    }
}

/// Deletes a file or folder from the tree and forgets any tab or recent entry
/// that pointed at it.
fn do_delete(app: &mut App, path: PathBuf) {
    if let Err(e) = delete_path(&path) {
        eprintln!("delete {}: {e}", path.display());
        return;
    }
    if let Some(i) = app
        .tabs
        .iter()
        .position(|t| t.file_path.as_deref() == Some(path.as_path()))
    {
        do_close_tab(app, i);
    }
    app.recent.retain(|r| r != &path);
    persist(app);
    app.refresh_tree();
}

/// Keeps an open tab, the recent list and the watcher in sync after a rename.
fn rename_open_tab(app: &mut App, from: &Path, to: &Path) {
    for tab in &mut app.tabs {
        if tab.file_path.as_deref() == Some(from) {
            tab.file_path = Some(to.to_path_buf());
            tab.watcher = FileWatcher::new(to).ok();
        }
    }
    for recent in &mut app.recent {
        if recent == from {
            *recent = to.to_path_buf();
        }
    }
    persist(app);
}

/// Opens a link with the platform's default handler.
fn open_url(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:")) {
        return;
    }
    let result = if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/c", "start", "", url])
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if let Err(e) = result {
        eprintln!("open {url}: {e}");
    }
}

/// Opens a file, asking first when it would replace a modified tab.
fn open_file(app: &mut App, path: PathBuf) {
    // Reuse the tab that already shows this file instead of duplicating it.
    if let Some(i) = app
        .tabs
        .iter()
        .position(|t| t.file_path.as_deref() == Some(path.as_path()))
    {
        app.active_tab = i;
        return;
    }
    if app.tab().is_some_and(|t| t.dirty) {
        app.pending = Some(PendingAction::OpenFile(path));
        return;
    }
    open_file_now(app, path);
}

fn open_file_now(app: &mut App, path: PathBuf) {
    if let Ok(d) = read_text_file(&path) {
        if app.tabs.is_empty() {
            app.tabs.push(Tab::new());
            app.active_tab = 0;
        }
        let Some(t) = app.tab_mut() else { return };
        t.content = Content::new(&d.text);
        t.history.clear();
        t.encoding = Some(d.encoding);
        t.had_bom = d.had_bom;
        t.dirty = false;
        t.watcher = FileWatcher::new(&path).ok();
        t.file_path = Some(path.clone());
        remember_recent(app, &path);
    }
}

fn save_file(app: &mut App, path: PathBuf) {
    save_tab(app, app.active_tab, path);
}

fn save_tab(app: &mut App, index: usize, path: PathBuf) {
    let saved = {
        let Some(t) = app.tabs.get_mut(index) else {
            return;
        };
        let text = t.content.text();
        let enc = t.encoding.unwrap_or(encoding_rs::UTF_8);
        let bytes = encode_text(&text, enc, t.had_bom);
        if atomic_write(&path, &bytes).is_ok() {
            t.file_path = Some(path.clone());
            t.dirty = false;
            true
        } else {
            false
        }
    };
    if saved {
        remember_recent(app, &path);
        if let Some(t) = app.tabs.get(index) {
            let _ = app.history.record(&path, &t.content.text(), None);
            let _ = app.history.prune(&path, 50);
        }
    }
}

fn is_markdown(p: &Path) -> bool {
    p.extension()
        .map(|e| {
            let s = e.to_string_lossy().to_lowercase();
            s == "md" || s == "markdown" || s == "txt"
        })
        .unwrap_or(false)
}

/// Depth-first walk that only descends into expanded folders.
fn walk_tree(dir: &Path, depth: usize, expanded: &BTreeSet<PathBuf>, out: &mut Vec<TreeEntry>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
    // Folders first, then files, each alphabetically.
    items.sort_by_key(|p| {
        (
            !p.is_dir(),
            p.file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
        )
    });
    for path in items {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if path.is_dir() {
            let is_open = expanded.contains(&path);
            out.push(TreeEntry {
                path: path.clone(),
                name,
                is_dir: true,
                depth,
                expanded: is_open,
            });
            if is_open {
                walk_tree(&path, depth + 1, expanded, out);
            }
        } else if is_markdown(&path) {
            out.push(TreeEntry {
                path,
                name,
                is_dir: false,
                depth,
                expanded: false,
            });
        }
    }
}

// ── Subscription ───────────────────────────────────────────────────────

fn subscription(_app: &App) -> Subscription<Message> {
    let timer =
        iced::time::every(Duration::from_millis(1000)).map(|_| Message::CheckExternalChange);

    let keys = iced::event::listen_with(|event, _s, _w| {
        if let iced::event::Event::Keyboard(keyboard::Event::KeyPressed {
            key: k,
            modifiers: m,
            ..
        }) = &event
        {
            if m.command() {
                match k.as_ref() {
                    keyboard::Key::Character("z") if !m.shift() => return Some(Message::Undo),
                    keyboard::Key::Character("z") if m.shift() => return Some(Message::Redo),
                    keyboard::Key::Character("y") => return Some(Message::Redo),
                    keyboard::Key::Character("o") => return Some(Message::OpenFile),
                    keyboard::Key::Character("s") if m.shift() => return Some(Message::SaveFileAs),
                    keyboard::Key::Character("e") if m.shift() => return Some(Message::ExportHtml),
                    keyboard::Key::Character("s") => return Some(Message::SaveFile),
                    keyboard::Key::Character("n") => return Some(Message::NewFile),
                    keyboard::Key::Character("w") => return Some(Message::CloseTab),
                    keyboard::Key::Character("b") => return Some(Message::ToggleSidebar),
                    keyboard::Key::Character("f") => return Some(Message::ToggleSearch),
                    keyboard::Key::Character("=") | keyboard::Key::Character("+") => {
                        return Some(Message::ZoomIn);
                    }
                    keyboard::Key::Character("-") => return Some(Message::ZoomOut),
                    keyboard::Key::Character("0") => return Some(Message::ZoomReset),
                    keyboard::Key::Character("m") if m.shift() => {
                        return Some(Message::ToggleSourceMode);
                    }
                    keyboard::Key::Character("h") if m.shift() => {
                        return Some(Message::ToggleHistory);
                    }
                    keyboard::Key::Character("p") => return Some(Message::ToggleCommandPalette),
                    keyboard::Key::Character(",") => return Some(Message::ToggleSettings),
                    _ => {}
                }
            }
            if let keyboard::Key::Named(keyboard::key::Named::Escape) = k {
                return Some(Message::CloseMenu);
            }
        }
        None
    });

    let close = window::close_requests().map(Message::CloseRequested);

    // Dropping a file or folder on the window opens it.
    let drops = window::events().filter_map(|(_id, event)| match event {
        window::Event::FileDropped(path) => Some(Message::DroppedFile(path)),
        _ => None,
    });

    let resize = window::resize_events().map(|(_id, size)| Message::WindowResized(size));

    Subscription::batch(vec![timer, keys, close, drops, resize])
}

// ── View ───────────────────────────────────────────────────────────────

fn view(app: &App) -> Element<'_, Message> {
    let t = &app.theme;

    let sidebar: Element<_> = if app.sidebar_visible {
        view_sidebar(app)
    } else {
        container(text("")).width(Length::Shrink).into()
    };

    let editor: Element<_> = match app.tab() {
        Some(tab) => Element::new(
            mouse_area(Element::new(
                EditorWidget::new(&tab.content)
                    .on_edit(Message::Edit)
                    .on_link_click(Message::OpenLink)
                    .font_size(app.font_size)
                    .line_height(app.line_height)
                    .theme(editor_theme(t))
                    .source_mode(app.source_mode)
                    .highlights(if app.search_visible {
                        app.search_matches
                            .iter()
                            .map(|m| (m.start, m.end))
                            .collect()
                    } else {
                        Vec::new()
                    }),
            ))
            .on_right_press(Message::EditorContextMenu),
        ),
        None => view_empty_state(app),
    };

    let editor_col: Element<_> = column![view_tab_bar(app), editor]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    let body: Element<_> = row![sidebar, editor_col]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    let menu_bar = view_menu_bar(app);
    let status_bar = view_status_bar(app);

    // Apply chrome background to the entire chrome area.
    let chrome: Element<_> = container(column![menu_bar, body, status_bar].width(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_s| container::Style {
            background: Some(t.chrome_bg.into()),
            ..Default::default()
        })
        .into();
    // Track the pointer so the editor context menu can open where it was
    // pressed; motion events do not interfere with the widgets below.
    let chrome: Element<_> = mouse_area(chrome).on_move(Message::PointerMoved).into();

    // Every dialog and dropdown is a floating layer, so opening one never
    // squeezes the document.
    let mut layers = vec![chrome];
    if app.search_visible {
        layers.push(overlay_top(view_search_bar(app)));
    }
    if app.show_command_palette {
        layers.push(overlay_top(view_command_palette(app)));
    }
    if app.show_about {
        layers.push(overlay_center(view_about(app)));
    }
    if app.show_settings {
        layers.push(overlay_center(view_settings(app)));
    }
    if app.pending.is_some() {
        layers.push(overlay_center(view_unsaved_dialog(app)));
    }
    if app.conflict.is_some() {
        layers.push(overlay_center(view_conflict_dialog(app)));
    }
    if app.show_history {
        layers.push(overlay_center(view_history(app)));
    }
    if app.tree_delete.is_some() {
        layers.push(overlay_center(view_delete_dialog(app)));
    }
    if app.editor_menu {
        layers.push(view_editor_menu(app));
    }
    if let Some(id) = app.active_menu {
        layers.push(view_menu_dropdown(app, id));
    }

    stack(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Projects the app theme onto the editor's own color set.
fn editor_theme(t: &Theme) -> EditorTheme {
    EditorTheme {
        background: t.background,
        text: t.text,
        code_bg: t.code_bg,
        accent: t.accent,
        selection: t.selection,
        border: t.border,
        highlight: iced::Color::from_rgba(1.0, 0.82, 0.25, 0.4),
    }
}

/// Style for floating panels (command palette, search bar, settings, about).
fn panel_style(t: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_iced_theme| container::Style {
        text_color: Some(t.text),
        background: Some(t.background.into()),
        border: iced::Border {
            radius: 8.0.into(),
            color: t.border,
            width: 1.0,
        },
        ..Default::default()
    }
}

/// Style for text inputs, following the active theme.
fn input_style(t: &Theme) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style + '_ {
    move |_iced_theme, _status| text_input::Style {
        background: t.background.into(),
        border: iced::Border {
            radius: 4.0.into(),
            color: t.border,
            width: 1.0,
        },
        icon: t.text,
        placeholder: Color::from_rgba(t.text.r, t.text.g, t.text.b, 0.5),
        value: t.text,
        selection: t.selection,
    }
}

// ── Tab bar ────────────────────────────────────────────────────────────

fn view_tab_bar(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let mut bar = row![].spacing(1).padding([3, 6]);

    for (i, tab) in app.tabs.iter().enumerate() {
        let name = tab.title(app.lang);
        let mark = if tab.dirty { " ●" } else { "" };
        let is_active = i == app.active_tab;
        let label = format!(" {name}{mark} ");

        let txt_color = if is_active { t.accent } else { t.chrome_text };
        let bg_color = if is_active { t.background } else { t.chrome_bg };

        let close_btn = button(text("×").size(10).style(move |_| text::Style {
            color: Some(t.chrome_text),
        }))
        .on_press(Message::CloseTabByIndex(i))
        .padding([0, 3])
        .style(iced::widget::button::text);

        let tab_btn = button(
            row![
                text(label).size(12).style(move |_| text::Style {
                    color: Some(txt_color),
                }),
                close_btn
            ]
            .spacing(2),
        )
        .on_press(Message::SwitchTab(i))
        .padding([4, 10])
        .style(move |s, status| iced::widget::button::Style {
            background: Some(if is_active { bg_color } else { t.chrome_bg }.into()),
            text_color: t.chrome_text,
            border: iced::Border {
                radius: if is_active { 4.0.into() } else { 0.0.into() },
                ..Default::default()
            },
            ..iced::widget::button::text(s, status)
        });

        bar = bar.push(tab_btn);
    }

    bar = bar.push(
        button(text("+").size(14).style(move |_| text::Style {
            color: Some(t.chrome_text),
        }))
        .on_press(Message::NewFile)
        .padding([2, 10])
        .style(iced::widget::button::text),
    );

    container(bar)
        .width(Length::Fill)
        .style(move |_s| container::Style {
            background: Some(t.chrome_bg.into()),
            ..Default::default()
        })
        .into()
}

// ── Command palette ────────────────────────────────────────────────────

fn view_command_palette(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let mut results = column![].spacing(1);

    for (label, msg) in palette_results(app).into_iter().take(14) {
        results = results.push(
            button(text(format!("  {label}")).size(12))
                .on_press(msg)
                .width(Length::Fill)
                .style(iced::widget::button::text),
        );
    }

    container(
        column![
            text_input(s.palette_placeholder, &app.command_input)
                .id(PALETTE_INPUT_ID)
                .on_input(Message::CommandInput)
                .on_submit(Message::PaletteSubmit)
                .padding(6)
                .style(input_style(t)),
            scrollable(results).height(Length::Fixed(240.0)),
        ]
        .spacing(4)
        .padding(8),
    )
    .width(Length::Fill)
    .style(panel_style(t))
    .into()
}

/// Every command the palette can run, with its translated label.
fn palette_commands(app: &App) -> Vec<(String, Message)> {
    let s = strings(app.lang);
    vec![
        (s.item_new_file.to_string(), Message::NewFile),
        (s.item_open.to_string(), Message::OpenFile),
        (s.item_open_folder.to_string(), Message::OpenFolder),
        (s.item_save.to_string(), Message::SaveFile),
        (s.item_save_as.to_string(), Message::SaveFileAs),
        (s.item_export_html.to_string(), Message::ExportHtml),
        (s.item_close_tab.to_string(), Message::CloseTab),
        (s.item_toggle_sidebar.to_string(), Message::ToggleSidebar),
        (s.item_toggle_search.to_string(), Message::ToggleSearch),
        (s.item_source_mode.to_string(), Message::ToggleSourceMode),
        (s.version_history.to_string(), Message::ToggleHistory),
        (s.item_zoom_in.to_string(), Message::ZoomIn),
        (s.item_zoom_out.to_string(), Message::ZoomOut),
        (s.item_zoom_reset.to_string(), Message::ZoomReset),
        (s.settings.to_string(), Message::ToggleSettings),
        (s.item_about.to_string(), Message::About),
        ("Language: English".to_string(), Message::SetLang(Lang::En)),
        ("Language: 中文".to_string(), Message::SetLang(Lang::Zh)),
    ]
}

/// Commands first, then files from the workspace tree, filtered by the query.
fn palette_results(app: &App) -> Vec<(String, Message)> {
    let query = app.command_input.to_lowercase();
    let matches = |label: &str| query.is_empty() || label.to_lowercase().contains(&query);
    let mut out: Vec<(String, Message)> = Vec::new();
    for (label, msg) in palette_commands(app) {
        if matches(&label) {
            out.push((label, msg));
        }
    }
    for f in app.tree_files().take(10) {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if matches(&name) {
            out.push((format!("📄 {name}"), Message::OpenSidebarFile(f.clone())));
        }
    }
    out
}

// ── Menu bar ───────────────────────────────────────────────────────────

fn view_menu_bar(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let lang = app.lang;
    let btn = |id: MenuId| {
        button(text(id.label(lang)).size(13).style(move |_| text::Style {
            color: Some(t.chrome_text),
        }))
        .on_press(Message::ToggleMenu(id))
        .padding([3, 10])
        .style(iced::widget::button::text)
    };

    container(
        row![
            btn(MenuId::File),
            btn(MenuId::Edit),
            btn(MenuId::View),
            btn(MenuId::Help),
        ]
        .spacing(0)
        .padding([2, 6]),
    )
    .width(Length::Fill)
    .height(Length::Fixed(MENU_BAR_HEIGHT))
    .style(move |_s| container::Style {
        background: Some(t.chrome_bg.into()),
        ..Default::default()
    })
    .into()
}

/// The dropdown of one menu, drawn as a floating layer anchored under its
/// button.
fn view_menu_dropdown(app: &App, id: MenuId) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let mut items: Vec<Element<'_, Message>> = Vec::new();

    match id {
        MenuId::File => {
            items.push(mi(t, s.item_new_file, Message::NewFile, "Ctrl+N"));
            items.push(mi(t, s.item_open, Message::OpenFile, "Ctrl+O"));
            items.push(mi(t, s.item_open_folder, Message::OpenFolder, ""));
            items.push(mi(t, s.item_save, Message::SaveFile, "Ctrl+S"));
            items.push(mi(t, s.item_save_as, Message::SaveFileAs, "Ctrl+Shift+S"));
            items.push(mi(
                t,
                s.item_export_html,
                Message::ExportHtml,
                "Ctrl+Shift+E",
            ));
            items.push(mi(t, s.item_close_tab, Message::CloseTab, "Ctrl+W"));
            if !app.recent.is_empty() {
                items.push(
                    text(s.recent_files)
                        .size(10)
                        .style(move |_| text::Style {
                            color: Some(t.chrome_text),
                        })
                        .into(),
                );
                for path in app.recent.iter().take(6) {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    items.push(mi(t, name, Message::OpenRecent(path.clone()), ""));
                }
                items.push(mi(t, s.clear_recent, Message::ClearRecent, ""));
            }
        }
        MenuId::Edit => {
            items.push(mi(t, s.item_undo, Message::Undo, "Ctrl+Z"));
            items.push(mi(t, s.item_redo, Message::Redo, "Ctrl+Y"));
        }
        MenuId::View => {
            items.push(mi(t, s.item_zoom_in, Message::ZoomIn, "Ctrl++"));
            items.push(mi(t, s.item_zoom_out, Message::ZoomOut, "Ctrl+-"));
            items.push(mi(t, s.item_zoom_reset, Message::ZoomReset, "Ctrl+0"));
            items.push(mi(
                t,
                s.item_source_mode,
                Message::ToggleSourceMode,
                "Ctrl+Shift+M",
            ));
            items.push(mi(
                t,
                s.version_history,
                Message::ToggleHistory,
                "Ctrl+Shift+H",
            ));
            items.push(mi(
                t,
                s.item_toggle_sidebar,
                Message::ToggleSidebar,
                "Ctrl+B",
            ));
            items.push(mi(t, s.item_toggle_search, Message::ToggleSearch, "Ctrl+F"));
            items.push(mi(
                t,
                format!("{}: {}", s.language, Lang::En.native_name()),
                Message::SetLang(Lang::En),
                "",
            ));
            items.push(mi(
                t,
                format!("{}: {}", s.language, Lang::Zh.native_name()),
                Message::SetLang(Lang::Zh),
                "",
            ));
            for (i, theme) in Theme::presets().iter().enumerate() {
                items.push(mi(t, s.theme_label(theme.name), Message::SetTheme(i), ""));
            }
        }
        MenuId::Help => {
            items.push(mi(t, s.item_settings, Message::ToggleSettings, "Ctrl+,"));
            items.push(mi(t, s.item_about, Message::About, ""));
        }
    }

    // Long menus (the theme list) scroll instead of overflowing the window.
    let list: Element<_> = if items.len() > 14 {
        scrollable(column(items).spacing(1)).height(420.0).into()
    } else {
        column(items).spacing(1).into()
    };

    let panel: Element<_> = container(list)
        .width(244.0)
        .padding(4)
        .style(move |_s| container::Style {
            text_color: Some(t.text),
            background: Some(t.background.into()),
            border: iced::Border {
                radius: 6.0.into(),
                color: t.border,
                width: 1.0,
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.3),
                offset: iced::Vector::new(0.0, 4.0),
                blur_radius: 12.0,
            },
            ..Default::default()
        })
        .into();

    container(panel)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: MENU_BAR_HEIGHT,
            right: 0.0,
            bottom: 0.0,
            left: menu_left(id, app.lang),
        })
        .align_x(iced::alignment::Horizontal::Left)
        .align_y(iced::alignment::Vertical::Top)
        .into()
}

/// Editor right-click menu, placed where the pointer was pressed.
fn view_editor_menu(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let x = app.pointer.x.min((app.window_size.width - 200.0).max(8.0));
    let y = app.pointer.y.min((app.window_size.height - 230.0).max(8.0));
    let item = |label: &'static str, msg: Message| {
        button(text(label).size(12))
            .on_press(msg)
            .padding([4, 12])
            .width(Length::Fill)
            .style(iced::widget::button::text)
    };
    let menu = container(
        column![
            item(s.item_cut, Message::CtxCut),
            item(s.item_copy, Message::CtxCopy),
            item(s.item_paste, Message::CtxPaste),
            item(s.item_select_all, Message::CtxSelectAll),
            item(s.item_undo, Message::Undo),
            item(s.item_redo, Message::Redo),
        ]
        .spacing(1)
        .padding(4),
    )
    .width(Length::Fixed(180.0))
    .style(panel_style(t));

    container(menu)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: y,
            left: x,
            right: 0.0,
            bottom: 0.0,
        })
        .into()
}

/// Left offset of a menu button inside the menu bar, used to anchor its
/// dropdown directly below it.
fn menu_left(id: MenuId, lang: Lang) -> f32 {
    const BAR_PADDING: f32 = 6.0;
    const BUTTON_PADDING: f32 = 20.0;

    let mut x = BAR_PADDING;
    for current in [MenuId::File, MenuId::Edit, MenuId::View, MenuId::Help] {
        if current == id {
            break;
        }
        x += text_width(current.label(lang), 13.0) + BUTTON_PADDING;
    }
    x
}

/// Width of a single line of text at the given size, measured with the same
/// shaping the UI uses.
fn text_width(content: &str, size: f32) -> f32 {
    use iced::advanced::graphics::text::Paragraph;
    use iced::advanced::text::Paragraph as _;

    let paragraph = Paragraph::with_text(iced::advanced::Text {
        content,
        bounds: Size::new(100_000.0, 100_000.0),
        size: iced::Pixels(size),
        line_height: iced::advanced::text::LineHeight::default(),
        font: iced::Font::default(),
        align_x: iced::alignment::Horizontal::Left.into(),
        align_y: iced::alignment::Vertical::Top,
        shaping: iced::advanced::text::Shaping::Advanced,
        wrapping: iced::advanced::text::Wrapping::None,
    });

    paragraph.min_width()
}

/// Style for one dropdown entry: accent fill while hovered.
fn menu_item_style(t: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_iced_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if hovered { Some(t.accent.into()) } else { None },
            text_color: if hovered { Color::WHITE } else { t.text },
            border: iced::Border::default(),
            shadow: iced::Shadow::default(),
            snap: true,
        }
    }
}

fn mi<'a>(
    t: &'a Theme,
    label: impl Into<String>,
    msg: Message,
    shortcut: &'a str,
) -> Element<'a, Message> {
    button(
        row![
            text(label.into()).size(13).width(Length::Fill),
            text(shortcut).size(11).style(|_| text::Style {
                color: Some(Color::from_rgb(0.55, 0.55, 0.55)),
            }),
        ]
        .width(Length::Fill),
    )
    .on_press(msg)
    .padding([5, 10])
    .width(Length::Fill)
    .style(menu_item_style(t))
    .into()
}

// ── Sidebar ────────────────────────────────────────────────────────────

fn view_sidebar(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let mut col = column![text(s.sidebar_title).size(10).style(move |_| text::Style {
        color: Some(t.chrome_text)
    }),]
    .spacing(2)
    .padding([10, 14]);

    col = col.push(sidebar_action_btn(
        t,
        format!("📄 {}", s.open_file),
        Message::OpenFile,
    ));
    col = col.push(sidebar_action_btn(
        t,
        format!("📂 {}", s.open_folder),
        Message::OpenFolder,
    ));
    col = col.push(text("").size(4));

    if let Some(root) = &app.sidebar_root {
        let root_row: Element<'_, Message> =
            text(root.file_name().unwrap_or_default().to_string_lossy())
                .size(11)
                .style(move |_| text::Style {
                    color: Some(t.chrome_text),
                })
                .into();
        col = col.push(mouse_area(root_row).on_right_press(Message::TreeContext(root.clone())));
        col = col.push(text("").size(4));
        if let Some(edit) = &app.tree_edit
            && !matches!(edit, TreeEdit::Rename { .. })
        {
            col = col.push(view_tree_edit(app, t, edit));
        }
        for entry in &app.sidebar_entries {
            let indent = "  ".repeat(entry.depth);
            let renaming = matches!(
                &app.tree_edit,
                Some(TreeEdit::Rename { path, .. }) if path == &entry.path
            );
            if renaming {
                if let Some(edit) = &app.tree_edit {
                    col = col.push(view_tree_edit(app, t, edit));
                }
            } else {
                let (icon, msg) = if entry.is_dir {
                    let icon = if entry.expanded { "▾" } else { "▸" };
                    (icon, Message::SidebarToggleDir(entry.path.clone()))
                } else {
                    ("·", Message::OpenSidebarFile(entry.path.clone()))
                };
                let row: Element<'_, Message> =
                    button(text(format!("{indent}{icon} {}", entry.name)).size(12))
                        .on_press(msg)
                        .width(Length::Fill)
                        .style(iced::widget::button::text)
                        .into();
                col = col
                    .push(mouse_area(row).on_right_press(Message::TreeContext(entry.path.clone())));
            }
            if app.tree_menu.as_deref() == Some(entry.path.as_path()) {
                col = col.push(view_tree_menu(t, s, entry.path.clone(), entry.is_dir));
            }
        }
        if app.tree_menu.as_deref() == Some(root.as_path()) {
            col = col.push(view_tree_menu(t, s, root.clone(), true));
        }
    } else {
        col = col.push(text(s.no_folder_open).size(12).style(move |_| text::Style {
            color: Some(t.chrome_text),
        }));
    }

    let headings = app
        .tab()
        .map(|tab| outline(&tab.content.text()))
        .unwrap_or_default();
    if !headings.is_empty() {
        col = col.push(text("").size(6));
        col = col.push(text(s.outline).size(10).style(move |_| text::Style {
            color: Some(t.chrome_text),
        }));
        for heading in headings {
            let indent = "  ".repeat(usize::from(heading.level.saturating_sub(1)));
            col = col.push(
                button(text(format!("{indent}{}", heading.title)).size(12))
                    .on_press(Message::GotoLine(heading.line))
                    .width(Length::Fill)
                    .style(iced::widget::button::text),
            );
        }
    }

    if let Some(path) = app.tab().and_then(|tab| tab.file_path.as_ref()) {
        let entries = app.history.list(path);
        if !entries.is_empty() {
            col = col.push(text("").size(6));
            col = col.push(
                text(s.version_history)
                    .size(10)
                    .style(move |_| text::Style {
                        color: Some(t.chrome_text),
                    }),
            );
            for entry in entries.iter().take(5) {
                let when = time_ago(entry.timestamp, app.lang);
                col = col.push(
                    button(text(format!("{when} · {} B", entry.bytes)).size(11))
                        .on_press(Message::RestoreHistory(entry.id.clone()))
                        .width(Length::Fill)
                        .style(iced::widget::button::text),
                );
            }
        }
    }

    container(scrollable(col).height(Length::Fill))
        .width(220.0)
        .height(Length::Fill)
        .style(move |_s| container::Style {
            background: Some(t.sidebar_bg.into()),
            ..Default::default()
        })
        .into()
}

/// Compact action button used in the sidebar header (open file / folder).
fn sidebar_action_btn<'a>(t: &'a Theme, label: String, msg: Message) -> Element<'a, Message> {
    button(text(label).size(11))
        .on_press(msg)
        .padding([5, 6])
        .width(Length::Fill)
        .style(move |_s, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(if hovered { t.accent } else { t.chrome_bg }.into()),
                text_color: if hovered { Color::WHITE } else { t.chrome_text },
                border: iced::Border {
                    radius: 5.0.into(),
                    color: t.border,
                    width: 1.0,
                },
                ..Default::default()
            }
        })
        .into()
}

/// Inline context menu for one sidebar tree row.
fn view_tree_menu<'a>(
    t: &'a Theme,
    s: &'a i18n::Strings,
    path: PathBuf,
    is_dir: bool,
) -> Element<'a, Message> {
    let dir = if is_dir {
        path.clone()
    } else {
        path.parent().unwrap_or(&path).to_path_buf()
    };
    let item = |label: &'a str, msg: Message| {
        button(text(label).size(11))
            .on_press(msg)
            .padding([3, 8])
            .width(Length::Fill)
            .style(iced::widget::button::text)
    };
    container(
        column![
            item(s.item_new_file, Message::TreeNewFile(dir.clone())),
            item(s.item_new_folder, Message::TreeNewFolder(dir)),
            item(s.item_rename, Message::TreeRename(path.clone())),
            item(s.item_delete, Message::TreeDelete(path.clone())),
            item(s.item_reveal, Message::TreeReveal(path)),
        ]
        .spacing(1)
        .padding(4),
    )
    .width(Length::Fill)
    .style(panel_style(t))
    .into()
}

/// Inline text field used for renaming and for creating files/folders.
fn view_tree_edit<'a>(app: &'a App, t: &'a Theme, edit: &'a TreeEdit) -> Element<'a, Message> {
    let s = strings(app.lang);
    let label = match edit {
        TreeEdit::NewFile { .. } => s.item_new_file,
        TreeEdit::NewFolder { .. } => s.item_new_folder,
        TreeEdit::Rename { .. } => s.item_rename,
    };
    let value = match edit {
        TreeEdit::NewFile { name, .. }
        | TreeEdit::NewFolder { name, .. }
        | TreeEdit::Rename { name, .. } => name.as_str(),
    };
    column![
        text(label).size(10).style(move |_| text::Style {
            color: Some(t.chrome_text),
        }),
        row![
            text_input("", value)
                .id(TREE_INPUT_ID)
                .on_input(Message::TreeEditInput)
                .on_submit(Message::TreeEditCommit)
                .size(12)
                .padding(4)
                .style(input_style(t)),
            button(text("✓").size(12))
                .on_press(Message::TreeEditCommit)
                .style(iced::widget::button::text),
            button(text("×").size(12))
                .on_press(Message::TreeEditCancel)
                .style(iced::widget::button::text),
        ]
        .spacing(2)
        .align_y(iced::alignment::Vertical::Center),
    ]
    .spacing(2)
    .padding([2, 8])
    .into()
}

/// Shown in the editor area when every tab has been closed.
fn view_empty_state(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    container(
        column![
            text("ColaMD").size(28).style(move |_| text::Style {
                color: Some(t.text),
            }),
            text(s.empty_state_title)
                .size(13)
                .style(move |_| text::Style {
                    color: Some(t.chrome_text),
                }),
            row![
                button(s.new_file)
                    .on_press(Message::NewFile)
                    .padding([6, 14]),
                button(s.open_file)
                    .on_press(Message::OpenFile)
                    .padding([6, 14]),
            ]
            .spacing(8),
        ]
        .spacing(12)
        .align_x(iced::alignment::Horizontal::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .style(move |_s| container::Style {
        background: Some(t.background.into()),
        ..Default::default()
    })
    .into()
}

// ── Status bar ─────────────────────────────────────────────────────────

fn view_status_bar(app: &App) -> Element<'_, Message> {
    let theme = &app.theme;
    let s = strings(app.lang);
    let status = match app.tab() {
        Some(t) => {
            let mark = if t.dirty { " ●" } else { "" };
            format!(
                "{}{mark}  ·  {}  ·  {}  ·  {}",
                t.title(app.lang),
                s.lines(t.content.line_count()),
                s.words(word_count(&t.content.text())),
                s.encoding_utf8,
            )
        }
        None => String::new(),
    };
    container(text(status).size(11).style(move |_| text::Style {
        color: Some(theme.chrome_text),
    }))
    .width(Length::Fill)
    .padding([4, 10])
    .style(move |_s| container::Style {
        background: Some(theme.chrome_bg.into()),
        ..Default::default()
    })
    .into()
}

/// Counts words: every CJK character is one word, other scripts split on
/// whitespace and punctuation.
fn word_count(text: &str) -> usize {
    fn is_cjk(c: char) -> bool {
        matches!(c as u32,
            0x3040..=0x30ff
                | 0x3400..=0x4dbf
                | 0x4e00..=0x9fff
                | 0xac00..=0xd7af
                | 0xf900..=0xfaff)
    }

    let mut count = 0;
    let mut in_word = false;
    for c in text.chars() {
        if is_cjk(c) {
            count += 1;
            in_word = false;
        } else if c.is_alphanumeric() || c == '_' || c == '\'' {
            if !in_word {
                count += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    count
}

// ── Search bar ─────────────────────────────────────────────────────────

const SEARCH_INPUT_ID: Id = Id::new("search-input");

/// All matches of the search bar in the active tab, freshly computed.
fn current_matches(app: &App) -> Vec<SearchMatch> {
    let text = app.tab().map(|t| t.content.text()).unwrap_or_default();
    find_all(
        &text,
        &app.search_query,
        SearchOptions {
            case_sensitive: app.search_case,
            ..SearchOptions::default()
        },
    )
}

/// Recomputes the matches and selects the first one.
fn refresh_matches(app: &mut App) {
    app.search_matches = current_matches(app);
    app.search_current = if app.search_matches.is_empty() {
        None
    } else {
        Some(0)
    };
    select_current_match(app);
}

/// Moves the search highlight to the next or previous match.
fn step_match(app: &mut App, forward: bool) {
    app.search_matches = current_matches(app);
    if app.search_matches.is_empty() {
        app.search_current = None;
        return;
    }
    app.search_current = step(&app.search_matches, app.search_current, forward);
    select_current_match(app);
}

fn select_current_match(app: &mut App) {
    let Some(i) = app.search_current else {
        return;
    };
    let Some(m) = app.search_matches.get(i).copied() else {
        return;
    };
    if let Some(t) = app.tab_mut() {
        select_range(&mut t.content, m.start, m.end);
    }
}

/// Selects a byte range of the editor text.
fn select_range(content: &mut Content, start: usize, end: usize) {
    let text = content.text();
    if end > text.len() || start > end {
        return;
    }
    let pos = |offset: usize| {
        let before = &text[..offset];
        let line = before.matches('\n').count();
        let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        // cosmic-text columns are byte indices inside the line.
        Position {
            line,
            column: offset - line_start,
        }
    };
    content.move_to(Cursor {
        position: pos(end),
        selection: Some(pos(start)),
    });
}

fn view_search_bar(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let count = if app.search_matches.is_empty() {
        String::new()
    } else {
        let current = app.search_current.map(|i| i + 1).unwrap_or(0);
        format!("{current}/{}", app.search_matches.len())
    };
    let nav = |label: &'static str, msg: Message| {
        button(text(label).size(12)).on_press(msg).padding([2, 6])
    };
    container(
        column![
            row![
                text("🔍").size(14),
                text_input(s.search_placeholder, &app.search_query)
                    .id(SEARCH_INPUT_ID)
                    .on_input(Message::SearchInput)
                    .on_submit(Message::SearchNext)
                    .padding(4)
                    .style(input_style(t))
                    .width(Length::Fill),
                text(count).size(11).style(move |_| text::Style {
                    color: Some(t.chrome_text)
                }),
                nav("◀", Message::SearchPrev),
                nav("▶", Message::SearchNext),
                nav("Aa", Message::ToggleSearchCase),
                button("×").on_press(Message::ToggleSearch).padding([2, 6]),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center),
            row![
                text_input(s.replace_placeholder, &app.search_replace)
                    .on_input(Message::ReplaceInput)
                    .padding(4)
                    .style(input_style(t))
                    .width(Length::Fill),
                nav(s.replace, Message::SearchReplace),
                nav(s.replace_all, Message::SearchReplaceAll),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center),
        ]
        .spacing(4)
        .padding([4, 8]),
    )
    .width(Length::Fill)
    .style(panel_style(t))
    .into()
}

// ── About dialog ───────────────────────────────────────────────────────

/// Formats a millisecond timestamp as a relative age.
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

fn view_history(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let mut col = column![
        row![
            text(s.version_history).size(16),
            text("").width(Length::Fill),
            button("×").on_press(Message::ToggleHistory).padding([2, 6]),
        ]
        .align_y(iced::Alignment::Center)
    ]
    .spacing(6)
    .padding(16);

    if app.history_entries.is_empty() {
        col = col.push(text(s.no_history).size(12));
    }
    for entry in &app.history_entries {
        col = col.push(
            row![
                text(time_ago(entry.timestamp, app.lang))
                    .size(12)
                    .width(Length::Fill),
                text(format!("{} B", entry.bytes)).size(11),
                button(s.restore)
                    .on_press(Message::RestoreHistory(entry.id.clone()))
                    .padding([2, 8]),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        );
    }

    container(scrollable(col).height(Length::Fixed(360.0)))
        .width(420)
        .style(panel_style(t))
        .into()
}

fn view_about(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    container(
        column![
            text(s.about_title).size(24),
            text(s.about_subtitle).size(14),
            button(s.close)
                .on_press(Message::CloseAbout)
                .padding([6, 16]),
        ]
        .spacing(8)
        .padding(24),
    )
    .style(panel_style(t))
    .into()
}

fn view_settings(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let fs = app.font_size;
    let lh = app.line_height;
    let s = strings(app.lang);

    container(
        column![
            text(s.settings).size(18),
            text("").size(8),
            text(s.font_size(fs)).size(13),
            row![
                button("−")
                    .on_press(Message::SetFontSize(fs - 1.0))
                    .padding([2, 8]),
                button("+")
                    .on_press(Message::SetFontSize(fs + 1.0))
                    .padding([2, 8]),
            ]
            .spacing(4),
            text("").size(8),
            text(s.line_height(lh)).size(13),
            row![
                button("−")
                    .on_press(Message::SetLineHeight(lh - 0.1))
                    .padding([2, 8]),
                button("+")
                    .on_press(Message::SetLineHeight(lh + 0.1))
                    .padding([2, 8]),
            ]
            .spacing(4),
            text("").size(8),
            text(s.theme).size(13),
            row![
                button(s.light)
                    .on_press(Message::SetTheme(0))
                    .padding([2, 8]),
                button(s.dark)
                    .on_press(Message::SetTheme(1))
                    .padding([2, 8]),
            ]
            .spacing(4),
            text(s.current_theme(t.name)).size(12),
            text(s.themes_in_view_menu).size(11),
            text("").size(8),
            text(s.language).size(13),
            row![
                button(Lang::En.native_name())
                    .on_press(Message::SetLang(Lang::En))
                    .padding([2, 8]),
                button(Lang::Zh.native_name())
                    .on_press(Message::SetLang(Lang::Zh))
                    .padding([2, 8]),
            ]
            .spacing(4),
            text("").size(8),
            button(s.close)
                .on_press(Message::CloseSettings)
                .padding([6, 16]),
        ]
        .spacing(4)
        .padding(20),
    )
    .style(panel_style(t))
    .into()
}

/// Places a panel at the top of the window, floating above the content.
fn overlay_top<'a>(panel: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(panel)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced::alignment::Horizontal::Left)
        .align_y(iced::alignment::Vertical::Top)
        .padding(Padding {
            top: MENU_BAR_HEIGHT,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        })
        .into()
}

/// Places a panel in the middle of the window, floating above the content.
fn overlay_center<'a>(panel: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(panel)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
}

/// Modal shown when a modified tab is about to be closed.
fn view_unsaved_dialog(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let name = pending_tab(app)
        .and_then(|i| app.tabs.get(i))
        .map(|tab| tab.title(app.lang))
        .unwrap_or_default();

    let btn = |label: &'static str, msg: Message| {
        button(text(label).size(12)).on_press(msg).padding([6, 14])
    };

    container(
        column![
            text(format!("{}: {name}", s.unsaved_title)).size(15),
            text(s.unsaved_body).size(12).style(move |_| text::Style {
                color: Some(t.chrome_text),
            }),
            row![
                btn(s.save, Message::UnsavedSave),
                btn(s.dont_save, Message::UnsavedDiscard),
                btn(s.cancel, Message::UnsavedCancel),
            ]
            .spacing(8),
        ]
        .spacing(12)
        .padding(20),
    )
    .style(panel_style(t))
    .into()
}

/// Modal shown when the file changed on disk while the tab has unsaved edits.
fn view_conflict_dialog(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let name = app
        .conflict
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let btn = |label: &'static str, msg: Message| {
        button(text(label).size(12)).on_press(msg).padding([6, 14])
    };

    container(
        column![
            text(format!("{}: {name}", s.conflict_title)).size(15),
            text(s.conflict_body).size(12).style(move |_| text::Style {
                color: Some(t.chrome_text),
            }),
            row![
                btn(s.reload, Message::ConflictReload),
                btn(s.keep_mine, Message::ConflictKeep),
            ]
            .spacing(8),
        ]
        .spacing(12)
        .padding(20),
    )
    .style(panel_style(t))
    .into()
}

/// Index of the tab the pending prompt talks about.
fn pending_tab(app: &App) -> Option<usize> {
    match app.pending.as_ref()? {
        PendingAction::CloseTab(i) => Some(*i),
        PendingAction::OpenFile(_) => Some(app.active_tab),
        PendingAction::CloseWindow(_) => app.tabs.iter().position(|t| t.dirty),
        PendingAction::DeletePath(p) => app
            .tabs
            .iter()
            .position(|t| t.file_path.as_deref() == Some(p.as_path())),
    }
}

/// Modal asking to confirm deleting a file or folder from the sidebar tree.
fn view_delete_dialog(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let s = strings(app.lang);
    let name = app
        .tree_delete
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let btn = |label: &'static str, msg: Message| {
        button(text(label).size(12)).on_press(msg).padding([6, 14])
    };

    container(
        column![
            text(format!("{}: {name}", s.item_delete)).size(15),
            text(s.delete_body).size(12).style(move |_| text::Style {
                color: Some(t.chrome_text),
            }),
            row![
                btn(s.confirm_delete, Message::TreeDeleteConfirm),
                btn(s.cancel, Message::TreeDeleteCancel),
            ]
            .spacing(8),
        ]
        .spacing(12)
        .padding(20),
    )
    .style(panel_style(t))
    .into()
}
