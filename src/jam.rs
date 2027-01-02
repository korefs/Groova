//! Listen together ("Jam"): a room on a small relay server (`server/`) that keeps
//! everyone on the same song at the same moment.
//!
//! No audio goes through the server: each member streams the song from YouTube like
//! any other. The host's app is the authority: it sends the queue and play state, and
//! guests follow it. Guests' requests (add a song, and pause/skip/seek when the host
//! allows it) go to the host, which applies them and sends the new state.
//!
//! The socket lives on the backend's tokio runtime; the UI talks to it through
//! channels and is woken when something arrives.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender, unbounded};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

use crate::model::Track;

mod direct;

/// The relay. `YTM_JAM_SERVER` overrides it (e.g. `ws://127.0.0.1:8787` for `wrangler dev`).
pub const SERVER: &str = "wss://jam.groova.cc";
#[cfg(test)]
pub const SECONDARY_SERVER: &str = "wss://jam-2.axurion.co";

/// The UI accepts a secure origin, not a room link or a URL containing credentials.
pub fn server_origin(input: &str) -> Option<String> {
    let input = input.trim();
    let origin = input.strip_prefix("https://").or_else(|| input.strip_prefix("wss://")).unwrap_or(input);
    let origin = origin.strip_suffix('/').unwrap_or(origin);
    if origin.is_empty() || origin.contains(['/', '\\', '?', '#', '@']) || origin.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let url = url::Url::parse(&format!("wss://{origin}")).ok()?;
    Some(url.as_str().trim_end_matches('/').to_owned())
}

/// Room codes: no 0/O, 1/I/L, so they survive being read out loud.
pub const ALPHABET: &str = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
pub const CODE_LEN: usize = 6;

/// Link that opens the app (through the website) and joins the room.
pub fn share_link(server: &str, code: &str) -> String {
    // Never copy credentials or an insecure development endpoint from the environment.
    let Some(origin) = server_origin(server) else { return format!("groova://jam/{code}") };
    format!("{}/join#{code}", origin.replacen("wss://", "https://", 1))
}

/// A fresh random room code.
pub fn new_code() -> String {
    use std::hash::{BuildHasher, Hasher};
    // RandomState is seeded randomly per process; mix in the time for each call.
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos());
    let mut n = h.finish();
    let chars = ALPHABET.as_bytes();
    (0..CODE_LEN)
        .map(|_| {
            let c = chars[(n % chars.len() as u64) as usize] as char;
            n /= chars.len() as u64;
            c
        })
        .collect()
}

/// `code` cleaned up (case, spaces, dashes) if it's a valid room code: the 6 characters
/// themselves, or Morphe Music's 8-character form of them, `JM` in front (`JMAB-C234`).
pub fn normalize_code(code: &str) -> Option<String> {
    let c: String = code.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>().to_ascii_uppercase();
    let key = if c.len() == CODE_LEN + 2 { c.strip_prefix("JM")? } else { &c };
    (key.len() == CODE_LEN && key.chars().all(|ch| ALPHABET.contains(ch))).then(|| key.to_owned())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub cat: u8,
    pub color: u8,
    pub status: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood { Happy, Love, Wow }

#[derive(Clone, Debug, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub profile: Profile,
    #[serde(default)]
    p2p: bool,
    #[serde(default, rename = "p2pFirst")]
    p2p_first: bool,
    #[serde(default)]
    connection: u32,
}

/// An added occurrence of a song in the room's queue.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct QueueEntry {
    pub id: String,
    pub owner: String,
    pub by: Option<String>,
}

impl QueueEntry {
    pub fn new(owner: String, by: Option<String>) -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), owner, by }
    }
}

/// Explicit, accepted actions, not inferred from changes to the playhead.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ActivityKind {
    Skip, Back, Pause, Resume, Pick, Add, Next, Edit,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Activity {
    pub actor: String,
    pub kind: ActivityKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
}

pub const MAX_ACTIVITY_BATCH: usize = 16;

/// The host's queue and playback, as sent to guests.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RoomState {
    pub queue: Vec<Track>,
    pub index: usize,
    /// Who added which song (by video ID), for songs guests added.
    #[serde(default)]
    pub by: HashMap<String, String>,
    /// Which member added which song (video ID → member ID), for the per-guest cap.
    #[serde(default)]
    pub owner: HashMap<String, String>,
    /// Occurrence metadata aligned with queue rows. The maps are for older clients.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<Option<QueueEntry>>,
    /// Per-occurrence identities, including base songs with no listener attribution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrences: Vec<String>,
    pub vid: String,
    /// Position in ms at `ts`.
    pub pos: u64,
    pub playing: bool,
    /// Set by the host. Missing (older hosts): the old fixed cap.
    #[serde(default)]
    pub guest_waiting: GuestCap,
    /// A snapshot's row numbers are valid only with this host-issued revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// A delta for live listeners only. Never replay it from a welcome checkpoint.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub activity: Vec<Activity>,
}

/// Songs one guest may have waiting in the queue at once. Sent as a number, or `null`
/// for no limit. Defaults to 5, the cap before hosts could pick one (#775).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GuestCap(Option<u32>);

impl GuestCap {
    pub const UNLIMITED: Self = Self(None);

    pub const fn songs(n: u32) -> Self {
        Self(Some(n))
    }

    /// The cap, or `None` when there's no limit.
    pub fn limit(self) -> Option<u32> {
        self.0
    }
}

impl Default for GuestCap {
    fn default() -> Self {
        Self::songs(5)
    }
}

