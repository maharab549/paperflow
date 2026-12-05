//! Plotting agent (port of methods/agents/plotting_agent.py + utils/paper_banana_utils.py).
//! Plots: the model writes a chart spec which charts.rs renders natively.
//! Diagrams: Gemini image generation, exactly as upstream.

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::agents::charts::render_chart;
use crate::llm::{self, Opts, Part};
use crate::prompts;
use crate::util::{self, jstr, read_to_string};

pub struct FigureResult {
    pub meta: Value,
    pub image: Option<Vec<u8>>,
}

fn image_mime(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => "image/png",
    }
}

fn gather_raw_content(materials: &Path, data_source: &str) -> String {
    let mut files: Vec<_> = std::fs::read_dir(materials).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    files.sort();
    let mut raw = String::new();
    for p in &files {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if !name.ends_with(".md") {
            continue;
        }
        let lower = name.to_lowercase();
        let matched = (data_source.contains("idea") && lower.contains("idea"))
            || (data_source.contains("experiment") && lower.contains("experiment"))
            || data_source.contains(&lower);
        if matched {
            raw += &format!("\n--- {name} ---\n{}", read_to_string(p));
        }
    }
    if raw.is_empty() {
        for name in ["experimental_log.md", "idea_sparse.md"] {
            let p = materials.join(name);
            if p.exists() {
                raw += &format!("\n--- {name} ---\n{}", read_to_string(&p));
            }
        }
    }
    raw
}

fn visualize(task: &str, desc: &str, model: &str, image_model: &str, aspect: &str, tag: &str) -> Option<Vec<u8>> {
    if task == "plot" {
        let parts = [Part::text(prompts::CHART_SPEC_SYSTEM), Part::text(format!("{}{}", prompts::CHART_SPEC_INSTRUCTIONS, desc))];
        let spec = match llm::call_json(model, &parts, &Opts::default()) {
            Ok(s) => s,
            Err(e) => {
                log!("[{tag}] Chart spec generation failed: {e}");
                return None;
            }
        };
        match render_chart(&spec, aspect) {
            Ok(png) => Some(png),
            Err(e) => {
                log!("[{tag}] Error rendering chart spec: {e}");
                None
            }
        }
    } else {
        let prompt =
            format!("Render an image based on the following detailed description: {desc}\n Note that do not include figure titles in the image. Diagram: ");
        llm::generate_image(image_model, &prompt, aspect, Some(prompts::DIAGRAM_VISUALIZER))
    }
}

fn critique(task: &str, raw: &str, intent: &str, desc: &str, img: Option<&[u8]>, model: &str) -> anyhow::Result<(String, String)> {
    let (system, target, ctx) = if task == "plot" {
        (prompts::PLOT_CRITIC, "Target Plot for Critique:", ["Raw Data", "Visual Intent"])
    } else {
        (prompts::DIAGRAM_CRITIC, "Target Diagram for Critique:", ["Methodology Section", "Figure Caption"])
    };
    let mut parts = vec![Part::text(system), Part::text(target)];
    match img.filter(|b| b.len() > 100) {
        Some(b) => parts.push(Part::Bytes { mime: image_mime(b).into(), data: b.to_vec() }),
        None => parts.push(Part::text(
            "\n[SYSTEM NOTICE] The plot image could not be generated based on the current description (likely due to invalid code). Please check the description for errors (e.g., syntax issues, missing data) and provide a revised version.",
        )),
    }
    parts.push(Part::text(format!("\nDetailed Description: {desc}\n{}: {raw}\n{}: {intent}\nYour Output:", ctx[0], ctx[1])));
    let resp = llm::call_text(model, &parts, &Opts::default())?;
    let cleaned = resp.replace("```json", "").replace("```", "");
    let parsed = util::parse_json_results(cleaned.trim()).filter(|v| v.is_object()).unwrap_or(json!({}));
    let suggestions = parsed.get("critic_suggestions").map(util::py_str).unwrap_or_else(|| "No changes needed.".into());
    let mut revised = parsed.get("revised_description").map(util::py_str).unwrap_or_else(|| "No changes needed.".into());
    if revised.trim() == "No changes needed." {
        revised = desc.to_string();
    }
    Ok((revised, suggestions))
}

