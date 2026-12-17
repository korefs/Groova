//! Listen together: the page (start, join, the room), the host sending its playback
//! to the room, and guests following it. The connection itself is `crate::jam`.

use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use egui::{Align2, RichText, Sense, Ui, pos2, vec2};

use super::pages::{divider, page_title, section_label, setting_row, setting_row_wide, settings_card, toggle};
use super::queue::Entry;
use super::widgets::{icon_at, pill};
use super::{Action, App, Page};
use crate::audio::AudioCmd;
use crate::jam::{Cmd, Edit, Event, GuestCap, Jam, Member, QueueEntry, RoomState, Tick};
use crate::model::{Target, Track};
use crate::theme::{self, icon};

mod activity;
mod collaboration;
use crate::jam::ActivityKind as Activity;
pub(super) use collaboration::{ListProposal, cancel_list};

/// Guests further than this from the host jump to where the host is.
const MAX_DRIFT: Duration = Duration::from_millis(350);
/// A song with no more than this left was ending when the host moved on: the longest
/// crossfade a host can have, and some for a guest playing a little behind.
const ENDING: Duration = Duration::from_secs(super::CROSSFADE_MAX as u64 + 3);
/// How far from the host a guest may be while it crossfades, which a seek would end.
const FADE_DRIFT: Duration = Duration::from_secs(3);
/// How long a guest's song plays on for the host's next one to start before it stops
/// anyway: as long as a song waits for the next to load anywhere else.
const FADE_WAIT: Duration = Duration::from_secs(3);
/// The host re-sends its position this often while playing, so drift gets corrected.
const TICK_EVERY: Duration = Duration::from_secs(15);
/// Songs before / after the current one sent to guests (liked-songs queues are huge).
const BEFORE: usize = 20;
const AFTER: usize = 100;

/// How the host keeps the jam's queue in order (#510).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    /// As songs come in: people's after the current song, ahead of autoplay's.
    #[default]
    Added,
    /// People's songs take turns, and new ones join the turns as they come in.
    ByListener,
}

#[derive(Default)]
pub(super) struct ServerSetting {
    pub saved: String,
    pub custom: bool,
    pub draft: String,
    pub env: Option<String>,
}

impl ServerSetting {
    pub fn load(value: Option<String>) -> Self {
        use crate::jam::{SERVER, SECONDARY_SERVER, server_origin};
        // Earlier versions saved the default relay even if the user never changed it.
        let saved = value.as_deref().and_then(server_origin).filter(|url| url != "wss://jam.axurion.co").unwrap_or_else(|| SERVER.into());
        let custom = !matches!(saved.as_str(), SERVER | SECONDARY_SERVER);
        let draft = if custom { saved.clone() } else { String::new() };
        Self { saved, custom, draft, env: std::env::var("YTM_JAM_SERVER").ok() }
    }

    pub(super) fn effective(&self) -> &str {
        self.env.as_deref().unwrap_or(&self.saved)
    }
}

#[derive(Default)]
pub struct Session {
    conn: Option<Jam>,
    server: Option<String>,
    /// We started the room (until the server says who the host is).
    created: bool,
    welcomed: bool,
    reconnecting: bool,
    you: String,
    host: String,
    control: bool,
    /// An older relay rejects new commands, which the app treats as fatal.
    party: bool,
    transfer: bool,
    p2p_first: bool,
    edit: bool,
    revision: Option<String>,
    queue_sig: u64,
    pending_list: Option<collaboration::PendingList>,
    /// Guests may add songs.
    queue: bool,
    /// Songs one guest may have waiting: the host picks it, guests get it with the state.
    guest_waiting: GuestCap,
    members: Vec<Member>,
    feed: activity::Feed,
    /// Host: how the queue is kept in order.
    pub order: Order,
    /// Host: the latest Play next, which By listener leaves next.
    next: Option<String>,
    /// The code typed on the page.
    code_input: String,
    /// The name others see (saved); empty: the account's name.
    pub name: String,
    direct: usize,
    error: Option<String>,

    // host
    /// Fingerprint of the last state sent, and where playback was then.
    sent_sig: u64,
    sent: Option<(Tick, Instant)>,
    /// Index in our queue of the first song sent (guests' indexes are relative to it).
    sent_from: usize,

    // guest
    /// The host's latest position.
    last: Option<(Tick, Instant)>,
    /// The song we started for the room, and when we asked for it.
    loaded: Option<String>,
    /// The last song reported to YouTube as played, so pauses don't count it twice.
    reported: Option<String>,
    load_started: Option<Instant>,
    /// Since when our song has played on for the host's next one to start, to fade into it.
    fade_wait: Option<Instant>,
    /// When the crossfade into the song we started for the room is over.
    fading: Option<Instant>,
    /// How long songs take to start here, so they're opened that far ahead.
    load_ms: u64,
    /// Steps of the YTM_JAM_SCRIPT dev hook already run.
    script_done: usize,
}

impl Session {
    pub(super) fn server(&self) -> Option<&str> {
        self.server.as_deref()
    }

    pub fn active(&self) -> bool {
        self.conn.is_some()
    }

    pub fn is_host(&self) -> bool {
        self.active() && if self.welcomed { self.you == self.host } else { self.created }
    }

    /// In a room someone else hosts: playback follows the host.
    pub fn guest(&self) -> bool {
        self.active() && !self.is_host()
    }

    /// A guest the host hasn't let control playback.
    pub fn guest_without_control(&self) -> bool {
        self.guest() && !self.control
    }

    fn waiting_host(&self) -> bool {
        self.welcomed && self.transfer && self.guest() && !self.members.iter().any(|m| m.id == self.host)
    }

    fn can_play_now(&self) -> bool {
        self.party && self.revision.is_some() && self.control && self.queue && !self.reconnecting && !self.waiting_host()
    }

    pub(super) fn edit_revision(&self) -> Option<&str> {
        self.revision.as_deref().filter(|_| self.guest() && self.can_play_now() && self.edit)
    }

    pub(super) fn can_edit(&self) -> bool {
        self.edit_revision().is_some()
    }

    /// The room's code, once it has let you in.
    pub fn code(&self) -> Option<&str> {
        self.conn.as_ref().filter(|_| self.welcomed).map(|c| c.code.as_str())
    }

    pub fn member_count(&self) -> usize {
        self.members.len()
    }

    /// A new host opts in once. A retry joins an existing room even if the
    /// first connection dropped before we received a welcome.
    fn welcome_permissions(&mut self, control: bool, queue: bool, edit: bool) {
        if self.created && !self.welcomed && !self.reconnecting && self.you == self.host {
            self.guest_waiting = GuestCap::UNLIMITED;
            self.edit = self.party;
            self.set_control(true, true);
        } else {
            self.control = control;
            self.queue = queue;
            self.edit = edit;
        }
    }

    fn set_control(&mut self, on: bool, queue: bool) {
        self.control = on;
        self.queue = queue;
        self.edit &= on && queue;
        if let Some(c) = &self.conn {
            c.set_control(on, queue, self.edit);
        }
    }

    pub(super) fn transfer_to(&self, id: &str) {
        if self.transfer && self.is_host() && !self.reconnecting && id != self.you
            && self.members.iter().any(|m| m.id == id) && let Some(conn) = &self.conn
        {
            conn.transfer(id);
        }
    }

    fn leave(&mut self) {
        // is_host() depends on conn still being present.
        let host = self.is_host();
        if let Some(c) = self.conn.take() {
            if host {
                c.end();
            }
            c.leave();
        }
    }
}

fn my_name(app: &App) -> String {
    [Some(app.jam.name.clone()), app.account_name.clone()]
        .into_iter()
        .flatten()
        .map(|n| n.trim().to_owned())
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| crate::tr!("jam-guest").to_owned())
}

/// A new session, keeping what the page holds (the typed code, the name).
fn fresh(app: &mut App, created: bool) {
    let code_input = std::mem::take(&mut app.jam.code_input);
    let name = std::mem::take(&mut app.jam.name);
    app.jam = Session { created, code_input, name, queue: true, load_ms: 800, ..Default::default() };
}

pub fn start(app: &mut App) {
    start_with(app, crate::jam::new_code());
}

fn start_with(app: &mut App, code: String) {
    leave(app);
    fresh(app, true);
    app.jam.server = Some(app.jam_server.effective().to_owned());
    app.jam.conn = Some(Jam::start(&app.backend, code, true, my_name(app), app.jam.server.as_deref().unwrap()));
    // Guests get the host's exact upload: a song version standing in for a music video
    // goes back to the video, from the same point.
    app.play_listed_upload();
}

pub fn join(app: &mut App, code: &str) {
    join_on(app, code, None);
}

fn join_on(app: &mut App, code: &str, server: Option<String>) {
    let Some(code) = crate::jam::normalize_code(code) else {
        app.jam.error = Some(crate::tr!("jam-code-length").into());
        return;
    };
    let target = server.as_deref().unwrap_or_else(|| app.jam_server.effective());
    if app.jam.conn.as_ref().is_some_and(|c| c.code == code) && app.jam.server.as_deref() == Some(target) {
        return;
    }
    leave(app);
    // A guest plays at the host's position: where the track playing here was left is noted now.
    app.note_where_left();
    app.left_from = None;
    fresh(app, false);
    discard_local_requests(app);
    app.jam.server = Some(server.unwrap_or_else(|| app.jam_server.effective().to_owned()));
    app.jam.conn = Some(Jam::start(&app.backend, code, false, my_name(app), app.jam.server.as_deref().unwrap()));
    app.play_listed_upload();
}

