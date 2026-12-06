//! The five screens: Compose, Live run, Library, Result and Settings.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Vec2,
};

use super::*;
use crate::runs::{ComposeInput, Figure, STAGES};

/// One provider's section in a model picker.
pub(super) struct MenuGroup {
    id: &'static str,
    name: &'static str,
    ready: bool,
    presets: Vec<String>,
    /// Models the provider reported in "Test connection".
    fetched: Vec<String>,
}

/// Model picker contents: configured providers first. `image` = diagram models only.
pub(super) fn model_menu(
    s: &crate::settings::Settings,
    fetched: &std::collections::HashMap<&'static str, Vec<crate::models::ModelInfo>>,
    image: bool,
) -> Vec<MenuGroup> {
    let mut groups: Vec<MenuGroup> = crate::providers::PROVIDERS
        .iter()
        .filter_map(|pr| {
            let presets: Vec<String> = if image {
                crate::providers::IMAGE_MODELS.iter().filter(|m| crate::providers::resolve(m).0.id == pr.id).map(|m| m.to_string()).collect()
            } else {
                pr.models.iter().map(|m| m.to_string()).collect()
            };
            let fetched: Vec<String> =
                if image { Vec::new() } else { fetched.get(pr.id).map(|v| v.iter().map(|m| m.id.clone()).collect()).unwrap_or_default() };
            (!presets.is_empty() || !fetched.is_empty()).then(|| MenuGroup { id: pr.id, name: pr.name, ready: s.provider_ready(pr.id), presets, fetched })
        })
        .collect();
    groups.sort_by_key(|g| !g.ready);
    groups
}

fn stage_label(s: &str) -> &'static str {
    match s {
        "outline" => "Outline",
        "literature" => "Literature",
        "plotting" => "Figures",
        "writing" => "Writing",
        "refinement" => "Refinement",
        _ => "Pipeline",
    }
}

fn stage_blurb(s: &str) -> &'static str {
    match s {
        "outline" => "Plan sections & figures",
        "literature" => "Find & verify citations",
        "plotting" => "Render charts & diagrams",
        "writing" => "Draft the LaTeX paper",
        "refinement" => "Review, revise, compile",
        _ => "",
    }
}

/// A problem with a typed model name, and the closest known model if there is one.
fn model_warning(model: &str, menu: &[MenuGroup]) -> Option<(String, Option<String>)> {
    let m = model.trim();
    if m.is_empty() {
        return None;
    }
    let suggest = |pool: &mut dyn Iterator<Item = &String>| -> Option<String> {
        pool.map(|c| (crate::util::fuzz_ratio(&m.to_lowercase(), &c.to_lowercase()), c))
            .filter(|(r, _)| *r >= 60)
            .max_by_key(|(r, _)| *r)
            .map(|(_, c)| c.clone())
    };
    let all = || menu.iter().flat_map(|g| g.presets.iter().chain(g.fetched.iter()));
    if !crate::providers::recognized(m) {
        let s = suggest(&mut all());
        return Some(("Unknown model name: it would be sent to Gemini.".into(), s));
    }
    let pid = crate::providers::resolve(m).0.id;
    let g = menu.iter().find(|g| g.id == pid)?;
    if !g.ready {
        return Some((format!("No {} key yet. Add it in Settings.", g.name), None));
    }
    if !g.fetched.is_empty() && !g.fetched.iter().any(|x| x == m) && !g.presets.iter().any(|x| x == m) {
        let s = suggest(&mut g.fetched.iter().chain(g.presets.iter()));
        return Some((format!("Not in {}'s model list.", g.name), s));
    }
    None
}

fn model_field(ui: &mut egui::Ui, value: &mut String, menu: &[MenuGroup], hint: &str) -> bool {
    model_field_ex(ui, value, menu, hint, false)
}

/// Model name field with a provider-grouped picker. `multi` = comma-separated list (picks are appended).
fn model_field_ex(ui: &mut egui::Ui, value: &mut String, menu: &[MenuGroup], hint: &str, multi: bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let w = ui.available_width() - 66.0; // ▾ button + spacing + field margins
        changed |= ui.add(TextEdit::singleline(value).desired_width(w).hint_text(hint.to_string()).margin(Margin::symmetric(10, 7))).changed();
        ui.menu_button("▾", |ui| {
            ui.set_min_width(280.0);
            ScrollArea::vertical().max_height(440.0).show(ui, |ui| {
                let mut pick = |ui: &mut egui::Ui, m: &str| {
                    let selected = if multi { crate::llm::split_models(value).iter().any(|x| x == m) } else { value == m };
                    if ui.selectable_label(selected, m).clicked() {
                        if multi {
                            let mut list = crate::llm::split_models(value);
                            if !list.iter().any(|x| x == m) {
                                list.push(m.to_string());
                            }
                            *value = list.join(", ");
                        } else {
                            *value = m.to_string();
                        }
                        changed = true;
                        ui.close();
                    }
                };
                for (i, g) in menu.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    let head = if g.ready { RichText::new(g.name).strong() } else { RichText::new(format!("{} · no key", g.name)).weak() };
                    ui.label(head.size(12.0));
                    for m in &g.presets {
                        pick(ui, m);
                    }
                    if !g.fetched.is_empty() {
                        ui.menu_button(format!("All {} models ({})", g.name, g.fetched.len()), |ui| {
                            ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                                for m in &g.fetched {
                                    pick(ui, m);
                                }
                            });
                        });
                    }
                }
                ui.separator();
                ui.label(RichText::new("Any model works: type its name, or provider:model\n(e.g. ollama:llama3.3, openrouter:x-ai/grok-4)").size(11.0).weak());
            });
        });
    });
    let names = if multi { crate::llm::split_models(value) } else { vec![value.trim().to_string()] };
    for name in names {
        if let Some((msg, suggestion)) = model_warning(&name, menu) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("⚠ {msg}")).size(12.0).color(Color32::from_rgb(0xc0, 0x7a, 0x1a)));
                if let Some(sug) = suggestion
                    && ui.link(RichText::new(format!("Use {sug}")).size(12.0)).clicked()
                {
                    *value = if multi {
                        crate::llm::split_models(value).into_iter().map(|x| if x == name { sug.clone() } else { x }).collect::<Vec<_>>().join(", ")
                    } else {
                        sug
                    };
                    changed = true;
                }
            });
        }
    }
    changed
}

/// "Best quality / Balanced / Budget" buttons. Returns the picked preset's models.
fn preset_row(ui: &mut egui::Ui, p: Pal, s: &crate::settings::Settings) -> Option<crate::providers::PresetModels> {
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Preset").size(12.5).color(p.weak));
        for kind in crate::providers::Preset::ALL {
            let preset = crate::providers::preset(kind, |id| s.provider_ready(id));
            let btn = egui::Button::new(RichText::new(kind.label()).size(12.5)).corner_radius(8);
            let tip = match &preset {
                Some(m) => format!("{}: writer {}, reviewers {}", kind.blurb(), m.writer, if m.reflection.is_empty() { "same" } else { &m.reflection }),
                None => "Add a provider key first".into(),
            };
            if ui.add_enabled(preset.is_some(), btn).on_hover_text(tip).clicked() {
                out = preset;
            }
        }
    });
    out
}

fn text_field(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY).hint_text(hint.to_string()).margin(Margin::symmetric(10, 7)))
}

fn check_row(ui: &mut egui::Ui, p: Pal, ok: bool, text: &str, optional: bool) {
    ui.horizontal(|ui| {
        let (icon, c) = if ok {
            ("✔", p.ok)
        } else if optional {
            ("○", p.warn)
        } else {
            ("✕", p.err)
        };
        ui.label(RichText::new(icon).color(c).size(13.0));
        ui.label(RichText::new(text).size(13.0).color(if ok { p.text } else { p.weak }));
    });
}

