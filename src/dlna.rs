//! UPnP MediaRenderers (including webOS TVs). Discover only while the network
//! picker needs it. Only a selected renderer gets a URL for the local live stream.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use reqwest::{Client, RequestBuilder};
use roxmltree::{Document, Node};
use tokio::sync::oneshot;
use url::{Host, Url};

use crate::pull::{self, Server};
use crate::tv::{Broadcast, Screen};

const RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const AV: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const FEATURES: &str = "DLNA.ORG_OP=00;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000";
const FETCH_WAIT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    ip: Ipv4Addr,
    control: Url,
}

type Found = Arc<Mutex<HashMap<String, (Speaker, Instant)>>>;

#[derive(Default)]
struct Discovery {
    allowed: bool,
    cancel: Option<oneshot::Sender<()>>,
    found: Found,
}

static SCAN: LazyLock<Mutex<Discovery>> = LazyLock::new(Default::default);

pub fn set_allowed(on: bool) {
    let mut scan = SCAN.lock().unwrap();
    scan.allowed = on;
    if !on {
        *scan = Discovery::default();
    }
}

pub fn stop() {
    let mut scan = SCAN.lock().unwrap();
    // Dropping the sender cancels even an in-flight description fetch. A late
    // response can only write to the previous scan's map.
    *scan = Discovery { allowed: scan.allowed, ..Default::default() };
}

pub fn speakers() -> Vec<Speaker> {
    let scan = SCAN.lock().unwrap();
    scan.found.lock().unwrap().values().map(|(s, _)| s.clone()).collect()
}

pub fn discover() {
    let mut scan = SCAN.lock().unwrap();
    if !scan.allowed || scan.cancel.as_ref().is_some_and(|tx| !tx.is_closed()) {
        return;
    }
    let (tx, rx) = oneshot::channel();
    let found = scan.found.clone();
    let started = std::thread::Builder::new().name("dlna-ssdp".into()).spawn(move || {
        let result = runtime().and_then(|rt| rt.block_on(async {
            tokio::select! {
                _ = rx => Ok(()),
                result = browse(found) => result,
            }
        }));
        if let Err(e) = result {
            log::warn!("dlna: discovery stopped: {e:#}");
        }
    });
    if started.is_ok() {
        scan.cancel = Some(tx);
    }
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread().enable_all().build()?)
}

fn http() -> anyhow::Result<Client> {
    Ok(Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(3)).build()?)
}

async fn xml(request: RequestBuilder) -> anyhow::Result<String> {
    let mut response = request.send().await?;
    ensure!(response.status().is_success(), "UPnP returned {}", response.status());
    let mut body = Vec::new();
    while let Some(bytes) = response.chunk().await? {
        ensure!(body.len() + bytes.len() <= 256 * 1024, "oversized UPnP response");
        body.extend_from_slice(&bytes);
    }
    Ok(String::from_utf8(body)?)
}

async fn browse(found: Found) -> anyhow::Result<()> {
    let http = http()?;
    let search = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {RENDERER}\r\n\r\n");
    let mut buf = [0; 8192];
    let mut first = true;
    loop {
        let socket = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        let mut seen = HashSet::new();
        if socket.send_to(search.as_bytes(), "239.255.255.250:1900").await.is_ok() {
            let until = tokio::time::Instant::now() + Duration::from_secs(4);
            while let Ok(Ok((n, SocketAddr::V4(peer)))) = tokio::time::timeout_at(until, socket.recv_from(&mut buf)).await {
                let ip = *peer.ip();
                let Some(url) = location(&buf[..n], ip) else { continue };
                if seen.len() >= 32 || !seen.insert(url.clone()) {
                    continue;
                }
                let request = http.get(url.clone());
                let found = found.clone();
                tokio::spawn(async move {
                    if let Ok(body) = xml(request).await && let Some(s) = renderer(&body, &url, ip) {
                        found.lock().unwrap().insert(s.id.clone(), (s, Instant::now()));
                    }
                });
            }
        }
        found.lock().unwrap().retain(|_, (_, at)| at.elapsed() < Duration::from_secs(65));
        if !first {
            tokio::time::sleep(Duration::from_secs(16)).await;
        }
        first = false;
    }
}

