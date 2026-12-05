//! Semantic Scholar title search (port of utils/scholar_utils.py).

use std::sync::OnceLock;
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::Value;

use crate::util::fuzz_ratio;

fn client() -> &'static reqwest::blocking::Client {
    static C: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::blocking::Client::builder().timeout(Duration::from_secs(5)).build().unwrap())
}

fn is_date_valid(p_date: Option<&str>, p_year: Option<i64>, cutoff: &str) -> bool {
    if cutoff.is_empty() {
        return true;
    }
    let mut it = cutoff.split('-');
    let (Some(Ok(cy)), Some(Ok(cm))) = (it.next().map(str::parse::<i32>), it.next().map(str::parse::<u32>)) else {
        return true;
    };
    let Some(cutoff_dt) = NaiveDate::from_ymd_opt(cy, cm, 1) else { return true };
    if let Some(d) = p_date {
        if let Ok(pd) = NaiveDate::parse_from_str(d, "%Y-%m-%d") {
            return pd < cutoff_dt;
        }
    }
    if let Some(y) = p_year {
        let y = y as i32;
        if y < cy {
            return true;
        }
        return y == cy && cm > 1;
    }
    true
}

pub fn s2_title_search(title_query: &str, year_hint: Option<i64>, cutoff: &str) -> Option<Value> {
    let key = std::env::var("SEMANTIC_SCHOLAR_API_KEY").unwrap_or_default();
    let url = reqwest::Url::parse_with_params(
        "https://api.semanticscholar.org/graph/v1/paper/search",
        &[
            ("query", title_query),
            ("limit", "3"),
            ("fields", "title,authors,venue,year,abstract,citationCount,journal,publicationDate"),
        ],
    )
    .ok()?;
    let mut req = client().get(url);
    if !key.trim().is_empty() {
        req = req.header("X-API-KEY", key.trim());
    }
    let resp = match req.send() {
        Ok(r) => r,
        Err(e) => {
            log!("      ⚠️ S2 Error for '{title_query}': {e}");
            return None;
        }
    };
    if resp.status().as_u16() != 200 {
        return None;
    }
    let v: Value = resp.json().ok()?;
    let results = v["data"].as_array()?;
    let mut best: Option<&Value> = None;
    let mut highest = 0i64;
    for r in results {
        let Some(t) = r["title"].as_str().filter(|t| !t.is_empty()) else { continue };
        if !is_date_valid(r["publicationDate"].as_str(), r["year"].as_i64(), cutoff) {
            continue;
        }
        let mut ratio = fuzz_ratio(&title_query.to_lowercase(), &t.to_lowercase());
        if year_hint.is_some() && r["year"].as_i64() == year_hint {
            ratio += 10;
        }
        if ratio > highest {
            highest = ratio;
            best = Some(r);
        }
    }
    if highest > 70 { best.cloned() } else { None }
}

#[cfg(test)]
mod tests {
    use super::is_date_valid;
    #[test]
    fn cutoff_rules() {
        assert!(is_date_valid(Some("2024-10-31"), None, "2024-11"));
        assert!(!is_date_valid(Some("2024-11-01"), None, "2024-11"));
        assert!(is_date_valid(None, Some(2024), "2024-11"));
        assert!(!is_date_valid(None, Some(2024), "2024-01"));
        assert!(!is_date_valid(None, Some(2025), "2024-11"));
        assert!(is_date_valid(None, None, "2024-11"));
    }
}
