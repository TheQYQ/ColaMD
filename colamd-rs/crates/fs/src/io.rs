//! File I/O operations: read, atomic write.

use std::io;
use std::path::Path;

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

    // Temp file in the same directory (rename across filesystems fails).
    let mut temp_path = parent.to_path_buf();
    temp_path.push(format!(".{}.tmp", filename.to_string_lossy()));

    std::fs::write(&temp_path, data)?;
    std::fs::rename(&temp_path, path)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_and_read() {
        let dir = std::env::temp_dir().join("colamd-fs-test");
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
        let dir = std::env::temp_dir().join("colamd-fs-test2");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.md");

        atomic_write(&path, b"data").unwrap();

        // No .tmp files should remain.
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(entries.len(), 1, "temp file should be renamed away");

        std::fs::remove_file(&path).unwrap();
    }
}
