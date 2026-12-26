//! A private audition is not a playback generation. Only a local device gets this
//! extra input, downstream of the room mixer, meters, effects and clock.
use super::{AudioStatus, Shared, slider_gain};
use crossbeam_channel::{Receiver, Sender, bounded};
use rodio::{Source, buffer::SamplesBuffer, source::UniformSourceIterator};
use std::time::Instant;
use std::sync::{Arc, OnceLock, atomic::{AtomicU8, AtomicU64, Ordering}};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum PreviewState {
    Loading = 0,
    Playing = 1,
    Finished = 2,
    Failed = 3,
}

/// The UI owns the guard. Dropping it cancels pending work and private audio.
/// Regular playback has its own epoch and an explicit EndPreview to resume the song.
pub struct PreviewHandle(Ticket);

#[derive(Clone)]
pub(crate) struct Ticket {
    epoch: Arc<AtomicU64>,
    id: u64,
    state: Arc<AtomicU8>,
    started: Arc<OnceLock<Instant>>,
}

impl PreviewHandle {
    pub(crate) fn new(epoch: Arc<AtomicU64>) -> (Self, Ticket) {
        let id = epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let ticket = Ticket { epoch, id, state: Arc::new(AtomicU8::new(PreviewState::Loading as u8)), started: Arc::default() };
        (Self(ticket.clone()), ticket)
    }

    pub fn elapsed(&self) -> std::time::Duration {
        self.0.started.get().map(Instant::elapsed).unwrap_or_default()
    }

    pub fn state(&self) -> PreviewState {
        if !self.0.current() { return PreviewState::Finished; }
        match self.0.state.load(Ordering::Acquire) {
            0 => PreviewState::Loading,
            1 => PreviewState::Playing,
            2 => PreviewState::Finished,
            _ => PreviewState::Failed,
        }
    }
}

impl Drop for PreviewHandle {
    fn drop(&mut self) {
        let t = &self.0;
        let _ = t.epoch.compare_exchange(t.id, t.id + 1, Ordering::AcqRel, Ordering::Relaxed);
    }
}

impl Ticket {
    pub(crate) fn current(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.id
    }

    pub(super) fn active(&self) -> bool {
        self.current() && self.state.load(Ordering::Acquire) < PreviewState::Finished as u8
    }

    pub(super) fn start(&self) {
        self.started.get_or_init(Instant::now);
        let _ = self.state.compare_exchange(PreviewState::Loading as u8, PreviewState::Playing as u8, Ordering::Release, Ordering::Relaxed);
    }

    pub(super) fn finish(&self) {
        self.state.store(PreviewState::Finished as u8, Ordering::Release);
    }

    pub(crate) fn fail(&self) {
        self.state.store(PreviewState::Failed as u8, Ordering::Release);
    }
}

pub struct Clip {
    pub(super) ticket: Ticket,
    samples: SamplesBuffer,
    norm: f32,
}

impl Clip {
    /// Never read a network decoder on the audio thread. Buffer at most one
    /// excerpt; an empty/failed decoder must not even briefly silence the room.
    pub(crate) fn decode(ticket: Ticket, status: &AudioStatus, shared: Arc<Shared>, at: std::time::Duration) -> anyhow::Result<Self> {
        let mut decoder = crate::stream::decoder(shared.clone(), true)?;
        if !at.is_zero() {
            decoder.try_seek(at).map_err(|e| anyhow::anyhow!("seek: {e}"))?;
        }
        let channels = decoder.channels();
        let rate = decoder.sample_rate();
        let per_sec = rate.get() as usize * channels.get() as usize;
        anyhow::ensure!(per_sec <= 384_000, "unsupported preview format");
        let len = per_sec * crate::hook::PREVIEW_SECS as usize;
        let mut data: Vec<_> = decoder.take(len).take_while(|_| ticket.current()).collect();
        data.truncate(data.len() / channels.get() as usize * channels.get() as usize);
        anyhow::ensure!(ticket.current() && !data.is_empty() && shared.error().is_none(), "preview unavailable");
        let fade = (per_sec / 100).min(data.len() / 2);
        for i in 0..fade {
            let end = data.len() - 1 - i;
            let gain = i as f32 / fade as f32;
            data[i] *= gain;
            data[end] *= gain;
        }
        Ok(Self { ticket, samples: SamplesBuffer::new(channels, rate, data), norm: super::norm_gain(status, Some(&shared)) })
    }
}

/// One mailbox per local device. Nothing here is ever put back in Output::slot
/// when the device closes, so a remote bridge cannot inherit a clip or its tail.
pub(super) struct Local {
    rx: Receiver<Clip>,
    playing: Option<(Ticket, UniformSourceIterator<SamplesBuffer>, f32)>,
    status: Arc<AudioStatus>,
    channels: rodio::ChannelCount,
    rate: rodio::SampleRate,
}

impl Local {
    pub(super) fn new(status: Arc<AudioStatus>, source: &impl Source) -> (Sender<Clip>, Self) {
        let (tx, rx) = bounded(1);
        (tx, Self { rx, playing: None, status, channels: source.channels(), rate: source.sample_rate() })
    }

