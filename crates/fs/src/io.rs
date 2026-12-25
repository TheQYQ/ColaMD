//! File I/O operations: read, atomic write.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// How many sibling temp names to try before giving up.
const TEMP_ATTEMPTS: usize = 16;

/// Reads a file and decodes its text content.
pub fn read_text_file(path: &Path) -> io::Result<crate::encoding::DetectedEncoding> {
    let bytes = std::fs::read(path)?;
    Ok(crate::encoding::decode_file(&bytes))
}

/// Writes text to a file atomically (write temp + rename).
///
/// Mirrors the Electron app's `write-file-atomic` usage: the file is
/// written to a temporary sibling and then renamed over the target,
/// so readers never see a partial write.
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let filename = path.file_name().unwrap_or_default();

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // Create the temp file with the target's mode (or 0o600 when new) so a
    // world-readable window never exists before `rename` on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mode = std::fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o777)
            .unwrap_or(0o600);
        options.mode(mode);
    }

    // Temp file in the same directory (rename across filesystems fails).
    // A pid + counter suffix keeps concurrent writers (other SodaMD windows,
    // another app's sibling temp file) from clobbering each other's temp. A
    // name that is already taken belongs to someone else: it is left alone
    // and the next counter value is tried.
    let mut taken = None;
    for _ in 0..TEMP_ATTEMPTS {
        let mut temp_path = parent.to_path_buf();
        temp_path.push(format!(
            ".{}.{}.{}.tmp",
            filename.to_string_lossy(),
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = match options.open(&temp_path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                taken = Some(error);
                continue;
            }
            Err(error) => return Err(error),
        };
        let written = file.write_all(data).and_then(|()| file.sync_all());
        drop(file);
        let result = written.and_then(|()| std::fs::rename(&temp_path, path));
        if result.is_err() {
            let _ = std::fs::remove_file(&temp_path);
        }
        return result;
    }
    Err(taken.unwrap_or_else(|| io::Error::other("no free temp file name")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_and_read() {
        let dir = std::env::temp_dir().join("sodamd-fs-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.md");

        atomic_write(&path, b"# Hello\n").unwrap();
        let content = read_text_file(&path).unwrap();
        assert_eq!(content.text, "# Hello\n");

        // Overwrite.
        atomic_write(&path, b"# World\n").unwrap();
        let content = read_text_file(&path).unwrap();
        assert_eq!(content.text, "# World\n");

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn atomic_write_no_temp_left() {
        let dir = std::env::temp_dir().join("sodamd-fs-test2");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.md");

        atomic_write(&path, b"data").unwrap();

        // No .tmp files should remain.
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(entries.len(), 1, "temp file should be renamed away");

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn failed_atomic_write_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("sodamd-fs-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Renaming a file over an existing directory fails.
        let target = dir.join("taken.md");
        std::fs::create_dir(&target).unwrap();

        assert!(atomic_write(&target, b"data").is_err());

        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [std::ffi::OsString::from("taken.md")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_write_leaves_similar_named_file_alone() {
        let dir = std::env::temp_dir().join(format!("sodamd-fs-near-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        let neighbour = dir.join(".note.md.tmp");
        std::fs::write(&neighbour, "keep").unwrap();

        atomic_write(&path, b"note").unwrap();

        assert_eq!(std::fs::read_to_string(&neighbour).unwrap(), "keep");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "note");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_write_leaves_a_taken_temp_name_alone() {
        let dir = std::env::temp_dir().join(format!("sodamd-fs-taken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        let next = TEMP_COUNTER.load(Ordering::Relaxed);
        let taken = dir.join(format!(".note.md.{}.{}.tmp", std::process::id(), next));
        std::fs::write(&taken, "keep").unwrap();

        atomic_write(&path, b"new").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_preserves_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("sodamd-fs-perm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("private.md");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

        atomic_write(&path, b"new").unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
