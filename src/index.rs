//! Ephemeral SQLite FTS5 trigram index and hidden per-scope Agent TOCs (.memcore/).
//!
//! Everything under `.memcore/index.db` and `.memcore/indexes/` is derived from
//! the Markdown files in the Brain root and can be deleted and rebuilt.
//! Unlike the Python v4 engine, rebuilds are incremental: a `files` table stores
//! each card's (mtime_ns, size) so only changed files are re-parsed and upserted.

use crate::frontmatter::{parse_card, Card};
use crate::json::J;
use crate::store::{read_text_py, write_text_py, FileEntry};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

pub const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cards (
    rel_path TEXT PRIMARY KEY,
    slug TEXT NOT NULL,
    scope TEXT NOT NULL,
    project TEXT NOT NULL,
    type TEXT NOT NULL,
    title TEXT NOT NULL,
    when_to_use TEXT NOT NULL,
    content TEXT NOT NULL,
    source_file TEXT NOT NULL,
    source_sha256 TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS card_stats (
    rel_path TEXT PRIMARY KEY,
    recall_count INTEGER NOT NULL DEFAULT 0,
    last_recalled TEXT NOT NULL DEFAULT ''
);

CREATE VIRTUAL TABLE IF NOT EXISTS cards_fts USING fts5(
    rel_path UNINDEXED,
    title,
    when_to_use,
    content,
    project,
    tokenize='trigram'
);

CREATE TABLE IF NOT EXISTS files (
    rel_path TEXT PRIMARY KEY,
    mtime_ns INTEGER NOT NULL,
    size INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS source_hashes (
    path TEXT PRIMARY KEY,
    size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    sha TEXT NOT NULL
);
"#;

#[derive(Clone, Debug)]
pub struct StatsRow {
    pub rel_path: String,
    pub slug: String,
    pub scope: String,
    pub project: String,
    pub ctype: String,
    pub title: String,
    pub when_to_use: String,
    pub source_file: String,
    pub source_sha256: String,
    pub updated_at: String,
    pub recall_count: i64,
    pub last_recalled: String,
}

pub fn mtime_ns(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

pub fn connect(db_path: &Path) -> Result<Connection, String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("mkdir {}: {}", parent.display(), e))?;
    }
    let existed = db_path.exists();
    let con = Connection::open(db_path)
        .map_err(|e| format!("open {}: {}", db_path.display(), e))?;
    con.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    if existed {
        // WAL is persisted in the database header; only cheap per-connection
        // pragmas are needed on the hot path.
        con.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY;")
            .map_err(|e| format!("pragmas {}: {}", db_path.display(), e))?;
        let n: i64 = con
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type IN ('table','view') AND name IN ('meta','cards','card_stats','cards_fts','files','source_hashes')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("schema check {}: {}", db_path.display(), e))?;
        if n < 6 {
            con.execute_batch("PRAGMA journal_mode=WAL;")
                .map_err(|e| format!("wal {}: {}", db_path.display(), e))?;
            con.execute_batch(SCHEMA_SQL)
                .map_err(|e| format!("schema {}: {}", db_path.display(), e))?;
        }
    } else {
        con.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY;")
            .map_err(|e| format!("pragmas {}: {}", db_path.display(), e))?;
        con.execute_batch(SCHEMA_SQL)
            .map_err(|e| format!("schema {}: {}", db_path.display(), e))?;
    }
    Ok(con)
}

