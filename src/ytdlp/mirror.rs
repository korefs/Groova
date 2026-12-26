//! On-demand yt-dlp distribution. Use public GitHub release assets directly,
//! independent of the GitHub REST API quota. The mirror never supplies a key.

use super::{ASSET, BIN, MAX_AGE, install};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use pgp::composed::{Deserializable, DetachedSignature, SignedPublicKey};
use reqwest::Client;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GITHUB: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const MIRROR: &str = "https://cdn.groova.cc/yt-dlp";
const RETRY_MISSING: Duration = Duration::from_secs(5 * 60);
const RETRY_INSTALLED: Duration = Duration::from_secs(24 * 3600);
const METADATA_LIMIT: usize = 32 * 1024;
const BINARY_LIMIT: usize = 100 * 1024 * 1024;

pub(super) fn fresh(path: &Path, age: Duration) -> bool {
    path.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|d| d < age)
}

pub(super) async fn ensure(http: &Client, dir: &Path) -> Result<PathBuf> {
    ensure_from(http, dir, GITHUB, MIRROR).await
}

async fn ensure_from(http: &Client, dir: &Path, github: &str, mirror: &str) -> Result<PathBuf> {
    // Sign-in and playback can ask together. Check the files after acquiring
    // the lock so waiters see both successful installs and failed attempts.
    static CHECK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = CHECK.lock().await;
    let bin = dir.join(BIN);
    if fresh(&bin, MAX_AGE) {
        return Ok(bin);
    }
    let installed = bin.is_file();
    let retry = dir.join("yt-dlp.retry");
    if fresh(&retry, if installed { RETRY_INSTALLED } else { RETRY_MISSING }) {
        ensure!(installed, "{}", crate::tr!("backend-ytdlp-retry"));
        return Ok(bin);
    }

    match refresh(http, &bin, installed, github, mirror).await {
        Ok(()) => {
            let _ = std::fs::remove_file(retry);
        }
        Err(err) => {
            // No server response, URL, or credentials in the retry marker.
            log::warn!("couldn't refresh yt-dlp: {err:#}");
            let _ = crate::cache::write_atomic(&retry, b"");
            ensure!(installed, "{}", crate::tr!("backend-ytdlp-retry"));
        }
    }
    Ok(bin)
}

async fn get(http: &Client, url: &str, limit: usize) -> Result<Vec<u8>> {
    let seconds = if limit == BINARY_LIMIT { 120 } else { 12 };
    // GitHub can redirect to a temporary signed download URL.
    let mut response = http
        .get(url)
        .timeout(Duration::from_secs(seconds))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
        ensure!(chunk.len() <= limit - bytes.len(), "yt-dlp response too large");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(serde::Deserialize)]
struct Manifest {
    sums: String,
    signature: String,
}

