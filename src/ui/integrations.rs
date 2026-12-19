//! Discord, Last.fm, ListenBrainz, remote control, the system media controls, the app icon, updates and the tray.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::backend;
use crate::discord::{Badge, Card, Prefs, Presence};
use crate::model::{Link, Track};

use super::{App, dev_var, notes, updatable};

/// The listed song, not necessarily the upload Discord and remote control follow.
/// The title or artists can change without a new play, including in a room.
pub(super) struct SongLabels {
    title: String,
    artists: Vec<Link>,
    window: String,
    tray: String,
}

impl SongLabels {
    fn sync(cache: &mut Option<Self>, track: Option<&Track>) {
        let Some(t) = track else {
            *cache = None;
            return;
        };
        if cache.as_ref().is_some_and(|c| c.title == t.title && c.artists == t.artists) {
            return;
        }
        let artist = t.artist_line();
        let (window, tray) = if artist.is_empty() {
            (t.title.clone(), t.title.clone())
        } else {
            (format!("{} – {artist}", t.title), format!("{} — {artist}", t.title))
        };
        *cache = Some(Self { title: t.title.clone(), artists: t.artists.clone(), window, tray });
    }
}

/// Inputs to the last Discord card, apart from the clock. A song's album, artwork or
/// artist picture may arrive after playback starts, so a video id alone isn't enough.
pub(super) struct DiscordSource {
    track: Track,
    artist_pic: Option<Badge>,
    app_icon: &'static str,
    jam: Option<(String, String)>,
    prefs: Prefs,
}

struct DiscordSong<'a> {
    track: &'a Track,
    artist_pic: Option<&'a Badge>,
    app_icon: &'static str,
    jam: Option<(&'a str, &'a str)>,
}

impl DiscordSong<'_> {
    fn unchanged(&self, source: &DiscordSource, prefs: &Prefs, typing: bool) -> bool {
        // While editing, only the name is held back. The other preferences still apply.
        let unnamed = |p: &Prefs| Prefs { app_name: String::new(), ..*p };
        (source.prefs == *prefs || (typing && unnamed(&source.prefs) == unnamed(prefs)))
            && self.track == &source.track
            && self.artist_pic == source.artist_pic.as_ref()
            && self.app_icon == source.app_icon
            && self.jam == source.jam.as_ref().map(|(server, code)| (server.as_str(), code.as_str()))
    }

    fn source(&self, prefs: Prefs) -> DiscordSource {
        DiscordSource {
            track: self.track.clone(),
            artist_pic: self.artist_pic.cloned(),
            app_icon: self.app_icon,
            jam: self.jam.map(|(server, code)| (server.to_owned(), code.to_owned())),
            prefs,
        }
    }

    fn presence(&self, paused: bool, (start_ms, end_ms): (i64, Option<i64>)) -> Presence {
        let t = self.track;
        Presence {
            video_id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist_line(),
            // Not an uploaded song's artist or album: only its uploader can open those.
            artist_id: t.first_artist_id().filter(|id| !crate::ytm::uploaded(id)).map(str::to_owned),
            album: t.album.as_ref().map(|a| a.name.clone()),
            album_id: t.album.as_ref().and_then(|a| a.id.clone()).filter(|id| !crate::ytm::uploaded(id)),
            art: backend::art_url(t),
            artist_pic: self.artist_pic.cloned(),
            app_icon: self.app_icon,
            start_ms,
            end_ms,
            paused,
            jam: self.jam.map(|(server, code)| crate::jam::share_link(server, code)),
        }
    }
}

impl App {
    pub(super) fn set_discord_enabled(&mut self, enabled: bool) {
        self.discord_enabled = enabled;
        if enabled {
            if self.discord.is_none() {
                self.discord = crate::discord::Discord::spawn();
            }
        } else {
            if let Some(discord) = self.discord.take() {
                discord.set(None);
            }
            self.discord_sent = None;
            self.discord_source = None;
        }
    }

