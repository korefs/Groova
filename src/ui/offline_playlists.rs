//! The last complete copies of playlists kept downloaded, grouped by sign-in and channel.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use crossbeam_channel::{Receiver, TryRecvError};
use egui::{Rect, Response, Sense, Ui, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::model::{Thumb, Track};
use crate::theme::{self, icon};

use super::pages::Rows;
use super::widgets::{self, chip, pill};
use super::{Action, App, LibTab, Page};

const FILE: &str = "offline-playlists.json";

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Snapshots {
    login: String,
    channels: BTreeMap<String, BTreeMap<String, Arc<Playlist>>>,
    /// A failed read must never let a partial refresh overwrite the other channels.
    #[serde(skip)]
    read_failed: bool,
}

// A fast network response or an edit may beat the initial disk read. Overlay
// those changes (including removals) before writing any snapshot for this login.
pub(super) struct Loading {
    ready: Receiver<std::io::Result<Snapshots>>,
    removed: Vec<(String, String)>,
}

static SAVES: LazyLock<crate::persist::Writer> = LazyLock::new(Default::default);

pub(super) fn flush() {
    SAVES.flush();
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Playlist {
    title: String,
    /// Who made it, and its cover: shown offline too (the cover from the thumbnail cache).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    author: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    thumbs: Vec<Thumb>,
    tracks: Vec<Track>,
}

pub(super) struct PendingPlay {
    generation: u64,
    allow_song: bool,
    clean: bool,
    guest: bool,
    ready: Receiver<crate::downloads::CheckedPlaylist>,
}

impl Snapshots {
    fn load(dir: &Path, login: &str) -> std::io::Result<Self> {
        if let Some(bytes) = crate::persist::read_optional(&dir.join(FILE))? {
            let disk: Self = serde_json::from_slice(&bytes)?;
            if disk.login == login { return Ok(disk); }
        }
        Ok(Self { login: login.to_owned(), ..Self::default() })
    }

    pub(super) fn start(backend: &crate::backend::Backend, scope: Option<&(String, String)>) -> (Self, Option<Loading>) {
        let Some(scope) = scope.cloned() else { return (Self::default(), None) };
        let empty = Self { login: scope.0.clone(), ..Default::default() };
        let (tx, ready) = crossbeam_channel::bounded(1);
        let backend = backend.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Self::load(backend.data_dir(), &scope.0));
            backend.wake();
        });
        (empty, Some(Loading { ready, removed: Vec::new() }))
    }

    /// Keep a newer local edit over an older disk copy, including when a list
    /// was removed and then added again before the worker returned.
    fn merge(&mut self, mut disk: Self, removed: Vec<(String, String)>) -> bool {
        if disk.login != self.login { return false; }
        let edited = !removed.is_empty() || !self.channels.is_empty();
        for (channel, id) in removed {
            if let Some(lists) = disk.channels.get_mut(&channel) { lists.remove(&id); }
        }
        for (channel, lists) in std::mem::take(&mut self.channels) {
            disk.channels.entry(channel).or_default().extend(lists);
        }
        disk.channels.retain(|_, lists| !lists.is_empty());
        *self = disk;
        edited
    }

    fn store(&self, dir: &Path) {
        if self.read_failed { return; }
        let path = dir.join(FILE);
        let copy = self.clone(); // shared playlists, not a deep copy of all tracks
        SAVES.schedule(std::time::Duration::from_millis(250), move || {
            let result = if copy.channels.is_empty() {
                std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
            } else {
                crate::persist::json(&path, &copy)
            };
            if let Err(e) = result { log::warn!("couldn't save offline playlist snapshots: {e}"); }
        });
    }

    fn for_scope(&self, scope: &(String, String)) -> Option<&BTreeMap<String, Arc<Playlist>>> {
        (self.login == scope.0).then(|| self.channels.get(&scope.1)).flatten()
    }
}

