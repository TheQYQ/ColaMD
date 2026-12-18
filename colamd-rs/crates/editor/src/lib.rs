//! Editing kernel: custom iced widget, selection, IME, block layout, viewport virtualization.

pub mod content;
pub mod history;
pub mod search;
pub mod syntax;
pub mod widget;

pub use content::Content;
pub use history::History;
pub use search::{SearchMatch, SearchOptions, find_all, replace_all, replace_match, step};
pub use syntax::SyntaxHighlighter;
pub use widget::{EditorTheme, EditorWidget};

pub use iced::advanced::text::editor::{Action, Cursor, Edit, Motion, Selection};
