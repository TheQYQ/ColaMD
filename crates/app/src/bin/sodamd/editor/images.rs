//! Image textures for the editor: each file is decoded and uploaded once.
//!
//! Image-only paragraphs are drawn inline, so the layout asks this cache for
//! a path's size and the drawing code asks it for the texture. Paths that
//! cannot be loaded are remembered as failures too, so a missing or broken
//! file is not decoded again on every frame.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use eframe::egui;

/// The longest side an uploaded image may have, in pixels. Textures live on
/// the GPU whole, and a photo straight from a camera is far larger than the
/// page area it is drawn in.
const MAX_SIDE: u32 = 2048;

/// Maximum number of decoded textures retained simultaneously.
const MAX_CACHED_TEXTURES: usize = 64;
/// Estimated GPU VRAM budget for cached RGBA8 textures (128 MiB).
const MAX_CACHED_BYTES: usize = 128 * 1024 * 1024;
/// Maximum number of negative (missing/broken) path entries retained.
const MAX_NEGATIVE_ENTRIES: usize = 512;

/// A decoded image: its texture and the size it was uploaded at.
struct Loaded {
    texture: egui::TextureHandle,
    size: egui::Vec2,
    bytes: usize,
    last_used: u64,
}

struct DecodedImage {
    color: egui::ColorImage,
    size: egui::Vec2,
    bytes: usize,
}

enum CachedEntry {
    Ready(Loaded),
    Missing { last_used: u64 },
    Loading,
}

struct AsyncLoader {
    req_tx: mpsc::Sender<(PathBuf, egui::Context)>,
    res_rx: mpsc::Receiver<(PathBuf, Option<DecodedImage>)>,
}

/// Decoded images, kept by path with bounded LRU eviction so long sessions
/// browsing many photos cannot exhaust GPU VRAM.
#[derive(Default)]
pub struct Images {
    /// One entry per recently requested path; failures are remembered up to
    /// `MAX_NEGATIVE_ENTRIES` so missing files are not retried every frame.
    loaded: HashMap<PathBuf, CachedEntry>,
    clock: u64,
    /// Optional single background decoder thread enabled for live GUI runs.
    /// Headless tests leave this `None` for deterministic synchronous decoding.
    async_loader: Option<AsyncLoader>,
}

impl Images {
    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    /// Enables asynchronous background image decoding on a single worker thread.
    ///
    /// The worker exits cleanly when this [`Images`] instance is dropped.
    pub fn enable_async(&mut self) {
        if self.async_loader.is_some() {
            return;
        }
        let (req_tx, req_rx) = mpsc::channel::<(PathBuf, egui::Context)>();
        let (res_tx, res_rx) = mpsc::channel::<(PathBuf, Option<DecodedImage>)>();
        let spawned = std::thread::Builder::new()
            .name("sodamd-image-decode".into())
            .spawn(move || {
                while let Ok((path, ctx)) = req_rx.recv() {
                    let decoded = decode_image(&path);
                    let _ = res_tx.send((path, decoded));
                    ctx.request_repaint();
                }
            });
        if spawned.is_ok() {
            self.async_loader = Some(AsyncLoader { req_tx, res_rx });
        }
    }

