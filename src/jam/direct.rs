//! Automatic host-to-guest data channels. WebSocket membership is authoritative:
//! each socket gets a fresh connection number, even when resuming a member ID.
//! The relay keeps snapshots for recovery; confirmed links carry routine ticks.

use super::{Cmd, Event, Member, MAX_FRAME};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time::timeout;
use webrtc::data_channel::{DataChannel, DataChannelEvent};
use webrtc::peer_connection::{PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder, RTCIceGatheringState, RTCIceServer, RTCSessionDescription};

// Larger playlists go straight over the relay, never split across channels.
const MAX_DIRECT: usize = 16 * 1024;
const LABEL: &str = "jam-v1";
const RETRY: Duration = Duration::from_millis(900);
const CHECKPOINT: Duration = Duration::from_secs(120);

pub(super) enum Action {
    Relay(String),
    Event(Box<Event>),
    Playback(String),
}

enum Update {
    Signal(String),
    Open,
    Message(String),
    Closed,
}

struct Peer {
    connection: u32,
    name: String,
    open: bool,
    send: mpsc::Sender<String>,
    description: mpsc::Sender<String>,
    last_request: u64,
    first: bool,
    // One deadline per peer, never extended by sending more frames.
    awaiting: Option<(u64, Instant)>,
}

struct Pending {
    id: u64,
    at: Instant,
    text: String,
}

pub(super) struct Links {
    enabled: bool,
    you: String,
    host: String,
    peers: HashMap<String, Peer>,
    updates: mpsc::Sender<(String, u32, Update)>,
    incoming: mpsc::Receiver<(String, u32, Update)>,
    pending: VecDeque<Pending>,
    generation: Option<u32>,
    request_id: u64,
    serial: u64,
    state_serial: u64,
    first: bool,
    listeners: usize,
    checkpoint: Instant,
}

impl Links {
    pub fn new(enabled: bool) -> Self {
        let (updates, incoming) = mpsc::channel(64);
        Self { enabled, you: String::new(), host: String::new(), peers: HashMap::new(), updates, incoming, pending: VecDeque::new(), generation: None, request_id: 0, serial: 0, state_serial: 0, first: false, listeners: 0, checkpoint: Instant::now() }
    }

    pub fn welcome(&mut self, you: &str, host: &str, members: &[Member], generation: Option<u32>, first: bool) {
        self.first = first && generation.is_some();
        self.enabled &= generation.is_some() && members.iter().any(|m| m.id == you && m.p2p);
        self.you = you.to_owned();
        self.members(host, members, generation);
    }

    pub fn members(&mut self, host: &str, members: &[Member], generation: Option<u32>) -> bool {
        let listeners = members.iter().filter(|m| m.id != self.you).count();
        let refresh = self.first && host == self.you && listeners > self.listeners;
        self.listeners = listeners;
        if self.host != host || self.generation != generation {
            self.generation = generation;
            self.peers.clear();
            // A transfer can reverse the roles of the same two socket IDs.
            // Retire the entire old inbox, including any queued SDP and closes.
            (self.updates, self.incoming) = mpsc::channel(64);
            self.pending.clear();
            self.request_id = 0;
            self.serial = 0;
            self.state_serial = 0;
            self.host = host.to_owned();
        }
        if !self.enabled { return refresh; }
        if !members.iter().any(|m| m.id == host) {
            self.pending.clear();
        }
        self.peers.retain(|id, p| members.iter().any(|m| m.id == *id && m.p2p && m.connection == p.connection));
        let offer = self.you == host;
        for member in members.iter().filter(|m| m.p2p && m.id != self.you && (offer || m.id == host)) {
            if let Some(peer) = self.peers.get_mut(&member.id) {
                peer.name.clone_from(&member.name);
                continue;
            }
            let (send, messages) = mpsc::channel(16);
            let (description, remote) = mpsc::channel(1);
            let id = member.id.clone();
            let updates = self.updates.clone();
            let connection = member.connection;
            tokio::spawn(async move {
                let mut link = Link { id, connection, offer, updates, messages, remote };
                if let Err(e) = link.run().await {
                    log::debug!("jam: direct connection unavailable, using relay ({e})");
                }
                link.notify(Update::Closed).await;
            });
            self.peers.insert(member.id.clone(), Peer { name: member.name.clone(), connection: member.connection, open: false, send, description, last_request: 0, first: self.first && member.p2p_first, awaiting: None });
        }
        refresh
    }

