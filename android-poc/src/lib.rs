//! Groova for Android. The desktop entry point previews the same UI without a native player.
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui;
use fluent_templates::fluent_bundle::{FluentBundle, FluentResource};

#[cfg(target_os = "android")]
mod android;
mod covers;
mod library;
#[path = "../../src/phone_link.rs"]
mod phone_link;
mod player;
mod resolve;
mod search;
mod visitor;

use library::{Import, Library};
use player::Player;
use search::{Item, Kind, Page, Request, Section};
use visitor::{Error, Visitor};

type Platform = dyn Fn(&str, &str, &str) -> Result<Option<String>, ()>;

macro_rules! tr {
    ($id:literal, $app:expr) => { $app.text($id) };
}
mod ui;

fn worker<T: Send + 'static>(ctx: &egui::Context, api: &Visitor, work: impl FnOnce(&Visitor) -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let (ctx, api) = (ctx.clone(), api.clone());
    std::thread::spawn(move || {
        if tx.send(work(&api)).is_ok() { ctx.request_repaint(); }
    });
    rx
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
enum Tab {
    #[default]
    Home,
    Search,
    Library,
    Queue,
}

#[derive(Default)]
struct Catalog {
    request: Option<Request>,
    title: Option<String>,
    sections: Vec<Section>,
    next: Option<String>,
    pending: Option<Receiver<Result<Page, Error>>>,
    error: Option<Error>,
}

impl Catalog {
    fn start(request: Request, api: &Visitor, ctx: &egui::Context) -> Self {
        let mut catalog = Self { request: Some(request), ..Default::default() };
        catalog.fetch(api, ctx);
        catalog
    }

    fn fetch(&mut self, api: &Visitor, ctx: &egui::Context) {
        let Some(request) = self.request.clone() else { return };
        let next = self.next.clone();
        self.error = None;
        self.pending = Some(worker(ctx, api, move |api| search::load(api, &request, next.as_deref())));
    }

    fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => self.error = Some(Error::Network),
            Ok(Err(error)) => self.error = Some(error),
            Ok(Ok(page)) => {
                if page.title.is_some() { self.title = page.title; }
                self.next = page.next;
                for section in page.sections {
                    if section.title.is_empty() && let Some(last) = self.sections.last_mut().filter(|s| s.title.is_empty()) {
                        last.items.extend(section.items);
                    } else {
                        self.sections.push(section);
                    }
                }
            }
        }
        self.pending = None;
    }
}

struct Collection {
    item: Item,
    catalog: Catalog,
}

struct App {
    messages: FluentBundle<FluentResource>,
    platform: Box<Platform>,
    api: Visitor,
    covers: covers::Covers,
    library: Library,
    player: Player,
    tab: Tab,
    home: Catalog,
    query: String,
    kind: Kind,
    editing: bool,
    results: Catalog,
    collection: Option<Collection>,
    import: Option<Import>,
    notice: Option<(String, Instant)>,
    remove: Option<usize>,
}

