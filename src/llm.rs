//! Model API clients with upstream's retry semantics
//! (port of utils/gemini_utils.py, utils/openai_utils.py, utils/llm_backend_utils.py),
//! extended to every provider in `providers.rs`: Gemini / Vertex, Anthropic (streaming),
//! native Ollama, and any OpenAI-compatible API (OpenAI, DeepSeek, OpenRouter, Qwen, Kimi, GLM, …).

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};

use crate::models;
use crate::providers::{self, Api, Provider};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const ANTHROPIC_VERSION: &str = "2026-10-21";

#[derive(Clone, Debug)]
pub enum Part {
    Text(String),
    Bytes { mime: String, data: Vec<u8> },
}

impl Part {
    pub fn text(s: impl Into<String>) -> Self {
        Part::Text(s.into())
    }
    pub fn file(path: &std::path::Path) -> Result<Self> {
        let mime = if path.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false) {
            "application/pdf".to_string()
        } else {
            crate::util::image_mime(path).to_string()
        };
        Ok(Part::Bytes { mime, data: std::fs::read(path)? })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Opts {
    pub system: Option<String>,
    pub temperature: Option<f64>,
    /// Ground the answer with web search (Gemini Google Search, Claude web search, OpenRouter web plugin).
    pub google_search: bool,
    /// Ask for JSON output (set by `call_json`; used where the provider supports a JSON mode).
    pub json: bool,
}

impl Opts {
    pub fn system(s: impl Into<String>) -> Self {
        Opts { system: Some(s.into()), ..Default::default() }
    }
    pub fn temp(mut self, t: f64) -> Self {
        self.temperature = Some(t);
        self
    }
}

// ---------------------------------------------------------------------------
// Tuning (advanced settings, passed to the pipeline process via environment)
// ---------------------------------------------------------------------------
#[derive(Debug)]
pub struct Tuning {
    pub max_retries: usize,
    /// 0 = provider default (64k for Claude).
    pub max_tokens: u64,
    /// "", "low", "medium", "high", "xhigh" or "max".
    pub effort: String,
    /// Tried in order when a model keeps failing or can't take a request.
    pub fallbacks: Vec<String>,
    /// Used for requests with images when the chosen model can't read them.
    pub vision: String,
    /// Parallel requests per provider (0 = provider default).
    pub concurrency: usize,
    /// Per-read timeout: a streamed answer can run longer as long as tokens keep coming.
    pub timeout_min: u64,
}

pub fn tuning() -> &'static Tuning {
    static T: OnceLock<Tuning> = OnceLock::new();
    T.get_or_init(|| {
        let num = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<u64>().ok());
        let text = |k: &str| std::env::var(k).unwrap_or_default().trim().to_string();
        Tuning {
            max_retries: num("PO_MAX_RETRIES").unwrap_or(5).clamp(1, 20) as usize,
            max_tokens: num("PO_MAX_TOKENS").unwrap_or(0),
            effort: text("PO_EFFORT").to_lowercase(),
            fallbacks: split_models(&text("PO_FALLBACK_MODEL")),
            vision: text("PO_VISION_MODEL"),
            concurrency: num("PO_CONCURRENCY").unwrap_or(0).min(64) as usize,
            timeout_min: num("PO_TIMEOUT_MIN").unwrap_or(20).clamp(1, 120),
        }
    })
}

/// "a, b ,c" → ["a", "b", "c"]
pub fn split_models(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|m| !m.is_empty()).map(str::to_string).collect()
}

fn http() -> &'static reqwest::blocking::Client {
    static C: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(tuning().timeout_min * 60))
            .connect_timeout(Duration::from_secs(30))
            .build()
            .expect("http client")
    })
}

/// Error that must not be retried (mirrors upstream's 400 / token-limit rule).
#[derive(Debug)]
struct Fatal(String);
impl std::fmt::Display for Fatal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Fatal {}

fn http_error(status: reqwest::StatusCode, body: &str) -> anyhow::Error {
    let msg = format!("{} {}", status.as_u16(), body.chars().take(1200).collect::<String>());
    let code = status.as_u16();
    if matches!(code, 400 | 401 | 403 | 404 | 422) || msg.to_lowercase().contains("maximum number of tokens allowed") {
        Fatal(msg).into()
    } else {
        anyhow!(msg)
    }
}

/// Server-side outage or network failure (as opposed to a rate limit or a bad answer).
fn is_outage(e: &anyhow::Error) -> bool {
    let m = e.to_string().to_lowercase();
    ["500 ", "502 ", "503 ", "504 ", "529 "].iter().any(|c| m.starts_with(c))
        || m.contains("overloaded")
        || m.contains("error sending request")
        || m.contains("timed out")
        || m.contains("connection")
}

/// Logs a message once per pipeline process (routing notes would otherwise repeat on every call).
fn log_once(msg: String) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    if SEEN.lock().unwrap().get_or_insert_with(HashSet::new).insert(msg.clone()) {
        log!("{msg}");
    }
}

// ---------------------------------------------------------------------------
// Per-provider concurrency limit
// ---------------------------------------------------------------------------
struct Gate {
    busy: Mutex<HashMap<&'static str, usize>>,
    cv: Condvar,
}

fn gate() -> &'static Gate {
    static G: OnceLock<Gate> = OnceLock::new();
    G.get_or_init(|| Gate { busy: Mutex::new(HashMap::new()), cv: Condvar::new() })
}

