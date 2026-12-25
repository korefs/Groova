//! Cast and DLNA fetch a live stream. Their control channels differ, but the
//! buffer, clock, and what happens on a skip or seek must agree with `audio`.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, unbounded};

const RATE: u32 = 44_100;
// A Nest Audio pair starved half a second in with only three seconds buffered.
const BURST: Duration = Duration::from_secs(8);
pub const LATENCY: Duration = Duration::from_millis(8_400);
pub const CHUNK: u64 = RATE as u64 / 10;
const HOLD: Duration = Duration::from_secs(5);
// Prefer a fixed port so the firewall can let it through once.
const STREAM_PORT: u16 = 8770;
const TIMEOUT: Duration = Duration::from_secs(5);

pub trait Output: Send + 'static {
    fn take_client(&mut self) -> Option<TcpStream>;
    fn reload(&mut self, n: u64, stop: &AtomicBool) -> anyhow::Result<TcpStream>;
    fn poll(&mut self, waiting: bool, volume: Option<f32>, stop: &AtomicBool) -> anyhow::Result<()>;
    // A renderer can request a mixer clock reading at a precise frame boundary.
    fn chunk_samples(&self) -> u64 { CHUNK }
    fn send(&mut self, client: &mut TcpStream, pcm: &[u8]) -> anyhow::Result<()> {
        Ok(client.write_all(pcm)?)
    }
    fn close(self);
}

pub fn play(output: impl Output, source: impl rodio::Source + Send + 'static, has_track: bool, lost: impl Fn() + Send + 'static) -> anyhow::Result<Stream> {
    let (ctl, ctls) = unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::Builder::new().name("speaker-stream".into()).spawn(move || {
        let mut output = output;
        let result = run(&mut output, pcm(source), has_track, &flag, &ctls);
        // Give back the mixer before waiting for a slow receiver's goodbye.
        if let Err(e) = result && !flag.load(Ordering::Relaxed) {
            log::warn!("speaker: stream ended: {e:#}");
            lost();
        }
        output.close();
    })?;
    Ok(Stream { ctl, stop })
}

