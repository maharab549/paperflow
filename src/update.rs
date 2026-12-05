//! Self-update from GitHub, on Windows, Linux and macOS.
//!
//! `latest.json` (in the repo and attached to each Release) looks like:
//! ```json
//! { "version": "1.1.0",
//!   "url": "…/PaperFlow.exe", "sha256": "…", "size": 123,           // Windows (kept for v1.0.x clients)
//!   "assets": { "linux-x86_64": { "url": "…", "sha256": "…", "size": 123 }, … },
//!   "notes": "…" }
//! ```
//! When a newer version has a build for this platform, the app downloads it, checks its
//! SHA-256, renames the running binary to `<name>.old` (allowed on all three OSes) and
//! moves the new file into its place. Leftovers are removed on the next start.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const REPO: &str = "maharab549/paperflow";

pub fn manifest_url() -> String {
    format!("https://raw.githubusercontent.com/{REPO}/main/latest.json")
}

pub fn repo_url() -> String {
    format!("https://github.com/{REPO}")
}

#[derive(Deserialize, Clone, Debug)]
pub struct Manifest {
    pub version: String,
    /// Windows build (top-level for compatibility with v1.0.x clients).
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub notes: String,
    /// Builds per platform key (see `platform::platform_key`).
    #[serde(default)]
    pub assets: std::collections::BTreeMap<String, Asset>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
}

impl Manifest {
    /// The build for the platform this binary runs on, if published.
    pub fn asset(&self) -> Option<Asset> {
        if let Some(a) = self.assets.get(&crate::platform::platform_key()) {
            return Some(a.clone());
        }
        (cfg!(windows) && !self.url.is_empty()).then(|| Asset { url: self.url.clone(), sha256: self.sha256.clone(), size: self.size })
    }
}

/// Release file name for this platform.
pub fn asset_file_name() -> String {
    if cfg!(windows) { "PaperFlow.exe".into() } else { format!("PaperFlow-{}", crate::platform::platform_key()) }
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn parse(v: &str) -> [u64; 3] {
    let mut out = [0u64; 3];
    for (i, part) in v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).take(3).enumerate() {
        out[i] = part.parse().unwrap_or(0);
    }
    out
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    parse(remote) > parse(local)
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("PaperFlow-updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .build()
        .map_err(|e| e.to_string())
}

fn get_manifest(url: &str) -> Result<Manifest, String> {
    let r = client()?.get(url).timeout(Duration::from_secs(20)).send().map_err(|e| format!("Could not reach GitHub: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Update server returned {}", r.status()));
    }
    let m: Manifest = r.json().map_err(|e| format!("Invalid update manifest: {e}"))?;
    if parse(&m.version) == [0, 0, 0] {
        return Err("Invalid update manifest".into());
    }
    Ok(m)
}

/// Returns the manifest if a newer version is published.
/// Tries the repo file first, then the copy attached to the latest GitHub Release.
pub fn check() -> Result<Option<Manifest>, String> {
    let urls = [format!("{}?t={}", manifest_url(), crate::runs::now_secs() as u64), format!("https://github.com/{REPO}/releases/latest/download/latest.json")];
    let mut best: Option<Manifest> = None;
    let mut last_err = String::new();
    for url in &urls {
        match get_manifest(url) {
            // either source may be a few minutes behind; take the newest one
            // a manifest without a build for this OS (e.g. CI still running) is skipped
            Ok(m) if m.asset().is_some_and(|a| a.sha256.trim().len() == 64) => {
                if best.as_ref().is_none_or(|b| is_newer(&m.version, &b.version)) {
                    best = Some(m);
                }
            }
            Ok(_) => {}
            Err(e) => last_err = e,
        }
    }
    if best.is_none() && last_err.is_empty() {
        return Ok(None); // reachable, but nothing published for this platform yet
    }
    match best {
        Some(m) => Ok(is_newer(&m.version, current()).then_some(m)),
        None => Err(last_err),
    }
}