/// Leave the room (the host ends it for everyone). Playback carries on locally.
pub fn leave(app: &mut App) {
    let active = app.jam.active();
    cancel_list(app);
    app.jam.leave();
    fresh(app, false);
    if active {
        for entry in &mut app.queue.entries {
            entry.jam = None;
            entry.room_row = None;
        }
        forget_queue_actions(app);
    }
    // A guest's queue was the host's: hidden explicit songs leave it.
    app.queue.drop_explicit();
}

/// Dev hooks: YTM_JAM_HOST=<code> starts a room with that code, YTM_JAM_JOIN=<code> joins one.
pub fn dev_hooks(app: &mut App) {
    if let Some(code) = super::dev_var("YTM_JAM_HOST").and_then(crate::jam::normalize_code) {
        app.go(Page::Jam);
        start_with(app, code);
    } else if let Some(code) = super::dev_var("YTM_JAM_JOIN") {
        app.go(Page::Jam);
        join(app, code);
    }
}

/// Dev hook: YTM_JAM_SCRIPT="<secs>:<action>,…" presses buttons at those app times, as
/// whoever this instance is (a guest's go to the host as requests). Actions: skip, prev,
/// toggle, seek=<secs>, add=<videoId>, play=<videoId>, list=<videoId>+<videoId>, shuffle,
/// and the host's control=on|off, queue=on|off, edit=on, order=added|listener, cap=<songs>|unlimited.
pub fn dev_script(app: &mut App, ctx: &egui::Context, now: f64) {
    let Some(script) = super::dev_var("YTM_JAM_SCRIPT") else { return };
    for (i, step) in script.split(',').enumerate() {
        let Some((t, act)) = step.split_once(':') else { continue };
        let Ok(t) = t.parse::<f64>() else { continue };
        if i < app.jam.script_done {
            continue;
        }
        if now < t {
            // A paused app doesn't redraw on its own.
            ctx.request_repaint_after(Duration::from_secs_f64(t - now));
            break;
        }
        app.jam.script_done = i + 1;
        log::info!("jam: script {act}");
        match act {
            "skip" => app.next(),
            "prev" => app.prev(),
            "toggle" => app.toggle(),
            "control=on" => app.jam.set_control(true, app.jam.queue),
            "control=off" => app.jam.set_control(false, app.jam.queue),
            "edit=on" => {
                app.jam.edit = true;
                app.jam.set_control(true, true);
            }
            a if a.starts_with("play=") => {
                let track = Track { id: a[5..].into(), title: a[5..].into(), ..Default::default() };
                app.apply(Action::Open(Target::Song(track)));
            }
            a if a.starts_with("list=") => {
                let tracks = a[5..].split('+').map(|id| Track { id: id.into(), title: id.into(), ..Default::default() }).collect();
                app.apply(Action::PlayAll(tracks));
            }
            "queue=on" => app.jam.set_control(app.jam.control, true),
            "queue=off" => app.jam.set_control(app.jam.control, false),
            "order=added" => set_order(app, Order::Added),
            "order=listener" => set_order(app, Order::ByListener),
            "shuffle" => shuffle_once(app),
            "cap=unlimited" => app.jam.guest_waiting = GuestCap::UNLIMITED,
            a if a.starts_with("cap=") => {
                if let Ok(n) = a[4..].parse() {
                    app.jam.guest_waiting = GuestCap::songs(n);
                }
            }
            a if a.starts_with("add=") => {
                let track = crate::model::Track { id: a[4..].to_owned(), title: a[4..].to_owned(), artists: vec![], ..Default::default() };
                app.apply(Action::Enqueue(track));
            }
            a if a.starts_with("seek=") => {
                if let Ok(s) = a[5..].parse() {
                    app.apply(Action::Seek(s));
                }
            }
            _ => {}
        }
    }
}

/// Ask before connecting to an invitation, including links from another launch.
pub fn open_link(app: &mut App, code: String, server: Option<String>) {
    if let Some(code) = crate::jam::normalize_code(&code) {
        app.jam_invite = Some((code, server));
    }
}

pub(super) fn draw_invite(app: &mut App, ctx: &egui::Context) {
    if app.jam_invite.is_none() { return; }
    let id = egui::Id::unique("jam-invite");
    super::widgets::modal_extras(ctx, id);
    let modal = egui::Modal::new(id).frame(super::notes::surface()).backdrop_color(theme::shade(0.55)).show(ctx, |ui| {
        ui.set_width(400.0_f32.min(ctx.content_rect().width() - 48.0));
        egui::Frame::new().inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 22 }).show(ui, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(crate::tr!("jam-invite-prompt")).font(theme::bold(20.0)).color(theme::text())).wrap());
            ui.add_space(22.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let accept = super::widgets::pill(ui, crate::tr!("jam-invite-accept"), None, true).clicked();
                let decline = super::widgets::pill(ui, crate::tr!("jam-invite-decline"), None, false).clicked();
                (accept, decline)
            }).inner
        }).inner
    });
    let (accept, decline) = modal.inner;
    if accept {
        if let Some((code, server)) = app.jam_invite.take() {
            app.go(Page::Jam);
            join_on(app, &code, server);
        }
    } else if decline || modal.should_close() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.jam_invite = None;
    }
}

/// Every frame: handle what arrived, then (host) send changes or (guest) catch up.
pub fn tick(app: &mut App) {
    let Some(conn) = &app.jam.conn else { return };
    let mut events = Vec::new();
    while let Some(e) = conn.try_recv() {
        events.push(e);
    }
    for e in events {
        on_event(app, e);
    }
    if !app.jam.welcomed || app.jam.reconnecting {
        return;
    }
    if app.jam.is_host() {
        host_send(app);
    } else {
        guest_follow(app);
        collaboration::poll_list(app);
    }
}

/// No answer to an earlier local play, playlist page or radio should replace
/// the room's queue, including after a reconnect with a different role.
fn discard_local_requests(app: &mut App) {
    app.drop_pending_play();
    app.queue_pending.clear();
    app.radio_pending = None;
    app.smart_seed = None;
    app.queue.fill = None;
    forget_queue_actions(app);
}

fn on_event(app: &mut App, e: Event) {
    let s = &mut app.jam;
    match e {
        Event::Welcome { you, host, control, queue, members, party, edit, transfer, p2p_first, restore } => {
            s.transfer = transfer;
            s.p2p_first = p2p_first;
            s.party = party;
            s.revision = None;
            let rejoin = s.welcomed;
            let was_host = s.is_host();
            s.you = you;
            s.host = host;
            s.welcome_permissions(control, queue, edit);
            s.welcomed = true;
            s.reconnecting = false;
            s.error = None;
            if !rejoin && let Some(me) = members.iter().find(|m| m.id == s.you) {
                s.feed.join(me);
            }
            s.members = members;
            // Send our state straight away when hosting.
            s.sent_sig = 0;
            if rejoin && was_host && s.guest() {
                discard_local_requests(app);
            } else if rejoin && !was_host && s.is_host() {
                app.queue.drop_explicit();
                app.toast(crate::tr!("jam-became-host"));
            } else if !rejoin && s.created && s.is_host() && restore.is_none() {
                app.toast(crate::tr!("jam-started"));
            } else if !rejoin {
                // A reconnecting leader keeps the full local queue. A new leader
                // entering an empty room must never publish their private songs.
                if let Some(state) = restore {
                    s.guest_waiting = state.guest_waiting;
                    apply_state(app, *state, Instant::now());
                    app.queue.drop_explicit();
                }
                app.toast(crate::tr!("jam-joined"));
            }
        }
        Event::Members { host, members } => {
            let promoted = s.you != s.host && host == s.you;
            let changed = s.host != host;
            s.feed.members(&s.members, &members, changed.then_some(&host));
            if changed { s.feed.take_pending(); }
            s.host = host;
            s.members = members;
            if s.waiting_host() {
                s.revision = None;
                app.row_drag = None;
                cancel_list(app);
                return;
            }
            if changed {
                s.last = None;
                s.loaded = None;
                s.load_started = None;
                s.fade_wait = None;
                s.fading = None;
                s.revision = None;
                s.edit = false;
                app.row_drag = None;
                cancel_list(app);
                if !promoted {
                    discard_local_requests(app);
                }
            }
            if promoted {
                app.jam.sent_sig = 0;
                // The queue is ours now: hidden explicit songs leave it.
                app.queue.drop_explicit();
                app.toast(crate::tr!("jam-became-host"));
            }
        }
        Event::Control { on, queue, edit } => {
            s.edit = edit;
            s.control = on;
            s.queue = queue;
            if !s.can_edit() && s.guest() {
                app.row_drag = None;
                cancel_list(app);
            }
        }
        Event::State(state, at) => {
            if s.is_host() {
                return;
            }
            for action in &state.activity { s.feed.receive(&s.members, action); }
            // Kept if we become host, so the room's cap stays as it was.
            s.guest_waiting = state.guest_waiting;
            if s.revision != state.revision {
                app.row_drag = None;
            }
            s.revision.clone_from(&state.revision);
            apply_state(app, state, at);
        }
        Event::Tick(t, at) => {
            if s.is_host() {
                return;
            }
            app.jam.last = Some((t, at));
            sync(app);
        }
        Event::Req { from, name, cmd } => {
            log::info!("jam: {name} asks for a playback or queue change");
            s.feed.requester = Some(from.clone());
            host_request(app, from, name, cmd);
            app.jam.feed.requester = None;
        }
        Event::Notice(m) => {
            log::info!("jam: {m}");
            app.toast(m);
        }
        Event::Resync => {
            if s.is_host() {
                s.sent_sig = 0;
            }
        }
        Event::Direct(count) => s.direct = count,
        Event::Reconnecting => {
            s.direct = 0;
            s.reconnecting = true;
            s.feed.take_pending();
            app.row_drag = None;
            cancel_list(app);
        }
        Event::Closed(msg) => {
            let first = !s.welcomed;
            leave(app);
            if first {
                app.jam.error = Some(msg);
            } else {
                app.toast(msg);
            }
        }
    }
}

