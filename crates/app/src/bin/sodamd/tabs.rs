//! Open documents and the folder tree in the sidebar: their text, where they
//! came from, and how they go back to disk in the encoding they arrived in.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use encoding_rs::Encoding;
use sodamd_document::outline::{Heading, outline};
use sodamd_fs::FileWatcher;

/// One open document.
pub struct Tab {
    /// Stable identity, so per-document widget state survives switching tabs.
    pub id: u64,
    pub path: Option<PathBuf>,
    pub text: String,
    /// Bumped by [`Tab::edited`] so parsed editor data can be cached by revision.
    pub revision: u64,
    /// File name of `path`; `None` until the document is first saved.
    name: Option<String>,
    dirty: bool,
    encoding: &'static Encoding,
    had_bom: bool,
    /// The file uses CRLF line endings; the text in memory always has LF.
    crlf: bool,
    /// Reports the file changing under us, when it exists on disk.
    watcher: Option<FileWatcher>,
    /// Optional callback invoked when the file watcher detects a change.
    wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    /// What the shell shows about the text; refreshed by [`Tab::edited`].
    pub outline: Vec<Heading>,
    /// Line range currently visible in the editor viewport (updated each frame).
    pub visible_lines: Option<std::ops::Range<usize>>,
    /// Screen-space bounding rect of the current non-empty selection, if focused.
    pub selection_rect: Option<eframe::egui::Rect>,
    /// Screen-space caret rect while the editor widget has focus.
    pub caret_rect: Option<eframe::egui::Rect>,
    pub lines: usize,
    pub words: usize,
    pub chars: usize,
    pub non_ws_chars: usize,
}

