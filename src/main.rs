#![cfg_attr(not(test), windows_subsystem = "windows")]
//! PaperFlow: a native desktop app (Windows, Linux, macOS) for google-research/paper-orchestra.

#[macro_use]
pub mod util;
pub mod agents;
pub mod assets;
pub mod gui;
pub mod llm;
pub mod models;
pub mod pdf;
pub mod pipeline;
pub mod platform;
pub mod prompts;
pub mod providers;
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
        platform::error_box(
            "PaperFlow",
            &format!(
                "PaperFlow failed to start:
{e}"
            ),
        );
    }
}
