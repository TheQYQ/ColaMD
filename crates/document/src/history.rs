//! Per-document version history: snapshots on disk plus a JSON index.
//!
//! Every document gets its own directory below the history root:
//!
//! ```text
//! {root}/{stable path hash}/
//!     index.json   metadata array, oldest entry first
//!     {id}.md      one snapshot body per entry
//! ```
//!
//! The directory name is a 64-bit FNV-1a hash of the document path with
//! separators normalised to `/`, so the layout does not depend on the
//! platform and a long path never has to fit in a file name.
//!
//! The index is rewritten atomically (temporary file in the same directory,
//! then a rename): a crash can lose the newest entry but never leaves a
//! truncated index behind. A missing or corrupt index reads as empty,
//! because history is a convenience and must never stop a document from
//! opening.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Name of the metadata file inside each document's history directory.
const INDEX_FILE: &str = "index.json";

/// Snapshots kept per document by [`VersionHistory::record`].
///
/// Every save stores the whole document, so an unbounded history grows with
/// each save. Fifty keeps a useful rollback window of recent saves while
/// capping each document at 50 snapshot bodies on disk.
pub const DEFAULT_SNAPSHOT_LIMIT: usize = 50;

/// Keeps temporary file names unique within a process.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// One snapshot in a document's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Unique identifier within the document; also the body file stem.
    pub id: String,
    /// Creation time in milliseconds since the Unix epoch.
    pub timestamp: u64,
    /// Optional user-supplied label such as `"before cleanup"`.
    pub label: Option<String>,
    /// Snapshot size in bytes.
    pub bytes: usize,
    /// Body file name inside the document's history directory.
    pub file: String,
}

/// Snapshot store for many documents sharing one root directory.
///
/// Each document is identified by its path, so callers must pass the same
/// path spelling to every method for one document.
#[derive(Debug, Clone)]
pub struct VersionHistory {
    root: PathBuf,
}

impl VersionHistory {
    /// Creates a history store rooted at `root_dir`.
    ///
    /// Nothing is created on disk until the first [`record`](Self::record).
    pub fn new(root_dir: &Path) -> Self {
        Self {
            root: root_dir.to_path_buf(),
        }
    }

    /// Saves `content` as a new snapshot of `doc_path`, keeping only the
    /// [`DEFAULT_SNAPSHOT_LIMIT`] newest snapshots.
    ///
    /// The body is written before the index entry, so an index entry never
    /// points at a missing snapshot. A failed index write removes the body
    /// again instead of leaving it orphaned.
    pub fn record(
        &mut self,
        doc_path: &Path,
        content: &str,
        label: Option<&str>,
    ) -> io::Result<HistoryEntry> {
        self.record_with_limit(doc_path, content, label, DEFAULT_SNAPSHOT_LIMIT)
    }

    /// Saves `content` as a new snapshot of `doc_path`, then trims the
    /// document's history to its `keep` newest snapshots.
    ///
    /// The snapshot is written through the same body-then-index path as
    /// [`record`](Self::record). Trimming then calls [`prune`](Self::prune),
    /// so histories left over a limit by earlier versions are cleaned on the
    /// next save too. A prune error is returned after the new snapshot has
    /// already been indexed.
    pub fn record_with_limit(
        &mut self,
        doc_path: &Path,
        content: &str,
        label: Option<&str>,
        keep: usize,
    ) -> io::Result<HistoryEntry> {
        let dir = self.doc_dir(doc_path);
        fs::create_dir_all(&dir)?;

        let mut entries = read_index(&dir);
        // Keep the clock monotonic across system time rollbacks: pruning sorts
        // by timestamp, so a new snapshot must never look older than the newest
        // one already on disk.
        let timestamp = now_millis().max(
            entries
                .iter()
                .map(|entry| entry.timestamp)
                .max()
                .map_or(0, |newest| newest.saturating_add(1)),
        );
        let id = next_id(&entries, timestamp);
        let file = format!("{id}.md");
        fs::write(dir.join(&file), content.as_bytes())?;

        let entry = HistoryEntry {
            id,
            timestamp,
            label: label.map(str::to_owned),
            bytes: content.len(),
            file,
        };
        entries.push(entry.clone());
        if let Err(err) = write_index(&dir, &entries) {
            let _ = fs::remove_file(dir.join(&entry.file));
            return Err(err);
        }
        self.prune(doc_path, keep)?;
        Ok(entry)
    }

