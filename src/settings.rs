//! Persistent settings (`settings.json` in the per-user data folder, see `platform::app_data_dir`).
//! API keys are DPAPI-encrypted on Windows and kept in a user-only (0600) file elsewhere.

use std::collections::BTreeMap;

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
    /// Keys for the other providers in `providers::PROVIDERS`, by provider id.
    pub provider_keys: BTreeMap<String, String>,
    /// Endpoint overrides (China regions, proxies, local servers), by provider id.
    pub base_urls: BTreeMap<String, String>,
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
    // ---- advanced generation ----
    /// Comma-separated models tried in order when a model keeps failing or can't take a request (empty = off).
    pub fallback_model: String,
    /// Used for image inputs when the chosen model can't read images (empty = auto from the fallbacks).
    pub vision_model: String,
    /// Parallel requests per provider (0 = provider default).
    pub concurrency: usize,
    /// Literature discovery model (empty = Gemini Flash with Google Search, else the writer model).
    pub discovery_model: String,
    pub max_retries: usize,
    /// 0 = provider default.
    pub max_tokens: u64,
    /// "", "low", "medium", "high", "xhigh", "max" (Claude and OpenAI reasoning models).
    pub effort: String,
    pub timeout_min: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            gemini_key: String::new(),
            openai_key: String::new(),
            s2_key: String::new(),
            vertex_project: String::new(),
            vertex_location: String::new(),
            provider_keys: BTreeMap::new(),
            base_urls: BTreeMap::new(),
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
            fallback_model: String::new(),
            vision_model: String::new(),
            concurrency: 0,
            discovery_model: String::new(),
            max_retries: 5,
            max_tokens: 0,
            effort: "high".into(),
            timeout_min: 20,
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
        for v in s.provider_keys.values_mut() {
            *v = decrypt(v);
        }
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
        c.provider_keys = self.provider_keys.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), encrypt(v.trim()))).collect();
        c.base_urls = self.base_urls.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), v.trim().to_string())).collect();
        std::fs::create_dir_all(appdata_dir())?;
        crate::platform::write_private(&Self::path(), serde_json::to_string_pretty(&c).unwrap_or_default().as_bytes())
    }

    /// API key for a provider id ("gemini", "openai", "anthropic", …).
    pub fn key(&self, id: &str) -> &str {
        match id {
            "gemini" => &self.gemini_key,
            "openai" => &self.openai_key,
            _ => self.provider_keys.get(id).map(String::as_str).unwrap_or(""),
        }
        .trim()
    }

    pub fn key_mut(&mut self, id: &str) -> &mut String {
        match id {
            "gemini" => &mut self.gemini_key,
            "openai" => &mut self.openai_key,
            _ => self.provider_keys.entry(id.to_string()).or_default(),
        }
    }

    pub fn base_url(&self, id: &str) -> &str {
        self.base_urls.get(id).map(String::as_str).unwrap_or("").trim()
    }

    fn vertex(&self) -> bool {
        !self.vertex_project.trim().is_empty() && !self.vertex_location.trim().is_empty()
    }

    /// The provider has the credentials (or endpoint) it needs.
    pub fn provider_ready(&self, id: &str) -> bool {
        match id {
            "gemini" => !self.gemini_key.trim().is_empty() || self.vertex(),
            "custom" => !self.base_url(id).is_empty(),
            "ollama" => !self.key(id).is_empty() || !self.base_url(id).is_empty(),
            _ => !self.key(id).is_empty(),
        }
    }

    /// The provider that serves `model` is ready.
    pub fn model_ready(&self, model: &str) -> bool {
        self.provider_ready(crate::providers::resolve(model).0.id)
    }

    pub fn has_llm_key(&self) -> bool {
        crate::providers::PROVIDERS.iter().any(|p| self.provider_ready(p.id))
    }

    /// Environment for the pipeline process: keys, endpoint overrides and advanced generation settings.
    pub fn pipeline_env(&self) -> Vec<(String, String)> {
        let mut env = Vec::new();
        for p in crate::providers::PROVIDERS {
            env.push((p.env.to_string(), self.key(p.id).to_string()));
            env.push((crate::providers::base_env(p.id), self.base_url(p.id).to_string()));
        }
        for (k, v) in [
            ("SEMANTIC_SCHOLAR_API_KEY", self.s2_key.trim().to_string()),
            ("VERTEX_AI_PROJECT", self.vertex_project.trim().to_string()),
            ("VERTEX_AI_LOCATION", self.vertex_location.trim().to_string()),
            ("PO_FALLBACK_MODEL", self.fallback_model.trim().to_string()),
            ("PO_DISCOVERY_MODEL", self.discovery_model.trim().to_string()),
            ("PO_VISION_MODEL", self.vision_model.trim().to_string()),
            ("PO_CONCURRENCY", self.concurrency.to_string()),
            ("PO_MAX_RETRIES", self.max_retries.to_string()),
            ("PO_MAX_TOKENS", self.max_tokens.to_string()),
            ("PO_EFFORT", self.effort.trim().to_string()),
            ("PO_TIMEOUT_MIN", self.timeout_min.to_string()),
        ] {
            env.push((k.to_string(), v));
        }
        env
    }

    /// Cost at the default price (for models without a known price).
    pub fn cost(&self, input: u64, output: u64) -> f64 {
        input as f64 / 1e6 * self.price_in + output as f64 / 1e6 * self.price_out
    }

    /// Cost for one model: its known or provider-reported price, else the default price.
    pub fn model_cost(&self, model: &str, input: u64, output: u64) -> f64 {
        let i = crate::models::info(model);
        input as f64 / 1e6 * i.price_in.unwrap_or(self.price_in) + output as f64 / 1e6 * i.price_out.unwrap_or(self.price_out)
    }

    /// Total cost of per-model usage `(model, input, output)`.
    pub fn usage_cost<'a>(&self, usage: impl IntoIterator<Item = (&'a str, u64, u64)>) -> f64 {
        usage.into_iter().map(|(m, i, o)| self.model_cost(m, i, o)).sum()
    }

    pub fn secrets(&self) -> Vec<String> {
        [&self.gemini_key, &self.openai_key, &self.s2_key]
            .into_iter()
            .chain(self.provider_keys.values())
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() >= 6)
            .collect()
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
