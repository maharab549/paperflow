//! Hybrid literature agent (port of methods/agents/literature_review_agent.py).

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use regex::Regex;
use serde_json::{Value, json};

use crate::llm::{self, Opts, Part};
use crate::prompts;
use crate::util::{self, jarr, jstr, pyformat, read_to_string};

const DISCOVERY_MODEL: &str = "gemini-3-flash-preview";

/// Model for candidate discovery: the configured one, else Gemini Flash with Google Search
/// when Gemini is set up, else the writer model (with its provider's web search, if any).
fn discovery_model(writer: &str) -> String {
    let configured = std::env::var("PO_DISCOVERY_MODEL").unwrap_or_default();
    if !configured.trim().is_empty() {
        return configured.trim().to_string();
    }
    if llm::has_credentials(DISCOVERY_MODEL) { DISCOVERY_MODEL.to_string() } else { writer.to_string() }
}

#[derive(Clone)]
struct Task {
    section: String,
    focus: String,
    context: String,
    targeted: bool,
}

#[derive(Clone, Debug)]
struct Paper {
    citation_key: String,
    title: String,
    authors: Vec<String>,
    venue: String,
    year: i64,
    abstract_: String,
    citation_count: i64,
    found_in_section: String,
    reason: String,
    journal: Option<String>,
    volume: Option<String>,
    pages: Option<String>,
    publication_date: Option<String>,
}

impl Paper {
    fn dump(&self) -> Value {
        json!({
            "citation_key": self.citation_key, "title": self.title, "authors": self.authors,
            "venue": self.venue, "year": self.year, "abstract": self.abstract_,
            "citation_count": self.citation_count, "found_in_section": self.found_in_section,
            "reason": self.reason, "journal": self.journal, "volume": self.volume,
            "pages": self.pages, "publication_date": self.publication_date,
        })
    }
}

fn normalize_title(t: &str) -> String {
    t.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

fn py_capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn generate_key(authors: &[Value], year: Option<i64>, title: &str) -> Option<String> {
    let first_author = match authors.first() {
        None => "Unknown".to_string(),
        Some(a) => {
            let name = a.get("name").map(util::py_str).unwrap_or_else(|| util::py_str(a));
            name.split_whitespace().last()?.to_string() // IndexError upstream -> skip paper
        }
    };
    let clean_author = py_capitalize(&first_author.chars().filter(|c| c.is_ascii_alphabetic()).collect::<String>());
    let year_str = year.filter(|y| *y != 0).map(|y| y.to_string()).unwrap_or_else(|| "2024".into());
    let clean: String = title.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace()).collect();
    let stop: HashSet<&str> = ["the", "a", "an", "in", "on", "at", "for", "to", "of", "and", "is", "are", "with", "by", "study"].into();
    let meaningful: Vec<String> = clean.split_whitespace().filter(|w| !stop.contains(w)).map(py_capitalize).collect();
    let title_part = if meaningful.is_empty() { "Paper".to_string() } else { meaningful.iter().take(2).cloned().collect::<String>() };
    Some(format!("{clean_author}{year_str}{title_part}"))
}

fn is_paper_allowed(s2: &Value, cutoff: &str) -> bool {
    if cutoff.is_empty() {
        return true;
    }
    let c: Vec<i64> = cutoff.split('-').filter_map(|x| x.parse().ok()).collect();
    let (cy, cm, cd) = (c.first().copied().unwrap_or(9999), c.get(1).copied().unwrap_or(12), c.get(2).copied().unwrap_or(1));
    let (mut py, mut pm, mut pd) = (None, None, None);
    if let Some(d) = s2["publicationDate"].as_str() {
        let p: Vec<Option<i64>> = d.split('-').map(|x| x.parse().ok()).collect();
        if p.iter().all(|x| x.is_some()) {
            py = p.first().copied().flatten();
            pm = p.get(1).copied().flatten();
            pd = p.get(2).copied().flatten();
        }
    }
    if py.is_none() {
        py = s2["year"].as_i64();
    }
    let Some(py) = py else { return true };
    if py != cy {
        return py < cy;
    }
    let Some(pm) = pm else { return true };
    if pm != cm {
        return pm < cm;
    }
    match pd {
        Some(pd) => pd <= cd,
        None => true,
    }
}

