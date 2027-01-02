//! Groova Jam relay. One Durable Object per room relays small JSON control
//! messages between a host and its guests; audio never passes through here.
//! See README.md for the protocol.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use worker::*;

const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const MAX_MEMBERS: usize = 16;
const MAX_FRAME: usize = 256 * 1024;
const GRACE_MS: i64 = 5 * 60 * 1000;
const RESUME_MS: i64 = 15_000;
const BURST: f64 = 20.0;
const RATE_PER_SEC: f64 = 5.0;
/// Bound the gap between the last durable playhead and a process crash.
const CHECKPOINT_MS: i64 = 2 * 60 * 1000;
const SOLO_MS: i64 = 15 * 60 * 1000;
const BEAT_MS: i64 = 10 * 60 * 1000;

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let mut url = req.url()?;
    // Older desktop clients cannot follow redirects on a WebSocket handshake.
    if url.host_str() == Some("jam.axurion.co")
        && !req.headers().get("Upgrade")?.is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
    {
        url.set_host(Some("jam.groova.cc"))?;
        url.set_scheme("https").expect("HTTP URL");
        return Response::redirect_with_status(url, 307);
    }
    if url.path() == "/" && url.host_str() == Some("jam.groova.cc") {
        url.set_host(Some("groova.cc"))?;
        url.set_scheme("https").expect("HTTP URL");
        url.set_query(None);
        return Response::redirect_with_status(url, 307);
    }
    if url.path() == "/" {
        return Response::ok("Groova jam server");
    }
    if url.path() == "/favicon.svg" {
        let mut res = Response::ok(include_str!("../../assets/icon/groova.svg"))?;
        res.headers_mut().set("Content-Type", "image/svg+xml")?;
        return Ok(res);
    }
    if matches!(url.path(), "/join" | "/join/") {
        let page = include_str!("../join.html").replace("<!-- groova-icon -->", include_str!("../../assets/icon/groova.svg"));
        let mut res = Response::from_html(page)?;
        res.headers_mut().set("Referrer-Policy", "no-referrer")?;
        res.headers_mut().set("X-Robots-Tag", "noindex")?;
        // Some browsers don't match WebSockets against 'self'. Include the exact relay origin.
        let socket = url.origin().ascii_serialization().replacen("http", "ws", 1);
        res.headers_mut().set("Content-Security-Policy", &format!("default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src 'self' https://i.ytimg.com; connect-src 'self' {socket}; frame-ancestors 'none'; base-uri 'none'"))?;
        return Ok(res);
    }
    if url.path() == "/stats" {
        return stats_stub(&env)?.fetch_with_str("https://stats/stats").await;
    }
    let Some(raw) = url.path().strip_prefix("/jam/") else {
        return Response::error("not found", 404);
    };
    let code = raw.to_ascii_uppercase();
    if code.len() != 6 || !code.bytes().all(|b| ALPHABET.contains(&b)) {
        return Response::error("bad room code", 400);
    }
    let upgrade = req.headers().get("Upgrade")?.unwrap_or_default();
    if !upgrade.eq_ignore_ascii_case("websocket") {
        return Response::error("expected a websocket upgrade", 426);
    }
    let stub = env.durable_object("ROOMS")?.id_from_name(&code)?.get_stub()?;
    stub.fetch_with_request(req).await
}

/// Room-wide settings, kept in storage under "meta".
#[derive(Serialize, Deserialize, Default)]
struct Meta {
    /// A delayed close from an earlier use of the same room code is harmless.
    #[serde(default)]
    incarnation: String,
    host: String,
    #[serde(default)]
    generation: u32,
    control: bool,
    /// Guests may not add songs (they may by default).
    #[serde(default)]
    no_queue: bool,
    #[serde(default)]
    edit: bool,
    /// Join counter, so "earliest joined" is unambiguous.
    seq: u32,
    #[serde(default)]
    empty_since: Option<f64>,
    /// A process restart can lose every socket without running leave().
    #[serde(default)]
    last_occupied: Option<f64>,
    /// Keep the original deadline even while the last socket reconnects.
    #[serde(default)]
    solo_since: Option<f64>,
    #[serde(default)]
    last_report: Option<f64>,
    #[serde(default)]
    reservations: Vec<Reservation>,
    /// A process restart can drop every socket without calling leave(). Keep
    /// only what we need to recognize returning listeners, never their names.
    #[serde(default)]
    connected: Vec<ResumeSeat>,
}

#[derive(Serialize, Deserialize)]
struct ResumeSeat {
    id: String,
    joined: u32,
    token_hash: String,
}

fn resume_hash(token: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(token.as_bytes()))
}

/// Private, short-lived credentials. Never include these in public_member or URLs.
#[derive(Serialize, Deserialize)]
struct Reservation {
    id: String,
    token: String,
    joined: u32,
    until: f64,
}

impl Meta {
    fn waiting_host(&self) -> Option<&Reservation> {
        self.reservations.iter().find(|r| r.id == self.host)
    }

    /// Updated with the existing membership write, not on playback ticks.
    fn checkpoint_members<'a>(&mut self, members: impl Iterator<Item = &'a Member>) {
        self.connected = members.filter_map(Member::resume_seat).collect();
    }

    fn reserve(&mut self, seat: ResumeSeat, until: f64) {
        if self.reservations.len() >= MAX_MEMBERS {
            // Bound churn without ever evicting the host's reservation.
            if let Some(i) = self.reservations.iter().position(|r| r.id != self.host) {
                self.reservations.remove(i);
            }
        }
        self.reservations.push(Reservation { id: seat.id, joined: seat.joined, token: seat.token_hash, until });
    }

    fn take_reservation(&mut self, token: &str) -> Option<(String, u32)> {
        let hash = resume_hash(token);
        // Pre-upgrade reservations contain a UUID. A stored hash is never a credential.
        let i = self.reservations.iter().position(|r| {
            if r.token.starts_with("sha256:") { r.token == hash } else { r.token == token }
        })?;
        let r = self.reservations.swap_remove(i);
        Some((r.id, r.joined))
    }

    fn solo_expired(&self, now: f64) -> bool {
        self.solo_since.is_some_and(|at| now >= at + SOLO_MS as f64)
    }

    /// Observe before admitting a newcomer, then again with the final count.
    /// A socket replacement must not look like a departure followed by a join.
    fn observe(&mut self, count: usize, now: f64) -> bool {
        if count == 0 {
            // No close callback after a crash. Shared rooms were due for a
            // checkpoint; solo rooms had no such wakeup, but retain their cap.
            let since = self.empty_since.get_or_insert_with(|| {
                if self.solo_since.is_some() {
                    now
                } else {
                    self.last_occupied.map_or(now, |at| (at + CHECKPOINT_MS as f64).min(now))
                }
            });
            if now >= *since + GRACE_MS as f64 {
                return true;
            }
            // On a restart, restore the same grace period as a dropped socket.
            // Drain once: retries must not restart the clock or revive an old token.
            let until = *since + RESUME_MS as f64;
            for seat in std::mem::take(&mut self.connected) {
                self.reserve(seat, until);
            }
        } else {
            self.last_occupied = Some(now);
            self.empty_since = None;
            if count == 1 {
                self.solo_since.get_or_insert(now);
            } else {
                self.solo_since = None;
            }
        }
        self.solo_expired(now)
    }

    fn alarm_delay(&self, now: f64) -> i64 {
        let deadlines = [
            self.waiting_host().map(|r| r.until),
            self.empty_since.map(|at| at + GRACE_MS as f64),
            self.solo_since.map(|at| at + SOLO_MS as f64),
        ];
        deadlines.into_iter().flatten().reduce(f64::min)
            .map_or(CHECKPOINT_MS, |at| ((at - now).ceil() as i64).max(1))
    }

    fn beat_due(&self, count: usize, now: f64) -> bool {
        count >= 2 && self.last_report.is_none_or(|at| now >= at + BEAT_MS as f64)
    }

    fn expire(&mut self, now: f64, first: Option<&str>) -> bool {
        let waiting = self.waiting_host().is_some();
        self.reservations.retain(|r| r.until > now);
        if waiting && self.waiting_host().is_none() {
            if let Some(first) = first {
                self.set_host(first);
                return true;
            }
        }
        false
    }

    fn admit(&mut self, me: &Member, resumed: bool, others: usize, now: f64) {
        if resumed && me.id == self.host {
            // Same leader, new transport: keep permissions but invalidate in-flight commands.
            self.generation += 1;
        } else if others == 0 && self.waiting_host().is_none() {
            self.set_host(&me.id);
        }
        self.observe(others + 1, now);
        self.last_report = Some(now);
    }

    fn set_host(&mut self, id: &str) {
        self.host = id.to_owned();
        self.generation += 1;
        // The new host may not support collaborative edits.
        self.edit = false;
    }

    fn set_control(&mut self, on: bool, queue: Option<bool>, edit: bool) {
        self.control = on;
        // Older clients only send `on`. Keep the queue setting, but require a fresh opt-in.
        if let Some(queue) = queue {
            self.no_queue = !queue;
        }
        self.edit = edit && on && !self.no_queue;
    }

    fn denial(&self, kind: &str, is_host: bool) -> Option<&'static str> {
        let both = matches!(kind, "playnow" | "edit");
        let queue_only = matches!(kind, "add" | "next");
        // Legacy requests from the host bypass guest permissions.
        if is_host && !both && kind != "playing" {
            return None;
        }
        if !queue_only && !self.control {
            return Some("Only the host can control playback");
        }
        if (queue_only || both) && self.no_queue {
            return Some("The host turned off adding songs");
        }
        (kind == "edit" && !self.edit).then_some("The host turned off queue editing")
    }
}

