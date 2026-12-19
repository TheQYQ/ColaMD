//! Open documents and the folder tree in the sidebar: their text, where they
//! came from, and how they go back to disk in the encoding they arrived in.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use colamd_document::outline::{Heading, outline};
use colamd_fs::FileWatcher;
use encoding_rs::Encoding;

/// One open document.
pub struct Tab {
    /// Stable identity, so per-document widget state survives switching tabs.
    pub id: u64,
    pub path: Option<PathBuf>,
    pub text: String,
    /// File name of `path`; `None` until the document is first saved.
    name: Option<String>,
    dirty: bool,
    encoding: &'static Encoding,
    had_bom: bool,
    /// The file uses CRLF line endings; the text in memory always has LF.
    crlf: bool,
    /// Reports the file changing under us, when it exists on disk.
    watcher: Option<FileWatcher>,
    /// What the shell shows about the text; refreshed by [`Tab::edited`].
    pub outline: Vec<Heading>,
    pub lines: usize,
    pub words: usize,
}

impl Tab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            path: None,
            text: String::new(),
            name: None,
            dirty: false,
            encoding: encoding_rs::UTF_8,
            had_bom: false,
            crlf: false,
            watcher: None,
            outline: Vec::new(),
            lines: 0,
            words: 0,
        }
    }

    /// Reads `path`, keeping its encoding and BOM so that a save writes the
    /// file back the way it was found.
    pub fn open(id: u64, path: PathBuf) -> io::Result<Self> {
        let file = colamd_fs::read_text_file(&path)?;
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
        let watcher = FileWatcher::new(&path).ok();
        let mut tab = Self {
            path: Some(path),
            name,
            encoding: file.encoding,
            had_bom: file.had_bom,
            watcher,
            crlf,
            text,
            ..Self::new(id)
        };
        tab.refresh();
        Ok(tab)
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

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Call whenever `text` changed.
    pub fn edited(&mut self) {
        self.dirty = true;
        self.refresh();
    }

    /// Recomputes what the shell shows about the text.
    pub fn refresh(&mut self) {
        self.outline = outline(&self.text);
        self.lines = self.text.lines().count();
        self.words = count_words(&self.text);
    }

    /// Writes to `path` and marks the text saved.
    pub fn save(&mut self, path: PathBuf) -> io::Result<()> {
        let text = if self.crlf {
            std::borrow::Cow::Owned(self.text.replace('\n', "\r\n"))
        } else {
            std::borrow::Cow::Borrowed(self.text.as_str())
        };
        let bytes = colamd_fs::encode_text(&text, self.encoding, self.had_bom);
        colamd_fs::atomic_write(&path, &bytes)?;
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

    /// Starts watching the file afresh, dropping any pending events.
    pub fn rearm(&mut self) {
        self.watcher = self
            .path
            .as_deref()
            .and_then(|path| FileWatcher::new(path).ok());
    }

    /// Marks the text as not needing a save, for "don't save".
    pub fn discard(&mut self) {
        self.dirty = false;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crlf_file_is_edited_with_lf_and_written_back_with_crlf() {
        let dir = std::env::temp_dir().join("colamd-tabs-test");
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
}
