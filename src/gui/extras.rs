//! Advanced features: command palette & shortcuts, home dashboard, live insights,
//! review analytics, LaTeX editor with recompile, usage stats, connection tests and thumbnails.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, TextFormat,
    Vec2, text::LayoutJob,
};
use serde_json::Value;

use super::*;
use crate::runs::STAGES;

// ---------------------------------------------------------------------------
// State types
// ---------------------------------------------------------------------------
#[derive(Default)]
pub struct Palette {
    pub query: String,
    pub sel: usize,
}

pub enum TestState {
    Running,
    Ok(String),
    Err(String),
}

#[derive(Default)]
pub struct LiveArtifacts {
    pub dir: PathBuf,
    pub scanned: Option<Instant>,
    pub sections: Vec<String>,
    pub planned_figures: usize,
    pub figures: Vec<PathBuf>,
    pub citations: usize,
    pub draft_ready: bool,
    pub best_score: Option<f64>,
}

enum Thumb {
    Pending,
    Ready(PathBuf),
    Missing,
}

pub struct Thumbs {
    map: HashMap<PathBuf, Thumb>,
    tx: Sender<(PathBuf, Option<PathBuf>)>,
    rx: Receiver<(PathBuf, Option<PathBuf>)>,
    busy: usize,
}

impl Thumbs {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Thumbs { map: HashMap::new(), tx, rx, busy: 0 }
    }

    pub fn invalidate(&mut self, dir: &Path) {
        if let Some(Thumb::Ready(p)) = self.map.remove(dir) {
            let _ = p;
        }
    }
}

pub struct TexEditor {
    pub run: PathBuf,
    pub text: String,
    pub original: String,
    pub compiling: Option<Receiver<Result<(), String>>>,
    pub error: Option<String>,
    pub started: Option<Instant>,
}

impl StudioApp {
    // =====================================================================
    // Background polling
    // =====================================================================
    pub(super) fn poll_background(&mut self, ctx: &egui::Context) {
        while let Ok((k, r)) = self.tests_rx.try_recv() {
            let state = match r {
                Ok((m, models)) => {
                    if !models.is_empty() {
                        self.fetched_models.insert(k, models);
                        let cache: crate::models::Cache = self.fetched_models.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
                        let _ = crate::models::save_cache(&cache);
                    }
                    TestState::Ok(m)
                }
                Err(e) => TestState::Err(e),
            };
            self.tests.insert(k, state);
        }
        while let Ok((dir, thumb)) = self.thumbs.rx.try_recv() {
            self.thumbs.busy = self.thumbs.busy.saturating_sub(1);
            self.thumbs.map.insert(dir, thumb.map_or(Thumb::Missing, Thumb::Ready));
        }
        // LaTeX recompile result
        let mut done = None;
        if let Some(ed) = &mut self.tex
            && let Some(rx) = &ed.compiling
        {
            if let Ok(r) = rx.try_recv() {
                ed.compiling = None;
                done = Some((ed.run.clone(), r));
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
        if let Some((run, r)) = done {
            match r {
                Ok(()) => {
                    if let Some(ed) = &mut self.tex {
                        ed.original = ed.text.clone();
                        ed.error = None;
                    }
                    self.pages = None;
                    self.details = Some(crate::runs::load_details(&run));
                    self.thumbs.invalidate(&run);
                    self.toast("Recompiled. The PDF has been updated.", ToastKind::Ok);
                }
                Err(e) => {
                    if let Some(ed) = &mut self.tex {
                        ed.error = Some(e);
                    }
                    self.toast("LaTeX compilation failed. See the error report.", ToastKind::Err);
                }
            }
        }
        // Live artifact scan
        if let Some(run) = &self.run {
            let stale = self.artifacts.dir != run.run_dir || self.artifacts.scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(3));
            if stale && (run.running() || self.artifacts.dir != run.run_dir) {
                let dir = run.run_dir.clone();
                self.artifacts = scan_artifacts(&dir);
            }
        }
    }

    pub(super) fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.run {
            Some(r) if r.running() => {
                let st = r.state.lock().unwrap();
                let done = STAGES.iter().filter(|s| matches!(st.stages.get(**s).map(String::as_str), Some("done" | "skipped"))).count();
                let active = STAGES.iter().find(|s| st.stages.get(**s).map(String::as_str) == Some("active")).copied().unwrap_or("outline");
                format!("● {} ({}/{}) · PaperFlow", stage_name(active), done + 1, STAGES.len())
            }
            _ => "PaperFlow".to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    /// Thumbnail texture of a run's first PDF page (generated in the background).
    pub fn thumb(&mut self, ctx: &egui::Context, dir: &Path) -> Option<egui::TextureHandle> {
        match self.thumbs.map.get(dir) {
            Some(Thumb::Ready(p)) => {
                let p = p.clone();
                self.images.get(ctx, &p).0
            }
            Some(_) => None,
            None => {
                if !dir.join("final_paper.pdf").is_file() {
                    self.thumbs.map.insert(dir.to_path_buf(), Thumb::Missing);
                    return None;
                }
                if self.thumbs.busy >= 2 {
                    return None; // throttle; retried next frame
                }
                self.thumbs.busy += 1;
                self.thumbs.map.insert(dir.to_path_buf(), Thumb::Pending);
                let tx = self.thumbs.tx.clone();
                let d = dir.to_path_buf();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let t = crate::runs::ensure_thumb(&d);
                    let _ = tx.send((d, t));
                    ctx.request_repaint();
                });
                None
            }
        }
    }

