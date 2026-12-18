//! Snapshot-based undo/redo history.

/// A single snapshot of the editor state.
#[derive(Clone)]
pub struct Snapshot {
    text: String,
    cursor_line: usize,
    cursor_column: usize,
    selection: Option<(usize, usize)>,
}

/// Undo/redo history using text snapshots.
///
/// Phase 1: simple snapshot-based. Each edit pushes a snapshot before
/// the change. Phase 2+ can upgrade to op-based (invert/compose) like
/// muya's ot-json1 model.
pub struct History {
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    max_depth: usize,
}

impl History {
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_depth: 200,
        }
    }

    /// Records the current state before an edit.
    pub fn record(&mut self, snapshot: Snapshot) {
        self.undo_stack.push(snapshot);
        self.redo_stack.clear();

        if self.undo_stack.len() > self.max_depth {
            self.undo_stack.remove(0);
        }
    }

    /// Pops the last undo snapshot, pushing the current state to redo.
    pub fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snapshot = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        Some(snapshot)
    }

    /// Pops the last redo snapshot, pushing the current state to undo.
    pub fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snapshot = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        Some(snapshot)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

/// Creates a snapshot from current editor state.
pub fn snapshot(
    text: String,
    cursor_line: usize,
    cursor_column: usize,
    selection: Option<(usize, usize)>,
) -> Snapshot {
    Snapshot {
        text,
        cursor_line,
        cursor_column,
        selection,
    }
}

impl Snapshot {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.cursor_line, self.cursor_column)
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        self.selection
    }
}
