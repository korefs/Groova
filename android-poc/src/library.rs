//! Blocking access to the official YouTube Data API. Call from a worker thread.
//! OAuth acquisition and refresh are the caller's responsibility.

use crate::search::Track;
use serde_json::Value;
use std::{fmt, io::Read, time::Duration};

const API: &str = "https://www.googleapis.com/youtube/v3";
const MAX_BODY: u64 = 2 * 1024 * 1024;
const MAX_TOKEN: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_page_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryError {
    InvalidInput,
    RequestFailed,
    Unauthorized,
    Forbidden,
    InvalidResponse,
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidInput => "Invalid library request",
            Self::RequestFailed => "Library request failed",
            Self::Unauthorized => "Library authorization expired or invalid",
            Self::Forbidden => "Library access denied",
            Self::InvalidResponse => "Invalid library response",
        })
    }
}
impl std::error::Error for LibraryError {}

pub struct LibraryClient {
    client: reqwest::blocking::Client,
}

impl LibraryClient {
    pub fn new() -> Result<Self, LibraryError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| LibraryError::RequestFailed)?;
        Ok(Self { client })
    }

    /// One page of playlists created by the authenticated user. `page_size` is 1..=50.
    pub fn playlists(
        &self,
        access_token: &str,
        page_token: Option<&str>,
        page_size: u8,
    ) -> Result<Page<Playlist>, LibraryError> {
        let value = self.get("playlists", access_token, page_token, page_size, None)?;
        parse_playlists(&value)
    }

    /// One page of videos from a playlist; inaccessible or malformed items are skipped.
    pub fn playlist_items(
        &self,
        access_token: &str,
        playlist_id: &str,
        page_token: Option<&str>,
        page_size: u8,
    ) -> Result<Page<Track>, LibraryError> {
        if !valid_id(playlist_id, 256) {
            return Err(LibraryError::InvalidInput);
        }
        let value = self.get(
            "playlistItems",
            access_token,
            page_token,
            page_size,
            Some(playlist_id),
        )?;
        parse_tracks(&value)
    }

    fn get(
        &self,
        endpoint: &str,
        access_token: &str,
        page_token: Option<&str>,
        page_size: u8,
        playlist_id: Option<&str>,
    ) -> Result<Value, LibraryError> {
        if !valid_bearer(access_token)
            || !(1..=50).contains(&page_size)
            || page_token.is_some_and(|s| !valid_page_token(s))
        {
            return Err(LibraryError::InvalidInput);
        }
        let size = page_size.to_string();
        let mut query = vec![("part", "snippet"), ("maxResults", size.as_str())];
        if let Some(id) = playlist_id {
            query.push(("playlistId", id));
        } else {
            query.push(("mine", "true"));
        }
        if let Some(token) = page_token {
            query.push(("pageToken", token));
        }
        let mut response = self
            .client
            .get(format!("{API}/{endpoint}"))
            .bearer_auth(access_token)
            .query(&query)
            .send()
            .map_err(|_| LibraryError::RequestFailed)?;
        match response.status().as_u16() {
            200..=299 => {}
            401 => return Err(LibraryError::Unauthorized),
            403 => return Err(LibraryError::Forbidden),
            _ => return Err(LibraryError::RequestFailed),
        }
        let mut body = Vec::new();
        response
            .by_ref()
            .take(MAX_BODY + 1)
            .read_to_end(&mut body)
            .map_err(|_| LibraryError::RequestFailed)?;
        if body.len() as u64 > MAX_BODY {
            return Err(LibraryError::InvalidResponse);
        }
        serde_json::from_slice(&body).map_err(|_| LibraryError::InvalidResponse)
    }
}

fn valid_bearer(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_TOKEN {
        return false;
    }
    let mut padding = false;
    for b in s.bytes() {
        if b == b'=' {
            padding = true;
        } else if padding
            || !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'+' | b'/'))
        {
            return false;
        }
    }
    s.bytes().any(|b| b != b'=')
}