    // =====================================================================
    // Keyboard shortcuts & command palette
    // =====================================================================
    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        let (k, n1, n2, n3, n4, n5, n6, enter, save, f5) = ctx.input_mut(|i| {
            (
                shortcut(i, cmd, Key::K) || shortcut(i, cmd, Key::P),
                shortcut(i, cmd, Key::Num1),
                shortcut(i, cmd, Key::Num2),
                shortcut(i, cmd, Key::Num3),
                shortcut(i, cmd, Key::Num4),
                shortcut(i, cmd, Key::Num5),
                shortcut(i, cmd, Key::N),
                shortcut(i, cmd, Key::Enter),
                shortcut(i, cmd, Key::S),
                shortcut(i, Modifiers::NONE, Key::F5),
            )
        });
        if k {
            self.palette = if self.palette.is_some() { None } else { Some(Palette::default()) };
        }
        let has_run = self.run.is_some();
        if n1 {
            self.go(View::Home);
        }
        if n2 || n6 {
            self.go(View::Compose);
        }
        if n3 && has_run {
            self.go(View::Live);
        }
        if n4 {
            self.go(View::Library);
        }
        if n5 {
            self.go(View::Settings);
        }
        if enter && self.view == View::Compose && !self.running() && self.settings.has_llm_key() {
            if self.draft.idea.trim().is_empty() || self.draft.log.trim().is_empty() {
                self.toast("Fill in the research idea and the experimental log first.", ToastKind::Err);
            } else {
                self.start(ctx.clone());
            }
        }
        if save {
            match &self.view {
                View::Settings => self.save_settings(),
                View::Result(_) if self.result_tab == ResultTab::Latex => self.recompile_tex(ctx),
                _ => {}
            }
        }
        if f5 && matches!(self.view, View::Library | View::Home) {
            self.refresh_runs();
            self.toast("Refreshed", ToastKind::Info);
        }
    }

    fn palette_items(&self) -> Vec<(String, String, PaletteAction)> {
        let mut v: Vec<(String, String, PaletteAction)> = vec![
            ("Home".into(), "Ctrl+1".into(), PaletteAction::Go(View::Home)),
            ("New paper / Compose".into(), "Ctrl+2".into(), PaletteAction::Go(View::Compose)),
            ("Library".into(), "Ctrl+4".into(), PaletteAction::Go(View::Library)),
            ("Settings".into(), "Ctrl+5".into(), PaletteAction::Go(View::Settings)),
            ("Load the CVPR example".into(), "Compose".into(), PaletteAction::Example),
            ("Toggle dark / light theme".into(), "Appearance".into(), PaletteAction::Theme),
            ("Open output folder".into(), crate::platform::file_manager().into(), PaletteAction::OpenOutput),
            ("Clear the compose draft".into(), "Compose".into(), PaletteAction::Clear),
        ];
        if self.run.is_some() {
            v.insert(2, ("Live run".into(), "Ctrl+3".into(), PaletteAction::Go(View::Live)));
        }
        if self.running() {
            v.push(("Stop the running paper".into(), "Run".into(), PaletteAction::Stop));
        } else if self.settings.has_llm_key() {
            v.push(("Write paper with the current draft".into(), "Ctrl+Enter".into(), PaletteAction::Write));
        }
        for r in self.runs.iter().take(30) {
            v.push((format!("Open: {}", r.title), r.status.clone(), PaletteAction::Open(r.dir.clone())));
        }
        v
    }

    pub(super) fn show_palette(&mut self, ctx: &egui::Context) {
        if self.palette.is_none() {
            return;
        }
        if self.runs_stamp.is_none() {
            self.refresh_runs();
        }
        let p = self.pal;
        let items = self.palette_items();
        let pal = self.palette.as_mut().unwrap();
        let q = pal.query.to_lowercase();
        let mut scored: Vec<(i32, &(String, String, PaletteAction))> =
            items.iter().filter_map(|it| fuzzy_score(&it.0.to_lowercase(), &q).map(|s| (s, it))).collect();
        scored.sort_by_key(|(s, _)| -*s);
        let n = scored.len();
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if down && n > 0 {
            pal.sel = (pal.sel + 1) % n;
        }
        if up && n > 0 {
            pal.sel = (pal.sel + n - 1) % n;
        }
        pal.sel = pal.sel.min(n.saturating_sub(1));
        let mut chosen: Option<PaletteAction> = if enter { scored.get(pal.sel).map(|x| x.1.2.clone()) } else { None };
        let mut close = esc;
        let screen = ctx.content_rect();
        let modal = egui::Modal::new(egui::Id::new("palette"))
            .backdrop_color(Color32::from_rgba_unmultiplied(20, 20, 19, 90))
            .frame(Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(ctx, |ui| {
                ui.set_width(560.0f32.min(screen.width() - 80.0));
                let r = ui.add(
                    TextEdit::singleline(&mut pal.query)
                        .hint_text("Type a command or a paper title…")
                        .font(FontId::proportional(16.0))
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(12, 10))
                        .frame(Frame::new().fill(p.field).stroke(Stroke::new(1.0, p.accent)).corner_radius(8)),
                );
                if r.changed() {
                    pal.sel = 0;
                }
                r.request_focus();
                ui.add_space(4.0);
                ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (i, (_, (label, hint, action))) in scored.iter().enumerate() {
                        let sel = i == pal.sel;
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
                        if sel {
                            ui.painter().rect_filled(rect, CornerRadius::same(8), p.card2);
                            if down || up {
                                ui.scroll_to_rect(rect, None);
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, CornerRadius::same(8), p.tint(p.border, 0.5));
                        }
                        let icon = match action {
                            PaletteAction::Open(_) => "📄",
                            PaletteAction::Go(_) => "→",
                            PaletteAction::Write => "✦",
                            PaletteAction::Stop => "■",
                            _ => "⚡",
                        };
                        ui.painter().text(
                            Pos2::new(rect.left() + 14.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            icon,
                            FontId::proportional(14.0),
                            if sel { p.text } else { p.weak },
                        );
                        let galley = ui.painter().layout(label.clone(), FontId::proportional(14.5), p.text, rect.width() - 160.0);
                        ui.painter().galley(Pos2::new(rect.left() + 40.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
                        ui.painter().text(
                            Pos2::new(rect.right() - 12.0, rect.center().y),
                            egui::Align2::RIGHT_CENTER,
                            hint,
                            FontId::proportional(12.0),
                            p.weak,
                        );
                        if resp.clicked() {
                            chosen = Some(action.clone());
                        }
                    }
                    if scored.is_empty() {
                        ui.label(RichText::new("No matches").color(p.weak));
                    }
                });
                ui.add_space(2.0);
                ui.label(RichText::new("↑↓ to navigate · Enter to run · Esc to close").size(11.5).color(p.weak));
            });
        if modal.should_close() {
            close = true;
        }
        if let Some(a) = chosen {
            self.palette = None;
            match a {
                PaletteAction::Go(v) => self.go(v),
                PaletteAction::Example => {
                    self.go(View::Compose);
                    self.load_example();
                }
                PaletteAction::Theme => {
                    self.settings.theme = if self.settings.theme == "light" { "dark".into() } else { "light".into() };
                    self.settings_edit.theme = self.settings.theme.clone();
                    let mut s = crate::settings::Settings::load();
                    s.theme = self.settings.theme.clone();
                    let _ = s.save();
                }
                PaletteAction::OpenOutput => {
                    let _ = std::fs::create_dir_all(&self.settings.output_root);
                    crate::util::open_with_shell(Path::new(&self.settings.output_root));
                }
                PaletteAction::Clear => self.confirm = Some(Confirm::ClearDraft),
                PaletteAction::Write => {
                    if self.draft.idea.trim().is_empty() || self.draft.log.trim().is_empty() {
                        self.go(View::Compose);
                        self.toast("Fill in the research idea and the experimental log first.", ToastKind::Err);
                    } else {
                        self.start(ctx.clone());
                    }
                }
                PaletteAction::Stop => self.confirm = Some(Confirm::CancelRun),
                PaletteAction::Open(d) => {
                    if self.running() && self.run.as_ref().is_some_and(|r| r.run_dir == d) {
                        self.go(View::Live);
                    } else {
                        self.open_result(d);
                    }
                }
            }
        } else if close {
            self.palette = None;
        }
    }

    // =====================================================================
    // Home dashboard
    // =====================================================================
    pub(super) fn home_view(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        if self.runs_stamp.is_none() {
            self.refresh_runs();
        }
        let hour: u32 = chrono::Local::now().format("%H").to_string().parse().unwrap_or(12);
        let greet = match hour {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        let _ = greet;
        let total = self.runs.len();
        let done = self.runs.iter().filter(|r| r.status == "done").count();
        let finished = self.runs.iter().filter(|r| matches!(r.status.as_str(), "done" | "failed")).count();
        let durations: Vec<f64> = self.runs.iter().filter(|r| r.status == "done").filter_map(|r| r.ended.map(|e| e - r.started)).collect();
        let avg = if durations.is_empty() { None } else { Some(durations.iter().sum::<f64>() / durations.len() as f64) };
        let tokens = self.runs.iter().fold((0u64, 0u64), |a, r| (a.0 + r.tokens.0, a.1 + r.tokens.1));
        let cost: f64 = self.runs.iter().map(|r| self.settings.usage_cost(r.usage_models.iter().map(|(m, i, o)| (m.as_str(), *i, *o)))).sum();

        let mut new_paper = false;
        let mut example = false;
        ScrollArea::vertical().id_salt("home").auto_shrink([false, false]).show(ui, |ui| {
            // ---- editorial hero ----
            ui.label(RichText::new(format!("{greet}.")).font(serif(52.0)).extra_letter_spacing(-1.0).color(p.text));
            ui.add_space(-6.0);
            ui.label(RichText::new("Turn a research idea and raw results into a submission-ready paper.").size(17.0).color(p.weak));
            ui.add_space(20.0);
            // ---- coral callout ----
            Frame::new().fill(p.accent).corner_radius(12).inner_margin(Margin::symmetric(40, 32)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 330.0).max(300.0));
                        ui.label(RichText::new("Start a new paper").font(serif(30.0)).extra_letter_spacing(-0.3).color(Color32::WHITE));
                        ui.add_space(-4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Agents outline, search and verify literature, render figures, write LaTeX and refine with simulated peer review.",
                                )
                                .size(15.0)
                                .color(Color32::from_rgb(255, 240, 232)),
                            )
                            .wrap(),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // inverted buttons on coral: cream fill / ink label
                        let cream = egui::Button::new(RichText::new("New paper").font(semi(14.0)).color(hex(0x141413)))
                            .fill(hex_cream())
                            .stroke(Stroke::NONE)
                            .corner_radius(8)
                            .min_size(Vec2::new(130.0, 40.0));
                        if ui.add(cream).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            new_paper = true;
                        }
                        let ghost = egui::Button::new(RichText::new("Try the example").font(semi(14.0)).color(Color32::WHITE))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 150)))
                            .corner_radius(8)
                            .min_size(Vec2::new(0.0, 40.0));
                        if ui.add(ghost).clicked() {
                            example = true;
                        }
                    });
                });
            });
            ui.add_space(24.0);
            // ---- stat tiles ----
            ui.columns(4, |c| {
                stat_tile(&mut c[0], p, "📄", "Papers written", &done.to_string(), &format!("{total} runs in total"), p.accent);
                stat_tile(
                    &mut c[1],
                    p,
                    "✔",
                    "Success rate",
                    &if finished > 0 { format!("{:.0}%", done as f64 / finished as f64 * 100.0) } else { "–".into() },
                    "of finished runs",
                    p.ok,
                );
                stat_tile(
                    &mut c[2],
                    p,
                    "⏱",
                    "Avg. time per paper",
                    &avg.map(fmt_duration).unwrap_or_else(|| "–".into()),
                    "end-to-end",
                    Color32::from_rgb(56, 189, 248),
                );
                stat_tile(
                    &mut c[3],
                    p,
                    "◆",
                    "Tokens used",
                    &fmt_tokens(tokens.0 + tokens.1),
                    &if tokens.0 + tokens.1 > 0 { format!("≈ ${cost:.2} estimated") } else { "tracked per run".into() },
                    p.text,
                );
            });
            ui.add_space(14.0);

            let right_w = 330.0;
            let avail = ui.available_width();
            ui.add_space(10.0);
            ui.horizontal_top(|ui| {
                let left_w = (avail - right_w - 18.0).max(360.0);
                ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(left_w);
                    self.home_recent(ui);
                });
                ui.add_space(4.0);
                ui.allocate_ui_with_layout(Vec2::new(right_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(right_w);
                    self.home_side(ui);
                });
            });
        });
        if new_paper {
            self.go(View::Compose);
        }
        if example {
            self.go(View::Compose);
            self.load_example();
        }
    }

    fn home_recent(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Recent papers").font(serif(26.0)).extra_letter_spacing(-0.3).color(p.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.runs.is_empty() && link_button(ui, p, "View all →").clicked() {
                    self.go(View::Library);
                }
            });
        });
        if self.runs.is_empty() {
            card(ui, p, |ui| {
                ui.label(RichText::new("Write your first paper in three steps").font(semi(16.0)).color(p.text));
                ui.add_space(4.0);
                for (n, t, d) in [
                    ("1", "Add a model API key", "Gemini, Claude, OpenAI, DeepSeek, Qwen, Ollama… in Settings. Keys never leave this computer."),
                    ("2", "Describe idea & results", "Paste notes or import Markdown, drop in any figures."),
                    ("3", "Click Write paper", "Agents outline, research, plot, write and refine. You get a PDF."),
                ] {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                        ui.painter().add(
                            egui::epaint::RectShape::filled(r, CornerRadius::same(14), Color32::WHITE)
                                .with_texture(p.grad, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
                        );
                        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n, semi(13.0), Color32::WHITE);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(t).font(semi(14.0)).color(p.text));
                            ui.add_space(-8.0);
                            ui.label(RichText::new(d).size(12.5).color(p.weak));
                        });
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, p, "Try the example", true, 0.0).clicked() {
                        self.go(View::Compose);
                        self.load_example();
                    }
                });
            });
            return;
        }
        let recent: Vec<_> = self.runs.iter().take(6).cloned().collect();
        let cols = ((ui.available_width() + 14.0) / 214.0).floor().clamp(1.0, 4.0) as usize;
        let w = (ui.available_width() - 14.0 * (cols as f32 - 1.0)) / cols as f32;
        let mut open = None;
        for row in recent.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for r in row {
                    let tex = self.thumb(&ctx, &r.dir);
                    if run_tile(ui, p, r, tex, w).clicked() {
                        open = Some(r.dir.clone());
                    }
                }
            });
            ui.add_space(10.0);
        }
        if let Some(d) = open {
            if self.running() && self.run.as_ref().is_some_and(|a| a.run_dir == d) {
                self.go(View::Live);
            } else {
                self.open_result(d);
            }
        }
    }

    fn home_side(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        if let Some(run) = &self.run
            && run.running()
        {
            let st = run.state.lock().unwrap();
            let done = STAGES.iter().filter(|s| matches!(st.stages.get(**s).map(String::as_str), Some("done" | "skipped"))).count();
            let active = STAGES.iter().find(|s| st.stages.get(**s).map(String::as_str) == Some("active")).copied().unwrap_or("outline");
            let elapsed = crate::runs::now_secs() - run.started;
            let title = if run.title.is_empty() { "Untitled paper".to_string() } else { run.title.clone() };
            drop(st);
            let mut go_live = false;
            card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                    ui.label(RichText::new("Writing now").font(semi(15.0)).color(p.accent));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(fmt_duration(elapsed)).color(p.weak));
                    });
                });
                ui.add(egui::Label::new(RichText::new(title).font(semi(14.0)).color(p.text)).truncate());
                ui.label(RichText::new(format!("{} · step {} of {}", stage_name(active), done + 1, STAGES.len())).size(12.5).color(p.weak));
                progress_bar(ui, p, done as f32 / STAGES.len() as f32);
                if ghost_button(ui, p, "Open live view →").clicked() {
                    go_live = true;
                }
            });
            if go_live {
                self.go(View::Live);
            }
            ui.add_space(12.0);
        }
        let has_key = self.settings.has_llm_key();
        let latex = self.latex_found.get_or_insert_with(|| crate::pdf::find_latex_bin(&self.settings.latex_bin_dir)).is_some();
        let s2 = !self.settings.s2_key.trim().is_empty();
        let mut goto_settings = false;
        card(ui, p, |ui| {
            card_title(ui, p, "Setup", "");
            for (ok, label, optional) in [(has_key, "Model API key", false), (latex, "LaTeX (pdflatex)", false), (s2, "Semantic Scholar key", true)] {
                ui.horizontal(|ui| {
                    let (icon, c) = if ok {
                        ("✔", p.ok)
                    } else if optional {
                        ("○", p.warn)
                    } else {
                        ("✕", p.err)
                    };
                    ui.label(RichText::new(icon).color(c));
                    ui.label(RichText::new(label).color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(if ok {
                                "ready"
                            } else if optional {
                                "optional"
                            } else {
                                "missing"
                            })
                            .size(12.0)
                            .color(p.weak),
                        );
                    });
                });
            }
            if (!has_key || !latex) && ghost_button(ui, p, "Open settings").clicked() {
                goto_settings = true;
            }
        });
        if goto_settings {
            self.go(View::Settings);
        }
        ui.add_space(12.0);
        code_card(ui, p, |ui| {
            ui.label(RichText::new("Shortcuts").font(semi(16.0)).color(p.on_code));
            ui.add_space(2.0);
            for (k, d) in [
                ("Ctrl K", "Command palette"),
                ("Ctrl 1–5", "Switch screens"),
                ("Ctrl N", "New paper"),
                ("Ctrl Enter", "Write paper"),
                ("Ctrl S", "Save settings / LaTeX"),
                ("F5", "Refresh library"),
            ] {
                ui.horizontal(|ui| {
                    Frame::new().fill(p.code_elev).corner_radius(6).inner_margin(Margin::symmetric(7, 2)).show(ui, |ui| {
                        ui.label(RichText::new(k).monospace().size(11.5).color(p.on_code));
                    });
                    ui.label(RichText::new(d).size(13.0).color(p.on_code_soft));
                });
            }
        });
    }

    // =====================================================================
    // Live insights side panel
    // =====================================================================
    pub(super) fn live_insights(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let ctx = ui.ctx().clone();
        let Some(run) = &self.run else { return };
        let st = run.state.lock().unwrap();
        let (i, o, calls) = st.total_tokens();
        let usage: Vec<(String, (u64, u64, u64))> = st.usage.iter().map(|(k, v)| (k.clone(), *v)).collect();
        let times: Vec<(&str, Option<(f64, Option<f64>)>)> = STAGES.iter().map(|s| (*s, st.stage_times.get(*s).copied())).collect();
        drop(st);
        let cost = self.settings.usage_cost(usage.iter().map(|(m, (i, o, _))| (m.as_str(), *i, *o)));
        ScrollArea::vertical().id_salt("insights").auto_shrink([false, false]).show(ui, |ui| {
            card(ui, p, |ui| {
                card_title(ui, p, "Usage", "Live token count from the model APIs");
                ui.columns(2, |c| {
                    mini_stat(&mut c[0], p, "Calls", &calls.to_string());
                    mini_stat(&mut c[1], p, "Est. cost", &format!("${cost:.2}"));
                    mini_stat(&mut c[0], p, "Input", &fmt_tokens(i));
                    mini_stat(&mut c[1], p, "Output", &fmt_tokens(o));
                });
                for (m, (mi, mo, mc)) in &usage {
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(m).size(12.0).color(p.weak)).truncate());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{} · {}×", fmt_tokens(mi + mo), mc)).size(12.0).color(p.text));
                        });
                    });
                }
            });
            ui.add_space(10.0);
            card(ui, p, |ui| {
                card_title(ui, p, "Stage timing", "");
                let now = crate::runs::now_secs();
                let max = times.iter().filter_map(|(_, t)| t.map(|(a, b)| b.unwrap_or(now) - a)).fold(1.0f64, f64::max);
                for (s, t) in &times {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(stage_name(s)).size(12.5).color(p.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let txt = match t {
                                Some((a, Some(b))) => fmt_duration(b - a),
                                Some((a, None)) => format!("{} …", fmt_duration(now - a)),
                                None => "–".into(),
                            };
                            ui.label(RichText::new(txt).size(12.0).color(p.weak));
                        });
                    });
                    let frac = t.map(|(a, b)| ((b.unwrap_or(now) - a) / max) as f32).unwrap_or(0.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(3), p.tint(p.border, 0.6));
                    let mut fr = r;
                    fr.set_width(r.width() * frac);
                    ui.painter().rect_filled(fr, CornerRadius::same(3), p.stage_color(s));
                    ui.add_space(2.0);
                }
            });
            ui.add_space(10.0);
            let a = &self.artifacts;
            let sections = a.sections.clone();
            let figures = a.figures.clone();
            let (cit, planned, draft, score) = (a.citations, a.planned_figures, a.draft_ready, a.best_score);
            card(ui, p, |ui| {
                card_title(ui, p, "Artifacts", "Updates as agents finish their work");
                artifact_row(
                    ui,
                    p,
                    "Outline",
                    if sections.is_empty() { "pending".into() } else { format!("{} sections", sections.len()) },
                    !sections.is_empty(),
                );
                artifact_row(ui, p, "Verified citations", if cit > 0 { cit.to_string() } else { "pending".into() }, cit > 0);
                artifact_row(
                    ui,
                    p,
                    "Figures",
                    if figures.is_empty() {
                        if planned > 0 { format!("{planned} planned") } else { "pending".into() }
                    } else {
                        format!("{} rendered", figures.len())
                    },
                    !figures.is_empty(),
                );
                artifact_row(ui, p, "LaTeX draft", if draft { "ready".into() } else { "pending".into() }, draft);
                artifact_row(ui, p, "Reviewer score", score.map(|s| format!("{s:.0} / 10")).unwrap_or_else(|| "pending".into()), score.is_some());
                if !sections.is_empty() {
                    egui::CollapsingHeader::new(RichText::new("Sections").size(12.5).color(p.weak)).id_salt("live-sections").show(ui, |ui| {
                        for s in &sections {
                            ui.label(RichText::new(format!("•  {s}")).size(12.5).color(p.text));
                        }
                    });
                }
                if !figures.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for f in &figures {
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(84.0, 60.0), Sense::click());
                            ui.painter().rect_filled(r, CornerRadius::same(6), Color32::WHITE);
                            if let (Some(t), _) = self.images.get(&ctx, f) {
                                let s = t.size_vec2();
                                let k = (r.width() / s.x).min(r.height() / s.y);
                                egui::Image::new((t.id(), s * k)).paint_at(ui, Rect::from_center_size(r.center(), s * k));
                            }
                            if resp.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                                self.figure_zoom = Some(f.clone());
                            }
                        }
                    });
                }
            });
        });
    }

    // =====================================================================
    // Result tabs: Review, LaTeX, Stats
    // =====================================================================
    pub(super) fn review_tab(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let det = self.details.as_ref().unwrap();
        if det.reviews.is_empty() {
            card(ui, p, |ui| {
                ui.label(RichText::new("No reviews yet. The refinement stage produces simulated peer reviews of each draft.").color(p.weak));
            });
            return;
        }
        let reviews = det.reviews.clone();
        let worklog = det.worklog.clone().unwrap_or(Value::Null);
        ScrollArea::vertical().id_salt("review").auto_shrink([false, false]).show(ui, |ui| {
            ui.columns(2, |c| {
                card(&mut c[0], p, |ui| {
                    card_title(ui, p, "Overall score by revision", "Simulated reviewer ensemble (3 reviews + meta review)");
                    score_chart(ui, p, &reviews, &worklog);
                });
                // The final paper is the last *kept* revision: reverted rounds don't count.
                let fi = final_review_index(&reviews, &worklog);
                let last = &reviews[fi].1;
                card(&mut c[1], p, |ui| {
                    let label = &reviews[fi].0;
                    let name = if label == "v0" { "initial draft".to_string() } else { label.clone() };
                    card_title(ui, p, &format!("Final paper review ({name})"), last["Decision"].as_str().unwrap_or(""));
                    for (k, max) in [
                        ("Overall", 10.0),
                        ("Soundness", 4.0),
                        ("Presentation", 4.0),
                        ("Contribution", 4.0),
                        ("Originality", 4.0),
                        ("Quality", 4.0),
                        ("Clarity", 4.0),
                        ("Significance", 4.0),
                        ("Confidence", 5.0),
                    ] {
                        let v = num(&last[k]);
                        ui.horizontal(|ui| {
                            ui.add_sized(Vec2::new(96.0, 18.0), egui::Label::new(RichText::new(k).size(12.5).color(p.weak)));
                            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width() - 44.0, 8.0), Sense::hover());
                            ui.painter().rect_filled(r, CornerRadius::same(4), p.tint(p.border, 0.6));
                            if let Some(v) = v {
                                let mut fr = r;
                                fr.set_width(r.width() * (v / max).clamp(0.0, 1.0) as f32);
                                let c = if k == "Overall" { p.accent } else { p.text };
                                ui.painter().rect_filled(fr, CornerRadius::same(4), c);
                            }
                            ui.label(RichText::new(v.map(|v| format!("{v:.0}/{max:.0}")).unwrap_or_else(|| "–".into())).size(12.0).color(p.text));
                        });
                    }
                });
            });
            ui.add_space(12.0);
            // round history
            if let Some(m) = worklog.as_object() {
                let rounds: Vec<&Value> = m.values().filter(|v| v.get("round").is_some()).collect();
                if !rounds.is_empty() {
                    card(ui, p, |ui| {
                        card_title(ui, p, "Revision rounds", "Each round the writer revises the paper; changes are kept only if the reviewer score improves.");
                        for r in rounds {
                            let outcome = r["outcome"].as_str().unwrap_or("");
                            let (txt, c) = if outcome.starts_with("ACCEPTED") {
                                ("ACCEPTED", p.ok)
                            } else if outcome.starts_with("REJECTED") {
                                ("REVERTED", p.warn)
                            } else {
                                (outcome, p.weak)
                            };
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("Round {}", r["round"])).font(semi(14.0)).color(p.text));
                                pill(ui, p, txt, c);
                                let before = num(&r["scores_before"]["Overall"]).unwrap_or(0.0);
                                let after = num(&r["scores_after"]["Overall"]).unwrap_or(0.0);
                                ui.label(RichText::new(format!("Overall {before:.0} → {after:.0}")).color(p.text));
                                ui.label(
                                    RichText::new(format!(
                                        "sub-scores +{:.0} / −{:.0}",
                                        num(&r["total_gain"]).unwrap_or(0.0),
                                        num(&r["total_drop"]).unwrap_or(0.0)
                                    ))
                                    .size(12.5)
                                    .color(p.weak),
                                );
                            });
                        }
                    });
                    ui.add_space(12.0);
                }
            }
            let last = reviews[final_review_index(&reviews, &worklog)].1.clone();
            for (k, title) in [
                ("Summary", "Summary"),
                ("Strengths", "Strengths"),
                ("Weaknesses", "Weaknesses"),
                ("Questions", "Questions for the authors"),
                ("Limitations", "Limitations"),
            ] {
                let v = &last[k];
                if v.is_null() {
                    continue;
                }
                card(ui, p, |ui| {
                    card_title(ui, p, title, "");
                    match v {
                        Value::Array(items) => {
                            for it in items {
                                ui.horizontal_top(|ui| {
                                    let c = match k {
                                        "Strengths" => p.ok,
                                        "Weaknesses" => p.err,
                                        _ => p.accent,
                                    };
                                    ui.label(RichText::new("●").size(9.0).color(c));
                                    ui.add(egui::Label::new(RichText::new(crate::util::py_str(it)).color(p.text)).wrap());
                                });
                            }
                        }
                        other => {
                            ui.add(egui::Label::new(RichText::new(crate::util::py_str(other)).color(p.text)).wrap());
                        }
                    }
                });
                ui.add_space(10.0);
            }
        });
    }

    pub(super) fn latex_tab(&mut self, ui: &mut egui::Ui, dir: &Path) {
        let p = self.pal;
        let tex_path = self.details.as_ref().and_then(|d| d.tex_path.clone());
        let Some(tex_path) = tex_path else {
            card(ui, p, |ui| {
                ui.label(RichText::new("No LaTeX source was produced for this run.").color(p.weak));
            });
            return;
        };
        if self.tex.as_ref().is_none_or(|t| t.run != dir) {
            let text = crate::util::read_to_string(&tex_path);
            self.tex = Some(TexEditor { run: dir.to_path_buf(), original: text.clone(), text, compiling: None, error: None, started: None });
        }
        let mut recompile = false;
        let mut revert = false;
        let ed = self.tex.as_ref().unwrap();
        let dirty = ed.text != ed.original;
        let compiling = ed.compiling.is_some();
        let elapsed = ed.started.map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tex_path.file_name().unwrap_or_default().to_string_lossy()).monospace().color(p.weak));
            if dirty {
                pill(ui, p, "UNSAVED", p.warn);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compiling {
                    ui.add(egui::Spinner::new().color(p.accent));
                    ui.label(RichText::new(format!("Compiling… {}", fmt_duration(elapsed))).color(p.weak));
                } else if primary_button(ui, p, "⟳  Save & recompile", true, 0.0).on_hover_text("Ctrl+S").clicked() {
                    recompile = true;
                }
                if dirty && !compiling && ghost_button(ui, p, "Revert").clicked() {
                    revert = true;
                }
                if ghost_button(ui, p, "Copy all").clicked() {
                    ui.ctx().copy_text(self.tex.as_ref().unwrap().text.clone());
                }
                if ghost_button(ui, p, "Open externally").clicked() {
                    crate::util::open_with_shell(&tex_path);
                }
            });
        });
        ui.add_space(4.0);
        let err = self.tex.as_ref().unwrap().error.clone();
        if let Some(e) = &err {
            Frame::new().fill(p.tint(p.err, 0.08)).stroke(Stroke::new(1.0, p.tint(p.err, 0.4))).corner_radius(10).inner_margin(Margin::same(10)).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    egui::CollapsingHeader::new(RichText::new("⚠ Compilation failed. Show the LaTeX log tail").color(p.err)).id_salt("tex-err").show(
                        ui,
                        |ui| {
                            ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                                ui.add(egui::Label::new(RichText::new(e.trim()).monospace().size(12.0)).wrap());
                            });
                        },
                    );
                },
            );
            ui.add_space(4.0);
        }
        let ed = self.tex.as_mut().unwrap();
        let mut layouter = move |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = highlight_latex(buf.as_str(), true);
            job.wrap.max_width = wrap;
            ui.painter().layout_job(job)
        };
        Frame::new().fill(p.code).corner_radius(12).inner_margin(Margin::same(8)).show(ui, |ui| {
            ScrollArea::vertical().id_salt("tex-edit").auto_shrink([false, false]).show(ui, |ui| {
                ui.add_enabled(
                    !compiling,
                    TextEdit::multiline(&mut ed.text)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(30)
                        .frame(Frame::NONE)
                        .margin(Margin::same(10))
                        .layouter(&mut layouter),
                );
            });
        });
        if revert {
            ed.text = ed.original.clone();
        }
        if recompile {
            self.recompile_tex(ui.ctx());
        }
    }

    pub(super) fn recompile_tex(&mut self, ctx: &egui::Context) {
        let Some(ed) = &mut self.tex else { return };
        if ed.compiling.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let (run, text, bin) = (ed.run.clone(), ed.text.clone(), self.settings.latex_bin_dir.clone());
        ed.compiling = Some(rx);
        ed.error = None;
        ed.started = Some(Instant::now());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = crate::runs::recompile(&run, &text, &bin);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
    }

    pub(super) fn stats_tab(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let det = self.details.as_ref().unwrap();
        let usage = det.usage.clone();
        let tb = det.time_breakdown.clone();
        ScrollArea::vertical().id_salt("stats").auto_shrink([false, false]).show(ui, |ui| {
            ui.columns(2, |c| {
                card(&mut c[0], p, |ui| {
                    card_title(ui, p, "Time per agent", "");
                    match tb.as_ref().and_then(|v| v.as_object()) {
                        Some(m) => {
                            let total = m.get("Total_Time_Span").and_then(|v| v.as_f64());
                            let items: Vec<(String, f64)> =
                                m.iter().filter(|(k, _)| *k != "Total_Time_Span").filter_map(|(k, v)| v.as_f64().map(|f| (k.clone(), f))).collect();
                            let max = items.iter().map(|x| x.1).fold(1.0, f64::max);
                            for (k, v) in &items {
                                let name = k
                                    .replace("Agent", "")
                                    .replace("ContentRefinement", "Refinement")
                                    .replace("SectionWriting", "Writing")
                                    .replace("Plotting", "Figures")
                                    .replace('+', " + ");
                                ui.horizontal(|ui| {
                                    ui.add_sized(Vec2::new(130.0, 18.0), egui::Label::new(RichText::new(name).size(12.5).color(p.weak)));
                                    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width() - 64.0, 10.0), Sense::hover());
                                    ui.painter().rect_filled(r, CornerRadius::same(5), p.tint(p.border, 0.6));
                                    let mut fr = r;
                                    fr.set_width(r.width() * (*v / max) as f32);
                                    ui.painter().rect_filled(fr, CornerRadius::same(5), p.accent);
                                    ui.label(RichText::new(fmt_duration(*v)).size(12.0).color(p.text));
                                });
                            }
                            if let Some(t) = total {
                                ui.separator();
                                ui.label(RichText::new(format!("Total: {}", fmt_duration(t))).font(semi(14.0)).color(p.text));
                            }
                        }
                        None => {
                            ui.label(RichText::new("Timing is recorded when a run completes.").color(p.weak));
                        }
                    }
                });
                card(&mut c[1], p, |ui| {
                    card_title(
                        ui,
                        p,
                        "Token usage & cost",
                        &format!(
                            "Estimate from each model's list price; ${:.2} / ${:.2} per 1M tokens for models without one (change in Settings)",
                            self.settings.price_in, self.settings.price_out
                        ),
                    );
                    match usage.as_ref().and_then(|u| u["models"].as_object()) {
                        Some(m) if !m.is_empty() => {
                            egui::Grid::new("usage-grid").striped(true).num_columns(5).spacing([16.0, 6.0]).show(ui, |ui| {
                                for h in ["Model", "Calls", "Input", "Output", "Cost"] {
                                    ui.label(RichText::new(h).font(semi(12.5)).color(p.weak));
                                }
                                ui.end_row();
                                let mut tot = (0u64, 0u64, 0u64);
                                let mut tot_cost = 0.0;
                                for (model, v) in m {
                                    let (i, o, c) = (v["input"].as_u64().unwrap_or(0), v["output"].as_u64().unwrap_or(0), v["calls"].as_u64().unwrap_or(0));
                                    tot = (tot.0 + i, tot.1 + o, tot.2 + c);
                                    ui.label(RichText::new(model).size(12.5));
                                    ui.label(c.to_string());
                                    ui.label(fmt_tokens(i));
                                    ui.label(fmt_tokens(o));
                                    let c_model = self.settings.model_cost(model, i, o);
                                    tot_cost += c_model;
                                    ui.label(format!("${c_model:.2}"));
                                    ui.end_row();
                                }
                                ui.label(RichText::new("Total").font(semi(13.0)));
                                ui.label(RichText::new(tot.2.to_string()).font(semi(13.0)));
                                ui.label(RichText::new(fmt_tokens(tot.0)).font(semi(13.0)));
                                ui.label(RichText::new(fmt_tokens(tot.1)).font(semi(13.0)));
                                ui.label(RichText::new(format!("${tot_cost:.2}")).font(semi(13.0)).color(p.accent));
                                ui.end_row();
                            });
                        }
                        _ => {
                            ui.label(RichText::new("No usage recorded for this run (runs from older versions don't track tokens).").color(p.weak));
                        }
                    }
                });
            });
        });
    }

    /// Copies a past run's inputs and settings into the compose draft.
    pub(super) fn reuse_inputs(&mut self, dir: &Path) {
        let inp = crate::runs::load_inputs(dir);
        if inp.idea.trim().is_empty() && inp.log.trim().is_empty() {
            self.toast("This run has no saved inputs.", ToastKind::Err);
            return;
        }
        let c = &inp.config;
        let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
        self.draft.title = inp.title;
        self.draft.idea = inp.idea;
        self.draft.log = inp.log;
        self.draft.figures = inp.figures.into_iter().map(|(path, caption)| DraftFigure { path, caption }).collect();
        let tdir = PathBuf::from(s("template_dir"));
        let tname = tdir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if self.templates.contains(&tname) {
            self.draft.template = tname;
            self.draft.custom_template.clear();
        } else if tdir.join("template.tex").exists() {
            self.draft.custom_template = tdir.to_string_lossy().into_owned();
        }
        for (dst, key) in [
            (&mut self.draft.writer_model, "writer_model"),
            (&mut self.draft.reflection_model, "reflection_model"),
            (&mut self.draft.plotting_model, "plotting_model"),
            (&mut self.draft.image_model, "image_model"),
            (&mut self.draft.research_cutoff, "research_cutoff"),
        ] {
            let v = s(key);
            if !v.is_empty() {
                *dst = v;
            }
        }
        if let Some(b) = c["use_plotting"].as_bool() {
            self.draft.use_plotting = b;
        }
        if let Some(n) = c["critic_rounds"].as_u64() {
            self.draft.critic_rounds = n as usize;
        }
        self.go(View::Compose);
        self.toast("Inputs loaded into Compose. Tweak them and write again.", ToastKind::Ok);
    }

    // =====================================================================
    // Settings: connection tests
    // =====================================================================
    pub(super) fn test_button(&mut self, ui: &mut egui::Ui, which: &'static str) {
        let p = self.pal;
        let s = &self.settings_edit;
        let (key, vertex) = match which {
            "gemini" => (
                s.gemini_key.clone(),
                (!s.vertex_project.trim().is_empty() && !s.vertex_location.trim().is_empty() && s.gemini_key.trim().is_empty())
                    .then(|| (s.vertex_project.trim().to_string(), s.vertex_location.trim().to_string())),
            ),
            "s2" => (s.s2_key.clone(), None),
            id => (s.key(id).to_string(), None),
        };
        let base = s.base_url(which).to_string();
        let can = which == "s2" || vertex.is_some() || s.provider_ready(which);
        ui.horizontal(|ui| {
            let running = matches!(self.tests.get(which), Some(TestState::Running));
            if running {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.label(RichText::new("Testing…").size(12.5).color(p.weak));
            } else if ui.add_enabled(can, egui::Button::new(RichText::new("Test connection").size(12.5)).corner_radius(8)).clicked() {
                self.tests.insert(which, TestState::Running);
                let tx = self.tests_tx.clone();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let r = crate::llm::test_connection(which, &key, &base, vertex.as_ref().map(|(a, b)| (a.as_str(), b.as_str())));
                    let _ = tx.send((which, r));
                    ctx.request_repaint();
                });
            }
            match self.tests.get(which) {
                Some(TestState::Ok(m)) => {
                    ui.label(RichText::new(format!("✔ {m}")).size(12.5).color(p.ok));
                }
                Some(TestState::Err(e)) => {
                    ui.add(egui::Label::new(RichText::new(format!("✕ {e}")).size(12.5).color(p.err)).truncate()).on_hover_text(e.clone());
                }
                _ => {}
            }
        });
    }
}

