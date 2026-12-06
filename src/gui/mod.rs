//! Native egui front-end: app shell, theme, shared widgets, image cache, toasts and dialogs.

mod extras;
mod updates;
mod views;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Shadow,
    Stroke, StrokeKind, TextStyle, TextureHandle, TextureOptions, Vec2,
};
use serde::{Deserialize, Serialize};

use crate::runs::{ActiveRun, RunDetails, RunSummary};
use crate::settings::Settings;

pub fn run() -> anyhow::Result<()> {
    let icon = image::load_from_memory(crate::assets::ICON_PNG).ok().map(|img| {
        let img = img.to_rgba8();
        let (w, h) = img.dimensions();
        egui::IconData { rgba: img.into_raw(), width: w, height: h }
    });
    let mut viewport =
        // app id: Linux desktops match it to the .desktop entry from scripts/install.sh
        egui::ViewportBuilder::default().with_title("PaperFlow").with_app_id("paperflow").with_inner_size([1320.0, 860.0]).with_min_inner_size([980.0, 640.0]).with_drag_and_drop(true);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        // Don't restore window geometry: a window closed while minimized would otherwise reopen off-screen.
        persist_window: false,
        // test/screenshot mode (PO_DEV_VIEW) never reads or writes the user's saved UI state
        persistence_path: Some(if std::env::var_os("PO_DEV_VIEW").is_some() {
            let p = std::env::temp_dir().join(format!("paperflow_dev_ui_{}.ron", std::process::id()));
            let _ = std::fs::remove_file(&p);
            p
        } else {
            crate::util::appdata_dir().join("ui_state.ron")
        }),
        ..Default::default()
    };
    // app id stays "PaperOrchestra Studio": it names the storage folder that holds saved drafts
    eframe::run_native("PaperOrchestra Studio", options, Box::new(|cc| Ok(Box::new(StudioApp::new(cc))))).map_err(|e| anyhow::anyhow!("{e}"))
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------
/// Design tokens, following design-md/claude/DESIGN.md: a warm cream canvas, ink text,
/// coral as the only brand accent (used scarcely), dark warm "code-window" surfaces,
/// hairline borders instead of shadows.
#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    /// page floor (canvas)
    pub bg: Color32,
    /// sidebar / soft bands (surface-soft)
    pub side: Color32,
    /// content cards: canvas + hairline
    pub card: Color32,
    /// feature cards, active tabs, selected rows (surface-card)
    pub card2: Color32,
    /// text inputs
    pub field: Color32,
    /// hairline
    pub border: Color32,
    /// ink
    pub text: Color32,
    /// body text
    pub body: Color32,
    /// muted
    pub weak: Color32,
    /// coral primary
    pub accent: Color32,
    /// coral pressed
    pub accent2: Color32,
    pub teal: Color32,
    pub amber: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
    /// code-window surfaces (always dark)
    pub code: Color32,
    pub code_soft: Color32,
    pub code_elev: Color32,
    pub on_code: Color32,
    pub on_code_soft: Color32,
    pub grad: egui::TextureId,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Pal {
    fn new(dark: bool) -> Self {
        let base = Pal {
            dark,
            bg: hex(0xfaf9f5),
            side: hex(0xf5f0e8),
            card: hex(0xfaf9f5),
            card2: hex(0xefe9de),
            field: hex(0xfdfcf9),
            border: hex(0xe6dfd8),
            text: hex(0x141413),
            body: hex(0x3d3d3a),
            weak: hex(0x6c6a64),
            accent: hex(0xcc785c),
            accent2: hex(0xa9583e),
            teal: hex(0x5db8a6),
            amber: hex(0xe8a55a),
            ok: hex(0x5db872),
            warn: hex(0xd4a017),
            err: hex(0xc64545),
            code: hex(0x181715),
            code_soft: hex(0x1f1e1b),
            code_elev: hex(0x252320),
            on_code: hex(0xfaf9f5),
            on_code_soft: hex(0xa09d96),
            grad: egui::TextureId::default(),
        };
        if dark {
            // Warm dark variant built from the system's dark product surfaces.
            Pal {
                bg: hex(0x181715),
                side: hex(0x1f1e1b),
                card: hex(0x1f1e1b),
                card2: hex(0x2a2825),
                field: hex(0x181715),
                border: hex(0x34312c),
                text: hex(0xfaf9f5),
                body: hex(0xd9d5cc),
                weak: hex(0xa09d96),
                code: hex(0x141312),
                code_soft: hex(0x1b1a18),
                ..base
            }
        } else {
            base
        }
    }

    pub fn tint(&self, c: Color32, a: f32) -> Color32 {
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
    }

    /// Stage markers stay inside the system palette (coral, teal, amber, success, muted).
    pub fn stage_color(&self, stage: &str) -> Color32 {
        match stage {
            "outline" => self.teal,
            "literature" => self.amber,
            "plotting" => self.accent,
            "writing" => hex(0x8e8b82),
            "refinement" => self.ok,
            _ => self.weak,
        }
    }

    pub fn status_color(&self, status: &str) -> Color32 {
        match status {
            "done" => self.ok,
            "running" => self.accent,
            "failed" => self.err,
            _ => self.warn,
        }
    }
}

