//! egui loaders for `https://` thumbnails: the download (on the backend runtime), and
//! the textures made from them, kept under a memory budget.
//!
//! Reusing the backend's reqwest client avoids a second HTTP/TLS stack in the binary.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::load::{Bytes, BytesLoadResult, BytesLoader, BytesPoll, ImagePoll, LoadError, SizeHint, SizedTexture, TextureLoadResult, TextureLoader, TexturePoll};
use egui::{TextureHandle, TextureOptions, Vec2};
use tokio::sync::{Semaphore, oneshot};

use crate::backend::Backend;

/// A failed download is tried again when it's next needed after this long.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// Give a cover scrolled out of view a little time to come back before canceling it.
const PENDING_UNUSED: Duration = Duration::from_secs(5);
/// Run age-based cleanup about once a second during animation, not on every pass.
const SWEEP_PASSES: u64 = 60;
/// Thumbnails up to this size are also kept on disk, so the next launch shows them at
/// once (the account picture, playlist covers, the home feed).
const DISK_MAX_FILE: usize = 256 * 1024;
/// The disk cache is trimmed to this, oldest first, at launch.
const DISK_BUDGET: u64 = 64 * 1024 * 1024;
/// A page full of covers doesn't ask for them all at once. Slow downloads shouldn't
/// hold up the pictures already on disk, including those in downloaded songs.
static DOWNLOADS: Semaphore = Semaphore::const_new(8);
const MAX_DISK_JOBS: usize = 4;
static DISK_JOBS: Semaphore = Semaphore::const_new(MAX_DISK_JOBS);
/// Limit each response while it's coming in, before it counts against the cache.
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
/// Downloaded pictures not made into textures yet, kept in memory.
const BYTES_BUDGET: usize = 32 * 1024 * 1024;

struct Picture {
    bytes: Arc<[u8]>,
    mime: Option<String>,
}

enum Entry {
    /// Dropping this receiver tells just this request to stop, even if the same URI
    /// is requested again before the old task runs.
    Pending { seen: Instant, _keep: oneshot::Receiver<()> },
    Ready(Picture),
    Failed(String, Instant),
}

#[derive(Default)]
struct ByteCache {
    entries: HashMap<String, Entry>,
    total_bytes: usize,
    pending: usize,
}

fn is_http(uri: &str) -> bool {
    uri.starts_with("https://") || uri.starts_with("http://")
}

/// A downloaded song's cover, read from its file: this and the song's id.
pub const FILE_COVER: &str = "song-cover://";

pub struct HttpImages {
    backend: Arc<Backend>,
    cache: Arc<Mutex<ByteCache>>,
    dir: Arc<Path>,
}

impl HttpImages {
    pub fn new(backend: Backend) -> Self {
        let dir = backend.data_dir().join("thumbs");
        backend.spawn(trim_thumbnails(dir.clone(), DISK_BUDGET));
        Self { backend: Arc::new(backend), cache: Default::default(), dir: dir.into() }
    }
}

impl ByteCache {
    fn get(&mut self, uri: &str) -> Option<BytesLoadResult> {
        Some(match self.entries.get_mut(uri)? {
            Entry::Ready(picture) => Ok(BytesPoll::Ready {
                size: None,
                bytes: Bytes::Shared(picture.bytes.clone()),
                mime: picture.mime.clone(),
            }),
            Entry::Pending { seen, .. } => {
                *seen = Instant::now();
                Ok(BytesPoll::Pending { size: None })
            }
            Entry::Failed(e, at) if at.elapsed() < RETRY_AFTER => Err(LoadError::Loading(e.clone())),
            Entry::Failed(..) => return None,
        })
    }

    /// Start a miss or retry an expired failure, under the same lock as `get`.
    fn start(&mut self, uri: &str) -> oneshot::Sender<()> {
        let (request, keep) = oneshot::channel();
        let old = self.entries.insert(uri.to_owned(), Entry::Pending { seen: Instant::now(), _keep: keep });
        debug_assert!(matches!(old, None | Some(Entry::Failed(..))));
        self.pending += 1;
        request
    }

