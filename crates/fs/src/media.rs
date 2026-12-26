//! Local image import: copies or saves raw image bytes beside a document
//! in its sibling `<file_stem>.assets` directory without overwriting any
//! existing attachment. It also lists those attachments and moves selected
//! ones into a hidden quarantine folder inside the assets directory, from
//! which they can be recovered manually.
//!
//! Image bytes are stored verbatim; nothing here decodes or re-encodes
//! them. Failures are reported through `io::Result` and never leave a
//! partial attachment behind.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::io::atomic_write;

/// Hidden directory inside an assets directory that holds quarantined images.
const TRASH_DIR_NAME: &str = ".sodamd-trash";

/// Image extensions accepted for import and file pickers, in lowercase.
///
/// [`is_image_file`] matches against this list ASCII-case-insensitively,
/// so callers that build picker filters or drop targets reuse the exact
/// same set of formats the importer accepts.
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];

/// Returns whether `path` has a supported image extension.
///
/// The check is ASCII-case-insensitive and looks only at the extension
/// of the last path segment; the file need not exist.
pub fn is_image_file(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(is_supported_extension)
}

/// Maximum image size accepted by [`import_image`].
const MAX_IMPORT_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// Imports the image at `source` beside `document`.
///
/// The source bytes are copied verbatim through [`save_image`], using the
/// source's file name as the attachment name. The returned path is the
/// absolute path of the newly written image inside the document's assets
/// directory; an existing attachment is never overwritten.
pub fn import_image(document: &Path, source: &Path) -> io::Result<PathBuf> {
    let file_name = source
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| invalid_input("image source must have a UTF-8 file name"))?;
    // Validate the extension and size before reading bytes into memory.
    let _ = split_image_name(file_name)?;
    let meta = std::fs::metadata(source)?;
    if !meta.is_file() || meta.len() > MAX_IMPORT_IMAGE_BYTES {
        return Err(invalid_input("image source must be a file under 32 MiB"));
    }
    let bytes = std::fs::read(source)?;
    save_image(document, file_name, &bytes)
}

/// Returns the assets directory belonging to `document`.
///
/// The directory is named `<file_stem>.assets` beside the document, or
/// `assets` when the document has no non-empty stem; a relative `document`
/// is resolved against the current directory first. The result is derived
/// from the path alone: nothing is created or checked, and a document path
/// without a parent still yields a deterministic path. [`save_image`]
/// writes new attachments into this directory.
pub fn assets_dir(document: &Path) -> PathBuf {
    let document = if document.is_absolute() {
        document.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|current_dir| current_dir.join(document))
            .unwrap_or_else(|_| document.to_path_buf())
    };
    let mut name = OsString::new();
    match document.file_stem().filter(|stem| !stem.is_empty()) {
        Some(stem) => {
            name.push(stem);
            name.push(".assets");
        }
        None => name.push("assets"),
    }
    document.parent().unwrap_or(document.as_path()).join(name)
}

