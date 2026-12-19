//! Portable releases produced by .github/workflows/party.yml. Releases on develop
//! are prereleases until promoted to stable, and the release can precede its ZIPs.

use std::fs::{self, File};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use serde_json::Value;

pub(super) fn platform(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("windows-x64"),
        ("macos", "aarch64") => Some("macos-apple-silicon"),
        ("macos", "x86_64") => Some("macos-intel"),
        _ => None,
    }
}

/// Only canonical X.Y.Z tags belong to this channel. Don't apply the old
/// project's special 2.0.x ordering, or its nightly-to-stable downgrade rule.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.');
    let mut next = || {
        let s = parts.next()?;
        let n = s.parse::<u64>().ok()?;
        (n.to_string() == s).then_some(n)
    };
    let out = [next()?, next()?, next()?];
    parts.next().is_none().then_some(out)
}

pub(super) fn newer(version: &str, current: &str) -> bool {
    matches!((numbers(version), numbers(current)), (Some(v), Some(c)) if v > c)
}

pub(super) fn name(version: &str, platform: &str) -> String {
    format!("Groova-{version}-{platform}.zip")
}

/// Stable only takes releases promoted on GitHub; nightly also takes prereleases.
/// Both channels require a published release and a complete ZIP for this platform.
pub(super) fn pick(feed: Value, platform: &str, nightly: bool) -> Option<Value> {
    let list = match feed {
        Value::Array(list) => list,
        one => vec![one],
    };
    list.into_iter()
        .filter_map(|release| {
            if release["draft"] != false || release["published_at"].as_str()?.is_empty() {
                return None;
            }
            if release["prerelease"].as_bool()? && !nightly {
                return None;
            }
            let version = release["tag_name"].as_str()?.strip_prefix("groova-")?;
            let key = numbers(version)?;
            let want = name(version, platform);
            let asset = release["assets"].as_array()?.iter().find(|a| a["name"] == want)?;
            (asset["state"] == "uploaded" && asset["size"].as_u64()? > 0).then_some((key, release))
        })
        .max_by_key(|(key, _)| *key)
        .map(|(_, r)| r)
}

pub(super) fn validate(asset: &Value, tag: &str, want: &str) -> Result<()> {
    let expected = format!("{}/download/{tag}/{want}", super::RELEASES);
    ensure!(asset["browser_download_url"] == expected, "unexpected download URL for {want}");
    ensure!(asset["size"].as_u64().is_some_and(|s| (1..=256 * 1024 * 1024).contains(&s)), "invalid size for {want}");
    ensure!(super::asset_sha256(asset).is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())), "missing or invalid SHA-256 for {want}");
    Ok(())
}

/// Never extract a path supplied by the ZIP. Only the executable or the signed
/// bundle is replaced; data, portable settings and sibling files stay untouched.
fn extract<R: Read + Seek>(archive: &mut zip::ZipArchive<R>, root: &Path, relative: &str) -> Result<PathBuf> {
    let mut entry = archive.by_name(&format!("Groova/{relative}"))?;
    let size = entry.size();
    ensure!(entry.is_file() && (1..=512 * 1024 * 1024).contains(&size), "invalid entry: {relative}");
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap())?;
    let mut out = File::create_new(&path)?;
    ensure!(std::io::copy(&mut entry.by_ref().take(size + 1), &mut out)? == size, "incomplete entry: {relative}");
    Ok(path)
}

