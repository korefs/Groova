//! Settings › Storage › Keep played songs on disk: songs streamed in full, kept as YouTube
//! sent them, so playing one again doesn't download it again. Off unless turned on.
//!
//! One file per song in `audio_cache/` in the data folder, `<video id>.cache`: a short
//! tag, the length of a JSON header, the header (what the audio is), then the audio.
//!
//! - Read after Downloads and before the network (`Backend::find_stream`). A song read is
//!   marked as used, which is what the trim goes by.
//! - Written only for a stream that came whole: one file (not HLS segments or a podcast's
//!   feed), every byte there, no error, not stopped, not the windowed kind kept only in
//!   part (over 40 MB), and with an audio file's first bytes.
//! - Kept to the size picked, the least recently played going first: at startup, when
//!   it's turned on or the size changes, and every `TRIM_EVERY` songs written.
//! - Turned off, nothing is written or read, and the songs kept stay until Clear cache
//!   (it's one of the cache's folders) or until it's turned on at a smaller size.
//! - A Clear cache bumps `EPOCH`: a write for a stream that began before it is dropped,
//!   so a song finishing as the cache is cleared doesn't put it back.
//! - Downloads come first: a song that's downloaded is never written, and its copy here
//!   goes when it's downloaded. Its Song info says it came from here, never Downloaded.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::quality::{Codec, Origin, StreamInfo};
use crate::stream::Shared;

/// The folder in the data folder.
pub const DIR: &str = "audio_cache";
const EXT: &str = ".cache";
/// What a file starts with, and its version.
const TAG: &[u8; 8] = b"ytmac\x001\n";
/// The sizes it can be kept to, in GB.
pub const CAPS_GB: [u32; 4] = [1, 2, 5, 10];
pub const DEFAULT_GB: u32 = 2;
/// Trimmed again after this many songs written.
pub const TRIM_EVERY: usize = 10;
/// No header comes close.
const MAX_HEADER: usize = 64 * 1024;

/// A size picked, in bytes; one not offered is the default.
pub fn cap_bytes(gb: u32) -> u64 {
    let gb = if CAPS_GB.contains(&gb) { gb } else { DEFAULT_GB };
    u64::from(gb) << 30
}

/// What the audio in a file is.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct Header {
    pub video_id: String,
    /// "opus", "aac", "mp3", or "" when not known.
    pub codec: String,
    pub itag: Option<u32>,
    pub kbps: Option<u32>,
    pub sample_rate: Option<u32>,
    pub duration_ms: u64,
    pub loudness_db: Option<f32>,
    /// The Premium stream (the signed-in web player's), not the one everyone gets.
    pub premium: bool,
    /// When it was written (Unix seconds).
    pub saved_at: u64,
}

fn codec_name(c: Codec) -> &'static str {
    match c {
        Codec::Opus => "opus",
        Codec::Aac => "aac",
        Codec::Mp3 => "mp3",
        Codec::Unknown => "",
    }
}

/// The cache folder in `data_dir`.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

/// `video_id`'s file, for an id that's one: letters, digits, `-` and `_` only, so no name
/// reaches outside the folder.
fn path(data_dir: &Path, video_id: &str) -> Option<PathBuf> {
    let ok = !video_id.is_empty() && video_id.len() <= 64 && video_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| dir(data_dir).join(format!("{video_id}{EXT}")))
}

/// An audio file's first bytes: MP4 (`ftyp`), WebM (EBML) or Ogg.
pub fn audio_magic(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp") || data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) || data.starts_with(b"OggS")
}

pub fn encode(header: &Header, audio: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(header).unwrap_or_default();
    let mut out = Vec::with_capacity(TAG.len() + 4 + json.len() + audio.len());
    out.extend_from_slice(TAG);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(audio);
    out
}

