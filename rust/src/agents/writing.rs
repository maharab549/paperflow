//! Outline agent, section-writing agent and AgentReview reviewer.

use std::path::Path;

use anyhow::Result;
use serde_json::{json, Value};

use crate::llm::{self, Opts, Part};
use crate::prompts;
use crate::util::{self, dumps_pretty, pyformat, read_to_string};

// ---------------------------------------------------------------------------
// Outline agent (methods/agents/outline_agent.py)
// ---------------------------------------------------------------------------
pub fn outline_agent(
    model: &str,
    cutoff: &str,
    idea: &Path,
    log_file: &Path,
    template: &Path,
    guidelines: &Path,
    output: &Path,
) -> Result<Value> {
    let parts = vec![
        Part::text(pyformat(prompts::OUTLINE_SYSTEM, &[("cutoff_date", cutoff.into())])),
        Part::text(format!("'idea.md':\n{}", read_to_string(idea))),
        Part::text(format!("'experimental_log.md':\n{}", read_to_string(log_file))),
        Part::text(format!("'template.tex':\n{}", read_to_string(template))),
        Part::text(read_to_string(guidelines)),
    ];
    let v = llm::call_json(model, &parts, &Opts::default())?;
    util::write_json(output, &v)?;
    log!("outline.json output written to {}", output.display());
    Ok(v)
}

// ---------------------------------------------------------------------------
// Section writing agent (methods/agents/section_writing_agent.py)
// ---------------------------------------------------------------------------
fn read_or_error(p: &Path) -> String {
    match std::fs::read(p) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(_) => format!("[Error: File {} not found]", p.display()),
    }
}

fn fig_name(fig: &Value, idx: usize) -> String {
    let mut name = fig.get("name").and_then(|v| v.as_str()).map(str::to_string).unwrap_or_else(|| format!("figure_{idx}.jpg"));
    if !name.is_empty() && !name.ends_with(".png") && !name.ends_with(".jpg") && !name.ends_with(".pdf") {
        name.push_str(".png");
    }
    name
}

fn format_figures_context(figs: &[Value]) -> String {
    if figs.is_empty() {
        return "No figures provided.".into();
    }
    let mut s = String::from("### AVAILABLE FIGURES LIST\n");
    for (i, f) in figs.iter().enumerate() {
        let caption = f.get("caption").map(util::py_str).unwrap_or_else(|| "No caption provided.".into());
        s += &format!("Item {}:\n  - Filename: {}\n  - Caption: {}\n", i + 1, fig_name(f, i + 1), caption);
        s += "--------------------------------------------------\n";
    }
    s
}

fn format_citation_library(map: &Value) -> String {
    let Some(obj) = map.as_object().filter(|o| !o.is_empty()) else {
        return "No citation data provided.".into();
    };
    let mut s = String::from("### REFERENCE LIBRARY (Use these keys for \\cite{})\n");
    for (key, d) in obj {
        let authors_list: Vec<String> = d["authors"].as_array().map(|a| a.iter().map(util::py_str).collect()).unwrap_or_default();
        let mut authors = authors_list.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        if authors_list.len() > 3 {
            authors += " et al.";
        }
        let title = d.get("title").map(util::py_str).unwrap_or_else(|| "Unknown Title".into());
        let year = d.get("year").map(util::py_str).unwrap_or_else(|| "N/A".into());
        let abs = d.get("abstract").map(util::py_str).unwrap_or_else(|| "No abstract available.".into());
        s += &format!("--- Key: {key} ---\nTitle: {title}\nAuthors: {authors} ({year})\nAbstract: {abs}\n\n");
    }
    s
}

