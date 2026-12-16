#[cfg(any(target_os = "android", test))]
mod resolve;
#[cfg(any(target_os = "android", test))]
mod search;
#[cfg(any(target_os = "android", test))]
mod library;
#[cfg(target_os = "android")]
mod auth_android;

#[cfg(target_os = "android")]
fn download_music(video_id: &str) -> Result<Vec<u8>, ()> {
    use std::io::Read;
    const MAX_BYTES: u64 = 32 * 1024 * 1024;
    let url = resolve::resolve_audio(video_id).map_err(|_| ())?;
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build().map_err(|_| ())?;
    let response = client.get(url).send().and_then(|r| r.error_for_status()).map_err(|_| ())?;
    if response.content_length().is_some_and(|size| size > MAX_BYTES) { return Err(()); }
    let mut bytes = Vec::new();
    response.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| ())?;
    if bytes.len() as u64 > MAX_BYTES { return Err(()); }
    Ok(bytes)
}

use eframe::egui;
use fluent_templates::fluent_bundle::{FluentBundle, FluentResource};

static FILES: &[(&str, &[&str])] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

struct App {
    messages: FluentBundle<FluentResource>,
    status: Option<&'static str>,
    video_id: String,
    query: String,
    #[cfg(target_os = "android")]
    results: Vec<search::Track>,
    #[cfg(target_os = "android")]
    searching: Option<std::sync::mpsc::Receiver<Result<Vec<search::Track>, search::SearchError>>>,
    #[cfg(target_os = "android")]
    pending: Option<std::sync::mpsc::Receiver<Result<Vec<u8>, ()>>>,
    #[cfg(target_os = "android")]
    audio: Option<(rodio::MixerDeviceSink, rodio::Player)>,
    #[cfg(target_os = "android")]
    auth: Option<winit::platform::android::activity::AndroidApp>,
    #[cfg(target_os = "android")]
    auth_waiting: bool,
    #[cfg(target_os = "android")]
    token: Option<String>,
    #[cfg(target_os = "android")]
    library_pending: Option<std::sync::mpsc::Receiver<Result<library::Page<library::Playlist>, library::LibraryError>>>,
    #[cfg(target_os = "android")]
    playlists: Vec<library::Playlist>,
    #[cfg(target_os = "android")]
    playlist_pending: Option<std::sync::mpsc::Receiver<Result<library::Page<search::Track>, library::LibraryError>>>,
}

impl Default for App {
    fn default() -> Self {
        let mut messages = FluentBundle::new(vec!["en-US".parse().unwrap()]);
        for source in FILES.iter().find(|(lang, _)| *lang == "en-US").unwrap().1 {
            messages.add_resource(FluentResource::try_new((*source).to_owned()).expect("valid translations")).expect("unique translations");
        }
        Self {
            messages,
            status: None,
            video_id: String::new(),
            query: String::new(),
            #[cfg(target_os = "android")]
            results: Vec::new(),
            #[cfg(target_os = "android")]
            searching: None,
            #[cfg(target_os = "android")]
            pending: None,
            #[cfg(target_os = "android")]
            audio: None,
            #[cfg(target_os = "android")]
            auth: None,
            #[cfg(target_os = "android")]
            auth_waiting: false,
            #[cfg(target_os = "android")]
            token: None,
            #[cfg(target_os = "android")]
            library_pending: None,
            #[cfg(target_os = "android")]
            playlists: Vec::new(),
            #[cfg(target_os = "android")]
            playlist_pending: None,
        }
    }
}

impl App {
    fn text(&self, id: &str) -> String {
        let pattern = self.messages.get_message(id).and_then(|message| message.value()).expect("translation exists");
        self.messages.format_pattern(pattern, None, &mut Vec::new()).into_owned()
    }

    fn play_tone(&mut self) {
        #[cfg(target_os = "android")]
        {
            use rodio::Source;
            self.pending = None;
            self.audio = None;
            match rodio::DeviceSinkBuilder::open_default_sink() {
                Ok(sink) => {
                    let player = rodio::Player::connect_new(sink.mixer());
                    player.append(rodio::source::SineWave::new(440.0).take_duration(std::time::Duration::from_secs(5)).amplify(0.1));
                    self.audio = Some((sink, player));
                    self.status = Some("playing");
                }
                Err(_) => self.status = Some("failed"),
            }
        }
        #[cfg(not(target_os = "android"))]
        { self.status = Some("unavailable"); }
    }

    fn stop_tone(&mut self) {
        #[cfg(target_os = "android")]
        { self.pending = None; self.audio = None; }
        self.status = Some("stopped");
    }

    fn search_music(&mut self, _ctx: egui::Context) {
        #[cfg(target_os = "android")]
        {
            let query = self.query.trim().to_owned();
            let (send, receive) = std::sync::mpsc::channel();
            self.searching = Some(receive);
            self.results.clear();
            self.status = Some("searching");
            std::thread::spawn(move || {
                let result = search::search(&query);
                let _ = send.send(result);
                _ctx.request_repaint();
            });
        }
        #[cfg(not(target_os = "android"))]
        { self.status = Some("music-unavailable"); }
    }