    fn store(&mut self, uri: &str, request: &oneshot::Sender<()>, result: anyhow::Result<Picture>) -> bool {
        // Forget can race the last await. Check under the lock so an old result
        // can't replace a new request for the same URI.
        if request.is_closed() {
            return false;
        }
        let Some(slot) = self.entries.get_mut(uri) else { return false };
        debug_assert!(matches!(slot, Entry::Pending { .. }));
        self.pending -= 1;
        *slot = match result {
            Ok(picture) => {
                self.total_bytes += picture.bytes.len();
                Entry::Ready(picture)
            }
            Err(e) => Entry::Failed(e.to_string(), Instant::now()),
        };
        self.trim(uri, BYTES_BUDGET);
        true
    }

    /// Pictures never made into textures (e.g. one that can't be decoded) would
    /// otherwise stay. Keep the one just loaded; the others can be read again.
    fn trim(&mut self, keep: &str, budget: usize) {
        if self.total_bytes <= budget {
            return;
        }
        let evicted = self.entries.extract_if(|uri, entry| uri != keep && matches!(entry, Entry::Ready(_)));
        for (_, entry) in evicted {
            if let Entry::Ready(picture) = entry {
                self.total_bytes -= picture.bytes.len();
            }
            if self.total_bytes <= budget {
                break;
            }
        }
    }

    fn forget(&mut self, uri: &str) {
        match self.entries.remove(uri) {
            Some(Entry::Ready(picture)) => self.total_bytes -= picture.bytes.len(),
            Some(Entry::Pending { .. }) => self.pending -= 1,
            Some(Entry::Failed(..)) | None => {}
        }
    }

    fn sweep(&mut self, now: Instant) {
        self.entries.retain(|_, entry| match entry {
            Entry::Failed(_, at) => now.duration_since(*at) < RETRY_AFTER,
            Entry::Pending { seen, .. } if now.duration_since(*seen) >= PENDING_UNUSED => {
                self.pending -= 1;
                false
            }
            _ => true,
        });
    }
}

/// Where `uri` is kept on disk. Thumbnail URLs change when the picture does.
fn disk_path(dir: &Path, uri: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    uri.hash(&mut h);
    dir.join(format!("{:016x}", h.finish()))
}

/// Wait before spawning, not on a blocking thread. Once started, even a canceled
/// cover read holds its turn until the file's tags have actually been read.
async fn on_disk<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> anyhow::Result<T> {
    let turn = DISK_JOBS.acquire().await?;
    Ok(tokio::task::spawn_blocking(move || {
        let _turn = turn;
        work()
    }).await?)
}

async fn trim_thumbnails(dir: PathBuf, budget: u64) {
    // Names are plain URL hashes. The shared trim sorts only over budget;
    // write_atomic creates the folder on the first write if it isn't there.
    let _ = on_disk(move || crate::cache::trim(&dir, "", budget, |_, _| false)).await;
}

fn read_thumbnail(path: &Path) -> Option<Picture> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(DISK_MAX_FILE as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() || bytes.len() > DISK_MAX_FILE {
        return None;
    }
    crate::cache::touch(path);
    Some(Picture { bytes: bytes.into(), mime: None })
}

async fn download(http: &reqwest::Client, uri: &str, limit: usize) -> anyhow::Result<Picture> {
    let mut resp = http.get(uri).send().await?.error_for_status()?;
    let len = resp.content_length().unwrap_or(0);
    anyhow::ensure!(len <= limit as u64, "image too large");
    let mime = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_owned);
    // Compressed and chunked responses need not advertise a length.
    let mut bytes = Vec::with_capacity((len as usize).min(DISK_MAX_FILE));
    while let Some(chunk) = resp.chunk().await? {
        anyhow::ensure!(chunk.len() <= limit - bytes.len(), "image too large");
        bytes.extend_from_slice(&chunk);
    }
    anyhow::ensure!(!bytes.is_empty(), "empty image");
    Ok(Picture { bytes: bytes.into(), mime })
}