fn run(output: &mut impl Output, mut pcm: impl Iterator<Item = [u8; 4]>, has_track: bool, stop: &AtomicBool, ctls: &Receiver<Ctl>) -> anyhow::Result<()> {
    let mut n = 0;
    let mut client = output.take_client();
    let mut playback = if has_track { Playback::Streaming } else { Playback::WaitingForTrack };
    let mut started = Instant::now();
    let mut sent: u64 = 0;
    let mut waiting_for_sound = true;
    let mut chunk = Vec::with_capacity(4 * CHUNK as usize);
    while !stop.load(Ordering::Relaxed) {
        let volume = playback.update(ctls.try_iter());
        if playback != Playback::Streaming {
            drop(client.take());
        }
        output.poll(playback == Playback::WaitingForTrack, volume, stop)?;
        if playback == Playback::Reload {
            n += 1;
            client = Some(output.reload(n, stop)?);
            started = Instant::now();
            sent = 0;
            waiting_for_sound = true;
            playback = Playback::Streaming;
        }
        // Drop silence at real-time pace before the burst so a seek that is
        // still finishing doesn't fill the speaker's buffer with silence.
        if let Some(c) = &mut client && waiting_for_sound && started.elapsed() < HOLD {
            let due = (started.elapsed().as_secs_f64() * RATE as f64) as u64;
            while sent < due && ctls.is_empty() && !stop.load(Ordering::Relaxed) {
                let frame = pcm.next().unwrap_or([0; 4]);
                sent += 1;
                if frame != [0; 4] {
                    waiting_for_sound = false;
                    started = Instant::now();
                    sent = 1;
                    output.send(c, &frame)?;
                    break;
                }
            }
        } else if let Some(c) = &mut client {
            let due = ((started.elapsed() + BURST).as_secs_f64() * RATE as f64) as u64;
            while sent < due && ctls.is_empty() && !stop.load(Ordering::Relaxed) {
                chunk.clear();
                for _ in 0..(due - sent).min(output.chunk_samples()) {
                    chunk.extend(pcm.next().unwrap_or([0; 4]));
                    sent += 1;
                }
                output.send(c, &chunk)?;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// `source` made 44.1 kHz stereo 16-bit, a frame at a time.
fn pcm<S: rodio::Source>(source: S) -> impl Iterator<Item = [u8; 4]> {
    let mut source = rodio::source::UniformSourceIterator::new(source, std::num::NonZero::new(2).unwrap(), std::num::NonZero::new(RATE).unwrap());
    std::iter::repeat_with(move || {
        let mut frame = [0u8; 4];
        for side in 0..2 {
            let s = (source.next().unwrap_or(0.0).clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            frame[side * 2..side * 2 + 2].copy_from_slice(&s.to_le_bytes());
        }
        frame
    })
}

/// Only the chosen peer, under a random path for the lifetime of the session.
pub struct Server {
    listener: TcpListener,
    speaker: IpAddr,
    base: String,
    pub video: bool,
}

impl Server {
    pub fn start(local: IpAddr, speaker: IpAddr) -> anyhow::Result<Self> {
        let listener = TcpListener::bind((local, STREAM_PORT)).or_else(|_| TcpListener::bind((local, 0))).context("serving the stream")?;
        listener.set_nonblocking(true)?;
        let mut token = [0u8; 12];
        getrandom::fill(&mut token).map_err(|e| anyhow!("{e}"))?;
        let token: String = token.iter().map(|b| format!("{b:02x}")).collect();
        let base = format!("http://{}/{token}/", listener.local_addr()?);
        Ok(Self { listener, speaker, base, video: false })
    }

    pub fn url(&self, n: u64) -> String {
        let ext = if self.video { "ts" } else { "wav" };
        format!("{}{n}.{ext}", self.base)
    }

    pub fn accept(&self, n: u64, wait: Duration, mut canceled: impl FnMut() -> bool, features: Option<&str>) -> anyhow::Result<TcpStream> {
        let path = url::Url::parse(&self.url(n))?;
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if canceled() {
                bail!("stopped");
            }
            match self.listener.accept() {
                Ok((_, from)) if from.ip() != self.speaker => continue,
                Ok((mut s, _)) => {
                    s.set_nonblocking(false)?;
                    s.set_write_timeout(Some(TIMEOUT))?;
                    let mut head = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 * 1024 {
                        if canceled() || Instant::now() >= until {
                            bail!("stream request canceled or timed out");
                        }
                        s.set_read_timeout(Some(TIMEOUT.min(until.saturating_duration_since(Instant::now()))))?;
                        match s.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(k) => head.extend_from_slice(&buf[..k]),
                        }
                    }
                    let line = String::from_utf8_lossy(&head);
                    let mut words = line.lines().next().unwrap_or_default().split_whitespace();
                    let method = words.next();
                    if !line.contains("\r\n\r\n") || !matches!(method, Some("GET" | "HEAD")) || words.next() != Some(path.path()) {
                        let _ = s.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n");
                        continue;
                    }
                    let mime = if self.video { "video/mpeg" } else { "audio/wav" };
                    let mut response = format!("HTTP/1.0 200 OK\r\nContent-Type: {mime}\r\n").into_bytes();
                    if let Some(f) = features {
                        write!(response, "transferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: {f}\r\nConnection: close\r\n")?;
                    }
                    response.extend(b"\r\n");
                    // webOS checks the type during SetAVTransportURI, before Play.
                    if method == Some("HEAD") {
                        let _ = s.write_all(&response);
                        continue;
                    }
                    if !self.video {
                        response.extend(wav_header());
                    }
                    s.write_all(&response)?;
                    let _ = s.set_nodelay(true);
                    return Ok(s);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(e).context("serving the stream"),
            }
        }
        bail!("the speaker didn't fetch the stream")
    }
}

/// A WAV header for 44.1 kHz stereo 16-bit of no set length.
fn wav_header() -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend(b"RIFF");
    h.extend(u32::MAX.to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend(RATE.to_le_bytes());
    h.extend((RATE * 4).to_le_bytes());
    h.extend(4u16.to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend(u32::MAX.to_le_bytes());
    h
}

enum Ctl {
    Flush,
    WaitForTrack,
    TrackReady,
    Volume(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Playback {
    Streaming,
    WaitingForTrack,
    Reload,
}

impl Playback {
    fn update(&mut self, controls: impl IntoIterator<Item = Ctl>) -> Option<f32> {
        let mut volume = None;
        for control in controls {
            match control {
                Ctl::WaitForTrack => *self = Self::WaitingForTrack,
                Ctl::TrackReady if *self == Self::WaitingForTrack => *self = Self::Reload,
                Ctl::Flush if *self == Self::Streaming => *self = Self::Reload,
                Ctl::Volume(v) => volume = Some(v),
                _ => {}
            }
        }
        volume
    }
}

pub struct Stream {
    ctl: Sender<Ctl>,
    stop: Arc<AtomicBool>,
}

impl Stream {
    pub fn flush(&self) {
        let _ = self.ctl.send(Ctl::Flush);
    }

    pub fn wait_for_track(&self) {
        let _ = self.ctl.send(Ctl::WaitForTrack);
    }

    pub fn track_ready(&self) {
        let _ = self.ctl.send(Ctl::TrackReady);
    }

    pub fn set_volume(&self, v: f32) {
        let _ = self.ctl.send(Ctl::Volume(v));
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hard_cut_reloads_only_when_the_latest_track_is_ready() {
        let mut playback = Playback::Streaming;
        playback.update([Ctl::TrackReady]);
        assert_eq!(playback, Playback::Streaming);
        playback.update([Ctl::WaitForTrack, Ctl::TrackReady, Ctl::WaitForTrack]);
        assert_eq!(playback, Playback::WaitingForTrack);
        assert_eq!(playback.update([Ctl::Flush, Ctl::Volume(0.5)]), Some(0.5));
        assert_eq!(playback, Playback::WaitingForTrack);
        playback.update([Ctl::TrackReady, Ctl::TrackReady]);
        assert_eq!(playback, Playback::Reload);
    }

    #[test]
    fn the_stream_goes_only_to_the_speaker() {
        let local = IpAddr::from([127, 0, 0, 1]);
        let fetch = |server: &Server| {
            let path = url::Url::parse(&server.url(0)).unwrap();
            let mut s = TcpStream::connect(server.listener.local_addr().unwrap()).unwrap();
            write!(s, "GET {} HTTP/1.1\r\n\r\n", path.path()).unwrap();
            server.accept(0, Duration::from_millis(500), || false, None)
        };
        let elsewhere = Server::start(local, IpAddr::from([192, 0, 2, 1])).unwrap();
        assert!(fetch(&elsewhere).is_err());
        assert!(fetch(&Server::start(local, local).unwrap()).is_ok());
        let stopped = Server::start(local, local).unwrap();
        assert!(stopped.accept(0, Duration::from_secs(5), || true, None).is_err());
    }

    #[test]
    fn a_tv_can_probe_the_type_before_fetching_audio() {
        let local = IpAddr::from([127, 0, 0, 1]);
        let server = Server::start(local, local).unwrap();
        let request = |method: &str, n| {
            let url = url::Url::parse(&server.url(n)).unwrap();
            let mut s = TcpStream::connect(server.listener.local_addr().unwrap()).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            write!(s, "{method} {} HTTP/1.1\r\nRange: bytes=0-\r\n\r\n", url.path()).unwrap();
            s
        };
        let mut stale = request("GET", 0);
        let mut probe = request("HEAD", 1);
        let mut fetch = request("GET", 1);
        let client = server.accept(1, Duration::from_secs(2), || false, Some("DLNA.ORG_OP=00")).unwrap();
        drop(client);
        let mut wrong = String::new();
        stale.read_to_string(&mut wrong).unwrap();
        assert!(wrong.contains("404"));
        let mut headers = String::new();
        probe.read_to_string(&mut headers).unwrap();
        assert!(headers.contains("contentFeatures.dlna.org: DLNA.ORG_OP=00"));
        assert!(headers.ends_with("\r\n\r\n"));
        let mut body = Vec::new();
        fetch.read_to_end(&mut body).unwrap();
        assert_eq!(body, [headers.into_bytes(), wav_header()].concat());
    }

    #[test]
    fn the_wav_header_is_44_bytes() {
        let h = wav_header();
        assert_eq!(h.len(), 44);
        assert_eq!(&h[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), RATE);
    }
}
