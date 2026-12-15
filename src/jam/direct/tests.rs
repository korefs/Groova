use super::*;

fn linked(you: &str, other: &str) -> (Links, mpsc::Receiver<String>) {
    let mut links = Links::new(true);
    links.you = you.into();
    links.members("host", &[], Some(1));
    let (send, messages) = mpsc::channel(16);
    let (description, _) = mpsc::channel(1);
    links.peers.insert(other.into(), Peer { connection: 1, name: other.into(), open: true, send, description, last_request: 0, first: false, awaiting: None });
    (links, messages)
}

fn first_link(you: &str, other: &str) -> (Links, mpsc::Receiver<String>) {
    let (mut links, rx) = linked(you, other);
    links.first = true;
    links.listeners = 1;
    links.peers.get_mut(other).unwrap().first = true;
    (links, rx)
}

#[tokio::test]
async fn direct_delivery_is_acknowledged_and_only_checkpoints_reach_the_relay() {
    let (mut host, mut to_guest) = first_link("host", "guest");
    let (mut guest, mut to_host) = first_link("guest", "host");
    let state = host.outgoing(r#"{"t":"state"}"#.into(), 0).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&state).unwrap()["direct"], json!([1]));
    let tick = r#"{"t":"tick"}"#;
    assert!(host.outgoing(tick.into(), 0).is_none());
    for _ in 0..2 {
        let msg = to_guest.try_recv().unwrap();
        assert!(!msg.contains("direct"));
        assert!(guest.accept_playback(&msg, true));
        host.updates.try_send(("guest".into(), 1, Update::Message(to_host.try_recv().unwrap()))).unwrap();
    }
    host.updates.try_send(("guest".into(), 1, Update::Signal("test".into()))).unwrap();
    assert!(matches!(host.next().await, Action::Relay(_)));
    assert!(host.peers["guest"].awaiting.is_none());
    host.checkpoint -= CHECKPOINT;
    for msg in [tick, r#"{"t":"tick","jumped":true}"#] {
        let saved = host.outgoing(msg.into(), 0).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&saved).unwrap()["checkpoint"], true);
        assert!(!to_guest.try_recv().unwrap().contains("checkpoint"));
    }
}

#[tokio::test]
async fn mixed_delivery_falls_back_on_missing_ack_or_full_channel() {
    let (mut host, mut rx) = first_link("host", "guest");
    host.listeners = 2;
    let tick = r#"{"t":"tick"}"#;
    let relayed = host.outgoing(tick.into(), 0).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&relayed).unwrap()["direct"], json!([1]));
    host.peers.get_mut("guest").unwrap().awaiting.as_mut().unwrap().1 -= RETRY;
    let Action::Event(e) = host.next().await else { panic!() };
    assert!(matches!(*e, Event::Resync));
    assert!(!host.outgoing(tick.into(), 0).unwrap().contains("direct"));
    host.listeners = 1;
    host.peers.get_mut("guest").unwrap().first = true;
    rx.close();
    assert!(!host.outgoing(tick.into(), 0).unwrap().contains("direct"));
}