    pub fn count(&self) -> usize {
        self.peers.values().filter(|p| p.open).count()
    }

    pub fn signal(&self, from: String, kind: String, sdp: String, generation: Option<u32>, connection: u32) {
        if generation != self.generation { return; }
        let expected = if self.host == self.you { "answer" } else { "offer" };
        if kind == expected && sdp.len() <= 16_384 && let Some(p) = self.peers.get(&from) && p.connection == connection {
            let _ = p.description.try_send(sdp);
        }
    }

    /// Ordered, reliable SCTP and an ordered relay retry queue mean older IDs
    /// are duplicates. Identity comes from signaling, never from a data frame.
    pub fn accept_request(&mut self, from: &str, id: Option<u64>) -> bool {
        let Some(id) = id else { return true };
        let Some(peer) = self.peers.get_mut(from) else { return false };
        if id <= peer.last_request { return false; }
        peer.last_request = id;
        true
    }

    /// Late joiners start with the relay's cached state, so they can use direct
    /// ticks immediately rather than waiting until the host changes songs.
    pub fn initial_state(&mut self, generation: Option<u32>, serial: Option<u64>) {
        if self.enabled && generation == self.generation && self.you != self.host {
            self.state_serial = serial.unwrap_or_default();
            self.serial = self.state_serial;
        }
    }

    /// A fast tick cannot overtake a full snapshot that was too large for SCTP.
    pub fn accept_playback(&mut self, text: &str, direct: bool) -> bool {
        if !self.enabled { return !direct; }
        #[derive(Deserialize)]
        struct Header { t: String, host: String, generation: u32, serial: u64, base: u64 }
        let Ok(h) = serde_json::from_str::<Header>(text) else { return !direct };
        if h.host != self.host || Some(h.generation) != self.generation || h.serial <= self.serial { return false; }
        match h.t.as_str() {
            "state" => self.state_serial = h.serial,
            "tick" if !direct || h.base == self.state_serial => {}
            _ => return false,
        }
        self.serial = h.serial;
        if direct && let Some(p) = self.peers.get(&self.host) && p.first {
            let _ = p.send.try_send(json!({"played":h.serial}).to_string());
        }
        true
    }

    pub fn outgoing(&mut self, text: String, offset: i64) -> Option<String> {
        let Some(generation) = self.generation else { return Some(text) };
        let Ok(mut v) = serde_json::from_str::<Value>(&text) else { return Some(text) };
        v["generation"] = generation.into();
        let jumped = v.as_object_mut()?.remove("jumped") == Some(Value::Bool(true));
        if self.first && self.you == self.host && self.listeners == 0 && v["t"] == "tick" && !jumped {
            return None;
        }
        if !self.enabled { return Some(v.to_string()); }
        match v["t"].as_str() {
            Some("state" | "tick") if self.host == self.you => {
                self.serial += 1;
                if v["t"] == "state" { self.state_serial = self.serial; }
                v["serial"] = self.serial.into();
                v["base"] = self.state_serial.into();
                v["host"] = self.host.clone().into();
                v["ts"] = (crate::unix_ms() as i64).saturating_add(offset).into();
                let stamped = v.to_string();
                if stamped.len() > MAX_FRAME { return Some(text); }
                if v["t"] == "state" { self.checkpoint = Instant::now(); }
                if stamped.len() > MAX_DIRECT { return Some(stamped); }
                let mut direct = Vec::new();
                for peer in self.peers.values_mut().filter(|p| p.open) {
                    if peer.send.try_send(stamped.clone()).is_ok() && peer.first {
                        let since = peer.awaiting.map_or_else(Instant::now, |(_, at)| at);
                        peer.awaiting = Some((self.serial, since));
                        direct.push(peer.connection);
                    }
                }
                if direct.is_empty() { return Some(stamped); }
                if v["t"] == "tick" && direct.len() == self.listeners {
                    if !jumped && self.checkpoint.elapsed() < CHECKPOINT { return None; }
                    self.checkpoint = Instant::now();
                    v["checkpoint"] = true.into();
                } else {
                    v["direct"] = direct.into();
                }
                Some(v.to_string())
            }
            Some("req") if self.peers.get(&self.host).is_some_and(|p| p.open) && text.len() + 128 <= MAX_DIRECT && self.pending.len() < 16 => {
                self.request_id += 1;
                v["requestId"] = self.request_id.into();
                v["host"] = self.host.clone().into();
                let text = v.to_string();
                if self.peers[&self.host].send.try_send(text.clone()).is_ok() {
                    self.pending.push_back(Pending { id: self.request_id, at: Instant::now(), text });
                    None
                } else {
                    Some(text)
                }
            }
            _ => Some(v.to_string()),
        }
    }