/// `PaperFlow.exe` + `old` → `PaperFlow.exe.old` (same names v1.0.x used on Windows).
fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".");
    name.push(suffix);
    exe.with_file_name(name)
}

/// Downloads, verifies and swaps in the new exe. `progress` receives 0..=1000.
pub fn install(m: &Manifest, progress: &AtomicU32) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    install_to(m, progress, &exe)
}

/// Download sources for a version, most specific first (deduplicated).
fn download_urls(m: &Manifest, asset: &Asset) -> Vec<String> {
    let v = m.version.trim().trim_start_matches(['v', 'V']);
    let file = asset_file_name();
    let mut urls = vec![asset.url.clone(), format!("https://github.com/{REPO}/releases/download/v{v}/{file}")];
    if cfg!(windows) {
        urls.push(format!("https://raw.githubusercontent.com/{REPO}/v{v}/dist/PaperFlow.exe"));
    }
    let mut seen = std::collections::HashSet::new();
    urls.retain(|u| seen.insert(u.clone()));
    urls
}

/// Streams `url` into `dest`; returns the SHA-256 (hex) and whether it looks like a native executable.
fn download(url: &str, dest: &Path, expected_size: u64, progress: &AtomicU32) -> Result<(String, bool), String> {
    let mut resp = client()?.get(url).send().map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: server returned {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(expected_size).max(1);
    let mut file = std::fs::File::create(dest).map_err(|e| write_hint(&e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    let mut head = Vec::new();
    progress.store(0, Ordering::Relaxed);
    loop {
        let n = resp.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        if head.len() < 4 {
            let take = (4 - head.len()).min(n);
            head.extend_from_slice(&buf[..take]);
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| format!("Could not save the update: {e}"))?;
        done += n as u64;
        progress.store(((done * 999) / total).min(999) as u32, Ordering::Relaxed);
    }
    file.flush().map_err(|e| e.to_string())?;
    file.sync_all().ok();
    let hash: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((hash, is_native_binary(&head)))
}

/// PE (Windows), ELF (Linux) or Mach-O (macOS, incl. universal) header.
fn is_native_binary(head: &[u8]) -> bool {
    head.starts_with(b"MZ")
        || head.starts_with(b"\x7fELF")
        || [[0xcf, 0xfa, 0xed, 0xfe], [0xce, 0xfa, 0xed, 0xfe], [0xca, 0xfe, 0xba, 0xbe]].iter().any(|m| head.starts_with(m))
}

/// Renames with a few retries: antivirus scanners briefly lock freshly written exes.
fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for i in 0..8 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(250 * (i + 1)));
    }
    Err(last.unwrap())
}

/// Replaces `exe` with the published build.
pub fn install_to(m: &Manifest, progress: &AtomicU32, exe: &Path) -> Result<(), String> {
    let exe = exe.to_path_buf();
    let new = sibling(&exe, "new");
    let old = sibling(&exe, "old");
    let asset = m.asset().ok_or_else(|| format!("v{} has no build for {} yet.", m.version, crate::platform::os_label()))?;
    let want = asset.sha256.trim().to_ascii_lowercase();

    // try every source, twice each, until one gives the exact published file
    let mut verified = false;
    let mut last_err = String::from("No download source available.");
    'outer: for url in download_urls(m, &asset) {
        for attempt in 0..2 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(2));
            }
            match download(&url, &new, asset.size, progress) {
                Ok((hash, is_exe)) if hash == want && is_exe => {
                    verified = true;
                    break 'outer;
                }
                Ok(_) => {
                    last_err = "The download failed its integrity check. GitHub may still be publishing the update. Try again in a few minutes.".into();
                    break; // same source would return the same bytes; try the next one
                }
                Err(e) => {
                    last_err = e;
                    if last_err.starts_with("Could not replace") {
                        break 'outer; // folder not writable: other sources won't help
                    }
                }
            }
        }
    }
    if !verified {
        let _ = std::fs::remove_file(&new);
        return Err(last_err);
    }

    if old.exists() && std::fs::remove_file(&old).is_err() {
        // a previous .old is still locked (old instance running): park it under a unique name
        let _ = std::fs::rename(&old, sibling(&exe, &format!("{}.old", crate::runs::now_secs() as u64)));
    }
    if let Err(e) = crate::platform::make_executable(&new) {
        let _ = std::fs::remove_file(&new);
        return Err(format!("Could not prepare the update: {e}"));
    }
    if let Err(e) = rename_retry(&exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(write_hint(&e));
    }
    if let Err(e) = rename_retry(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&new);
        return Err(write_hint(&e));
    }
    progress.store(1000, Ordering::Relaxed);
    Ok(())
}