// ------------------------------------------------------------------------ host

fn window(index: usize, len: usize) -> std::ops::Range<usize> {
    index.saturating_sub(BEFORE).min(len)..index.saturating_add(AFTER).min(len)
}

fn identify_rows(rows: &mut [Entry]) {
    for entry in rows {
        if entry.occurrence_id().is_none() {
            entry.room_row = Some(uuid::Uuid::new_v4().to_string().into());
        }
    }
}

/// The part of the queue the room sees, the playing song's position, and a signature
/// of what would be sent: it runs every frame, so the state itself is only built
/// (`host_state`) when the signature changed.
fn host_tick(app: &App) -> (std::ops::Range<usize>, Tick, u64, u64) {
    let index = app.queue.index.unwrap_or(0);
    let range = window(index, app.queue.entries.len());
    let vid = app.current().map(|t| t.id.clone()).unwrap_or_default();
    let (pos, playing) = match app.resume_at {
        Some(at) => (at, false),
        // The audio thread may still be reporting the previous song's playhead.
        None if app.buffering && !app.audio.status.started(app.generation) => (Duration::ZERO, false),
        None => (app.audio.status.position(), app.playing()),
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for entry in &app.queue.entries[range.clone()] {
        entry.track.id.hash(&mut h);
        entry.jam.hash(&mut h);
        entry.room_row.hash(&mut h);
    }
    index.hash(&mut h);
    app.queue.entries.len().hash(&mut h);
    vid.hash(&mut h);
    let queue_sig = h.finish();
    playing.hash(&mut h);
    app.generation.hash(&mut h);
    app.jam.guest_waiting.hash(&mut h);
    (range, Tick { vid, pos: pos.as_millis() as u64, playing }, h.finish() | 1, queue_sig)
}

fn host_state(rows: &[Entry], index: usize, tick: &Tick, guest_waiting: GuestCap) -> RoomState {
    let queue = rows.iter().map(|e| e.track.clone()).collect();
    let by = rows.iter().filter_map(|e| Some((e.track.id.clone(), e.jam.as_ref()?.by.clone()?))).collect();
    let owner = rows.iter().filter_map(|e| Some((e.track.id.clone(), e.jam.as_ref()?.owner.clone()))).collect();
    let entries = if rows.iter().any(|e| e.jam.is_some()) {
        rows.iter().map(|e| e.jam.as_deref().cloned()).collect()
    } else {
        Vec::new()
    };
    let occurrences = rows.iter().map(|e| e.occurrence_id().map(str::to_owned)).collect::<Option<_>>().unwrap_or_default();
    RoomState { queue, index, by, owner, entries, occurrences, vid: tick.vid.clone(), pos: tick.pos, playing: tick.playing, guest_waiting, revision: None, activity: Vec::new() }
}

fn host_send(app: &mut App) {
    if app.jam.party {
        let range = window(app.queue.index.unwrap_or(0), app.queue.entries.len());
        identify_rows(&mut app.queue.entries[range]);
    }
    let (range, tick, sig, queue_sig) = host_tick(app);
    let now = Instant::now();
    if app.jam.conn.is_none() {
        return;
    }
    let state = (sig != app.jam.sent_sig).then(|| {
        let index = app.queue.index.unwrap_or(0) - range.start;
        host_state(app.queue.entries.get(range).unwrap_or_default(), index, &tick, app.jam.guest_waiting)
    });
    let s = &mut app.jam;
    let Some(conn) = &s.conn else { return };
    if let Some(mut state) = state {
        if s.party {
            if s.revision.is_none() || s.queue_sig != queue_sig {
                s.revision = Some(uuid::Uuid::new_v4().to_string());
                s.queue_sig = queue_sig;
            }
            state.revision.clone_from(&s.revision);
        } else {
            state.occurrences.clear();
        }
        log::info!(
            "jam: sending state ({} songs, {} KB, {} at {} ms, playing {})",
            state.queue.len(),
            serde_json::to_vec(&state).map_or(0, |v| v.len() / 1024),
            state.vid,
            state.pos,
            state.playing
        );
        state.activity = s.feed.take_pending();
        conn.send_state(state);
        s.sent_sig = sig;
        s.sent_from = app.queue.index.unwrap_or(0).saturating_sub(BEFORE);
        s.sent = Some((tick, now));
        return;
    }
    // A song still loading has no real position yet: send once it plays.
    if app.buffering {
        return;
    }
    let Some((sent, at)) = &s.sent else { return };
    // A seek: the position moved away from where it should be.
    let expected = sent.position_at(*at).as_millis() as u64;
    let jumped = expected.abs_diff(tick.pos) > MAX_DRIFT.as_millis() as u64;
    if jumped || (tick.playing && at.elapsed() >= TICK_EVERY) {
        log::debug!("jam: sending tick at {} ms", tick.pos);
        conn.send_tick(&tick, jumped);
        s.sent = Some((tick, now));
    }
}

/// The songs after the current one.
fn upcoming(app: &App) -> &[Entry] {
    let start = app.queue.index.map_or(0, |i| i + 1);
    app.queue.entries.get(start..).unwrap_or_default()
}

/// The cap, when `member` already has that many songs in `upcoming`: they can't add more.
fn cap_reached(upcoming: &[Entry], member: &str, cap: GuestCap) -> Option<u32> {
    cap.limit().filter(|&n| owned_count(upcoming, member) >= n as usize)
}

/// Songs in `entries` that `member` added.
fn owned_count(entries: &[Entry], member: &str) -> usize {
    entries.iter().filter(|e| e.jam.as_ref().is_some_and(|j| j.owner == member)).count()
}

fn host_request(app: &mut App, from: String, name: String, cmd: Cmd) {
    if !app.jam.is_host() {
        return;
    }
    if from != app.jam.you && !cmd.allowed(app.jam.control, app.jam.queue, app.jam.edit) {
        return;
    }
    if let Cmd::Add { track } | Cmd::Next { track } | Cmd::PlayNow { track } = &cmd {
        // The host's setting decides what the jam plays.
        if app.hide_explicit && track.explicit {
            if matches!(cmd, Cmd::PlayNow { .. }) && let Some(c) = &app.jam.conn {
                c.reject(&from, "unavailable");
            }
            app.toast(crate::tr!("jam-explicit-skipped", name = name.as_str()));
            return;
        }
        // Their app checks this too; two adds can cross the latest state, though.
        if from != app.jam.you && !cmd.is_control()
            && let Some(cap) = cap_reached(upcoming(app), &from, app.jam.guest_waiting)
        {
            log::info!("jam: {name} already has {cap} songs waiting");
            return;
        }
    }
    match cmd {
        Cmd::Add { track } | Cmd::Next { track } if track.id.is_empty() => {}
        Cmd::Add { track } => {
            app.jam.record(Activity::Add, &track.title);
            app.toast(crate::tr!("jam-guest-added", name = name.as_str(), title = track.title.as_str()));
            let entry = Entry::new(track, Some(QueueEntry::new(from, Some(name))));
            let Some(i) = app.queue.index else {
                app.queue.enqueue(entry);
                app.play_current();
                return;
            };
            // After the current song and the other songs people added, ahead of autoplay. In
            // By listener at the end, after their other songs, for the turns to place it.
            let mut at = if app.jam.order == Order::ByListener { app.queue.entries.len() } else { i + 1 };
            while app.queue.entries.get(at).is_some_and(|e| e.jam.is_some()) {
                at += 1;
            }
            app.queue.insert_at(at, entry);
            app.prefetch_next();
            reorder(app);
        }
        Cmd::Next { track } => {
            app.jam.record(Activity::Next, &track.title);
            app.toast(crate::tr!("jam-guest-queued-next", name = name.as_str(), title = track.title.as_str()));
            let jam = QueueEntry::new(from, Some(name));
            app.jam.next = Some(jam.id.clone());
            if app.queue.play_next(Entry::new(track, Some(jam))) {
                app.play_current();
            } else {
                app.prefetch_next();
            }
            reorder(app);
        }
        Cmd::PlayNow { track } => {
            app.jam.record(Activity::Pick, &track.title);
            app.toast(crate::tr!("jam-guest-playing", name = name.as_str(), title = track.title.as_str()));
            app.drop_pending_play();
            app.radio_pending = None;
            app.queue.play_now(Entry::new(track, Some(QueueEntry::new(from, Some(name)))));
            reorder(app);
            app.play_current();
        }
        Cmd::Edit { revision, edit } => collaboration::host_edit(app, from, name, revision, edit),
        Cmd::Playing { on } => {
            // Audio status can lag behind requests. Never turn two identical
            // pause/play commands into a toggle, even in the same frame.
            if app.current().is_none() {
                return;
            }
            if app.resume_at.is_some() {
                if on {
                    app.toggle();
                }
            } else if app.buffering && !app.audio.status.started(app.generation) {
                if !on {
                    app.jam.record(Activity::Pause, "");
                    app.stop_pending_audio();
                    app.resume_at = Some(Duration::ZERO);
                    app.resume_counts = true;
                }
            } else {
                if on != app.playing() { app.jam.record(if on { Activity::Resume } else { Activity::Pause }, ""); }
                app.audio.send(if on { AudioCmd::Resume } else { AudioCmd::Pause });
            }
        }
        Cmd::Toggle => app.toggle(),
        Cmd::Skip => app.next(),
        Cmd::Prev => app.prev(),
        Cmd::Seek { pos } => {
            let len = app.seek_length();
            if len > 0.0 {
                app.apply(Action::Seek((pos as f32 / 1000.0).min(len)));
            }
        }
        Cmd::Jump { index, revision } => {
            if let Some(revision) = revision && collaboration::current_window(app, &from, &revision).is_none_or(|r| index >= r.len()) {
                return;
            }
            if let Some(i) = jump_target(app.jam.sent_from, index, app.queue.entries.len()) {
                app.apply(Action::QueueJump(i));
            }
        }
    }
}

/// Songs the host adds have their own turn even if a guest queued the same song.
pub fn host_entry(app: &mut App, track: Track, next: bool) -> Entry {
    if !app.jam.is_host() || app.jam.you.is_empty() {
        return track.into();
    }
    let jam = QueueEntry::new(app.jam.you.clone(), None);
    if next {
        app.jam.next = Some(jam.id.clone());
    }
    Entry::new(track, Some(jam))
}

/// Host: the songs people queued, the host too, that haven't played yet, for `requeue`.
pub fn to_come(app: &App) -> Vec<Entry> {
    if app.jam.is_host() { app.queue.jam_to_come() } else { Vec::new() }
}

/// Host: a list played in the queue's place goes on after the songs people had queued,
/// which stay next, as they do for a song clicked (#774).
pub fn requeue(app: &mut App, queued: Vec<Entry>) {
    if queued.is_empty() {
        return;
    }
    app.queue.add_many(queued, true);
    reorder(app);
}

/// Host: keep the queue in `order` from now on. As added keeps the order it has. By
/// listener turns the player's Shuffle off (keeping the order), which would reshuffle
/// the playlist's next pages and, turned off, put back the order from before.
pub fn set_order(app: &mut App, order: Order) {
    app.jam.order = order;
    if order == Order::ByListener {
        app.queue.clear_shuffle();
    }
    reorder(app);
}

/// Host: the songs after the current one shuffled, once, the player's Shuffle off as for
/// By listener. New songs then go in as added (By listener would only put its turns back).
pub fn shuffle_once(app: &mut App) {
    if app.jam.guest() {
        return collaboration::edit(app, Edit::Shuffle);
    }
    app.jam.record(Activity::Edit, "");
    shuffle_upcoming(&mut app.queue);
    app.jam.order = Order::Added;
    app.jam.next = None;
    app.prefetch_next();
}

fn shuffle_upcoming(queue: &mut super::queue::Queue) {
    let from = queue.index.map_or(0, |i| i + 1).min(queue.entries.len());
    queue.sel.clear();
    let (done, rest) = queue.entries.split_at_mut(from);
    super::shuffle(rest, done, |e| &e.track);
    queue.clear_shuffle();
}

/// By listener: the songs after the current one, and after the latest Play next, put in
/// turns (`by_listener`) from the one after whoever added the song playing.
pub fn reorder(app: &mut App) {
    let (s, q) = (&mut app.jam, &mut app.queue);
    if s.order != Order::ByListener || !s.is_host() {
        return;
    }
    let mut from = q.index.map_or(0, |i| i + 1);
    let after = q.current_entry().and_then(|e| e.jam.as_ref()).map(|j| j.owner.as_str());
    if s.next.is_some() && s.next.as_deref() == q.entries.get(from).and_then(Entry::jam_id) {
        from += 1;
    } else {
        s.next = None;
    }
    let Some(rest) = q.entries.get(from..) else { return };
    let owners: Vec<Option<&str>> = rest.iter().map(|e| e.jam.as_ref().map(|j| j.owner.as_str())).collect();
    let listeners: Vec<&str> = s.members.iter().map(|m| m.id.as_str()).collect();
    let order = by_listener(&owners, &listeners, after);
    if order.iter().enumerate().all(|(i, &j)| i == j) {
        return;
    }
    // The songs to come come back in turns: nothing stays picked.
    q.sel.clear();
    let mut rest: Vec<Option<_>> = q.entries.drain(from..).map(Some).collect();
    q.entries.extend(order.into_iter().filter_map(|j| rest[j].take()));
    app.prefetch_next();
}

/// Host: a new queue replaced all or part of the old one.
pub fn queue_replaced(app: &mut App) {
    if app.jam.is_host() {
        forget_queue_actions(app);
    }
}

fn forget_queue_actions(app: &mut App) {
    app.jam.next = None;
    // An undo of the queue from before would bring back songs no one added now.
    if matches!(app.undo, Some(super::undo::Undo::Queue(_))) {
        app.undo = None;
    }
}

/// Host: the queue came back shuffled or not (a playlist's Shuffle, an undo). The player's
/// Shuffle is an order of the host's own, which By listener would undo, so then the order
/// goes back to As added; otherwise By listener puts it in turns again.
pub fn queue_came_back(app: &mut App) {
    if app.queue.shuffled() {
        app.jam.order = Order::Added;
    }
    reorder(app);
}

/// By listener's order for songs added by `owners` (member IDs; None for the playlist's
/// and autoplay's): one song from each listener in turn, each one's in the order they
/// were, skipping anyone with none left, then the songs no one added, as they were. The
/// turns go in `listeners`' order, from the one after `after` (whose song plays now);
/// people who left keep a turn, after them (by ID, so in the same order each time),
/// `after` too if they left.
/// Indexes into `owners`.
fn by_listener(owners: &[Option<&str>], listeners: &[&str], after: Option<&str>) -> Vec<usize> {
    let mut left: Vec<&str> = owners.iter().flatten().copied().chain(after).filter(|o| !listeners.contains(o)).collect();
    left.sort_unstable();
    left.dedup();
    let mut turns: Vec<&str> = listeners.to_vec();
    turns.extend(left);
    if let Some(p) = after.and_then(|a| turns.iter().position(|t| *t == a)) {
        turns.rotate_left(p + 1);
    }
    let mut songs = vec![std::collections::VecDeque::new(); turns.len()];
    let mut unowned = Vec::new();
    for (i, o) in owners.iter().enumerate() {
        match o.and_then(|o| turns.iter().position(|t| *t == o)) {
            Some(t) => songs[t].push_back(i),
            None => unowned.push(i),
        }
    }
    let mut out = Vec::with_capacity(owners.len());
    while out.len() + unowned.len() < owners.len() {
        out.extend(songs.iter_mut().filter_map(|s| s.pop_front()));
    }
    out.extend(unowned);
    out
}

/// Room for the cap's four chips; a longer "Unlimited" in some language widens the row itself.
const CAP_CHIPS_W: f32 = 300.0;

/// Host: how many songs each guest may have waiting (#775). The next state sent carries it.
fn guest_waiting_row(app: &mut App, ui: &mut Ui) {
    let unlimited = crate::tr!("jam-guest-waiting-unlimited");
    setting_row_wide(ui, crate::tr!("jam-guest-waiting"), Some(crate::tr!("jam-guest-waiting-desc")), CAP_CHIPS_W, |ui| {
        // Right to left: the row reads 5, 10, 20, Unlimited.
        for cap in [GuestCap::UNLIMITED, GuestCap::songs(20), GuestCap::songs(10), GuestCap::songs(5)] {
            let label = cap.limit().map_or_else(|| unlimited.to_owned(), |n| n.to_string());
            if super::widgets::chip(ui, &label, app.jam.guest_waiting == cap).clicked() {
                app.jam.guest_waiting = cap;
            }
        }
    });
}

/// Host, above the queue: how it's kept in order, and Shuffle once.
pub fn order_row(app: &mut App, ui: &mut Ui, pad: f32) {
    ui.horizontal(|ui| {
        ui.add_space(pad);
        let modes = [
            (Order::Added, crate::tr!("jam-order-added"), crate::tr!("jam-order-added-desc")),
            (Order::ByListener, crate::tr!("jam-order-by-listener"), crate::tr!("jam-order-by-listener-desc")),
        ];
        for (order, label, desc) in modes {
            if super::widgets::chip(ui, label, app.jam.order == order).on_hover_text(desc).clicked() {
                set_order(app, order);
            }
        }
        if super::widgets::icon_button(ui, icon::SHUFFLE, 14.0, crate::tr!("jam-shuffle-once"), false).clicked() {
            shuffle_once(app);
        }
    });
}

/// Where a guest's jump goes in the host's queue: `index` counts from the first song the
/// guests were sent (`sent_from`). None past the queue's end, including for an index too
/// large to add, which a guest's app can send as it likes.
fn jump_target(sent_from: usize, index: usize, len: usize) -> Option<usize> {
    sent_from.checked_add(index).filter(|&i| i < len)
}

// ----------------------------------------------------------------------- guest

fn apply_state(app: &mut App, state: RoomState, at: Instant) {
    let tick = Tick { vid: state.vid.clone(), pos: state.pos, playing: state.playing };
    app.queue_source = None;
    app.queue_list = None;
    app.queue.fill = None;
    // The host's queue, in the host's order.
    app.queue.clear_shuffle();
    // The host's rows replace the guest's: nothing of theirs stays picked.
    app.queue.sel.clear();
    app.play_pending = None;
    app.queue_pending.clear();
    if state.queue.is_empty() {
        app.queue.entries.clear();
        app.queue.index = None;
        app.jam.loaded = None;
        app.jam.load_started = None;
        app.stop_pending_audio();
        app.resume_at = None;
        app.jam.last = None;
        return;
    }
    let index = state.index.min(state.queue.len() - 1);
    // Two consecutive rows can play the same video. A new occurrence starts
    // a new decoder even if the previous one finished at the same video ID.
    if let Some(previous) = app.queue.current_entry().and_then(Entry::occurrence_id)
        && state.occurrences.get(index).is_some_and(|id| id != previous)
        && app.jam.loaded.as_deref() == Some(tick.vid.as_str())
    {
        app.jam.loaded = None;
        app.jam.reported = None;
    }
    app.queue.index = Some(index);
    app.queue.entries = room_entries(state);
    app.jam.last = Some((tick, at));
    sync(app);
}

fn room_entries(state: RoomState) -> Vec<Entry> {
    let RoomState { queue, entries, occurrences, by, owner, .. } = state;
    let mut entries = entries.into_iter();
    let mut occurrences = occurrences.into_iter();
    queue.into_iter().map(|track| {
        // Older hosts only provided one attribution per song.
        let jam = entries.next().unwrap_or_else(|| {
            let by = by.get(&track.id).cloned();
            let owner = owner.get(&track.id).cloned();
            (by.is_some() || owner.is_some()).then(|| QueueEntry::new(owner.unwrap_or_default(), by))
        });
        let mut entry = Entry::new(track, jam);
        entry.room_row = occurrences.next().filter(|_| entry.jam.is_none()).map(Into::into);
        entry
    }).collect()
}

/// Whether a guest crossfades into the room's next song: from a song that was ending,
/// which a host that crossfades leaves early, or from one the host skipped when skips
/// crossfade here too. `left` is how much of the guest's song was still to play.
fn fades_in(left: Option<Duration>, skips: bool) -> bool {
    skips || left.is_some_and(|l| l <= ENDING)
}

/// Get playback to where the host is.
fn sync(app: &mut App) {
    let Some((tick, at)) = app.jam.last.clone() else { return };
    if tick.vid.is_empty() {
        return;
    }
    // A tick can name a song before its state arrives: wait for the state then.
    if app.current_id() != Some(tick.vid.as_str()) {
        match app.queue.entries.iter().position(|e| e.track.id == tick.vid) {
            Some(i) => app.queue.index = Some(i),
            None => return,
        }
    }
    let target = tick.position_at(at);
    if app.jam.loaded.as_deref() != Some(tick.vid.as_str()) || app.resume_at.is_some() {
        // The room moved on while our song was still playing: crossfade into the next
        // one, as the host's app did. Joining or resuming cuts over.
        let fade = app.crossfade
            && app.jam.loaded.is_some()
            && app.resume_at.is_none()
            && !app.buffering
            && app.playing()
            && fades_in(app.audio.status.duration().map(|d| d.saturating_sub(app.audio.status.position())), app.crossfade_skips);
        if tick.playing {
            app.jam.fade_wait = None;
            // Opened a little ahead: by the time it starts, the host is there.
            let ahead = Duration::from_millis(app.jam.load_ms);
            // Joining a song counts as a play; catching up on the same one doesn't.
            let report = app.jam.reported.as_deref() != Some(tick.vid.as_str());
            app.jam.reported = Some(tick.vid.clone());
            app.jam.loaded = Some(tick.vid.clone());
            app.jam.load_started = Some(Instant::now());
            app.jam.fading = fade.then(|| Instant::now() + Duration::from_secs(app.crossfade_secs as u64));
            let was = std::mem::replace(&mut app.handoff, fade);
            app.play_current_at(target + ahead, report);
            app.handoff = was;
        } else if fade && app.jam.fade_wait.get_or_insert_with(Instant::now).elapsed() < FADE_WAIT {
            // The host's next song is still loading: ours plays on until it starts, as
            // the host's does, to be faded out of then.
        } else if app.jam.loaded.as_deref() != Some(tick.vid.as_str()) || app.resume_at != Some(target) {
            app.jam.fade_wait = None;
            app.jam.fading = None;
            // Paused: show the song at the host's position without loading it.
            app.stop_pending_audio();
            app.jam.load_started = None;
            app.jam.loaded = None;
            app.resume_at = Some(target);
            app.audio.status.position_ms.store(target.as_millis() as u64, Ordering::Relaxed);
            app.audio.status.duration_ms.store(app.current().and_then(|t| t.duration).map_or(0, |d| d as u64 * 1000), Ordering::Relaxed);
            app.request_art();
            if let Some(t) = app.current().cloned() {
                app.show_in_media(&t);
            }
        }
        return;
    }
    app.jam.fade_wait = None;
    if app.buffering {
        return;
    }
    if tick.playing != app.playing() {
        app.audio.send(if tick.playing { AudioCmd::Resume } else { AudioCmd::Pause });
    }
    let pos = app.audio.status.position_smooth();
    let off = pos.as_millis() as i64 - target.as_millis() as i64;
    log::debug!("jam: {off:+} ms from the host (at {} ms, host {} ms)", pos.as_millis(), target.as_millis());
    // A seek ends a crossfade: until ours is over, only a host that went elsewhere in
    // the song is followed. `guest_follow` lines up once it's done.
    let fading = app.jam.fading.is_some_and(|until| Instant::now() < until);
    let most = if fading { FADE_DRIFT } else { MAX_DRIFT };
    if off.unsigned_abs() > most.as_millis() as u64 {
        log::info!("jam: {off:+} ms from the host, seeking");
        app.audio.send(if tick.playing { AudioCmd::SeekLive { pos: target, at: Instant::now() } } else { AudioCmd::Seek(target) });
    }
}

fn guest_follow(app: &mut App) {
    // The host's next song never started: stop waiting to fade into it.
    if app.jam.fade_wait.is_some_and(|t| t.elapsed() >= FADE_WAIT) {
        sync(app);
    }
    // Faded in: line up with the host, which a seek during the crossfade would have cut.
    if app.jam.fading.is_some_and(|until| Instant::now() >= until) {
        app.jam.fading = None;
        sync(app);
    }
    // A song we started for the room just began: learn how long that took, and
    // line up with the host.
    if let Some(t) = app.jam.load_started
        && !app.buffering
        && app.playing()
    {
        app.jam.load_started = None;
        let took = t.elapsed().as_millis() as u64;
        app.jam.load_ms = ((app.jam.load_ms + took.min(8000)) / 2).max(200);
        if let Some((tick, at)) = &app.jam.last {
            let off = app.audio.status.position().as_millis() as i64 - tick.position_at(*at).as_millis() as i64;
            log::info!("jam: song started after {took} ms, {off:+} ms from the host");
        }
        sync(app);
    }
}

pub(super) fn media_playing(app: &mut App, on: bool) {
    if app.jam.party && app.jam.revision.is_some() {
        request(app, Cmd::Playing { on });
    } else if on != app.playing() {
        request(app, Cmd::Toggle);
    }
}

/// Ask the host to do something (as a guest).
pub fn request(app: &mut App, cmd: Cmd) {
    if app.jam.reconnecting || app.jam.waiting_host() {
        app.toast(crate::tr!("jam-reconnecting"));
        return;
    }
    let cmd = match cmd {
        Cmd::Toggle if app.jam.party && app.jam.revision.is_some() => {
            // A guest may still be buffering while the host is already playing.
            let playing = app.jam.last.as_ref().is_some_and(|(tick, _)| tick.playing);
            Cmd::Playing { on: !playing }
        }
        cmd => cmd,
    };
    if cmd.is_control() && !app.jam.control {
        app.toast(crate::tr!("jam-host-only-playback"));
        return;
    }
    if !cmd.allowed(app.jam.control, app.jam.queue, app.jam.edit) {
        app.toast(crate::tr!("jam-adding-off"));
        return;
    }
    if let Cmd::Add { track } | Cmd::Next { track } | Cmd::PlayNow { track } = &cmd
        && app.explicit_hidden(track)
    {
        return;
    }
    if !cmd.is_control()
        && let Some(cap) = cap_reached(upcoming(app), &app.jam.you, app.jam.guest_waiting)
    {
        log::info!("jam: {cap} songs already waiting");
        app.toast(crate::tr!("jam-queue-limit", count = cap));
        return;
    }
    match &cmd {
        Cmd::Add { .. } => app.toast(crate::tr!("jam-added")),
        Cmd::Next { .. } => app.toast(crate::tr!("jam-next")),
        _ => {}
    }
    if let Some(c) = &app.jam.conn && !c.request(cmd) {
        app.toast(crate::tr!("jam-list-large"));
    }
}

/// A guest's action: things that would change the room's playback go to the host
/// instead. Returns the action if it should run locally.
pub fn guest_action(app: &mut App, a: Action) -> Option<Action> {
    match a {
        Action::Play(tracks, i) | Action::PlayFound(tracks, i) | Action::PlayOffline(tracks, i) => {
            if let Some(t) = tracks.into_iter().nth(i) {
                if app.current_id() == Some(t.id.as_str()) {
                    request(app, Cmd::Toggle);
                } else {
                    collaboration::pick(app, t);
                }
            }
        }
        Action::Open(Target::Song(t)) => collaboration::pick(app, t),
        Action::Radio(t) | Action::Mix(t, _) | Action::Enqueue(t) | Action::QueueInsert { track: t, .. } => request(app, Cmd::Add { track: t }),
        Action::PlayNext(t) => request(app, Cmd::Next { track: t }),
        Action::PlayCollection(target, shuffle) => collaboration::load(app, target, collaboration::Placement::Replace(shuffle)),
        Action::QueueCollection(target, next) => collaboration::load(app, target, collaboration::Placement::Add(next)),
        Action::Shuffle(tracks) => collaboration::propose(app, tracks, collaboration::Placement::Replace(true)),
        Action::PlayAll(tracks) => collaboration::propose(app, tracks, collaboration::Placement::Replace(false)),
        Action::QueueJump(index) => request(app, Cmd::Jump { index, revision: app.jam.revision.clone() }),
        Action::QueueRemove(i) => collaboration::edit(app, Edit::Remove { rows: vec![i] }),
        Action::QueueRemoveMany(rows) => collaboration::edit(app, Edit::Remove { rows }),
        Action::QueueNext(from) => collaboration::edit(app, Edit::Move { from, gap: app.queue.index.map_or(0, |i| i + 1) }),
        Action::QueueClear => collaboration::edit(app, Edit::Clear),
        Action::QueueMove { from, gap, id, entry } => {
            if app.queue.entries.get(from).is_some_and(|e| e.track.id == id && e.occurrence_id() == entry.as_deref()) {
                collaboration::edit(app, Edit::Move { from, gap });
            }
        }
        Action::Seek(secs) => request(app, Cmd::Seek { pos: (secs.max(0.0) * 1000.0) as u64 }),
        Action::TogglePlay => request(app, Cmd::Toggle),
        a => return Some(a),
    }
    None
}

// ------------------------------------------------------------------------ page

pub fn page(app: &mut App, ui: &mut Ui) {
    let avail = ui.available_width();
    let w = avail.min(720.0);
    ui.horizontal(|ui| {
        ui.add_space(((avail - w) / 2.0).max(0.0));
        ui.vertical(|ui| {
            ui.set_width(w);
            page_title(ui, crate::tr!("nav-listen-together"));
            if app.jam.active() {
                room(app, ui);
            } else {
                lobby(app, ui);
            }
        });
    });
}

fn dim(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::regular(13.5)).color(theme::text_dim()));
}

