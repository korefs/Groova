//! Local bookmarks and one-shot playlist imports. No account session on disk.
use std::io;
use std::net::{IpAddr, Shutdown, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::phone_link::{Export, Link, PORT, Role};
use crate::resolve::valid_video_id;
use crate::search::{Item, Kind, Section};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
struct Data {
    saved: Vec<Item>,
    imports: Vec<Export>,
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

    pub fn save_queue(&mut self, title: &str, items: &[Item]) -> io::Result<()> {
        let title: String = title.trim().chars().filter(|c| !c.is_control()).take(120).collect();
        if title.is_empty() || items.is_empty() || items.len() > 20000 || !items.iter().all(|i| self.valid_song(i)) {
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

    pub fn update_titles(&mut self, index: usize, titles: &[Item]) -> io::Result<()> {
        let list = self.data.playlists.get_mut(index).ok_or(io::ErrorKind::NotFound)?;
        let mut previous = Vec::new();
        for (i, song) in list.items.iter_mut().enumerate() {
            if crate::list_file::untitled(song) && let Some(found) = titles.iter().find(|t| t.id == song.id) {
                previous.push((i, std::mem::replace(song, found.clone())));
            }
        }
        self.save().inspect_err(|_| {
            for (i, song) in previous { self.data.playlists[index].items[i] = song; }
        })
    }

    pub fn remove_playlist(&mut self, index: usize) -> io::Result<()> {
        let removed = self.data.playlists.remove(index);
        self.save().inspect_err(|_| self.data.playlists.insert(index, removed))
    }

    pub fn lists(&self) -> &[Export] { &self.data.imports }

    pub fn remove(&mut self, index: usize) -> io::Result<()> {
        let removed = self.data.imports.remove(index);
        self.save().inspect_err(|_| self.data.imports.insert(index, removed))
    }

    pub fn import(&mut self, list: Export) -> io::Result<()> {
        if list.name.trim().is_empty() || list.name.len() > 1024 || list.tracks.is_empty() || list.tracks.len() > 20000 ||
            list.tracks.iter().any(|song| !valid_video_id(&song.id) || song.title.is_empty() || song.title.len() + song.artist.len() > 4096) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.data.imports.contains(&list) { return Ok(()); }
        self.data.imports.insert(0, list);
        self.save().inspect_err(|_| { self.data.imports.remove(0); })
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

pub struct Import {
    epoch: usize,
    pub ip: IpAddr,
    pub code: String,
    pub result: Receiver<io::Result<(Export, Link)>>,
    // Dropping the screen closes this channel, terminating the listener.
    _cancel: mpsc::Sender<()>,
}

impl Import {
    pub fn canceled(&self) -> bool { self.epoch != IMPORT_EPOCH.load(Ordering::Relaxed) }

    pub fn start(ctx: eframe::egui::Context) -> io::Result<Self> {
        let epoch = IMPORT_EPOCH.load(Ordering::Relaxed);
        // UDP connect selects the outgoing local interface without sending a packet.
        let route = UdpSocket::bind("0.0.0.0:0")?;
        route.connect("192.0.2.1:80")?;
        let ip = route.local_addr()?.ip();
        if !matches!(ip, IpAddr::V4(ip) if ip.is_private()) { return Err(io::ErrorKind::AddrNotAvailable.into()); }
        let listener = TcpListener::bind((ip, PORT))?;
        listener.set_nonblocking(true)?;
        let mut bytes = [0; 4];
        getrandom::fill(&mut bytes).map_err(|_| io::ErrorKind::Other)?;
        let code = format!("{:08}", u32::from_be_bytes(bytes) % 100_000_000);
        let pass = code.clone();
        let (send, result) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        std::thread::spawn(move || {
            let expires = Instant::now() + Duration::from_secs(120);
            let _ = send.send(receive(listener, pass, epoch, expires, stop));
            ctx.request_repaint();
        });
        Ok(Self { epoch, ip, code, result, _cancel: cancel })
    }
}

fn receive(listener: TcpListener, pass: String, epoch: usize, expires: Instant, stop: Receiver<()>) -> io::Result<(Export, Link)> {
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
        let result = Link::pair(socket, Role::Phone, &pass).and_then(|mut link| {
            let list = serde_json::from_slice(&link.receive(usize::MAX)?)?;
            Ok((list, link))
        });
        let _ = tx.send(result);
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
                receive(listener, String::new(), epoch, Instant::now() + Duration::from_secs(3), stop)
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
        library.import(list.clone()).unwrap();
        library.import(list.clone()).unwrap();
        let mut library = Library::open(Some(dir.clone()));
        assert!(library.saved(&favorite));
        assert_eq!(library.lists(), &[list]);
        library.remove(0).unwrap();
        library.toggle(favorite.clone()).unwrap();
        assert!(!library.saved(&favorite));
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
    fn resolved_titles_only_replace_missing_metadata_and_keep_duplicate_positions() {
        let dir = std::env::temp_dir().join(format!("groova-titles-{}", std::process::id()));
        let mut library = Library::open(Some(dir.clone()));
        let unknown = Item { id: "mZdfvOuRvFc".into(), title: "mZdfvOuRvFc".into(), ..Default::default() };
        let original = Item { title: "My title".into(), ..unknown.clone() };
        let found = Item { title: "Resolved".into(), ..unknown.clone() };
        library.save_queue("Mix", &[unknown.clone(), original.clone(), unknown]).unwrap();
        library.update_titles(0, std::slice::from_ref(&found)).unwrap();
        let library = Library::open(Some(dir.clone()));
        assert_eq!(library.playlists()[0].items, [found.clone(), original, found]);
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
        library.set_theme(2).unwrap();
        library.toggle_private().unwrap();
        let mut library = Library::open(Some(dir.clone()));
        assert_eq!(library.theme(), 2);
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
        assert!(library.import(Export { name: "A".into(), tracks: vec![song] }).is_err());
        assert!(library.lists().is_empty());
        assert!(library.toggle(Item::default()).is_err());
        assert!(!library.saved(&Item::default()));
    }
}
