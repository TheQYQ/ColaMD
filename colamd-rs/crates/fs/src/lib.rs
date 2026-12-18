//! File I/O: encoding detection, atomic writes, file watching, file-tree
//! operations.

pub mod encoding;
pub mod io;
pub mod tree_ops;
pub mod watcher;

pub use encoding::{DetectedEncoding, decode_file, encode_text};
pub use io::{atomic_write, read_text_file};
pub use tree_ops::{create_dir, create_file, delete_path, rename_path, reveal_in_explorer};
pub use watcher::FileWatcher;
