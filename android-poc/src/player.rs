//! One playback worker per app. UI frames only read snapshots; neither completion
//! nor a headset/lock-screen command needs a window or a running render loop.
use std::sync::{Arc, Mutex, Weak, mpsc::{self, Receiver, Sender}};
use std::time::Duration;

use crate::Platform;
use crate::resolve::{self, ResolveError};
use crate::search::{self, Item, Kind, Request};
use crate::visitor::Visitor;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Failed(ResolveError),
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    // Progress reports must not copy a whole playlist or accumulate while hidden.
    pub tracks: Arc<Vec<Item>>,
    pub index: usize,
    pub state: State,
    pub position: u32,
    pub duration: u32,
    pub repeat: Repeat,
    more: bool,
}

impl Snapshot {
    pub fn current(&self) -> Option<&Item> { self.tracks.get(self.index) }
    pub fn can_advance(&self) -> bool {
        self.index + 1 < self.tracks.len() || self.more || (self.repeat == Repeat::All && !self.tracks.is_empty())
    }
}

type Continuation = (Request, String);

// Only a tap in the foreground may open a web player. Remote commands,
// automatic advance and late pagination must never present one.
#[derive(Clone, Copy)]
enum Start { Tap, Automatic }

enum Command {
    Replace(Vec<Item>, usize, Option<Continuation>),
    Append(Item),
    PlayNext(Item),
    Jump(usize),
    Remove(usize),
    ShuffleUpcoming,
    CycleRepeat,
    Next(Start),
    Previous(Start),
    Toggle,
    PreferYouTube(bool),
    Titles(Vec<Item>),
    Pause,
    Resume,
    Seek(u32),
    YouTube(String),
    #[cfg(any(target_os = "android", target_os = "ios", test))]
    Stop,
    Clear,
    Resolved(u64, Result<resolve::Stream, ResolveError>),
    Extended(u64, Option<search::Page>),
    Shutdown,
}

// Native callbacks can arrive after an interruption or while the UI is hidden.
// A weak handle never keeps the Activity or its playback thread alive.
#[cfg(any(target_os = "android", target_os = "ios"))]
static NATIVE: Mutex<Weak<Sender<Command>>> = Mutex::new(Weak::new());