fn caption(task: &str, raw: &str, intent: &str, desc: &str, img: Option<&[u8]>, model: &str) -> anyhow::Result<String> {
    let prompt = format!(
        "\n    ## INPUT DATA\n    -   Task Type: {task}\n    -   Contextual Section: {raw}\n    -   Overall Figure Intent: {intent}\n    -   Detailed Figure Description: {desc}\n    \n    Please provide the final caption for this figure based on the system instructions.\n    Requirements:\n    - The caption should be concise and informative, and can be directly used as a caption for academic papers.\n    - The caption MUST NOT contain a \"Figure X:\" or \"Caption X:\" prefix, as the latex template will add it automatically.\n    - The caption MUST NOT contain any markdown formatting (like bold, italics, etc), it should be plain text.\n    \n    Respond with the plain text caption only.\n    "
    );
    let mut parts = vec![Part::text(prompt)];
    if let Some(b) = img.filter(|b| b.len() > 100) {
        parts.push(Part::Bytes { mime: image_mime(b).into(), data: b.to_vec() });
    }
    let mut res = llm::call_text(model, &parts, &Opts::default().temp(0.5))?;
    if let Some(r) = res.strip_prefix("Caption:") {
        res = r.trim().to_string();
    } else if let Some(r) = res.strip_prefix("**Caption:**") {
        res = r.trim().to_string();
    }
    Ok(res)
}

fn process_figure(plan: &Value, materials: &Path, model: &str, image_model: &str, rounds: usize) -> anyhow::Result<FigureResult> {
    let id = plan.get("figure_id").map(util::py_str).unwrap_or_else(|| "Unknown".into());
    log!("Processing figure: {id}");
    let title = jstr(plan, "title");
    let plot_type = jstr(plan, "plot_type").to_lowercase();
    let data_source = jstr(plan, "data_source").to_lowercase();
    let objective = jstr(plan, "objective");
    let aspect = plan.get("aspect_ratio").and_then(|v| v.as_str()).unwrap_or("16:9").to_string();
    let task = if plot_type == "plot" || plot_type == "diagram" {
        plot_type.clone()
    } else if plot_type.contains("chart") || plot_type.contains("plot") {
        "plot".into()
    } else {
        "diagram".into()
    };
    let raw = gather_raw_content(materials, &data_source);
    let intent = format!("Title: {title}\nObjective: {objective}");

    log!("[{id}] Retrieving few-shot examples...");
    log!("[{id}] No PaperBanana reference set bundled. Proceeding without few-shot.");

    log!("[{id}] Planning figure content...");
    let (planner, content_label, intent_label) = if task == "plot" {
        (prompts::PLOT_PLANNER, "Plot Raw Data", "Visual Intent of the Desired Plot")
    } else {
        (prompts::DIAGRAM_PLANNER, "Methodology Section", "Diagram Caption")
    };
    let mut up = format!(
        "Now, based on the following {} and {}, provide a detailed description for the figure to be generated.\n{content_label}: {raw}\n{intent_label}: {intent}\nDetailed description of the target figure to be generated",
        content_label.to_lowercase(),
        intent_label.to_lowercase()
    );
    if task == "diagram" {
        up += " (do not include figure titles)";
    }
    up += ":";
    let figure_desc = llm::call_text(model, &[Part::text(planner), Part::text(up)], &Opts::default())?.trim().to_string();

    log!("[{id}] Styling figure content...");
    let (stylist, ctx) = if task == "plot" {
        (prompts::PLOT_STYLIST, ["Raw Data", "Visual Intent of the Desired Plot"])
    } else {
        (prompts::DIAGRAM_STYLIST, ["Methodology Section", "Diagram Caption"])
    };
    let sp = format!("Detailed Description: {figure_desc}\nStyle Guidelines: \n{}: {raw}\n{}: {intent}\nYour Output:", ctx[0], ctx[1]);
    let styled = llm::call_text(model, &[Part::text(stylist), Part::text(sp)], &Opts::default())?.trim().to_string();

    log!("[{id}] Generating initial visual with aspect ratio {aspect}...");
    let mut current_desc = styled;
    let mut current_img = visualize(&task, &current_desc, model, image_model, &aspect, &id);
    let mut history = Vec::new();
    for r in 0..rounds {
        log!("[{id}] Running critic round {}/{rounds}...", r + 1);
        match critique(&task, &raw, &intent, &current_desc, current_img.as_deref(), model) {
            Ok((revised, suggestions)) => {
                history.push(json!({"round": r, "suggestions": suggestions, "revised_description": revised}));
                if suggestions.trim() == "No changes needed." {
                    log!("[{id}] Critic round {}: No changes needed. Finishing refinement.", r + 1);
                    break;
                }
                log!("[{id}] Critic round {}: Changes needed. Re-generating based on suggestions...", r + 1);
                current_desc = revised;
                if let Some(img) = visualize(&task, &current_desc, model, image_model, &aspect, &id) {
                    current_img = Some(img);
                }
            }
            Err(e) => {
                log!("[ERROR in {id} Critic Round {}]: {e}", r + 1);
                break;
            }
        }
    }
    log!("[{id}] Generating caption...");
    let cap = caption(&task, &raw, &intent, &current_desc, current_img.as_deref(), model)?;
    let clean = current_desc.replace("**Detailed Description:**", "").replace("Detailed Description:", "").trim().to_string();
    log!("[{id}] Figure processing complete.");
    Ok(FigureResult {
        meta: json!({
            "figure_id": plan.get("figure_id").cloned().unwrap_or(Value::Null),
            "title": title, "task_name": task, "description": clean, "caption": cap,
            "aspect_ratio": aspect, "critic_history": history,
        }),
        image: current_img,
    })
}

