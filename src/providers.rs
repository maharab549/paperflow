//! Model provider registry and model-name routing.
//!
//! A model string picks its provider in one of two ways:
//! * an explicit prefix, `"<provider id>:<model>"`, e.g. `ollama:gpt-oss:120b`, `openrouter:openai/gpt-5`;
//! * the bare model name, e.g. `claude-…` → Anthropic, `deepseek-…` → DeepSeek, `qwen…` → Qwen,
//!   anything containing `/` → OpenRouter, everything else → Gemini (the upstream default).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    Gemini,
    /// `POST {base}/chat/completions` with a bearer key (OpenAI and the many compatible APIs).
    OpenAiCompat,
    Anthropic,
    /// Native Ollama `/api/chat` (ollama.com cloud with a key, or a local server without one).
    Ollama,
}

#[derive(Debug)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    /// Environment variable that carries the key into the pipeline process.
    pub env: &'static str,
    pub base: &'static str,
    pub api: Api,
    pub key_url: &'static str,
    pub key_hint: &'static str,
    /// Suggested models, as typed in the model fields (prefixed where the bare name is ambiguous).
    pub models: &'static [&'static str],
    /// Shown in the "China" group in Settings.
    pub china: bool,
    /// A key is optional (local servers).
    pub key_optional: bool,
    /// Alternate endpoint offered as a hint (e.g. the mainland-China region).
    pub alt_base: &'static str,
}

#[allow(clippy::too_many_arguments)]
const fn p(
    id: &'static str,
    name: &'static str,
    env: &'static str,
    base: &'static str,
    api: Api,
    key_url: &'static str,
    key_hint: &'static str,
    models: &'static [&'static str],
) -> Provider {
    Provider { id, name, env, base, api, key_url, key_hint, models, china: false, key_optional: false, alt_base: "" }
}

const fn cn(mut pr: Provider, alt_base: &'static str) -> Provider {
    pr.china = true;
    pr.alt_base = alt_base;
    pr
}

const fn optional_key(mut pr: Provider) -> Provider {
    pr.key_optional = true;
    pr
}