impl Manifest {
    fn digest(&self, asset: &str) -> Result<String> {
        let (key, _) = SignedPublicKey::from_string(include_str!("yt-dlp.asc"))?;
        let bytes = STANDARD.decode(&self.signature)?;
        let sig = DetachedSignature::from_bytes(bytes.as_slice())?;
        ensure!(sig.signature.typ() == Some(pgp::packet::SignatureType::Binary), "invalid checksum signature type");
        ensure!(sig.signature.hash_alg() == Some(pgp::crypto::hash::HashAlgorithm::Sha512), "unexpected checksum signature hash");
        sig.verify(&key, self.sums.as_bytes())?;
        // Reject signed releases older than the one shipped with these checks.
        let signed = sig.signature.created().context("undated yt-dlp signature")?.as_secs();
        ensure!(signed >= 1_797_120_954, "yt-dlp release predates 2026.12.12");
        let digest = self.sums.lines().find_map(|line| {
            let (hash, file) = line.split_once("  ")?;
            (file == asset && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
        });
        digest.context("missing yt-dlp checksum")
    }
}

async fn github_manifest(http: &Client, github: &str) -> Result<Manifest> {
    let sums = format!("{github}/SHA2-256SUMS");
    let sig = format!("{sums}.sig");
    let (sums, signature) = tokio::try_join!(get(http, &sums, METADATA_LIMIT), get(http, &sig, METADATA_LIMIT))?;
    Ok(Manifest { sums: String::from_utf8(sums)?, signature: STANDARD.encode(signature) })
}

async fn refresh(http: &Client, bin: &Path, installed: bool, github: &str, mirror: &str) -> Result<()> {
    let (manifest, primary) = match github_manifest(http, github).await {
        Ok(manifest) => (manifest, true),
        // A failed update can wait. Only a first install needs a mirror lookup.
        Err(e) if installed => return Err(e),
        Err(e) => {
            log::info!("yt-dlp release unavailable on GitHub, checking the mirror: {e:#}");
            let bytes = get(http, &format!("{mirror}/latest.json"), METADATA_LIMIT).await?;
            (serde_json::from_slice(&bytes)?, false)
        }
    };
    let digest = manifest.digest(ASSET)?;
    if installed {
        let path = bin.to_owned();
        if tokio::task::spawn_blocking(move || crate::update::file_sha256(&path)).await?? == digest {
            crate::cache::touch(bin);
            return Ok(());
        }
    }
    // With a signed GitHub digest, a failed transfer needs only one immutable
    // object. Never replace the expected digest with a different mirror version.
    let fallback = format!("{mirror}/{digest}.bin");
    let bytes = if primary {
        match get(http, &format!("{github}/{ASSET}"), BINARY_LIMIT).await {
            Ok(bytes) => bytes,
            Err(e) if installed => return Err(e),
            Err(_) => get(http, &fallback, BINARY_LIMIT).await?,
        }
    } else {
        get(http, &fallback, BINARY_LIMIT).await?
    };
    let path = bin.to_owned();
    tokio::task::spawn_blocking(move || install(&path, &bytes, &digest)).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    // Upstream 2026.12.12, including the original detached signature.
    const FIXTURE: &[u8] = include_bytes!("manifest-test.json");

    fn manifest() -> Manifest {
        serde_json::from_slice(FIXTURE).unwrap()
    }

    #[test]
    fn signed_release_covers_each_platform_and_rejects_changes() {
        let mut m = manifest();
        for name in ["yt-dlp.exe", "yt-dlp_arm64.exe", "yt-dlp_linux", "yt-dlp_macos"] {
            assert_eq!(m.digest(name).unwrap().len(), 64);
        }
        assert!(m.digest("yt-dlp_unknown").is_err());
        m.sums.push(' ');
        assert!(m.digest(ASSET).is_err());
        let mut m = manifest();
        m.signature.clear();
        assert!(m.digest(ASSET).is_err());
    }

    struct Server {
        github: String,
        mirror: String,
        dir: PathBuf,
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl Server {
        async fn new(available: bool, corrupt_binary: bool) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let dir = std::env::temp_dir().join(format!("groova-mirror-{}-{}", std::process::id(), addr.port()));
            fs::create_dir(&dir).unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let seen = requests.clone();
            let mirror_file = dir.join("test-binary");
            tokio::spawn(async move {
                let m = manifest();
                while let Ok((mut conn, _)) = listener.accept().await {
                    let mut line = String::new();
                    let _ = BufReader::new(&mut conn).read_line(&mut line).await;
                    let Some(path) = line.split_whitespace().nth(1) else { continue };
                    seen.lock().unwrap().push(path.to_owned());
                    let body = match path {
                        "/github/SHA2-256SUMS" if available => m.sums.as_bytes().to_vec(),
                        "/github/SHA2-256SUMS.sig" if available => STANDARD.decode(&m.signature).unwrap(),
                        "/mirror/latest.json" => FIXTURE.to_vec(),
                        _ if path.starts_with("/mirror/") => fs::read(&mirror_file).unwrap_or_default(),
                        _ if corrupt_binary => b"corrupt".to_vec(),
                        _ => vec![],
                    };
                    let status = if body.is_empty() { "429 Too Many Requests" } else { "200 OK" };
                    let headers = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = conn.write_all(headers.as_bytes()).await;
                    let _ = conn.write_all(&body).await;
                }
            });
            Self { github: format!("http://{addr}/github"), mirror: format!("http://{addr}/mirror"), dir, requests }
        }

        async fn check(&self) -> Result<PathBuf> {
            ensure_from(&Client::builder().no_proxy().build()?, &self.dir, &self.github, &self.mirror).await
        }
    }

    #[tokio::test]
    #[ignore = "downloads the public production mirror's binary without running it"]
    async fn install_from_production_mirror_after_github_rate_limit() {
        let s = Server::new(false, false).await;
        let http = Client::builder().no_proxy().user_agent(crate::APP_NAME).build().unwrap();
        let bin = ensure_from(&http, &s.dir, &s.github, MIRROR).await.unwrap();
        assert!(s.requests.lock().unwrap().iter().any(|p| p.starts_with("/github/")));
        assert!(fresh(&bin, MAX_AGE));
        assert!(!s.dir.join("yt-dlp.retry").exists());
        // A second call must work with both sources offline.
        assert_eq!(ensure_from(&http, &s.dir, "", "").await.unwrap(), bin);
    }

    #[tokio::test]
    #[ignore = "downloads a public release binary without running it"]
    async fn install_from_github_and_recover_from_a_local_mirror() {
        let s = Server::new(false, false).await;
        let http = Client::builder().user_agent(crate::APP_NAME).build().unwrap();
        let bin = ensure_from(&http, &s.dir, GITHUB, &s.mirror).await.unwrap();
        assert!(s.requests.lock().unwrap().is_empty());
        let digest = manifest().digest(ASSET).unwrap();
        // Keep the offline mirror aligned with the signed test fixture as
        // new versions come out on GitHub.
        if crate::update::file_sha256(&bin).unwrap() != digest {
            let url = format!("https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/{ASSET}");
            let bytes = get(&http, &url, BINARY_LIMIT).await.unwrap();
            fs::write(&bin, bytes).unwrap();
        }
        fs::rename(&bin, s.dir.join("test-binary")).unwrap();
        let restored = s.check().await.unwrap();
        assert_eq!(crate::update::file_sha256(&restored).unwrap(), digest);
        let count = s.requests.lock().unwrap().len();
        assert_eq!(s.check().await.unwrap(), restored);
        assert_eq!(s.requests.lock().unwrap().len(), count);
    }

    #[tokio::test]
    async fn simultaneous_misses_share_one_mirror_attempt_and_back_off() {
        let s = Server::new(false, false).await;
        let (a, b) = tokio::join!(s.check(), s.check());
        assert!(a.is_err() && b.is_err());
        assert!(s.check().await.is_err());
        let requests = s.requests.lock().unwrap();
        assert!(requests[0].starts_with("/github/"));
        let fallback: Vec<_> = requests.iter().filter(|p| p.starts_with("/mirror/")).cloned().collect();
        assert_eq!(fallback, ["/mirror/latest.json".to_string(), format!("/mirror/{}.bin", manifest().digest(ASSET).unwrap())]);
    }

    #[tokio::test]
    async fn only_the_binary_falls_back_when_github_provided_the_digest() {
        let s = Server::new(true, false).await;
        assert!(s.check().await.is_err());
        let requests = s.requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[2], format!("/github/{ASSET}"));
        assert_eq!(requests[3], format!("/mirror/{}.bin", manifest().digest(ASSET).unwrap()));
    }