    fn discord_song(&self) -> Option<DiscordSong<'_>> {
        let track = self.playing_track()?;
        Some(DiscordSong {
            track,
            artist_pic: track.first_artist_id().and_then(|id| self.artist_pics.get(id)?.as_ref()),
            app_icon: self.app_icon,
            jam: self.jam.code().map(|code| (self.jam.server().unwrap_or_else(|| self.jam_server.effective()), code)),
        })
    }

    fn discord_times(&self) -> (i64, Option<i64>) {
        let now = crate::unix_ms() as i64;
        // In real time: a song at 2x is over in half its length.
        let speed = self.audio.status.speed() as f64;
        let start_ms = now - (self.audio.status.position().as_millis() as f64 / speed) as i64;
        let dur = (self.audio.status.duration_ms.load(Ordering::Relaxed) as f64 / speed) as i64;
        (start_ms, (dur > 0).then_some(start_ms + dur))
    }

    /// The settings preview shows the song even when Discord wouldn't.
    pub(super) fn discord_presence(&self) -> Option<Presence> {
        Some(self.discord_song()?.presence(!self.playing() || self.buffering, self.discord_times()))
    }

    /// Mirror playback into Discord. Check the clock every frame, but only build the
    /// song, links and card again when their inputs change.
    pub(super) fn sync_discord(&mut self, ctx: &egui::Context) {
        if self.discord.is_none() {
            return;
        }
        self.want_artist_pic();
        let Some(d) = &self.discord else { return };
        let paused = !self.playing() || self.buffering;
        let prefs = &self.discord_prefs;
        let Some(song) = self.discord_song().filter(|_| !paused || prefs.when_paused) else {
            self.discord_source = None;
            if self.discord_sent.take().is_some() {
                d.set(None);
            }
            return;
        };
        // A name is sent once it's typed, not a letter at a time: Discord limits how often
        // the card may change.
        let typing = ctx.memory(|m| m.has_focus(super::presence::name_id()));
        if self.discord_source.as_ref().is_some_and(|s| song.unchanged(s, prefs, typing)) {
            let times = prefs.show_progress(paused).then(|| self.discord_times());
            if let Some(sent) = &mut self.discord_sent && !sent.same_times(times) {
                sent.times = times;
                d.set(Some(sent.clone()));
            }
            return;
        }
        let prefs = if typing {
            let app_name = self.discord_sent.as_ref().and_then(|c| c.name.clone()).unwrap_or_default();
            Prefs { app_name, ..*prefs }
        } else {
            prefs.clone()
        };
        let want = Card::new(&song.presence(paused, self.discord_times()), &prefs);
        self.discord_source = Some(song.source(prefs));
        if self.discord_sent.as_ref().is_none_or(|sent| !sent.same(&want)) {
            d.set(Some(want.clone()));
            self.discord_sent = Some(want);
        }
    }

    /// Look up the playing artist's picture once, when the card's badge shows it.
    fn want_artist_pic(&mut self) {
        let p = &self.discord_prefs;
        if p.badge != crate::discord::BadgeShows::Artist || !p.art || p.hide_details {
            return;
        }
        let Some(t) = self.playing_track() else { return };
        let Some((id, name)) = t.artists.iter().find_map(|a| a.id.as_ref().map(|id| (id, &a.name))) else { return };
        if !self.artist_pics.contains_key(id) {
            let (id, name) = (id.clone(), name.clone());
            self.artist_pics.insert(id.clone(), None);
            self.backend.request(backend::Req::ArtistPicture { id, name });
        }
    }

    /// The current song in the tray and window title. Only the title changes for a video
    /// in the mini player: Wayland lets no app put itself above others, but a KDE window
    /// rule for that title (and the app, Groova) can.
    pub(super) fn sync_title(&mut self, ctx: &egui::Context) {
        SongLabels::sync(&mut self.song_labels, self.queue.current());
        let labels = self.song_labels.as_ref();
        // "Pause" while a song is starting too, as the media controls have it.
        let playing = self.playing() || self.buffering;
        if let Some(tray) = &mut self.tray {
            tray.set_now(labels.map(|l| l.tray.as_str()), playing);
        }
        let want = window_title(labels, self.mini.active() && super::mini::video_active());
        if want != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(want.to_owned()));
            want.clone_into(&mut self.window_title);
        }
    }

    /// A notification when a new song starts while the window is hidden, minimized or
    /// behind other windows (the mini player on show counts as seen). Not for the song
    /// picked in the app, nor the same song again (Repeat one).
    pub(super) fn sync_song_notification(&mut self, ctx: &egui::Context) {
        if !self.song_notifications || !self.playing() || self.buffering || !crate::notify::available() {
            return;
        }
        if self.notified.as_ref().is_some_and(|(g, _)| *g == self.generation) {
            return;
        }
        let Some(t) = self.current().cloned() else { return };
        let again = self.notified.as_ref().is_some_and(|(_, id)| *id == t.id);
        self.notified = Some((self.generation, t.id.clone()));
        let focused = ctx.input(|i| i.viewport().focused) != Some(false);
        let seen = !self.window_hidden && (focused || self.mini.showing());
        if again || seen {
            return;
        }
        if self.notifier.is_none() {
            self.notifier = crate::notify::Notifier::spawn();
        }
        let Some(n) = self.notifier.clone() else { return };
        let song = crate::notify::Song {
            title: t.title.clone(),
            artist: t.artist_line(),
            cover: None,
        };
        let (art, id, generation) = (backend::art_url(&t), t.id, self.generation);
        n.expect(generation);
        let dir = self.backend.data_dir().join("notification-cover");
        let http = self.backend.http();
        self.backend.spawn(async move {
            let cover = match art {
                Some(url) => async {
                    let bytes = http.get(&url).timeout(Duration::from_secs(5)).send().await?.error_for_status()?.bytes().await?;
                    // A new name per song: Windows keeps showing an older picture by its path.
                    let _ = std::fs::remove_dir_all(&dir);
                    std::fs::create_dir_all(&dir)?;
                    let path = dir.join(format!("{}.jpg", file_safe(&id)));
                    std::fs::write(&path, &bytes)?;
                    anyhow::Ok(path)
                }
                .await
                .inspect_err(|e| log::debug!("notification cover: {e:#}"))
                .ok(),
                None => None,
            };
            n.show(generation, crate::notify::Song { cover, ..song });
        });
    }

    /// Mirror playback to remote clients (a Stream Deck plugin or similar), and keep the
    /// socket open only while the setting is on. Runs every frame; clients are told only
    /// when the snapshot changes.
    pub(super) fn sync_remote(&mut self, ctx: &egui::Context) {
        if !self.remote_enabled {
            if self.remote.is_running() {
                self.remote.stop();
            }
            return;
        }
        if !self.remote.is_running() {
            let wake = ctx.clone();
            self.remote.start(move || wake.request_repaint());
        }
        let up_next = self.remote.up_next(self.queue.entries.iter().map(|e| &e.track), self.queue.index);
        let track = self.playing_track();
        self.remote.publish(track, crate::remote::Playback {
            index: self.queue.index,
            playing: self.playing(),
            liked: self.heard_liked(),
            disliked: track.is_some_and(|t| self.ratings.get(&t.id) == Some(crate::ytm::SongRating::Dislike)),
            repeat: match self.queue.repeat {
                super::Repeat::Off => crate::remote::RepeatMode::Off,
                super::Repeat::All => crate::remote::RepeatMode::All,
                super::Repeat::One => crate::remote::RepeatMode::One,
            },
            shuffle: self.queue.shuffled(),
            volume: (self.audio.volume() * 100.0).round() / 100.0,
            position: self.audio.status.position().as_secs(),
            duration: self.audio.status.duration().map(|d| d.as_secs()).unwrap_or(0),
            up_next,
        });
        // The window may be hidden, and nothing else would move the position along. Only
        // for a client: with none connected, nobody sees it.
        if self.playing() && self.remote.has_clients() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// Tell Last.fm and ListenBrainz what's playing, and scrobble it once it has played
    /// half its length or 4 minutes (songs under 30 s don't count). Runs every frame, like
    /// Discord's.
    pub(super) fn sync_scrobbles(&mut self) {
        let result = self.lastfm_result.lock().unwrap().take();
        if let Some(r) = result {
            match r {
                Ok(name) => {
                    self.toast(crate::tr!("settings-lastfm-connected", name = name.as_str()));
                    // Only when nothing was listening already, so this play isn't sent twice.
                    if self.listenbrainz_user.is_none() {
                        self.scrobble = None;
                    }
                    self.lastfm_user = Some(name);
                }
                Err(e) => self.toast(crate::tr!("backend-error", operation = "Last.fm", error = e.to_string())),
            }
        }
        // Wait until the window shows, so the notice isn't spent in the tray.
        if !self.window_hidden && crate::lastfm::take_revoked() && self.lastfm_user.take().is_some() {
            self.toast(crate::tr!("settings-lastfm-signed-out"));
        }
        let result = self.listenbrainz_result.lock().unwrap().take();
        if let Some(r) = result {
            match r {
                Ok(name) => {
                    self.toast(crate::tr!("settings-listenbrainz-connected", name = name.as_str()));
                    if self.lastfm_user.is_none() {
                        self.scrobble = None;
                    }
                    self.listenbrainz_user = Some(name);
                    self.listenbrainz_token.clear();
                }
                Err(e) => self.toast(crate::tr!("backend-error", operation = "ListenBrainz", error = e.to_string())),
            }
        }
        let (lastfm, listenbrainz) = (self.lastfm_user.is_some(), self.listenbrainz_user.is_some());
        if !lastfm && !listenbrainz {
            return;
        }
        // A song's music video picked on its switch is still that song.
        let Some(t) = self.heard_song().filter(|_| self.playing() && !self.buffering) else { return };
        let pos = self.audio.status.position();
        let dur = Duration::from_millis(self.audio.status.duration_ms.load(Ordering::Relaxed));
        let due = dur >= Duration::from_secs(30) && pos >= (dur / 2).min(Duration::from_secs(240));
        // Build the two services' payloads only at the start and at the scrobble mark.
        let Some(event) = scrobble_event(self.scrobble, self.generation, due) else { return };
        let Some(artist) = t.artists.first().filter(|a| !a.name.is_empty()) else { return };
        let now = crate::unix_secs() as i64;
        let play = crate::lastfm::Scrobble {
            artist: artist.name.clone(),
            track: t.title.clone(),
            album: t.album.as_ref().map(|a| a.name.clone()),
            duration: (!dur.is_zero()).then_some(dur.as_secs() as u32),
            // When it started, in real time.
            timestamp: now - (pos.as_secs_f64() / self.audio.status.speed() as f64) as i64,
        };
        let listen = listenbrainz.then(|| crate::listenbrainz::Listen {
            artist: t.artist_line(),
            track: play.track.clone(),
            album: play.album.clone(),
            duration: play.duration,
            timestamp: play.timestamp,
            video_id: t.id.clone(),
        });
        let http = self.backend.http();
        // A play that starts past the mark (last session's song picked up, a long track
        // where it was left) was counted when it got there before.
        self.scrobble = Some((self.generation, due));
        if event == ScrobbleEvent::NowPlaying {
            if lastfm {
                self.backend.spawn(crate::lastfm::now_playing(&http, &play));
            }
            if let Some(listen) = listen {
                self.backend.spawn(crate::listenbrainz::now_playing(&http, &listen));
            }
        } else {
            if lastfm {
                self.backend.spawn(crate::lastfm::scrobble(&http, play));
            }
            if let Some(listen) = listen {
                self.backend.spawn(crate::listenbrainz::listen(&http, listen));
            }
        }
    }

    /// How long until the playing song has played enough to scrobble, while it hasn't yet:
    /// the hidden window wakes for it then (`sync_scrobbles`).
    pub(super) fn scrobble_wait(&self) -> Option<Duration> {
        if (self.lastfm_user.is_none() && self.listenbrainz_user.is_none()) || !self.playing() || self.buffering {
            return None;
        }
        let (generation, done) = self.scrobble?;
        if generation != self.generation || done {
            return None;
        }
        let dur = Duration::from_millis(self.audio.status.duration_ms.load(Ordering::Relaxed));
        if dur < Duration::from_secs(30) {
            return None;
        }
        let left = (dur / 2).min(Duration::from_secs(240)).saturating_sub(self.audio.status.position());
        // The song's position moves at its speed; a little after, so it's past the mark.
        Some(left.div_f64(f64::from(self.audio.status.speed()).max(0.1)) + Duration::from_millis(50))
    }

    pub(super) fn lastfm_sign_in(&mut self) {
        if self.lastfm_busy.swap(true, Ordering::Relaxed) {
            return;
        }
        let (busy, result, http, backend) = (self.lastfm_busy.clone(), self.lastfm_result.clone(), self.backend.http(), self.backend.clone());
        self.backend.spawn(async move {
            let r = crate::lastfm::sign_in(&http).await.map_err(|e| format!("{e:#}"));
            *result.lock().unwrap() = Some(r);
            busy.store(false, Ordering::Relaxed);
            backend.wake();
        });
    }

    pub(super) fn lastfm_sign_out(&mut self) {
        crate::lastfm::sign_out();
        self.lastfm_user = None;
        if self.listenbrainz_user.is_none() {
            self.scrobble = None;
        }
    }

    /// Check the pasted token with the typed server (ListenBrainz when empty), then keep it.
    pub(super) fn listenbrainz_connect(&mut self) {
        if self.listenbrainz_busy.swap(true, Ordering::Relaxed) {
            return;
        }
        let (server, token) = (self.listenbrainz_server.trim().to_owned(), self.listenbrainz_token.trim().to_owned());
        let (busy, result, http, backend) = (self.listenbrainz_busy.clone(), self.listenbrainz_result.clone(), self.backend.http(), self.backend.clone());
        self.backend.spawn(async move {
            let r = crate::listenbrainz::connect(&http, &server, &token).await.map_err(|e| format!("{e:#}"));
            *result.lock().unwrap() = Some(r);
            busy.store(false, Ordering::Relaxed);
            backend.wake();
        });
    }

    pub(super) fn listenbrainz_sign_out(&mut self) {
        crate::listenbrainz::sign_out();
        self.listenbrainz_user = None;
        if self.lastfm_user.is_none() {
            self.scrobble = None;
        }
    }

    /// Switch the window, tray and shortcuts to another icon.
    pub(crate) fn set_app_icon(&mut self, ctx: &egui::Context, id: &'static str) {
        if id == self.app_icon {
            return;
        }
        self.app_icon = id;
        let v = crate::appicon::get(id);
        crate::appicon::save(self.backend.data_dir(), id);
        if cfg!(windows) {
            crate::appicon::set_window_icon(v);
        } else if let Some(icon) = v.icon_data() {
            // winit ignores the window icon on macOS; the Dock takes the application's.
            #[cfg(target_os = "macos")]
            {
                let _ = ctx;
                crate::dock_icon::set(&icon);
            }
            #[cfg(not(target_os = "macos"))]
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(icon))));
        }
        crate::appicon::sync_shortcuts(id, self.backend.data_dir());
        // `tray_window` makes it again with the new icon.
        self.tray = None;
        log::info!("app icon: {id}");
    }

    /// Automatic update checks: shortly after launch, then every six hours.
    pub(super) fn tick_updates(&mut self, ctx: &egui::Context, now: f64) {
        use crate::update::{State, Updater};
        if self.updater.is_none() {
            let c = ctx.clone();
            self.updater = Some(Updater::new(self.backend.data_dir(), self.update_nightly, move || c.request_repaint()));
        }
        let Some(u) = self.updater.clone() else { return };
        // After a check GitHub turned down for its rate limit (a manual one too), again when the limit ends.
        let next = match u.state() {
            State::RateLimited { until } => now + until.saturating_duration_since(std::time::Instant::now()).as_secs_f64(),
            _ => self.update_checked.map_or(8.0, |t| t + 6.0 * 3600.0),
        };
        let due = now >= next && !matches!(u.state(), State::Ready { .. });
        let enabled = self.auto_update && updatable() && dev_var("YTM_BACKGROUND").is_none_or(|_| dev_var("YTM_UPDATE_FORCE").is_some() || dev_var("YTM_UPDATE_FEED").is_some());
        if enabled && due {
            self.update_checked = Some(now);
            u.check();
        } else if enabled && !matches!(u.state(), State::Ready { .. }) {
            // An idle app doesn't repaint on its own: wake up when the next check is due.
            ctx.request_repaint_after(Duration::from_secs_f64((next - now).max(0.5) + 0.1));
        }
        match u.state() {
            State::Ready { version, .. } if !self.update_announced => {
                self.update_announced = true;
                self.notes_dialog = Some(notes::NotesDialog { version, ready: true });
            }
            // A packaged copy (.deb, .rpm, Arch, Flatpak): once per version, not every launch (the sidebar keeps saying so).
            State::Available { version, .. } if !self.update_announced && self.update_seen.as_ref() != Some(&version) => {
                self.update_announced = true;
                self.update_seen = Some(version.clone());
                self.notes_dialog = Some(notes::NotesDialog { version, ready: true });
            }
            _ => {}
        }
    }

    /// Switch between the stable and nightly update channels, and look for an update
    /// on the new one if updates are automatic.
    pub(super) fn set_update_nightly(&mut self, nightly: bool) {
        if nightly == self.update_nightly {
            return;
        }
        self.update_nightly = nightly;
        // A ready update on the previous channel no longer owns its notification.
        self.update_announced = false;
        if self.notes_dialog.as_ref().is_some_and(|d| d.ready) {
            self.notes_dialog = None;
        }
        log::info!("update channel: {}", if nightly { "nightly" } else { "stable" });
        if let Some(u) = &self.updater {
            u.set_nightly(nightly);
            if self.auto_update && updatable() {
                u.check();
            }
        }
    }

    /// Close the app so the downloaded update installs, then relaunch it.
    pub(super) fn restart_to_update(&mut self, ctx: &egui::Context) {
        self.restart_for_update = true;
        self.quit(ctx);
    }

    /// Close and start again, e.g. so a new proxy setting takes effect.
    pub(super) fn restart(&mut self, ctx: &egui::Context) {
        self.restart_app = true;
        self.quit(ctx);
    }

    /// Settings › General › Open when you sign in. The system's entry is written again
    /// for every choice but Off, so it starts this copy; how it opens is read at launch.
    pub(super) fn set_autostart(&mut self, start: crate::autostart::Start) {
        use crate::autostart::Start;
        match crate::autostart::set(start != Start::Off) {
            Ok(()) => {
                self.autostart = start;
                self.autostart_error = None;
                // The tray is where it opens: × should keep it there too.
                if start == Start::Tray {
                    self.close_to_tray = true;
                }
            }
            Err(e) => {
                log::warn!("open when signing in: {e:#}");
                self.autostart_error = Some(crate::tr!("settings-autostart-failed", error = format!("{e:#}")));
            }
        }
    }

    /// Close the app for real, even with "Close to tray" on.
    pub(super) fn quit(&mut self, ctx: &egui::Context) {
        self.exiting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub(super) fn close_choice_dialog(&mut self, ctx: &egui::Context) {
        if !self.close_choice_open {
            return;
        }
        let id = egui::Id::unique("close-choice");
        super::widgets::modal_extras(ctx, id);
        let modal = egui::Modal::new(id).frame(super::notes::surface()).backdrop_color(super::theme::shade(0.55)).show(ctx, |ui| {
            ui.set_width(420.0_f32.min(ctx.content_rect().width() - 48.0));
            egui::Frame::new().inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 22 }).show(ui, |ui| {
                ui.label(egui::RichText::new(crate::tr!("close-choice-title")).font(super::theme::bold(22.0)).color(super::theme::text()));
                ui.add_space(10.0);
                ui.add(egui::Label::new(egui::RichText::new(crate::tr!("close-choice-desc")).font(super::theme::regular(14.0)).color(super::theme::text_dim())).wrap());
                if let Some(error) = &self.autostart_error {
                    ui.add_space(10.0);
                    ui.label(error);
                }
                ui.add_space(22.0);
                ui.horizontal_wrapped(|ui| {
                    let tray = super::widgets::pill(ui, crate::tr!("close-choice-tray"), None, false).clicked();
                    let quit = super::widgets::pill(ui, crate::tr!("close-choice-quit"), None, false).clicked();
                    (tray, quit)
                }).inner
            }).inner
        });
        let (tray, quit) = modal.inner;
        if tray {
            self.set_autostart(crate::autostart::Start::Tray);
            if self.autostart == crate::autostart::Start::Tray && self.autostart_error.is_none() {
                self.close_choice_open = false;
                self.close_to_tray_pending = true;
                ctx.request_repaint();
            }
        } else if quit {
            self.close_choice_made = true;
            self.close_choice_quit = true;
            self.close_to_tray = false;
            self.close_choice_open = false;
            self.quit(ctx);
        } else if modal.should_close() {
            self.close_choice_open = false;
        }
    }

    /// "Close to tray": while it's on there's a tray icon, and × hides the window
    /// behind it. The icon brings the window back or quits. eframe keeps running
    /// `logic` while the window is hidden.
    ///
    /// On Wayland a window can't hide itself, so × minimizes it instead. It can't
    /// bring itself back either: the compositor is only asked for attention, and the
    /// window counts as hidden until it has focus again.
    pub(super) fn tray_window(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if !self.exiting && !self.close_choice_made && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_choice_open = true;
            return;
        }
        if !self.exiting && self.close_choice_quit && !self.close_to_tray && ctx.input(|i| i.viewport().close_requested()) {
            self.quit(ctx);
            return;
        }
        // Turning the setting off and on again tries again after a failure.
        self.tray_failed &= self.close_to_tray;
        let want = self.close_to_tray && !self.exiting && !self.tray_failed;
        if want && self.tray.is_none() {
            let c = ctx.clone();
            self.tray_error = None;
            match crate::tray::Tray::new(crate::appicon::get(self.app_icon), move || c.request_repaint()) {
                Ok(t) => self.tray = Some(t),
                // Without an icon there'd be no way back: × just closes.
                Err(e) => {
                    log::warn!("tray icon unavailable: {e:#}");
                    if let Some(u) = e.downcast_ref::<crate::tray::Unsupported>() {
                        // It can't work here: off, with the reason under the setting.
                        self.close_to_tray = false;
                        self.tray_error = Some(u.0.clone());
                    } else {
                        self.tray_failed = true;
                    }
                }
            }
        } else if !want && self.tray.is_some() {
            self.tray = None;
            self.tray_clicks = TrayClicks::default();
            if self.in_tray && !self.exiting {
                self.show_window(ctx);
            }
        }
        // A launch at sign-in: into the tray once it's there, else minimized.
        if let Some(start) = self.start_hidden.take() {
            if start == crate::autostart::Start::Tray && self.tray.is_some() {
                ctx.send_viewport_cmd(hide_command(is_wayland(frame)));
                self.in_tray = true;
                self.tray_left_focus = false;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        if self.close_to_tray_pending {
            self.close_to_tray_pending = false;
            if self.tray.is_some() {
                self.close_choice_made = true;
                self.close_choice_quit = false;
                ctx.send_viewport_cmd(hide_command(is_wayland(frame)));
                self.in_tray = true;
                self.tray_left_focus = false;
            } else {
                self.close_choice_open = true;
                self.autostart_error = Some(crate::tr!("close-choice-tray-failed").to_owned());
            }
        }
        if self.tray.is_none() {
            return;
        }
        let wayland = is_wayland(frame);
        if wayland && self.in_tray && back_from_tray(ctx.input(|i| i.viewport().focused) != Some(false), &mut self.tray_left_focus) {
            self.in_tray = false;
        }
        let hide = |app: &mut Self| {
            ctx.send_viewport_cmd(hide_command(wayland));
            app.in_tray = true;
            app.tray_left_focus = false;
        };
        let show = |app: &mut Self| app.bring_back(ctx, wayland);
        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            hide(self);
        }
        // The viewport reports the start of this frame, even after a restore.
        // Carry the latest visibility through every command and into the menu.
        let mut shown = !self.in_tray && ctx.input(|i| i.viewport().minimized) != Some(true);
        let mut apply_click = |app: &mut Self, action| match action {
            ClickAction::Window => match toggle_tray_window(&mut shown, wayland) {
                TrayWindowCommand::Show => show(app),
                TrayWindowCommand::Hide => hide(app),
            },
            ClickAction::PlayPause => app.toggle(),
            ClickAction::None => {}
        };
        for cmd in crate::tray::take() {
            match cmd {
                crate::tray::Cmd::Click(at) => {
                    let action = self.tray_clicks.click(at, crate::tray::double_click_time(), self.tray_click_plays, self.queue.index.is_some());
                    apply_click(self, action);
                }
                crate::tray::Cmd::Toggle => apply_click(self, ClickAction::Window),
                // As the media keys do.
                crate::tray::Cmd::PlayPause => self.toggle(),
                crate::tray::Cmd::Next => self.next(),
                crate::tray::Cmd::Prev => self.prev(),
                crate::tray::Cmd::Recognize => super::recognize::toggle(self),
                crate::tray::Cmd::Quit => self.quit(ctx),
            }
        }
        let action = self.tray_clicks.finish(ctx, self.tray_click_plays, self.queue.index.is_some());
        apply_click(self, action);
        if let Some(t) = &mut self.tray {
            t.set_shown(shown);
        }
    }

    /// macOS: the red button and ⌘W hide the window and the music plays on, as Mac apps
    /// do, tray icon or not; the Dock icon brings it back. Settings… and Quit come from the
    /// menu bar (see `crate::macos`). With the tray icon on, `tray_window` hides it already.
    #[cfg(target_os = "macos")]
    pub(super) fn mac_window(&mut self, ctx: &egui::Context) {
        if self.tray.is_none() && !self.exiting && !self.close_choice_open && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.in_tray = true;
        }
        for cmd in crate::macos::take() {
            match cmd {
                crate::macos::Cmd::Settings => {
                    // The mini player is this window without its pages: back to the full
                    // window first, or Settings opens where it can't be seen.
                    if self.mini.target() {
                        self.mini.request(false);
                        ctx.request_repaint();
                    }
                    self.show_window(ctx);
                    self.go(super::Page::Settings);
                }
                crate::macos::Cmd::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                crate::macos::Cmd::Reopen => self.show_window(ctx),
                crate::macos::Cmd::Quit => self.quit(ctx),
            }
        }
    }

    /// The window back for the tray's Show or a later launch. Wayland ignores Visible,
    /// un-minimizing and Focus, so there it can only ask for attention (see `tray_window`).
    pub(super) fn bring_back(&mut self, ctx: &egui::Context, wayland: bool) {
        if wayland {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        } else {
            self.in_tray = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    /// The system-wide shortcut for the window: in front, it goes to the tray (with the
    /// tray icon on) or the taskbar; hidden, minimized or behind another app, it comes
    /// to the front.
    pub(super) fn toggle_window(&mut self, ctx: &egui::Context) {
        let (focused, minimized) = ctx.input(|i| (i.viewport().focused, i.viewport().minimized));
        if self.in_tray || minimized == Some(true) || focused != Some(true) {
            return self.show_window(ctx);
        }
        if self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.in_tray = true;
            self.tray_left_focus = false;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    /// Hidden (minimized or in the tray) for a while: give back the memory that only
    /// drawing needs. The pictures' textures and their downloaded copies go, the blur's
    /// textures shrink, then Windows is asked to page out what's left unused. Shown again,
    /// the covers come back from the disk cache. `YTM_TRIM_AFTER=<secs>` changes the wait.
    /// Not while the song-recognition card is up: it's a window of its own, shown with the
    /// app's hidden, and its cover would go blank.
    pub(super) fn trim_hidden(&mut self, ctx: &egui::Context) {
        if !self.window_hidden || self.recognize.phase().is_some() {
            self.hidden_since = None;
            self.trim = super::Trim::No;
            return;
        }
        // Not the pass's time: no pass runs for a minimized window, so that one stands still.
        let since = *self.hidden_since.get_or_insert_with(std::time::Instant::now);
        match self.trim {
            super::Trim::No => {
                let after = dev_var("YTM_TRIM_AFTER").and_then(|v| v.parse().ok()).unwrap_or(crate::trim::AFTER.as_secs_f64());
                let left = after - since.elapsed().as_secs_f64();
                if left > 0.0 {
                    ctx.request_repaint_after(Duration::from_secs_f64(left));
                    return;
                }
                ctx.forget_all_images();
                super::comments::forget_gifs();
                // Covered, the frame painted for it is what would show when uncovered, until
                // that's noticed: the textures go with the next frame drawn instead.
                if self.occluded {
                    self.trim = super::Trim::Page;
                    ctx.request_repaint();
                    return;
                }
                // eframe paints nothing for a minimized window, and the textures would only
                // go with the next painted frame: when it's back.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                ctx.request_repaint();
                self.trim = super::Trim::Paint;
            }
            super::Trim::Page => {
                crate::trim::working_set();
                self.trim = super::Trim::Done;
            }
            super::Trim::Paint | super::Trim::Done => {}
        }
    }

    /// Bring the window back (from the tray, or minimized) and to the front.
    pub(super) fn show_window(&mut self, ctx: &egui::Context) {
        self.in_tray = false;
        self.occlusion.recheck();
        self.focus_mini_switch_at = None;
        if self.focus_mini_active {
            self.focus_mini_active = false;
            self.focus_mini_interacted = false;
            self.mini.request(false);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Download the media controls' cover through our own client, into a file.
    pub(super) fn fetch_media_cover(&self, video_id: String, url: String) {
        let (slot, b) = (self.media_cover.clone(), self.backend.clone());
        let dir = self.backend.data_dir().join("media-cover");
        self.backend.spawn(async move {
            let res = async {
                let bytes = b.http().get(&url).send().await?.error_for_status()?.bytes().await?;
                // A new name per song, so Windows doesn't show a cached older cover.
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir)?;
                let path = dir.join(format!("{}.jpg", file_safe(&video_id)));
                std::fs::write(&path, &bytes)?;
                anyhow::Ok(path)
            }
            .await;
            match res {
                Ok(path) => {
                    *slot.lock().unwrap() = Some((video_id, format!("file://{}", path.display())));
                    b.wake();
                }
                Err(e) => log::debug!("media cover: {e:#}"),
            }
        });
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ScrobbleEvent {
    NowPlaying,
    Scrobble,
}

fn scrobble_event(previous: Option<(u64, bool)>, generation: u64, due: bool) -> Option<ScrobbleEvent> {
    match previous.filter(|(g, _)| *g == generation) {
        None => Some(ScrobbleEvent::NowPlaying),
        Some((_, false)) if due => Some(ScrobbleEvent::Scrobble),
        _ => None,
    }
}

/// "Title – Artist" for a song, the app's name without one.
fn window_title(song: Option<&SongLabels>, pip: bool) -> &str {
    if pip {
        return crate::tr!("player-pip");
    }
    song.map(|s| s.window.as_str()).filter(|s| !s.is_empty()).unwrap_or(crate::APP_NAME)
}

pub(super) fn is_wayland(frame: &eframe::Frame) -> bool {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    frame.display_handle().is_ok_and(|h| matches!(h.as_raw(), RawDisplayHandle::Wayland(_)))
}

/// `Visible(false)` does nothing on Wayland; minimizing is what's left.
fn hide_command(wayland: bool) -> egui::ViewportCommand {
    if wayland { egui::ViewportCommand::Minimized(true) } else { egui::ViewportCommand::Visible(false) }
}

/// Wayland doesn't say when a minimized window comes back (from the taskbar, say),
/// but it gets focus again. `left_focus` needs the focus lost first, since the window
/// still has it for a moment after being minimized.
fn back_from_tray(focused: bool, left_focus: &mut bool) -> bool {
    if !focused {
        *left_focus = true;
        return false;
    }
    std::mem::take(left_focus)
}

/// A song's ID as a file name: only letters, digits, `-` and `_`, so one that isn't a
/// YouTube ID can't point outside the folder.
fn file_safe(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect()
}

#[derive(Debug, PartialEq, Eq)]
enum TrayWindowCommand {
    Show,
    Hide,
}

fn toggle_tray_window(shown: &mut bool, wayland: bool) -> TrayWindowCommand {
    if *shown {
        *shown = false;
        TrayWindowCommand::Hide
    } else {
        // Wayland only requests attention. Wait for focus before saying Hide.
        *shown = !wayland;
        TrayWindowCommand::Show
    }
}

#[derive(Default)]
pub(super) struct TrayClicks {
    toggled: Option<Instant>,
    pending: Option<Instant>,
}

#[derive(Debug, PartialEq, Eq)]
enum ClickAction {
    Window,
    PlayPause,
    None,
}

fn single_click(has_track: bool) -> ClickAction {
    if has_track { ClickAction::PlayPause } else { ClickAction::Window }
}

impl TrayClicks {
    // Use the time of the release, not the frame that drains the queue.
    fn click(&mut self, at: Instant, wait: Duration, plays: bool, has_track: bool) -> ClickAction {
        if self.toggled.is_some_and(|last| at.saturating_duration_since(last) <= wait) {
            return ClickAction::None;
        }
        if !plays {
            self.pending = None;
            self.toggled = Some(at);
            return ClickAction::Window;
        }
        match self.pending.replace(at) {
            None => ClickAction::None,
            // A delayed frame can see two separate clicks together. Deliver
            // the first and let the second wait for its own double-click.
            Some(first) if at.saturating_duration_since(first) > wait => single_click(has_track),
            Some(_) => {
                self.pending = None;
                ClickAction::Window
            }
        }
    }

    fn finish(&mut self, ctx: &egui::Context, plays: bool, has_track: bool) -> ClickAction {
        if !plays {
            self.pending = None;
        }
        if self.pending.is_some_and(|at| tray_click_due(ctx, at, crate::tray::double_click_time())) {
            self.pending = None;
            return single_click(has_track);
        }
        ClickAction::None
    }
}

/// Whether a tray click made `at` has waited out `wait` (the double-click time). Until
/// then it asks for a repaint when it will have, on every pass: one asked for in the pass
/// the tray's wake runs gets lost, as egui only passes on a delay shorter than the one
/// already due, and a paused app in the tray has nothing else to wake it (#661).
fn tray_click_due(ctx: &egui::Context, at: std::time::Instant, wait: std::time::Duration) -> bool {
    let left = wait.saturating_sub(at.elapsed());
    if !left.is_zero() {
        ctx.request_repaint_after(left);
    }
    left.is_zero()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repaint delays egui asks the window for after the tray's wake, once an idle app
    /// (paused, in the tray) runs `pass` in the pass that sees the click and the ones after.
    fn asked_after_tray_wake(pass: impl Fn(&egui::Context, usize)) -> Vec<std::time::Duration> {
        use std::sync::{Arc, Mutex};
        let ctx = egui::Context::default();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let a = asked.clone();
        ctx.set_request_repaint_callback(move |info| a.lock().unwrap().push(info.delay));
        let run = |n| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| pass(ui.ctx(), n));
            out.textures_delta.clear();
        };
        // Settle until nothing asks for a repaint any more.
        for _ in 0..20 {
            asked.lock().unwrap().clear();
            run(usize::MAX);
            if asked.lock().unwrap().is_empty() {
                break;
            }
        }
        assert!(asked.lock().unwrap().is_empty(), "never idle");
        ctx.request_repaint();
        for n in 0..3 {
            run(n);
        }
        asked.lock().unwrap().clone()
    }

    /// A tray click waits out the double-click time before it plays or pauses, and the
    /// app has to be woken then even when nothing else repaints (paused, in the tray) (#661).
    #[test]
    fn a_waiting_tray_click_wakes_the_app_when_it_is_due() {
        let (at, wait) = (std::time::Instant::now(), std::time::Duration::from_secs(60));
        let asked = asked_after_tray_wake(|ctx, n| assert!(n == usize::MAX || !tray_click_due(ctx, at, wait)));
        assert!(asked.iter().any(|d| !d.is_zero() && *d <= wait), "asked: {asked:?}");
    }

    #[test]
    fn double_click_toggles_the_window_once_and_never_plays() {
        let start = Instant::now();
        let wait = Duration::from_millis(500);
        for plays in [false, true] {
            for gap in [Duration::ZERO, Duration::from_millis(110), wait] {
                let mut clicks = TrayClicks::default();
                let first = clicks.click(start, wait, plays, true);
                let second = clicks.click(start + gap, wait, plays, true);
                let actions = [first, second];
                assert_eq!(actions.iter().filter(|a| **a == ClickAction::Window).count(), 1);
                assert!(!actions.contains(&ClickAction::PlayPause));
                assert!(clicks.pending.is_none());
            }
        }
    }

    #[test]
    fn tray_commands_after_a_restore_use_the_new_visibility_in_the_same_frame() {
        use TrayWindowCommand::{Hide, Show};
        let start = Instant::now();
        let wait = Duration::from_millis(500);
        for has_track in [false, true] {
            for gap in [500, 501, 999, 2000] {
                let mut clicks = TrayClicks::default();
                let mut shown = false; // minimized at the start of this frame
                let mut commands = Vec::new();
                for at in [start, start + Duration::from_millis(gap)] {
                    match clicks.click(at, wait, false, has_track) {
                        ClickAction::Window => commands.push(toggle_tray_window(&mut shown, false)),
                        ClickAction::PlayPause => panic!("unexpected playback"),
                        ClickAction::None => {}
                    }
                }
                if gap == 500 {
                    assert_eq!(commands, [Show]);
                    assert!(shown);
                } else {
                    assert_eq!(commands, [Show, Hide]);
                    assert!(!shown);
                }
            }
        }
        let mut shown = false;
        assert_eq!(toggle_tray_window(&mut shown, true), Show);
        assert!(!shown);
    }

    #[test]
    fn separate_tray_clicks_keep_the_configured_action_even_in_one_frame() {
        let start = Instant::now();
        let wait = Duration::from_millis(500);
        let later = start + wait + Duration::from_millis(1);
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.click(start, wait, false, true), ClickAction::Window);
        assert_eq!(clicks.click(later, wait, false, true), ClickAction::Window);
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.click(start, wait, true, true), ClickAction::None);
        assert_eq!(clicks.click(later, wait, true, true), ClickAction::PlayPause);
        assert_eq!(clicks.pending, Some(later));
        assert_eq!(clicks.finish(&egui::Context::default(), false, true), ClickAction::None);
        assert!(clicks.pending.is_none());
    }

    #[test]
    fn only_a_single_click_with_a_track_can_play_or_pause() {
        let ctx = egui::Context::default();
        let wait = crate::tray::double_click_time();
        let at = Instant::now() - wait;
        for (has_track, action) in [(true, ClickAction::PlayPause), (false, ClickAction::Window)] {
            let mut clicks = TrayClicks::default();
            assert_eq!(clicks.click(at, wait, true, has_track), ClickAction::None);
            assert_eq!(clicks.finish(&ctx, true, has_track), action);
            assert_eq!(clicks.finish(&ctx, true, has_track), ClickAction::None);
        }
    }

    #[test]
    fn window_and_tray_reuse_labels_until_the_listed_song_changes() {
        let mut track = Track { id: "v1".into(), title: "Get Lucky".into(), ..Track::default() };
        let mut labels = None;
        SongLabels::sync(&mut labels, Some(&track));
        assert_eq!(window_title(labels.as_ref(), false), "Get Lucky");
        track.artists.push(Link { name: "Daft Punk".into(), id: None });
        SongLabels::sync(&mut labels, Some(&track));
        assert_eq!(window_title(labels.as_ref(), false), "Get Lucky – Daft Punk");
        let kept = labels.as_ref().unwrap().window.as_ptr();
        track.duration = Some(120);
        SongLabels::sync(&mut labels, Some(&track));
        assert_eq!(window_title(labels.as_ref(), true), crate::tr!("player-pip"));
        assert_eq!(labels.as_ref().unwrap().tray, "Get Lucky — Daft Punk");
        assert_eq!(window_title(labels.as_ref(), false).as_ptr(), kept);
        track.artists.push(Link { name: "Guest".into(), id: None });
        track.title = "Remix".into();
        SongLabels::sync(&mut labels, Some(&track));
        assert_eq!(window_title(labels.as_ref(), false), "Remix – Daft Punk, Guest");
        assert_eq!(labels.as_ref().unwrap().tray, "Remix — Daft Punk, Guest");
        SongLabels::sync(&mut labels, Some(&Track::default()));
        assert_eq!(window_title(labels.as_ref(), false), "Groova");
        SongLabels::sync(&mut labels, None);
        assert!(labels.is_none());
        assert_eq!(window_title(None, false), "Groova");
    }

    #[test]
    fn discord_rechecks_song_details_badges_and_room_links_without_a_new_play() {
        let track = Track { id: "v1".into(), title: "Song".into(), ..Track::default() };
        let prefs = Prefs { buttons: [crate::discord::Page::Jam, crate::discord::Page::None], ..Prefs::default() };
        let mut song = DiscordSong { track: &track, artist_pic: None, app_icon: "vinyl", jam: None };
        let source = song.source(prefs.clone());
        assert!(song.unchanged(&source, &prefs, false));
        let album = Track { album: Some(Link { name: "Album".into(), id: None }), ..track.clone() };
        song.track = &album;
        assert!(!song.unchanged(&source, &prefs, false));
        song.track = &track;
        let badge = Badge { name: "Artist".into(), url: "https://img/a".into() };
        song.artist_pic = Some(&badge);
        assert!(!song.unchanged(&source, &prefs, false));
        song.artist_pic = None;
        song.app_icon = "cat";
        assert!(!song.unchanged(&source, &prefs, false));
        song.app_icon = "vinyl";
        song.jam = Some((crate::jam::SERVER, "ABC234"));
        assert!(!song.unchanged(&source, &prefs, false));
        let room = song.source(prefs.clone());
        let card = Card::new(&song.presence(false, (1000, None)), &prefs);
        assert_eq!(card.buttons[0].1, "https://jam.groova.cc/join#ABC234");
        assert!(song.unchanged(&room, &prefs, false));
        song.jam = Some((crate::jam::SECONDARY_SERVER, "ABC234"));
        assert!(!song.unchanged(&room, &prefs, false));
        song.jam = Some((crate::jam::SERVER, "ABC235"));
        assert!(!song.unchanged(&room, &prefs, false));
        song.jam = None;
        assert!(!song.unchanged(&room, &prefs, false));
    }

    #[test]
    fn discord_holds_back_only_the_name_while_typing() {
        let track = Track::default();
        let song = DiscordSong { track: &track, artist_pic: None, app_icon: "vinyl", jam: None };
        let source = song.source(Prefs::default());
        let mut prefs = Prefs { app_name: "Typing".into(), ..Prefs::default() };
        assert!(song.unchanged(&source, &prefs, true));
        assert!(!song.unchanged(&source, &prefs, false));
        prefs.hide_details = true;
        assert!(!song.unchanged(&source, &prefs, true));
    }

    #[test]
    fn a_play_only_needs_metadata_at_the_start_and_the_scrobble_mark() {
        use ScrobbleEvent::{NowPlaying, Scrobble};
        assert_eq!(scrobble_event(None, 1, false), Some(NowPlaying));
        assert_eq!(scrobble_event(Some((1, false)), 1, false), None);
        assert_eq!(scrobble_event(Some((1, false)), 1, true), Some(Scrobble));
        // Seeking back and across the mark doesn't count the same play again.
        for due in [false, true] {
            assert_eq!(scrobble_event(Some((1, true)), 1, due), None);
            assert_eq!(scrobble_event(Some((1, true)), 2, due), Some(NowPlaying));
        }
    }

    #[test]
    fn wayland_minimizes_because_it_cannot_hide() {
        assert_eq!(hide_command(true), egui::ViewportCommand::Minimized(true));
        assert_eq!(hide_command(false), egui::ViewportCommand::Visible(false));
    }

    #[test]
    fn stays_in_tray_until_focus_is_lost_and_regained() {
        let mut left = false;
        // Still focused just after minimizing: not back yet.
        assert!(!back_from_tray(true, &mut left));
        assert!(!back_from_tray(false, &mut left));
        assert!(!back_from_tray(false, &mut left));
        assert!(back_from_tray(true, &mut left));
        // Once only.
        assert!(!back_from_tray(true, &mut left));
    }
}
