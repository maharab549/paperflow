#![cfg_attr(not(test), windows_subsystem = "windows")]
//! PaperOrchestra Studio — native Rust desktop app for google-research/paper-orchestra.

#[macro_use]
pub mod util;
pub mod agents;
pub mod assets;
pub mod gui;
pub mod llm;
pub mod pdf;
pub mod pipeline;
pub mod prompts;
pub mod runs;
pub mod scholar;
pub mod settings;
pub mod update;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "--pipeline" {
        std::process::exit(pipeline::child_main(std::path::Path::new(&args[2])));
    }
    if let Err(e) = gui::run() {
        let msg = format!("PaperOrchestra Studio failed to start:\n{e}");
        unsafe {
            use windows::core::HSTRING;
            use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
            MessageBoxW(None, &HSTRING::from(msg), &HSTRING::from("PaperOrchestra Studio"), MB_ICONERROR);
        }
    }
}