fn write_hint(e: &std::io::Error) -> String {
    if cfg!(windows) {
        format!("Could not replace the app ({e}). Move PaperFlow.exe to a folder you own (Desktop, Documents or Downloads) and try again.")
    } else {
        format!("Could not replace the app ({e}). Move PaperFlow to a folder you own (for example ~/.local/bin or ~/Applications) and try again.")
    }
}

/// Removes leftovers from a previous update. Runs in the background and retries,
/// because the previous instance may still be closing when the new one starts.
pub fn cleanup() {
    let Ok(exe) = std::env::current_exe() else { return };
    std::thread::spawn(move || {
        let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for _ in 0..10 {
            let mut left = 0;
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.starts_with(&stem) && (name.ends_with(".old") || name.ends_with(".new")) && std::fs::remove_file(e.path()).is_err() {
                        left += 1;
                    }
                }
            }
            if left == 0 {
                break;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

/// Starts the (updated) exe as a new process.
pub fn relaunch() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_names_match_v1_0() {
        assert_eq!(sibling(Path::new("C:/x/PaperFlow.exe"), "old"), Path::new("C:/x/PaperFlow.exe.old"));
        assert_eq!(sibling(Path::new("/opt/paperflow"), "new"), Path::new("/opt/paperflow.new"));
    }

    #[test]
    fn manifest_assets() {
        let m: Manifest = serde_json::from_str(r#"{"version":"1.1.0","url":"w","sha256":"a","assets":{"linux-x86_64":{"url":"l","sha256":"b"}}}"#).unwrap();
        let a = m.asset();
        if cfg!(windows) {
            assert_eq!(a.unwrap().url, "w");
        } else if crate::platform::platform_key() == "linux-x86_64" {
            assert_eq!(a.unwrap().url, "l");
        }
        // v1.0.x manifests (no "assets") still parse
        let old: Manifest = serde_json::from_str(r#"{"version":"1.0.1","url":"u","sha256":"s"}"#).unwrap();
        assert!(old.assets.is_empty());
    }

    #[test]
    fn binary_headers() {
        assert!(is_native_binary(b"MZ\x90\x00"));
        assert!(is_native_binary(b"\x7fELF"));
        assert!(is_native_binary(&[0xcf, 0xfa, 0xed, 0xfe]));
        assert!(!is_native_binary(b"<htm"));
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("v2.0.0", "1.9.9"));
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
    }

    /// Live check against GitHub: downloads the published exe over a dummy file.
    /// Run with `cargo test --release -- --ignored live_update`.
    #[test]
    #[ignore]
    fn live_update() {
        let url = manifest_url();
        let m: Manifest = client().unwrap().get(url).send().unwrap().json().unwrap();
        let dir = std::env::temp_dir().join("paperflow_update_test");
        let _ = std::fs::create_dir_all(&dir);
        let exe = dir.join(asset_file_name());
        std::fs::write(&exe, b"old build").unwrap();
        let progress = AtomicU32::new(0);
        install_to(&m, &progress, &exe).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 1000);
        assert!(std::fs::metadata(&exe).unwrap().len() > 1_000_000);
        assert_eq!(std::fs::read(sibling(&exe, "old")).unwrap(), b"old build");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
