//! Embeds the upstream LaTeX templates + example into the binary and, on Windows, sets the exe icon.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let upstream = manifest.join("upstream");
    let pdfium = manifest.join("third_party").join("pdfium_dl");
    if !upstream.join("templates").is_dir() || !pdfium.is_dir() {
        panic!(
            r"

Build dependencies are missing. Run the fetch script first:
    Windows:        scripts\fetch-deps.ps1   (or build.bat)
    Linux / macOS:  ./scripts/fetch-deps.sh  (or ./build.sh)
"
        );
    }
    let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (sub, prefix) in [("templates", "templates"), ("frontend/examples", "examples")] {
        let root = upstream.join(sub);
        println!("cargo:rerun-if-changed={}", root.display());
        let mut files = Vec::new();
        walk(&root, &mut files);
        for f in files {
            let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let abs = std::fs::canonicalize(&f).unwrap();
            let abs = abs.to_string_lossy().trim_start_matches(r"\\?\").to_string();
            writeln!(code, "    (\"{prefix}/{rel}\", include_bytes!(r\"{abs}\")),").unwrap();
        }
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("assets_gen.rs");
    std::fs::write(out, code).unwrap();

    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    windows_resources();
}

/// Icon + version info for the .exe (Explorer "Details" tab).
#[cfg(windows)]
fn windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "PaperFlow");
        res.set("ProductName", "PaperFlow");
        res.set("LegalCopyright", "Apache-2.0. Pipeline (c) Google LLC");
        res.compile().expect("resource compile");
    }
}