fn insert_card(con: &Connection, rel_path: &str, card: &Card) -> Result<(), String> {
    let title = card.title();
    con.prepare_cached(
        "INSERT INTO cards (rel_path, slug, scope, project, type, title, when_to_use, content, source_file, source_sha256, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )
    .map_err(|e| e.to_string())?
    .execute(params![
        rel_path,
        card.slug,
        card.scope,
        card.project,
        card.ctype,
        title,
        card.when_to_use,
        card.content,
        card.source_file,
        card.source_sha256,
        card.updated_at
    ])
    .map_err(|e| e.to_string())?;
    con.prepare_cached(
        "INSERT INTO cards_fts (rel_path, title, when_to_use, content, project) VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .map_err(|e| e.to_string())?
    .execute(params![rel_path, title, card.when_to_use, card.content, card.project])
    .map_err(|e| e.to_string())?;
    con.prepare_cached(
        "INSERT OR IGNORE INTO card_stats (rel_path, recall_count, last_recalled) VALUES (?1, 0, '')",
    )
    .map_err(|e| e.to_string())?
    .execute(params![rel_path])
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn regenerate_tocs(con: &Connection, indexes_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(indexes_dir).map_err(|e| e.to_string())?;
    if let Ok(rd) = fs::read_dir(indexes_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension()
                .map(|e| e.to_string_lossy().eq_ignore_ascii_case("md"))
                .unwrap_or(false)
            {
                let _ = fs::remove_file(&p);
            }
        }
    }

    let mut stats: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = con
            .prepare("SELECT rel_path, recall_count FROM card_stats")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            stats.insert(row.0, row.1);
        }
    }

    struct TocRow {
        slug: String,
        ctype: String,
        title: String,
        when_to_use: String,
    }
    let mut by_scope: BTreeMap<String, Vec<(i64, TocRow)>> = BTreeMap::new();
    {
        let mut stmt = con
            .prepare("SELECT rel_path, scope, slug, type, title, when_to_use FROM cards")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            let (rel_path, scope, slug, ctype, title, when_to_use) = row;
            let recall = *stats.get(&rel_path).unwrap_or(&0);
            by_scope.entry(scope).or_default().push((
                recall,
                TocRow {
                    slug,
                    ctype,
                    title,
                    when_to_use,
                },
            ));
        }
    }

    for (scope, mut items) in by_scope {
        items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.slug.cmp(&b.1.slug)));
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!("# Index: {} ({} cards)", scope, items.len()));
        lines.push(String::new());
        for (_, item) in &items {
            let wtu = if item.when_to_use.is_empty() {
                String::new()
            } else {
                format!(" — when: {}", item.when_to_use)
            };
            lines.push(format!(
                "- `{}` [`{}`] {}{}",
                item.slug, item.ctype, item.title, wtu
            ));
        }
        let safe_name = scope.replace('/', "__");
        let body = format!("{}\n", lines.join("\n"));
        write_text_py(&indexes_dir.join(format!("{}.md", safe_name)), &body)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Full rebuild: wipe derived tables and re-index every card.
pub fn rebuild_index(
    root: &Path,
    cards: &[(String, Card)],
    vault_sig: &str,
) -> Result<(usize, usize), String> {
    let meta_dir = root.join(".memcore");
    let db_path = meta_dir.join("index.db");
    let indexes_dir = meta_dir.join("indexes");
    fs::create_dir_all(&indexes_dir).map_err(|e| e.to_string())?;

    let mut con = connect(&db_path)?;
    let mut scopes: HashSet<String> = HashSet::new();
    {
        let tx = con.transaction().map_err(|e| format!("begin: {}", e))?;
        tx.execute("DELETE FROM cards", [])
            .map_err(|e| format!("delete cards: {}", e))?;
        tx.execute("DELETE FROM cards_fts", [])
            .map_err(|e| format!("delete fts: {}", e))?;
        tx.execute("DELETE FROM files", [])
            .map_err(|e| format!("delete files: {}", e))?;
        if !vault_sig.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('vault_sig', ?1)",
                params![vault_sig],
            )
            .map_err(|e| format!("meta: {}", e))?;
        }
        for (rel_path, card) in cards {
            insert_card(&tx, rel_path, card)?;
            let (mtime, size) = fs::metadata(root.join(rel_path))
                .map(|m| (mtime_ns(&m), m.len() as i64))
                .unwrap_or((0, 0));
            tx.prepare_cached(
                "INSERT OR REPLACE INTO files (rel_path, mtime_ns, size) VALUES (?1, ?2, ?3)",
            )
            .map_err(|e| e.to_string())?
            .execute(params![rel_path, mtime, size])
            .map_err(|e| e.to_string())?;
            scopes.insert(card.scope.clone());
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    regenerate_tocs(&con, &indexes_dir)?;
    Ok((cards.len(), scopes.len()))
}