#[cfg(any(target_os = "android", target_os = "ios", test))]
fn remote(action: &str, value: i64) -> Option<Command> {
    Some(match action {
        "next" => Command::Next(Start::Automatic),
        "previous" => Command::Previous(Start::Automatic),
        "pause" => Command::Pause,
        "resume" => Command::Resume,
        "stop" => Command::Stop,
        "seek" => Command::Seek(value.try_into().ok()?),
        _ => return None,
    })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn control(action: &str, value: i64) {
    if let Some(command) = remote(action, value) && let Some(tx) = NATIVE.lock().unwrap().upgrade() {
        let _ = tx.send(command);
    }
}

pub struct Player {
    tx: Arc<Sender<Command>>,
    latest: Arc<Mutex<Snapshot>>,
    view: Snapshot,
    pub started: Receiver<Item>,
    #[cfg(target_os = "android")]
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::ops::Deref for Player {
    type Target = Snapshot;
    fn deref(&self) -> &Snapshot { &self.view }
}

impl Player {
    pub fn new(api: Visitor, platform: Arc<Platform>, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(tx);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        { *NATIVE.lock().unwrap() = Arc::downgrade(&tx); }
        let (plays, started) = mpsc::channel();
        let latest = Arc::new(Mutex::new(Snapshot::default()));
        let output = latest.clone();
        let mut engine = Engine::new(api, platform, Arc::downgrade(&tx));
        let _thread = std::thread::spawn(move || {
            loop {
                let event = match engine.timeout() {
                    None => rx.recv().ok(),
                    Some(delay) => match rx.recv_timeout(delay) {
                        Ok(command) => Some(command),
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            engine.status();
                            None
                        }
                    },
                };
                if let Some(command) = event {
                    if matches!(command, Command::Shutdown) { break; }
                    engine.handle(command);
                } else if engine.tx.strong_count() == 0 { break; }
                if engine.view.state == State::Playing && !engine.reported {
                    if let Some(song) = engine.view.current() { let _ = plays.send(song.clone()); }
                    engine.reported = true;
                }
                *output.lock().unwrap() = engine.view.clone();
                wake();
            }
        });
        Self {
            tx, latest, started, view: Snapshot::default(),
            #[cfg(target_os = "android")]
            thread: Some(_thread),
        }
    }

    pub fn refresh(&mut self) { self.view = self.latest.lock().unwrap().clone(); }
    pub fn replace(&self, items: Vec<Item>, start: usize, more: Option<Continuation>) {
        let _ = self.tx.send(Command::Replace(items, start, more));
    }
    pub fn append(&self, item: Item) { let _ = self.tx.send(Command::Append(item)); }
    pub fn play_next(&self, item: Item) { let _ = self.tx.send(Command::PlayNext(item)); }
    pub fn jump(&self, index: usize) { let _ = self.tx.send(Command::Jump(index)); }
    pub fn remove(&self, index: usize) { let _ = self.tx.send(Command::Remove(index)); }
    pub fn shuffle_upcoming(&self) { let _ = self.tx.send(Command::ShuffleUpcoming); }
    pub fn cycle_repeat(&self) { let _ = self.tx.send(Command::CycleRepeat); }
    pub fn previous(&self) { let _ = self.tx.send(Command::Previous(Start::Tap)); }
    pub fn next(&self) { let _ = self.tx.send(Command::Next(Start::Tap)); }
    pub fn prefer_youtube(&self, prefer: bool) { let _ = self.tx.send(Command::PreferYouTube(prefer)); }
    pub fn update_titles(&self, titles: Vec<Item>) { let _ = self.tx.send(Command::Titles(titles)); }
    pub fn toggle(&self) { let _ = self.tx.send(Command::Toggle); }
    pub fn seek(&self, ms: u32) { let _ = self.tx.send(Command::Seek(ms)); }
    pub fn youtube(&self, id: &str) { let _ = self.tx.send(Command::YouTube(id.to_owned())); }
    pub fn clear(&self) { let _ = self.tx.send(Command::Clear); }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        // Don't let JNI access an Activity once android_main returns. iOS must
        // never join the worker from UIKit: native commands use the main queue.
        #[cfg(target_os = "android")]
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

struct Engine {
    view: Snapshot,
    api: Visitor,
    platform: Arc<Platform>,
    tx: Weak<Sender<Command>>,
    // Independent generations: skipping invalidates the resolver, but not a
    // continuation for the same queue. Replacing the list invalidates both.
    track: u64,
    queue: u64,
    resolving: bool,
    extending: bool,
    waiting: bool,
    reported: bool,
    continuation: Option<Continuation>,
    prefer_youtube: bool,
}

impl Engine {
    fn new(api: Visitor, platform: Arc<Platform>, tx: Weak<Sender<Command>>) -> Self {
        Self {
            api, platform, tx, view: Snapshot::default(), track: 0, queue: 0,
            resolving: false, extending: false, waiting: false, reported: false, continuation: None, prefer_youtube: false,
        }
    }

    fn timeout(&self) -> Option<Duration> {
        match self.view.state {
            State::Playing => Some(Duration::from_millis(500)),
            State::Loading if !self.resolving && !self.waiting => Some(Duration::from_millis(150)),
            State::Paused => Some(Duration::from_secs(2)),
            _ => None,
        }
    }

    fn reset(&mut self, state: State) {
        self.track += 1;
        self.resolving = false;
        self.waiting = false;
        self.reported = false;
        self.view.position = 0;
        self.view.duration = 0;
        self.view.state = state;
        let _ = (self.platform)(if state == State::Loading { "stop" } else { "finish" }, "", "");
    }

    fn play(&mut self, index: usize, start: Start) {
        let Some(song) = self.view.tracks.get(index) else { return };
        let id = song.id.clone();
        self.view.index = index;
        if self.prefer_youtube && resolve::valid_video_id(&id) {
            self.reset(State::Idle);
            if matches!(start, Start::Tap) { let _ = (self.platform)("youtube", &id, ""); }
            self.extend();
            return;
        }
        self.reset(State::Loading);
        self.resolving = true;
        let (api, track, tx) = (self.api.clone(), self.track, self.tx.clone());
        if tx.strong_count() != 0 {
            std::thread::spawn(move || {
                let result = resolve::resolve_audio(&api, &id);
                if let Some(tx) = tx.upgrade() { let _ = tx.send(Command::Resolved(track, result)); }
            });
        }
        self.extend();
    }

    fn extend(&mut self) {
        if self.extending || self.view.index + 2 < self.view.tracks.len() { return; }
        let Some((request, token)) = self.continuation.clone() else { return };
        self.extending = true;
        let (api, queue, tx) = (self.api.clone(), self.queue, self.tx.clone());
        if tx.strong_count() != 0 {
            std::thread::spawn(move || {
                let page = search::load(&api, &request, Some(&token)).ok();
                if let Some(tx) = tx.upgrade() { let _ = tx.send(Command::Extended(queue, page)); }
            });
        }
    }

    fn next(&mut self, start: Start) {
        if self.view.index + 1 < self.view.tracks.len() {
            self.play(self.view.index + 1, start);
        } else if self.continuation.is_some() {
            self.reset(State::Loading);
            self.waiting = true;
            self.extend();
        } else if self.view.repeat == Repeat::All && !self.view.tracks.is_empty() {
            self.play(0, start);
        } else {
            self.reset(State::Idle);
        }
    }

    fn remove(&mut self, index: usize) {
        if index >= self.view.tracks.len() { return; }
        if self.view.tracks.len() == 1 { return self.handle(Command::Clear); }
        Arc::make_mut(&mut self.view.tracks).remove(index);
        if index < self.view.index {
            self.view.index -= 1;
        } else if index == self.view.index {
            let play_next = index < self.view.tracks.len() && matches!(self.view.state, State::Playing | State::Loading);
            self.view.index = index.min(self.view.tracks.len() - 1);
            if play_next { return self.play(index, Start::Automatic); }
            self.reset(State::Idle);
        }
        self.extend();
    }

    fn shuffle_upcoming(&mut self) {
        let first = self.view.index + 1;
        if first + 1 >= self.view.tracks.len() { return; }
        let mut bytes = vec![0; (self.view.tracks.len() - first - 1) * 4];
        if getrandom::fill(&mut bytes).is_err() { return; }
        let songs = &mut Arc::make_mut(&mut self.view.tracks)[first..];
        for (i, chunk) in (1..songs.len()).rev().zip(bytes.as_chunks::<4>().0) {
            let random = u32::from_ne_bytes(*chunk) as u64;
            let offset = (random * (i as u64 + 1)) >> 32;
            songs.swap(i, offset as usize);
        }
    }

    fn status(&mut self) {
        let status = (self.platform)("state", "", "").ok().flatten().unwrap_or_default();
        let mut fields = status.split(':');
        self.view.state = match fields.next() {
            Some("ended") if self.view.repeat == Repeat::One => return self.play(self.view.index, Start::Automatic),
            Some("ended") => return self.next(Start::Automatic),
            Some("loading") => return,
            Some("playing") => State::Playing,
            Some("paused") => State::Paused,
            _ => return self.reset(State::Failed(ResolveError::RequestFailed)),
        };
        self.view.position = fields.next().and_then(|s| s.parse().ok()).unwrap_or_default();
        self.view.duration = fields.next().and_then(|s| s.parse().ok()).unwrap_or_default();
    }

    fn update_titles(&mut self, titles: &[Item]) {
        // A lookup can finish after a skip, an edit, or an entire queue change.
        // Match only ID placeholders. Never restart playback or change positions.
        let updates: Vec<_> = self.view.tracks.iter().enumerate().filter_map(|(i, song)| {
            crate::list_file::replacement(song, titles).map(|found| (i, found))
        }).collect();
        if updates.is_empty() { return; }
        let tracks = Arc::make_mut(&mut self.view.tracks);
        for (i, found) in updates {
            tracks[i].clone_from(found);
            if i == self.view.index && !self.resolving && !self.waiting
                && matches!(self.view.state, State::Loading | State::Playing | State::Paused) {
                let _ = (self.platform)("metadata", &found.title, &found.subtitle);
            }
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Replace(mut items, start, more) => {
                if !items.get(start).is_some_and(|i| i.kind == Kind::Song) { return; }
                let index = items[..start].iter().filter(|i| i.kind == Kind::Song).count();
                items.retain(|i| i.kind == Kind::Song);
                self.queue += 1;
                self.extending = false;
                self.continuation = more;
                self.view.more = self.continuation.is_some();
                self.view.tracks = Arc::new(items);
                self.play(index, Start::Tap);
            }
            Command::Append(item) => Arc::make_mut(&mut self.view.tracks).push(item),
            Command::PlayNext(item) => {
                let index = (self.view.index + 1).min(self.view.tracks.len());
                Arc::make_mut(&mut self.view.tracks).insert(index, item);
                if index == 0 || self.waiting { self.play(index, Start::Tap); }
            }
            Command::Jump(index) => self.play(index, Start::Tap),
            Command::Remove(index) => self.remove(index),
            Command::ShuffleUpcoming => self.shuffle_upcoming(),
            Command::CycleRepeat => self.view.repeat = match self.view.repeat {
                Repeat::Off => Repeat::All,
                Repeat::All => Repeat::One,
                Repeat::One => Repeat::Off,
            },
            Command::YouTube(id) if resolve::valid_video_id(&id) => {
                // Release the native player and invalidate late resolver results before
                // presenting the independent, foreground-only player. Keep the queue.
                if matches!(self.view.state, State::Loading | State::Playing | State::Paused) {
                    self.reset(State::Idle);
                }
                let _ = (self.platform)("youtube", &id, "");
            }
            Command::PreferYouTube(prefer) => self.prefer_youtube = prefer,
            Command::Titles(titles) => self.update_titles(&titles),
            // Ignore late system events after the native session was released.
            Command::Next(Start::Automatic) | Command::Previous(Start::Automatic)
                if matches!(self.view.state, State::Idle | State::Failed(_)) => (),
            Command::Next(start) if self.view.can_advance() => self.next(start),
            Command::Previous(start) => self.play(self.view.index.saturating_sub(1), start),
            Command::Clear => {
                self.reset(State::Idle);
                self.queue += 1;
                self.extending = false;
                self.continuation = None;
                self.view = Snapshot::default();
            }
            #[cfg(any(target_os = "android", target_os = "ios", test))]
            Command::Stop => self.reset(State::Idle),
            Command::Toggle => match self.view.state {
                State::Playing | State::Loading => self.handle(Command::Pause),
                State::Paused => self.handle(Command::Resume),
                State::Idle | State::Failed(_) => self.play(self.view.index, Start::Tap),
            },
            Command::Pause | Command::Resume => match (command, self.view.state) {
                (Command::Pause, State::Playing) | (Command::Resume, State::Paused) => {
                    if (self.platform)("toggle", "", "").is_err() {
                        self.reset(State::Failed(ResolveError::RequestFailed));
                    } else {
                        self.view.state = if self.view.state == State::Playing { State::Paused } else { State::Playing };
                    }
                }
                (Command::Pause, State::Loading) => self.reset(State::Idle),
                // A stale headset event after releasing the session must not
                // restart the decoder behind an embedded player.
                _ => (),
            },
            Command::Seek(ms) if matches!(self.view.state, State::Playing | State::Paused) => {
                let ms = ms.min(self.view.duration).min(i32::MAX as u32);
                if (self.platform)("seek", &ms.to_string(), "").is_ok() { self.view.position = ms; }
            }
            Command::Resolved(track, result) if track == self.track && self.resolving => {
                self.resolving = false;
                if let Some(song) = self.view.current() {
                    let _ = (self.platform)("metadata", &song.title, &song.subtitle);
                }
                if let Err(error) = result.and_then(|stream| {
                    (self.platform)("play", &stream.url, &stream.length.to_string()).map_err(|_| ResolveError::RequestFailed)
                }) { self.reset(State::Failed(error)); }
            }
            Command::Extended(queue, result) if queue == self.queue && self.extending => {
                self.extending = false;
                let previous = self.continuation.take();
                if let Some(page) = result {
                    let before = self.view.tracks.len();
                    Arc::make_mut(&mut self.view.tracks).extend(page.sections.into_iter().flat_map(|s| s.items).filter(|i| i.kind == Kind::Song));
                    if self.view.tracks.len() > before {
                        self.continuation = previous.and_then(|(request, _)| page.next.map(|next| (request, next)));
                    }
                }
                self.view.more = self.continuation.is_some();
                if self.waiting { self.next(Start::Automatic); }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        let platform = |action: &str, _: &str, _: &str| Ok((action == "state").then(|| "ended".to_owned()));
        Engine::new(Visitor::new(), Arc::new(platform), Weak::new())
    }

    fn song(id: &str) -> Item { Item { id: id.into(), ..Default::default() } }

    #[test]
    fn skips_non_songs_keeps_duplicates_and_ignores_old_resolution_after_stop() {
        let mut engine = engine();
        let playlist = Item { kind: Kind::Playlist, ..Default::default() };
        engine.handle(Command::Replace(vec![playlist, song("a"), song("a")], 2, None));
        assert_eq!(engine.view.index, 1);
        assert_eq!(engine.view.current(), Some(&song("a")));
        assert!(!engine.view.can_advance());
        let old = engine.track;
        engine.handle(Command::Previous(Start::Tap));
        engine.handle(Command::Resolved(old, Err(ResolveError::Guest)));
        assert_eq!(engine.view.state, State::Loading);
        let track = engine.track;
        engine.handle(remote("stop", 0).unwrap());
        engine.handle(Command::Resolved(track, Err(ResolveError::Login)));
        assert_eq!(engine.view.state, State::Idle);
        assert_eq!(engine.timeout(), None);
    }

    #[test]
    fn youtube_only_receives_video_ids_and_never_races_the_native_decoder() {
        let mut engine = engine();
        let (tx, rx) = mpsc::channel();
        engine.platform = Arc::new(move |action, value, extra| {
            tx.send((action.to_owned(), value.to_owned(), extra.to_owned())).unwrap();
            Ok(None)
        });
        let open = |id: &str| Command::YouTube(id.into());
        engine.handle(Command::Replace(vec![song("a"), song("b")], 1, None));
        let track = engine.track;
        for id in ["groova-local:private", "https://example.com", "mZdfvOuRvFc?autoplay=1"] { engine.handle(open(id)); }
        assert_eq!(engine.view.state, State::Loading);
        engine.handle(open("mZdfvOuRvFc"));
        engine.handle(Command::Resolved(track, Ok(resolve::Stream { url: "signed".into(), length: 10 })));
        for action in ["resume", "previous", "next"] { engine.handle(remote(action, 0).unwrap()); }
        assert_eq!(engine.view.state, State::Idle);
        assert_eq!(engine.view.current(), Some(&song("b")));
        assert_eq!(engine.view.tracks.len(), 2);
        let calls: Vec<_> = rx.try_iter().collect();
        assert_eq!(calls.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["stop", "finish", "youtube"]);
        assert_eq!(calls[2], ("youtube".into(), "mZdfvOuRvFc".into(), String::new()));
    }

    #[test]
    fn preferred_embed_requires_a_tap_and_never_takes_over_local_files() {
        let mut engine = engine();
        let (tx, rx) = mpsc::channel();
        engine.platform = Arc::new(move |action, value, _| {
            if action == "youtube" { tx.send(value.to_owned()).unwrap(); }
            Ok((action == "state").then(|| "ended".to_owned()))
        });
        let id = "mZdfvOuRvFc";
        let local = "groova-local:21092bdf84ef4cf8827484ebe5ed3feb";
        engine.handle(Command::PreferYouTube(true));
        engine.handle(Command::Replace(vec![song(id), song(local), song(id)], 0, None));
        assert_eq!(rx.try_recv().unwrap(), id);
        assert_eq!(engine.view.state, State::Idle);
        assert!(!engine.resolving);
        engine.handle(Command::Next(Start::Tap));
        assert!(engine.resolving);
        engine.handle(Command::Resolved(engine.track, Ok(resolve::Stream { url: local.into(), length: 10 })));
        engine.status(); // Reaching an online track in the background selects it but doesn't present video.
        assert_eq!(engine.view.index, 2);
        assert_eq!(engine.view.state, State::Idle);
        assert!(rx.try_recv().is_err());
        engine.handle(Command::Toggle);
        assert_eq!(rx.try_recv().unwrap(), id);
        engine.handle(Command::PreferYouTube(false));
        engine.handle(Command::Jump(0));
        assert!(engine.resolving);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn late_titles_follow_placeholders_without_restarting_or_replacing_tracks() {
        let mut engine = engine();
        let (tx, rx) = mpsc::channel();
        engine.platform = Arc::new(move |action, value, extra| {
            tx.send((action.to_owned(), value.to_owned(), extra.to_owned())).unwrap();
            Ok(None)
        });
        let id = "mZdfvOuRvFc";
        let unknown = Item { title: id.into(), ..song(id) };
        let named = Item { title: "My title".into(), ..song(id) };
        let found = Item { title: "Superheroes".into(), subtitle: "Daft Punk".into(), ..song(id) };
        engine.view.tracks = Arc::new(vec![unknown.clone(), named.clone(), unknown, song("other")]);
        engine.view.index = 2;
        engine.view.state = State::Playing;
        engine.view.position = 7890;
        let snapshot = engine.view.clone();
        engine.handle(Command::Titles(vec![found.clone()]));
        assert_eq!(snapshot.current().unwrap().title, id);
        assert_eq!(&*engine.view.tracks, &[found.clone(), named, found.clone(), song("other")]);
        assert_eq!(engine.view.index, 2);
        assert_eq!(engine.view.state, State::Playing);
        assert_eq!(engine.view.position, 7890);
        assert_eq!(rx.try_recv().unwrap(), ("metadata".into(), "Superheroes".into(), "Daft Punk".into()));
        engine.handle(Command::Titles(vec![found]));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn native_commands_and_completion_need_no_render_loop() {
        let mut engine = engine();
        engine.handle(Command::Replace(vec![song("a"), song("b")], 0, None));
        engine.handle(Command::Resolved(engine.track, Ok(resolve::Stream { url: String::new(), length: 1 })));
        engine.status();
        assert_eq!(engine.view.index, 1);
        assert!(engine.resolving);
        assert_eq!(engine.timeout(), None);
        engine.handle(Command::Resolved(engine.track, Ok(resolve::Stream { url: String::new(), length: 1 })));
        engine.view.state = State::Playing;
        engine.view.duration = 9000;
        for action in ["pause", "pause"] { engine.handle(remote(action, 0).unwrap()); }
        assert_eq!(engine.view.state, State::Paused);
        engine.handle(remote("seek", 10000).unwrap());
        assert_eq!(engine.view.position, 9000);
        assert!(remote("seek", -1).is_none());
        assert!(remote("play-url", 0).is_none());
        engine.handle(remote("resume", 0).unwrap());
        assert_eq!(engine.view.state, State::Playing);
        engine.status();
        assert_eq!(engine.view.state, State::Idle);
        assert_eq!(engine.view.index, 1);
    }

    #[test]
    fn play_next_starts_an_empty_queue_and_inserts_after_the_current_song() {
        let mut engine = engine();
        engine.handle(Command::PlayNext(song("a")));
        assert_eq!(engine.view.state, State::Loading);
        let track = engine.track;
        engine.handle(Command::Append(song("b")));
        engine.handle(Command::PlayNext(song("c")));
        assert_eq!(engine.track, track);
        assert_eq!(&*engine.view.tracks, &[song("a"), song("c"), song("b")]);
        engine.handle(Command::Next(Start::Tap));
        assert_eq!(engine.view.current(), Some(&song("c")));
    }

    #[test]
    fn queue_edits_preserve_the_playing_occurrence_and_cancel_removed_tracks() {
        let mut engine = engine();
        engine.handle(Command::Replace(vec![song("a"), song("a"), song("b"), song("c")], 1, None));
        let track = engine.track;
        engine.handle(Command::ShuffleUpcoming);
        assert_eq!(&engine.view.tracks[..2], &[song("a"), song("a")]);
        assert!(engine.view.tracks.contains(&song("b")) && engine.view.tracks.contains(&song("c")));
        engine.handle(Command::Remove(0));
        assert_eq!(engine.view.index, 0);
        assert_eq!(engine.track, track);
        engine.handle(Command::Remove(0));
        engine.handle(Command::Resolved(track, Err(ResolveError::Guest)));
        assert_eq!(engine.view.state, State::Loading);
        assert_ne!(engine.view.current(), Some(&song("a")));
        engine.view.state = State::Paused;
        engine.handle(Command::Remove(0));
        assert_eq!(engine.view.state, State::Idle);
        engine.handle(Command::Remove(0));
        assert!(engine.view.tracks.is_empty());
    }

    #[test]
    fn repeat_one_only_repeats_on_completion_and_all_wraps() {
        let mut engine = engine();
        engine.handle(Command::Replace(vec![song("a"), song("b")], 1, None));
        engine.handle(Command::CycleRepeat);
        assert!(engine.view.can_advance());
        engine.status();
        assert_eq!(engine.view.index, 0);
        engine.handle(Command::CycleRepeat);
        engine.status();
        assert_eq!(engine.view.index, 0);
        engine.handle(Command::Next(Start::Tap));
        assert_eq!(engine.view.index, 1);
        engine.handle(Command::CycleRepeat);
        engine.status();
        assert_eq!(engine.view.state, State::Idle);
    }

    #[test]
    fn completion_waits_for_pagination_and_a_new_queue_discards_old_pages() {
        let mut engine = engine();
        let replace = || Command::Replace(vec![song("a")], 0, Some((Request::Home, "more".into())));
        let page = || Some(search::Page { sections: vec![crate::Section { title: String::new(), items: vec![song("b")] }], ..Default::default() });
        engine.handle(replace());
        let old = engine.queue;
        engine.handle(replace());
        engine.handle(Command::Extended(old, page()));
        assert_eq!(engine.view.tracks.len(), 1);
        engine.handle(Command::Next(Start::Tap));
        assert!(engine.waiting);
        engine.handle(Command::Extended(engine.queue, page()));
        assert_eq!(engine.view.current(), Some(&song("b")));
        assert!(!engine.waiting);
        assert!(!engine.view.can_advance());
        engine.handle(Command::Clear);
        assert!(engine.view.tracks.is_empty());
        assert_eq!(engine.view.state, State::Idle);
    }
}
