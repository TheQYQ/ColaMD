//! Cleanup planning for a document's local image attachments.
//!
//! [`plan_cleanup`] decides which candidate images are no longer referenced
//! by any text the user can still edit: Markdown and plain-text files under
//! the workspace plus every open tab's in-memory text. The decision is
//! conservative on purpose — an image is only listed as an orphan when its
//! file name does not occur anywhere in the scanned text. Whatever is listed
//! is later moved into the assets' quarantine, never deleted, and anything
//! this scan cannot read aborts the plan instead of leaving part of the
//! workspace unchecked.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

/// Result of planning an asset cleanup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetCleanup {
    /// The document whose assets were checked, exactly as passed to
    /// [`plan_cleanup`].
    pub document: PathBuf,
    /// Candidate paths that no scanned text refers to, in the order they were
    /// passed in `candidates`.
    pub orphans: Vec<PathBuf>,
}

/// Plans which of `candidates` are safe to move out of a document's assets.
///
/// The scanned text is:
/// - every regular `.md`, `.markdown` or `.txt` file below `workspace` (when
///   provided) and below `document`'s parent directory, decoded with
///   `colamd_fs::read_text_file`. Scanning both roots lets a sibling document
///   outside the workspace protect an image. Extension matching is ASCII
///   case-insensitive; directories named `.git`, `node_modules`, `target`,
///   `.colamd-trash` or ending in `.assets` are skipped, as are symbolic
///   links to directories. Symbolic links to files are read, and no directory
///   is visited twice;
/// - every text in `open_documents`, including tabs outside the workspace,
///   unsaved contents, and tabs that do not have a path yet;
/// - `current_text`, which belongs to `document`.
///
/// `current_text` is authoritative for `document`: any scanned on-disk text
/// and any `open_documents` entry for the same path is replaced by it. Entries
/// with `None` paths have no on-disk identity and are always combined. The
/// other sources are combined, so a stale reference in a disk file or another
/// tab can only keep an image.
///
/// A candidate is kept whenever its file name occurs in any scanned text as a
/// substring (Markdown images, reference-style links, HTML, comments and code
/// all count equally). The comparison ignores Unicode case, decodes common
/// percent-encoding such as `%20`, and drops backslashes used in escapes or
/// Windows separators. It is deliberately biased towards keeping: matching is
/// by substring, so a longer name can protect a shorter one. A candidate without
/// a file name is kept. A candidate becomes an orphan only when no scanned
/// text contains it.
///
/// Returns an error when a scan root is missing or is not a directory, when a
/// directory cannot be listed, or when a scanned text file cannot be read; an
/// incomplete scan never yields a plan. When `candidates` is empty the roots
/// are still validated but nothing is walked. `AssetCleanup.document` is the
/// caller's `document` path unchanged, and every orphan is the matching
/// candidate path unchanged.
pub fn plan_cleanup(
    document: &Path,
    candidates: &[PathBuf],
    current_text: &str,
    open_documents: &[(Option<&Path>, &str)],
    workspace: Option<&Path>,
) -> io::Result<AssetCleanup> {
    let document_root = document
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let roots: Vec<&Path> = workspace
        .map(|workspace| vec![workspace, document_root])
        .unwrap_or_else(|| vec![document_root]);
    for root in &roots {
        let metadata = std::fs::metadata(root)?;
        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("scan root is not a directory: {}", root.display()),
            ));
        }
    }
    if candidates.is_empty() {
        return Ok(AssetCleanup {
            document: document.to_path_buf(),
            orphans: Vec::new(),
        });
    }

    let mut disk_texts = BTreeMap::new();
    let mut visited = HashSet::new();
    for root in roots {
        scan_directory(root, &mut visited, &mut disk_texts)?;
    }

    let document_key = path_key(document);
    let mut sources: Vec<&str> = Vec::new();
    for (path, text) in &disk_texts {
        if *path != document_key && !text.is_empty() {
            sources.push(text.as_str());
        }
    }
    for &(path, text) in open_documents {
        if !path.is_some_and(|path| path_key(path) == document_key) && !text.is_empty() {
            sources.push(text);
        }
    }
    if !current_text.is_empty() {
        sources.push(current_text);
    }

    let haystacks: Vec<String> = sources.into_iter().flat_map(folded_variants).collect();

    let mut orphans = Vec::new();
    for candidate in candidates {
        if !is_referenced(candidate, &haystacks) {
            orphans.push(candidate.clone());
        }
    }
    Ok(AssetCleanup {
        document: document.to_path_buf(),
        orphans,
    })
}