struct Permit(&'static str);

fn acquire(id: &'static str) -> Permit {
    let limit = match tuning().concurrency {
        0 => providers::default_concurrency(id),
        n => n,
    };
    let g = gate();
    let mut busy = g.busy.lock().unwrap();
    while busy.get(id).copied().unwrap_or(0) >= limit {
        busy = g.cv.wait(busy).unwrap();
    }
    *busy.entry(id).or_default() += 1;
    Permit(id)
}

impl Drop for Permit {
    fn drop(&mut self) {
        let g = gate();
        if let Some(n) = g.busy.lock().unwrap().get_mut(self.0) {
            *n = n.saturating_sub(1);
        }
        g.cv.notify_all();
    }
}

// ---------------------------------------------------------------------------
// Credentials
// ---------------------------------------------------------------------------
fn key_for(p: &Provider) -> String {
    std::env::var(p.env).unwrap_or_default().trim().to_string()
}

/// Base URL for a provider: the `PO_BASE_URL_<ID>` override, else the built-in default.
fn base_for(p: &Provider) -> String {
    let o = std::env::var(providers::base_env(p.id)).unwrap_or_default();
    let b = if o.trim().is_empty() { p.base.to_string() } else { o.trim().to_string() };
    b.trim_end_matches('/').to_string()
}

/// True when the pipeline has what it needs to call `model` (key, Vertex or a local endpoint).
pub fn has_credentials(model: &str) -> bool {
    let (p, _) = providers::resolve(model);
    match p.api {
        Api::Gemini => gemini_auth().is_ok(),
        Api::Ollama => !key_for(p).is_empty() || base_for(p) != p.base,
        _ if p.id == "custom" => !base_for(p).is_empty(),
        _ => !key_for(p).is_empty(),
    }
}

fn require_key(p: &Provider) -> Result<String> {
    let k = key_for(p);
    if k.is_empty() && !p.key_optional {
        return Err(Fatal(format!("{} must be set to use {} models.", p.env, p.name)).into());
    }
    Ok(k)
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------
/// Generic call with retries + exponential backoff, then parse.
/// Routes around models that can't take the request (no image input, context too small)
/// and walks the fallback chain when a model keeps failing.
/// `require` = upstream's check_parsed_response_not_none.
pub fn call<T>(model: &str, parts: &[Part], opts: &Opts, parse: impl Fn(&str) -> Option<T>, require: bool) -> Result<(String, Option<T>)> {
    let t = tuning();
    let chain = plan_chain(model, &t.vision, &t.fallbacks, parts, opts)?;
    call_chain(&chain, parts, opts, &parse, require)
}

fn has_images(parts: &[Part]) -> bool {
    parts.iter().any(|x| matches!(x, Part::Bytes { mime, .. } if mime != "application/pdf"))
}

/// Ordered list of models to try for one request.
fn plan_chain(model: &str, vision: &str, fallbacks: &[String], parts: &[Part], opts: &Opts) -> Result<Vec<String>> {
    let model = model.trim();
    let images = has_images(parts);
    let mut cands: Vec<String> = Vec::new();
    if images && !models::vision(model) && !vision.is_empty() {
        cands.push(vision.to_string());
    }
    cands.push(model.to_string());
    cands.extend(fallbacks.iter().cloned());
    let mut seen = HashSet::new();
    cands.retain(|m| seen.insert(m.clone()));

    let texts: Vec<&str> =
        opts.system.iter().map(String::as_str).chain(parts.iter().filter_map(|x| if let Part::Text(t) = x { Some(t.as_str()) } else { None })).collect();
    let n_images = parts.iter().filter(|x| matches!(x, Part::Bytes { mime, .. } if mime != "application/pdf")).count();
    let has_pdf = parts.iter().any(|x| matches!(x, Part::Bytes { mime, .. } if mime == "application/pdf"));
    let mut pdf_chars: Option<usize> = None;
    let mut chain = Vec::new();
    let mut skipped = Vec::new();
    for m in cands {
        if images && !models::vision(&m) {
            skipped.push(format!("{m} can't read images"));
            continue;
        }
        let native_pdf = matches!(providers::resolve(&m).0.api, Api::Gemini | Api::Anthropic);
        let pdf = if has_pdf && !native_pdf {
            *pdf_chars.get_or_insert_with(|| {
                parts
                    .iter()
                    .filter_map(|x| if let Part::Bytes { mime, data } = x { (mime == "application/pdf").then(|| pdf_as_text(data).len()) } else { None })
                    .sum()
            })
        } else {
            0
        };
        let est = models::estimate_tokens(&texts, n_images, pdf);
        if !models::fits(&m, est) {
            let ctx = models::info(&m).context.unwrap_or(0);
            skipped.push(format!("{m} has a {}k context but the request is ~{}k tokens", ctx / 1000, est / 1000));
            continue;
        }
        if m != model && !has_credentials(&m) {
            skipped.push(format!("{m} has no API key"));
            continue;
        }
        chain.push(m);
    }
    if chain.is_empty() {
        return Err(Fatal(format!(
            "No configured model can take this request ({}). Set a vision model or a larger-context fallback in Settings → Advanced generation.",
            skipped.join("; ")
        ))
        .into());
    }
    if chain[0] != model {
        log_once(format!("↪ Using {} instead of {model}: {}.", chain[0], skipped.join("; ")));
    }
    Ok(chain)
}

fn call_chain<T>(chain: &[String], parts: &[Part], opts: &Opts, parse: &impl Fn(&str) -> Option<T>, require: bool) -> Result<(String, Option<T>)> {
    let mut last = None;
    for (i, m) in chain.iter().enumerate() {
        if i > 0 {
            log!("↪ Switching to fallback model {m} after {} failed.", chain[i - 1]);
        }
        match call_model(m, parts, opts, parse, require, i + 1 < chain.len()) {
            Ok(v) => return Ok(v),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("no model to call")))
}

/// Retries one model. With `can_switch`, gives up after two outage-like failures in a row
/// so the next model in the chain takes over sooner.
fn call_model<T>(model: &str, parts: &[Part], opts: &Opts, parse: &impl Fn(&str) -> Option<T>, require: bool, can_switch: bool) -> Result<(String, Option<T>)> {
    let max_retries = tuning().max_retries;
    let base = 5u64;
    let provider = providers::resolve(model).0.name;
    let mut outages = 0;
    for attempt in 0..max_retries {
        let res: Result<(String, Option<T>)> = (|| {
            let raw = generate(model, parts, opts)?;
            let parsed = parse(&raw);
            if require && parsed.is_none() {
                let preview: String = raw.chars().take(600).collect();
                bail!("Parsed response is None, Here is the raw response:\n{preview}");
            }
            Ok((raw, parsed))
        })();
        match res {
            Ok(v) => return Ok(v),
            Err(e) => {
                let msg = e.to_string();
                log!("Warning: {provider} API call (model={model}) failed on attempt {} of {max_retries}. Error: {msg}", attempt + 1);
                if e.downcast_ref::<Fatal>().is_some() {
                    log!("Detected a non-retryable request error. Not retrying.");
                    return Err(e);
                }
                outages = if is_outage(&e) { outages + 1 } else { 0 };
                if can_switch && outages >= 2 {
                    log!("{provider} looks unavailable; moving to the next model.");
                    return Err(e);
                }
                if attempt + 1 == max_retries {
                    log!("Error: All {max_retries} retry attempts failed.");
                    return Err(e);
                }
                let delay = if attempt > 0 { base * (1 << (attempt - 1)) } else { 0 };
                log!("Retrying in {delay} seconds...");
                std::thread::sleep(Duration::from_secs(delay));
            }
        }
    }
    unreachable!()
}

/// Convenience: raw text, no parsing requirement.
pub fn call_text(model: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    Ok(call(model, parts, opts, |s| Some(s.to_string()), true)?.0)
}

/// Convenience: JSON with lenient parsing, must parse. Asks the provider for JSON output where supported.
pub fn call_json(model: &str, parts: &[Part], opts: &Opts) -> Result<Value> {
    let opts = Opts { json: true, ..opts.clone() };
    call(model, parts, &opts, crate::util::parse_json_results, true)?.1.ok_or_else(|| anyhow!("no JSON"))
}

fn generate(model: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    let (p, id) = providers::resolve(model);
    let _permit = acquire(p.id);
    let text = match p.api {
        Api::Gemini => gemini_generate(&id, model, parts, opts)?,
        Api::Anthropic => anthropic_generate(p, &id, model, parts, opts)?,
        Api::Ollama => ollama_generate(p, &id, model, parts, opts)?,
        Api::OpenAiCompat => compat_generate(p, &id, model, parts, opts)?,
    };
    Ok(strip_think(&text))
}

/// Reasoning models served through compatible APIs sometimes inline `<think>…</think>`.
fn strip_think(s: &str) -> String {
    let t = s.trim_start();
    if t.starts_with("<think>")
        && let Some(end) = t.find("</think>")
    {
        return t[end + "</think>".len()..].trim_start().to_string();
    }
    s.to_string()
}

fn pdf_as_text(data: &[u8]) -> String {
    // upstream call_llm_with_pdf: non-Gemini models get the extracted paper text
    format!("Paper Content:\n{}\n", crate::pdf::text_from_bytes(data).unwrap_or_default())
}

// ---------------------------------------------------------------------------
// Gemini
// ---------------------------------------------------------------------------
enum GeminiAuth {
    ApiKey(String),
    Vertex { project: String, location: String },
}

fn gemini_auth() -> Result<GeminiAuth> {
    let p = std::env::var("VERTEX_AI_PROJECT").unwrap_or_default();
    let l = std::env::var("VERTEX_AI_LOCATION").unwrap_or_default();
    if !p.trim().is_empty() && !l.trim().is_empty() {
        return Ok(GeminiAuth::Vertex { project: p.trim().into(), location: l.trim().into() });
    }
    let k = std::env::var("GEMINI_API_KEY").unwrap_or_default();
    if !k.trim().is_empty() {
        return Ok(GeminiAuth::ApiKey(k.trim().into()));
    }
    Err(Fatal("Either VERTEX_AI_PROJECT/VERTEX_AI_LOCATION or GEMINI_API_KEY must be set to use Gemini models.".into()).into())
}

/// Vertex access token from the gcloud CLI (application-default credentials), cached ~45 min.
fn vertex_token() -> Result<String> {
    static TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);
    let mut g = TOKEN.lock().unwrap();
    if let Some((t, at)) = g.as_ref()
        && at.elapsed() < Duration::from_secs(45 * 60)
    {
        return Ok(t.clone());
    }
    let out = crate::platform::shell_tool("gcloud")
        .args(["auth", "application-default", "print-access-token"])
        .output()
        .map_err(|e| Fatal(format!("Vertex AI needs the gcloud CLI: {e}")))?;
    let tok = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || tok.is_empty() {
        return Err(Fatal(format!(
            "Could not get a Vertex AI access token (run `gcloud auth application-default login`): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
        .into());
    }
    *g = Some((tok.clone(), Instant::now()));
    Ok(tok)
}

fn gemini_request(model: &str, label: &str, body: &Value) -> Result<Value> {
    let req = match gemini_auth()? {
        GeminiAuth::ApiKey(key) => {
            let base = base_for(providers::get("gemini").expect("gemini"));
            http().post(format!("{base}/models/{model}:generateContent")).header("x-goog-api-key", key)
        }
        GeminiAuth::Vertex { project, location } => {
            let host = if location == "global" { "aiplatform.googleapis.com".to_string() } else { format!("{location}-aiplatform.googleapis.com") };
            http()
                .post(format!("https://{host}/v1/projects/{project}/locations/{location}/publishers/google/models/{model}:generateContent"))
                .bearer_auth(vertex_token()?)
        }
    };
    let resp = req.json(body).send()?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let st = parsed["error"]["status"].as_str().unwrap_or("").to_string();
        let msg = format!("{} {}. {}", status.as_u16(), st, text.chars().take(1200).collect::<String>());
        let lower = msg.to_lowercase();
        if status.as_u16() == 400 || lower.contains("maximum number of tokens allowed") {
            return Err(Fatal(msg).into());
        }
        bail!(msg);
    }
    let v: Value = serde_json::from_str(&text)?;
    let u = &v["usageMetadata"];
    let input = u["promptTokenCount"].as_u64().unwrap_or(0);
    let output = u["candidatesTokenCount"].as_u64().unwrap_or(0) + u["thoughtsTokenCount"].as_u64().unwrap_or(0);
    if input + output > 0 {
        crate::util::usage_event(label, input, output);
    }
    Ok(v)
}

fn gemini_parts(parts: &[Part]) -> Vec<Value> {
    parts
        .iter()
        .map(|p| match p {
            Part::Text(t) => json!({"text": t}),
            Part::Bytes { mime, data } => json!({"inline_data": {"mime_type": mime, "data": B64.encode(data)}}),
        })
        .collect()
}

fn gemini_generate(model: &str, label: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    let mut body = json!({"contents": [{"role": "user", "parts": gemini_parts(parts)}]});
    if let Some(s) = &opts.system {
        body["systemInstruction"] = json!({"parts": [{"text": s}]});
    }
    let mut gen_cfg = serde_json::Map::new();
    if let Some(t) = opts.temperature {
        gen_cfg.insert("temperature".into(), json!(t));
    }
    if tuning().max_tokens > 0 {
        gen_cfg.insert("maxOutputTokens".into(), json!(tuning().max_tokens));
    }
    // JSON mode can't be combined with Google Search grounding
    if opts.json && !opts.google_search {
        gen_cfg.insert("responseMimeType".into(), json!("application/json"));
    }
    if !gen_cfg.is_empty() {
        body["generationConfig"] = Value::Object(gen_cfg);
    }
    if opts.google_search {
        body["tools"] = json!([{"google_search": {}}]);
    }
    let resp = gemini_request(model, label, &body)?;
    let mut text = String::new();
    if let Some(ps) = resp["candidates"][0]["content"]["parts"].as_array() {
        for p in ps {
            if p["thought"].as_bool() == Some(true) {
                continue;
            }
            if let Some(t) = p["text"].as_str() {
                text.push_str(t);
            }
        }
    }
    if text.is_empty() {
        let reason = resp["promptFeedback"]["blockReason"].as_str().or(resp["candidates"][0]["finishReason"].as_str()).unwrap_or("");
        bail!("Incomplete response from Gemini API or empty text {reason}");
    }
    Ok(text)
}

// ---------------------------------------------------------------------------
// Anthropic Claude (Messages API over raw HTTP; Rust has no official SDK)
// ---------------------------------------------------------------------------
fn claude_supports_effort(model: &str) -> bool {
    let m = model.to_lowercase();
    !(m.contains("claude-3")
        || m.contains("haiku-4")
        || m.contains("sonnet-4-5")
        || m.contains("sonnet-4-0")
        || m.contains("opus-4-0")
        || m.contains("opus-4-1"))
}

/// Models that accept the server-side refusal fallback (`fallbacks: "default"`).
fn claude_supports_fallbacks(model: &str) -> bool {
    matches!(model, "claude-opus-5-5" | "claude-opus-5" | "claude-sonnet-5-5" | "claude-fable-5-1" | "claude-fable-5-2")
}

fn anthropic_content(parts: &[Part]) -> Vec<Value> {
    parts
        .iter()
        .map(|p| match p {
            Part::Text(t) => json!({"type": "text", "text": t}),
            Part::Bytes { mime, data } if mime == "application/pdf" => {
                json!({"type": "document", "source": {"type": "base64", "media_type": mime, "data": B64.encode(data)}})
            }
            Part::Bytes { mime, data } => json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": B64.encode(data)}}),
        })
        .collect()
}

fn anthropic_post(p: &Provider, key: &str, model: &str, body: &Value) -> reqwest::Result<reqwest::blocking::Response> {
    let mut req = http().post(format!("{}/messages", base_for(p))).header("x-api-key", key).header("anthropic-version", ANTHROPIC_VERSION);
    if claude_supports_fallbacks(model) {
        req = req.header("anthropic-beta", "server-side-fallback-2026-07-01");
    }
    req.json(body).send()
}

fn anthropic_generate(p: &Provider, model: &str, label: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    let key = require_key(p)?;
    let t = tuning();
    // Sampling parameters (temperature) are not accepted by current Claude models, so they are not sent.
    let mut body = json!({
        "model": model,
        "max_tokens": if t.max_tokens > 0 { t.max_tokens } else { 64000 },
        "messages": [{"role": "user", "content": anthropic_content(parts)}],
        "cache_control": {"type": "ephemeral"},
    });
    if let Some(s) = &opts.system {
        body["system"] = json!(s);
    }
    if !t.effort.is_empty() && claude_supports_effort(model) {
        body["output_config"] = json!({"effort": t.effort});
    }
    if claude_supports_fallbacks(model) {
        body["fallbacks"] = json!("default");
    }
    if opts.google_search {
        body["tools"] = json!([{"type": "web_search_20260318", "name": "web_search", "max_uses": 5}]);
        return anthropic_with_tools(p, &key, model, label, body);
    }
    body["stream"] = json!(true);

    let resp = anthropic_post(p, &key, model, &body)?;
    let status = resp.status();
    if !status.is_success() {
        return Err(http_error(status, &resp.text().unwrap_or_default()));
    }
    let (mut text, mut stop, mut input, mut output) = (String::new(), String::new(), 0u64, 0u64);
    for line in std::io::BufReader::new(resp).lines() {
        let line = line?;
        let Some(data) = line.strip_prefix("data:") else { continue };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { continue };
        match ev["type"].as_str().unwrap_or("") {
            "message_start" => {
                let u = &ev["message"]["usage"];
                input = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().filter_map(|k| u[*k].as_u64()).sum();
            }
            "content_block_delta" if ev["delta"]["type"] == "text_delta" => text.push_str(ev["delta"]["text"].as_str().unwrap_or("")),
            "message_delta" => {
                if let Some(s) = ev["delta"]["stop_reason"].as_str() {
                    stop = s.to_string();
                }
                output = ev["usage"]["output_tokens"].as_u64().unwrap_or(output);
            }
            "error" => bail!("Claude stream error: {}", ev["error"]["message"].as_str().unwrap_or(data)),
            _ => {}
        }
    }
    if input + output > 0 {
        crate::util::usage_event(label, input, output);
    }
    finish_claude(&stop, text)
}

/// Non-streaming request with server tools (web search); continues `pause_turn` responses.
fn anthropic_with_tools(p: &Provider, key: &str, model: &str, label: &str, mut body: Value) -> Result<String> {
    let mut text = String::new();
    let mut stop = String::new();
    for _ in 0..4 {
        let resp = anthropic_post(p, key, model, &body)?;
        let status = resp.status();
        let raw = resp.text().unwrap_or_default();
        if !status.is_success() {
            return Err(http_error(status, &raw));
        }
        let v: Value = serde_json::from_str(&raw)?;
        let u = &v["usage"];
        let input: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().filter_map(|k| u[*k].as_u64()).sum();
        crate::util::usage_event(label, input, u["output_tokens"].as_u64().unwrap_or(0));
        for b in v["content"].as_array().into_iter().flatten() {
            if b["type"] == "text" {
                text.push_str(b["text"].as_str().unwrap_or(""));
            }
        }
        stop = v["stop_reason"].as_str().unwrap_or("").to_string();
        if stop != "pause_turn" {
            break;
        }
        if let Some(msgs) = body["messages"].as_array_mut() {
            msgs.push(json!({"role": "assistant", "content": v["content"]}));
        }
    }
    finish_claude(&stop, text)
}

fn finish_claude(stop: &str, text: String) -> Result<String> {
    match stop {
        "refusal" => Err(Fatal("Claude declined this request (stop_reason: refusal).".into()).into()),
        _ if text.trim().is_empty() => bail!("Empty response from Claude (stop_reason: {stop})"),
        "max_tokens" => {
            log!("Warning: Claude hit max_tokens; the output may be cut off. Raise \"Max output tokens\" in Settings.");
            Ok(text)
        }
        _ => Ok(text),
    }
}

// ---------------------------------------------------------------------------
// OpenAI and OpenAI-compatible APIs
// ---------------------------------------------------------------------------
fn compat_messages(p: &Provider, model: &str, parts: &[Part], opts: &Opts) -> Vec<Value> {
    let has_images = parts.iter().any(|x| matches!(x, Part::Bytes { mime, .. } if mime != "application/pdf"));
    let user = if has_images {
        let content: Vec<Value> = parts
            .iter()
            .map(|x| match x {
                Part::Text(t) => json!({"type": "text", "text": t}),
                Part::Bytes { mime, data } if mime == "application/pdf" => json!({"type": "text", "text": pdf_as_text(data)}),
                Part::Bytes { mime, data } => json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{}", B64.encode(data))}}),
            })
            .collect();
        json!(content)
    } else {
        // plain string content: accepted by every compatible API (some reject content arrays)
        let joined: Vec<String> = parts
            .iter()
            .map(|x| match x {
                Part::Text(t) => t.clone(),
                Part::Bytes { data, .. } => pdf_as_text(data),
            })
            .collect();
        json!(joined.join("\n\n"))
    };
    let mut messages = Vec::new();
    if let Some(s) = &opts.system {
        let role = if p.id == "openai" && providers::is_o_series(&model.to_lowercase()) { "developer" } else { "system" };
        messages.push(json!({"role": role, "content": s}));
    }
    messages.push(json!({"role": "user", "content": user}));
    messages
}

fn compat_request(p: &Provider, key: &str, url: String) -> reqwest::blocking::RequestBuilder {
    let mut req = http().post(url);
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    if p.id == "openrouter" {
        req = req.header("HTTP-Referer", crate::update::repo_url()).header("X-Title", "PaperFlow");
    }
    req
}

fn compat_generate(p: &Provider, model: &str, label: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    let key = require_key(p)?;
    let base = base_for(p);
    if base.is_empty() {
        return Err(Fatal(format!("Set the endpoint URL for \"{}\" in Settings → More providers.", p.name)).into());
    }
    let t = tuning();
    let lower = model.to_lowercase();
    let mut body = json!({"model": model, "messages": compat_messages(p, model, parts, opts)});
    // OpenAI's reasoning models reject custom temperatures; upstream never sent one to OpenAI.
    if p.id != "openai"
        && let Some(temp) = opts.temperature
    {
        body["temperature"] = json!(temp);
    }
    if t.max_tokens > 0 {
        body[if p.id == "openai" { "max_completion_tokens" } else { "max_tokens" }] = json!(t.max_tokens);
    }
    if p.id == "openai" && !t.effort.is_empty() && (lower.starts_with("gpt-5") || providers::is_o_series(&lower)) {
        let e = match t.effort.as_str() {
            "xhigh" | "max" => "high",
            e => e,
        };
        body["reasoning_effort"] = json!(e);
    }
    if p.id == "openrouter" && opts.google_search {
        body["plugins"] = json!([{"id": "web"}]);
    }
    let json_mode = opts.json && JSON_MODE.contains(&p.id) && mentions_json(parts, opts) && !json_disabled(p.id);
    if json_mode {
        body["response_format"] = json!({"type": "json_object"});
    }
    body["stream"] = json!(true);
    if STREAM_USAGE.contains(&p.id) {
        body["stream_options"] = json!({"include_usage": true});
    }
    let resp = compat_request(p, &key, format!("{base}/chat/completions")).json(&body).send()?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().unwrap_or_default();
        if json_mode && status.as_u16() == 400 && text.to_lowercase().contains("response_format") {
            log_once(format!("{} rejected JSON mode; continuing without it.", p.name));
            disable_json(p.id);
            return compat_generate(p, model, label, parts, opts);
        }
        return Err(http_error(status, &text));
    }
    read_compat_stream(p, label, resp)
}

/// Providers whose OpenAI-compatible API accepts `response_format: json_object`.
const JSON_MODE: &[&str] = &["openai", "deepseek", "qwen", "moonshot", "zhipu", "siliconflow", "openrouter"];
/// Providers that accept `stream_options.include_usage` (others report usage in the last chunk anyway).
const STREAM_USAGE: &[&str] = &["openai", "deepseek", "qwen", "openrouter"];

static NO_JSON: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
fn json_disabled(id: &str) -> bool {
    NO_JSON.lock().unwrap().contains(&id)
}
fn disable_json(id: &'static str) {
    NO_JSON.lock().unwrap().push(id);
}

/// OpenAI's JSON mode requires the word "JSON" somewhere in the messages.
fn mentions_json(parts: &[Part], opts: &Opts) -> bool {
    opts.system
        .iter()
        .map(String::as_str)
        .chain(parts.iter().filter_map(|x| if let Part::Text(t) = x { Some(t.as_str()) } else { None }))
        .any(|t| t.to_lowercase().contains("json"))
}

/// Reads an OpenAI-style SSE stream (or a plain JSON body from servers that ignore `stream`).
fn read_compat_stream(p: &Provider, label: &str, resp: reqwest::blocking::Response) -> Result<String> {
    let (mut out, mut finish, mut usage) = (String::new(), String::new(), (0u64, 0u64));
    let mut plain = String::new();
    let mut saw_data = false;
    for line in std::io::BufReader::new(resp).lines() {
        let line = line?;
        let l = line.trim();
        if l.is_empty() || l.starts_with(':') || l.starts_with("event:") {
            continue;
        }
        let Some(data) = l.strip_prefix("data:") else {
            plain.push_str(&line);
            plain.push('\n');
            continue;
        };
        saw_data = true;
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            bail!("{} error: {}", p.name, e);
        }
        let ch = &v["choices"][0];
        for u in [&v["usage"], &ch["usage"]] {
            if u.is_object() {
                usage = (u["prompt_tokens"].as_u64().unwrap_or(usage.0), u["completion_tokens"].as_u64().unwrap_or(usage.1));
            }
        }
        if let Some(t) = ch["delta"]["content"].as_str() {
            out.push_str(t);
        }
        if let Some(f) = ch["finish_reason"].as_str() {
            finish = f.to_string();
        }
    }
    if !saw_data {
        return parse_compat_body(p, label, &plain);
    }
    if usage.0 + usage.1 > 0 {
        crate::util::usage_event(label, usage.0, usage.1);
    }
    if out.trim().is_empty() {
        bail!("Empty response from {} {finish}", p.name);
    }
    if finish == "length" {
        log!("Warning: {} stopped at the output limit; the answer may be cut off. Raise \"Max output tokens\" in Settings.", p.name);
    }
    Ok(out)
}