fn collect_search_tasks(outline: &Value) -> Vec<Task> {
    let mut tasks = Vec::new();
    let plan = &outline["intro_related_work_plan"];
    let intro = &plan["introduction_strategy"];
    for d in jarr(intro, "search_directions") {
        tasks.push(Task {
            section: "Introduction".into(),
            focus: util::py_str(d),
            context: format!("Hook: {}. Gap: {}", jstr(intro, "hook_hypothesis"), jstr(intro, "problem_gap_hypothesis")),
            targeted: false,
        });
    }
    for sub in jarr(&plan["related_work_strategy"], "subsections") {
        let mut queries: Vec<String> = jarr(sub, "limitation_search_queries").into_iter().map(util::py_str).collect();
        if queries.is_empty() {
            queries.push(format!("{} {}", jstr(sub, "subsection_title"), jstr(sub, "methodology_cluster")));
        }
        let title = sub.get("subsection_title").and_then(|v| v.as_str()).unwrap_or("General");
        for q in queries {
            tasks.push(Task {
                section: format!("Related Work: {title}"),
                focus: q,
                context: format!("Mission: {}. Hypothesis: {}", jstr(sub, "sota_investigation_mission"), jstr(sub, "limitation_hypothesis")),
                targeted: false,
            });
        }
    }
    for section in jarr(outline, "section_plan") {
        let st = section.get("section_title").and_then(|v| v.as_str()).unwrap_or("Unknown Section");
        for sub in jarr(section, "subsections") {
            let sub_title = sub.get("subsection_title").and_then(|v| v.as_str()).unwrap_or("General");
            let ctx = jarr(sub, "content_bullets").into_iter().map(util::py_str).collect::<Vec<_>>().join(" ");
            for hint in jarr(sub, "citation_hints") {
                tasks.push(Task {
                    section: format!("{st} - {sub_title}"),
                    focus: util::py_str(hint),
                    context: format!("Must-have citation for section covering: {ctx}"),
                    targeted: true,
                });
            }
        }
    }
    tasks
}

fn discover_candidates(model: &str, task: &Task, outline: &Value, cutoff: &str) -> Result<Vec<Value>> {
    let core_problem =
        outline["intro_related_work_plan"]["introduction_strategy"].get("problem_gap_hypothesis").map(util::py_str).unwrap_or_else(|| "N/A".into());
    let schema = prompts::DISCOVERY_SCHEMA;
    let prompt = if task.targeted {
        format!(
            "\n            Identify the SPECIFIC academic paper described by this hint: \"{}\".\n            \n            CONTEXT: {}\n            CUTOFF DATE: Published BEFORE {cutoff}\n            \n            INSTRUCTIONS:\n            1. Use Google Search to find the EXACT title and year of this paper.\n            2. If the hint refers to a dataset, model architecture, or baseline (e.g., \"research paper introducing...\"), you MUST find the primary, original paper that introduced it.\n            3. Return EXACTLY 1 candidate paper that matches best.\n\n            YOU MUST return the results in json format (```json content```) following this schema:\n            {schema}\n            ",
            task.focus, task.context
        )
    } else {
        format!(
            "\n            Find 10-15 highly relevant, influential academic papers matching the search task. Do not force results; only return strictly relevant papers.\n            \n            SEARCH TASK: {}\n            CONTEXT FOR TASK: {}\n            BROADER PROJECT PROBLEM: {core_problem}\n            CUTOFF DATE: Published BEFORE {cutoff}\n            \n            INSTRUCTIONS:\n            1. Use Google Search to find REAL papers (ArXiv, CVPR, NeurIPS, ICML, ICLR, etc.).\n            2. Only return papers published in top-tier conferences or journals, or highly-cited works, or the exact state-of-the-art relevant to the task.\n\n            YOU MUST return the results in json format (```json content```) following this schema:\n            {schema}\n            ",
            task.focus, task.context
        )
    };
    let opts = Opts { google_search: true, temperature: Some(if task.targeted { 0.1 } else { 0.4 }), ..Default::default() };
    let v = llm::call_json(model, &[Part::text(prompt)], &opts)?;
    match v.get("candidates") {
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(_) | None if v.is_object() => Ok(vec![]),
        _ => anyhow::bail!("unexpected discovery response"),
    }
}