    #[cfg(target_os = "android")]
    fn poll_search(&mut self) {
        let result = self.searching.as_ref().and_then(|pending| match pending.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(search::SearchError::RequestFailed)),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        });
        if let Some(result) = result {
            self.searching = None;
            match result {
                Ok(tracks) => {
                    self.status = Some(if tracks.is_empty() { "search-empty" } else { "search-done" });
                    self.results = tracks;
                }
                Err(_) => self.status = Some("search-failed"),
            }
        }
    }

    #[cfg(target_os = "android")]
    fn begin_authorization(&mut self) {
        if self.auth_waiting { return; }
        match self.auth.as_ref().map(auth_android::request_youtube_authorization) {
            Some(Ok(true)) => { self.auth_waiting = true; self.status = Some("auth-loading"); }
            _ => self.status = Some("auth-failed"),
        }
    }

    #[cfg(target_os = "android")]
    fn poll_authorization(&mut self, ctx: &egui::Context) {
        if !self.auth_waiting { return; }
        let result = self.auth.as_ref().map(auth_android::take_youtube_authorization_result);
        match result {
            Some(Ok(None)) => ctx.request_repaint_after(std::time::Duration::from_millis(300)),
            Some(Ok(Some(value))) => {
                self.auth_waiting = false;
                if let Some(token) = value.strip_prefix("ok:").filter(|token| !token.is_empty()) {
                    self.token = Some(token.to_owned());
                    self.load_library(ctx.clone());
                } else { self.status = Some("auth-failed"); }
            }
            _ => { self.auth_waiting = false; self.status = Some("auth-failed"); }
        }
    }

    #[cfg(target_os = "android")]
    fn load_library(&mut self, ctx: egui::Context) {
        let Some(token) = self.token.clone() else { return };
        let (send, receive) = std::sync::mpsc::channel();
        self.library_pending = Some(receive);
        self.status = Some("library-loading");
        std::thread::spawn(move || {
            let result = library::LibraryClient::new().and_then(|client| client.playlists(&token, None, 50));
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    #[cfg(target_os = "android")]
    fn load_playlist(&mut self, id: String, ctx: egui::Context) {
        let Some(token) = self.token.clone() else { return };
        let (send, receive) = std::sync::mpsc::channel();
        self.playlist_pending = Some(receive);
        self.status = Some("library-loading");
        std::thread::spawn(move || {
            let result = library::LibraryClient::new().and_then(|client| client.playlist_items(&token, &id, None, 50));
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    #[cfg(target_os = "android")]
    fn poll_library(&mut self) {
        if let Some(result) = self.library_pending.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(value) => Some(value),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(library::LibraryError::RequestFailed)),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        }) {
            self.library_pending = None;
            match result {
                Ok(page) => { self.playlists = page.items; self.status = Some("library-ready"); }
                Err(_) => self.status = Some("library-failed"),
            }
        }
        if let Some(result) = self.playlist_pending.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(value) => Some(value),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(library::LibraryError::RequestFailed)),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        }) {
            self.playlist_pending = None;
            match result {
                Ok(page) => { self.results = page.items; self.status = Some("search-done"); }
                Err(_) => self.status = Some("library-failed"),
            }
        }
    }

    fn play_music(&mut self, _ctx: egui::Context) {
        #[cfg(target_os = "android")]
        {
            let video_id = self.video_id.trim().to_owned();
            self.audio = None;
            let (send, receive) = std::sync::mpsc::channel();
            self.pending = Some(receive);
            self.status = Some("loading");
            std::thread::spawn(move || {
                let result = download_music(&video_id);
                let _ = send.send(result);
                _ctx.request_repaint();
            });
        }
        #[cfg(not(target_os = "android"))]
        { self.status = Some("music-unavailable"); }
    }

    #[cfg(target_os = "android")]
    fn poll_music(&mut self) {
        let result = self.pending.as_ref().and_then(|pending| match pending.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(())),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        });
        if let Some(result) = result {
            self.pending = None;
            let played = result.and_then(|bytes| {
                let decoder = rodio::Decoder::try_from(std::io::Cursor::new(bytes)).map_err(|_| ())?;
                let sink = rodio::DeviceSinkBuilder::open_default_sink().map_err(|_| ())?;
                let player = rodio::Player::connect_new(sink.mixer());
                player.append(decoder);
                self.audio = Some((sink, player));
                Ok(())
            });
            self.status = Some(if played.is_ok() { "music-playing" } else { "music-failed" });
        }
    }
}

