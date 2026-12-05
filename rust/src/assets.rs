//! Embedded LaTeX templates and the CVPR example, extracted to %APPDATA% on demand.

use std::path::PathBuf;

include!(concat!(env!("OUT_DIR"), "/assets_gen.rs"));

pub static ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// Extracts embedded files once per app version and returns the asset root.
pub fn root() -> PathBuf {
    let dir = crate::util::appdata_dir().join("assets").join(env!("CARGO_PKG_VERSION"));
    let marker = dir.join(".complete");
    if !marker.exists() {
        for (rel, bytes) in FILES {
            let p = dir.join(rel);
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&p, bytes);
        }
        let _ = std::fs::write(&marker, b"ok");
    }
    dir
}

pub fn templates_dir() -> PathBuf {
    root().join("templates")
}

pub fn template_names() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(templates_dir())
        .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

pub fn examples_dir() -> PathBuf {
    root().join("examples")
}
