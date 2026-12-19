//! File watching for external change detection.
//!
//! Wraps `notify` to watch a single file and report modifications
//! through a channel that the app can consume.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// A file watcher that reports external modifications.
pub struct FileWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
}

impl FileWatcher {
    /// Starts watching the given file for modifications.
    pub fn new(path: &Path) -> notify::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(tx)?;
        watcher.watch(path, RecursiveMode::NonRecursive)?;

        Ok(Self {
            _watcher: watcher,
            rx,
        })
    }

    /// Checks for a pending modification event (non-blocking).
    ///
    /// Returns `true` if the file was modified since the last check.
    pub fn check_modified(&mut self) -> bool {
        let mut modified = false;
        while let Ok(event) = self.rx.try_recv() {
            if let Ok(Event { kind, .. }) = event
                && matches!(kind, EventKind::Modify(_) | EventKind::Create(_))
            {
                modified = true;
            }
        }
        modified
    }
}