fn valid_id(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn valid_page_token(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_TOKEN && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn page_parts(value: &Value) -> Result<(&Vec<Value>, Option<String>), LibraryError> {
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(LibraryError::InvalidResponse)?;
    let next = match value.get("nextPageToken") {
        None => None,
        Some(Value::String(s)) if valid_page_token(s) => Some(s.clone()),
        _ => return Err(LibraryError::InvalidResponse),
    };
    Ok((items, next))
}

fn parse_playlists(value: &Value) -> Result<Page<Playlist>, LibraryError> {
    let (items, next_page_token) = page_parts(value)?;
    let items = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?;
            let title = item.pointer("/snippet/title")?.as_str()?.trim();
            if !valid_id(id, 256) || title.is_empty() {
                return None;
            }
            Some(Playlist {
                id: id.into(),
                title: title.into(),
            })
        })
        .collect();
    Ok(Page {
        items,
        next_page_token,
    })
}

fn parse_tracks(value: &Value) -> Result<Page<Track>, LibraryError> {
    let (items, next_page_token) = page_parts(value)?;
    let items = items
        .iter()
        .filter_map(|item| {
            let snippet = item.get("snippet")?;
            let id = snippet.pointer("/resourceId/videoId")?.as_str()?;
            let title = snippet.get("title")?.as_str()?.trim();
            if !valid_id(id, 11)
                || id.len() != 11
                || title.is_empty()
                || matches!(title, "Private video" | "Deleted video")
            {
                return None;
            }
            let artist = snippet
                .get("videoOwnerChannelTitle")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            Some(Track {
                id: id.into(),
                title: title.into(),
                artist: artist.into(),
            })
        })
        .collect();
    Ok(Page {
        items,
        next_page_token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_playlist_pages() {
        let page = parse_playlists(&json!({"nextPageToken":"next+page=", "items":[
            {"id":"PL_123", "snippet":{"title":" My playlist "}}, {"id":"bad!", "snippet":{"title":"x"}}
        ]})).unwrap();
        assert_eq!(
            page.items,
            vec![Playlist {
                id: "PL_123".into(),
                title: "My playlist".into()
            }]
        );
        assert_eq!(page.next_page_token.as_deref(), Some("next+page="));
        assert_eq!(
            parse_playlists(&json!({"items":[]}))
                .unwrap()
                .next_page_token,
            None
        );
    }

    #[test]
    fn parses_tracks_and_skips_unavailable() {
        let page = parse_tracks(&json!({"items":[
            {"snippet":{"title":" Song ","videoOwnerChannelTitle":" Artist ","resourceId":{"videoId":"_l3v7ZyJZUI"}}},
            {"snippet":{"title":"Private video","resourceId":{"videoId":"seTbuUPzwFw"}}},
            {"snippet":{"title":"bad","resourceId":{"videoId":"short"}}},
            {"snippet":{"title":"Other","resourceId":{"videoId":"seTbuUPzwFw"}}}
        ]})).unwrap();
        assert_eq!(
            page.items,
            vec![
                Track {
                    id: "_l3v7ZyJZUI".into(),
                    title: "Song".into(),
                    artist: "Artist".into()
                },
                Track {
                    id: "seTbuUPzwFw".into(),
                    title: "Other".into(),
                    artist: String::new()
                }
            ]
        );
    }

    #[test]
    fn rejects_bad_envelopes_and_inputs_without_network() {
        assert_eq!(parse_tracks(&json!({})), Err(LibraryError::InvalidResponse));
        assert_eq!(
            parse_tracks(&json!({"items":[],"nextPageToken":"\n"})),
            Err(LibraryError::InvalidResponse)
        );
        let client = LibraryClient::new().unwrap();
        assert_eq!(
            client.playlists("bad\r\ntoken", None, 50),
            Err(LibraryError::InvalidInput)
        );
        assert_eq!(
            client.playlists("token", None, 0),
            Err(LibraryError::InvalidInput)
        );
        assert_eq!(
            client.playlists("token", None, 51),
            Err(LibraryError::InvalidInput)
        );
        assert_eq!(
            client.playlists("token", Some(""), 1),
            Err(LibraryError::InvalidInput)
        );
        assert_eq!(
            client.playlist_items("token", "../bad", None, 1),
            Err(LibraryError::InvalidInput)
        );
        assert!(!valid_bearer(&"a".repeat(MAX_TOKEN + 1)));
        assert!(!valid_page_token(&"a".repeat(MAX_TOKEN + 1)));
        assert!(!valid_bearer("ab=c"));
        assert!(valid_bearer("a-b_./+~=="));
        assert!(!LibraryError::RequestFailed.to_string().contains("token"));
    }
}
