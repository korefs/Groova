#[cfg(any(target_os = "android", test))]
mod resolve;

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
    #[cfg(target_os = "android")]
    pending: Option<std::sync::mpsc::Receiver<Result<Vec<u8>, ()>>>,
    #[cfg(target_os = "android")]
    audio: Option<(rodio::MixerDeviceSink, rodio::Player)>,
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
            #[cfg(target_os = "android")]
            pending: None,
            #[cfg(target_os = "android")]
            audio: None,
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
        self.poll_music();
        egui::Panel::top("status_bar_space").show(ui, |ui| { ui.set_height(32.0); });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Groova");
            ui.add_space(16.0);
            ui.label(tr!("android-poc-title", self));
            ui.add_space(8.0);
            ui.label(tr!("android-poc-scope", self));
            ui.add_space(16.0);
            ui.label(tr!("android-poc-video-id", self));
            ui.text_edit_singleline(&mut self.video_id);
            if ui.button(tr!("android-poc-play", self)).clicked() {
                self.play_music(ui.ctx().clone());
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
    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    if let Err(error) = eframe::run_native("Groova", options, Box::new(|_| Ok(Box::new(App::default())))) {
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