fn apply_theme(ctx: &egui::Context, p: &Pal) {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    // elevation is colour-block first; shadows are rare and faint
    v.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if p.dark { 110 } else { 22 }) };
    v.popup_shadow = Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(if p.dark { 90 } else { 18 }) };
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = p.field;
    v.text_edit_bg_color = Some(p.field);
    v.faint_bg_color = p.tint(p.card2, 0.6);
    v.code_bg_color = p.card2;
    v.hyperlink_color = p.accent;
    v.override_text_color = Some(p.text);
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.err;
    v.selection.bg_fill = p.tint(p.accent, 0.28);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.text_cursor.stroke = Stroke::new(1.5, p.accent);
    let r = CornerRadius::same(8);
    // Default / pressed only: hover keeps the resting look (per the design system).
    for (w, fill) in [
        (&mut v.widgets.noninteractive, p.card),
        (&mut v.widgets.inactive, p.field),
        (&mut v.widgets.hovered, p.field),
        (&mut v.widgets.active, p.card2),
        (&mut v.widgets.open, p.card2),
    ] {
        w.corner_radius = r;
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.body);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, if p.dark { hex(0x4a463f) } else { hex(0xd6cdc2) });
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.open.bg_stroke = Stroke::new(1.0, p.border);
    v.slider_trailing_fill = true;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(12.0, 10.0);
        s.spacing.button_padding = Vec2::new(16.0, 8.0);
        s.spacing.interact_size.y = 34.0;
        s.spacing.combo_height = 320.0;
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
        s.spacing.menu_margin = Margin::same(6);
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.5));
        s.text_styles.insert(TextStyle::Button, semi(14.0));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
        s.text_styles.insert(TextStyle::Heading, serif(28.0));
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
    });
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let index = crate::platform::font_index();
    let mut load = |name: &str, files: &[&str]| -> bool {
        let Some(path) = crate::platform::find_font(&index, files) else { return false };
        match std::fs::read(&path) {
            Ok(bytes) => {
                fonts.font_data.insert(name.into(), FontData::from_owned(bytes).into());
                true
            }
            Err(_) => false,
        }
    };
    // Humanist sans for UI (Inter if installed, else the platform UI font); serif display; mono.
    // Each list covers Windows, macOS and common Linux font packages, in order of preference.
    let ui = load(
        "ui",
        &[
            "Inter-Regular.ttf",
            "InterVariable.ttf",
            "segoeui.ttf",
            "SFNS.ttf",
            "HelveticaNeue.ttc",
            "NotoSans-Regular.ttf",
            "Ubuntu-R.ttf",
            "Cantarell-Regular.otf",
            "DejaVuSans.ttf",
            "LiberationSans-Regular.ttf",
        ],
    );
    let semi = load(
        "ui-semibold",
        &[
            "Inter-Medium.ttf",
            "seguisb.ttf",
            "segoeuib.ttf",
            "NotoSans-Medium.ttf",
            "NotoSans-SemiBold.ttf",
            "Ubuntu-M.ttf",
            "DejaVuSans-Bold.ttf",
            "LiberationSans-Bold.ttf",
        ],
    );
    let serif = load(
        "serif",
        &[
            "TiemposHeadline-Regular.otf",
            "georgia.ttf",
            "Georgia.ttf",
            "constan.ttf",
            "cambria.ttc",
            "NotoSerif-Regular.ttf",
            "DejaVuSerif.ttf",
            "LiberationSerif-Regular.ttf",
            "Times New Roman.ttf",
        ],
    );
    let mono = load(
        "mono",
        &[
            "JetBrainsMono-Regular.ttf",
            "CascadiaMono.ttf",
            "consola.ttf",
            "SFNSMono.ttf",
            "Menlo.ttc",
            "UbuntuMono-R.ttf",
            "DejaVuSansMono.ttf",
            "NotoSansMono-Regular.ttf",
            "LiberationMono-Regular.ttf",
        ],
    );
    let sym = load("symbols", &["seguisym.ttf", "Apple Symbols.ttf", "NotoSansSymbols2-Regular.ttf", "DejaVuSans.ttf"]);
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if ui {
        prop.insert(0, "ui".into());
    }
    if sym {
        prop.push("symbols".into());
    }
    let fallback: Vec<String> = fonts.families[&FontFamily::Proportional].clone();
    if mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    }
    let family = |first: bool, name: &str| -> Vec<String> {
        let mut v = Vec::new();
        if first {
            v.push(name.to_string());
        }
        v.extend(fallback.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Name("serif".into()), family(serif, "serif"));
    fonts.families.insert(FontFamily::Name("semi".into()), family(semi, "ui-semibold"));
    ctx.set_fonts(fonts);
}

/// Serif display face, always at regular weight (never bold, per the design system).
pub fn serif(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("serif".into()))
}

/// Display headlines: alias of [`serif`].
pub fn bold(size: f32) -> FontId {
    serif(size)
}

/// Medium-weight sans for titles, labels and buttons.
pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}