pub static PROVIDERS: &[Provider] = &[
    p(
        "gemini",
        "Google Gemini",
        "GEMINI_API_KEY",
        "https://generativelanguage.googleapis.com/v1beta",
        Api::Gemini,
        "https://aistudio.google.com/apikey",
        "AIza…",
        &["gemini-3.1-pro-preview", "gemini-3-pro-preview", "gemini-3-flash-preview", "gemini-2.5-pro"],
    ),
    p(
        "openai",
        "OpenAI",
        "OPENAI_API_KEY",
        "https://api.openai.com/v1",
        Api::OpenAiCompat,
        "https://platform.openai.com/api-keys",
        "sk-…",
        &["gpt-5", "gpt-5-mini", "o3"],
    ),
    p(
        "anthropic",
        "Anthropic Claude",
        "ANTHROPIC_API_KEY",
        "https://api.anthropic.com/v1",
        Api::Anthropic,
        "https://platform.claude.com/settings/keys",
        "sk-ant-…",
        &["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", "claude-fable-5-2"],
    ),
    p(
        "deepseek",
        "DeepSeek",
        "DEEPSEEK_API_KEY",
        "https://api.deepseek.com/v1",
        Api::OpenAiCompat,
        "https://platform.deepseek.com/api_keys",
        "sk-…",
        &["deepseek-chat", "deepseek-reasoner"],
    ),
    p(
        "openrouter",
        "OpenRouter",
        "OPENROUTER_API_KEY",
        "https://openrouter.ai/api/v1",
        Api::OpenAiCompat,
        "https://openrouter.ai/settings/keys",
        "sk-or-…",
        &["openrouter:openrouter/auto", "openrouter:anthropic/claude-sonnet-4.5", "openrouter:google/gemini-2.5-pro", "openrouter:deepseek/deepseek-chat"],
    ),
    optional_key(p(
        "ollama",
        "Ollama (cloud or local)",
        "OLLAMA_API_KEY",
        "https://ollama.com",
        Api::Ollama,
        "https://ollama.com/settings/keys",
        "key for ollama.com (leave empty for a local server)",
        &["ollama:gpt-oss:120b", "ollama:deepseek-v3.1:671b", "ollama:qwen3-coder:480b", "ollama:kimi-k2:1t"],
    )),
    optional_key(p(
        "custom",
        "Custom OpenAI-compatible",
        "CUSTOM_LLM_API_KEY",
        "",
        Api::OpenAiCompat,
        "",
        "optional (LM Studio, vLLM, LocalAI, a proxy…)",
        &[],
    )),
    // ---- China ----
    cn(
        p(
            "qwen",
            "Alibaba Qwen (DashScope)",
            "DASHSCOPE_API_KEY",
            "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
            Api::OpenAiCompat,
            "https://bailian.console.alibabacloud.com/?apiKey=1",
            "sk-…",
            &["qwen3-max", "qwen-max", "qwen-plus", "qwen-vl-max"],
        ),
        "https://dashscope.aliyuncs.com/compatible-mode/v1",
    ),
    cn(
        p(
            "moonshot",
            "Moonshot Kimi",
            "MOONSHOT_API_KEY",
            "https://api.moonshot.ai/v1",
            Api::OpenAiCompat,
            "https://platform.moonshot.ai/console/api-keys",
            "sk-…",
            &["kimi-k2-0905-preview", "kimi-latest", "moonshot-v1-128k"],
        ),
        "https://api.moonshot.cn/v1",
    ),
    cn(
        p(
            "zhipu",
            "Zhipu GLM (Z.ai)",
            "ZHIPU_API_KEY",
            "https://open.bigmodel.cn/api/paas/v4",
            Api::OpenAiCompat,
            "https://open.bigmodel.cn/usercenter/apikeys",
            "…",
            &["glm-4.6", "glm-4.5", "glm-4.5v"],
        ),
        "https://api.z.ai/api/paas/v4",
    ),
    cn(
        p(
            "minimax",
            "MiniMax",
            "MINIMAX_API_KEY",
            "https://api.minimax.io/v1",
            Api::OpenAiCompat,
            "https://www.minimax.io/platform/user-center/basic-information/interface-key",
            "…",
            &["MiniMax-M2"],
        ),
        "https://api.minimaxi.com/v1",
    ),
    cn(
        p(
            "doubao",
            "ByteDance Doubao (Volcengine Ark)",
            "ARK_API_KEY",
            "https://ark.cn-beijing.volces.com/api/v3",
            Api::OpenAiCompat,
            "https://console.volcengine.com/ark/region:ark+cn-beijing/apiKey",
            "…",
            &["doubao-seed-1-6-250615", "doubao-1-5-pro-32k-250115"],
        ),
        "https://ark.ap-southeast.bytepluses.com/api/v3",
    ),
    cn(
        p(
            "siliconflow",
            "SiliconFlow",
            "SILICONFLOW_API_KEY",
            "https://api.siliconflow.cn/v1",
            Api::OpenAiCompat,
            "https://cloud.siliconflow.cn/account/ak",
            "sk-…",
            &["siliconflow:deepseek-ai/DeepSeek-V3", "siliconflow:Qwen/Qwen3-235B-A22B", "siliconflow:moonshotai/Kimi-K2-Instruct"],
        ),
        "https://api.siliconflow.com/v1",
    ),
    cn(
        p(
            "hunyuan",
            "Tencent Hunyuan",
            "HUNYUAN_API_KEY",
            "https://api.hunyuan.cloud.tencent.com/v1",
            Api::OpenAiCompat,
            "https://console.cloud.tencent.com/hunyuan/api-key",
            "sk-…",
            &["hunyuan-turbos-latest", "hunyuan-t1-latest"],
        ),
        "",
    ),
    cn(
        p(
            "qianfan",
            "Baidu ERNIE (Qianfan)",
            "QIANFAN_API_KEY",
            "https://qianfan.baidubce.com/v2",
            Api::OpenAiCompat,
            "https://console.bce.baidu.com/iam/#/iam/apikey/list",
            "bce-v3/…",
            &["ernie-4.5-turbo-128k", "ernie-x1-turbo-32k"],
        ),
        "",
    ),
    cn(
        p(
            "stepfun",
            "StepFun",
            "STEPFUN_API_KEY",
            "https://api.stepfun.com/v1",
            Api::OpenAiCompat,
            "https://platform.stepfun.com/interface-key",
            "…",
            &["step-2-16k", "step-1v-8k"],
        ),
        "",
    ),
    cn(
        p(
            "yi",
            "01.AI Yi",
            "YI_API_KEY",
            "https://api.lingyiwanwu.com/v1",
            Api::OpenAiCompat,
            "https://platform.lingyiwanwu.com/apikeys",
            "…",
            &["yi-lightning"],
        ),
        "",
    ),
    cn(
        p(
            "baichuan",
            "Baichuan",
            "BAICHUAN_API_KEY",
            "https://api.baichuan-ai.com/v1",
            Api::OpenAiCompat,
            "https://platform.baichuan-ai.com/console/apikey",
            "sk-…",
            &["Baichuan4-Turbo", "Baichuan4-Air"],
        ),
        "",
    ),
];