fn lobby(app: &mut App, ui: &mut Ui) {
    dim(ui, crate::tr!("jam-intro"));
    section_label(ui, crate::tr!("jam-start"), None);
    settings_card(ui, |ui| {
        let hint = app.account_name.clone().unwrap_or_else(|| crate::tr!("jam-guest").to_owned());
        setting_row(ui, crate::tr!("jam-name"), Some(crate::tr!("jam-name-desc")), |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(200.0, 36.0), Sense::hover());
            ui.painter().rect_filled(rect, theme::corner(10.0), theme::glass(0.08));
            let inner = rect.shrink2(vec2(12.0, 4.0));
            ui.put(
                inner,
                egui::TextEdit::singleline(&mut app.jam.name)
                    .hint_text(RichText::new(hint).color(theme::text_faint()))
                    .font(theme::regular(14.0))
                    .char_limit(32)
                    .frame(egui::Frame::NONE)
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(inner.width()),
            );
        });
        divider(ui);
        super::pages::jam_server(app, ui);
        divider(ui);
        ui.add_space(10.0);
        dim(ui, crate::tr!("jam-direct-desc"));
        ui.add_space(10.0);
        divider(ui);
        setting_row(ui, crate::tr!("jam-host-session"), Some(crate::tr!("jam-host-desc")), |ui| {
            if pill(ui, crate::tr!("jam-start-button"), Some(icon::USERS), true).clicked() {
                start(app);
            }
        });
    });
    section_label(ui, crate::tr!("jam-join-session"), None);
    settings_card(ui, |ui| {
        ui.add_space(12.0);
        dim(ui, crate::tr!("jam-join-desc"));
        ui.add_space(10.0);
        let mut join_now = false;
        // Button on the right edge, the field filling the rest, both one height.
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 42.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            join_now |= pill(ui, crate::tr!("jam-join-button"), None, true).clicked();
            ui.add_space(10.0);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
            ui.painter().rect_filled(rect, theme::corner(10.0), theme::glass(0.08));
            let inner = rect.shrink2(vec2(14.0, 4.0));
            let edit = ui.put(
                inner,
                egui::TextEdit::singleline(&mut app.jam.code_input)
                    .hint_text(RichText::new("ABC234").color(theme::text_faint()))
                    .font(theme::semibold(16.0))
                    .frame(egui::Frame::NONE)
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(inner.width()),
            );
            if edit.changed() {
                app.jam.error = None;
            }
            join_now |= edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
        if join_now {
            let code = app.jam.code_input.clone();
            join(app, &code);
        }
        if let Some(e) = &app.jam.error {
            ui.add_space(8.0);
            ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
        }
        ui.add_space(14.0);
    });
}

