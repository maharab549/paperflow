//! Content refinement agent (port of methods/agents/content_refinement_agent.py).

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::agents::writing::perform_review;
use crate::llm::{self, Opts, Part};
use crate::pdf::{compile_latex, load_paper, pdf_to_grid_images};
use crate::prompts;
use crate::util::{self, dumps_indent, dumps_pretty, read_to_string, write_json, write_string};

const AXES: [&str; 9] = ["Originality", "Quality", "Clarity", "Significance", "Soundness", "Presentation", "Contribution", "Overall", "Confidence"];

/// Python's str(float): always shows a fractional part.
fn pyf(f: f64) -> String {
    if f.fract() == 0.0 && f.is_finite() { format!("{f:.1}") } else { format!("{f}") }
}

fn to_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        Some(Value::Bool(b)) => *b as i64 as f64,
        _ => 0.0,
    }
}

fn extract_scores(review: &Value) -> Vec<(&'static str, f64)> {
    AXES.iter().map(|a| (*a, to_f64(review.get(*a)))).collect()
}

fn scores_json(s: &[(&str, f64)]) -> Value {
    Value::Object(s.iter().map(|(k, v)| (k.to_string(), json!(v))).collect())
}

pub struct Refiner {
    model: String,
    max_reflections: usize,
    work_dir: PathBuf,
    experimental_log: PathBuf,
    guidelines: PathBuf,
    citation_map: PathBuf,
}

impl Refiner {
    pub fn new(model: &str, experimental_log: &Path, citation_map: &Path, guidelines: &Path, work_dir: &Path) -> Self {
        for d in ["pdf_screenshots/content_refinement", "pdf_screenshots/format_refinement", "peer_reviews"] {
            let _ = std::fs::create_dir_all(work_dir.join(d));
        }
        log!(" >> Work directory: {}", work_dir.display());
        Refiner {
            model: model.into(),
            max_reflections: 3,
            work_dir: work_dir.into(),
            experimental_log: experimental_log.into(),
            guidelines: guidelines.into(),
            citation_map: citation_map.into(),
        }
    }

    fn peer_review(&self, pdf: &Path, label: &str) -> (Value, f64) {
        log!(" >> [AgentReview] Generating feedback for {label} paper...");
        let res = load_paper(pdf).and_then(|text| perform_review(&text, &self.model));
        match res {
            Ok(review) => {
                let score = to_f64(review.get("Overall"));
                log!(" >> [Reviewer] Score for {label}: {}/10", util::py_str(review.get("Overall").unwrap_or(&json!(0))));
                let version = if label == "initial" { "v0" } else { label };
                let _ = write_json(self.work_dir.join("peer_reviews").join(format!("review_{version}.json")), &review);
                (review, score)
            }
            Err(e) => {
                log!(" >> [Reviewer] Error generating review: {e}");
                (json!({"Error": e.to_string(), "Overall": 0}), 0.0)
            }
        }
    }

    fn formatting_review(&self, pdf: &Path, label: &str) -> Value {
        log!(" >> [VLM] Generating formatting feedback for {label} paper...");
        let v_num = label.rsplit('_').next().unwrap_or("1");
        let dir = self.work_dir.join("pdf_screenshots").join("format_refinement").join(format!("v{v_num}"));
        let res = (|| -> anyhow::Result<Value> {
            let images = pdf_to_grid_images(pdf, &dir, 2.0)?;
            let prompt = format!("{}{}{}", prompts::FORMAT_REVIEW_HEAD, read_to_string(&self.guidelines), prompts::FORMAT_REVIEW_TAIL);
            let mut parts = vec![Part::text(prompt)];
            for p in &images {
                parts.push(Part::file(p)?);
            }
            llm::call_json(&self.model, &parts, &Opts::default())
        })();
        res.unwrap_or_else(|e| {
            log!(" >> [VLM] Error generating formatting review: {e}");
            json!({"Error": e.to_string()})
        })
    }

