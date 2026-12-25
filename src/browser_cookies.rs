//! Reusing the Google or YouTube session that is already signed in in the listener's browser.
//!
//! Browsers keep their cookies in SQLite databases (Chromium-based ones and Firefox)
//! or a binary file (Safari), and Chromium encrypts the values with a key from the
//! system keychain. yt-dlp already opens and decrypts all of them for playback, so
//! the app asks it to export the browser's cookies to a private temporary jar; only
//! Google and YouTube cookies are read from it, and the jar is deleted as soon as it's
//! read.
//!
//! A browser signed in to Google (for example after signing in at accounts.google.com)
//! may not have YouTube's own cookies yet until YouTube is opened there. Its Google
//! cookies can run Google's own passive YouTube sign-in redirect
//! (`accounts.google.com` → `accounts.youtube.com/accounts/SetSID`) so YouTube hands
//! out its cookies without asking for the password again. Those requests go straight
//! to Google, as the browser's would.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Google's passive sign-in redirect for YouTube. With a signed-in Google session it
/// lands on accounts.youtube.com/accounts/SetSID, whose answer sets youtube.com's
/// cookies, then goes on to YouTube.
const BOOTSTRAP_URL: &str = "https://accounts.google.com/ServiceLogin?service=youtube&uilel=3&passive=true&continue=https%3A%2F%2Fwww.youtube.com%2F&hl=en";

/// At most this many candidate `Cookie` headers are tried by the backend, newest
/// browser first.
const MAX_SESSIONS: usize = 4;