#[derive(Clone)]
enum PaletteAction {
    Go(View),
    Example,
    Theme,
    OpenOutput,
    Clear,
    Write,
    Stop,
    Open(PathBuf),
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------
/// Like `consume_key`, but also matches the *physical* key. With Ctrl held, Windows keyboard
/// layouts often deliver letters as control characters, so the logical key doesn't match.
fn shortcut(i: &mut egui::InputState, mods: Modifiers, key: Key) -> bool {
    let mut hit = false;
    i.events.retain(|e| {
        let m = matches!(e, egui::Event::Key { key: k, physical_key, pressed: true, modifiers, .. }
            if (*k == key || *physical_key == Some(key)) && modifiers.matches_logically(mods));
        hit |= m;
        !m
    });
    hit
}

pub fn stage_name(s: &str) -> &'static str {
    match s {
        "outline" => "Outline",
        "literature" => "Literature",
        "plotting" => "Figures",
        "writing" => "Writing",
        "refinement" => "Refinement",
        _ => "Pipeline",
    }
}

pub fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

/// Index of the review that describes the final paper: the last revision not reverted by refinement.
fn final_review_index(reviews: &[(String, Value)], worklog: &Value) -> usize {
    reviews
        .iter()
        .rposition(|(label, _)| label == "v0" || !worklog[label.as_str()]["outcome"].as_str().unwrap_or("").starts_with("REJECTED"))
        .unwrap_or(reviews.len() - 1)
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// Subsequence fuzzy match; higher is better. Contiguous / prefix matches score highest.
fn fuzzy_score(hay: &str, needle: &str) -> Option<i32> {
    if needle.is_empty() {
        return Some(0);
    }
    if let Some(pos) = hay.find(needle) {
        return Some(1000 - pos as i32);
    }
    let mut score = 0;
    let mut it = hay.chars().enumerate();
    let mut last = None;
    for c in needle.chars() {
        let (i, _) = it.by_ref().find(|(_, h)| *h == c)?;
        score += if last.is_some_and(|l| l + 1 == i) { 10 } else { 1 };
        last = Some(i);
    }
    Some(score)
}

fn scan_artifacts(dir: &Path) -> LiveArtifacts {
    let mut a = LiveArtifacts { dir: dir.to_path_buf(), scanned: Some(Instant::now()), ..Default::default() };
    if let Some(o) = crate::util::read_json(dir.join("outline.json")) {
        if let Some(secs) = o["section_plan"].as_array() {
            a.sections = secs.iter().filter_map(|s| s["section_title"].as_str().map(str::to_string)).collect();
        }
        a.planned_figures = o["plotting_plan"].as_array().map(|x| x.len()).unwrap_or(0);
    }
    if let Some(Value::Object(m)) = crate::util::read_json(dir.join("literature_agent_output").join("citation_map.json")) {
        a.citations = m.len();
    }
    if let Ok(rd) = std::fs::read_dir(dir.join("figures")) {
        let mut f: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("png" | "jpg"))).collect();
        f.sort();
        a.figures = f;
    }
    a.draft_ready = dir.join("latex_writeup").join("raw_draft_paper.tex").exists();
    let reviews = dir.join("content_refinement_workdir").join("peer_reviews");
    if let Ok(rd) = std::fs::read_dir(reviews) {
        a.best_score = rd
            .flatten()
            .filter_map(|e| crate::util::read_json(e.path()))
            .filter_map(|v| num(&v["Overall"]))
            .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))));
    }
    a
}