    fn save_worklog(&self, name: &str, logs: &Map<String, Value>) {
        let _ = write_json(self.work_dir.join(name), &Value::Object(logs.clone()));
    }

    /// Returns the path of final_refined_paper.pdf, or an error message.
    pub fn run(&self, texfile: &Path) -> Result<PathBuf, String> {
        let mut current_tex = read_to_string(texfile);
        let guidelines = read_to_string(&self.guidelines);
        let exp_log = read_to_string(&self.experimental_log);
        let citations = read_to_string(&self.citation_map);
        let mut worklogs = Map::new();

        log!("\n=== Initial Baseline Review ===");
        crate::util::stage_event("refinement", "active");
        let initial_pdf = self.work_dir.join("initial_draft.pdf");
        let _ = write_string(self.work_dir.join("initial_draft.tex"), &current_tex);
        compile_latex(&self.work_dir, &initial_pdf, "initial_draft");
        log!(" >> Initial PDF saved to {}", initial_pdf.display());
        if !initial_pdf.exists() {
            log!(" >> Error: Initial PDF failed to compile. Cannot review.");
            return Err(format!(" >> Error: Initial PDF '{}' failed to compile. Cannot review.", initial_pdf.display()));
        }
        let (mut current_review, mut current_score) = self.peer_review(&initial_pdf, "initial");
        let mut final_pdf = initial_pdf.clone();

        for i in 0..self.max_reflections {
            log!("\n=== Refinement Iteration {}/{} ===", i + 1, self.max_reflections);
            let name = format!("refined_paper_v{}", i + 1);
            let cur_pdf = self.work_dir.join(format!("{name}.pdf"));
            let previous_log = if worklogs.is_empty() { "None".to_string() } else { dumps_pretty(&Value::Object(worklogs.clone())) };
            let user_prompt = format!(
                "\nREFLECTION ITERATION {it}.\n\n--- PREVIOUS ITERATION LOG ---\n{previous_log}\n\n--- CURRENT REVIEWER FEEDBACK (Score: {score}) ---\n{review}\n\n--- CONFERENCE GUIDELINES ---\n{guidelines}\n\n--- EXPERIMENTAL LOG (Data Truth) ---\n{exp_log}\n\n--- CITATION MAP (Reference Truth) ---\n{citations}\n\n--- CURRENT LATEX SOURCE ---\n{current_tex}\n\nINSTRUCTION: \n1. Your goal is to IMPROVE the reviewer score (Current: {score}).\n2. Address the 'Weaknesses' and 'Questions' in the Reviewer Feedback above.\n3. Output the JSON Worklog first, then the Full Revised LaTeX.\n",
                it = i + 1,
                score = pyf(current_score),
                review = dumps_indent(&current_review, 2),
            );
            log!(" >> calling Refinement Agent...");
            let step = (|| -> anyhow::Result<bool> {
                let pdf_bytes = std::fs::read(&final_pdf)?;
                let parts = [Part::Bytes { mime: "application/pdf".into(), data: pdf_bytes }, Part::text(&user_prompt)];
                let opts = Opts::system(prompts::CONTENT_REFINEMENT_SYSTEM);
                let (raw, _) = llm::call(&self.model, &parts, &opts, |s| Some(s.to_string()), true)?;
                let (plan, latex) = util::parse_json_and_latex(&raw);
                let Some(new_tex) = latex.filter(|l| !l.is_empty()) else {
                    log!(" >> Error: No LaTeX generated.");
                    return Ok(false); // break
                };
                write_string(self.work_dir.join(format!("{name}.tex")), &new_tex)?;
                log!(" >> Compiling new draft...");
                compile_latex(&self.work_dir, &cur_pdf, &name);
                if !cur_pdf.exists() {
                    log!(" >> Compilation Failed. Retrying with previous version...");
                    return Ok(true); // continue
                }
                log!(" >> New PDF saved to {}", cur_pdf.display());
                let (new_review, new_score) = self.peer_review(&cur_pdf, &format!("v{}", i + 1));
                let old = extract_scores(&current_review);
                let new = extract_scores(&new_review);
                let (mut gain, mut drop) = (0.0, 0.0);
                let mut deltas = Vec::new();
                for ((k, o), (_, n)) in old.iter().zip(new.iter()) {
                    if *k == "Overall" || *k == "Confidence" {
                        continue;
                    }
                    let d = n - o;
                    deltas.push((*k, d));
                    if d > 0.0 {
                        gain += d;
                    } else if d < 0.0 {
                        drop += d.abs();
                    }
                }
                let old_overall = old[7].1;
                let new_overall = new[7].1;
                let mut entry = json!({
                    "round": i + 1,
                    "agent_plan": plan.unwrap_or(Value::Null),
                    "scores_before": scores_json(&old),
                    "scores_after": scores_json(&new),
                    "deltas": scores_json(&deltas),
                    "total_gain": gain,
                    "total_drop": drop,
                    "outcome": "UNKNOWN",
                });
                log!(" >> Score Analysis v{}:", i + 1);
                log!("    Overall: {} -> {}", pyf(old_overall), pyf(new_overall));
                log!("    Sub-axes Gain: +{} | Drop: -{}", pyf(gain), pyf(drop));
                let d_str = deltas.iter().map(|(k, d)| format!("'{k}': {}", pyf(*d))).collect::<Vec<_>>().join(", ");
                log!("    Sub-axes Deltas: {{{d_str}}}");
                let accept = |entry: &mut Value, outcome: &str| entry["outcome"] = json!(outcome);
                if new_overall > old_overall {
                    log!(" >> SUCCESS: Overall Score increased! Progressing to next iteration...");
                    accept(&mut entry, "ACCEPTED_SCORE_INCREASE");
                } else if new_overall < old_overall {
                    log!(" >> STOP: Overall Score decreased. Reverting to previous iteration.");
                    accept(&mut entry, "REJECTED_SCORE_DECREASE");
                    worklogs.insert(format!("v{}", i + 1), entry);
                    self.save_worklog("content_refinement_worklog.json", &worklogs);
                    return Ok(false);
                } else if drop > gain {
                    log!(" >> STOP: Overall same, but sub-axes degraded (Drop > Gain). Reverting.");
                    accept(&mut entry, "REJECTED_DEGRADATION");
                    worklogs.insert(format!("v{}", i + 1), entry);
                    self.save_worklog("content_refinement_worklog.json", &worklogs);
                    return Ok(false);
                } else {
                    log!(" >> ACCEPT & CONTINUE: Overall same, internal metrics stable/improved. Progressing to next iteration...");
                    accept(&mut entry, "ACCEPTED_NEUTRAL_IMPROVEMENT");
                }
                worklogs.insert(format!("v{}", i + 1), entry);
                current_tex = new_tex;
                current_score = new_score;
                current_review = new_review;
                final_pdf = cur_pdf.clone();
                self.save_worklog("content_refinement_worklog.json", &worklogs);
                Ok(true)
            })();
            match step {
                Ok(true) => continue,
                Ok(false) => break,
                Err(e) => {
                    log!(" >> Error during refinement loop: {e}");
                    break;
                }
            }
        }

        let _ = write_string(self.work_dir.join("format_candidate_v0.tex"), &current_tex);
        log!(" >> Starting dedicated formatting loop...");
        let mut format_logs = Map::new();
        let max_formatting_loops = 1;
        for f in 0..max_formatting_loops {
            log!("\n=== Formatting Iteration {}/{} ===", f + 1, max_formatting_loops);
            let review = self.formatting_review(&final_pdf, &format!("fmt_loop_{}", f + 1));
            if !has_format_issues(&review) {
                log!(" >> No critical formatting issues found. Breaking loop.");
                break;
            }
            log!(" >> [VLM] Found formatting issues. Calling the model to fix...");
            let prompt = format!(
                "You are a LaTeX formatting expert. Your task is to fix the formatting issues identified in the feedback below.\nYou must STRICTLY follow the provided formatting guidelines.\nCRITICAL: You are ONLY allowed to make formatting, layout, and spacing adjustments. You MUST NOT change any content, text, claims, data, or citations in the paper unless explicitly allowed by the feedback.\n\n--- CURRENT FORMATTING FEEDBACK ---\n{}\n\n--- CONFERENCE GUIDELINES ---\n{}\n\n--- CURRENT LATEX SOURCE ---\n{}\n\nOutput the Full Revised LaTeX only, inside a \n```latex \npaper_content\n``` \nblock.\n",
                dumps_indent(&review, 2),
                guidelines,
                current_tex
            );
            match llm::call(&self.model, &[Part::text(prompt)], &Opts::default(), |s| Some(s.to_string()), false) {
                Ok((raw, _)) => {
                    let new_tex = match raw.split_once("```latex") {
                        Some((_, rest)) => rest.split("```").next().unwrap_or("").trim().to_string(),
                        None => raw.trim().to_string(),
                    };
                    let cand = format!("formatted_candidate_v{}", f + 1);
                    let cand_pdf = self.work_dir.join(format!("{cand}.pdf"));
                    let _ = write_string(self.work_dir.join(format!("{cand}.tex")), &new_tex);
                    compile_latex(&self.work_dir, &cand_pdf, &cand);
                    let outcome = if cand_pdf.exists() {
                        log!(" >> Formatting iteration {} compiled successfully.", f + 1);
                        current_tex = new_tex;
                        final_pdf = cand_pdf;
                        "ACCEPTED_COMPILE_SUCCESS"
                    } else {
                        log!(" >> Formatting iteration {} failed to compile. Skipping.", f + 1);
                        "REJECTED_COMPILE_FAILURE"
                    };
                    format_logs.insert(format!("v{}", f + 1), json!({"outcome": outcome, "formatting_feedback": review}));
                    self.save_worklog("format_refinement_worklog.json", &format_logs);
                }
                Err(e) => log!(" >> Error during formatting iteration: {e}"),
            }
        }

        let final_out = self.work_dir.join("final_refined_paper.pdf");
        let _ = write_string(self.work_dir.join("final_refined_paper.tex"), &current_tex);
        if final_pdf.exists() {
            let _ = std::fs::copy(&final_pdf, &final_out);
        } else {
            compile_latex(&self.work_dir, &final_out, "final_refined_paper");
        }
        log!(" >> Process Complete. Final Score: {}, Final PDF at: {}", pyf(current_score), final_out.display());
        Ok(final_out)
    }
}