/// The header, and where the audio starts. `None` for a file that isn't one of these.
pub fn decode(data: &[u8]) -> Option<(Header, usize)> {
    let rest = data.strip_prefix(TAG.as_slice())?;
    let len = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    if len > MAX_HEADER {
        return None;
    }
    let header = serde_json::from_slice(rest.get(4..4 + len)?).ok()?;
    let start = TAG.len() + 4 + len;
    audio_magic(&data[start..]).then_some((header, start))
}

fn read(data_dir: &Path, video_id: &str) -> Option<(PathBuf, Header, Arc<Shared>)> {
    use std::io::Read;
    let path = path(data_dir, video_id)?;
    let mut file = std::fs::File::open(&path).ok()?;
    let mut data = Vec::new();
    // Enough to check the magic after even the largest valid header.
    (&mut file).take((TAG.len() + 4 + MAX_HEADER + 8) as u64).read_to_end(&mut data).ok()?;
    let Some((h, start)) = decode(&data) else {
        log::warn!("{video_id}: the kept copy isn't readable; dropping it");
        let _ = std::fs::remove_file(&path);
        return None;
    };
    if h.video_id != video_id {
        return None;
    }
    let shared = Shared::from_file(file, start as u64, h.duration_ms, h.loudness_db).ok()?;
    Some((path, h, shared))
}

/// Only a standard copy can require a network check. A miss goes straight to stream
/// resolution, and a Premium copy is always playable, even offline.
pub async fn open(data_dir: &Path, video_id: &str, want_premium: impl Future<Output = bool>) -> anyhow::Result<Option<Arc<Shared>>> {
    let (dir, id) = (data_dir.to_owned(), video_id.to_owned());
    let Some((path, h, shared)) = tokio::task::spawn_blocking(move || read(&dir, &id)).await? else {
        return Ok(None);
    };
    if !h.premium && want_premium.await {
        log::info!("{video_id}: kept copy is the standard stream, and Premium's is due; not using it");
        return Ok(None);
    }
    tokio::task::spawn_blocking(move || crate::cache::touch(&path)).await?;
    log::info!("{video_id}: playing the copy kept on disk");
    let info = StreamInfo {
        codec: Codec::from_ext(&h.codec),
        itag: h.itag,
        kbps: h.kbps,
        sample_rate: h.sample_rate,
        origin: Origin::Cached { premium: h.premium },
    };
    shared.set_info(info);
    Ok(Some(shared))
}

/// Why a finished stream isn't kept, for the log and tests.
#[derive(Debug, PartialEq, Eq)]
pub enum Skip {
    Failed,
    Stopped,
    Segments,
    Feed,
    /// Over 40 MB: kept in memory only in part while it plays.
    Windowed,
    Incomplete,
    WrongLength,
    NotAudio,
    Downloaded,
    /// A Clear cache came after the stream began.
    Cleared,
    /// Another write of this song is under way.
    Busy,
}

/// A finished stream's audio, whole, if it's worth keeping.
fn whole(shared: &Shared) -> Result<Vec<bytes::Bytes>, Skip> {
    if shared.error().is_some() {
        return Err(Skip::Failed);
    }
    if shared.cancelled() {
        return Err(Skip::Stopped);
    }
    if shared.segments.is_some() {
        return Err(Skip::Segments);
    }
    if shared.feed {
        return Err(Skip::Feed);
    }
    if shared.total > crate::stream::WINDOWED_FROM {
        return Err(Skip::Windowed);
    }
    let blocks = shared.complete_blocks().ok_or(Skip::Incomplete)?;
    check(shared.total, &blocks)?;
    Ok(blocks)
}

/// Every byte there, and audio. The first file block alone contains the signature.
fn check(total: u64, blocks: &[bytes::Bytes]) -> Result<(), Skip> {
    let size = blocks.iter().map(|b| b.len() as u64).sum::<u64>();
    if size == 0 || size != total {
        return Err(Skip::WrongLength);
    }
    if !audio_magic(&blocks[0]) {
        return Err(Skip::NotAudio);
    }
    Ok(())
}

