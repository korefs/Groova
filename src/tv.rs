//! Now playing for a DLNA video renderer. The UI supplies only the chosen song's
//! public display data. Frames are drawn offscreen, never captured from the desktop.

mod picture;
mod transport;

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, QpRange, RateControlMode};
use openh264::formats::{RgbSliceU8, YUVBuffer};
use openh264::{OpenH264API, Timestamp};

use crate::lyrics::{Lyrics, Sync};
use crate::model::Track;

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const FPS: u64 = 30;
const RATE: u64 = 44_100;
const SAMPLES_PER_FRAME: u64 = RATE / FPS;

#[derive(Default)]
struct Song {
    id: String,
    title: String,
    artist: String,
    duration: u32,
    cover: Option<Arc<egui::ColorImage>>,
    lines: Vec<(i32, String)>,
    offset: i32,
    bg_speed: f32,
}

#[derive(Default)]
pub struct Screen {
    song: Mutex<Option<Arc<Song>>>,
    // The decoder clock for these samples, not the UI clock (which is behind
    // by the renderer's buffer). A seek installs a new clock, even within a song.
    clock: Mutex<Arc<AtomicU64>>,
    #[cfg(test)]
    demo: bool,
}

impl Screen {
    pub fn follow(&self, ms: &Arc<AtomicU64>) {
        *self.clock.lock().unwrap() = ms.clone();
    }

    pub fn metadata(&self) -> Option<(String, String)> {
        self.song.lock().unwrap().as_ref().map(|s| (s.title.clone(), s.artist.clone()))
    }

    pub fn clear(&self) {
        *self.song.lock().unwrap() = None;
    }

    pub fn publish(&self, ctx: &egui::Context, track: &Track, lyrics: Option<&Lyrics>, offset: f64, bg_speed: f32) {
        let old = self.song.lock().unwrap().clone();
        let same = old.as_ref().filter(|s| s.id == track.id);
        let mut cover = same.and_then(|s| s.cover.clone());
        if cover.is_none() {
            let load = |uri: &str| ctx.try_load_image(uri, egui::load::SizeHint::Width(544));
            let result = match crate::backend::art_url(track).as_deref().map(load) {
                Some(Ok(poll)) => Some(poll),
                _ if crate::downloads::is_listed(track) => load(&format!("{}{}", crate::images::FILE_COVER, track.id)).ok(),
                _ => None,
            };
            if let Some(egui::load::ImagePoll::Ready { image }) = result {
                cover = Some(image);
            }
        }
        let offset = (offset * 1000.0) as i32;
        let lines = || lyrics.filter(|l| l.sync != Sync::None).into_iter().flat_map(|l| &l.lines)
            .filter(|l| l.instrumental || !l.text.trim().is_empty())
            .map(|l| (l.start, if l.instrumental { "•••" } else { l.text.trim() }));
        let artist = track.artist_line();
        let duration = track.duration.unwrap_or_default();
        if same.is_some_and(|s| s.title == track.title && s.artist == artist && s.duration == duration && s.offset == offset
            && s.bg_speed == bg_speed && s.cover.is_some() == cover.is_some() && lines().eq(s.lines.iter().map(|(ms, text)| (*ms, text.as_str())))) {
            return;
        }
        let song = Song {
            id: track.id.clone(), title: track.title.clone(), artist, duration, cover, offset, bg_speed,
            lines: lines().map(|(ms, text)| (ms, text.to_owned())).collect(),
        };
        *self.song.lock().unwrap() = Some(Arc::new(song));
    }
}

// Keep a 30 Hz timeline even when skipping pictures. Only measure time spent
// drawing and encoding, never network waits or the playback buffer's initial burst.
#[derive(Default)]
struct Cadence {
    freeze_bg: bool,
    reduced: bool,
    work: Duration,
    easy_seconds: u8,
}

impl Cadence {
    fn due(&self, tick: u64) -> bool {
        !self.reduced || tick.is_multiple_of(FPS / 10)
    }

    fn finish_second(&mut self, moving: bool) {
        let work = std::mem::take(&mut self.work);
        // Shed background motion before sacrificing lyric frames, unless
        // encoding alone already takes a whole second of playback.
        if work >= Duration::from_millis(700) {
            if !moving || self.freeze_bg || work >= Duration::from_secs(1) {
                self.reduced = true;
            }
            self.freeze_bg = true;
            self.easy_seconds = 0;
        } else if self.reduced || self.freeze_bg {
            let limit = if self.reduced { 160 } else { 400 };
            if work < Duration::from_millis(limit) {
                self.easy_seconds += 1;
                if self.easy_seconds == 5 {
                    self.freeze_bg = self.reduced && moving;
                    self.reduced = false;
                    self.easy_seconds = 0;
                }
            } else {
                self.easy_seconds = 0;
            }
        }
    }
}