/// Saves raw image `bytes` beside `document` under `file_name`.
///
/// `document` must have a file name and a parent path, and `file_name`
/// must be a single path segment with a supported image extension (see
/// [`IMAGE_EXTENSIONS`]); otherwise [`ErrorKind::InvalidInput`] is
/// returned without touching the filesystem. The attachment lives in
/// [`assets_dir`]; the assets directory is created (with parents) if needed.
/// The extension is lowercased; the stem keeps its original case.
///
/// If `stem.ext` already exists, `stem-2.ext`, `stem-3.ext`, ... are tried
/// until a free name is claimed with `create_new`. The placeholder is then
/// replaced atomically and removed if writing fails, so a failed save
/// leaves neither a partial file nor a stale placeholder. Returns the
/// absolute path of the saved image.
pub fn save_image(document: &Path, file_name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let (stem, extension) = split_image_name(file_name)?;
    if document.file_name().is_none() {
        return Err(invalid_input(
            "document path must have a file name and a parent directory",
        ));
    }
    let document = if document.is_absolute() {
        document.to_path_buf()
    } else {
        std::env::current_dir()?.join(document)
    };
    if document.parent().is_none() {
        return Err(invalid_input("document path must have a parent directory"));
    }
    let assets = assets_dir(&document);
    match std::fs::symlink_metadata(&assets) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(invalid_input(format!(
                "assets directory must not be a symlink: {}",
                assets.display()
            )));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                format!("assets path is not a directory: {}", assets.display()),
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {
            std::fs::create_dir_all(&assets)?;
        }
        Err(error) => return Err(error),
    }

    let mut index = 1u64;
    loop {
        let mut candidate_name = String::from(stem);
        if index > 1 {
            candidate_name.push_str(&format!("-{index}"));
        }
        candidate_name.push('.');
        candidate_name.push_str(&extension);
        let candidate = assets.join(candidate_name);

        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(placeholder) => {
                // Release the handle before `atomic_write` renames over the
                // placeholder; Windows refuses to replace an open file.
                drop(placeholder);
                if let Err(err) = atomic_write(&candidate, bytes) {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(err);
                }
                return Ok(candidate);
            }
            // Directories occupying a candidate name surface as
            // `AlreadyExists` on Unix but as a permission error on Windows.
            Err(err) if err.kind() == ErrorKind::AlreadyExists || candidate.is_dir() => {
                index += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Lists the image attachments directly inside `document`'s assets directory.
///
/// Only regular files whose names pass [`is_image_file`] are returned;
/// subdirectories (including the `.sodamd-trash` quarantine), symbolic links
/// and other entries are skipped. The paths are sorted so repeated scans of
/// an unchanged directory return the same order. A missing assets directory
/// yields an empty list; other I/O errors, such as permission failures or a
/// non-directory assets path, are returned to the caller.
pub fn list_images(document: &Path) -> io::Result<Vec<PathBuf>> {
    let assets = assets_dir(document);
    let entries = match std::fs::read_dir(&assets) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            // Some platforms report a non-directory assets path as `NotFound`
            // from `read_dir`; only a truly absent path means "no images".
            return match std::fs::symlink_metadata(&assets) {
                Err(meta_err) if meta_err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
                Ok(metadata) if metadata.is_dir() => Err(err),
                Ok(_) => Err(io::Error::new(
                    ErrorKind::NotADirectory,
                    format!("assets path is not a directory: {}", assets.display()),
                )),
                Err(meta_err) => Err(meta_err),
            };
        }
        Err(err) => return Err(err),
    };
    let mut images = Vec::new();
    for entry in entries {
        let entry = entry?;
        // `file_type` inspects the entry itself without following symbolic
        // links, so links to images elsewhere are never listed or moved.
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if is_image_file(&path) {
            images.push(path);
        }
    }
    images.sort();
    Ok(images)
}

/// Outcome of a successful [`quarantine_images`] call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quarantine {
    /// The freshly created directory inside
    /// `<assets>/.sodamd-trash/` that now holds the moved images.
    pub directory: PathBuf,
    /// The source paths that were moved, in the order they were requested.
    pub moved: Vec<PathBuf>,
}

/// Moves `images` out of `document`'s assets directory into a hidden
/// quarantine folder without deleting anything.
///
/// Every entry of `images` must be an existing regular image file directly
/// inside [`assets_dir`]`(document)`, as returned by [`list_images`]; an
/// empty list, unsupported extensions, directories, symbolic links,
/// duplicate entries and paths whose canonical location is outside the
/// assets directory are rejected with [`ErrorKind::InvalidInput`], and a
/// missing image is reported as [`ErrorKind::NotFound`]. All inputs are
/// validated before anything is created or moved.
///
/// The images are renamed one by one into a freshly created
/// `<assets>/.sodamd-trash/<unique>/` directory. A new unique directory is
/// claimed with `create_dir` on every call, so existing quarantine
/// directories, files and images are never overwritten. If a rename fails
/// partway through, already moved images are renamed back on a best-effort
/// basis and the error is returned; any image that cannot be moved back
/// stays in quarantine rather than being deleted. Images that were not
/// selected are left untouched.
pub fn quarantine_images(document: &Path, images: &[PathBuf]) -> io::Result<Quarantine> {
    quarantine_images_with(document, images, |from, to| std::fs::rename(from, to))
}