// ---------------------------------------------------------------------------
// Persistent compose draft
// ---------------------------------------------------------------------------
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct DraftFigure {
    pub path: PathBuf,
    pub caption: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Draft {
    pub title: String,
    pub idea: String,
    pub log: String,
    pub figures: Vec<DraftFigure>,
    pub template: String,
    pub custom_template: String,
    pub writer_model: String,
    pub reflection_model: String,
    pub plotting_model: String,
    pub image_model: String,
    pub research_cutoff: String,
    pub use_plotting: bool,
    pub critic_rounds: usize,
}

impl Default for Draft {
    fn default() -> Self {
        Draft::from_settings(&Settings::default())
    }
}

impl Draft {
    fn from_settings(s: &Settings) -> Self {
        Draft {
            title: String::new(),
            idea: String::new(),
            log: String::new(),
            figures: Vec::new(),
            template: s.template.clone(),
            custom_template: String::new(),
            writer_model: s.writer_model.clone(),
            reflection_model: s.reflection_model.clone(),
            plotting_model: s.plotting_model.clone(),
            image_model: s.image_model.clone(),
            research_cutoff: String::new(),
            use_plotting: s.use_plotting,
            critic_rounds: s.critic_rounds,
        }
    }
}

// ---------------------------------------------------------------------------
// Background image loading (thumbnails, figures, rendered PDF pages)
// ---------------------------------------------------------------------------
enum Slot {
    Loading,
    Ready(TextureHandle),
    Failed,
}

pub struct ImageCache {
    map: HashMap<PathBuf, Slot>,
    tx: Sender<(PathBuf, Option<ColorImage>)>,
    rx: Receiver<(PathBuf, Option<ColorImage>)>,
}

impl ImageCache {
    fn new() -> Self {
        let (tx, rx) = channel();
        ImageCache { map: HashMap::new(), tx, rx }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((path, img)) = self.rx.try_recv() {
            let slot = match img {
                Some(img) => Slot::Ready(ctx.load_texture(path.to_string_lossy(), img, TextureOptions::LINEAR)),
                None => Slot::Failed,
            };
            self.map.insert(path, slot);
        }
    }

    /// Returns the texture if loaded; otherwise starts loading it. `None` with `failed=true` means unreadable.
    pub fn get(&mut self, ctx: &egui::Context, path: &Path) -> (Option<TextureHandle>, bool) {
        match self.map.get(path) {
            Some(Slot::Ready(t)) => (Some(t.clone()), false),
            Some(Slot::Failed) => (None, true),
            Some(Slot::Loading) => (None, false),
            None => {
                self.map.insert(path.to_path_buf(), Slot::Loading);
                let tx = self.tx.clone();
                let p = path.to_path_buf();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let img = image::open(&p).ok().map(|img| {
                        let img = if img.width() > 1400 || img.height() > 1400 { img.thumbnail(1400, 1400) } else { img };
                        let rgba = img.to_rgba8();
                        ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
                    });
                    let _ = tx.send((p, img));
                    ctx.request_repaint();
                });
                (None, false)
            }
        }
    }

    pub fn forget(&mut self, path: &Path) {
        self.map.remove(path);
    }
}