impl StudioApp {
    // =====================================================================
    // Compose
    // =====================================================================
    pub(super) fn compose_view(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                page_header(ui, p, "Compose a paper", "Describe your idea and results. PaperFlow writes, cites, illustrates and compiles the paper.")
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ghost_button(ui, p, "Clear").clicked() {
                    self.confirm = Some(Confirm::ClearDraft);
                }
                if ghost_button(ui, p, "✦ Load example").on_hover_text("Fill in the CVPR example from the PaperOrchestra repo").clicked() {
                    self.load_example();
                }
            });
        });
        ui.add_space(4.0);
        let right_w = 340.0;
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            let left_w = (ui.available_width() - right_w - 22.0).max(380.0);
            ui.allocate_ui_with_layout(Vec2::new(left_w, h), Layout::top_down(Align::Min), |ui| {
                ScrollArea::vertical().id_salt("compose-left").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(left_w - 4.0);
                    self.compose_inputs(ui);
                });
            });
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(Vec2::new(right_w, h), Layout::top_down(Align::Min), |ui| {
                ScrollArea::vertical().id_salt("compose-right").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(right_w - 4.0);
                    self.compose_config(ui);
                });
            });
        });
    }

    fn compose_inputs(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        card(ui, p, |ui| {
            field_label(ui, p, "PAPER TITLE");
            ui.add(
                TextEdit::singleline(&mut self.draft.title)
                    .font(semi(18.0))
                    .desired_width(f32::INFINITY)
                    .hint_text("e.g. Temporal Segment Anything for Audio-Visual Video Segmentation")
                    .margin(Margin::symmetric(12, 9)),
            );
            ui.label(RichText::new("Optional, only used to name the run folder. The pipeline picks the final title.").size(12.0).color(p.weak));
        });
        ui.add_space(12.0);
        let text_card = |ui: &mut egui::Ui, title: &str, sub: &str, hint: &str, text: &mut String, toast: &mut Option<String>| {
            card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| card_title(ui, p, title, sub));
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if ui.add(egui::Button::new(RichText::new("Import file…").size(12.5).color(p.weak)).frame(false)).clicked()
                            && let Some(f) = rfd::FileDialog::new().add_filter("Text / Markdown", &["md", "txt", "markdown", "tex"]).pick_file()
                        {
                            *text = crate::util::read_to_string(&f);
                            *toast = Some(format!("Imported {}", f.file_name().unwrap_or_default().to_string_lossy()));
                        }
                    });
                });
                ui.add(
                    TextEdit::multiline(text)
                        .desired_width(f32::INFINITY)
                        .desired_rows(11)
                        .hint_text(hint.to_string())
                        .margin(Margin::same(12))
                        .lock_focus(false),
                );
                let words = text.split_whitespace().count();
                ui.label(RichText::new(format!("{words} words")).size(11.5).color(p.weak));
            });
        };
        let mut toast = None;
        text_card(
            ui,
            "Research idea",
            "Problem, motivation, method and contributions. Markdown is fine.",
            "## Problem\n…\n## Method\n…\n## Contributions\n…",
            &mut self.draft.idea,
            &mut toast,
        );
        ui.add_space(12.0);
        text_card(
            ui,
            "Experimental log",
            "Setup, datasets, metrics, result tables and ablations. Numbers here become the paper's tables and plots.",
            "## Setup\n…\n## Results\n| Method | Metric |\n|---|---|\n…",
            &mut self.draft.log,
            &mut toast,
        );
        if let Some(t) = toast {
            self.toast(t, ToastKind::Ok);
        }
        ui.add_space(12.0);
        self.figures_card(ui);
        ui.add_space(16.0);
    }

    fn figures_card(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let ctx = ui.ctx().clone();
        let mut remove = None;
        let mut add = false;
        card(ui, p, |ui| {
            card_title(ui, p, "Your figures", "Optional. Add images you already have (PNG/JPG) with a caption. Drag & drop works anywhere.");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                for (i, fig) in self.draft.figures.iter_mut().enumerate() {
                    Frame::new().fill(p.card2).corner_radius(12).inner_margin(Margin::same(10)).show(ui, |ui| {
                        ui.set_width(190.0);
                        ui.vertical(|ui| {
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(190.0, 118.0), Sense::hover());
                            ui.painter().rect_filled(rect, CornerRadius::same(8), p.tint(p.border, 0.4));
                            match self.images.get(&ctx, &fig.path) {
                                (Some(tex), _) => {
                                    let s = tex.size_vec2();
                                    let scale = (rect.width() / s.x).min(rect.height() / s.y);
                                    let r = Rect::from_center_size(rect.center(), s * scale);
                                    egui::Image::new((tex.id(), r.size())).corner_radius(6).paint_at(ui, r);
                                }
                                (None, true) => {
                                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Can't read image", FontId::proportional(12.0), p.err);
                                }
                                (None, false) => {
                                    ui.put(Rect::from_center_size(rect.center(), Vec2::splat(20.0)), egui::Spinner::new());
                                }
                            }
                            // remove button
                            let close = Rect::from_min_size(Pos2::new(rect.right() - 26.0, rect.top() + 4.0), Vec2::splat(22.0));
                            let r = ui.interact(close, ui.id().with(("rm", i)), Sense::click());
                            ui.painter().circle_filled(close.center(), 11.0, Color32::from_black_alpha(if r.hovered() { 200 } else { 140 }));
                            ui.painter().text(close.center(), egui::Align2::CENTER_CENTER, "✕", FontId::proportional(11.0), Color32::WHITE);
                            if r.on_hover_text("Remove").clicked() {
                                remove = Some(i);
                            }
                            let name = fig.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                            ui.add(egui::Label::new(RichText::new(name).size(12.0).color(p.weak)).truncate());
                            ui.add(
                                TextEdit::multiline(&mut fig.caption)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Caption…")
                                    .margin(Margin::same(6)),
                            );
                        });
                    });
                }
                // add tile
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(206.0, if self.draft.figures.is_empty() { 96.0 } else { 222.0 }), Sense::click());
                let hovered = resp.hovered();
                let c = if hovered { p.text } else { p.weak };
                let _ = hovered;
                dashed_rect(ui.painter(), rect, p.tint(c, 0.7));
                ui.painter().text(rect.center() - Vec2::new(0.0, 12.0), egui::Align2::CENTER_CENTER, "+", FontId::proportional(26.0), c);
                ui.painter().text(rect.center() + Vec2::new(0.0, 16.0), egui::Align2::CENTER_CENTER, "Add figures", semi(13.5), p.weak);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    add = true;
                }
            });
        });
        if let Some(i) = remove {
            let f = self.draft.figures.remove(i);
            self.images.forget(&f.path);
        }
        if add && let Some(files) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg"]).pick_files() {
            for f in files {
                if !self.draft.figures.iter().any(|d| d.path == f) {
                    self.draft.figures.push(DraftFigure { path: f, caption: String::new() });
                }
            }
        }
    }

    fn compose_config(&mut self, ui: &mut egui::Ui) {
        let text_menu = model_menu(&self.settings, &self.fetched_models, false);
        let image_menu = model_menu(&self.settings, &self.fetched_models, true);
        let p = self.pal;
        card(ui, p, |ui| {
            card_title(ui, p, "Configuration", "");
            field_label(ui, p, "TEMPLATE");
            let custom = !self.draft.custom_template.is_empty();
            let selected = if custom {
                format!("Custom: {}", Path::new(&self.draft.custom_template).file_name().unwrap_or_default().to_string_lossy())
            } else {
                self.draft.template.to_uppercase()
            };
            let mut pick_custom = false;
            egui::ComboBox::from_id_salt("template").width(ui.available_width()).selected_text(selected).show_ui(ui, |ui| {
                for t in &self.templates {
                    if ui.selectable_label(!custom && self.draft.template == *t, t.to_uppercase()).clicked() {
                        self.draft.template = t.clone();
                        self.draft.custom_template.clear();
                    }
                }
                ui.separator();
                if ui.selectable_label(custom, "Custom template folder…").clicked() {
                    pick_custom = true;
                }
            });
            if pick_custom && let Some(dir) = rfd::FileDialog::new().set_title("Folder with template.tex, guidelines.md and style files").pick_folder() {
                if dir.join("template.tex").exists() && dir.join("guidelines.md").exists() {
                    self.draft.custom_template = dir.to_string_lossy().into_owned();
                } else {
                    self.toast("That folder needs template.tex and guidelines.md", ToastKind::Err);
                }
            }

            field_label(ui, p, "WRITER MODEL");
            if let Some(m) = preset_row(ui, p, &self.settings) {
                self.draft.writer_model = m.writer;
                self.draft.reflection_model = m.reflection;
                self.draft.plotting_model = m.plotting;
            }
            model_field(ui, &mut self.draft.writer_model, &text_menu, "gemini-3.1-pro-preview");

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Generate figures").font(semi(14.0)).color(p.text));
                    ui.add_space(-8.0);
                    ui.label(RichText::new("Charts from your data + AI diagrams").size(12.0).color(p.weak));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    toggle(ui, p, &mut self.draft.use_plotting);
                });
            });
            if self.draft.use_plotting {
                field_label(ui, p, "FIGURE CRITIC ROUNDS");
                ui.add(egui::Slider::new(&mut self.draft.critic_rounds, 0..=5));
            }
            field_label(ui, p, "LITERATURE CUTOFF");
            text_field(ui, &mut self.draft.research_cutoff, &format!("YYYY-MM (default {})", chrono::Local::now().format("%Y-%m")));

            ui.add_space(2.0);
            egui::CollapsingHeader::new(RichText::new("Advanced models").font(semi(13.5)).color(p.weak)).id_salt("adv").show(ui, |ui| {
                field_label(ui, p, "REVIEW / REFINEMENT MODEL");
                model_field(ui, &mut self.draft.reflection_model, &text_menu, "same as writer");
                field_label(ui, p, "FIGURE PLANNING MODEL");
                model_field(ui, &mut self.draft.plotting_model, &text_menu, "same as writer");
                field_label(ui, p, "IMAGE MODEL (diagrams)");
                model_field(ui, &mut self.draft.image_model, &image_menu, "gemini-3-pro-image-preview");
            });
        });
        ui.add_space(12.0);

        let writer = if self.draft.writer_model.trim().is_empty() { "gemini-3.1-pro-preview" } else { self.draft.writer_model.trim() };
        let writer_provider = crate::providers::resolve(writer).0.name;
        let has_key = self.settings.model_ready(writer);
        let latex = self.latex_found.get_or_insert_with(|| crate::pdf::find_latex_bin(&self.settings.latex_bin_dir)).is_some();
        let idea_ok = !self.draft.idea.trim().is_empty();
        let log_ok = !self.draft.log.trim().is_empty();
        let running = self.running();
        let mut go = false;
        let mut goto_settings = false;
        let mut goto_live = false;
        card(ui, p, |ui| {
            card_title(ui, p, "Ready to write?", "");
            check_row(
                ui,
                p,
                has_key,
                &if has_key { format!("{writer_provider} key configured") } else { format!("{writer_provider} key missing (writer model)") },
                false,
            );
            check_row(ui, p, latex, if latex { "LaTeX found" } else { "LaTeX not found (PDF step will fail)" }, true);
            check_row(ui, p, idea_ok, "Research idea", false);
            check_row(ui, p, log_ok, "Experimental log", false);
            ui.add_space(6.0);
            if running {
                ui.label(RichText::new("A paper is being written right now.").size(13.0).color(p.weak));
                if primary_button(ui, p, "View live run →", true, ui.available_width()).clicked() {
                    goto_live = true;
                }
            } else if !has_key {
                if primary_button(ui, p, "Add API key in Settings →", true, ui.available_width()).clicked() {
                    goto_settings = true;
                }
            } else if primary_button(ui, p, "✦  Write paper", idea_ok && log_ok, ui.available_width()).clicked() {
                go = true;
            }
            ui.label(RichText::new("A full run takes about 30–60 minutes and makes many model calls.").size(11.5).color(p.weak));
        });
        if goto_settings {
            self.settings_edit = self.settings.clone();
            self.view = View::Settings;
        }
        if goto_live {
            self.view = View::Live;
        }
        if go {
            self.start(ui.ctx().clone());
        }
    }

    pub(super) fn load_example(&mut self) {
        let dir = crate::assets::examples_dir();
        let Some(ex) = crate::util::read_json(dir.join("cvpr_example.json")) else {
            self.toast("Example not found", ToastKind::Err);
            return;
        };
        self.draft.title = "TSAM: Temporal Segment Anything".into();
        self.draft.idea = ex["idea"].as_str().unwrap_or("").into();
        self.draft.log = ex["log"].as_str().unwrap_or("").into();
        self.draft.figures.clear();
        if let Some(fp) = ex["figure_path"].as_str() {
            let path = dir.join(fp);
            if path.exists() {
                self.draft.figures.push(DraftFigure { path, caption: ex["figure_caption"].as_str().unwrap_or("").into() });
            }
        }
        self.draft.template = "cvpr2025".into();
        self.draft.custom_template.clear();
        self.toast("Loaded the CVPR example", ToastKind::Ok);
    }

    pub(super) fn start(&mut self, ctx: egui::Context) {
        if self.running() {
            self.toast("A paper is already being written. Cancel it first.", ToastKind::Err);
            return;
        }
        let d = &self.draft;
        let template_dir = if d.custom_template.is_empty() { crate::assets::templates_dir().join(&d.template) } else { PathBuf::from(&d.custom_template) };
        let input = ComposeInput {
            title: d.title.trim().to_string(),
            idea: d.idea.clone(),
            log: d.log.clone(),
            figures: d
                .figures
                .iter()
                .map(|f| Figure {
                    path: f.path.clone(),
                    name: f.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    caption: f.caption.trim().to_string(),
                })
                .collect(),
            template_dir,
            writer_model: d.writer_model.trim().to_string(),
            reflection_model: d.reflection_model.trim().to_string(),
            plotting_model: d.plotting_model.trim().to_string(),
            image_model: d.image_model.trim().to_string(),
            research_cutoff: d.research_cutoff.trim().to_string(),
            use_plotting: d.use_plotting,
            critic_rounds: d.critic_rounds,
        };
        match crate::runs::start_run(&self.settings, input, ctx) {
            Ok(run) => {
                self.run = Some(run);
                self.log_filter = None;
                self.view = View::Live;
                self.toast("Started. You can keep using the app while it writes.", ToastKind::Ok);
            }
            Err(e) => self.toast(format!("{e:#}"), ToastKind::Err),
        }
    }

    // =====================================================================
    // Live run
    // =====================================================================
    pub(super) fn live_view(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(run) = &self.run else {
            page_header(ui, p, "Live run", "Nothing is running.");
            return;
        };
        let state = run.state.clone();
        let started = run.started;
        let dir = run.run_dir.clone();
        let title = if run.title.is_empty() { "Untitled paper".to_string() } else { run.title.clone() };
        let use_plotting = run.use_plotting;
        let running = run.running();
        let st = state.lock().unwrap();
        let ended = st.ended;
        let elapsed = ended.unwrap_or_else(crate::runs::now_secs) - started;

        let mut cancel = false;
        let mut open_result = false;
        let mut new_paper = false;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&title).font(serif(32.0)).extra_letter_spacing(-0.4).color(p.text));
                    let (txt, c) = if running {
                        ("RUNNING", p.accent)
                    } else if st.success {
                        ("DONE", p.ok)
                    } else if st.cancelled {
                        ("CANCELLED", p.warn)
                    } else {
                        ("FAILED", p.err)
                    };
                    pill(ui, p, txt, c);
                });
                ui.add_space(-6.0);
                let mut sub = format!("Started {} · {} elapsed", fmt_time(started), fmt_duration(elapsed));
                if st.retries > 0 {
                    sub += &format!(" · attempt {} of 3", st.retries + 1);
                }
                ui.label(RichText::new(sub).color(p.weak));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if running {
                    if danger_button(ui, p, "■  Stop").clicked() {
                        cancel = true;
                    }
                } else {
                    if primary_button(ui, p, if st.success { "Open result →" } else { "View details →" }, true, 0.0).clicked() {
                        open_result = true;
                    }
                    if ghost_button(ui, p, "New paper").clicked() {
                        new_paper = true;
                    }
                }
                if ghost_button(ui, p, "📁 Folder").clicked() {
                    crate::util::open_with_shell(&dir);
                }
            });
        });
        ui.add_space(6.0);

        // ---- stage stepper ------------------------------------------------
        card(ui, p, |ui| {
            let n = STAGES.len();
            let w = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 92.0), Sense::hover());
            let step = w / n as f32;
            let t = ui.input(|i| i.time) as f32;
            let centers: Vec<Pos2> = (0..n).map(|i| Pos2::new(rect.left() + step * (i as f32 + 0.5), rect.top() + 24.0)).collect();
            let painter = ui.painter();
            for i in 0..n - 1 {
                let s = st.stages.get(STAGES[i]).map(String::as_str).unwrap_or("pending");
                let done = matches!(s, "done" | "skipped");
                let a = centers[i] + Vec2::new(24.0, 0.0);
                let b = centers[i + 1] - Vec2::new(24.0, 0.0);
                painter.line_segment([a, b], Stroke::new(1.5, if done { p.text } else { p.border }));
            }
            for (i, name) in STAGES.iter().enumerate() {
                let s = st.stages.get(*name).map(String::as_str).unwrap_or("pending");
                let c = centers[i];
                let sc = p.stage_color(name);
                match s {
                    "done" => {
                        painter.circle_filled(c, 18.0, p.text);
                        painter.text(c, egui::Align2::CENTER_CENTER, "✔", FontId::proportional(14.0), p.bg);
                    }
                    "active" => {
                        let _ = sc;
                        let pulse = 0.5 + 0.5 * (t * 2.5).sin();
                        painter.circle_filled(c, 18.0 + 5.0 * pulse, p.tint(p.accent, 0.12 * (1.0 - pulse) + 0.04));
                        painter.circle_filled(c, 18.0, p.accent);
                        let a0 = t * 4.0;
                        let pts: Vec<Pos2> = (0..20).map(|k| a0 + k as f32 * 0.12).map(|a| c + Vec2::new(a.cos(), a.sin()) * 9.0).collect();
                        painter.add(egui::Shape::line(pts, Stroke::new(2.2, Color32::WHITE)));
                    }
                    "failed" | "error" => {
                        painter.circle_filled(c, 18.0, p.err);
                        painter.text(c, egui::Align2::CENTER_CENTER, "✕", FontId::proportional(15.0), Color32::WHITE);
                    }
                    "cancelled" => {
                        painter.circle_filled(c, 18.0, p.warn);
                        painter.text(c, egui::Align2::CENTER_CENTER, "■", FontId::proportional(12.0), Color32::WHITE);
                    }
                    "skipped" => {
                        painter.circle_stroke(c, 17.0, Stroke::new(1.5, p.border));
                        painter.text(c, egui::Align2::CENTER_CENTER, "–", FontId::proportional(16.0), p.weak);
                    }
                    _ => {
                        painter.circle_filled(c, 18.0, p.card2);
                        painter.text(c, egui::Align2::CENTER_CENTER, format!("{}", i + 1), serif(15.0), p.weak);
                    }
                }
                let label_c = if s == "active" {
                    p.text
                } else if s == "pending" || s == "skipped" {
                    p.weak
                } else {
                    p.text
                };
                painter.text(c + Vec2::new(0.0, 32.0), egui::Align2::CENTER_TOP, stage_label(name), semi(14.0), label_c);
                let _ = sc;
                let blurb = if *name == "plotting" && !use_plotting { "Skipped" } else { stage_blurb(name) };
                painter.text(c + Vec2::new(0.0, 51.0), egui::Align2::CENTER_TOP, blurb, FontId::proportional(11.5), p.weak);
            }
            if running {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            }
        });

        if !st.hint.is_empty() {
            ui.add_space(10.0);
            Frame::new().fill(p.tint(p.err, 0.1)).stroke(Stroke::new(1.0, p.tint(p.err, 0.4))).corner_radius(12).inner_margin(Margin::symmetric(16, 12)).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("⚠").color(p.err).size(18.0));
                        ui.add(egui::Label::new(RichText::new(&st.hint).color(p.text)).wrap());
                    });
                },
            );
        } else if !running && st.success {
            ui.add_space(10.0);
            Frame::new().fill(p.tint(p.ok, 0.1)).stroke(Stroke::new(1.0, p.tint(p.ok, 0.4))).corner_radius(12).inner_margin(Margin::symmetric(16, 12)).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("✔").color(p.ok).size(18.0));
                        ui.label(RichText::new(format!("Your paper is ready, finished in {}.", fmt_duration(elapsed))).color(p.text));
                    });
                },
            );
        }
        ui.add_space(10.0);

        // ---- log + insights ---------------------------------------------------
        let mut copy = false;
        let insights_w = 300.0;
        let avail = ui.available_size();
        let mut insights_rect = None;
        ui.horizontal_top(|ui| {
            let log_w = (avail.x - insights_w - 14.0).max(360.0);
            ui.allocate_ui_with_layout(Vec2::new(log_w, avail.y), Layout::top_down(Align::Min), |ui| {
                ui.set_width(log_w);
                code_card(ui, p, |ui| {
                    ui.horizontal(|ui| {
                        // window chrome dots
                        for c in [p.accent, p.amber, p.teal] {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.5, c);
                        }
                        ui.add_space(4.0);
                        ui.label(RichText::new("pipeline.log").monospace().size(12.5).color(p.on_code_soft));
                        ui.add_space(10.0);
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let mut chip = |ui: &mut egui::Ui, label: &str, key: Option<&str>| {
                            let sel = self.log_filter.as_deref() == key;
                            let txt = RichText::new(label).font(semi(12.5)).color(if sel { p.on_code } else { p.on_code_soft });
                            let b = egui::Button::new(txt)
                                .fill(if sel { p.code_elev } else { Color32::TRANSPARENT })
                                .stroke(Stroke::NONE)
                                .corner_radius(6)
                                .min_size(Vec2::new(0.0, 26.0));
                            if ui.add(b).clicked() {
                                self.log_filter = key.map(str::to_string);
                            }
                        };
                        chip(ui, "All", None);
                        for s in STAGES {
                            chip(ui, stage_label(s), Some(s));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("Copy").font(semi(12.5)).color(p.on_code_soft)).frame(false)).clicked() {
                                copy = true;
                            }
                            ui.label(RichText::new(format!("{} lines", st.lines.len())).monospace().size(11.5).color(p.on_code_soft));
                        });
                    });
                    let idx: Vec<usize> =
                        st.lines.iter().enumerate().filter(|(_, (s, _))| self.log_filter.as_deref().is_none_or(|f| f == s)).map(|(i, _)| i).collect();
                    let row_h = 19.0;
                    Frame::new().fill(p.code_soft).corner_radius(8).inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let h = (ui.available_height() - 6.0).max(160.0);
                        ScrollArea::both().id_salt("live-log").max_height(h).auto_shrink([false, false]).stick_to_bottom(true).show_rows(
                            ui,
                            row_h,
                            idx.len(),
                            |ui, range| {
                                for &i in &idx[range] {
                                    let (stage, text) = &st.lines[i];
                                    ui.horizontal(|ui| {
                                        ui.set_height(row_h - 4.0);
                                        let c = p.stage_color(stage);
                                        ui.label(RichText::new(format!("{:<10}", stage_label(stage))).monospace().size(12.0).color(c));
                                        let tc = if text.contains('❌') || text.contains("Error") || text.contains("error") {
                                            Color32::from_rgb(230, 120, 110)
                                        } else if text.contains('⚠') {
                                            p.amber
                                        } else if text.contains('✅') {
                                            p.ok
                                        } else {
                                            p.on_code
                                        };
                                        ui.add(egui::Label::new(RichText::new(text).monospace().size(12.5).color(tc)).extend());
                                    });
                                }
                            },
                        );
                        if idx.is_empty() {
                            ui.label(RichText::new(if running { "Waiting for output…" } else { "No output." }).monospace().color(p.on_code_soft));
                        }
                    });
                });
            });
            let (r, _) = ui.allocate_exact_size(Vec2::new(insights_w, avail.y), Sense::hover());
            insights_rect = Some(r);
        });
        if copy {
            let text: String = st.lines.iter().map(|(s, t)| format!("[{s}] {t}\n")).collect();
            ui.ctx().copy_text(text);
        }
        drop(st);
        if let Some(r) = insights_rect {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min)));
            self.live_insights(&mut child);
        }
        if copy {
            self.toast("Log copied to clipboard", ToastKind::Ok);
        }
        if cancel {
            self.confirm = Some(Confirm::CancelRun);
        }
        if open_result {
            self.open_result(dir);
        } else if new_paper {
            self.view = View::Compose;
        }
    }

    // =====================================================================
    // Library
    // =====================================================================
    pub(super) fn library_view(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        if self.runs_stamp.is_none() {
            self.refresh_runs();
        }
        ui.horizontal(|ui| {
            ui.vertical(|ui| page_header(ui, p, "Library", &format!("{} papers in {}", self.runs.len(), self.settings.output_root)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ghost_button(ui, p, "⟳ Refresh").clicked() {
                    self.refresh_runs();
                }
                if ghost_button(ui, p, "📁 Open folder").clicked() {
                    let _ = std::fs::create_dir_all(&self.settings.output_root);
                    crate::util::open_with_shell(Path::new(&self.settings.output_root));
                }
                ui.add(TextEdit::singleline(&mut self.search).hint_text("🔍  Search papers").desired_width(240.0).margin(Margin::symmetric(10, 7)));
            });
        });
        // filter chips, sort, view toggle
        ui.horizontal(|ui| {
            for (key, label) in [("all", "All"), ("done", "Done"), ("running", "Running"), ("failed", "Failed"), ("other", "Stopped")] {
                let count = self.runs.iter().filter(|r| status_matches(&r.status, key)).count();
                let sel = self.lib_filter == key;
                let b = egui::Button::new(RichText::new(format!("{label}  {count}")).font(semi(13.5)).color(if sel { p.text } else { p.weak }))
                    .fill(if sel { p.card2 } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(8)
                    .min_size(Vec2::new(0.0, 32.0));
                if ui.add(b).clicked() {
                    self.lib_filter = key.to_string();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (grid, icon, tip) in [(false, "☰", "List view"), (true, "▦", "Grid view")] {
                    let sel = self.lib_grid == grid;
                    if ui
                        .add(
                            egui::Button::new(RichText::new(icon).color(if sel { p.text } else { p.weak }))
                                .fill(if sel { p.card2 } else { Color32::TRANSPARENT })
                                .stroke(Stroke::NONE)
                                .corner_radius(8),
                        )
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.lib_grid = grid;
                    }
                }
                let sorts = ["Newest first", "Oldest first", "Title A–Z", "Longest run"];
                egui::ComboBox::from_id_salt("lib-sort").selected_text(sorts[self.lib_sort]).width(140.0).show_ui(ui, |ui| {
                    for (i, s) in sorts.iter().enumerate() {
                        ui.selectable_value(&mut self.lib_sort, i, *s);
                    }
                });
            });
        });
        ui.add_space(4.0);
        let q = self.search.to_lowercase();
        let mut runs: Vec<_> = self
            .runs
            .iter()
            .filter(|r| status_matches(&r.status, &self.lib_filter))
            .filter(|r| q.is_empty() || r.title.to_lowercase().contains(&q) || r.model.to_lowercase().contains(&q))
            .cloned()
            .collect();
        match self.lib_sort {
            1 => runs.sort_by(|a, b| a.started.total_cmp(&b.started)),
            2 => runs.sort_by_key(|r| r.title.to_lowercase()),
            3 => runs.sort_by(|a, b| (b.ended.unwrap_or(b.started) - b.started).total_cmp(&(a.ended.unwrap_or(a.started) - a.started))),
            _ => runs.sort_by(|a, b| b.started.total_cmp(&a.started)),
        }
        if self.runs.is_empty() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("📄").size(48.0));
                ui.label(RichText::new("No papers yet").font(serif(30.0)).color(p.text));
                ui.label(RichText::new("Finished and in-progress runs will show up here.").color(p.weak));
                ui.add_space(8.0);
                if primary_button(ui, p, "Compose your first paper", true, 240.0).clicked() {
                    self.view = View::Compose;
                }
            });
            return;
        }
        let mut open = None;
        let mut delete = None;
        let mut reuse: Option<PathBuf> = None;
        if self.lib_grid {
            let ctx = ui.ctx().clone();
            ScrollArea::vertical().id_salt("library-grid").auto_shrink([false, false]).show(ui, |ui| {
                let cols = ((ui.available_width() + 14.0) / 224.0).floor().max(1.0) as usize;
                let w = (ui.available_width() - 14.0 * (cols as f32 - 1.0)) / cols as f32;
                for row in runs.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        for r in row {
                            let tex = self.thumb(&ctx, &r.dir);
                            let resp = super::extras::run_tile(ui, p, r, tex, w);
                            if resp.clicked() {
                                open = Some(r.dir.clone());
                            }
                            resp.context_menu(|ui| {
                                if ui.button("Open").clicked() {
                                    open = Some(r.dir.clone());
                                }
                                if r.status == "done" && ui.button("Open PDF").clicked() {
                                    crate::util::open_with_shell(&r.dir.join("final_paper.pdf"));
                                }
                                if ui.button("Show in folder").clicked() {
                                    crate::util::open_with_shell(&r.dir);
                                }
                                if ui.button("Reuse inputs").clicked() {
                                    reuse = Some(r.dir.clone());
                                }
                                ui.separator();
                                if ui.button(RichText::new("Delete").color(p.err)).clicked() {
                                    delete = Some(r.clone());
                                }
                            });
                        }
                    });
                    ui.add_space(12.0);
                }
                if runs.is_empty() {
                    ui.label(RichText::new("No papers match your filters.").color(p.weak));
                }
            });
        } else {
            ScrollArea::vertical().id_salt("library").auto_shrink([false, false]).show(ui, |ui| {
                for r in &runs {
                    let resp = Frame::new()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(12)
                        .inner_margin(Margin::symmetric(20, 16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let sc = p.status_color(&r.status);
                                let (dot, _) = ui.allocate_exact_size(Vec2::new(10.0, 40.0), Sense::hover());
                                ui.painter().circle_filled(dot.center(), 5.0, sc);
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.add(egui::Label::new(RichText::new(&r.title).font(serif(19.0)).color(p.text)).truncate());
                                        pill(ui, p, &r.status.to_uppercase(), sc);
                                    });
                                    ui.add_space(-6.0);
                                    let mut meta = vec![fmt_time(r.started)];
                                    if !r.template.is_empty() {
                                        meta.push(r.template.clone());
                                    }
                                    if !r.model.is_empty() {
                                        meta.push(r.model.clone());
                                    }
                                    if let Some(e) = r.ended {
                                        meta.push(fmt_duration(e - r.started));
                                    }
                                    if r.plotting {
                                        meta.push("figures".into());
                                    }
                                    ui.label(RichText::new(meta.join("  ·  ")).size(12.5).color(p.weak));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.add(egui::Button::new(RichText::new("🗑").color(p.weak)).frame(false)).on_hover_text("Delete").clicked() {
                                        delete = Some(r.clone());
                                    }
                                    if ui.add(egui::Button::new(RichText::new("📁").color(p.weak)).frame(false)).on_hover_text("Open folder").clicked() {
                                        crate::util::open_with_shell(&r.dir);
                                    }
                                    if r.status == "done"
                                        && ui.add(egui::Button::new(RichText::new("PDF").color(p.accent)).frame(false)).on_hover_text("Open the PDF").clicked()
                                    {
                                        crate::util::open_with_shell(&r.dir.join("final_paper.pdf"));
                                    }
                                });
                            });
                        })
                        .response;
                    let resp = ui.interact(resp.rect, ui.id().with(("run", &r.dir)), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_stroke(resp.rect, CornerRadius::same(12), Stroke::new(1.0, p.weak), StrokeKind::Inside);
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some(r.dir.clone());
                    }
                    ui.add_space(4.0);
                }
                if runs.is_empty() {
                    ui.label(RichText::new("No papers match your filters.").color(p.weak));
                }
            });
        }
        if let Some(d) = reuse {
            self.reuse_inputs(&d);
            return;
        }
        if let Some(r) = delete {
            if self.running() && self.run.as_ref().is_some_and(|a| a.run_dir == r.dir) {
                self.toast("Stop the run before deleting it.", ToastKind::Err);
            } else {
                self.confirm = Some(Confirm::Delete(r.dir, r.title));
            }
        } else if let Some(d) = open {
            if self.running() && self.run.as_ref().is_some_and(|a| a.run_dir == d) {
                self.view = View::Live;
            } else {
                self.open_result(d);
            }
        }
    }

    // =====================================================================
    // Result
    // =====================================================================
    pub(super) fn result_view(&mut self, ui: &mut egui::Ui, dir: &Path) {
        let p = self.pal;
        if self.details.as_ref().is_none_or(|d| d.dir != dir) {
            self.details = Some(crate::runs::load_details(dir));
        }
        let det = self.details.as_ref().unwrap();
        let title = det.meta["title"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| dir.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let status = if det.has_pdf { "done".to_string() } else { det.meta["status"].as_str().unwrap_or("unknown").replace("running", "interrupted") };
        let started = det.meta["started"].as_f64().unwrap_or(0.0);
        let ended = det.meta["ended"].as_f64();
        let model = det.meta["config"]["writer_model"].as_str().unwrap_or("").to_string();
        let (has_pdf, has_tex, n_pages) = (det.has_pdf, det.has_tex, det.n_pages);
        let (n_fig, n_cit) = (det.figures.len(), det.citations.len());
        let best = det.reviews.iter().filter_map(|(_, r)| r["Overall"].as_f64()).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v)))); // kept score = best (rejections revert)

        let mut back = false;
        let mut reuse = false;
        let mut export = false;
        let mut delete = false;
        if ui.add(egui::Button::new(RichText::new("← Library").font(semi(13.5)).color(p.weak)).frame(false)).clicked() {
            back = true;
        }
        // Row 1: the title gets the full width (serif display, truncated).
        let full = ui.available_width();
        ui.scope(|ui| {
            ui.set_max_width(full);
            ui.add(egui::Label::new(RichText::new(&title).font(serif(32.0)).extra_letter_spacing(-0.4).color(p.text)).truncate());
        });
        // Row 2: status + meta on the left, actions on the right.
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_max_width((full - 600.0).max(240.0));
                ui.horizontal(|ui| {
                    pill(ui, p, &status, p.status_color(&status));
                    let mut meta = vec![fmt_time(started)];
                    if let Some(e) = ended {
                        meta.push(format!("took {}", fmt_duration(e - started)));
                    }
                    if n_pages > 0 {
                        meta.push(format!("{n_pages} pages"));
                    }
                    ui.label(RichText::new(meta.join("  ·  ")).color(p.weak));
                });
                if !model.is_empty() {
                    ui.add_space(-6.0);
                    ui.label(RichText::new(&model).monospace().size(12.0).color(p.weak));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("🗑").color(p.weak)).frame(false)).on_hover_text("Delete run").clicked() {
                    delete = true;
                }
                if ghost_button(ui, p, "📁 Folder").clicked() {
                    crate::util::open_with_shell(dir);
                }
                if ghost_button(ui, p, "↺ Reuse inputs").on_hover_text("Load this run's idea, log, figures and settings into Compose").clicked() {
                    reuse = true;
                }
                if has_tex && ghost_button(ui, p, "⬇ LaTeX .zip").on_hover_text("Export the LaTeX sources for Overleaf").clicked() {
                    export = true;
                }
                if has_pdf && primary_button(ui, p, "Open PDF", true, 0.0).clicked() {
                    crate::util::open_with_shell(&dir.join("final_paper.pdf"));
                }
            });
        });
        ui.add_space(8.0);

        // ---- tabs ----------------------------------------------------------
        ui.horizontal(|ui| {
            let tabs = [
                (ResultTab::Paper, format!("Paper{}", if n_pages > 0 { format!(" · {n_pages}") } else { String::new() })),
                (ResultTab::Figures, format!("Figures · {n_fig}")),
                (ResultTab::Citations, format!("Citations · {n_cit}")),
                (
                    ResultTab::Review,
                    match best {
                        Some(b) => format!("Review · {b:.0}/10"),
                        None => "Review".to_string(),
                    },
                ),
                (ResultTab::Latex, "LaTeX".to_string()),
                (ResultTab::Stats, "Stats".to_string()),
                (ResultTab::Outline, "Outline".to_string()),
                (ResultTab::Log, "Log".to_string()),
            ];
            Frame::new().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (t, label) in tabs {
                        let sel = self.result_tab == t;
                        let b = egui::Button::new(RichText::new(label).font(semi(14.0)).color(if sel { p.text } else { p.weak }))
                            .fill(if sel { p.card2 } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(8)
                            .min_size(Vec2::new(0.0, 34.0));
                        if ui.add(b).clicked() {
                            self.result_tab = t;
                        }
                    }
                });
            });
            if self.result_tab == ResultTab::Paper && has_pdf {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button(ui, p, "+").clicked() {
                        self.page_zoom = (self.page_zoom + 0.15).min(2.0);
                    }
                    ui.label(RichText::new(format!("{:.0}%", self.page_zoom * 100.0)).color(p.weak));
                    if ghost_button(ui, p, "−").clicked() {
                        self.page_zoom = (self.page_zoom - 0.15).max(0.4);
                    }
                });
            }
        });
        ui.add_space(8.0);

        match self.result_tab {
            ResultTab::Paper => self.result_paper(ui, dir, has_pdf, &status),
            ResultTab::Figures => self.result_figures(ui),
            ResultTab::Citations => self.result_citations(ui),
            ResultTab::Review => self.review_tab(ui),
            ResultTab::Latex => self.latex_tab(ui, dir),
            ResultTab::Stats => self.stats_tab(ui),
            ResultTab::Outline => {
                let det = self.details.as_ref().unwrap();
                card(ui, p, |ui| match &det.outline {
                    Some(o) => {
                        ScrollArea::vertical().id_salt("outline").auto_shrink([false, false]).show(ui, |ui| outline_ui(ui, p, o));
                    }
                    None => {
                        ui.label(RichText::new("No outline was produced for this run.").color(p.weak));
                    }
                });
            }
            ResultTab::Log => {
                let det = self.details.as_ref().unwrap();
                card(ui, p, |ui| {
                    let lines = &det.log_tail;
                    ScrollArea::both().id_salt("result-log").auto_shrink([false, false]).stick_to_bottom(true).show_rows(ui, 18.0, lines.len(), |ui, range| {
                        for l in &lines[range] {
                            ui.add(egui::Label::new(RichText::new(l).monospace().size(12.5)).extend());
                        }
                    });
                    if lines.is_empty() {
                        ui.label(RichText::new("The log is empty.").color(p.weak));
                    }
                });
            }
        }

        if back {
            self.go(View::Library);
        }
        if reuse {
            self.reuse_inputs(dir);
            return;
        }
        if delete {
            self.confirm = Some(Confirm::Delete(dir.to_path_buf(), title.clone()));
        }
        if export {
            let name = format!("{}_latex.zip", crate::util::safe_filename(&dir.file_name().unwrap_or_default().to_string_lossy()));
            if let Some(dest) = rfd::FileDialog::new().set_file_name(name).add_filter("Zip archive", &["zip"]).save_file() {
                match crate::runs::export_latex_zip(dir, &dest) {
                    Ok(()) => self.toast("LaTeX sources exported. Upload the zip to Overleaf to edit.", ToastKind::Ok),
                    Err(e) => self.toast(format!("Export failed: {e}"), ToastKind::Err),
                }
            }
        }
    }

    fn result_paper(&mut self, ui: &mut egui::Ui, dir: &Path, has_pdf: bool, status: &str) {
        let p = self.pal;
        if !has_pdf {
            card(ui, p, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.0);
                    ui.label(RichText::new("No PDF for this run").font(serif(26.0)).color(p.text));
                    let msg = match status {
                        "failed" => "The pipeline stopped before producing a PDF. Check the Log tab for the reason.",
                        "cancelled" => "This run was stopped before it finished.",
                        _ => "This run did not finish. Intermediate files are in the run folder.",
                    };
                    ui.label(RichText::new(msg).color(p.weak));
                    ui.add_space(30.0);
                });
            });
            return;
        }
        self.request_pages(ui.ctx(), dir);
        let zoom = self.page_zoom;
        match self.pages.as_ref().map(|x| &x.1) {
            Some(Pages::Ready(pages)) => {
                let pages = pages.clone();
                ScrollArea::vertical().id_salt("pages").auto_shrink([false, false]).show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        let w = (ui.available_width() - 40.0).min(860.0) * zoom;
                        for tex in &pages {
                            let s = tex.size_vec2();
                            let size = Vec2::new(w, w * s.y / s.x);
                            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                            ui.painter().rect_stroke(rect.expand(1.0), CornerRadius::same(3), Stroke::new(1.0, p.border), StrokeKind::Outside);
                            egui::Image::new((tex.id(), size)).corner_radius(3).paint_at(ui, rect);
                            ui.add_space(14.0);
                        }
                    });
                });
            }
            Some(Pages::Failed(e)) => {
                let e = e.clone();
                card(ui, p, |ui| {
                    ui.label(RichText::new(format!("Couldn't render the preview: {e}")).color(p.err));
                    ui.label(RichText::new("Use “Open PDF” to view it in your PDF reader.").color(p.weak));
                });
            }
            _ => {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Spinner::new().size(28.0).color(p.accent));
                    ui.label(RichText::new("Rendering pages…").color(p.weak));
                });
            }
        }
    }

    fn result_figures(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let ctx = ui.ctx().clone();
        let figs: Vec<(String, String, PathBuf)> =
            self.details.as_ref().unwrap().figures.iter().map(|f| (f.title.clone(), f.caption.clone(), f.path.clone())).collect();
        if figs.is_empty() {
            card(ui, p, |ui| {
                ui.label(RichText::new("No figures for this run.").color(p.weak));
            });
            return;
        }
        let mut zoom = None;
        ScrollArea::vertical().id_salt("figs").auto_shrink([false, false]).show(ui, |ui| {
            let cols = ((ui.available_width() + 16.0) / 380.0).floor().max(1.0) as usize;
            let w = (ui.available_width() - 16.0 * (cols as f32 - 1.0)) / cols as f32;
            for row in figs.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    for (title, caption, path) in row {
                        ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::top_down(Align::Min), |ui| {
                            card(ui, p, |ui| {
                                let iw = ui.available_width();
                                let (rect, resp) = ui.allocate_exact_size(Vec2::new(iw, iw * 0.62), Sense::click());
                                ui.painter().rect_filled(rect, CornerRadius::same(8), Color32::WHITE);
                                match self.images.get(&ctx, path) {
                                    (Some(tex), _) => {
                                        let s = tex.size_vec2();
                                        let k = (rect.width() / s.x).min(rect.height() / s.y);
                                        egui::Image::new((tex.id(), s * k)).paint_at(ui, Rect::from_center_size(rect.center(), s * k));
                                    }
                                    (None, true) => {
                                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Can't read image", FontId::proportional(12.0), p.err);
                                    }
                                    _ => {
                                        ui.put(Rect::from_center_size(rect.center(), Vec2::splat(20.0)), egui::Spinner::new());
                                    }
                                }
                                if resp.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                                    zoom = Some(path.clone());
                                }
                                ui.add(egui::Label::new(RichText::new(title).font(semi(14.0)).color(p.text)).truncate());
                                ui.add(egui::Label::new(RichText::new(caption).size(12.5).color(p.weak)).wrap());
                            });
                        });
                    }
                });
                ui.add_space(12.0);
            }
        });
        if zoom.is_some() {
            self.figure_zoom = zoom;
        }
    }

    fn result_citations(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let det = self.details.as_ref().unwrap();
        if det.citations.is_empty() {
            card(ui, p, |ui| {
                ui.label(RichText::new("No verified citations for this run.").color(p.weak));
            });
            return;
        }
        let mut copy = None;
        card(ui, p, |ui| {
            ScrollArea::vertical().id_salt("cites").auto_shrink([false, false]).show(ui, |ui| {
                for (i, c) in det.citations.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{:>3}", i + 1)).monospace().color(p.weak));
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(RichText::new(&c.title).font(semi(14.0)).color(p.text)).wrap());
                            ui.add_space(-6.0);
                            let mut meta = vec![c.authors.clone()];
                            if !c.venue.is_empty() {
                                meta.push(c.venue.clone());
                            }
                            if !c.year.is_empty() && c.year != "None" {
                                meta.push(c.year.clone());
                            }
                            ui.add(egui::Label::new(RichText::new(meta.join("  ·  ")).size(12.5).color(p.weak)).wrap());
                            if ui
                                .add(egui::Button::new(RichText::new(format!("\\cite{{{}}}", c.key)).monospace().size(11.5).color(p.accent)).frame(false))
                                .on_hover_text("Copy")
                                .clicked()
                            {
                                copy = Some(format!("\\cite{{{}}}", c.key));
                            }
                        });
                    });
                }
            });
        });
        if let Some(c) = copy {
            ui.ctx().copy_text(c);
            self.toast("Copied", ToastKind::Ok);
        }
    }

    pub(super) fn figure_lightbox(&mut self, ctx: &egui::Context) {
        let Some(path) = self.figure_zoom.clone() else { return };
        let p = self.pal;
        let mut close = false;
        let screen = ctx.content_rect();
        egui::Modal::new(egui::Id::new("lightbox"))
            .backdrop_color(Color32::from_black_alpha(200))
            .frame(Frame::new().fill(Color32::WHITE).corner_radius(10).inner_margin(Margin::same(12)))
            .show(ctx, |ui| {
                if let (Some(tex), _) = self.images.get(ctx, &path) {
                    let s = tex.size_vec2();
                    let max = screen.size() * 0.85;
                    let k = (max.x / s.x).min(max.y / s.y).min(2.0);
                    let r = ui.add(egui::Image::new((tex.id(), s * k)).sense(Sense::click()));
                    if r.clicked() {
                        close = true;
                    }
                } else {
                    ui.add(egui::Spinner::new());
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                let _ = p;
            });
        if close || ctx.input(|i| i.pointer.any_click()) && !ctx.is_pointer_over_egui() {
            self.figure_zoom = None;
        }
    }

    // =====================================================================
    // Settings
    // =====================================================================
    pub(super) fn settings_view(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let dirty = serde_json::to_string(&self.settings_edit).ok() != serde_json::to_string(&self.settings).ok();
        let mut save = false;
        let mut revert = false;
        ui.horizontal(|ui| {
            ui.vertical(|ui| page_header(ui, p, "Settings", crate::platform::key_storage_note()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, p, "Save changes", dirty, 150.0).clicked() {
                    save = true;
                }
                if dirty && ghost_button(ui, p, "Revert").clicked() {
                    revert = true;
                }
            });
        });
        let upd_status = self.update_status();
        let text_menu = model_menu(&self.settings_edit, &self.fetched_models, false);
        let image_menu = model_menu(&self.settings_edit, &self.fetched_models, true);
        let s = &mut self.settings_edit;
        let show = &mut self.show_keys;
        let mut redetect = false;
        let mut tests: Vec<(Pos2, &'static str)> = Vec::new();
        let mut test_w = 300.0;
        let upd_busy = matches!(self.updater.state, super::updates::UpdState::Checking { .. } | super::updates::UpdState::Downloading(_));
        let upd_available = matches!(self.updater.state, super::updates::UpdState::Available(_) | super::updates::UpdState::Failed(_, Some(_)));
        let mut check_now = false;
        let mut install_now = false;
        let latex = self.latex_found.get_or_insert_with(|| crate::pdf::find_latex_bin(&s.latex_bin_dir)).clone();
        let mut viewport = Rect::NOTHING;
        ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).show(ui, |ui| {
            viewport = ui.clip_rect();
            ui.columns(2, |cols| {
                // ---- left column ----
                let ui = &mut cols[0];
                card(ui, p, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            card_title(ui, p, "Model provider", "Use any provider below. Gemini adds Google-grounded literature search and AI diagrams.")
                        });
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            if ui
                                .add(egui::Button::new(RichText::new(if *show { "Hide keys" } else { "Show keys" }).size(12.5).color(p.weak)).frame(false))
                                .clicked()
                            {
                                *show = !*show;
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        field_label(ui, p, "GEMINI API KEY");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.hyperlink_to(RichText::new("Get a free key ↗").size(12.0), "https://aistudio.google.com/apikey");
                        });
                    });
                    ui.add(
                        TextEdit::singleline(&mut s.gemini_key)
                            .password(!*show)
                            .desired_width(f32::INFINITY)
                            .hint_text("AIza…")
                            .margin(Margin::symmetric(10, 7)),
                    );
                    tests.push((ui.cursor().min, "gemini"));
                    ui.add_space(32.0);
                    ui.horizontal(|ui| {
                        field_label(ui, p, "OPENAI API KEY");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.hyperlink_to(RichText::new("Get a key ↗").size(12.0), "https://platform.openai.com/api-keys");
                        });
                    });
                    ui.add(
                        TextEdit::singleline(&mut s.openai_key)
                            .password(!*show)
                            .desired_width(f32::INFINITY)
                            .hint_text("sk-…")
                            .margin(Margin::symmetric(10, 7)),
                    );
                    tests.push((ui.cursor().min, "openai"));
                    ui.add_space(32.0);
                    egui::CollapsingHeader::new(RichText::new("Use Vertex AI instead of an API key").size(13.0).color(p.weak)).id_salt("vertex").show(
                        ui,
                        |ui| {
                            ui.label(RichText::new("Requires the gcloud CLI signed in with application-default credentials.").size(12.0).color(p.weak));
                            field_label(ui, p, "PROJECT ID");
                            text_field(ui, &mut s.vertex_project, "my-gcp-project");
                            field_label(ui, p, "LOCATION");
                            text_field(ui, &mut s.vertex_location, "global");
                        },
                    );
                });
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(ui, p, "More providers", "Claude, DeepSeek, OpenRouter, Ollama and Chinese model APIs. Choose their models in any model field.");
                    for (group, china) in [("Global", false), ("China", true)] {
                        let list: Vec<&'static crate::providers::Provider> =
                            crate::providers::PROVIDERS.iter().filter(|x| x.china == china && !matches!(x.id, "gemini" | "openai")).collect();
                        let configured = list.iter().filter(|x| s.provider_ready(x.id)).count();
                        let head = RichText::new(format!("{group} · {configured} of {} configured", list.len())).font(semi(13.5)).color(p.text);
                        egui::CollapsingHeader::new(head).id_salt(("providers", group)).default_open(!china).show(ui, |ui| {
                            for pr in list {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    field_label(ui, p, &pr.name.to_uppercase());
                                    if s.provider_ready(pr.id) {
                                        ui.label(RichText::new("✔").size(12.0).color(p.ok));
                                    }
                                    if !pr.key_url.is_empty() {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.hyperlink_to(RichText::new("Get a key ↗").size(12.0), pr.key_url);
                                        });
                                    }
                                });
                                ui.add(
                                    TextEdit::singleline(s.key_mut(pr.id))
                                        .password(!*show)
                                        .desired_width(f32::INFINITY)
                                        .hint_text(pr.key_hint)
                                        .margin(Margin::symmetric(10, 7)),
                                );
                                if pr.id == "custom" {
                                    field_label(ui, p, "ENDPOINT URL");
                                    text_field(ui, s.base_urls.entry(pr.id.to_string()).or_default(), "http://localhost:1234/v1");
                                } else {
                                    let open = !s.base_url(pr.id).is_empty();
                                    egui::CollapsingHeader::new(RichText::new("Custom endpoint").size(12.0).color(p.weak))
                                        .id_salt(("endpoint", pr.id))
                                        .default_open(open)
                                        .show(ui, |ui| {
                                            let hint = if pr.id == "ollama" { "https://ollama.com · or http://localhost:11434" } else { pr.base };
                                            text_field(ui, s.base_urls.entry(pr.id.to_string()).or_default(), hint);
                                            if !pr.alt_base.is_empty()
                                                && ui
                                                    .add(egui::Button::new(RichText::new(format!("Use {}", pr.alt_base)).size(11.5).color(p.weak)).frame(false))
                                                    .clicked()
                                            {
                                                s.base_urls.insert(pr.id.to_string(), pr.alt_base.to_string());
                                            }
                                        });
                                }
                                tests.push((ui.cursor().min, pr.id));
                                ui.add_space(30.0);
                            }
                        });
                    }
                });
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(ui, p, "Literature search", "Semantic Scholar verifies every citation. A key is optional but avoids rate limits.");
                    ui.horizontal(|ui| {
                        field_label(ui, p, "SEMANTIC SCHOLAR API KEY");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.hyperlink_to(RichText::new("Request a key ↗").size(12.0), "https://www.semanticscholar.org/product/api#api-key-form");
                        });
                    });
                    ui.add(
                        TextEdit::singleline(&mut s.s2_key)
                            .password(!*show)
                            .desired_width(f32::INFINITY)
                            .hint_text("optional")
                            .margin(Margin::symmetric(10, 7)),
                    );
                    tests.push((ui.cursor().min, "s2"));
                    ui.add_space(26.0);
                });
                test_w = ui.available_width() - 40.0;
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(
                        ui,
                        p,
                        "Cost estimate",
                        "Known models use their list price (or the price OpenRouter reports). This default applies to all other models.",
                    );
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Input $/1M").size(13.0).color(p.weak));
                        ui.add(egui::DragValue::new(&mut s.price_in).speed(0.05).range(0.0..=200.0).max_decimals(2).prefix("$"));
                        ui.add_space(12.0);
                        ui.label(RichText::new("Output $/1M").size(13.0).color(p.weak));
                        ui.add(egui::DragValue::new(&mut s.price_out).speed(0.05).range(0.0..=500.0).max_decimals(2).prefix("$"));
                    });
                });
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(ui, p, "Appearance", "");
                    ui.horizontal(|ui| {
                        for (val, label) in [("dark", "☾  Dark"), ("light", "☀  Light")] {
                            let sel = s.theme == val;
                            let b = egui::Button::new(RichText::new(label).color(if sel { Color32::WHITE } else { p.text }))
                                .fill(if sel { p.accent } else { p.field })
                                .stroke(Stroke::new(1.0, if sel { p.accent } else { p.border }))
                                .corner_radius(10)
                                .min_size(Vec2::new(110.0, 34.0));
                            if ui.add(b).clicked() {
                                s.theme = val.into();
                            }
                        }
                    });
                });

                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(ui, p, "Updates", &format!("You're on v{}. New versions are published on GitHub.", crate::update::current()));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Check for updates on startup").color(p.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            toggle(ui, p, &mut s.auto_update);
                        });
                    });
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(&upd_status).size(13.0).color(p.weak)).wrap());
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if upd_available {
                            install_now = primary_button(ui, p, "Update now", true, 120.0).clicked();
                        } else if ui.add_enabled(!upd_busy, egui::Button::new("Check now")).clicked() {
                            check_now = true;
                        }
                        ui.hyperlink_to(RichText::new("Release notes ↗").size(12.5), crate::update::repo_url() + "/releases");
                    });
                });

                // ---- right column ----
                let ui = &mut cols[1];
                card(ui, p, |ui| {
                    let (tex_label, tex_url, tex_hint) = crate::platform::latex_install_hint();
                    card_title(ui, p, "LaTeX", &format!("Needed to compile the final PDF. {tex_hint}"));
                    match &latex {
                        Some(dir) => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("✔").color(p.ok));
                                ui.add(egui::Label::new(RichText::new(format!("pdflatex found in {}", dir.display())).size(13.0)).wrap());
                            });
                        }
                        None => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("✕").color(p.err));
                                ui.label(RichText::new("pdflatex not found").size(13.0));
                                ui.hyperlink_to(RichText::new(tex_label).size(12.5), tex_url);
                            });
                        }
                    }
                    field_label(ui, p, "CUSTOM BIN FOLDER (optional)");
                    ui.horizontal(|ui| {
                        let w = ui.available_width() - 136.0; // Browse… button + spacing + field margins
                        if ui
                            .add(TextEdit::singleline(&mut s.latex_bin_dir).desired_width(w).hint_text("auto-detect").margin(Margin::symmetric(10, 7)))
                            .lost_focus()
                        {
                            redetect = true;
                        }
                        if ghost_button(ui, p, "Browse…").clicked()
                            && let Some(d) = rfd::FileDialog::new().set_title("Folder containing pdflatex").pick_folder()
                        {
                            s.latex_bin_dir = d.to_string_lossy().into_owned();
                            redetect = true;
                        }
                    });
                });
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(ui, p, "Output", "Every run gets its own folder here.");
                    ui.horizontal(|ui| {
                        let w = ui.available_width() - 136.0; // Browse… button + spacing + field margins
                        ui.add(TextEdit::singleline(&mut s.output_root).desired_width(w).margin(Margin::symmetric(10, 7)));
                        if ghost_button(ui, p, "Browse…").clicked()
                            && let Some(d) = rfd::FileDialog::new().pick_folder()
                        {
                            s.output_root = d.to_string_lossy().into_owned();
                        }
                    });
                });
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(ui, p, "Defaults for new papers", "");
                    if let Some(m) = preset_row(ui, p, s) {
                        s.writer_model = m.writer;
                        s.reflection_model = m.reflection;
                        s.plotting_model = m.plotting;
                        s.vision_model = m.vision;
                        s.fallback_model = m.fallback;
                    }
                    field_label(ui, p, "WRITER MODEL");
                    model_field(ui, &mut s.writer_model, &text_menu, "gemini-3.1-pro-preview");
                    field_label(ui, p, "REVIEW / REFINEMENT MODEL");
                    model_field(ui, &mut s.reflection_model, &text_menu, "same as writer");
                    field_label(ui, p, "FIGURE PLANNING MODEL");
                    model_field(ui, &mut s.plotting_model, &text_menu, "same as writer");
                    field_label(ui, p, "IMAGE MODEL");
                    model_field(ui, &mut s.image_model, &image_menu, "gemini-3-pro-image-preview");
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Generate figures by default").color(p.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            toggle(ui, p, &mut s.use_plotting);
                        });
                    });
                });
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    card_title(ui, p, "Advanced generation", "Applies to every new run.");
                    field_label(ui, p, "FALLBACK MODEL");
                    model_field(ui, &mut s.fallback_model, &text_menu, "off (e.g. claude-sonnet-5-5)");
                    ui.label(
                        RichText::new("Tried once when the main model keeps failing: outage, rate limit, refusal or a missing key.").size(12.0).color(p.weak),
                    );
                    field_label(ui, p, "LITERATURE DISCOVERY MODEL");
                    model_field(ui, &mut s.discovery_model, &text_menu, "auto (Gemini Flash + Google Search, else writer)");
                    ui.label(
                        RichText::new("Gemini, Claude and OpenRouter models search the web here; others use their own knowledge.").size(12.0).color(p.weak),
                    );
                    field_label(ui, p, "REASONING EFFORT (Claude, OpenAI reasoning models)");
                    let label = |e: &str| if e.is_empty() { "Provider default".to_string() } else { e.to_string() };
                    egui::ComboBox::from_id_salt("effort").selected_text(label(&s.effort)).width(200.0).show_ui(ui, |ui| {
                        for e in ["", "low", "medium", "high", "xhigh", "max"] {
                            ui.selectable_value(&mut s.effort, e.to_string(), label(e));
                        }
                    });
                    ui.add_space(6.0);
                    egui::Grid::new("gen_grid").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                        ui.label(RichText::new("Max output tokens").size(13.0).color(p.weak));
                        ui.add(
                            egui::DragValue::new(&mut s.max_tokens)
                                .speed(500.0)
                                .range(0..=128_000)
                                .custom_formatter(|v, _| if v == 0.0 { "provider default".into() } else { format!("{v:.0}") }),
                        );
                        ui.end_row();
                        ui.label(RichText::new("Retries per call").size(13.0).color(p.weak));
                        ui.add(egui::Slider::new(&mut s.max_retries, 1..=10));
                        ui.end_row();
                        ui.label(RichText::new("Request timeout").size(13.0).color(p.weak))
                            .on_hover_text("Streamed answers can run longer while tokens keep arriving.");
                        ui.add(egui::DragValue::new(&mut s.timeout_min).range(1..=120).suffix(" min"));
                        ui.end_row();
                        ui.label(RichText::new("Parallel requests / provider").size(13.0).color(p.weak));
                        ui.add(
                            egui::DragValue::new(&mut s.concurrency)
                                .range(0..=32)
                                .custom_formatter(|v, _| if v == 0.0 { "auto".into() } else { format!("{v:.0}") }),
                        );
                        ui.end_row();
                    });
                });
            });
            ui.add_space(20.0);
        });
        // drawn after the scroll area (they need &mut self), so clip them to its viewport
        for (pos, which) in tests {
            let r = Rect::from_min_size(pos, Vec2::new(test_w, 24.0));
            if !viewport.intersects(r) {
                continue;
            }
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
            child.set_clip_rect(viewport);
            self.test_button(&mut child, which);
        }
        if redetect {
            self.latex_found = None;
        }
        if check_now {
            self.check_updates(true);
        }
        if install_now {
            self.install_update();
        }
        if revert {
            self.settings_edit = self.settings.clone();
        }
        if save {
            if self.settings_edit.output_root.trim().is_empty() {
                self.settings_edit.output_root = crate::platform::default_output_root().to_string_lossy().into_owned();
            }
            self.save_settings();
        }
    }
}