/// Walks `dir` and records every scanned text file in `texts`, keyed by its
/// canonical path so linked or repeated entries are only read once.
fn scan_directory(
    dir: &Path,
    visited: &mut HashSet<PathBuf>,
    texts: &mut BTreeMap<PathBuf, String>,
) -> io::Result<()> {
    let key = std::fs::canonicalize(dir)?;
    if !visited.insert(key) {
        return Ok(());
    }
    let mut entries = std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            if !skip_directory(&entry.file_name()) {
                scan_directory(&path, visited, texts)?;
            }
            continue;
        }
        if !is_text_document(&path) {
            continue;
        }
        if file_type.is_symlink() {
            // Follow links to files so references in linked notes are seen,
            // but never enter linked directories (and so no link cycles).
            let metadata = match std::fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
            };
            if !metadata.is_file() {
                continue;
            }
        } else if !file_type.is_file() {
            continue;
        }
        let file_key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if texts.contains_key(&file_key) {
            continue;
        }
        texts.insert(file_key, colamd_fs::read_text_file(&path)?.text);
    }
    Ok(())
}

/// Whether a directory entry is one the workspace scan must not enter.
fn skip_directory(name: &OsStr) -> bool {
    let lower = name.to_string_lossy().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git" | "node_modules" | "target" | ".colamd-trash"
    ) || lower.ends_with(".assets")
}

/// Whether `path` names a Markdown or plain-text document.
fn is_text_document(path: &Path) -> bool {
    path.extension().and_then(OsStr::to_str).is_some_and(|ext| {
        ext.eq_ignore_ascii_case("md")
            || ext.eq_ignore_ascii_case("markdown")
            || ext.eq_ignore_ascii_case("txt")
    })
}

/// Stable identity for a document path, so a tab and the file the walk found
/// compare equal even when one is relative or uses a different spelling.
fn path_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

/// Whether any scanned text may mention `candidate`.
fn is_referenced(candidate: &Path, haystacks: &[String]) -> bool {
    let Some(file_name) = candidate.file_name() else {
        // Nothing to look for; keep instead of guessing.
        return true;
    };
    let name = file_name.to_string_lossy();
    if name.is_empty() {
        return true;
    }
    folded_variants(&name).into_iter().any(|needle| {
        needle.is_empty()
            || haystacks
                .iter()
                .any(|haystack| haystack.contains(needle.as_str()))
    })
}

/// The forms of a file name or document text used for reference matching:
/// case-folded, percent-decoded, and percent-decoded without backslashes.
fn folded_variants(text: &str) -> Vec<String> {
    let mut variants = Vec::with_capacity(3);
    let mut push = |variant: String| {
        if !variants.contains(&variant) {
            variants.push(variant);
        }
    };
    push(fold_for_match(text));
    let decoded = percent_decode(text);
    push(fold_for_match(&decoded));
    if decoded.contains('\\') {
        let unescaped: String = decoded.chars().filter(|&ch| ch != '\\').collect();
        push(fold_for_match(&unescaped));
    }
    variants
}