pub enum Pages {
    Loading,
    Ready(Vec<TextureHandle>),
    Failed(String),
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------
#[derive(Clone, PartialEq)]
pub enum View {
    Home,
    Compose,
    Live,
    Library,
    Result(PathBuf),
    Settings,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ResultTab {
    Paper,
    Figures,
    Citations,
    Review,
    Latex,
    Stats,
    Outline,
    Log,
}

pub enum Confirm {
    Delete(PathBuf, String),
    CancelRun,
    CloseWhileRunning,
    ClearDraft,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ToastKind {
    Info,
    Ok,
    Err,
}

struct Toast {
    text: String,
    kind: ToastKind,
    born: Instant,
}

pub struct StudioApp {
    pub view: View,
    pub settings: Settings,
    pub settings_edit: Settings,
    pub settings_dirty: bool,
    pub draft: Draft,
    pub run: Option<ActiveRun>,
    pub runs: Vec<RunSummary>,
    pub runs_stamp: Option<Instant>,
    pub search: String,
    pub details: Option<RunDetails>,
    pub result_tab: ResultTab,
    pub pages: Option<(PathBuf, Pages)>,
    pages_rx: Option<Receiver<(PathBuf, Result<Vec<ColorImage>, String>)>>,
    pub images: ImageCache,
    toasts: Vec<Toast>,
    pub confirm: Option<Confirm>,
    allow_close: bool,
    pub pal: Pal,
    applied_dark: Option<bool>,
    grad: Option<TextureHandle>,
    pub templates: Vec<String>,
    pub log_filter: Option<String>,
    pub show_keys: bool,
    pub latex_found: Option<Option<PathBuf>>,
    pub figure_zoom: Option<PathBuf>,
    pub page_zoom: f32,
    // ---- advanced features ----
    pub palette: Option<extras::Palette>,
    view_changed: Instant,
    last_view_kind: u8,
    was_running: bool,
    last_title: String,
    pub tests: HashMap<&'static str, extras::TestState>,
    pub tests_rx: Receiver<(&'static str, Result<(String, Vec<crate::models::ModelInfo>), String>)>,
    pub tests_tx: Sender<(&'static str, Result<(String, Vec<crate::models::ModelInfo>), String>)>,
    /// Models reported by each provider's "Test connection" (persisted in models_cache.json),
    /// offered in the model pickers and used for limits and prices.
    pub fetched_models: HashMap<&'static str, Vec<crate::models::ModelInfo>>,
    pub artifacts: extras::LiveArtifacts,
    pub thumbs: extras::Thumbs,
    pub tex: Option<extras::TexEditor>,
    pub lib_filter: String,
    pub lib_sort: usize,
    pub lib_grid: bool,
    pub updater: updates::Updater,
}

impl StudioApp {
    fn new(cc: &eframe::CreationContext) -> Self {
        install_fonts(&cc.egui_ctx);
        let settings = Settings::load();
        let draft = cc.storage.and_then(|s| eframe::get_value::<Draft>(s, "draft")).unwrap_or_else(|| Draft::from_settings(&settings));
        let pal = Pal::new(settings.theme != "light");
        let mut templates = crate::assets::template_names();
        if templates.is_empty() {
            templates.push("cvpr2025".into());
        }
        let first_run = !settings.has_llm_key();
        let (tests_tx, tests_rx) = channel();
        let lib_grid = cc.storage.and_then(|s| eframe::get_value::<bool>(s, "lib_grid")).unwrap_or(true);
        let mut app = StudioApp {
            view: if first_run { View::Settings } else { View::Home },
            settings_edit: settings.clone(),
            settings,
            settings_dirty: false,
            draft,
            run: None,
            runs: Vec::new(),
            runs_stamp: None,
            search: String::new(),
            details: None,
            result_tab: ResultTab::Paper,
            pages: None,
            pages_rx: None,
            images: ImageCache::new(),
            toasts: Vec::new(),
            confirm: None,
            allow_close: false,
            pal,
            applied_dark: None,
            grad: None,
            templates,
            log_filter: None,
            show_keys: false,
            latex_found: None,
            figure_zoom: None,
            page_zoom: 1.0,
            palette: None,
            view_changed: Instant::now(),
            last_view_kind: 255,
            was_running: false,
            last_title: String::new(),
            tests: HashMap::new(),
            tests_rx,
            tests_tx,
            fetched_models: crate::models::load_cache().into_iter().filter_map(|(k, v)| Some((crate::providers::get(&k)?.id, v))).collect(),
            artifacts: Default::default(),
            thumbs: extras::Thumbs::new(),
            tex: None,
            lib_filter: "all".into(),
            lib_sort: 0,
            lib_grid,
            updater: Default::default(),
        };
        crate::update::cleanup();
        if app.settings.auto_update && std::env::var_os("PO_DEV_VIEW").is_none() {
            app.check_updates(false);
        }
        if first_run {
            app.toast("Welcome! Add a model provider API key to get started.", ToastKind::Info);
        }
        // Developer hook for UI testing: PO_DEV_VIEW=home|library|library-list|palette=<query>|result=<run folder>[:<tab>]
        if let Ok(v) = std::env::var("PO_DEV_VIEW") {
            let root = PathBuf::from(&app.settings.output_root);
            match v.split_once('=') {
                Some(("palette", q)) => {
                    app.view = View::Home;
                    app.palette = Some(extras::Palette { query: q.into(), sel: 0 });
                }
                Some(("result", r)) => {
                    let (dir, tab) = r.split_once(':').unwrap_or((r, "paper"));
                    app.open_result(root.join(dir));
                    app.result_tab = match tab {
                        "figures" => ResultTab::Figures,
                        "citations" => ResultTab::Citations,
                        "review" => ResultTab::Review,
                        "latex" => ResultTab::Latex,
                        "stats" => ResultTab::Stats,
                        "outline" => ResultTab::Outline,
                        "log" => ResultTab::Log,
                        _ => ResultTab::Paper,
                    };
                }
                _ => {
                    app.view = match v.as_str() {
                        "library" | "library-list" => View::Library,
                        "compose" => View::Compose,
                        "settings" => View::Settings,
                        _ => View::Home,
                    };
                    app.lib_grid = v != "library-list";
                }
            }
        }
        app
    }

    pub fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toasts.push(Toast { text: text.into(), kind, born: Instant::now() });
    }

    pub fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.running())
    }

    pub fn refresh_runs(&mut self) {
        let active = self.run.as_ref().filter(|r| r.running()).map(|r| r.run_dir.clone());
        self.runs = crate::runs::list_runs(Path::new(&self.settings.output_root), active.as_deref());
        self.runs_stamp = Some(Instant::now());
    }

    pub fn open_result(&mut self, dir: PathBuf) {
        if self.tex.as_ref().is_some_and(|t| t.run != dir) {
            self.tex = None;
        }
        self.details = Some(crate::runs::load_details(&dir));
        self.result_tab = if self.details.as_ref().is_some_and(|d| d.has_pdf) { ResultTab::Paper } else { ResultTab::Log };
        if self.pages.as_ref().map(|p| &p.0) != Some(&dir) {
            self.pages = None;
        }
        self.view = View::Result(dir);
    }

