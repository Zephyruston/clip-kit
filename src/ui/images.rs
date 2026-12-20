//! Background image decoding with bounded LRU caches.
//!
//! Thumbnails are cached up to 300 entries and originals (resized to a maximum
//! dimension of 2560) up to 6 entries. All file IO and decoding happens on a
//! dedicated worker thread; the UI thread only looks up cached `RenderImage`s.

use std::collections::{HashMap, VecDeque};
use std::fs::OpenOptions;
use std::hash::Hash;
use std::io::Read as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gpui::RenderImage;

use crate::content::{ImageMime, MAX_IMAGE_BYTES, decode_image_checked};

pub const THUMB_CACHE_CAP: usize = 300;
pub const PREVIEW_CACHE_CAP: usize = 6;
pub const MAX_PREVIEW_DIM: u32 = 2560;
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_PENDING_REQUESTS: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageKind {
    Thumb,
    Preview,
}

#[derive(Clone)]
pub enum ImageEntry {
    Loading,
    Loaded(Arc<RenderImage>),
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageLoadError {
    InvalidPath,
    Io,
    TooLarge,
    Decode,
}

struct LruCache<K, V> {
    cap: usize,
    tick: u64,
    entries: HashMap<K, (V, u64)>,
}

impl<K: Eq + Hash + Clone, V> LruCache<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            tick: 0,
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let (value, stamp) = self.entries.get_mut(key)?;
        *stamp = tick;
        Some(value)
    }

    fn insert(&mut self, key: K, value: V) {
        if self.cap == 0 {
            return;
        }
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        self.entries.insert(key, (value, tick));
        while self.entries.len() > self.cap {
            let oldest_key = {
                let mut best: Option<(&K, u64)> = None;
                for (key, (_, stamp)) in self.entries.iter() {
                    if best.is_none_or(|(_, best_stamp)| *stamp < best_stamp) {
                        best = Some((key, *stamp));
                    }
                }
                best.map(|(key, _)| K::clone(key))
            };
            let Some(oldest_key) = oldest_key else {
                break;
            };
            self.entries.remove(&oldest_key);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

impl LruCache<i64, ImageEntry> {
    fn complete(&mut self, key: &i64, result: Result<Arc<RenderImage>, ImageLoadError>) -> bool {
        let Some((entry, _)) = self.entries.get_mut(key) else {
            return false;
        };
        if !matches!(entry, ImageEntry::Loading) {
            return false;
        }
        *entry = match result {
            Ok(image) => ImageEntry::Loaded(image),
            Err(_) => ImageEntry::Failed,
        };
        true
    }

    fn mark_failed_if_loading(&mut self, key: &i64) {
        if let Some((entry, _)) = self.entries.get_mut(key)
            && matches!(entry, ImageEntry::Loading)
        {
            *entry = ImageEntry::Failed;
        }
    }

    fn remove_if_loading(&mut self, key: &i64) -> bool {
        if matches!(self.entries.get(key), Some((ImageEntry::Loading, _))) {
            self.entries.remove(key);
            true
        } else {
            false
        }
    }
}

struct Caches {
    thumbnails: LruCache<i64, ImageEntry>,
    previews: LruCache<i64, ImageEntry>,
}

impl Caches {
    fn new() -> Self {
        Self {
            thumbnails: LruCache::new(THUMB_CACHE_CAP),
            previews: LruCache::new(PREVIEW_CACHE_CAP),
        }
    }

    fn cache_mut(&mut self, kind: ImageKind) -> &mut LruCache<i64, ImageEntry> {
        match kind {
            ImageKind::Thumb => &mut self.thumbnails,
            ImageKind::Preview => &mut self.previews,
        }
    }
}

struct ImageRequest {
    kind: ImageKind,
    id: i64,
    rel_path: String,
    epoch: u64,
}

struct PendingQueue {
    queue: VecDeque<ImageRequest>,
    shutdown: bool,
}

type Notify = Arc<dyn Fn(ImageKind, i64) + Send + Sync>;

struct ImageLoaderInner {
    data_dir: PathBuf,
    caches: Arc<Mutex<Caches>>,
    queue: Arc<(Mutex<PendingQueue>, Condvar)>,
    latest_preview: Arc<AtomicI64>,
    epoch: Arc<AtomicU64>,
    join: Mutex<Option<JoinHandle<()>>>,
}

/// Cloneable handle to the shared image cache and decode worker.
#[derive(Clone)]
pub struct ImageLoader {
    inner: Arc<ImageLoaderInner>,
}

impl ImageLoader {
    pub fn spawn(data_dir: PathBuf, notify: Notify) -> Self {
        let caches = Arc::new(Mutex::new(Caches::new()));
        let queue = Arc::new((
            Mutex::new(PendingQueue {
                queue: VecDeque::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let latest_preview = Arc::new(AtomicI64::new(0));
        let epoch = Arc::new(AtomicU64::new(0));
        let worker_caches = caches.clone();
        let worker_queue = queue.clone();
        let worker_latest_preview = latest_preview.clone();
        let worker_epoch = epoch.clone();
        let worker_data_dir = data_dir.clone();
        let worker_notify = notify.clone();
        let join = match thread::Builder::new()
            .name("clipkit-images".to_owned())
            .spawn(move || {
                worker_loop(
                    worker_data_dir,
                    worker_caches,
                    worker_queue,
                    worker_latest_preview,
                    worker_epoch,
                    worker_notify,
                );
            }) {
            Ok(handle) => Some(handle),
            Err(error) => {
                tracing::warn!(event = "image_worker_spawn_failed", error = %error);
                None
            }
        };
        Self {
            inner: Arc::new(ImageLoaderInner {
                data_dir,
                caches,
                queue,
                latest_preview,
                epoch,
                join: Mutex::new(join),
            }),
        }
    }

    pub fn thumbnail_or_request(&self, id: i64, rel_path: &str) -> ImageEntry {
        self.get_or_request(ImageKind::Thumb, id, rel_path)
    }

    pub fn preview_or_request(&self, id: i64, rel_path: &str) -> ImageEntry {
        self.get_or_request(ImageKind::Preview, id, rel_path)
    }

    /// Cancel an in-flight preview that is no longer hovered.
    pub fn cancel_preview(&self, id: i64) {
        let _ =
            self.inner
                .latest_preview
                .compare_exchange(id, 0, Ordering::Relaxed, Ordering::Relaxed);
        if let Ok(mut caches) = self.inner.caches.lock()
            && let Some((entry, _)) = caches.previews.entries.get(&id)
            && matches!(entry, ImageEntry::Loading)
        {
            caches.previews.entries.remove(&id);
        }
    }

    fn get_or_request(&self, kind: ImageKind, id: i64, rel_path: &str) -> ImageEntry {
        let Ok(mut caches) = self.inner.caches.lock() else {
            return ImageEntry::Failed;
        };
        let cache = caches.cache_mut(kind);
        if let Some(entry) = cache.get(&id) {
            return entry.clone();
        }
        if kind == ImageKind::Preview {
            self.inner.latest_preview.store(id, Ordering::Relaxed);
        }
        cache.insert(id, ImageEntry::Loading);
        drop(caches);

        let mut stale_previews = Vec::new();
        let request = ImageRequest {
            kind,
            id,
            rel_path: rel_path.to_owned(),
            epoch: self.inner.epoch.load(Ordering::Relaxed),
        };
        let enqueued = {
            let (lock, cv) = &*self.inner.queue;
            let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
            if guard.shutdown {
                false
            } else if kind == ImageKind::Preview {
                let mut retained = VecDeque::with_capacity(guard.queue.len());
                while let Some(existing) = guard.queue.pop_front() {
                    if existing.kind == ImageKind::Preview {
                        stale_previews.push(existing.id);
                    } else {
                        retained.push_back(existing);
                    }
                }
                guard.queue = retained;
                if guard.queue.len() >= MAX_PENDING_REQUESTS {
                    false
                } else {
                    guard.queue.push_front(request);
                    cv.notify_one();
                    true
                }
            } else if guard.queue.len() >= MAX_PENDING_REQUESTS {
                false
            } else {
                guard.queue.push_back(request);
                cv.notify_one();
                true
            }
        };
        if !stale_previews.is_empty()
            && let Ok(mut caches) = self.inner.caches.lock()
        {
            for stale_id in stale_previews {
                caches.previews.remove_if_loading(&stale_id);
            }
        }
        if !enqueued {
            if let Ok(mut caches) = self.inner.caches.lock() {
                caches.cache_mut(kind).mark_failed_if_loading(&id);
            }
            return ImageEntry::Failed;
        }
        ImageEntry::Loading
    }

    pub fn clear_all(&self) {
        if let Ok(mut caches) = self.inner.caches.lock() {
            caches.thumbnails.clear();
            caches.previews.clear();
        }
        self.inner.epoch.fetch_add(1, Ordering::Relaxed);
        self.inner.latest_preview.store(0, Ordering::Relaxed);
        let (lock, _cv) = &*self.inner.queue;
        let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        guard.queue.clear();
    }

    pub fn data_dir(&self) -> &Path {
        &self.inner.data_dir
    }

    /// Stop the decode thread, waiting up to two seconds before detaching.
    pub fn shutdown(&self) {
        let (lock, cv) = &*self.inner.queue;
        {
            let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
            guard.shutdown = true;
            guard.queue.clear();
        }
        cv.notify_all();
        let join = match self.inner.join.lock() {
            Ok(mut guard) => guard.take(),
            Err(_) => None,
        };
        let Some(join) = join else {
            return;
        };
        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        while !join.is_finished() {
            if Instant::now() >= deadline {
                tracing::warn!(event = "image_worker_shutdown_timeout");
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        if join.join().is_err() {
            tracing::warn!(event = "image_worker_panicked");
        }
    }
}

fn abandon_loading(caches: &Arc<Mutex<Caches>>, kind: ImageKind, id: i64) {
    if let Ok(mut caches) = caches.lock() {
        caches.cache_mut(kind).remove_if_loading(&id);
    }
}

fn worker_loop(
    data_dir: PathBuf,
    caches: Arc<Mutex<Caches>>,
    queue: Arc<(Mutex<PendingQueue>, Condvar)>,
    latest_preview: Arc<AtomicI64>,
    epoch: Arc<AtomicU64>,
    notify: Notify,
) {
    loop {
        let request = {
            let (lock, cv) = &*queue;
            let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
            loop {
                if guard.shutdown {
                    return;
                }
                if let Some(request) = guard.queue.pop_front() {
                    break request;
                }
                guard = cv.wait(guard).unwrap_or_else(|error| error.into_inner());
            }
        };
        let stale_epoch = request.epoch != epoch.load(Ordering::Relaxed);
        if stale_epoch {
            continue;
        }
        if request.kind == ImageKind::Preview
            && latest_preview.load(Ordering::Relaxed) != request.id
        {
            abandon_loading(&caches, request.kind, request.id);
            continue;
        }
        let result = decode_request(&data_dir, request.kind, &request.rel_path);
        if request.epoch != epoch.load(Ordering::Relaxed) {
            continue;
        }
        if request.kind == ImageKind::Preview
            && latest_preview.load(Ordering::Relaxed) != request.id
        {
            abandon_loading(&caches, request.kind, request.id);
            continue;
        }
        let updated = match caches.lock() {
            Ok(mut caches) => caches.cache_mut(request.kind).complete(&request.id, result),
            Err(_) => false,
        };
        if updated {
            notify(request.kind, request.id);
        }
    }
}

fn decode_request(
    data_dir: &Path,
    kind: ImageKind,
    rel_path: &str,
) -> Result<Arc<RenderImage>, ImageLoadError> {
    let path = resolve_image_path(data_dir, rel_path)?;
    let mime = match kind {
        ImageKind::Thumb => {
            if !rel_path.ends_with(".png") {
                return Err(ImageLoadError::InvalidPath);
            }
            ImageMime::Png
        }
        ImageKind::Preview => {
            if rel_path.ends_with(".png") {
                ImageMime::Png
            } else if rel_path.ends_with(".jpg") || rel_path.ends_with(".jpeg") {
                ImageMime::Jpeg
            } else {
                return Err(ImageLoadError::InvalidPath);
            }
        }
    };
    let bytes = read_private_file(&path, MAX_IMAGE_BYTES as u64)?;
    let mut image = decode_image_checked(mime, &bytes).map_err(|_| ImageLoadError::Decode)?;
    if kind == ImageKind::Preview && image.width().max(image.height()) > MAX_PREVIEW_DIM {
        image = image.resize(
            MAX_PREVIEW_DIM,
            MAX_PREVIEW_DIM,
            image::imageops::FilterType::Triangle,
        );
    }
    render_image_from_dynamic(image)
}

fn render_image_from_dynamic(
    image: image::DynamicImage,
) -> Result<Arc<RenderImage>, ImageLoadError> {
    let mut rgba = image.into_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Ok(Arc::new(RenderImage::new([frame])))
}

fn resolve_image_path(data_dir: &Path, rel_path: &str) -> Result<PathBuf, ImageLoadError> {
    if !valid_rel_image_path(rel_path) {
        return Err(ImageLoadError::InvalidPath);
    }
    Ok(data_dir.join(rel_path))
}

fn valid_rel_image_path(rel_path: &str) -> bool {
    let path = Path::new(rel_path);
    let mut components = path.components();
    let Some(Component::Normal(first)) = components.next() else {
        return false;
    };
    if first != "images" {
        return false;
    }
    let Some(Component::Normal(name)) = components.next() else {
        return false;
    };
    if components.next().is_some() {
        return false;
    }
    let Some(name) = name.to_str() else {
        return false;
    };
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn read_private_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, ImageLoadError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| ImageLoadError::Io)?;
    let metadata = file.metadata().map_err(|_| ImageLoadError::Io)?;
    if !metadata.file_type().is_file() {
        return Err(ImageLoadError::InvalidPath);
    }
    if metadata.len() > max_bytes {
        return Err(ImageLoadError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ImageLoadError::Io)?;
    if bytes.len() as u64 != metadata.len() || bytes.len() as u64 > max_bytes {
        return Err(ImageLoadError::TooLarge);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::os::unix::fs::symlink;
    use std::sync::mpsc;
    use tempfile::TempDir;

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 200, 30, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("encode png");
        out
    }

    fn data_dir() -> TempDir {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join("images")).expect("images dir");
        temp
    }

    #[test]
    fn lru_cache_evicts_least_recently_used() {
        let mut cache = LruCache::new(3);
        cache.insert(1, "a");
        cache.insert(2, "b");
        cache.insert(3, "c");
        assert_eq!(cache.get(&1), Some(&"a"));
        cache.insert(4, "d");
        assert_eq!(cache.entries.len(), 3);
        assert!(cache.get(&2).is_none());
        assert_eq!(cache.get(&1), Some(&"a"));
        assert_eq!(cache.get(&3), Some(&"c"));
        assert_eq!(cache.get(&4), Some(&"d"));
    }

    #[test]
    fn relative_image_paths_are_validated() {
        assert!(valid_rel_image_path("images/abc123.png"));
        assert!(valid_rel_image_path("images/abc.thumb.png"));
        assert!(!valid_rel_image_path("../images/a.png"));
        assert!(!valid_rel_image_path("images/../a.png"));
        assert!(!valid_rel_image_path("images/sub/a.png"));
        assert!(!valid_rel_image_path("images/.hidden.png"));
        assert!(!valid_rel_image_path("/etc/passwd"));
        assert!(!valid_rel_image_path("other/a.png"));
        assert_eq!(
            resolve_image_path(Path::new("/data"), "images/../a.png"),
            Err(ImageLoadError::InvalidPath)
        );
    }

    #[test]
    fn thumbnail_and_preview_decode_with_size_limits() {
        let temp = data_dir();
        let dir = temp.path();
        let thumb = png_bytes(320, 240);
        let original = png_bytes(800, 600);
        let wide = png_bytes(2570, 10);
        std::fs::write(dir.join("images/a.thumb.png"), &thumb).unwrap();
        std::fs::write(dir.join("images/a.png"), &original).unwrap();
        std::fs::write(dir.join("images/wide.png"), &wide).unwrap();

        let thumb_image = decode_request(dir, ImageKind::Thumb, "images/a.thumb.png").unwrap();
        let size = thumb_image.size(0);
        assert_eq!((size.width.0, size.height.0), (320, 240));

        let preview = decode_request(dir, ImageKind::Preview, "images/a.png").unwrap();
        let size = preview.size(0);
        assert_eq!((size.width.0, size.height.0), (800, 600));

        let resized = decode_request(dir, ImageKind::Preview, "images/wide.png").unwrap();
        let size = resized.size(0);
        assert_eq!(size.width.0, MAX_PREVIEW_DIM as i32);
        assert_eq!(size.height.0, 10);
    }

    #[test]
    fn corrupt_missing_and_symlink_files_fail_cleanly() {
        let temp = data_dir();
        let dir = temp.path();
        std::fs::write(dir.join("images/bad.png"), b"not a png").unwrap();
        assert_eq!(
            decode_request(dir, ImageKind::Thumb, "images/bad.png").unwrap_err(),
            ImageLoadError::Decode
        );
        assert_eq!(
            decode_request(dir, ImageKind::Thumb, "images/missing.png").unwrap_err(),
            ImageLoadError::Io
        );
        let outside = temp.path().join("outside.png");
        std::fs::write(&outside, png_bytes(4, 4)).unwrap();
        symlink(&outside, dir.join("images/link.png")).unwrap();
        assert_eq!(
            decode_request(dir, ImageKind::Preview, "images/link.png").unwrap_err(),
            ImageLoadError::Io
        );
        assert_eq!(
            decode_request(dir, ImageKind::Preview, "images/bad.jpg").unwrap_err(),
            ImageLoadError::Io
        );
    }

    #[test]
    fn background_loader_decodes_and_notifies() {
        let temp = data_dir();
        let thumb = png_bytes(32, 16);
        std::fs::write(temp.path().join("images/a.thumb.png"), &thumb).unwrap();
        let (notify_tx, notify_rx) = mpsc::channel();
        let loader = ImageLoader::spawn(
            temp.path().to_path_buf(),
            Arc::new(move |kind, id| {
                let _ = notify_tx.send((kind, id));
            }),
        );
        assert!(matches!(
            loader.thumbnail_or_request(7, "images/a.thumb.png"),
            ImageEntry::Loading
        ));
        assert_eq!(
            notify_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("image notification"),
            (ImageKind::Thumb, 7)
        );
        match loader.thumbnail_or_request(7, "images/a.thumb.png") {
            ImageEntry::Loaded(image) => {
                let size = image.size(0);
                assert_eq!((size.width.0, size.height.0), (32, 16));
            }
            _ => panic!("expected loaded thumbnail"),
        }
        loader.clear_all();
        assert!(matches!(
            loader.thumbnail_or_request(7, "images/a.thumb.png"),
            ImageEntry::Loading
        ));
        loader.shutdown();
        assert!(matches!(
            loader.thumbnail_or_request(8, "images/a.thumb.png"),
            ImageEntry::Failed
        ));
    }

    #[test]
    fn private_read_enforces_size_and_regular_file_checks() {
        let temp = data_dir();
        let file = temp.path().join("images/big.png");
        std::fs::write(&file, b"0123456789").unwrap();
        assert_eq!(
            read_private_file(&file, 5).unwrap_err(),
            ImageLoadError::TooLarge
        );
        assert_eq!(
            read_private_file(&temp.path().join("images"), 5).unwrap_err(),
            ImageLoadError::InvalidPath
        );
        assert_eq!(
            read_private_file(&temp.path().join("images/missing.png"), 5).unwrap_err(),
            ImageLoadError::Io
        );
    }

    #[test]
    fn caches_enforce_thumbnail_and_preview_caps() {
        let mut caches = Caches::new();
        for id in 0..(PREVIEW_CACHE_CAP as i64 + 4) {
            caches.previews.insert(id, ImageEntry::Loading);
        }
        assert_eq!(caches.previews.entries.len(), PREVIEW_CACHE_CAP);
        for id in 0..(THUMB_CACHE_CAP as i64 + 10) {
            caches.thumbnails.insert(id, ImageEntry::Loading);
        }
        assert_eq!(caches.thumbnails.entries.len(), THUMB_CACHE_CAP);
    }

    #[test]
    fn failed_decode_is_cached_as_failed() {
        let temp = data_dir();
        std::fs::write(temp.path().join("images/bad.png"), b"broken").unwrap();
        let (notify_tx, notify_rx) = mpsc::channel();
        let loader = ImageLoader::spawn(
            temp.path().to_path_buf(),
            Arc::new(move |kind, id| {
                let _ = notify_tx.send((kind, id));
            }),
        );
        assert!(matches!(
            loader.thumbnail_or_request(3, "images/bad.png"),
            ImageEntry::Loading
        ));
        let _ = notify_rx.recv_timeout(Duration::from_secs(2));
        assert!(matches!(
            loader.thumbnail_or_request(3, "images/bad.png"),
            ImageEntry::Failed
        ));
        loader.shutdown();
    }
}
