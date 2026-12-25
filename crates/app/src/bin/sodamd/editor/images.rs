//! Image textures for the editor: each file is decoded and uploaded once.
//!
//! Image-only paragraphs are drawn inline, so the layout asks this cache for
//! a path's size and the drawing code asks it for the texture. Paths that
//! cannot be loaded are remembered as failures too, so a missing or broken
//! file is not decoded again on every frame.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use eframe::egui;

/// The longest side an uploaded image may have, in pixels. Textures live on
/// the GPU whole, and a photo straight from a camera is far larger than the
/// page area it is drawn in.
const MAX_SIDE: u32 = 2048;

/// A decoded image: its texture and the size it was uploaded at.
struct Loaded {
    texture: egui::TextureHandle,
    size: egui::Vec2,
}

/// Decoded images, kept by path for the life of the app.
#[derive(Default)]
pub struct Images {
    /// One entry per path ever asked for; `None` marks a path that failed
    /// to load, so it is not tried again.
    loaded: HashMap<PathBuf, Option<Loaded>>,
}

impl Images {
    /// The size of the image at `path`, loading and uploading it on first
    /// use. `None` when the file is missing or cannot be decoded.
    pub fn size(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::Vec2> {
        self.loaded
            .entry(path.to_path_buf())
            .or_insert_with(|| load(ctx, path))
            .as_ref()
            .map(|loaded| loaded.size)
    }

    /// The texture of a path `size` already loaded.
    pub fn texture(&self, path: &Path) -> Option<&egui::TextureHandle> {
        self.loaded
            .get(path)?
            .as_ref()
            .map(|loaded| &loaded.texture)
    }
}

/// Maximum encoded image file size and decoded limits to prevent hangs on
/// special files or decompression-bomb OOMs.
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_IMAGE_ALLOC: u64 = 128 * 1024 * 1024;

/// Decodes `path`, downscales it and uploads it as a texture.
fn load(ctx: &egui::Context, path: &Path) -> Option<Loaded> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES {
        return None;
    }
    // Guessing the format from the bytes, not the extension, also covers
    // images saved under a name the decoder would not recognize.
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_IMAGE_ALLOC);
    reader.limits(limits);
    let rgba = reader.decode().ok()?.into_rgba8();
    let image = downscale(rgba, MAX_SIDE);
    let (width, height) = image.dimensions();
    let color =
        egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], image.as_raw());
    let texture = ctx.load_texture(texture_name(path), color, egui::TextureOptions::LINEAR);
    Some(Loaded {
        texture,
        size: egui::vec2(width as f32, height as f32),
    })
}

/// Fits `image` inside `max_side` on its longest side, keeping the aspect
/// ratio. Smaller images come back unchanged.
fn downscale(image: image::RgbaImage, max_side: u32) -> image::RgbaImage {
    let (width, height) = image.dimensions();
    let longest = width.max(height);
    if longest <= max_side {
        return image;
    }
    let scale = max_side as f32 / longest as f32;
    // A thin image can round to nothing on the short side.
    let target_width = ((width as f32 * scale).round() as u32).max(1);
    let target_height = ((height as f32 * scale).round() as u32).max(1);
    image::imageops::thumbnail(&image, target_width, target_height)
}

/// The texture name of a path: hex of the OS string's encoded bytes, so
/// even paths that no lossy display can tell apart stay distinct.
fn texture_name(path: &Path) -> String {
    let mut name = String::from("image ");
    for byte in path.as_os_str().as_encoded_bytes() {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use eframe::egui;

    use super::{Images, MAX_SIDE, downscale};

    /// A tiny PNG in the temp directory, written with the image crate.
    fn png(name: &str, width: u32, height: u32) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("sodamd-images-{}-{name}.png", std::process::id()));
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
        });
        image.save(&path).expect("the temp directory is writable");
        path
    }

    #[test]
    fn loads_an_image_once() {
        let path = png("once", 4, 2);
        let ctx = egui::Context::default();
        let mut images = Images::default();
        assert_eq!(images.size(&ctx, &path), Some(egui::vec2(4.0, 2.0)));
        assert!(images.texture(&path).is_some());
        // The second answer comes from the cache: it is the same even after
        // the file is gone.
        std::fs::remove_file(&path).expect("the temp PNG is removable");
        assert_eq!(images.size(&ctx, &path), Some(egui::vec2(4.0, 2.0)));
    }

    #[test]
    fn a_missing_file_stays_missing() {
        let path = png("missing", 2, 2);
        std::fs::remove_file(&path).expect("the temp PNG is removable");
        let ctx = egui::Context::default();
        let mut images = Images::default();
        assert_eq!(images.size(&ctx, &path), None);
        // A retry would now succeed, so a second None proves the failure was
        // cached instead.
        image::RgbaImage::new(2, 2)
            .save(&path)
            .expect("the temp directory is writable");
        assert_eq!(images.size(&ctx, &path), None);
        assert!(images.texture(&path).is_none());
        std::fs::remove_file(&path).expect("the temp PNG is removable");
    }

    #[test]
    fn a_directory_is_not_an_image() {
        let dir = std::env::temp_dir();
        let ctx = egui::Context::default();
        let mut images = Images::default();
        assert_eq!(images.size(&ctx, &dir), None);
        assert!(images.texture(&dir).is_none());
    }

    #[test]
    fn large_images_shrink_to_fit() {
        let image = image::RgbaImage::new(4000, 1000);
        let scaled = downscale(image, MAX_SIDE);
        // 4:1 stays 4:1, and the longest side is the cap.
        assert_eq!(scaled.dimensions(), (MAX_SIDE, MAX_SIDE / 4));
    }

    #[test]
    fn small_images_keep_their_size() {
        let scaled = downscale(image::RgbaImage::new(10, 999), MAX_SIDE);
        assert_eq!(scaled.dimensions(), (10, 999));
    }

    #[test]
    fn texture_names_distinct_paths_differently() {
        let a = super::texture_name(Path::new("a.png"));
        let b = super::texture_name(Path::new("b.png"));
        assert_ne!(a, b);
        assert_eq!(a, super::texture_name(Path::new("a.png")));
    }
}
