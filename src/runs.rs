//! GUI-side run management: creating run folders, launching the pipeline child,
//! streaming its log, and reading finished runs back.

use eframe::egui;
use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::{Value, json};

use crate::pipeline::RunConfig;
use crate::settings::Settings;
use crate::util::{self, read_json, safe_filename, write_json};

pub const STAGES: [&str; 5] = ["outline", "literature", "plotting", "writing", "refinement"];

pub fn now_secs() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[derive(Clone)]
pub struct Figure {
    pub path: PathBuf,
    pub name: String,
    pub caption: String,
}

pub struct ComposeInput {
    pub title: String,
    pub idea: String,
    pub log: String,
    pub figures: Vec<Figure>,
    pub template_dir: PathBuf,
    pub writer_model: String,
    pub reflection_model: String,
    pub plotting_model: String,
    pub image_model: String,
    pub research_cutoff: String,
    pub use_plotting: bool,
    pub critic_rounds: usize,
}

#[derive(Default)]
pub struct RunState {
    pub lines: Vec<(String, String)>,
    pub stages: HashMap<String, String>,
    pub exit_code: Option<i32>,
    pub ended: Option<f64>,
    pub success: bool,
    pub cancelled: bool,
    pub retries: usize,
    pub hint: String,
    /// model -> (input tokens, output tokens, calls)
    pub usage: BTreeMap<String, (u64, u64, u64)>,
    /// stage -> (started, ended)
    pub stage_times: HashMap<String, (f64, Option<f64>)>,
}

impl RunState {
    pub fn total_tokens(&self) -> (u64, u64, u64) {
        self.usage.values().fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2))
    }

    fn set_stage(&mut self, stage: &str, state: &str) {
        let now = now_secs();
        match state {
            "active" => {
                self.stage_times.entry(stage.to_string()).or_insert((now, None));
            }
            "done" | "failed" | "error" | "cancelled" | "skipped" => {
                if let Some(t) = self.stage_times.get_mut(stage) {
                    t.1.get_or_insert(now);
                }
            }
            _ => {}
        }
        self.stages.insert(stage.to_string(), state.to_string());
    }
}

/// Token usage + stage timings persisted next to each run (usage.json).
pub fn usage_json(st: &RunState) -> Value {
    let models: serde_json::Map<String, Value> = st.usage.iter().map(|(m, (i, o, c))| (m.clone(), json!({"input": i, "output": o, "calls": c}))).collect();
    let stages: serde_json::Map<String, Value> = st.stage_times.iter().map(|(s, (a, b))| (s.clone(), json!({"start": a, "end": b}))).collect();
    json!({"models": models, "stages": stages})
}

pub struct ActiveRun {
    pub run_dir: PathBuf,
    pub title: String,
    pub use_plotting: bool,
    pub started: f64,
    pub state: Arc<Mutex<RunState>>,
    child: Arc<Mutex<Option<Child>>>,
    pid: u32,
}

const HINTS: [(&str, &str); 7] = [
    (r"(?i)API key not valid|API_KEY_INVALID|Incorrect API key|invalid_api_key", "Your API key was rejected. Check it in Settings."),
    (
        r"(?i)RESOURCE_EXHAUSTED|\b429\b|quota exceeded|rate limit",
        "The model provider is rate-limiting you or your quota is used up. Wait a bit or check billing.",
    ),
    (r"(?i)PERMISSION_DENIED|\b403\b", "The key or project doesn't have access to this model. Try another model in Compose."),
    (r"(?i)is not found for API version|model_not_found|models/\S+ is not found|NOT_FOUND", "That model name was not found. Pick another model in Compose."),
    (r"must be set to use .* models", "No key configured for the chosen model provider. Add it in Settings."),
    (
        r"PDF Generation Failed|failed to compile|failed to produce final PDF",
        "LaTeX compilation failed. Make sure a LaTeX distribution (MiKTeX, TeX Live or MacTeX) is installed with the needed packages.",
    ),
    (r"(?i)error sending request|dns error|connection refused|timed out", "Network problem: the app could not reach the model or Semantic Scholar API."),
];

fn initial_stages(use_plotting: bool) -> HashMap<String, String> {
    STAGES.iter().map(|s| (s.to_string(), if *s == "plotting" && !use_plotting { "skipped" } else { "pending" }.to_string())).collect()
}