impl App {
    pub(super) fn poll_snapshots(&mut self, closing: bool) {
        let Some(loading) = &self.offline_loading else { return };
        let loaded = if closing {
            loading.ready.recv().ok()
        } else {
            match loading.ready.try_recv() {
                Ok(data) => Some(data),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            }
        };
        let loading = self.offline_loading.take().unwrap();
        match loaded.unwrap_or_else(|| Err(std::io::Error::other("playlist reader stopped"))) {
            Ok(disk) => {
                if self.offline_playlists.merge(disk, loading.removed) {
                    self.offline_playlists.store(self.backend.data_dir());
                }
                crate::perf::mark("playlists_ready");
            }
            Err(e) => {
                log::warn!("couldn't read offline playlists; leaving the existing file untouched: {e}");
                self.offline_playlists.read_failed = true;
            }
        }
    }

    pub(super) fn switch_offline_playlists(&mut self) {
        self.offline_playlist = None;
        self.offline_play_pending = None;
        let scope = self.backend.playlist_cache_scope();
        let login = scope.as_ref().map_or("", |(login, _)| login.as_str());
        if self.offline_playlists.login != login {
            self.offline_loading = None;
            self.offline_playlists = Snapshots { login: login.to_owned(), ..Snapshots::default() };
            self.offline_playlists.store(self.backend.data_dir());
        }
        self.offline_playlist_scope = scope;
    }

    /// Saves list `id` as it's loaded. Its owner is the people its header names, or else
    /// its header's line.
    pub(super) fn remember_offline_playlist(&mut self, id: &str) {
        let Some(scope) = self.offline_playlist_scope.as_ref().filter(|scope| Some(*scope) == self.backend.playlist_cache_scope().as_ref()) else { return };
        let Some(c) = self.lists.get(id).map(|o| &o.c) else { return };
        let names: Vec<&str> = c.artists.iter().map(|a| a.name.as_str()).collect();
        let author = if names.is_empty() { c.subtitle.clone() } else { names.join(", ") };
        let playlists = self.offline_playlists.channels.entry(scope.1.clone()).or_default();
        if playlists.get(id).is_some_and(|p| p.title == c.title && p.author == author && p.thumbs == c.thumbs && p.tracks == c.tracks) { return; }
        let playlist = Playlist { title: c.title.clone(), author, thumbs: c.thumbs.clone(), tracks: c.tracks.clone() };
        playlists.insert(id.to_owned(), Arc::new(playlist));
        if self.offline_loading.is_none() { self.offline_playlists.store(self.backend.data_dir()); }
    }

    pub(super) fn forget_offline_playlist(&mut self, id: &str) {
        if let (Some(loading), Some(scope)) = (&mut self.offline_loading, &self.offline_playlist_scope) {
            loading.removed.push((scope.1.clone(), id.to_owned()));
        }
        if let Some(scope) = &self.offline_playlist_scope
            && let Some(playlists) = self.offline_playlists.channels.get_mut(&scope.1)
            && playlists.remove(id).is_some()
        {
            if playlists.is_empty() {
                self.offline_playlists.channels.remove(&scope.1);
            }
            if self.offline_playlist.as_deref() == Some(id) {
                self.offline_playlist = None;
                self.offline_play_pending = None;
            }
            if self.offline_loading.is_none() { self.offline_playlists.store(self.backend.data_dir()); }
        }
    }

    pub(super) fn poll_offline_play(&mut self) {
        let Some(pending) = &self.offline_play_pending else { return };
        if self.page != Page::Library(LibTab::Downloads)
            || self.offline_playlist_scope != self.backend.playlist_cache_scope()
            || pending.generation != self.generation
            || pending.allow_song != self.allows_song_versions()
            || pending.clean != self.hide_explicit
            || pending.guest != self.jam.guest()
        {
            self.offline_play_pending = None;
            return;
        }
        let checked = match pending.ready.try_recv() {
            Ok(checked) => checked,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Default::default(),
        };
        self.offline_play_pending = None;
        if !checked.missing.is_empty() && let Some(downloads) = &mut self.downloads {
            downloads.retain(|t| !checked.missing.contains(&t.id) || crate::downloads::can_play(t, false, false));
            self.find.invalidate_tracks();
        }
        if let Some((queue, start)) = checked.queue {
            self.apply(Action::PlayOffline(queue, start));
        } else {
            self.toast(crate::tr!("nav-offline-track-missing"));
        }
    }
}