/// Where playback is, without the queue (the host's periodic heartbeat).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tick {
    pub vid: String,
    pub pos: u64,
    pub playing: bool,
}

impl Tick {
    fn valid(&self) -> bool {
        self.pos <= MAX_POSITION && (self.vid.is_empty() || is_video_id(&self.vid))
    }

    /// Position now, given when (locally) it was at `pos`.
    pub fn position_at(&self, at: Instant) -> Duration {
        let pos = Duration::from_millis(self.pos);
        if self.playing { pos + at.elapsed() } else { pos }
    }
}

/// One atomic edit of the host's queue. Rows and gaps refer to the same snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Edit {
    Replace { tracks: Vec<Track> },
    Append { tracks: Vec<Track> },
    Next { tracks: Vec<Track> },
    Remove { rows: Vec<usize> },
    Move { from: usize, gap: usize },
    Clear,
    Shuffle,
}

pub const MAX_LIST: usize = 500;
const MAX_FRAME: usize = 256 * 1024;
// Match the relay's safe integer range, also on the direct path.
const MAX_POSITION: u64 = (1 << 53) - 1;

impl Edit {
    fn checked(mut self) -> Option<Self> {
        match &mut self {
            Self::Replace { tracks } | Self::Append { tracks } | Self::Next { tracks } => {
                if tracks.is_empty() || tracks.len() > MAX_LIST {
                    return None;
                }
                *tracks = std::mem::take(tracks).into_iter().map(peer_track).collect::<Option<_>>()?;
            }
            Self::Remove { rows } if rows.is_empty() || rows.len() > 120 => return None,
            _ => {}
        }
        Some(self)
    }
}

