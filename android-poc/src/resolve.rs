//! Blocking AAC resolution for the Android proof of concept.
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
            Self::RequestFailed => "Audio request failed",
            Self::InvalidResponse => "Invalid player response",
            Self::Unplayable => "Video is not playable",
            Self::NoAudio => "No direct AAC stream available",
        })
    }
}

impl std::error::Error for ResolveError {}

/// Resolve a short-lived HTTPS AAC stream. Never pass an arbitrary URL to Android.
pub fn resolve_audio(api: &Visitor, video_id: &str) -> Result<String, ResolveError> {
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
        let player: Value = response.json().map_err(|_| ResolveError::InvalidResponse)?;
        let url = pick_aac(&player)?;
        let parsed = reqwest::Url::parse(&url).map_err(|_| ResolveError::InvalidResponse)?;
        if parsed.scheme() != "https" || !parsed.host_str().is_some_and(|host| host.ends_with(".googlevideo.com")) {
            return Err(ResolveError::InvalidResponse);
        }
        return Ok(url);
    }
    Err(ResolveError::RequestFailed)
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

fn pick_aac(player: &Value) -> Result<String, ResolveError> {
    match player["playabilityStatus"]["status"].as_str() {
        Some("OK") => {}
        Some("LOGIN_REQUIRED") => return Err(ResolveError::Login),
        Some(_) => return Err(ResolveError::Unplayable),
        None => return Err(ResolveError::InvalidResponse),
    }
    let formats = player["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    for itag in [140, 139] {
        // Ignore ciphered or empty URLs before choosing the original/default track.
        let same = || formats.iter().filter(|f| {
            f["itag"] == itag && f["url"].as_str().is_some_and(|url| !url.is_empty())
        });
        let selected = same().find(|f| f["xtags"].as_str().is_some_and(original))
            .or_else(|| same().find(|f| f["audioTrack"]["audioIsDefault"] == true))
            .or_else(|| same().next());
        if let Some(url) = selected.and_then(|f| f["url"].as_str()) {
            return Ok(url.to_owned());
        }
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
            assert_eq!(resolve_audio(&Visitor::new(), id), Err(ResolveError::InvalidVideoId));
        }
    }

    #[test]
    fn prefers_aac_and_original_track() {
        let player = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"itag": 139, "url": "fallback"},
            {"itag": 140, "url": "dub", "audioTrack": {"audioIsDefault": true}},
            {"itag": 140, "url": "original", "xtags": "ChEKBWFjb250EghvcmlnaW5hbAoNCgRsYW5nEgVlbi1VUw"},
            {"itag": 251, "url": "opus"}
        ]}});
        assert_eq!(pick_aac(&player).unwrap(), "original");
    }

    #[test]
    fn fallback_and_errors() {
        let response = |formats| json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": formats}});
        assert_eq!(pick_aac(&response(json!([{"itag": 140, "signatureCipher": "cipher"}, {"itag": 139, "url": "fallback"}]))).unwrap(), "fallback");
        assert_eq!(pick_aac(&response(json!([{"itag": 251, "url": "opus"}]))), Err(ResolveError::NoAudio));
        assert_eq!(pick_aac(&json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "private"}})), Err(ResolveError::Login));
        assert_eq!(pick_aac(&json!({})), Err(ResolveError::InvalidResponse));
    }
}