pub(super) fn unpack(zip: &Path, dir: &Path, platform: &str) -> Result<PathBuf> {
    let mut archive = zip::ZipArchive::new(File::open(zip)?)?;
    fs::create_dir(dir)?;
    if platform == "windows-x64" {
        let exe = extract(&mut archive, dir, "Groova.exe")?;
        let mut magic = [0; 2];
        File::open(&exe)?.read_exact(&mut magic)?;
        ensure!(&magic == b"MZ", "invalid Groova.exe");
        return Ok(exe);
    }
    let exe = extract(&mut archive, dir, "Groova.app/Contents/MacOS/Groova")?;
    extract(&mut archive, dir, "Groova.app/Contents/Info.plist")?;
    extract(&mut archive, dir, "Groova.app/Contents/Resources/Groova.icns")?;
    extract(&mut archive, dir, "Groova.app/Contents/Resources/portable.txt")?;
    if platform == "macos-apple-silicon" {
        extract(&mut archive, dir, "Groova.app/Contents/_CodeSignature/CodeResources")?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(target_os = "macos")]
    {
        let arch = if platform == "macos-apple-silicon" { "arm64" } else { "x86_64" };
        let mut header = [0; 8];
        File::open(&exe)?.read_exact(&mut header)?;
        let cpu = if arch == "arm64" { 0x0100000c } else { 0x01000007 };
        ensure!(header[..4] == [0xcf, 0xfa, 0xed, 0xfe] && u32::from_le_bytes(header[4..].try_into()?) == cpu, "expected a {arch} Mach-O");
        if arch == "arm64" {
            let status = std::process::Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(dir.join("Groova.app")).status()?;
            ensure!(status.success(), "invalid Groova.app signature");
        }
    }
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn release(version: &str, platform: &str, prerelease: bool) -> Value {
        let file = name(version, platform);
        json!({
            "tag_name": format!("groova-{version}"), "draft": false, "prerelease": prerelease,
            "published_at": "2026-12-15T12:00:00Z",
            "assets": [{ "name": file, "size": 64, "state": "uploaded",
                "digest": format!("sha256:{}", "ab".repeat(32)),
                "browser_download_url": format!("{}/download/groova-{version}/{file}", super::super::RELEASES) }]
        })
    }

    #[test]
    fn only_our_published_versions_with_the_matching_zip() {
        let platform = "windows-x64";
        let good = release("0.10.0", platform, false);
        let mut feed = vec![good.clone(), release("0.9.9", platform, false), release("1.0.0", "macos-intel", false)];
        for tag in ["v9.0.0", "party-0.4.2-5", "groova-1.0.0-rc.1", "groova-1.0.0.1", "groova-01.0.0", "groova-1.0.0/../x"] {
            let mut other = release(tag.strip_prefix("groova-").unwrap_or(tag), platform, false);
            other["tag_name"] = json!(tag);
            feed.push(other);
        }
        let mut draft = release("1.0.0", platform, false);
        draft["draft"] = json!(true);
        let mut uploading = release("2.0.0", platform, false);
        uploading["assets"][0]["state"] = json!("starter");
        let mut missing_flag = release("3.0.0", platform, false);
        missing_flag.as_object_mut().unwrap().remove("prerelease");
        feed.extend([draft, uploading, missing_flag]);
        for nightly in [false, true] {
            assert_eq!(pick(json!(feed), platform, nightly), Some(good.clone()));
        }
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("2.0.0", "1.9.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.2.0", "0.3.0"));
        assert!(!newer("0.2.0", "invalid"));
    }

    #[test]
    fn stable_and_nightly_follow_github_promotion_without_downgrading() {
        for platform in ["windows-x64", "macos-apple-silicon", "macos-intel"] {
            let stable = release("0.9.0", platform, false);
            let beta = release("0.10.0", platform, true);
            let feed = json!([beta.clone(), stable.clone()]);
            assert_eq!(pick(feed.clone(), platform, false), Some(stable.clone()));
            assert_eq!(pick(feed.clone(), platform, true), Some(beta.clone()));
            assert!(newer("0.10.0", "0.9.0"));
            // Switching back to stable leaves an installed prerelease in place.
            assert!(!newer("0.9.0", "0.10.0"));
            assert!(pick(json!([beta.clone()]), platform, false).is_none());
            assert_eq!(pick(beta.clone(), platform, true), Some(beta.clone()));
            assert!(pick(beta.clone(), platform, false).is_none());

            // Promotion changes GitHub's flag, not the version or the ZIP.
            let mut promoted = beta.clone();
            promoted["prerelease"] = json!(false);
            let feed = json!([stable, promoted.clone()]);
            assert_eq!(pick(feed.clone(), platform, false), Some(promoted.clone()));
            assert_eq!(pick(feed, platform, true), Some(promoted));
            assert!(!newer("0.10.0", "0.10.0"));
        }
    }

    #[test]
    fn nightly_uses_stable_when_its_newer_than_a_prerelease() {
        let platform = "macos-intel";
        let stable = release("0.11.0", platform, false);
        let beta = release("0.10.0", platform, true);
        assert_eq!(pick(json!([beta, stable.clone()]), platform, true), Some(stable));
    }

    #[test]
    fn all_three_packages_require_an_official_url_and_digest() {
        for (os, arch, expected) in [("windows", "x86_64", "windows-x64"), ("macos", "x86_64", "macos-intel"), ("macos", "aarch64", "macos-apple-silicon")] {
            assert_eq!(platform(os, arch), Some(expected));
            let release = release("0.2.0", expected, true);
            let mut asset = release["assets"][0].clone();
            let check = |a: &Value| validate(a, "groova-0.2.0", &format!("Groova-0.2.0-{expected}.zip"));
            check(&asset).unwrap();
            asset["browser_download_url"] = json!("https://example.org/Groova.zip");
            assert!(check(&asset).is_err());
            asset = release["assets"][0].clone();
            for digest in [Value::Null, json!("sha256:abc"), json!(format!("sha256:{}", "zz".repeat(32)))] {
                asset["digest"] = digest;
                assert!(check(&asset).is_err());
            }
        }
        assert_eq!(platform("windows", "aarch64"), None);
        assert_eq!(platform("linux", "x86_64"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_replaces_only_the_executable_and_recovers_from_a_missing_update() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(dir.join("data")).unwrap();
        let exe = dir.join("Groova.exe");
        let new = dir.join("new.exe");
        fs::write(&exe, b"old").unwrap();
        fs::write(dir.join("portable.txt"), b"portable").unwrap();
        fs::write(dir.join("data/app.ron"), b"profile").unwrap();
        assert!(!super::super::swap_exe(&new, &exe, false));
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        fs::write(&new, b"new").unwrap();
        assert!(super::super::swap_exe(&new, &exe, false));
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(dir.join("portable.txt")).unwrap(), b"portable");
        assert_eq!(fs::read(dir.join("data/app.ron")).unwrap(), b"profile");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_windows_executable_is_staged_and_incomplete_bundles_fail() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let file = dir.join("release.zip");
        let mut writer = zip::ZipWriter::new(File::create(&file).unwrap());
        for path in ["Groova/Groova.exe", "Groova/data/app.ron", "Groova/portable.txt", "../escaped", "Groova/Groova.app/Contents/MacOS/Groova"] {
            writer.start_file(path, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(b"MZtest").unwrap();
        }
        writer.finish().unwrap();
        let staged = dir.join("staged");
        let exe = unpack(&file, &staged, "windows-x64").unwrap();
        assert_eq!(exe, staged.join("Groova.exe"));
        assert_eq!(fs::read(exe).unwrap(), b"MZtest");
        assert_eq!(fs::read_dir(&staged).unwrap().count(), 1);
        assert!(!dir.join("escaped").exists());
        assert!(unpack(&file, &dir.join("mac"), "macos-intel").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
