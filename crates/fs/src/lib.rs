//! File I/O: encoding detection, atomic writes, file watching, file-tree
//! operations, and local image import.

pub mod encoding;
pub mod io;
pub mod media;
pub mod tree_ops;
pub mod watcher;

pub use encoding::{DetectedEncoding, decode_file, encode_text, unencodable};
pub use io::{atomic_write, read_text_file};
pub use media::{
    IMAGE_EXTENSIONS, Quarantine, assets_dir, import_image, is_image_file, list_images,
    quarantine_images, save_image,
};
pub use tree_ops::{create_dir, create_file, delete_path, rename_path, reveal_in_explorer};
pub use watcher::FileWatcher;