fn stat_tile(ui: &mut egui::Ui, p: Pal, icon: &str, label: &str, value: &str, sub: &str, color: Color32) {
    let _ = (icon, color);
    feature_card(ui, p, |ui| {
        ui.label(RichText::new(label.to_uppercase()).font(semi(11.0)).extra_letter_spacing(1.4).color(p.weak));
        ui.add_space(-2.0);
        ui.label(RichText::new(value).font(serif(40.0)).extra_letter_spacing(-0.8).color(p.text));
        ui.add_space(-8.0);
        ui.label(RichText::new(sub).size(13.0).color(p.weak));
    });
}

fn hex_cream() -> Color32 {
    Color32::from_rgb(0xfa, 0xf9, 0xf5)
}

fn mini_stat(ui: &mut egui::Ui, p: Pal, label: &str, value: &str) {
    ui.label(RichText::new(label).size(11.5).color(p.weak));
    ui.add_space(-9.0);
    ui.label(RichText::new(value).font(semi(18.0)).color(p.text));
}

fn artifact_row(ui: &mut egui::Ui, p: Pal, label: &str, value: String, ok: bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(if ok { "✔" } else { "○" }).size(12.5).color(if ok { p.ok } else { p.weak }));
        ui.label(RichText::new(label).size(13.0).color(p.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(12.5).color(if ok { p.text } else { p.weak }));
        });
    });
}

