//! File-tree operations backing the sidebar's context menu: create,
//! rename, delete and reveal in the system file manager.
//!
//! Every operation takes a `&Path` and reports failures through
//! `io::Result`; none of them panics on filesystem errors.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(target_os = "windows")]
use std::ffi::OsString;

/// Creates an empty file.
///
/// The parent directory must already exist; nothing is created
/// implicitly. An existing target is reported as
/// [`io::ErrorKind::AlreadyExists`].
pub fn create_file(path: &Path) -> io::Result<()> {
    // `create_new` alone already refuses existing files, but on Windows an
    // existing *directory* surfaces as a permission error, so check first
    // to keep the error kind deterministic across platforms.
    if path.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("path already exists: {}", path.display()),
        ));
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    Ok(())
}

/// Creates a single directory.
///
/// The parent directory must already exist. An existing target is
/// reported as [`io::ErrorKind::AlreadyExists`].
pub fn create_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path)
}

fn path_exists_no_follow(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Renames or moves a file or directory.
///
/// The source must exist, the target must not exist yet, and the
/// target's parent directory must already exist.
pub fn rename_path(from: &Path, to: &Path) -> io::Result<()> {
    // Check the source first so a missing source is never misreported as
    // an existing target. `symlink_metadata` handles dangling symlinks too.
    if !path_exists_no_follow(from)? {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("source path does not exist: {}", from.display()),
        ));
    }
    if path_exists_no_follow(to)? {
        // A case-only rename (notes.md -> Notes.md) resolves to the same
        // file on case-insensitive filesystems; `rename` handles it, so it
        // must not be mistaken for a collision with a different file.
        let same_file = match (from.canonicalize(), to.canonicalize()) {
            (Ok(from), Ok(to)) => from == to,
            _ => false,
        };
        if !same_file {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("target path already exists: {}", to.display()),
            ));
        }
    }
    // `Path::parent` of a bare file name is `Some("")`; that is the current
    // directory, not a missing parent.
    if let Some(parent) = to.parent()
        && !parent.as_os_str().is_empty()
        && !parent.try_exists()?
    {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "target parent directory does not exist: {}",
                parent.display()
            ),
        ));
    }
    std::fs::rename(from, to)
}

/// Deletes a file, or a directory together with everything inside it.
///
/// The UI asks for confirmation before calling this, so there is no
/// additional prompt here.
pub fn delete_path(path: &Path) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Opens the system file manager at `path`.
///
/// On Windows, files are selected in their directory
/// (`explorer /select,<path>`) and directories are opened directly.
/// Elsewhere `xdg-open` opens the parent directory. The launcher is
/// spawned but not awaited: `explorer` reports a nonzero exit code even
/// when it succeeds, so its status is meaningless.
pub fn reveal_in_explorer(path: &Path) -> io::Result<()> {
    let absolute = absolute_path(path)?;
    spawn_detached(reveal_command(&absolute))
}

/// Makes `path` absolute without resolving symlinks: `canonicalize` would
/// add a `\\?\` prefix on Windows that `explorer` does not accept.
fn absolute_path(path: &Path) -> io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

#[cfg(target_os = "windows")]
fn reveal_command(path: &Path) -> Command {
    // explorer.exe wants backslash separators, so re-render the path from
    // its components (this also drops `.` segments).
    let path: PathBuf = path.components().collect();
    let mut command = Command::new("explorer");
    if path.is_dir() {
        command.arg(path);
    } else {
        let mut select = OsString::from("/select,");
        select.push(path);
        command.arg(select);
    }
    command
}