async fn load_picture(backend: &Backend, dir: &Path, uri: &str) -> anyhow::Result<Picture> {
    // The song's own file stays available offline and needs no second copy on disk.
    if let Some(id) = uri.strip_prefix(FILE_COVER).map(str::to_owned) {
        return on_disk(move || {
            let bytes = crate::downloads::cover(&id).filter(|b| !b.is_empty()).ok_or_else(|| anyhow::anyhow!("no cover in the file"))?;
            anyhow::ensure!(bytes.len() <= BYTES_BUDGET, "image too large");
            Ok(Picture { bytes: bytes.into(), mime: None })
        }).await?;
    }
    let file = disk_path(dir, uri);
    let path = file.clone();
    if let Ok(Some(picture)) = on_disk(move || read_thumbnail(&path)).await {
        return Ok(picture);
    }
    // A slow disk must not leave an unbounded queue of completed downloads in memory.
    let _turn = DOWNLOADS.acquire().await?;
    let picture = download(&backend.http(), uri, MAX_RESPONSE_BYTES).await?;
    if picture.bytes.len() <= DISK_MAX_FILE {
        let bytes = picture.bytes.clone();
        let _ = on_disk(move || crate::cache::write_atomic(&file, &bytes)).await;
    }
    Ok(picture)
}

impl BytesLoader for HttpImages {
    fn id(&self) -> &str {
        egui::generate_loader_id!(HttpImages)
    }

    fn load(&self, _ctx: &egui::Context, uri: &str) -> BytesLoadResult {
        if !is_http(uri) && !uri.starts_with(FILE_COVER) {
            return Err(LoadError::NotSupported);
        }
        let mut request = {
            let mut cache = self.cache.lock().unwrap();
            if let Some(result) = cache.get(uri) {
                return result;
            }
            cache.start(uri)
        };
        let cache = Arc::downgrade(&self.cache);
        let (backend, dir, uri) = (self.backend.clone(), self.dir.clone(), uri.to_owned());
        self.backend.spawn(async move {
            let result = tokio::select! {
                biased;
                _ = request.closed() => return,
                result = load_picture(&backend, &dir, &uri) => result,
            };
            let Some(cache) = cache.upgrade() else { return };
            let stored = cache.lock().unwrap().store(&uri, &request, result);
            if stored {
                backend.wake();
            }
        });
        Ok(BytesPoll::Pending { size: None })
    }

    fn forget(&self, uri: &str) {
        self.cache.lock().unwrap().forget(uri);
    }

    fn forget_all(&self) {
        *self.cache.lock().unwrap() = ByteCache::default();
    }

    fn end_pass(&self, pass_index: u64) {
        if pass_index.is_multiple_of(SWEEP_PASSES) {
            self.cache.lock().unwrap().sweep(Instant::now());
        }
    }

    fn byte_size(&self) -> usize {
        self.cache.lock().unwrap().total_bytes
    }

    fn has_pending(&self) -> bool {
        self.cache.lock().unwrap().pending != 0
    }
}

#[cfg(test)]
mod byte_cache_tests {
    use super::*;

    fn picture(size: usize) -> Picture {
        Picture { bytes: vec![0; size].into(), mime: None }
    }

    #[test]
    fn byte_and_pending_counts_follow_completions_eviction_and_forget() {
        let mut cache = ByteCache::default();
        let first = cache.start("first");
        let second = cache.start("second");
        let _waiting = cache.start("waiting");
        let failed = cache.start("failed");
        assert_eq!(cache.pending, 4);
        assert!(cache.store("first", &first, Ok(picture(7))));
        assert!(cache.store("second", &second, Ok(picture(5))));
        assert!(cache.store("failed", &failed, Err(anyhow::anyhow!("offline"))));
        assert_eq!((cache.total_bytes, cache.pending), (12, 1));

        cache.trim("second", 10);
        assert_eq!((cache.total_bytes, cache.pending), (5, 1));
        assert!(cache.get("first").is_none());
        assert!(matches!(cache.get("second"), Some(Ok(BytesPoll::Ready { .. }))));
        assert!(matches!(cache.get("waiting"), Some(Ok(BytesPoll::Pending { .. }))));
        assert!(matches!(cache.get("failed"), Some(Err(LoadError::Loading(_)))));
        cache.forget("second");
        cache.forget("second");
        cache.forget("waiting");
        assert_eq!((cache.total_bytes, cache.pending), (0, 0));
    }

