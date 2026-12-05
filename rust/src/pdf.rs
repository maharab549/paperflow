//! PDF text extraction / rendering (PDFium, embedded in the exe) and LaTeX compilation.
//! Port of utils/pdf_utils.py.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use image::{Rgb, RgbImage, RgbaImage};
use pdfium_render::prelude::*;


static PDFIUM_DLL: &[u8] = include_bytes!("../../third_party/pdfium_dl/bin/pdfium.dll");

type Job = Box<dyn FnOnce(Result<&Pdfium, &str>) + Send>;

fn worker() -> &'static Mutex<mpsc::Sender<Job>> {
    static TX: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("pdfium".into())
            .spawn(move || {
                let pdfium = init_pdfium();
                for job in rx {
                    match &pdfium {
                        Ok(p) => job(Ok(p)),
                        Err(e) => job(Err(e.as_str())),
                    }
                }
            })
            .expect("pdfium thread");
        Mutex::new(tx)
    })
}

fn init_pdfium() -> std::result::Result<Pdfium, String> {
    let dir = crate::util::appdata_dir().join("bin");
    let path = dir.join(format!("pdfium-{}.dll", PDFIUM_DLL.len()));
    if std::fs::metadata(&path).map(|m| m.len() as usize != PDFIUM_DLL.len()).unwrap_or(true) {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!("pdfium-{}.tmp", std::process::id()));
        std::fs::write(&tmp, PDFIUM_DLL).map_err(|e| e.to_string())?;
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp); // another process won the race
        }
    }
    let bindings = Pdfium::bind_to_library(&path).map_err(|e| format!("PDFium load failed: {e}"))?;
    Ok(Pdfium::new(bindings))
}

/// Run `f` on the PDFium thread and wait for the result.
fn with_pdfium<R: Send + 'static>(f: impl FnOnce(&Pdfium) -> Result<R> + Send + 'static) -> Result<R> {
    let (tx, rx) = mpsc::channel();
    let job: Job = Box::new(move |p| {
        let r = match p {
            Ok(p) => f(p),
            Err(e) => Err(anyhow!(e.to_string())),
        };
        let _ = tx.send(r);
    });
    worker().lock().unwrap().send(job).map_err(|_| anyhow!("pdfium worker stopped"))?;
    rx.recv().map_err(|_| anyhow!("pdfium worker crashed"))?
}

fn doc_text(doc: &PdfDocument) -> String {
    let mut text = String::new();
    for page in doc.pages().iter() {
        if let Ok(t) = page.text() {
            text.push_str(&t.all());
            text.push('\n');
        }
    }
    text
}

/// Port of load_paper(): full text, error when shorter than `min_size`.
pub fn load_paper(path: &Path) -> Result<String> {
    let p = path.to_path_buf();
    let text = with_pdfium(move |pdf| {
        let doc = pdf.load_pdf_from_file(&p, None)?;
        Ok(doc_text(&doc))
    })?;
    if text.len() < 100 {
        bail!("Text too short");
    }
    Ok(text)
}

pub fn text_from_bytes(data: &[u8]) -> Result<String> {
    let bytes = data.to_vec();
    with_pdfium(move |pdf| {
        let doc = pdf.load_pdf_from_byte_vec(bytes, None)?;
        Ok(doc_text(&doc))
    })
}

pub fn page_count(path: &Path) -> Result<usize> {
    let p = path.to_path_buf();
    with_pdfium(move |pdf| Ok(pdf.load_pdf_from_file(&p, None)?.pages().len() as usize))
}

/// Render up to `max_pages` pages, each scaled to `width` pixels wide.
pub fn render_pages(path: &Path, width: i32, max_pages: usize) -> Result<Vec<RgbaImage>> {
    let p = path.to_path_buf();
    with_pdfium(move |pdf| {
        let doc = pdf.load_pdf_from_file(&p, None)?;
        let cfg = PdfRenderConfig::new().set_target_width(width);
        let mut out = Vec::new();
        for page in doc.pages().iter().take(max_pages) {
            out.push(page.render_with_config(&cfg)?.as_image()?.to_rgba8());
        }
        Ok(out)
    })
}

/// Port of pdf_to_grid_images(): 2x2 grids of pages rendered at `scale`.
pub fn pdf_to_grid_images(pdf_path: &Path, output_dir: &Path, scale: f32) -> Result<Vec<PathBuf>> {
    let p = pdf_path.to_path_buf();
    let pages: Vec<RgbImage> = with_pdfium(move |pdf| {
        let doc = pdf.load_pdf_from_file(&p, None)?;
        let cfg = PdfRenderConfig::new().scale_page_by_factor(scale);
        let mut v = Vec::new();
        for page in doc.pages().iter() {
            v.push(page.render_with_config(&cfg)?.as_image()?.to_rgb8());
        }
        Ok(v)
    })?;
    std::fs::create_dir_all(output_dir)?;
    let mut paths = Vec::new();
    for (gi, chunk) in pages.chunks(4).enumerate() {
        let w = chunk.iter().map(|i| i.width()).max().unwrap_or(1);
        let h = chunk.iter().map(|i| i.height()).max().unwrap_or(1);
        let mut grid = RgbImage::from_pixel(w * 2, h * 2, Rgb([255, 255, 255]));
        for (k, img) in chunk.iter().enumerate() {
            let (x, y) = ((k as u32 % 2) * w, (k as u32 / 2) * h);
            image::imageops::replace(&mut grid, img, x as i64, y as i64);
        }
        let path = output_dir.join(format!("grid_{}.png", gi + 1));
        grid.save(&path)?;
        paths.push(path);
    }
    Ok(paths)
}