    pub fn request_pages(&mut self, ctx: &egui::Context, dir: &Path) {
        if self.pages.as_ref().is_some_and(|p| p.0 == dir) {
            return;
        }
        let pdf = dir.join("final_paper.pdf");
        let (tx, rx) = channel();
        self.pages_rx = Some(rx);
        self.pages = Some((dir.to_path_buf(), Pages::Loading));
        let key = dir.to_path_buf();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::pdf::render_pages(&pdf, 1100, 40)
                .map(|imgs| imgs.into_iter().map(|im| ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw())).collect())
                .map_err(|e| e.to_string());
            let _ = tx.send((key, res));
            ctx.request_repaint();
        });
    }

    fn poll_pages(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pages_rx else { return };
        if let Ok((dir, res)) = rx.try_recv() {
            self.pages_rx = None;
            if self.pages.as_ref().is_some_and(|p| p.0 == dir) {
                let pages = match res {
                    Ok(imgs) => {
                        Pages::Ready(imgs.into_iter().enumerate().map(|(i, im)| ctx.load_texture(format!("page{i}"), im, TextureOptions::LINEAR)).collect())
                    }
                    Err(e) => Pages::Failed(e),
                };
                self.pages = Some((dir, pages));
            }
        }
    }

    pub fn save_settings(&mut self) {
        let theme_changed = self.settings_edit.theme != self.settings.theme;
        match self.settings_edit.save() {
            Ok(()) => {
                let old = std::mem::replace(&mut self.settings, self.settings_edit.clone());
                // Keep draft defaults in sync where the user hasn't customised them.
                if self.draft.writer_model == old.writer_model {
                    self.draft.writer_model = self.settings.writer_model.clone();
                }
                if self.draft.image_model == old.image_model {
                    self.draft.image_model = self.settings.image_model.clone();
                }
                self.settings_dirty = false;
                self.latex_found = None;
                self.runs_stamp = None;
                if !theme_changed {
                    self.toast("Settings saved", ToastKind::Ok);
                }
            }
            Err(e) => self.toast(format!("Could not save settings: {e}"), ToastKind::Err),
        }
    }

    fn ensure_gradient(&mut self, ctx: &egui::Context) {
        if self.grad.is_some() {
            return;
        }
        let p = self.pal;
        let w = 256;
        let mut px = Vec::with_capacity(w);
        for i in 0..w {
            let t = i as f32 / (w - 1) as f32;
            let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
            // solid coral: the design system uses flat colour, never gradients
            px.push(Color32::from_rgb(lerp(p.accent.r(), p.accent.r()), lerp(p.accent.g(), p.accent.g()), lerp(p.accent.b(), p.accent.b())));
        }
        let tex = ctx.load_texture("accent-gradient", ColorImage { size: [w, 1], pixels: px, source_size: Vec2::new(w as f32, 1.0) }, TextureOptions::LINEAR);
        self.pal.grad = tex.id();
        self.grad = Some(tex);
    }

    // ---- shell -------------------------------------------------------------
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        egui::Panel::left("nav")
            .exact_size(232.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(p.side).inner_margin(Margin { left: 16, right: 16, top: 24, bottom: 16 }).stroke(Stroke::new(1.0, p.border)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    brand_mark(ui, p, 30.0);
                    ui.add_space(2.0);
                    ui.label(RichText::new("PaperFlow").font(serif(21.0)).extra_letter_spacing(-0.3).color(p.text));
                });
                ui.add_space(26.0);
                ui.label(RichText::new("WORKSPACE").font(semi(11.0)).extra_letter_spacing(1.5).color(p.weak));
                ui.add_space(-4.0);
                let running = self.running();
                let has_run = self.run.is_some();
                let items: [(&str, &str, View, bool); 5] = [
                    ("⌂", "Home", View::Home, true),
                    ("✎", "Compose", View::Compose, true),
                    ("◉", "Live run", View::Live, has_run),
                    ("☰", "Library", View::Library, true),
                    ("⚙", "Settings", View::Settings, true),
                ];
                for (icon, label, view, enabled) in items {
                    let selected = match (&self.view, &view) {
                        (View::Result(_), View::Library) => true,
                        (a, b) => a == b,
                    };
                    if self.nav_item(ui, icon, label, selected, enabled, label == "Live run" && running).clicked() {
                        self.go(view);
                    }
                }
                ui.add_space(18.0);
                // command palette entry (text-input style)
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
                ui.painter().rect(rect, CornerRadius::same(8), p.card, Stroke::new(1.0, p.border), StrokeKind::Inside);
                ui.painter().text(Pos2::new(rect.left() + 12.0, rect.center().y), egui::Align2::LEFT_CENTER, "Search", FontId::proportional(13.5), p.weak);
                let kbd = Rect::from_min_size(Pos2::new(rect.right() - 52.0, rect.center().y - 10.0), Vec2::new(44.0, 20.0));
                ui.painter().rect_filled(kbd, CornerRadius::same(4), p.card2);
                ui.painter().text(kbd.center(), egui::Align2::CENTER_CENTER, "Ctrl K", FontId::monospace(10.5), p.weak);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.palette = Some(Default::default());
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.label(RichText::new(format!("v{} · native Rust", env!("CARGO_PKG_VERSION"))).size(11.5).color(p.weak));
                    let dark = self.settings.theme != "light";
                    let label = if dark { "☀  Cream mode" } else { "☾  Dark mode" };
                    if ui.add(egui::Button::new(RichText::new(label).font(semi(13.0)).color(p.weak)).frame(false)).clicked() {
                        self.settings.theme = if dark { "light".into() } else { "dark".into() };
                        self.settings_edit.theme = self.settings.theme.clone();
                        let mut s = Settings::load();
                        s.theme = self.settings.theme.clone();
                        let _ = s.save();
                    }
                    self.update_card(ui);
                    if let Some(run) = &self.run
                        && running
                    {
                        ui.add_space(6.0);
                        let elapsed = crate::runs::now_secs() - run.started;
                        let title = run.title.clone();
                        // dark product surface: the running job
                        Frame::new().fill(p.code).corner_radius(12).inner_margin(Margin::same(14)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                                ui.label(RichText::new("Writing").font(semi(13.0)).color(p.on_code));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(fmt_duration(elapsed)).monospace().size(12.0).color(p.on_code_soft));
                                });
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if title.is_empty() { "Untitled paper".into() } else { title }).size(12.5).color(p.on_code_soft),
                                )
                                .truncate(),
                            );
                        });
                    }
                });
            });
    }

    /// Navigate to a view, refreshing whatever it needs.
    pub fn go(&mut self, view: View) {
        if view == View::Library || view == View::Home {
            self.refresh_runs();
        }
        if view == View::Settings {
            self.settings_edit = self.settings.clone();
            self.settings_dirty = false;
        }
        self.view = view;
    }

    /// category-tab style: active = surface-card fill + ink; inactive = muted; no hover chrome.
    fn nav_item(&self, ui: &mut egui::Ui, icon: &str, label: &str, selected: bool, enabled: bool, pulse: bool) -> egui::Response {
        let p = self.pal;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), if enabled { Sense::click() } else { Sense::hover() });
        if selected {
            ui.painter().rect_filled(rect, CornerRadius::same(8), p.card2);
        }
        let color = if !enabled {
            p.tint(p.weak, 0.45)
        } else if selected {
            p.text
        } else {
            p.weak
        };
        ui.painter().text(Pos2::new(rect.left() + 14.0, rect.center().y), egui::Align2::LEFT_CENTER, icon, FontId::proportional(15.5), color);
        ui.painter().text(Pos2::new(rect.left() + 40.0, rect.center().y), egui::Align2::LEFT_CENTER, label, semi(14.0), color);
        if pulse {
            let t = ui.input(|i| i.time) as f32;
            let a = 0.5 + 0.5 * (t * 2.5).sin();
            let c = Pos2::new(rect.right() - 16.0, rect.center().y);
            ui.painter().circle_filled(c, 4.0 + 3.0 * a, p.tint(p.accent, 0.22 * a));
            ui.painter().circle_filled(c, 3.5, p.accent);
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
    }

    fn show_toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.born.elapsed() < Duration::from_secs(5));
        if self.toasts.is_empty() {
            return;
        }
        let p = self.pal;
        egui::Area::new(egui::Id::new("toasts")).anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -20.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                for t in self.toasts.iter().rev() {
                    let age = t.born.elapsed().as_secs_f32();
                    let alpha = ((5.0 - age) / 0.4).clamp(0.0, 1.0) * (age / 0.15).clamp(0.0, 1.0);
                    let (icon, c) = match t.kind {
                        ToastKind::Ok => ("✔", p.ok),
                        ToastKind::Err => ("⚠", p.err),
                        ToastKind::Info => ("ℹ", p.accent),
                    };
                    ui.scope(|ui| {
                        ui.set_opacity(alpha);
                        // cookie-consent-card: small dark surface floating bottom-right
                        Frame::new()
                            .fill(p.code)
                            .corner_radius(12)
                            .inner_margin(Margin::symmetric(18, 14))
                            .shadow(Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(40) })
                            .show(ui, |ui| {
                                ui.set_max_width(380.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(icon).color(c).size(15.0));
                                    ui.add(egui::Label::new(RichText::new(&t.text).color(p.on_code)).wrap());
                                });
                            });
                    });
                }
            });
        });
        ctx.request_repaint_after(Duration::from_millis(60));
    }

    fn show_confirm(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else { return };
        let p = self.pal;
        let (title, body, ok_label, danger) = match confirm {
            Confirm::Delete(_, t) => ("Delete this run?", format!("\u{201c}{t}\u{201d} and all of its files will be permanently removed."), "Delete", true),
            Confirm::CancelRun => {
                ("Stop writing?", "The pipeline will be stopped. Files produced so far are kept in the run folder.".to_string(), "Stop run", true)
            }
            Confirm::CloseWhileRunning => {
                ("A paper is still being written", "Closing the app stops the pipeline. Files produced so far are kept.".to_string(), "Stop & quit", true)
            }
            Confirm::ClearDraft => ("Clear the draft?", "Title, idea, log and figures will be cleared.".to_string(), "Clear", false),
        };
        let mut result: Option<bool> = None;
        egui::Modal::new(egui::Id::new("confirm"))
            .backdrop_color(Color32::from_rgba_unmultiplied(20, 20, 19, 110))
            .frame(Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(16).inner_margin(Margin::same(32)))
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new(title).font(serif(26.0)).extra_letter_spacing(-0.3).color(p.text));
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(body).color(p.weak)).wrap());
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ok = if danger { danger_button(ui, p, ok_label) } else { primary_button(ui, p, ok_label, true, 0.0) };
                    if ok.clicked() {
                        result = Some(true);
                    }
                    if ghost_button(ui, p, "Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        result = Some(false);
                    }
                });
            });
        let Some(yes) = result else { return };
        let confirm = self.confirm.take().unwrap();
        if !yes {
            return;
        }
        match confirm {
            Confirm::Delete(dir, _) => match crate::runs::delete_run(Path::new(&self.settings.output_root), &dir) {
                Ok(()) => {
                    self.toast("Run deleted", ToastKind::Ok);
                    if matches!(&self.view, View::Result(d) if *d == dir) {
                        self.view = View::Library;
                    }
                    self.refresh_runs();
                }
                Err(e) => self.toast(format!("{e}"), ToastKind::Err),
            },
            Confirm::CancelRun => {
                if let Some(r) = &self.run {
                    r.cancel();
                }
                self.toast("Run stopped", ToastKind::Info);
            }
            Confirm::CloseWhileRunning => {
                if let Some(r) = &self.run {
                    r.cancel();
                }
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Confirm::ClearDraft => {
                let keep = self.draft.clone();
                self.draft = Draft { title: String::new(), idea: String::new(), log: String::new(), figures: Vec::new(), ..keep };
            }
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        let mut figs = 0;
        let mut texts = 0;
        for f in dropped {
            let Some(path) = f.path else { continue };
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            match ext.as_str() {
                "png" | "jpg" | "jpeg" => {
                    if !self.draft.figures.iter().any(|d| d.path == path) {
                        self.draft.figures.push(DraftFigure { path, caption: String::new() });
                        figs += 1;
                    }
                }
                "md" | "txt" | "markdown" | "tex" => {
                    let text = crate::util::read_to_string(&path);
                    if self.draft.idea.trim().is_empty() {
                        self.draft.idea = text;
                        texts += 1;
                    } else if self.draft.log.trim().is_empty() {
                        self.draft.log = text;
                        texts += 1;
                    } else {
                        self.toast("Idea and log are already filled. Clear one first to import a file.", ToastKind::Info);
                    }
                }
                _ => self.toast(format!("Unsupported file: {}", path.file_name().unwrap_or_default().to_string_lossy()), ToastKind::Err),
            }
        }
        if figs + texts > 0 {
            self.view = View::Compose;
            let mut parts = Vec::new();
            if figs > 0 {
                parts.push(format!("{figs} figure{}", if figs == 1 { "" } else { "s" }));
            }
            if texts > 0 {
                parts.push(format!("{texts} text file{}", if texts == 1 { "" } else { "s" }));
            }
            self.toast(format!("Added {}", parts.join(" and ")), ToastKind::Ok);
        }
    }

    fn drop_overlay(&self, ctx: &egui::Context) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if !hovering {
            return;
        }
        let p = self.pal;
        let screen = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
        painter.rect_filled(screen, 0.0, p.tint(p.bg, 0.94));
        let inner = screen.shrink(40.0);
        painter.rect_stroke(inner, CornerRadius::same(16), Stroke::new(1.5, p.accent), StrokeKind::Inside);
        painter.text(inner.center() - Vec2::new(0.0, 16.0), egui::Align2::CENTER_CENTER, "Drop files here", serif(40.0), p.text);
        painter.text(
            inner.center() + Vec2::new(0.0, 26.0),
            egui::Align2::CENTER_CENTER,
            "Images become figures · .md / .txt fill the idea, then the log",
            FontId::proportional(15.0),
            p.weak,
        );
    }
}