    #[test]
    fn a_forgotten_request_cannot_complete_its_replacement() {
        let mut cache = ByteCache::default();
        let old = cache.start("same");
        cache.forget("same");
        let new = cache.start("same");
        assert!(old.is_closed());
        assert!(!cache.store("same", &old, Ok(picture(9))));
        assert_eq!((cache.total_bytes, cache.pending), (0, 1));
        assert!(cache.store("same", &new, Ok(picture(3))));
        assert_eq!((cache.total_bytes, cache.pending), (3, 0));
    }

    #[test]
    fn sweep_expires_failures_and_only_cancels_unseen_requests() {
        let mut cache = ByteCache::default();
        let gone = cache.start("gone");
        let visible = cache.start("visible");
        let now = Instant::now();
        for entry in cache.entries.values_mut() {
            if let Entry::Pending { seen, .. } = entry {
                *seen = now - PENDING_UNUSED;
            }
        }
        cache.entries.insert("old".into(), Entry::Failed("offline".into(), now - RETRY_AFTER));
        cache.entries.insert("recent".into(), Entry::Failed("offline".into(), now));
        assert!(cache.get("old").is_none(), "a retry doesn't wait for a sweep");
        assert!(cache.get("visible").is_some());
        cache.sweep(Instant::now());
        assert!(gone.is_closed() && !visible.is_closed());
        assert_eq!(cache.pending, 1);
        assert!(!cache.entries.contains_key("old"));
        assert!(cache.entries.contains_key("recent"));
    }

    #[test]
    fn disk_hits_are_touched_and_oversized_files_are_misses() {
        use std::time::SystemTime;
        let dir = std::env::temp_dir().join(format!("groova-thumb-test-{}", std::process::id()));
        let path = disk_path(&dir, "https://example.test/cover");
        crate::cache::write_atomic(&path, b"cover").unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        assert_eq!(&*read_thumbnail(&path).unwrap().bytes, b"cover");
        assert!(std::fs::metadata(&path).unwrap().modified().unwrap() > old);
        std::fs::write(&path, vec![0; DISK_MAX_FILE + 1]).unwrap();
        assert!(read_thumbnail(&path).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn disk_trim_keeps_the_budget_and_drops_the_oldest_first() {
        let dir = std::env::temp_dir().join(format!("groova-thumb-trim-test-{}", std::process::id()));
        let first = disk_path(&dir, "https://example.test/first");
        let second = disk_path(&dir, "https://example.test/second");
        crate::cache::write_atomic(&first, b"ab").unwrap();
        crate::cache::write_atomic(&second, b"cd").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        std::fs::File::options().write(true).open(&first).unwrap().set_modified(old).unwrap();
        trim_thumbnails(dir.clone(), 4).await;
        assert!(first.exists() && second.exists());
        trim_thumbnails(dir.clone(), 3).await;
        assert!(!first.exists() && second.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_canceled_disk_job_keeps_its_permit_until_the_read_finishes() {
        let _others = DISK_JOBS.acquire_many((MAX_DISK_JOBS - 1) as u32).await.unwrap();
        let (started, waiting) = oneshot::channel();
        let (finish, release) = std::sync::mpsc::channel();
        let job = tokio::spawn(on_disk(move || {
            started.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(5)).unwrap();
        }));
        waiting.await.unwrap();
        job.abort();
        assert!(job.await.is_err());
        assert_eq!(DISK_JOBS.available_permits(), 0);
        finish.send(()).unwrap();
        let _last = tokio::time::timeout(Duration::from_secs(5), DISK_JOBS.acquire()).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn declared_and_chunked_downloads_obey_the_same_limit() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/thumb", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            // Neither oversized response finishes. Refuse them without waiting for EOF.
            let mut sockets = Vec::new();
            for response in [
                "Content-Length: 5\r\n\r\n",
                "Transfer-Encoding: chunked\r\n\r\n2\r\nab\r\n3\r\ncde\r\n",
                "Content-Length: 4\r\nContent-Type: image/png\r\n\r\nabcd",
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 4096]).await.unwrap();
                socket.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{response}").as_bytes()).await.unwrap();
                sockets.push(socket);
            }
        });
        let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
        for _ in 0..2 {
            let Err(e) = download(&http, &url, 4).await else { panic!("oversized image accepted") };
            assert_eq!(e.to_string(), "image too large");
        }
        let image = download(&http, &url, 4).await.unwrap();
        assert_eq!(&*image.bytes, b"abcd");
        assert_eq!(image.mime.as_deref(), Some("image/png"));
        server.await.unwrap();
    }
}

