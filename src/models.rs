//! Model capabilities: context window, output limit, vision and price.
//!
//! Two sources, merged per field:
//! 1. `models_cache.json` (per-user data folder): what each provider reported in Settings → Test connection
//!    (OpenRouter, Anthropic and Gemini report limits; OpenRouter also reports prices and modalities);
//! 2. a built-in table of well-known model families (prices are list prices and only an estimate).

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::providers::{self, Provider};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelInfo {
    /// Model id as typed in the app (may carry a `provider:` prefix).
    pub id: String,
    pub context: Option<u64>,
    pub max_output: Option<u64>,
    pub vision: Option<bool>,
    /// USD per 1M tokens.
    pub price_in: Option<f64>,
    pub price_out: Option<f64>,
}

impl ModelInfo {
    fn fill_from(&mut self, o: &ModelInfo) {
        self.context = self.context.or(o.context);
        self.max_output = self.max_output.or(o.max_output);
        self.vision = self.vision.or(o.vision);
        self.price_in = self.price_in.or(o.price_in);
        self.price_out = self.price_out.or(o.price_out);
    }
}

/// (prefix of the lower-case model name, context, max output, vision, $ in, $ out). Longest prefix wins.
type Row = (&'static str, u64, u64, bool, f64, f64);
const K: u64 = 1_000;
const M: u64 = 1_000_000;
const NA: f64 = -1.0;

static KNOWN: &[Row] = &[
    // Anthropic
    ("claude-fable-5-2", M, 128 * K, true, 8.0, 40.0),
    ("claude-fable-5-1", M, 128 * K, true, 10.0, 50.0),
    ("claude-fable-5", M, 128 * K, true, 10.0, 50.0),
    ("claude-opus-5-5", M, 128 * K, true, 4.0, 20.0),
    ("claude-opus-5", M, 128 * K, true, 5.0, 25.0),
    ("claude-opus-4-8", M, 128 * K, true, 5.0, 25.0),
    ("claude-opus-4-7", M, 128 * K, true, 5.0, 25.0),
    ("claude-opus-4-6", M, 128 * K, true, 5.0, 25.0),
    ("claude-opus-4", 200 * K, 32 * K, true, 15.0, 75.0),
    ("claude-sonnet-5-5", M, 128 * K, true, 2.0, 10.0),
    ("claude-sonnet-5", M, 128 * K, true, 2.0, 10.0),
    ("claude-sonnet-4-6", M, 128 * K, true, 3.0, 15.0),
    ("claude-sonnet-4", 200 * K, 64 * K, true, 3.0, 15.0),
    ("claude-haiku-5-5", M, 128 * K, true, 0.10, 0.50),
    ("claude-haiku-4-5", 200 * K, 64 * K, true, 1.0, 5.0),
    ("claude-", 200 * K, 8 * K, true, NA, NA),
    // Google
    ("gemini-3.1-pro", M, 64 * K, true, 2.0, 12.0),
    ("gemini-3-pro-image", 64 * K, 32 * K, true, NA, NA),
    ("gemini-3-pro", M, 64 * K, true, 2.0, 12.0),
    ("gemini-3-flash", M, 64 * K, true, 0.50, 3.0),
    ("gemini-2.5-pro", M, 64 * K, true, 1.25, 10.0),
    ("gemini-2.5-flash-image", 32 * K, 32 * K, true, NA, NA),
    ("gemini-2.5-flash", M, 64 * K, true, 0.30, 2.50),
    ("gemini-", M, 8 * K, true, NA, NA),
    // OpenAI
    ("gpt-5-nano", 400 * K, 128 * K, true, 0.05, 0.40),
    ("gpt-5-mini", 400 * K, 128 * K, true, 0.25, 2.0),
    ("gpt-5", 400 * K, 128 * K, true, 1.25, 10.0),
    ("gpt-4.1", M, 32 * K, true, 2.0, 8.0),
    ("gpt-4o", 128 * K, 16 * K, true, 2.50, 10.0),
    ("gpt-oss", 128 * K, 32 * K, false, NA, NA),
    ("o4-mini", 200 * K, 100 * K, true, 1.10, 4.40),
    ("o3", 200 * K, 100 * K, true, 2.0, 8.0),
    // DeepSeek
    ("deepseek-chat", 128 * K, 8 * K, false, 0.28, 0.42),
    ("deepseek-reasoner", 128 * K, 64 * K, false, 0.28, 0.42),
    ("deepseek-v3", 128 * K, 8 * K, false, NA, NA),
    ("deepseek-r1", 128 * K, 32 * K, false, NA, NA),
    ("deepseek", 64 * K, 8 * K, false, NA, NA),
    // Alibaba Qwen
    ("qwen3-max", 256 * K, 64 * K, false, 1.20, 6.0),
    ("qwen-max", 32 * K, 8 * K, false, 1.60, 6.40),
    ("qwen-plus", 128 * K, 16 * K, false, 0.40, 1.20),
    ("qwen-turbo", 1000 * K, 16 * K, false, 0.05, 0.20),
    ("qwen-vl-max", 128 * K, 8 * K, true, 0.80, 3.20),
    ("qwen-vl", 128 * K, 8 * K, true, NA, NA),
    ("qwen3-vl", 256 * K, 32 * K, true, NA, NA),
    ("qwen3-coder", 256 * K, 64 * K, false, NA, NA),
    ("qwen3", 128 * K, 32 * K, false, NA, NA),
    ("qwen", 32 * K, 8 * K, false, NA, NA),
    // Moonshot
    ("kimi-k2", 256 * K, 16 * K, false, 0.60, 2.50),
    ("kimi-latest", 128 * K, 16 * K, true, NA, NA),
    ("moonshot-v1-128k-vision", 128 * K, 8 * K, true, NA, NA),
    ("moonshot-v1-128k", 128 * K, 8 * K, false, NA, NA),
    ("moonshot-v1-32k", 32 * K, 8 * K, false, NA, NA),
    ("moonshot-v1-8k", 8 * K, 4 * K, false, NA, NA),
    // Zhipu
    ("glm-4.6", 200 * K, 128 * K, false, 0.60, 2.20),
    ("glm-4.5v", 64 * K, 16 * K, true, 0.60, 1.80),
    ("glm-4.5", 128 * K, 96 * K, false, 0.60, 2.20),
    ("glm-4v", 8 * K, 4 * K, true, NA, NA),
    ("glm-", 128 * K, 4 * K, false, NA, NA),
    // MiniMax
    ("minimax-m2", 200 * K, 128 * K, false, 0.30, 1.20),
    ("minimax", 200 * K, 32 * K, false, NA, NA),
    // ByteDance
    ("doubao-seed-1-6", 256 * K, 32 * K, true, NA, NA),
    ("doubao-1-5-vision", 128 * K, 16 * K, true, NA, NA),
    ("doubao-1-5-pro-256k", 256 * K, 12 * K, false, NA, NA),
    ("doubao-1-5-pro-32k", 32 * K, 12 * K, false, NA, NA),
    // Tencent, Baidu, StepFun, 01.AI, Baichuan
    ("hunyuan-turbos", 32 * K, 16 * K, false, NA, NA),
    ("hunyuan-t1", 64 * K, 32 * K, false, NA, NA),
    ("hunyuan-vision", 8 * K, 2 * K, true, NA, NA),
    ("ernie-4.5-turbo-vl", 32 * K, 12 * K, true, NA, NA),
    ("ernie-4.5-turbo-128k", 128 * K, 12 * K, false, NA, NA),
    ("ernie-x1-turbo-32k", 32 * K, 16 * K, false, NA, NA),
    ("step-2-16k", 16 * K, 8 * K, false, NA, NA),
    ("step-1v", 8 * K, 4 * K, true, NA, NA),
    ("step-1o", 32 * K, 8 * K, true, NA, NA),
    ("yi-vision", 16 * K, 4 * K, true, NA, NA),
    ("yi-lightning", 16 * K, 4 * K, false, NA, NA),
    ("baichuan4", 32 * K, 4 * K, false, NA, NA),
    // Open-weight families seen through Ollama, OpenRouter, SiliconFlow
    ("llama-4", 1000 * K, 16 * K, true, NA, NA),
    ("llama3.2-vision", 128 * K, 8 * K, true, NA, NA),
    ("llava", 4 * K, 2 * K, true, NA, NA),
    ("grok-4", 256 * K, 64 * K, true, NA, NA),
];

/// Built-in row for a model name (matched on the part after any `vendor/` path).
fn known(id: &str) -> Option<ModelInfo> {
    let lower = id.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    // ollama tags like "qwen3:32b" → match on the family
    let name = name.split(':').next().unwrap_or(name);
    let row = KNOWN.iter().filter(|r| name.starts_with(r.0)).max_by_key(|r| r.0.len())?;
    let price = |v: f64| (v >= 0.0).then_some(v);
    Some(ModelInfo { id: id.to_string(), context: Some(row.1), max_output: Some(row.2), vision: Some(row.3), price_in: price(row.4), price_out: price(row.5) })
}

// ---------------------------------------------------------------------------
// Cache of provider-reported model lists (shared by the GUI and the pipeline)
// ---------------------------------------------------------------------------
pub type Cache = BTreeMap<String, Vec<ModelInfo>>;

pub fn cache_path() -> std::path::PathBuf {
    crate::util::appdata_dir().join("models_cache.json")
}

pub fn load_cache() -> Cache {
    std::fs::read_to_string(cache_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

static CACHE: RwLock<Option<Arc<Cache>>> = RwLock::new(None);

/// Saves the cache and makes it the one used for lookups in this process.
pub fn save_cache(c: &Cache) -> std::io::Result<()> {
    *CACHE.write().unwrap() = Some(Arc::new(c.clone()));
    std::fs::create_dir_all(crate::util::appdata_dir())?;
    std::fs::write(cache_path(), serde_json::to_string_pretty(c).unwrap_or_default())
}

fn cached() -> Arc<Cache> {
    if let Some(c) = CACHE.read().unwrap().as_ref() {
        return c.clone();
    }
    let c = Arc::new(load_cache());
    *CACHE.write().unwrap() = Some(c.clone());
    c
}

/// Capabilities of `model`, using `cache` (provider-reported) first, then the built-in table.
pub fn info_with(model: &str, cache: &Cache) -> ModelInfo {
    let (p, bare) = providers::resolve(model);
    let mut out = ModelInfo { id: model.trim().to_string(), ..Default::default() };
    if let Some(list) = cache.get(p.id)
        && let Some(m) = list.iter().find(|m| m.id == model.trim() || providers::resolve(&m.id).1 == bare)
    {
        out.fill_from(m);
    }
    if let Some(k) = known(&bare) {
        out.fill_from(&k);
    }
    out
}

/// Capabilities of `model` (provider cache + built-in table).
pub fn info(model: &str) -> ModelInfo {
    info_with(model, &cached())
}

/// Whether `model` can read images. Unknown models: yes for Gemini / Claude / OpenAI, no elsewhere.
pub fn vision(model: &str) -> bool {
    let p = providers::resolve(model).0;
    info(model).vision.unwrap_or(matches!(p.id, "gemini" | "anthropic" | "openai"))
}

/// Rough token estimate for a request (about 4 characters per token, ~1.6k per image).
/// `native_pdf` = the provider reads PDFs itself (Gemini, Claude): those are not counted.
pub fn estimate_tokens(texts: &[&str], images: usize, pdf_text_chars: usize) -> u64 {
    let chars: usize = texts.iter().map(|t| t.chars().count()).sum::<usize>() + pdf_text_chars;
    (chars as u64).div_ceil(4) + images as u64 * 1_600
}

/// True when a prompt of `est` tokens fits `model` with room for an answer.
pub fn fits(model: &str, est: u64) -> bool {
    let i = info(model);
    match i.context {
        Some(ctx) => est + i.max_output.unwrap_or(4 * K).min(8 * K) <= ctx,
        None => true,
    }
}

/// Provider-reported entries for the cache, from a raw `/models` listing.
pub fn from_listing(p: &Provider, v: &serde_json::Value) -> Vec<ModelInfo> {
    use serde_json::Value;
    let typed = |id: &str| if providers::resolve(id).0.id == p.id { id.to_string() } else { format!("{}:{id}", p.id) };
    let per_m = |x: &Value| x.as_str().and_then(|s| s.parse::<f64>().ok()).or(x.as_f64()).filter(|v| *v >= 0.0).map(|v| v * 1e6);
    let mut out: Vec<ModelInfo> = match p.id {
        "gemini" => v["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["supportedGenerationMethods"].as_array().is_none_or(|a| a.iter().any(|x| x == "generateContent")))
            .filter_map(|m| {
                let name = m["name"].as_str()?;
                Some(ModelInfo {
                    id: name.rsplit('/').next().unwrap_or(name).to_string(),
                    context: m["inputTokenLimit"].as_u64(),
                    max_output: m["outputTokenLimit"].as_u64(),
                    ..Default::default()
                })
            })
            .collect(),
        "anthropic" => v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                Some(ModelInfo {
                    id: typed(m["id"].as_str()?),
                    context: m["max_input_tokens"].as_u64(),
                    max_output: m["max_tokens"].as_u64(),
                    vision: Some(true),
                    ..Default::default()
                })
            })
            .collect(),
        "ollama" => v["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| Some(ModelInfo { id: format!("ollama:{}", m["name"].as_str()?), ..Default::default() }))
            .collect(),
        _ => v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let modalities = m["architecture"]["input_modalities"].as_array();
                Some(ModelInfo {
                    id: typed(m["id"].as_str()?),
                    context: m["context_length"].as_u64().or(m["context_window"].as_u64()),
                    max_output: m["top_provider"]["max_completion_tokens"].as_u64(),
                    vision: modalities.map(|a| a.iter().any(|x| x == "image")),
                    price_in: per_m(&m["pricing"]["prompt"]),
                    price_out: per_m(&m["pricing"]["completion"]),
                })
            })
            .collect(),
    };
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_lookup() {
        let c = Cache::new();
        let i = info_with("claude-opus-5-5", &c);
        assert_eq!((i.context, i.vision, i.price_in), (Some(1_000_000), Some(true), Some(4.0)));
        assert_eq!(info_with("deepseek-chat", &c).vision, Some(false));
        // vendor paths and ollama tags match on the family
        assert_eq!(info_with("siliconflow:deepseek-ai/DeepSeek-V3", &c).context, Some(128_000));
        assert_eq!(info_with("ollama:gpt-oss:120b", &c).context, Some(128_000));
        assert_eq!(info_with("totally-new-model", &c).context, None);
    }

    #[test]
    fn cache_overrides_table() {
        let mut c = Cache::new();
        c.insert("openrouter".into(), vec![ModelInfo { id: "openrouter:x/y".into(), context: Some(42), price_in: Some(1.5), ..Default::default() }]);
        let i = info_with("openrouter:x/y", &c);
        assert_eq!((i.context, i.price_in), (Some(42), Some(1.5)));
    }

    #[test]
    fn openrouter_listing() {
        let p = providers::get("openrouter").unwrap();
        let v = serde_json::json!({"data": [{"id": "openai/gpt-5", "context_length": 400000,
            "pricing": {"prompt": "0.00000125", "completion": "0.00001"},
            "architecture": {"input_modalities": ["text", "image"]}, "top_provider": {"max_completion_tokens": 128000}}]});
        let l = from_listing(p, &v);
        assert_eq!(l[0].id, "openai/gpt-5");
        assert_eq!(l[0].vision, Some(true));
        assert!((l[0].price_in.unwrap() - 1.25).abs() < 1e-9);
    }

    #[test]
    fn context_fit() {
        assert!(fits("claude-opus-5-5", 500_000));
        assert!(!fits("step-2-16k", 15_000));
        assert!(fits("totally-new-model", 10_000_000));
    }
}