pub fn start_run(settings: &Settings, input: ComposeInput, repaint: egui::Context) -> Result<ActiveRun> {
    if input.idea.trim().is_empty() || input.log.trim().is_empty() {
        bail!("Both the research idea and the experimental log are required.");
    }
    if !settings.has_llm_key() {
        bail!("Add a model provider API key in Settings first.");
    }
    for (what, model) in [("Writer", &input.writer_model), ("Review", &input.reflection_model), ("Figure planning", &input.plotting_model)] {
        let model = model.trim();
        if !model.is_empty() && !settings.model_ready(model) {
            let p = crate::providers::resolve(model).0;
            bail!("{what} model \"{model}\" uses {}, which has no API key yet. Add it in Settings, or pick another model.", p.name);
        }
    }
    for need in ["template.tex", "guidelines.md"] {
        if !input.template_dir.join(need).exists() {
            bail!("Template folder is missing {need}: {}", input.template_dir.display());
        }
    }
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let slug_re = Regex::new(r"[^A-Za-z0-9]+").unwrap();
    let mut slug = slug_re.replace_all(&input.title, "-").trim_matches('-').chars().take(40).collect::<String>();
    if slug.is_empty() {
        slug = "paper".into();
    }
    let run_dir = PathBuf::from(&settings.output_root).join(format!("{stamp}_{slug}"));
    let materials = run_dir.join("raw_materials");
    let figdir = materials.join("figures");
    std::fs::create_dir_all(&figdir).context("creating run folder")?;
    std::fs::write(materials.join("idea_sparse.md"), input.idea.trim())?;
    std::fs::write(materials.join("experimental_log.md"), input.log.trim())?;
    let mut info = Vec::new();
    for f in &input.figures {
        let mut name = safe_filename(&f.name);
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        let mut k = 1;
        while figdir.join(&name).exists() {
            name = format!("{stem}_{k}{ext}");
            k += 1;
        }
        std::fs::copy(&f.path, figdir.join(&name)).with_context(|| format!("copying figure {}", f.path.display()))?;
        info.push(json!({"name": name, "caption": f.caption}));
    }
    write_json(figdir.join("info.json"), &Value::Array(info))?;

    let cfg = RunConfig {
        title: input.title.clone(),
        run_dir: run_dir.clone(),
        template_dir: input.template_dir.clone(),
        writer_model: input.writer_model.clone(),
        reflection_model: if input.reflection_model.trim().is_empty() { input.writer_model.clone() } else { input.reflection_model.clone() },
        plotting_model: if input.plotting_model.trim().is_empty() { input.writer_model.clone() } else { input.plotting_model.clone() },
        image_model: input.image_model.clone(),
        research_cutoff: if input.research_cutoff.trim().is_empty() { chrono::Local::now().format("%Y-%m").to_string() } else { input.research_cutoff.clone() },
        use_plotting: input.use_plotting,
        critic_rounds: input.critic_rounds,
    };
    let cfg_path = run_dir.join("gui_config.json");
    std::fs::write(&cfg_path, serde_json::to_string_pretty(&cfg)?)?;
    let started = now_secs();
    write_meta(&run_dir, &cfg, "running", started, None, None);

    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("--pipeline").arg(&cfg_path).current_dir(&run_dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    crate::platform::hide_console(&mut cmd);
    crate::platform::own_process_group(&mut cmd);
    for (k, v) in settings.pipeline_env() {
        cmd.env_remove(&k);
        if !v.is_empty() {
            cmd.env(&k, v);
        }
    }
    if let Some(dir) = crate::pdf::find_latex_bin(&settings.latex_bin_dir) {
        cmd.env("PO_LATEX_BIN", &dir);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![dir];
        paths.extend(std::env::split_paths(&path));
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }
    let mut child = cmd.spawn().context("launching pipeline")?;
    let pid = child.id();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut st = RunState { stages: initial_stages(cfg.use_plotting), ..Default::default() };
    st.set_stage("outline", "active");
    let state = Arc::new(Mutex::new(st));
    let child = Arc::new(Mutex::new(Some(child)));
    let secrets = settings.secrets();
    let log_path = run_dir.join("pipeline.log");

    // stderr -> log (rare: panics before the hook is set)
    {
        let state = state.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                state.lock().unwrap().lines.push(("outline".into(), line));
            }
        });
    }
    {
        let (state, child, run_dir, cfg, repaint) = (state.clone(), child.clone(), run_dir.clone(), cfg.clone(), repaint.clone());
        std::thread::spawn(move || {
            let hints: Vec<(Regex, &str)> = HINTS.iter().map(|(p, m)| (Regex::new(p).unwrap(), *m)).collect();
            let mut logf = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).ok();
            let mut reader = std::io::BufReader::new(stdout);
            let mut buf = Vec::new();
            let mut last_paint = std::time::Instant::now();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let mut line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                for s in &secrets {
                    line = line.replace(s.as_str(), &format!("{}…******", &s[..4]));
                }
                let (tag, text) = match line.strip_prefix('\x1e').and_then(|l| l.split_once('\x1f')) {
                    Some((t, x)) => (t.to_string(), x.to_string()),
                    None => ("outline".to_string(), line.clone()),
                };
                let mut st = state.lock().unwrap();
                if tag == "@usage" {
                    let mut it = text.split_whitespace();
                    if let (Some(m), Some(i), Some(o)) = (it.next(), it.next(), it.next()) {
                        let e = st.usage.entry(m.to_string()).or_insert((0, 0, 0));
                        e.0 += i.parse::<u64>().unwrap_or(0);
                        e.1 += o.parse::<u64>().unwrap_or(0);
                        e.2 += 1;
                        if e.2 % 10 == 0 {
                            let _ = write_json(run_dir.join("usage.json"), &usage_json(&st));
                        }
                    }
                } else if tag == "@stage" {
                    let mut it = text.split_whitespace();
                    let (stage, s) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                    if stage == "all" && s == "reset" {
                        st.stages = initial_stages(cfg.use_plotting);
                        st.stage_times.clear();
                        st.set_stage("outline", "active");
                        st.retries += 1;
                    } else {
                        st.set_stage(stage, s);
                        // a later stage starting implies earlier ones finished
                        if s == "active"
                            && let Some(idx) = STAGES.iter().position(|x| *x == stage)
                        {
                            for prev in &STAGES[..idx] {
                                if *prev != "plotting" && st.stages.get(*prev).map(|v| v == "active" || v == "pending").unwrap_or(false) && stage != "plotting"
                                {
                                    st.set_stage(prev, "done");
                                }
                            }
                        }
                    }
                } else {
                    for (re, msg) in &hints {
                        if re.is_match(&text) {
                            st.hint = msg.to_string();
                            break;
                        }
                    }
                    if let Some(f) = logf.as_mut() {
                        use std::io::Write;
                        let _ = writeln!(f, "{text}");
                    }
                    st.lines.push((tag, text));
                }
                drop(st);
                if last_paint.elapsed().as_millis() > 150 {
                    repaint.request_repaint();
                    last_paint = std::time::Instant::now();
                }
            }
            let code = child.lock().unwrap().as_mut().and_then(|c| c.wait().ok()).and_then(|s| s.code()).unwrap_or(-1);
            let mut st = state.lock().unwrap();
            st.exit_code = Some(code);
            st.ended = Some(now_secs());
            st.success = code == 0 && run_dir.join("final_paper.pdf").exists();
            let cancelled = st.cancelled;
            let success = st.success;
            let keys: Vec<(String, String)> = st.stages.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            for (k, v) in keys {
                if success && v != "skipped" {
                    st.set_stage(&k, "done");
                } else if !success && v == "active" {
                    st.set_stage(&k, if cancelled { "cancelled" } else { "error" });
                }
            }
            let _ = write_json(run_dir.join("usage.json"), &usage_json(&st));
            let status = if success {
                "done"
            } else if cancelled {
                "cancelled"
            } else {
                "failed"
            };
            write_meta(&run_dir, &cfg, status, started, st.ended, Some(code));
            drop(st);
            crate::platform::beep(success);
            repaint.request_repaint();
        });
    }
    Ok(ActiveRun { run_dir, title: input.title, use_plotting: cfg.use_plotting, started, state, child, pid })
}