/// GPU memory the thumbnails may keep before the least recently drawn are dropped.
const TEXTURE_BUDGET: usize = 64 * 1024 * 1024;
/// A big picture (now playing's cover, a banner: 3.5 MB at 960 px) not drawn for this
/// long is dropped even under the budget: one per song played would otherwise pile up
/// until it. It comes back from the disk cache when it's next shown.
const BIG: usize = 1024 * 1024;
const BIG_UNUSED: Duration = Duration::from_secs(30);
/// Small covers also become stale after a few minutes without being drawn.
const UNUSED: Duration = Duration::from_secs(4 * 60);

struct Texture {
    handle: TextureHandle,
    options: TextureOptions,
    size: Vec2,
    bytes: usize,
    last_used: u64,
    /// When it was last drawn.
    drawn: Instant,
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct TextureKey {
    uri: String,
    size_hint: Option<SizeHint>,
}

impl TextureKey {
    fn new(uri: &str, size_hint: SizeHint) -> Self {
        Self { uri: uri.to_owned(), size_hint: uri.starts_with(FILE_COVER).then_some(size_hint) }
    }
}

#[derive(Default)]
struct TextureState {
    pass: u64,
    total_bytes: usize,
    cache: HashMap<TextureKey, Texture>,
}

/// Texture loader for `https://` images (and bundled previews). Unlike egui's default one it drops the
/// downloaded and decoded copies once the texture exists (only the GPU copy is
/// needed), and it keeps the textures under [`TEXTURE_BUDGET`] by evicting the ones
/// not drawn for longest, so browsing for hours doesn't grow without bound and nothing
/// on screen is ever thrown away.
#[derive(Default)]
pub struct Textures {
    state: Mutex<TextureState>,
}

impl TextureLoader for Textures {
    fn id(&self) -> &str {
        egui::generate_loader_id!(Textures)
    }

    fn load(&self, ctx: &egui::Context, uri: &str, options: TextureOptions, size_hint: SizeHint) -> TextureLoadResult {
        // Also the bundled theme covers and icon previews: egui's own loader would keep
        // each one decoded, as well as its texture, until the app closes.
        if !is_http(uri) && !uri.starts_with(FILE_COVER) && !uri.starts_with("bytes://theme-cover/") && !uri.starts_with("bytes://app-icon/") {
            return Err(LoadError::NotSupported);
        }
        {
            let mut state = self.state.lock().unwrap();
            let pass = state.pass;
            let key = TextureKey::new(uri, size_hint);
            if let Some(t) = state.cache.get_mut(&key).filter(|t| t.options == options) {
                t.last_used = pass;
                t.drawn = Instant::now();
                return Ok(TexturePoll::Ready { texture: SizedTexture::new(t.handle.id(), t.size) });
            }
        }
        match ctx.try_load_image(uri, size_hint)? {
            ImagePoll::Pending { size } => Ok(TexturePoll::Pending { size }),
            ImagePoll::Ready { image } => {
                let image = if uri.starts_with(FILE_COVER) {
                    match downscaled_size(image.size, size_hint) {
                        Some(size) => Arc::new(downscale_cover(&image, size)),
                        None => image,
                    }
                } else {
                    image
                };
                let size = image.source_size;
                let handle = ctx.load_texture(uri, image, options);
                let texture = SizedTexture::new(handle.id(), size);
                let bytes = handle.byte_size();
                let loaders = ctx.loaders();
                for l in loaders.bytes.lock().iter() {
                    l.forget(uri);
                }
                for l in loaders.image.lock().iter() {
                    l.forget(uri);
                }
                let mut state = self.state.lock().unwrap();
                let last_used = state.pass;
                if let Some(previous) = state.cache.insert(TextureKey::new(uri, size_hint), Texture { handle, options, size, bytes, last_used, drawn: Instant::now() }) {
                    state.total_bytes -= previous.bytes;
                }
                state.total_bytes += bytes;
                Ok(TexturePoll::Ready { texture })
            }
        }
    }