pub fn progress_bar(ui: &mut egui::Ui, p: Pal, frac: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(3), p.tint(p.border, 0.7));
    let mut fr = r;
    fr.set_width((r.width() * frac.clamp(0.0, 1.0)).max(6.0));
    ui.painter().add(
        egui::epaint::RectShape::filled(fr, CornerRadius::same(3), Color32::WHITE).with_texture(p.grad, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
    );
}

/// A paper card with first-page thumbnail; used by Home and the Library grid.
pub fn run_tile(ui: &mut egui::Ui, p: Pal, r: &crate::runs::RunSummary, tex: Option<egui::TextureHandle>, w: f32) -> egui::Response {
    let h = w * 1.05 + 62.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(12), p.card, Stroke::new(1.0, if hovered { p.weak } else { p.border }), egui::StrokeKind::Inside);
    let img = Rect::from_min_size(rect.min + Vec2::new(10.0, 10.0), Vec2::new(w - 20.0, w * 1.05 - 10.0));
    painter.rect_filled(img, CornerRadius::same(8), if r.status == "done" { Color32::WHITE } else { p.card2 });
    match tex {
        Some(t) => {
            let s = t.size_vec2();
            let k = img.width() / s.x;
            let shown = Vec2::new(img.width(), (s.y * k).min(img.height()));
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, (shown.y / (s.y * k)).min(1.0)));
            painter.add(egui::epaint::RectShape::filled(Rect::from_min_size(img.min, shown), CornerRadius::same(8), Color32::WHITE).with_texture(t.id(), uv));
        }
        None => {
            let (icon, c) = match r.status.as_str() {
                "running" => ("◉", p.accent),
                "failed" => ("✕", p.err),
                "done" => ("📄", p.weak),
                _ => ("◌", p.warn),
            };
            painter.text(img.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(30.0), p.tint(c, 0.8));
        }
    }
    // status dot
    let sc = p.status_color(&r.status);
    let badge = Rect::from_min_size(img.min + Vec2::new(8.0, 8.0), Vec2::new(r.status.len() as f32 * 8.0 + 26.0, 20.0));
    painter.rect(badge, CornerRadius::same(10), p.card2, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    painter.circle_filled(Pos2::new(badge.left() + 10.0, badge.center().y), 3.5, sc);
    painter.text(Pos2::new(badge.left() + 18.0, badge.center().y), egui::Align2::LEFT_CENTER, r.status.to_uppercase(), semi(10.0), p.text);
    let title_pos = Pos2::new(rect.left() + 12.0, img.bottom() + 8.0);
    let galley = painter.layout(r.title.clone(), serif(15.5), p.text, w - 24.0);
    let galley = if galley.rows.len() > 1 {
        let mut job = LayoutJob::simple(r.title.clone(), serif(15.5), p.text, w - 24.0);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        painter.layout_job(job)
    } else {
        galley
    };
    painter.galley(title_pos, galley, p.text);
    let mut meta = fmt_time(r.started);
    if let Some(e) = r.ended {
        meta = format!("{meta} · {}", fmt_duration(e - r.started));
    }
    let mut job = LayoutJob::simple(meta, FontId::proportional(11.5), p.weak, w - 24.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    painter.galley(title_pos + Vec2::new(0.0, 22.0), painter.layout_job(job), p.weak);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn score_chart(ui: &mut egui::Ui, p: Pal, reviews: &[(String, Value)], worklog: &Value) {
    let pts: Vec<(String, f64)> = reviews.iter().filter_map(|(l, r)| num(&r["Overall"]).map(|v| (l.clone(), v))).collect();
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 200.0), Sense::hover());
    let plot = Rect::from_min_max(rect.min + Vec2::new(30.0, 10.0), rect.max - Vec2::new(10.0, 26.0));
    let painter = ui.painter();
    for v in [0, 2, 4, 6, 8, 10] {
        let y = plot.bottom() - plot.height() * v as f32 / 10.0;
        painter.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], Stroke::new(1.0, p.tint(p.border, 0.6)));
        painter.text(Pos2::new(plot.left() - 8.0, y), egui::Align2::RIGHT_CENTER, v.to_string(), FontId::proportional(11.0), p.weak);
    }
    if pts.is_empty() {
        return;
    }
    let n = pts.len();
    let x = |i: usize| if n == 1 { plot.center().x } else { plot.left() + 16.0 + (plot.width() - 32.0) * i as f32 / (n - 1) as f32 };
    let y = |v: f64| plot.bottom() - plot.height() * (v / 10.0).clamp(0.0, 1.0) as f32;
    let line: Vec<Pos2> = pts.iter().enumerate().map(|(i, (_, v))| Pos2::new(x(i), y(*v))).collect();
    // area fill
    if n > 1 {
        let mut mesh = egui::Mesh::default();
        for (i, pnt) in line.iter().enumerate() {
            mesh.colored_vertex(*pnt, p.tint(p.accent, 0.28));
            mesh.colored_vertex(Pos2::new(pnt.x, plot.bottom()), p.tint(p.accent, 0.0));
            if i > 0 {
                let b = (i * 2) as u32;
                mesh.add_triangle(b - 2, b - 1, b);
                mesh.add_triangle(b - 1, b, b + 1);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.add(egui::Shape::line(line.clone(), Stroke::new(2.5, p.accent)));
    }
    for (i, ((label, v), pnt)) in pts.iter().zip(&line).enumerate() {
        let outcome = worklog[label.as_str()]["outcome"].as_str().unwrap_or("");
        let c = if i == 0 {
            p.accent
        } else if outcome.starts_with("REJECTED") {
            p.warn
        } else {
            p.ok
        };
        painter.circle_filled(*pnt, 6.0, p.card);
        painter.circle_stroke(*pnt, 6.0, Stroke::new(2.5, c));
        painter.text(*pnt - Vec2::new(0.0, 12.0), egui::Align2::CENTER_BOTTOM, format!("{v:.0}"), semi(12.0), p.text);
        painter.text(
            Pos2::new(pnt.x, plot.bottom() + 6.0),
            egui::Align2::CENTER_TOP,
            if i == 0 { "draft".to_string() } else { label.clone() },
            FontId::proportional(11.0),
            p.weak,
        );
    }
}

thread_local! {
    static HL_CACHE: std::cell::RefCell<(u64, bool, Option<LayoutJob>)> = const { std::cell::RefCell::new((0, false, None)) };
}

/// Minimal LaTeX syntax highlighting (commands, comments, math, braces), cached by content hash.
fn highlight_latex(text: &str, dark: bool) -> LayoutJob {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let key = h.finish();
    if let Some(job) = HL_CACHE.with(|c| {
        let c = c.borrow();
        (c.0 == key && c.1 == dark).then(|| c.2.clone()).flatten()
    }) {
        return job;
    }
    let font = FontId::monospace(13.0);
    let (plain, cmd, comment, math, brace) = if dark {
        (
            Color32::from_rgb(0xfa, 0xf9, 0xf5),
            Color32::from_rgb(0xe0, 0x93, 0x78),
            Color32::from_rgb(0x8e, 0x8b, 0x82),
            Color32::from_rgb(0x5d, 0xb8, 0xa6),
            Color32::from_rgb(0xe8, 0xa5, 0x5a),
        )
    } else {
        (
            Color32::from_rgb(30, 34, 48),
            Color32::from_rgb(79, 70, 229),
            Color32::from_rgb(130, 136, 150),
            Color32::from_rgb(5, 150, 105),
            Color32::from_rgb(180, 83, 9),
        )
    };
    let mut job = LayoutJob::default();
    let fmt = |c: Color32| TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    let b = text.as_bytes();
    let mut i = 0;
    let mut in_math = false;
    let mut start = 0;
    let mut cur = plain;
    let push = |job: &mut LayoutJob, s: usize, e: usize, c: Color32| {
        if e > s {
            job.append(&text[s..e], 0.0, fmt(c));
        }
    };
    while i < b.len() {
        let ch = b[i];
        let (seg_end, color, next) = if ch == b'%' && (i == 0 || b[i - 1] != b'\\') {
            let e = text[i..].find('\n').map_or(b.len(), |x| i + x);
            (e, comment, e)
        } else if ch == b'\\' {
            let mut e = i + 1;
            while e < b.len() && (b[e] as char).is_ascii_alphabetic() {
                e += 1;
            }
            if e == i + 1 && e < b.len() {
                e += 1;
                while e < b.len() && !text.is_char_boundary(e) {
                    e += 1;
                }
            }
            (e, cmd, e)
        } else if ch == b'$' {
            in_math = !in_math;
            (i + 1, math, i + 1)
        } else if ch == b'{' || ch == b'}' || ch == b'[' || ch == b']' {
            (i + 1, brace, i + 1)
        } else {
            // run of plain text
            let mut e = i + 1;
            while e < b.len() && !matches!(b[e], b'%' | b'\\' | b'$' | b'{' | b'}' | b'[' | b']') {
                e += 1;
            }
            (e, if in_math { math } else { plain }, e)
        };
        if color != cur {
            push(&mut job, start, i, cur);
            start = i;
            cur = color;
        }
        let _ = seg_end;
        i = next;
    }
    push(&mut job, start, b.len(), cur);
    HL_CACHE.with(|c| *c.borrow_mut() = (key, dark, Some(job.clone())));
    job
}
