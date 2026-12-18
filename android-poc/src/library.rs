//! Local bookmarks, one-time snapshots and opt-in updates from a paired PC.
//! No account session or pairing secret in the library.
use std::io;
use std::net::{IpAddr, Shutdown, TcpListener, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use crate::phone_link::{Digest32, Export, Key, Link, PORT, Role};
use crate::resolve::valid_video_id;
use crate::search::{Item, Kind, Section};
use serde::{Deserialize, Serialize};

// Untagged snapshots preserve the existing library format. A source exists
// only for a paired transfer, never for a one-time import or a selected file.
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Imported {
    Linked { source: Digest32, list: Arc<Export> },
    Snapshot(Arc<Export>),
}

impl Imported {
    pub fn list(&self) -> &Export {
        match self { Self::Linked { list, .. } | Self::Snapshot(list) => list }
    }
    pub fn linked(&self) -> bool { matches!(self, Self::Linked { .. }) }

    fn source(&self) -> Option<Digest32> {
        match self { Self::Linked { source, .. } => Some(*source), Self::Snapshot(_) => None }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    saved: Vec<Item>,
    imports: Vec<Imported>,
    #[serde(default)]
    paired: Option<Digest32>,
    #[serde(default)]
    playlists: Vec<Section>,
    #[serde(default)]
    offline: Vec<Item>,
    #[serde(default)]
    history: Vec<Item>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    theme: usize,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    prefer_youtube: bool,
}

pub struct Library {
    data: Data,
    file: Option<PathBuf>,
}

impl Library {
    pub fn open(dir: Option<PathBuf>) -> Self {
        let file = dir.map(|path| path.join("library.json"));
        let data = file.as_ref().and_then(|path| std::fs::read(path).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Self { data, file }
    }

    fn save(&self) -> io::Result<()> {
        let path = self.file.as_ref().ok_or(io::ErrorKind::NotFound)?;
        let temp = path.with_extension("tmp");
        std::fs::create_dir_all(path.parent().ok_or(io::ErrorKind::NotFound)?)?;
        std::fs::write(&temp, serde_json::to_vec(&self.data)?)?;
        std::fs::rename(temp, path)
    }

    pub fn saved(&self, item: &Item) -> bool {
        self.data.saved.iter().any(|i| i.id == item.id && i.kind == item.kind)
    }

    pub fn toggle(&mut self, item: Item) -> io::Result<()> {
        if let Some(index) = self.data.saved.iter().position(|i| i.id == item.id && i.kind == item.kind) {
            let removed = self.data.saved.remove(index);
            self.save().inspect_err(|_| self.data.saved.insert(index, removed))
        } else {
            self.data.saved.insert(0, item);
            self.save().inspect_err(|_| { self.data.saved.remove(0); })
        }
    }

    pub fn section(&self, kind: Kind, title: String) -> Section {
        Section { title, items: self.data.saved.iter().filter(|i| i.kind == kind).cloned().collect() }
    }

    pub fn offline(&self) -> &[Item] { &self.data.offline }

    pub fn add_audio(&mut self, result: &str) -> io::Result<()> {
        let item = crate::offline::imported(result)?;
        self.data.offline.insert(0, item);
        self.save().inspect_err(|_| { let _ = crate::offline::remove(&self.data.offline.remove(0).id); })
    }

    pub fn delete_audio(&mut self, id: &str) -> io::Result<()> {
        let index = self.data.offline.iter().position(|i| i.id == id).ok_or(io::ErrorKind::NotFound)?;
        let item = self.data.offline.remove(index);
        let saved = self.data.saved.clone();
        let history = self.data.history.clone();
        self.data.saved.retain(|i| i.id != id);
        self.data.history.retain(|i| i.id != id);
        let playlists = self.data.playlists.clone();
        for list in &mut self.data.playlists { list.items.retain(|i| i.id != id); }
        self.data.playlists.retain(|list| !list.items.is_empty());
        self.save().inspect_err(|_| {
            self.data.playlists = playlists;
            self.data.offline.insert(index, item);
            self.data.saved = saved;
            self.data.history = history;
        })?;
        crate::offline::remove(id)
    }

    pub fn history(&self) -> &[Item] { &self.data.history }
    pub fn private(&self) -> bool { self.data.private }
    pub fn theme(&self) -> usize { self.data.theme }

    pub fn prefer_youtube(&self) -> bool { self.data.prefer_youtube }

    pub fn set_prefer_youtube(&mut self, prefer: bool) -> io::Result<()> {
        let old = std::mem::replace(&mut self.data.prefer_youtube, prefer);
        self.save().inspect_err(|_| self.data.prefer_youtube = old)
    }

    pub fn language(&self) -> Option<&str> { self.data.language.as_deref() }

    pub fn set_language(&mut self, language: Option<&str>) -> io::Result<()> {
        let old = std::mem::replace(&mut self.data.language, language.map(str::to_owned));
        self.save().inspect_err(|_| self.data.language = old)
    }

    pub fn set_theme(&mut self, theme: usize) -> io::Result<()> {
        let old = std::mem::replace(&mut self.data.theme, theme);
        self.save().inspect_err(|_| self.data.theme = old)
    }

    pub fn toggle_private(&mut self) -> io::Result<()> {
        self.data.private = !self.data.private;
        self.save().inspect_err(|_| self.data.private = !self.data.private)
    }

    pub fn remember(&mut self, song: Item) -> io::Result<()> {
        if self.data.private || self.data.history.first() == Some(&song) { return Ok(()); }
        // A start notification may already be queued when the user deletes a file.
        if crate::offline::local(&song.id) && !self.data.offline.iter().any(|file| file.id == song.id) {
            return Ok(());
        }
        let old = self.data.history.clone();
        self.data.history.retain(|i| i.id != song.id);
        self.data.history.insert(0, song);
        self.data.history.truncate(100);
        self.save().inspect_err(|_| self.data.history = old)
    }

    pub fn clear_history(&mut self) -> io::Result<()> {
        let old = std::mem::take(&mut self.data.history);
        self.save().inspect_err(|_| self.data.history = old)
    }

    pub fn playlists(&self) -> &[Section] { &self.data.playlists }

    fn valid_song(&self, song: &Item) -> bool {
        song.kind == Kind::Song && (valid_video_id(&song.id) || self.data.offline.iter().any(|file| file.id == song.id))
    }

    fn playlist_title(input: &str) -> io::Result<String> {
        let title: String = input.trim().chars().filter(|c| !c.is_control()).take(120).collect();
        if title.trim().is_empty() { return Err(io::ErrorKind::InvalidInput.into()); }
        Ok(title)
    }

    pub fn rename_playlist(&mut self, index: usize, title: &str) -> io::Result<()> {
        let list = self.data.playlists.get_mut(index).ok_or(io::ErrorKind::NotFound)?;
        let old = std::mem::replace(&mut list.title, Self::playlist_title(title)?);
        self.save().inspect_err(|_| self.data.playlists[index].title = old)
    }

    pub fn move_song(&mut self, index: usize, from: usize, to: usize) -> io::Result<()> {
        let list = self.data.playlists.get_mut(index).ok_or(io::ErrorKind::NotFound)?;
        if from.max(to) >= list.items.len() || from.abs_diff(to) != 1 { return Err(io::ErrorKind::InvalidInput.into()); }
        list.items.swap(from, to);
        self.save().inspect_err(|_| self.data.playlists[index].items.swap(from, to))
    }

    pub fn save_queue(&mut self, title: &str, items: &[Item]) -> io::Result<()> {
        let title = Self::playlist_title(title)?;
        if items.is_empty() || items.len() > 20000 || !items.iter().all(|i| self.valid_song(i)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.data.playlists.insert(0, Section { title, items: items.to_vec() });
        self.save().inspect_err(|_| { self.data.playlists.remove(0); })
    }

    pub fn add_to_playlist(&mut self, index: usize, song: Item) -> io::Result<()> {
        if !self.valid_song(&song) { return Err(io::ErrorKind::InvalidInput.into()); }
        let list = self.data.playlists.get_mut(index).ok_or(io::ErrorKind::NotFound)?;
        if list.items.len() >= 20_000 { return Err(io::ErrorKind::InvalidInput.into()); }
        list.items.push(song);
        self.save().inspect_err(|_| { self.data.playlists[index].items.pop(); })
    }

    pub fn remove_song(&mut self, index: usize, position: usize) -> io::Result<()> {
        let list = self.data.playlists.get_mut(index).ok_or(io::ErrorKind::NotFound)?;
        if position >= list.items.len() || list.items.len() <= 1 { return Err(io::ErrorKind::InvalidInput.into()); }
        let song = list.items.remove(position);
        self.save().inspect_err(|_| self.data.playlists[index].items.insert(position, song))
    }

    // A public link can be saved or played while its title is still loading.
    // Only an explicit lookup inside a playlist may change that playlist.
    pub fn update_titles(&mut self, index: Option<usize>, titles: &[Item]) -> io::Result<()> {
        fn fill(items: &mut [Item], titles: &[Item]) -> Vec<(usize, Item)> {
            items.iter_mut().enumerate().filter_map(|(i, song)| {
                let found = crate::list_file::replacement(song, titles)?;
                Some((i, std::mem::replace(song, found.clone())))
            }).collect()
        }
        let mut list = Vec::new();
        if let Some(i) = index {
            let playlist = self.data.playlists.get_mut(i).ok_or(io::ErrorKind::NotFound)?;
            list = fill(&mut playlist.items, titles);
        }
        let saved = fill(&mut self.data.saved, titles);
        let history = fill(&mut self.data.history, titles);
        if list.is_empty() && saved.is_empty() && history.is_empty() { return Ok(()); }
        self.save().inspect_err(|_| {
            if let Some(i) = index {
                for (j, song) in list { self.data.playlists[i].items[j] = song; }
            }
            for (i, song) in saved { self.data.saved[i] = song; }
            for (i, song) in history { self.data.history[i] = song; }
        })
    }

    pub fn remove_playlist(&mut self, index: usize) -> io::Result<()> {
        let removed = self.data.playlists.remove(index);
        self.save().inspect_err(|_| self.data.playlists.insert(index, removed))
    }

    pub fn lists(&self) -> &[Imported] { &self.data.imports }
    pub fn paired(&self) -> bool { self.data.paired.is_some() }

    pub fn forget(&mut self, platform: &crate::Platform) -> io::Result<()> {
        // Clear the authorization marker even if the device store is unavailable.
        let old = self.data.paired.take();
        let previous = self.data.imports.clone();
        for item in &mut self.data.imports {
            if let Imported::Linked { list, .. } = item { *item = Imported::Snapshot(list.clone()); }
        }
        self.save().inspect_err(|_| {
            self.data.paired = old;
            self.data.imports = previous;
        })?;
        let _ = platform("pairing", "forget", "");
        Ok(())
    }

    pub fn remove(&mut self, index: usize) -> io::Result<()> {
        let removed = self.data.imports.remove(index);
        self.save().inspect_err(|_| self.data.imports.insert(index, removed))
    }

    pub fn import(&mut self, incoming: Incoming, platform: &crate::Platform) -> io::Result<usize> {
        let Incoming { list, source, key } = incoming;
        if list.name.trim().is_empty() || list.name.len() > 1024 || list.tracks.is_empty() || list.tracks.len() > 20000 ||
            list.tracks.iter().any(|song| !valid_video_id(&song.id) || song.title.is_empty() || song.title.len() + song.artist.len() > 4096) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let old = self.data.paired;
        if source.is_some() && key.is_none() && old.is_none() { return Err(io::ErrorKind::PermissionDenied.into()); }
        if let Some(key) = &key {
            if old.is_some() || source.is_none() || platform("pairing", "save", &STANDARD.encode(key.0)).ok().flatten().as_deref() != Some("ok") {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            self.data.paired = Some(key.fingerprint());
        }
        let previous = self.data.imports.clone();
        let index = if let Some(source) = source {
            let item = Imported::Linked { source, list: Arc::new(list) };
            if let Some(i) = self.data.imports.iter().position(|saved| saved.source() == Some(source)) {
                self.data.imports[i] = item;
                i
            } else {
                self.data.imports.insert(0, item);
                0
            }
        } else {
            if let Some(i) = self.data.imports.iter().position(|saved| saved.source().is_none() && saved.list() == &list) { return Ok(i); }
            self.data.imports.insert(0, Imported::Snapshot(Arc::new(list)));
            0
        };
        self.save().inspect_err(|_| {
            self.data.imports = previous;
            self.data.paired = old;
            if key.is_some() { let _ = platform("pairing", "forget", ""); }
        })?;
        Ok(index)
    }
}

pub fn songs(list: &Export) -> Section {
    Section { title: list.name.clone(), items: list.tracks.iter().map(|song| Item {
        id: song.id.clone(), title: song.title.clone(), subtitle: song.artist.clone(), ..Default::default()
    }).collect() }
}

// Both platforms deliver a background notification even when drawing is suspended.
// A new import must not revive the listener left behind by an earlier screen.
static IMPORT_EPOCH: AtomicUsize = AtomicUsize::new(0);

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn cancel_import() {
    IMPORT_EPOCH.fetch_add(1, Ordering::Relaxed);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode { Once, Pair, Update }

pub struct Incoming {
    list: Export,
    source: Option<Digest32>,
    key: Option<Key>,
}

impl Incoming {
    fn snapshot(list: Export) -> Self { Self { list, source: None, key: None } }
}

enum Auth {
    Once(String),
    Pair(String),
    Update(Key, Vec<Imported>),
}

impl Auth {
    fn accept(self, socket: std::net::TcpStream) -> io::Result<(Incoming, Link)> {
        match self {
            Self::Once(code) => {
                let mut link = Link::pair(socket, Role::Phone, &code)?;
                let list = serde_json::from_slice(&link.receive(usize::MAX)?)?;
                Ok((Incoming::snapshot(list), link))
            }
            Self::Pair(code) => {
                let (mut link, key) = Link::remember(socket, Role::Phone, &code)?;
                let (source, list) = link.receive_update(|_| None)?;
                Ok((Incoming { list, source: Some(source), key: Some(key) }, link))
            }
            Self::Update(key, lists) => {
                let mut link = Link::resume(socket, Role::Phone, &key)?;
                let (source, list) = link.receive_update(|id| {
                    lists.iter().find(|saved| saved.source() == Some(id)).map(Imported::list)
                })?;
                Ok((Incoming { list, source: Some(source), key: None }, link))
            }
        }
    }
}

pub struct Import {
    epoch: usize,
    pub mode: Mode,
    pub ip: IpAddr,
    pub code: String,
    pub result: Receiver<io::Result<(Incoming, Link)>>,
    // Dropping the screen closes this channel, terminating the listener.
    _cancel: mpsc::Sender<()>,
}

impl Import {
    pub fn canceled(&self) -> bool { self.epoch != IMPORT_EPOCH.load(Ordering::Relaxed) }

    pub fn start(ctx: eframe::egui::Context, mode: Mode, library: &Library, platform: &crate::Platform) -> io::Result<Self> {
        let epoch = IMPORT_EPOCH.load(Ordering::Relaxed);
        let mut code = String::new();
        let auth = match mode {
            Mode::Once | Mode::Pair => {
                if mode == Mode::Pair && library.paired() { return Err(io::ErrorKind::AlreadyExists.into()); }
                let mut bytes = [0; 4];
                getrandom::fill(&mut bytes).map_err(|_| io::ErrorKind::Other)?;
                code = format!("{:08}", u32::from_be_bytes(bytes) % 100_000_000);
                if mode == Mode::Pair { Auth::Pair(code.clone()) } else { Auth::Once(code.clone()) }
            }
            Mode::Update => {
                let key = platform("pairing", "get", "").ok().flatten()
                    .and_then(|value| STANDARD.decode(value).ok()).and_then(|bytes| bytes.try_into().ok()).map(Key)
                    .filter(|key| Some(key.fingerprint()) == library.data.paired).ok_or(io::ErrorKind::PermissionDenied)?;
                Auth::Update(key, library.data.imports.clone())
            }
        };
        // UDP connect selects the outgoing local interface without sending a packet.
        let route = UdpSocket::bind("0.0.0.0:0")?;
        route.connect("192.0.2.1:80")?;
        let ip = route.local_addr()?.ip();
        if !matches!(ip, IpAddr::V4(ip) if ip.is_private()) { return Err(io::ErrorKind::AddrNotAvailable.into()); }
        let listener = TcpListener::bind((ip, PORT))?;
        listener.set_nonblocking(true)?;
        let (send, result) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        std::thread::spawn(move || {
            let expires = Instant::now() + Duration::from_secs(120);
            let _ = send.send(receive(listener, auth, epoch, expires, stop));
            ctx.request_repaint();
        });
        Ok(Self { epoch, mode, ip, code, result, _cancel: cancel })
    }
}

fn receive(listener: TcpListener, auth: Auth, epoch: usize, expires: Instant, stop: Receiver<()>) -> io::Result<(Incoming, Link)> {
    let check = || -> io::Result<()> {
        if epoch != IMPORT_EPOCH.load(Ordering::Relaxed) || !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if Instant::now() >= expires { return Err(io::ErrorKind::TimedOut.into()); }
        Ok(())
    };
    let tick = Duration::from_millis(100);
    let (socket, peer) = loop {
        check()?;
        match listener.accept() {
            Ok(connection) => break connection,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => { let _ = stop.recv_timeout(tick); }
            Err(e) => return Err(e),
        }
    };
    drop(listener);
    if !matches!(peer.ip(), IpAddr::V4(ip) if ip.is_private()) { return Err(io::ErrorKind::PermissionDenied.into()); }
    socket.set_nonblocking(false)?;
    // Interrupt blocking reads even when a peer trickles bytes to keep an
    // individual socket timeout from expiring. Leave the link open for the ACK.
    let interrupt = socket.try_clone()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(auth.accept(socket));
    });
    loop {
        let result = rx.recv_timeout(tick);
        if let Err(e) = check() {
            let _ = interrupt.shutdown(Shutdown::Both);
            return Err(e);
        }
        match result {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phone_link::Song;

    #[test]
    fn backgrounding_or_leaving_import_closes_the_listener() {
        for background in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let epoch = IMPORT_EPOCH.load(Ordering::Relaxed);
            let (cancel, stop) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                receive(listener, Auth::Once(String::new()), epoch, Instant::now() + Duration::from_secs(3), stop)
            });
            if background { cancel_import(); } else { drop(cancel); }
            assert_eq!(worker.join().unwrap().err().unwrap().kind(), io::ErrorKind::Interrupted);
            TcpListener::bind(addr).unwrap();
        }
    }

    #[test]
    fn favorites_and_imports_survive_restart_with_order_and_duplicates() {
        let dir = std::env::temp_dir().join(format!("groova-library-test-{}", std::process::id()));
        let mut library = Library::open(Some(dir.clone()));
        let song = Song { id: "_l3v7ZyJZUI".into(), title: "A".into(), artist: "B".into() };
        let list = Export { name: "My list".into(), tracks: vec![song.clone(), song] };
        let favorite = songs(&list).items.remove(0);
        library.toggle(favorite.clone()).unwrap();
        for _ in 0..2 {
            library.import(Incoming::snapshot(list.clone()), &|_, _, _| panic!("one-time import touched the key store")).unwrap();
        }
        let mut library = Library::open(Some(dir.clone()));
        assert!(library.saved(&favorite));
        assert_eq!(library.lists().len(), 1);
        assert_eq!(library.lists()[0].list(), &list);
        assert!(!library.paired());
        library.remove(0).unwrap();
        library.toggle(favorite.clone()).unwrap();
        assert!(!library.saved(&favorite));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn paired_lists_survive_restart_and_update_only_the_matching_source() {
        let dir = std::env::temp_dir().join(format!("groova-pair-test-{}", std::process::id()));
        let mut library = Library::open(Some(dir.clone()));
        let key = Key([31; 32]);
        let source = key.source("LM");
        let song = Song { id: "mZdfvOuRvFc".into(), title: "A".into(), artist: "B".into() };
        let list = Export { name: "My list".into(), tracks: vec![song.clone(), song] };
        let vault = std::sync::Mutex::new(None);
        let platform = move |action: &str, op: &str, value: &str| {
            assert_eq!(action, "pairing");
            let mut vault = vault.lock().unwrap();
            match op {
                "save" => *vault = Some(value.to_owned()),
                "get" => return Ok(vault.clone()),
                "forget" => *vault = None,
                _ => panic!(),
            }
            Ok(Some("ok".to_owned()))
        };
        let pair = || Incoming { list: list.clone(), source: Some(source), key: Some(key.clone()) };
        // A locked key store or failure to persist the list must not leave
        // a usable pairing, even when the key itself had already been saved.
        assert_eq!(library.import(pair(), &|_, _, _| Ok(None)).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(!library.paired() && library.lists().is_empty());
        let mut unwritable = Library::open(None);
        assert!(unwritable.import(pair(), &platform).is_err());
        assert!(platform("pairing", "get", "").unwrap().is_none());
        assert!(!unwritable.paired() && unwritable.lists().is_empty());
        assert_eq!(library.import(pair(), &platform).unwrap(), 0);
        let copy = songs(library.lists()[0].list());
        library.save_queue(&copy.title, &copy.items).unwrap();
        library.rename_playlist(0, "Personal mix").unwrap();
        let json = std::fs::read_to_string(dir.join("library.json")).unwrap();
        assert!(!json.contains(&STANDARD.encode(key.0)));
        let mut library = Library::open(Some(dir.clone()));
        assert!(library.paired());
        assert_eq!(library.import(Incoming::snapshot(list.clone()), &platform).unwrap(), 0);
        let mut changed = list.clone();
        changed.name = "Renamed".into();
        changed.tracks.pop();
        let update = || Incoming { list: changed.clone(), source: Some(source), key: None };
        assert_eq!(library.import(update(), &platform).unwrap(), 1);
        let mut library = Library::open(Some(dir.clone()));
        assert_eq!(library.lists().len(), 2);
        assert_eq!(library.lists()[0].list(), &list);
        assert_eq!(library.lists()[1].list(), &changed);
        assert_eq!(library.playlists()[0].title, "Personal mix");
        assert_eq!(library.playlists()[0].items, copy.items);
        assert!(!library.lists()[0].linked() && library.lists()[1].linked());
        library.forget(&platform).unwrap();
        assert!(platform("pairing", "get", "").unwrap().is_none());
        let mut library = Library::open(Some(dir.clone()));
        assert!(!library.paired());
        assert!(library.import(update(), &platform).is_err());
        assert_eq!(library.lists().len(), 2);
        assert!(library.lists().iter().all(|saved| saved.source().is_none()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn personal_playlists_keep_duplicates_and_reject_unknown_files() {
        let dir = std::env::temp_dir().join(format!("groova-playlists-{}", std::process::id()));
        let mut library = Library::open(Some(dir.clone()));
        let song = Item { id: "_l3v7ZyJZUI".into(), ..Default::default() };
        let items = [song.clone(), song];
        assert!(library.save_queue(" ", &items).is_err());
        assert!(library.save_queue("Test", &[Item::default()]).is_err());
        library.save_queue(" My first mix ", &items).unwrap();
        let mut library = Library::open(Some(dir.clone()));
        assert_eq!(library.playlists()[0].title, "My first mix");
        assert_eq!(library.playlists()[0].items, items);
        let last = Item { id: "mZdfvOuRvFc".into(), ..Default::default() };
        library.add_to_playlist(0, last.clone()).unwrap();
        assert!(library.add_to_playlist(0, Item::default()).is_err());
        library.remove_song(0, 1).unwrap();
        let mut library = Library::open(Some(dir.clone()));
        assert_eq!(library.playlists()[0].items, [items[0].clone(), last]);
        library.remove_song(0, 0).unwrap();
        assert!(library.remove_song(0, 0).is_err());
        library.remove_playlist(0).unwrap();
        assert!(Library::open(Some(dir.clone())).playlists().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn playlist_edits_preserve_duplicates_and_roll_back_on_write_failure() {
        let dir = std::env::temp_dir().join(format!("groova-reorder-{}", std::process::id()));
        let mut library = Library::open(Some(dir.clone()));
        let a = Item { id: "mZdfvOuRvFc".into(), ..Default::default() };
        let b = Item { id: "_l3v7ZyJZUI".into(), ..Default::default() };
        let tracks = [a.clone(), b.clone(), a.clone()];
        library.save_queue("Original", &tracks).unwrap();
        assert!(library.rename_playlist(0, " \0 ").is_err());
        assert!(library.rename_playlist(1, "Invalid").is_err());
        assert!(library.move_song(0, 0, 2).is_err());
        assert!(library.move_song(0, 2, 3).is_err());
        library.rename_playlist(0, "  Novo\n mix  ").unwrap();
        library.move_song(0, 2, 1).unwrap();
        let mut library = Library::open(Some(dir.clone()));
        assert_eq!(library.playlists()[0].title, "Novo mix");
        assert_eq!(library.playlists()[0].items, [a.clone(), a, b]);
        library.move_song(0, 1, 2).unwrap();
        library.file = None;
        assert!(library.move_song(0, 1, 0).is_err());
        assert!(library.rename_playlist(0, "Lost edit").is_err());
        assert_eq!(library.playlists()[0].title, "Novo mix");
        assert_eq!(library.playlists()[0].items, tracks);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn resolved_titles_only_replace_missing_metadata_and_keep_duplicate_positions() {
        let dir = std::env::temp_dir().join(format!("groova-titles-{}", std::process::id()));
        let mut library = Library::open(Some(dir.clone()));
        let unknown = Item { id: "mZdfvOuRvFc".into(), title: "mZdfvOuRvFc".into(), ..Default::default() };
        let original = Item { title: "My title".into(), ..unknown.clone() };
        let found = Item { title: "Resolved".into(), ..unknown.clone() };
        library.save_queue("Mix", &[unknown.clone(), original.clone(), unknown]).unwrap();
        library.update_titles(Some(0), std::slice::from_ref(&found)).unwrap();
        let library = Library::open(Some(dir.clone()));
        assert_eq!(library.playlists()[0].items, [found.clone(), original, found]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn link_titles_fill_bookmarks_and_history_but_do_not_edit_playlists() {
        let dir = std::env::temp_dir().join(format!("groova-linked-titles-{}", std::process::id()));
        let mut library = Library::open(Some(dir.clone()));
        let id = "mZdfvOuRvFc";
        let unknown = Item { id: id.into(), title: id.into(), ..Default::default() };
        let song = Item { title: "Superheroes".into(), subtitle: "Daft Punk".into(), ..unknown.clone() };
        let titles = std::slice::from_ref(&song);
        library.toggle(unknown.clone()).unwrap();
        library.remember(unknown.clone()).unwrap();
        library.save_queue("Mix", std::slice::from_ref(&unknown)).unwrap();
        library.file = None;
        assert!(library.update_titles(Some(0), titles).is_err());
        assert_eq!(library.data.saved[0], unknown);
        assert_eq!(library.history()[0], unknown);
        assert_eq!(library.playlists()[0].items[0], unknown);
        let mut library = Library::open(Some(dir.clone()));
        library.update_titles(None, titles).unwrap();
        let library = Library::open(Some(dir.clone()));
        assert_eq!(library.data.saved[0], song);
        assert_eq!(library.history()[0], song);
        assert_eq!(library.playlists()[0].items[0], unknown);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn history_upgrades_old_libraries_and_respects_pause_and_clear() {
        let dir = std::env::temp_dir().join(format!("groova-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("library.json"), br#"{"saved":[],"imports":[]}"#).unwrap();
        let mut library = Library::open(Some(dir.clone()));
        let song = |id: &str| Item { id: id.into(), ..Default::default() };
        for id in ["a", "b", "a"] { library.remember(song(id)).unwrap(); }
        assert_eq!(library.theme(), 0);
        assert_eq!(library.language(), None);
        assert!(!library.prefer_youtube());
        library.set_prefer_youtube(true).unwrap();
        library.set_language(Some("pt-BR")).unwrap();
        library.set_theme(2).unwrap();
        library.toggle_private().unwrap();
        let mut library = Library::open(Some(dir.clone()));
        assert_eq!(library.theme(), 2);
        assert_eq!(library.language(), Some("pt-BR"));
        assert!(library.prefer_youtube());
        assert!(library.private());
        library.remember(song("c")).unwrap();
        assert_eq!(library.history(), &[song("a"), song("b")]);
        library.clear_history().unwrap();
        assert!(Library::open(Some(dir.clone())).history().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_imports_that_are_not_video_ids_and_rolls_back_failed_writes() {
        let mut library = Library::open(None);
        let song = Song { id: "https://bad".into(), title: "A".into(), artist: "B".into() };
        let list = Export { name: "A".into(), tracks: vec![song] };
        let error = library.import(Incoming::snapshot(list), &|_, _, _| unreachable!()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(library.lists().is_empty());
        assert!(library.toggle(Item::default()).is_err());
        assert!(!library.saved(&Item::default()));
        assert!(library.set_prefer_youtube(true).is_err());
        assert!(!library.prefer_youtube());
    }
}
