//! Groova Mobile. Android and iOS run the same app; the desktop preview has no decoder.
use std::sync::Arc;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui;
use language::Messages;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
mod ios;
mod covers;
mod language;
mod library;
mod list_file;
mod lyrics;
mod offline;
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

type Platform = dyn Fn(&str, &str, &str) -> Result<Option<String>, ()> + Send + Sync;

macro_rules! tr {
    ($id:literal, $app:expr) => { $app.messages.text($id) };
    ($id:literal, $app:expr, $($name:ident = $value:expr),+) => {{
        let mut args = fluent_templates::fluent_bundle::FluentArgs::new();
        $(args.set(stringify!($name), $value);)+
        $app.messages.format($id, Some(&args))
    }};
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
    related: Vec<Section>,
    next: Option<String>,
    pending: Option<Receiver<Result<Page, Error>>>,
    error: Option<Error>,
    find: Option<search::Matches>,
}

impl Catalog {
    fn start(request: Request, api: &Visitor, ctx: &egui::Context) -> Self {
        let mut catalog = Self::for_request(request);
        catalog.fetch(api, ctx);
        catalog
    }

    fn for_request(request: Request) -> Self {
        let mut catalog = Self::default();
        // A public song link already identifies the track. The user can open
        // the official player even if guest metadata is slow or unavailable.
        if let Request::Song(id) = &request && resolve::valid_video_id(id) {
            let song = Item { id: id.clone(), title: id.clone(), ..Default::default() };
            catalog.sections.push(Section { title: String::new(), items: vec![song] });
        }
        catalog.request = Some(request);
        catalog
    }

    fn fetch(&mut self, api: &Visitor, ctx: &egui::Context) {
        let Some(request) = self.request.clone() else { return };
        let next = self.next.clone();
        self.error = None;
        self.pending = Some(worker(ctx, api, move |api| search::load(api, &request, next.as_deref())));
    }

    fn refresh_find(&mut self) {
        if let Some(find) = self.find.take() {
            self.find = search::Matches::new(find.query, &self.sections);
        }
    }

    // Return true only on the frame that installs a successful page.
    fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else { return false };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => self.error = Some(Error::Network),
            Ok(Err(error)) => self.error = Some(error),
            Ok(Ok(page)) => {
                if matches!(self.request, Some(Request::Song(_))) && !page.sections.is_empty() {
                    self.sections.clear(); // Replace the public ID placeholder instead of queueing it twice.
                }
                if page.title.is_some() { self.title = page.title; }
                self.next = page.next;
                self.related.extend(page.related);
                for section in page.sections {
                    if section.title.is_empty() && let Some(last) = self.sections.last_mut().filter(|s| s.title.is_empty()) {
                        last.items.extend(section.items);
                    } else {
                        self.sections.push(section);
                    }
                }
                self.refresh_find();
                self.pending = None;
                return true;
            }
        }
        self.pending = None;
        false
    }
}

#[derive(Default)]
struct Collection {
    item: Item,
    catalog: Catalog,
    personal: Option<usize>,
    titles: Option<Receiver<Vec<Item>>>,
    lookup_offset: usize,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    find_input: String,
}

impl Collection {
    fn set_find(&mut self, query: &str) {
        self.catalog.find = search::Matches::new(query.trim().chars().take(512).collect(), &self.catalog.sections);
    }

    fn refresh_personal(&mut self, library: &Library) {
        if let Some(index) = self.personal {
            self.catalog.sections[0].items.clone_from(&library.playlists()[index].items);
            self.catalog.refresh_find();
        }
    }

    // Don't silently copy just one page or the filtered subset of a collection.
    fn copy_source(&self) -> Option<&[Item]> {
        let catalog = &self.catalog;
        if self.personal.is_some() || !matches!(self.item.kind, Kind::Playlist | Kind::Album)
            || catalog.pending.is_some() || catalog.error.is_some() || catalog.next.is_some() || catalog.find.is_some() { return None; }
        let [section] = catalog.sections.as_slice() else { return None };
        if section.items.is_empty() || section.items.len() > 20_000 { return None; }
        Some(&section.items)
    }
}