/// Per-socket data, kept in the socket attachment so it survives hibernation.
#[derive(Serialize, Deserialize)]
struct Member {
    #[serde(default)]
    incarnation: String,
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<Value>,
    joined: u32,
    #[serde(default)]
    connection: u32,
    #[serde(default)]
    p2p: bool,
    #[serde(default)]
    first: bool,
    #[serde(default)]
    resume_token: Option<String>,
    // Socket-only fields: never checkpoint browser guests or host consent.
    #[serde(default)]
    party_guest: bool,
    #[serde(default)]
    party_enabled: bool,
    #[serde(default)]
    party_v2: bool,
    #[serde(default)]
    shared: Option<f64>,
    #[serde(default)]
    replies: Option<f64>,
    // All three buckets refill against the same timestamp.
    tokens: f64,
    last: f64,
    /// Set once we've processed this socket's departure.
    #[serde(default)]
    gone: bool,
    /// The host's latest playhead. Ticks arrive every few seconds, so they live
    /// here (attachments survive hibernation) instead of costing a storage write each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tick: Option<Value>,
    #[serde(default)]
    tick_saved: bool,
}

fn party_reject(state: &State, pair: WebSocketPair, message: &str, code: u16) -> Result<Response> {
    state.accept_web_socket(&pair.server);
    send(&pair.server, &json!({"type":"error", "message":message}));
    pair.server.close(Some(code), Some(message))?;
    Response::from_websocket(pair.client)
}

fn valid_party_state(data: &Value) -> bool {
    data["position"].is_number() && data["playing"].is_boolean() && match data["type"].as_str() {
        Some("tick") => true,
        Some("state") => data.get("current").is_some() && data["queue"].as_array().is_some_and(|rows| {
            rows.iter().all(|row| row["owner"].is_string() && row["track"].is_object())
        }),
        _ => false,
    }
}

impl Member {
    fn take_token(&mut self, kind: &str, now: f64) -> bool {
        let elapsed = (now - self.last).max(0.0) / 1000.0;
        self.last = now;
        self.tokens = (self.tokens + elapsed * RATE_PER_SEC).min(BURST);
        let shared = self.shared.get_or_insert(10.0);
        *shared = (*shared + elapsed * 3.0).min(10.0);
        // Allow a simultaneous page refresh and a reply per browser.
        let replies = self.replies.get_or_insert(32.0);
        *replies = (*replies + elapsed * 16.0).min(32.0);
        let bucket = match kind {
            "party_state" if self.party_enabled => shared,
            "party_reply" if self.party_enabled => replies,
            _ => &mut self.tokens,
        };
        if *bucket < 1.0 { return false; }
        *bucket -= 1.0;
        true
    }

    fn can_publish(&self, meta: &Meta) -> bool {
        self.party_enabled && self.id == meta.host && self.incarnation == meta.incarnation
    }

    fn party_view(&self, data: &Value) -> Option<Value> {
        if data["type"] == "tick" {
            // Legacy pages extrapolate from their last full snapshot.
            return self.party_v2.then(|| json!({"type":"tick", "playing":data["playing"], "position":data["position"]}));
        }
        let queue: Vec<_> = data["queue"].as_array()?.iter().map(|row| json!({
            "track":row["track"], "name":row["name"], "id":row["id"], "mine":row["owner"] == self.id
        })).collect();
        Some(json!({"type":"state", "v2":true, "current":data["current"], "playing":data["playing"],
            "position":data["position"], "queue":queue}))
    }

    fn party_request(&self, op: &str, value: &str) -> Value {
        json!({"t":"party_request", "from":self.id, "name":self.name, "op":op, "value":value})
    }

    fn guest_frame(&self, text: &str) -> Option<Value> {
        if text.len() > 2048 {
            return None;
        }
        let frame: Value = serde_json::from_str(text).ok()?;
        if frame["t"] != "party_request" {
            return None;
        }
        let op = frame["op"].as_str()?;
        let value = frame["value"].as_str()?.trim();
        if value.chars().any(char::is_control) {
            return None;
        }
        match op {
            "search" if (1..=200).contains(&value.chars().count()) => (),
            "mine" if self.party_v2 && value.bytes().all(|b| b.is_ascii_digit()) && value.parse::<u32>().is_ok() => (),
            "add" if is_video_id(value) => (),
            "remove" if (1..=128).contains(&value.len()) => (),
            "hello" | "bye" if value.is_empty() => (),
            _ => return None,
        }
        Some(self.party_request(op, value))
    }

    fn resume_seat(&self) -> Option<ResumeSeat> {
        let token = self.resume_token.as_deref()?;
        Some(ResumeSeat { id: self.id.clone(), joined: self.joined, token_hash: resume_hash(token) })
    }

    async fn save_tick(&mut self, storage: &Storage) -> Result<()> {
        if !self.tick_saved {
            if let Some(tick) = &self.tick {
                storage.put("tick", tick.to_string()).await?;
                self.tick_saved = true;
            }
        }
        Ok(())
    }

    fn receives_relay(&self, direct: &[u32]) -> bool {
        !self.p2p || !direct.contains(&self.connection)
    }
}

#[durable_object]
pub struct Room {
    state: State,
    env: Env,
}