/// Runs every figure in the outline's plotting_plan (5 in parallel), saves images to
/// <output_dir>/figures and writes plotting_results.json. Returns the results list.
pub fn run(model: &str, image_model: &str, rounds: usize, outline_path: &Path, materials: &Path, output_file: &Path) -> anyhow::Result<Vec<Value>> {
    let outline: Value = serde_json::from_str(&read_to_string(outline_path))?;
    let plans: Vec<Value> = outline["plotting_plan"].as_array().cloned().unwrap_or_default();
    let queue = Arc::new(Mutex::new(plans.into_iter().enumerate().collect::<Vec<_>>()));
    let results = Arc::new(Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..5 {
            let (queue, results) = (queue.clone(), results.clone());
            s.spawn(move || {
                util::set_thread_stage("plotting");
                loop {
                    let Some((idx, plan)) = queue.lock().unwrap().pop() else { break };
                    match process_figure(&plan, materials, model, image_model, rounds) {
                        Ok(r) => results.lock().unwrap().push((idx, r)),
                        Err(e) => log!("[ERROR] Failed processing {}: {e}", util::py_str(plan.get("figure_id").unwrap_or(&Value::Null))),
                    }
                }
            });
        }
    });
    let mut results = Arc::try_unwrap(results).map(|m| m.into_inner().unwrap()).unwrap_or_default();
    results.sort_by_key(|(i, _)| *i);

    let out_dir = output_file.parent().unwrap_or(Path::new("."));
    let figures_dir = out_dir.join("figures");
    std::fs::create_dir_all(&figures_dir)?;
    let mut list = Vec::new();
    for (_, mut r) in results {
        if let Some(img) = &r.image {
            let ext = if image_mime(img) == "image/jpeg" { "jpg" } else { "png" };
            let id = util::py_str(&r.meta["figure_id"]).replace(' ', "_").to_lowercase();
            let id = util::safe_filename(&id);
            let path = figures_dir.join(format!("{id}.{ext}"));
            match std::fs::write(&path, img) {
                Ok(_) => {
                    log!("Saved figures/{id}.{ext}");
                    r.meta["image_path"] = json!(format!("figures/{id}.{ext}"));
                }
                Err(e) => log!("Failed to save image {id}: {e}"),
            }
        }
        list.push(r.meta);
    }
    util::write_json(output_file, &Value::Array(list.clone()))?;
    Ok(list)
}