/// What the browser session sign-in is doing, for the progress shown while it runs.
pub enum Progress {
    Looking,
    Reading(&'static str),
    Connecting,
    Validating,
}

/// The `Cookie` headers for youtube.com from the browsers that have a signed-in Google
/// or YouTube session, the browser used most recently first.
pub async fn youtube_sessions(
    http: &reqwest::Client,
    data_dir: &Path,
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> anyhow::Result<Vec<String>> {
    progress(Progress::Looking);
    let candidates = tokio::task::spawn_blocking(installed_candidates)
        .await
        .map_err(|e| anyhow::anyhow!("looking for browser sessions failed: {e}"))?;
    // No browser has a Google or YouTube sign-in: don't fetch yt-dlp just to find that out.
    anyhow::ensure!(!candidates.is_empty(), "{}", crate::tr!("backend-cookie-no-browser-session"));
    if let Some(first) = candidates.first() {
        progress(Progress::Reading(browser_label(first.browser)));
    }
    let bin = crate::ytdlp::ensure_bin(http, data_dir).await?;
    let mut sessions = Vec::new();
    let mut no_redirect = None;
    for candidate in candidates {
        progress(Progress::Reading(browser_label(candidate.browser)));
        let Some(spec) = browser_spec(&candidate) else { continue };
        let (bin, dir) = (bin.clone(), data_dir.to_path_buf());
        let cookies = match tokio::task::spawn_blocking(move || export_cookies(&bin, &dir, &spec)).await {
            Ok(Ok(cookies)) => cookies,
            Ok(Err(e)) => {
                log::debug!("couldn't read cookies from {}: {e}", candidate.browser);
                continue;
            }
            Err(e) => {
                log::debug!("reading cookies from {} failed: {e}", candidate.browser);
                continue;
            }
        };
        // Its own YouTube session first (maybe stale or signed out), then a fresh one
        // from its Google session, which the backend tries if the first is refused.
        if let Some(header) = youtube_header(&cookies) {
            push_unique(&mut sessions, header);
        }
        if has_google_login(&cookies) {
            progress(Progress::Connecting);
            if no_redirect.is_none() {
                no_redirect = Some(
                    crate::proxy::apply(reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()))
                        .connect_timeout(Duration::from_secs(15))
                        .timeout(Duration::from_secs(20))
                        .build()?,
                );
            }
            let mut booted = cookies.clone();
            if let Err(e) = bootstrap(no_redirect.as_ref().expect("client was just built"), &mut booted).await {
                log::debug!("Google sign-in bootstrap failed: {e:#}");
            }
            if let Some(header) = youtube_header(&booted) {
                push_unique(&mut sessions, header);
            }
        }
        if sessions.len() >= MAX_SESSIONS {
            break;
        }
    }
    anyhow::ensure!(!sessions.is_empty(), "{}", crate::tr!("backend-cookie-no-browser-session"));
    Ok(sessions)
}

/// A browser's name as people know it, for the progress line.
fn browser_label(browser: &'static str) -> &'static str {
    match browser {
        "chrome" => "Chrome",
        "chromium" => "Chromium",
        "brave" => "Brave",
        "edge" => "Edge",
        "vivaldi" => "Vivaldi",
        "opera" => "Opera",
        "whale" => "Whale",
        "firefox" => "Firefox",
        "safari" => "Safari",
        other => other,
    }
}

fn push_unique(headers: &mut Vec<String>, header: String) {
    if !headers.contains(&header) {
        headers.push(header);
    }
}

/// A browser profile whose cookie store mentions a Google or YouTube sign-in, newest first.
#[derive(Clone, Debug)]
struct Candidate {
    browser: &'static str,
    /// The profile directory for Chromium-based browsers and Firefox; the cookie file
    /// for Safari; `None` for Opera, which has no profiles.
    profile: Option<PathBuf>,
    seen: SystemTime,
}

struct ChromiumRoot {
    browser: &'static str,
    dir: PathBuf,
    profiles: bool,
}

/// How long a browser export may take: Chromium on macOS may ask the keychain for its
/// cookie key, and the listener can take a while to answer the system prompt.
const READ_TIMEOUT: Duration = Duration::from_secs(180);

fn browser_spec(candidate: &Candidate) -> Option<String> {
    match &candidate.profile {
        Some(profile) => profile.to_str().map(|profile| format!("{}:{profile}", candidate.browser)),
        None => Some(candidate.browser.to_owned()),
    }
}

fn export_cookies(bin: &Path, data_dir: &Path, spec: &str) -> anyhow::Result<Vec<Cookie>> {
    struct Remove<'a>(&'a Path);
    impl Drop for Remove<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0);
        }
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (jar, mut file) = loop {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let name = format!("cookies-browser-{nonce}-{}-{}.txt", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let jar = data_dir.join(name);
        match crate::ytdlp::create_cookie_file(&jar) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            result => break (jar, result?),
        }
    };
    let _guard = Remove(&jar);
    file.write_all(b"# Netscape HTTP Cookie File\n")?;
    drop(file);

    let mut cmd = crate::ytdlp::command(bin);
    cmd.args(["--cookies-from-browser", spec, "--cookies"]).arg(&jar);
    // The placeholder URL fails at once without a request; yt-dlp has already read the
    // browser and writes the cookies to the jar when it exits.
    cmd.args(["--simulate", "--skip-download", "--no-playlist", "--no-cache-dir", "--no-warnings", "--color", "never", "not-a-url"]);
    // Its own process group, so a stuck export (for example, a keychain prompt left
    // unanswered) can be stopped with the `security` helper it started.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = cmd.spawn()?;
    wait_with_timeout(&mut child, READ_TIMEOUT);
    let text = std::fs::read_to_string(&jar).unwrap_or_default();
    Ok(parse_jar(&text))
}