macro_rules! tr {
    ($id:literal, $app:expr) => { $app.text($id) };
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "android")]
        { self.poll_music(); self.poll_search(); self.poll_library(); self.poll_authorization(ui.ctx()); }
        egui::Panel::top("status_bar_space").show(ui, |ui| { ui.set_height(32.0); });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Groova");
            ui.add_space(16.0);
            ui.label(tr!("android-poc-title", self));
            ui.add_space(8.0);
            ui.label(tr!("android-poc-scope", self));
            ui.add_space(16.0);
            #[cfg(target_os = "android")]
            {
                if self.token.is_some() {
                    if ui.button(tr!("android-poc-sign-out", self)).clicked() {
                        self.token = None;
                        self.playlists.clear();
                        self.results.clear();
                        self.library_pending = None;
                        self.playlist_pending = None;
                        self.status = None;
                    }
                    ui.label(tr!("android-poc-library", self));
                    let mut selected = None;
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        for playlist in &self.playlists {
                            if ui.button(&playlist.title).clicked() { selected = Some(playlist.id.clone()); }
                        }
                    });
                    if let Some(id) = selected { self.load_playlist(id, ui.ctx().clone()); }
                } else if ui.button(tr!("android-poc-sign-in", self)).clicked() {
                    self.begin_authorization();
                }
            }
            ui.label(tr!("android-poc-search-label", self));
            ui.text_edit_singleline(&mut self.query);
            if ui.button(tr!("android-poc-search", self)).clicked() {
                self.search_music(ui.ctx().clone());
            }
            #[cfg(target_os = "android")]
            {
                let mut selected = None;
                egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                    for track in &self.results {
                        let label = if track.artist.is_empty() { track.title.clone() } else { format!("{} — {}", track.title, track.artist) };
                        if ui.button(label).clicked() { selected = Some(track.id.clone()); }
                    }
                });
                if let Some(id) = selected {
                    self.video_id = id;
                    self.play_music(ui.ctx().clone());
                }
            }
            ui.label(tr!("android-poc-video-id", self));
            ui.text_edit_singleline(&mut self.video_id);
            if ui.button(tr!("android-poc-play", self)).clicked() {
                self.play_music(ui.ctx().clone());
            }
            #[cfg(target_os = "android")]
            if let Some((_, player)) = &self.audio {
                ui.horizontal(|ui| {
                    if player.is_paused() {
                        if ui.button(tr!("android-poc-resume", self)).clicked() { player.play(); }
                    } else if ui.button(tr!("android-poc-pause", self)).clicked() {
                        player.pause();
                    }
                    let elapsed = player.get_pos().as_secs();
                    ui.label(format!("{}:{:02}", elapsed / 60, elapsed % 60));
                });
                if !player.is_paused() && !player.empty() {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                }
            }
            if ui.button(tr!("android-poc-stop", self)).clicked() {
                self.stop_tone();
            }
            ui.add_space(16.0);
            if ui.button(tr!("android-poc-play-tone", self)).clicked() {
                self.play_tone();
            }
            if ui.button(tr!("android-poc-stop-tone", self)).clicked() {
                self.stop_tone();
            }
            if let Some(status) = self.status {
                let message = match status {
                    "auth-loading" => tr!("android-poc-auth-loading", self),
                    "auth-failed" => tr!("android-poc-auth-failed", self),
                    "library-loading" => tr!("android-poc-library-loading", self),
                    "library-ready" => tr!("android-poc-library-ready", self),
                    "library-failed" => tr!("android-poc-library-failed", self),
                    "searching" => tr!("android-poc-searching", self),
                    "search-empty" => tr!("android-poc-search-empty", self),
                    "search-done" => tr!("android-poc-search-done", self),
                    "search-failed" => tr!("android-poc-search-failed", self),
                    "loading" => tr!("android-poc-loading", self),
                    "music-playing" => tr!("android-poc-music-playing", self),
                    "music-failed" => tr!("android-poc-music-failed", self),
                    "music-unavailable" => tr!("android-poc-music-unavailable", self),
                    "playing" => tr!("android-poc-tone-playing", self),
                    "failed" => tr!("android-poc-tone-failed", self),
                    "unavailable" => tr!("android-poc-tone-unavailable", self),
                    _ => tr!("android-poc-tone-stopped", self),
                };
                ui.label(message);
            }
        });
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let options = eframe::NativeOptions { android_app: Some(app.clone()), ..Default::default() };
    if let Err(error) = eframe::run_native("Groova", options, Box::new(move |_| Ok(Box::new(App { auth: Some(app), ..Default::default() })))) {
        eprintln!("Groova Android PoC: {error}");
    }
}

#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result {
    eframe::run_native("Groova Android PoC", eframe::NativeOptions::default(), Box::new(|_| Ok(Box::new(App::default()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poc_messages_exist() {
        let app = App::default();
        assert!(!app.text("android-poc-title").is_empty());
        assert!(!app.text("android-poc-scope").is_empty());
    }
}