impl DurableObject for Room {
    fn new(state: State, env: Env) -> Self {
        // Keepalives are answered by the runtime without waking us up.
        if let Ok(pair) = WebSocketRequestResponsePair::new("ping", "pong") {
            state.set_websocket_auto_response(&pair);
        }
        Self { state, env }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        let url = req.url()?;
        let param = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
        let create = param("create");
        let pair = WebSocketPair::new()?;
        if param("party").as_deref() == Some("1") {
            return self.join_party(pair, clean_name(&param("name").unwrap_or_default()), param("pv").as_deref() == Some("2")).await;
        }
        if !matches!(create.as_deref(), Some("0" | "1")) || param("v").is_some_and(|v| v != "1") {
            return self.reject(pair, "bad", "expected create=0|1 and v=1");
        }

        let storage = self.state.storage();
        let now = now();
        let mut members = self.members(None);
        let resume = param("resume").as_deref() == Some("1");
        let credential = req.headers().get("X-Jam-Resume")?;
        let mut old = storage.get::<Meta>("meta").await?;
        let lost_sockets = members.is_empty() && old.as_ref().is_some_and(|m| m.empty_since.is_none());
        let expired = old.as_mut().is_some_and(|m| m.observe(self.occupancy(members.len()), now));
        let mut meta = match old {
            old if create.as_deref() == Some("1") => {
                if !members.is_empty() {
                    return self.reject(pair, "taken", "that room code is in use");
                }
                if let Some(m) = old.filter(|m| !expired && m.waiting_host().is_some_and(|r| r.until > now)) {
                    if lost_sockets {
                        self.save_empty(&m, now).await?;
                    }
                    return self.reject(pair, "taken", "that room code is in use");
                }
                // Nobody is here, so whatever an abandoned room left behind can go.
                storage.delete_all().await?;
                Meta { incarnation: new_token()?, ..Default::default() }
            }
            Some(m) => {
                if expired {
                    // A request can beat a delayed alarm after downtime.
                    if m.solo_expired(now) {
                        self.end(true).await?;
                    } else {
                        storage.delete_alarm().await?;
                        storage.delete_all().await?;
                        if lost_sockets {
                            self.report("leave", 0).await;
                        }
                    }
                    return self.reject(pair, "not_found", "no such room");
                }
                m
            }
            None => return self.reject(pair, "not_found", "no such room"),
        };
        meta.expire(now, members.first().map(|(_, m)| m.id.as_str()));
        // A half-open socket may still be here when its owner reconnects.
        let mut identity = None;
        if let Some(token) = credential {
            if let Some(seat) = meta.take_reservation(&token) {
                identity = Some(seat);
            } else if let Some(i) = members.iter().position(|(_, m)| m.resume_token.as_ref() == Some(&token)) {
                let (old, mut m) = members.remove(i);
                if m.party_enabled {
                    self.close_party();
                }
                m.gone = true;
                old.serialize_attachment(&m)?;
                let _ = old.close(Some(4000), Some("replaced"));
                m.save_tick(&storage).await?;
                identity = Some((m.id, m.joined));
            } else {
                if lost_sockets {
                    self.save_empty(&meta, now).await?;
                }
                return self.reject(pair, "expired", "session expired");
            }
        }
        if members.len() + usize::from(meta.waiting_host().is_some()) >= MAX_MEMBERS {
            return self.reject(pair, "full", "the room is full");
        }
        meta.seq += 1;
        let resumed = identity.is_some();
        let (id, joined) = identity.unwrap_or_else(|| (random_id(), meta.seq));
        let me = Member {
            incarnation: meta.incarnation.clone(),
            first: param("first").as_deref() == Some("1"),
            tick_saved: false,
            id,
            name: clean_name(&param("name").unwrap_or_default()),
            profile: None,
            joined,
            connection: meta.seq,
            resume_token: if resume { Some(new_token()?) } else { None },
            p2p: param("p2p").as_deref() == Some("1"),
            party_v2: false, shared: None, replies: None,
            party_guest: false,
            party_enabled: false,
            tokens: BURST,
            last: now,
            gone: false,
            tick: None,
        };
        meta.checkpoint_members(members.iter().map(|(_, m)| m).chain([&me]));
        meta.admit(&me, resumed, members.len(), now);
        storage.put("meta", &meta).await?;
        storage.set_alarm(meta.alarm_delay(now)).await?;

        let ws = pair.server;
        self.state.accept_web_socket(&ws);
        ws.serialize_attachment(&me)?;

        let mut list = member_list(&members);
        // A resumed socket goes back to its original place in listener rotation.
        let at = members.partition_point(|(_, m)| m.joined < me.joined);
        list.insert(at, public_member(&me));
        let stored = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Value>(&s).ok());
        // The newest tick any member holds; the one saved with the last state if none does.
        let latest = |m: &&(WebSocket, Member)| m.1.tick.as_ref().and_then(|t| t["ts"].as_u64());
        let tick = members.iter().max_by_key(latest).and_then(|(_, m)| m.tick.clone());
        send(&ws, &json!({
            "t": "welcome", "you": me.id, "host": meta.host, "control": meta.control, "queue": !meta.no_queue,
            "party": true, "browser_party": true, "party_v2": true, "generation": meta.generation, "edit": meta.edit, "members": list, "now": now as u64,
            "resumeToken": me.resume_token, "p2pFirst": true, "profiles": true,
            "state": stored(storage.get("state").await?),
            "tick": match tick {
                Some(t) => Some(t),
                None => stored(storage.get("tick").await?),
            },
        }));
        // The newcomer already has the list in its welcome.
        let update = json!({ "t": "members", "host": meta.host, "generation": meta.generation, "edit": meta.edit, "members": list });
        for (other, _) in &members {
            send(other, &update);
        }
        let ev = if create.as_deref() == Some("1") { "create" } else { "join" };
        self.report(ev, list.len()).await;
        Response::from_websocket(pair.client)
    }

    async fn websocket_message(&self, ws: WebSocket, msg: WebSocketIncomingMessage) -> Result<()> {
        let Some(mut me) = ws.deserialize_attachment::<Member>()? else { return Ok(()) };
        if me.gone {
            return Ok(());
        }
        let now = now();
        if me.party_guest {
            let allowed = me.take_token("", now);
            ws.serialize_attachment(&me)?;
            if !allowed {
                send(&ws, &json!({"type":"error", "message":"Slow down."}));
                return Ok(());
            }
            let request = match msg {
                WebSocketIncomingMessage::String(text) => me.guest_frame(&text),
                _ => None,
            };
            let Some(request) = request else {
                send(&ws, &json!({"type":"error", "message":"Invalid party request."}));
                return Ok(());
            };
            if request["op"] == "bye" {
                self.leave(&ws, false).await?;
                return ws.close(Some(1000), Some("bye"));
            }
            let meta = self.state.storage().get::<Meta>("meta").await?;
            if let Some(host) = meta.filter(|m| m.incarnation == me.incarnation && !m.solo_expired(now))
                .and_then(|m| self.party_host(&m)) {
                send(&host, &request);
            } else {
                ws.close(Some(1000), Some("party ended"))?;
            }
            return Ok(());
        }
        let parsed = match msg {
            WebSocketIncomingMessage::String(text) if text.len() > MAX_FRAME => Err("frame too large"),
            WebSocketIncomingMessage::String(text) => serde_json::from_str::<Map<String, Value>>(&text)
                .map_err(|_| "expected a JSON object"),
            _ => Err("binary frames are not supported"),
        };
        let mut m = match parsed {
            Ok(m) => m,
            Err(reason) => {
                let allowed = me.take_token("", now);
                ws.serialize_attachment(&me)?;
                return if allowed { error(&ws, "bad", reason) } else { error(&ws, "rate", "slow down") };
            }
        };
        let t = m.remove("t").and_then(|t| t.as_str().map(String::from)).unwrap_or_default();
        let allowed = me.take_token(&t, now);
        ws.serialize_attachment(&me)?;
        if t == "party_state" {
            let Some(seq) = m.get("seq").and_then(Value::as_u64) else {
                return error(&ws, "bad", "missing party sequence");
            };
            let ack = |ok: bool| send(&ws, &json!({"t":"party_ack", "seq":seq, "ok":ok}));
            let Some(data) = m.get("data").filter(|d| allowed && me.party_enabled && valid_party_state(d)) else {
                ack(false);
                return Ok(());
            };
            let meta = self.state.storage().get::<Meta>("meta").await?;
            if !meta.is_some_and(|meta| me.can_publish(&meta) && !meta.solo_expired(now)
                && m.get("generation").is_none_or(|g| g.as_u64() == Some(meta.generation as u64))) {
                ack(false);
                return Ok(());
            }
            let mut ok = true;
            for (socket, guest) in self.sockets(None, true) {
                if guest.incarnation == me.incarnation {
                    if let Some(view) = guest.party_view(data) {
                        ok &= socket.send_with_str(view.to_string()).is_ok();
                    }
                }
            }
            ack(ok);
            return Ok(());
        }
        if !allowed {
            return error(&ws, "rate", "slow down");
        }

        let storage = self.state.storage();
        let Some(mut meta) = storage.get::<Meta>("meta").await? else { return Ok(()) };
        if me.incarnation != meta.incarnation {
            return Ok(());
        }
        if meta.solo_expired(now) {
            return self.end(true).await;
        }
        let is_host = meta.host == me.id;
        if matches!(t.as_str(), "state" | "tick" | "control" | "reject" | "transfer" | "end" | "party" | "party_reply") && !is_host {
            return error(&ws, "denied", "only the host can do that");
        }

        if let Some(generation) = m.get("generation") {
            if generation.as_u64() != Some(meta.generation as u64) {
                return error(&ws, "stale", "host changed");
            }
        }
        match t.as_str() {
            "ping" => send(&ws, &json!({ "t": "pong", "c": m.get("c"), "s": now as u64 })),
            "party" => {
                let Some(enabled) = m.get("enabled").and_then(Value::as_bool) else {
                    return error(&ws, "bad", "party needs enabled: bool");
                };
                me.party_enabled = enabled;
                ws.serialize_attachment(&me)?;
                if !enabled {
                    self.close_party();
                    if meta.solo_since.is_none() && self.members(None).len() == 1 {
                        self.update_party_timer(&mut meta, 1).await?;
                    }
                }
            }
            "party_reply" => {
                let Some(to) = m.get("to").and_then(Value::as_str) else {
                    return error(&ws, "bad", "missing recipient");
                };
                let Some(data) = m.get("data").filter(|d| matches!(d["type"].as_str(), Some("state" | "results" | "error" | "mine" | "added"))) else {
                    return error(&ws, "bad", "invalid party reply");
                };
                if me.party_enabled {
                    if let Some((guest, _)) = self.sockets(None, true).find(|(_, x)| x.id == to && x.incarnation == me.incarnation) {
                        send(&guest, data);
                    }
                }
            }
            "profile" => {
                me.name = clean_name(m.get("name").and_then(Value::as_str).unwrap_or(&me.name));
                me.profile = Some(clean_profile(&m));
                ws.serialize_attachment(&me)?;
                let members = member_list(&self.members(None));
                self.broadcast(&json!({"t":"members", "host":meta.host, "generation":meta.generation, "edit":meta.edit, "members":members}), None);
            }
            "reaction" => {
                if let Some(mood @ ("love" | "happy" | "wow")) = m.get("mood").and_then(Value::as_str) {
                    self.broadcast(&json!({"t":"reaction", "from":me.id, "mood":mood}), None);
                }
            }
            "state" | "tick" => {
                let state = t == "state";
                if state && !valid_state(&mut m) {
                    return error(&ws, "bad", "malformed state");
                }
                if !state && !valid_tick(&m) {
                    return error(&ws, "bad", "malformed tick");
                }
                let relay = playback_relay(&mut m, state);
                m.insert("ts".into(), (now as u64).into());
                m.insert("host".into(), me.id.clone().into());
                if state {
                    storage.put("state", serde_json::to_string(&m)?).await?;
                }
                me.tick = Some(json!({ "vid": m["vid"], "pos": m["pos"], "playing": m["playing"], "ts": now as u64 }));
                me.tick_saved = false;
                if state || relay.is_none() {
                    me.save_tick(&storage).await?;
                }
                ws.serialize_attachment(&me)?;
                if let Some(direct) = relay {
                    m.insert("t".into(), t.into());
                    let msg = Value::Object(m);
                    for (peer, member) in self.members(Some(&ws)) {
                        if member.receives_relay(&direct) {
                            send(&peer, &msg);
                        }
                    }
                }
            }
            "control" => {
                let Some(on) = m.get("on").and_then(Value::as_bool) else {
                    return error(&ws, "bad", "control needs on: bool");
                };
                let queue = m.get("queue").and_then(Value::as_bool);
                let edit = m.get("edit").and_then(Value::as_bool).unwrap_or(false);
                meta.set_control(on, queue, edit);
                storage.put("meta", &meta).await?;
                self.broadcast(&json!({ "t": "control", "on": on, "queue": !meta.no_queue, "edit": meta.edit }), None);
            }
            "reject" => {
                let Some(to) = m.get("to").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
                    return error(&ws, "bad", "reject needs a member ID");
                };
                let Some(reason @ ("stale" | "unavailable")) = m.get("reason").and_then(Value::as_str) else {
                    return error(&ws, "bad", "unknown rejection reason");
                };
                if let Some((guest, _)) = self.members(Some(&ws)).iter().find(|(_, x)| x.id == to) {
                    send(guest, &json!({ "t": "error", "code": reason }));
                }
            }
            "end" => self.end(false).await?,
            "transfer" => {
                let members = self.members(None);
                let Some((_, next)) = members.iter().find(|(_, x)| x.id != me.id && m.get("to").and_then(Value::as_str) == Some(&x.id)) else {
                    return error(&ws, "unavailable", "member left");
                };
                if me.tick.is_some() {
                    me.save_tick(&storage).await?;
                    me.tick = None;
                    ws.serialize_attachment(&me)?;
                }
                me.party_enabled = false;
                ws.serialize_attachment(&me)?;
                self.close_party();
                meta.set_host(&next.id);
                storage.put("meta", &meta).await?;
                self.broadcast(&json!({"t":"members", "host":meta.host, "generation":meta.generation, "edit":false, "members":member_list(&members)}), None);
            }
            "signal" => {
                // ICE candidates travel in the SDP. Never broadcast or persist it.
                let Some(to) = m.get("to").and_then(Value::as_str) else {
                    return error(&ws, "bad", "missing recipient");
                };
                let peers = self.members(Some(&ws));
                let Some((peer, recipient)) = peers.iter().find(|(_, x)| x.id == to) else {
                    return Ok(()); // left while gathering ICE candidates
                };
                if !me.p2p || !recipient.p2p || (!is_host && to != meta.host) {
                    return error(&ws, "denied", "only the host can do that");
                }
                // A resumed guest keeps the member ID, not the original ICE session.
                if m.get("connection").and_then(Value::as_u64) != Some(recipient.connection.into()) {
                    return Ok(());
                }
                let kind = if is_host { "offer" } else { "answer" };
                if m.get("kind").and_then(Value::as_str) != Some(kind)
                    || !m.get("sdp").and_then(Value::as_str).is_some_and(|s| (1..=16_384).contains(&s.len()))
                {
                    return error(&ws, "bad", "malformed signal");
                }
                send(peer, &json!({"t":"signal", "from":me.id, "connection":me.connection, "generation":meta.generation, "kind":kind, "sdp":m["sdp"]}));
            }
            "req" => {
                let mut cmd = m.remove("cmd").unwrap_or(Value::Null);
                let Some(kind) = valid_cmd(&mut cmd) else {
                    return error(&ws, "bad", "malformed req");
                };
                if let Some(reason) = meta.denial(kind, is_host) {
                    return error(&ws, "denied", reason);
                }
                let mut fwd = json!({ "t": "req", "from": me.id, "name": me.name, "cmd": cmd });
                if let Some(id) = m.get("requestId").and_then(Value::as_u64) {
                    // A retry over the relay belongs only to the same host's session.
                    if m.get("host").and_then(Value::as_str) != Some(&meta.host) {
                        return error(&ws, "stale", "host changed");
                    }
                    fwd["requestId"] = id.into();
                }
                if let Some((host, _)) = self.members(None).iter().find(|(_, x)| x.id == meta.host) {
                    send(host, &fwd);
                } else {
                    return error(&ws, "unavailable", "host reconnecting");
                }
            }
            "bye" => {
                self.leave(&ws, false).await?;
                let _ = ws.close(Some(1000), Some("bye"));
            }
            _ => return error(&ws, "bad", "unknown message type"),
        }
        Ok(())
    }

    async fn websocket_close(&self, ws: WebSocket, _code: usize, _reason: String, _clean: bool) -> Result<()> {
        self.leave(&ws, true).await?;
        // Complete the close handshake; harmless if the runtime already did.
        let _ = ws.close(Some(1000), Some("bye"));
        Ok(())
    }

    async fn websocket_error(&self, ws: WebSocket, _error: Error) -> Result<()> {
        self.leave(&ws, true).await
    }

    async fn alarm(&self) -> Result<Response> {
        let mut members = self.members(None);
        let storage = self.state.storage();
        let Some(mut meta) = storage.get::<Meta>("meta").await? else { return Response::ok("ok") };
        let now = now();
        let lost_sockets = members.is_empty() && meta.empty_since.is_none();
        if meta.observe(self.occupancy(members.len()), now) {
            if meta.solo_expired(now) {
                self.end(true).await?;
                return Response::ok("ok");
            }
            storage.delete_all().await?;
            if lost_sockets {
                self.report("leave", 0).await;
            }
        } else {
            let promoted = meta.expire(now, members.first().map(|(_, m)| m.id.as_str()));
            // Live ticks are socket attachments. Checkpoint only the current
            // leader's position, without rewriting the full queue every tick.
            if let Some((ws, host)) = members.iter_mut().find(|(_, m)| m.id == meta.host && m.tick.is_some() && !m.tick_saved) {
                host.save_tick(&storage).await?;
                ws.serialize_attachment(host)?;
            }
            let beat = meta.beat_due(members.len(), now);
            if beat {
                meta.last_report = Some(now);
            }
            storage.put("meta", &meta).await?;
            storage.set_alarm(meta.alarm_delay(now)).await?;
            if promoted {
                self.broadcast(&json!({"t":"members", "host":meta.host, "generation":meta.generation, "edit":false, "members":member_list(&members)}), None);
            }
            if lost_sockets {
                self.report("leave", 0).await;
            } else if beat {
                self.report("beat", members.len()).await;
            }
        }
        Response::ok("ok")
    }
}