impl Tab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            path: None,
            text: String::new(),
            revision: 0,
            name: None,
            dirty: false,
            encoding: encoding_rs::UTF_8,
            had_bom: false,
            crlf: false,
            watcher: None,
            wake: None,
            outline: Vec::new(),
            visible_lines: None,
            selection_rect: None,
            caret_rect: None,
            lines: 0,
            words: 0,
            chars: 0,
            non_ws_chars: 0,
        }
    }

    /// Reads `path`, keeping its encoding and BOM so that a save writes the
    /// file back the way it was found.
    #[cfg(test)]
    pub fn open(id: u64, path: PathBuf) -> io::Result<Self> {
        Self::open_with_wake(id, path, None)
    }

    /// Reads `path`, attaching `wake` to the file watcher so background
    /// file edits can request a UI repaint while idle.
    pub fn open_with_wake(
        id: u64,
        path: PathBuf,
        wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        let file = sodamd_fs::read_text_file(&path)?;
        // A binary file decodes to mojibake with NULs in it: refuse it rather
        // than show garbage in a text editor. A UTF-16 file is decoded, so its
        // NULs are gone by now and it passes.
        if file.text.contains('\0') {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "binary"));
        }
        // Line endings are normalized for editing and restored on save, so a
        // new line typed in a CRLF file does not end up as a bare LF.
        let crlf = file.text.contains("\r\n");
        let text = if crlf {
            file.text.replace("\r\n", "\n")
        } else {
            file.text
        };
        let name = file_name(&path);
        let watcher = match &wake {
            Some(cb) => {
                let cb = std::sync::Arc::clone(cb);
                FileWatcher::new_with_wake(&path, move || cb()).ok()
            }
            None => FileWatcher::new(&path).ok(),
        };
        let mut tab = Self {
            path: Some(path),
            name,
            encoding: file.encoding,
            had_bom: file.had_bom,
            watcher,
            wake,
            crlf,
            text,
            ..Self::new(id)
        };
        tab.refresh();
        Ok(tab)
    }

    /// Attaches a UI wake callback and rearms the watcher if a path is set.
    pub fn set_wake(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        self.wake = Some(wake);
        if self.path.is_some() {
            self.rearm();
        }
    }

    /// File name, or `untitled` for a document that was never saved.
    pub fn name<'a>(&'a self, untitled: &'a str) -> &'a str {
        self.name.as_deref().unwrap_or(untitled)
    }

    /// The name of the encoding the text will be written with (`"UTF-8"`, `"GBK"`, …).
    pub fn encoding_name(&self) -> &'static str {
        self.encoding.name()
    }

    /// The line endings the file will be written with.
    pub fn line_ending_name(&self) -> &'static str {
        if self.crlf { "CRLF" } else { "LF" }
    }

    /// Switches between LF and CRLF for the next save.
    pub fn toggle_line_ending(&mut self) {
        self.crlf = !self.crlf;
        // The bytes on disk will change, so the tab counts as unsaved.
        self.edited();
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Call whenever `text` changed.
    pub fn edited(&mut self) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.refresh();
    }

    /// Recomputes what the shell shows about the text.
    pub fn refresh(&mut self) {
        self.outline = outline(&self.text);
        self.lines = self.text.lines().count();
        self.words = count_words(&self.text);
        let mut chars = 0usize;
        let mut non_ws = 0usize;
        for ch in self.text.chars() {
            chars += 1;
            if !ch.is_whitespace() {
                non_ws += 1;
            }
        }
        self.chars = chars;
        self.non_ws_chars = non_ws;
    }

    /// Whether the buffer holds characters the file's encoding cannot write.
    pub fn unencodable(&self) -> bool {
        sodamd_fs::unencodable(&self.text, self.encoding)
    }

    /// Switches the next save to UTF-8 without a BOM, used when Save As has
    /// to switch away from a legacy encoding that cannot hold the text.
    pub fn use_utf8(&mut self) {
        self.encoding = encoding_rs::UTF_8;
        self.had_bom = false;
    }

    /// Writes to `path` and marks the text saved.
    pub fn save(&mut self, path: PathBuf) -> io::Result<()> {
        if self.unencodable() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the document contains characters this encoding cannot represent",
            ));
        }
        let text = if self.crlf {
            std::borrow::Cow::Owned(self.text.replace('\n', "\r\n"))
        } else {
            std::borrow::Cow::Borrowed(self.text.as_str())
        };
        let bytes = sodamd_fs::encode_text(&text, self.encoding, self.had_bom);
        sodamd_fs::atomic_write(&path, &bytes)?;
        self.name = file_name(&path);
        self.path = Some(path);
        self.dirty = false;
        // Writing is itself a change event; watch the new file from now on.
        self.rearm();
        Ok(())
    }

    /// Whether the file changed on disk since the last check.
    pub fn externally_modified(&mut self) -> bool {
        self.watcher
            .as_mut()
            .is_some_and(|watcher| watcher.check_modified())
    }

    /// Follows the file after it was renamed or moved on disk.
    pub fn moved_to(&mut self, path: PathBuf) {
        self.name = file_name(&path);
        self.path = Some(path);
        self.rearm();
    }

    /// Stops watching the file so Windows lets a parent folder be renamed or deleted.
    pub fn disarm(&mut self) {
        self.watcher = None;
    }

    /// Starts watching the file afresh, dropping any pending events.
    pub fn rearm(&mut self) {
        self.watcher = self.path.as_deref().and_then(|path| match &self.wake {
            Some(cb) => {
                let cb = std::sync::Arc::clone(cb);
                FileWatcher::new_with_wake(path, move || cb()).ok()
            }
            None => FileWatcher::new(path).ok(),
        });
    }
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// The path as the file tree spells it: resolved, and without the `\\?\`
/// prefix Windows puts on resolved paths. Paths that cannot be resolved are
/// returned as they are.
pub fn plain(path: &Path) -> PathBuf {
    let resolved = match fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(_) => return path.to_path_buf(),
    };
    let text = resolved.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