/// Decodes `%XX` escapes as UTF-8 bytes, leaving malformed escapes literal.
fn percent_decode(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    if !bytes.contains(&b'%') {
        return Cow::Borrowed(text);
    }
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
        {
            decoded.push((high << 4) | low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    match String::from_utf8(decoded) {
        Ok(text) => Cow::Owned(text),
        Err(err) => Cow::Owned(String::from_utf8_lossy(err.as_bytes()).into_owned()),
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Case-folds `text` so common case variants produce the same bytes for
/// substring matching.
fn fold_for_match(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for ch in text.chars() {
        for lower in ch.to_lowercase() {
            match lower {
                // Full case-fold mappings that `to_lowercase` does not cover.
                'ß' => folded.push_str("ss"),
                'ς' => folded.push('σ'),
                'ſ' => folded.push('s'),
                'µ' => folded.push('μ'),
                _ => folded.push(lower),
            }
        }
    }
    folded
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    /// Unique scratch directory, removed when the test ends (also on panic).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "colamd-assets-{label}-{}-{nanos}-{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn write(&self, relative: &str, text: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create fixture directory");
            }
            fs::write(&path, text).expect("write fixture");
            path
        }

        fn asset(&self, relative: &str) -> PathBuf {
            self.write(relative, "")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn nested_workspace_documents_keep_referenced_assets() {
        let dir = TempDir::new("nested");
        let workspace = dir.path();
        let document = dir.write("guide.md", "# Guide\n");
        dir.write("notes/deep/inline.md", "![diagram](diagram.png)\n");
        dir.write(
            "notes/refs.markdown",
            "![second][id]\n\n[id]: <second.PNG>\n",
        );
        dir.write("notes/html.MD", "<img src=\"third image.png\" alt=\"x\">\n");
        dir.write("plain/readme.txt", "Plain text points at plain.png too.\n");
        let diagram = dir.asset("guide.assets/diagram.png");
        let orphan = dir.asset("guide.assets/orphan.png");
        let second = dir.asset("guide.assets/second.PNG");
        let third = dir.asset("guide.assets/third image.png");
        let plain = dir.asset("guide.assets/plain.png");

        let plan = plan_cleanup(
            &document,
            &[diagram.clone(), orphan.clone(), second, third, plain],
            "# Guide\n",
            &[],
            Some(workspace),
        )
        .expect("cleanup plan");

        assert_eq!(plan.document, document);
        assert_eq!(plan.orphans, vec![orphan]);
    }

    #[test]
    fn open_tab_and_current_text_keep_unsaved_references() {
        let dir = TempDir::new("open-tabs");
        let workspace = dir.path().join("workspace");
        fs::create_dir_all(&workspace).expect("create workspace");
        let document = workspace.join("doc.md");
        fs::write(&document, "").expect("write document");
        let tab_only = dir.asset("doc.assets/tab-only.png");
        let current_only = dir.asset("doc.assets/current-only.png");
        let orphan = dir.asset("doc.assets/orphan.png");
        // The tab is unsaved and has no path yet.
        let open = vec![(None, "见 ![x](tab-only.png)")];

        let plan = plan_cleanup(
            &document,
            &[tab_only, current_only, orphan.clone()],
            "当前未保存文本 ![y](current-only.png)",
            &open,
            Some(&workspace),
        )
        .expect("cleanup plan");

        assert_eq!(plan.orphans, vec![orphan]);
    }

    #[test]
    fn current_text_overrides_stale_text_for_the_same_document() {
        let dir = TempDir::new("override");
        let workspace = dir.path();
        let document = dir.write("doc.md", "![old](removed.png)\n");
        let removed = dir.asset("doc.assets/removed.png");
        let open = vec![(Some(document.as_path()), "![stale](removed.png)\n")];

        let plan = plan_cleanup(
            &document,
            std::slice::from_ref(&removed),
            "the reference was deleted in the editor",
            &open,
            Some(workspace),
        )
        .expect("cleanup plan");

        assert_eq!(plan.orphans, vec![removed]);
    }

    #[test]
    fn different_names_and_substrings_are_distinguished_conservatively() {
        let dir = TempDir::new("names");
        let workspace = dir.path();
        let text = "![cathedral](cathedral.png)\n\nOld name: hero.png.bak\n";
        let document = dir.write("doc.md", text);
        let cathedral = dir.asset("doc.assets/cathedral.png");
        let hero = dir.asset("doc.assets/hero.png");
        let cat = dir.asset("doc.assets/cat.png");
        let dog = dir.asset("doc.assets/dog.png");

        let plan = plan_cleanup(
            &document,
            &[cathedral, cat.clone(), hero, dog.clone()],
            text,
            &[],
            Some(workspace),
        )
        .expect("cleanup plan");

        // `cathedral.png` and the longer `hero.png.bak` protect their images;
        // `cathedral.png` does not contain `cat.png`, so the shorter name is
        // not protected by it.
        assert_eq!(plan.orphans, vec![cat, dog]);
    }

    #[test]
    fn skipped_directories_and_non_text_files_do_not_keep_candidates() {
        let dir = TempDir::new("skipped");
        let workspace = dir.path();
        let document = dir.write("doc.md", "");
        let ignored = [
            ("git.png", ".git/notes.md"),
            ("modules.png", "node_modules/pkg/readme.md"),
            ("target.png", "target/out.md"),
            ("asset-note.png", "doc.assets/notes.md"),
            ("trash.png", ".colamd-trash/old.md"),
            ("json.png", "notes.json"),
        ];
        for (name, fixture) in ignored {
            dir.write(fixture, &format!("![{name}]({name})\n"));
        }
        let candidates: Vec<PathBuf> = ignored
            .iter()
            .map(|(name, _)| dir.asset(&format!("doc.assets/{name}")))
            .collect();

        let plan =
            plan_cleanup(&document, &candidates, "", &[], Some(workspace)).expect("cleanup plan");

        assert_eq!(plan.orphans, candidates);
    }

    #[test]
    fn case_percent_encoding_backslash_and_unicode_variants_match() {
        let dir = TempDir::new("variants");
        let workspace = dir.path();
        let text = concat!(
            "![a](Photo.PNG)\n",
            "![b](diagram%201.png)\n",
            "![c](my\\_image.png)\n",
            "![e](résumé.png)\n",
            "![f](ÜBER.PNG)\n",
            "![h](%E4%B8%AD%E6%96%87%20%E5%9B%BE.png)\n",
        );
        let document = dir.write("doc.md", text);
        let orphan = dir.asset("doc.assets/orphan.png");
        let candidates = vec![
            dir.asset("doc.assets/photo.png"),
            dir.asset("doc.assets/diagram 1.png"),
            dir.asset("doc.assets/my_image.png"),
            dir.asset("doc.assets/résumé.png"),
            dir.asset("doc.assets/über.png"),
            dir.asset("doc.assets/中文 图.png"),
            orphan.clone(),
        ];

        let plan =
            plan_cleanup(&document, &candidates, text, &[], Some(workspace)).expect("cleanup plan");

        assert_eq!(plan.orphans, vec![orphan]);
    }

    #[test]
    fn workspace_none_uses_document_parent_directory() {
        let dir = TempDir::new("default-root");
        let document = dir.write("sub/doc.md", "");
        dir.write("sub/nested/ref.md", "![pic](pic.png)\n");
        let pic = dir.asset("sub/doc.assets/pic.png");
        let orphan = dir.asset("sub/doc.assets/orphan.png");

        let plan =
            plan_cleanup(&document, &[pic, orphan.clone()], "", &[], None).expect("cleanup plan");

        assert_eq!(plan.orphans, vec![orphan]);
    }

    #[test]
    fn sibling_documents_outside_the_workspace_are_scanned() {
        let dir = TempDir::new("outside-workspace");
        let workspace = dir.path().join("workspace");
        fs::create_dir_all(&workspace).expect("create workspace");
        let document = dir.write("elsewhere/doc.md", "");
        dir.write("elsewhere/sibling.md", "![pic](sibling.png)\n");
        let sibling = dir.asset("elsewhere/doc.assets/sibling.png");
        let orphan = dir.asset("elsewhere/doc.assets/orphan.png");

        let plan = plan_cleanup(
            &document,
            &[sibling, orphan.clone()],
            "",
            &[],
            Some(&workspace),
        )
        .expect("cleanup plan");

        assert_eq!(plan.orphans, vec![orphan]);
    }

    #[test]
    fn missing_or_non_directory_root_returns_error() {
        let dir = TempDir::new("root-errors");
        let missing = dir.path().join("missing");
        let document = missing.join("doc.md");
        let candidates = vec![dir.path().join("doc.assets/pic.png")];

        assert!(plan_cleanup(&document, &candidates, "", &[], None).is_err());
        assert!(plan_cleanup(&document, &candidates, "", &[], Some(&missing)).is_err());
        assert!(plan_cleanup(&document, &[], "", &[], Some(&missing)).is_err());

        let file = dir.write("not-a-directory.md", "");
        assert!(plan_cleanup(&document, &candidates, "", &[], Some(&file)).is_err());

        // An unsaved document inside an existing folder is scanned from its
        // folder even though the document itself is not on disk yet.
        let existing = dir.path().join("existing");
        fs::create_dir_all(&existing).expect("create folder");
        let plan = plan_cleanup(&existing.join("new.md"), &candidates, "", &[], None)
            .expect("cleanup plan");
        let orphans = plan.orphans;
        assert_eq!(orphans, candidates);
        assert_eq!(plan.document, existing.join("new.md"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn unreadable_text_document_returns_error() {
        let dir = TempDir::new("unreadable");
        let workspace = dir.path();
        let document = dir.write("doc.md", "");
        let unreadable = dir.write("locked.md", "![pic](pic.png)\n");
        let candidate = dir.asset("doc.assets/pic.png");

        #[cfg(windows)]
        let locked = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&unreadable)
                .expect("lock text document")
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000))
                .expect("make text document unreadable");
        }

        let result = plan_cleanup(&document, &[candidate], "", &[], Some(workspace));

        #[cfg(windows)]
        drop(locked);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o644))
                .expect("restore permissions");
        }

        assert!(result.is_err(), "an unreadable text must abort the plan");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_directory_returns_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("unreadable-dir");
        let workspace = dir.path();
        let document = dir.write("doc.md", "");
        let private = dir.path().join("private");
        fs::create_dir_all(&private).expect("create private dir");
        fs::write(private.join("notes.md"), "![pic](pic.png)\n").expect("write notes");
        fs::set_permissions(&private, fs::Permissions::from_mode(0o000)).expect("lock dir");
        let candidate = dir.asset("doc.assets/pic.png");

        let result = plan_cleanup(&document, &[candidate], "", &[], Some(workspace));
        let _ = fs::set_permissions(&private, fs::Permissions::from_mode(0o755));

        assert!(
            result.is_err(),
            "an unlistable directory must abort the plan"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_directories_are_not_followed_but_linked_files_are() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("symlinks");
        let workspace = dir.path().join("workspace");
        fs::create_dir_all(&workspace).expect("create workspace");
        let document = workspace.join("doc.md");
        fs::write(&document, "").expect("write document");

        let outside = dir.path().join("outside");
        fs::create_dir_all(&outside).expect("create outside dir");
        fs::write(outside.join("note.md"), "![linked](linked.png)\n").expect("write note");
        fs::write(outside.join("hidden.md"), "![dir](dir-only.png)\n").expect("write hidden");
        // A link to a file is read, but linked directories (including a link
        // back to the workspace root) are never entered, so `hidden.md` is not
        // scanned and the walk terminates.
        symlink(outside.join("note.md"), workspace.join("alias.md")).expect("link file");
        symlink(&outside, workspace.join("linked")).expect("link dir");
        symlink(&workspace, workspace.join("loop")).expect("link loop");

        let linked = dir.asset("doc.assets/linked.png");
        let dir_only = dir.asset("doc.assets/dir-only.png");
        let plan = plan_cleanup(
            &document,
            &[linked, dir_only.clone()],
            "",
            &[],
            Some(&workspace),
        )
        .expect("cleanup plan");

        assert_eq!(plan.orphans, vec![dir_only]);
    }
}
