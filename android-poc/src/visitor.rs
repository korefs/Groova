//! Anonymous music.youtube.com session, shared by catalog and player workers.
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{io::Read, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};

pub(crate) const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const ORIGIN: &str = "https://music.youtube.com";
const CONSENT: &str = "SOCS=CAISAiAD";
const FALLBACK: &str = "1.20261006.10.00";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error { Bootstrap, Network, Invalid }

struct Web {
    visitor: String,
    version: String,
    at: Instant,
}

fn parse(html: &str, cookie: Option<String>) -> Result<Web, Error> {
    let field = |key: &str| {
        let (_, rest) = html.split_once(&format!("\"{key}\""))?;
        let json = rest.trim_start().strip_prefix(':')?.trim_start();
        serde_json::Deserializer::from_str(json).into_iter::<String>().next()?.ok().filter(|s| !s.is_empty())
    };
    let visitor = cookie.filter(|s| !s.is_empty()).or_else(|| field("VISITOR_DATA")).ok_or(Error::Bootstrap)?;
    let version = field("INNERTUBE_CLIENT_VERSION").or_else(|| field("INNERTUBE_CONTEXT_CLIENT_VERSION")).unwrap_or_else(|| FALLBACK.into());
    Ok(Web { visitor, version, at: Instant::now() })
}

// A redirect must not forward visitor headers or a signed URL to another service.
// Media requests may move between hosts in the same CDN.
fn redirect_allowed(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    let media = |url: &reqwest::Url| url.host_str().is_some_and(|host| host.ends_with(".googlevideo.com"));
    to.scheme() == "https" && to.port().is_none() && to.username().is_empty() && to.password().is_none()
        && (from.host_str() == to.host_str() || (media(from) && media(to)))
}

// Native decoders pull ranges on their own threads. Reuse the same HTTP
// connection pool and user agent as the player request, not the system stack.
pub static HTTP: LazyLock<Client> = LazyLock::new(|| {
    let redirects = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() <= 5 && attempt.previous().first().is_some_and(|from| redirect_allowed(from, attempt.url())) {
            attempt.follow()
        } else { attempt.error("unexpected redirect") }
    });
    Client::builder().user_agent(UA).https_only(true).referer(false).redirect(redirects)
        .timeout(Duration::from_secs(16)).build().expect("HTTP client")
});

#[derive(Clone)]
pub struct Visitor {
    pub http: Client,
    pub language: &'static str,
    cache: Arc<Mutex<Option<Arc<Web>>>>,
}

impl Visitor {
    pub fn new() -> Self {
        Self { http: HTTP.clone(), language: "en", cache: Default::default() }
    }

    fn web(&self, refresh: bool) -> Result<Arc<Web>, Error> {
        let mut cache = self.cache.lock().map_err(|_| Error::Bootstrap)?;
        if !refresh && let Some(web) = cache.as_ref().filter(|web| web.at.elapsed() < Duration::from_secs(24 * 3600)) {
            return Ok(web.clone());
        }
        let response = self.http.get(ORIGIN).header("Cookie", CONSENT).send().and_then(|r| r.error_for_status()).map_err(|_| Error::Bootstrap)?;
        let cookie = response.headers().get_all("set-cookie").iter().find_map(|h| {
            let value = h.to_str().ok()?.strip_prefix("__Secure-YEC=")?.split(';').next()?;
            (!value.is_empty()).then(|| value.to_owned())
        });
        let mut html = String::new();
        response.take(4 * 1024 * 1024).read_to_string(&mut html).map_err(|_| Error::Bootstrap)?;
        let web = Arc::new(parse(&html, cookie)?);
        *cache = Some(web.clone());
        Ok(web)
    }

    pub fn id(&self, refresh: bool) -> Result<String, Error> {
        Ok(self.web(refresh)?.visitor.clone())
    }

    pub fn call(&self, endpoint: &str, mut payload: Value) -> Result<Value, Error> {
        for refresh in [false, true] {
            let web = self.web(refresh)?;
            payload["context"] = json!({
                "client": {"clientName":"WEB_REMIX", "clientVersion":web.version, "platform":"DESKTOP",
                    "originalUrl":ORIGIN, "visitorData":web.visitor, "hl":self.language, "gl":"US"},
                "request":{"useSsl":true}, "user":{"lockedSafetyMode":false}
            });
            let response = self.http.post(format!("{ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false"))
                .header("Origin", ORIGIN).header("X-Origin", ORIGIN).header("Referer", ORIGIN)
                .header("Cookie", CONSENT).header("X-YouTube-Client-Name", "67")
                .header("X-YouTube-Client-Version", &web.version).header("X-Goog-Visitor-Id", &web.visitor)
                .json(&payload).send().map_err(|_| Error::Network)?;
            if !refresh && matches!(response.status().as_u16(), 400 | 403) { continue; }
            let response = response.error_for_status().map_err(|_| Error::Network)?;
            return serde_json::from_reader(response.take(16 * 1024 * 1024)).map_err(|_| Error::Invalid);
        }
        Err(Error::Network)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_keep_requests_on_their_original_service() {
        let allowed = |from: &str, to: &str| redirect_allowed(&from.parse().unwrap(), &to.parse().unwrap());
        assert!(allowed(ORIGIN, "https://music.youtube.com/browse"));
        let cdn = "https://a.googlevideo.com/track";
        assert!(allowed(cdn, "https://b.googlevideo.com/track"));
        assert!(!allowed(ORIGIN, cdn));
        for url in ["https://a.googlevideo.com.example.org", "https://a.googlevideo.com:8443", "http://a.googlevideo.com", "https://localhost"] {
            assert!(!allowed(cdn, url));
        }
    }

    #[test]
    fn prefers_cookie_and_live_version_then_uses_escaped_config() {
        let html = r#"ytcfg.set({"VISITOR_DATA": "abc\u003d","INNERTUBE_CONTEXT_CLIENT_VERSION":"v1"});"#;
        assert_eq!(parse(html, Some("cookie".into())).unwrap().visitor, "cookie");
        let web = parse(html, None).unwrap();
        assert_eq!((web.visitor.as_str(), web.version.as_str()), ("abc=", "v1"));
        assert_eq!(parse("", Some("visitor".into())).unwrap().version, FALLBACK);
        assert!(parse(r#"{"VISITOR_DATA":""}"#, None).is_err());
    }
}