// ---------------------------------------------------------------------------
// UI kit (free functions so closures can borrow app state mutably)
// ---------------------------------------------------------------------------

/// App mark: an ink "quill nib" asterisk on a coral tile (our own glyph; not a brand asset).
pub fn brand_mark(ui: &mut egui::Ui, p: Pal, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same((size * 0.27) as u8), p.accent);
    let c = rect.center();
    let r = size * 0.3;
    for k in 0..3 {
        let a = std::f32::consts::PI * (k as f32 / 3.0) + 0.3;
        let d = Vec2::new(a.cos(), a.sin()) * r;
        ui.painter().line_segment([c - d, c + d], Stroke::new(size * 0.085, hex(0xfaf9f5)));
    }
    ui.painter().circle_filled(c, size * 0.07, p.accent);
}

/// Primary CTA: solid coral, white label, 8px radius, 40px tall. Darkens only when pressed.
pub fn primary_button(ui: &mut egui::Ui, p: Pal, text: &str, enabled: bool, min_width: f32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), semi(14.0), Color32::WHITE);
    let size = Vec2::new((galley.size().x + 40.0).max(min_width), 40.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    if ui.is_rect_visible(rect) {
        let (fill, fg) = if !enabled {
            (if p.dark { hex(0x34312c) } else { hex(0xe6dfd8) }, p.weak)
        } else if resp.is_pointer_button_down_on() {
            (p.accent2, Color32::WHITE)
        } else {
            (p.accent, Color32::WHITE)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        let galley = ui.painter().layout_no_wrap(text.to_string(), semi(14.0), fg);
        let pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, fg);
    }
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

/// Secondary button: canvas fill, hairline outline, ink label.
pub fn ghost_button(ui: &mut egui::Ui, p: Pal, text: impl Into<String>) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text.into()).font(semi(14.0)).color(p.text))
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(8)
            .min_size(Vec2::new(0.0, 36.0)),
    )
}