fn room(app: &mut App, ui: &mut Ui) {
    let code = app.jam.conn.as_ref().map(|c| c.code.clone()).unwrap_or_default();
    let host = app.jam.is_host();
    let status = if !app.jam.welcomed {
        Some(crate::tr!("jam-connecting"))
    } else if app.jam.reconnecting || app.jam.waiting_host() {
        Some(crate::tr!("jam-reconnecting"))
    } else {
        None
    };
    settings_card(ui, |ui| {
        ui.add_space(16.0);
        dim(ui, if host { crate::tr!("jam-share-code") } else { crate::tr!("jam-you-joined") });
        ui.add_space(6.0);
        let spaced: String = code.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
        ui.label(RichText::new(spaced).font(theme::bold(40.0)).color(theme::text()));
        if let Some(s) = status {
            ui.horizontal(|ui| {
                super::widgets::loader(ui);
                dim(ui, s);
            });
        } else if app.jam.members.len() > 1 {
            if app.jam.direct == 0 {
                dim(ui, crate::tr!("jam-relay"));
            } else {
                dim(ui, &crate::tr!("jam-direct-count", count = app.jam.direct));
            }
        }
        if status.is_none() && host && app.jam.p2p_first && app.jam.members.len() == 1 {
            dim(ui, crate::tr!("jam-no-guests-expiry"));
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if pill(ui, crate::tr!("ui-copy-link"), Some(icon::LINK), true).clicked() {
                app.share_pending = Some(crate::jam::share_link(app.jam.server.as_deref().unwrap_or_else(|| app.jam_server.effective()), &code));
                app.toast(crate::tr!("status-link-copied"));
            }
            ui.add_space(8.0);
            if pill(ui, crate::tr!("jam-copy-code"), Some(icon::COPY), false).clicked() {
                app.share_pending = Some(code.clone());
                app.toast(crate::tr!("jam-code-copied"));
            }
        });
        ui.add_space(16.0);
    });

    section_label(ui, crate::tr!("settings-playback"), None);
    settings_card(ui, |ui| {
        if host {
            let (mut queue, mut on) = (app.jam.queue, app.jam.control);
            setting_row(ui, crate::tr!("jam-allow-add"), Some(crate::tr!("jam-allow-add-desc")), |ui| {
                if toggle(ui, &mut queue, crate::tr!("jam-allow-add")).changed() {
                    app.jam.set_control(on, queue);
                }
            });
            divider(ui);
            if app.jam.queue {
                guest_waiting_row(app, ui);
                divider(ui);
            }
            let desc = if app.jam.party && queue { crate::tr!("jam-control-party-desc") } else { crate::tr!("jam-allow-control-desc") };
            setting_row(ui, crate::tr!("jam-allow-control"), Some(desc), |ui| {
                if toggle(ui, &mut on, crate::tr!("jam-allow-control")).changed() {
                    app.jam.set_control(on, queue);
                }
            });
            if app.jam.party {
                divider(ui);
                let mut edit = app.jam.edit;
                setting_row(ui, crate::tr!("jam-allow-edit"), Some(crate::tr!("jam-allow-edit-desc")), |ui| {
                    if toggle(ui, &mut edit, crate::tr!("jam-allow-edit")).changed() {
                        app.jam.edit = edit;
                        app.jam.set_control(edit || on, edit || queue);
                    }
                });
            }
        } else {
            let desc = match (app.jam.queue, app.jam.control) {
                _ if app.jam.can_edit() => crate::tr!("jam-guest-edit"),
                _ if app.jam.can_play_now() => crate::tr!("jam-guest-play-now"),
                (true, true) => crate::tr!("jam-guest-can-do-both"),
                (true, false) => crate::tr!("jam-guest-can-add"),
                (false, true) => crate::tr!("jam-guest-can-control"),
                (false, false) => crate::tr!("jam-host-controls"),
            };
            setting_row(ui, crate::tr!("jam-follow-host"), Some(desc), |_| {});
        }
        divider(ui);
        let (title, desc, label) = if host {
            (crate::tr!("jam-end"), crate::tr!("jam-end-desc"), crate::tr!("jam-end-button"))
        } else {
            (crate::tr!("jam-leave"), crate::tr!("jam-leave-desc"), crate::tr!("jam-leave-button"))
        };
        setting_row(ui, title, Some(desc), |ui| {
            if pill(ui, label, Some(icon::LOG_OUT), false).clicked() {
                leave(app);
            }
        });
    });

    let n = app.jam.members.len();
    section_label(ui, crate::tr!("jam-people"), Some(&crate::tr!("jam-listening-count", count = n)));
    settings_card(ui, |ui| {
        ui.add_space(6.0);
        for m in &app.jam.members {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            let is_host = m.id == app.jam.host;
            icon_at(ui, pos2(rect.left() + 12.0, rect.center().y), if is_host { icon::CROWN } else { icon::HEADPHONES }, 17.0, if is_host { app.accent } else { theme::text_dim() });
            let name = if m.id == app.jam.you { crate::tr!("jam-yourself", name = m.name.as_str()) } else { m.name.clone() };
            let mut end = rect.right() - 4.0;
            if is_host {
                end = ui.painter().text(pos2(end, rect.center().y), Align2::RIGHT_CENTER, crate::tr!("jam-host"), theme::regular(12.5), theme::text_dim()).left();
            } else if host && app.jam.transfer && status.is_none() {
                let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
                let button = super::widgets::chip(&mut row, crate::tr!("jam-transfer"), false);
                end = button.rect.left();
                if button.clicked() {
                    app.dialog = Some(super::Dialog::TransferJam(m.clone()));
                }
            }
            let start = pos2(rect.left() + 34.0, rect.center().y - 9.0);
            super::widgets::text_at(ui, start, &name, theme::semibold(14.5), theme::text(), (end - start.x - 8.0).max(0.0));
        }
        ui.add_space(6.0);
    });
    app.jam.feed.show(ui);
}