    pub async fn next(&mut self) -> Action {
        loop {
            let oldest = self.peers.values().filter_map(|p| p.awaiting.map(|(_, at)| at)).min();
            let deadline = self.pending.front().map(|p| p.at).into_iter().chain(oldest).min();
            let update = if let Some(at) = deadline {
                let remaining = RETRY.saturating_sub(at.elapsed());
                if remaining.is_zero() {
                    if oldest == Some(at) {
                        for peer in self.peers.values_mut() {
                            if peer.awaiting.is_some_and(|(_, since)| since.elapsed() >= RETRY) {
                                peer.awaiting = None;
                                peer.first = false;
                            }
                        }
                        log::info!("jam: missing playback acknowledgment, restoring relay delivery");
                        return Action::Event(Box::new(Event::Resync));
                    }
                    log::debug!("jam: retrying direct request over relay");
                    return Action::Relay(self.pending.pop_front().unwrap().text);
                }
                match timeout(remaining, self.incoming.recv()).await {
                    Ok(update) => update,
                    Err(_) => continue,
                }
            } else {
                self.incoming.recv().await
            };
            let Some((from, connection, update)) = update else { continue };
            let Some(peer) = self.peers.get_mut(&from) else { continue };
            if peer.connection != connection { continue; }
            match update {
                Update::Signal(sdp) => {
                    let kind = if self.you == self.host { "offer" } else { "answer" };
                    return Action::Relay(json!({"t":"signal", "to":from, "connection":connection, "generation":self.generation, "kind":kind, "sdp":sdp}).to_string());
                }
                Update::Open | Update::Closed => {
                    peer.open = matches!(update, Update::Open);
                    log::info!("jam: {} direct connections", self.count());
                    return Action::Event(Box::new(Event::Direct(self.count())));
                }
                Update::Message(text) if peer.open && self.you == self.host => {
                    #[derive(Deserialize)]
                    struct Played { played: u64 }
                    if let Ok(ack) = serde_json::from_str::<Played>(&text) {
                        if peer.awaiting.is_some_and(|(serial, _)| ack.played == serial) {
                            peer.awaiting = None;
                        }
                        continue;
                    }
                    #[derive(Deserialize)]
                    #[serde(rename_all = "camelCase")]
                    struct Request { t: String, host: String, generation: u32, request_id: u64, cmd: Cmd }
                    let Ok(r) = serde_json::from_str::<Request>(&text) else { continue };
                    if r.t != "req" || r.host != self.host || Some(r.generation) != self.generation { continue; }
                    let Some(cmd) = r.cmd.checked() else { continue };
                    let _ = peer.send.try_send(json!({"ack":r.request_id}).to_string());
                    let name = peer.name.clone();
                    if self.accept_request(&from, Some(r.request_id)) {
                        log::info!("jam: received direct request");
                        return Action::Event(Box::new(Event::Req { from, name, cmd }));
                    }
                }
                Update::Message(text) if peer.open && from == self.host => {
                    #[derive(Deserialize)]
                    struct Ack { ack: u64 }
                    if let Ok(a) = serde_json::from_str::<Ack>(&text) {
                        self.pending.retain(|p| p.id != a.ack);
                    } else {
                        return Action::Playback(text);
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;

struct Handler {
    gathered: mpsc::Sender<()>,
    channel: mpsc::Sender<Arc<dyn DataChannel>>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete { let _ = self.gathered.try_send(()); }
    }

    async fn on_data_channel(&self, dc: Arc<dyn DataChannel>) {
        let _ = self.channel.try_send(dc);
    }
}

struct Link {
    id: String,
    connection: u32,
    offer: bool,
    updates: mpsc::Sender<(String, u32, Update)>,
    messages: mpsc::Receiver<String>,
    remote: mpsc::Receiver<String>,
}

impl Link {
    async fn notify(&self, update: Update) {
        let _ = self.updates.send((self.id.clone(), self.connection, update)).await;
    }

    async fn run(&mut self) -> anyhow::Result<()> {
        let (gathered, mut done) = mpsc::channel(1);
        let (channel, mut incoming) = mpsc::channel(1);
        let stun = std::env::var("YTM_JAM_STUN").unwrap_or_else(|_| "stun:stun.l.google.com:19302".into());
        let mut config = RTCConfigurationBuilder::new();
        if !stun.is_empty() {
            config = config.with_ice_servers(vec![RTCIceServer { urls: vec![stun], ..Default::default() }]);
        }
        let pc = PeerConnectionBuilder::new().with_configuration(config.build())
            .with_handler(Arc::new(Handler { gathered, channel }))
            .with_udp_addrs(vec!["0.0.0.0:0"]).with_data_channel_send_buffer_limit(MAX_FRAME).build().await?;
        let connect = async {
            let (dc, local) = if self.offer {
                let dc = pc.create_data_channel(LABEL, None).await?;
                (Some(dc), pc.create_offer(None).await?)
            } else {
                let sdp = self.remote.recv().await.ok_or_else(|| anyhow::anyhow!("left"))?;
                pc.set_remote_description(RTCSessionDescription::offer(sdp)?).await?;
                (None, pc.create_answer(None).await?)
            };
            pc.set_local_description(local).await?;
            let _ = timeout(Duration::from_secs(3), done.recv()).await;
            let desc = pc.local_description().await.ok_or_else(|| anyhow::anyhow!("no SDP"))?;
            anyhow::ensure!(desc.sdp.len() <= 16_384);
            self.notify(Update::Signal(desc.sdp)).await;
            let dc = if let Some(dc) = dc {
                let sdp = self.remote.recv().await.ok_or_else(|| anyhow::anyhow!("left"))?;
                pc.set_remote_description(RTCSessionDescription::answer(sdp)?).await?;
                dc
            } else {
                incoming.recv().await.ok_or_else(|| anyhow::anyhow!("no channel"))?
            };
            anyhow::ensure!(dc.label().await? == LABEL);
            anyhow::ensure!(matches!(dc.poll().await, Some(DataChannelEvent::OnOpen)));
            anyhow::Ok(dc)
        };
        let result = match timeout(Duration::from_secs(15), connect).await {
            Ok(Ok(dc)) => self.exchange(dc).await,
            Ok(Err(e)) => Err(e),
            Err(e) => Err(e.into()),
        };
        let _ = pc.close().await;
        result
    }

    async fn exchange(&mut self, dc: Arc<dyn DataChannel>) -> anyhow::Result<()> {
        self.notify(Update::Open).await;
        let mut tokens = 20.0_f64;
        let mut last = Instant::now();
        loop {
            tokio::select! {
                message = self.messages.recv() => match message {
                    Some(text) => dc.try_send_text(&text).await?,
                    None => break,
                },
                event = dc.poll() => match event {
                    Some(DataChannelEvent::OnMessage(msg)) => {
                        // Apply the relay's per-peer budget locally too.
                        tokens = (tokens + last.elapsed().as_secs_f64() * 5.0).min(20.0);
                        last = Instant::now();
                        if msg.data.len() > MAX_DIRECT || tokens < 1.0 { break; }
                        tokens -= 1.0;
                        self.notify(Update::Message(String::from_utf8(msg.data.to_vec())?)).await;
                    }
                    Some(DataChannelEvent::OnClose | DataChannelEvent::OnClosing | DataChannelEvent::OnError) | None => break,
                    _ => {}
                }
            }
        }
        Ok(())
    }
}