fn process_search_task(model: &str, task: &Task, outline: &Value, cutoff: &str) -> Vec<Value> {
    if task.targeted {
        log!("   🎯 Targeted Search [{}]: '{}'", task.section, task.focus);
    } else {
        log!("   🔎 Exploration [{}]: '{}'", task.section, task.focus);
    }
    for _ in 0..3 {
        if let Ok(c) = discover_candidates(model, task, outline, cutoff)
            && !c.is_empty()
        {
            return c;
        }
    }
    vec![]
}

fn enrich(cand: &Value, task: &Task, registry: &mut Vec<Paper>, seen: &mut HashSet<String>, cutoff: &str) {
    let Some(title) = cand.get("title").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) else { return };
    let cand_year = cand.get("year").and_then(|y| y.as_i64().or_else(|| y.as_str().and_then(|s| s.parse().ok())));
    let reason = cand.get("reason").map(util::py_str).unwrap_or_default();
    if seen.contains(&normalize_title(title)) {
        return;
    }
    let Some(s2) = crate::scholar::s2_title_search(title, cand_year, cutoff) else { return };
    if !is_paper_allowed(&s2, cutoff) {
        return;
    }
    let abstract_full = s2["abstract"].as_str().unwrap_or("");
    if abstract_full.is_empty() {
        return;
    }
    let mut abstract_ = abstract_full.to_string();
    if abstract_.chars().count() > 1500 {
        abstract_ = abstract_.chars().take(1500).collect::<String>() + "... [Truncated]";
    }
    let authors_raw: Vec<Value> = s2["authors"].as_array().cloned().unwrap_or_default();
    let Some(s2_title) = s2["title"].as_str() else { return };
    let Some(year) = s2["year"].as_i64().or(cand_year) else { return };
    let Some(key) = generate_key(&authors_raw, s2["year"].as_i64(), s2_title) else { return };
    let j = &s2["journal"];
    let paper = Paper {
        citation_key: key,
        title: s2_title.to_string(),
        authors: authors_raw.iter().map(|a| util::py_str(&a["name"])).collect(),
        venue: s2["venue"].as_str().filter(|v| !v.is_empty()).unwrap_or("arXiv").to_string(),
        year,
        abstract_,
        citation_count: s2["citationCount"].as_i64().unwrap_or(0),
        found_in_section: task.section.clone(),
        reason,
        journal: j["name"].as_str().map(str::to_string),
        volume: j["volume"].as_str().map(str::to_string),
        pages: j["pages"].as_str().map(str::to_string),
        publication_date: s2["publicationDate"].as_str().map(str::to_string),
    };
    let norm = normalize_title(&paper.title);
    if seen.insert(norm) {
        log!("      -> 📚 Added enriched paper: {}", paper.title);
        registry.push(paper);
    }
}

fn generate_bibtex(papers: &mut [Paper]) -> String {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for p in papers.iter_mut() {
        let base = p.citation_key.clone();
        let mut key = base.clone();
        let mut suffix = b'a';
        while seen.contains(&key) {
            key = format!("{base}{}", suffix as char);
            suffix += 1;
        }
        p.citation_key = key.clone();
        seen.insert(key);
        let author_str = if p.authors.is_empty() { "Unknown".to_string() } else { p.authors.join(" and ") };
        let ty = if p.journal.is_some() { "article" } else { "inproceedings" };
        let mut e = format!("@{ty}{{{},\n  title={{{}}},\n  author={{{author_str}}},\n", p.citation_key, p.title);
        match &p.journal {
            Some(j) => e += &format!("  journal={{{j}}},\n"),
            None => e += &format!("  booktitle={{{}}},\n", p.venue),
        }
        e += &format!("  year={{{}}}", p.year);
        if let Some(v) = p.volume.as_ref().filter(|v| !v.is_empty()) {
            e += &format!(",\n  volume={{{v}}}");
        }
        if let Some(pg) = p.pages.as_ref().filter(|v| !v.is_empty()) {
            e += &format!(",\n  pages={{{pg}}}");
        }
        e += "\n}";
        entries.push(e);
    }
    entries.join("\n\n")
}