fn dashed_rect(painter: &egui::Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(1.0);
    let stroke = Stroke::new(1.5, color);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for w in pts.windows(2) {
        painter.extend(egui::Shape::dashed_line(&[w[0], w[1]], stroke, 6.0, 5.0));
    }
}

/// Renders outline.json as a readable document tree.
fn outline_ui(ui: &mut egui::Ui, p: Pal, v: &serde_json::Value) {
    use serde_json::Value;
    fn walk(ui: &mut egui::Ui, p: Pal, key: Option<&str>, v: &Value, depth: usize) {
        let indent = depth as f32 * 16.0;
        match v {
            Value::Object(m) => {
                if let Some(k) = key {
                    ui.horizontal(|ui| {
                        ui.add_space(indent);
                        ui.label(RichText::new(humanize(k)).font(semi(14.5 - depth.min(3) as f32 * 0.5)).color(p.text));
                    });
                }
                for (k, v) in m {
                    walk(ui, p, Some(k), v, depth + usize::from(key.is_some()));
                }
            }
            Value::Array(a) => {
                if let Some(k) = key {
                    ui.horizontal(|ui| {
                        ui.add_space(indent);
                        ui.label(RichText::new(humanize(k)).font(semi(14.0)).color(p.accent));
                    });
                }
                for (i, item) in a.iter().enumerate() {
                    match item {
                        Value::Object(_) | Value::Array(_) => {
                            ui.horizontal(|ui| {
                                ui.add_space(indent + 16.0);
                                ui.label(RichText::new(format!("#{}", i + 1)).size(12.0).color(p.weak));
                            });
                            walk(ui, p, None, item, depth + 2);
                            ui.add_space(4.0);
                        }
                        _ => {
                            ui.horizontal(|ui| {
                                ui.add_space(indent + 16.0);
                                ui.add(egui::Label::new(RichText::new(format!("•  {}", crate::util::py_str(item))).color(p.text)).wrap());
                            });
                        }
                    }
                }
            }
            other => {
                ui.horizontal_top(|ui| {
                    ui.add_space(indent);
                    if let Some(k) = key {
                        ui.label(RichText::new(format!("{}:", humanize(k))).font(semi(13.0)).color(p.weak));
                    }
                    ui.add(egui::Label::new(RichText::new(crate::util::py_str(other)).color(p.text)).wrap());
                });
            }
        }
    }
    fn humanize(k: &str) -> String {
        let s = k.replace('_', " ");
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }
    walk(ui, p, None, v, 0);
}

fn status_matches(status: &str, filter: &str) -> bool {
    match filter {
        "all" => true,
        "other" => !matches!(status, "done" | "running" | "failed"),
        f => status == f,
    }
}