    /// Called only *after* pulling a complete frame of the room, even while
    /// previewing. At EOF or on cancellation the very same frame passes through.
    pub(super) fn replace(&mut self, frame: &mut [f32]) {
        if let Ok(clip) = self.rx.try_recv() && clip.ticket.current() {
            let samples = UniformSourceIterator::new(clip.samples, self.channels, self.rate);
            self.playing = Some((clip.ticket, samples, clip.norm));
        }
        let Some((ticket, samples, norm)) = &mut self.playing else { return };
        if !ticket.current() {
            self.playing = None;
            return;
        }
        let Some(first) = samples.next() else {
            ticket.finish();
            self.playing = None;
            return;
        };
        if ticket.state.load(Ordering::Relaxed) == PreviewState::Loading as u8 {
            ticket.start();
        }
        let volume = f32::from_bits(self.status.volume.load(Ordering::Relaxed));
        let gain = slider_gain(&self.status, volume) * *norm;
        frame[0] = (first * gain).clamp(-1.0, 1.0);
        for s in &mut frame[1..] {
            *s = (samples.next().unwrap_or_default() * gain).clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Bridge;
    use std::num::NonZero;

    fn samples(data: Vec<f32>) -> SamplesBuffer {
        SamplesBuffer::new(NonZero::new(2).unwrap(), NonZero::new(48_000).unwrap(), data)
    }

    fn local(status: &Arc<AudioStatus>) -> (Sender<Clip>, Bridge) {
        let room = samples((0..6000).map(|i| i as f32 / 8192.0).collect());
        let (mixer, source) = rodio::mixer::mixer(room.channels(), room.sample_rate());
        mixer.add(room);
        let (tx, input) = Local::new(status.clone(), &source);
        let mut bridge = Bridge::new(source, Default::default(), status, true);
        bridge.local = Some(input);
        (tx, bridge)
    }

    #[test]
    fn a_private_clip_replaces_only_the_local_frames_and_never_rewinds_the_room() {
        let status = Arc::new(AudioStatus::default());
        status.volume.store(0.5f32.to_bits(), Ordering::Relaxed);
        status.playing.store(true, Ordering::Relaxed);
        status.staged_gen.store(7, Ordering::Relaxed);
        let (tx, mut output) = local(&status);
        let (_, mut reference) = local(&status);
        let (guard, ticket) = PreviewHandle::new(status.private_epoch.clone());
        assert_eq!(guard.state(), PreviewState::Loading);
        assert!(output.by_ref().take(500).eq(reference.by_ref().take(500)));
        tx.send(Clip { ticket, norm: 1.0, samples: samples(vec![-0.5; 1000]) }).unwrap();
        assert!(output.by_ref().take(400).all(|s| s == -0.25));
        assert_eq!(guard.state(), PreviewState::Playing);
        status.volume.store(0.25f32.to_bits(), Ordering::Relaxed);
        status.playing.store(false, Ordering::Relaxed);
        status.wanted_gen.store(7, Ordering::Relaxed);
        assert!(output.by_ref().take(200).all(|s| s == -0.125));
        drop(guard);
        reference.by_ref().nth(599);
        assert!(output.take(200).eq(reference.take(200)));
        assert!(!status.playing.load(Ordering::Relaxed));
        assert_eq!(status.staged_gen.load(Ordering::Relaxed), 7);
        assert_eq!(status.volume.load(Ordering::Relaxed), 0.25f32.to_bits());
    }

    #[test]
    fn a_bad_stream_never_yields_a_clip() {
        let status = AudioStatus::default();
        let (guard, ticket) = PreviewHandle::new(status.private_epoch.clone());
        let shared = Shared::from_bytes(vec![0; 1024], 20_000, None);
        assert!(Clip::decode(ticket.clone(), &status, shared, std::time::Duration::ZERO).is_err());
        ticket.fail();
        assert_eq!(guard.state(), PreviewState::Failed);
        assert!(!ticket.active());
    }

    #[test]
    fn late_clips_failure_eof_and_device_changes_leave_the_room_audible() {
        let status = Arc::new(AudioStatus::default());
        status.volume.store(1.0f32.to_bits(), Ordering::Relaxed);
        let (tx, mut output) = local(&status);
        let (old, stale) = PreviewHandle::new(status.private_epoch.clone());
        let (guard, ticket) = PreviewHandle::new(status.private_epoch.clone());
        drop(old);
        assert!(ticket.current());
        tx.send(Clip { ticket: stale, norm: 1.0, samples: samples(vec![-0.5; 500]) }).unwrap();
        assert!(output.by_ref().take(500).all(|s| s >= 0.0));
        tx.send(Clip { ticket, norm: 1.0, samples: samples(vec![-0.5; 4]) }).unwrap();
        assert!(output.by_ref().take(4).all(|s| s == -0.5));
        assert!(output.next().unwrap() > 0.0);
        assert_eq!(guard.state(), PreviewState::Finished);
        let (failed, t) = PreviewHandle::new(status.private_epoch.clone());
        t.fail();
        assert_eq!(failed.state(), PreviewState::Failed);
        assert!(output.next().unwrap() > 0.0);
        let (playing, t) = PreviewHandle::new(status.private_epoch.clone());
        tx.send(Clip { ticket: t, norm: 1.0, samples: samples(vec![-0.25; 500]) }).unwrap();
        assert!(output.by_ref().take(2).all(|s| s < 0.0));
        status.private_epoch.fetch_add(1, Ordering::AcqRel);
        assert_eq!(playing.state(), PreviewState::Finished);
        assert!(output.by_ref().take(20).all(|s| s > 0.0));
        let slot = output.slot.clone();
        drop(output);
        let source = slot.lock().unwrap().take().unwrap();
        let remote = Bridge::new(source, slot, &status, true);
        assert!(remote.take(500).all(|s| s >= 0.0));
    }
}