fn quarantine_images_with(
    document: &Path,
    images: &[PathBuf],
    move_file: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<Quarantine> {
    let assets = assets_dir(document);
    let candidates = validate_quarantine_inputs(&assets, images)?;

    let (trash_dir, created_trash_dir) = ensure_trash_dir(&assets)?;
    let directory = match create_quarantine_dir(&trash_dir) {
        Ok(directory) => directory,
        Err(err) => {
            if created_trash_dir {
                let _ = std::fs::remove_dir(&trash_dir);
            }
            return Err(err);
        }
    };
    match move_images(&candidates, &directory, move_file) {
        Ok(moved) => Ok(Quarantine { directory, moved }),
        Err(err) => {
            // `remove_dir` only removes empty directories, so an image whose
            // rollback failed stays safely in quarantine instead of being
            // deleted.
            let _ = std::fs::remove_dir(&directory);
            if created_trash_dir {
                let _ = std::fs::remove_dir(&trash_dir);
            }
            Err(err)
        }
    }
}

struct QuarantineCandidate {
    /// The caller's path, used as the rename source and reported in
    /// [`Quarantine::moved`].
    path: PathBuf,
    /// The on-disk file name used for the quarantine destination.
    file_name: OsString,
}

fn validate_quarantine_inputs(
    assets: &Path,
    images: &[PathBuf],
) -> io::Result<Vec<QuarantineCandidate>> {
    if images.is_empty() {
        return Err(invalid_input("no images to quarantine"));
    }
    let canonical_assets = std::fs::canonicalize(assets)?;
    if !std::fs::metadata(&canonical_assets)?.is_dir() {
        return Err(invalid_input(format!(
            "assets path is not a directory: {}",
            assets.display()
        )));
    }
    let mut seen = HashSet::with_capacity(images.len());
    let mut candidates = Vec::with_capacity(images.len());
    for image in images {
        if image.file_name().is_none() {
            return Err(invalid_input(format!(
                "image path has no file name: {}",
                image.display()
            )));
        }
        if !is_image_file(image) {
            return Err(invalid_input(format!(
                "not a supported image file: {}",
                image.display()
            )));
        }
        // `symlink_metadata` inspects the entry itself, so symbolic links and
        // directories named like images are rejected before any move.
        if !std::fs::symlink_metadata(image)?.file_type().is_file() {
            return Err(invalid_input(format!(
                "image is not a regular file: {}",
                image.display()
            )));
        }
        // Canonicalizing both sides resolves `..` segments, Windows case
        // differences and directory links, and rejects files reached through
        // a subdirectory or linked in from outside the assets directory.
        let canonical_image = std::fs::canonicalize(image)?;
        if canonical_image.parent() != Some(canonical_assets.as_path()) {
            return Err(invalid_input(format!(
                "image is not directly inside the assets directory: {}",
                image.display()
            )));
        }
        let file_name = canonical_image
            .file_name()
            .ok_or_else(|| {
                invalid_input(format!("image path has no file name: {}", image.display()))
            })?
            .to_os_string();
        if !seen.insert(canonical_image) {
            return Err(invalid_input(format!(
                "duplicate image path: {}",
                image.display()
            )));
        }
        candidates.push(QuarantineCandidate {
            path: image.clone(),
            file_name,
        });
    }
    Ok(candidates)
}

/// Ensures `<assets>/.sodamd-trash` exists as a real directory, returning it
/// together with whether this call created it.
fn ensure_trash_dir(assets: &Path) -> io::Result<(PathBuf, bool)> {
    let trash_dir = assets.join(TRASH_DIR_NAME);
    match std::fs::create_dir(&trash_dir) {
        Ok(()) => Ok((trash_dir, true)),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            let metadata = std::fs::symlink_metadata(&trash_dir)?;
            if metadata.file_type().is_dir() {
                Ok((trash_dir, false))
            } else {
                Err(io::Error::new(
                    ErrorKind::AlreadyExists,
                    format!(
                        "quarantine path is not a directory: {}",
                        trash_dir.display()
                    ),
                ))
            }
        }
        Err(err) => Err(err),
    }
}

fn create_quarantine_dir(trash_dir: &Path) -> io::Result<PathBuf> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let base = format!(
        "quarantine-{}-{}-{}",
        elapsed.as_secs(),
        elapsed.subsec_nanos(),
        std::process::id()
    );
    create_unique_dir(trash_dir, &base)
}

