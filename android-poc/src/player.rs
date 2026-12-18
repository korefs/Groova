//! A queue independent of the page on screen. Only the current request has a receiver:
//! finishing an old resolution can never start a song after a skip.
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::resolve::{self, ResolveError};
use crate::search::{self, Item, Kind, Request};
use crate::visitor::Visitor;
use crate::{Platform, egui, worker};

#[derive(Default, Debug, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Failed(ResolveError),
}

#[derive(Default)]
pub struct Player {
    pub tracks: Vec<Item>,
    pub index: usize,
    pub state: State,
    pub position: u32,
    pub duration: u32,
    resolving: Option<Receiver<Result<resolve::Stream, ResolveError>>>,
    next_poll: Option<Instant>,
    continuation: Option<(Request, String)>,
    extending: Option<Receiver<Result<search::Page, crate::visitor::Error>>>,
    advance_pending: bool,
}

impl Player {
    pub fn current(&self) -> Option<&Item> {
        self.tracks.get(self.index)
    }

    pub fn replace(&mut self, items: &[Item], start: usize, more: Option<(Request, String)>) {
        self.index = items[..start].iter().filter(|i| i.kind == Kind::Song).count();
        self.tracks = items.iter().filter(|i| i.kind == Kind::Song).cloned().collect();
        self.continuation = more;
        self.extending = None;
    }

    pub fn can_advance(&self) -> bool {
        self.index + 1 < self.tracks.len() || self.continuation.is_some()
    }

    pub fn play(&mut self, index: usize, api: &Visitor, platform: &Platform, ctx: &egui::Context) {
        let Some(track) = self.tracks.get(index) else { return };
        let id = track.id.clone();
        let _ = platform("stop", "", "");
        self.index = index;
        self.advance_pending = false;
        self.position = 0;
        self.duration = 0;
        self.state = State::Loading;
        self.next_poll = None;
        self.resolving = Some(worker(ctx, api, move |api| resolve::resolve_audio(api, &id)));
    }

    pub fn next(&mut self, api: &Visitor, platform: &Platform, ctx: &egui::Context) {
        if self.index + 1 < self.tracks.len() {
            self.play(self.index + 1, api, platform, ctx);
        } else if self.continuation.is_some() {
            self.advance_pending = true;
            self.state = State::Loading;
            self.resolving = None;
            let _ = platform("stop", "", "");
            ctx.request_repaint();
        } else {
            self.position = 0;
            self.state = State::Idle;
        }
    }

    pub fn toggle(&mut self, api: &Visitor, platform: &Platform, ctx: &egui::Context) {
        match self.state {
            State::Playing | State::Paused => {
                if platform("toggle", "", "").is_err() { self.state = State::Failed(ResolveError::RequestFailed); }
                self.next_poll = None;
            }
            State::Loading => {
                self.resolving = None;
                self.advance_pending = false;
                let _ = platform("stop", "", "");
                self.state = State::Idle;
            }
            _ => self.play(self.index, api, platform, ctx),
        }
    }

    fn extend(&mut self, api: &Visitor, platform: &Platform, ctx: &egui::Context) {
        if self.index + 2 < self.tracks.len() && !self.advance_pending { return; }
        let Some((request, token)) = self.continuation.clone() else { return };
        let rx = self.extending.get_or_insert_with(|| {
            let query = request.clone();
            worker(ctx, api, move |api| search::load(api, &query, Some(&token)))
        });
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(result) => result.ok(),
            Err(_) => None,
        };
        self.extending = None;
        self.continuation = None;
        if let Some(page) = result {
            let before = self.tracks.len();
            self.tracks.extend(page.sections.into_iter().flat_map(|s| s.items).filter(|i| i.kind == Kind::Song));
            if self.tracks.len() > before { self.continuation = page.next.map(|next| (request, next)); }
        }
        if self.advance_pending {
            self.advance_pending = false;
            self.next(api, platform, ctx);
        }
    }

    pub fn poll(&mut self, api: &Visitor, platform: &Platform, ctx: &egui::Context) {
        self.extend(api, platform, ctx);
        if self.advance_pending { return; }
        if let Some(rx) = &self.resolving {
            let result = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(result) => result,
                Err(_) => Err(ResolveError::RequestFailed),
            };
            self.resolving = None;
            if let Err(error) = result.and_then(|stream| platform("play", &stream.url, &stream.length.to_string()).map_err(|_| ResolveError::RequestFailed)) {
                self.state = State::Failed(error);
                return;
            }
        }
        if matches!(self.state, State::Idle | State::Failed(_)) { return; }
        if self.next_poll.is_none_or(|t| t <= Instant::now()) {
            self.next_poll = Some(Instant::now() + Duration::from_millis(250));
            let status = platform("state", "", "").ok().flatten().unwrap_or_default();
            if status == "ended" {
                self.next(api, platform, ctx);
            } else if status != "loading" {
                self.snapshot(&status);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn snapshot(&mut self, status: &str) {
        let mut fields = status.split(':');
        self.state = match fields.next() {
            Some("playing") => State::Playing,
            Some("paused") => State::Paused,
            _ => State::Failed(ResolveError::RequestFailed),
        };
        self.position = fields.next().and_then(|s| s.parse().ok()).unwrap_or_default();
        self.duration = fields.next().and_then(|s| s.parse().ok()).unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_non_songs_but_keeps_duplicate_positions() {
        let song = Item { id: "A".into(), ..Default::default() };
        let playlist = Item { kind: Kind::Playlist, ..Default::default() };
        let mut player = Player::default();
        player.replace(&[playlist, song.clone(), song.clone()], 2, None);
        assert_eq!(player.current(), Some(&song));
        assert_eq!(player.index, 1);
        assert!(!player.can_advance());
        player.snapshot("playing:11500:230000");
        assert_eq!((player.position, player.duration), (11500, 230000));
        player.snapshot("paused:13000:230000");
        assert_eq!(player.state, State::Paused);
        player.snapshot("failed");
        assert!(matches!(player.state, State::Failed(_)));
    }

    #[test]
    fn completion_advances_once_and_stops_at_end() {
        let ctx = egui::Context::default();
        let api = Visitor::new();
        let platform: &Platform = &|action, _, _| Ok((action == "state").then(|| "ended".to_owned()));
        let mut player = Player { tracks: vec![Item::default(); 2], state: State::Playing, ..Default::default() };
        player.poll(&api, platform, &ctx);
        assert_eq!(player.index, 1);
        assert_eq!(player.state, State::Loading);
        player.toggle(&api, platform, &ctx);
        assert!(player.resolving.is_none());
        player.state = State::Playing;
        player.poll(&api, platform, &ctx);
        assert_eq!(player.state, State::Idle);
    }
}