#[test]
fn only_the_old_default_relay_is_migrated() {
    use crate::jam::{SERVER, SECONDARY_SERVER};
    for value in [None, Some("wss://jam.axurion.co"), Some("https://JAM.axurion.co/"), Some(SERVER)] {
        let setting = ServerSetting::load(value.map(str::to_owned));
        assert_eq!(setting.saved, "wss://jam.groova.cc");
        assert!(!setting.custom);
    }
    let secondary = ServerSetting::load(Some(SECONDARY_SERVER.into()));
    assert_eq!(secondary.saved, "wss://jam-2.axurion.co");
    assert!(!secondary.custom);
    let custom = ServerSetting::load(Some("wss://jam.axurion.co:8443".into()));
    assert_eq!(custom.saved, "wss://jam.axurion.co:8443");
    assert!(custom.custom);
}

#[cfg(test)]
mod order_tests {
    use super::{Entry, GuestCap, QueueEntry, RoomState, Tick, Track, by_listener, host_state, owned_count, room_entries};

    #[test]
    fn moving_and_playing_a_duplicate_only_changes_its_own_listener_count() {
        let mut queue = super::super::queue::Queue::new(super::super::queue::Repeat::Off);
        let song = Track { id: "same-song".into(), ..Default::default() };
        queue.enqueue(song.clone());
        for (owner, name) in [("a", "Alice"), ("b", "Bob")] {
            queue.enqueue(Entry::new(song.clone(), Some(QueueEntry::new(owner.into(), Some(name.into())))));
        }
        queue.enqueue(song);
        assert!(queue.move_track(2, 1));
        assert_eq!(owned_count(&queue.entries[1..], "a"), 1);
        assert_eq!(owned_count(&queue.entries[1..], "b"), 1);
        assert!(queue.advance());
        assert_eq!(queue.current_entry().and_then(|e| e.jam.as_ref()).unwrap().by.as_deref(), Some("Bob"));
        assert_eq!(queue.entries[2].jam.as_ref().unwrap().by.as_deref(), Some("Alice"));
        assert_eq!(owned_count(&queue.entries[2..], "a"), 1);
        assert_eq!(owned_count(&queue.entries[2..], "b"), 0);
        assert!(queue.entries[3].jam.is_none());
    }

