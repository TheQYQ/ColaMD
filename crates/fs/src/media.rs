//! Local image import: copies or saves raw image bytes beside a document
//! in its sibling `<file_stem>.assets` directory without overwriting any
//! existing attachment.
//!
//! Image bytes are stored verbatim; nothing here decodes or re-encodes
//! them. Failures are reported through `io::Result` and never leave a
//! partial attachment behind.

use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use crate::io::atomic_write;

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
    let bytes = std::fs::read(source)?;
    save_image(document, file_name, &bytes)
}

/// Saves raw image `bytes` beside `document` under `file_name`.
///
/// `document` must have a file name and a parent path, and `file_name`
/// must be a single path segment with a supported image extension (see
/// [`IMAGE_EXTENSIONS`]); otherwise [`ErrorKind::InvalidInput`] is
/// returned without touching the filesystem. The attachment lives in
/// `<document file_stem>.assets`, or `assets` when the document has no
/// stem; the assets directory is created (with parents) if needed. The
/// extension is lowercased; the stem keeps its original case.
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
    let parent = document
        .parent()
        .ok_or_else(|| invalid_input("document path must have a parent directory"))?;

    let mut assets_name = std::ffi::OsString::new();
    match document.file_stem().filter(|stem| !stem.is_empty()) {
        Some(document_stem) => {
            assets_name.push(document_stem);
            assets_name.push(".assets");
        }
        None => assets_name.push("assets"),
    }
    let assets_dir = parent.join(assets_name);
    std::fs::create_dir_all(&assets_dir)?;
    if !assets_dir.is_dir() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            format!("assets path is not a directory: {}", assets_dir.display()),
        ));
    }

    let mut index = 1u64;
    loop {
        let mut candidate_name = String::from(stem);
        if index > 1 {
            candidate_name.push_str(&format!("-{index}"));
        }
        candidate_name.push('.');
        candidate_name.push_str(&extension);
        let candidate = assets_dir.join(candidate_name);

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
    use std::ffi::OsString;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Unique scratch directory, removed when the test ends (also on panic).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before UNIX epoch")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "colamd-fs-media-{label}-{}-{unique}",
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
}
