//! Persistent settings (%APPDATA%\PaperOrchestra\settings.json); API keys encrypted with DPAPI.

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::util::{appdata_dir, documents_dir};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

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
        if s.output_root.trim().is_empty() {
            s.output_root = documents_dir().join("PaperOrchestra").to_string_lossy().into_owned();
        }
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        let mut c = self.clone();
        c.gemini_key = encrypt(self.gemini_key.trim());
        c.openai_key = encrypt(self.openai_key.trim());
        c.s2_key = encrypt(self.s2_key.trim());
        std::fs::create_dir_all(appdata_dir())?;
        std::fs::write(Self::path(), serde_json::to_string_pretty(&c).unwrap_or_default())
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
    if text.is_empty() {
        return String::new();
    }
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let mut bytes = text.as_bytes().to_vec();
        let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&input, None, None, None, None, 0, &mut out).is_ok() {
            let raw = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
            return format!("dpapi:{}", B64.encode(raw));
        }
    }
    format!("plain:{text}")
}

fn decrypt(value: &str) -> String {
    if let Some(p) = value.strip_prefix("plain:") {
        return p.to_string();
    }
    let Some(b) = value.strip_prefix("dpapi:") else { return value.to_string() };
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let Ok(mut bytes) = B64.decode(b) else { return String::new() };
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptUnprotectData(&input, None, None, None, None, 0, &mut out).is_ok() {
            let raw = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
            return String::from_utf8(raw).unwrap_or_default();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    #[test]
    fn dpapi_roundtrip() {
        let e = super::encrypt("AIza-secret-123");
        assert!(e.starts_with("dpapi:"));
        assert_eq!(super::decrypt(&e), "AIza-secret-123");
        assert_eq!(super::decrypt("plain:x"), "x");
    }
}