impl ActiveRun {
    pub fn running(&self) -> bool {
        self.state.lock().unwrap().exit_code.is_none()
    }

    pub fn cancel(&self) {
        self.state.lock().unwrap().cancelled = true;
        crate::platform::kill_tree(self.pid);
        if let Some(c) = self.child.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
    }
}

fn write_meta(run_dir: &Path, cfg: &RunConfig, status: &str, started: f64, ended: Option<f64>, exit: Option<i32>) {
    let meta = json!({
        "app_version": env!("CARGO_PKG_VERSION"),
        "title": cfg.title,
        "status": status,
        "started": started,
        "ended": ended,
        "exit_code": exit,
        "config": {
            "template_dir": cfg.template_dir, "writer_model": cfg.writer_model,
            "reflection_model": cfg.reflection_model, "use_plotting": cfg.use_plotting,
            "research_cutoff": cfg.research_cutoff,
        }
    });
    let _ = write_json(run_dir.join("gui_run.json"), &meta);
}

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------
#[derive(Clone)]
pub struct RunSummary {
    pub dir: PathBuf,
    pub title: String,
    pub status: String,
    pub started: f64,
    pub ended: Option<f64>,
    pub template: String,
    pub model: String,
    pub plotting: bool,
    pub tokens: (u64, u64, u64),
    /// Per-model usage (model, input, output), for cost estimates.
    pub usage_models: Vec<(String, u64, u64)>,
}