/// Image models offered for diagrams.
pub const IMAGE_MODELS: &[&str] = &["gemini-3-pro-image-preview", "gemini-2.5-flash-image", "gpt-image-1"];

pub fn get(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// Environment variable that overrides a provider's base URL in the pipeline process.
pub fn base_env(id: &str) -> String {
    format!("PO_BASE_URL_{}", id.to_uppercase())
}

/// Provider id implied by a bare model name's family, if any.
fn family(m: &str) -> Option<&'static str> {
    let l = m.to_lowercase();
    Some(if l.starts_with("gemini") || l.starts_with("imagen") {
        "gemini"
    } else if l.starts_with("claude") {
        "anthropic"
    } else if l.contains('/') {
        "openrouter"
    } else if l.starts_with("gpt") || l.starts_with("chatgpt") || l.starts_with("dall-e") || is_o_series(&l) {
        "openai"
    } else if l.starts_with("deepseek") {
        "deepseek"
    } else if l.starts_with("qwen") || l.starts_with("qwq") || l.starts_with("qvq") {
        "qwen"
    } else if l.starts_with("kimi") || l.starts_with("moonshot") {
        "moonshot"
    } else if l.starts_with("glm") || l.starts_with("chatglm") {
        "zhipu"
    } else if l.starts_with("minimax") || l.starts_with("abab") {
        "minimax"
    } else if l.starts_with("doubao") || l.starts_with("ep-") {
        "doubao"
    } else if l.starts_with("hunyuan") {
        "hunyuan"
    } else if l.starts_with("ernie") {
        "qianfan"
    } else if l.starts_with("step-") {
        "stepfun"
    } else if l.starts_with("yi-") {
        "yi"
    } else if l.starts_with("baichuan") {
        "baichuan"
    } else {
        return None;
    })
}

fn explicit(m: &str) -> Option<(&'static Provider, String)> {
    let (prefix, rest) = m.split_once(':')?;
    let p = get(&prefix.to_lowercase())?;
    (!rest.is_empty()).then(|| (p, rest.to_string()))
}

/// Resolve a model string to its provider and the model id sent to that provider's API.
pub fn resolve(model: &str) -> (&'static Provider, String) {
    let m = model.trim();
    if let Some(r) = explicit(m) {
        return r;
    }
    (get(family(m).unwrap_or("gemini")).expect("known provider"), m.to_string())
}

/// The name has a `provider:` prefix or belongs to a known model family
/// (otherwise it would silently be sent to Gemini).
pub fn recognized(model: &str) -> bool {
    let m = model.trim();
    explicit(m).is_some() || family(m).is_some()
}

/// Default number of parallel requests per provider (rate-limit friendly).
pub fn default_concurrency(id: &str) -> usize {
    match id {
        "gemini" => 10,
        "openai" => 8,
        "anthropic" | "openrouter" => 6,
        "deepseek" => 4,
        "ollama" | "custom" => 2,
        _ => 3,
    }
}

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Quality,
    Balanced,
    Budget,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Quality, Preset::Balanced, Preset::Budget];
    pub fn label(self) -> &'static str {
        match self {
            Preset::Quality => "Best quality",
            Preset::Balanced => "Balanced",
            Preset::Budget => "Budget",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Preset::Quality => "Top models everywhere",
            Preset::Balanced => "Strong writer, fast reviewers",
            Preset::Budget => "Cheapest capable models",
        }
    }
}

/// Models chosen by a preset (empty = keep the current value / same as writer).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresetModels {
    pub writer: String,
    pub reflection: String,
    pub plotting: String,
    pub vision: String,
    pub fallback: String,
}