impl Room {
    fn party_host(&self, meta: &Meta) -> Option<WebSocket> {
        self.sockets(None, false).find_map(|(ws, m)| {
            m.can_publish(meta).then_some(ws)
        })
    }

    async fn join_party(&self, pair: WebSocketPair, name: String, party_v2: bool) -> Result<Response> {
        let meta = self.state.storage().get::<Meta>("meta").await?;
        let Some((mut meta, host)) = meta.filter(|m| !m.solo_expired(now()))
            .and_then(|m| self.party_host(&m).map(|host| (m, host))) else {
            return party_reject(&self.state, pair, "Party mode is off.", 4004);
        };
        if self.sockets(None, true).count() >= MAX_MEMBERS {
            return party_reject(&self.state, pair, "The party is full.", 4029);
        }
        if meta.solo_since.is_some() {
            self.update_party_timer(&mut meta, 2).await?;
        }
        let guest = Member {
            incarnation: meta.incarnation, id: format!("party-{}", new_token()?), name,
            party_v2, shared: None, replies: None,
            party_guest: true, party_enabled: false, profile: None, joined: 0, connection: 0,
            p2p: false, first: false, resume_token: None, tokens: BURST, last: now(),
            gone: false, tick: None, tick_saved: false,
        };
        self.state.accept_web_socket(&pair.server);
        pair.server.serialize_attachment(&guest)?;
        send(&host, &guest.party_request("hello", ""));
        Response::from_websocket(pair.client)
    }

    // Only occupancy affects the solo deadline. Elections, stats and recovery use members alone.
    fn occupancy(&self, members: usize) -> usize {
        if members == 1 && self.sockets(None, true).next().is_some() { 2 } else { members }
    }

    async fn update_party_timer(&self, meta: &mut Meta, count: usize) -> Result<()> {
        let now = now();
        meta.observe(count, now);
        let storage = self.state.storage();
        storage.put("meta", &*meta).await?;
        storage.set_alarm(meta.alarm_delay(now)).await?;
        Ok(())
    }

    fn close_party(&self) {
        for (ws, mut guest) in self.sockets(None, true) {
            guest.gone = true;
            let _ = ws.serialize_attachment(&guest);
            send(&ws, &json!({"type":"closed"}));
            let _ = ws.close(Some(1000), Some("party ended"));
        }
    }

    /// A rejected handshake can be the first event after a restart. Pin the
    /// empty-room and host deadlines even though no member joined.
    async fn save_empty(&self, meta: &Meta, now: f64) -> Result<()> {
        let storage = self.state.storage();
        storage.put("meta", meta).await?;
        storage.set_alarm(meta.alarm_delay(now)).await?;
        self.report("leave", 0).await;
        Ok(())
    }

    async fn end(&self, solo: bool) -> Result<()> {
        self.close_party();
        let storage = self.state.storage();
        storage.delete_alarm().await?;
        storage.delete_all().await?;
        let ended = if solo { json!({"t":"ended", "reason":"solo"}) } else { json!({"t":"ended"}) };
        for (ws, mut member) in self.members(None) {
            member.gone = true;
            let _ = ws.serialize_attachment(&member);
            send(&ws, &ended);
            let _ = ws.close(Some(1000), Some("ended"));
        }
        self.report("end", 0).await;
        Ok(())
    }

    /// Refuse a connection: accept it just long enough to say why, then close.
    /// Hibernation-accepted with no attachment, so it never counts as a member
    /// and the runtime cleans up quietly if the client drops mid-close.
    fn reject(&self, pair: WebSocketPair, code: &str, msg: &str) -> Result<Response> {
        let close_code = match code {
            "not_found" => 4004,
            "taken" => 4009,
            "full" => 4029,
            _ => 4000,
        };
        self.state.accept_web_socket(&pair.server);
        send(&pair.server, &json!({ "t": "error", "code": code, "msg": msg }));
        pair.server.close(Some(close_code), Some(code))?;
        Response::from_websocket(pair.client)
    }

    /// Live members in join order, optionally leaving one socket out.
    fn members(&self, skip: Option<&WebSocket>) -> Vec<(WebSocket, Member)> {
        let mut out: Vec<_> = self.sockets(skip, false).collect();
        out.sort_by_key(|(_, m)| m.joined);
        out
    }

    fn sockets<'a>(&self, skip: Option<&'a WebSocket>, party: bool) -> impl Iterator<Item = (WebSocket, Member)> + 'a {
        self.state
            .get_websockets()
            .into_iter()
            .filter(move |w| Some(w) != skip)
            .filter_map(move |w| {
                let m = w.deserialize_attachment::<Member>().ok().flatten()?;
                (!m.gone && m.party_guest == party).then_some((w, m))
            })
    }

    /// Tells Stats how many people this room has now, and logs the event for
    /// Workers Logs. Metrics are best effort: a failure never breaks the room.
    async fn report(&self, ev: &str, members: usize) {
        let Some(code) = self.state.id().name() else { return };
        console_log!("{}", json!({ "jam": ev, "members": members }));
        let body = json!({ "code": code, "ev": ev, "members": members }).to_string();
        let mut init = RequestInit::new();
        init.with_method(Method::Post).with_body(Some(body.into()));
        let sent = async {
            let req = Request::new_with_init("https://stats/report", &init)?;
            stats_stub(&self.env)?.fetch_with_request(req).await
        };
        if let Err(e) = sent.await {
            console_error!("stats report failed: {e}");
        }
    }

    fn broadcast(&self, msg: &Value, skip: Option<&WebSocket>) {
        for (ws, _) in self.members(skip) {
            send(&ws, msg);
        }
    }

    /// Runs once per socket, whether it said bye, closed, or errored.
    async fn leave(&self, ws: &WebSocket, dropped: bool) -> Result<()> {
        let Some(mut me) = ws.deserialize_attachment::<Member>()? else { return Ok(()) };
        if me.gone {
            return Ok(());
        }
        me.gone = true;
        let _ = ws.serialize_attachment(&me);

        let storage = self.state.storage();
        let Some(mut meta) = storage.get::<Meta>("meta").await? else { return Ok(()) };
        if me.incarnation != meta.incarnation {
            return Ok(());
        }
        if me.party_guest {
            if let Some(host) = self.party_host(&meta) {
                send(&host, &me.party_request("bye", ""));
                if self.occupancy(self.members(None).len()) == 1 {
                    self.update_party_timer(&mut meta, 1).await?;
                }
            }
            return Ok(());
        }
        if meta.host == me.id {
            self.close_party();
        }
        me.save_tick(&storage).await?;
        let rest = self.members(Some(ws));
        // Finish the handoff before awaiting an external stats request: another
        // join or command can run while that request is in flight.
        let now = now();
        let first = rest.first().map(|(_, m)| m.id.as_str());
        meta.expire(now, first);
        meta.checkpoint_members(rest.iter().map(|(_, m)| m));
        if let Some(seat) = me.resume_seat().filter(|_| dropped) {
            meta.reserve(seat, now + RESUME_MS as f64);
        } else if meta.host == me.id {
            if let Some(first) = first {
                meta.set_host(first);
            }
        }
        if rest.is_empty() {
            meta.empty_since = Some(now);
        }
        if meta.observe(self.occupancy(rest.len()), now) {
            return self.end(true).await;
        }
        meta.last_report = Some(now);
        storage.put("meta", &meta).await?;
        storage.set_alarm(meta.alarm_delay(now)).await?;
        let update = json!({ "t": "members", "host": meta.host, "generation": meta.generation, "edit": meta.edit, "members": member_list(&rest) });
        for (other, _) in &rest {
            send(other, &update);
        }
        self.report("leave", rest.len()).await;
        Ok(())
    }
}