fn inject_citations(outline: &mut Value, papers: &[Paper]) {
    let mut by_section: Vec<(String, Vec<String>)> = Vec::new();
    for p in papers {
        match by_section.iter_mut().find(|(s, _)| *s == p.found_in_section) {
            Some((_, v)) => v.push(p.citation_key.clone()),
            None => by_section.push((p.found_in_section.clone(), vec![p.citation_key.clone()])),
        }
    }
    let keys_for = |s: &str| -> Vec<String> { by_section.iter().find(|(k, _)| k == s).map(|(_, v)| v.clone()).unwrap_or_default() };
    if let Some(intro) = outline.pointer_mut("/intro_related_work_plan/introduction_strategy").filter(|v| v.is_object()) {
        let mut uniq = Vec::new();
        for k in keys_for("Introduction") {
            if !uniq.contains(&k) {
                uniq.push(k);
            }
        }
        intro["citation_candidates"] = json!(uniq);
    }
    if let Some(Value::Array(subs)) = outline.pointer_mut("/intro_related_work_plan/related_work_strategy/subsections") {
        for sub in subs.iter_mut().filter(|s| s.is_object()) {
            let t = sub.get("subsection_title").and_then(|v| v.as_str()).unwrap_or("General").to_string();
            sub["citation_candidates"] = json!(keys_for(&format!("Related Work: {t}")));
        }
    }
    if let Some(Value::Array(sections)) = outline.get_mut("section_plan") {
        for sec in sections.iter_mut() {
            let st = sec.get("section_title").and_then(|v| v.as_str()).unwrap_or("Unknown Section").to_string();
            if let Some(Value::Array(subs)) = sec.get_mut("subsections") {
                for sub in subs.iter_mut().filter(|s| s.is_object()) {
                    let t = sub.get("subsection_title").and_then(|v| v.as_str()).unwrap_or("General").to_string();
                    sub["citation_candidates"] = json!(keys_for(&format!("{st} - {t}")));
                    if let Some(o) = sub.as_object_mut() {
                        o.shift_remove("citation_hints");
                    }
                }
            }
        }
    }
}

pub struct LitPaths<'a> {
    pub idea: &'a Path,
    pub log: &'a Path,
    pub template: &'a Path,
    pub guidelines: &'a Path,
    pub output_dir: &'a Path,
}