#[test]
fn linked_song_is_available_before_metadata_and_is_never_duplicated() {
    let id = "mZdfvOuRvFc";
    let mut catalog = Catalog::for_request(Request::Song(id.into()));
    let mut deliver = |reply| {
        let (tx, rx) = mpsc::channel();
        catalog.pending = Some(rx);
        assert!(tx.send(reply).is_ok());
        catalog.poll();
        assert_eq!(catalog.sections.len(), 1);
        assert_eq!(catalog.sections[0].items.len(), 1);
        let track = &catalog.sections[0].items[0];
        assert_eq!(track.id, id);
        track.title.clone()
    };
    assert_eq!(deliver(Err(Error::Network)), id);
    assert_eq!(deliver(Ok(Page::default())), id);
    let track = Item { id: id.into(), title: "Superheroes".into(), ..Default::default() };
    let page = Page { sections: vec![Section { title: String::new(), items: vec![track] }], ..Default::default() };
    assert_eq!(deliver(Ok(page)), "Superheroes");
    assert!(Catalog::for_request(Request::Song("groova-local:private".into())).sections.is_empty());
}

#[test]
fn find_tracks_new_pages_and_the_original_occurrence_after_an_edit() {
    let song = Item { id: "mZdfvOuRvFc".into(), title: "Superheroes".into(), ..Default::default() };
    let other = Item { id: "_l3v7ZyJZUI".into(), title: "Blinding Lights".into(), ..Default::default() };
    let mut list = Collection::default();
    let section = |items| Section { title: String::new(), items };
    list.catalog.sections.push(section(vec![song.clone(), other.clone()]));
    list.set_find("super");
    let (tx, rx) = mpsc::channel();
    list.catalog.pending = Some(rx);
    let page = Page { sections: vec![section(vec![song, other])], ..Default::default() };
    assert!(tx.send(Ok(page)).is_ok());
    list.catalog.poll();
    let matches = list.catalog.find.as_ref().unwrap();
    assert_eq!(matches.rows, [vec![0, 2]]);

    let dir = std::env::temp_dir().join(format!("groova-find-{}", std::process::id()));
    let mut library = Library::open(Some(dir.clone()));
    library.save_queue("Mix", &list.catalog.sections[0].items).unwrap();
    list.personal = Some(0);
    library.remove_song(0, matches.rows[0][1]).unwrap();
    list.refresh_personal(&library);
    let matches = list.catalog.find.as_ref().unwrap();
    assert_eq!(matches.rows, [vec![0]]);
    assert_eq!((matches.found, matches.total), (1, 3));
    assert_eq!(list.catalog.sections[0].items[1].title, "Blinding Lights");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn editable_copies_require_a_complete_unfiltered_collection() {
    let mut list = Collection::default();
    list.item.kind = Kind::Album;
    list.catalog.request = Some(Request::Collection(Kind::Album, "album".into()));
    assert!(list.copy_source().is_none());
    let song = Item { id: "mZdfvOuRvFc".into(), title: "Superheroes".into(), ..Default::default() };
    list.catalog.sections.push(Section { title: String::new(), items: vec![song.clone(), song] });
    list.catalog.next = Some("next".into());
    assert!(list.copy_source().is_none());
    list.catalog.next = None;
    list.set_find("super");
    assert!(list.copy_source().is_none());
    list.set_find("");
    assert_eq!(list.copy_source().unwrap().len(), 2);
    list.personal = Some(0);
    assert!(list.copy_source().is_none());
}

enum Edit {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    Search,
    #[cfg(any(target_os = "android", target_os = "ios"))]
    Find(String),
    Name(Arc<Vec<Item>>),
    Rename(usize),
}

#[derive(Clone, Copy)]
enum Document { Audio, Playlist }

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Imported(usize),
    Personal(usize),
}