    fn forget(&self, uri: &str) {
        let mut state = self.state.lock().unwrap();
        let mut removed = 0;
        state.cache.retain(|key, t| {
            let keep = key.uri != uri;
            if !keep {
                removed += t.bytes;
            }
            keep
        });
        state.total_bytes -= removed;
    }

    fn forget_all(&self) {
        let mut state = self.state.lock().unwrap();
        state.cache.clear();
        state.total_bytes = 0;
    }

    fn end_pass(&self, pass_index: u64) {
        let mut state = self.state.lock().unwrap();
        state.pass = pass_index;
        if pass_index.is_multiple_of(SWEEP_PASSES) {
            let mut removed = 0usize;
            state.cache.retain(|_, t| {
                let unused_for = t.drawn.elapsed();
                let keep = if t.bytes >= BIG { unused_for < BIG_UNUSED } else { unused_for < UNUSED };
                if !keep { removed += t.bytes; }
                keep
            });
            state.total_bytes -= removed;
        }
        if state.total_bytes <= TEXTURE_BUDGET {
            return;
        }
        // Oldest first; anything drawn in the last couple of frames stays.
        let mut old: Vec<(u64, TextureKey)> = state.cache.iter().filter(|(_, t)| t.last_used + 2 < pass_index).map(|(k, t)| (t.last_used, k.clone())).collect();
        old.sort_unstable();
        for (_, key) in old {
            if state.total_bytes <= TEXTURE_BUDGET * 3 / 4 {
                break;
            }
            if let Some(t) = state.cache.remove(&key) {
                state.total_bytes -= t.bytes;
            }
        }
    }

    fn byte_size(&self) -> usize {
        self.state.lock().unwrap().total_bytes
    }
}

#[cfg(test)]
mod cache_tests {
    use super::{BIG, TEXTURE_BUDGET, Texture, TextureKey, TextureLoader, Textures};
    use egui::load::SizeHint;
    use egui::{Color32, ColorImage, TextureOptions};
    use std::time::Instant;

    fn key(name: &str) -> TextureKey {
        TextureKey::new(name, SizeHint::default())
    }

    fn insert(textures: &Textures, ctx: &egui::Context, name: &str, bytes: usize, last_used: u64) {
        let handle = ctx.load_texture(name, ColorImage::filled([1, 1], Color32::WHITE), TextureOptions::LINEAR);
        let size = egui::Vec2::splat(1.0);
        let mut state = textures.state.lock().unwrap();
        state.total_bytes += bytes;
        state.cache.insert(key(name), Texture { handle, options: TextureOptions::LINEAR, size, bytes, last_used, drawn: Instant::now() - super::BIG_UNUSED - std::time::Duration::from_secs(1) });
    }

    #[test]
    fn byte_total_tracks_forget_and_eviction() {
        let ctx = egui::Context::default();
        let textures = Textures::default();
        insert(&textures, &ctx, "first", BIG, 0);
        insert(&textures, &ctx, "second", BIG, 0);
        assert_eq!(TextureLoader::byte_size(&textures), BIG * 2);
        TextureLoader::forget(&textures, "first");
        assert_eq!(TextureLoader::byte_size(&textures), BIG);
        TextureLoader::forget_all(&textures);
        assert_eq!(TextureLoader::byte_size(&textures), 0);

        insert(&textures, &ctx, "old-a", TEXTURE_BUDGET / 2, 0);
        insert(&textures, &ctx, "old-b", TEXTURE_BUDGET / 2, 1);
        insert(&textures, &ctx, "current", TEXTURE_BUDGET / 4, 99);
        TextureLoader::end_pass(&textures, 100);
        assert!(TextureLoader::byte_size(&textures) <= TEXTURE_BUDGET * 3 / 4);
        assert!(textures.state.lock().unwrap().cache.contains_key(&key("current")));
    }

