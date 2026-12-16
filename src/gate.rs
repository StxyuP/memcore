//! Admission gate: rejects worklog noise, enforces when_to_use, and checks tombstones.

use crate::json::{py_compact, J};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

pub const VALID_TYPES: [&str; 5] = ["decision", "fact", "lesson", "preference", "rule"];

fn worklog_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(round\s+\d+|chaos\s+round|commit\s+[0-9a-f]{6,40}|pr\s*#?\d+\s*(merged|opened|verified|closed)|audit\s+round|pushed\s+to\s+\w+|live\s+smoke\s+pass)\b",
        )
        .unwrap()
    })
}

fn slug_clean_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^a-z0-9-]+").unwrap())
}

fn dash_run_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"-{2,}").unwrap())
}

fn whitespace_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").unwrap())
}

pub fn normalize_slug(raw: &str) -> Result<String, String> {
    let lower = raw.trim().to_lowercase();
    let cleaned = slug_clean_re().replace_all(&lower, "-");
    let stripped = cleaned.trim_matches('-');
    let collapsed = dash_run_re().replace_all(stripped, "-");
    let slug = collapsed.as_ref();
    if slug.chars().count() < 2 {
        return Err("slug must contain at least 2 ASCII alphanumeric characters".to_string());
    }
    let truncated: String = slug.chars().take(64).collect();
    Ok(truncated.trim_end_matches('-').to_string())
}

pub fn normalize_project(raw: Option<&str>) -> String {
    let raw = raw.unwrap_or("").trim();
    if raw.is_empty() {
        return "core".to_string();
    }
    let lower = raw.to_lowercase();
    let cleaned = slug_clean_re().replace_all(&lower, "-");
    let stripped = cleaned.trim_matches('-');
    if stripped.is_empty() {
        return "core".to_string();
    }
    let truncated: String = stripped.chars().take(48).collect();
    truncated.trim_end_matches('-').to_string()
}

pub fn claim_hash(content: &str) -> String {
    let lowered = content.trim().to_lowercase();
    let normalized = whitespace_re().replace_all(&lowered, " ");
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    let digest = hasher.finalize();
    format!("{:x}", digest)[..16].to_string()
}

pub fn load_tombstones(tombstone_path: &Path) -> HashSet<String> {
    let mut hashes = HashSet::new();
    let Ok(text) = fs::read_to_string(tombstone_path) else {
        return hashes;
    };
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some(h) = rec.get("claim_hash") {
            let value = match h {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if !value.is_empty() {
                hashes.insert(value);
            }
        }
    }
    hashes
}

pub fn append_tombstone(
    tombstone_path: &Path,
    content: &str,
    slug: &str,
    reason: &str,
    timestamp: &str,
) -> Result<String, String> {
    if let Some(parent) = tombstone_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let h = claim_hash(content);
    let rec = J::obj(vec![
        ("claim_hash", J::s(h.clone())),
        ("slug", J::s(slug)),
        ("reason", J::s(reason)),
        ("forgotten_at", J::s(timestamp)),
    ]);
    use std::io::Write;
    let mut fh = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(tombstone_path)
        .map_err(|e| e.to_string())?;
    let nl = if cfg!(windows) { "\r\n" } else { "\n" };
    write!(fh, "{}{}", py_compact(&rec), nl).map_err(|e| e.to_string())?;
    Ok(h)
}

pub fn validate_admission(
    card_type: &str,
    content: &str,
    when_to_use: &str,
    tombstone_path: &Path,
) -> Result<(String, String, String), String> {
    let ctype = card_type.trim().to_lowercase();
    if !VALID_TYPES.contains(&ctype.as_str()) {
        return Err(format!(
            "type must be one of ['decision', 'fact', 'lesson', 'preference', 'rule'], got '{}'",
            card_type
        ));
    }

    let body = content.trim().to_string();
    if body.chars().count() < 12 {
        return Err("content is too short (minimum 12 characters)".to_string());
    }

    let wtu = when_to_use.trim().to_string();
    if wtu.chars().count() < 5 {
        return Err("when_to_use is required (describe when this memory should trigger)".to_string());
    }

    if worklog_re().is_match(&body) {
        return Err(
            "rejected worklog/commit summary: keep round/commit history in git log, not in Brain"
                .to_string(),
        );
    }

    let h = claim_hash(&body);
    if load_tombstones(tombstone_path).contains(&h) {
        return Err(format!("rejected by tombstone veto (claim_hash={})", h));
    }

    Ok((ctype, body, wtu))
}