pub fn list_runs(root: &Path, active: Option<&Path>) -> Vec<RunSummary> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("gui_run.json").is_file()).collect();
    dirs.sort();
    dirs.reverse();
    for d in dirs {
        let Some(meta) = read_json(d.join("gui_run.json")) else { continue };
        let mut status = meta["status"].as_str().unwrap_or("").to_string();
        if status == "running" && active != Some(d.as_path()) {
            status = "interrupted".into();
        }
        if d.join("final_paper.pdf").exists() {
            status = "done".into();
        }
        let cfg = &meta["config"];
        let usage = read_json(d.join("usage.json"));
        out.push(RunSummary {
            title: meta["title"].as_str().filter(|t| !t.is_empty()).map(str::to_string).unwrap_or_else(|| d.file_name().unwrap().to_string_lossy().into()),
            status,
            started: meta["started"].as_f64().unwrap_or(0.0),
            ended: meta["ended"].as_f64(),
            template: Path::new(cfg["template_dir"].as_str().unwrap_or("")).file_name().map(|s| s.to_string_lossy().to_uppercase()).unwrap_or_default(),
            model: cfg["writer_model"].as_str().unwrap_or("").to_string(),
            plotting: cfg["use_plotting"].as_bool().unwrap_or(false),
            tokens: usage.as_ref().map(usage_totals).unwrap_or((0, 0, 0)),
            usage_models: usage.as_ref().map(usage_by_model).unwrap_or_default(),
            dir: d,
        });
    }
    out
}

pub struct Citation {
    pub key: String,
    pub title: String,
    pub authors: String,
    pub year: String,
    pub venue: String,
}

pub struct ResultFigure {
    pub title: String,
    pub caption: String,
    pub path: PathBuf,
}

pub struct RunDetails {
    pub dir: PathBuf,
    pub meta: Value,
    pub has_pdf: bool,
    pub has_tex: bool,
    pub n_pages: usize,
    pub outline: Option<Value>,
    pub citations: Vec<Citation>,
    pub figures: Vec<ResultFigure>,
    pub log_tail: Vec<String>,
    pub usage: Option<Value>,
    pub time_breakdown: Option<Value>,
    /// (label, review json) in refinement order: v0 (initial draft), v1, ...
    pub reviews: Vec<(String, Value)>,
    pub worklog: Option<Value>,
    pub tex_path: Option<PathBuf>,
}

