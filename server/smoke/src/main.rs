//! Smoke test for the Jam relay. Run `npx wrangler dev` in server/ first, then
//! `cargo run` here. Override the target with JAM_URL (default ws://127.0.0.1:8787).

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;
type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

fn base() -> String {
    std::env::var("JAM_URL").unwrap_or_else(|_| "ws://127.0.0.1:8787".into())
}

fn new_code() -> String {
    use std::hash::{BuildHasher, RandomState};
    let mut n = RandomState::new().hash_one(std::time::SystemTime::now());
    (0..6)
        .map(|_| {
            let c = ALPHABET[(n % ALPHABET.len() as u64) as usize] as char;
            n /= ALPHABET.len() as u64;
            c
        })
        .collect()
}

async fn connect(code: &str, create: bool, name: &str) -> R<Ws> {
    let url = format!("{}/jam/{code}?create={}&name={name}&v=1", base(), create as u8);
    Ok(connect_async(url).await?.0)
}

async fn reconnect(code: &str, token: Option<&str>) -> R<Ws> {
    use tungstenite::client::IntoClientRequest;
    let mut req = format!("{}/jam/{code}?create={}&resume=1&v=1", base(), token.is_none() as u8).into_client_request()?;
    if let Some(token) = token {
        req.headers_mut().insert("x-jam-resume", token.parse()?);
    }
    Ok(connect_async(req).await?.0)
}

async fn send(ws: &mut Ws, v: Value) -> R {
    ws.send(Message::text(v.to_string())).await?;
    Ok(())
}

/// Next frame, or None on timeout / close.
async fn next_frame(ws: &mut Ws, ms: u64) -> Option<Message> {
    match timeout(Duration::from_millis(ms), ws.next()).await {
        Ok(Some(Ok(m))) => Some(m),
        _ => None,
    }
}

/// Waits for the next JSON message of type `t`, skipping others.
async fn expect(ws: &mut Ws, t: &str) -> R<Value> {
    loop {
        match next_frame(ws, 3000).await {
            Some(Message::Text(s)) => {
                let v: Value = serde_json::from_str(&s)?;
                if v["t"] == t {
                    return Ok(v);
                }
            }
            Some(Message::Close(f)) => return Err(format!("closed ({f:?}) waiting for {t}").into()),
            Some(_) => {}
            None => return Err(format!("timed out waiting for {t}").into()),
        }
    }
}

/// Asserts no JSON message of type `t` arrives within a short window.
async fn expect_none(ws: &mut Ws, t: &str) -> R {
    while let Some(m) = next_frame(ws, 400).await {
        if let Message::Text(s) = m {
            let v: Value = serde_json::from_str(&s)?;
            if v["t"] == t {
                return Err(format!("unexpected {t}: {v}").into());
            }
        }
    }
    Ok(())
}

async fn expect_close(ws: &mut Ws, code: u16) -> R {
    loop {
        match next_frame(ws, 3000).await {
            Some(Message::Close(Some(f))) if u16::from(f.code) == code => return Ok(()),
            Some(Message::Close(f)) => return Err(format!("wrong close: {f:?}").into()),
            Some(_) => {}
            None => return Err(format!("no close {code}").into()),
        }
    }
}

async fn expect_error(ws: &mut Ws, code: &str) -> R {
    let e = expect(ws, "error").await?;
    check(e["code"] == code, &format!("error code {code}, got {e}"))
}

fn check(cond: bool, what: &str) -> R {
    if cond { Ok(()) } else { Err(format!("check failed: {what}").into()) }
}

async fn http_get(path: &str) -> R<String> {
    let host = base().trim_start_matches("ws://").to_string();
    let mut s = TcpStream::connect(&host).await?;
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
    let mut out = String::new();
    s.read_to_string(&mut out).await?;
    Ok(out)
}

async fn stats() -> R<Value> {
    // /stats reuses snapshots for 20 seconds, even across joins and leaves.
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64;
    for _ in 0..2 {
        let r = http_get("/stats").await?;
        check(r.starts_with("HTTP/1.1 200"), &r)?;
        let (start, end) = (r.find('{').ok_or("no json")?, r.rfind('}').ok_or("no json")?);
        let snapshot: Value = serde_json::from_str(&r[start..=end])?;
        let at = snapshot["now"].as_u64().ok_or("no stats timestamp")?;
        if at >= since {
            return Ok(snapshot);
        }
        tokio::time::sleep(Duration::from_millis(20_100u64.saturating_sub(since - at))).await;
    }
    Err("stale stats after cache expiry".into())
}

