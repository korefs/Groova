//! One latest-value writer per file. No thread per edit; a busy writer never queues
//! an unbounded sequence of stale snapshots. Flush before quitting or restarting.

use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// An unreadable file isn't an empty library. Only a missing file can start fresh.
pub fn read_optional(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn json(path: &Path, value: &impl serde::Serialize) -> std::io::Result<()> {
    crate::cache::write_with(path, |file| {
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, value)?;
        writer.flush()
    })
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    pending: Option<Job>,
    running: bool,
    flushing: bool,
}

#[derive(Default)]
pub struct Writer {
    state: Arc<(Mutex<State>, Condvar)>,
}

impl Writer {
    pub fn schedule(&self, delay: Duration, job: impl FnOnce() + Send + 'static) {
        let (lock, _) = &*self.state;
        let mut state = lock.lock().unwrap();
        state.pending = Some(Box::new(job));
        if state.running { return; }
        state.running = true;
        let shared = self.state.clone();
        std::thread::spawn(move || {
            let (lock, wake) = &*shared;
            let mut state = lock.lock().unwrap();
            while state.pending.is_some() {
                // Bounded from the first edit, even if changes keep arriving.
                state = wake.wait_timeout_while(state, delay, |s| !s.flushing).unwrap().0;
                let job = state.pending.take().unwrap();
                drop(state);
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                    log::error!("background save panicked");
                }
                state = lock.lock().unwrap();
            }
            state.running = false;
            wake.notify_all();
        });
    }

    pub fn flush(&self) {
        let (lock, wake) = &*self.state;
        let mut state = lock.lock().unwrap();
        state.flushing = true;
        wake.notify_all();
        while state.running {
            state = wake.wait(state).unwrap();
        }
        state.flushing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_flushes_the_latest_value_without_waiting_for_the_timer() {
        let writer = Writer::default();
        let saved = Arc::new(Mutex::new(Vec::new()));
        for value in 0..100 {
            let values = saved.clone();
            writer.schedule(Duration::from_secs(60), move || values.lock().unwrap().push(value));
        }
        writer.flush();
        assert_eq!(*saved.lock().unwrap(), [99]);
    }
}