pub fn load_details(dir: &Path) -> RunDetails {
    let pdf = dir.join("final_paper.pdf");
    let mut figures = Vec::new();
    if let Some(Value::Array(plots)) = read_json(dir.join("plotting_results.json")) {
        for p in plots {
            if let Some(rel) = p["image_path"].as_str() {
                let ip = dir.join(rel);
                if ip.exists() {
                    figures.push(ResultFigure {
                        title: p["title"].as_str().filter(|t| !t.is_empty()).or(p["figure_id"].as_str()).unwrap_or("Figure").into(),
                        caption: p["caption"].as_str().unwrap_or("").into(),
                        path: ip,
                    });
                }
            }
        }
    }
    let uf = dir.join("raw_materials").join("figures");
    if let Some(Value::Array(info)) = read_json(uf.join("info.json")) {
        for f in info {
            let p = uf.join(f["name"].as_str().unwrap_or(""));
            if p.is_file() {
                figures.push(ResultFigure {
                    title: f["name"].as_str().unwrap_or("").into(),
                    caption: f["caption"].as_str().unwrap_or("Provided figure").into(),
                    path: p,
                });
            }
        }
    }
    let mut citations = Vec::new();
    if let Some(Value::Object(m)) = read_json(dir.join("literature_agent_output").join("citation_map.json")) {
        for (k, v) in m {
            let authors: Vec<String> = v["authors"].as_array().map(|a| a.iter().map(util::py_str).collect()).unwrap_or_default();
            let mut a = authors.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
            if authors.len() > 4 {
                a += " et al.";
            }
            citations.push(Citation {
                key: k,
                title: util::py_str(&v["title"]),
                authors: a,
                year: v.get("year").map(util::py_str).unwrap_or_default(),
                venue: v["venue"].as_str().unwrap_or("").into(),
            });
        }
    }
    let log = util::read_to_string(dir.join("pipeline.log"));
    let lines: Vec<String> = log.lines().map(str::to_string).collect();
    let tail = lines[lines.len().saturating_sub(800)..].to_vec();
    RunDetails {
        dir: dir.to_path_buf(),
        meta: read_json(dir.join("gui_run.json")).unwrap_or(Value::Null),
        has_pdf: pdf.exists(),
        has_tex: dir.join("content_refinement_workdir").join("final_refined_paper.tex").exists() || dir.join("latex_writeup").is_dir(),
        n_pages: if pdf.exists() { crate::pdf::page_count(&pdf).unwrap_or(0) } else { 0 },
        outline: read_json(dir.join("outline.json")),
        citations,
        figures,
        log_tail: tail,
        usage: read_json(dir.join("usage.json")),
        time_breakdown: read_json(dir.join("time_breakdown.json")),
        reviews: load_reviews(dir),
        worklog: read_json(dir.join("content_refinement_workdir").join("content_refinement_worklog.json")),
        tex_path: final_tex_path(dir),
    }
}

pub fn export_latex_zip(run_dir: &Path, dest: &Path) -> Result<()> {
    use std::io::Write;
    let latex_dir = run_dir.join("latex_writeup");
    let final_tex = run_dir.join("content_refinement_workdir").join("final_refined_paper.tex");
    let file = std::fs::File::create(dest)?;
    let mut zip = zip::ZipWriter::new(file);
    let opts: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let skip_ext = [".aux", ".log", ".out", ".blg", ".synctex.gz"];
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(PathBuf, String)>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, base, out);
                } else if let Ok(rel) = p.strip_prefix(base) {
                    out.push((p.clone(), rel.to_string_lossy().replace('\\', "/")));
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(&latex_dir, &latex_dir, &mut files);
    let has_final = final_tex.exists();
    for (p, rel) in files {
        if skip_ext.iter().any(|e| rel.ends_with(e)) || (has_final && (rel == "template.tex" || rel == "raw_draft_paper.tex")) {
            continue;
        }
        zip.start_file(rel, opts)?;
        zip.write_all(&std::fs::read(p)?)?;
    }
    if has_final {
        zip.start_file("main.tex", opts)?;
        zip.write_all(&std::fs::read(final_tex)?)?;
    }
    zip.finish()?;
    Ok(())
}

pub fn delete_run(root: &Path, dir: &Path) -> Result<()> {
    let root = std::fs::canonicalize(root)?;
    let target = std::fs::canonicalize(dir)?;
    if target.parent() != Some(root.as_path()) || !target.join("gui_run.json").is_file() {
        bail!("Refusing to delete a folder that is not a PaperOrchestra run.");
    }
    std::fs::remove_dir_all(target)?;
    Ok(())
}

fn load_reviews(dir: &Path) -> Vec<(String, Value)> {
    let rd = dir.join("content_refinement_workdir").join("peer_reviews");
    let mut out: Vec<(u32, String, Value)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&rd) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(v) = name.strip_prefix("review_").and_then(|n| n.strip_suffix(".json")) else { continue };
            let order = v.trim_start_matches('v').parse::<u32>().unwrap_or(999);
            if let Some(j) = read_json(e.path()) {
                out.push((order, v.to_string(), j));
            }
        }
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|(_, l, j)| (l, j)).collect()
}