struct App {
    messages: Messages,
    platform: Arc<Platform>,
    api: Visitor,
    covers: covers::Covers,
    library: Library,
    player: Player,
    lyrics: lyrics::Lyrics,
    show_lyrics: bool,
    settings: bool,
    tab: Tab,
    home: Catalog,
    query: String,
    kind: Kind,
    editing: Option<Edit>,
    picking: Option<Document>,
    reading: Option<Receiver<Option<Section>>>,
    delete_audio: Option<String>,
    results: Catalog,
    collection: Option<Collection>,
    import: Option<Import>,
    notice: Option<(String, Instant)>,
    remove: Option<List>,
    song_menu: Option<(Item, Option<usize>)>,
}

impl App {
    fn new(ctx: &egui::Context, dir: Option<PathBuf>, platform: Arc<Platform>) -> Self {
        ui::style(ctx);
        if let Some(dir) = &dir { offline::init(dir); }
        let library = Library::open(dir);
        ui::set_theme(ctx, library.theme());
        let messages = Messages::load(library.language(), &*platform);
        let mut api = Visitor::new();
        api.language = messages.catalog;
        let ctx = ctx.clone();
        let player = Player::new(api.clone(), platform.clone(), move || ctx.request_repaint());
        let app = Self {
            messages, platform, api, covers: Default::default(), library,
            lyrics: Default::default(), show_lyrics: false, settings: false,
            player, tab: Tab::Home, home: Default::default(), query: String::new(), kind: Kind::Song,
            editing: None, picking: None, reading: None, delete_audio: None, results: Default::default(), collection: None,
            import: None, notice: None, remove: None, song_menu: None,
        };
        app.player_labels();
        if app.library.prefer_youtube() { app.player.prefer_youtube(true); }
        app
    }

    fn player_labels(&self) {
        let _ = (self.platform)("youtubeLabels", &tr!("ui-close", self), &tr!("mobile-youtube-retry", self));
    }

    fn change_language(&mut self, preference: Option<&str>, ctx: &egui::Context) {
        if self.library.set_language(preference).is_err() {
            self.notify(tr!("mobile-save-failed", self));
            return;
        }
        self.messages = Messages::load(preference, &*self.platform);
        self.player_labels();
        if self.api.language != self.messages.catalog {
            // Discard pending pages and continuation tokens in the old language.
            // Leave the playback worker and its active queue alone.
            self.api.language = self.messages.catalog;
            self.home = Catalog::start(Request::Home, &self.api, ctx);
            if let Some(request) = self.results.request.take() {
                self.results = Catalog::start(request, &self.api, ctx);
            }
        }
        ctx.request_repaint();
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
        self.settings = false;
        self.show_lyrics = false;
        self.collection = None;
        self.stop_import();
        self.remove = None;
        self.song_menu = None;
        self.delete_audio = None;
    }

    fn search(&mut self, ctx: &egui::Context) {
        self.navigate(Tab::Search);
        self.query = self.query.trim().chars().take(512).collect();
        if let Some(item) = search::public_link(&self.query) {
            self.query.clear();
            self.results = Catalog::default();
            if item.kind == Kind::Song {
                self.kind = Kind::Song;
                self.results = Catalog::start(Request::Song(item.id), &self.api, ctx);
            } else { self.open(item, ctx); }
        } else if self.query.contains("://") {
            self.results = Catalog::default();
            self.notify(tr!("mobile-invalid-link", self));
        } else if !self.query.is_empty() {
            self.results = Catalog::start(Request::Search(self.query.clone(), self.kind), &self.api, ctx);
        } else {
            self.results = Catalog::default();
        }
    }

    fn open(&mut self, item: Item, ctx: &egui::Context) {
        let catalog = Catalog::start(Request::Collection(item.kind, item.id.clone()), &self.api, ctx);
        self.collection = Some(Collection { item, catalog, ..Default::default() });
    }