/// Incremental sync: only parse/upsert files whose (mtime_ns, size) changed,
/// delete rows for files that disappeared, then refresh the TOCs.
pub fn sync_index(root: &Path, entries: &[FileEntry], vault_sig: &str) -> Result<usize, String> {
    let meta_dir = root.join(".memcore");
    let db_path = meta_dir.join("index.db");
    let indexes_dir = meta_dir.join("indexes");
    fs::create_dir_all(&indexes_dir).map_err(|e| e.to_string())?;

    let mut con = connect(&db_path)?;

    let mut known: HashMap<String, (i64, i64)> = HashMap::new();
    {
        let mut stmt = con
            .prepare("SELECT rel_path, mtime_ns, size FROM files")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            known.insert(row.0, (row.1, row.2));
        }
    }
    let mut db_cards: HashSet<String> = HashSet::new();
    {
        let mut stmt = con
            .prepare("SELECT rel_path FROM cards")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            db_cards.insert(row);
        }
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut changed = 0usize;
    {
        let tx = con.transaction().map_err(|e| e.to_string())?;
        for entry in entries {
            seen.insert(entry.rel_path.clone());
            if known.get(&entry.rel_path) == Some(&(entry.mtime_ns, entry.size)) {
                continue;
            }
            let Ok(text) = read_text_py(&root.join(&entry.rel_path)) else {
                continue;
            };
            let stem = Path::new(&entry.rel_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let card = parse_card(&text, &stem, &entry.scope);
            tx.prepare_cached("DELETE FROM cards WHERE rel_path = ?1")
                .map_err(|e| e.to_string())?
                .execute(params![entry.rel_path])
                .map_err(|e| e.to_string())?;
            tx.prepare_cached("DELETE FROM cards_fts WHERE rel_path = ?1")
                .map_err(|e| e.to_string())?
                .execute(params![entry.rel_path])
                .map_err(|e| e.to_string())?;
            insert_card(&tx, &entry.rel_path, &card)?;
            tx.prepare_cached(
                "INSERT OR REPLACE INTO files (rel_path, mtime_ns, size) VALUES (?1, ?2, ?3)",
            )
            .map_err(|e| e.to_string())?
            .execute(params![entry.rel_path, entry.mtime_ns, entry.size])
            .map_err(|e| e.to_string())?;
            changed += 1;
        }
        for rel in db_cards.iter() {
            if !seen.contains(rel) {
                tx.prepare_cached("DELETE FROM cards WHERE rel_path = ?1")
                    .map_err(|e| e.to_string())?
                    .execute(params![rel])
                    .map_err(|e| e.to_string())?;
                tx.prepare_cached("DELETE FROM cards_fts WHERE rel_path = ?1")
                    .map_err(|e| e.to_string())?
                    .execute(params![rel])
                    .map_err(|e| e.to_string())?;
                tx.prepare_cached("DELETE FROM files WHERE rel_path = ?1")
                    .map_err(|e| e.to_string())?
                    .execute(params![rel])
                    .map_err(|e| e.to_string())?;
            }
        }
        if !vault_sig.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('vault_sig', ?1)",
                params![vault_sig],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    regenerate_tocs(&con, &indexes_dir)?;
    Ok(changed)
}

pub fn record_recall(root: &Path, rel_paths: &[String], now_iso: &str) -> Result<(), String> {
    if rel_paths.is_empty() {
        return Ok(());
    }
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return Ok(());
    }
    let mut con = connect(&db_path)?;
    let tx = con.transaction().map_err(|e| e.to_string())?;
    for rp in rel_paths {
        tx.prepare_cached(
            "INSERT INTO card_stats (rel_path, recall_count, last_recalled)
             VALUES (?1, 1, ?2)
             ON CONFLICT(rel_path) DO UPDATE SET
                 recall_count = recall_count + 1,
                 last_recalled = excluded.last_recalled",
        )
        .map_err(|e| e.to_string())?
        .execute(params![rp, now_iso])
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_meta(root: &Path, key: &str) -> String {
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return String::new();
    }
    let Ok(con) = connect(&db_path) else {
        return String::new();
    };
    con.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        params![key],
        |r| r.get::<_, String>(0),
    )
    .unwrap_or_default()
}

