//! Blocking AAC resolution and seekable media transport for Groova Mobile.
//!
//! The visionOS player profile and track selection mirror `src/innertube.rs`.
//! Keep them in sync when the desktop client changes. Run this on a worker thread.

use base64::Engine;
use serde_json::{json, Value};
use std::{fmt, time::Duration};
use crate::visitor::{Visitor, UA};
const VERSION: &str = "1.02";

/// Errors intentionally contain no request or stream URLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveError {
    InvalidVideoId,
    Guest,
    Login,
    Verification,
    RequestFailed,
    InvalidResponse,
    Unplayable,
    NoAudio,
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidVideoId => "Invalid video ID",
            Self::Guest => "No guest session",
            Self::Login => "Sign-in required",
            Self::Verification => "Guest verification required",
            Self::RequestFailed => "Audio request failed",
            Self::InvalidResponse => "Invalid player response",
            Self::Unplayable => "Video is not playable",
            Self::NoAudio => "No direct AAC stream available",
        })
    }
}

impl std::error::Error for ResolveError {}

// No Debug: signed stream URLs must not appear in logs.
pub struct Stream {
    pub url: String,
    pub length: u64,
}

/// Resolve a short-lived HTTPS AAC stream. Never pass arbitrary URLs to the decoder.
pub fn resolve_audio(api: &Visitor, video_id: &str) -> Result<Stream, ResolveError> {
    if crate::offline::local(video_id) { return crate::offline::stream(video_id); }
    if !valid_video_id(video_id) { return Err(ResolveError::InvalidVideoId); }
    for refresh in [false, true] {
        let visitor = api.id(refresh).map_err(|_| ResolveError::Guest)?;
        let body = json!({
            "context": {"client": {
                "clientName": "VISIONOS", "clientVersion": VERSION,
                "deviceMake": "Apple", "deviceModel": "RealityDevice17,1",
                "userAgent": UA, "osName": "visionOS", "osVersion": "26.5.23O471",
                "hl": "en", "gl": "US", "visitorData": visitor
            }},
            "videoId": video_id, "contentCheckOk": true, "racyCheckOk": true
        });
        let response = api.http.post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header("X-YouTube-Client-Name", "101").header("X-YouTube-Client-Version", VERSION)
            .header("X-Goog-Visitor-Id", &visitor).header("Origin", "https://www.youtube.com")
            .timeout(Duration::from_secs(10)).json(&body).send().map_err(|_| ResolveError::RequestFailed)?;
        if !refresh && matches!(response.status().as_u16(), 400 | 403) { continue; }
        let response = response.error_for_status().map_err(|_| ResolveError::RequestFailed)?;
        let player: Value = serde_json::from_reader(std::io::Read::take(response, 8 * 1024 * 1024))
            .map_err(|_| ResolveError::InvalidResponse)?;
        let (url, length) = pick_aac(&player)?;
        return Ok(Stream { url: url.to_owned(), length });
    }
    Err(ResolveError::RequestFailed)
}

fn validate_url(url: &str) -> Result<(), ResolveError> {
    let parsed = reqwest::Url::parse(url).map_err(|_| ResolveError::InvalidResponse)?;
    if parsed.scheme() != "https" || parsed.port().is_some() || !parsed.username().is_empty() || parsed.password().is_some()
        || !parsed.host_str().is_some_and(|host| host.ends_with(".googlevideo.com")) {
        return Err(ResolveError::InvalidResponse);
    }
    Ok(())
}

/// MediaDataSource requests aligned chunks, including a short final chunk.
/// Never hand the decoder bytes from the wrong offset, even on a seek.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn read_range(url: &str, start: u64, size: usize) -> Result<Vec<u8>, ResolveError> {
    use std::io::Read;
    if !(1..=256 * 1024).contains(&size) { return Err(ResolveError::InvalidResponse); }
    if crate::offline::local(url) {
        return crate::offline::read(url, start, size).map_err(|_| ResolveError::RequestFailed);
    }
    validate_url(url)?;
    let end = start.checked_add(size as u64 - 1).ok_or(ResolveError::InvalidResponse)?;
    let range = format!("{start}-{end}");
    let mut response = crate::visitor::HTTP.get(url).header("Range", format!("bytes={range}"))
        .timeout(Duration::from_secs(10)).send().map_err(|_| ResolveError::RequestFailed)?;
    let actual = response.headers().get("content-range").and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("bytes ")).and_then(|h| h.split_once('/')).map(|(r, _)| r);
    if response.status().as_u16() != 206 || actual != Some(&range) { return Err(ResolveError::RequestFailed); }
    let mut bytes = vec![0; size];
    response.read_exact(&mut bytes).map_err(|_| ResolveError::RequestFailed)?;
    Ok(bytes)
}

pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn original(xtags: &str) -> bool {
    const PAIR: &[u8] = b"\x05acont\x12\x08original";
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(xtags.trim_end_matches('='))
        .is_ok_and(|bytes| bytes.windows(PAIR.len()).any(|window| window == PAIR))
}

fn pick_aac(player: &Value) -> Result<(&str, u64), ResolveError> {
    match player["playabilityStatus"]["status"].as_str() {
        Some("OK") => {}
        Some("LOGIN_REQUIRED") => {
            let reason = player["playabilityStatus"]["reason"].as_str().unwrap_or_default();
            // A guest verification challenge is not a restriction on this song.
            return Err(if reason.contains("not a bot") { ResolveError::Verification } else { ResolveError::Login });
        }
        Some(_) => return Err(ResolveError::Unplayable),
        None => return Err(ResolveError::InvalidResponse),
    }
    let formats = player["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    for itag in [140, 139] {
        // Both native loaders require a known size. An incomplete preferred
        // format must not hide another usable track or the lower bitrate AAC.
        let candidates = formats.iter().filter(|f| f["itag"] == itag).filter_map(|f| {
            let url = f["url"].as_str()?;
            validate_url(url).ok()?;
            let length = f["contentLength"].as_str().and_then(|s| s.parse().ok()).or_else(|| f["contentLength"].as_u64())?;
            if !(1..=i64::MAX as u64).contains(&length) { return None; }
            let rank = if f["xtags"].as_str().is_some_and(original) { 0 }
                else if f["audioTrack"]["audioIsDefault"] == true { 1 } else { 2 };
            Some((rank, url, length))
        });
        if let Some((_, url, length)) = candidates.min_by_key(|candidate| candidate.0) { return Ok((url, length)); }
    }
    Err(ResolveError::NoAudio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ids_before_network() {
        assert!(valid_video_id("seTbuUPzwFw"));
        assert!(valid_video_id("Abc_123-xyz"));
        for id in ["", "short", "seTbuUPzwFw/", "seTbuUPzwF!", "éééééa"] {
            assert!(matches!(resolve_audio(&Visitor::new(), id), Err(ResolveError::InvalidVideoId)));
        }
    }

    #[test]
    fn prefers_aac_and_original_track() {
        let player = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"itag": 139, "url": "https://a.googlevideo.com/fallback", "contentLength":100},
            {"itag": 140, "url": "https://a.googlevideo.com/dub", "contentLength":200, "audioTrack": {"audioIsDefault": true}},
            {"itag": 140, "url": "https://a.googlevideo.com/original", "contentLength":"3000000", "xtags": "ChEKBWFjb250EghvcmlnaW5hbAoNCgRsYW5nEgVlbi1VUw"},
            {"itag": 251, "url": "opus"}
        ]}});
        assert_eq!(pick_aac(&player).unwrap(), ("https://a.googlevideo.com/original", 3000000));
    }

    #[test]
    fn rejects_invalid_media_requests_before_network() {
        let url = "https://rr1.googlevideo.com/videoplayback";
        for (start, size) in [(0, 0), (0, 262145), (u64::MAX, 2)] {
            assert_eq!(read_range(url, start, size), Err(ResolveError::InvalidResponse));
        }
        for url in ["http://rr1.googlevideo.com/", "https://rr1.googlevideo.com.example.org/", "file:///x"] {
            assert_eq!(read_range(url, 0, 10), Err(ResolveError::InvalidResponse));
        }
    }

    #[test]
    fn fallback_and_errors() {
        let response = |formats| json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": formats}});
        let incomplete = response(json!([
            {"itag": 140, "signatureCipher": "cipher"},
            {"itag": 140, "url": "https://a.googlevideo.com/unknown"},
            {"itag": 140, "url": "https://a.googlevideo.com/empty", "contentLength":"0"},
            {"itag": 140, "url": "https://unrelated.example/track", "contentLength":100},
            {"itag": 139, "url": "https://a.googlevideo.com/fallback", "contentLength":250}
        ]));
        assert_eq!(pick_aac(&incomplete).unwrap(), ("https://a.googlevideo.com/fallback", 250));
        assert_eq!(pick_aac(&response(json!([{"itag": 251, "url": "opus"}]))), Err(ResolveError::NoAudio));
        assert_eq!(pick_aac(&json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "private"}})), Err(ResolveError::Login));
        assert_eq!(pick_aac(&json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you’re not a bot"}})), Err(ResolveError::Verification));
        assert_eq!(pick_aac(&json!({})), Err(ResolveError::InvalidResponse));
    }
}