#[cfg(target_os = "macos")]
fn reveal_command(path: &Path) -> Command {
    let mut command = Command::new("open");
    if path.is_dir() {
        command.arg(path);
    } else {
        command.arg("-R").arg(path);
    }
    command
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn reveal_command(path: &Path) -> Command {
    let target = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let mut command = Command::new("xdg-open");
    command.arg(target);
    command
}

/// Spawns a launcher without waiting for it, detaching its stdio so the
/// editor never blocks on (or inherits output from) the file manager.
fn spawn_detached(mut command: Command) -> io::Result<()> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
                "sodamd-fs-tree-ops-{label}-{}-{unique}",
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
    fn create_file_creates_empty_file() {
        let dir = TempDir::new("create-file-ok");
        let path = dir.path().join("notes.md");

        create_file(&path).unwrap();

        assert!(path.is_file());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
    }

    #[test]
    fn create_file_rejects_existing_path() {
        let dir = TempDir::new("create-file-exists");
        let path = dir.path().join("notes.md");
        create_file(&path).unwrap();

        let err = create_file(&path).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn create_file_requires_existing_parent() {
        let dir = TempDir::new("create-file-parent");
        let path = dir.path().join("missing").join("notes.md");

        let err = create_file(&path).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn create_dir_creates_directory() {
        let dir = TempDir::new("create-dir-ok");
        let path = dir.path().join("chapters");

        create_dir(&path).unwrap();

        assert!(path.is_dir());
    }

    #[test]
    fn create_dir_rejects_existing_directory() {
        let dir = TempDir::new("create-dir-exists");
        let path = dir.path().join("chapters");
        create_dir(&path).unwrap();

        let err = create_dir(&path).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn create_dir_requires_existing_parent() {
        let dir = TempDir::new("create-dir-parent");
        let path = dir.path().join("missing").join("chapters");

        let err = create_dir(&path).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn rename_path_moves_file() {
        let dir = TempDir::new("rename-file-ok");
        let from = dir.path().join("draft.md");
        let to = dir.path().join("final.md");
        std::fs::write(&from, "# Draft").unwrap();

        rename_path(&from, &to).unwrap();

        assert!(!from.exists());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "# Draft");
    }

    #[test]
    fn rename_path_moves_directory() {
        let dir = TempDir::new("rename-dir-ok");
        let from = dir.path().join("old");
        let to = dir.path().join("new");
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("child.md"), "child").unwrap();

        rename_path(&from, &to).unwrap();

        assert!(!from.exists());
        assert_eq!(
            std::fs::read_to_string(to.join("child.md")).unwrap(),
            "child"
        );
    }

    #[test]
    fn rename_path_rejects_existing_target() {
        let dir = TempDir::new("rename-target-exists");
        let from = dir.path().join("a.md");
        let to = dir.path().join("b.md");
        std::fs::write(&from, "a").unwrap();
        std::fs::write(&to, "b").unwrap();

        let err = rename_path(&from, &to).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "b");
    }

    #[test]
    fn rename_path_allows_case_only_rename() {
        let dir = TempDir::new("rename-case-only");
        let from = dir.path().join("notes.md");
        let to = dir.path().join("Notes.md");
        std::fs::write(&from, "# Notes").unwrap();
        if !to.exists() {
            // Case-sensitive filesystem: this is an ordinary rename.
            return;
        }

        rename_path(&from, &to).unwrap();

        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from("Notes.md")]);
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "# Notes");
    }

    #[test]
    fn rename_path_requires_existing_source() {
        let dir = TempDir::new("rename-source-missing");
        let from = dir.path().join("missing.md");
        let to = dir.path().join("target.md");

        let err = rename_path(&from, &to).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn rename_path_requires_existing_target_parent() {
        let dir = TempDir::new("rename-parent-missing");
        let from = dir.path().join("a.md");
        std::fs::write(&from, "a").unwrap();
        let to = dir.path().join("missing").join("b.md");

        let err = rename_path(&from, &to).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(from.exists());
    }

    #[test]
    fn delete_path_removes_file() {
        let dir = TempDir::new("delete-file");
        let path = dir.path().join("notes.md");
        std::fs::write(&path, "bye").unwrap();

        delete_path(&path).unwrap();

        assert!(!path.exists());
    }

    #[test]
    fn delete_path_removes_directory_tree() {
        let dir = TempDir::new("delete-dir");
        let root = dir.path().join("book");
        std::fs::create_dir_all(root.join("chapter")).unwrap();
        std::fs::write(root.join("index.md"), "index").unwrap();
        std::fs::write(root.join("chapter").join("one.md"), "one").unwrap();

        delete_path(&root).unwrap();

        assert!(!root.exists());
    }

    #[test]
    fn delete_path_missing_path_errors() {
        let dir = TempDir::new("delete-missing");
        let path = dir.path().join("nope.md");

        let err = delete_path(&path).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn absolute_path_keeps_absolute_paths() {
        let dir = TempDir::new("absolute-kept");
        let path = dir.path().join("file.md");

        assert_eq!(absolute_path(&path).unwrap(), path);
    }

    #[test]
    fn absolute_path_resolves_relative_paths() {
        let relative = Path::new("sodamd-relative-check.md");

        let resolved = absolute_path(relative).unwrap();

        assert!(resolved.is_absolute());
        assert!(resolved.ends_with(relative));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn reveal_command_selects_files() {
        let dir = TempDir::new("reveal-file");
        let file = dir.path().join("doc.md");
        std::fs::write(&file, "x").unwrap();

        let command = reveal_command(&file);

        assert_eq!(command.get_program(), "explorer");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args.len(), 1);
        let select = args[0].to_string_lossy();
        assert!(select.starts_with("/select,"), "got {select}");
        assert!(select.ends_with("doc.md"), "got {select}");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn reveal_command_opens_directories() {
        let dir = TempDir::new("reveal-dir");

        let command = reveal_command(dir.path());

        assert_eq!(command.get_program(), "explorer");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, [dir.path().as_os_str()]);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn reveal_command_opens_parent_directory() {
        let dir = TempDir::new("reveal-unix");
        let file = dir.path().join("doc.md");
        std::fs::write(&file, "x").unwrap();

        let command = reveal_command(&file);

        assert_eq!(command.get_program(), "xdg-open");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, [dir.path().as_os_str()]);
    }

    #[test]
    fn spawn_detached_reports_missing_program() {
        let command = Command::new("sodamd-missing-launcher-for-tests");

        let err = spawn_detached(command).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }
}
