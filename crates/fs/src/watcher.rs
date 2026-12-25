//! File watching for external change detection.
//!
//! Wraps `notify` to watch a single file and report modifications
//! through a channel that the app can consume.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// A file watcher that reports external modifications.
pub struct FileWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    target: PathBuf,
}

impl FileWatcher {
    /// Starts watching the given file for modifications.
    pub fn new(path: &Path) -> notify::Result<Self> {
        Self::new_with_wake(path, || {})
    }

    /// Starts watching the given file and invokes `wake` whenever a matching
    /// modification, creation, or removal event is queued.
    pub fn new_with_wake(
        path: &Path,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> notify::Result<Self> {
        // Canonicalize so event paths (which backends build from the
        // watched root) compare equal to `target` on every platform.
        let target = path
            .canonicalize()
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| path.to_path_buf());
        let parent = target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));

        let (tx, rx) = mpsc::channel();
        let target_cb = target.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let should_wake = matches!(
                &event,
                Ok(Event { kind, paths, .. })
                    if matches!(
                        kind,
                        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                    ) && paths.iter().any(|p| p == &target_cb)
            );
            let _ = tx.send(event);
            if should_wake {
                wake();
            }
        })?;
        // Watch the directory as well as the file: on Linux the inotify
        // watch follows the inode, so an atomic replace (temp file + rename)
        // or a deletion would otherwise leave the watcher attached to the
        // old, unlinked inode and report nothing.
        watcher.watch(parent, RecursiveMode::NonRecursive)?;
        watcher.watch(&target, RecursiveMode::NonRecursive)?;

        Ok(Self {
            _watcher: watcher,
            rx,
            target,
        })
    }

    /// Checks for a pending modification event (non-blocking).
    ///
    /// Returns `true` if the file was modified since the last check.
    pub fn check_modified(&mut self) -> bool {
        let mut modified = false;
        while let Ok(event) = self.rx.try_recv() {
            if let Ok(Event { kind, paths, .. }) = event
                && matches!(
                    kind,
                    EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                )
                && paths.iter().any(|path| path == &self.target)
            {
                modified = true;
            }
        }
        modified
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before UNIX epoch")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "sodamd-fs-watcher-{label}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wait_for_change(watcher: &mut FileWatcher) -> bool {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if watcher.check_modified() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn external_write_is_reported() {
        let dir = TempDir::new("write");
        let path = dir.0.join("doc.md");
        std::fs::write(&path, "one").unwrap();
        let mut watcher = FileWatcher::new(&path).unwrap();

        std::fs::write(&path, "two").unwrap();

        assert!(wait_for_change(&mut watcher));
    }

    #[test]
    fn sibling_change_is_ignored() {
        let dir = TempDir::new("sibling");
        let path = dir.0.join("doc.md");
        let sibling = dir.0.join("other.md");
        std::fs::write(&path, "one").unwrap();
        let mut watcher = FileWatcher::new(&path).unwrap();

        std::fs::write(&sibling, "noise").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!watcher.check_modified());

        std::fs::write(&path, "two").unwrap();
        assert!(wait_for_change(&mut watcher));
    }

    #[test]
    fn atomic_replace_is_reported() {
        let dir = TempDir::new("atomic");
        let path = dir.0.join("doc.md");
        std::fs::write(&path, "one").unwrap();
        let mut watcher = FileWatcher::new(&path).unwrap();

        let temp = dir.0.join("doc.md.tmp");
        std::fs::write(&temp, "two").unwrap();
        std::fs::rename(&temp, &path).unwrap();

        assert!(wait_for_change(&mut watcher));
    }

    #[test]
    fn deletion_is_reported() {
        let dir = TempDir::new("delete");
        let path = dir.0.join("doc.md");
        std::fs::write(&path, "one").unwrap();
        let mut watcher = FileWatcher::new(&path).unwrap();

        std::fs::remove_file(&path).unwrap();

        assert!(wait_for_change(&mut watcher));
    }

    #[test]
    fn watcher_invokes_wake_callback_on_target_change() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = TempDir::new("wake");
        let path = dir.0.join("doc.md");
        std::fs::write(&path, "one").unwrap();
        let woke = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&woke);
        let mut watcher = FileWatcher::new_with_wake(&path, move || {
            flag.store(true, Ordering::SeqCst);
        })
        .unwrap();

        std::fs::write(&path, "two").unwrap();
        assert!(wait_for_change(&mut watcher));
        assert!(woke.load(Ordering::SeqCst));
    }
}