macro_rules! step {
    ($name:expr, $body:expr) => {{
        match $body {
            Ok(v) => { println!("ok   {}", $name); v }
            Err(e) => { println!("FAIL {}: {e}", $name); std::process::exit(1) }
        }
    }};
}

#[tokio::main]
async fn main() -> R {
    let code = new_code();
    println!("room {code} on {}", base());

    // The raw HTTP check speaks plain TCP: local `wrangler dev` only.
    if base().starts_with("ws://") {
        step!("GET / -> 200", async {
            let r = http_get("/").await?;
            check(r.starts_with("HTTP/1.1 200") && r.ends_with("Groova jam server"), &r)
        }.await);
        step!("GET /join -> Groova invite", async {
            let r = http_get("/join").await?;
            check(r.starts_with("HTTP/1.1 200") && r.contains("'groova://jam/' + code + server") && r.contains("/favicon.svg"), &r)
        }.await);
        step!("GET /favicon.svg -> Groova icon", async {
            let r = http_get("/favicon.svg").await?;
            check(r.starts_with("HTTP/1.1 200") && r.contains("<svg"), &r)
        }.await);
    } else {
        println!("skip GET / -> 200 (TLS)");
    }

    step!("invalid code -> 400", async {
        match connect_async(format!("{}/jam/ABC0OI?create=0&v=1", base())).await {
            Err(tungstenite::Error::Http(resp)) if resp.status() == 400 => R::Ok(()),
            Err(e) => Err(format!("{e}").into()),
            Ok(_) => Err("upgrade succeeded".into()),
        }
    }.await);

    step!("join unknown room -> not_found", async {
        let mut ws = connect(&new_code(), false, "x").await?;
        expect_error(&mut ws, "not_found").await?;
        expect_close(&mut ws, 4004).await
    }.await);

    let mut a = step!("create", connect(&code, true, "%20%20Al%07ice%20%20").await);
    let wa = step!("welcome contents", async {
        let w = expect(&mut a, "welcome").await?;
        check(w["you"].is_string() && w["you"] == w["host"], "creator is host")?;
        check(w["control"] == false, "control starts off")?;
        check(w["party"] == true && w["edit"] == false, "collaboration supported but off")?;
        check(w["queue"] == true, "guests may add songs by default")?;
        check(w["members"] == json!([{ "id": w["you"], "name": "Alice" }]), &format!("members/name cleaned: {w}"))?;
        check(w["state"].is_null() && w["tick"].is_null(), "no state yet")?;
        check(w["now"].is_number(), "now")?;
        Ok::<_, Box<dyn std::error::Error>>(w)
    }.await);
    let a_id = wa["you"].clone();

    step!("create on existing room -> taken", async {
        let mut ws = connect(&code, true, "Mallory").await?;
        expect_error(&mut ws, "taken").await?;
        expect_close(&mut ws, 4009).await
    }.await);

    let revision = "99bf7124-3641-4cca-8be4-b1e2c920d531";
    let state = json!({
        "t": "state", "revision": revision, "queue": [{ "id": "aaaaaaaaaaa" }, { "id": "bbbbbbbbbbb" }], "index": 0,
        "by": { "aaaaaaaaaaa": "Alice" }, "vid": "aaaaaaaaaaa", "pos": 1000, "playing": true
    });
    step!("host sends state alone", async {
        send(&mut a, state.clone()).await?;
        // A new connection can reach the room before the previous socket's
        // write. Wait for the worker (not the runtime's literal ping handler).
        send(&mut a, json!({"t":"ping", "c":1})).await?;
        expect(&mut a, "pong").await.map(|_| ())
    }.await);

    // Lowercase code also tests case-insensitivity; empty name -> Guest.
    let mut b = step!("guest joins", connect(&code.to_lowercase(), false, "").await);
    let b_id = step!("late joiner gets stored state", async {
        let w = expect(&mut b, "welcome").await?;
        check(w["host"] == a_id, "host is A")?;
        check(w["state"]["revision"] == revision, "stored revision")?;
        check(w["members"].as_array().map(Vec::len) == Some(2), "2 members")?;
        check(w["members"][1]["name"] == "Guest", "empty name -> Guest")?;
        check(w["state"]["queue"] == state["queue"] && w["state"]["ts"].is_number(), &format!("state: {}", w["state"]))?;
        check(w["tick"]["vid"] == "aaaaaaaaaaa" && w["tick"]["pos"] == 1000 && w["tick"]["ts"].is_number(), &format!("tick: {}", w["tick"]))?;
        let m = expect(&mut a, "members").await?;
        check(m["members"].as_array().map(Vec::len) == Some(2), "host told about join")?;
        Ok::<_, Box<dyn std::error::Error>>(w["you"].clone())
    }.await);

    if wa["profiles"] == true {
        step!("only edit your own profile and react as yourself", async {
            send(&mut b, json!({"t":"profile", "id":a_id, "name":" Guest ", "cat":2, "color":6, "status":"hey"})).await?;
            for ws in [&mut a, &mut b] {
                let m = expect(ws, "members").await?;
                check(m["members"][0]["name"] == "Alice" && m["members"][1]["id"] == b_id, "member identities")?;
                check(m["members"][1]["profile"] == json!({"cat":2,"color":6,"status":"hey"}), "guest profile")?;
            }
            send(&mut b, json!({"t":"reaction", "from":a_id, "mood":"happy"})).await?;
            let expected = json!({"t":"reaction", "from":b_id, "mood":"happy"});
            check(expect(&mut a, "reaction").await? == expected && expect(&mut b, "reaction").await? == expected, "reaction attribution")
        }.await);
    }

    step!("state broadcast to others with ts", async {
        let mut s2 = state.clone();
        s2["index"] = json!(1);
        s2["vid"] = json!("bbbbbbbbbbb");
        send(&mut a, s2).await?;
        let s = expect(&mut b, "state").await?;
        check(s["index"] == 1 && s["vid"] == "bbbbbbbbbbb" && s["ts"].is_number(), &s.to_string())?;
        expect_none(&mut a, "state").await
    }.await);

    let mut c = step!("third member joins", connect(&code, false, "Carol").await);
    step!("late joiner sees latest state", async {
        let w = expect(&mut c, "welcome").await?;
        check(w["state"]["index"] == 1 && w["tick"]["vid"] == "bbbbbbbbbbb", &w.to_string())?;
        expect(&mut a, "members").await?;
        expect(&mut b, "members").await.map(|_| ())
    }.await);

    step!("tick relayed with ts", async {
        send(&mut a, json!({ "t": "tick", "vid": "bbbbbbbbbbb", "pos": 4200, "playing": false })).await?;
        for ws in [&mut b, &mut c] {
            let t = expect(ws, "tick").await?;
            check(t["pos"] == 4200 && t["playing"] == false && t["ts"].is_number(), &t.to_string())?;
        }
        expect_none(&mut a, "tick").await
    }.await);

    step!("guest tick -> denied", async {
        send(&mut b, json!({ "t": "tick", "vid": "x", "pos": 0, "playing": true })).await?;
        expect_error(&mut b, "denied").await?;
        expect_none(&mut c, "tick").await
    }.await);

    step!("req add forwarded to host", async {
        send(&mut b, json!({ "t": "req", "cmd": { "k": "add", "track": { "id": "ccccccccccc" } } })).await?;
        let r = expect(&mut a, "req").await?;
        check(r["from"] == b_id && r["name"] == "Guest" && r["cmd"]["track"]["id"] == "ccccccccccc", &r.to_string())
    }.await);

    step!("songs that aren't YouTube videos -> bad, not passed on", async {
        let mut bad = state.clone();
        bad["queue"] = json!([{ "id": "../../../x" }]);
        send(&mut a, bad).await?;
        expect_error(&mut a, "bad").await?;
        send(&mut a, json!({ "t": "tick", "vid": r"C:\Windows\x", "pos": 0, "playing": true })).await?;
        expect_error(&mut a, "bad").await?;
        send(&mut b, json!({ "t": "req", "cmd": { "k": "add", "track": { "id": r"\\host\share\x" } } })).await?;
        expect_error(&mut b, "bad").await?;
        expect_none(&mut b, "state").await?;
        expect_none(&mut a, "req").await
    }.await);

    step!("pictures from elsewhere are taken out, the song stays", async {
        let thumbs = json!([{ "url": "https://evil.example/a.jpg" }, { "url": r"file://\\host\share\a.jpg" }, { "url": "https://i.ytimg.com/vi/x/a.jpg" }]);
        send(&mut b, json!({ "t": "req", "cmd": { "k": "add", "track": { "id": "eeeeeeeeeee", "thumbs": thumbs } } })).await?;
        let r = expect(&mut a, "req").await?;
        check(r["cmd"]["track"]["thumbs"] == json!([{ "url": "https://i.ytimg.com/vi/x/a.jpg" }]), &r.to_string())
    }.await);

    let playnow = json!({ "k": "playnow", "track": { "id": "ccccccccccc" } });
    let playing = json!({ "k": "playing", "on": false });
    let move_row = json!({ "k": "edit", "revision": revision, "op": "move", "from": 0, "gap": 2 });
    step!("gated req denied while control off", async {
        for cmd in [json!({ "k": "skip" }), playing.clone(), playnow.clone()] {
            send(&mut b, json!({ "t": "req", "cmd": cmd })).await?;
            expect_error(&mut b, "denied").await?;
        }
        expect_none(&mut a, "req").await
    }.await);

    step!("control on broadcast, gated req then allowed", async {
        send(&mut a, json!({ "t": "control", "on": true })).await?;
        for ws in [&mut a, &mut b, &mut c] {
            let m = expect(ws, "control").await?;
            check(m["on"] == true, &m.to_string())?;
        }
        send(&mut c, json!({ "t": "req", "cmd": { "k": "seek", "pos": 9000 } })).await?;
        let r = expect(&mut a, "req").await?;
        check(r["name"] == "Carol" && r["cmd"]["pos"] == 9000, &r.to_string())
    }.await);

    step!("queue off: guest add denied, control still on", async {
        send(&mut a, json!({ "t": "control", "on": true, "queue": false, "edit": true })).await?;
        for ws in [&mut a, &mut b, &mut c] {
            let m = expect(ws, "control").await?;
            check(m["on"] == true && m["queue"] == false && m["edit"] == false, &m.to_string())?;
        }
        send(&mut c, json!({ "t": "req", "cmd": playing })).await?;
        check(expect(&mut a, "req").await?["cmd"] == playing, "playing only needs control")?;
        send(&mut c, json!({ "t": "req", "cmd": playnow })).await?;
        expect_error(&mut c, "denied").await?;
        send(&mut b, json!({ "t": "req", "cmd": { "k": "add", "track": { "id": "ddddddddddd" } } })).await?;
        expect_error(&mut b, "denied").await?;
        expect_none(&mut a, "req").await?;
        send(&mut b, json!({ "t": "req", "cmd": { "k": "skip" } })).await?;
        expect(&mut a, "req").await?;
        send(&mut a, json!({ "t": "control", "on": true, "queue": true })).await?;
        for ws in [&mut a, &mut b, &mut c] {
            let m = expect(ws, "control").await?;
            check(m["queue"] == true, &m.to_string())?;
        }
        R::Ok(())
    }.await);

    step!("JSON ping -> pong", async {
        send(&mut b, json!({ "t": "ping", "c": 7 })).await?;
        let p = expect(&mut b, "pong").await?;
        check(p["c"] == 7 && p["s"].is_number(), &p.to_string())
    }.await);

    step!("literal ping -> pong", async {
        b.send(Message::text("ping")).await?;
        match next_frame(&mut b, 3000).await {
            Some(Message::Text(t)) if t.as_str() == "pong" => R::Ok(()),
            other => Err(format!("got {other:?}").into()),
        }
    }.await);

    step!("oversized frame -> bad, socket stays open", async {
        let big = json!({ "t": "ping", "pad": "x".repeat(300 * 1024) });
        send(&mut b, big).await?;
        expect_error(&mut b, "bad").await?;
        send(&mut b, json!({ "t": "ping", "c": 8 })).await?;
        expect(&mut b, "pong").await.map(|_| ())
    }.await);

    let collaborate = json!({ "t": "control", "on": true, "queue": true, "edit": true });
    step!("playnow allowed, editing requires separate opt-in", async {
        send(&mut c, json!({ "t": "req", "cmd": playnow })).await?;
        check(expect(&mut a, "req").await?["cmd"] == playnow, "playnow forwarded")?;
        send(&mut c, json!({ "t": "req", "cmd": move_row })).await?;
        expect_error(&mut c, "denied").await?;
        send(&mut a, collaborate.clone()).await?;
        for ws in [&mut a, &mut b, &mut c] {
            check(expect(ws, "control").await? == collaborate, "editing enabled")?;
        }
        for cmd in [
            move_row.clone(),
            json!({ "k": "edit", "revision": revision, "op": "remove", "rows": [1] }),
            json!({ "k": "edit", "revision": revision, "op": "append", "tracks": state["queue"] }),
            json!({ "k": "edit", "revision": revision, "op": "shuffle" }),
            json!({ "k": "edit", "revision": revision, "op": "clear" }),
        ] {
            send(&mut b, json!({ "t": "req", "cmd": cmd })).await?;
            let r = expect(&mut a, "req").await?;
            check(r["from"] == b_id && r["cmd"] == cmd, &r.to_string())?;
        }
        R::Ok(())
    }.await);

    step!("only host can reject, only requester sees the error", async {
        send(&mut c, json!({ "t": "reject", "to": b_id, "reason": "stale" })).await?;
        expect_error(&mut c, "denied").await?;
        send(&mut a, json!({ "t": "reject", "to": b_id, "reason": "other" })).await?;
        expect_error(&mut a, "bad").await?;
        for reason in ["stale", "unavailable"] {
            send(&mut a, json!({ "t": "reject", "to": b_id, "reason": reason })).await?;
            let e = expect(&mut b, "error").await?;
            check(e == json!({ "t": "error", "code": reason }), &e.to_string())?;
        }
        expect_none(&mut c, "error").await?;
        expect_none(&mut a, "error").await
    }.await);

    step!("legacy control clears editing; new guests see the current setting", async {
        send(&mut a, json!({ "t": "control", "on": true })).await?;
        for ws in [&mut a, &mut b, &mut c] {
            check(expect(ws, "control").await?["edit"] == false, "legacy control clears edit")?;
        }
        send(&mut a, collaborate.clone()).await?;
        expect(&mut a, "control").await?;
        let mut d = connect(&code, false, "Dee").await?;
        check(expect(&mut d, "welcome").await?["edit"] == true, "welcome includes edit")?;
        send(&mut d, json!({ "t": "bye" })).await?;
        expect_close(&mut d, 1000).await?;
        for ws in [&mut a, &mut b, &mut c] {
            check(expect(ws, "members").await?["edit"] == true, "join keeps edit")?;
            check(expect(ws, "members").await?["edit"] == true, "guest departure keeps edit")?;
        }
        R::Ok(())
    }.await);

    step!("host leaves -> earliest member promoted, editing off", async {
        a.close(None).await?;
        for ws in [&mut b, &mut c] {
            let m = expect(ws, "members").await?;
            check(m["host"] == b_id && m["members"].as_array().map(Vec::len) == Some(2), &m.to_string())?;
            check(m["edit"] == false, "promotion clears edit")?;
        }
        send(&mut c, json!({ "t": "req", "cmd": move_row })).await?;
        expect_error(&mut c, "denied").await
    }.await);

    step!("end -> ended for everyone, room gone", async {
        send(&mut c, json!({ "t": "end" })).await?;
        expect_error(&mut c, "denied").await?;
        send(&mut b, json!({ "t": "end" })).await?;
        for ws in [&mut b, &mut c] {
            expect(ws, "ended").await?;
            expect_close(ws, 1000).await?;
        }
        let mut late = connect(&code, false, "Late").await?;
        expect_error(&mut late, "not_found").await
    }.await);

    step!("rejoin emptied room within grace -> becomes host", async {
        let code = new_code();
        let mut ws = connect(&code, true, "Dee").await?;
        expect(&mut ws, "welcome").await?;
        send(&mut ws, collaborate).await?;
        check(expect(&mut ws, "control").await?["edit"] == true, "editing enabled")?;
        send(&mut ws, state.clone()).await?;
        send(&mut ws, json!({"t":"tick", "vid":"aaaaaaaaaaa", "pos":2300, "playing":false})).await?;
        send(&mut ws, json!({ "t": "bye" })).await?;
        expect_close(&mut ws, 1000).await?;
        let mut again = connect(&code, false, "Eve").await?;
        let w = expect(&mut again, "welcome").await?;
        check(w["you"] == w["host"] && w["members"].as_array().map(Vec::len) == Some(1), &w.to_string())?;
        check(w["edit"] == false, "returning host must opt in again")?;
        check(w["state"]["queue"] == state["queue"] && w["tick"]["pos"] == 2300, "saved queue and last playhead")?;
        send(&mut again, json!({ "t": "end" })).await
    }.await);

    step!("P2P-first routing preserves relay guests and durable checkpoints", async {
        let room = new_code();
        let direct = |create| connect_async(format!("{}/jam/{room}?create={create}&p2p=1&first=1&v=1", base()));
        let mut h = direct(1).await?.0;
        check(expect(&mut h, "welcome").await?["p2pFirst"] == true, "relay capability")?;
        let mut g = direct(0).await?.0;
        let w = expect(&mut g, "welcome").await?;
        let peer = &w["members"][1];
        check(peer["p2pFirst"] == true, "playback ACK capability")?;
        let mut legacy = connect(&room, false, "Legacy").await?;
        expect(&mut legacy, "welcome").await?;
        let skip = json!([peer["connection"]]);
        send(&mut h, json!({"t":"state","direct":skip,"queue":[],"index":0,"vid":"","pos":10,"playing":false,"by":{}})).await?;
        check(expect(&mut legacy, "state").await?.get("direct").is_none(), "routing hints stripped")?;
        expect_none(&mut g, "state").await?;
        send(&mut h, json!({"t":"tick","direct":skip,"vid":"","pos":20,"playing":false})).await?;
        check(expect(&mut legacy, "tick").await?["pos"] == 20, "mixed relay")?;
        expect_none(&mut g, "tick").await?;
        send(&mut legacy, json!({"t":"bye"})).await?;
        expect_close(&mut legacy, 1000).await?;
        send(&mut h, json!({"t":"tick","checkpoint":true,"vid":"","pos":30,"playing":false})).await?;
        expect_none(&mut g, "tick").await?;
        let mut late = connect(&room, false, "Late").await?;
        let w = expect(&mut late, "welcome").await?;
        check(w["tick"]["pos"] == 30 && w["state"].get("direct").is_none(), "clean snapshot with latest position")?;
        send(&mut h, json!({"t":"tick","vid":"","pos":40,"playing":false})).await?;
        check(expect(&mut g, "tick").await?["pos"] == 40, "fallback delivery")?;
        send(&mut h, json!({"t":"end"})).await?;
        expect(&mut g, "ended").await?;
        R::Ok(())
    }.await);

    step!("direct links require opt-in and only connect guests to their host", async {
        let room = new_code();
        let direct = |create| connect_async(format!("{}/jam/{room}?create={create}&p2p=1&v=1", base()));
        let mut h = direct(1).await?.0;
        let host = expect(&mut h, "welcome").await?["you"].clone();
        let mut g = direct(0).await?.0;
        let w = expect(&mut g, "welcome").await?;
        check(w["members"][0]["p2p"] == true, "direct host advertised")?;
        let guest = &w["you"];
        let mut other = direct(0).await?.0;
        let other_id = expect(&mut other, "welcome").await?["you"].clone();
        let mut legacy = connect(&room, false, "Legacy").await?;
        let legacy_id = expect(&mut legacy, "welcome").await?["you"].clone();
        let signal = |to: &Value, kind: &str| {
            let connection = &w["members"][usize::from(to == guest)]["connection"];
            json!({"t":"signal", "kind":kind, "to":to, "connection":connection, "generation":w["generation"], "sdp":"test", "from":"fake"})
        };
        let mut stale = signal(guest, "offer");
        stale["connection"] = 0.into();
        send(&mut h, stale).await?;
        expect_none(&mut g, "signal").await?;
        send(&mut h, signal(guest, "offer")).await?;
        let offer = expect(&mut g, "signal").await?;
        check(offer["from"] == host && offer["connection"] == w["members"][0]["connection"], "sender set by relay")?;
        send(&mut g, signal(&host, "answer")).await?;
        check(expect(&mut h, "signal").await?["from"] == *guest, "answer delivered")?;
        send(&mut g, signal(&other_id, "answer")).await?;
        expect_error(&mut g, "denied").await?;
        send(&mut h, signal(&legacy_id, "offer")).await?;
        expect_error(&mut h, "denied").await?;
        send(&mut g, signal(&host, "offer")).await?;
        expect_error(&mut g, "bad").await?;
        expect_none(&mut other, "signal").await?;
        let mut retry = json!({"t":"req", "host":host, "requestId":1, "cmd":{"k":"add", "track":{"id":"aaaaaaaaaaa"}}});
        send(&mut g, retry.clone()).await?;
        check(expect(&mut h, "req").await?["requestId"] == 1, "request ID preserved")?;
        retry["host"] = other_id;
        send(&mut g, retry).await?;
        expect_error(&mut g, "stale").await?;
        send(&mut g, json!({"t":"transfer", "to":guest})).await?;
        expect_error(&mut g, "denied").await?;
        send(&mut h, json!({"t":"transfer", "to":"gone"})).await?;
        expect_error(&mut h, "unavailable").await?;
        send(&mut h, json!({"t":"control", "on":true, "edit":true})).await?;
        expect(&mut h, "control").await?;
        expect(&mut g, "control").await?;
        send(&mut h, json!({"t":"transfer", "to":guest})).await?;
        for ws in [&mut h, &mut g] {
            let m = expect(ws, "members").await?;
            check(m["host"] == *guest && m["edit"] == false && m["generation"] != w["generation"], "new host and generation")?;
        }
        send(&mut h, json!({"t":"end"})).await?;
        expect_error(&mut h, "denied").await?;
        send(&mut g, json!({"t":"signal", "generation":w["generation"], "to":host, "kind":"offer", "sdp":"old"})).await?;
        expect_error(&mut g, "stale").await?;
        send(&mut g, json!({"t":"end"})).await
    }.await);

    step!("guest resume replaces the old socket and bye invalidates the token", async {
        let room = new_code();
        let mut h = connect(&room, true, "Host").await?;
        let host = expect(&mut h, "welcome").await?;
        let mut g = connect_async(format!("{}/jam/{room}?create=0&v=1&resume=1", base())).await?.0;
        let w = expect(&mut g, "welcome").await?;
        let token = w["resumeToken"].as_str().ok_or("missing guest token")?;
        check(!expect(&mut h, "members").await?.to_string().contains(token), "guest token is private")?;
        let mut back = reconnect(&room, Some(token)).await?;
        let resumed = expect(&mut back, "welcome").await?;
        check(resumed["you"] == w["you"] && resumed["generation"] == host["generation"], "same guest, same host")?;
        let rotated = resumed["resumeToken"].as_str().ok_or("missing rotated token")?;
        check(rotated != token, "rotated guest token")?;
        expect_close(&mut g, 4000).await?;
        check(expect(&mut h, "members").await?["members"].as_array().unwrap().len() == 2, "no duplicate guest")?;
        send(&mut back, json!({"t":"bye"})).await?;
        expect_close(&mut back, 1000).await?;
        expect(&mut h, "members").await?;
        let mut replay = reconnect(&room, Some(rotated)).await?;
        expect_error(&mut replay, "expired").await?;
        send(&mut h, json!({"t":"end"})).await?;
        expect(&mut h, "ended").await?;
        R::Ok(())
    }.await);

    step!("private single-use credentials, host grace and promotion", async {
        let room = new_code();
        let mut h = reconnect(&room, None).await?;
        let w = expect(&mut h, "welcome").await?;
        let token = w["resumeToken"].as_str().ok_or("missing token")?;
        let mut g = connect(&room, false, "Guest").await?;
        let welcome = expect(&mut g, "welcome").await?;
        check(!welcome.to_string().contains(token), "token in public welcome")?;
        send(&mut h, json!({"t":"control","on":true,"edit":true})).await?;
        expect(&mut g, "control").await?;
        h.close(None).await?;
        let waiting = expect(&mut g, "members").await?;
        check(waiting["host"] == w["you"] && !waiting.to_string().contains(token), "host reserved")?;
        send(&mut g, json!({"t":"req", "cmd":{"k":"skip"}})).await?;
        expect_error(&mut g, "unavailable").await?;
        let mut invalid = reconnect(&room, Some("wrong")).await?;
        expect_error(&mut invalid, "expired").await?;
        let mut back = reconnect(&room, Some(token)).await?;
        let resumed = expect(&mut back, "welcome").await?;
        check(resumed["you"] == w["you"] && resumed["edit"] == true && resumed["generation"] != w["generation"], "resumed as host")?;
        check(resumed["resumeToken"] != token, "rotated")?;
        check(resumed["members"][0]["id"] == w["you"], "original join order restored")?;
        expect(&mut g, "members").await?;
        let mut replay = reconnect(&room, Some(token)).await?;
        expect_error(&mut replay, "expired").await?;
        back.close(None).await?;
        expect(&mut g, "members").await?;
        let Some(Message::Text(text)) = next_frame(&mut g, 25_000).await else { return Err("no promotion".into()) };
        let m: Value = serde_json::from_str(&text)?;
        check(m["t"] == "members" && m["host"] == welcome["you"] && m["edit"] == false, "promotion after grace")?;
        send(&mut g, json!({"t":"end"})).await?;
        expect(&mut g, "ended").await?;
        R::Ok(())
    }.await);

    step!("rate limit", async {
        let mut ws = connect(&new_code(), true, "Spammer").await?;
        expect(&mut ws, "welcome").await?;
        for i in 0..40 {
            send(&mut ws, json!({ "t": "ping", "c": i })).await?;
        }
        expect_error(&mut ws, "rate").await?;
        // Wait for a token and a confirmed close before taking the stats baseline.
        tokio::time::sleep(Duration::from_millis(500)).await;
        send(&mut ws, json!({ "t": "end" })).await?;
        expect(&mut ws, "ended").await?;
        expect_close(&mut ws, 1000).await
    }.await);

    if base().starts_with("ws://") {
        step!("stats count rooms, joins and live listeners", async {
            let before = stats().await?;
            let code = new_code();
            let mut h = connect(&code, true, "Host").await?;
            expect(&mut h, "welcome").await?;
            let mut g = connect(&code, false, "Guest").await?;
            expect(&mut g, "welcome").await?;
            let mid = stats().await?;
            check(!mid.to_string().contains(&code), "stats must not leak room codes")?;
            let d = |s: &Value, k: &str| s["totals"][k].as_i64().unwrap_or(0);
            check(d(&mid, "rooms_created") == d(&before, "rooms_created") + 1, &mid.to_string())?;
            check(d(&mid, "guest_joins") == d(&before, "guest_joins") + 1, &mid.to_string())?;
            check(mid["live"]["rooms"].as_i64() >= Some(1) && mid["live"]["listeners"].as_i64() >= Some(2), &mid.to_string())?;
            check(mid["peaks"]["listeners"].as_i64() >= Some(2), "peak listeners")?;
            check(mid["daily"][0]["rooms"].as_i64() >= Some(1), "daily rooms")?;
            send(&mut h, json!({ "t": "end" })).await?;
            expect(&mut g, "ended").await?;
            tokio::time::sleep(Duration::from_millis(300)).await;
            let after = stats().await?;
            check(d(&after, "rooms_ended") == d(&before, "rooms_ended") + 1, &after.to_string())?;
            check(d(&after, "sessions") == d(&before, "sessions") + 1, &after.to_string())?;
            check(after["live"]["listeners"].as_i64() <= Some(mid["live"]["listeners"].as_i64().unwrap_or(0) - 2), &after.to_string())
        }.await);
    } else {
        println!("skip stats (TLS)");
    }

    println!("all checks passed");
    Ok(())
}