    #[test]
    fn base_rows_keep_distinct_ids_across_a_move_and_promotion_without_becoming_requests() {
        let song = Track { id: "dQw4w9WgXcQ".into(), ..Default::default() };
        let mut rows = vec![Entry::from(song.clone()), Entry::from(song.clone())];
        super::identify_rows(&mut rows);
        let tick = Tick { vid: song.id, pos: 0, playing: true };
        let state = host_state(&rows, 0, &tick, GuestCap::default());
        let mut ids = state.occurrences.clone();
        assert_ne!(ids[0], ids[1]);
        let mut promoted = room_entries(state);
        promoted.swap(0, 1);
        super::identify_rows(&mut promoted);
        ids.reverse();
        assert_eq!(host_state(&promoted, 1, &tick, GuestCap::default()).occurrences, ids);
        assert!(promoted.iter().all(|e| e.jam.is_none()));
    }

    #[test]
    fn room_state_keeps_each_occurrence_and_reads_legacy_hosts() {
        let song = Track { id: "dQw4w9WgXcQ".into(), ..Default::default() };
        let a = QueueEntry::new("a".into(), Some("Alice".into()));
        let b = QueueEntry::new("b".into(), Some("Bob".into()));
        let entries = [
            Entry::new(song.clone(), Some(a.clone())),
            Entry::from(song.clone()),
            Entry::new(song.clone(), Some(b.clone())),
        ];
        let tick = Tick { vid: song.id.clone(), pos: 0, playing: true };
        let state = host_state(&entries, 0, &tick, GuestCap::default());
        assert_eq!(state.queue, vec![song; 3]);
        let wire = serde_json::to_vec(&state).unwrap();
        let queue = room_entries(serde_json::from_slice(&wire).unwrap());
        assert_eq!(queue[0].jam.as_deref(), Some(&a));
        assert!(queue[1].jam.is_none());
        assert_eq!(queue[2].jam.as_deref(), Some(&b));
        assert_ne!(a.id, b.id);

        let legacy = RoomState { entries: vec![], ..state };
        let wire = serde_json::to_vec(&legacy).unwrap();
        let queue = room_entries(serde_json::from_slice(&wire).unwrap());
        assert!(queue.iter().all(|e| e.jam.as_ref().is_some_and(|j| j.owner == "b" && j.by.as_deref() == Some("Bob"))));
    }

    /// The owners in By listener's order.
    fn turns<'a>(owners: &[Option<&'a str>], listeners: &[&str], after: Option<&str>) -> Vec<Option<&'a str>> {
        by_listener(owners, listeners, after).into_iter().map(|i| owners[i]).collect()
    }

    #[test]
    fn listeners_take_turns_and_those_out_of_songs_are_skipped() {
        let (a, b, c) = (Some("a"), Some("b"), Some("c"));
        assert_eq!(turns(&[a, a, a, b, c, c], &["a", "b", "c"], None), [a, b, c, a, c, a]);
        // Each one's songs stay in their order.
        assert_eq!(by_listener(&[a, a, b, a], &["a", "b"], None), [0, 2, 1, 3]);
    }

    #[test]
    fn turns_start_after_whoever_added_the_song_playing() {
        let (a, b, c) = (Some("a"), Some("b"), Some("c"));
        assert_eq!(turns(&[a, b, c], &["a", "b", "c"], Some("a")), [b, c, a]);
        // Also when they have nothing waiting.
        assert_eq!(turns(&[a, c], &["a", "b", "c"], Some("b")), [c, a]);
        // Someone who left, with nothing waiting: from the one after them.
        assert_eq!(turns(&[b, a], &["a", "b"], Some("x")), [a, b]);
        let y = Some("y");
        assert_eq!(turns(&[y, a, b], &["a", "b"], Some("x")), [y, a, b]);
    }

    #[test]
    fn songs_no_one_added_go_after_in_their_order() {
        let (a, b) = (Some("a"), Some("b"));
        assert_eq!(by_listener(&[None, a, None, a, b, None], &["a", "b"], None), [1, 4, 3, 0, 2, 5]);
        assert_eq!(by_listener(&[None, None], &["a"], None), [0, 1]);
        assert!(by_listener(&[], &["a"], None).is_empty());
    }

    #[test]
    fn someone_who_left_keeps_a_turn_after_those_here() {
        let (a, b, gone) = (Some("a"), Some("b"), Some("gone"));
        assert_eq!(turns(&[gone, gone, a, b], &["a", "b"], None), [a, b, gone, gone]);
        // Those who left go by ID, however their songs are placed now.
        let (x, y) = (Some("x"), Some("y"));
        assert_eq!(turns(&[y, x, a], &["a", "b"], None), [a, x, y]);
        assert_eq!(turns(&[x, y, a], &["a", "b"], None), [a, x, y]);
        assert_eq!(turns(&[y, a, x], &["a", "b"], Some("x")), [y, a, x]);
    }
}

