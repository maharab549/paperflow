//! Gemini / OpenAI REST clients with upstream's retry semantics
//! (port of utils/gemini_utils.py, utils/openai_utils.py, utils/llm_backend_utils.py).

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use base64::Engine;
use serde_json::{json, Value};


const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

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
    pub google_search: bool,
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

pub fn is_openai(model: &str) -> bool {
    let m = model.to_lowercase();
    m.contains("gpt") || m.contains("o1") || m.contains("o3")
}

fn http() -> &'static reqwest::blocking::Client {
    static C: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20 * 60))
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

/// Generic call with retries + exponential backoff, then parse.
/// `require` = upstream's check_parsed_response_not_none.
pub fn call<T>(
    model: &str,
    parts: &[Part],
    opts: &Opts,
    parse: impl Fn(&str) -> Option<T>,
    require: bool,
) -> Result<(String, Option<T>)> {
    let max_retries = 5;
    let base = 5u64;
    let provider = if is_openai(model) { "OpenAI" } else { "Gemini" };
    for attempt in 0..max_retries {
        let res: Result<(String, Option<T>)> = (|| {
            let raw = if is_openai(model) { openai_generate(model, parts, opts)? } else { gemini_generate(model, parts, opts)? };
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

/// Convenience: JSON with lenient parsing, must parse.
pub fn call_json(model: &str, parts: &[Part], opts: &Opts) -> Result<Value> {
    call(model, parts, opts, crate::util::parse_json_results, true)?
        .1
        .ok_or_else(|| anyhow!("no JSON"))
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
    if let Some((t, at)) = g.as_ref() {
        if at.elapsed() < Duration::from_secs(45 * 60) {
            return Ok(t.clone());
        }
    }
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("cmd")
        .args(["/C", "gcloud", "auth", "application-default", "print-access-token"])
        .creation_flags(0x0800_0000)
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

fn gemini_request(model: &str, body: &Value) -> Result<Value> {
    let req = match gemini_auth()? {
        GeminiAuth::ApiKey(key) => http()
            .post(format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"))
            .header("x-goog-api-key", key),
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
        crate::util::usage_event(model, input, output);
    }
    Ok(v)
}

/// Lightweight credential check used by the Settings page. Returns a human readable status.
pub fn test_connection(provider: &str, key: &str, vertex: Option<(&str, &str)>) -> std::result::Result<String, String> {
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    let describe = |status: reqwest::StatusCode, body: &str| -> String {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let msg = v["error"]["message"].as_str().or(v["message"].as_str()).unwrap_or(body);
        format!("{} {}", status.as_u16(), msg.chars().take(200).collect::<String>())
    };
    match provider {
        "gemini" => {
            let resp = if let Some((project, location)) = vertex {
                // SAFETY: called from a worker thread in the GUI process; nothing else reads these vars concurrently.
                unsafe {
                    std::env::set_var("VERTEX_AI_PROJECT", project);
                    std::env::set_var("VERTEX_AI_LOCATION", location);
                }
                let token = vertex_token().map_err(|e| e.to_string())?;
                let host = if location == "global" { "aiplatform.googleapis.com".to_string() } else { format!("{location}-aiplatform.googleapis.com") };
                client.get(format!("https://{host}/v1/projects/{project}/locations/{location}/publishers/google/models")).bearer_auth(token).send()
            } else {
                client.get("https://generativelanguage.googleapis.com/v1beta/models?pageSize=200").header("x-goog-api-key", key.trim()).send()
            }
            .map_err(|e| format!("Network error: {e}"))?;
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            if !status.is_success() {
                return Err(describe(status, &body));
            }
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let n = v["models"].as_array().map(|a| a.len()).unwrap_or(0);
            Ok(if n > 0 { format!("Connected · {n} models available") } else { "Connected".into() })
        }
        "openai" => {
            let resp = client.get("https://api.openai.com/v1/models").bearer_auth(key.trim()).send().map_err(|e| format!("Network error: {e}"))?;
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            if !status.is_success() {
                return Err(describe(status, &body));
            }
            Ok("Connected".into())
        }
        _ => {
            let mut req = client.get("https://api.semanticscholar.org/graph/v1/paper/search?query=attention+is+all+you+need&limit=1&fields=title");
            if !key.trim().is_empty() {
                req = req.header("X-API-KEY", key.trim());
            }
            let resp = req.send().map_err(|e| format!("Network error: {e}"))?;
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            if !status.is_success() {
                return Err(describe(status, &body));
            }
            Ok(if key.trim().is_empty() { "Reachable (shared rate limit, no key)".into() } else { "Connected".into() })
        }
    }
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

fn gemini_generate(model: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    let mut body = json!({"contents": [{"role": "user", "parts": gemini_parts(parts)}]});
    if let Some(s) = &opts.system {
        body["systemInstruction"] = json!({"parts": [{"text": s}]});
    }
    if let Some(t) = opts.temperature {
        body["generationConfig"] = json!({"temperature": t});
    }
    if opts.google_search {
        body["tools"] = json!([{"google_search": {}}]);
    }
    let resp = gemini_request(model, &body)?;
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

/// Port of generate_image_with_gemini. Returns image bytes or None after all retries fail.
pub fn generate_image(model: &str, prompt: &str, aspect_ratio: &str, system: Option<&str>) -> Option<Vec<u8>> {
    let max_retries = 5;
    for attempt in 0..max_retries {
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
        match gemini_request(model, &body) {
            Ok(resp) => {
                if let Some(ps) = resp["candidates"][0]["content"]["parts"].as_array() {
                    for p in ps {
                        let d = p.get("inlineData").or_else(|| p.get("inline_data"));
                        if let Some(b) = d.and_then(|d| d["data"].as_str()) {
                            if let Ok(bytes) = B64.decode(b) {
                                return Some(bytes);
                            }
                        }
                    }
                }
                log!("Warning: Gemini image generation returned no image.");
            }
            Err(e) => log!("Warning: Gemini API image generation failed {e}."),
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

// ---------------------------------------------------------------------------
// OpenAI
// ---------------------------------------------------------------------------
fn openai_generate(model: &str, parts: &[Part], opts: &Opts) -> Result<String> {
    let key = std::env::var("OPENAI_API_KEY").unwrap_or_default();
    if key.trim().is_empty() {
        return Err(Fatal("OPENAI_API_KEY must be set to use OpenAI models.".into()).into());
    }
    let mut content = Vec::new();
    for p in parts {
        match p {
            Part::Text(t) => content.push(json!({"type": "text", "text": t})),
            Part::Bytes { mime, data } if mime == "application/pdf" => {
                // upstream call_llm_with_pdf: OpenAI gets the extracted paper text
                let text = crate::pdf::text_from_bytes(data).unwrap_or_default();
                content.push(json!({"type": "text", "text": format!("Paper Content:\n{text}\n")}));
            }
            Part::Bytes { mime, data } => content.push(json!({
                "type": "image_url",
                "image_url": {"url": format!("data:{mime};base64,{}", B64.encode(data))}
            })),
        }
    }
    let mut messages = Vec::new();
    if let Some(s) = &opts.system {
        let role = if model.starts_with("o1") || model.starts_with("o3") { "developer" } else { "system" };
        messages.push(json!({"role": role, "content": s}));
    }
    messages.push(json!({"role": "user", "content": content}));
    let resp = http()
        .post("https://api.openai.com/v1/chat/completions")
        .bearer_auth(key.trim())
        .json(&json!({"model": model, "messages": messages}))
        .send()?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        let msg = format!("{} {}", status.as_u16(), text.chars().take(1200).collect::<String>());
        if status.as_u16() == 401 || status.as_u16() == 404 {
            return Err(Fatal(msg).into());
        }
        bail!(msg);
    }
    let v: Value = serde_json::from_str(&text)?;
    let u = &v["usage"];
    let (i, o) = (u["prompt_tokens"].as_u64().unwrap_or(0), u["completion_tokens"].as_u64().unwrap_or(0));
    if i + o > 0 {
        crate::util::usage_event(model, i, o);
    }
    v["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow!("Empty response from OpenAI"))
}
