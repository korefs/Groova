//! Experimental, in-memory web-session headers. This neither acquires credentials nor
//! checks that a session is accepted by the service.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, COOKIE};
use sha1::{Digest, Sha1};

const ORIGIN: &str = "https://music.youtube.com";

/// Errors contain no input values, so they can be inspected without exposing cookies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionError {
    InvalidCookie,
    MissingAuthCookie,
    InvalidPageId,
    Clock,
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidCookie => "invalid cookie header",
            Self::MissingAuthCookie => "missing first-party authentication cookie",
            Self::InvalidPageId => "invalid page ID",
            Self::Clock => "system clock is before the Unix epoch",
        })
    }
}

impl std::error::Error for SessionError {}

/// Holds caller-supplied cookies only for the lifetime of this value. This does not
/// erase memory on drop, validate the account remotely, or refresh expired cookies.
pub struct Session {
    cookie: String,
    session_index: u32,
    page_id: Option<String>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session([REDACTED])")
    }
}

impl Session {
    /// Accepts a Cookie header, not Set-Cookie lines. Duplicate names are rejected so
    /// that the value signed and the value interpreted by a server cannot diverge.
    pub fn new(cookie: String, session_index: u32, page_id: Option<String>) -> Result<Self, SessionError> {
        if cookie.is_empty() || HeaderValue::from_str(&cookie).is_err() {
            return Err(SessionError::InvalidCookie);
        }
        let mut names = Vec::new();
        for part in cookie.split(';') {
            let (name, value) = part.trim().split_once('=').ok_or(SessionError::InvalidCookie)?;
            if name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                || !value.bytes().all(|b| matches!(b, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e))
                || names.contains(&name)
            {
                return Err(SessionError::InvalidCookie);
            }
            names.push(name);
        }
        if page_id.as_ref().is_some_and(|p| p.is_empty() || HeaderValue::from_str(p).is_err()) {
            return Err(SessionError::InvalidPageId);
        }
        let session = Self { cookie, session_index, page_id };
        if !["SAPISID", "__Secure-1PAPISID"].iter().any(|name| session.get(name).is_some_and(|v| !v.is_empty())) {
            return Err(SessionError::MissingAuthCookie);
        }
        Ok(session)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.cookie.split(';').find_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            (key == name).then_some(value)
        })
    }

    /// Builds sensitive headers for requests to music.youtube.com only. The caller
    /// must enforce the destination and disable credential forwarding on redirects.
    pub fn headers(&self) -> Result<HeaderMap, SessionError> {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| SessionError::Clock)?.as_secs();
        self.headers_at(timestamp)
    }

    fn headers_at(&self, timestamp: u64) -> Result<HeaderMap, SessionError> {
        let mut parts = Vec::new();
        for (scheme, name) in [("SAPISIDHASH", "SAPISID"), ("SAPISID1PHASH", "__Secure-1PAPISID"), ("SAPISID3PHASH", "__Secure-3PAPISID")] {
            if let Some(value) = self.get(name).filter(|v| !v.is_empty()) {
                let hash = Sha1::digest(format!("{timestamp} {value} {ORIGIN}"));
                parts.push(format!("{scheme} {timestamp}_{hash:x}"));
            }
        }
        let mut cookie = HeaderValue::from_str(&self.cookie).map_err(|_| SessionError::InvalidCookie)?;
        cookie.set_sensitive(true);
        let mut authorization = HeaderValue::from_str(&parts.join(" ")).map_err(|_| SessionError::InvalidCookie)?;
        authorization.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, cookie);
        headers.insert(AUTHORIZATION, authorization);
        headers.insert("x-goog-authuser", HeaderValue::from_str(&self.session_index.to_string()).map_err(|_| SessionError::InvalidCookie)?);
        if let Some(page) = &self.page_id {
            let mut value = HeaderValue::from_str(page).map_err(|_| SessionError::InvalidPageId)?;
            value.set_sensitive(true);
            headers.insert("x-goog-pageid", value);
        }
        Ok(headers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_known_synthetic_input() {
        let session = Session::new("SID=x; SAPISID=abc".into(), 2, Some("channel".into())).unwrap();
        let headers = session.headers_at(1234).unwrap();
        assert_eq!(headers[AUTHORIZATION], "SAPISIDHASH 1234_3d3d0f13d85393115b5b5f1cc0bd1b8e64db38d6");
        assert_eq!(headers[COOKIE], "SID=x; SAPISID=abc");
        assert_eq!(headers["x-goog-authuser"], "2");
        assert_eq!(headers["x-goog-pageid"], "channel");
        assert!(headers[AUTHORIZATION].is_sensitive() && headers[COOKIE].is_sensitive() && headers["x-goog-pageid"].is_sensitive());
        assert!(!format!("{session:?} {headers:?}").contains("abc"));
    }

    #[test]
    fn signs_all_available_nonempty_cookies() {
        let session = Session::new("SAPISID=; __Secure-1PAPISID=abc; __Secure-3PAPISID=abc".into(), 0, None).unwrap();
        let headers = session.headers_at(1234).unwrap();
        assert_eq!(headers[AUTHORIZATION], "SAPISID1PHASH 1234_3d3d0f13d85393115b5b5f1cc0bd1b8e64db38d6 SAPISID3PHASH 1234_3d3d0f13d85393115b5b5f1cc0bd1b8e64db38d6");
        assert!(!headers.contains_key("x-goog-pageid"));
    }

    #[test]
    fn rejects_invalid_inputs_without_echoing_them() {
        for cookie in ["", "SAPISID", "SAPISID=abc\r\nX: secret", "SAPISID=abc; SAPISID=other", "SAPISID=bad value", "SAPISID=abc;", "bad name=x; SAPISID=abc"] {
            let err = Session::new(cookie.into(), 0, None).unwrap_err();
            assert_eq!(err, SessionError::InvalidCookie);
            assert!(!format!("{err:?} {err}").contains("secret"));
        }
        for cookie in ["SID=x", "SAPISID=", "__Secure-3PAPISID=abc", "NOTSAPISID=abc"] {
            assert_eq!(Session::new(cookie.into(), 0, None).unwrap_err(), SessionError::MissingAuthCookie);
        }
        assert_eq!(Session::new("SAPISID=abc".into(), 0, Some("x\ny".into())).unwrap_err(), SessionError::InvalidPageId);
    }
}