#[cfg(test)]
mod cap_tests {
    use super::{Entry, GuestCap, QueueEntry, RoomState, Tick, Track, cap_reached, host_state};

    fn read(extra: &str) -> RoomState {
        serde_json::from_str(&format!(r#"{{"queue":[],"index":0,"vid":"","pos":0,"playing":false{extra}}}"#)).unwrap()
    }

    #[test]
    fn the_cap_reads_as_five_from_older_hosts_and_null_as_unlimited() {
        assert_eq!(read("").guest_waiting, GuestCap::songs(5));
        assert_eq!(read(r#","guest_waiting":null"#).guest_waiting, GuestCap::UNLIMITED);
        assert_eq!(read(r#","guest_waiting":20"#).guest_waiting, GuestCap::songs(20));
    }

    #[test]
    fn the_hosts_cap_reaches_guests_including_unlimited() {
        let tick = Tick { vid: "dQw4w9WgXcQ".into(), pos: 0, playing: true };
        for cap in [GuestCap::songs(5), GuestCap::songs(20), GuestCap::UNLIMITED] {
            let wire = serde_json::to_string(&host_state(&[], 0, &tick, cap)).unwrap();
            assert_eq!(serde_json::from_str::<RoomState>(&wire).unwrap().guest_waiting, cap, "{wire}");
        }
    }

    /// Upcoming songs: `n` that `guest` added, one someone else added, one nobody added.
    fn queued(n: usize) -> Vec<Entry> {
        let song = Track { id: "dQw4w9WgXcQ".into(), ..Default::default() };
        let added = |owner: &str| Entry::new(song.clone(), Some(QueueEntry::new(owner.into(), None)));
        std::iter::repeat_with(|| added("guest")).take(n).chain([added("other"), Entry::from(song.clone())]).collect()
    }

    #[test]
    fn a_guest_adds_until_their_waiting_songs_reach_the_hosts_cap() {
        let five = GuestCap::songs(5);
        let ten = GuestCap::songs(10);
        assert_eq!(cap_reached(&queued(4), "guest", five), None);
        assert_eq!(cap_reached(&queued(5), "guest", five), Some(5));
        assert_eq!(cap_reached(&queued(5), "guest", ten), None);
        assert_eq!(cap_reached(&queued(9), "guest", ten), None);
        assert_eq!(cap_reached(&queued(10), "guest", ten), Some(10));
        // Only their own songs count.
        assert_eq!(cap_reached(&queued(5), "other", five), None);
    }

    #[test]
    fn unlimited_never_refuses_and_a_lower_cap_waits_for_songs_to_play() {
        assert_eq!(cap_reached(&queued(100), "guest", GuestCap::UNLIMITED), None);
        // The cap went from 20 to 5 with 12 waiting: no more until they're under 5.
        assert_eq!(cap_reached(&queued(12), "guest", GuestCap::songs(5)), Some(5));
    }
}

#[cfg(test)]
mod fade_tests {
    use std::time::Duration;

    #[test]
    fn a_guest_fades_out_of_an_ending_song_but_not_a_skipped_one() {
        let left = |s| Some(Duration::from_secs(s));
        assert!(super::fades_in(left(5), false));
        assert!(super::fades_in(left(12), false));
        assert!(!super::fades_in(left(90), false));
        assert!(!super::fades_in(None, false));
        assert!(super::fades_in(left(90), true));
    }
}

#[cfg(test)]
mod jump_tests {
    #[test]
    fn a_jump_lands_in_the_queue_or_nowhere() {
        assert_eq!(super::jump_target(3, 2, 10), Some(5));
        assert_eq!(super::jump_target(3, 7, 10), None);
        assert_eq!(super::jump_target(3, usize::MAX, 10), None);
    }
}

#[cfg(test)]
mod leave_tests {
    use super::*;
    use serde_json::{Value, json};

    fn connected(created: bool, welcomed: bool, host: &str) -> (Session, impl FnMut() -> Vec<Value>) {
        let (conn, commands) = Jam::test_connection();
        (Session { conn: Some(conn), created, welcomed, you: "me".into(), host: host.into(), ..Default::default() }, commands)
    }

    #[test]
    fn new_rooms_allow_guest_control_and_unlimited_songs() {
        for party in [true, false] {
            let (mut s, mut commands) = connected(true, false, "me");
            s.party = party;
            s.welcome_permissions(false, true, false);
            assert!(s.control && s.queue);
            assert_eq!(s.edit, party);
            assert_eq!(s.guest_waiting, GuestCap::UNLIMITED);
            assert_eq!(commands(), [json!({"t":"control", "on":true, "queue":true, "edit":party})]);

            s.welcomed = true;
            s.set_control(false, true);
            s.guest_waiting = GuestCap::songs(10);
            assert_eq!(commands(), [json!({"t":"control", "on":false, "queue":true, "edit":false})]);
            s.welcome_permissions(false, true, false);
            assert!(!s.control && !s.edit && s.queue);
            assert_eq!(s.guest_waiting, GuestCap::songs(10));
            assert!(commands().is_empty());
        }
    }

    #[test]
    fn joining_or_recovering_a_room_never_publishes_creation_defaults() {
        for (created, retry, host) in [(false, false, "other"), (false, false, "me"), (true, true, "me"), (true, true, "other")] {
            let (mut s, mut commands) = connected(created, false, host);
            s.party = true;
            s.reconnecting = retry;
            s.welcome_permissions(true, false, false);
            assert!(s.control && !s.queue && !s.edit);
            assert_eq!(s.guest_waiting, GuestCap::songs(5));
            assert!(commands().is_empty());
        }
    }

    #[test]
    fn guest_edits_require_both_a_capable_relay_and_a_current_host_snapshot() {
        let (mut s, _) = connected(false, true, "other");
        s.control = true;
        s.queue = true;
        s.edit = true;
        assert!(!s.can_play_now());
        s.party = true;
        assert!(!s.can_edit());
        s.revision = Some(uuid::Uuid::new_v4().to_string());
        assert!(s.can_edit());
        s.edit = false;
        assert!(s.can_play_now());
        assert!(!s.can_edit());
        s.reconnecting = true;
        assert!(!s.can_play_now());
    }

    #[test]
    fn transfer_requires_a_live_member_and_current_host() {
        let (mut session, mut commands) = connected(true, true, "me");
        session.members = serde_json::from_value(json!([{"id":"other", "name":"Guest"}])).unwrap();
        session.transfer_to("other");
        session.transfer = true;
        session.transfer_to("gone");
        session.reconnecting = true;
        session.transfer_to("other");
        assert!(commands().is_empty());
        session.reconnecting = false;
        session.transfer_to("other");
        assert_eq!(commands(), vec![json!({"t":"transfer", "to":"other"})]);
        session.host = "other".into();
        session.transfer_to("other");
        assert!(commands().is_empty());
        session.members.clear();
        assert!(session.waiting_host());
    }

    #[test]
    fn a_host_ends_the_room_before_leaving_including_after_promotion() {
        for created in [false, true] {
            let (mut session, mut commands) = connected(created, true, "me");
            session.leave();
            let commands = commands();
            assert!(!session.active());
            assert_eq!(commands.first(), Some(&json!({ "t": "end" })));
            assert!(commands.len() > 1);
            assert!(commands[1..].iter().all(|m| m == &json!({ "t": "bye" })));
        }
    }

    #[test]
    fn a_guest_only_leaves_even_if_they_originally_created_the_room() {
        for created in [false, true] {
            let (mut session, mut commands) = connected(created, true, "other");
            session.leave();
            let commands = commands();
            assert!(!session.active());
            assert!(!commands.is_empty());
            assert!(commands.iter().all(|m| m == &json!({ "t": "bye" })));
        }
    }

    #[test]
    fn leaving_before_welcome_uses_the_created_role() {
        for created in [false, true] {
            let (mut session, mut commands) = connected(created, false, "");
            session.leave();
            let commands = commands();
            assert_eq!(commands.iter().any(|m| m["t"] == "end"), created);
            assert_eq!(commands.last(), Some(&json!({ "t": "bye" })));
        }
    }

    #[test]
    fn leaving_an_inactive_session_does_not_send_more_commands() {
        let (mut session, mut commands) = connected(true, true, "me");
        session.leave();
        assert!(!commands().is_empty());
        session.leave();
        assert!(commands().is_empty());
        Session::default().leave();
    }

    #[test]
    fn dropping_a_connection_does_not_end_the_room() {
        let (session, mut commands) = connected(true, true, "me");
        drop(session);
        assert_eq!(commands(), vec![json!({ "t": "bye" })]);
    }
}
