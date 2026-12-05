//! In-app updates: background check on startup, sidebar card, Settings controls.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eframe::egui::{self, Frame, Margin, RichText};

use super::*;
use crate::update::{self, Manifest};

#[derive(Clone)]
pub enum UpdState {
    Idle,
    Checking {
        manual: bool,
    },
    UpToDate,
    Available(Manifest),
    Downloading(Manifest),
    Ready(String),
    /// error text + the manifest when a retry is possible
    Failed(String, Option<Manifest>),
}

enum Msg {
    Checked(bool, Result<Option<Manifest>, String>),
    Installed(String, Result<(), String>),
}

pub struct Updater {
    pub state: UpdState,
    rx: Option<Receiver<Msg>>,
    progress: Arc<AtomicU32>,
}

impl Default for Updater {
    fn default() -> Self {
        Updater { state: UpdState::Idle, rx: None, progress: Arc::new(AtomicU32::new(0)) }
    }
}

impl StudioApp {
    pub fn check_updates(&mut self, manual: bool) {
        if matches!(self.updater.state, UpdState::Checking { .. } | UpdState::Downloading(_) | UpdState::Ready(_)) {
            return;
        }
        let (tx, rx) = channel();
        self.updater.rx = Some(rx);
        self.updater.state = UpdState::Checking { manual };
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Checked(manual, update::check()));
        });
    }

    pub fn install_update(&mut self) {
        let m = match self.updater.state.clone() {
            UpdState::Available(m) | UpdState::Failed(_, Some(m)) => m,
            _ => return,
        };
        if self.running() {
            self.toast("Finish or stop the current run before updating.", ToastKind::Info);
            return;
        }
        let (tx, rx) = channel();
        self.updater.rx = Some(rx);
        self.updater.progress.store(0, Ordering::Relaxed);
        self.updater.state = UpdState::Downloading(m.clone());
        let progress = self.updater.progress.clone();
        std::thread::spawn(move || {
            let r = update::install(&m, &progress);
            let _ = tx.send(Msg::Installed(m.version.clone(), r));
        });
    }

    pub fn restart_for_update(&mut self, ctx: &egui::Context) {
        match update::relaunch() {
            Ok(()) => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => self.toast(format!("Restart failed: {e}. Close and reopen the app to finish updating."), ToastKind::Err),
        }
    }

    pub(super) fn poll_update(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.updater.rx else { return };
        match rx.try_recv() {
            Ok(Msg::Checked(manual, r)) => {
                self.updater.rx = None;
                self.updater.state = match r {
                    Ok(Some(m)) => {
                        self.toast(format!("PaperFlow v{} is available.", m.version), ToastKind::Info);
                        UpdState::Available(m)
                    }
                    Ok(None) => {
                        if manual {
                            self.toast(format!("You're up to date (v{}).", update::current()), ToastKind::Ok);
                        }
                        UpdState::UpToDate
                    }
                    Err(e) => {
                        if manual {
                            self.toast(e.clone(), ToastKind::Err);
                        }
                        if manual { UpdState::Failed(e, None) } else { UpdState::Idle }
                    }
                };
            }
            Ok(Msg::Installed(v, r)) => {
                self.updater.rx = None;
                let manifest = match &self.updater.state {
                    UpdState::Downloading(m) => Some(m.clone()),
                    _ => None,
                };
                self.updater.state = match r {
                    Ok(()) => {
                        self.toast(format!("v{v} installed. Restart to use it."), ToastKind::Ok);
                        UpdState::Ready(v)
                    }
                    Err(e) => {
                        self.toast(e.clone(), ToastKind::Err);
                        UpdState::Failed(e, manifest)
                    }
                };
            }
            Err(_) => ctx.request_repaint_after(Duration::from_millis(150)),
        }
    }

    /// One-line status for the Settings card.
    pub fn update_status(&self) -> String {
        match &self.updater.state {
            UpdState::Idle => "Not checked yet.".into(),
            UpdState::Checking { .. } => "Checking…".into(),
            UpdState::UpToDate => "You have the latest version.".into(),
            UpdState::Available(m) => format!("v{} is available.", m.version),
            UpdState::Downloading(m) => format!("Downloading v{}… {}%", m.version, self.updater.progress.load(Ordering::Relaxed) / 10),
            UpdState::Ready(v) => format!("v{v} installed. Restart to finish."),
            UpdState::Failed(e, _) => e.clone(),
        }
    }

    /// Sidebar card, shown only when there is something to do.
    pub(super) fn update_card(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let state = self.updater.state.clone();
        let (title, body) = match &state {
            UpdState::Available(m) => ("Update available", format!("v{} · you have v{}", m.version, update::current())),
            UpdState::Downloading(m) => ("Updating", format!("Downloading v{}", m.version)),
            UpdState::Ready(v) => ("Update ready", format!("Restart to start using v{v}")),
            UpdState::Failed(e, Some(_)) => ("Update didn't finish", e.clone()),
            _ => return,
        };
        let mut install = false;
        let mut restart = false;
        ui.add_space(6.0);
        Frame::new().fill(p.card2).corner_radius(12).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).font(semi(13.5)).color(p.text));
            ui.add(egui::Label::new(RichText::new(body).size(12.0).color(p.weak)).wrap());
            if let UpdState::Available(m) = &state
                && !m.notes.trim().is_empty()
            {
                ui.add(egui::Label::new(RichText::new(m.notes.trim()).size(12.0).color(p.body)).wrap());
            }
            ui.add_space(6.0);
            match &state {
                UpdState::Available(_) => install = primary_button(ui, p, "Update now", true, ui.available_width()).clicked(),
                UpdState::Downloading(_) => {
                    let f = self.updater.progress.load(Ordering::Relaxed) as f32 / 1000.0;
                    ui.add(egui::ProgressBar::new(f).desired_height(6.0).fill(p.accent));
                    ui.label(RichText::new(format!("{:.0}%", f * 100.0)).size(11.5).color(p.weak));
                }
                UpdState::Ready(_) => restart = primary_button(ui, p, "Restart now", true, ui.available_width()).clicked(),
                UpdState::Failed(..) => install = primary_button(ui, p, "Try again", true, ui.available_width()).clicked(),
                _ => {}
            }
        });
        if install {
            self.install_update();
        }
        if restart {
            let ctx = ui.ctx().clone();
            self.restart_for_update(&ctx);
        }
    }
}
