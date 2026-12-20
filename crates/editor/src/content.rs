//! Shared text editing content.
//!
//! Wraps the renderer's built-in cosmic-text Editor and exposes a convenient
//! API for the app to read text and for the widget to perform edit actions.

use std::cell::{Ref, RefCell};

use iced::advanced::text::editor::{Action, Cursor, Edit, LineEnding, Selection};
use iced::advanced::text::{self, Editor as _};
use iced::{Font, Pixels, Size};

/// Shared text editing content.
pub struct Content {
    // Interior mutability lets the widget (which only gets `&Content` while
    // drawing/laying out) update the editor's font metrics before rendering.
    editor: RefCell<<iced::Renderer as text::Renderer>::Editor>,
}

impl Content {
    /// Creates a `Content` with the given initial text.
    pub fn new(text: &str) -> Self {
        Self {
            editor: RefCell::new(text::Editor::with_text(text)),
        }
    }

    /// Performs an edit action.
    pub fn perform(&mut self, action: Action) {
        self.editor.get_mut().perform(action);
    }

    /// Moves the cursor to the given position.
    pub fn move_to(&mut self, cursor: Cursor) {
        self.editor.get_mut().move_to(cursor);
    }

    /// Returns the current cursor.
    pub fn cursor(&self) -> Cursor {
        self.editor.borrow().cursor()
    }

    /// Returns the current selection.
    pub fn selection(&self) -> Selection {
        self.editor.borrow().selection()
    }

    /// Returns the full text as a `String`.
    pub fn text(&self) -> String {
        let editor = self.editor.borrow();
        let mut result = String::new();
        let line_count = editor.line_count();

        for i in 0..line_count {
            if let Some(line) = editor.line(i) {
                result.push_str(&line.text);

                if i + 1 < line_count {
                    match line.ending {
                        LineEnding::Lf => result.push('\n'),
                        LineEnding::CrLf => result.push_str("\r\n"),
                        LineEnding::Cr => result.push('\r'),
                        LineEnding::LfCr => result.push_str("\n\r"),
                        LineEnding::None => {}
                    }
                }
            }
        }

        result
    }

    /// Returns the number of lines.
    pub fn line_count(&self) -> usize {
        self.editor.borrow().line_count()
    }

    /// Returns `true` if the content is empty.
    pub fn is_empty(&self) -> bool {
        self.editor.borrow().is_empty()
    }

    /// Copies the selected text.
    pub fn copy(&self) -> Option<String> {
        self.editor.borrow().copy()
    }

    /// Returns a reference to the underlying editor.
    pub fn editor(&self) -> Ref<'_, <iced::Renderer as text::Renderer>::Editor> {
        self.editor.borrow()
    }

    /// Returns a mutable reference to the underlying editor.
    pub fn editor_mut(&mut self) -> &mut <iced::Renderer as text::Renderer>::Editor {
        self.editor.get_mut()
    }

    /// Updates the editor's layout attributes (font, size, line height,
    /// wrapping and bounds).
    ///
    /// Without this the editor keeps its initial 1px metrics and draws text at
    /// a one-pixel size.
    pub fn configure(
        &self,
        bounds: Size,
        font: Font,
        size: Pixels,
        line_height: text::LineHeight,
        wrapping: text::Wrapping,
    ) {
        self.editor.borrow_mut().update(
            bounds,
            font,
            size,
            line_height,
            wrapping,
            &mut iced::advanced::text::highlighter::PlainText,
        );
    }

    /// Creates a snapshot of the current state for undo/redo.
    pub fn snapshot(&self) -> crate::history::Snapshot {
        let cursor = self.editor.borrow().cursor();
        let selection = self.editor.borrow().selection();
        let sel_range = match selection {
            Selection::Range(ref rects) if !rects.is_empty() => Some((0, 0)),
            _ => None,
        };

        crate::history::snapshot(
            self.text(),
            cursor.position.line,
            cursor.position.column,
            sel_range,
        )
    }

    /// Restores state from a snapshot.
    pub fn restore(&mut self, snapshot: &crate::history::Snapshot) {
        let editor = self.editor.get_mut();
        editor.perform(Action::SelectAll);
        editor.perform(Action::Edit(Edit::Paste(std::sync::Arc::new(
            snapshot.text().to_string(),
        ))));

        let (line, col) = snapshot.cursor();
        editor.move_to(Cursor {
            position: iced::advanced::text::editor::Position { line, column: col },
            selection: None,
        });
    }
}

impl Default for Content {
    fn default() -> Self {
        Self::new("")
    }
}