    fn open_list(&mut self, list: List) {
        let (id, section) = match list {
            List::Imported(i) => (format!("import:{i}"), library::songs(self.library.lists()[i].list())),
            List::Personal(i) => (format!("playlist:{i}"), self.library.playlists()[i].clone()),
        };
        let item = Item { kind: Kind::Playlist, id, title: section.title, ..Default::default() };
        let catalog = Catalog { sections: vec![Section { title: String::new(), items: section.items }], ..Default::default() };
        let personal = if let List::Personal(i) = list { Some(i) } else { None };
        self.collection = Some(Collection { item, catalog, personal, ..Default::default() });
    }

    fn poll_document(&mut self, ctx: &egui::Context) {
        if let Some(kind) = self.picking {
            let value = match (self.platform)("picked", "", "") {
                Ok(None) => { ctx.request_repaint_after(Duration::from_millis(250)); return; }
                Ok(Some(value)) => value,
                Err(_) => "error".to_owned(),
            };
            self.picking = None;
            if value.is_empty() { return; }
            match kind {
                Document::Audio => {
                    if self.library.add_audio(&value).is_err() { self.notify(tr!("mobile-file-failed", self)); }
                }
                Document::Playlist => self.reading = Some(worker(ctx, &self.api, move |_| list_file::read(&value))),
            }
        }
        let Some(rx) = &self.reading else { return };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            other => other.ok().flatten(),
        };
        self.reading = None;
        if let Some(section) = result {
            if self.library.save_queue(&section.title, &section.items).is_ok() {
                self.navigate(Tab::Library);
                self.open_list(List::Personal(0));
            } else { self.notify(tr!("mobile-save-failed", self)); }
        } else { self.notify(tr!("mobile-list-failed", self)); }
    }

    fn poll_titles(&mut self) {
        let Some(c) = &mut self.collection else { return };
        let (Some(index), Some(rx)) = (c.personal, &c.titles) else { return };
        let titles = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            other => other.unwrap_or_default(),
        };
        c.titles = None;
        if titles.is_empty() { self.notify(tr!("mobile-list-missing", self)); }
        else { self.apply_titles(Some(index), titles); }
    }

    fn apply_titles(&mut self, playlist: Option<usize>, titles: Vec<Item>) {
        if let Some((song, _)) = &mut self.song_menu && let Some(found) = list_file::replacement(song, &titles) {
            song.clone_from(found);
        }
        if self.library.update_titles(playlist, &titles).is_err() {
            self.notify(tr!("mobile-save-failed", self));
        } else if playlist.is_some() && let Some(c) = &mut self.collection {
            c.refresh_personal(&self.library);
        }
        self.player.update_titles(titles);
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
        match self.library.import(list, &*self.platform) {
            Ok(index) => {
                std::thread::spawn(move || { let _ = link.send(b"ok"); });
                self.open_list(List::Imported(index));
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => self.notify(tr!("mobile-pair-failed", self)),
            Err(_) => self.notify(tr!("mobile-save-failed", self)),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if self.home.request.is_none() { self.home = Catalog::start(Request::Home, &self.api, ctx); }
        self.home.poll();
        let new_results = self.results.poll();
        if let Some(c) = &mut self.collection {
            c.catalog.poll();
            if let Some(title) = c.catalog.title.take() { c.item.title = title; }
        }
        self.covers.poll(ctx);
        self.player.refresh();
        if !self.lyrics.id.is_empty() && self.player.current().is_none_or(|track| track.id != self.lyrics.id) {
            self.lyrics = Default::default();
        }
        while let Ok(song) = self.player.started.try_recv() {
            if self.library.remember(song).is_err() { self.notify(tr!("mobile-save-failed", self)); }
        }
        if new_results && matches!(self.results.request, Some(Request::Song(_)))
            && let Some(section) = self.results.sections.first() {
            self.apply_titles(None, section.items.clone());
        }
        self.poll_import();
        self.poll_document(ctx);
        self.poll_titles();
        if let Some(edit) = self.editing.take() {
            match (self.platform)("query", "", "") {
                Ok(None) => {
                    self.editing = Some(edit);
                    ctx.request_repaint_after(Duration::from_millis(150));
                }
                Ok(Some(query)) if !query.trim().is_empty() => match edit {
                    #[cfg(any(target_os = "android", target_os = "ios"))]
                    Edit::Search => {
                        self.query = query;
                        self.search(ctx);
                    }
                    #[cfg(any(target_os = "android", target_os = "ios"))]
                    Edit::Find(id) => {
                        if let Some(c) = &mut self.collection && c.item.id == id { c.set_find(&query); }
                    }
                    Edit::Rename(index) => {
                        if let Some(c) = &mut self.collection && c.personal == Some(index) {
                            if self.library.rename_playlist(index, &query).is_ok() {
                                c.item.title.clone_from(&self.library.playlists()[index].title);
                                self.notify(tr!("status-playlist-updated", self));
                            } else { self.notify(tr!("mobile-save-failed", self)); }
                        }
                    }
                    Edit::Name(tracks) => {
                        if self.library.save_queue(&query, &tracks).is_ok() {
                            if self.collection.is_some() {
                                self.navigate(Tab::Library);
                                self.open_list(List::Personal(0));
                            }
                            self.notify(tr!("mobile-saved-queue", self));
                        } else { self.notify(tr!("mobile-save-failed", self)); }
                    }
                },
                _ => (), // Canceled, including a dismissed native keyboard.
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
    #[cfg(target_os = "ios")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Ok(Some(viewport)) = (self.platform)("viewport", "", "") {
            // Before the first frame and on screen changes, the context still
            // holds the previous frame's scale. Use the incoming one for touches.
            let scale = input.viewport().native_pixels_per_point.map_or_else(|| ctx.pixels_per_point(), |n| n * ctx.zoom_factor());
            ui::ios_viewport(input, &viewport, scale);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.input(|i| i.key_pressed(egui::Key::BrowserBack) || i.key_pressed(egui::Key::Escape)) {
            if self.song_menu.is_some() {
                self.song_menu = None;
            } else if self.collection.is_some() || self.import.is_some() || self.remove.is_some()
                || self.settings || self.show_lyrics || self.delete_audio.is_some() {
                self.navigate(self.tab);
            } else if self.tab != Tab::Home {
                self.navigate(Tab::Home);
            } else {
                let _ = (self.platform)("background", "", "");
            }
        }
        self.poll(ui.ctx());
        self.draw(ui);
        #[cfg(all(target_os = "ios", target_abi = "sim"))]
        {
            static FIRST_FRAME: std::sync::Once = std::sync::Once::new();
            FIRST_FRAME.call_once(|| eprintln!("Groova: first UI frame ready"));
        }
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let options = eframe::NativeOptions { android_app: Some(app.clone()), ..Default::default() };
    if let Err(error) = eframe::run_native("Groova", options, Box::new(move |cc| {
        let dir = app.internal_data_path();
        let platform = Arc::new(move |action: &str, value: &str, extra: &str| android::command(&app, action, value, extra));
        Ok(Box::new(App::new(&cc.egui_ctx, dir, platform)))
    })) {
        eprintln!("Groova Android: {error}");
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn run_desktop() -> eframe::Result {
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([390., 780.]), ..Default::default() };
    eframe::run_native("Groova", options, Box::new(|cc| {
        let dir = std::env::var_os("YTM_DATA_DIR").map(PathBuf::from).map(|p| p.join("mobile-preview"));
        Ok(Box::new(App::new(&cc.egui_ctx, dir, Arc::new(|_, _, _| Err(())))))
    }))
}