// ---------------------------------------------------------------------------
// LaTeX
// ---------------------------------------------------------------------------
pub fn find_latex_bin(custom: &str) -> Option<PathBuf> {
    let has = |d: &Path| d.join("pdflatex.exe").is_file() && d.join("bibtex.exe").is_file();
    if !custom.trim().is_empty() && has(Path::new(custom.trim())) {
        return Some(PathBuf::from(custom.trim()));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            if has(&d) {
                return Some(d);
            }
        }
    }
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let mut cands = vec![
        PathBuf::from(&local).join(r"Programs\MiKTeX\miktex\bin\x64"),
        PathBuf::from(&pf).join(r"MiKTeX\miktex\bin\x64"),
    ];
    for root in [PathBuf::from(r"C:\texlive"), PathBuf::from(&local).join("texlive")] {
        if let Ok(rd) = std::fs::read_dir(&root) {
            let mut years: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            years.sort();
            for y in years.iter().rev() {
                for arch in ["windows", "win64", "win32"] {
                    cands.push(y.join("bin").join(arch));
                }
            }
        }
    }
    cands.into_iter().find(|c| has(c))
}

fn run_with_timeout(mut cmd: Command, timeout: Duration, log_file: &Path) -> std::result::Result<i32, String> {
    use std::os::windows::process::CommandExt;
    let f = std::fs::File::create(log_file).map_err(|e| e.to_string())?;
    let f2 = f.try_clone().map_err(|e| e.to_string())?;
    cmd.stdin(Stdio::null()).stdout(Stdio::from(f)).stderr(Stdio::from(f2)).creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Ok(st.code().unwrap_or(-1)),
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("TIMEOUT after {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Port of compile_latex(): pdflatex, bibtex, pdflatex, pdflatex; moves <name>.pdf to `pdf_file`.
pub fn compile_latex(cwd: &Path, pdf_file: &Path, texname: &str) {
    let latex_dir = find_latex_bin(&std::env::var("PO_LATEX_BIN").unwrap_or_default());
    if let Err(report) = compile_latex_in(cwd, pdf_file, texname, latex_dir) {
        log!("{report}");
    }
}

/// Same as [`compile_latex`] but with an explicit TeX bin folder; returns the failure report instead of logging it.
pub fn compile_latex_in(cwd: &Path, pdf_file: &Path, texname: &str, latex_dir: Option<PathBuf>) -> std::result::Result<(), String> {
    let source_pdf = cwd.join(format!("{texname}.pdf"));
    let _ = std::fs::remove_file(&source_pdf);
    let exe = |name: &str| latex_dir.as_ref().map(|d| d.join(format!("{name}.exe"))).unwrap_or_else(|| PathBuf::from(name));
    // generous timeout: MiKTeX may install missing packages on first use
    let timeout = Duration::from_secs(180);
    let steps: Vec<(PathBuf, Vec<String>)> = vec![
        (exe("pdflatex"), vec!["-interaction=nonstopmode".into(), format!("{texname}.tex")]),
        (exe("bibtex"), vec![texname.into()]),
        (exe("pdflatex"), vec!["-interaction=nonstopmode".into(), format!("{texname}.tex")]),
        (exe("pdflatex"), vec!["-interaction=nonstopmode".into(), format!("{texname}.tex")]),
    ];
    let mut logs: Vec<(String, std::result::Result<i32, String>, PathBuf)> = Vec::new();
    for (i, (prog, args)) in steps.iter().enumerate() {
        let mut cmd = Command::new(prog);
        cmd.args(args).current_dir(cwd);
        for v in ["TEXINPUTS", "TEXMFHOME", "TEXMF", "TEXMFVAR", "TEXMFCONFIG"] {
            cmd.env_remove(v);
        }
        let lf = cwd.join(format!(".compile_{texname}_{i}.txt"));
        let r = run_with_timeout(cmd, timeout, &lf);
        logs.push((format!("{} {}", prog.file_name().unwrap_or_default().to_string_lossy(), args.join(" ")), r, lf));
    }
    let timed_out = logs.iter().any(|(_, r, _)| matches!(r, Err(e) if e.starts_with("TIMEOUT")));
    let mut result = Ok(());
    if source_pdf.exists() && !timed_out {
        if std::fs::rename(&source_pdf, pdf_file).is_err() && std::fs::copy(&source_pdf, pdf_file).is_err() {
            result = Err(format!("Error moving generated PDF to {}", pdf_file.display()));
        }
    } else {
        let mut report = String::from("\n❌ PDF Generation Failed (No PDF file produced)");
        for (cmd, r, lf) in &logs {
            match r {
                Err(e) => report += &format!("\n---> Ran: {cmd}\nSYSTEM ERROR: {e}"),
                Ok(code) => {
                    let out = crate::util::read_to_string(lf);
                    // last lines carry the actual LaTeX error
                    let tail: Vec<&str> = out.lines().rev().take(25).collect();
                    let tail: Vec<&str> = tail.into_iter().rev().collect();
                    report += &format!("\n---> Ran: {cmd} (exit {code})\n{}", tail.join("\n"));
                }
            }
        }
        result = Err(report);
    }
    for (_, _, lf) in &logs {
        let _ = std::fs::remove_file(lf);
    }
    result
}