    /// Lists the snapshots of `doc_path`, newest first.
    ///
    /// A missing or corrupt index yields an empty list.
    pub fn list(&self, doc_path: &Path) -> Vec<HistoryEntry> {
        let mut entries = read_index(&self.doc_dir(doc_path));
        sort_newest_first(&mut entries);
        entries
    }

    /// Reads the body of snapshot `id` of `doc_path`.
    pub fn read(&self, doc_path: &Path, id: &str) -> io::Result<String> {
        let dir = self.doc_dir(doc_path);
        let entries = read_index(&dir);
        let entry = entries
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("history entry {id:?} not found"),
                )
            })?;
        let file = body_file_name(&entry.file)?;
        fs::read_to_string(dir.join(file))
    }

    /// Keeps only the `keep` newest snapshots of `doc_path` and deletes the
    /// rest, bodies included.
    ///
    /// The index is updated before the bodies are removed: a failed delete
    /// can leave an orphan body, never an index entry without a body.
    /// A body still referenced by a kept entry is never deleted, even when a
    /// dropped entry names the same file.
    pub fn prune(&mut self, doc_path: &Path, keep: usize) -> io::Result<()> {
        let dir = self.doc_dir(doc_path);
        let mut entries = read_index(&dir);
        if entries.len() <= keep {
            return Ok(());
        }

        sort_newest_first(&mut entries);
        let removed = entries.split_off(keep);
        // Back to the oldest-first order the index is stored in.
        entries.reverse();

        // Validate every body name before touching the index, so one corrupt
        // entry cannot leave a half-pruned history.
        let doomed = removed
            .iter()
            .map(|entry| body_file_name(&entry.file))
            .collect::<io::Result<Vec<_>>>()?;

        // A hand-edited index can make a dropped entry share its body with a
        // kept one; deleting that body would break the kept snapshot.
        let kept: Vec<&str> = entries
            .iter()
            .filter_map(|entry| body_file_name(&entry.file).ok())
            .filter_map(Path::to_str)
            .collect();
        let doomed: Vec<&Path> = doomed
            .into_iter()
            .filter(|file| {
                !file
                    .to_str()
                    .is_some_and(|name| kept.iter().any(|kept| kept.eq_ignore_ascii_case(name)))
            })
            .collect();

        write_index(&dir, &entries)?;
        for file in doomed {
            match fs::remove_file(dir.join(file)) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    /// Moves a document's history to its new path after a rename.
    ///
    /// Missing source histories are a no-op; an existing destination history
    /// is left untouched rather than overwritten.
    pub fn relocate(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let from_dir = self.doc_dir(from);
        let to_dir = self.doc_dir(to);
        if from_dir == to_dir || !from_dir.exists() || to_dir.exists() {
            return Ok(());
        }
        if let Some(parent) = to_dir.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&from_dir, &to_dir)
    }

    /// Directory holding one document's index and bodies.
    fn doc_dir(&self, doc_path: &Path) -> PathBuf {
        self.root.join(path_key(doc_path))
    }
}

/// Stable directory key for a document path.
///
/// FNV-1a over the path text with `\` normalised to `/`: the same document
/// maps to the same directory in every run and on every platform.
fn path_key(doc_path: &Path) -> String {
    let text = doc_path.to_string_lossy().replace('\\', "/");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Current time in milliseconds since the Unix epoch, or 0 if unavailable.
fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Newest first; the id breaks ties inside one millisecond.
fn sort_newest_first(entries: &mut [HistoryEntry]) {
    entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| b.id.cmp(&a.id)));
}

/// Fresh id for `timestamp`, skipping ids already in use.
fn next_id(entries: &[HistoryEntry], timestamp: u64) -> String {
    let mut seq = entries
        .iter()
        .filter(|entry| entry.timestamp == timestamp)
        .count();
    loop {
        let id = format!("{timestamp:013}-{seq:04}");
        if !entries.iter().any(|entry| entry.id == id) {
            return id;
        }
        seq += 1;
    }
}

