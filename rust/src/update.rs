//! Self-update from GitHub.
//!
//! The repo holds `latest.json`:
//! `{"version":"1.0.1","url":"https://raw.githubusercontent.com/<repo>/v1.0.1/dist/PaperFlow.exe","sha256":"…","size":123,"notes":"…"}`.
//! When that version is newer than ours, the app downloads the exe, checks its SHA-256,
//! renames the running exe to `*.exe.old` (Windows allows renaming a running exe), and
//! moves the new file into its place. The `.old` file is deleted on the next start.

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
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub notes: String,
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

/// Returns the manifest if a newer version is published.
pub fn check() -> Result<Option<Manifest>, String> {
    let url = format!("{}?t={}", manifest_url(), crate::runs::now_secs() as u64);
    let r = client()?.get(url).timeout(Duration::from_secs(20)).send().map_err(|e| format!("Could not reach GitHub: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Update server returned {}", r.status()));
    }
    let m: Manifest = r.json().map_err(|e| format!("Invalid update manifest: {e}"))?;
    Ok(is_newer(&m.version, current()).then_some(m))
}

fn sibling(exe: &Path, ext: &str) -> PathBuf {
    exe.with_extension(ext)
}

/// Downloads, verifies and swaps in the new exe. `progress` receives 0..=1000.
pub fn install(m: &Manifest, progress: &AtomicU32) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    install_to(m, progress, &exe)
}

/// Replaces `exe` with the published build.
pub fn install_to(m: &Manifest, progress: &AtomicU32, exe: &Path) -> Result<(), String> {
    let exe = exe.to_path_buf();
    let new = sibling(&exe, "exe.new");
    let old = sibling(&exe, "exe.old");

    let mut resp = client()?.get(&m.url).send().map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: server returned {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(m.size).max(1);
    let mut file = std::fs::File::create(&new).map_err(|e| write_hint(&e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    let mut head = Vec::new();
    loop {
        let n = resp.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        if head.len() < 2 {
            head.extend_from_slice(&buf[..n.min(2)]);
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress.store(((done * 1000) / total).min(1000) as u32, Ordering::Relaxed);
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);

    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !got.eq_ignore_ascii_case(m.sha256.trim()) || !head.starts_with(b"MZ") {
        let _ = std::fs::remove_file(&new);
        return Err("The download failed its integrity check. GitHub may still be publishing the update. Try again in a few minutes.".into());
    }

    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| write_hint(&e))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(write_hint(&e));
    }
    progress.store(1000, Ordering::Relaxed);
    Ok(())
}

fn write_hint(e: &std::io::Error) -> String {
    format!("Could not replace the app ({e}). Move PaperFlow.exe to a folder you own (Desktop, Documents or Downloads) and try again.")
}

/// Removes leftovers from a previous update.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(sibling(&exe, "exe.old"));
        let _ = std::fs::remove_file(sibling(&exe, "exe.new"));
    }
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
        let exe = dir.join("PaperFlow.exe");
        std::fs::write(&exe, b"old build").unwrap();
        let progress = AtomicU32::new(0);
        install_to(&m, &progress, &exe).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 1000);
        assert!(std::fs::metadata(&exe).unwrap().len() > 1_000_000);
        assert_eq!(std::fs::read(sibling(&exe, "exe.old")).unwrap(), b"old build");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