fn wait_with_timeout(child: &mut std::process::Child, limit: Duration) {
    let pid = child.id();
    let done = Arc::new(AtomicBool::new(false));
    let watch = done.clone();
    let steps = (limit.as_millis() / 250).max(1);
    std::thread::spawn(move || {
        for _ in 0..steps {
            std::thread::sleep(Duration::from_millis(250));
            if watch.load(Ordering::Relaxed) {
                return;
            }
        }
        if watch.swap(true, Ordering::Relaxed) {
            return;
        }
        log::warn!("reading cookies from the browser took too long; stopping yt-dlp");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut kill = std::process::Command::new("taskkill");
            kill.args(["/PID", &pid.to_string(), "/T", "/F"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            kill.creation_flags(0x0800_0000);
            let _ = kill.status();
        }
        #[cfg(unix)]
        unsafe {
            libc::killpg(pid as libc::pid_t, libc::SIGKILL);
        }
    });
    let _ = child.wait();
    done.store(true, Ordering::Relaxed);
}

/// A cookie read from the browser's jar or handed back by Google during the sign-in
/// bounce. `domain` keeps the leading dot of a domain cookie.
#[derive(Clone, Debug)]
struct Cookie {
    domain: String,
    path: String,
    secure: bool,
    expires: f64,
    name: String,
    value: String,
}

fn parse_jar(jar: &str) -> Vec<Cookie> {
    let now = crate::unix_secs() as f64;
    let mut cookies = Vec::new();
    for raw in jar.lines() {
        let line = raw.strip_prefix("#HttpOnly_").unwrap_or(raw);
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 7 {
            continue;
        }
        let domain = fields[0].trim().to_ascii_lowercase();
        if !is_google_or_youtube(&domain) {
            continue;
        }
        let path = fields[2].trim();
        if !path.starts_with('/') {
            continue;
        }
        let expires = fields[4].trim().parse::<f64>().unwrap_or(0.0);
        if expires > 0.0 && expires <= now {
            continue;
        }
        let name = fields[5].trim();
        let value = fields[6].trim_end_matches('\r');
        if !valid_name(name) || !valid_value(value) {
            continue;
        }
        upsert(
            &mut cookies,
            Cookie {
                domain,
                path: path.to_owned(),
                secure: fields[3].trim().eq_ignore_ascii_case("TRUE"),
                expires,
                name: name.to_owned(),
                value: value.to_owned(),
            },
        );
    }
    cookies
}

/// The `Cookie` header for youtube.com from `cookies`, when it has a signed-in session
/// (`SAPISID` or `__Secure-1PAPISID`). A wider `.youtube.com` cookie wins over a
/// host-only one with the same name.
fn youtube_header(cookies: &[Cookie]) -> Option<String> {
    let mut chosen: Vec<&Cookie> = Vec::new();
    let now = crate::unix_secs() as f64;
    for cookie in cookies {
        if !in_site(&cookie.domain, "youtube.com") || cookie.path != "/" || !live(cookie, now) {
            continue;
        }
        match chosen.iter_mut().find(|c| c.name == cookie.name) {
            Some(old) if cookie.domain.starts_with('.') || !old.domain.starts_with('.') => *old = cookie,
            Some(_) => {}
            None => chosen.push(cookie),
        }
    }
    let signed_in = chosen
        .iter()
        .any(|c| matches!(c.name.as_str(), "SAPISID" | "__Secure-1PAPISID") && !c.value.is_empty());
    signed_in.then(|| chosen.iter().map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; "))
}

fn has_google_login(cookies: &[Cookie]) -> bool {
    cookies
        .iter()
        .any(|c| is_google_domain(&c.domain) && matches!(c.name.as_str(), "SAPISID" | "__Secure-1PAPISID") && !c.value.is_empty())
}

/// Run Google's passive YouTube sign-in bounce with the browser's Google cookies,
/// storing the youtube.com cookies its answers set.
async fn bootstrap(client: &reqwest::Client, cookies: &mut Vec<Cookie>) -> anyhow::Result<()> {
    let mut url = url::Url::parse(BOOTSTRAP_URL)?;
    for _ in 0..10 {
        let mut req = client
            .get(url.clone())
            .header("User-Agent", crate::webmusic::UA)
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8");
        if let Some(header) = header_for_url(cookies, &url) {
            req = req.header("Cookie", header);
        }
        let res = req.send().await?;
        let status = res.status();
        let next = res
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|location| url.join(location).ok());
        let now = crate::unix_secs() as f64;
        for value in res.headers().get_all(reqwest::header::SET_COOKIE) {
            if let Ok(value) = value.to_str() {
                apply_set_cookie(cookies, &url, value, now);
            }
        }
        // accounts.youtube.com's answer already set YouTube's cookies.
        if youtube_header(cookies).is_some() {
            return Ok(());
        }
        if !status.is_redirection() {
            break;
        }
        let Some(next) = next else { break };
        let host = next.host_str().unwrap_or_default().to_ascii_lowercase();
        if next.scheme() != "https" || !(in_site(&host, "google.com") || in_site(&host, "youtube.com")) {
            break;
        }
        url = next;
    }
    Ok(())
}

/// The `Cookie` header for `url`, with the usual host, path and secure rules.
fn header_for_url(cookies: &[Cookie], url: &url::Url) -> Option<String> {
    let host = url.host_str()?;
    let path = url.path();
    let https = url.scheme() == "https";
    let now = crate::unix_secs() as f64;
    let mut selected: Vec<&Cookie> = cookies
        .iter()
        .filter(|c| live(c, now) && domain_matches_host(host, &c.domain) && path_matches(path, &c.path) && (!c.secure || https))
        .collect();
    selected.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    let mut seen: Vec<&str> = Vec::new();
    let mut parts = Vec::new();
    for cookie in selected {
        if seen.contains(&cookie.name.as_str()) {
            continue;
        }
        seen.push(cookie.name.as_str());
        parts.push(format!("{}={}", cookie.name, cookie.value));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

fn apply_set_cookie(cookies: &mut Vec<Cookie>, url: &url::Url, raw: &str, now: f64) {
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else { return };
    let mut parts = raw.split(';');
    let Some((name, value)) = parts.next().and_then(|kv| kv.split_once('=')) else { return };
    let (name, value) = (name.trim(), value.trim());
    if !valid_name(name) {
        return;
    }
    let mut domain = host.clone();
    let mut path = default_path(url);
    let mut secure = false;
    let mut expires = 0.0;
    let mut max_age = None;
    let mut expired = false;
    for attr in parts {
        let attr = attr.trim();
        if attr.eq_ignore_ascii_case("secure") {
            secure = true;
            continue;
        }
        let Some((key, val)) = attr.split_once('=') else { continue };
        let (key, val) = (key.trim(), val.trim());
        if key.eq_ignore_ascii_case("domain") {
            let d = val.trim_start_matches('.').to_ascii_lowercase();
            if d.is_empty() || !domain_matches_host(&host, &format!(".{d}")) {
                // A cookie for an unrelated domain is refused, as browsers do.
                return;
            }
            domain = format!(".{d}");
        } else if key.eq_ignore_ascii_case("path") {
            if val.starts_with('/') {
                path = val.to_owned();
            }
        } else if key.eq_ignore_ascii_case("secure") {
            secure = true;
        } else if key.eq_ignore_ascii_case("max-age") {
            max_age = val.parse::<i64>().ok();
        } else if key.eq_ignore_ascii_case("expires") {
            expired = date_in_past(val, now as u64);
        }
    }
    if !is_google_or_youtube(&domain) || value.is_empty() || max_age.is_some_and(|seconds| seconds <= 0) || expired {
        cookies.retain(|c| !(c.name == name && c.domain == domain && c.path == path));
        return;
    }
    if !valid_value(value) {
        return;
    }
    if let Some(seconds) = max_age {
        expires = now + seconds as f64;
    }
    upsert(
        cookies,
        Cookie { domain, path, secure, expires, name: name.to_owned(), value: value.to_owned() },
    );
}

fn live(cookie: &Cookie, now: f64) -> bool {
    cookie.expires == 0.0 || cookie.expires > now
}

fn upsert(cookies: &mut Vec<Cookie>, cookie: Cookie) {
    if let Some(existing) = cookies.iter_mut().find(|c| c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path) {
        *existing = cookie;
    } else {
        cookies.push(cookie);
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(|c: char| c.is_control() || matches!(c, ';' | '=' | ' ' | '\t' | ','))
}

fn valid_value(value: &str) -> bool {
    !value.is_empty() && !value.contains(|c: char| c.is_control() || c == ';')
}

fn is_google_or_youtube(domain: &str) -> bool {
    is_google_domain(domain) || in_site(domain, "youtube.com")
}

fn is_google_domain(domain: &str) -> bool {
    let domain = domain.trim_start_matches('.');
    domain == "google.com" || domain.ends_with(".google.com") || domain.starts_with("google.com.") || domain.contains(".google.com.")
}

fn in_site(domain: &str, site: &str) -> bool {
    let domain = domain.trim_start_matches('.').trim_end_matches('.').to_ascii_lowercase();
    domain == site || domain.ends_with(&format!(".{site}"))
}

fn domain_matches_host(host: &str, cookie_domain: &str) -> bool {
    let host = host.trim_end_matches('.');
    let cookie_domain = cookie_domain.trim_end_matches('.');
    if host.eq_ignore_ascii_case(cookie_domain) {
        return true;
    }
    cookie_domain
        .strip_prefix('.')
        .is_some_and(|domain| host.len() > domain.len() && host.ends_with(domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn path_matches(request: &str, cookie: &str) -> bool {
    cookie == "/" || request == cookie || (request.starts_with(cookie) && request.as_bytes().get(cookie.len()) == Some(&b'/'))
}

fn default_path(url: &url::Url) -> String {
    let path = url.path();
    match path.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(at) => path[..at].to_owned(),
    }
}

/// HTTP dates ("Thu, 01 Jan 1970 00:00:00 GMT"): enough of it to see an expired one.
fn date_in_past(value: &str, now: u64) -> bool {
    let year = value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|word| word.len() == 4 && word.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|word| word.parse::<u64>().ok());
    year.is_some_and(|year| year < 1970 + now / 31_556_952)
}

fn installed_candidates() -> Vec<Candidate> {
    let mut found = Vec::new();
    for root in chromium_roots() {
        chromium_candidates(&root, &mut found);
    }
    for root in firefox_roots() {
        firefox_candidates(&root, &mut found);
    }
    #[cfg(target_os = "macos")]
    safari_candidates(&mut found);
    let mut seen = HashSet::new();
    found.retain(|c| seen.insert((c.browser, c.profile.clone())));
    found.sort_by(|a, b| b.seen.cmp(&a.seen).then_with(|| a.browser.cmp(b.browser)).then_with(|| a.profile.cmp(&b.profile)));
    found
}

fn chromium_candidates(root: &ChromiumRoot, out: &mut Vec<Candidate>) {
    if !root.dir.is_dir() {
        return;
    }
    if !root.profiles {
        if let Some(db) = newest_db(&[root.dir.join("Network/Cookies"), root.dir.join("Cookies")]) {
            let files = sidecars(&db);
            if has_session(&files) {
                out.push(Candidate { browser: root.browser, profile: None, seen: newest_mtime(&files) });
            }
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(&root.dir) else { return };
    for entry in entries.flatten() {
        let dir = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !dir.is_dir() || matches!(name.as_ref(), "Guest Profile" | "System Profile") {
            continue;
        }
        let Some(db) = newest_db(&[dir.join("Network/Cookies"), dir.join("Cookies")]) else { continue };
        let files = sidecars(&db);
        if !has_session(&files) {
            continue;
        }
        out.push(Candidate { browser: root.browser, profile: Some(dir), seen: newest_mtime(&files) });
    }
}

fn firefox_candidates(root: &Path, out: &mut Vec<Candidate>) {
    let mut dirs = Vec::new();
    let mut consider = |dir: PathBuf| {
        if dir.join("cookies.sqlite").is_file() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    consider(root.to_path_buf());
    for base in [root.to_path_buf(), root.join("Profiles")] {
        let Ok(entries) = std::fs::read_dir(&base) else { continue };
        for entry in entries.flatten() {
            let dir = entry.path();
            if dir.is_dir() {
                consider(dir);
            }
        }
    }
    for dir in dirs {
        let files = sidecars(&dir.join("cookies.sqlite"));
        if has_session(&files) {
            out.push(Candidate { browser: "firefox", profile: Some(dir), seen: newest_mtime(&files) });
        }
    }
}

#[cfg(target_os = "macos")]
fn safari_candidates(out: &mut Vec<Candidate>) {
    let Some(home) = home_dir() else { return };
    for path in [
        home.join("Library/Cookies/Cookies.binarycookies"),
        home.join("Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies"),
    ] {
        if path.is_file() && has_session(std::slice::from_ref(&path)) {
            out.push(Candidate { browser: "safari", profile: Some(path.clone()), seen: newest_mtime(&[path]) });
        }
    }
}

fn newest_db(files: &[PathBuf]) -> Option<PathBuf> {
    files.iter().filter(|f| f.is_file()).max_by_key(|f| mtime(f)).cloned()
}

fn mtime(path: &Path) -> SystemTime {
    std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH)
}

fn newest_mtime(files: &[PathBuf]) -> SystemTime {
    files.iter().map(|f| mtime(f)).max().unwrap_or(UNIX_EPOCH)
}

/// A SQLite cookie database and the files its recent writes may still be in.
fn sidecars(db: &Path) -> Vec<PathBuf> {
    let mut files = vec![db.to_path_buf()];
    for suffix in ["-wal", "-journal"] {
        let mut name = db.as_os_str().to_os_string();
        name.push(suffix);
        let path = PathBuf::from(name);
        if path.is_file() {
            files.push(path);
        }
    }
    files
}

/// Whether the cookie store mentions Google or YouTube sign-in cookies. Cookie names
/// and domains are plain text in all three stores, so this is read without decrypting
/// anything and without asking the browser or the keychain.
fn has_session(files: &[PathBuf]) -> bool {
    let mut site = false;
    let mut auth = false;
    for path in files {
        scan_file(path, &mut site, &mut auth);
        if site && auth {
            return true;
        }
    }
    false
}

fn scan_file(path: &Path, site: &mut bool, auth: &mut bool) {
    const AUTH: &[&[u8]] = &[b"SAPISID", b"__Secure-1PAPISID", b"__Secure-3PAPISID"];
    const SITES: &[&[u8]] = &[b"google.com", b"youtube.com"];
    let Ok(mut file) = std::fs::File::open(path) else { return };
    let mut carry = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let Ok(n) = file.read(&mut buf) else { return };
        if n == 0 {
            return;
        }
        let mut data = Vec::with_capacity(carry.len() + n);
        data.extend_from_slice(&carry);
        data.extend_from_slice(&buf[..n]);
        if !*site && SITES.iter().any(|needle| data.windows(needle.len()).any(|w| w == *needle)) {
            *site = true;
        }
        if !*auth && AUTH.iter().any(|needle| data.windows(needle.len()).any(|w| w == *needle)) {
            *auth = true;
        }
        if *site && *auth {
            return;
        }
        let keep = data.len().min(24);
        carry.clear();
        carry.extend_from_slice(&data[data.len() - keep..]);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

#[cfg(target_os = "macos")]
fn chromium_roots() -> Vec<ChromiumRoot> {
    let Some(home) = home_dir() else { return Vec::new() };
    let support = home.join("Library/Application Support");
    [
        ("chrome", "Google/Chrome", true),
        ("chromium", "Chromium", true),
        ("brave", "BraveSoftware/Brave-Browser", true),
        ("edge", "Microsoft Edge", true),
        ("vivaldi", "Vivaldi", true),
        ("opera", "com.operasoftware.Opera", false),
        ("whale", "Naver/Whale", true),
    ]
    .into_iter()
    .map(|(browser, dir, profiles)| ChromiumRoot { browser, dir: support.join(dir), profiles })
    .collect()
}

#[cfg(windows)]
fn chromium_roots() -> Vec<ChromiumRoot> {
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut roots = Vec::new();
    if let Some(local) = local {
        for (browser, dir) in [
            ("chrome", "Google/Chrome/User Data"),
            ("chromium", "Chromium/User Data"),
            ("brave", "BraveSoftware/Brave-Browser/User Data"),
            ("edge", "Microsoft/Edge/User Data"),
            ("vivaldi", "Vivaldi/User Data"),
            ("whale", "Naver/Naver Whale/User Data"),
        ] {
            roots.push(ChromiumRoot { browser, dir: local.join(dir), profiles: true });
        }
    }
    if let Some(roaming) = roaming {
        roots.push(ChromiumRoot { browser: "opera", dir: roaming.join("Opera Software/Opera Stable"), profiles: false });
    }
    roots
}

#[cfg(target_os = "linux")]
fn chromium_roots() -> Vec<ChromiumRoot> {
    let Some(home) = home_dir() else { return Vec::new() };
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let mut roots: Vec<ChromiumRoot> = [
        ("brave", "BraveSoftware/Brave-Browser"),
        ("chrome", "google-chrome"),
        ("chromium", "chromium"),
        ("edge", "microsoft-edge"),
        ("vivaldi", "vivaldi"),
        ("whale", "naver-whale"),
    ]
    .into_iter()
    .map(|(browser, dir)| ChromiumRoot { browser, dir: config.join(dir), profiles: true })
    .collect();
    roots.push(ChromiumRoot { browser: "opera", dir: config.join("opera"), profiles: false });
    // Flatpak and Snap installs keep their profile outside ~/.config.
    for (browser, dir) in [
        ("chrome", ".var/app/com.google.Chrome/config/google-chrome"),
        ("chromium", ".var/app/org.chromium.Chromium/config/chromium"),
        ("brave", ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser"),
        ("edge", ".var/app/com.microsoft.Edge/config/microsoft-edge"),
        ("vivaldi", ".var/app/com.vivaldi.Vivaldi/config/vivaldi"),
        ("chromium", "snap/chromium/common/chromium"),
        ("brave", "snap/brave/current/.config/BraveSoftware/Brave-Browser"),
    ] {
        roots.push(ChromiumRoot { browser, dir: home.join(dir), profiles: true });
    }
    roots
}

#[cfg(target_os = "macos")]
fn firefox_roots() -> Vec<PathBuf> {
    home_dir().map(|home| vec![home.join("Library/Application Support/Firefox/Profiles")]).unwrap_or_default()
}

#[cfg(windows)]
fn firefox_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(app) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        roots.push(PathBuf::from(app).join("Mozilla/Firefox/Profiles"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        roots.push(PathBuf::from(local).join("Packages/Mozilla.Firefox_n80bbvh6b1yt2/LocalCache/Roaming/Mozilla/Firefox/Profiles"));
    }
    roots
}

#[cfg(target_os = "linux")]
fn firefox_roots() -> Vec<PathBuf> {
    let Some(home) = home_dir() else { return Vec::new() };
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    vec![
        config.join("mozilla/firefox"),
        home.join(".mozilla/firefox"),
        home.join(".var/app/org.mozilla.firefox/config/mozilla/firefox"),
        home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
        home.join("snap/firefox/common/.mozilla/firefox"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("groova-browser-cookies-{name}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn youtube_header_keeps_only_live_youtube_cookies() {
        let now = crate::unix_secs();
        let future = now + 3600;
        let past = now.saturating_sub(3600);
        let jar = format!(
            "# Netscape HTTP Cookie File\n\
            #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t{future}\tSAPISID\tsecret-sapisid\n\
            .youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsession-id\n\
            .youtube.com\tTRUE\t/\tTRUE\t{past}\tOLD\tstale\n\
            .youtube.com\tTRUE\t/\tTRUE\t{past}\tEXPIRED\tstale\n\
            accounts.google.com\tTRUE\t/\tTRUE\t{future}\tLSID\tgoogle-only\n\
            .notyoutube.com\tTRUE\t/\tTRUE\t{future}\tOTHER\tnot-for-youtube\n\
            www.youtube.com\tFALSE\t/\tFALSE\t{future}\tPREF\tf1=50000000\n"
        );
        let header = youtube_header(&parse_jar(&jar)).unwrap();
        assert_eq!(header, "SAPISID=secret-sapisid; SID=session-id; PREF=f1=50000000");
        assert!(!header.contains("stale"));
        assert!(!header.contains("google-only"));
    }

    #[test]
    fn youtube_header_needs_a_signed_in_cookie() {
        let jar = ".youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsession-id\n";
        assert_eq!(youtube_header(&parse_jar(jar)), None);
        let jar = ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\t\n";
        assert_eq!(youtube_header(&parse_jar(jar)), None);
        // Google cookies alone don't make a YouTube session until the bounce sets one.
        let jar = ".google.com\tTRUE\t/\tTRUE\t0\tSAPISID\tgoogle-sapisid\n";
        let cookies = parse_jar(jar);
        assert_eq!(youtube_header(&cookies), None);
        assert!(has_google_login(&cookies));
    }

    #[test]
    fn wider_youtube_cookie_wins_over_host_only_one() {
        let jar = "www.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\thost-only\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\twide\n";
        assert_eq!(youtube_header(&parse_jar(jar)).unwrap(), "SAPISID=wide");
        let reversed = ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\twide\nwww.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\thost-only\n";
        assert_eq!(youtube_header(&parse_jar(reversed)).unwrap(), "SAPISID=wide");
    }

    #[test]
    fn set_cookie_replaces_and_deletes_youtube_cookies() {
        let now = 1_700_000_000.0;
        let url = url::Url::parse("https://accounts.youtube.com/accounts/SetSID").unwrap();
        let mut cookies = parse_jar(".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\told\n");
        apply_set_cookie(&mut cookies, &url, "SAPISID=fresh; Domain=.youtube.com; Path=/; Secure; HttpOnly", now);
        assert_eq!(youtube_header(&cookies).unwrap(), "SAPISID=fresh");
        // An expired cookie and a cookie for another site are left out.
        apply_set_cookie(&mut cookies, &url, "OTHER=1; Domain=.example.com; Path=/", now);
        apply_set_cookie(&mut cookies, &url, "OLD=1; Domain=.youtube.com; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT", now);
        assert!(!cookies.iter().any(|c| c.name == "OTHER" || c.name == "OLD"));
        apply_set_cookie(&mut cookies, &url, "SAPISID=; Domain=.youtube.com; Path=/", now);
        assert_eq!(youtube_header(&cookies), None);
    }

    #[test]
    fn header_for_url_follows_host_path_and_secure_rules() {
        let mut cookies = parse_jar(
            ".google.com\tTRUE\t/\tTRUE\t0\tSAPISID\twide\n\
            accounts.google.com\tFALSE\t/\tTRUE\t0\tLSID\thost-only\n\
            .google.com\tTRUE\t/accounts\tTRUE\t0\tPATH\tpath-only\n\
            .youtube.com\tTRUE\t/\tFALSE\t0\tSID\tplain\n",
        );
        cookies.push(Cookie { domain: ".google.com".into(), path: "/".into(), secure: true, expires: 0.0, name: "SECURE".into(), value: "yes".into() });
        let https = url::Url::parse("https://accounts.google.com/accounts/SetSID").unwrap();
        let header = header_for_url(&cookies, &https).unwrap();
        for part in ["LSID=host-only", "PATH=path-only", "SECURE=yes", "SAPISID=wide"] {
            assert!(header.contains(part), "{header}");
        }
        assert!(!header.split(';').any(|p| p.trim().starts_with("SID=")) && !header.contains("plain"));
        let http = url::Url::parse("http://accounts.google.com/").unwrap();
        let header = header_for_url(&cookies, &http).unwrap_or_default();
        assert!(!header.contains("SECURE=yes"));
        assert!(!header.contains("PATH=path-only"));
    }

    #[test]
    fn chromium_profiles_are_scanned_for_session_cookies() {
        let dir = scratch("discover-chromium");
        let root = ChromiumRoot { browser: "chrome", dir: dir.clone(), profiles: true };
        for (profile, content) in [
            ("Default", b"host\x00.youtube.com\x00SAPISID\x00value".as_slice()),
            ("Profile 1", b"host\x00.other.example\x00SAPISID\x00value".as_slice()),
            ("Guest Profile", b"host\x00.youtube.com\x00SAPISID\x00value".as_slice()),
        ] {
            let dir = dir.join(profile).join("Network");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("Cookies"), content).unwrap();
        }
        let mut out = Vec::new();
        chromium_candidates(&root, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].profile.as_deref(), Some(dir.join("Default").as_path()));
    }

    #[test]
    fn firefox_profiles_are_scanned_for_session_cookies() {
        let dir = scratch("discover-firefox");
        let root = dir.join("Profiles");
        for (profile, content) in [
            ("abc.default-release", b"sqlite\x00cookies.sqlite\x00.youtube.com\x00__Secure-1PAPISID\x00value".as_slice()),
            ("xyz.default", b"sqlite\x00cookies.sqlite\x00.other.example\x00SID\x00value".as_slice()),
        ] {
            let profile_dir = root.join(profile);
            std::fs::create_dir_all(&profile_dir).unwrap();
            std::fs::write(profile_dir.join("cookies.sqlite"), content).unwrap();
        }
        let mut out = Vec::new();
        firefox_candidates(&root, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].browser, "firefox");
        assert_eq!(out[0].profile.as_deref(), Some(root.join("abc.default-release").as_path()));
    }

    #[cfg(unix)]
    #[test]
    fn export_cookies_uses_the_private_jar_and_removes_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("jar");
        let bin = dir.join("fake-yt-dlp");
        let script = r#"#!/bin/sh
jar=""
spec=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --cookies) shift; jar="$1" ;;
    --cookies-from-browser) shift; spec="$1" ;;
  esac
  shift
done
test -n "$jar" || exit 2
case "$spec" in
  firefox:*) printf '.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tfrom-firefox\n' > "$jar" ;;
esac
exit 1
"#;
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let cookies = export_cookies(&bin, &dir, "firefox:/tmp/ff").unwrap();
        assert_eq!(youtube_header(&cookies).unwrap(), "SAPISID=from-firefox");
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("cookies-browser-")));
        let empty = export_cookies(&bin, &dir, "chrome:/tmp/chrome").unwrap();
        assert!(empty.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
