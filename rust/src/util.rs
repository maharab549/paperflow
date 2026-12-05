//! Shared helpers: logging protocol, prompt formatting, lenient JSON parsing,
//! fuzzy matching and filesystem paths.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use regex::Regex;
use serde_json::Value;

// ---------------------------------------------------------------------------
// Logging protocol (pipeline child -> GUI parent)
// ---------------------------------------------------------------------------
// Every stdout line from the pipeline child is either
//   "\x1e<stage>\x1f<text>"   a log line tagged with the stage that produced it
//   "\x1e@stage\x1f<stage> <state>"  a stage transition
// The parent strips the markers. Plain lines (e.g. panics) are shown as-is.

static OUT_LOCK: Mutex<()> = Mutex::new(());

pub fn emit(stage: &str, text: &str) {
    let _g = OUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = std::io::stdout().lock();
    for line in text.split('\n') {
        let _ = writeln!(out, "\x1e{}\x1f{}", stage, line.trim_end_matches('\r'));
    }
    let _ = out.flush();
}

pub fn stage_event(stage: &str, state: &str) {
    emit("@stage", &format!("{stage} {state}"));
}

/// Reports token usage of one model call to the parent GUI ("@usage <model> <input> <output>").
pub fn usage_event(model: &str, input: u64, output: u64) {
    emit("@usage", &format!("{model} {input} {output}"));
}

thread_local! {
    pub static CURRENT_STAGE: std::cell::RefCell<String> = std::cell::RefCell::new("outline".into());
}

pub fn set_thread_stage(stage: &str) {
    CURRENT_STAGE.with(|s| *s.borrow_mut() = stage.to_string());
}

pub fn thread_stage() -> String {
    CURRENT_STAGE.with(|s| s.borrow().clone())
}

/// `log!("...")` writes a line tagged with the calling thread's stage.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::util::emit(&$crate::util::thread_stage(), &format!($($arg)*))
    };
}