pub fn danger_button(ui: &mut egui::Ui, p: Pal, text: impl Into<String>) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text.into()).font(semi(14.0)).color(p.err))
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.tint(p.err, 0.5)))
            .corner_radius(8)
            .min_size(Vec2::new(0.0, 36.0)),
    )
}

/// Inline text button (text-link): no chrome.
pub fn link_button(ui: &mut egui::Ui, p: Pal, text: impl Into<String>) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text.into()).font(semi(13.5)).color(p.accent)).frame(false)).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Content card: canvas + 1px hairline, 12px radius, generous padding, no shadow.
pub fn card<R>(ui: &mut egui::Ui, p: Pal, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(12)
        .inner_margin(Margin::same(24))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Feature card: one step darker cream (surface-card), no border.
pub fn feature_card<R>(ui: &mut egui::Ui, p: Pal, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(p.card2)
        .corner_radius(12)
        .inner_margin(Margin::same(24))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Code-window card: the dark product surface used for logs and source code.
pub fn code_card<R>(ui: &mut egui::Ui, p: Pal, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(p.code)
        .corner_radius(12)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn card_title(ui: &mut egui::Ui, p: Pal, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(semi(17.0)).color(p.text));
    if !subtitle.is_empty() {
        ui.add_space(-6.0);
        ui.add(egui::Label::new(RichText::new(subtitle).size(13.5).color(p.weak)).wrap());
    }
    ui.add_space(4.0);
}

/// caption-uppercase: 12px / medium / 1.5px tracking, muted.
pub fn field_label(ui: &mut egui::Ui, p: Pal, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text.to_uppercase()).font(semi(11.5)).extra_letter_spacing(1.3).color(p.weak));
    ui.add_space(-5.0);
}