    /// Drains finished background image decodes and uploads ready textures.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let completed: Vec<(PathBuf, Option<DecodedImage>)> = match &self.async_loader {
            Some(loader) => {
                let mut batch = Vec::new();
                while let Ok(item) = loader.res_rx.try_recv() {
                    batch.push(item);
                }
                batch
            }
            None => return,
        };
        for (path, decoded) in completed {
            let now = self.tick();
            match decoded {
                Some(decoded) => {
                    let loaded = upload(ctx, &path, decoded, now);
                    self.loaded.insert(path.clone(), CachedEntry::Ready(loaded));
                    self.evict_ready(Some(&path), MAX_CACHED_TEXTURES, MAX_CACHED_BYTES);
                }
                None => {
                    self.loaded
                        .insert(path.clone(), CachedEntry::Missing { last_used: now });
                    self.evict_missing(Some(&path), MAX_NEGATIVE_ENTRIES);
                }
            }
        }
    }

    /// The size of the image at `path`, loading and uploading it on first
    /// use (or queuing a background decode when [`Self::enable_async`] is on).
    /// `None` when still loading, missing, or undecodable.
    pub fn size(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::Vec2> {
        self.poll(ctx);
        let now = self.tick();
        if let Some(entry) = self.loaded.get_mut(path) {
            return match entry {
                CachedEntry::Ready(loaded) => {
                    loaded.last_used = now;
                    Some(loaded.size)
                }
                CachedEntry::Missing { last_used } => {
                    *last_used = now;
                    None
                }
                CachedEntry::Loading => None,
            };
        }
        let key = path.to_path_buf();
        if let Some(loader) = &self.async_loader {
            if loader.req_tx.send((key.clone(), ctx.clone())).is_ok() {
                self.loaded.insert(key, CachedEntry::Loading);
            } else {
                self.loaded
                    .insert(key.clone(), CachedEntry::Missing { last_used: now });
                self.evict_missing(Some(&key), MAX_NEGATIVE_ENTRIES);
            }
            return None;
        }
        match decode_image(path) {
            Some(decoded) => {
                let loaded = upload(ctx, path, decoded, now);
                let size = loaded.size;
                self.loaded.insert(key.clone(), CachedEntry::Ready(loaded));
                self.evict_ready(Some(&key), MAX_CACHED_TEXTURES, MAX_CACHED_BYTES);
                Some(size)
            }
            None => {
                self.loaded
                    .insert(key.clone(), CachedEntry::Missing { last_used: now });
                self.evict_missing(Some(&key), MAX_NEGATIVE_ENTRIES);
                None
            }
        }
    }

    /// The texture of a path `size` already loaded.
    pub fn texture(&self, path: &Path) -> Option<&egui::TextureHandle> {
        match self.loaded.get(path)? {
            CachedEntry::Ready(loaded) => Some(&loaded.texture),
            CachedEntry::Missing { .. } | CachedEntry::Loading => None,
        }
    }

    fn evict_ready(&mut self, keep: Option<&Path>, max_count: usize, max_bytes: usize) {
        loop {
            let mut count = 0usize;
            let mut total_bytes = 0usize;
            let mut oldest: Option<(PathBuf, u64)> = None;
            for (path, entry) in &self.loaded {
                if let CachedEntry::Ready(loaded) = entry {
                    count += 1;
                    total_bytes = total_bytes.saturating_add(loaded.bytes);
                    if keep.is_some_and(|k| k == path.as_path()) {
                        continue;
                    }
                    if oldest.as_ref().is_none_or(|(_, ts)| loaded.last_used < *ts) {
                        oldest = Some((path.clone(), loaded.last_used));
                    }
                }
            }
            if count <= max_count && total_bytes <= max_bytes {
                break;
            }
            let Some((victim, _)) = oldest else {
                break;
            };
            self.loaded.remove(&victim);
        }
    }

    fn evict_missing(&mut self, keep: Option<&Path>, max_count: usize) {
        loop {
            let mut count = 0usize;
            let mut oldest: Option<(PathBuf, u64)> = None;
            for (path, entry) in &self.loaded {
                if let CachedEntry::Missing { last_used } = entry {
                    count += 1;
                    if keep.is_some_and(|k| k == path.as_path()) {
                        continue;
                    }
                    if oldest.as_ref().is_none_or(|(_, ts)| *last_used < *ts) {
                        oldest = Some((path.clone(), *last_used));
                    }
                }
            }
            if count <= max_count {
                break;
            }
            let Some((victim, _)) = oldest else {
                break;
            };
            self.loaded.remove(&victim);
        }
    }
}

