//! On-demand lyrics. No account data, local filenames or audio leave the device.
use std::io::Read;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Item, Visitor, egui, resolve, worker};

#[derive(Default)]
pub struct Lyrics {
    pub id: String,
    pub lines: Vec<(Option<u32>, String)>,
    pub source: &'static str,
    pub focused: Option<usize>,
    pending: Option<Receiver<Option<Sheet>>>,
}

type Sheet = (&'static str, Vec<(Option<u32>, String)>);

impl Lyrics {
    pub fn start(ctx: &egui::Context, api: &Visitor, track: Item, duration: u32) -> Self {
        let id = track.id.clone();
        let pending = worker(ctx, api, move |api| {
            if !resolve::valid_video_id(&track.id) { return None; }
            from_lrclib(api, &track, duration).or_else(|| from_catalog(api, &track.id))
        });
        Self { id, pending: Some(pending), ..Default::default() }
    }

    pub fn loading(&mut self) -> bool {
        let Some(rx) = &self.pending else { return false };
        match rx.try_recv() {
            Ok(Some((source, lines))) => { self.source = source; self.lines = lines; }
            Err(TryRecvError::Empty) => return true,
            _ => (),
        }
        self.pending = None;
        false
    }

    pub fn active(&self, ms: u32) -> Option<usize> {
        self.lines.partition_point(|(start, _)| start.is_some_and(|t| t <= ms)).checked_sub(1)
    }
}

fn from_lrclib(api: &Visitor, song: &Item, duration: u32) -> Option<Sheet> {
    if song.subtitle.is_empty() || duration == 0 { return None; }
    let artist = song.subtitle.split(" & ").next()?.trim();
    let response = api.http.get("https://lrclib.net/api/search")
        .query(&[("track_name", song.title.as_str()), ("artist_name", artist)])
        .header("User-Agent", "Groova Mobile (https://github.com/korefs/Groova)")
        .timeout(Duration::from_secs(10)).send().ok()?.error_for_status().ok()?;
    let hits: Vec<Value> = serde_json::from_reader(response.take(2 * 1024 * 1024)).ok()?;
    best(&hits, duration).map(|lines| ("LRCLIB", lines))
}

// Same three-second tolerance and preference for timed results as desktop.
fn best(hits: &[Value], duration: u32) -> Option<Vec<(Option<u32>, String)>> {
    let mut matches: Vec<_> = hits.iter().filter_map(|hit| {
        let delta = duration.abs_diff((hit["duration"].as_f64()? * 1000.) as u32);
        (delta <= 3000 && hit["instrumental"] != true).then_some((delta, hit))
    }).collect();
    matches.sort_by_key(|(delta, _)| *delta);
    for (_, hit) in &matches {
        if let Some(text) = hit["syncedLyrics"].as_str() {
            let lines = timed(text);
            if !lines.is_empty() { return Some(lines); }
        }
    }
    matches.iter().find_map(|(_, h)| plain(h["plainLyrics"].as_str()?))
}

fn plain(text: &str) -> Option<Vec<(Option<u32>, String)>> {
    let lines: Vec<_> = text.lines().map(str::trim).filter(|s| !s.is_empty()).take(2000)
        .map(|s| (None, s.chars().take(500).collect())).collect();
    (!lines.is_empty()).then_some(lines)
}

fn timestamp(s: &str) -> Option<u32> {
    let (minutes, seconds) = s.split_once(':')?;
    let (seconds, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    let seconds = seconds.parse::<u32>().ok()?;
    if seconds >= 60 || !fraction.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let millis = fraction.bytes().chain(std::iter::repeat(b'0')).take(3).fold(0, |n, b| n * 10 + u32::from(b - b'0'));
    minutes.parse::<u32>().ok()?.checked_mul(60_000)?.checked_add(seconds * 1000 + millis)
}

fn timed(text: &str) -> Vec<(Option<u32>, String)> {
    let mut lines = vec![];
    for line in text.lines().take(2000) {
        let mut rest = line.trim();
        let mut times = vec![];
        while let Some((tag, tail)) = rest.strip_prefix('[').and_then(|s| s.split_once(']'))
            && let Some(ms) = timestamp(tag) {
            times.push(ms);
            rest = tail.trim_start();
        }
        if !rest.is_empty() {
            let words: String = rest.chars().take(500).collect();
            for time in times {
                lines.push((Some(time), words.clone()));
                if lines.len() == 2000 { break; }
            }
        }
        if lines.len() == 2000 { break; }
    }
    lines.sort_by_key(|(time, _)| *time);
    lines
}

// Find the Lyrics tab by its stable page ID rather than its translated title.
fn from_catalog(api: &Visitor, video_id: &str) -> Option<Sheet> {
    let watch = api.call("next", json!({"videoId": video_id})).ok()?;
    let tabs = watch.pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")?.as_array()?;
    let id = tabs.iter().filter_map(|t| t["tabRenderer"]["endpoint"]["browseEndpoint"]["browseId"].as_str()).find(|id| id.starts_with("MPLY"))?;
    let page = api.call("browse", json!({"browseId": id})).ok()?;
    let text: String = page["contents"]["sectionListRenderer"]["contents"].as_array()?.iter()
        .flat_map(|s| s["musicDescriptionShelfRenderer"]["description"]["runs"].as_array().into_iter().flatten())
        .filter_map(|r| r["text"].as_str()).collect();
    Some(("YouTube Music", plain(&text)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the public lyrics service"]
    fn live_timed_lyrics() {
        let song = Item { title: "Get Lucky".into(), subtitle: "Daft Punk".into(), ..Default::default() };
        let (_, lines) = from_lrclib(&Visitor::new(), &song, 369000).expect("lyrics");
        assert!(lines.len() > 5 && lines.iter().all(|(ms, _)| ms.is_some()));
    }

    #[test]
    fn lyrics_follow_seeks_and_handle_repeated_out_of_order_stamps() {
        let lines = timed("[ar:Name]\n[00:02.03][00:01.5]One\n[00:01.999]Two\n[99999999:00.1]Bad\n[00:63]Bad");
        let lyrics = Lyrics { lines, ..Default::default() };
        assert_eq!(lyrics.lines.len(), 3);
        assert_eq!(lyrics.active(1499), None);
        assert_eq!(lyrics.active(2030), Some(2));
        assert_eq!(lyrics.active(1999), Some(1));
        assert_eq!(lyrics.active(1500), Some(0));
    }

    #[test]
    fn matches_duration_and_falls_back_to_plain_text() {
        let hits = [json!({"duration":180,"plainLyrics":"Plain"}), json!({"duration":182,"syncedLyrics":"[00:01.00]Timed"})];
        assert_eq!(best(&hits, 180000).unwrap()[0].0, Some(1000));
        assert_eq!(best(&hits, 178000).unwrap()[0].0, None);
        assert!(best(&hits, 190000).is_none());
    }
}