fn now() -> f64 {
    Date::now().as_millis() as f64
}

fn send(ws: &WebSocket, msg: &Value) {
    // A socket that's mid-close can refuse sends; that's fine.
    let _ = ws.send_with_str(msg.to_string());
}

fn error(ws: &WebSocket, code: &str, msg: &str) -> Result<()> {
    send(ws, &json!({ "t": "error", "code": code, "msg": msg }));
    Ok(())
}

fn member_list(members: &[(WebSocket, Member)]) -> Vec<Value> {
    members.iter().map(|(_, m)| public_member(m)).collect()
}

fn public_member(member: &Member) -> Value {
    let mut m = json!({ "id": member.id, "name": member.name });
    if let Some(profile) = &member.profile {
        m["profile"] = profile.clone();
    }
    if member.p2p {
        m["p2p"] = true.into();
        if member.first {
            m["p2pFirst"] = true.into();
        }
        m["connection"] = member.connection.into();
    }
    m
}

/// Only public choices go into the attachment, never arbitrary client fields.
fn clean_profile(m: &Map<String, Value>) -> Value {
    let index = |key: &str, count| m.get(key).and_then(Value::as_u64).filter(|n| *n < count).unwrap_or(0);
    let status: String = m.get("status").and_then(Value::as_str).unwrap_or_default().trim().chars()
        .filter(|c| !c.is_control()).take(48).collect();
    json!({"cat":index("cat", 4), "color":index("color", 8), "status":status})
}

fn new_token() -> Result<String> {
    use worker::wasm_bindgen::JsCast;
    let global: web_sys::WorkerGlobalScope = js_sys::global().unchecked_into();
    Ok(global.crypto()?.random_uuid())
}

fn random_id() -> String {
    (0..8)
        .map(|_| ALPHABET[(js_sys::Math::random() * ALPHABET.len() as f64) as usize] as char)
        .collect()
}

/// Trimmed, control characters stripped, at most 32 chars, "Guest" if empty.
fn clean_name(raw: &str) -> String {
    let name: String = raw.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(32).collect();
    match name.trim_end() {
        "" => "Guest".into(),
        n => n.into(),
    }
}

fn is_num(v: Option<&Value>) -> bool {
    v.is_some_and(Value::is_number)
}

/// Routing hints are per transport, never part of a snapshot. On malformed
/// input relay to everyone rather than silently dropping a playback update.
fn playback_relay(m: &mut Map<String, Value>, state: bool) -> Option<Vec<u32>> {
    let direct = m.remove("direct");
    if m.remove("checkpoint") == Some(Value::Bool(true)) && !state {
        return None;
    }
    Some(direct.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default())
}

fn valid_tick(m: &Map<String, Value>) -> bool {
    m.get("vid").and_then(Value::as_str).is_some_and(|v| v.is_empty() || is_video_id(v))
        // Within what a WebSocket attachment can hold (JS safe integers).
        && m.get("pos").and_then(Value::as_f64).is_some_and(|p| p.abs() <= 9_007_199_254_740_991.0)
        && m.get("playing").is_some_and(Value::is_boolean)
}

/// Every song in the queue is checked (see `clean_track`).
fn valid_state(m: &mut Map<String, Value>) -> bool {
    valid_tick(m)
        && m.get_mut("queue").and_then(Value::as_array_mut).is_some_and(|q| q.iter_mut().all(clean_track))
        && is_num(m.get("index"))
        && m.get("by").is_some_and(Value::is_object)
}

/// Returns the command kind if the command is well formed.
fn valid_cmd(cmd: &mut Value) -> Option<&str> {
    let ok = match cmd.get("k")?.as_str()? {
        "add" | "next" | "playnow" => cmd.get_mut("track").is_some_and(clean_track),
        "playing" => cmd.get("on").is_some_and(Value::is_boolean),
        "edit" => valid_edit(cmd),
        "seek" => is_num(cmd.get("pos")),
        "jump" => is_num(cmd.get("index")),
        "toggle" | "skip" | "prev" => true,
        _ => false,
    };
    if ok { cmd.get("k")?.as_str() } else { None }
}

/// Only the host knows whether the revision is current and the rows are in bounds.
fn valid_edit(cmd: &mut Value) -> bool {
    let Some(revision) = cmd.get("revision").and_then(Value::as_str) else { return false };
    if revision.len() != 36 || !revision.bytes().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    }) {
        return false;
    }
    let index = |v: &Value| v.as_u64().is_some_and(|n| usize::try_from(n).is_ok());
    match cmd.get("op").and_then(Value::as_str) {
        Some("replace" | "append" | "next") => cmd.get_mut("tracks").and_then(Value::as_array_mut).is_some_and(|tracks| {
            (1..=500).contains(&tracks.len()) && tracks.iter_mut().all(clean_track)
        }),
        Some("clear" | "shuffle") => true,
        Some("move") => cmd.get("from").is_some_and(index) && cmd.get("gap").is_some_and(index),
        Some("remove") => cmd.get("rows").and_then(Value::as_array).is_some_and(|rows| {
            (1..=120).contains(&rows.len()) && rows.iter().all(index)
        }),
        _ => false,
    }
}

/// A song as members may pass it on: its ID (and the one it stands for, if any) a YouTube
/// video ID, since clients put it in file names. Pictures from anywhere but YouTube's own
/// image hosts over https are taken out, as clients fetch them.
fn clean_track(t: &mut Value) -> bool {
    let Some(t) = t.as_object_mut() else { return false };
    let id_ok = |v: &Value| v.as_str().is_some_and(is_video_id);
    if !t.get("id").is_some_and(id_ok) || t.get("stands_for").is_some_and(|v| !v.is_null() && !id_ok(v)) {
        return false;
    }
    if let Some(Value::Array(thumbs)) = t.get_mut("thumbs") {
        thumbs.retain(|th| th.get("url").and_then(Value::as_str).is_some_and(youtube_image));
    }
    true
}

/// 11 letters, digits, `-` or `_`.
fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// An https link to one of the hosts YouTube's pictures come from.
fn youtube_image(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let ours = |domain: &str| host == domain || host.strip_suffix(domain).is_some_and(|sub| sub.ends_with('.'));
    host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') && (ours("ytimg.com") || ours("googleusercontent.com") || ours("ggpht.com"))
}

fn stats_stub(env: &Env) -> Result<Stub> {
    env.durable_object("STATS")?.id_from_name("global")?.get_stub()
}

/// A room that hasn't reported in this long is presumed gone. Longer than
/// both the shared-room heartbeat and the entire solo waiting period.
const STALE_MS: i64 = 25 * 60 * 1000;
/// How often Stats looks for stale rooms. A room can therefore linger in the
/// live counts for up to STALE_MS + SWEEP_MS (30 minutes) after it vanished.
const SWEEP_MS: i64 = 5 * 60 * 1000;
/// How long a `/stats` answer is reused, so polling dashboards cost nothing.
const STATS_CACHE_MS: i64 = 20 * 1000;

/// The live-room figures, kept as running values so no request has to scan
/// the `live` table. `largest` is `None` when it must be re-read from the table
/// (the biggest room just shrank or left).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Live {
    rooms: i64,
    listeners: i64,
    largest: Option<i64>,
}

impl Live {
    /// One room's row went from `prev` members (None: no row) to `new`.
    fn change(&mut self, prev: Option<i64>, new: Option<i64>) {
        self.rooms += new.is_some() as i64 - prev.is_some() as i64;
        self.listeners += new.unwrap_or(0) - prev.unwrap_or(0);
        if let Some(l) = self.largest {
            let shrank = prev == Some(l) && new.unwrap_or(0) < l;
            self.largest = if shrank { None } else { Some(l.max(new.unwrap_or(0))) };
        }
    }

    /// `rooms` stale rows holding `listeners` people in all were deleted.
    fn swept(&mut self, rooms: i64, listeners: i64) {
        if rooms > 0 {
            self.rooms -= rooms;
            self.listeners -= listeners;
            self.largest = None;
        }
    }
}

/// One object for the whole service: rooms report joins and leaves here, and
/// `GET /stats` reads it. Holds counts only, never room codes or names.
#[durable_object]
pub struct Stats {
    sql: SqlStorage,
    /// Rebuilt from the table with one scan when the object wakes up.
    live: RefCell<Option<Live>>,
    last_sweep: Cell<i64>,
    /// The last `/stats` answer and when it was made.
    cache: RefCell<Option<(i64, Value)>>,
}

#[derive(Deserialize)]
struct Report {
    code: String,
    ev: String,
    members: u32,
}

#[derive(Deserialize)]
struct Num {
    v: Option<f64>,
}

#[derive(Deserialize)]
struct Counts {
    rooms: f64,
    listeners: f64,
    largest: f64,
}

#[derive(Deserialize)]
struct Prev {
    started: f64,
    members: f64,
}

#[derive(Deserialize)]
struct Day {
    day: String,
    rooms: f64,
    joins: f64,
    peak_listeners: f64,
}