/// Counts words: every CJK character is one word, other scripts split on
/// whitespace and punctuation.
pub fn count_words(text: &str) -> usize {
    fn is_cjk(c: char) -> bool {
        matches!(
            c as u32,
            0x3040..=0x30ff
                | 0x3400..=0x4dbf
                | 0x4e00..=0x9fff
                | 0xac00..=0xd7af
                | 0xf900..=0xfaff
        )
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

/// A row of the sidebar's file tree.
pub struct TreeEntry {
    pub path: PathBuf,
    /// 0 for the root folder's direct children.
    pub depth: usize,
    pub dir: bool,
    pub expanded: bool,
}

/// Lists `root` down through the expanded folders, folders first.
pub fn list_tree(root: &Path, expanded: &BTreeSet<PathBuf>) -> Vec<TreeEntry> {
    fn walk(dir: &Path, depth: usize, expanded: &BTreeSet<PathBuf>, out: &mut Vec<TreeEntry>) {
        let Ok(read) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = read
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .collect();
        entries.sort_by_key(|entry| {
            let folder = !entry.file_type().is_ok_and(|kind| kind.is_dir());
            (folder, entry.file_name().to_string_lossy().to_lowercase())
        });
        for entry in entries {
            let path = entry.path();
            let dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if dir {
                let open = expanded.contains(&path);
                out.push(TreeEntry {
                    path: path.clone(),
                    depth,
                    dir: true,
                    expanded: open,
                });
                if open {
                    walk(&path, depth + 1, expanded, out);
                }
            } else if is_document(&path) {
                out.push(TreeEntry {
                    path,
                    depth,
                    dir: false,
                    expanded: false,
                });
            }
        }
    }

    let mut out = Vec::new();
    walk(root, 0, expanded, &mut out);
    out
}

fn is_document(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "txt"))
}

/// The index of the legacy recovery layout, one line per unsaved buffer:
/// `{id}\t{path or nothing}\t{name}`; new snapshots use [`RECOVERY_SNAPSHOT`].
const RECOVERY_INDEX: &str = "recovery.txt";

/// The single snapshot file: `magic`, `count` (u64), then per tab its `id`
/// (u64), `has path` (u8), optional length-prefixed path, name, and text.
/// Integers are little-endian; strings are UTF-8 with a u64 byte length, so
/// tabs, newlines, NULs, and arbitrary Unicode survive unchanged.
const RECOVERY_SNAPSHOT: &str = "recovery.snapshot";
const RECOVERY_MAGIC: &[u8] = b"SDMDREC1";

/// An unsaved buffer written to the recovery folder, waiting for the next run.
#[derive(Debug, Clone, PartialEq)]
pub struct Recovered {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub name: String,
    pub text: String,
}

fn encode_snapshot(tabs: &[&Tab]) -> Vec<u8> {
    fn put_text(out: &mut Vec<u8>, text: &str) {
        out.extend_from_slice(&(text.len() as u64).to_le_bytes());
        out.extend_from_slice(text.as_bytes());
    }

    let mut out = RECOVERY_MAGIC.to_vec();
    out.extend_from_slice(&(tabs.len() as u64).to_le_bytes());
    for tab in tabs {
        out.extend_from_slice(&tab.id.to_le_bytes());
        match &tab.path {
            Some(path) => {
                out.push(1);
                put_text(&mut out, &path.to_string_lossy());
            }
            None => out.push(0),
        }
        put_text(&mut out, tab.name.as_deref().unwrap_or_default());
        put_text(&mut out, &tab.text);
    }
    out
}

fn decode_snapshot(bytes: &[u8]) -> Option<Vec<Recovered>> {
    fn take<'a>(bytes: &'a [u8], pos: &mut usize, len: usize) -> Option<&'a [u8]> {
        let end = pos.checked_add(len)?;
        let slice = bytes.get(*pos..end)?;
        *pos = end;
        Some(slice)
    }
    fn read_u64(bytes: &[u8], pos: &mut usize) -> Option<u64> {
        Some(u64::from_le_bytes(take(bytes, pos, 8)?.try_into().ok()?))
    }
    fn read_text(bytes: &[u8], pos: &mut usize) -> Option<String> {
        let len = usize::try_from(read_u64(bytes, pos)?).ok()?;
        String::from_utf8(take(bytes, pos, len)?.to_vec()).ok()
    }

    if bytes.get(..RECOVERY_MAGIC.len())? != RECOVERY_MAGIC {
        return None;
    }
    let mut pos = RECOVERY_MAGIC.len();
    let count = usize::try_from(read_u64(bytes, &mut pos)?).ok()?;
    let mut recovered = Vec::new();
    for _ in 0..count {
        let id = read_u64(bytes, &mut pos)?;
        let path = match take(bytes, &mut pos, 1)?[0] {
            0 => None,
            1 => Some(PathBuf::from(read_text(bytes, &mut pos)?)),
            _ => return None,
        };
        let name = read_text(bytes, &mut pos)?;
        let text = read_text(bytes, &mut pos)?;
        recovered.push(Recovered {
            id,
            path,
            name,
            text,
        });
    }
    (pos == bytes.len()).then_some(recovered)
}