/// Clear caches so far, by data folder. Held while a file is written, so a clear waits
/// for a write under way (and then deletes its file) or the write sees it and doesn't happen.
/// `remove` holds it too: a download's removal and a write's last check go one at a time.
static EPOCHS: Mutex<Option<HashMap<PathBuf, u64>>> = Mutex::new(None);

fn epochs() -> std::sync::MutexGuard<'static, Option<HashMap<PathBuf, u64>>> {
    EPOCHS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The Clear cache count now: taken as a stream starts, and handed to `store`.
pub fn epoch(data_dir: &Path) -> u64 {
    epochs().as_ref().and_then(|m| m.get(data_dir).copied()).unwrap_or(0)
}

/// A Clear cache is starting: writes for streams begun before it are dropped.
pub fn bump_epoch(data_dir: &Path) {
    *epochs().get_or_insert_default().entry(data_dir.to_owned()).or_default() += 1;
}

/// Songs being written now.
static WRITING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Holds a song's place in `WRITING` while it's written.
struct Writing(String);

impl Writing {
    fn take(video_id: &str) -> Option<Self> {
        let mut w = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        w.get_or_insert_default().insert(video_id.to_owned()).then(|| Self(video_id.to_owned()))
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        if let Some(w) = WRITING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            w.remove(&self.0);
        }
    }
}

/// Keep `shared`, `video_id`'s finished stream, if it's worth it. `epoch`: as the stream
/// began. `downloaded`: whether the song is downloaded now, asked again under the same lock
/// as `remove`, so a download landing meanwhile never leaves a kept copy beside its file.
/// Blocking: run it off the async threads.
pub fn store(data_dir: &Path, video_id: &str, shared: &Shared, epoch: u64, downloaded: impl Fn() -> bool) -> Result<(), Skip> {
    if downloaded() {
        return Err(Skip::Downloaded);
    }
    let path = path(data_dir, video_id).ok_or(Skip::NotAudio)?;
    let audio = whole(shared)?;
    let _writing = Writing::take(video_id).ok_or(Skip::Busy)?;
    let info = shared.info();
    let premium = info.is_some_and(|i| matches!(i.origin, Origin::Premium | Origin::Cached { premium: true }));
    let header = Header {
        video_id: video_id.to_owned(),
        codec: codec_name(info.map_or(if shared.opus { Codec::Opus } else { Codec::Aac }, |i| i.codec)).to_owned(),
        itag: info.and_then(|i| i.itag),
        kbps: info.and_then(|i| i.kbps).or_else(|| crate::quality::kbps(shared.total, shared.duration_ms, None)),
        sample_rate: info.and_then(|i| i.sample_rate),
        duration_ms: shared.duration_ms,
        loudness_db: shared.loudness_db,
        premium,
        saved_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
    };
    let prefix = encode(&header, &[]);
    let now = epochs();
    if now.as_ref().and_then(|m| m.get(data_dir).copied()).unwrap_or(0) != epoch {
        return Err(Skip::Cleared);
    }
    if downloaded() {
        return Err(Skip::Downloaded);
    }
    if let Err(e) = crate::cache::write_with(&path, |file| {
        use std::io::Write;
        file.write_all(&prefix)?;
        for block in audio {
            if shared.cancelled() { return Err(std::io::ErrorKind::Interrupted.into()); }
            file.write_all(&block)?;
        }
        Ok(())
    }) {
        if shared.cancelled() { return Err(Skip::Stopped); }
        log::warn!("{video_id}: couldn't keep the stream on disk: {e}");
        return Err(Skip::NotAudio);
    }
    drop(now);
    log::info!("{video_id}: kept on disk ({} bytes)", shared.total);
    Ok(())
}