/// Badge pill: surface-card fill, ink caption, with a small status dot in `color`.
pub fn pill(ui: &mut egui::Ui, p: Pal, text: &str, color: Color32) {
    Frame::new().fill(p.card2).corner_radius(255).inner_margin(Margin::symmetric(10, 3)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, color);
            ui.label(RichText::new(text.to_uppercase()).font(semi(11.0)).extra_letter_spacing(1.0).color(p.text));
        });
    });
}

/// Editorial page header: serif display (regular weight, negative tracking) + muted lead.
pub fn page_header(ui: &mut egui::Ui, p: Pal, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(serif(36.0)).extra_letter_spacing(-0.5).color(p.text));
    ui.add_space(-4.0);
    ui.label(RichText::new(subtitle).size(15.0).color(p.weak));
    ui.add_space(12.0);
}

/// Toggle switch: coral when on.
pub fn toggle(ui: &mut egui::Ui, p: Pal, on: &mut bool) -> egui::Response {
    let size = Vec2::new(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let off = if p.dark { hex(0x3a3732) } else { hex(0xd9d1c5) };
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    let bg = Color32::from_rgb(lerp(off.r(), p.accent.r()), lerp(off.g(), p.accent.g()), lerp(off.b(), p.accent.b()));
    ui.painter().rect_filled(rect, CornerRadius::same(11), bg);
    let x = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), t);
    ui.painter().circle_filled(Pos2::new(x, rect.center().y), 8.0, hex(0xfaf9f5));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn fmt_duration(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 { format!("{}h {:02}m", s / 3600, (s % 3600) / 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn fmt_time(ts: f64) -> String {
    chrono::DateTime::from_timestamp(ts as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%b %d, %Y · %H:%M").to_string()).unwrap_or_default()
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dark = self.settings.theme != "light";
        if self.applied_dark != Some(dark) {
            self.pal = Pal::new(dark);
            self.grad = None;
            apply_theme(&ctx, &self.pal);
            self.applied_dark = Some(dark);
        }
        self.ensure_gradient(&ctx);
        self.images.poll(&ctx);
        self.poll_pages(&ctx);

        if ctx.input(|i| i.viewport().close_requested()) && self.running() && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Confirm::CloseWhileRunning);
        }
        // Refresh the library list once a run finishes.
        if let Some(r) = &self.run
            && !r.running()
            && self.runs_stamp.is_some_and(|t| t.elapsed() > Duration::from_secs(2))
            && matches!(self.view, View::Library)
        {
            self.refresh_runs();
        }
        if self.running() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        self.handle_drops(&ctx);
        self.shortcuts(&ctx);
        self.poll_background(&ctx);
        self.poll_update(&ctx);
        self.update_title(&ctx);
        let running = self.running();
        if self.was_running && !running {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            let ok = self.run.as_ref().is_some_and(|r| r.state.lock().unwrap().success);
            if ok {
                self.toast("Your paper is ready!", ToastKind::Ok);
            }
            self.refresh_runs();
        }
        self.was_running = running;

        let kind = match &self.view {
            View::Home => 0,
            View::Compose => 1,
            View::Live => 2,
            View::Library => 3,
            View::Result(_) => 4,
            View::Settings => 5,
        };
        if kind != self.last_view_kind {
            self.last_view_kind = kind;
            self.view_changed = Instant::now();
        }
        let fade = (self.view_changed.elapsed().as_secs_f32() / 0.18).min(1.0);
        if fade < 1.0 {
            ctx.request_repaint();
        }
        let ease = 1.0 - (1.0 - fade).powi(3);

        self.sidebar(ui);
        let p = self.pal;
        let top = 26 + ((1.0 - ease) * 10.0) as i8;
        egui::CentralPanel::default().frame(Frame::new().fill(p.bg).inner_margin(Margin { left: 32, right: 32, top, bottom: 20 })).show(ui, |ui| {
            ui.set_opacity(ease);
            match self.view.clone() {
                View::Home => self.home_view(ui),
                View::Compose => self.compose_view(ui),
                View::Live => self.live_view(ui),
                View::Library => self.library_view(ui),
                View::Result(dir) => self.result_view(ui, &dir),
                View::Settings => self.settings_view(ui),
            }
        });
        self.show_palette(&ctx);
        self.show_confirm(&ctx);
        self.figure_lightbox(&ctx);
        self.show_toasts(&ctx);
        self.drop_overlay(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "draft", &self.draft);
        eframe::set_value(storage, "lib_grid", &self.lib_grid);
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(10)
    }
}
