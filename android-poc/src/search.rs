//! Anonymous, blocking song search for the Android proof of concept.
//! Run `search` on a worker thread; it does not depend on the UI.

use serde_json::{Value, json};
use std::{fmt, time::Duration};

// Keep the fallback client version and song filter aligned with src/ytmapi.rs and src/ytm.rs.
const VERSION: &str = "1.20261006.10.00";
const SONGS: &str = "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D";
const ORIGIN: &str = "https://music.youtube.com";
const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub title: String,
    /// Empty when the response does not identify an artist.
    pub artist: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchError {
    EmptyQuery,
    RequestFailed,
    InvalidResponse,
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyQuery => "Empty search query",
            Self::RequestFailed => "Search request failed",
            Self::InvalidResponse => "Invalid search response",
        })
    }
}

impl std::error::Error for SearchError {}

/// Search the first page of public songs. Blocks for up to 15 seconds.
pub fn search(query: &str) -> Result<Vec<Track>, SearchError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    let body = json!({
        "query": query, "params": SONGS,
        "context": {
            "client": {"clientName": "WEB_REMIX", "clientVersion": VERSION,
                "platform": "DESKTOP", "originalUrl": ORIGIN, "hl": "en", "gl": "US"},
            "request": {"useSsl": true}, "user": {"lockedSafetyMode": false}
        }
    });
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| SearchError::RequestFailed)?;
    let response = client
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .header("User-Agent", UA)
        .header("Origin", ORIGIN)
        .header("X-Origin", ORIGIN)
        .header("Referer", ORIGIN)
        .header("X-YouTube-Client-Name", "67")
        .header("X-YouTube-Client-Version", VERSION)
        .header("Cookie", "SOCS=CAISAiAD")
        .json(&body)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| SearchError::RequestFailed)?;
    let value = response.json().map_err(|_| SearchError::InvalidResponse)?;
    parse_search(&value)
}

fn parse_search(value: &Value) -> Result<Vec<Track>, SearchError> {
    let tabs = value
        .pointer("/contents/tabbedSearchResultsRenderer/tabs")
        .and_then(Value::as_array)
        .ok_or(SearchError::InvalidResponse)?;
    let sections = tabs
        .iter()
        .find_map(|tab| {
            tab.pointer("/tabRenderer/content/sectionListRenderer/contents")
                .and_then(Value::as_array)
        })
        .ok_or(SearchError::InvalidResponse)?;
    let mut tracks = Vec::new();
    for section in sections {
        if let Some(rows) = section
            .pointer("/musicShelfRenderer/contents")
            .and_then(Value::as_array)
        {
            tracks.extend(
                rows.iter()
                    .filter_map(|row| parse_row(&row["musicResponsiveListItemRenderer"])),
            );
        }
    }
    Ok(tracks)
}

fn parse_row(row: &Value) -> Option<Track> {
    let columns = row["flexColumns"].as_array()?;
    let text = |index: usize| {
        columns
            .get(index)?
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text")
    };
    let title_text = text(0)?;
    let title = title_text["runs"]
        .as_array()?
        .iter()
        .filter_map(|run| run["text"].as_str())
        .collect::<String>();
    let title = title.trim();
    if title.is_empty() {
        return None;
    }
    let valid_id = |id: &&str| {
        id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    let id = row
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .filter(valid_id)
        .or_else(|| {
            title_text["runs"]
                .as_array()?
                .iter()
                .filter_map(|run| {
                    run.pointer("/navigationEndpoint/watchEndpoint/videoId")
                        .and_then(Value::as_str)
                })
                .find(valid_id)
        })?;
    // Search subtitles begin with artist names, followed by a bullet and album/duration.
    // Preserve unlinked names and separators such as ", " and " & ".
    let mut artist = String::new();
    if let Some(runs) = text(1).and_then(|t| t["runs"].as_array()) {
        let mut skip_type_separator = false;
        for (i, run) in runs.iter().enumerate() {
            let name = run["text"].as_str().unwrap_or_default();
            if i == 0 && matches!(name.trim(), "Song" | "Video" | "Episode") {
                skip_type_separator = true;
                continue;
            }
            if name.trim() == "•" {
                if skip_type_separator {
                    skip_type_separator = false;
                    continue;
                }
                break;
            }
            skip_type_separator = false;
            let kind = run.pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType").and_then(Value::as_str);
            if kind.is_some_and(|k| {
                k != "MUSIC_PAGE_TYPE_ARTIST" && k != "MUSIC_PAGE_TYPE_USER_CHANNEL"
            }) {
                break;
            }
            artist.push_str(name);
        }
    }
    Some(Track {
        id: id.to_owned(),
        title: title.to_owned(),
        artist: artist.trim().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(rows: Value) -> Value {
        json!({"contents":{"tabbedSearchResultsRenderer":{"tabs":[{"tabRenderer":{"content":{
            "sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":rows}}]}
        }}}]}}})
    }

    #[test]
    fn extracts_tracks_and_multiple_artists() {
        let row = json!({"musicResponsiveListItemRenderer": {
            "playlistItemData":{"videoId":"_l3v7ZyJZUI"},
            "flexColumns":[
                {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Blinding "},{"text":"Lights"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
                    {"text":"Emily"},{"text":" & "},{"text":"Sandy"},{"text":" • "},
                    {"text":"Album"},{"text":" • "},{"text":"2:52"}]}}}
            ]
        }});
        assert_eq!(
            parse_search(&response(json!([row]))).unwrap(),
            vec![Track {
                id: "_l3v7ZyJZUI".into(),
                title: "Blinding Lights".into(),
                artist: "Emily & Sandy".into()
            }]
        );
    }

    #[test]
    fn falls_back_to_title_endpoint_and_skips_bad_rows() {
        let row = json!({"musicResponsiveListItemRenderer":{"playlistItemData":{"videoId":"bad"},
        "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
            {"text":"Title", "navigationEndpoint":{"watchEndpoint":{"videoId":"seTbuUPzwFw"}}}
        ]}}}]}});
        let tracks = parse_search(&response(
            json!([{}, row, {"musicResponsiveListItemRenderer": {"flexColumns": []}}]),
        ))
        .unwrap();
        assert_eq!(
            tracks,
            vec![Track {
                id: "seTbuUPzwFw".into(),
                title: "Title".into(),
                artist: String::new()
            }]
        );
    }

    #[test]
    fn distinguishes_empty_results_from_invalid_response() {
        assert_eq!(search("  "), Err(SearchError::EmptyQuery));
        assert_eq!(parse_search(&response(json!([]))), Ok(vec![]));
        assert_eq!(
            parse_search(&json!({"error": {"message": "failed"}})),
            Err(SearchError::InvalidResponse)
        );
    }
}
