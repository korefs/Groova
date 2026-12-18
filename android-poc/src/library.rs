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

// onStop runs on Android's main thread even when the native UI is suspended.
// A new import must not revive the listener left behind by an earlier screen.
static IMPORT_EPOCH: AtomicUsize = AtomicUsize::new(0);

#[cfg(any(target_os = "android", test))]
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
    fn rejects_imports_that_are_not_video_ids_and_rolls_back_failed_writes() {
        let mut library = Library::open(None);
        let song = Song { id: "https://bad".into(), title: "A".into(), artist: "B".into() };
        assert!(library.import(Export { name: "A".into(), tracks: vec![song] }).is_err());
        assert!(library.lists().is_empty());
        assert!(library.toggle(Item::default()).is_err());
        assert!(!library.saved(&Item::default()));
    }
}
