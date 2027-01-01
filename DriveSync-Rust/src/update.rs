//! Looks for a newer DriveSync on GitHub and installs it. Only ever when someone asks for it.
use crate::win::CREATE_NO_WINDOW;
use serde::Deserialize;
use std::fs;
use std::io::Read;
use std::os::windows::{fs::OpenOptionsExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

const LATEST: &str = "https://api.github.com/repos/dikshantchitara/DriveSync/releases/latest";
/// The setup must come from here.
const DOWNLOADS: &str = "https://github.com/dikshantchitara/DriveSync/releases/download/";
const SETUP: &str = "DriveSync-Setup.exe";
/// Nothing larger is fetched.
const MOST: u64 = 400_000_000;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Newer {
    pub version: String,
    pub size: u64,
    url: String,
    /// SHA-256 of the setup.
    digest: String,
}

/// The numbers of "v1.2.3".
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// The newest version, if it is newer than this one.
pub fn check() -> Result<Option<Newer>, String> {
    let out = curl(&["--max-time", "20", "--max-filesize", "5000000", LATEST]).output().map_err(no_curl)?;
    explain(out.status.code())?;
    newer(&out.stdout, env!("CARGO_PKG_VERSION"))
}

fn newer(answer: &[u8], than: &str) -> Result<Option<Newer>, String> {
    let release: Release = serde_json::from_slice(answer).map_err(|_| "GitHub sent an answer that cannot be read.")?;
    let found = numbers(&release.tag_name).ok_or("GitHub names a version that cannot be read.")?;
    if Some(found) <= numbers(than) {
        return Ok(None);
    }
    let version = release.tag_name.trim_start_matches('v').to_owned();
    let unusable = || format!("Version {version} cannot be installed from here yet. Try again later.");
    let setup = release.assets.into_iter().find(|a| a.name == SETUP).ok_or_else(unusable)?;
    let digest = setup.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).filter(|d| d.len() == 64).ok_or_else(unusable)?.to_lowercase();
    if !setup.browser_download_url.starts_with(DOWNLOADS) || !(1..MOST).contains(&setup.size) {
        return Err(unusable());
    }
    Ok(Some(Newer { version, size: setup.size, url: setup.browser_download_url, digest }))
}

/// Fetches the setup. `progress` gets percent.
pub fn fetch(new: &Newer, progress: impl Fn(u64)) -> Result<PathBuf, String> {
    let folder = std::env::temp_dir().join("drivesync-update");
    let setup = folder.join(SETUP);
    let _ = fs::remove_file(&setup);
    fs::create_dir_all(&folder).map_err(|e| format!("Cannot save the download. {e}"))?;
    let (most, place) = (new.size.to_string(), setup.to_string_lossy());
    let mut running = curl(&["--max-time", "3600", "--max-filesize", &most, "--output", &place, &new.url]).spawn().map_err(no_curl)?;
    let status = loop {
        if let Some(status) = running.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        progress(fs::metadata(&setup).map_or(0, |m| m.len() * 100 / new.size));
        std::thread::sleep(Duration::from_millis(250));
    };
    explain(status.code())?;
    Ok(setup)
}

/// Starts the setup. An installed app is replaced without questions: the setup closes it and opens
/// the new one. For a copy that was never installed, the setup asks where to put it.
pub fn start(setup: &Path, new: &Newer, installed: bool) -> Result<(), String> {
    // While this is open nobody can change the file, so what runs is what was checked.
    let mut file = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(setup).map_err(|e| format!("Cannot open the download. {e}"))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| format!("Cannot read the download. {e}"))?;
    if bytes.len() as u64 != new.size || sha256(&bytes) != new.digest {
        drop(file);
        let _ = fs::remove_file(setup);
        return Err("The download is damaged, so it was not used. Try again.".into());
    }
    let arguments: &[&str] = if installed { &["/S", "/RUN"] } else { &[] };
    Command::new(setup).args(arguments).spawn().map(drop).map_err(|e| format!("The setup does not start. {e}"))
}

fn sha256(bytes: &[u8]) -> String {
    let mut sum = [0u8; 32];
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, bytes.as_ptr(), bytes.len() as u32, sum.as_mut_ptr(), 32)
    };
    if status != 0 {
        return String::new();
    }
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// The curl that is part of Windows since 2018, so the app needs no encryption code of its own.
fn curl(arguments: &[&str]) -> Command {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut curl = Command::new(Path::new(&windows).join(r"System32\curl.exe"));
    // -q comes first, and ignores a settings file of curl.
    curl.args(["-q", "--silent", "--fail", "--location", "--proto", "=https", "--connect-timeout", "15", "--ssl-revoke-best-effort"]);
    curl.args(arguments).creation_flags(CREATE_NO_WINDOW);
    curl
}

fn no_curl(e: std::io::Error) -> String {
    format!("Windows cannot start curl. {e}")
}

fn explain(code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0) => Ok(()),
        // An answer, but not the file: most often too many questions from one network in an hour.
        Some(22) => Err("GitHub does not answer right now. Try again in an hour.".into()),
        _ => Err("Cannot reach GitHub. Check the internet connection.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, url: &str, digest: &str) -> Vec<u8> {
        serde_json::json!({ "tag_name": tag, "assets": [
            { "name": "DriveSync.exe", "size": 1, "digest": null, "browser_download_url": "" },
            { "name": SETUP, "size": 5, "digest": digest, "browser_download_url": url },
        ]})
        .to_string()
        .into_bytes()
    }

    #[test]
    fn only_newer_and_complete_releases_count() {
        let (url, sum) = (format!("{DOWNLOADS}v9/{SETUP}"), format!("sha256:{}", "a".repeat(64)));
        let check = |tag: &str, than| newer(&release(tag, &url, &sum), than);
        assert_eq!(check("v0.10.0", "0.9.9").unwrap().unwrap().version, "0.10.0");
        assert_eq!(check("v0.9.9", "0.9.9"), Ok(None));
        assert_eq!(check("v0.9.8", "0.9.9"), Ok(None));
        assert!(check("next", "0.9.9").is_err());
        assert!(newer(&release("v1.0.0", "https://example.com/a.exe", &sum), "0.9.9").is_err());
        assert!(newer(&release("v1.0.0", &url, "md5:1"), "0.9.9").is_err());
        assert!(newer(br#"{ "tag_name": "v1.0.0" }"#, "0.9.9").is_err());
        assert!(newer(b"<html>", "0.9.9").is_err());
    }

    #[test]
    fn a_changed_download_is_deleted_and_not_started() {
        let setup = std::env::temp_dir().join(format!("drivesync-update-{}.exe", std::process::id()));
        fs::write(&setup, "wrong").unwrap();
        let new = Newer { version: "9.0.0".into(), size: 5, url: String::new(), digest: sha256(b"right") };
        assert!(start(&setup, &new, true).unwrap_err().contains("damaged"));
        assert!(!setup.exists());
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    #[ignore = "fetches the published setup from GitHub"]
    fn the_published_setup_can_be_fetched() {
        let out = curl(&[LATEST]).output().unwrap();
        let new = newer(&out.stdout, "0.0.1").unwrap().unwrap();
        let setup = fetch(&new, |percent| println!("{percent}%")).unwrap();
        assert_eq!(sha256(&fs::read(setup).unwrap()), new.digest);
    }
}