pub struct Broadcast {
    screen: Arc<Screen>,
    picture: picture::Picture,
    video: Encoder,
    yuv: YUVBuffer,
    audio: rusty_mp3::Mp3Encoder,
    tag: bool,
    samples: u64,
    tick: u64,
    cadence: Cadence,
    input: u64,
    ts: transport::Transport,
}

impl Broadcast {
    pub fn new(screen: Arc<Screen>) -> anyhow::Result<Self> {
        let config = EncoderConfig::new().max_frame_rate(FrameRate::from_hz(FPS as f32))
            .intra_frame_period(IntraFramePeriod::from_num_frames(2 * FPS as u32))
            // Faint moving strokes can be mistaken for static background. Keep
            // their edges sharp and let Cadence, not the codec, skip frames.
            .background_detection(false).adaptive_quantization(false)
            .rate_control_mode(RateControlMode::Quality).bitrate(BitRate::from_bps(4_000_000))
            .qp(QpRange::new(12, 16)).skip_frames(false);
        // At 320 kbps this encoder emits individual frames immediately. Its
        // lower CBR modes assemble a bit reservoir only at end-of-file.
        let audio = rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig { bitrate_kbps: 320, vbr_quality: None });
        Ok(Self {
            screen, picture: picture::Picture::new(), video: Encoder::with_api_config(OpenH264API::from_source(), config)?,
            yuv: YUVBuffer::new(WIDTH, HEIGHT), audio, tag: true, samples: 0, tick: 0, cadence: Cadence::default(), input: 0,
            ts: transport::Transport::default(),
        })
    }

    // Stop the mixer on the first sample of each picture, even during the
    // initial burst. The MP3 packet boundaries don't align with video frames.
    pub fn until_frame(&self) -> u64 {
        self.tick * SAMPLES_PER_FRAME + 1 - self.input
    }

    fn encode_picture(&mut self) -> anyhow::Result<()> {
        let ms = self.screen.clock.lock().unwrap().load(Ordering::Relaxed);
        #[cfg(test)]
        let ms = if self.screen.demo { self.tick * 1000 / FPS } else { ms };
        let song = self.screen.song.lock().unwrap().clone();
        if let Some(rgb) = self.picture.update(song, ms, self.cadence.freeze_bg) {
            self.yuv.read_rgb8(RgbSliceU8::new(rgb, (WIDTH, HEIGHT)));
        }
        let stream = self.video.encode_at(&self.yuv, Timestamp::from_millis(self.tick * 1000 / FPS))?;
        let mut picture = vec![0, 0, 0, 1, 9, 0xf0]; // Access unit delimiter.
        stream.write_vec(&mut picture);
        let key = stream.frame_type() == FrameType::IDR;
        // Keep program tables at 10 Hz, independent of the animation rate.
        if self.tick.is_multiple_of(FPS / 10) || key {
            self.ts.tables();
        }
        self.ts.frame(&picture, self.tick * 90_000 / FPS, true, key);
        Ok(())
    }

    pub fn push(&mut self, out: &mut impl Write, pcm: &[u8]) -> anyhow::Result<()> {
        let count = pcm.len() as u64 / 4;
        debug_assert!(count <= self.until_frame());
        self.input += count;
        self.ts.bytes.clear();
        if self.input > self.tick * SAMPLES_PER_FRAME {
            if self.cadence.due(self.tick) {
                let start = Instant::now();
                self.encode_picture()?;
                // A single slow cover load shouldn't penalize the rest of the song.
                self.cadence.work += start.elapsed().min(Duration::from_millis(100));
            }
            self.tick += 1;
            if self.tick.is_multiple_of(FPS) {
                self.cadence.finish_second(self.picture.moving());
            }
        }
        self.audio.push_pcm_s16le(pcm, 2, RATE as u32).map_err(|e| anyhow::anyhow!("TV audio: {e}"))?;
        while let Ok(packet) = self.audio.next_packet() {
            // File-style Info frame, not part of the song's timeline.
            if std::mem::take(&mut self.tag) {
                continue;
            }
            self.ts.frame(&packet, self.samples * 90_000 / RATE, false, false);
            self.samples += 1152;
        }
        out.write_all(&self.ts.bytes)?;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn demo() -> Arc<Screen> {
        let image = image::load_from_memory(include_bytes!("../assets/themes/covers/groova.jpg")).unwrap().into_rgb8();
        let cover = egui::ColorImage::from_rgb([image.width() as usize, image.height() as usize], &image);
        let song = Song {
            title: "Teste de tela".into(), artist: "Groova".into(), duration: 12, cover: Some(Arc::new(cover)), bg_speed: 1.0,
            lines: ["Groova na sua TV", "A letra aparece aqui", "A linha atual fica em destaque", "A capa fica à direita", "Teste sem áudio", "Fim do teste"]
                .into_iter().enumerate().map(|(i, s)| (i as i32 * 2000, s.into())).collect(),
            ..Default::default()
        };
        Arc::new(Screen { song: Mutex::new(Some(Arc::new(song))), demo: true, ..Default::default() })
    }

    #[test]
    fn cadence_prefers_smooth_lyrics_over_background_motion() {
        let mut cadence = Cadence { work: Duration::from_millis(750), ..Default::default() };
        cadence.finish_second(true);
        assert!(cadence.freeze_bg && !cadence.reduced);
        cadence.work = Duration::from_millis(750);
        cadence.finish_second(true);
        assert!(cadence.freeze_bg && cadence.reduced);
        for _ in 0..5 { cadence.finish_second(true); }
        assert!(cadence.freeze_bg && !cadence.reduced);
        for _ in 0..5 { cadence.finish_second(true); }
        assert!(!cadence.freeze_bg && !cadence.reduced);
    }

    #[test]
    fn cadence_recovers_only_after_sustained_headroom() {
        let mut cadence = Cadence::default();
        let mut second = |cost_ms| {
            let frames = (0..FPS).filter(|&tick| cadence.due(tick)).count();
            cadence.work += Duration::from_millis(cost_ms);
            cadence.finish_second(false);
            frames
        };
        assert_eq!(second(300), 30);
        assert_eq!(second(750), 30);
        assert_eq!(second(250), 10);
        for _ in 0..4 { assert_eq!(second(100), 10); }
        assert_eq!(second(200), 10);
        for _ in 0..5 { assert_eq!(second(100), 10); }
        assert_eq!(second(400), 30);
    }

    #[test]
    fn reduced_rate_skips_only_video_and_keeps_presentation_times() {
        let mut broadcast = Broadcast::new(demo()).unwrap();
        let mut data = vec![];
        let silence = [0; SAMPLES_PER_FRAME as usize * 4];
        for tick in 0..15 {
            broadcast.cadence.reduced = (3..12).contains(&tick);
            let n = broadcast.until_frame() as usize * 4;
            broadcast.push(&mut data, &silence[..n]).unwrap();
        }
        let starts = data.as_chunks::<188>().0.iter().filter(|p| p[1] == 0x41);
        let video: Vec<_> = starts.clone().filter(|p| p[2] == 0).map(|p| {
            let offset = if p[3] & 32 != 0 { 5 + p[4] as usize } else { 4 };
            let pts = &p[offset + 9..];
            (u32::from(pts[2] & 0xfe) << 14) | (u32::from(pts[3]) << 7) | u32::from(pts[4] >> 1)
        }).collect();
        assert_eq!(video, [0, 1, 2, 3, 6, 9, 12, 13, 14].map(|i| 45_000 + i * 3000));
        assert_eq!(starts.filter(|p| p[2] == 1).count() as u64, broadcast.input / 1152);
    }

    #[test]
    fn live_program_interleaves_video_and_audio_without_finishing() {
        let mut screen = demo();
        Arc::get_mut(&mut screen).unwrap().demo = false;
        let clock = Arc::new(AtomicU64::default());
        screen.follow(&clock);
        let mut broadcast = Broadcast::new(screen).unwrap();
        let mut data = vec![];
        let save = std::env::var_os("GROOVA_TEST_TS");
        let samples = if save.is_some() { 12 * RATE } else { RATE / 2 };
        let mut sent = 0;
        let silence = [0; SAMPLES_PER_FRAME as usize * 4];
        while sent < samples {
            // Vary the size as the sender catches up to real time after its burst.
            let count = broadcast.until_frame().min(samples - sent).min(if sent < RATE / 4 { SAMPLES_PER_FRAME } else { 247 });
            assert!(count > 0);
            sent += count;
            clock.store((sent - 1) * 1000 / RATE, Ordering::Relaxed);
            broadcast.push(&mut data, &silence[..count as usize * 4]).unwrap();
            assert_eq!(broadcast.tick, (sent * FPS).div_ceil(RATE));
        }
        assert!(broadcast.samples.abs_diff(samples) < 1152);
        assert_eq!(data.len() % 188, 0);
        let packets = data.as_chunks::<188>().0.iter();
        assert!(packets.clone().all(|p| p[0] == 0x47));
        for pid in [0, 0x1000, 0x100, 0x101] {
            assert!(packets.clone().any(|p| u16::from_be_bytes([p[1] & 31, p[2]]) == pid));
        }
        if let Some(path) = save { std::fs::write(path, data).unwrap(); }
    }
}