/// A kept playlist's row: its cover, title and owner.
fn playlist_row(ui: &mut Ui, id: &str, playlist: &Playlist, width: f32, selected: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 56.0), Sense::click());
    let resp = widgets::named(resp, &playlist.title).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    let fill = if selected { 0.12 } else { 0.05 + 0.05 * h };
    ui.painter().rect_filled(r, theme::thumb_radius().min(8.0) + 2.0, theme::glass(fill));
    widgets::focus_ring(ui, &resp, r, theme::thumb_radius().min(8.0) + 2.0);
    let art = Rect::from_center_size(pos2(r.left() + 28.0, r.center().y), Vec2::splat(40.0));
    widgets::paint_list_cover(ui, art, &playlist.thumbs, id, theme::thumb_radius().min(6.0), 1.0);
    let x = art.right() + 12.0;
    let w = (r.right() - x - 12.0).max(0.0);
    if playlist.author.is_empty() {
        widgets::text_at(ui, pos2(x, r.center().y - 9.0), &playlist.title, theme::semibold(14.0), theme::text(), w);
    } else {
        widgets::text_at(ui, pos2(x, r.center().y - 19.0), &playlist.title, theme::semibold(14.0), theme::text(), w);
        widgets::text_at(ui, pos2(x, r.center().y + 2.0), &playlist.author, theme::regular(13.0), theme::text_dim(), w);
    }
    resp
}

