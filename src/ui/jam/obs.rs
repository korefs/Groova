//! Read-only OBS Browser source. Its lifetime follows the host's Twitch DJ session.
use super::{App, Entry, upcoming};
use egui::load::{Bytes, BytesPoll};
use serde_json::{Value, json};
use std::{
    io,
    net::TcpListener,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::watch,
    task::JoinSet,
};

const ADDRESS: &str = "127.0.0.1:26541";
pub(super) fn url() -> String {
    format!("http://{ADDRESS}/")
}
const HTML: &[u8] = include_bytes!("obs.html");
const CAT: &[u8] = include_bytes!("../../../assets/icon/groova.svg");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Full,
    Compact,
    Minimal,
}

impl Layout {
    pub fn load(value: Option<&str>) -> Self {
        match value {
            Some("compact") => Self::Compact,
            Some("minimal") => Self::Minimal,
            _ => Self::Full,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Compact => "compact",
            Self::Minimal => "minimal",
        }
    }

    pub(super) fn picker(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("dj-obs-layout"));
            ui.selectable_value(self, Self::Full, tr!("dj-obs-full"));
            ui.selectable_value(self, Self::Compact, tr!("dj-obs-compact"));
            ui.selectable_value(self, Self::Minimal, tr!("dj-obs-minimal"));
            let size = match self {
                Self::Full => "480 × 320",
                Self::Compact => "384 × 96",
                Self::Minimal => "352 × 52",
            };
            super::dim(ui, size);
        });
    }
}

pub(super) struct Overlay {
    frames: watch::Sender<Arc<Frame>>,
    updated: Instant,
}

struct Frame {
    state: String,
    cover: Option<(String, Bytes)>,
}

impl Overlay {
    pub(super) fn start(app: &App, ctx: &egui::Context, online: bool) -> io::Result<Self> {
        let listener = TcpListener::bind(ADDRESS)?;
        listener.set_nonblocking(true)?;
        let (frames, rx) = watch::channel(Arc::new(Frame::new(app, ctx, online)));
        app.backend.spawn(serve(listener, rx));
        Ok(Self {
            frames,
            updated: Instant::now(),
        })
    }

    pub(super) fn update(&mut self, app: &App, ctx: &egui::Context, online: bool) {
        if let Some(wait) = Duration::from_millis(500).checked_sub(self.updated.elapsed()) {
            if !app.playing() {
                ctx.request_repaint_after(wait);
            }
            return;
        }
        self.updated = Instant::now();
        self.frames.send_replace(Arc::new(Frame::new(app, ctx, online)));
    }
}

fn song(row: &Entry) -> Value {
    // Jam nicknames, private playlist details and raw chat messages stay off stream.
    let user = row.jam.as_ref().and_then(|j| j.owner.strip_prefix("twitch:"));
    json!({"title":row.track.title, "artist":row.track.artist_line(), "user":user})
}

impl Frame {
    fn new(app: &App, ctx: &egui::Context, online: bool) -> Self {
        let current = app.queue.current_entry();
        let full = app.obs_layout == Layout::Full;
        let next = if full { upcoming(app) } else { &[] };
        let cover = current.filter(|_| full).and_then(|row| {
            let track = &row.track;
            let uri = crate::backend::art_url(track)
                .filter(|url| crate::jam::youtube_image(url))
                .or_else(|| {
                    crate::jam::is_video_id(&track.id)
                        .then(|| format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", track.id))
                })?;
            // Use Groova's loader and proxy. OBS never needs a remote URL.
            let BytesPoll::Ready { bytes, .. } = ctx.try_load_bytes(&uri).ok()? else {
                return None;
            };
            Some((format!("/cover/{}", egui::Id::unique(&uri).value()), bytes))
        });
        let duration = app.seek_length();
        let state = json!({
            "layout":app.obs_layout.key(),
            "current":current.map(song),
            "cover":cover.as_ref().map(|(path, _)| path),
            "next":next.iter().take(2).map(song).collect::<Vec<_>>(),
            "playing":app.playing(), "position":app.seek_position(duration) as u32, "duration":duration as u32,
            "online":online,
            "labels":{
                "playing":tr!("ui-now-playing"), "paused":tr!("jam-room-paused"), "idle":tr!("jam-room-waiting-guest"),
                "next":tr!("ui-up-next"), "credit":tr!("dj-obs-credit"), "hint":tr!("dj-obs-hint"),
                "chat":tr!("dj-obs-chat"), "offline":tr!("dj-retry")
            }
        })
        .to_string();
        Self { state, cover }
    }

    fn get(&self, path: &str) -> Option<(&'static str, &[u8])> {
        match path {
            "/" => Some(("text/html; charset=utf-8", HTML)),
            "/cat.svg" => Some(("image/svg+xml", CAT)),
            "/state" => Some(("application/json", self.state.as_bytes())),
            _ => {
                let (_, bytes) = self.cover.as_ref().filter(|(key, _)| key == path)?;
                let mime = match image::guess_format(bytes).ok()? {
                    image::ImageFormat::Jpeg => "image/jpeg",
                    image::ImageFormat::Png => "image/png",
                    image::ImageFormat::WebP => "image/webp",
                    _ => return None,
                };
                Some((mime, bytes))
            }
        }
    }
}

async fn serve(listener: TcpListener, mut rx: watch::Receiver<Arc<Frame>>) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let mut clients = JoinSet::new();
    loop {
        tokio::select! {
            changed = rx.changed() => if changed.is_err() { break },
            _ = clients.join_next(), if !clients.is_empty() => (),
            incoming = listener.accept(), if clients.len() < 8 => {
                let Ok((socket, _)) = incoming else { break };
                let frames = rx.clone();
                clients.spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(3), respond(socket, frames)).await;
                });
            }
        }
    }
}