    #[tokio::test]
    async fn corrupted_download_is_never_installed_or_retried_via_mirror() {
        let s = Server::new(true, true).await;
        assert!(s.check().await.is_err());
        assert!(!s.dir.join(BIN).exists());
        assert_eq!(s.requests.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn installed_copy_avoids_the_mirror_even_during_an_outage() {
        let s = Server::new(false, false).await;
        let bin = s.dir.join(BIN);
        fs::write(&bin, b"local").unwrap();
        assert_eq!(s.check().await.unwrap(), bin);
        assert!(s.requests.lock().unwrap().is_empty());
        fs::File::options().write(true).open(&bin).unwrap().set_modified(std::time::SystemTime::now() - MAX_AGE).unwrap();
        assert_eq!(s.check().await.unwrap(), bin);
        // The other half of try_join! may still arrive at the server after
        // cancellation. Give a possible retry a distinct URL of its own.
        let retry = format!("{}/retry", s.github);
        let http = Client::builder().no_proxy().build().unwrap();
        assert_eq!(ensure_from(&http, &s.dir, &retry, &s.mirror).await.unwrap(), bin);
        let requests = s.requests.lock().unwrap();
        assert!(!requests.is_empty() && requests.iter().all(|p| p.starts_with("/github/SHA2-256SUMS")));
        assert_eq!(fs::read(bin).unwrap(), b"local");
    }
}