/// Returns true when a kept playlist is open in the Downloads tab.
pub(super) fn draw(app: &mut App, ui: &mut Ui, rows: &Rows) -> bool {
    if crate::downloads::failed() {
        ui.label(crate::tr!("nav-downloads-unreadable"));
        return true;
    }
    if app.offline_loading.is_some() || !crate::downloads::ready() {
        ui.label(crate::tr!("ui-loading"));
        return true;
    }
    if app.offline_playlists.read_failed {
        ui.label(crate::tr!("nav-playlists-unreadable"));
    }
    let Some(scope) = app.backend.playlist_cache_scope() else { return false };
    let Some(playlists) = app.offline_playlists.for_scope(&scope) else { return false };
    let mut selected = app.offline_playlist.clone();
    ui.label(crate::tr!("nav-kept-playlists"));
    if chip(ui, crate::tr!("nav-all-downloads"), selected.is_none()).clicked() {
        selected = None;
    }
    ui.add_space(8.0);
    // As many columns of rows as fit, each at most 320 wide.
    let gap = ui.spacing().item_spacing.x;
    let room = ui.available_width();
    let columns = ((room + gap) / (240.0 + gap)).floor().max(1.0);
    // In whole points, so rounding never takes a row past the edge or onto the next line.
    let width = ((room + gap) / columns - gap).min(320.0).floor().max(0.0);
    ui.horizontal_wrapped(|ui| {
        for (id, playlist) in playlists {
            ui.push_id(id, |ui| {
                if playlist_row(ui, id, playlist, width, selected.as_ref() == Some(id)).clicked() {
                    selected = Some(id.clone());
                }
            });
        }
    });
    ui.add_space(12.0);
    if app.offline_playlist != selected {
        app.offline_playlist = selected;
        app.offline_play_pending = None;
        app.selection.clear();
    }
    let Some(playlist) = app.offline_playlist.as_ref()
        .and_then(|id| app.offline_playlists.for_scope(&scope)?.get(id)) else { return false };
    let tracks: Vec<&Track> = playlist.tracks.iter().filter(|t| rows.shows(t)).collect();
    let allow_song = app.allows_song_versions();
    let clean = app.hide_explicit;
    let is_available = |t: &Track| crate::downloads::can_play(t, allow_song, clean);
    let checking = app.offline_play_pending.is_some();
    let can_play = !checking && tracks.iter().any(|t| is_available(t));
    let play_label = if checking { crate::tr!("ui-loading") } else { crate::tr!("ui-play") };
    let play_all = ui.add_enabled_ui(can_play, |ui| pill(ui, play_label, Some(icon::PLAY), true).clicked()).inner;
    let mut picked = None;
    ui.add_space(12.0);
    if tracks.is_empty() {
        ui.label(crate::tr!("nav-empty"));
    }
    widgets::visible_rows(ui, tracks.len(), |ui, i| {
        let track = tracks[i];
        let available = is_available(track);
        let mut opts = rows.opts(&app.liked, track, Some(i + 1), false);
        if !available {
            opts.added = Some(crate::tr!("nav-offline-track-missing").to_owned());
        }
        let resp = ui.add_enabled_ui(available, |ui| widgets::track_row(ui, track, &opts, &mut app.actions)).inner;
        if widgets::row_activated(ui, &resp, false) {
            picked = Some(i);
        }
    });
    // The song playing, clicked in the list the queue plays from: it pauses or resumes.
    let toggles = picked.is_some_and(|i| app.playing_song().is(&tracks[i].id)) && app.resume_at.is_none() && !app.click_replays();
    if toggles {
        app.actions.push(Action::TogglePlay);
    } else if play_all || picked.is_some() {
        let tracks = tracks.into_iter().cloned().collect();
        app.drop_pending_play();
        let ready = app.backend.check_offline_playlist(tracks, picked, allow_song, clean);
        app.offline_play_pending = Some(PendingPlay { generation: app.generation, allow_song, clean, guest: app.jam.guest(), ready });
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_during_startup_survive_a_late_read() {
        let disk = r#"{"login":"a","channels":{"1":{"old":{"title":"Old","tracks":[]},"remove":{"title":"Remove","tracks":[]}},"2":{"old":{"title":"Other","tracks":[]}}}}"#;
        let mut current: Snapshots = serde_json::from_str(r#"{"login":"a","channels":{"1":{"old":{"title":"New","tracks":[]}}}}"#).unwrap();
        let newer = current.channels["1"]["old"].clone();
        assert!(current.merge(serde_json::from_str(disk).unwrap(), vec![("1".into(), "remove".into())]));
        assert!(!current.channels["1"].contains_key("remove"));
        assert!(Arc::ptr_eq(&current.channels["1"]["old"], &newer));
        assert_eq!(current.channels["2"]["old"].title, "Other");
        assert!(!current.merge(Snapshots { login: "b".into(), ..Default::default() }, Vec::new()));
        assert_eq!(current.login, "a");
        assert_eq!(current.channels.len(), 2);
    }

    #[test]
    fn a_failed_read_cannot_overwrite_saved_playlists() {
        let dir = std::env::temp_dir().join(format!("groova-snapshot-error-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut current = Snapshots::load(&dir, "login").unwrap();
        assert_eq!(current.login, "login");
        std::fs::write(dir.join(FILE), b"broken").unwrap();
        assert!(Snapshots::load(&dir, "login").is_err());
        current.read_failed = true;
        current.store(&dir);
        flush();
        assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), b"broken");
        assert_eq!(serde_json::to_string(&current).unwrap(), r#"{"login":"login","channels":{}}"#);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn private_snapshots_are_scoped_to_the_sign_in_and_channel() {
        let snapshots = Snapshots {
            read_failed: false,
            login: "login-1".into(),
            channels: BTreeMap::from([("channel-1".into(), BTreeMap::from([
                ("playlist-1".into(), Arc::new(Playlist { title: "Private".into(), author: String::new(), thumbs: Vec::new(), tracks: Vec::new() })),
            ]))]),
        };
        let bytes = serde_json::to_vec(&snapshots).unwrap();
        let snapshots: Snapshots = serde_json::from_slice(&bytes).unwrap();
        let scope = |login: &str, channel: &str| (login.to_owned(), channel.to_owned());
        assert!(snapshots.for_scope(&scope("login-1", "channel-1")).unwrap().contains_key("playlist-1"));
        assert!(snapshots.for_scope(&scope("login-2", "channel-1")).is_none());
        assert!(snapshots.for_scope(&scope("login-1", "channel-2")).is_none());
    }

    /// Snapshots saved before rows had an owner and a cover still load.
    #[test]
    fn older_snapshots_load_without_an_owner_or_a_cover() {
        let json = r#"{"login":"login-1","channels":{"channel-1":{"playlist-1":{"title":"Private","tracks":[]}}}}"#;
        let snapshots: Snapshots = serde_json::from_str(json).unwrap();
        let playlist = &snapshots.channels["channel-1"]["playlist-1"];
        assert_eq!(playlist.title, "Private");
        assert!(playlist.author.is_empty() && playlist.thumbs.is_empty());
    }
}