pub fn run(model: &str, paths: &LitPaths, outline_path: &Path, cutoff: &str) -> Result<()> {
    std::fs::create_dir_all(paths.output_dir)?;
    log!("🚀 Starting Fast Hybrid Literature Agent (Cutoff: {cutoff}, Threads: 3)...");
    let outline: Value = serde_json::from_str(&read_to_string(outline_path))?;

    log!("📚 Phase 1: Analyzing Plan & Executing Search Tasks...");
    let mut tasks = collect_search_tasks(&outline);
    let mut seen_ids = HashSet::new();
    tasks.retain(|t| seen_ids.insert(format!("{}:{}", t.section, t.focus)));
    log!("    -> Identified {} distinct search tasks.", tasks.len());

    let disc = discovery_model(model);
    let searchable = matches!(crate::providers::resolve(&disc).0.id, "gemini" | "anthropic" | "openrouter");
    log!("   🔎 Phase 1a: Candidates Discovery with {disc} (MaxPool=10)...");
    if !searchable {
        log!("   ⚠ {disc} has no built-in web search; candidates come from the model's own knowledge and are verified with Semantic Scholar.");
    }
    let disc = disc.as_str();
    let queue = Arc::new(Mutex::new(tasks.into_iter().enumerate().collect::<Vec<_>>()));
    let results: Arc<Mutex<Vec<(usize, Vec<Value>, Task)>>> = Arc::new(Mutex::new(Vec::new()));
    let stage = util::thread_stage();
    std::thread::scope(|s| {
        for _ in 0..10 {
            let (queue, results, outline, stage) = (queue.clone(), results.clone(), &outline, stage.clone());
            s.spawn(move || {
                util::set_thread_stage(&stage);
                loop {
                    let Some((idx, task)) = queue.lock().unwrap().pop() else { break };
                    let c = process_search_task(disc, &task, outline, cutoff);
                    results.lock().unwrap().push((idx, c, task));
                }
            });
        }
    });
    let mut results = Arc::try_unwrap(results).map(|m| m.into_inner().unwrap()).unwrap_or_default();
    results.sort_by_key(|(i, _, _)| *i);

    log!("   📊 Phase 1b: Semantic Scholar Enrichment (Rate-limited, sequential)...");
    let mut registry: Vec<Paper> = Vec::new();
    let mut seen = HashSet::new();
    for (_, cands, task) in &results {
        for c in cands {
            std::thread::sleep(std::time::Duration::from_secs(1));
            enrich(c, task, &mut registry, &mut seen, cutoff);
        }
    }
    log!("\n✨ Final Count: {} unique enriched papers retrieved.", registry.len());

    let bibtex = generate_bibtex(&mut registry);
    let mut citation_map = serde_json::Map::new();
    for p in registry.iter().filter(|p| !p.abstract_.is_empty()) {
        citation_map.insert(
            p.citation_key.clone(),
            json!({"citation_key": p.citation_key, "title": p.title, "authors": p.authors, "venue": p.venue, "year": p.year, "abstract": p.abstract_.trim()}),
        );
    }

    log!("🔄 Injecting citations back into Outline...");
    let mut updated = outline.clone();
    inject_citations(&mut updated, &registry);

    log!("✍️  Phase 3: Writing Introduction & Related Work...");
    let payload = json!({
        "template.tex": read_to_string(paths.template),
        "intro_related_work_plan": updated.get("intro_related_work_plan").cloned().unwrap_or(json!({})),
        "project_idea": read_to_string(paths.idea),
        "project_experimental_log": read_to_string(paths.log),
        "citation_checklist": registry.iter().map(|p| p.citation_key.clone()).collect::<Vec<_>>(),
        "collected_papers": registry.iter().map(Paper::dump).collect::<Vec<_>>(),
    });
    let system = pyformat(
        prompts::LITERATURE_WRITER_SYSTEM,
        &[
            ("paper_count", registry.len().to_string()),
            ("min_cite_paper_count", ((registry.len() as f64 * 0.9) as usize).to_string()),
            ("cutoff_date", cutoff.to_string()),
        ],
    );
    let parts = [Part::text("Generate the LaTeX for Introduction and Related Work sections."), Part::text(payload.to_string())];
    let latex = llm::call(model, &parts, &Opts::system(system), |s| Some(util::parse_latex(s)), true)?.1.unwrap_or_default();

    util::write_string(paths.output_dir.join("updated_template.tex"), &latex)?;
    util::write_string(paths.output_dir.join("references.bib"), &bibtex)?;
    util::write_json(paths.output_dir.join("citation_map.json"), &Value::Object(citation_map))?;
    util::write_json(paths.output_dir.join("outline_v1.json"), &updated)?;
    log!("✅ Done! Literature Review Outputs saved to {}/", paths.output_dir.display());
    let _ = Regex::new(""); // regex used by sibling modules; keep dependency explicit
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_match_python() {
        let a = vec![json!({"name": "Alexander Kirillov"})];
        assert_eq!(generate_key(&a, Some(2023), "Segment Anything").unwrap(), "Kirillov2023SegmentAnything");
        assert_eq!(generate_key(&[], None, "The Study of a Thing").unwrap(), "Unknown2024Thing");
        assert_eq!(normalize_title("SAM 2: Segment-Anything!"), "sam2segmentanything");
    }
    #[test]
    fn cutoff_allowed() {
        assert!(is_paper_allowed(&json!({"publicationDate": "2024-10-05"}), "2024-11"));
        assert!(!is_paper_allowed(&json!({"publicationDate": "2024-12-01"}), "2024-11"));
        assert!(!is_paper_allowed(&json!({"year": 2025}), "2024-11"));
        assert!(is_paper_allowed(&json!({}), "2024-11"));
    }
}