/// Fill a preset from the providers that are configured (`ready(provider id)`).
/// Returns None when no provider in the preset's candidate lists is configured.
pub fn preset(kind: Preset, ready: impl Fn(&str) -> bool) -> Option<PresetModels> {
    let first = |c: &[&str]| c.iter().find(|m| ready(resolve(m).0.id)).map(|m| m.to_string()).unwrap_or_default();
    let (writer, review, plot, vision): (&[&str], &[&str], &[&str], &[&str]) = match kind {
        Preset::Quality => (
            &["claude-opus-5-5", "gemini-3.1-pro-preview", "gpt-5", "openrouter:anthropic/claude-opus-4.1", "qwen3-max", "deepseek-reasoner"],
            &["claude-opus-5-5", "gemini-3.1-pro-preview", "gpt-5", "qwen3-max", "deepseek-reasoner"],
            &["gemini-3.1-pro-preview", "claude-opus-5-5", "gpt-5", "qwen3-max"],
            &["gemini-3.1-pro-preview", "claude-opus-5-5", "gpt-5", "qwen-vl-max", "glm-4.5v"],
        ),
        Preset::Balanced => (
            &["gemini-3.1-pro-preview", "claude-sonnet-5-5", "gpt-5", "qwen3-max", "deepseek-chat", "kimi-k2-0905-preview"],
            &["gemini-3-flash-preview", "claude-haiku-5-5", "gpt-5-mini", "deepseek-chat", "qwen-plus", "glm-4.6"],
            &["gemini-3-flash-preview", "claude-sonnet-5-5", "gpt-5-mini", "deepseek-chat", "qwen-plus"],
            &["gemini-3-flash-preview", "claude-haiku-5-5", "gpt-5-mini", "qwen-vl-max", "glm-4.5v"],
        ),
        Preset::Budget => (
            &["deepseek-chat", "qwen-plus", "gemini-3-flash-preview", "claude-haiku-5-5", "gpt-5-mini", "glm-4.6", "MiniMax-M2", "kimi-k2-0905-preview"],
            &["deepseek-chat", "qwen-plus", "gemini-3-flash-preview", "claude-haiku-5-5", "gpt-5-mini", "glm-4.6", "MiniMax-M2"],
            &["deepseek-chat", "qwen-plus", "gemini-3-flash-preview", "claude-haiku-5-5", "gpt-5-mini", "glm-4.6"],
            &["gemini-3-flash-preview", "claude-haiku-5-5", "gpt-5-mini", "qwen-vl-max", "glm-4.5v"],
        ),
    };
    let w = first(writer);
    if w.is_empty() {
        return None;
    }
    // fallback: the best model from a *different* provider than the writer
    let wp = resolve(&w).0.id;
    let fallback = writer.iter().chain(review.iter()).find(|m| resolve(m).0.id != wp && ready(resolve(m).0.id)).map(|m| m.to_string()).unwrap_or_default();
    Some(PresetModels { reflection: first(review), plotting: first(plot), vision: first(vision), writer: w, fallback })
}

/// `o1`, `o3-mini`, `o4-mini`, … (OpenAI reasoning models).
pub fn is_o_series(lower: &str) -> bool {
    let b = lower.as_bytes();
    b.len() >= 2 && b[0] == b'o' && b[1].is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::resolve;

    fn route(m: &str) -> (&'static str, String) {
        let (p, id) = resolve(m);
        (p.id, id)
    }

    #[test]
    fn routes_bare_names() {
        assert_eq!(route("gemini-3.1-pro-preview").0, "gemini");
        assert_eq!(route("claude-opus-5-5").0, "anthropic");
        assert_eq!(route("gpt-5").0, "openai");
        assert_eq!(route("o3").0, "openai");
        assert_eq!(route("deepseek-chat").0, "deepseek");
        assert_eq!(route("qwen3-max").0, "qwen");
        assert_eq!(route("kimi-k2-0905-preview").0, "moonshot");
        assert_eq!(route("glm-4.6").0, "zhipu");
        assert_eq!(route("MiniMax-M2").0, "minimax");
        assert_eq!(route("anthropic/claude-sonnet-4.5").0, "openrouter");
        assert_eq!(route("something-unknown").0, "gemini");
    }

    #[test]
    fn routes_prefixed_names() {
        assert_eq!(route("ollama:gpt-oss:120b"), ("ollama", "gpt-oss:120b".into()));
        assert_eq!(route("openrouter:openai/gpt-5"), ("openrouter", "openai/gpt-5".into()));
        assert_eq!(route("siliconflow:deepseek-ai/DeepSeek-V3"), ("siliconflow", "deepseek-ai/DeepSeek-V3".into()));
        assert_eq!(route("custom:llama3"), ("custom", "llama3".into()));
        // an unknown prefix is part of the model name
        assert_eq!(route("gpt-oss:20b").0, "openai");
    }

    #[test]
    fn recognizes_names() {
        assert!(super::recognized("claude-opus-5-5"));
        assert!(super::recognized("ollama:anything"));
        assert!(!super::recognized("cluade-opus-5-5"));
    }

    #[test]
    fn presets_use_configured_providers() {
        use super::{Preset, preset};
        let only_deepseek = |id: &str| id == "deepseek";
        let p = preset(Preset::Quality, only_deepseek).unwrap();
        assert_eq!(p.writer, "deepseek-reasoner");
        assert_eq!(p.vision, ""); // DeepSeek has no vision model
        assert_eq!(p.fallback, "");
        let both = |id: &str| id == "deepseek" || id == "gemini";
        let p = preset(Preset::Budget, both).unwrap();
        assert_eq!((p.writer.as_str(), p.fallback.as_str()), ("deepseek-chat", "gemini-3-flash-preview"));
        assert!(preset(Preset::Balanced, |_| false).is_none());
    }
}