fn request_path(request: &str) -> Option<&str> {
    let mut lines = request.lines();
    let path = lines.next()?.strip_prefix("GET ")?.strip_suffix(" HTTP/1.1")?;
    let mut local = false;
    for line in lines.take_while(|line| !line.is_empty()) {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("host") {
            if local || value.trim() != ADDRESS {
                return None;
            }
            local = true;
        }
        if name.eq_ignore_ascii_case("origin") && value.trim().strip_prefix("http://") != Some(ADDRESS) {
            return None;
        }
        if name.eq_ignore_ascii_case("sec-fetch-site") && !matches!(value.trim(), "same-origin" | "none") {
            return None;
        }
    }
    local.then_some(path)
}

async fn respond(mut socket: TcpStream, frames: watch::Receiver<Arc<Frame>>) -> io::Result<()> {
    let mut buf = [0; 8192];
    let mut len = 0;
    while !buf[..len].windows(4).any(|s| s == b"\r\n\r\n") {
        let n = socket.read(&mut buf[len..]).await?;
        if n == 0 {
            return Ok(());
        }
        len += n;
    }
    let request = std::str::from_utf8(&buf[..len]).unwrap_or_default();
    let frame = frames.borrow().clone();
    let Some((mime, body)) = request_path(request).and_then(|path| frame.get(path)) else {
        return socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    };
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\
        Cache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\
        Cross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'\r\n\r\n",
        body.len()
    );
    socket.write_all(header.as_bytes()).await?;
    socket.write_all(body).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jam::QueueEntry, model::Track};

    #[test]
    fn layout_survives_restart_and_existing_profiles_keep_the_full_overlay() {
        assert_eq!(Layout::load(None), Layout::Full);
        assert_eq!(Layout::load(Some("unknown")), Layout::Full);
        for layout in [Layout::Full, Layout::Compact, Layout::Minimal] {
            assert_eq!(Layout::load(Some(layout.key())), layout);
        }
    }

    #[test]
    fn only_twitch_requests_show_a_name() {
        let row = |owner: &str| {
            let track = Track {
                title: "<example>".into(),
                id: "private".into(),
                ..Default::default()
            };
            Entry::new(track, Some(QueueEntry::new(owner.into(), Some("Jam nickname".into()))))
        };
        assert_eq!(
            song(&row("twitch:ana")),
            json!({"title":"<example>", "artist":"", "user":"ana"})
        );
        assert_eq!(
            song(&row("party-123")),
            json!({"title":"<example>", "artist":"", "user":null})
        );
        assert_eq!(song(&Entry::from(Track::default()))["user"], Value::Null);
    }

    #[test]
    fn only_local_browser_reads_are_allowed() {
        let request = |method: &str, headers: &str| {
            let text = format!("{method} /state HTTP/1.1\r\n{headers}\r\n\r\n");
            request_path(&text) == Some("/state")
        };
        let host = format!("Host: {ADDRESS}");
        assert!(request("GET", &format!("{host}\r\nSec-Fetch-Site: same-origin")));
        assert!(!request("POST", &host));
        assert!(!request("GET", "Host: example.com"));
        assert!(!request("GET", &format!("{host}\r\nOrigin: https://example.com")));
        assert!(!request("GET", &format!("{host}\r\nSec-Fetch-Site: cross-site")));
    }

    #[tokio::test]
    async fn browser_gets_the_latest_frame_and_stops_with_the_dj() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let frame = |n| {
            Arc::new(Frame {
                state: json!({"position":n}).to_string(),
                cover: None,
            })
        };
        let (tx, rx) = watch::channel(frame(1));
        let server = tokio::spawn(serve(listener, rx));
        let read = |path: &'static str| async move {
            let mut socket = TcpStream::connect(addr).await.unwrap();
            socket
                .write_all(format!("GET {path} HTTP/1.1\r\nHost: {ADDRESS}\r\n\r\n").as_bytes())
                .await
                .unwrap();
            let mut response = String::new();
            socket.read_to_string(&mut response).await.unwrap();
            response
        };
        assert!(read("/").await.contains("!gr"));
        assert!(read("/state").await.ends_with(r#"{"position":1}"#));
        tx.send_replace(frame(2));
        assert!(read("/state").await.ends_with(r#"{"position":2}"#));
        assert!(read("/jam").await.starts_with("HTTP/1.1 404"));
        drop(tx);
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
        assert!(TcpStream::connect(addr).await.is_err());
    }
}
