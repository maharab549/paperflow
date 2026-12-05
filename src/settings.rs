//! Persistent settings (`settings.json` in the per-user data folder, see `platform::app_data_dir`).
//! API keys are DPAPI-encrypted on Windows and kept in a user-only (0600) file elsewhere.

use serde::{Deserialize, Serialize};

use crate::util::appdata_dir;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    #[serde(rename = "GEMINI_API_KEY")]
    pub gemini_key: String,
    #[serde(rename = "OPENAI_API_KEY")]
    pub openai_key: String,
    #[serde(rename = "SEMANTIC_SCHOLAR_API_KEY")]
    pub s2_key: String,
    #[serde(rename = "VERTEX_AI_PROJECT")]
    pub vertex_project: String,
    #[serde(rename = "VERTEX_AI_LOCATION")]
    pub vertex_location: String,
    pub output_root: String,
    pub latex_bin_dir: String,
    pub theme: String,
    pub writer_model: String,
    pub reflection_model: String,
    pub plotting_model: String,
    pub image_model: String,
    pub template: String,
    pub use_plotting: bool,
    pub critic_rounds: usize,
    /// USD per 1M input / output tokens, for the cost estimate.
    pub price_in: f64,
    pub price_out: f64,
    /// Bumped when a UI redesign changes defaults (2 = cream design system).
    pub ui_version: u32,
    /// Check GitHub for a newer version on startup.
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            gemini_key: String::new(),
            openai_key: String::new(),
            s2_key: String::new(),
            vertex_project: String::new(),
            vertex_location: String::new(),
            output_root: String::new(),
            latex_bin_dir: String::new(),
            theme: "light".into(),
            writer_model: "gemini-3.1-pro-preview".into(),
            reflection_model: "gemini-3.1-pro-preview".into(),
            plotting_model: "gemini-3.1-pro-preview".into(),
            image_model: "gemini-3-pro-image-preview".into(),
            template: "cvpr2025".into(),
            use_plotting: true,
            critic_rounds: 3,
            price_in: 2.0,
            price_out: 12.0,
            ui_version: 2,
            auto_update: true,
        }
    }
}

impl Settings {
    pub fn path() -> std::path::PathBuf {
        appdata_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let mut s: Settings = std::fs::read_to_string(Self::path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        s.gemini_key = decrypt(&s.gemini_key);
        s.openai_key = decrypt(&s.openai_key);
        s.s2_key = decrypt(&s.s2_key);
        if s.ui_version < 2 {
            // one-time switch to the cream design (user can still pick dark afterwards)
            s.ui_version = 2;
            s.theme = "light".into();
            let _ = s.save();
        }
        // Developer/testing override of the output folder.
        if let Ok(root) = std::env::var("PO_OUTPUT_ROOT") {
            s.output_root = root;
        }
        if let Ok(theme) = std::env::var("PO_THEME") {
            s.theme = theme; // testing/screenshots only; never saved from here
        }
        if s.output_root.trim().is_empty() {
            s.output_root = crate::platform::default_output_root().to_string_lossy().into_owned();
        }
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        let mut c = self.clone();
        c.gemini_key = encrypt(self.gemini_key.trim());
        c.openai_key = encrypt(self.openai_key.trim());
        c.s2_key = encrypt(self.s2_key.trim());
        std::fs::create_dir_all(appdata_dir())?;
        crate::platform::write_private(&Self::path(), serde_json::to_string_pretty(&c).unwrap_or_default().as_bytes())
    }

    pub fn has_llm_key(&self) -> bool {
        !self.gemini_key.trim().is_empty()
            || !self.openai_key.trim().is_empty()
            || (!self.vertex_project.trim().is_empty() && !self.vertex_location.trim().is_empty())
    }

    pub fn has_gemini(&self) -> bool {
        !self.gemini_key.trim().is_empty() || (!self.vertex_project.trim().is_empty() && !self.vertex_location.trim().is_empty())
    }

    pub fn cost(&self, input: u64, output: u64) -> f64 {
        input as f64 / 1e6 * self.price_in + output as f64 / 1e6 * self.price_out
    }

    pub fn secrets(&self) -> Vec<String> {
        [&self.gemini_key, &self.openai_key, &self.s2_key].iter().map(|s| s.trim().to_string()).filter(|s| s.len() >= 6).collect()
    }
}

fn encrypt(text: &str) -> String {
    crate::platform::protect_secret(text)
}

fn decrypt(value: &str) -> String {
    crate::platform::unprotect_secret(value)
}

#[cfg(test)]
mod tests {
    #[test]
    fn secret_roundtrip() {
        let e = super::encrypt("AIza-secret-123");
        // DPAPI on Windows; a user-only (0600) file elsewhere
        assert!(e.starts_with(if cfg!(windows) { "dpapi:" } else { "plain:" }));
        assert_eq!(super::decrypt(&e), "AIza-secret-123");
        assert_eq!(super::decrypt("plain:x"), "x");
        assert_eq!(super::decrypt(""), "");
    }

    #[cfg(unix)]
    #[test]
    fn settings_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let p = std::env::temp_dir().join(format!("pf_private_{}.json", std::process::id()));
        crate::platform::write_private(&p, b"{}").unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_file(&p);
    }
}