#[test]
fn solo_suppresses_routine_ticks_but_not_seeks_and_refreshes_on_join() {
    let mut host = Links::new(false);
    host.welcome("host", "host", &[], Some(1), true);
    let tick = r#"{"t":"tick"}"#;
    assert!(host.outgoing(tick.into(), 0).is_none());
    assert!(host.outgoing(r#"{"t":"tick","jumped":true}"#.into(), 0).is_some());
    let guest = serde_json::from_str(r#"{"id":"guest","name":"Guest"}"#).unwrap();
    assert!(host.members("host", &[guest], Some(1)));
    assert!(host.outgoing(tick.into(), 0).is_some());
    host.welcome("host", "host", &[], Some(1), false);
    assert!(host.outgoing(tick.into(), 0).is_some());
}

fn request() -> String {
    json!({"t":"req", "cmd":{"k":"skip"}}).to_string()
}

#[tokio::test]
async fn ack_cancels_retry_without_advancing_playback() {
    let (mut guest, mut to_host) = linked("guest", "host");
    let (mut host, mut to_guest) = linked("host", "guest");
    assert!(guest.outgoing(request(), 0).is_none());
    let req = to_host.try_recv().unwrap();
    host.updates.try_send(("guest".into(), 1, Update::Message(req))).unwrap();
    let Action::Event(e) = host.next().await else { panic!() };
    assert!(matches!(*e, Event::Req { cmd: Cmd::Skip, .. }));
    let ack = to_guest.try_recv().unwrap();
    guest.updates.try_send(("host".into(), 1, Update::Message(ack))).unwrap();
    guest.updates.try_send(("host".into(), 1, Update::Closed)).unwrap();
    assert!(matches!(guest.next().await, Action::Event(_)));
    assert!(guest.pending.is_empty());
    assert_eq!(guest.serial, 0);
    let state = host.outgoing(json!({"t":"state"}).to_string(), 0).unwrap();
    assert!(guest.accept_playback(&state, false));
    assert!(!guest.accept_playback(&state, true));
    assert!(guest.outgoing(request(), 0).is_some());
}

#[tokio::test]
async fn missing_ack_retries_once_and_both_paths_deduplicate() {
    let (mut guest, mut to_host) = linked("guest", "host");
    let (mut host, _) = linked("host", "guest");
    assert!(guest.outgoing(request(), 0).is_none());
    guest.pending.front_mut().unwrap().at -= RETRY;
    let Action::Relay(retry) = guest.next().await else { panic!() };
    assert_eq!(retry, to_host.try_recv().unwrap());
    assert!(guest.pending.is_empty());
    assert!(host.accept_request("guest", Some(1)));
    assert!(!host.accept_request("guest", Some(1)));
    assert!(host.accept_request("legacy", None));
    assert!(!host.accept_request("gone", Some(2)));
}

#[test]
fn late_join_follows_direct_ticks_only_for_the_cached_snapshot() {
    let (mut guest, _) = linked("guest", "host");
    let tick = json!({"t":"tick", "host":"host", "generation":1, "base":7, "serial":9}).to_string();
    guest.initial_state(Some(0), Some(7));
    assert!(!guest.accept_playback(&tick, true));
    guest.initial_state(Some(1), Some(7));
    assert!(guest.accept_playback(&tick, true));
    assert!(!guest.accept_playback(&tick, false));
}

#[test]
fn large_snapshot_precedes_direct_tick_and_new_host_retires_old_links() {
    let (mut guest, _to_host) = linked("guest", "host");
    let (mut host, mut to_guest) = linked("host", "guest");
    let snapshot = host.outgoing(json!({"t":"state", "padding":"a".repeat(MAX_DIRECT)}).to_string(), 0).unwrap();
    assert!(to_guest.try_recv().is_err());
    let tick = host.outgoing(json!({"t":"tick"}).to_string(), 0).unwrap();
    assert_eq!(tick, to_guest.try_recv().unwrap());
    assert!(!guest.accept_playback(&tick, true));
    assert!(guest.accept_playback(&snapshot, false));
    assert!(guest.accept_playback(&tick, true));
    assert!(!guest.accept_playback(&tick, false));
    assert!(guest.outgoing(request(), 0).is_none());
    guest.members("guest", &[], Some(2));
    assert_eq!(guest.count(), 0);
    assert!(guest.pending.is_empty());
    assert!(!guest.accept_playback(&snapshot, true));
    assert_eq!(guest.serial, 0);
    assert_eq!(guest.request_id, 0);
}

#[tokio::test]
async fn old_socket_cannot_negotiate_or_close_a_resumed_link() {
    let (mut host, _messages) = linked("host", "guest");
    let (tx, mut descriptions) = mpsc::channel(1);
    host.peers.get_mut("guest").unwrap().description = tx;
    host.signal("guest".into(), "answer".into(), "old".into(), Some(1), 0);
    host.signal("guest".into(), "answer".into(), "new".into(), Some(1), 1);
    assert_eq!(descriptions.try_recv().unwrap(), "new");
    host.updates.try_send(("guest".into(), 0, Update::Closed)).unwrap();
    host.updates.try_send(("guest".into(), 1, Update::Signal("offer".into()))).unwrap();
    let Action::Relay(signal) = host.next().await else { panic!() };
    assert_eq!(serde_json::from_str::<Value>(&signal).unwrap()["connection"], 1);
    assert_eq!(host.count(), 1);
}

#[test]
fn no_direct_negotiation_on_legacy_relays() {
    let mut guest = Links::new(true);
    guest.welcome("guest", "host", &[], None, false);
    assert!(!guest.enabled);
    assert_eq!(guest.outgoing(request(), 0), Some(request()));
    assert!(guest.accept_playback(r#"{"t":"state"}"#, false));
    assert!(!guest.accept_playback(r#"{"t":"state"}"#, true));
}