fn parse_compat_body(p: &Provider, label: &str, text: &str) -> Result<String> {
    let v: Value = serde_json::from_str(text)?;
    if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
        bail!("{} error: {}", p.name, e);
    }
    let u = &v["usage"];
    let (i, o) = (u["prompt_tokens"].as_u64().unwrap_or(0), u["completion_tokens"].as_u64().unwrap_or(0));
    if i + o > 0 {
        crate::util::usage_event(label, i, o);
    }
    let out = match &v["choices"][0]["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(""),
        _ => String::new(),
    };
    if out.trim().is_empty() {
        bail!("Empty response from {} {}", p.name, v["choices"][0]["finish_reason"].as_str().unwrap_or(""));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Ollama (native API: ollama.com cloud or a local server)
// ---------------------------------------------------------------------------
fn ollama_base(p: &Provider) -> String {
    base_for(p).trim_end_matches("/v1").trim_end_matches("/api").to_string()
}

fn ollama_generate(p: &Provider, model: &str, label: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    let key = key_for(p);
    let base = ollama_base(p);
    if key.is_empty() && base == p.base {
        return Err(Fatal(
            "OLLAMA_API_KEY must be set to use Ollama cloud models (or set the Ollama endpoint to a local server, e.g. http://localhost:11434).".into(),
        )
        .into());
    }
    let mut text = Vec::new();
    let mut images = Vec::new();
    for x in parts {
        match x {
            Part::Text(t) => text.push(t.clone()),
            Part::Bytes { mime, data } if mime == "application/pdf" => text.push(pdf_as_text(data)),
            Part::Bytes { data, .. } => images.push(B64.encode(data)),
        }
    }
    let mut user = json!({"role": "user", "content": text.join("\n\n")});
    if !images.is_empty() {
        user["images"] = json!(images);
    }
    let mut messages = Vec::new();
    if let Some(s) = &opts.system {
        messages.push(json!({"role": "system", "content": s}));
    }
    messages.push(user);
    let mut options = serde_json::Map::new();
    if let Some(t) = opts.temperature {
        options.insert("temperature".into(), json!(t));
    }
    if tuning().max_tokens > 0 {
        options.insert("num_predict".into(), json!(tuning().max_tokens));
    }
    let mut body = json!({"model": model, "messages": messages, "stream": true, "options": options});
    if opts.json {
        body["format"] = json!("json");
    }
    let mut req = http().post(format!("{base}/api/chat"));
    if !key.is_empty() {
        req = req.bearer_auth(&key);
    }
    let resp = req.json(&body).send()?;
    let status = resp.status();
    if !status.is_success() {
        return Err(http_error(status, &resp.text().unwrap_or_default()));
    }
    // newline-delimited JSON chunks
    let (mut out, mut usage, mut reason) = (String::new(), (0u64, 0u64), String::new());
    for line in std::io::BufReader::new(resp).lines() {
        let line = line?;
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        if let Some(e) = v["error"].as_str() {
            bail!("Ollama error: {e}");
        }
        out.push_str(v["message"]["content"].as_str().unwrap_or(""));
        if v["done"].as_bool() == Some(true) {
            usage = (v["prompt_eval_count"].as_u64().unwrap_or(0), v["eval_count"].as_u64().unwrap_or(0));
            reason = v["done_reason"].as_str().unwrap_or("").to_string();
        }
    }
    if usage.0 + usage.1 > 0 {
        crate::util::usage_event(label, usage.0, usage.1);
    }
    if out.trim().is_empty() {
        bail!("Empty response from Ollama ({reason})");
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Image generation (diagrams): Gemini image models or OpenAI gpt-image / DALL·E
// ---------------------------------------------------------------------------
/// Port of generate_image_with_gemini. Returns image bytes or None after all retries fail.
pub fn generate_image(model: &str, prompt: &str, aspect_ratio: &str, system: Option<&str>) -> Option<Vec<u8>> {
    let (p, id) = providers::resolve(model);
    let max_retries = tuning().max_retries;
    for attempt in 0..max_retries {
        let res = {
            let _permit = acquire(p.id); // released before the retry sleep
            if p.id == "openai" { openai_image(p, &id, model, prompt, aspect_ratio, system) } else { gemini_image(&id, model, prompt, aspect_ratio, system) }
        };
        match res {
            Ok(Some(bytes)) => return Some(bytes),
            Ok(None) => log!("Warning: {} image generation returned no image.", p.name),
            Err(e) => {
                log!("Warning: {} API image generation failed {e}.", p.name);
                if e.downcast_ref::<Fatal>().is_some() {
                    log!("Detected a non-retryable request error. Not retrying.");
                    break;
                }
            }
        }
        if attempt + 1 == max_retries {
            log!("Error: All {max_retries} retry attempts failed for image generation.");
            break;
        }
        let delay = if attempt > 0 { 5u64 * (1 << (attempt - 1)) } else { 0 };
        log!("Retrying in {delay} seconds...");
        std::thread::sleep(Duration::from_secs(delay));
    }
    None
}

fn gemini_image(model: &str, label: &str, prompt: &str, aspect_ratio: &str, system: Option<&str>) -> Result<Option<Vec<u8>>> {
    let mut body = json!({
        "contents": [{"role": "user", "parts": [{"text": prompt}]}],
        "generationConfig": {
            "temperature": 0.7,
            "candidateCount": 1,
            "responseModalities": ["IMAGE"],
            "imageConfig": {"aspectRatio": aspect_ratio, "imageSize": "1K"}
        }
    });
    if let Some(s) = system {
        body["systemInstruction"] = json!({"parts": [{"text": s}]});
    }
    let resp = gemini_request(model, label, &body)?;
    for p in resp["candidates"][0]["content"]["parts"].as_array().into_iter().flatten() {
        let d = p.get("inlineData").or_else(|| p.get("inline_data"));
        if let Some(b) = d.and_then(|d| d["data"].as_str())
            && let Ok(bytes) = B64.decode(b)
        {
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

/// Closest supported OpenAI image size for an aspect ratio like "16:9".
fn openai_image_size(aspect: &str) -> &'static str {
    let (w, h) = aspect.split_once(':').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))).unwrap_or((1.0, 1.0));
    if w > h * 1.15 {
        "1536x1024"
    } else if h > w * 1.15 {
        "1024x1536"
    } else {
        "1024x1024"
    }
}

fn openai_image(p: &Provider, model: &str, label: &str, prompt: &str, aspect: &str, system: Option<&str>) -> Result<Option<Vec<u8>>> {
    let key = require_key(p)?;
    let full = match system {
        Some(s) => format!("{s}\n\n{prompt}"),
        None => prompt.to_string(),
    };
    let mut body = json!({"model": model, "prompt": full, "n": 1, "size": openai_image_size(aspect)});
    if model.starts_with("dall-e") {
        body["response_format"] = json!("b64_json");
        body["size"] = json!(match openai_image_size(aspect) {
            "1536x1024" => "1792x1024",
            "1024x1536" => "1024x1792",
            s => s,
        });
    }
    let resp = compat_request(p, &key, format!("{}/images/generations", base_for(p))).json(&body).send()?;
    let status = resp.status();
    let raw = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(http_error(status, &raw));
    }
    let v: Value = serde_json::from_str(&raw)?;
    let u = &v["usage"];
    let (i, o) = (u["input_tokens"].as_u64().unwrap_or(0), u["output_tokens"].as_u64().unwrap_or(0));
    if i + o > 0 {
        crate::util::usage_event(label, i, o);
    }
    Ok(v["data"][0]["b64_json"].as_str().and_then(|b| B64.decode(b).ok()))
}

// ---------------------------------------------------------------------------
// Settings page: connection test + model discovery
// ---------------------------------------------------------------------------
/// Lightweight credential check used by the Settings page. Returns a human readable
/// status and the models the provider reports, with any limits and prices it includes
/// (empty when it has no list endpoint).
pub fn test_connection(provider: &str, key: &str, base: &str, vertex: Option<(&str, &str)>) -> std::result::Result<(String, Vec<models::ModelInfo>), String> {
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    let key = key.trim();
    let describe = |status: reqwest::StatusCode, body: &str| -> String {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let msg = v["error"]["message"].as_str().or(v["message"].as_str()).or(v["error"].as_str()).unwrap_or(body);
        format!("{} {}", status.as_u16(), msg.chars().take(200).collect::<String>())
    };
    let send = |req: reqwest::blocking::RequestBuilder| -> std::result::Result<Value, String> {
        let resp = req.send().map_err(|e| format!("Network error: {e}"))?;
        let status = resp.status();
        let body = resp.text().unwrap_or_default();
        if !status.is_success() {
            return Err(describe(status, &body));
        }
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    };
    let summary =
        |models: &[models::ModelInfo]| if models.is_empty() { "Connected".to_string() } else { format!("Connected · {} models available", models.len()) };

    if provider == "s2" {
        let mut req = client.get("https://api.semanticscholar.org/graph/v1/paper/search?query=attention+is+all+you+need&limit=1&fields=title");
        if !key.is_empty() {
            req = req.header("X-API-KEY", key);
        }
        send(req)?;
        return Ok((if key.is_empty() { "Reachable (shared rate limit, no key)".into() } else { "Connected".into() }, vec![]));
    }
    let p = providers::get(provider).ok_or_else(|| format!("Unknown provider {provider}"))?;
    let base = if base.trim().is_empty() { p.base.to_string() } else { base.trim().to_string() };
    let base = base.trim_end_matches('/').to_string();
    match p.api {
        Api::Gemini => {
            let v = if let Some((project, location)) = vertex {
                // SAFETY: called from a worker thread in the GUI process; nothing else reads these vars concurrently.
                unsafe {
                    std::env::set_var("VERTEX_AI_PROJECT", project);
                    std::env::set_var("VERTEX_AI_LOCATION", location);
                }
                let token = vertex_token().map_err(|e| e.to_string())?;
                let host = if location == "global" { "aiplatform.googleapis.com".to_string() } else { format!("{location}-aiplatform.googleapis.com") };
                send(client.get(format!("https://{host}/v1/projects/{project}/locations/{location}/publishers/google/models")).bearer_auth(token))?
            } else {
                send(client.get(format!("{base}/models?pageSize=200")).header("x-goog-api-key", key))?
            };
            let models = models::from_listing(p, &v);
            Ok((summary(&models), models))
        }
        Api::Anthropic => {
            let v = send(client.get(format!("{base}/models?limit=100")).header("x-api-key", key).header("anthropic-version", ANTHROPIC_VERSION))?;
            let models = models::from_listing(p, &v);
            Ok((summary(&models), models))
        }
        Api::Ollama => {
            let b = base.trim_end_matches("/v1").trim_end_matches("/api");
            if key.is_empty() && b == p.base {
                return Err("Add an ollama.com API key, or set the endpoint to a local server (http://localhost:11434).".into());
            }
            let mut req = client.get(format!("{b}/api/tags"));
            if !key.is_empty() {
                req = req.bearer_auth(key);
            }
            let v = send(req)?;
            let models = models::from_listing(p, &v);
            Ok((summary(&models), models))
        }
        Api::OpenAiCompat => {
            if base.is_empty() {
                return Err("Set the endpoint URL first.".into());
            }
            let mut req = client.get(format!("{base}/models"));
            if !key.is_empty() {
                req = req.bearer_auth(key);
            }
            let resp = req.send().map_err(|e| format!("Network error: {e}"))?;
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            if status.is_success() {
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let models = models::from_listing(p, &v);
                return Ok((summary(&models), models));
            }
            if !matches!(status.as_u16(), 404 | 405) {
                return Err(describe(status, &body));
            }
            // No model list on this API: send a one-token request to the first suggested model instead.
            let model = p.models.first().map(|m| providers::resolve(m).1).ok_or_else(|| describe(status, &body))?;
            let mut req = client.post(format!("{base}/chat/completions"));
            if !key.is_empty() {
                req = req.bearer_auth(key);
            }
            send(req.json(&json!({"model": model, "max_tokens": 1, "messages": [{"role": "user", "content": "ping"}]})))?;
            Ok((format!("Connected (tested with {model})"), vec![]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{Receiver, channel};

    #[test]
    fn strips_think_blocks() {
        assert_eq!(strip_think("<think>hmm</think>\n\nanswer"), "answer");
        assert_eq!(strip_think("plain"), "plain");
    }

    #[test]
    fn image_sizes() {
        assert_eq!(openai_image_size("16:9"), "1536x1024");
        assert_eq!(openai_image_size("3:4"), "1024x1536");
        assert_eq!(openai_image_size("1:1"), "1024x1024");
    }

    /// Minimal HTTP server: answers each connection with the next canned (status, content type, body)
    /// and reports every raw request it received.
    fn serve(responses: Vec<(u16, &'static str, String)>) -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for (status, ctype, body) in responses {
                let Ok((mut sock, _)) = listener.accept() else { return };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                loop {
                    let n = sock.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if buf.len() >= h + 4 + len {
                            break;
                        }
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
                let head = format!("HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = sock.write_all(head.as_bytes());
                let _ = sock.write_all(body.as_bytes());
            }
        });
        (base, rx)
    }

    /// Points a provider at the mock server. Each test uses its own provider, so env vars don't collide.
    fn point(id: &str, base: &str, key: &str) {
        let p = providers::get(id).unwrap();
        // SAFETY: test-only; every test touches a different provider's variables.
        unsafe {
            std::env::set_var(providers::base_env(id), base);
            std::env::set_var(p.env, key);
        }
    }

    fn sse(chunks: &[&str]) -> String {
        chunks.iter().map(|c| format!("data: {c}\n\n")).collect()
    }

    #[test]
    fn compat_streams_with_json_mode_and_usage() {
        let body = sse(&[
            r#"{"choices":[{"delta":{"content":"{\"a\":"}}]}"#,
            r#"{"choices":[{"delta":{"content":"1}"},"finish_reason":"stop"}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3}}"#,
            "[DONE]",
        ]);
        let (base, rx) = serve(vec![(200, "text/event-stream", body)]);
        point("deepseek", &base, "sk-test");
        let opts = Opts { json: true, ..Default::default() };
        let out = generate("deepseek-chat", &[Part::text("Return JSON.")], &opts).unwrap();
        assert_eq!(out, r#"{"a":1}"#);
        let req = rx.recv().unwrap();
        assert!(req.contains("POST /chat/completions"));
        assert!(req.to_lowercase().contains("authorization: bearer sk-test"));
        assert!(req.contains(r#""response_format":{"type":"json_object"}"#));
        assert!(req.contains(r#""stream":true"#));
    }

    #[test]
    fn compat_retries_without_json_mode_when_rejected() {
        let ok = sse(&[r#"{"choices":[{"delta":{"content":"{}"}}]}"#, "[DONE]"]);
        let (base, rx) =
            serve(vec![(400, "application/json", r#"{"error":{"message":"response_format is not supported"}}"#.into()), (200, "text/event-stream", ok)]);
        point("moonshot", &base, "k");
        let opts = Opts { json: true, ..Default::default() };
        assert_eq!(generate("kimi-k2-0905-preview", &[Part::text("json please")], &opts).unwrap(), "{}");
        assert!(rx.recv().unwrap().contains("response_format"));
        assert!(!rx.recv().unwrap().contains("response_format"));
    }

    #[test]
    fn compat_accepts_plain_json_when_stream_is_ignored() {
        let (base, _rx) =
            serve(vec![(200, "application/json", r#"{"choices":[{"message":{"content":"hello"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#.into())]);
        point("zhipu", &base, "k");
        assert_eq!(generate("glm-4.6", &[Part::text("hi")], &Opts::default()).unwrap(), "hello");
    }

    #[test]
    fn anthropic_streams_text_and_stops_on_refusal() {
        let body = [
            r#"event: message_start
data: {"type":"message_start","message":{"usage":{"input_tokens":20}}}"#,
            r#"event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello "}}"#,
            r#"event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"world"}}"#,
            r#"event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
        ]
        .join("\n\n");
        let (base, rx) = serve(vec![(200, "text/event-stream", body)]);
        point("anthropic", &base, "sk-ant-test");
        let opts = Opts::system("be brief").temp(0.7);
        assert_eq!(generate("claude-opus-5-5", &[Part::text("hi")], &opts).unwrap(), "Hello world");
        let req = rx.recv().unwrap();
        let lower = req.to_lowercase();
        assert!(lower.contains("x-api-key: sk-ant-test"));
        assert!(lower.contains(&format!("anthropic-version: {ANTHROPIC_VERSION}")));
        assert!(!req.contains("temperature"));
        assert!(req.contains(r#""system":"be brief""#));

        // a refusal is final: no retry on the same model
        let refusal = r#"data: {"type":"message_delta","delta":{"stop_reason":"refusal"},"usage":{"output_tokens":0}}"#.to_string();
        let (base, _rx) = serve(vec![(200, "text/event-stream", refusal)]);
        point("anthropic", &base, "sk-ant-test");
        let err = generate("claude-opus-5-5", &[Part::text("hi")], &Opts::default()).unwrap_err();
        assert!(err.downcast_ref::<Fatal>().is_some());
    }

    #[test]
    fn ollama_reads_ndjson_stream() {
        let body = [
            r#"{"message":{"content":"Hi "},"done":false}"#,
            r#"{"message":{"content":"there"},"done":false}"#,
            r#"{"message":{"content":""},"done":true,"done_reason":"stop","prompt_eval_count":5,"eval_count":2}"#,
        ]
        .join("\n");
        let (base, rx) = serve(vec![(200, "application/x-ndjson", body)]);
        point("ollama", &base, "");
        assert_eq!(generate("ollama:llama3.3", &[Part::text("hi")], &Opts::default()).unwrap(), "Hi there");
        let req = rx.recv().unwrap();
        assert!(req.contains("POST /api/chat"));
        assert!(req.contains(r#""model":"llama3.3""#));
    }

    #[test]
    fn chain_switches_after_two_outages() {
        let ok = sse(&[r#"{"choices":[{"delta":{"content":"from fallback"}}]}"#, "[DONE]"]);
        let (b1, rx1) = serve(vec![(503, "text/plain", "down".into()), (503, "text/plain", "down".into())]);
        let (b2, _rx2) = serve(vec![(200, "text/event-stream", ok)]);
        point("stepfun", &b1, "k");
        point("yi", &b2, "k");
        let chain = vec!["step-2-16k".to_string(), "yi-lightning".to_string()];
        let (out, _) = call_chain(&chain, &[Part::text("hi")], &Opts::default(), &|s: &str| Some(s.to_string()), true).unwrap();
        assert_eq!(out, "from fallback");
        assert_eq!(rx1.try_iter().count(), 2);
    }

    #[test]
    fn plan_routes_images_and_large_prompts() {
        // SAFETY: test-only variable not used by other tests.
        unsafe { std::env::set_var("DASHSCOPE_API_KEY", "k") };
        let img = Part::Bytes { mime: "image/png".into(), data: vec![0; 10] };
        let chain = plan_chain("deepseek-chat", "qwen-vl-max", &[], &[Part::text("look"), img], &Opts::default()).unwrap();
        assert_eq!(chain, vec!["qwen-vl-max"]);
        let big = "word ".repeat(30_000); // ~37k tokens, more than step-2-16k's context
        let chain = plan_chain("step-2-16k", "", &["qwen3-max".into()], &[Part::text(big)], &Opts::default()).unwrap();
        assert_eq!(chain, vec!["qwen3-max"]);
        let err = plan_chain("step-2-16k", "", &[], &[Part::text("word ".repeat(30_000))], &Opts::default()).unwrap_err();
        assert!(err.downcast_ref::<Fatal>().is_some());
    }

    #[test]
    fn gate_limits_parallel_requests() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NOW: AtomicUsize = AtomicUsize::new(0);
        static PEAK: AtomicUsize = AtomicUsize::new(0);
        let handles: Vec<_> = (0..6)
            .map(|_| {
                std::thread::spawn(|| {
                    let _p = acquire("custom");
                    let n = NOW.fetch_add(1, Ordering::SeqCst) + 1;
                    PEAK.fetch_max(n, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(30));
                    NOW.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert!(PEAK.load(Ordering::SeqCst) <= providers::default_concurrency("custom"));
    }
}