/// Deletes files left by the legacy layout. Returns whether the legacy index
/// is gone, which is what makes old files unrecognisable to [`recover`].
fn remove_legacy_files(dir: &Path) -> bool {
    let index_gone = match fs::remove_file(dir.join(RECOVERY_INDEX)) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    };
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let legacy_text = name.strip_suffix(".md").is_some_and(|stem| {
                !stem.is_empty() && stem.bytes().all(|byte| byte.is_ascii_digit())
            });
            if legacy_text {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    index_gone
}

/// Atomically replaces the recovery snapshot with the dirty tabs, or removes
/// it when nothing is dirty, so a crash does not lose the text.
#[cfg(test)]
pub fn backup(dir: &Path, tabs: &[Tab]) -> io::Result<()> {
    let unsaved: Vec<&Tab> = tabs.iter().filter(|tab| tab.dirty).collect();
    if unsaved.is_empty() {
        if !dir.exists() {
            return Ok(());
        }
        fs::create_dir_all(dir)?;
        sodamd_fs::atomic_write(&dir.join(RECOVERY_SNAPSHOT), &encode_snapshot(&[]))?;
        // Commit an empty snapshot before deleting anything, so a crash during
        // cleanup cannot expose stale legacy files again.
        if remove_legacy_files(dir) {
            let _ = fs::remove_dir_all(dir);
        }
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    sodamd_fs::atomic_write(&dir.join(RECOVERY_SNAPSHOT), &encode_snapshot(&unsaved))?;
    // Cleanup is best effort and only starts after the new snapshot is in
    // place; recover prefers the snapshot over any legacy files left behind.
    let _ = remove_legacy_files(dir);
    Ok(())
}

/// Stale unsaved buffers discovered in the recovery directory at startup.
#[derive(Default)]
pub struct StaleRecovery {
    pub entries: Vec<Recovered>,
    pub files: Vec<PathBuf>,
    pub legacy: bool,
}

/// File name for this window instance's crash-recovery snapshot.
pub fn instance_snapshot_name(pid: u32, nonce: u64) -> String {
    format!("instance-{pid}-{nonce}.snapshot")
}

fn parse_instance_pid(file_name: &str) -> Option<u32> {
    let stem = file_name.strip_suffix(".snapshot")?;
    let rest = stem.strip_prefix("instance-")?;
    let (pid, _nonce) = rest.split_once('-')?;
    pid.parse().ok()
}

/// Atomically writes only this window's recovery snapshot, removing it (and the
/// directory only if empty) when there are no dirty tabs.
pub fn backup_instance(dir: &Path, snapshot_name: &str, tabs: &[Tab]) -> io::Result<()> {
    let unsaved: Vec<&Tab> = tabs.iter().filter(|tab| tab.dirty).collect();
    let target = dir.join(snapshot_name);
    if unsaved.is_empty() {
        match fs::remove_file(&target) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let _ = fs::remove_dir(dir);
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    sodamd_fs::atomic_write(&target, &encode_snapshot(&unsaved))
}

/// Recovers legacy snapshots and `instance-<pid>-<nonce>.snapshot` files whose
/// owning process is no longer running, leaving live windows untouched.
pub fn recover_stale(
    dir: &Path,
    current_snapshot: &str,
    is_pid_alive: impl Fn(u32) -> bool,
) -> io::Result<StaleRecovery> {
    let mut found = StaleRecovery::default();
    let legacy_entries = recover(dir)?;
    if !legacy_entries.is_empty() {
        found.legacy = true;
        found.entries.extend(legacy_entries);
    }
    let dir_entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error),
    };
    let mut candidates = Vec::new();
    for entry in dir_entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == current_snapshot {
            continue;
        }
        let Some(pid) = parse_instance_pid(&name) else {
            continue;
        };
        if is_pid_alive(pid) {
            continue;
        }
        candidates.push(entry.path());
    }
    candidates.sort();
    for path in candidates {
        let bytes = fs::read(&path)?;
        let entries = decode_snapshot(&bytes).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "recovery snapshot is unreadable",
            )
        })?;
        found.entries.extend(entries);
        found.files.push(path);
    }
    Ok(found)
}