/// Maximum encoded image file size and decoded limits to prevent hangs on
/// special files or decompression-bomb OOMs.
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_IMAGE_ALLOC: u64 = 128 * 1024 * 1024;

/// Reads, decodes, and downscales `path` on a CPU thread without touching egui.
fn decode_image(path: &Path) -> Option<DecodedImage> {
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
    let bytes = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    let color =
        egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], image.as_raw());
    Some(DecodedImage {
        color,
        size: egui::vec2(width as f32, height as f32),
        bytes,
    })
}

/// Uploads a pre-decoded image onto the UI thread's GPU texture cache.
fn upload(ctx: &egui::Context, path: &Path, decoded: DecodedImage, now: u64) -> Loaded {
    let texture = ctx.load_texture(
        texture_name(path),
        decoded.color,
        egui::TextureOptions::LINEAR,
    );
    Loaded {
        texture,
        size: decoded.size,
        bytes: decoded.bytes,
        last_used: now,
    }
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

    #[test]
    fn lru_evicts_oldest_ready_textures_over_budget() {
        let p1 = png("lru-1", 4, 4);
        let p2 = png("lru-2", 4, 4);
        let p3 = png("lru-3", 4, 4);
        let ctx = egui::Context::default();
        let mut images = Images::default();
        assert!(images.size(&ctx, &p1).is_some());
        assert!(images.size(&ctx, &p2).is_some());
        // Touch p1 so p2 becomes least-recently-used.
        assert!(images.size(&ctx, &p1).is_some());
        assert!(images.size(&ctx, &p3).is_some());
        images.evict_ready(Some(&p3), 2, usize::MAX);
        assert!(images.texture(&p1).is_some());
        assert!(images.texture(&p2).is_none());
        assert!(images.texture(&p3).is_some());
        let _ = std::fs::remove_file(&p1);
        let _ = std::fs::remove_file(&p2);
        let _ = std::fs::remove_file(&p3);
    }

    #[test]
    fn missing_cache_evicts_oldest_entries_over_cap() {
        let ctx = egui::Context::default();
        let mut images = Images::default();
        let a = PathBuf::from("nonexistent-sodamd-a.png");
        let b = PathBuf::from("nonexistent-sodamd-b.png");
        let c = PathBuf::from("nonexistent-sodamd-c.png");
        assert!(images.size(&ctx, &a).is_none());
        assert!(images.size(&ctx, &b).is_none());
        assert!(images.size(&ctx, &c).is_none());
        images.evict_missing(Some(&c), 2);
        assert!(!images.loaded.contains_key(&a));
        assert!(images.loaded.contains_key(&b));
        assert!(images.loaded.contains_key(&c));
    }

    #[test]
    fn async_images_decodes_in_background_and_populates_on_poll() {
        let path = png("async-ok", 6, 4);
        let ctx = egui::Context::default();
        let mut images = Images::default();
        images.enable_async();
        assert_eq!(images.size(&ctx, &path), None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut resolved = None;
        while std::time::Instant::now() < deadline {
            images.poll(&ctx);
            if let Some(size) = images.size(&ctx, &path) {
                resolved = Some(size);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(resolved, Some(egui::vec2(6.0, 4.0)));
        assert!(images.texture(&path).is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn async_images_caches_missing_file_after_poll() {
        let path = std::env::temp_dir().join(format!(
            "sodamd-images-{}-async-missing.png",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let ctx = egui::Context::default();
        let mut images = Images::default();
        images.enable_async();
        assert_eq!(images.size(&ctx, &path), None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            images.poll(&ctx);
            if matches!(
                images.loaded.get(&path),
                Some(super::CachedEntry::Missing { .. })
            ) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(
            images.loaded.get(&path),
            Some(super::CachedEntry::Missing { .. })
        ));
        assert!(images.texture(&path).is_none());
    }
}