// Neither an SSDP reply nor a device's XML may direct requests to another host,
// a proxy, loopback, or a name that will be resolved again later.
fn same_host(url: &Url, ip: Ipv4Addr) -> bool {
    url.scheme() == "http" && url.host() == Some(Host::Ipv4(ip)) && url.username().is_empty() && url.password().is_none()
}

fn location(packet: &[u8], ip: Ipv4Addr) -> Option<Url> {
    if !ip.is_private() {
        return None;
    }
    let mut lines = std::str::from_utf8(packet).ok()?.lines();
    if !lines.next()?.starts_with("HTTP/1.1 200 ") {
        return None;
    }
    let header = |key: &str| lines.clone().filter_map(|line| line.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim());
    if header("st")? != RENDERER {
        return None;
    }
    let url = Url::parse(header("location")?).ok()?;
    same_host(&url, ip).then_some(url)
}

fn child<'a>(node: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node.children().find(|c| c.has_tag_name(tag))?.text().map(str::trim).filter(|s| !s.is_empty())
}

fn renderer(body: &str, location: &Url, ip: Ipv4Addr) -> Option<Speaker> {
    let doc = Document::parse(body).ok()?;
    let root = doc.root_element();
    let device = root.descendants().find(|d| d.has_tag_name("device") && child(*d, "deviceType") == Some(RENDERER))?;
    let name = child(device, "friendlyName")?;
    let id = child(device, "UDN")?.to_ascii_lowercase();
    if !id.starts_with("uuid:") || id.len() <= 5 || id.len() > 128 || id.contains(',') || name.len() > 256 {
        return None;
    }
    let services = device.children().find(|c| c.has_tag_name("serviceList"))?;
    let av = services.children().find(|s| s.has_tag_name("service") && child(*s, "serviceType") == Some(AV))?;
    let base = match child(root, "URLBase") {
        Some(base) => location.join(base).ok()?,
        None => location.clone(),
    };
    let control = base.join(child(av, "controlURL")?).ok()?;
    same_host(&control, ip).then(|| Speaker { id, name: name.into(), ip, control })
}