    #[test]
    fn periodic_sweep_evicts_stale_small_textures_and_tracks_bytes() {
        let ctx = egui::Context::default();
        let textures = Textures::default();
        insert(&textures, &ctx, "stale-small", 32 * 32 * 4, 0);
        insert(&textures, &ctx, "recent-small", 32 * 32 * 4, 59);
        textures.state.lock().unwrap().cache.get_mut(&key("stale-small")).unwrap().drawn =
            Instant::now() - super::UNUSED - std::time::Duration::from_secs(1);
        let expected = 2 * 32 * 32 * 4;
        assert_eq!(TextureLoader::byte_size(&textures), expected);

        TextureLoader::end_pass(&textures, super::SWEEP_PASSES);

        assert!(!textures.state.lock().unwrap().cache.contains_key(&key("stale-small")));
        assert!(textures.state.lock().unwrap().cache.contains_key(&key("recent-small")));
        assert_eq!(TextureLoader::byte_size(&textures), 32 * 32 * 4);
    }

    #[test]
    #[ignore = "manual release-mode performance baseline"]
    fn end_pass_large_cache_baseline() {
        use std::hint::black_box;
        use std::time::Instant;

        let ctx = egui::Context::default();
        let textures = Textures::default();
        for i in 0..10_000 {
            insert(&textures, &ctx, &format!("texture-{i}"), 4, 0);
        }
        let start = Instant::now();
        for pass in 1..=1_000 {
            // Avoid periodic sweeps and budget eviction to isolate the within-budget path.
            TextureLoader::end_pass(&textures, pass * 60 + 1);
            black_box(TextureLoader::byte_size(&textures));
        }
        let cached = start.elapsed();
        let start = Instant::now();
        for _ in 0..1_000 {
            let state = textures.state.lock().unwrap();
            let total = state.cache.values().map(|t| {
                black_box(t.drawn.elapsed() < super::BIG_UNUSED);
                black_box(t.handle.byte_size())
            }).sum::<usize>();
            black_box(total);
        }
        eprintln!("images::end_pass cache=10k passes=1k: cached={cached:?}, legacy full scan={:?}", start.elapsed());
    }
}

/// Return a smaller pixel size only when the hint actually shrinks the source image.
fn downscaled_size([width, height]: [usize; 2], hint: SizeHint) -> Option<[usize; 2]> {
    if width == 0 || height == 0 {
        return None;
    }
    let scale = match hint {
        SizeHint::Scale(scale) => scale.0.min(1.0),
        SizeHint::Width(w) => (w as f32 / width as f32).min(1.0),
        SizeHint::Height(h) => (h as f32 / height as f32).min(1.0),
        SizeHint::Size { width: w, height: h, .. } => (w as f32 / width as f32).min(h as f32 / height as f32).min(1.0),
    };
    if scale >= 1.0 {
        return None;
    }
    let size = [((width as f32 * scale).round() as usize).max(1), ((height as f32 * scale).round() as usize).max(1)];
    (size[0] < width || size[1] < height).then_some(size)
}

/// Raster decoders don't necessarily honor `SizeHint`; keep song files' embedded covers
/// small when a row only asks to display a thumbnail.
fn downscale_cover(image: &egui::ColorImage, [new_width, new_height]: [usize; 2]) -> egui::ColorImage {
    let [width, height] = image.size;
    let rgba = image::RgbaImage::from_fn(width as u32, height as u32, |x, y| {
        image::Rgba(image.pixels[y as usize * width + x as usize].to_srgba_unmultiplied())
    });
    let resized = image::imageops::resize(&rgba, new_width as u32, new_height as u32, image::imageops::FilterType::Lanczos3);
    egui::ColorImage::new(
        [new_width, new_height],
        resized.pixels().map(|p| egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])).collect(),
    )
}