/// Reads one document's index. Missing, unreadable or malformed means empty.
fn read_index(dir: &Path) -> Vec<HistoryEntry> {
    let Ok(text) = fs::read_to_string(dir.join(INDEX_FILE)) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Atomically replaces one document's index.
fn write_index(dir: &Path, entries: &[HistoryEntry]) -> io::Result<()> {
    let json = serde_json::to_string_pretty(entries)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let path = dir.join(INDEX_FILE);
    let tmp = temp_path(&path);

    if let Err(err) = fs::write(&tmp, json.as_bytes()) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Sibling temporary path used for the atomic index write.
fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    path.with_file_name(name)
}

/// Accepts only a plain file name: an index entry must not escape its
/// document directory through separators or `..`, and the index itself is
/// not a snapshot body.
fn body_file_name(file: &str) -> io::Result<&Path> {
    let path = Path::new(file);
    let mut components = path.components();
    let plain = matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none();
    if plain && !file.eq_ignore_ascii_case(INDEX_FILE) {
        Ok(path)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid history body file name {file:?}"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scratch directory unique to one test, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            static NEXT_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "sodamd-history-{name}-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create scratch dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn history(dir: &TempDir) -> VersionHistory {
        VersionHistory::new(dir.path())
    }

    #[test]
    fn record_then_list() {
        let dir = TempDir::new("record");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let entry = history
            .record(&doc, "# One\n", Some("first"))
            .expect("record snapshot");
        assert!(!entry.id.is_empty());
        assert_eq!(entry.label.as_deref(), Some("first"));
        assert_eq!(entry.bytes, 6);
        assert_eq!(entry.file, format!("{}.md", entry.id));
        assert_eq!(history.list(&doc), vec![entry]);
    }

    #[test]
    fn list_is_newest_first() {
        let dir = TempDir::new("order");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let first = history.record(&doc, "one", None).expect("first");
        let second = history.record(&doc, "two", None).expect("second");
        let third = history.record(&doc, "three", None).expect("third");

        let ids: Vec<String> = history.list(&doc).into_iter().map(|e| e.id).collect();
        assert_eq!(ids, vec![third.id, second.id, first.id]);
    }

    #[test]
    fn recording_after_clock_rollback_keeps_new_snapshot() {
        let dir = TempDir::new("clock-rollback");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");
        let doc_dir = history.doc_dir(&doc);
        fs::create_dir_all(&doc_dir).expect("create history dir");
        let future = now_millis().saturating_add(60_000);
        let existing = HistoryEntry {
            id: format!("{future:013}-0000"),
            timestamp: future,
            label: None,
            bytes: 3,
            file: format!("{future:013}-0000.md"),
        };
        fs::write(doc_dir.join(&existing.file), "old").expect("write old body");
        write_index(&doc_dir, &[existing]).expect("write future index");

        let entry = history
            .record_with_limit(&doc, "new", None, 1)
            .expect("record after rollback");

        assert!(entry.timestamp > future);
        let listed = history.list(&doc);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, entry.id);
        assert_eq!(history.read(&doc, &entry.id).expect("read new"), "new");
    }

    #[test]
    fn read_returns_snapshot_body() {
        let dir = TempDir::new("read");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let content = "# 标题\n\nbody with ünïcode\n";
        let entry = history.record(&doc, content, None).expect("record");

        assert_eq!(history.read(&doc, &entry.id).expect("read"), content);
        let missing = history.read(&doc, "no-such-id").expect_err("unknown id");
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn prune_keeps_newest_n() {
        let dir = TempDir::new("prune");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let mut entries = Vec::new();
        for i in 0..5 {
            entries.push(
                history
                    .record(&doc, &format!("version {i}"), None)
                    .expect("record"),
            );
        }

        history.prune(&doc, 3).expect("prune");

        let listed = history.list(&doc);
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].id, entries[4].id);
        assert_eq!(listed[2].id, entries[2].id);
        assert_eq!(
            history.read(&doc, &entries[4].id).expect("kept body"),
            "version 4"
        );
        assert!(history.read(&doc, &entries[0].id).is_err());

        // Only the index and the three kept bodies remain.
        let history_dir = history.doc_dir(&doc);
        let mut names: Vec<String> = fs::read_dir(&history_dir)
            .expect("read history dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        let mut expected = vec![INDEX_FILE.to_owned()];
        expected.extend(listed.iter().map(|entry| entry.file.clone()));
        expected.sort();
        assert_eq!(names, expected);
    }

    #[test]
    fn prune_to_zero_removes_everything() {
        let dir = TempDir::new("prune-zero");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let entry = history.record(&doc, "only", None).expect("record");
        history.prune(&doc, 0).expect("prune all");

        assert!(history.list(&doc).is_empty());
        assert!(history.read(&doc, &entry.id).is_err());
        // The empty index is kept; the body is gone.
        let names = fs::read_dir(history.doc_dir(&doc))
            .expect("read dir")
            .count();
        assert_eq!(names, 1);
    }

    #[test]
    fn documents_are_isolated() {
        let dir = TempDir::new("isolation");
        let mut history = history(&dir);
        let a = dir.path().join("a.md");
        let b = dir.path().join("b.md");

        let entry_a = history.record(&a, "alpha", None).expect("record a");
        let entry_b = history.record(&b, "bravo", None).expect("record b");

        assert_eq!(history.list(&a).len(), 1);
        assert_eq!(history.list(&b).len(), 1);
        assert_eq!(history.read(&b, &entry_b.id).expect("read b"), "bravo");

        history.prune(&a, 0).expect("prune a");
        assert!(history.list(&a).is_empty());
        assert!(history.read(&a, &entry_a.id).is_err());
        assert_eq!(history.list(&b).len(), 1);
        assert_eq!(history.read(&b, &entry_b.id).expect("read b"), "bravo");
    }

    #[test]
    fn corrupt_index_reads_as_empty() {
        let dir = TempDir::new("corrupt");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let entry = history.record(&doc, "before", None).expect("record");
        fs::write(history.doc_dir(&doc).join(INDEX_FILE), b"{ not json").expect("corrupt index");

        assert!(history.list(&doc).is_empty());
        assert!(history.read(&doc, &entry.id).is_err());

        // The next record starts from an empty index instead of failing.
        let fresh = history.record(&doc, "after", None).expect("record again");
        assert_eq!(history.list(&doc), vec![fresh]);
    }

    #[test]
    fn unknown_document_has_no_history() {
        let dir = TempDir::new("unknown");
        let history = history(&dir);
        assert!(history.list(&dir.path().join("missing.md")).is_empty());
    }

    #[test]
    fn failed_index_write_leaves_no_orphan_body() {
        let dir = TempDir::new("orphan");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");
        let history_dir = history.doc_dir(&doc);
        // A directory where index.json should be makes the atomic rename fail.
        fs::create_dir_all(history_dir.join(INDEX_FILE)).expect("block index path");

        assert!(history.record(&doc, "orphan body", None).is_err());

        let names: Vec<String> = fs::read_dir(&history_dir)
            .expect("read history dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec![INDEX_FILE.to_owned()]);
    }

    #[test]
    fn prune_keeps_a_body_shared_with_a_kept_entry() {
        let dir = TempDir::new("shared-body");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");
        let old = history.record(&doc, "old", None).expect("record old");
        let new = history.record(&doc, "new", None).expect("record new");
        let index_path = history.doc_dir(&doc).join(INDEX_FILE);

        // A hand-edited index: the older entry points at the newer entry's body.
        let mut entries: Vec<HistoryEntry> =
            serde_json::from_str(&fs::read_to_string(&index_path).expect("read index"))
                .expect("parse index");
        let new_file = entries
            .iter()
            .find(|entry| entry.id == new.id)
            .expect("new entry")
            .file
            .clone();
        entries
            .iter_mut()
            .find(|entry| entry.id == old.id)
            .expect("old entry")
            .file = new_file;
        fs::write(
            &index_path,
            serde_json::to_string(&entries).expect("serialize index"),
        )
        .expect("write index");

        history.prune(&doc, 1).expect("prune");

        let listed = history.list(&doc);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, new.id);
        assert_eq!(history.read(&doc, &new.id).expect("kept body"), "new");
    }

    #[test]
    fn prune_refuses_to_delete_the_index() {
        let dir = TempDir::new("index-body");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");
        let entry = history.record(&doc, "only", None).expect("record");
        let index_path = history.doc_dir(&doc).join(INDEX_FILE);

        // A tampered entry claiming the index itself as its body.
        let entries = vec![HistoryEntry {
            file: INDEX_FILE.to_owned(),
            ..entry
        }];
        fs::write(
            &index_path,
            serde_json::to_string(&entries).expect("serialize index"),
        )
        .expect("write index");

        assert!(history.prune(&doc, 0).is_err());
        assert!(index_path.exists());
        assert_eq!(history.list(&doc).len(), 1);
    }

    #[test]
    fn record_with_limit_keeps_newest_n_with_matching_bodies() {
        let dir = TempDir::new("record-limit");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let mut entries = Vec::new();
        for i in 0..5 {
            entries.push(
                history
                    .record_with_limit(&doc, &format!("version {i}"), None, 3)
                    .expect("record"),
            );
        }

        let listed = history.list(&doc);
        let ids: Vec<&str> = listed.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                entries[4].id.as_str(),
                entries[3].id.as_str(),
                entries[2].id.as_str()
            ]
        );
        for (entry, text) in listed.iter().zip(["version 4", "version 3", "version 2"]) {
            assert_eq!(entry.bytes, text.len());
            assert_eq!(history.read(&doc, &entry.id).expect("kept body"), text);
        }
        for dropped in &entries[..2] {
            assert!(history.read(&doc, &dropped.id).is_err());
            assert!(!history.doc_dir(&doc).join(&dropped.file).exists());
        }

        let mut names: Vec<String> = fs::read_dir(history.doc_dir(&doc))
            .expect("read history dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        let mut expected = vec![INDEX_FILE.to_owned()];
        expected.extend(listed.iter().map(|entry| entry.file.clone()));
        expected.sort();
        assert_eq!(names, expected);
    }

    #[test]
    fn record_prunes_history_already_over_the_limit() {
        let dir = TempDir::new("record-limit-existing");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let mut entries = Vec::new();
        for i in 0..6 {
            entries.push(
                history
                    .record(&doc, &format!("old {i}"), None)
                    .expect("record"),
            );
        }
        assert_eq!(history.list(&doc).len(), 6);

        let fresh = history
            .record_with_limit(&doc, "fresh", None, 3)
            .expect("record with limit");
        let listed = history.list(&doc);
        let ids: Vec<&str> = listed.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                fresh.id.as_str(),
                entries[5].id.as_str(),
                entries[4].id.as_str()
            ]
        );
        assert_eq!(history.read(&doc, &fresh.id).expect("fresh body"), "fresh");
        assert_eq!(
            history.read(&doc, &entries[5].id).expect("kept body"),
            "old 5"
        );
        assert_eq!(
            history.read(&doc, &entries[4].id).expect("kept body"),
            "old 4"
        );
        for dropped in &entries[..4] {
            assert!(history.read(&doc, &dropped.id).is_err());
            assert!(!history.doc_dir(&doc).join(&dropped.file).exists());
        }
    }

    #[test]
    fn relocate_moves_a_document_history_to_its_new_path() {
        let dir = TempDir::new("relocate");
        let mut history = history(&dir);
        let old = dir.path().join("old.md");
        let new = dir.path().join("renamed.md");
        let entry = history.record(&old, "before rename", None).expect("record");
        history.relocate(&old, &new).expect("relocate");
        assert!(history.list(&old).is_empty());
        assert_eq!(history.list(&new).len(), 1);
        assert_eq!(
            history.read(&new, &entry.id).expect("body"),
            "before rename"
        );
        // A missing source is a no-op, not an error.
        history
            .relocate(&dir.path().join("missing.md"), &dir.path().join("other.md"))
            .expect("missing source");
    }

    #[test]
    fn record_keeps_only_the_default_snapshot_limit() {
        let dir = TempDir::new("record-default-limit");
        let mut history = history(&dir);
        let doc = dir.path().join("note.md");

        let mut entries = Vec::new();
        for i in 0..DEFAULT_SNAPSHOT_LIMIT + 3 {
            entries.push(
                history
                    .record(&doc, &format!("version {i}"), None)
                    .expect("record"),
            );
        }

        let listed = history.list(&doc);
        assert_eq!(listed.len(), DEFAULT_SNAPSHOT_LIMIT);
        assert_eq!(
            listed.first().expect("newest").id,
            entries.last().expect("last").id
        );
        let oldest = listed.last().expect("oldest kept");
        assert_eq!(oldest.id, entries[3].id);
        assert_eq!(
            history.read(&doc, &oldest.id).expect("oldest body"),
            "version 3"
        );
        for dropped in &entries[..3] {
            assert!(history.read(&doc, &dropped.id).is_err());
            assert!(!history.doc_dir(&doc).join(&dropped.file).exists());
        }
    }
}