// ---------------------------------------------------------------------------
// Python str.format() compatible templating ({{ }} escapes, {name} fields)
// ---------------------------------------------------------------------------
pub fn pyformat(template: &str, vars: &[(&str, String)]) -> String {
    let map: HashMap<&str, &String> = vars.iter().map(|(k, v)| (*k, v)).collect();
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::with_capacity(template.len() + 64);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(end) = chars[i + 1..].iter().position(|&x| x == '}') {
                let name: String = chars[i + 1..i + 1 + end].iter().collect();
                if let Some(v) = map.get(name.as_str()) {
                    out.push_str(v);
                    i += end + 2;
                    continue;
                }
            }
            out.push('{');
            i += 1;
        } else if c == '}' && i + 1 < chars.len() && chars[i + 1] == '}' {
            out.push('}');
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Lenient JSON extraction (port of parse_gemini_json_results / parse_openai_json_results)
// ---------------------------------------------------------------------------
fn clean_json(s: &str) -> String {
    // 1. strip control characters
    let no_ctrl: String = s.chars().filter(|&c| !(c <= '\u{1f}' || c == '\u{7f}')).collect();
    // 2. drop trailing commas before ] or }
    let re = Regex::new(r",\s*([\]}])").unwrap();
    let no_trailing = re.replace_all(&no_ctrl, "$1").to_string();
    // 3. escape backslashes that do not start a valid JSON escape
    let chars: Vec<char> = no_trailing.chars().collect();
    let mut out = String::with_capacity(chars.len() + 16);
    for (i, &c) in chars.iter().enumerate() {
        if c == '\\' {
            let valid = matches!(chars.get(i + 1), Some('\\' | '"' | '/' | 'b' | 'f' | 'n' | 'r' | 't' | 'u'));
            out.push_str(if valid { "\\" } else { "\\\\" });
        } else {
            out.push(c);
        }
    }
    out
}

fn try_parse(s: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(s) {
        return Some(v);
    }
    serde_json::from_str::<Value>(&clean_json(s)).ok()
}

pub fn parse_json_results(response: &str) -> Option<Value> {
    if response.trim().is_empty() {
        return None;
    }
    let fenced = Regex::new(r"(?s)```json(.*?)```").unwrap();
    let mut candidates: Vec<String> = fenced.captures_iter(response).map(|c| c[1].to_string()).collect();
    if candidates.is_empty() {
        // emulate re.findall(r"(\{.*\}|\[.*\])", DOTALL): greedy from first brace/bracket
        let b = response.find(['{', '[']);
        if let Some(start) = b {
            let close = if response[start..].starts_with('{') { '}' } else { ']' };
            if let Some(end) = response.rfind(close) {
                if end > start {
                    candidates.push(response[start..=end].to_string());
                }
            }
        }
    }
    for c in &candidates {
        if let Some(v) = try_parse(c.trim()) {
            return Some(v);
        }
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(s), Some(e)) = (response.find(open), response.rfind(close)) {
            if e > s {
                if let Ok(v) = serde_json::from_str::<Value>(&clean_json(&response[s..=e])) {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Port of parse_gemini_latex_results: contents of the ```latex block, or the whole text.
pub fn parse_latex(response: &str) -> String {
    let re = Regex::new(r"(?s)```latex\s*(.*?)\s*```").unwrap();
    match re.captures(response.trim()) {
        Some(c) => c[1].to_string(),
        None => response.to_string(),
    }
}

/// Port of parse_gemini_json_latex_response.
pub fn parse_json_and_latex(response: &str) -> (Option<Value>, Option<String>) {
    let jre = Regex::new(r"(?s)```json\s*(.*?)\s*```").unwrap();
    let json = jre.captures(response).map(|c| {
        serde_json::from_str::<Value>(&c[1]).unwrap_or_else(|_| {
            crate::log!(" >> Error: Failed to parse JSON worklog from response.");
            serde_json::json!({"error": "Invalid JSON format returned"})
        })
    });
    let lre = Regex::new(r"(?s)```latex\s*(.*?)\s*```").unwrap();
    let latex = lre.captures(response).map(|c| c[1].to_string());
    if latex.is_none() {
        crate::log!(" >> Warning: No ```latex``` block found.");
    }
    (json, latex)
}

// ---------------------------------------------------------------------------
// thefuzz.fuzz.ratio (normalized Indel similarity, 0..100)
// ---------------------------------------------------------------------------
pub fn fuzz_ratio(a: &str, b: &str) -> i64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let mut prev = vec![0usize; b.len() + 1];
    let mut cur = vec![0usize; b.len() + 1];
    for &ca in &a {
        for (j, &cb) in b.iter().enumerate() {
            cur[j + 1] = if ca == cb { prev[j] + 1 } else { cur[j].max(prev[j + 1]) };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let lcs = prev[b.len()] as f64;
    (200.0 * lcs / (a.len() + b.len()) as f64).round_ties_even() as i64
}

// ---------------------------------------------------------------------------
// JSON helpers
// ---------------------------------------------------------------------------
pub fn jstr<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

pub fn jarr<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    v.get(key).and_then(|x| x.as_array()).map(|a| a.iter().collect()).unwrap_or_default()
}

/// json.dumps(v, indent=n)
pub fn dumps_indent(v: &Value, n: usize) -> String {
    use serde::Serialize;
    let indent = " ".repeat(n);
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes());
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    let _ = v.serialize(&mut ser);
    String::from_utf8(buf).unwrap_or_default()
}

/// json.dumps(v, indent=4)
pub fn dumps_pretty(v: &Value) -> String {
    dumps_indent(v, 4)
}

/// Python str(value) for scalars embedded in prompts.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Files & paths
// ---------------------------------------------------------------------------
pub fn read_to_string(p: impl AsRef<Path>) -> String {
    std::fs::read(p.as_ref()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

pub fn write_string(p: impl AsRef<Path>, s: &str) -> std::io::Result<()> {
    if let Some(parent) = p.as_ref().parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(p, s)
}

pub fn write_json(p: impl AsRef<Path>, v: &Value) -> std::io::Result<()> {
    write_string(p, &dumps_pretty(v))
}

pub fn read_json(p: impl AsRef<Path>) -> Option<Value> {
    serde_json::from_str(&read_to_string(p)).ok()
}

pub fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn appdata_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("PaperOrchestra")
}

pub fn documents_dir() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Documents")).unwrap_or_else(|| PathBuf::from("."))
}

pub fn image_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "image/png",
    }
}

pub fn safe_filename(name: &str) -> String {
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("figure");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    let re = Regex::new(r"[^A-Za-z0-9_\-]+").unwrap();
    let mut base = re.replace_all(stem, "_").trim_matches('_').to_string();
    if base.is_empty() {
        base = "figure".into();
    }
    if ext.is_empty() { base } else { format!("{base}.{ext}") }
}

pub fn open_with_shell(path: &Path) -> bool {
    if !path.exists() && !path.to_string_lossy().starts_with("https://") {
        return false;
    }
    open_target(&path.to_string_lossy())
}

pub fn open_target(target: &str) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        let r = ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
        r.0 as isize > 32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_like_python() {
        let t = "a {{x}} {name} {missing} }}";
        assert_eq!(pyformat(t, &[("name", "N".into())]), "a {x} N {missing} }");
    }

    #[test]
    fn parses_fenced_and_dirty_json() {
        let r = "blah ```json\n{\"a\": [1,2,],}\n``` tail";
        assert_eq!(parse_json_results(r).unwrap()["a"][1], 2);
        let r2 = "noise {\"k\": \"C:\\path\"} noise";
        assert_eq!(parse_json_results(r2).unwrap()["k"], "C:\\path");
        assert!(parse_json_results("nothing here").is_none());
    }

    #[test]
    fn fuzz_matches_thefuzz() {
        // values from thefuzz.fuzz.ratio
        assert_eq!(fuzz_ratio("this is a test", "this is a test!"), 97);
        assert_eq!(fuzz_ratio("fuzzy wuzzy was a bear", "wuzzy fuzzy was a bear"), 91);
        assert_eq!(fuzz_ratio("", "abc"), 0);
    }

    #[test]
    fn latex_block() {
        assert_eq!(parse_latex("x ```latex\n\\doc\n``` y"), "\\doc");
        assert_eq!(parse_latex("plain"), "plain");
    }
}