fn media_args(url: &str, song: Option<(String, String)>) -> String {
    // Escape the song inside DIDL, then that entire document inside SOAP.
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (title, artist) = song.unwrap_or_else(|| (crate::APP_NAME.into(), String::new()));
    let (class, mime, attrs) = if url.ends_with(".ts") {
        ("videoItem", "video/mpeg", "resolution=\"1280x720\"")
    } else {
        ("audioItem.musicTrack", "audio/wav", "sampleFrequency=\"44100\" nrAudioChannels=\"2\" bitsPerSample=\"16\"")
    };
    let didl = format!(r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="1" parentID="0" restricted="1"><dc:title>{}</dc:title><upnp:artist>{}</upnp:artist><upnp:class>object.item.{class}</upnp:class><res protocolInfo="http-get:*:{mime}:{FEATURES}" {attrs}>{url}</res></item></DIDL-Lite>"#, escape(&title), escape(&artist));
    let metadata = escape(&didl);
    format!("<CurrentURI>{url}</CurrentURI><CurrentURIMetaData>{metadata}</CurrentURIMetaData>")
}

async fn action(http: &Client, control: &Url, name: &str, args: &str) -> anyhow::Result<String> {
    let body = format!(r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{name} xmlns:u="{AV}"><InstanceID>0</InstanceID>{args}</u:{name}></s:Body></s:Envelope>"#);
    let mut request = http.post(control.clone()).header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{AV}#{name}\"")).body(body);
    if matches!(name, "SetAVTransportURI" | "Play") {
        request = request.timeout(FETCH_WAIT);
    }
    let reply = xml(request).await.with_context(|| format!("DLNA {name}"))?;
    let doc = Document::parse(&reply)?;
    let response = format!("{name}Response");
    ensure!(doc.descendants().any(|n| n.has_tag_name(response.as_str())), "invalid DLNA {name} response");
    Ok(reply)
}

async fn play(http: &Client, control: &Url) -> anyhow::Result<()> {
    match action(http, control, "Play", "<Speed>1</Speed>").await {
        Ok(_) => Ok(()),
        // webOS can be playing the stream without ever acknowledging Play.
        // Don't retry it or send Stop: load still requires this renderer's GET
        // within FETCH_WAIT, and a stalled or broken stream fails on write.
        Err(e) if e.downcast_ref::<reqwest::Error>().is_some_and(reqwest::Error::is_timeout) => {
            log::info!("dlna: Play acknowledgement timed out; relying on the renderer's stream connection");
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn ours(reply: &str, url: &str) -> bool {
    Document::parse(reply).is_ok_and(|doc| doc.descendants().any(|n| n.has_tag_name("CurrentURI") && n.text() == Some(url)))
}

#[derive(Debug)]
pub struct Transitioning;

impl std::fmt::Display for Transitioning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("renderer still switching streams")
    }
}

async fn transitioning(http: &Client, control: &Url) -> bool {
    let Ok(reply) = action(http, control, "GetTransportInfo", "").await else { return false };
    Document::parse(&reply).is_ok_and(|doc| doc.descendants().any(|n| {
        n.has_tag_name("CurrentTransportState") && matches!(n.text(), Some("LG_TRANSITIONING" | "TRANSITIONING"))
    }))
}

async fn stop_owned(http: &Client, control: &Url, url: &str) -> bool {
    // Another phone or TV app may own the transport now. Check on every attempt.
    let Ok(reply) = action(http, control, "GetMediaInfo", "").await else { return false };
    ours(&reply, url) && action(http, control, "Stop", "").await.is_ok()
}

async fn load_uri(http: &Client, control: &Url, args: &str, previous: Option<&str>) -> anyhow::Result<()> {
    let Err(err) = action(http, control, "SetAVTransportURI", args).await else { return Ok(()) };
    if !transitioning(http, control).await {
        return Err(err);
    }
    // A previous Stop can race the TV switching to its player. Never infer
    // ownership from the host, title or port, even if it looks like Groova.
    if let Some(url) = previous && stop_owned(http, control, url).await {
        action(http, control, "SetAVTransportURI", args).await?;
        return Ok(());
    }
    Err(err.context(Transitioning))
}

// A renderer can stay in LG_TRANSITIONING after its server disappears. Let
// the controller finish its own guarded Stop before exiting or changing modes.
struct Active {
    control: Url,
    url: String,
    cancel: oneshot::Sender<()>,
    stopped: crossbeam_channel::Receiver<()>,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
static EXITING: AtomicBool = AtomicBool::new(false);

pub fn shutdown() {
    EXITING.store(true, Ordering::Release);
    let active = ACTIVE.lock().unwrap().take();
    if let Some(active) = active {
        drop(active.cancel);
        let _ = active.stopped.recv_timeout(Duration::from_millis(1500));
    }
}

/// The TV can block SetAVTransportURI on HEAD and Play on the first *samples*.
/// Keep SOAP independent from both accepting its GET and feeding the mixer.
struct Control {
    done: crossbeam_channel::Receiver<anyhow::Result<()>>,
    cancel: oneshot::Sender<()>,
    stopped: crossbeam_channel::Receiver<()>,
}

impl Control {
    fn start(control: Url, url: String, song: Option<(String, String)>) -> anyhow::Result<Self> {
        let (tx, done) = crossbeam_channel::bounded(1);
        let (cancel, mut canceled) = oneshot::channel();
        let (finished, stopped) = crossbeam_channel::bounded::<()>(0);
        let (shutdown, mut exiting) = oneshot::channel();
        let rt = runtime()?;
        let http = http()?;
        let previous = {
            let mut active = ACTIVE.lock().unwrap();
            ensure!(!EXITING.load(Ordering::Acquire), "closing Groova");
            active.replace(Active { control: control.clone(), url: url.clone(), cancel: shutdown, stopped: stopped.clone() })
        };
        std::thread::Builder::new().name("dlna-transport".into()).spawn(move || {
            let previous_url = previous.and_then(|old| {
                drop(old.cancel);
                // Dropping the sole sender wakes all waiting receivers.
                let _ = old.stopped.recv_timeout(Duration::from_secs(7));
                (old.control == control).then_some(old.url)
            });
            rt.block_on(async move {
                let cancel = async { tokio::select! { _ = &mut canceled => {}, _ = &mut exiting => {} } };
                tokio::pin!(cancel);
                let start = async {
                    load_uri(&http, &control, &media_args(&url, song), previous_url.as_deref()).await?;
                    play(&http, &control).await
                };
                tokio::select! {
                    biased;
                    _ = &mut cancel => { let _ = tx.send(Err(anyhow::anyhow!("DLNA session canceled"))); }
                    result = start => {
                        let failed = result.is_err();
                        let _ = tx.send(result);
                        if !failed { cancel.await; }
                    }
                }
                if !stop_owned(&http, &control, &url).await && transitioning(&http, &control).await {
                    stop_owned(&http, &control, &url).await;
                }
            });
            drop(finished);
        })?;
        Ok(Self { done, cancel, stopped })
    }

    // Serialize Stop and the next SetAVTransportURI. On a device switch, the
    // audio engine needs its mixer back immediately; cleanup can finish later.
    fn stop(self, dropping: &AtomicBool) -> anyhow::Result<()> {
        drop(self.cancel);
        while !dropping.load(Ordering::Relaxed) {
            match self.stopped.recv_timeout(Duration::from_millis(20)) {
                Ok(()) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            }
        }
        anyhow::bail!("stopped")
    }
}

pub struct Session {
    server: Server,
    target: Url,
    client: Option<TcpStream>,
    control: Option<Control>,
    screen: Option<Arc<Screen>>,
    video: Option<Box<Broadcast>>,
}

impl Session {
    pub fn connect(speaker: &Speaker, screen: Option<Arc<Screen>>) -> anyhow::Result<Self> {
        let peer = IpAddr::V4(speaker.ip);
        let route = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        route.connect((peer, speaker.control.port_or_known_default().context("missing port")?))?;
        let mut server = Server::start(route.local_addr()?.ip(), peer)?;
        server.video = screen.is_some();
        let mut session = Self { server, target: speaker.control.clone(), client: None, control: None, screen, video: None };
        session.client = Some(session.load(0, &AtomicBool::new(false))?);
        Ok(session)
    }

    fn load(&mut self, n: u64, stop: &AtomicBool) -> anyhow::Result<TcpStream> {
        self.video = self.screen.as_ref().map(|screen| Broadcast::new(screen.clone()).map(Box::new)).transpose()?;
        let url = self.server.url(n);
        let song = self.screen.as_ref().and_then(|screen| screen.metadata());
        let control = Control::start(self.target.clone(), url, song)?;
        let mut failed = None;
        let result = self.server.accept(n, FETCH_WAIT, || {
            if let Ok(Err(e)) = control.done.try_recv() {
                failed = Some(e);
            }
            failed.is_some() || stop.load(Ordering::Relaxed)
        }, Some(FEATURES));
        if let Some(e) = failed { return Err(e) }
        self.control = Some(control);
        result
    }
}

impl pull::Output for Session {
    fn take_client(&mut self) -> Option<TcpStream> {
        self.client.take()
    }

    fn reload(&mut self, n: u64, stop: &AtomicBool) -> anyhow::Result<TcpStream> {
        if let Some(control) = self.control.take() {
            control.stop(stop)?;
        }
        self.load(n, stop)
    }

    fn poll(&mut self, waiting: bool, _: Option<f32>, stop: &AtomicBool) -> anyhow::Result<()> {
        if waiting {
            if let Some(control) = self.control.take() {
                control.stop(stop)?;
            }
        } else if let Some(control) = &self.control && let Ok(result) = control.done.try_recv() {
            result?;
        }
        Ok(())
    }

    fn chunk_samples(&self) -> u64 {
        self.video.as_ref().map_or(pull::CHUNK, |video| video.until_frame())
    }

    fn send(&mut self, client: &mut TcpStream, pcm: &[u8]) -> anyhow::Result<()> {
        use std::io::Write;
        match &mut self.video {
            Some(video) => video.push(client, pcm),
            None => Ok(client.write_all(pcm)?),
        }
    }

    fn close(self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_missing_play_reply_does_not_cut_off_the_stream() {
        // Accept TCP connections but never answer SOAP. Only Play can be
        // confirmed by the renderer fetching the stream instead of replying.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/control", silent.local_addr().unwrap())).unwrap();
        let http = http().unwrap();
        let start = tokio::time::Instant::now();
        play(&http, &url).await.unwrap();
        assert!(start.elapsed() >= FETCH_WAIT);
        assert!(action(&http, &url, "SetAVTransportURI", "").await.is_err());
    }

    #[tokio::test]
    async fn an_explicit_play_rejection_still_fails() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/control", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"</s:Envelope>") { request.push(socket.read_u8().await.unwrap()); }
            assert!(String::from_utf8(request).unwrap().contains("#Play"));
            socket.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n").await.unwrap();
        });
        let err = play(&http().unwrap(), &url).await.unwrap_err();
        server.await.unwrap();
        assert!(format!("{err:#}").contains("UPnP returned 500"));
    }

    #[tokio::test]
    async fn only_a_stuck_stream_we_own_is_stopped_and_retried() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let old = "http://127.0.0.1:8770/token/1.ts";
        let next = "http://127.0.0.1:8770/token/2.ts";
        for previous in [Some(old), Some(next), None] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let control = Url::parse(&format!("http://{}/control", listener.local_addr().unwrap())).unwrap();
            let server = tokio::spawn(async move {
                let mut expected = vec!["SetAVTransportURI", "GetTransportInfo"];
                if previous.is_some() { expected.push("GetMediaInfo"); }
                if previous == Some(old) { expected.extend(["Stop", "SetAVTransportURI"]); }
                for (i, name) in expected.into_iter().enumerate() {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let mut request = Vec::new();
                    while !request.ends_with(b"</s:Envelope>") { request.push(socket.read_u8().await.unwrap()); }
                    assert!(String::from_utf8(request).unwrap().contains(&format!("#{name}\"")));
                    let status = if i == 0 { "500 Internal Server Error" } else { "200 OK" };
                    let payload = match name {
                        "GetTransportInfo" => "<CurrentTransportState>LG_TRANSITIONING</CurrentTransportState>".into(),
                        "GetMediaInfo" => format!("<CurrentURI>{old}</CurrentURI>"),
                        _ => String::new(),
                    };
                    let body = format!("<{name}Response>{payload}</{name}Response>");
                    let reply = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    socket.write_all(reply.as_bytes()).await.unwrap();
                }
            });
            let result = load_uri(&http().unwrap(), &control, &media_args(next, None), previous).await;
            if previous == Some(old) { result.unwrap(); } else { assert!(result.unwrap_err().is::<Transitioning>()); }
            server.await.unwrap();
        }
    }

    #[test]
    fn discovery_stays_on_the_responding_device() {
        let ip = Ipv4Addr::new(192, 168, 1, 21);
        let response = |host: &str| format!("HTTP/1.1 200 OK\r\nLoCaTion: http://{host}/desc.xml\r\nST: {RENDERER}\r\n\r\n");
        let url = location(response("192.168.1.21:1493").as_bytes(), ip).unwrap();
        for host in ["127.0.0.1", "192.168.1.22", "example.org", "user@192.168.1.21"] {
            assert!(location(response(host).as_bytes(), ip).is_none());
        }
        let xml = format!(r#"<root xmlns="urn:schemas-upnp-org:device-1-0"><device>
            <deviceType>{RENDERER}</deviceType><friendlyName>Living &amp; Dining</friendlyName><UDN>uuid:TV-123</UDN>
            <serviceList><service><serviceType>{AV}</serviceType><controlURL>av/control</controlURL></service></serviceList>
            </device></root>"#);
        let s = renderer(&xml, &url, ip).unwrap();
        assert_eq!(s.name, "Living & Dining");
        assert_eq!(s.id, "uuid:tv-123");
        assert_eq!(s.control.as_str(), "http://192.168.1.21:1493/av/control");
        for invalid in [xml.replace("av/control", "//elsewhere/"), xml.replace(AV, "other"), xml.replace(RENDERER, "other"), xml.replace("TV-123", "tv,second")] {
            assert!(renderer(&invalid, &url, ip).is_none());
        }
    }

    #[test]
    fn metadata_describes_only_the_local_wav_and_stop_checks_ownership() {
        let url = "http://192.168.1.2:8770/token/1.wav";
        let args = format!("<args>{}</args>", media_args(url, None));
        let doc = Document::parse(&args).unwrap();
        assert!(ours(&args, url));
        assert!(!ours(&args, "http://192.168.1.2:8770/token/2.wav"));
        let didl = Document::parse(child(doc.root_element(), "CurrentURIMetaData").unwrap()).unwrap();
        let res = didl.descendants().find(|n| n.has_tag_name("res")).unwrap();
        assert_eq!(res.text(), Some(url));
        assert!(res.attribute("protocolInfo").unwrap().starts_with("http-get:*:audio/wav:"));
    }

    #[test]
    fn video_metadata_escapes_the_song_at_both_xml_layers() {
        let url = "http://192.168.1.2:8770/token/1.ts";
        let args = format!("<args>{}</args>", media_args(url, Some(("A < B & C".into(), "One & Two".into()))));
        let doc = Document::parse(&args).unwrap();
        let didl = Document::parse(child(doc.root_element(), "CurrentURIMetaData").unwrap()).unwrap();
        let item = didl.descendants().find(|n| n.has_tag_name("item")).unwrap();
        assert_eq!(child(item, "title"), Some("A < B & C"));
        assert_eq!(child(item, "artist"), Some("One & Two"));
        assert_eq!(child(item, "class"), Some("object.item.videoItem"));
        assert_eq!(child(item, "res"), Some(url));
    }

    #[test]
    #[ignore = "requires an idle TV; opens its player for a short silent test"]
    fn live_renderer() -> anyhow::Result<()> {
        use std::num::NonZero;
        let name = std::env::var("GROOVA_TEST_DLNA_NAME")?;
        set_allowed(true);
        discover();
        let until = Instant::now() + Duration::from_secs(8);
        let speaker = loop {
            if let Some(s) = speakers().into_iter().find(|s| s.name == name) { break s; }
            ensure!(Instant::now() < until, "renderer not found");
            std::thread::sleep(Duration::from_millis(100));
        };
        let rt = runtime()?;
        let http = http()?;
        let get = |name| rt.block_on(action(&http, &speaker.control, name, ""));
        let state = get("GetTransportInfo")?;
        ensure!(state.contains(">STOPPED<") || state.contains(">NO_MEDIA_PRESENT<"), "renderer busy");
        let screen = std::env::var_os("GROOVA_TEST_TV_SCREEN").map(|_| crate::tv::tests::demo());
        let session = Session::connect(&speaker, screen.clone())?;
        let url = session.server.url(0);
        let silence = rodio::buffer::SamplesBuffer::new(NonZero::new(2).unwrap(), NonZero::new(44100).unwrap(), vec![0.0; 88200]);
        let stream = pull::play(session, silence, true, || eprintln!("lost renderer"))?;
        // Stay connected beyond the Play timeout, even when GET arrives immediately.
        std::thread::sleep(FETCH_WAIT + Duration::from_secs(15));
        let status = get("GetTransportInfo");
        let media = get("GetMediaInfo");
        drop(stream);
        std::thread::sleep(Duration::from_secs(2));
        set_allowed(false);
        ensure!(ours(&media?, &url), "different stream");
        ensure!(status?.contains(">PLAYING<"), "not playing");
        ensure!(!get("GetTransportInfo")?.contains(">PLAYING<"), "still playing");
        Ok(())
    }
}