#[cfg(test)]
mod downscale_tests {
    use super::{downscale_cover, downscaled_size, Texture, TextureKey, TextureLoader, Textures, FILE_COVER};
    use egui::load::{ImageLoadResult, ImageLoader, ImagePoll, SizeHint, TexturePoll};
    use egui::{Color32, ColorImage, TextureOptions, Vec2};
    use std::sync::Arc;
    use std::time::Instant;

    struct Covers(ColorImage);

    impl ImageLoader for Covers {
        fn id(&self) -> &str { "images::downscale_tests::Covers" }
        fn load(&self, _ctx: &egui::Context, uri: &str, _hint: SizeHint) -> ImageLoadResult {
            if uri.starts_with(FILE_COVER) { Ok(ImagePoll::Ready { image: Arc::new(self.0.clone()) }) } else { Err(egui::load::LoadError::NotSupported) }
        }
        fn forget(&self, _uri: &str) {}
        fn forget_all(&self) {}
        fn byte_size(&self) -> usize { 0 }
    }

    fn load_size(loader: &Textures, ctx: &egui::Context, uri: &str, hint: SizeHint) -> Vec2 {
        match TextureLoader::load(loader, ctx, uri, TextureOptions::LINEAR, hint).unwrap() {
            TexturePoll::Ready { texture } => texture.size,
            TexturePoll::Pending { .. } => panic!("test image should be ready"),
        }
    }

    #[test]
    fn small_song_cover_texture_does_not_shadow_larger_view() {
        let ctx = egui::Context::default();
        ctx.add_image_loader(Arc::new(Covers(ColorImage::filled([128, 128], Color32::WHITE))));
        let loader = Textures::default();
        let uri = format!("{FILE_COVER}track-id");

        assert_eq!(load_size(&loader, &ctx, &uri, SizeHint::Width(32)), Vec2::splat(32.0));
        assert_eq!(load_size(&loader, &ctx, &uri, SizeHint::Width(96)), Vec2::splat(96.0));
        assert_eq!(loader.state.lock().unwrap().cache.len(), 2);
    }

    #[test]
    fn downscaling_never_upscales_or_resizes_when_target_is_large_enough() {
        assert_eq!(downscaled_size([128, 64], SizeHint::Width(32)), Some([32, 16]));
        assert_eq!(downscaled_size([128, 64], SizeHint::Width(128)), None);
        assert_eq!(downscaled_size([128, 64], SizeHint::Width(256)), None);
        let image = ColorImage::filled([128, 64], Color32::WHITE);
        assert_eq!(downscale_cover(&image, [32, 16]).size, [32, 16]);
        assert_eq!(image.size, [128, 64]);
    }

    #[test]
    fn forget_removes_every_size_variant_for_only_that_uri() {
        let loader = Textures::default();
        let ctx = egui::Context::default();
        let mut state = loader.state.lock().unwrap();
        for (uri, hint) in [("song-cover://one", SizeHint::Width(32)), ("song-cover://one", SizeHint::Width(96)), ("song-cover://two", SizeHint::Width(32))] {
            let key = TextureKey::new(uri, hint);
            let handle = ctx.load_texture(uri, ColorImage::filled([1, 1], Color32::WHITE), TextureOptions::LINEAR);
            state.total_bytes += 4;
            state.cache.insert(key, Texture { handle, options: TextureOptions::LINEAR, size: Vec2::splat(1.0), bytes: 4, last_used: 0, drawn: Instant::now() });
        }
        drop(state);

        TextureLoader::forget(&loader, "song-cover://one");

        let state = loader.state.lock().unwrap();
        assert_eq!(state.cache.len(), 1);
        assert!(state.cache.keys().all(|key| key.uri == "song-cover://two"));
        assert_eq!(state.total_bytes, 4);
    }
}