impl DurableObject for Stats {
    fn new(state: State, _env: Env) -> Self {
        let sql = state.storage().sql();
        for q in [
            "CREATE TABLE IF NOT EXISTS live (code TEXT PRIMARY KEY, members INTEGER NOT NULL, started INTEGER NOT NULL, seen INTEGER NOT NULL)",
            // Lets the stale sweep read only the stale rows. Safe to run on the existing table.
            "CREATE INDEX IF NOT EXISTS live_seen ON live (seen)",
            "CREATE TABLE IF NOT EXISTS counters (k TEXT PRIMARY KEY, v INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS daily (day TEXT PRIMARY KEY, rooms INTEGER NOT NULL DEFAULT 0, joins INTEGER NOT NULL DEFAULT 0, peak_listeners INTEGER NOT NULL DEFAULT 0)",
        ] {
            if let Err(e) = sql.exec(q, None) {
                console_error!("stats schema: {e}");
            }
        }
        Self { sql, live: RefCell::new(None), last_sweep: Cell::new(0), cache: RefCell::new(None) }
    }

    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let now = now() as i64;
        self.sweep(now)?;
        match req.path().as_str() {
            "/report" => {
                let r: Report = req.json().await?;
                self.record(&r, now)?;
                Response::ok("ok")
            }
            "/stats" => {
                let cached = self.cache.borrow().as_ref().filter(|(at, _)| now - at < STATS_CACHE_MS).map(|(_, v)| v.clone());
                let body = match cached {
                    Some(v) => v,
                    None => {
                        let v = self.snapshot(now)?;
                        *self.cache.borrow_mut() = Some((now, v.clone()));
                        v
                    }
                };
                let mut res = Response::from_json(&body)?;
                res.headers_mut().set("Cache-Control", "no-store")?;
                res.headers_mut().set("Access-Control-Allow-Origin", "*")?;
                Ok(res)
            }
            _ => Response::error("not found", 404),
        }
    }
}

impl Stats {
    fn record(&self, r: &Report, now: i64) -> Result<()> {
        let day = day_of(now);
        let code = r.code.as_str();
        let mut live = self.load()?;
        let prev: Option<Prev> = self.sql.exec("SELECT started, members FROM live WHERE code = ?", vec![code.into()])?.to_array()?.into_iter().next();
        let prev_members = prev.as_ref().map(|p| p.members as i64);
        let new_members = (r.members > 0).then_some(r.members as i64);
        live.change(prev_members, new_members);
        if r.members == 0 {
            // A stretch with people in it just ended.
            if let Some(prev) = prev {
                self.sql.exec("DELETE FROM live WHERE code = ?", vec![code.into()])?;
                self.bump("sessions", 1)?;
                self.bump("session_ms", now - prev.started as i64)?;
            }
        } else {
            self.sql.exec(
                "INSERT INTO live (code, members, started, seen) VALUES (?, ?, ?, ?)
                 ON CONFLICT(code) DO UPDATE SET members = excluded.members, seen = excluded.seen",
                vec![code.into(), (r.members as i64).into(), now.into(), now.into()],
            )?;
        }
        self.sql.exec("INSERT OR IGNORE INTO daily (day) VALUES (?)", vec![day.as_str().into()])?;
        self.sql.exec("INSERT OR IGNORE INTO counters (k, v) VALUES ('since', ?)", vec![now.into()])?;
        match r.ev.as_str() {
            "create" => {
                self.bump("rooms_created", 1)?;
                self.bump("joins", 1)?;
                self.sql.exec("UPDATE daily SET rooms = rooms + 1, joins = joins + 1 WHERE day = ?", vec![day.as_str().into()])?;
            }
            "join" => {
                self.bump("joins", 1)?;
                self.bump("guest_joins", 1)?;
                self.sql.exec("UPDATE daily SET joins = joins + 1 WHERE day = ?", vec![day.as_str().into()])?;
            }
            "end" => self.bump("rooms_ended", 1)?,
            _ => {}
        }
        self.store(live);
        if prev_members.is_none() && new_members.is_some() {
            self.peak("peak_rooms", live.rooms)?;
        }
        if new_members > prev_members {
            self.peak("peak_listeners", live.listeners)?;
        }
        // A steady room may be the first report of a new UTC day.
        self.sql.exec(
            "UPDATE daily SET peak_listeners = ? WHERE day = ? AND peak_listeners < ?",
            vec![live.listeners.into(), day.as_str().into(), live.listeners.into()],
        )?;
        Ok(())
    }

    /// The running live figures, counted from the table if this object just woke up.
    fn load(&self) -> Result<Live> {
        if let Some(l) = *self.live.borrow() {
            return Ok(l);
        }
        let c: Counts = self
            .sql
            .exec("SELECT count(*) AS rooms, coalesce(sum(members), 0) AS listeners, coalesce(max(members), 0) AS largest FROM live", None)?
            .to_array()?
            .into_iter()
            .next()
            .ok_or_else(|| Error::RustError("live count".into()))?;
        let l = Live { rooms: c.rooms as i64, listeners: c.listeners as i64, largest: Some(c.largest as i64) };
        self.store(l);
        Ok(l)
    }

    fn store(&self, l: Live) {
        *self.live.borrow_mut() = Some(l);
    }

    /// Drops rooms that stopped reporting, at most once per SWEEP_MS. Reads only the
    /// stale rows (through the `seen` index) and takes exactly those out of the totals.
    fn sweep(&self, now: i64) -> Result<()> {
        if self.last_sweep.get() != 0 && now - self.last_sweep.get() < SWEEP_MS {
            return Ok(());
        }
        let mut live = self.load()?;
        let cutoff = now - STALE_MS;
        let c: Counts = self
            .sql
            .exec("SELECT count(*) AS rooms, coalesce(sum(members), 0) AS listeners, 0 AS largest FROM live WHERE seen < ?", vec![cutoff.into()])?
            .to_array()?
            .into_iter()
            .next()
            .ok_or_else(|| Error::RustError("stale count".into()))?;
        if c.rooms > 0.0 {
            self.sql.exec("DELETE FROM live WHERE seen < ?", vec![cutoff.into()])?;
            live.swept(c.rooms as i64, c.listeners as i64);
            self.store(live);
            *self.cache.borrow_mut() = None;
        }
        self.last_sweep.set(now);
        Ok(())
    }

    fn snapshot(&self, now: i64) -> Result<Value> {
        let c = |k: &str| self.num("SELECT v FROM counters WHERE k = ?", vec![k.into()]).map(|v| v.unwrap_or(0.0) as i64);
        let mut live = self.load()?;
        let (rooms, listeners) = (live.rooms, live.listeners);
        // Only re-read when the biggest room shrank or left since the last look.
        let largest = match live.largest {
            Some(l) => l,
            None => {
                let l = self.num("SELECT max(members) AS v FROM live", None)?.unwrap_or(0.0) as i64;
                live.largest = Some(l);
                self.store(live);
                l
            }
        };
        let (sessions, session_ms) = (c("sessions")?, c("session_ms")?);
        let avg_min = if sessions > 0 { (session_ms as f64 / sessions as f64 / 60_000.0 * 10.0).round() / 10.0 } else { 0.0 };
        let daily: Vec<Day> = self
            .sql
            .exec("SELECT day, rooms, joins, peak_listeners FROM daily ORDER BY day DESC LIMIT 30", None)?
            .to_array()?;
        let since = c("since")?;
        Ok(json!({
            "live": { "rooms": rooms, "listeners": listeners, "largest_room": largest },
            "totals": {
                "rooms_created": c("rooms_created")?,
                "joins": c("joins")?,
                "guest_joins": c("guest_joins")?,
                "rooms_ended": c("rooms_ended")?,
                "sessions": sessions,
                "avg_session_min": avg_min,
            },
            "peaks": { "rooms": c("peak_rooms")?, "listeners": c("peak_listeners")? },
            "daily": daily.iter().map(|d| json!({
                "day": d.day, "rooms": d.rooms as i64, "joins": d.joins as i64, "peak_listeners": d.peak_listeners as i64,
            })).collect::<Vec<_>>(),
            "since": (since > 0).then_some(since),
            "now": now,
        }))
    }

    fn num(&self, q: &str, binds: impl Into<Option<Vec<SqlStorageValue>>>) -> Result<Option<f64>> {
        Ok(self.sql.exec(q, binds)?.to_array::<Num>()?.into_iter().next().and_then(|n| n.v))
    }

    fn bump(&self, k: &str, by: i64) -> Result<()> {
        self.sql.exec(
            "INSERT INTO counters (k, v) VALUES (?, ?) ON CONFLICT(k) DO UPDATE SET v = v + excluded.v",
            vec![k.into(), by.into()],
        )?;
        Ok(())
    }

    fn peak(&self, k: &str, val: i64) -> Result<()> {
        self.sql.exec(
            "INSERT INTO counters (k, v) VALUES (?, ?) ON CONFLICT(k) DO UPDATE SET v = excluded.v WHERE v < excluded.v",
            vec![k.into(), val.into()],
        )?;
        Ok(())
    }
}