/// Cached SHA-256 of a card's `source_file`, keyed by (path, size, mtime_ns).
/// A stat hit skips re-hashing a large source file on every read.
pub fn get_source_sha(root: &Path, path_key: &str, size: i64, mtime: i64) -> Option<String> {
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return None;
    }
    let con = connect(&db_path).ok()?;
    con.query_row(
        "SELECT sha FROM source_hashes WHERE path = ?1 AND size = ?2 AND mtime_ns = ?3",
        params![path_key, size, mtime],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

pub fn put_source_sha(root: &Path, path_key: &str, size: i64, mtime: i64, sha: &str) {
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return;
    }
    let Ok(con) = connect(&db_path) else {
        return;
    };
    let _ = con.execute(
        "INSERT INTO source_hashes (path, size, mtime_ns, sha) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(path) DO UPDATE SET
             size = excluded.size,
             mtime_ns = excluded.mtime_ns,
             sha = excluded.sha",
        params![path_key, size, mtime, sha],
    );
}

pub fn get_stats(root: &Path) -> Result<Vec<StatsRow>, String> {
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return Ok(Vec::new());
    }
    let con = connect(&db_path)?;
    let mut stmt = con
        .prepare(
            "SELECT c.rel_path, c.slug, c.scope, c.project, c.type, c.title,
                    c.when_to_use, c.source_file, c.source_sha256, c.updated_at,
                    COALESCE(s.recall_count, 0) AS recall_count,
                    COALESCE(s.last_recalled, '') AS last_recalled
             FROM cards c
             LEFT JOIN card_stats s ON s.rel_path = c.rel_path
             ORDER BY recall_count DESC, c.rel_path ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(StatsRow {
                rel_path: r.get(0)?,
                slug: r.get(1)?,
                scope: r.get(2)?,
                project: r.get(3)?,
                ctype: r.get(4)?,
                title: r.get(5)?,
                when_to_use: r.get(6)?,
                source_file: r.get(7)?,
                source_sha256: r.get(8)?,
                updated_at: r.get(9)?,
                recall_count: r.get(10)?,
                last_recalled: r.get(11)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

fn row_to_j(row: &rusqlite::Row, with_rank: bool) -> rusqlite::Result<J> {
    let rel_path: String = row.get(0)?;
    let slug: String = row.get(1)?;
    let scope: String = row.get(2)?;
    let project: String = row.get(3)?;
    let ctype: String = row.get(4)?;
    let title: String = row.get(5)?;
    let when_to_use: String = row.get(6)?;
    let content: String = row.get(7)?;
    let source_file: String = row.get(8)?;
    let source_sha256: String = row.get(9)?;
    let recall_count: i64 = row.get(10)?;
    let mut pairs: Vec<(String, J)> = vec![
        ("rel_path".into(), J::Str(rel_path)),
        ("slug".into(), J::Str(slug)),
        ("scope".into(), J::Str(scope)),
        ("project".into(), J::Str(project)),
        ("type".into(), J::Str(ctype)),
        ("title".into(), J::Str(title)),
        ("when_to_use".into(), J::Str(when_to_use)),
        ("content".into(), J::Str(content)),
        ("source_file".into(), J::Str(source_file)),
        ("source_sha256".into(), J::Str(source_sha256)),
        ("recall_count".into(), J::Int(recall_count)),
    ];
    if with_rank {
        let rank: f64 = row.get(11)?;
        pairs.push(("rank".into(), J::Float(rank)));
    }
    Ok(J::Obj(pairs))
}

/// Verify whether `index.db` has any recorded recall telemetry at all.
pub fn has_any_recall(root: &Path) -> bool {
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return false;
    }
    let Ok(con) = connect(&db_path) else {
        return false;
    };
    con.query_row(
        "SELECT EXISTS(SELECT 1 FROM card_stats WHERE recall_count > 0 OR last_recalled != '')",
        [],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(false)
}

/// Build a compact excerpt centered around the first query term match.
pub fn make_snippet(text: &str, query: &str, max_chars: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    if chars.len() <= max_chars {
        return flat;
    }
    let lower_flat = flat.to_lowercase();
    let match_byte = query
        .split_whitespace()
        .find_map(|term| {
            let t = term.to_lowercase();
            if t.is_empty() {
                None
            } else {
                lower_flat.find(&t)
            }
        })
        .unwrap_or(0);
    let match_char = lower_flat[..match_byte].chars().count();
    let half = max_chars / 2;
    let start = match_char.saturating_sub(half);
    let end = (start + max_chars).min(chars.len());
    let start = end.saturating_sub(max_chars);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(&chars[start..end]);
    if end < chars.len() {
        out.push('…');
    }
    out
}

/// Find existing cards in the same project/scope that share distinctive query terms.
pub fn find_similar_cards(
    root: &Path,
    project: &str,
    slug: &str,
    title: &str,
    limit: usize,
) -> Vec<J> {
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return Vec::new();
    }
    let Ok(con) = connect(&db_path) else {
        return Vec::new();
    };
    let stop: HashSet<&str> = [
        "the", "and", "for", "with", "when", "that", "this", "from", "into", "not", "are", "use",
        "was", "has", "have", "will", "all", "can", "but", "only", "new", "old", "via", "per",
    ]
    .into_iter()
    .collect();
    let mut seen_terms: HashSet<String> = HashSet::new();
    let mut terms: Vec<String> = Vec::new();
    let combined = format!("{} {}", slug.replace('-', " "), title);
    for raw in combined.split(|c: char| !c.is_alphanumeric() && c != '\u{0e00}' && !(('\u{0e01}'..='\u{0e5b}').contains(&c))) {
        let t = raw.trim().to_lowercase();
        if t.chars().count() < 3 || stop.contains(t.as_str()) {
            continue;
        }
        if seen_terms.insert(t.clone()) {
            terms.push(t);
            if terms.len() >= 6 {
                break;
            }
        }
    }
    if terms.len() < 2 {
        return Vec::new();
    }
    // Use OR in FTS5 so partially overlapping cards surface, then rank by bm25.
    let fts_expr = terms
        .iter()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR ");
    let sql = "SELECT c.slug, c.project, c.title, c.rel_path,
                      bm25(cards_fts, 0.0, 1.5, 3.0, 1.0, 1.0) AS rank
               FROM cards_fts
               JOIN cards c ON c.rel_path = cards_fts.rel_path
               WHERE cards_fts MATCH ? AND c.project = ? AND c.slug != ?
               ORDER BY rank ASC LIMIT ?";
    let mut stmt = match con.prepare(sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = match stmt.query_map(
        params![fts_expr, project, slug, limit as i64],
        |r| {
            let s: String = r.get(0)?;
            let p: String = r.get(1)?;
            let t: String = r.get(2)?;
            let rp: String = r.get(3)?;
            let rank: f64 = r.get(4)?;
            Ok(J::obj(vec![
                ("slug", J::s(s)),
                ("project", J::s(p)),
                ("title", J::s(t)),
                ("rel_path", J::s(rp)),
                ("rank", J::Float(rank)),
            ]))
        },
    ) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    rows.flatten().collect()
}

pub fn search_cards(
    root: &Path,
    query: &str,
    project: Option<&str>,
    limit: i64,
) -> Result<Vec<J>, String> {
    let db_path = root.join(".memcore").join("index.db");
    if !db_path.exists() {
        return Ok(Vec::new());
    }
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let con = connect(&db_path)?;
    let mut rows: Vec<J> = Vec::new();

    let all_terms: Vec<&str> = q.split_whitespace().collect();
    let fts_terms: Vec<&str> = all_terms
        .iter()
        .copied()
        .filter(|t| t.chars().count() >= 3)
        .collect();
    // Run FTS5 only when every term fits trigram indexing; mixed short terms use LIKE.
    if !fts_terms.is_empty() && fts_terms.len() == all_terms.len() {
        let fts_expr = fts_terms
            .iter()
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");
        let mut sql = String::from(
            "SELECT c.rel_path, c.slug, c.scope, c.project, c.type, c.title,
                    c.when_to_use, c.content, c.source_file, c.source_sha256,
                    COALESCE(s.recall_count, 0) AS recall_count,
                    bm25(cards_fts, 0.0, 1.5, 3.0, 1.0, 1.0) AS rank
             FROM cards_fts
             JOIN cards c ON c.rel_path = cards_fts.rel_path
             LEFT JOIN card_stats s ON s.rel_path = c.rel_path
             WHERE cards_fts MATCH ?",
        );
        let mut params_v: Vec<SqlValue> = vec![SqlValue::Text(fts_expr)];
        if let Some(proj) = project {
            sql.push_str(" AND (c.project = ? OR c.scope = 'core')");
            params_v.push(SqlValue::Text(proj.to_string()));
        }
        sql.push_str(" ORDER BY rank ASC, recall_count DESC LIMIT ?");
        params_v.push(SqlValue::Integer(limit));

        let attempt: Result<Vec<J>, rusqlite::Error> = (|| {
            let mut stmt = con.prepare(&sql)?;
            let mapped = stmt.query_map(params_from_iter(params_v), |r| row_to_j(r, true))?;
            mapped.collect()
        })();
        rows = attempt.unwrap_or_default();
    }

    if rows.is_empty() {
        let mut sql = String::from(
            "SELECT c.rel_path, c.slug, c.scope, c.project, c.type, c.title,
                    c.when_to_use, c.content, c.source_file, c.source_sha256,
                    COALESCE(s.recall_count, 0) AS recall_count
             FROM cards c
             LEFT JOIN card_stats s ON s.rel_path = c.rel_path
             WHERE ",
        );
        let mut params_v: Vec<SqlValue> = Vec::new();
        let clauses: Vec<&str> = all_terms
            .iter()
            .map(|t| {
                let like = format!("%{}%", t);
                params_v.push(SqlValue::Text(like.clone()));
                params_v.push(SqlValue::Text(like.clone()));
                params_v.push(SqlValue::Text(like));
                "(c.title LIKE ? OR c.when_to_use LIKE ? OR c.content LIKE ?)"
            })
            .collect();
        sql.push_str(&clauses.join(" AND "));
        if let Some(proj) = project {
            sql.push_str(" AND (c.project = ? OR c.scope = 'core')");
            params_v.push(SqlValue::Text(proj.to_string()));
        }
        sql.push_str(" ORDER BY recall_count DESC LIMIT ?");
        params_v.push(SqlValue::Integer(limit));

        let mut stmt = con.prepare(&sql).map_err(|e| e.to_string())?;
        let mapped = stmt
            .query_map(params_from_iter(params_v), |r| row_to_j(r, false))
            .map_err(|e| e.to_string())?;
        for row in mapped {
            rows.push(row.map_err(|e| e.to_string())?);
        }
    }
    Ok(rows)
}