fn is_issue(s: &str) -> bool {
    !s.is_empty() && s.to_lowercase() != "none"
}

pub fn has_format_issues(review: &Value) -> bool {
    if let Some(ft) = review.get("figure_and_tables").and_then(|v| v.as_object()) {
        for d in ft.values() {
            if let Some(issue) = d.get("detected_issue") {
                if is_issue(&util::py_str(issue)) {
                    return true;
                }
            }
        }
    }
    match review.get("other_issues") {
        Some(Value::Array(items)) => items.iter().any(|it| match it {
            Value::Object(_) => it.get("detected_issue").map(|i| is_issue(&util::py_str(i))).unwrap_or(false),
            Value::String(s) => s.to_lowercase() != "none",
            _ => false,
        }),
        Some(Value::String(s)) => s.to_lowercase() != "none",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn issue_detection() {
        assert!(!has_format_issues(&json!({"figure_and_tables": {"Figure 1": {"detected_issue": "None"}}, "other_issues": []})));
        assert!(has_format_issues(&json!({"figure_and_tables": {"Table 1": {"detected_issue": "overflows"}}})));
        assert!(has_format_issues(&json!({"other_issues": ["text clipped"]})));
        assert!(!has_format_issues(&json!({"Error": "x"})));
        assert_eq!(pyf(6.0), "6.0");
        assert_eq!(pyf(0.5), "0.5");
    }
}