/// Maximum numeric suffix tried before giving up on a free quarantine name.
const MAX_QUARANTINE_SUFFIX: u32 = 10_000;

/// Creates `trash_dir/<base>` or `trash_dir/<base>-<n>` and returns the path
/// it actually created. Existing entries are never reused or overwritten.
fn create_unique_dir(trash_dir: &Path, base: &str) -> io::Result<PathBuf> {
    let mut suffix = 0u32;
    loop {
        let name = if suffix == 0 {
            base.to_owned()
        } else {
            format!("{base}-{suffix}")
        };
        let candidate = trash_dir.join(name);
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err)
                if err.kind() == ErrorKind::AlreadyExists && suffix < MAX_QUARANTINE_SUFFIX =>
            {
                suffix += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

fn move_images(
    candidates: &[QuarantineCandidate],
    quarantine_dir: &Path,
    mut move_file: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<Vec<PathBuf>> {
    let mut moved = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let destination = quarantine_dir.join(&candidate.file_name);
        if let Err(err) = move_file(&candidate.path, &destination) {
            for done in candidates[..moved.len()].iter().rev() {
                let quarantined = quarantine_dir.join(&done.file_name);
                // Roll back with the real rename, best effort: a failed
                // restore leaves the image in quarantine, never deletes it.
                let _ = std::fs::rename(&quarantined, &done.path);
            }
            return Err(err);
        }
        moved.push(candidate.path.clone());
    }
    Ok(moved)
}

/// Validates a single-segment attachment file name and returns its stem
/// plus the lowercased extension.
fn split_image_name(file_name: &str) -> io::Result<(&str, String)> {
    let path = Path::new(file_name);
    let mut components = path.components();
    let single_segment =
        matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
    // `\` is a separator only on Windows; reject it everywhere so the
    // accepted names do not depend on the host platform.
    if !single_segment || file_name.contains('\\') {
        return Err(invalid_input(format!(
            "image file name must be a single path segment: {file_name:?}"
        )));
    }
    let Some(extension) = path.extension().and_then(OsStr::to_str) else {
        return Err(invalid_input(format!(
            "image file name has no supported extension: {file_name:?}"
        )));
    };
    if !is_supported_extension(extension) {
        return Err(invalid_input(format!(
            "unsupported image extension: {file_name:?}"
        )));
    }
    let Some(stem) = path
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|stem| !stem.is_empty())
    else {
        return Err(invalid_input(format!(
            "image file name has no stem: {file_name:?}"
        )));
    };
    Ok((stem, extension.to_ascii_lowercase()))
}

fn is_supported_extension(extension: &str) -> bool {
    IMAGE_EXTENSIONS
        .iter()
        .any(|allowed| extension.eq_ignore_ascii_case(allowed))
}

fn invalid_input(message: impl Into<String>) -> io::Error {
    let message: String = message.into();
    io::Error::new(ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique scratch directory, removed when the test ends (also on panic).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before UNIX epoch")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "sodamd-fs-media-{label}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn image_extensions_are_matched_case_insensitively() {
        for extension in [
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "PNG", "Jpg", "JPEG", "Gif", "WEBP",
            "Bmp", "Svg",
        ] {
            let path = format!("photo.{extension}");
            assert!(
                is_image_file(Path::new(&path)),
                "{path} should be recognized as an image"
            );
        }
        for path in [
            "notes.md",
            "photo",
            "photo.",
            "photo.pngx",
            "photo.svgz",
            ".png",
            "archive.tar.jpg.bak",
        ] {
            assert!(
                !is_image_file(Path::new(path)),
                "{path} should not be recognized as an image"
            );
        }
    }

    #[test]
    fn save_image_writes_verbatim_bytes_beside_document() {
        let tmp = TempDir::new("save-bytes");
        let document = tmp.path().join("notes.md");
        let bytes = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF, 0xFE,
        ];

        let saved = save_image(&document, "Photo.PNG", &bytes).unwrap();

        assert!(saved.is_absolute(), "returned path must be absolute");
        assert_eq!(saved, tmp.path().join("notes.assets").join("Photo.png"));
        assert_eq!(std::fs::read(&saved).unwrap(), bytes);
    }

    #[test]
    fn import_image_rejects_non_image_extension_before_reading() {
        let dir = TempDir::new("import-ext");
        let doc = dir.path().join("note.md");
        let missing = dir.path().join("not-an-image.txt");
        let err = import_image(&doc, &missing).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
    }

    #[test]
    fn import_image_copies_bytes_and_suffixes_repeat_imports() {
        let tmp = TempDir::new("import");
        let document = tmp.path().join("notes.md");
        let source_dir = tmp.path().join("source");
        std::fs::create_dir_all(&source_dir).unwrap();
        let source = source_dir.join("Diagram.JPEG");
        let bytes = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46];
        std::fs::write(&source, bytes).unwrap();

        let first = import_image(&document, &source).unwrap();
        let second = import_image(&document, &source).unwrap();
        let third = import_image(&document, &source).unwrap();

        let assets = tmp.path().join("notes.assets");
        assert_eq!(first, assets.join("Diagram.jpeg"));
        assert_eq!(second, assets.join("Diagram-2.jpeg"));
        assert_eq!(third, assets.join("Diagram-3.jpeg"));
        for path in [&first, &second, &third] {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
        assert_eq!(
            std::fs::read(&source).unwrap(),
            bytes,
            "the source image must stay untouched"
        );
    }

    #[test]
    fn save_image_skips_names_occupied_by_files_and_directories() {
        let tmp = TempDir::new("collision");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        std::fs::create_dir_all(assets.join("pic-2.png")).unwrap();
        std::fs::write(assets.join("pic.png"), b"old").unwrap();

        let saved = save_image(&document, "pic.png", b"new").unwrap();

        assert_eq!(saved, assets.join("pic-3.png"));
        assert_eq!(std::fs::read(assets.join("pic.png")).unwrap(), b"old");
        assert!(assets.join("pic-2.png").is_dir());
        assert_eq!(std::fs::read(&saved).unwrap(), b"new");
    }

    #[test]
    fn save_image_rejects_non_image_extensions_without_creating_assets() {
        let tmp = TempDir::new("bad-ext");
        let document = tmp.path().join("notes.md");

        for name in ["photo.txt", "photo", "photo.", ".png", "photo.png.exe"] {
            let err = save_image(&document, name, b"data").unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{name:?}");
        }

        assert!(
            !tmp.path().join("notes.assets").exists(),
            "invalid input must not create the assets directory"
        );
    }

    #[test]
    fn save_image_rejects_path_like_file_names() {
        let tmp = TempDir::new("bad-name");
        let document = tmp.path().join("notes.md");

        for name in [
            "",
            ".",
            "..",
            "../evil.png",
            "sub/evil.png",
            "sub\\evil.png",
            "nested/../evil.png",
            "/evil.png",
            "C:\\evil.png",
        ] {
            let err = save_image(&document, name, b"data").unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{name:?}");
        }

        assert!(!tmp.path().join("notes.assets").exists());
        assert!(!tmp.path().join("evil.png").exists());
    }

    #[test]
    fn save_image_rejects_document_without_file_name_or_parent() {
        for document in [
            Path::new(""),
            Path::new("."),
            Path::new(".."),
            Path::new("/"),
        ] {
            let err = save_image(document, "photo.png", b"data").unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{document:?}");
        }
    }

    #[test]
    fn save_image_reports_assets_directory_creation_failure() {
        let tmp = TempDir::new("mkdir-fail");
        let document = tmp.path().join("notes.md");
        let blocker = tmp.path().join("notes.assets");
        std::fs::write(&blocker, b"not a directory").unwrap();

        let err = save_image(&document, "photo.png", b"data").unwrap_err();

        assert_ne!(err.kind(), ErrorKind::InvalidInput);
        assert_eq!(std::fs::read(&blocker).unwrap(), b"not a directory");
        let entries: Vec<OsString> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [OsString::from("notes.assets")]);
    }

    #[test]
    fn assets_dir_matches_save_image_naming() {
        let tmp = TempDir::new("assets-dir");
        let document = tmp.path().join("notes.md");

        assert_eq!(assets_dir(&document), tmp.path().join("notes.assets"));
        assert_eq!(
            assets_dir(&tmp.path().join("notes.tar.md")),
            tmp.path().join("notes.tar.assets")
        );
        assert_eq!(
            assets_dir(&tmp.path().join("notes")),
            tmp.path().join("notes.assets")
        );
        assert_eq!(
            assets_dir(Path::new("relative-doc.md")),
            std::env::current_dir().unwrap().join("relative-doc.assets")
        );
        let root = if cfg!(windows) {
            Path::new("C:\\")
        } else {
            Path::new("/")
        };
        assert_eq!(assets_dir(root), root.join("assets"));

        let saved = save_image(&document, "photo.png", b"data").unwrap();
        assert_eq!(saved.parent().unwrap(), assets_dir(&document));
    }

    #[test]
    fn list_images_returns_empty_without_creating_a_missing_assets_dir() {
        let tmp = TempDir::new("list-missing");
        let document = tmp.path().join("notes.md");

        assert_eq!(list_images(&document).unwrap(), Vec::<PathBuf>::new());
        assert!(!tmp.path().join("notes.assets").exists());
    }

    #[test]
    fn list_images_reports_assets_path_that_is_not_a_directory() {
        let tmp = TempDir::new("list-not-dir");
        let document = tmp.path().join("notes.md");
        let blocker = tmp.path().join("notes.assets");
        std::fs::write(&blocker, b"not a directory").unwrap();

        let err = list_images(&document).unwrap_err();

        assert_eq!(err.kind(), ErrorKind::NotADirectory);
        assert_eq!(std::fs::read(&blocker).unwrap(), b"not a directory");
    }

    #[test]
    fn list_images_returns_only_direct_regular_images_in_sorted_order() {
        let tmp = TempDir::new("list-filter");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        std::fs::create_dir_all(assets.join("nested")).unwrap();
        std::fs::create_dir_all(assets.join("folder.png")).unwrap();
        std::fs::create_dir_all(assets.join(".sodamd-trash").join("batch")).unwrap();
        for (relative, bytes) in [
            ("z.png", &b"z"[..]),
            ("notes.txt", b"text"),
            ("a.JPEG", b"a"),
            ("folder.png/inner.png", b"inner"),
            ("m.webp", b"m"),
            ("photo.png.bak", b"bak"),
            ("nested/deep.jpg", b"deep"),
            (".sodamd-trash/batch/old.png", b"old"),
        ] {
            std::fs::write(assets.join(relative), bytes).unwrap();
        }

        let first = list_images(&document).unwrap();
        let second = list_images(&document).unwrap();

        assert_eq!(first, second);
        assert_eq!(
            first,
            vec![
                assets.join("a.JPEG"),
                assets.join("m.webp"),
                assets.join("z.png"),
            ]
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn list_and_quarantine_do_not_follow_or_move_symlinks() {
        let tmp = TempDir::new("symlink");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        std::fs::create_dir_all(&assets).unwrap();
        let target = tmp.path().join("outside.png");
        std::fs::write(&target, b"outside").unwrap();
        let real = assets.join("real.png");
        std::fs::write(&real, b"real").unwrap();
        let link = assets.join("linked.png");
        if !try_symlink_file(&target, &link) {
            return;
        }

        assert_eq!(list_images(&document).unwrap(), vec![real.clone()]);

        let err = quarantine_images(&document, std::slice::from_ref(&link)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"outside");
        assert_eq!(std::fs::read(&real).unwrap(), b"real");
        assert!(!assets.join(".sodamd-trash").exists());
    }

    #[cfg(unix)]
    fn try_symlink_file(original: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(original, link).is_ok()
    }

    #[cfg(windows)]
    fn try_symlink_file(original: &Path, link: &Path) -> bool {
        // Creating symlinks needs Developer Mode or elevation on Windows;
        // skip the assertions where the privilege is unavailable.
        std::os::windows::fs::symlink_file(original, link).is_ok()
    }

    #[test]
    fn quarantine_images_moves_selected_images_and_keeps_the_rest() {
        let tmp = TempDir::new("quarantine-selected");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        let nested = assets.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let keep = assets.join("keep.png");
        let first = assets.join("b.jpg");
        let second = assets.join("a.PNG");
        let nested_image = nested.join("unused.png");
        std::fs::write(&keep, b"keep").unwrap();
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        std::fs::write(&nested_image, b"nested").unwrap();

        let selected = vec![first.clone(), second.clone()];
        let done = quarantine_images(&document, &selected).unwrap();

        assert_eq!(done.moved, selected);
        assert_eq!(
            done.directory.parent(),
            Some(assets.join(".sodamd-trash").as_path())
        );
        assert!(done.directory.is_dir());
        for (source, name, bytes) in [
            (&first, "b.jpg", &b"first"[..]),
            (&second, "a.PNG", b"second"),
        ] {
            assert!(!source.exists(), "{source:?} should have been moved");
            assert_eq!(std::fs::read(done.directory.join(name)).unwrap(), bytes);
        }
        assert_eq!(std::fs::read(&keep).unwrap(), b"keep");
        assert_eq!(std::fs::read(&nested_image).unwrap(), b"nested");
        assert_eq!(list_images(&document).unwrap(), vec![keep]);
    }

    #[test]
    fn quarantine_images_uses_a_fresh_directory_and_preserves_existing_content() {
        let tmp = TempDir::new("quarantine-unique");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        let trash = assets.join(".sodamd-trash");
        std::fs::create_dir_all(trash.join("earlier")).unwrap();
        std::fs::write(trash.join("earlier").join("old.png"), b"earlier").unwrap();
        std::fs::write(trash.join("existing.txt"), b"existing").unwrap();
        let first_image = assets.join("one.png");
        std::fs::write(&first_image, b"one").unwrap();

        let first = quarantine_images(&document, std::slice::from_ref(&first_image)).unwrap();
        let second_image = assets.join("two.png");
        std::fs::write(&second_image, b"two").unwrap();
        let second = quarantine_images(&document, std::slice::from_ref(&second_image)).unwrap();

        assert_eq!(first.moved, [first_image]);
        assert_eq!(second.moved, [second_image]);
        assert_ne!(first.directory, second.directory);
        assert_eq!(first.directory.parent(), Some(trash.as_path()));
        assert_eq!(second.directory.parent(), Some(trash.as_path()));
        assert_eq!(
            std::fs::read(first.directory.join("one.png")).unwrap(),
            b"one"
        );
        assert_eq!(
            std::fs::read(second.directory.join("two.png")).unwrap(),
            b"two"
        );
        assert_eq!(
            std::fs::read(trash.join("earlier").join("old.png")).unwrap(),
            b"earlier"
        );
        assert_eq!(
            std::fs::read(trash.join("existing.txt")).unwrap(),
            b"existing"
        );
        assert_eq!(list_images(&document).unwrap(), Vec::<PathBuf>::new());
    }

    #[test]
    fn quarantine_directory_names_are_unique_and_never_overwrite() {
        let tmp = TempDir::new("unique-dir");
        let trash = tmp.path().join(".sodamd-trash");
        std::fs::create_dir_all(&trash).unwrap();

        let first = create_unique_dir(&trash, "batch").unwrap();
        std::fs::write(first.join("marker.txt"), b"first").unwrap();
        let second = create_unique_dir(&trash, "batch").unwrap();
        std::fs::write(trash.join("batch-2"), b"occupied").unwrap();
        let third = create_unique_dir(&trash, "batch").unwrap();

        assert_eq!(first, trash.join("batch"));
        assert_eq!(second, trash.join("batch-1"));
        assert_eq!(third, trash.join("batch-3"));
        assert_eq!(std::fs::read(first.join("marker.txt")).unwrap(), b"first");
        assert!(second.is_dir());
        assert_eq!(std::fs::read(trash.join("batch-2")).unwrap(), b"occupied");
    }

    #[test]
    fn quarantine_images_rejects_invalid_requests_without_side_effects() {
        let tmp = TempDir::new("quarantine-reject");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        let nested = assets.join("nested");
        let other_assets = tmp.path().join("other.assets");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&other_assets).unwrap();

        let valid = assets.join("valid.png");
        let text = assets.join("notes.txt");
        let nested_image = nested.join("nested.png");
        let folder_image = assets.join("folder.png");
        let outside = tmp.path().join("outside.png");
        let other_image = other_assets.join("other.png");
        for path in [&valid, &text, &nested_image, &outside, &other_image] {
            std::fs::write(path, b"data").unwrap();
        }
        std::fs::create_dir_all(&folder_image).unwrap();

        let err = quarantine_images(&document, &[]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);

        let invalid = [
            ("non-image extension", text.clone()),
            ("regular file in a subdirectory", nested_image.clone()),
            ("directory named like an image", folder_image.clone()),
            ("sibling assets directory", other_image.clone()),
            ("parent traversal", assets.join("../outside.png")),
            ("nested parent traversal", nested.join("../../outside.png")),
            ("assets directory itself", assets.clone()),
            ("path without a file name", assets.join("..")),
        ];
        for (label, image) in &invalid {
            let err = quarantine_images(&document, std::slice::from_ref(image)).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{label}");
        }

        let missing = assets.join("missing.png");
        let err = quarantine_images(&document, std::slice::from_ref(&missing)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);

        let err = quarantine_images(&document, &[valid.clone(), missing]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);

        let err = quarantine_images(&document, &[valid.clone(), assets.join("../outside.png")])
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);

        let err = quarantine_images(&document, &[valid.clone(), valid.clone()]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);

        for path in [&valid, &text, &nested_image, &outside, &other_image] {
            assert_eq!(std::fs::read(path).unwrap(), b"data");
        }
        assert!(folder_image.is_dir());
        assert!(
            !assets.join(".sodamd-trash").exists(),
            "rejected requests must not create quarantine directories"
        );
    }

    #[test]
    fn quarantine_images_reports_missing_assets_directory() {
        let tmp = TempDir::new("quarantine-missing-assets");
        let document = tmp.path().join("notes.md");
        let image = tmp.path().join("notes.assets").join("photo.png");

        let err = quarantine_images(&document, &[image]).unwrap_err();

        assert_eq!(err.kind(), ErrorKind::NotFound);
        assert!(!tmp.path().join("notes.assets").exists());
    }

    #[test]
    fn quarantine_images_reports_non_directory_trash_path() {
        let tmp = TempDir::new("quarantine-trash-blocked");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        std::fs::create_dir_all(&assets).unwrap();
        let blocker = assets.join(".sodamd-trash");
        std::fs::write(&blocker, b"blocker").unwrap();
        let image = assets.join("photo.png");
        std::fs::write(&image, b"photo").unwrap();

        let err = quarantine_images(&document, std::slice::from_ref(&image)).unwrap_err();

        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&blocker).unwrap(), b"blocker");
        assert_eq!(std::fs::read(&image).unwrap(), b"photo");
    }

    /// Whether a regular file exists anywhere under `path`; `false` when
    /// `path` cannot be read because it is gone.
    fn holds_a_file(path: &Path) -> bool {
        std::fs::read_dir(path).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let Ok(kind) = entry.file_type() else {
                    return true;
                };
                kind.is_file() || (kind.is_dir() && holds_a_file(&entry.path()))
            })
        })
    }

    #[test]
    fn quarantine_images_rolls_back_when_a_move_fails() {
        let tmp = TempDir::new("quarantine-rollback");
        let document = tmp.path().join("notes.md");
        let assets = tmp.path().join("notes.assets");
        std::fs::create_dir_all(&assets).unwrap();
        let first = assets.join("first.png");
        let second = assets.join("second.png");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();

        let mut calls = 0usize;
        let err =
            quarantine_images_with(&document, &[first.clone(), second.clone()], |from, to| {
                calls += 1;
                if calls == 2 {
                    return Err(io::Error::other("simulated rename failure"));
                }
                std::fs::rename(from, to)
            })
            .unwrap_err();

        assert_eq!(err.to_string(), "simulated rename failure");
        assert_eq!(std::fs::read(&first).unwrap(), b"first");
        assert_eq!(std::fs::read(&second).unwrap(), b"second");
        // Removing the emptied quarantine directories is best effort: the
        // operating system may refuse it, for example while another process
        // still holds a handle on them. What must hold is that nothing stays
        // quarantined.
        assert!(
            !holds_a_file(&assets.join(".sodamd-trash")),
            "nothing may remain in quarantine"
        );
        assert_eq!(
            list_images(&document).unwrap(),
            vec![first, second],
            "rolled-back images must be listed again"
        );
    }
}
