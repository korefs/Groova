use eframe::egui;
use fluent_templates::fluent_bundle::{FluentBundle, FluentResource};

static FILES: &[(&str, &[&str])] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

struct App {
    messages: FluentBundle<FluentResource>,
}

impl Default for App {
    fn default() -> Self {
        let mut messages = FluentBundle::new(vec!["en-US".parse().unwrap()]);
        for source in FILES.iter().find(|(lang, _)| *lang == "en-US").unwrap().1 {
            messages.add_resource(FluentResource::try_new((*source).to_owned()).expect("valid translations")).expect("unique translations");
        }
        Self { messages }
    }
}

impl App {
    fn text(&self, id: &str) -> String {
        let pattern = self.messages.get_message(id).and_then(|message| message.value()).expect("translation exists");
        self.messages.format_pattern(pattern, None, &mut Vec::new()).into_owned()
    }
}

macro_rules! tr {
    ($id:literal, $app:expr) => { $app.text($id) };
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("status_bar_space").show(ui, |ui| { ui.set_height(32.0); });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Groova");
            ui.add_space(16.0);
            ui.label(tr!("android-poc-title", self));
            ui.add_space(8.0);
            ui.label(tr!("android-poc-scope", self));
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
