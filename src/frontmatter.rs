//! Zero-dependency YAML frontmatter serializer and parser for Obsidian-friendly Markdown cards.

use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default)]
pub struct Card {
    pub slug: String,
    pub scope: String,
    pub ctype: String,
    pub project: String,
    pub when_to_use: String,
    pub content: String,
    pub source_file: String,
    pub source_sha256: String,
    pub updated_at: String,
    pub tags: Vec<String>,
    pub supersedes: String,
    pub superseded_by: String,
    pub related: Vec<String>,
    pub legacy_id: String,
}

/// Build an Obsidian path-safe wikilink `[[rel/no/ext|label]]`.
pub fn make_wikilink(rel_path: &str, label: &str) -> String {
    let norm = rel_path.replace('\\', "/");
    let target = norm.strip_suffix(".md").unwrap_or(&norm);
    let display = if label.trim().is_empty() {
        target.rsplit('/').next().unwrap_or(target)
    } else {
        label.trim()
    };
    format!("[[{}|{}]]", target, display)
}

/// Extract the target path (without `.md` or display alias) from an Obsidian wikilink.
pub fn wikilink_target(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix("[[").and_then(|s| s.strip_suffix("]]"))?;
    let target = inner.split('|').next().unwrap_or("").trim();
    if target.is_empty() {
        return None;
    }
    let norm = target.replace('\\', "/");
    Some(norm.strip_suffix(".md").unwrap_or(&norm).to_string())
}

/// Insert or replace a scalar YAML frontmatter key without dropping existing fields or body.
pub fn set_frontmatter_field(text: &str, key: &str, value: &str) -> String {
    let line_entry = format!("{}: {}", key, yaml_str(value));
    let Some(caps) = fm_re().captures(text) else {
        return format!("---\n{}\n---\n\n{}", line_entry, text.trim_start());
    };
    let whole = caps.get(0).unwrap();
    let fm_block = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let body = &text[whole.end()..];
    let nl = if whole.as_str().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = fm_block
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    let mut replaced = false;
    for l in lines.iter_mut() {
        if let Some((k, _)) = l.split_once(':') {
            if k.trim() == key {
                *l = line_entry.clone();
                replaced = true;
                break;
            }
        }
    }
    if !replaced {
        if let Some(tags_idx) = lines.iter().position(|l| l.trim_start().starts_with("tags:")) {
            lines.insert(tags_idx, line_entry);
        } else {
            lines.push(line_entry);
        }
    }
    let body_trimmed = body.trim_start_matches(['\r', '\n']);
    format!(
        "---{nl}{}{nl}---{nl}{nl}{}",
        lines.join(nl),
        body_trimmed
    )
}

impl Card {
    pub fn title(&self) -> String {
        for line in self.content.lines() {
            let s = line.trim().trim_start_matches('#').trim();
            if !s.is_empty() {
                return s.chars().take(100).collect();
            }
        }
        self.slug.clone()
    }
}

fn yaml_str(val: &str) -> String {
    serde_json::to_string(val).unwrap_or_else(|_| "\"\"".to_string())
}

/// Read a card's YAML frontmatter and body; handles folded/literal scalars and doubled single quotes.
fn parse_scalar(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        if raw.starts_with('"') {
            if let Ok(v) = serde_json::from_str::<String>(raw) {
                return v;
            }
            return raw[1..raw.len() - 1].to_string();
        }
        return raw[1..raw.len() - 1].replace("''", "'");
    }
    raw.to_string()
}

fn parse_list(raw: &str) -> Vec<String> {
    let raw = raw.trim();
    if raw.starts_with('[') && raw.ends_with(']') && raw.len() >= 2 {
        let inner = raw[1..raw.len() - 1].trim();
        if inner.is_empty() {
            return Vec::new();
        }
        return inner
            .split(',')
            .filter(|part| !part.trim().is_empty())
            .map(parse_scalar)
            .collect();
    }
    Vec::new()
}