/// What a guest asks the host to do.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "lowercase")]
pub enum Cmd {
    Add { track: Track },
    /// Play next.
    Next { track: Track },
    PlayNow { track: Track },
    Playing { on: bool },
    Edit { revision: String, #[serde(flatten)] edit: Edit },
    Toggle,
    Skip,
    Prev,
    Seek { pos: u64 },
    Jump { index: usize, #[serde(default, skip_serializing_if = "Option::is_none")] revision: Option<String> },
}

impl Cmd {
    fn checked(self) -> Option<Self> {
        Some(match self {
            Self::Add { track } => Self::Add { track: peer_track(track)? },
            Self::Next { track } => Self::Next { track: peer_track(track)? },
            Self::PlayNow { track } => Self::PlayNow { track: peer_track(track)? },
            Self::Edit { revision, edit } => Self::Edit { revision, edit: edit.checked()? },
            cmd => cmd,
        })
    }

    pub fn allowed(&self, control: bool, queue: bool, edit: bool) -> bool {
        match self {
            Self::Add { .. } | Self::Next { .. } => queue,
            Self::PlayNow { .. } => control && queue,
            Self::Edit { .. } => control && queue && edit,
            _ => control,
        }
    }

    /// Only allowed while the host lets everyone control playback.
    pub fn is_control(&self) -> bool {
        !matches!(self, Cmd::Add { .. } | Cmd::Next { .. })
    }
}

#[derive(Debug)]
pub enum Event {
    SoloExpired,
    /// Joined (or rejoined after a dropped connection).
    Welcome { you: String, host: String, control: bool, queue: bool, members: Vec<Member>, party: bool, edit: bool, transfer: bool, p2p_first: bool, profiles: bool, party_v2: bool, browser_party: bool, restore: Option<Box<RoomState>> },
    Members { host: String, members: Vec<Member> },
    Reaction { from: String, mood: Mood },
    /// What guests may do: control playback, add songs, edit the queue.
    Control { on: bool, queue: bool, edit: bool },
    /// The host's state; `Instant` is when (locally) playback was at `state.pos`.
    State(RoomState, Instant),
    Tick(Tick, Instant),
    /// For the host: a guest's request.
    PartyAck { seq: u64, ok: bool },
    PartyRequest { from: String, name: String, op: String, value: String },
    Req { from: String, name: String, cmd: Cmd },
    /// A request the server turned down (`denied`, `rate`), the room keeps going.
    Notice(String),
    Direct(usize),
    /// A peer joined or missed a direct update. Publish the current state via the relay.
    Resync,
    /// The connection is gone for good: a reason to show.
    Closed(String),
    Reconnecting,
}

enum Out {
    Text(String),
    Leave,
}

pub struct Jam {
    pub code: String,
    out: mpsc::UnboundedSender<Out>,
    events: Receiver<Event>,
}

impl Jam {
    /// Channel-backed connection for checking the UI's outbound commands without a relay.
    #[cfg(test)]
    pub(crate) fn test_connection() -> (Jam, impl FnMut() -> Vec<serde_json::Value>) {
        let (out, mut commands) = mpsc::unbounded_channel();
        let (_, events) = unbounded();
        let conn = Jam { code: "ABC234".into(), out, events };
        let read = move || {
            std::iter::from_fn(|| commands.try_recv().ok())
                .map(|m| match m { Out::Text(t) => serde_json::from_str(&t).unwrap(), Out::Leave => serde_json::json!({ "t": "bye" }) })
                .collect()
        };
        (conn, read)
    }

    /// Connect to room `code`: `create` starts it (we're the host), otherwise join.
    pub fn start(backend: &crate::backend::Backend, code: String, create: bool, name: String, server: &str) -> Jam {
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = unbounded();
        let wake = backend.clone();
        let task = Conn { server: server.to_owned(), code: code.clone(), create, name, resume_token: None, events: ev_tx, wake: Arc::new(move || wake.wake()), offset: Arc::new(AtomicI64::new(0)) };
        backend.spawn(task.run(out_rx));
        Jam { code, out: out_tx, events: ev_rx }
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    fn send(&self, v: serde_json::Value) {
        let _ = self.out.send(Out::Text(v.to_string()));
    }

    pub fn party_enabled(&self, enabled: bool) {
        self.send(serde_json::json!({"t":"party", "enabled":enabled}));
    }

    pub fn party_reply(&self, to: &str, data: serde_json::Value) {
        self.party_frame(serde_json::json!({"t":"party_reply", "to":to, "data":data}));
    }

    pub fn party_state(&self, seq: u64, data: serde_json::Value) {
        self.party_frame(serde_json::json!({"t":"party_state", "seq":seq, "data":data}));
    }

    fn party_frame(&self, frame: serde_json::Value) {
        let text = frame.to_string();
        if text.len() <= MAX_FRAME {
            let _ = self.out.send(Out::Text(text));
        }
    }

    pub fn send_state(&self, mut state: RoomState) {
        let frame = |s: &RoomState| {
            let mut v = serde_json::to_value(s).unwrap_or_default();
            v["t"] = "state".into();
            v.to_string()
        };
        let mut text = frame(&state);
        if text.len() > MAX_FRAME - 256 {
            // Leave room for the direct channel's clock and sequence numbers.
            // Combining several valid imports can exceed one state frame. Keep
            // every occurrence at its index, dropping display metadata first.
            for track in &mut state.queue {
                track.thumbs.clear();
                track.artists.clear();
                track.album = None;
                track.title = track.title.chars().take(128).collect();
            }
            text = frame(&state);
        }
        if text.len() > MAX_FRAME - 256 && !state.activity.is_empty() {
            state.activity.clear();
            text = frame(&state);
        }
        if text.len() <= MAX_FRAME - 256 {
            let _ = self.out.send(Out::Text(text));
        } else {
            log::warn!("jam: state too large to send");
        }
    }

    pub fn send_tick(&self, t: &Tick, jumped: bool) {
        let mut v = serde_json::to_value(t).unwrap_or_default();
        v["t"] = "tick".into();
        if jumped { v["jumped"] = true.into(); }
        self.send(v);
    }

    /// Host: let guests control playback (`on`) and add songs (`queue`).
    pub fn set_control(&self, on: bool, queue: bool, edit: bool) {
        self.send(serde_json::json!({ "t": "control", "on": on, "queue": queue, "edit": edit }));
    }

    pub fn reject(&self, to: &str, reason: &str) {
        self.send(serde_json::json!({ "t": "reject", "to": to, "reason": reason }));
    }

    pub fn request(&self, mut cmd: Cmd) -> bool {
        let frame = |cmd: &Cmd| serde_json::json!({ "t": "req", "cmd": cmd }).to_string();
        let mut text = frame(&cmd);
        if text.len() > MAX_FRAME - 128 && let Cmd::Edit {
            edit: Edit::Replace { tracks } | Edit::Append { tracks } | Edit::Next { tracks }, ..
        } = &mut cmd {
            // A long playlist can fit without cover URLs. Never split one edit
            // into several requests: the first would invalidate the revision.
            for track in tracks {
                track.thumbs.clear();
            }
            text = frame(&cmd);
        }
        if text.len() > MAX_FRAME - 128 {
            return false;
        }
        let _ = self.out.send(Out::Text(text));
        true
    }

    pub fn profile(&self, name: &str, profile: &Profile) {
        self.send(serde_json::json!({"t":"profile", "name": name, "cat":profile.cat, "color":profile.color, "status":profile.status}));
    }

    pub fn react(&self, mood: Mood) {
        self.send(serde_json::json!({"t":"reaction", "mood":mood}));
    }

    pub fn transfer(&self, to: &str) {
        self.send(serde_json::json!({ "t": "transfer", "to": to }));
    }

    /// Host: close the room for everyone.
    pub fn end(&self) {
        self.send(serde_json::json!({ "t": "end" }));
    }

    pub fn leave(&self) {
        let _ = self.out.send(Out::Leave);
    }
}

impl Drop for Jam {
    fn drop(&mut self) {
        self.leave();
    }
}

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum In {
    Welcome {
        you: String,
        host: String,
        control: bool,
        #[serde(default = "yes")]
        queue: bool,
        #[serde(default)]
        party: bool,
        #[serde(default)]
        edit: bool,
        members: Vec<Member>,
        #[serde(default)]
        profiles: bool,
        #[serde(default)]
        browser_party: bool,
        #[serde(default)]
        party_v2: bool,
        generation: Option<u32>,
        #[serde(default, rename = "p2pFirst")]
        p2p_first: bool,
        #[serde(rename = "resumeToken")]
        resume_token: Option<String>,
        state: Option<Stamped<RoomState>>,
        tick: Option<Stamped<Tick>>,
        now: i64,
    },
    Reaction { from: String, mood: Mood },
    Members { host: String, members: Vec<Member>, generation: Option<u32> },
    Control {
        on: bool,
        #[serde(default = "yes")]
        queue: bool,
        #[serde(default)]
        edit: bool,
    },
    State(Stamped<RoomState>),
    Tick(Stamped<Tick>),
    #[serde(rename = "party_ack")]
    PartyAck { seq: u64, ok: bool },
    #[serde(rename = "party_request")]
    PartyRequest { from: String, name: String, op: String, #[serde(default)] value: String },
    Req { from: String, name: String, cmd: Cmd, #[serde(rename = "requestId")] request_id: Option<u64> },
    Signal { from: String, kind: String, sdp: String, generation: Option<u32>, connection: u32 },
    Pong { c: i64, s: i64 },
    Error { code: String, msg: Option<String> },
    Ended { reason: Option<String> },
}

impl In {
    /// The message with every song in it checked (see `peer_track`): `None` when one
    /// fails, since a queue missing a song would no longer match its index.
    fn checked(self) -> Option<Self> {
        Some(match self {
            In::Welcome { you, host, control, queue, members, state, tick, now, party, edit, generation, resume_token, p2p_first, profiles, party_v2, browser_party } => {
                let state = match state {
                    Some(s) => Some(Stamped { v: s.v.checked()?, ..s }),
                    None => None,
                };
                let tick = tick.filter(|s| s.v.valid());
                In::Welcome { you, host, control, queue, members, state, tick, now, party, edit, generation, resume_token, p2p_first, profiles, party_v2, browser_party }
            }
            In::State(s) => In::State(Stamped { v: s.v.checked()?, ..s }),
            In::Tick(ref s) if !s.v.valid() => return None,
            In::Req { from, name, cmd, request_id } => In::Req { from, name, cmd: cmd.checked()?, request_id },
            m => m,
        })
    }
}

impl RoomState {
    /// No playback elapsed while the room was empty. A tick from a different
    /// track cannot move the playhead of the restored occurrence.
    fn restored(mut self, tick: Option<&Tick>) -> Self {
        if let Some(tick) = tick.filter(|t| t.vid == self.vid) {
            self.pos = tick.pos;
        }
        self.playing = false;
        self.revision = None;
        self
    }

    fn checked(mut self) -> Option<Self> {
        if self.revision.as_deref().is_some_and(|r| r.len() != 36 || uuid::Uuid::parse_str(r).is_err()) {
            return None;
        }
        if self.pos > MAX_POSITION || (!self.vid.is_empty() && !is_video_id(&self.vid)) {
            return None;
        }
        self.activity.truncate(MAX_ACTIVITY_BATCH);
        self.activity.retain(|a| a.kind != ActivityKind::Unknown && a.actor.len() <= 64 && a.title.chars().count() <= 100);
        self.queue = self.queue.into_iter().map(peer_track).collect::<Option<_>>()?;
        if !self.occurrences.is_empty() {
            let mut ids = std::collections::HashSet::new();
            if self.occurrences.len() != self.queue.len() || !self.occurrences.iter().enumerate().all(|(i, id)| {
                !id.is_empty() && ids.insert(id) && self.entries.get(i).and_then(Option::as_ref).is_none_or(|e| e.id == *id)
            }) {
                return None;
            }
        }
        if !self.entries.is_empty() {
            let mut ids = std::collections::HashSet::new();
            if self.entries.len() != self.queue.len() || !self.entries.iter().flatten().all(|e| !e.id.is_empty() && ids.insert(&e.id)) {
                return None;
            }
        }
        Some(self)
    }
}

/// A song from another member of the room, who could send anything: only a YouTube
/// video ID, which ends up in file names, and only pictures from YouTube's own image
/// hosts over https, which are fetched and handed to the system's media controls.
fn peer_track(mut t: Track) -> Option<Track> {
    if !is_video_id(&t.id) || t.stands_for.as_deref().is_some_and(|v| !is_video_id(v)) {
        return None;
    }
    t.thumbs.retain(|th| youtube_image(&th.url));
    Some(t)
}

/// 11 letters, digits, `-` or `_`.
pub fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// An https link to one of the hosts YouTube's pictures come from.
pub(crate) fn youtube_image(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let ours = |domain: &str| host == domain || host.strip_suffix(domain).is_some_and(|sub| sub.ends_with('.'));
    host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') && (ours("ytimg.com") || ours("googleusercontent.com") || ours("ggpht.com"))
}

#[derive(Deserialize)]
struct Stamped<T> {
    #[serde(flatten)]
    v: T,
    ts: i64,
    // The relay's cached snapshot may belong to a previous host generation.
    generation: Option<u32>,
    serial: Option<u64>,
}

fn yes() -> bool {
    true
}

/// Why a connection ended.
enum End {
    /// Left, or the room ended: nothing to show or retry.
    Done(Option<String>),
    /// The server refused us (bad code, full...): show it, don't retry.
    Refused(String),
    /// The network dropped: try again.
    Dropped(String),
}

struct Conn {
    server: String,
    code: String,
    create: bool,
    name: String,
    resume_token: Option<String>,
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Server clock minus ours, in ms.
    offset: Arc<AtomicI64>,
}

impl Conn {
    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
        (self.wake)();
    }

    /// When (locally) the server time `ts` was.
    fn local_instant(&self, ts: i64) -> Instant {
        let now = (crate::unix_ms() as i64).saturating_add(self.offset.load(Ordering::Relaxed));
        let age = now.saturating_sub(ts).clamp(0, 60_000);
        Instant::now() - Duration::from_millis(age as u64)
    }

    async fn run(mut self, mut out: mpsc::UnboundedReceiver<Out>) {
        let mut retries = 0;
        loop {
            let started = Instant::now();
            let end = self.session(&mut out).await;
            // Drops spread over a long jam shouldn't add up to giving up.
            if started.elapsed() > Duration::from_secs(120) {
                retries = 0;
            }
            match end {
                End::Done(msg) => {
                    if let Some(m) = msg {
                        self.emit(Event::Closed(m));
                    }
                    return;
                }
                End::Refused(msg) => {
                    self.emit(Event::Closed(msg));
                    return;
                }
                End::Dropped(e) => {
                    log::warn!("jam: connection dropped: {e}");
                    // The room survives a few minutes without anyone in it; rejoin it.
                    self.create = false;
                    retries += 1;
                    if retries > 6 {
                        self.emit(Event::Closed(crate::tr!("jam-connection-lost").to_owned()));
                        return;
                    }
                    self.emit(Event::Reconnecting);
                    tokio::time::sleep(Duration::from_secs(2 * retries)).await;
                    // Never replay old requests, permissions or snapshots after rejoining.
                    while let Ok(message) = out.try_recv() {
                        if matches!(message, Out::Leave) {
                            return;
                        }
                    }
                    if out.is_closed() {
                        return;
                    }
                }
            }
        }
    }

    async fn session(&mut self, out: &mut mpsc::UnboundedReceiver<Out>) -> End {
        // Never bypass the configured proxy with direct UDP, including on reconnect.
        let p2p = !crate::proxy::in_use();
        let base = &self.server;
        let create = if self.create { "1" } else { "0" };
        let url = url::Url::parse_with_params(&format!("{}/jam/{}", base.trim_end_matches('/'), self.code), [("create", create), ("name", &self.name), ("v", "1"), ("resume", "1"), ("first", "1"), ("p2p", if p2p { "1" } else { "0" })]);
        // Through the proxy setting, like everything else.
        let connect = async {
            let u = url?;
            let host = u.host_str().unwrap_or_default().to_owned();
            let port = u.port_or_known_default().unwrap_or(443);
            let tcp = crate::proxy::connect(&host, port).await?;
            let mut request = u.as_str().into_client_request()?;
            if let Some(token) = &self.resume_token {
                let mut header = token.parse::<tokio_tungstenite::tungstenite::http::HeaderValue>()?;
                header.set_sensitive(true);
                request.headers_mut().insert("x-jam-resume", header);
            }
            anyhow::Ok(tokio_tungstenite::client_async_tls(request, tcp).await?)
        };
        let ws = match tokio::time::timeout(Duration::from_secs(10), connect).await {
            Ok(Ok((ws, _))) => ws,
            Ok(Err(e)) => return End::Dropped(e.to_string()),
            Err(_) => return End::Dropped("timed out".into()),
        };
        let (mut tx, mut rx) = ws.split();
        let mut keepalive = tokio::time::interval(Duration::from_secs(25));
        keepalive.tick().await;
        // Clock sync: a few pings right after joining; the quickest round trip wins.
        let mut sync = tokio::time::interval(Duration::from_millis(200));
        let mut pings_left = 0u32;
        let mut best_rtt = i64::MAX;
        let mut last_rx = Instant::now();
        let mut direct = direct::Links::new(p2p);
        loop {
            tokio::select! {
                msg = out.recv() => match msg {
                    Some(Out::Text(t)) => {
                        let Some(t) = direct.outgoing(t, self.offset.load(Ordering::Relaxed)) else { continue };
                        if let Err(e) = tx.send(Message::text(t)).await {
                            return End::Dropped(e.to_string());
                        }
                    }
                    Some(Out::Leave) | None => {
                        let _ = tx.send(Message::text(r#"{"t":"bye"}"#)).await;
                        let _ = tx.close().await;
                        return End::Done(None);
                    }
                },
                action = direct.next() => match action {
                    direct::Action::Relay(text) => {
                        if let Err(e) = tx.send(Message::text(text)).await {
                            return End::Dropped(e.to_string());
                        }
                    }
                    direct::Action::Event(e) => self.emit(*e),
                    direct::Action::Playback(text) => {
                        if let Some(msg) = serde_json::from_str::<In>(&text).ok().and_then(In::checked)
                            && direct.accept_playback(&text, true)
                        {
                            log::info!("jam: received direct playback");
                            match msg {
                                In::State(s) => self.emit(Event::State(s.v, self.local_instant(s.ts))),
                                In::Tick(t) => self.emit(Event::Tick(t.v, self.local_instant(t.ts))),
                                _ => {}
                            }
                        }
                    }
                },
                _ = keepalive.tick() => {
                    // The server answers every ping; silence means the connection is dead.
                    if last_rx.elapsed() > Duration::from_secs(60) {
                        return End::Dropped("no reply from the server".into());
                    }
                    if let Err(e) = tx.send(Message::text("ping")).await {
                        return End::Dropped(e.to_string());
                    }
                }
                _ = sync.tick(), if pings_left > 0 => {
                    pings_left -= 1;
                    let _ = tx.send(Message::text(format!(r#"{{"t":"ping","c":{}}}"#, crate::unix_ms()))).await;
                }
                msg = rx.next() => {
                    last_rx = Instant::now();
                    let text = match msg {
                        Some(Ok(Message::Text(t))) => t,
                        Some(Ok(Message::Close(_))) | None => return End::Dropped("closed by server".into()),
                        Some(Ok(_)) => continue,
                        Some(Err(e)) => return End::Dropped(e.to_string()),
                    };
                    if text.as_str() == "pong" {
                        continue;
                    }
                    let Ok(m) = serde_json::from_str::<In>(&text) else {
                        log::warn!("jam: unreadable message ({} bytes)", text.len());
                        continue;
                    };
                    // What other members sent is checked before anything uses it.
                    let Some(m) = m.checked() else {
                        log::warn!("jam: dropped a message with a song that isn't a YouTube video");
                        continue;
                    };
                    match m {
                        In::Welcome { you, host, control, queue, members, state, tick, now, party, edit, generation, resume_token, p2p_first, profiles, party_v2, browser_party } => {
                            // A first guess until the pings answer.
                            self.offset.store(now.saturating_sub(crate::unix_ms() as i64), Ordering::Relaxed);
                            pings_left = 5;
                            // The first listener back in an empty room inherits its saved queue.
                            // Deliver it with Welcome, before the first host frame can go out.
                            let mut state = state;
                            if let Some(s) = &mut state { s.v.activity.clear(); }
                            let restore = (you == host && !self.create).then(|| {
                                let saved = state.take().map(|s| s.v).unwrap_or_default();
                                Box::new(saved.restored(tick.as_ref().map(|t| &t.v)))
                            });
                            self.create = false;
                            self.resume_token = resume_token;
                            direct.welcome(&you, &host, &members, generation, p2p_first);
                            // A guest may be promoted before the first host snapshot.
                            // Never publish that guest's previous, private queue.
                            let empty = you != host && state.is_none();
                            self.emit(Event::Welcome { you, host, control, queue, members, party, edit, transfer: generation.is_some(), p2p_first, profiles, party_v2, browser_party, restore });
                            if empty {
                                self.emit(Event::State(RoomState::default(), Instant::now()));
                            }
                            if let Some(s) = state {
                                direct.initial_state(s.generation, s.serial);
                                let at = self.local_instant(s.ts);
                                self.emit(Event::State(s.v, at));
                            }
                            if let Some(t) = tick {
                                let at = self.local_instant(t.ts);
                                self.emit(Event::Tick(t.v, at));
                            }
                        }
                        In::Reaction { from, mood } => self.emit(Event::Reaction { from, mood }),
                        In::Members { host, members, generation } => {
                            let refresh = direct.members(&host, &members, generation);
                            self.emit(Event::Members { host, members });
                            if refresh { self.emit(Event::Resync); }
                            self.emit(Event::Direct(direct.count()));
                        }
                        In::Signal { from, kind, sdp, generation, connection } => direct.signal(from, kind, sdp, generation, connection),
                        In::Control { on, queue, edit } => self.emit(Event::Control { on, queue, edit }),
                        In::State(s) => {
                            if direct.accept_playback(&text, false) {
                                self.emit(Event::State(s.v, self.local_instant(s.ts)));
                            }
                        }
                        In::Tick(t) => {
                            if direct.accept_playback(&text, false) {
                                self.emit(Event::Tick(t.v, self.local_instant(t.ts)));
                            }
                        }
                        In::Req { from, name, cmd, request_id } => {
                            if direct.accept_request(&from, request_id) {
                                self.emit(Event::Req { from, name, cmd });
                            }
                        }
                        In::PartyAck { seq, ok } => self.emit(Event::PartyAck { seq, ok }),
                        In::PartyRequest { from, name, op, value } => self.emit(Event::PartyRequest { from, name, op, value }),
                        In::Pong { c, s } => {
                            let rtt = (crate::unix_ms() as i64).saturating_sub(c);
                            if rtt >= 0 && rtt < best_rtt {
                                best_rtt = rtt;
                                self.offset.store(s.saturating_sub(c + rtt / 2), Ordering::Relaxed);
                            }
                        }
                        In::Error { code, .. } if code == "expired" && self.resume_token.take().is_some() => {
                            // The grace period elapsed. Rejoin normally, without claiming the old role.
                            return End::Dropped("session expired".into());
                        }
                        In::Error { code, msg } => {
                            let text = match code.as_str() {
                                "not_found" => crate::tr!("jam-not-found").to_owned(),
                                "taken" => crate::tr!("jam-code-taken").to_owned(),
                                "full" => crate::tr!("jam-full").to_owned(),
                                // The relay says why in English: the reasons it gives, in the app's language.
                                "denied" => match msg.as_deref() {
                                    Some("Only the host can control playback") => crate::tr!("jam-host-only-playback").to_owned(),
                                    Some("The host turned off adding songs") => crate::tr!("jam-adding-off").to_owned(),
                                    Some("The host turned off queue editing") => crate::tr!("jam-host-only-queue").to_owned(),
                                    Some(m) if !m.eq_ignore_ascii_case("only the host can do that") => m.to_owned(),
                                    _ => crate::tr!("jam-host-only").to_owned(),
                                },
                                "rate" => crate::tr!("jam-slow-down").to_owned(),
                                "stale" => crate::tr!("jam-stale").to_owned(),
                                "unavailable" => crate::tr!("jam-unavailable").to_owned(),
                                _ => msg.unwrap_or(code.clone()),
                            };
                            if matches!(code.as_str(), "denied" | "rate" | "stale" | "unavailable") {
                                self.emit(Event::Notice(text));
                            } else {
                                return End::Refused(text);
                            }
                        }
                        In::Ended { reason } => {
                            if reason.as_deref() == Some("solo") {
                                self.emit(Event::SoloExpired);
                                return End::Done(None);
                            }
                            let message = crate::tr!("jam-host-ended");
                            return End::Done(Some(message.to_owned()));
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        for _ in 0..50 {
            let c = new_code();
            assert_eq!(normalize_code(&c).as_deref(), Some(c.as_str()));
            assert_eq!(normalize_code(&format!("JM{c}")).as_deref(), Some(c.as_str()));
        }
        assert_eq!(normalize_code(" abc-234 ").as_deref(), Some("ABC234"));
        // Morphe Music's form: JM in front, with or without its hyphen, any case.
        assert_eq!(normalize_code(" jmab-c234 ").as_deref(), Some("ABC234"));
        assert_eq!(normalize_code("JMABC234").as_deref(), Some("ABC234"));
        // A plain code may start with JM itself.
        assert_eq!(normalize_code("JMAB23").as_deref(), Some("JMAB23"));
        assert_eq!(normalize_code("JMJMAB23").as_deref(), Some("JMAB23"));
        assert_eq!(normalize_code("XXAB-C234"), None);
        assert_eq!(normalize_code("JMAB-C23O"), None);
        assert_eq!(normalize_code("JMABC2345"), None);
        assert_eq!(normalize_code("ABC23O"), None);
        assert_eq!(normalize_code("ABC2345"), None);
    }

    #[test]
    fn songs_from_the_room_are_checked() {
        let song = |id: &str, thumb: &str| Track { id: id.into(), thumbs: vec![crate::model::Thumb { url: thumb.into(), width: 60, height: 60 }], ..Default::default() };
        let ok = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg";
        assert!(peer_track(song("dQw4w9WgXcQ", ok)).is_some_and(|t| t.thumbs.len() == 1));
        // An ID that would be a path, or anything that isn't a video ID.
        for id in ["../../../../x", r"C:\Windows\x", r"\\host\share\x", "/tmp/ytmrs-poc", "dQw4w9WgXcQ/", "short", ""] {
            assert!(peer_track(song(id, ok)).is_none(), "{id}");
        }
        // Pictures from anywhere else are dropped; the song stays.
        for url in [
            r"file://\\host\share\a.jpg",
            "http://i.ytimg.com/vi/x/a.jpg",
            "https://evil.example/a.jpg",
            "https://ytimg.com.evil.example/a.jpg",
            "https://evilytimg.com/a.jpg",
            "https://user@i.ytimg.com/a.jpg",
            "https://i.ytimg.com:8080/a.jpg",
            "https://127.0.0.1/a.jpg",
        ] {
            assert!(peer_track(song("dQw4w9WgXcQ", url)).is_some_and(|t| t.thumbs.is_empty()), "{url}");
        }
        assert!(youtube_image("https://lh3.googleusercontent.com/abc=w120"));
        assert!(youtube_image("https://yt3.ggpht.com/abc"));
        // One bad song drops the whole state, whose index counts its queue.
        let state = |q: Vec<Track>| RoomState { queue: q, vid: "dQw4w9WgXcQ".into(), ..Default::default() };
        assert!(state(vec![song("dQw4w9WgXcQ", ok)]).checked().is_some());
        assert!(state(vec![song("dQw4w9WgXcQ", ok), song("../x", ok)]).checked().is_none());
        assert!(RoomState { vid: "../x".into(), ..Default::default() }.checked().is_none());
        let same = Track { id: "dQw4w9WgXcQ".into(), ..Default::default() };
        let repeated = |ids| RoomState { occurrences: ids, ..state(vec![same.clone(), same.clone()]) }.checked();
        assert!(repeated(vec!["a".into()]).is_none());
        assert!(repeated(vec!["a".into(), "a".into()]).is_none());
        assert!(repeated(vec!["a".into(), "b".into()]).is_some());
        let req = |track| In::Req { from: "a".into(), name: "Sam".into(), request_id: None, cmd: Cmd::Add { track } };
        assert!(req(song("../../x", ok)).checked().is_none());
        assert!(req(song("dQw4w9WgXcQ", ok)).checked().is_some());
    }

    #[test]
    fn oversized_snapshots_keep_queue_positions_and_occurrences() {
        let song = Track { id: "dQw4w9WgXcQ".into(), title: "🎶".repeat(1024), ..Default::default() };
        let occurrences: Vec<_> = (0..120).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let state = RoomState { queue: vec![song; 120], index: 20, occurrences: occurrences.clone(), ..Default::default() };
        let (conn, mut out) = Jam::test_connection();
        conn.send_state(state);
        let wire = out().pop().unwrap();
        assert!(wire.to_string().len() <= MAX_FRAME);
        let state = serde_json::from_value::<RoomState>(wire).unwrap().checked().unwrap();
        assert_eq!(state.occurrences, occurrences);
        assert_eq!(state.index, 20);
        assert_eq!(state.queue[20].id, "dQw4w9WgXcQ");
    }

    #[test]
    fn oversized_imports_drop_covers_instead_of_truncating_the_playlist() {
        let cover = crate::model::Thumb { url: format!("https://i.ytimg.com/{}", "a".repeat(500)), width: 512, height: 512 };
        let song = Track { id: "dQw4w9WgXcQ".into(), thumbs: vec![cover], ..Default::default() };
        let (conn, mut out) = Jam::test_connection();
        let edit = Edit::Append { tracks: vec![song; MAX_LIST] };
        assert!(conn.request(Cmd::Edit { revision: uuid::Uuid::new_v4().to_string(), edit }));
        let messages = out();
        assert_eq!(messages.len(), 1);
        let tracks = messages[0]["cmd"]["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), MAX_LIST);
        assert!(tracks.iter().all(|t| t["thumbs"].as_array().unwrap().is_empty()));
    }

    #[test]
    fn collaborative_commands_are_checked_before_reaching_the_host() {
        let song = Track { id: "dQw4w9WgXcQ".into(), ..Default::default() };
        let (conn, mut out) = Jam::test_connection();
        let revision = uuid::Uuid::new_v4().to_string();
        let cmd = Cmd::Edit { revision: revision.clone(), edit: Edit::Replace { tracks: vec![song.clone(); 2] } };
        assert!(cmd.allowed(true, true, true));
        for (control, queue, edit) in [(false, true, true), (true, false, true), (true, true, false)] {
            assert!(!cmd.allowed(control, queue, edit));
        }
        assert!(conn.request(cmd));
        let mut wire = out().pop().unwrap();
        wire["from"] = "guest".into();
        wire["name"] = "Sam".into();
        assert_eq!(wire["cmd"]["op"], "replace");
        assert_eq!(wire["cmd"]["revision"], revision);
        let parse = |v| serde_json::from_value::<In>(v).unwrap().checked();
        assert!(matches!(parse(wire.clone()), Some(In::Req { cmd: Cmd::Edit { edit: Edit::Replace { tracks }, .. }, .. }) if tracks.len() == 2));
        wire["cmd"]["tracks"][1]["id"] = "bad".into();
        assert!(parse(wire).is_none());
        assert!(Edit::Append { tracks: vec![] }.checked().is_none());
        assert!(Edit::Next { tracks: vec![song.clone(); MAX_LIST + 1] }.checked().is_none());
        let play = Cmd::PlayNow { track: song };
        assert!(play.allowed(true, true, false));
        assert!(!play.allowed(false, true, false));
        assert!(!play.allowed(true, false, false));
        assert!(conn.request(play));
        assert_eq!(out()[0]["cmd"]["k"], "playnow");
        let huge = Track { title: "x".repeat(256 * 1024), ..Default::default() };
        assert!(!conn.request(Cmd::PlayNow { track: huge }));
        assert!(out().is_empty());
    }

    #[test]
    fn an_empty_room_restores_paused_at_its_last_matching_checkpoint() {
        let saved = RoomState { vid: "dQw4w9WgXcQ".into(), pos: 100, playing: true, revision: Some(uuid::Uuid::new_v4().to_string()), ..Default::default() };
        let mut tick = Tick { vid: saved.vid.clone(), pos: 2300, playing: true };
        let restored = saved.clone().restored(Some(&tick));
        assert_eq!(restored.pos, 2300);
        assert!(!restored.playing);
        assert!(restored.revision.is_none());
        tick.vid = "9bZkp7q19f0".into();
        assert_eq!(saved.clone().restored(Some(&tick)).pos, 100);
        assert_eq!(saved.restored(None).pos, 100);
    }

    #[test]
    fn server_settings_accept_only_secure_origins_and_share_the_selected_host() {
        for input in ["jam-2.axurion.co", " https://JAM-2.axurion.co/ ", SECONDARY_SERVER] {
            assert_eq!(server_origin(input).as_deref(), Some(SECONDARY_SERVER));
        }
        for input in ["", "ws://example.org", "a@b", "example.org/jam", "example.org#ABC234", "a?token=x", "bad host"] {
            assert!(server_origin(input).is_none(), "{input}");
        }
        assert_eq!(share_link("wss://example.org:8443", "ABC234"), "https://example.org:8443/join#ABC234");
        assert_eq!(share_link("wss://user:pass@host", "ABC234"), "groova://jam/ABC234");
    }

    #[test]
    fn parses_server_messages() {
        let m: In = serde_json::from_str(r#"{"t":"tick","vid":"x","pos":1200,"playing":true,"ts":5}"#).unwrap();
        assert!(matches!(m, In::Tick(Stamped { ts: 5, .. })));
        let m: In = serde_json::from_str(r#"{"t":"req","from":"a","name":"Sam","cmd":{"k":"seek","pos":3000}}"#).unwrap();
        assert!(matches!(m, In::Req { cmd: Cmd::Seek { pos: 3000 }, .. }));
        let m: In = serde_json::from_str(r#"{"t":"welcome","you":"a","host":"a","control":false,"members":[{"id":"a","name":"Sam"}],"state":null,"tick":null,"now":1}"#).unwrap();
        assert!(matches!(m, In::Welcome { party: false, browser_party: false, edit: false, .. }));
        let m: In = serde_json::from_str(r#"{"t":"party_request","from":"browser-1","name":"Sam","op":"search","value":"song"}"#).unwrap();
        assert!(matches!(m.checked(), Some(In::PartyRequest { op, value, .. }) if op == "search" && value == "song"));
        let m: In = serde_json::from_str(r#"{"t":"control","on":true,"queue":true,"edit":true}"#).unwrap();
        assert!(matches!(m, In::Control { on: true, queue: true, edit: true }));
    }

    #[test]
    fn a_states_cap_survives_the_relays_stamp() {
        let cap = |extra: &str| {
            let m: In = serde_json::from_str(&format!(r#"{{"t":"state","queue":[],"index":0,"by":{{}},"vid":"","pos":0,"playing":false,"ts":5{extra}}}"#)).unwrap();
            let Some(In::State(s)) = m.checked() else { panic!("not a state") };
            s.v.guest_waiting
        };
        assert_eq!(cap(""), GuestCap::songs(5));
        assert_eq!(cap(r#","guest_waiting":null"#), GuestCap::UNLIMITED);
        assert_eq!(cap(r#","guest_waiting":20"#), GuestCap::songs(20));
    }
}