/// Removes only the recovered snapshot files (never other live windows').
pub fn clear_recovered(dir: &Path, files: &[PathBuf], legacy: bool) {
    for path in files {
        let _ = fs::remove_file(path);
    }
    if legacy {
        let _ = fs::remove_file(dir.join(RECOVERY_SNAPSHOT));
        let _ = remove_legacy_files(dir);
    }
    let _ = fs::remove_dir(dir);
}

/// The buffers [`backup_instance`] left behind, if any.
///
/// A snapshot that cannot be read or decoded is an error, not "nothing to
/// recover": the caller must keep the folder untouched so the only copy of
/// the unsaved text is not overwritten by a later backup.
pub fn recover(dir: &Path) -> io::Result<Vec<Recovered>> {
    match fs::read(dir.join(RECOVERY_SNAPSHOT)) {
        Ok(bytes) => {
            return decode_snapshot(&bytes).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "recovery snapshot is unreadable",
                )
            });
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let index = match fs::read_to_string(dir.join(RECOVERY_INDEX)) {
        Ok(index) => index,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    Ok(index
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let id: u64 = parts.next()?.parse().ok()?;
            let path = parts.next()?;
            let name = parts.next()?;
            let text = fs::read_to_string(dir.join(format!("{id}.md"))).ok()?;
            Some(Recovered {
                id,
                path: (!path.is_empty()).then(|| PathBuf::from(path)),
                name: name.to_owned(),
                text,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sodamd-tabs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn dirty_tab(id: u64, path: Option<&str>, name: Option<&str>, text: &str) -> Tab {
        let mut tab = Tab::new(id);
        tab.path = path.map(PathBuf::from);
        tab.name = name.map(str::to_owned);
        tab.text = text.to_owned();
        tab.edited();
        tab
    }

    fn write_legacy(dir: &Path, entries: &[(u64, &str, &str, &str)]) {
        fs::create_dir_all(dir).unwrap();
        let mut index = String::new();
        for (id, path, name, text) in entries {
            fs::write(dir.join(format!("{id}.md")), text).unwrap();
            index.push_str(&format!("{id}\t{path}\t{name}\n"));
        }
        fs::write(dir.join(RECOVERY_INDEX), index).unwrap();
    }

    #[test]
    fn unencodable_save_is_refused_without_writing() {
        let dir = scratch("encoding");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gbk.md");
        let mut tab = Tab::new(1);
        tab.encoding = encoding_rs::GBK;
        tab.text = "ok 😀".to_owned();
        tab.edited();
        assert!(tab.unencodable());
        let error = tab.save(path.clone()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(!path.exists());
        assert!(tab.is_dirty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crlf_file_is_edited_with_lf_and_written_back_with_crlf() {
        let dir = std::env::temp_dir().join("sodamd-tabs-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crlf.md");
        std::fs::write(&path, b"one\r\ntwo\r\n").unwrap();
        let mut tab = Tab::open(1, path.clone()).unwrap();
        assert_eq!(tab.text, "one\ntwo\n");
        assert_eq!(tab.line_ending_name(), "CRLF");
        tab.text.push_str("three\n");
        tab.save(path.clone()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"one\r\ntwo\r\nthree\r\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dirty_buffers_survive_in_the_recovery_folder() {
        let dir = scratch("dirty-buffers");
        let mut saved = Tab::new(1);
        saved.text = "saved\n".to_owned();
        let mut unsaved = Tab::new(2);
        unsaved.text = "unsaved\n".to_owned();
        unsaved.path = Some(std::env::temp_dir().join("note.md"));
        unsaved.edited();

        backup(&dir, &[saved, unsaved]).unwrap();
        let recovered = recover(&dir).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].id, 2);
        assert_eq!(recovered[0].text, "unsaved\n");
        assert_eq!(
            recovered[0].path,
            Some(std::env::temp_dir().join("note.md"))
        );

        // Nothing dirty clears the folder.
        backup(&dir, &[]).unwrap();
        assert!(recover(&dir).unwrap().is_empty());
        assert!(!dir.exists());
    }

    #[test]
    fn snapshot_roundtrips_unicode_and_delimiters() {
        let dir = scratch("roundtrip");
        let tricky = "标题\t第二列\n第二行 🚀\r\n尾随制表符\t\0结束";
        let mut tabs = vec![
            dirty_tab(
                7,
                Some("D:\\文档\\笔记\t一\n二.md"),
                Some("笔记\t初稿\n.md"),
                tricky,
            ),
            dirty_tab(9, None, None, "无路径\n\t😀"),
        ];
        let mut clean = Tab::new(11);
        clean.name = Some("saved.md".to_owned());
        clean.text = "saved\n".to_owned();
        tabs.push(clean);

        backup(&dir, &tabs).unwrap();

        assert!(dir.join(RECOVERY_SNAPSHOT).is_file());
        assert!(!dir.join(RECOVERY_INDEX).exists());
        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [std::ffi::OsString::from(RECOVERY_SNAPSHOT)]);
        assert_eq!(
            recover(&dir).unwrap(),
            vec![
                Recovered {
                    id: 7,
                    path: Some(PathBuf::from("D:\\文档\\笔记\t一\n二.md")),
                    name: "笔记\t初稿\n.md".to_owned(),
                    text: tricky.to_owned(),
                },
                Recovered {
                    id: 9,
                    path: None,
                    name: String::new(),
                    text: "无路径\n\t😀".to_owned(),
                },
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_recovery_loads_and_new_backup_supersedes_it() {
        let dir = scratch("legacy");
        write_legacy(
            &dir,
            &[
                (3, "C:\\notes\\旧稿.md", "旧稿.md", "旧文本\t\n😀"),
                (4, "", "", "未命名\n"),
            ],
        );

        assert_eq!(
            recover(&dir).unwrap(),
            vec![
                Recovered {
                    id: 3,
                    path: Some(PathBuf::from("C:\\notes\\旧稿.md")),
                    name: "旧稿.md".to_owned(),
                    text: "旧文本\t\n😀".to_owned(),
                },
                Recovered {
                    id: 4,
                    path: None,
                    name: String::new(),
                    text: "未命名\n".to_owned(),
                },
            ]
        );

        let fresh = dirty_tab(8, None, Some("新稿"), "新内容\n");
        backup(&dir, &[fresh]).unwrap();

        assert!(!dir.join(RECOVERY_INDEX).exists());
        assert!(!dir.join("3.md").exists());
        assert!(!dir.join("4.md").exists());
        let recovered = recover(&dir).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].id, 8);
        assert_eq!(recovered[0].text, "新内容\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshot_wins_over_stale_legacy_files() {
        let dir = scratch("stale-legacy");
        backup(&dir, &[dirty_tab(5, None, Some("当前"), "current\n")]).unwrap();
        // Legacy files left behind (or recreated) must not override the snapshot.
        write_legacy(&dir, &[(1, "", "", "stale\n")]);

        let recovered = recover(&dir).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].id, 5);
        assert_eq!(recovered[0].text, "current\n");

        backup(&dir, &[]).unwrap();
        assert!(recover(&dir).unwrap().is_empty());
        assert!(!dir.exists());
    }

    #[test]
    fn empty_backup_clears_legacy_only_folder() {
        let dir = scratch("empty-legacy");
        write_legacy(&dir, &[(2, "", "旧稿", "stale\n")]);
        assert!(dir.exists());

        backup(&dir, &[]).unwrap();

        assert!(recover(&dir).unwrap().is_empty());
        assert!(!dir.exists());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn failed_snapshot_write_keeps_previous_snapshot() {
        let dir = scratch("atomic-failure");
        backup(&dir, &[dirty_tab(1, None, Some("旧稿"), "old\n")]).unwrap();

        #[cfg(windows)]
        let locked = {
            use std::os::windows::fs::OpenOptionsExt;
            // No delete sharing makes atomic_write's rename over it fail.
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(dir.join(RECOVERY_SNAPSHOT))
                .unwrap()
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        }

        assert!(backup(&dir, &[dirty_tab(2, None, Some("新稿"), "new\n")]).is_err());

        #[cfg(windows)]
        drop(locked);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [std::ffi::OsString::from(RECOVERY_SNAPSHOT)]);
        assert_eq!(
            recover(&dir).unwrap(),
            vec![Recovered {
                id: 1,
                path: None,
                name: "旧稿".to_owned(),
                text: "old\n".to_owned(),
            }]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unreadable_snapshot_is_reported_and_left_untouched() {
        let dir = scratch("unreadable-snapshot");
        backup(&dir, &[dirty_tab(1, None, Some("旧稿"), "old\n")]).unwrap();
        let snapshot = dir.join(RECOVERY_SNAPSHOT);

        let mut truncated = fs::read(&snapshot).unwrap();
        truncated.pop();
        fs::write(&snapshot, &truncated).unwrap();
        let error = recover(&dir).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&snapshot).unwrap(), truncated);

        let future = b"SDMDREC2\0\0\0\0\0\0\0\0".to_vec();
        fs::write(&snapshot, &future).unwrap();
        let error = recover(&dir).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&snapshot).unwrap(), future);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn editing_advances_the_document_revision() {
        let mut tab = Tab::new(1);
        let initial = tab.revision;
        tab.text.push_str("changed\n");
        tab.edited();
        assert!(tab.revision > initial);
        assert_eq!(tab.chars, 8);
        assert_eq!(tab.non_ws_chars, 7);
        let changed = tab.revision;
        tab.edited();
        assert!(tab.revision > changed);
    }

    #[test]
    fn toggling_the_line_ending_marks_the_tab_dirty() {
        let mut tab = Tab::new(1);
        tab.text = "a\nb\n".to_owned();
        assert_eq!(tab.line_ending_name(), "LF");
        tab.toggle_line_ending();
        assert_eq!(tab.line_ending_name(), "CRLF");
        assert!(tab.is_dirty());
    }

    #[test]
    fn instance_backup_does_not_clobber_other_live_window() {
        let dir = scratch("instance-live");
        let a = instance_snapshot_name(1001, 1);
        let b = instance_snapshot_name(1002, 2);
        backup_instance(&dir, &a, &[dirty_tab(1, None, Some("A"), "alpha")]).unwrap();
        backup_instance(&dir, &b, &[dirty_tab(2, None, Some("B"), "beta")]).unwrap();
        // Window B becoming clean must leave Window A's snapshot intact.
        backup_instance(&dir, &b, &[Tab::new(2)]).unwrap();
        assert!(dir.join(&a).exists());
        assert!(!dir.join(&b).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recover_stale_skips_live_pids_and_recovers_dead_pids() {
        let dir = scratch("instance-stale");
        let live = instance_snapshot_name(2001, 1);
        let dead = instance_snapshot_name(2002, 2);
        let current = instance_snapshot_name(2003, 3);
        backup_instance(&dir, &live, &[dirty_tab(1, None, Some("Live"), "keep")]).unwrap();
        backup_instance(&dir, &dead, &[dirty_tab(2, None, Some("Dead"), "recover")]).unwrap();

        let stale = recover_stale(&dir, &current, |pid| pid == 2001).unwrap();
        assert_eq!(stale.entries.len(), 1);
        assert_eq!(stale.entries[0].text, "recover");
        assert_eq!(stale.files, vec![dir.join(&dead)]);

        clear_recovered(&dir, &stale.files, stale.legacy);
        assert!(!dir.join(&dead).exists());
        assert!(dir.join(&live).exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
