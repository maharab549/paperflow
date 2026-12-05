//! Embeds the upstream LaTeX templates + example into the binary and sets the exe icon.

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
    let upstream = manifest.join("..").join("upstream");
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
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "PaperOrchestra Studio");
        res.set("ProductName", "PaperOrchestra Studio");
        res.set("LegalCopyright", "Pipeline (c) Google LLC, Apache-2.0");
        res.compile().expect("resource compile");
    }
}