/// "YYYY-MM-DD" in UTC.
fn day_of(ms: i64) -> String {
    let iso: String = js_sys::Date::new(&(ms as f64).into()).to_iso_string().into();
    iso[..10].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REVISION: &str = "99bf7124-3641-4cca-8be4-b1e2c920d531";

    #[test]
    fn solo_wait_survives_replacement_disconnect_resume_and_reload() {
        let mut meta = Meta::default();
        assert!(!meta.observe(1, 0.0));
        assert_eq!(meta.alarm_delay(0.0), 900_000);
        assert!(!meta.observe(1, 600_000.0));
        assert!(!meta.beat_due(1, 600_000.0));
        meta.empty_since = Some(895_000.0);
        meta.reservations.push(Reservation { id: meta.host.clone(), token: "token".into(), joined: 1, until: 910_000.0 });
        assert!(!meta.observe(0, 895_000.0));
        assert_eq!(meta.alarm_delay(895_000.0), 5_000);
        let mut meta: Meta = serde_json::from_value(serde_json::to_value(meta).unwrap()).unwrap();
        meta.reservations.clear();
        assert!(!meta.observe(1, 899_999.0));
        assert_eq!(meta.alarm_delay(899_999.0), 1);
        assert!(meta.observe(1, 900_000.0));
    }

    #[test]
    fn shared_rooms_checkpoint_without_a_timeout_and_restart_wait_on_last_guest_exit() {
        let mut meta: Meta = serde_json::from_value(json!({"host":"a", "control":true, "seq":1})).unwrap();
        assert!(!meta.observe(1, 0.0));
        assert!(!meta.observe(2, 1.0));
        meta.last_report = Some(1.0);
        for i in 1..=5 {
            let now = 1.0 + f64::from(i) * 120_000.0;
            assert_eq!(meta.alarm_delay(now), 120_000);
            assert!(!meta.observe(2, now));
            assert_eq!(meta.beat_due(2, now), i == 5);
        }
        assert!(!meta.observe(3, 10_000_000.0));
        assert!(!meta.observe(2, 11_000_000.0));
        assert!(!meta.observe(1, 12_000_000.0));
        assert_eq!(meta.alarm_delay(12_000_000.0), SOLO_MS);
        assert!(meta.observe(1, 12_900_000.0));
    }

    #[test]
    fn lost_solo_socket_never_gets_grace_past_the_solo_deadline() {
        let mut meta = Meta::default();
        meta.observe(1, 0.0);
        assert!(!meta.observe(0, 800_000.0));
        assert_eq!(meta.alarm_delay(800_000.0), 100_000);
        assert!(meta.observe(0, 900_000.0));
        let mut late = Meta::default();
        late.observe(1, 0.0);
        assert!(late.observe(0, 950_000.0));
    }

    #[test]
    fn profile_is_bounded_and_only_contains_public_fields() {
        let msg = json!({"cat":9, "color":-1, "status":"x\n".repeat(60), "id":"other", "resumeToken":"private"});
        assert_eq!(clean_profile(msg.as_object().unwrap()), json!({"cat":0, "color":0, "status":"x".repeat(48)}));
    }

    #[test]
    fn first_is_opt_in_and_direct_targets_only_the_current_p2p_connection() {
        let mut peer: Member = serde_json::from_value(json!({
            "id":"a", "name":"A", "joined":1, "connection":7, "tokens":1.0, "last":0.0
        })).unwrap();
        assert!(!peer.first);
        peer.first = true;
        assert!(public_member(&peer).get("p2pFirst").is_none());
        assert!(peer.receives_relay(&[7]));
        peer.p2p = true;
        assert_eq!(public_member(&peer)["p2pFirst"], true);
        peer.first = false;
        assert!(public_member(&peer).get("p2pFirst").is_none());
        assert!(!peer.receives_relay(&[7]));
        peer.connection += 1;
        assert!(peer.receives_relay(&[7]));
    }

    #[test]
    fn playback_hints_are_transient_and_only_checkpoint_ticks_suppress_relay() {
        for state in [false, true] {
            let mut msg = json!({"direct":[1, 4294967295u32], "pos":42});
            assert_eq!(playback_relay(msg.as_object_mut().unwrap(), state), Some(vec![1, u32::MAX]));
            assert_eq!(msg, json!({"pos":42}));
            let mut msg = json!({"checkpoint":true});
            assert_eq!(playback_relay(msg.as_object_mut().unwrap(), state), state.then(Vec::new));
            for bad in [json!([4294967296u64]), json!([1, -1]), json!("1")] {
                let mut msg = json!({"direct":bad, "checkpoint":"true"});
                assert_eq!(playback_relay(msg.as_object_mut().unwrap(), state), Some(vec![]));
                assert_eq!(msg, json!({}));
            }
        }
    }

    #[test]
    fn empty_deadline_survives_reload_and_is_canceled_on_rejoin() {
        let mut meta = Meta { empty_since: Some(100.0), ..Default::default() };
        let deadline = 100.0 + GRACE_MS as f64;
        assert!(!meta.observe(0, deadline - 1.0));
        assert_eq!(meta.alarm_delay(deadline - 1.0), 1);
        let mut reloaded: Meta = serde_json::from_str(&serde_json::to_string(&meta).unwrap()).unwrap();
        assert!(reloaded.observe(0, deadline));
        assert!(!meta.observe(2, deadline - 1.0));
        assert_eq!(meta.empty_since, None);
        assert!(!meta.observe(2, deadline + GRACE_MS as f64));
    }

    #[test]
    fn a_restart_without_close_events_cannot_revive_a_stale_room() {
        let mut meta = Meta::default();
        meta.observe(2, 100.0);
        let checkpoint = 100.0 + CHECKPOINT_MS as f64;
        let expired = checkpoint + GRACE_MS as f64;
        let mut stale: Meta = serde_json::from_str(&serde_json::to_string(&meta).unwrap()).unwrap();
        assert!(stale.observe(0, expired));
        assert!(!meta.observe(0, checkpoint));
        assert_eq!(meta.alarm_delay(checkpoint), GRACE_MS);
        assert!(!meta.observe(0, expired - 1.0));
        assert!(meta.observe(0, expired));
    }

    #[test]
    fn party_frames_replace_identity_and_exclude_room_commands() {
        let guest = listener("party-123", 0);
        assert!(!guest.party_enabled);
        let frame = |op: &str, value: &str| guest.guest_frame(&json!({
            "t":"party_request", "op":op, "value":value, "from":"host", "name":"fake", "cmd":"skip"
        }).to_string());
        assert_eq!(frame("search", " song "), Some(json!({"t":"party_request", "op":"search",
            "value":"song", "from":"party-123", "name":"Private name"})));
        assert!(frame("add", "aaaaaaaaaaa").is_some());
        assert!(frame("remove", "row-2").is_some());
        assert!(frame("add", "bad").is_none());
        assert!(frame("search", &"x".repeat(201)).is_none());
        assert!(frame("transfer", "host").is_none());
        assert!(guest.guest_frame(r#"{"t":"state","op":"search","value":"song"}"#).is_none());
    }

    #[test]
    fn shared_party_views_isolate_sixteen_guests_and_legacy_ticks() {
        let mut state = json!({"type":"state", "current":null, "position":0, "playing":false,
            "queue":[{"track":{}, "owner":"party-7", "mine":true, "id":"row", "name":"Guest"}]});
        assert!(valid_party_state(&state));
        let tick = json!({"type":"tick", "playing":true, "position":100});
        for i in 0..16 {
            let mut guest = listener(&format!("party-{i}"), 0);
            let view = guest.party_view(&state).unwrap();
            assert_eq!(view["v2"], true);
            assert_eq!(view["queue"][0]["mine"], i == 7);
            assert!(!view.to_string().contains("party-7"));
            assert!(guest.party_view(&tick).is_none());
            guest.party_v2 = true;
            assert_eq!(guest.party_view(&tick), Some(tick.clone()));
            let mine = |value: &str| guest.guest_frame(&json!({"t":"party_request", "op":"mine", "value":value}).to_string());
            assert_eq!(mine("0").unwrap()["from"], guest.id);
            for bad in ["", "-1", "+1", "1.5", "4294967296"] { assert!(mine(bad).is_none()); }
        }
        state["queue"][0]["owner"] = Value::Null;
        assert!(!valid_party_state(&state));
    }

    #[test]
    fn party_limits_are_independent_and_transfer_revokes_publishing() {
        let mut meta = Meta::default();
        meta.set_host("a");
        let mut host = listener("a", 1);
        host.party_enabled = true;
        assert!(host.can_publish(&meta));
        for _ in 0..32 { assert!(host.take_token("party_reply", 0.0)); }
        assert!(!host.take_token("party_reply", 0.0));
        for _ in 0..10 { assert!(host.take_token("party_state", 0.0)); }
        assert!(!host.take_token("party_state", 0.0));
        assert!(host.take_token("state", 0.0));
        assert!(!host.take_token("tick", 0.0));
        for kind in ["party_reply", "party_state", "tick"] { assert!(host.take_token(kind, 1000.0)); }
        meta.set_host("b");
        assert!(!host.can_publish(&meta));
        assert!(!listener("b", 2).can_publish(&meta));
    }

    fn listener(id: &str, joined: u32) -> Member {
        serde_json::from_value(json!({
            "id": id, "name": "Private name", "joined": joined, "resume_token": format!("secret-{id}"),
            "tokens": 1.0, "last": 0.0
        })).unwrap()
    }

    #[test]
    fn last_guest_back_first_cannot_take_the_host_after_a_restart() {
        let mut meta = Meta::default();
        let (host, early, late) = (listener("a", 1), listener("b", 2), listener("c", 3));
        meta.set_host(&host.id);
        meta.set_control(true, Some(true), true);
        meta.observe(3, 100.0);
        meta.checkpoint_members([&host, &early, &late].into_iter());
        let stored = serde_json::to_string(&meta).unwrap();
        assert!(!stored.contains("secret-") && !stored.contains("Private name"));

        let mut meta: Meta = serde_json::from_str(&stored).unwrap();
        assert!(!meta.observe(0, 200.0));
        assert_eq!(meta.alarm_delay(200.0), RESUME_MS);
        assert!(meta.take_reservation(&resume_hash("secret-a")).is_none());
        for (others, member) in [&late, &early, &host].into_iter().enumerate() {
            let token = member.resume_token.as_deref().unwrap();
            assert_eq!(meta.take_reservation(token), Some((member.id.clone(), member.joined)));
            assert!(meta.take_reservation(token).is_none());
            meta.admit(member, true, others, 300.0);
            assert_eq!(meta.host, host.id);
            assert!(meta.edit);
        }
        assert_eq!(meta.generation, 2);
        assert!(meta.waiting_host().is_none());
    }

    #[test]
    fn a_restart_preserves_the_original_order_and_only_one_host_deadline() {
        let mut meta = Meta::default();
        meta.set_host("a");
        meta.observe(3, 100.0);
        meta.checkpoint_members([listener("a", 1), listener("b", 2), listener("c", 3)].iter());
        assert!(!meta.observe(0, 200.0));
        let deadline = 200.0 + RESUME_MS as f64;
        assert!(!meta.observe(0, deadline - 1.0));
        assert_eq!(meta.alarm_delay(deadline - 1.0), 1);
        let mut returned = [meta.take_reservation("secret-c").unwrap(), meta.take_reservation("secret-b").unwrap()];
        returned.sort_by_key(|(_, joined)| *joined);
        let first = Some(returned[0].0.as_str());
        assert!(!meta.expire(deadline - 1.0, first));
        assert!(meta.expire(deadline, first));
        assert_eq!(meta.host, "b");
        assert!(meta.take_reservation("secret-a").is_none());
    }

    #[test]
    fn a_restart_respects_a_transfer_and_the_last_possible_disconnect_time() {
        let mut meta = Meta::default();
        let (creator, guest) = (listener("a", 1), listener("b", 2));
        meta.set_host(&creator.id);
        meta.observe(2, 100.0);
        meta.checkpoint_members([&creator, &guest].into_iter());
        meta.set_host(&guest.id);

        // The relay missed a checkpoint. Only the remainder of the grace period applies.
        let deadline = 100.0 + (CHECKPOINT_MS + RESUME_MS) as f64;
        assert!(!meta.observe(0, deadline - 1.0));
        assert_eq!(meta.waiting_host().unwrap().id, guest.id);
        assert_eq!(meta.alarm_delay(deadline - 1.0), 1);
        assert!(!meta.expire(deadline, None));
        assert!(meta.take_reservation("secret-b").is_none());
    }

    #[test]
    fn a_restart_cannot_revive_a_replaced_or_departed_listener() {
        let mut meta = Meta::default();
        let mut host = listener("a", 1);
        let mut legacy = listener("c", 3);
        legacy.resume_token = None;
        meta.set_host(&host.id);
        meta.checkpoint_members([&host, &listener("b", 2), &legacy].into_iter());
        host.resume_token = Some("rotated".into());
        meta.checkpoint_members([&host, &legacy].into_iter());
        assert!(!meta.observe(0, 200.0));
        assert_eq!(meta.reservations.len(), 1);
        assert!(meta.take_reservation("secret-a").is_none());
        assert!(meta.take_reservation("secret-b").is_none());
        assert_eq!(meta.take_reservation("rotated"), Some(("a".into(), 1)));
    }

    #[test]
    fn a_reservation_from_before_the_upgrade_still_works_once() {
        let mut meta: Meta = serde_json::from_value(json!({
            "host":"a", "control":false, "seq":1,
            "reservations":[{"id":"a", "joined":1, "token":"legacy", "until":1000.0}]
        })).unwrap();
        assert!(!meta.observe(0, 500.0));
        assert_eq!(meta.take_reservation("legacy"), Some(("a".into(), 1)));
        assert!(meta.take_reservation("legacy").is_none());
    }

    #[test]
    fn only_a_host_reservation_delays_promotion_and_never_extends_room_lifetime() {
        let mut meta = Meta::default();
        meta.set_host("a");
        meta.set_control(true, Some(true), true);
        let reserve = |id: &str, until| Reservation { id: id.into(), token: id.into(), joined: 1, until };
        meta.reservations.push(reserve("guest", 900.0));
        assert_eq!(meta.alarm_delay(100.0), CHECKPOINT_MS);
        meta.reservations.push(reserve("a", 500.0));
        assert_eq!(meta.alarm_delay(100.0), 400);
        assert!(!meta.expire(499.0, Some("b")));
        assert!(meta.expire(500.0, Some("b")));
        assert_eq!(meta.host, "b");
        assert!(!meta.edit);
        assert!(!meta.expire(1000.0, Some("c")));
        assert_eq!(meta.generation, 2);
        meta.empty_since = Some(1000.0);
        meta.reservations.push(reserve("b", 16_000.0));
        assert!(!meta.expire(16_000.0, None));
        assert_eq!(meta.alarm_delay(16_000.0), GRACE_MS - RESUME_MS);
    }

    #[test]
    fn edits_require_opt_in_from_the_current_host() {
        let mut meta: Meta = serde_json::from_value(json!({ "host": "a", "control": true, "seq": 1 })).unwrap();
        assert!(!meta.edit);
        assert!(meta.denial("edit", false).is_some());
        assert!(meta.denial("playnow", false).is_none());
        for (on, queue, edit) in [(false, true, true), (true, false, true), (true, true, false)] {
            meta.set_control(true, Some(true), true);
            assert!(meta.denial("edit", false).is_none());
            meta.set_control(on, Some(queue), edit);
            assert!(!meta.edit);
            assert!(meta.denial("edit", false).is_some());
            assert_eq!(meta.denial("playing", false).is_none(), on);
            assert_eq!(meta.denial("add", false).is_none(), queue);
            assert_eq!(meta.denial("playnow", false).is_none(), on && queue);
        }
        meta.set_control(true, Some(true), true);
        meta.set_host("b");
        assert!(!meta.edit);
        assert!(meta.control && !meta.no_queue);
    }

    #[test]
    fn playnow_and_bulk_edits_clean_each_track() {
        let track = json!({ "id": "aaaaaaaaaaa", "thumbs": [{ "url": "https://example.com/image" }] });
        let mut play = json!({ "k": "playnow", "track": track });
        assert_eq!(valid_cmd(&mut play), Some("playnow"));
        assert_eq!(play["track"]["thumbs"], json!([]));
        for op in ["replace", "append", "next"] {
            let mut cmd = json!({ "k": "edit", "revision": REVISION, "op": op, "tracks": [track, track] });
            assert_eq!(valid_cmd(&mut cmd), Some("edit"));
            assert_eq!(cmd["tracks"][1]["thumbs"], json!([]));
            cmd["tracks"][1]["id"] = json!("invalid");
            assert_eq!(valid_cmd(&mut cmd), None);
        }
        for n in [0, 1, 500, 501] {
            let mut cmd = json!({ "k": "edit", "revision": REVISION, "op": "append", "tracks": vec![track.clone(); n] });
            assert_eq!(valid_cmd(&mut cmd).is_some(), matches!(n, 1 | 500));
        }
    }

    #[test]
    fn collaboration_request_shapes() {
        assert_eq!(valid_cmd(&mut json!({ "k": "playing", "on": false })), Some("playing"));
        assert_eq!(valid_cmd(&mut json!({ "k": "playing", "on": 0 })), None);
        for op in ["shuffle", "clear"] {
            assert_eq!(valid_cmd(&mut json!({ "k": "edit", "revision": REVISION, "op": op })), Some("edit"));
        }
        let mut cmd = json!({ "k": "edit", "op": "move", "from": 0, "gap": 2 });
        assert_eq!(valid_cmd(&mut cmd), None);
        for revision in ["short", "zzbf7124-3641-4cca-8be4-b1e2c920d531", REVISION] {
            cmd["revision"] = json!(revision);
            assert_eq!(valid_cmd(&mut cmd).is_some(), revision == REVISION);
        }
        cmd["gap"] = json!(-1);
        assert_eq!(valid_cmd(&mut cmd), None);
        cmd["op"] = json!("unknown");
        assert_eq!(valid_cmd(&mut cmd), None);
        for n in [0, 1, 120, 121] {
            let mut cmd = json!({ "k": "edit", "revision": REVISION, "op": "remove", "rows": vec![0; n] });
            assert_eq!(valid_cmd(&mut cmd).is_some(), matches!(n, 1 | 120));
        }
        let mut cmd = json!({ "k": "edit", "revision": REVISION, "op": "remove", "rows": [0, 1.5] });
        assert_eq!(valid_cmd(&mut cmd), None);
    }

    fn empty() -> Live {
        Live { rooms: 0, listeners: 0, largest: Some(0) }
    }

    #[test]
    fn join_update_and_leave() {
        let mut l = empty();
        l.change(None, Some(1)); // create
        assert_eq!(l, Live { rooms: 1, listeners: 1, largest: Some(1) });
        l.change(Some(1), Some(2)); // join
        assert_eq!(l, Live { rooms: 1, listeners: 2, largest: Some(2) });
        l.change(Some(2), Some(2)); // beat, same count
        assert_eq!(l, Live { rooms: 1, listeners: 2, largest: Some(2) });
        l.change(Some(2), None); // 2 -> 0
        assert_eq!(l.rooms, 0);
        assert_eq!(l.listeners, 0);
        assert_eq!(l.largest, None);
    }

    #[test]
    fn report_for_unknown_room_with_zero_members_changes_nothing() {
        let mut l = Live { rooms: 2, listeners: 5, largest: Some(3) };
        l.change(None, None);
        assert_eq!(l, Live { rooms: 2, listeners: 5, largest: Some(3) });
    }

    #[test]
    fn largest_only_goes_dirty_when_the_biggest_shrinks() {
        let mut l = Live { rooms: 2, listeners: 7, largest: Some(4) };
        l.change(Some(3), Some(2)); // not the biggest
        assert_eq!(l.largest, Some(4));
        l.change(Some(3), Some(5)); // grows past it (the 3 was the other room's)
        assert_eq!(l.largest, Some(5));
        l.change(Some(5), Some(5));
        assert_eq!(l.largest, Some(5));
        l.change(Some(5), Some(4));
        assert_eq!(l.largest, None);
        l.change(Some(4), Some(9)); // unknown stays unknown
        assert_eq!(l.largest, None);
    }

    #[test]
    fn sweep_removes_exactly_the_stale_rows() {
        let mut l = Live { rooms: 3, listeners: 9, largest: Some(5) };
        l.swept(0, 0); // nothing stale: nothing changes, largest stays known
        assert_eq!(l, Live { rooms: 3, listeners: 9, largest: Some(5) });
        l.swept(2, 7);
        assert_eq!(l, Live { rooms: 1, listeners: 2, largest: None });
    }

    #[test]
    fn peaks_follow_the_running_totals() {
        let mut l = empty();
        let mut peak = (0, 0);
        for (prev, new) in [(None, Some(1)), (None, Some(2)), (Some(1), Some(3)), (Some(3), None), (Some(2), None)] {
            l.change(prev, new);
            peak = (peak.0.max(l.rooms), peak.1.max(l.listeners));
        }
        assert_eq!(peak, (2, 5));
        assert_eq!((l.rooms, l.listeners), (0, 0));
    }
}
