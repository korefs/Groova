//! Read-only chat on the host. Only resolved songs and their public credits enter the Jam.
use super::{App, Track, Ui, add_request, dim, owned_count, pill, reorder, upcoming};
use crate::{link, ytm};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, PartialEq)]
enum Command {
    Song(String),
    Cancel,
    Vote,
}

#[derive(Debug)]
struct Request {
    user: String,
    command: Command,
    staff: bool,
    sub: bool,
}

fn channel(input: &str) -> Option<String> {
    let name = input.trim().trim_start_matches('@');
    ((1..=25).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then(|| name.to_ascii_lowercase())
}

fn parse(line: &str, room: &str) -> Option<Request> {
    let (tags, rest) = line.strip_prefix('@')?.split_once(" :")?;
    let (prefix, rest) = rest.split_once(" PRIVMSG #")?;
    let (target, body) = rest.split_once(" :")?;
    if target != room {
        return None;
    }
    let (cmd, query) = body.trim().split_once(char::is_whitespace)?;
    let query = query.trim();
    if !cmd.eq_ignore_ascii_case("!gr") || query.is_empty() || query.len() > 300 {
        return None;
    }
    let user = channel(prefix.split_once('!')?.0)?;
    let tag = |key: &str| tags.split(';').find_map(|t| t.strip_prefix(key));
    if tag("source-room-id=").is_some_and(|id| Some(id) != tag("room-id=")) {
        return None;
    }
    let staff = user == room || tag("mod=") == Some("1");
    let sub = staff || tag("subscriber=") == Some("1");
    let command = match query.to_ascii_lowercase().as_str() {
        "cancel" | "cancelar" => Command::Cancel,
        "skip" => Command::Vote,
        _ => Command::Song(query.to_owned()),
    };
    Some(Request {
        user,
        command,
        staff,
        sub,
    })
}

enum Event {
    Online(bool),
    Request(Request),
}

async fn listen(room: &str, tx: &mpsc::Sender<Event>, ctx: &egui::Context) -> anyhow::Result<()> {
    let mut socket = timeout(Duration::from_secs(12), async {
        let tcp = crate::proxy::connect("irc-ws.chat.twitch.tv", 443).await?;
        let (socket, _) = tokio_tungstenite::client_async_tls("wss://irc-ws.chat.twitch.tv:443", tcp).await?;
        anyhow::Ok(socket)
    })
    .await??;
    // Anonymous IRC guest. No account token and no outgoing chat messages.
    let nick = uuid::Uuid::new_v4().as_u128() % 100_000_000;
    for line in [
        "CAP REQ :twitch.tv/tags twitch.tv/commands".into(),
        "PASS SCHMOOPIIE".into(),
        format!("NICK justinfan{nick}"),
        format!("JOIN #{room}"),
    ] {
        socket.send(Message::Text(format!("{line}\r\n").into())).await?;
    }
    let mut joined = false;
    loop {
        let wait = Duration::from_secs(if joined { 370 } else { 15 });
        let Some(msg) = timeout(wait, socket.next()).await? else {
            break;
        };
        let Message::Text(text) = msg? else { continue };
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("PING ") {
                socket.send(Message::Text(format!("PONG {rest}\r\n").into())).await?;
            } else if line == ":tmi.twitch.tv RECONNECT" {
                return Ok(());
            } else if !joined && line.ends_with(&format!(" :tmi.twitch.tv ROOMSTATE #{room}")) {
                joined = true;
                tx.send(Event::Online(true)).await?;
                ctx.request_repaint();
            } else if joined
                && let Some(req) = parse(line, room)
                && tx.try_send(Event::Request(req)).is_ok()
            {
                ctx.request_repaint();
            }
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Dj {
    pub(super) channel: String,
    rules: Rules,
    session: Option<Session>,
}

struct Session {
    overlay: Option<super::obs::Overlay>,
    rx: mpsc::Receiver<Event>,
    online: Option<bool>,
    ctx: egui::Context,
    pending: VecDeque<(String, String)>,
    lookup: Option<(String, mpsc::Receiver<Option<Track>>)>,
    review: Option<(String, Track)>,
    recent: HashMap<String, Instant>,
    votes: HashSet<String>,
    current: Option<(usize, String)>,
    last: Option<Instant>,
    feedback: String,
    rules: Rules,
}

#[derive(Clone)]
struct Rules {
    cap: usize,
    minutes: u32,
    cooldown: u64,
    total: usize,
    votes: usize,
    unique: bool,
    manual: bool,
    audience: usize,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            cap: 2,
            minutes: 8,
            cooldown: 30,
            total: 50,
            votes: 0,
            unique: true,
            manual: false,
            audience: 0,
        }
    }
}

impl Dj {
    pub(super) fn running(&self) -> bool {
        self.session.is_some()
    }

    fn start(&mut self, backend: &crate::backend::Backend, room: String, ctx: egui::Context) {
        let (tx, rx) = mpsc::channel(64);
        self.channel.clone_from(&room);
        self.session = Some(Session {
            overlay: None,
            rx,
            online: None,
            ctx: ctx.clone(),
            pending: Default::default(),
            lookup: None,
            review: None,
            recent: Default::default(),
            votes: Default::default(),
            current: None,
            last: None,
            feedback: String::new(),
            rules: self.rules.clone(),
        });
        backend.spawn(async move {
            tokio::select! {
                _ = tx.closed() => (),
                _ = async {
                    loop {
                        let _ = listen(&room, &tx, &ctx).await;
                        if tx.send(Event::Online(false)).await.is_err() { break; }
                        ctx.request_repaint();
                        tokio::time::sleep(Duration::from_secs(8)).await;
                    }
                } => (),
            }
        });
    }
}

async fn resolve(api: &crate::ytmapi::Api, query: &str) -> Option<Track> {
    match link::parse(query) {
        Some(link::Link::Song { id, .. }) => ytm::song(api, &id, false).await.ok().flatten().filter(|t| t.id == id),
        Some(_) => None,
        None => ytm::search_songs(api, query, false).await.ok()?.into_iter().next(),
    }
}

fn owner(user: &str) -> String {
    format!("twitch:{user}")
}

impl Rules {
    fn full(&self, rows: &[super::Entry], user: &str) -> bool {
        owned_count(rows, &owner(user)) >= self.cap
            || rows
                .iter()
                .filter(|e| e.jam.as_ref().is_some_and(|j| j.owner.starts_with("twitch:")))
                .count()
                >= self.total
    }

    fn allows(&self, t: &Track, hide_explicit: bool, current: Option<&Track>, rows: &[super::Entry]) -> bool {
        !(hide_explicit && t.explicit)
            && matches!(t.duration, Some(n) if n > 0 && n <= self.minutes * 60)
            && (!self.unique || (current.is_none_or(|c| c.id != t.id) && !rows.iter().any(|e| e.track.id == t.id)))
    }
}

impl Session {
    fn receive(&mut self, app: &mut App, req: Request) {
        if !matches!(req.command, Command::Cancel)
            && ((self.rules.audience == 1 && !req.sub) || (self.rules.audience == 2 && !req.staff))
        {
            return;
        }
        let user = req.user;
        match req.command {
            Command::Cancel => {
                if let Some(i) = self.pending.iter().rposition(|(u, _)| u == &user) {
                    self.pending.remove(i);
                } else if self.lookup.as_ref().is_some_and(|(u, _)| u == &user) {
                    self.lookup = None;
                } else if self.review.as_ref().is_some_and(|(u, _)| u == &user) {
                    self.review = None;
                } else {
                    let id = owner(&user);
                    if let Some(i) = upcoming(app)
                        .iter()
                        .rposition(|e| e.jam.as_ref().is_some_and(|j| j.owner == id))
                    {
                        app.queue.remove(app.queue.index.map_or(0, |n| n + 1) + i);
                        reorder(app);
                        app.prefetch_next();
                    }
                }
            }
            Command::Vote => {
                if self.rules.votes > 0
                    && self.current.is_some()
                    && self.votes.insert(user)
                    && self.votes.len() >= self.rules.votes
                {
                    self.votes.clear();
                    self.current = None;
                    app.next();
                }
            }
            Command::Song(query) => {
                let waiting = self
                    .pending
                    .iter()
                    .map(|(u, _)| u)
                    .chain(self.lookup.iter().map(|(u, _)| u))
                    .chain(self.review.iter().map(|(u, _)| u));
                if waiting.filter(|u| *u == &user).count() + owned_count(upcoming(app), &owner(&user)) >= self.rules.cap
                {
                    return;
                }
                let delay = Duration::from_secs(self.rules.cooldown);
                self.recent.retain(|_, at| at.elapsed() < delay);
                if self.recent.contains_key(&user) || self.pending.len() >= 50 || self.rules.full(upcoming(app), &user)
                {
                    return;
                }
                self.recent.insert(user.clone(), Instant::now());
                self.pending.push_back((user, query));
            }
        }
    }

    fn approve(&mut self, app: &mut App, user: String, t: Track) {
        if self.rules.full(upcoming(app), &user)
            || !self
                .rules
                .allows(&t, app.hide_explicit, app.queue.current(), upcoming(app))
        {
            self.feedback = tr!("dj-rejected", name = user.as_str());
            return;
        }
        self.feedback.clear();
        add_request(app, owner(&user), format!("@{user}"), t);
    }

    fn poll(&mut self, app: &mut App) {
        let current = app.queue.index.zip(app.queue.current().map(|t| t.id.clone()));
        if self.current != current {
            self.votes.clear();
            self.current = current;
        }
        for _ in 0..16 {
            match self.rx.try_recv() {
                Ok(Event::Online(on)) => self.online = Some(on),
                Ok(Event::Request(req)) => self.receive(app, req),
                Err(_) => break,
            }
        }
        if !self.rx.is_empty() {
            self.ctx.request_repaint();
        }
        if let Some((user, mut rx)) = self.lookup.take() {
            match rx.try_recv() {
                Ok(Some(track)) if self.rules.manual => self.review = Some((user, track)),
                Ok(Some(track)) => self.approve(app, user, track),
                Err(mpsc::error::TryRecvError::Empty) => self.lookup = Some((user, rx)),
                _ => self.feedback = tr!("dj-missing", name = user.as_str()),
            }
        }
        if self.lookup.is_some() || self.review.is_some() || self.pending.is_empty() {
            return;
        }
        if let Some(wait) = self.last.and_then(|t| Duration::from_secs(1).checked_sub(t.elapsed())) {
            self.ctx.request_repaint_after(wait);
            return;
        }
        let Some((user, query)) = self.pending.pop_front() else {
            return;
        };
        if self.rules.full(upcoming(app), &user) {
            self.ctx.request_repaint();
            return;
        }
        self.last = Some(Instant::now());
        let (tx, rx) = mpsc::channel(1);
        self.lookup = Some((user, rx));
        let api = app.backend.api();
        let ctx = self.ctx.clone();
        app.backend.spawn(async move {
            tokio::select! {
                _ = tx.closed() => (),
                result = timeout(Duration::from_secs(12), resolve(&api, &query)) => {
                    let _ = tx.try_send(result.ok().flatten());
                    ctx.request_repaint();
                }
            }
        });
    }
}

pub(super) fn tick(app: &mut App) {
    if let Some(mut s) = app.jam.dj.session.take() {
        s.poll(app);
        if let Some(overlay) = &mut s.overlay {
            overlay.update(app, &s.ctx, s.online == Some(true));
        }
        app.jam.dj.session = Some(s);
    }
}

pub(super) fn panel(app: &mut App, ui: &mut Ui) {
    super::settings_card(ui, |ui| {
        ui.add_space(8.);
        let dj = &mut app.jam.dj;
        if let Some(mut s) = dj.session.take() {
            let stop = ui
                .horizontal_wrapped(|ui| {
                    ui.strong(format!("{} · #{}", tr!("dj-title"), dj.channel));
                    ui.label(match s.online {
                        None => tr!("dj-connecting"),
                        Some(true) => tr!("dj-online"),
                        Some(false) => tr!("dj-retry"),
                    });
                    pill(ui, tr!("dj-stop"), None, false).clicked()
                })
                .inner;
            if stop {
                dj.rules = s.rules.clone();
                if app.jam.local_dj {
                    super::leave(app);
                }
                return;
            }
            if app.jam.local_dj {
                dim(ui, tr!("dj-local"));
            }
            if s.overlay.is_some() {
                app.obs_layout.picker(ui);
            }
            ui.horizontal_wrapped(|ui| {
                if s.overlay.is_some() {
                    if pill(ui, tr!("dj-obs-preview"), None, false).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(format!("{}#preview", super::obs::url())));
                    }
                    if pill(ui, tr!("dj-obs-copy"), None, true).clicked() {
                        app.share_pending = Some(super::obs::url());
                        app.toast(tr!("status-link-copied"));
                    }
                    if pill(ui, tr!("dj-obs-stop"), None, false).clicked() {
                        s.overlay = None;
                    }
                } else if pill(ui, tr!("dj-obs-start"), None, false).clicked() {
                    match super::obs::Overlay::start(app, &s.ctx, s.online == Some(true)) {
                        Ok(overlay) => s.overlay = Some(overlay),
                        Err(_) => app.toast(tr!("dj-obs-error")),
                    }
                }
            });
            if s.overlay.is_some() {
                dim(ui, tr!("dj-obs-help"));
            }
            if let Some((user, t)) = s.review.take() {
                ui.label(format!(
                    "@{user} · {} — {} · {}",
                    t.title,
                    t.artist_line(),
                    crate::ui::fmt_time(t.duration.unwrap_or_default())
                ));
                ui.horizontal(|ui| {
                    if pill(ui, tr!("dj-approve"), None, true).clicked() {
                        s.approve(app, user, t);
                    } else if !pill(ui, tr!("dj-reject"), None, false).clicked() {
                        s.review = Some((user, t));
                    }
                });
            }
            if !s.feedback.is_empty() {
                dim(ui, &s.feedback);
            }
            app.jam.dj.session = Some(s);
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut dj.channel)
                        .hint_text(tr!("dj-channel"))
                        .desired_width(180.)
                        .char_limit(26),
                );
                let room = channel(&dj.channel);
                ui.add_enabled_ui(room.is_some(), |ui| {
                    if pill(ui, tr!("dj-start"), None, true).clicked()
                        && let Some(room) = room
                    {
                        dj.start(&app.backend, room, ui.ctx().clone());
                    }
                });
            });
        }
        dim(ui, tr!("dj-help"));
        ui.collapsing(tr!("dj-settings"), |ui| {
            let dj = &mut app.jam.dj;
            let r = if let Some(s) = &mut dj.session {
                &mut s.rules
            } else {
                &mut dj.rules
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!("dj-audience"));
                for (i, label) in [tr!("dj-all"), tr!("dj-subs"), tr!("dj-mods")].into_iter().enumerate() {
                    ui.selectable_value(&mut r.audience, i, label);
                }
            });
            egui::Grid::new("dj-rules").show(ui, |ui| {
                ui.label(tr!("dj-cap"));
                ui.add(egui::DragValue::new(&mut r.cap).range(1..=50));
                ui.end_row();
                ui.label(tr!("dj-total"));
                ui.add(egui::DragValue::new(&mut r.total).range(1..=200));
                ui.end_row();
                ui.label(tr!("dj-duration"));
                ui.add(egui::DragValue::new(&mut r.minutes).range(1..=60));
                ui.end_row();
                ui.label(tr!("dj-cooldown"));
                ui.add(egui::DragValue::new(&mut r.cooldown).range(0..=600));
                ui.end_row();
                ui.label(tr!("dj-votes"));
                ui.add(egui::DragValue::new(&mut r.votes).range(0..=100));
                ui.end_row();
            });
            ui.checkbox(&mut r.unique, tr!("dj-unique"));
            ui.checkbox(&mut r.manual, tr!("dj-manual"));
            dim(ui, tr!("dj-commands"));
        });
        ui.add_space(8.);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_commands_from_the_selected_room() {
        let parse_chat = |text: &str| parse(&format!("@mod=0;subscriber=1 :alice!a@a PRIVMSG #live :{text}"), "live");
        let req = parse_chat("!GR  Numb Linkin Park").unwrap();
        assert_eq!(req.command, Command::Song("Numb Linkin Park".into()));
        assert!(req.sub && !req.staff);
        assert_eq!(parse_chat("!gr cancelar").unwrap().command, Command::Cancel);
        assert_eq!(parse_chat("!gr skip").unwrap().command, Command::Vote);
        for msg in ["!gr ", "!great test", "hello !gr test", "!gr"] {
            assert!(parse_chat(msg).is_none());
        }
        assert!(parse("@mod=1 :a!a PRIVMSG #other :!gr song", "live").is_none());
        assert!(parse("@room-id=1;source-room-id=2 :a!a PRIVMSG #live :!gr song", "live").is_none());
        assert!(parse("@mod=1 :a!a PRIVMSG #live :!gr song", "live").unwrap().staff);
    }

    #[test]
    fn quota_counts_only_upcoming_chat_requests() {
        use super::super::{Entry, QueueEntry};
        let entry = |name: &str| Entry::new(Track::default(), Some(QueueEntry::new(owner(name), None)));
        let rows = [entry("a"), entry("a"), entry("b"), Entry::from(Track::default())];
        let mut rules = Rules::default();
        assert!(rules.full(&rows, "a"));
        assert!(!rules.full(&rows[1..], "a"));
        assert!(!rules.full(&rows, "b"));
        rules.total = 3;
        assert!(rules.full(&rows, "b"));
        rules.total = 4;
        assert!(!rules.full(&rows, "b"));
    }

    #[test]
    fn filters_unknown_length_explicit_and_repeated_tracks() {
        let mut rules = Rules::default();
        let mut t = Track::default();
        assert!(!rules.allows(&t, false, None, &[]));
        t.duration = Some(481);
        assert!(!rules.allows(&t, false, None, &[]));
        t.duration = Some(480);
        assert!(rules.allows(&t, false, None, &[]));
        assert!(!rules.allows(&t, false, Some(&t), &[]));
        assert!(!rules.allows(&t, false, None, &[t.clone().into()]));
        rules.unique = false;
        assert!(rules.allows(&t, false, Some(&t), &[]));
        t.explicit = true;
        assert!(!rules.allows(&t, true, None, &[]));
    }

    #[tokio::test]
    #[ignore = "requires a live connection to Twitch"]
    async fn join_public_chat_without_an_account() {
        let (tx, mut rx) = mpsc::channel(1);
        let ctx = egui::Context::default();
        tokio::select! {
            status = rx.recv() => assert!(matches!(status, Some(Event::Online(true)))),
            result = listen("twitch",&tx,&ctx) => panic!("chat closed before joining: {result:?}"),
            _ = tokio::time::sleep(Duration::from_secs(25)) => panic!("no room confirmation"),
        }
    }

    #[tokio::test]
    #[ignore = "requires live YouTube Music metadata"]
    async fn resolve_song_and_link_signed_out() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let api = crate::ytmapi::Api::new(&dir);
        let track = resolve(&api, "Daft Punk One More Time").await.expect("song");
        let link = format!("https://music.youtube.com/watch?v={}", track.id);
        let linked = resolve(&api, &link).await.expect("linked song");
        assert_eq!(linked.id, track.id);
        assert!(linked.duration.is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn validates_channel_before_joining() {
        assert_eq!(channel(" @Test_1 ").as_deref(), Some("test_1"));
        for bad in [
            "",
            "#channel",
            "a\r\nJOIN #other",
            "two words",
            "https://twitch.tv/test",
        ] {
            assert!(channel(bad).is_none());
        }
    }
}