/// Render a card to Markdown with YAML frontmatter.
pub fn render_card(card: &Card) -> String {
    let tags: Vec<String> = if !card.tags.is_empty() {
        card.tags.clone()
    } else {
        let mut set: Vec<String> = ["memcore", card.ctype.as_str(), card.project.as_str()]
            .iter()
            .filter(|t| !t.is_empty())
            .map(|t| t.to_string())
            .collect();
        set.sort();
        set.dedup();
        set
    };
    let tag_lines = tags
        .iter()
        .map(|t| format!("  - {}", t))
        .collect::<Vec<_>>()
        .join("\n");
    let mut lines: Vec<String> = vec![
        "---".to_string(),
        format!("slug: {}", yaml_str(&card.slug)),
        format!("type: {}", yaml_str(&card.ctype)),
        format!("project: {}", yaml_str(&card.project)),
        format!("when_to_use: {}", yaml_str(&card.when_to_use)),
        format!("source_file: {}", yaml_str(&card.source_file)),
        format!("source_sha256: {}", yaml_str(&card.source_sha256)),
        format!("updated_at: {}", yaml_str(&card.updated_at)),
    ];
    if !card.supersedes.is_empty() {
        lines.push(format!("supersedes: {}", yaml_str(&card.supersedes)));
    }
    if !card.superseded_by.is_empty() {
        lines.push(format!("superseded_by: {}", yaml_str(&card.superseded_by)));
    }
    if !card.related.is_empty() {
        lines.push("related:".to_string());
        for link in &card.related {
            lines.push(format!("  - {}", yaml_str(link)));
        }
    }
    if !card.legacy_id.is_empty() {
        lines.push(format!("legacy_id: {}", yaml_str(&card.legacy_id)));
    }
    lines.push("tags:".to_string());
    lines.push(tag_lines);
    lines.push("---".to_string());
    lines.push(String::new());
    lines.push(card.content.trim().to_string());
    lines.push(String::new());
    lines.join("\n")
}

fn fm_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)\A---\r?\n(.*?)\r?\n---\r?\n?").unwrap())
}

pub fn parse_card(text: &str, slug: &str, scope: &str) -> Card {
    let mut meta: Vec<(String, String)> = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    let mut related: Vec<String> = Vec::new();
    let mut body = text;

    if let Some(caps) = fm_re().captures(text) {
        let fm_block = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let whole = caps.get(0).unwrap();
        body = &text[whole.end()..];
        let mut active_list: Option<&str> = None;
        let mut block_key: Option<(String, bool)> = None;
        let mut block_lines: Vec<String> = Vec::new();
        let flush_block = |meta: &mut Vec<(String, String)>, bk: &mut Option<(String, bool)>, bl: &mut Vec<String>| {
            if let Some((k, folded)) = bk.take() {
                let sep = if folded { " " } else { "\n" };
                let val = bl.join(sep).trim().to_string();
                bl.clear();
                if let Some(slot) = meta.iter_mut().find(|(ek, _)| ek == &k) {
                    slot.1 = val;
                } else {
                    meta.push((k, val));
                }
            }
        };
        for raw_line in fm_block.split('\n') {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if block_key.is_some() {
                if line.starts_with(' ') || line.starts_with('\t') || line.trim().is_empty() {
                    block_lines.push(line.trim().to_string());
                    continue;
                }
                flush_block(&mut meta, &mut block_key, &mut block_lines);
            }
            if let Some(list_name) = active_list {
                let stripped = line.trim();
                if let Some(rest) = stripped.strip_prefix("- ") {
                    let item = parse_scalar(rest);
                    if list_name == "tags" {
                        tags.push(item);
                    } else if list_name == "related" {
                        related.push(item);
                    }
                    continue;
                }
                active_list = None;
            }
            let Some((key, val)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim();
            let val = val.trim();
            if key == "tags" {
                if val.starts_with('[') {
                    tags = parse_list(val);
                } else {
                    active_list = Some("tags");
                }
            } else if key == "related" {
                if val.starts_with('[') {
                    related = parse_list(val);
                } else {
                    active_list = Some("related");
                }
            } else if matches!(val, "|" | "|-" | "|+" | ">" | ">-" | ">+") {
                block_key = Some((key.to_string(), val.starts_with('>')));
            } else {
                let scalar = parse_scalar(val);
                if let Some(slot) = meta.iter_mut().find(|(k, _)| k == key) {
                    slot.1 = scalar;
                } else {
                    meta.push((key.to_string(), scalar));
                }
            }
        }
        flush_block(&mut meta, &mut block_key, &mut block_lines);
    }

    let get = |k: &str| -> String {
        meta.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let pick = |k: &str, fallback: String| -> String {
        let v = get(k);
        if v.is_empty() {
            fallback
        } else {
            v
        }
    };
    let default_project = if scope == "core" {
        "core".to_string()
    } else {
        scope.rsplit('/').next().unwrap_or("").to_string()
    };

    Card {
        slug: pick("slug", slug.to_string()),
        scope: scope.to_string(),
        ctype: pick("type", "fact".to_string()),
        project: pick("project", default_project),
        when_to_use: get("when_to_use"),
        content: body.trim().to_string(),
        source_file: get("source_file"),
        source_sha256: get("source_sha256"),
        updated_at: get("updated_at"),
        tags,
        supersedes: get("supersedes"),
        superseded_by: get("superseded_by"),
        related,
        legacy_id: get("legacy_id"),
    }
}