impl App {
    fn new(ctx: &egui::Context, dir: Option<PathBuf>, platform: Box<Platform>) -> Self {
        ui::style(ctx);
        static FILES: &[(&str, &[&str])] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));
        let mut messages = FluentBundle::new(vec!["en-US".parse().unwrap()]);
        for source in FILES.iter().find(|(lang, _)| *lang == "en-US").unwrap().1 {
            messages.add_resource(FluentResource::try_new((*source).to_owned()).expect("valid translations")).expect("unique translations");
        }
        Self {
            messages, platform, api: Visitor::new(), covers: Default::default(), library: Library::open(dir),
            player: Default::default(), tab: Tab::Home, home: Default::default(), query: String::new(), kind: Kind::Song,
            editing: false, results: Default::default(), collection: None, import: None, notice: None, remove: None,
        }
    }

    fn text(&self, id: &str) -> String {
        let pattern = self.messages.get_message(id).and_then(|message| message.value()).expect("translation exists");
        self.messages.format_pattern(pattern, None, &mut Vec::new()).into_owned()
    }

    fn notify(&mut self, message: String) {
        self.notice = Some((message, Instant::now() + Duration::from_secs(4)));
    }

    fn stop_import(&mut self) {
        if self.import.take().is_some() {
            let _ = (self.platform)("advertise", "", "");
        }
    }

    fn navigate(&mut self, tab: Tab) {
        self.tab = tab;
        self.collection = None;
        self.stop_import();
        self.remove = None;
    }

    fn search(&mut self, ctx: &egui::Context) {
        self.editing = false;
        self.navigate(Tab::Search);
        self.query = self.query.trim().chars().take(512).collect();
        if let Some(item) = search::playlist_link(&self.query) {
            self.open(item, ctx);
        } else if !self.query.is_empty() {
            self.results = Catalog::start(Request::Search(self.query.clone(), self.kind), &self.api, ctx);
        } else {
            self.results = Catalog::default();
        }
    }

    fn open(&mut self, item: Item, ctx: &egui::Context) {
        let catalog = Catalog::start(Request::Collection(item.id.clone()), &self.api, ctx);
        self.collection = Some(Collection { item, catalog });
    }

    fn open_import(&mut self, index: usize) {
        let section = library::songs(&self.library.lists()[index]);
        let item = Item { kind: Kind::Playlist, id: format!("local:{index}"), title: section.title, ..Default::default() };
        let catalog = Catalog { sections: vec![Section { title: String::new(), items: section.items }], ..Default::default() };
        self.collection = Some(Collection { item, catalog });
    }

    fn poll_import(&mut self) {
        let Some(import) = &self.import else { return };
        if import.canceled() {
            self.stop_import();
            return;
        }
        let result = match import.result.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(std::io::ErrorKind::BrokenPipe.into()),
            Ok(result) => result,
        };
        self.stop_import();
        let Ok((list, mut link)) = result else {
            self.notify(tr!("mobile-import-failed", self));
            return;
        };
        let index = self.library.lists().iter().position(|l| *l == list).unwrap_or_default();
        if self.library.import(list).is_ok() {
            std::thread::spawn(move || { let _ = link.send(b"ok"); });
            self.open_import(index);
        } else {
            self.notify(tr!("mobile-save-failed", self));
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if self.home.request.is_none() { self.home = Catalog::start(Request::Home, &self.api, ctx); }
        self.home.poll();
        self.results.poll();
        if let Some(c) = &mut self.collection {
            c.catalog.poll();
            if let Some(title) = c.catalog.title.take() { c.item.title = title; }
        }
        self.covers.poll(ctx);
        self.player.poll(&self.api, &*self.platform, ctx);
        self.poll_import();
        if self.editing {
            match (self.platform)("query", "", "") {
                Ok(None) => ctx.request_repaint_after(Duration::from_millis(150)),
                Ok(Some(query)) if !query.trim().is_empty() => {
                    self.query = query;
                    self.search(ctx);
                }
                _ => self.editing = false,
            }
        }
        if let Some((_, until)) = self.notice.as_ref() {
            if let Some(remaining) = until.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(remaining);
            } else { self.notice = None; }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.input(|i| i.key_pressed(egui::Key::BrowserBack) || i.key_pressed(egui::Key::Escape)) {
            if self.collection.is_some() || self.import.is_some() || self.remove.is_some() {
                self.navigate(self.tab);
            } else if self.tab != Tab::Home {
                self.navigate(Tab::Home);
            } else {
                let _ = (self.platform)("background", "", "");
            }
        }
        self.poll(ui.ctx());
        self.draw(ui);
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let options = eframe::NativeOptions { android_app: Some(app.clone()), ..Default::default() };
    if let Err(error) = eframe::run_native("Groova", options, Box::new(move |cc| {
        let dir = app.internal_data_path();
        let platform = Box::new(move |action: &str, value: &str, extra: &str| android::command(&app, action, value, extra));
        Ok(Box::new(App::new(&cc.egui_ctx, dir, platform)))
    })) {
        eprintln!("Groova Android: {error}");
    }
}

#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result {
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([390., 780.]), ..Default::default() };
    eframe::run_native("Groova", options, Box::new(|cc| {
        let dir = std::env::var_os("YTM_DATA_DIR").map(PathBuf::from).map(|p| p.join("mobile-preview"));
        Ok(Box::new(App::new(&cc.egui_ctx, dir, Box::new(|_, _, _| Err(())))))
    }))
}