/// The kept copy of `video_id` goes (it's been downloaded).
pub fn remove(data_dir: &Path, video_id: &str) {
    // A write under way finishes first, or sees the download and doesn't happen.
    let _writes = epochs();
    if let Some(p) = path(data_dir, video_id)
        && std::fs::remove_file(&p).is_ok()
    {
        log::info!("{video_id}: downloaded; its kept copy is gone");
    }
}

/// Down to `cap` bytes, the least recently played first; leftovers of writes cut short go
/// too. Returns how many went for room, and the bytes left.
pub fn trim(data_dir: &Path, cap: u64) -> (usize, u64) {
    crate::cache::trim(&dir(data_dir), EXT, cap, |_, _| false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::Shared;

    /// A test's own data folder.
    fn data_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("groova-audio-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// An MP4's start, then `len` bytes in all.
    fn mp4(len: usize) -> Vec<u8> {
        let mut v = vec![0u8; len];
        v[4..8].copy_from_slice(b"ftyp");
        v
    }

    fn finished(data: Vec<u8>, origin: Origin) -> Arc<Shared> {
        let s = Shared::from_bytes(data, 180_000, Some(-3.5));
        s.set_info(StreamInfo::new(Codec::Aac, Some(140), Some(128), origin));
        s
    }

    #[test]
    fn a_file_reads_back_as_written() {
        let h = Header { video_id: "abc".into(), codec: "opus".into(), itag: Some(251), kbps: Some(130), sample_rate: Some(48_000), duration_ms: 1000, loudness_db: Some(-1.0), premium: true, saved_at: 5 };
        let audio = b"OggS and the rest".to_vec();
        let file = encode(&h, &audio);
        let (back, start) = decode(&file).unwrap();
        assert_eq!(back, h);
        assert_eq!(&file[start..], audio.as_slice());
        // Not one of these, or cut short: nothing.
        assert!(decode(b"OggS plain").is_none());
        assert!(decode(&file[..20]).is_none());
        // Not audio after the header.
        assert!(decode(&encode(&h, b"<html>")).is_none());
    }

    #[test]
    fn only_a_whole_single_file_stream_is_kept() {
        assert!(whole(&finished(mp4(1000), Origin::Stream)).is_ok());
        let webm = [vec![0x1a, 0x45, 0xdf, 0xa3], vec![0; 100]].concat();
        assert!(whole(&Shared::from_bytes(webm, 1000, None)).is_ok());

        // Failed (a 403 past its refreshes, say).
        let failed = finished(mp4(1000), Origin::Stream);
        failed.fail_for_test("HTTP 403", true, true);
        assert_eq!(whole(&failed), Err(Skip::Failed));
        // Stopped: skipped before it was all there.
        let stopped = finished(mp4(1000), Origin::Stream);
        stopped.cancel();
        assert_eq!(whole(&stopped), Err(Skip::Stopped));
        // Not all of it came.
        assert_eq!(whole(&Shared::new(300_000, 1000, None, true, false)), Err(Skip::Incomplete));
        // A prefetch's start only.
        assert_eq!(whole(&Shared::new(3_000_000, 1000, None, true, true)), Err(Skip::Incomplete));
        // HLS segments, and a podcast feed's file.
        assert_eq!(whole(&Shared::segmented(vec![0.0, 7.0], 14_000, None, false)), Err(Skip::Segments));
        assert_eq!(whole(&Shared::feed(1000, 1000, false)), Err(Skip::Feed));
        // Over 40 MB: windowed while it plays.
        let big = finished(mp4(crate::stream::WINDOWED_FROM as usize + 1), Origin::Stream);
        assert_eq!(whole(&big), Err(Skip::Windowed));
        // Not audio: an error page, say.
        assert_eq!(whole(&Shared::from_bytes(b"<html>nope</html>".to_vec(), 1000, None)), Err(Skip::NotAudio));
        // Fewer bytes than the stream said.
        let blocks = [mp4(1000).into()];
        assert_eq!(check(2000, &blocks), Err(Skip::WrongLength));
        assert_eq!(check(0, &[]), Err(Skip::WrongLength));
        assert_eq!(check(1000, &blocks), Ok(()));
    }

    #[tokio::test]
    async fn kept_and_played_back_with_what_it_is() {
        let d = data_dir("roundtrip");
        let s = finished(mp4(5000), Origin::Stream);
        assert_eq!(store(&d, "song1", &s, epoch(&d), || false), Ok(()));
        let back = open(&d, "song1", async { false }).await.unwrap().unwrap();
        assert_eq!(back.bytes().unwrap(), mp4(5000));
        assert_eq!(back.duration_ms, 180_000);
        assert_eq!(back.loudness_db, Some(-3.5));
        let info = back.info().unwrap();
        assert_eq!((info.codec, info.itag, info.kbps), (Codec::Aac, Some(140), Some(128)));
        // Never shown as a download.
        assert_eq!(info.origin, Origin::Cached { premium: false });
        assert!(open(&d, "other", async { false }).await.unwrap().is_none());
        // No name that reaches out of the folder.
        assert_eq!(store(&d, "../escape", &s, epoch(&d), || false), Err(Skip::NotAudio));
        assert!(open(&d, "../song1", async { false }).await.unwrap().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn multiple_blocks_roundtrip_without_copying_the_payload_or_playing_the_prefix() {
        use std::io::Read;
        let d = data_dir("blocks");
        let mut data = mp4(1_234_567);
        for (i, b) in data[8..].iter_mut().enumerate() { *b = (i % 251) as u8; }
        let s = finished(data.clone(), Origin::Stream);
        let blocks = whole(&s).unwrap();
        let same = whole(&s).unwrap();
        assert!(blocks.len() > 2);
        assert!(blocks.iter().zip(same).all(|(a, b)| a.as_ptr() == b.as_ptr()));
        store(&d, "blocks", &s, epoch(&d), || false).unwrap();
        let copy = open(&d, "blocks", async { false }).await.unwrap().unwrap();
        assert!(copy.complete_blocks().is_none());
        let mut bytes = Vec::new();
        crate::stream::StreamReader::new(copy).read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, data);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn misses_and_premium_copies_skip_the_account_check() {
        let d = data_dir("skip-check");
        let check = || async { panic!("unexpected Premium check") };
        assert!(open(&d, "missing", check()).await.unwrap().is_none());
        store(&d, "cached-hq", &finished(mp4(1000), Origin::Premium), epoch(&d), || false).unwrap();
        let prem = open(&d, "cached-hq", check()).await.unwrap().unwrap();
        assert_eq!(prem.info().unwrap().origin, Origin::Cached { premium: true });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn premium_skips_a_standard_copy() {
        let d = data_dir("premium");
        store(&d, "std", &finished(mp4(1000), Origin::Stream), epoch(&d), || false).unwrap();
        let path = dir(&d).join("std.cache");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        let modified = || std::fs::metadata(&path).unwrap().modified().unwrap();
        let before = modified();
        assert!(open(&d, "std", async { true }).await.unwrap().is_none(), "Premium's stream is due: the 128k copy isn't taken");
        assert_eq!(modified(), before, "a rejected copy stays on disk but was not played");
        assert!(open(&d, "std", async { false }).await.unwrap().is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn a_downloaded_song_isnt_kept_and_its_copy_goes() {
        let d = data_dir("downloads");
        let s = finished(mp4(1000), Origin::Stream);
        assert_eq!(store(&d, "dl", &s, epoch(&d), || true), Err(Skip::Downloaded));
        assert!(!dir(&d).join("dl.cache").exists());
        store(&d, "dl", &s, epoch(&d), || false).unwrap();
        remove(&d, "dl");
        assert!(open(&d, "dl", async { false }).await.unwrap().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A download that lands while the stream is written: either the write sees it and
    /// stops, or its removal waits for the write and then takes the file. Never both kept.
    #[test]
    fn a_download_landing_mid_write_leaves_no_copy() {
        let d = data_dir("dl-race");
        let s = finished(mp4(1000), Origin::Stream);
        // Downloaded between the first look and the last: not written.
        let looks = std::sync::atomic::AtomicUsize::new(0);
        let late = || looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) > 0;
        assert_eq!(store(&d, "late-dl", &s, epoch(&d), late), Err(Skip::Downloaded));
        assert!(!dir(&d).join("late-dl.cache").exists());
        // The download's removal starts while the write is at its last check (the second
        // look, under the lock): it waits for the file, then takes it.
        let (looks, remover) = (std::sync::atomic::AtomicUsize::new(0), Mutex::new(None));
        let downloaded = || {
            if looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                let d = d.clone();
                *remover.lock().unwrap() = Some(std::thread::spawn(move || remove(&d, "race")));
                // Room for an unsynchronized removal to run before the file is there.
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            false
        };
        assert_eq!(store(&d, "race", &s, epoch(&d), downloaded), Ok(()));
        remover.lock().unwrap().take().unwrap().join().unwrap();
        assert!(!dir(&d).join("race.cache").exists(), "the removal ran after the write");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn a_clear_cache_isnt_undone_by_a_write_under_way() {
        let d = data_dir("clear");
        let s = finished(mp4(1000), Origin::Stream);
        // The stream began, then the cache was cleared.
        let began = epoch(&d);
        let freed = crate::cache::clear(&d, false);
        assert_eq!(freed, 0);
        assert_eq!(store(&d, "late", &s, began, || false), Err(Skip::Cleared));
        assert!(!dir(&d).join("late.cache").exists());
        // A stream begun after it is kept.
        assert_eq!(store(&d, "late", &s, epoch(&d), || false), Ok(()));
        // And Clear cache takes it, counted in the cache's size.
        assert!(crate::cache::size(&d) > 1000);
        assert!(crate::cache::clear(&d, false) > 1000);
        assert!(open(&d, "late", async { false }).await.unwrap().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_write_of_a_song_at_a_time() {
        let d = data_dir("busy");
        let held = Writing::take("dup").unwrap();
        assert_eq!(store(&d, "dup", &finished(mp4(1000), Origin::Stream), epoch(&d), || false), Err(Skip::Busy));
        drop(held);
        assert_eq!(store(&d, "dup", &finished(mp4(1000), Origin::Stream), epoch(&d), || false), Ok(()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn trimmed_least_recently_played_first() {
        let d = data_dir("trim");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            store(&d, id, &finished(mp4(10_000), Origin::Stream), epoch(&d), || false).unwrap();
            let f = std::fs::File::options().write(true).open(dir(&d).join(format!("{id}.cache"))).unwrap();
            f.set_modified(old + std::time::Duration::from_secs(i as u64 * 60)).unwrap();
        }
        // "a" is played again: it's the newest now.
        assert!(open(&d, "a", async { false }).await.unwrap().is_some());
        // A write cut short long ago leaves its spare behind.
        let spare = dir(&d).join("x.1.2.tmp");
        std::fs::write(&spare, b"half").unwrap();
        std::fs::File::options().write(true).open(&spare).unwrap().set_modified(old).unwrap();
        let one = std::fs::metadata(dir(&d).join("a.cache")).unwrap().len();
        // The cap lowered to two songs' room: the oldest, "b", goes.
        let (evicted, left) = trim(&d, one * 2);
        assert_eq!((evicted, left), (1, one * 2));
        assert!(!dir(&d).join("b.cache").exists());
        assert!(dir(&d).join("a.cache").exists() && dir(&d).join("c.cache").exists());
        assert!(!dir(&d).join("x.1.2.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sizes_offered() {
        assert_eq!(cap_bytes(1), 1 << 30);
        assert_eq!(cap_bytes(10), 10 << 30);
        assert_eq!(cap_bytes(3), 2 << 30, "one not offered is the default");
    }
}