/// The most refined LaTeX source available for a run (and its folder, which holds figures/bib/sty).
pub fn final_tex_path(dir: &Path) -> Option<PathBuf> {
    let cands = [
        dir.join("content_refinement_workdir").join("final_refined_paper.tex"),
        dir.join("latex_writeup").join("raw_draft_paper.tex"),
        dir.join("latex_writeup").join("template.tex"),
    ];
    cands.into_iter().find(|p| p.is_file())
}

/// Recompiles an edited LaTeX source and refreshes final_paper.pdf. Runs in the folder that
/// holds the figures/bib (latex_writeup), so relative paths resolve the same way as in the pipeline.
pub fn recompile(run_dir: &Path, tex: &str, latex_bin: &str) -> std::result::Result<(), String> {
    let work = run_dir.join("latex_writeup");
    if !work.is_dir() {
        return Err("This run has no latex_writeup folder to compile in.".into());
    }
    let latex = crate::pdf::find_latex_bin(latex_bin);
    if latex.is_none() {
        return Err("pdflatex was not found. Install LaTeX (MiKTeX, TeX Live or MacTeX) or set the TeX folder in Settings.".into());
    }
    let name = "studio_edit";
    std::fs::write(work.join(format!("{name}.tex")), tex).map_err(|e| e.to_string())?;
    let out = work.join("studio_edit_compiled.pdf");
    crate::pdf::compile_latex_in(&work, &out, name, latex)?;
    // keep the edited source as the run's final tex
    let final_tex = run_dir.join("content_refinement_workdir").join("final_refined_paper.tex");
    if let Some(p) = final_tex.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    std::fs::write(&final_tex, tex).map_err(|e| e.to_string())?;
    std::fs::copy(&out, run_dir.join("final_paper.pdf")).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(run_dir.join(".thumb.png"));
    Ok(())
}

/// Inputs of a previous run, for "Reuse inputs".
pub struct RunInputs {
    pub title: String,
    pub idea: String,
    pub log: String,
    pub figures: Vec<(PathBuf, String)>,
    pub config: Value,
}

pub fn load_inputs(dir: &Path) -> RunInputs {
    let m = dir.join("raw_materials");
    let meta = read_json(dir.join("gui_run.json")).unwrap_or(Value::Null);
    let cfg = read_json(dir.join("gui_config.json")).unwrap_or(Value::Null);
    let figdir = m.join("figures");
    let figures = match read_json(figdir.join("info.json")) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|f| {
                let p = figdir.join(f["name"].as_str()?);
                p.is_file().then(|| (p, f["caption"].as_str().unwrap_or("").to_string()))
            })
            .collect(),
        _ => Vec::new(),
    };
    RunInputs {
        title: meta["title"].as_str().unwrap_or("").into(),
        idea: util::read_to_string(m.join("idea_sparse.md")),
        log: util::read_to_string(m.join("experimental_log.md")),
        figures,
        config: cfg,
    }
}

/// First-page thumbnail (cached as .thumb.png in the run folder).
pub fn ensure_thumb(dir: &Path) -> Option<PathBuf> {
    let thumb = dir.join(".thumb.png");
    let pdf = dir.join("final_paper.pdf");
    if !pdf.is_file() {
        return None;
    }
    let fresh = match (std::fs::metadata(&thumb).and_then(|m| m.modified()), std::fs::metadata(&pdf).and_then(|m| m.modified())) {
        (Ok(t), Ok(p)) => t >= p,
        _ => false,
    };
    if !fresh {
        let img = crate::pdf::render_pages(&pdf, 420, 1).ok()?.into_iter().next()?;
        img.save(&thumb).ok()?;
    }
    Some(thumb)
}

/// Aggregate token usage of a finished run: (input, output, calls).
/// (model, input, output) for each model in usage.json.
pub fn usage_by_model(usage: &Value) -> Vec<(String, u64, u64)> {
    usage["models"]
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v["input"].as_u64().unwrap_or(0), v["output"].as_u64().unwrap_or(0))).collect())
        .unwrap_or_default()
}

pub fn usage_totals(usage: &Value) -> (u64, u64, u64) {
    usage["models"].as_object().map_or((0, 0, 0), |m| {
        m.values()
            .fold((0, 0, 0), |a, v| (a.0 + v["input"].as_u64().unwrap_or(0), a.1 + v["output"].as_u64().unwrap_or(0), a.2 + v["calls"].as_u64().unwrap_or(0)))
    })
}
