//! Local opt-in timings, relative to entry into main. No account or media identifiers.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static FIRST_SAMPLE: AtomicU64 = AtomicU64::new(0);

pub fn init(start: Instant) {
    if std::env::var_os("YTM_PERF").is_some_and(|v| v == "1") {
        let _ = START.set(start);
        log::info!("perf: main_us=0");
        mark("logging");
    }
}

pub fn enabled() -> bool {
    START.get().is_some()
}

pub fn mark(stage: &str) {
    if let Some(start) = START.get() {
        log::info!("perf: {stage}_us={}", start.elapsed().as_micros());
    }
}

/// The first decoded sample pulled by the output mixer. Never log, allocate,
/// or take a mutex in the audio callback; the next UI pass reports the timestamp.
pub fn first_sample() {
    if let Some(start) = START.get() {
        let _ = FIRST_SAMPLE.compare_exchange(0, start.elapsed().as_micros() as u64, Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// Synthetic H.264 from the benchmark's loopback-only range server. Exercise the
/// same demuxer, decoder, audio clock and presentation path as a network video.
pub fn video(height: u32) -> Option<crate::innertube::VideoStream> {
    if !enabled() || std::env::var_os("YTM_DATA_DIR").is_none() { return None; }
    let spec = std::env::var("YTM_PERF_VIDEO").ok()?;
    let mut fields = spec.split(':');
    let port = fields.next()?.parse::<u16>().ok()?;
    let start = fields.next()?.parse::<u32>().ok()? as u64;
    let end = fields.next()?.parse::<u32>().ok()? as u64;
    if !(1..end).contains(&start) || end > 1024 * 1024 { return None; }
    Some(crate::innertube::VideoStream {
        url: format!("http://127.0.0.1:{port}/?fixture=1"), width: height * 16 / 9, height,
        init_end: start - 1, index: (start, end),
    })
}

/// Report even if the window was hidden before the first sample arrived.
pub fn report_sample() {
    static AUDIO: OnceLock<()> = OnceLock::new();
    let audio = FIRST_SAMPLE.load(Ordering::Relaxed);
    if audio != 0 { AUDIO.get_or_init(|| log::info!("perf: first_sample_us={audio}")); }
}

pub fn frame(start: Instant, frame: u64, home: bool) {
    static FIRST: OnceLock<u64> = OnceLock::new();
    static PRESENTED: OnceLock<()> = OnceLock::new();
    static HOME: OnceLock<()> = OnceLock::new();
    let elapsed = start.elapsed().as_micros();
    let first = FIRST.get_or_init(|| { mark("first_ui"); frame });
    // The following frame is an upper bound on the first completed render, not
    // a hardware scan-out timestamp. Multiple layout passes can share a frame.
    if frame > *first {
        PRESENTED.get_or_init(|| mark("first_render_bound"));
    }
    if home { HOME.get_or_init(|| mark("home_ready")); }
    log::info!("perf: frame={frame} ui_us={elapsed}");
}
