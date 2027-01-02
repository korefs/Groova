//! Browser visitors have no playback controls or desktop membership. Only
//! public search results and a limited projection of the room leave the host.
use super::{App, Duration, Entry, Instant, Session, Tick, Track, Cmd, cap_reached, host_request, upcoming};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::mpsc};

#[derive(Default)]
pub(super) struct Party {
    guests: HashMap<String, Guest>,
}

#[derive(Default)]
struct Guest {
    results: Vec<Track>,
    pending: Option<mpsc::Receiver<Option<Vec<Track>>>>,
    sent: Option<(u64, Tick, Instant)>,
}

pub(super) fn set_enabled(session: &mut Session, enabled: bool) {
    session.browsers = enabled.then(Party::default);
    if let Some(conn) = &session.conn { conn.party_enabled(enabled); }
}

fn track(t: &Track) -> Value {
    json!({"id":t.id, "title":t.title, "artist":t.artist_line(), "duration":t.duration.unwrap_or_default()})
}

fn error() -> Value {
    json!({"type":"error", "message":crate::tr!("jam-browser-error")})
}

fn owns(row: &Entry, from: &str, id: &str) -> bool {
    row.jam.as_ref().is_some_and(|j| j.owner == from && j.id == id)
}

pub(super) fn request(app: &mut App, from: String, name: String, op: &str, value: String) {
    if !app.jam.connected() || !app.jam.is_host() || !app.jam.queue || from.is_empty() { return; }
    let Some(party) = &mut app.jam.browsers else { return };
    if op == "hello" {
        party.guests.entry(from).or_default();
        return;
    }
    if op == "bye" {
        party.guests.remove(&from);
        return;
    }
    let Some(guest) = party.guests.get_mut(&from) else { return };
    match op {
        "search" if guest.pending.is_none() && !value.trim().is_empty() && value.chars().count() <= 200 && !value.contains(char::is_control) => {
            let (tx, rx) = mpsc::channel();
            guest.pending = Some(rx);
            guest.results.clear();
            let api = app.backend.api();
            app.backend.spawn(async move {
                let search = crate::ytm::search_songs(&api, value.trim(), false);
                let result = tokio::time::timeout(Duration::from_secs(12), search).await.ok().and_then(Result::ok);
                let _ = tx.send(result);
            });
            return;
        }
        "add" => {
            if let Some(track) = guest.results.iter().find(|t| t.id == value).cloned()
                && !(app.hide_explicit && track.explicit)
                && !upcoming(app).iter().any(|row| row.track.id == track.id)
                && cap_reached(upcoming(app), &from, app.jam.guest_waiting).is_none()
            {
                app.jam.feed.requester = Some(from.clone());
                host_request(app, from, name, Cmd::Add { track });
                app.jam.feed.requester = None;
                return;
            }
        }
        "remove" => {
            if let Some(offset) = upcoming(app).iter().position(|row| owns(row, &from, &value)) {
                let index = app.queue.index.map_or(0, |i| i + 1) + offset;
                if app.queue.remove(index).is_some() {
                    app.prefetch_next();
                    return;
                }
            }
        }
        _ => {}
    }
    if let Some(conn) = &app.jam.conn { conn.party_reply(&from, error()); }
}

pub(super) fn publish(app: &mut App, tick: &Tick, sig: u64) {
    let Some(mut party) = app.jam.browsers.take() else { return };
    if let Some(conn) = &app.jam.conn {
        for (id, guest) in &mut party.guests {
            if let Some(rx) = &guest.pending {
                match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => (),
                    result => {
                        guest.pending = None;
                        let data = if let Ok(Some(tracks)) = result {
                            guest.results = tracks.into_iter().filter(|t| crate::jam::is_video_id(&t.id) && !(app.hide_explicit && t.explicit)).take(15).collect();
                            json!({"type":"results", "tracks":guest.results.iter().map(track).collect::<Vec<_>>()})
                        } else { error() };
                        conn.party_reply(id, data);
                    }
                }
            }
            if let Some((last, sent, at)) = &guest.sent
                && *last == sig
                && (!tick.playing || at.elapsed() < super::TICK_EVERY)
                && sent.position_at(*at).abs_diff(Duration::from_millis(tick.pos)) <= super::MAX_DRIFT
            { continue; }
            let queue: Vec<_> = upcoming(app).iter().take(99).filter_map(|row| {
                let key = row.occurrence_id()?;
                let name = row.jam.as_ref().and_then(|j| j.by.as_deref()).unwrap_or_default();
                Some(json!({"track":track(&row.track), "id":key, "name":name, "mine":owns(row, id, key)}))
            }).collect();
            conn.party_reply(id, json!({"type":"state", "current":app.current().map(track), "position":tick.pos, "playing":tick.playing, "queue":queue}));
            guest.sent = Some((sig, tick.clone(), Instant::now()));
        }
    }
    app.jam.browsers = Some(party);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jam::QueueEntry;

    #[test]
    fn removal_needs_both_the_connection_and_the_occurrence() {
        let row = Entry::new(Track::default(), Some(QueueEntry::new("guest1".into(), Some("Sam".into()))));
        let key = row.occurrence_id().unwrap();
        assert!(owns(&row, "guest1", key));
        assert!(!owns(&row, "guest2", key));
        assert!(!owns(&row, "guest1", "another-copy"));
    }

    #[test]
    fn wire_track_excludes_private_fields() {
        assert_eq!(track(&Track::default()), json!({"id":"", "title":"", "artist":"", "duration":0}));
    }
}
