//! Paper-writing pipeline (port of methods/paper_writer.py + paper_writer_with_plotting.py).
//! Runs in a child process (`--pipeline <config.json>`) so the GUI can stop it instantly.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agents::{literature, plotting, refinement::Refiner, writing};
use crate::util::{self, copy_dir, set_thread_stage, stage_event};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RunConfig {
    pub title: String,
    pub run_dir: PathBuf,
    pub template_dir: PathBuf,
    pub writer_model: String,
    pub reflection_model: String,
    pub plotting_model: String,
    pub image_model: String,
    pub research_cutoff: String,
    pub use_plotting: bool,
    pub critic_rounds: usize,
}

pub fn child_main(config_path: &Path) -> i32 {
    std::panic::set_hook(Box::new(|info| {
        util::emit(&util::thread_stage(), &format!("PANIC: {info}"));
    }));
    let cfg: RunConfig = match serde_json::from_str(&util::read_to_string(config_path)) {
        Ok(c) => c,
        Err(e) => {
            util::emit("outline", &format!("Invalid run config: {e}"));
            return 2;
        }
    };
    if write_single_paper(&cfg) { 0 } else { 1 }
}

fn user_figures(materials: &Path) -> Vec<Value> {
    let figs = materials.join("figures");
    let info: Vec<Value> = util::read_json(figs.join("info.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    info.into_iter().filter(|f| figs.join(util::jstr(f, "name")).is_file()).collect()
}

pub fn write_single_paper(cfg: &RunConfig) -> bool {
    set_thread_stage("outline");
    let base = &cfg.run_dir;
    let latex_dir = base.join("latex_writeup");
    let _ = std::fs::remove_dir_all(&latex_dir);
    let _ = std::fs::remove_file(base.join("final_paper.pdf"));
    let materials = base.join("raw_materials");
    let figures_dir = latex_dir.join("figures");
    let _ = std::fs::create_dir_all(&figures_dir);
    if materials.join("figures").is_dir() {
        let _ = copy_dir(&materials.join("figures"), &figures_dir);
    }
    if cfg.use_plotting {
        log!("🚀 Starting Paper Generation (WITH PLOTTING) in {}", base.display());
    } else {
        log!("🚀 Starting Paper Generation (WITHOUT PLOTTING), with figures stored in {}", materials.join("figures").display());
        if user_figures(&materials).is_empty() {
            log!("⚠️ WARNING: No figures provided and figure generation is off. Compilation may fail if the paper references figures.");
        }
    }
    let max_tries = 3;
    for attempt in 0..max_tries {
        if attempt > 0 {
            stage_event("all", "reset");
        }
        match try_write(cfg, &latex_dir, &materials) {
            Ok(()) => return true,
            Err(e) => {
                set_thread_stage("outline");
                log!("[Try {}/{max_tries}] EXCEPTION in perform_writeup:\n{e:#}", attempt + 1);
                if attempt + 1 < max_tries {
                    log!("Try again now...");
                }
            }
        }
    }
    log!("Writeup failed after {max_tries}! Stop here.");
    false
}

fn try_write(cfg: &RunConfig, latex_dir: &Path, materials: &Path) -> Result<()> {
    let base = &cfg.run_dir;
    let t_start = Instant::now();
    let mut times = serde_json::Map::new();
    util::copy_dir(&cfg.template_dir, latex_dir).context("copying LaTeX template")?;
    let guidelines = latex_dir.join("guidelines.md");
    let template = latex_dir.join("template.tex");
    let idea = materials.join("idea_sparse.md");
    let exp_log = materials.join("experimental_log.md");
    for (p, what) in [(&guidelines, "guidelines file"), (&template, "template file"), (&idea, "idea file"), (&exp_log, "experimental log file")] {
        if !p.exists() {
            bail!("No {what} detected at '{}'!", p.display());
        }
    }

    // Step 1: outline
    set_thread_stage("outline");
    stage_event("outline", "active");
    let t = Instant::now();
    let outline_path = base.join("outline.json");
    writing::outline_agent(&cfg.writer_model, &cfg.research_cutoff, &idea, &exp_log, &template, &guidelines, &outline_path)?;
    times.insert("OutlineAgent".into(), json!(t.elapsed().as_secs_f64()));
    stage_event("outline", "done");

    // Step 2: literature (+ plotting in parallel)
    let lit_dir = base.join("literature_agent_output");
    let t = Instant::now();
    let (lit_res, plot_res) = std::thread::scope(|s| {
        let lit = s.spawn(|| {
            set_thread_stage("literature");
            stage_event("literature", "active");
            let paths = literature::LitPaths { idea: &idea, log: &exp_log, template: &template, guidelines: &guidelines, output_dir: &lit_dir };
            let r = literature::run(&cfg.writer_model, &paths, &outline_path, &cfg.research_cutoff);
            stage_event("literature", if r.is_ok() { "done" } else { "error" });
            r
        });
        let plot = cfg.use_plotting.then(|| {
            s.spawn(|| {
                set_thread_stage("plotting");
                stage_event("plotting", "active");
                let r = plotting::run(&cfg.plotting_model, &cfg.image_model, cfg.critic_rounds, &outline_path, materials, &base.join("plotting_results.json"));
                stage_event("plotting", if r.is_ok() { "done" } else { "error" });
                r
            })
        });
        (lit.join(), plot.map(|h| h.join()))
    });
    times.insert("Parallel_Lit_and_Plot".into(), json!(t.elapsed().as_secs_f64()));
    let lit_res = lit_res.map_err(|_| anyhow::anyhow!("literature agent crashed"))?;
    lit_res.context("literature review agent")?;

    let mut figures_info = user_figures(materials);
    if let Some(plot_res) = plot_res {
        let results = plot_res.map_err(|_| anyhow::anyhow!("plotting agent crashed"))?.context("plotting agent")?;
        for r in results {
            let Some(rel) = r["image_path"].as_str() else { continue };
            let src = base.join(rel);
            if src.exists() {
                let dst = latex_dir.join(rel);
                if let Some(p) = dst.parent() {
                    std::fs::create_dir_all(p)?;
                }
                std::fs::copy(&src, &dst)?;
                let name = dst.file_name().unwrap().to_string_lossy().to_string();
                figures_info.push(json!({"name": name, "caption": r["caption"].as_str().unwrap_or("")}));
            }
        }
    }
    let figures_dir = latex_dir.join("figures");
    std::fs::create_dir_all(&figures_dir)?;
    util::write_json(figures_dir.join("info.json"), &Value::Array(figures_info))?;
    std::fs::copy(lit_dir.join("outline_v1.json"), &outline_path)?;
    std::fs::copy(lit_dir.join("updated_template.tex"), &template)?;
    std::fs::copy(lit_dir.join("references.bib"), latex_dir.join("references.bib"))?;

    // Step 3: section writing
    set_thread_stage("writing");
    stage_event("writing", "active");
    let t = Instant::now();
    let citation_map = lit_dir.join("citation_map.json");
    let raw_draft = latex_dir.join("raw_draft_paper.tex");
    writing::section_writing_agent(
        &cfg.writer_model,
        &outline_path,
        &template,
        &idea,
        &exp_log,
        &citation_map,
        &figures_dir.join("info.json"),
        &guidelines,
        &raw_draft,
    )?;
    times.insert("SectionWritingAgent".into(), json!(t.elapsed().as_secs_f64()));
    stage_event("writing", "done");

    // Step 4: content refinement
    set_thread_stage("refinement");
    let t = Instant::now();
    let work = base.join("content_refinement_workdir");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    copy_dir(latex_dir, &work)?;
    let refiner = Refiner::new(&cfg.reflection_model, &exp_log, &citation_map, &guidelines, &work);
    let out_pdf = refiner.run(&raw_draft).map_err(anyhow::Error::msg)?;
    times.insert("ContentRefinementAgent".into(), json!(t.elapsed().as_secs_f64()));
    times.insert("Total_Time_Span".into(), json!(t_start.elapsed().as_secs_f64()));
    let _ = util::write_json(base.join("time_breakdown.json"), &Value::Object(times));
    if !out_pdf.exists() {
        bail!("Content Refinement Agent failed to produce final PDF at {}!", out_pdf.display());
    }
    let final_pdf = base.join("final_paper.pdf");
    log!(" >> Copying final PDF from  {} to {}...\n", out_pdf.display(), final_pdf.display());
    std::fs::copy(&out_pdf, &final_pdf)?;
    log!(" >> Final PDF saved to:\n {}", final_pdf.display());
    stage_event("refinement", "done");
    Ok(())
}
