//! Browser visitors have no playback controls or desktop membership. Only
//! public search results and a limited projection of the room leave the host.
use super::{App, Duration, Entry, Instant, Session, Tick, Track, Cmd, cap_reached, host_request, upcoming};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::mpsc};

#[derive(Default)]
pub(super) struct Party {
    guests: HashMap<String, Guest>,
    shared: Option<(u64, Tick, Instant)>,
    pending: Option<(u64, Instant)>,
}

impl Party {
    pub(super) fn schedule(&self, ctx: &egui::Context) {
        if let Some((_, deadline)) = self.pending {
            ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
        }
    }

    pub(super) fn ack(&mut self, seq: u64, ok: bool) {
        if self.pending.is_some_and(|(expected, _)| expected == seq) {
            if ok { self.pending = None; } else { self.shared = None; }
        }
    }

    fn ready(&mut self, now: Instant) -> bool {
        if let Some((_, deadline)) = self.pending {
            if now < deadline { return false; }
            self.shared = None;
            self.pending = None;
        }
        true
    }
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
    json!({"id":t.id, "title":t.title.chars().take(128).collect::<String>(), "artist":t.artist_line().chars().take(128).collect::<String>(), "duration":t.duration.unwrap_or_default()})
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
        party.shared = None;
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
            let backend = app.backend.clone();
            let api = backend.api();
            app.backend.spawn(async move {
                let search = crate::ytm::search_songs(&api, value.trim(), false);
                let result = tokio::time::timeout(Duration::from_secs(12), search).await.ok().and_then(Result::ok);
                let _ = tx.send(result);
                backend.wake();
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
                host_request(app, from.clone(), name, Cmd::Add { track });
                app.jam.feed.requester = None;
                if let Some(conn) = &app.jam.conn {
                    let position = upcoming(app).iter().position(|row| row.track.id == value && row.jam.as_ref().is_some_and(|j| j.owner == from)).map_or(0, |i| i + 1);
                    conn.party_reply(&from, json!({"type":"added", "position":position}));
                }
                return;
            }
        }
        "mine" if value.bytes().all(|c| c.is_ascii_digit()) => {
            if let Ok(page) = value.parse::<usize>() && let Some(conn) = &app.jam.conn {
                conn.party_reply(&from, mine(upcoming(app), &from, page));
                return;
            }
        }
        "remove" => {
            if let Some(offset) = upcoming(app).iter().position(|row| owns(row, &from, &value)) {
                let index = app.queue.index.map_or(0, |i| i + 1) + offset;
                if app.queue.remove(index).is_some() {
                    super::reorder(app);
                    app.prefetch_next();
                    return;
                }
            }
        }
        _ => {}
    }
    if let Some(conn) = &app.jam.conn { conn.party_reply(&from, error()); }
}

fn mine(rows: &[Entry], from: &str, page: usize) -> Value {
    const SIZE: usize = 20;
    let total = super::owned_count(rows, from);
    let pages = total.div_ceil(SIZE).max(1);
    let page = page.min(pages - 1);
    let items: Vec<_> = rows.iter().enumerate().filter_map(|(i, row)| {
        let entry = row.jam.as_ref().filter(|j| j.owner == from)?;
        Some((i, row, &entry.id))
    }).skip(page * SIZE).take(SIZE).map(|(i, row, id)| {
        json!({"track":track(&row.track), "id":id, "position":i + 1})
    }).collect();
    json!({"type":"mine", "page":page, "total":total, "pages":pages, "items":items})
}

fn state(rows: &[Entry], current: Option<&Track>, tick: &Tick, guest: Option<&str>) -> Value {
    let queue: Vec<_> = rows.iter().take(99).filter_map(|row| {
        let key = row.occurrence_id()?;
        let entry = row.jam.as_ref();
        let name = entry.and_then(|j| j.by.as_deref()).unwrap_or_default().chars().take(64).collect::<String>();
        let mut item = json!({"track":track(&row.track), "id":key, "name":name});
        if let Some(id) = guest {
            item["mine"] = json!(owns(row, id, key));
        } else {
            item["owner"] = json!(entry.map_or("", |j| j.owner.as_str()));
        }
        Some(item)
    }).collect();
    json!({"type":"state", "current":current.map(track), "position":tick.pos, "playing":tick.playing, "queue":queue})
}