#[allow(clippy::too_many_arguments)]
pub fn section_writing_agent(
    model: &str,
    outline: &Path,
    template: &Path,
    idea: &Path,
    log_file: &Path,
    citation_map: &Path,
    figures_info: &Path,
    guidelines: &Path,
    output: &Path,
) -> Result<String> {
    log!(" > Agent SectionWritingAgent starting...");
    let citation = util::read_json(citation_map).unwrap_or(json!({}));
    let figs: Vec<Value> = util::read_json(figures_info).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let figures_dir = figures_info.parent().unwrap_or(Path::new("."));
    let mut parts = Vec::new();
    let user_prompt = format!(
        "\nHere are the input materials for the paper.\n\n--- INPUT: outline.json (Structure & Citation Candidates) ---\n{}\n\n--- INPUT: citation_map.json (Reference Library) ---\n{}\n\n--- INPUT: idea.md (Technical Method Details) ---\n{}\n\n--- INPUT: experimental_log.md (Raw Data for Tables) ---\n{}\n\n--- INPUT: figures_list (Available Figure Files) ---\n{}\n\n--- INPUT: conference_guidelines.md ---\n{}\n\n--- INPUT: template.tex (DO NOT CHANGE EXISTING TEXT. FILL MISSING SECTIONS.) ---\n{}\n\n**INSTRUCTION**: \n1. Identify missing sections in `template.tex`.\n2. Generate LaTeX content for those sections based on `outline.json`.\n3. Construct tables using data from `experimental_log.md`.\n4. Insert figures using the filenames from the 'figures_list' input.\n5. Use citations from the Reference Library.\n6. Return the **full** compilable LaTeX file.\n",
        read_or_error(outline),
        format_citation_library(&citation),
        read_or_error(idea),
        read_or_error(log_file),
        format_figures_context(&figs),
        read_or_error(guidelines),
        read_or_error(template),
    );
    parts.push(Part::text(user_prompt));
    for (i, f) in figs.iter().enumerate() {
        let name = fig_name(f, i + 1);
        let p = figures_dir.join(&name);
        if !name.is_empty() && p.exists() && !name.ends_with(".pdf") {
            parts.push(Part::file(&p)?);
        }
    }
    log!(" > Generating paper content with Multimodal Images...");
    let opts = Opts::system(prompts::SECTION_WRITING_SYSTEM).temp(0.7);
    let latex = llm::call(model, &parts, &opts, |s| Some(util::parse_latex(s)), true)?.1.unwrap_or_default();
    util::write_string(output, &latex)?;
    log!(" > Paper saved to {}", output.display());
    Ok(latex)
}

// ---------------------------------------------------------------------------
// AgentReview (autoraters/agent_review.py)
// ---------------------------------------------------------------------------
fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

pub fn perform_review(text: &str, model: &str) -> Result<Value> {
    log!("Start paper reviewing using model: `{model}`");
    let n = 3;
    let temperature = 0.75;
    let base_prompt = format!("{}\nHere is the paper you are asked to review:\n```\n{}\n```", prompts::REVIEW_INSTRUCTIONS, text);
    let opts = Opts::system(prompts::REVIEWER_SYSTEM).temp(temperature);
    let mut reviews = Vec::new();
    for i in 0..n {
        log!("Generating ensemble review {}/{}...", i + 1, n);
        reviews.push(llm::call_json(model, &[Part::text(&base_prompt)], &opts)?);
    }
    // meta review
    let mut review_text = String::new();
    for (i, r) in reviews.iter().enumerate() {
        review_text += &format!("\nReview {}/{}:\n```\n{}\n```\n", i + 1, reviews.len(), r);
    }
    let meta_opts = Opts::system(pyformat(prompts::META_REVIEWER_SYSTEM, &[("reviewer_count", reviews.len().to_string())])).temp(temperature);
    let meta = llm::call_json(model, &[Part::text(format!("{}{}", prompts::REVIEW_INSTRUCTIONS, review_text))], &meta_opts)?;
    let mut review = if meta.is_object() { meta } else { reviews[0].clone() };
    for (score, lo, hi) in [
        ("Originality", 1, 4),
        ("Quality", 1, 4),
        ("Clarity", 1, 4),
        ("Significance", 1, 4),
        ("Soundness", 1, 4),
        ("Presentation", 1, 4),
        ("Contribution", 1, 4),
        ("Overall", 1, 10),
        ("Confidence", 1, 5),
    ] {
        let vals: Vec<i64> = reviews.iter().filter_map(|r| r.get(score).and_then(py_int)).filter(|v| (lo..=hi).contains(v)).collect();
        if !vals.is_empty() {
            let mean = vals.iter().sum::<i64>() as f64 / vals.len() as f64;
            review[score] = json!(mean.round_ties_even() as i64);
        }
    }
    let _ = dumps_pretty; // keep import used in all cfgs
    Ok(review)
}