fn due(sent: &Option<(u64, Tick, Instant)>, sig: u64, tick: &Tick) -> bool {
    sent.as_ref().is_none_or(|(last, previous, at)| {
        *last != sig || previous.playing != tick.playing || (tick.playing && at.elapsed() >= super::TICK_EVERY)
            || previous.position_at(*at).abs_diff(Duration::from_millis(tick.pos)) > super::MAX_DRIFT
    })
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
            if !app.jam.party_v2 && due(&guest.sent, sig, tick) {
                conn.party_reply(id, state(upcoming(app), app.current(), tick, Some(id)));
                guest.sent = Some((sig, tick.clone(), Instant::now()));
            }
        }
        let now = Instant::now();
        if app.jam.party_v2 && party.ready(now) && !party.guests.is_empty() && due(&party.shared, sig, tick) {
            let data = if party.shared.as_ref().is_some_and(|(last, _, _)| *last == sig) {
                json!({"type":"tick", "position":tick.pos, "playing":tick.playing})
            } else {
                state(upcoming(app), app.current(), tick, None)
            };
            app.jam.party_seq = app.jam.party_seq.wrapping_add(1);
            conn.party_state(app.jam.party_seq, data);
            party.pending = Some((app.jam.party_seq, now + Duration::from_secs(2)));
            party.shared = Some((sig, tick.clone(), now));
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
    fn mine_pages_include_distant_requests_without_disclosing_other_listeners() {
        let mut rows: Vec<_> = (0..100).map(|_| Entry::new(Track::default(), Some(QueueEntry::new("twitch:sam".into(), None)))).collect();
        rows.extend((0..21).map(|_| Entry::new(Track::default(), Some(QueueEntry::new("browser".into(), None)))));
        let page = mine(&rows, "browser", usize::MAX);
        assert_eq!(page["page"], 1);
        assert_eq!(page["total"], 21);
        assert_eq!(page["items"][0]["position"], 121);
        assert_eq!(page["items"][0]["id"], rows[120].jam_id().unwrap());
        assert!(!page.to_string().contains("twitch"));
    }

    #[test]
    fn paused_state_retries_only_after_timeout_or_negative_ack_and_stops_on_success() {
        let now = Instant::now();
        let tick = Tick { vid: String::new(), playing: false, pos: 700 };
        for ack in [None, Some(false), Some(true)] {
            let mut party = Party { shared: Some((1, tick.clone(), now)), pending: Some((7, now + Duration::from_secs(2))), ..Default::default() };
            party.ack(6, true);
            assert!(!party.ready(now));
            if let Some(ok) = ack { party.ack(7, ok); }
            assert!(party.ready(now + Duration::from_secs(3)));
            assert_eq!(due(&party.shared, 1, &tick), ack != Some(true));
            assert!(due(&party.shared, 1, &Tick { playing: true, ..tick.clone() }));
        }
    }

    #[test]
    fn shared_and_legacy_frames_fit_even_with_escaped_metadata() {
        let song = Track { title: "\0".repeat(5000), ..Default::default() };
        let rows: Vec<_> = (0..110).map(|_| Entry::new(song.clone(), Some(QueueEntry::new("browser".into(), Some("\0".repeat(500)))))).collect();
        let tick = Tick { vid: String::new(), playing: false, pos: 0 };
        let shared = state(&rows, Some(&song), &tick, None);
        assert_eq!(shared["queue"].as_array().unwrap().len(), 99);
        assert_eq!(shared["queue"][0]["owner"], "browser");
        assert!(shared.to_string().len() < 256 * 1024 - 256);
        let legacy = state(&rows, Some(&song), &tick, Some("browser"));
        assert!(legacy["queue"][0].get("owner").is_none());
        assert_eq!(legacy["queue"][0]["mine"], true);
    }

    #[test]
    fn wire_track_excludes_private_fields() {
        assert_eq!(track(&Track::default()), json!({"id":"", "title":"", "artist":"", "duration":0}));
    }
}
