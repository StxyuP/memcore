//! Canonical Markdown Brain store with atomic writes, OS-level file locking, and staleness checks.

use crate::frontmatter::{
    make_wikilink, parse_card, render_card, set_frontmatter_field, wikilink_target, Card,
};
use crate::gate::{
    append_tombstone, normalize_project, normalize_slug, validate_admission,
};
use crate::index::{
    find_similar_cards, get_meta, get_stats, has_any_recall, make_snippet, mtime_ns,
    rebuild_index, record_recall, search_cards, sync_index,
};
use crate::json::J;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const ACTIVE_TOP_DIRS: [&str; 3] = ["core", "lessons", "projects"];

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub rel_path: String,
    pub scope: String,
    pub mtime_ns: i64,
    pub size: i64,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn expanduser(raw: &str) -> PathBuf {
    let p = raw.trim();
    if p == "~" {
        return home_dir();
    }
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        return home_dir().join(rest);
    }
    PathBuf::from(p)
}

fn normalize_lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        use std::path::Component;
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy().to_string();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    p
}

pub fn resolve_path(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(p)
    };
    match fs::canonicalize(&abs) {
        Ok(c) => strip_verbatim(c),
        Err(_) => normalize_lexical(&abs),
    }
}

pub fn default_brain_root() -> PathBuf {
    if let Ok(env) = std::env::var("MEMCORE_BRAIN_DIR") {
        if !env.trim().is_empty() {
            return resolve_path(&expanduser(&env));
        }
    }
    resolve_path(&home_dir().join(".memcore").join("brain"))
}

pub fn rel_posix(root: &Path, p: &Path) -> String {
    let rel = p.strip_prefix(root).unwrap_or(p);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// Read a text file with Python's universal-newline translation (`read_text`).
pub fn read_text_py(path: &Path) -> std::io::Result<String> {
    let s = fs::read_to_string(path)?;
    if s.contains('\r') {
        Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(s)
    }
}

/// Write a text file with Python's platform newline translation (`write_text`).
pub fn write_text_py(path: &Path, content: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    let data = content.replace('\n', "\r\n");
    #[cfg(not(windows))]
    let data = content.to_string();
    fs::write(path, data)
}

pub fn file_sha256(path_str: &str) -> String {
    if path_str.is_empty() {
        return String::new();
    }
    let p = expanduser(path_str);
    if !p.is_file() {
        return "MISSING".to_string();
    }
    let Ok(mut fh) = fs::File::open(&p) else {
        return "MISSING".to_string();
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        match fh.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return "MISSING".to_string(),
        }
    }
    format!("{:x}", hasher.finalize())[..16].to_string()
}

/// `file_sha256` with an index-backed cache keyed by (path, size, mtime_ns): a
/// stat hit skips re-hashing a large source file on every read.
pub fn file_sha256_cached(root: &Path, path_str: &str) -> String {
    if path_str.is_empty() {
        return String::new();
    }
    let p = expanduser(path_str);
    let Ok(meta) = fs::metadata(&p) else {
        return "MISSING".to_string();
    };
    if !meta.is_file() {
        return "MISSING".to_string();
    }
    let key = p.to_string_lossy().to_string();
    let size = meta.len() as i64;
    let mtime = mtime_ns(&meta);
    if let Some(sha) = crate::index::get_source_sha(root, &key, size, mtime) {
        return sha;
    }
    let sha = file_sha256(path_str);
    if sha != "MISSING" {
        crate::index::put_source_sha(root, &key, size, mtime, &sha);
    }
    sha
}

pub fn is_stale(root: &Path, source_file: &str, recorded_sha: &str) -> bool {
    if source_file.is_empty() {
        return false;
    }
    let current = file_sha256_cached(root, source_file);
    if current == "MISSING" {
        return true;
    }
    if recorded_sha.is_empty() {
        return false;
    }
    current != recorded_sha
}

// ---------------------------------------------------------------------------
// Date helpers (UTC, no chrono)
// ---------------------------------------------------------------------------

pub fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

pub fn today_utc() -> String {
    let days = now_epoch_secs().div_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

pub fn now_iso() -> String {
    let secs = now_epoch_secs();
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

pub fn parse_ymd(s: &str) -> Option<i64> {
    let head: String = s.chars().take(10).collect();
    if head.len() != 10 {
        return None;
    }
    let bytes = head.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let y: i64 = head[0..4].parse().ok()?;
    let m: u32 = head[5..7].parse().ok()?;
    let d: u32 = head[8..10].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86400)
}

// ---------------------------------------------------------------------------
// Locking + git
// ---------------------------------------------------------------------------

pub fn with_brain_lock<T>(
    root: &Path,
    timeout_sec: f64,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let lock_path = root.join(".memcore").join(".write.lock");
    if let Some(parent) = lock_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| e.to_string())?;
    let mut lock = fd_lock::RwLock::new(file);
    let deadline = Instant::now() + Duration::from_secs_f64(timeout_sec.max(0.0));
    loop {
        match lock.try_write() {
            Ok(_guard) => return f(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(format!(
                        "could not acquire brain lock at {}",
                        lock_path.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn run_with_timeout(exe: &Path, args: &[&str], timeout_secs: u64) -> std::io::Result<bool> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        match child.try_wait()? {
            Some(status) => return Ok(status.success()),
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

pub fn find_git() -> Option<PathBuf> {
    static GIT: OnceLock<Option<PathBuf>> = OnceLock::new();
    let cached = GIT.get_or_init(|| {
        let mut cands: Vec<String> = Vec::new();
        if let Ok(v) = std::env::var("MEMCORE_GIT") {
            if !v.trim().is_empty() {
                cands.push(v);
            }
        }
        cands.push("git".to_string());
        cands.push(r"C:\Program Files\Git\cmd\git.exe".to_string());
        cands.push(r"C:\Program Files\Git\bin\git.exe".to_string());
        for c in cands {
            if let Ok(true) = run_with_timeout(Path::new(&c), &["--version"], 5) {
                return Some(PathBuf::from(c));
            }
        }
        None
    });
    cached.clone()
}

fn move_overwrite(src: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    match fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            fs::copy(src, dest).map_err(|e| e.to_string())?;
            fs::remove_file(src).map_err(|e| e.to_string())?;
            Ok(())
        }
    }
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in raw.trim().chars().enumerate() {
        if i >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn collect_md(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        let Ok(ft) = ent.file_type() else { continue };
        if ft.is_dir() {
            collect_md(&p, out);
        } else if ft.is_file()
            && p.extension()
                .map(|e| e.to_string_lossy().eq_ignore_ascii_case("md"))
                .unwrap_or(false)
        {
            out.push(p);
        }
    }
}

fn file_mtime_secs(p: &Path) -> i64 {
    fs::metadata(p)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// BrainStore
// ---------------------------------------------------------------------------

pub struct BrainStore {
    pub root: PathBuf,
}

impl BrainStore {
    pub fn new(root: Option<PathBuf>) -> Self {
        let resolved = match root {
            Some(p) => resolve_path(&p),
            None => default_brain_root(),
        };
        BrainStore { root: resolved }
    }

    fn meta_dir(&self) -> PathBuf {
        self.root.join(".memcore")
    }

    fn tombstone_path(&self) -> PathBuf {
        self.root.join("archive").join("tombstones.jsonl")
    }

    fn legacy_tombstone_path(&self) -> PathBuf {
        self.meta_dir().join("tombstones.jsonl")
    }

    /// Move legacy `.memcore/tombstones.jsonl` into tracked `archive/tombstones.jsonl`.
    fn migrate_tombstones(&self) {
        let legacy = self.legacy_tombstone_path();
        if !legacy.is_file() {
            return;
        }
        let target = self.tombstone_path();
        if let Some(parent) = target.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if !target.exists() {
            let _ = move_overwrite(&legacy, &target);
            return;
        }
        // Merge unique JSONL lines when both files exist.
        let mut seen: HashSet<String> = fs::read_to_string(&target)
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        let mut merged = fs::read_to_string(&target).unwrap_or_default();
        if !merged.is_empty() && !merged.ends_with('\n') {
            merged.push('\n');
        }
        if let Ok(old) = fs::read_to_string(&legacy) {
            for line in old.lines() {
                let t = line.trim();
                if !t.is_empty() && seen.insert(t.to_string()) {
                    merged.push_str(t);
                    merged.push('\n');
                }
            }
        }
        if write_text_py(&target, &merged).is_ok() {
            let _ = fs::remove_file(&legacy);
        }
    }

    fn indexes_dir(&self) -> PathBuf {
        self.meta_dir().join("indexes")
    }

    pub fn ensure_layout(&self) -> Result<(), String> {
        for sub in ["core", "lessons", "projects", "archive", ".memcore/indexes"] {
            fs::create_dir_all(self.root.join(sub)).map_err(|e| e.to_string())?;
        }
        let gi = self.root.join(".gitignore");
        if !gi.exists() {
            write_text_py(&gi, ".memcore/\n").map_err(|e| e.to_string())?;
        }
        self.migrate_tombstones();
        Ok(())
    }

    /// Stage only the paths touched by MemCore and commit them if the vault is a git repo.
    fn git_snapshot(&self, paths: &[String], message: &str) -> Option<String> {
        if !self.root.join(".git").exists() {
            return None;
        }
        let git = find_git()?;
        let root_s = self.root.to_string_lossy().to_string();
        if !paths.is_empty() {
            let mut add_args: Vec<&str> = vec!["-C", &root_s, "add", "-A", "--"];
            for p in paths {
                add_args.push(p.as_str());
            }
            if !matches!(run_with_timeout(&git, &add_args, 5), Ok(true)) {
                return Some("git add failed for snapshot paths".to_string());
            }
        }
        if !matches!(
            run_with_timeout(&git, &["-C", &root_s, "commit", "-m", message], 5),
            Ok(true)
        ) {
            return Some("git commit failed or had nothing to commit".to_string());
        }
        None
    }

    fn scope_for(&self, project: &str) -> String {
        if project == "core" {
            "core".to_string()
        } else if project == "lessons" {
            "lessons".to_string()
        } else {
            format!("projects/{}", project)
        }
    }

    fn card_path(&self, scope: &str, slug: &str) -> PathBuf {
        self.root.join(scope).join(format!("{}.md", slug))
    }

    pub fn iter_cards(&self) -> Vec<(String, Card)> {
        let mut results = Vec::new();
        for top in ACTIVE_TOP_DIRS {
            let base = self.root.join(top);
            if !base.is_dir() {
                continue;
            }
            let mut files: Vec<PathBuf> = Vec::new();
            collect_md(&base, &mut files);
            files.sort();
            for md in files {
                let fname = md
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if fname.starts_with('_') {
                    continue;
                }
                let rel = rel_posix(&self.root, &md);
                let scope = rel_posix(&self.root, md.parent().unwrap_or(&self.root));
                let Ok(text) = read_text_py(&md) else {
                    continue;
                };
                let stem = md
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let card = parse_card(&text, &stem, &scope);
                results.push((rel, card));
            }
        }
        results
    }

    fn list_files(&self) -> Vec<FileEntry> {
        let mut entries = Vec::new();
        for top in ACTIVE_TOP_DIRS {
            let base = self.root.join(top);
            if !base.is_dir() {
                continue;
            }
            let mut files: Vec<PathBuf> = Vec::new();
            collect_md(&base, &mut files);
            files.sort();
            for md in files {
                let fname = md
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if fname.starts_with('_') {
                    continue;
                }
                let Ok(meta) = fs::metadata(&md) else { continue };
                entries.push(FileEntry {
                    rel_path: rel_posix(&self.root, &md),
                    scope: rel_posix(&self.root, md.parent().unwrap_or(&self.root)),
                    mtime_ns: mtime_ns(&meta),
                    size: meta.len() as i64,
                });
            }
        }
        entries
    }

    fn vault_signature(&self) -> String {
        let mut count: i64 = 0;
        let mut max_mtime: i64 = 0;
        let mut total_size: i64 = 0;
        for top in ACTIVE_TOP_DIRS {
            let base = self.root.join(top);
            if !base.is_dir() {
                continue;
            }
            let mut files: Vec<PathBuf> = Vec::new();
            collect_md(&base, &mut files);
            for md in files {
                let fname = md
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if fname.starts_with('_') {
                    continue;
                }
                let Ok(meta) = fs::metadata(&md) else { continue };
                count += 1;
                total_size += meta.len() as i64;
                let m = mtime_ns(&meta);
                if m > max_mtime {
                    max_mtime = m;
                }
            }
        }
        format!("{}:{}:{}", count, max_mtime, total_size)
    }

    pub fn rebuild(&self) -> Result<(usize, usize), String> {
        self.ensure_layout()?;
        let sig = self.vault_signature();
        let cards = self.iter_cards();
        rebuild_index(&self.root, &cards, &sig)
    }

    fn sync_after_write(&self) -> Result<usize, String> {
        let sig = self.vault_signature();
        let entries = self.list_files();
        sync_index(&self.root, &entries, &sig)
    }

    /// Incremental index sync against the current vault state; returns the
    /// number of files re-parsed (changed or new).
    pub fn sync(&self) -> Result<usize, String> {
        self.ensure_layout()?;
        self.sync_after_write()
    }

    pub fn ensure_index(&self) -> Result<(), String> {
        let db = self.meta_dir().join("index.db");
        if !db.exists() {
            self.rebuild()?;
            return Ok(());
        }
        let meta = get_meta(&self.root, "vault_sig");
        if meta != self.vault_signature() {
            self.sync_after_write()?;
        }
        Ok(())
    }

    pub fn read(
        &self,
        project: Option<&str>,
        query: Option<&str>,
        slug: Option<&str>,
        limit: i64,
    ) -> Result<J, String> {
        self.read_opts(project, query, slug, limit, false)
    }

    /// Read a card, search index (optionally compact snippets), or compact scope TOC.
    pub fn read_opts(
        &self,
        project: Option<&str>,
        query: Option<&str>,
        slug: Option<&str>,
        limit: i64,
        compact: bool,
    ) -> Result<J, String> {
        self.ensure_index()?;
        let proj: Option<String> = project
            .filter(|p| !p.is_empty())
            .map(|p| normalize_project(Some(p)));

        if let Some(slug_raw) = slug {
            let norm_slug = normalize_slug(slug_raw)?;
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Some(p) = &proj {
                candidates.push(self.card_path(&self.scope_for(p), &norm_slug));
            }
            candidates.push(self.root.join("core").join(format!("{}.md", norm_slug)));
            candidates.push(self.root.join("lessons").join(format!("{}.md", norm_slug)));
            let projects_dir = self.root.join("projects");
            if let Ok(rd) = fs::read_dir(&projects_dir) {
                let mut dirs: Vec<PathBuf> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                dirs.sort();
                for d in dirs {
                    candidates.push(d.join(format!("{}.md", norm_slug)));
                }
            }
            let mut seen: HashSet<PathBuf> = HashSet::new();
            for p in candidates {
                if seen.contains(&p) || !p.is_file() {
                    continue;
                }
                seen.insert(p.clone());
                let rel = rel_posix(&self.root, &p);
                let scope = rel_posix(&self.root, p.parent().unwrap_or(&self.root));
                let Ok(text) = read_text_py(&p) else {
                    continue;
                };
                let card = parse_card(&text, &norm_slug, &scope);
                record_recall(&self.root, &[rel.clone()], &now_iso())?;
                let target_no_ext = rel.strip_suffix(".md").unwrap_or(&rel);
                let mut backlinks: Vec<String> = Vec::new();
                for (other_rel, other_card) in self.iter_cards() {
                    if other_rel == rel {
                        continue;
                    }
                    let points_here = other_card
                        .related
                        .iter()
                        .chain(std::iter::once(&other_card.supersedes))
                        .any(|lk| wikilink_target(lk).as_deref() == Some(target_no_ext));
                    if points_here {
                        backlinks.push(other_rel);
                    }
                }
                backlinks.sort();
                backlinks.dedup();
                let mut pairs = vec![
                    ("mode", J::s("card")),
                    ("rel_path", J::s(rel)),
                    ("slug", J::s(card.slug.clone())),
                    ("project", J::s(card.project.clone())),
                    ("type", J::s(card.ctype.clone())),
                    ("when_to_use", J::s(card.when_to_use.clone())),
                    ("source_file", J::s(card.source_file.clone())),
                    (
                        "stale",
                        J::Bool(is_stale(&self.root, &card.source_file, &card.source_sha256)),
                    ),
                ];
                if !card.supersedes.is_empty() {
                    pairs.push(("supersedes", J::s(card.supersedes)));
                }
                if !card.superseded_by.is_empty() {
                    pairs.push(("superseded_by", J::s(card.superseded_by)));
                }
                if !card.related.is_empty() {
                    pairs.push((
                        "related",
                        J::Arr(card.related.into_iter().map(J::Str).collect()),
                    ));
                }
                if !backlinks.is_empty() {
                    pairs.push((
                        "backlinks",
                        J::Arr(backlinks.into_iter().map(J::Str).collect()),
                    ));
                }
                pairs.push(("content", J::s(card.content.clone())));
                return Ok(J::obj(pairs));
            }
            return Ok(J::obj(vec![
                ("mode", J::s("card")),
                ("found", J::Bool(false)),
                ("slug", J::s(norm_slug)),
            ]));
        }

        if let Some(q) = query {
            if !q.trim().is_empty() {
                let mut hits = search_cards(&self.root, q, proj.as_deref(), limit)?;
                let rels: Vec<String> = hits
                    .iter()
                    .filter_map(|h| h.get("rel_path").and_then(|v| v.as_str()).map(|s| s.to_string()))
                    .collect();
                record_recall(&self.root, &rels, &now_iso())?;
                for h in hits.iter_mut() {
                    let source_file = h
                        .get("source_file")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let source_sha = h
                        .get("source_sha256")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let stale = is_stale(&self.root, &source_file, &source_sha);
                    if compact {
                        let content = h
                            .get("content")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let snippet = make_snippet(&content, q, 180);
                        if let J::Obj(pairs) = h {
                            pairs.retain(|(k, _)| k != "content" && k != "source_sha256");
                        }
                        h.push("snippet", J::s(snippet));
                    }
                    h.push("stale", J::Bool(stale));
                }
                let count = hits.len() as i64;
                return Ok(J::obj(vec![
                    ("mode", J::s("search")),
                    ("query", J::s(q)),
                    ("compact", J::Bool(compact)),
                    ("count", J::Int(count)),
                    ("results", J::Arr(hits)),
                ]));
            }
        }

        let mut scopes_to_load: Vec<String> = vec!["core".to_string()];
        if let Some(p) = &proj {
            if p != "core" {
                scopes_to_load.push(self.scope_for(p));
            }
        }
        let mut sections: Vec<String> = Vec::new();
        for sc in &scopes_to_load {
            let idx_file = self
                .indexes_dir()
                .join(format!("{}.md", sc.replace('/', "__")));
            if idx_file.is_file() {
                if let Ok(text) = read_text_py(&idx_file) {
                    sections.push(text.trim().to_string());
                }
            }
        }
        let mut available_projects: Vec<String> = Vec::new();
        if let Ok(rd) = fs::read_dir(self.root.join("projects")) {
            for ent in rd.flatten() {
                if ent.path().is_dir() {
                    available_projects.push(ent.file_name().to_string_lossy().to_string());
                }
            }
        }
        available_projects.sort();
        let lessons_count = fs::read_dir(self.root.join("lessons"))
            .map(|rd| {
                rd.flatten()
                    .filter(|e| {
                        let p = e.path();
                        p.is_file()
                            && p.extension()
                                .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("md"))
                                .unwrap_or(false)
                            && !p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .starts_with('_')
                    })
                    .count() as i64
            })
            .unwrap_or(0);
        Ok(J::obj(vec![
            ("mode", J::s("index")),
            (
                "loaded_scopes",
                J::Arr(scopes_to_load.into_iter().map(J::Str).collect()),
            ),
            (
                "available_projects",
                J::Arr(available_projects.into_iter().map(J::Str).collect()),
            ),
            ("lessons_count", J::Int(lessons_count)),
            ("index", J::s(sections.join("\n\n"))),
        ]))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &self,
        project: &str,
        slug: &str,
        card_type: &str,
        content: &str,
        when_to_use: &str,
        source_file: &str,
    ) -> Result<J, String> {
        self.save_with_supersede(project, slug, card_type, content, when_to_use, source_file, "")
    }

    /// Upsert a card, optionally archiving a superseded card and returning similar-card hints.
    #[allow(clippy::too_many_arguments)]
    pub fn save_with_supersede(
        &self,
        project: &str,
        slug: &str,
        card_type: &str,
        content: &str,
        when_to_use: &str,
        source_file: &str,
        supersedes: &str,
    ) -> Result<J, String> {
        self.save_with_links(
            project,
            slug,
            card_type,
            content,
            when_to_use,
            source_file,
            supersedes,
            &[],
        )
    }

    /// Resolve a card reference (`slug` or `project/slug`) to `(project, slug, path)`.
    fn resolve_card_ref(&self, current_proj: &str, raw: &str) -> Result<Option<(String, String, PathBuf)>, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        if let Some((p, s)) = trimmed.split_once('/') {
            let ref_proj = normalize_project(Some(p));
            let ref_slug = normalize_slug(s)?;
            let path = self.card_path(&self.scope_for(&ref_proj), &ref_slug);
            return Ok(Some((ref_proj, ref_slug, path)));
        }
        let ref_slug = normalize_slug(trimmed)?;
        let same_path = self.card_path(&self.scope_for(current_proj), &ref_slug);
        if same_path.is_file() {
            return Ok(Some((current_proj.to_string(), ref_slug, same_path)));
        }
        for fallback_proj in ["core", "lessons"] {
            if fallback_proj != current_proj {
                let p = self.card_path(fallback_proj, &ref_slug);
                if p.is_file() {
                    return Ok(Some((fallback_proj.to_string(), ref_slug, p)));
                }
            }
        }
        Ok(Some((current_proj.to_string(), ref_slug, same_path)))
    }

    /// Upsert a card with optional two-way `supersedes` and curated `related` Obsidian wikilinks.
    #[allow(clippy::too_many_arguments)]
    pub fn save_with_links(
        &self,
        project: &str,
        slug: &str,
        card_type: &str,
        content: &str,
        when_to_use: &str,
        source_file: &str,
        supersedes: &str,
        related: &[String],
    ) -> Result<J, String> {
        self.ensure_layout()?;
        let proj = normalize_project(Some(project));
        let norm_slug = normalize_slug(slug)?;
        let (ctype, body, wtu) =
            validate_admission(card_type, content, when_to_use, &self.tombstone_path())?;

        // Parse optional supersedes target ("slug" in same project or "project/slug").
        let sup_target: Option<(String, String, PathBuf)> = {
            let raw = supersedes.trim();
            if raw.is_empty() {
                None
            } else {
                let (sup_proj, sup_slug_raw) = if let Some((p, s)) = raw.split_once('/') {
                    (normalize_project(Some(p)), s)
                } else {
                    (proj.clone(), raw)
                };
                let sup_slug = normalize_slug(sup_slug_raw)?;
                let sup_scope = self.scope_for(&sup_proj);
                let sup_path = self.card_path(&sup_scope, &sup_slug);
                if sup_proj == proj && sup_slug == norm_slug {
                    None
                } else {
                    Some((sup_proj, sup_slug, sup_path))
                }
            }
        };

        let scope = self.scope_for(&proj);
        let target = self.card_path(&scope, &norm_slug);
        let new_rel = rel_posix(&self.root, &target);
        let existing_card = if target.is_file() {
            read_text_py(&target)
                .ok()
                .map(|t| parse_card(&t, &norm_slug, &scope))
        } else {
            None
        };

        let mut warnings: Vec<String> = Vec::new();
        let mut resolved_related: Vec<String> = Vec::new();
        if !related.is_empty() {
            for raw_ref in related {
                let Some((r_proj, r_slug, r_path)) = self.resolve_card_ref(&proj, raw_ref)? else {
                    continue;
                };
                if r_proj == proj && r_slug == norm_slug {
                    continue;
                }
                if r_path.is_file() {
                    let link = make_wikilink(&rel_posix(&self.root, &r_path), &r_slug);
                    if !resolved_related.contains(&link) {
                        resolved_related.push(link);
                    }
                } else {
                    warnings.push(format!(
                        "related target not found: {}",
                        rel_posix(&self.root, &r_path)
                    ));
                }
            }
        } else if let Some(prev) = &existing_card {
            resolved_related = prev.related.clone();
        }

        let sup_archive_dest = sup_target.as_ref().map(|(sup_proj, sup_slug, _)| {
            self.root
                .join("archive")
                .join("superseded")
                .join(format!("{}__{}.md", sup_proj, sup_slug))
        });
        let sup_exists = sup_target
            .as_ref()
            .map(|(_, _, p)| p.is_file())
            .unwrap_or(false);
        let supersedes_link = if sup_exists {
            if let (Some((_, sup_slug, _)), Some(dst)) = (&sup_target, &sup_archive_dest) {
                make_wikilink(&rel_posix(&self.root, dst), sup_slug)
            } else {
                String::new()
            }
        } else {
            existing_card
                .as_ref()
                .map(|prev| prev.supersedes.clone())
                .unwrap_or_default()
        };
        let superseded_by_link = existing_card
            .as_ref()
            .map(|prev| prev.superseded_by.clone())
            .unwrap_or_default();

        let source_trimmed = source_file.trim();
        let mut source_missing = false;
        let mut sha = if !source_trimmed.is_empty() {
            file_sha256_cached(&self.root, source_trimmed)
        } else {
            String::new()
        };
        if sha == "MISSING" {
            source_missing = true;
            sha = String::new();
        }
        let today = today_utc();

        let card = Card {
            slug: norm_slug.clone(),
            scope: scope.clone(),
            ctype: ctype.clone(),
            project: proj.clone(),
            when_to_use: wtu,
            content: body,
            source_file: source_trimmed.to_string(),
            source_sha256: sha,
            updated_at: today,
            tags: Vec::new(),
            supersedes: supersedes_link,
            superseded_by: superseded_by_link,
            related: resolved_related.clone(),
            legacy_id: String::new(),
        };
        let card_title = card.title();
        let rendered = render_card(&card);

        let (action, rel_path, superseded_to, updated_links, git_warn) = with_brain_lock(&self.root, 5.0, || {
            let action = if target.exists() { "updated" } else { "created" };
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let tmp = target.with_extension("md.tmp");
            write_text_py(&tmp, &rendered).map_err(|e| e.to_string())?;
            move_overwrite(&tmp, &target)?;

            let rel = rel_posix(&self.root, &target);
            let mut snap_paths: Vec<String> = vec![rel.clone()];
            let mut superseded_rel: Option<String> = None;
            let mut rewritten_links: Vec<String> = Vec::new();
            if let (Some((_, sup_slug, sup_path)), Some(archive_dest)) = (&sup_target, &sup_archive_dest) {
                if sup_path.is_file() {
                    let sup_src_rel = rel_posix(&self.root, sup_path);
                    let old_text = read_text_py(sup_path).map_err(|e| e.to_string())?;
                    let backlink = make_wikilink(&new_rel, &norm_slug);
                    let updated_old = set_frontmatter_field(&old_text, "superseded_by", &backlink);
                    move_overwrite(sup_path, archive_dest)?;
                    let sup_tmp = archive_dest.with_extension("md.tmp");
                    write_text_py(&sup_tmp, &updated_old).map_err(|e| e.to_string())?;
                    move_overwrite(&sup_tmp, archive_dest)?;
                    let sup_dst_rel = rel_posix(&self.root, archive_dest);
                    snap_paths.push(sup_src_rel.clone());
                    snap_paths.push(sup_dst_rel.clone());
                    superseded_rel = Some(sup_dst_rel.clone());

                    // Rewrite active cards referencing the moved card so Obsidian leaves zero ghost nodes.
                    let old_no_ext = sup_src_rel.strip_suffix(".md").unwrap_or(&sup_src_rel);
                    let archived_link = make_wikilink(&sup_dst_rel, sup_slug);
                    for (other_rel, mut other_card) in self.iter_cards() {
                        if other_rel == rel {
                            continue;
                        }
                        let mut changed = false;
                        for lk in other_card.related.iter_mut() {
                            if wikilink_target(lk).as_deref() == Some(old_no_ext) {
                                *lk = archived_link.clone();
                                changed = true;
                            }
                        }
                        if wikilink_target(&other_card.supersedes).as_deref() == Some(old_no_ext) {
                            other_card.supersedes = archived_link.clone();
                            changed = true;
                        }
                        if changed {
                            let other_path = self.root.join(&other_rel);
                            let other_tmp = other_path.with_extension("md.tmp");
                            write_text_py(&other_tmp, &render_card(&other_card))
                                .map_err(|e| e.to_string())?;
                            move_overwrite(&other_tmp, &other_path)?;
                            snap_paths.push(other_rel.clone());
                            rewritten_links.push(other_rel);
                        }
                    }
                }
            }
            self.sync_after_write()?;
            let warn = self.git_snapshot(&snap_paths, &format!("brain({}): {}", action, rel));
            Ok((action.to_string(), rel, superseded_rel, rewritten_links, warn))
        })?;

        let similar = find_similar_cards(&self.root, &proj, &norm_slug, &card_title, 3);
        if source_missing {
            warnings.push(format!("source_file does not exist: {}", source_trimmed));
        }
        if let Some((_, _, sup_path)) = &sup_target {
            if superseded_to.is_none() {
                warnings.push(format!(
                    "supersedes target not found: {}",
                    rel_posix(&self.root, sup_path)
                ));
            }
        }
        if let Some(w) = git_warn {
            warnings.push(w);
        }
        let mut out = vec![
            ("action", J::s(action)),
            ("rel_path", J::s(rel_path)),
            ("slug", J::s(norm_slug)),
            ("project", J::s(proj)),
            ("type", J::s(ctype)),
        ];
        if let Some(sup_rel) = superseded_to {
            out.push(("superseded", J::s(sup_rel)));
        }
        if !updated_links.is_empty() {
            out.push((
                "updated_links",
                J::Arr(updated_links.into_iter().map(J::Str).collect()),
            ));
        }
        if !resolved_related.is_empty() {
            out.push((
                "related",
                J::Arr(resolved_related.into_iter().map(J::Str).collect()),
            ));
        }
        if !similar.is_empty() {
            out.push(("similar_existing", J::Arr(similar)));
        }
        if !warnings.is_empty() {
            out.push(("warnings", J::Arr(warnings.into_iter().map(J::Str).collect())));
        }
        Ok(J::obj(out))
    }

    pub fn forget(&self, project: &str, slug: &str, reason: &str) -> Result<J, String> {
        self.ensure_layout()?;
        let proj = normalize_project(Some(project));
        let norm_slug = normalize_slug(slug)?;
        let scope = self.scope_for(&proj);
        let target = self.card_path(&scope, &norm_slug);

        if !target.is_file() {
            return Err(format!("card not found: {}/{}.md", scope, norm_slug));
        }
        let text = read_text_py(&target).map_err(|e| e.to_string())?;
        let card = parse_card(&text, &norm_slug, &scope);
        let now = now_iso();
        let archive_dest = self
            .root
            .join("archive")
            .join(format!("{}__{}.md", proj, norm_slug));

        let (archived_to, tombstone_hash, git_warn) = with_brain_lock(&self.root, 5.0, || {
            move_overwrite(&target, &archive_dest)?;
            let h = append_tombstone(&self.tombstone_path(), &card.content, &norm_slug, reason, &now)?;
            self.sync_after_write()?;
            let rel_src = rel_posix(&self.root, &target);
            let rel_dst = rel_posix(&self.root, &archive_dest);
            let rel_tb = rel_posix(&self.root, &self.tombstone_path());
            let warn = self.git_snapshot(
                &[rel_src, rel_dst.clone(), rel_tb],
                &format!("brain(forget): {}/{}.md", scope, norm_slug),
            );
            Ok((rel_dst, h, warn))
        })?;

        let mut out = vec![
            ("action", J::s("forgotten")),
            ("archived_to", J::s(archived_to)),
            ("tombstone_hash", J::s(tombstone_hash)),
        ];
        if let Some(w) = git_warn {
            out.push(("warnings", J::Arr(vec![J::Str(w)])));
        }
        Ok(J::obj(out))
    }

    /// Audit stale source links, missing triggers, and zero-recall cards across the brain.
    pub fn doctor(&self) -> Result<J, String> {
        self.ensure_index()?;
        let rows = get_stats(&self.root)?;
        let mut stale_list: Vec<J> = Vec::new();
        let mut stale_count: i64 = 0;
        let mut missing_wtu: i64 = 0;
        let mut zero_recall: i64 = 0;
        for r in &rows {
            if is_stale(&self.root, &r.source_file, &r.source_sha256) {
                stale_count += 1;
                if stale_list.len() < 20 {
                    stale_list.push(J::obj(vec![
                        ("rel_path", J::s(r.rel_path.clone())),
                        ("source_file", J::s(r.source_file.clone())),
                    ]));
                }
            }
            if r.when_to_use.trim().is_empty() {
                missing_wtu += 1;
            }
            if r.recall_count == 0 {
                zero_recall += 1;
            }
        }
        Ok(J::obj(vec![
            (
                "brain_root",
                J::s(self.root.to_string_lossy().to_string()),
            ),
            ("total_active_cards", J::Int(rows.len() as i64)),
            ("stale_count", J::Int(stale_count)),
            ("stale", J::Arr(stale_list)),
            ("missing_when_to_use_count", J::Int(missing_wtu)),
            ("zero_recall_count", J::Int(zero_recall)),
        ]))
    }

    /// Return a compact SessionStart brief scoped to one project plus stale-card alerts.
    pub fn brief(&self, project: Option<&str>, limit: i64) -> Result<J, String> {
        self.ensure_index()?;
        let cap = limit.clamp(1, 20) as usize;
        let proj = project
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| normalize_project(Some(p)))
            .unwrap_or_default();
        let rows = get_stats(&self.root)?;

        let mut total_stale: i64 = 0;
        let mut project_cards: i64 = 0;
        let mut project_stale: Vec<J> = Vec::new();
        let mut other_stale: Vec<J> = Vec::new();
        let mut top_cards: Vec<J> = Vec::new();

        for r in &rows {
            let in_project = !proj.is_empty()
                && (r.project == proj || r.scope == format!("projects/{}", proj));
            if in_project {
                project_cards += 1;
                if top_cards.len() < cap {
                    top_cards.push(J::obj(vec![
                        ("slug", J::s(r.slug.clone())),
                        ("type", J::s(r.ctype.clone())),
                        ("title", J::s(truncate_chars(&r.title, 80))),
                        ("when_to_use", J::s(truncate_chars(&r.when_to_use, 100))),
                    ]));
                }
            }
            if is_stale(&self.root, &r.source_file, &r.source_sha256) {
                total_stale += 1;
                let entry = J::obj(vec![
                    ("rel_path", J::s(r.rel_path.clone())),
                    ("slug", J::s(r.slug.clone())),
                    ("project", J::s(r.project.clone())),
                    ("source_file", J::s(r.source_file.clone())),
                ]);
                if in_project && project_stale.len() < cap {
                    project_stale.push(entry);
                } else if other_stale.len() < cap {
                    other_stale.push(entry);
                }
            }
        }

        let stale_items = if !project_stale.is_empty() {
            project_stale
        } else {
            other_stale
        };
        let stale_scope = if !proj.is_empty() && stale_items.iter().any(|item| {
            matches!(item, J::Obj(fields) if fields.iter().any(|(k, v)| k == "project" && matches!(v, J::Str(s) if s == &proj)))
        }) {
            "project"
        } else {
            "global"
        };

        Ok(J::obj(vec![
            ("project", J::s(proj)),
            ("project_cards", J::Int(project_cards)),
            ("total_active_cards", J::Int(rows.len() as i64)),
            ("total_stale_count", J::Int(total_stale)),
            ("stale_scope", J::s(stale_scope)),
            ("stale", J::Arr(stale_items)),
            ("top_cards", J::Arr(top_cards)),
        ]))
    }

    /// Format a SessionStart payload into Antigravity `injectSteps` JSON without a Python wrapper.
    pub fn brief_agy(&self, project: Option<&str>, limit: i64, stdin_json: &str) -> Result<J, String> {
        if std::env::var("MEMCORE_AGY_DISABLE")
            .map(|v| v.trim() == "1")
            .unwrap_or(false)
        {
            return Ok(J::obj(vec![]));
        }
        let detected = project
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .or_else(|| detect_agy_project(stdin_json));
        let data = self.brief(detected.as_deref(), limit)?;
        let text = format_brief_text(&data);
        if text.is_empty() {
            return Ok(J::obj(vec![]));
        }
        Ok(J::obj(vec![(
            "injectSteps",
            J::Arr(vec![J::obj(vec![(
                "systemMessage",
                J::obj(vec![("systemMessage", J::s(text))]),
            )])]),
        )]))
    }

    pub fn graduate(&self, min_recalls: i64) -> Result<J, String> {
        self.ensure_index()?;
        let rows = get_stats(&self.root)?;
        let mut out = Vec::new();
        for r in rows {
            if r.recall_count >= min_recalls && r.scope != "core" {
                out.push(J::obj(vec![
                    ("rel_path", J::s(r.rel_path)),
                    ("slug", J::s(r.slug)),
                    ("project", J::s(r.project)),
                    ("recall_count", J::Int(r.recall_count)),
                    ("title", J::s(r.title)),
                ]));
            }
        }
        Ok(J::Arr(out))
    }

    /// Archive cold zero-recall cards outside `core/`; refuses destructive runs without recall telemetry unless `force` is set.
    pub fn decay(&self, days: i64, dry_run: bool, force: bool) -> Result<J, String> {
        self.ensure_index()?;
        if days < 0 {
            return Err("days must be >= 0".to_string());
        }
        let has_telemetry = has_any_recall(&self.root);
        if !dry_run && !force && !has_telemetry {
            return Err(
                "decay refused: index.db has zero recorded recall telemetry (may have been rebuilt); pass --force to override"
                    .to_string(),
            );
        }
        let cutoff = now_epoch_secs() - days * 86400;
        let mut candidates: Vec<(String, String, String, String)> = Vec::new();

        for r in get_stats(&self.root)? {
            if r.scope == "core" || r.recall_count > 0 {
                continue;
            }
            let card_path = self.root.join(&r.rel_path);
            if !card_path.is_file() {
                continue;
            }
            let updated = r.updated_at.trim().to_string();
            let mut ts = file_mtime_secs(&card_path);
            if !updated.is_empty() {
                if let Some(v) = parse_ymd(&updated) {
                    ts = v;
                }
            }
            if ts <= cutoff {
                candidates.push((r.rel_path, r.project, r.slug, updated));
            }
        }

        let cand_json = |c: &(String, String, String, String), archived: Option<String>| -> J {
            let mut pairs: Vec<(String, J)> = vec![
                ("rel_path".into(), J::Str(c.0.clone())),
                ("project".into(), J::Str(c.1.clone())),
                ("slug".into(), J::Str(c.2.clone())),
                ("updated_at".into(), J::Str(c.3.clone())),
            ];
            if let Some(a) = archived {
                pairs.push(("archived_to".into(), J::Str(a)));
            }
            J::Obj(pairs)
        };

        if dry_run || candidates.is_empty() {
            return Ok(J::obj(vec![
                ("dry_run", J::Bool(dry_run)),
                ("days", J::Int(days)),
                ("count", J::Int(candidates.len() as i64)),
                (
                    "cards",
                    J::Arr(candidates.iter().map(|c| cand_json(c, None)).collect()),
                ),
            ]));
        }

        let (moved, git_warn) = with_brain_lock(&self.root, 5.0, || {
            let mut moved: Vec<(String, String, String, String, String)> = Vec::new();
            let mut snap_paths: Vec<String> = Vec::new();
            for item in &candidates {
                let src = self.root.join(&item.0);
                if !src.is_file() {
                    continue;
                }
                let dest = self
                    .root
                    .join("archive")
                    .join("decayed")
                    .join(format!("{}__{}.md", item.1, item.2));
                move_overwrite(&src, &dest)?;
                let dest_rel = rel_posix(&self.root, &dest);
                snap_paths.push(item.0.clone());
                snap_paths.push(dest_rel.clone());
                moved.push((
                    item.0.clone(),
                    item.1.clone(),
                    item.2.clone(),
                    item.3.clone(),
                    dest_rel,
                ));
            }
            self.sync_after_write()?;
            let warn = if !moved.is_empty() {
                self.git_snapshot(
                    &snap_paths,
                    &format!("brain(decay): archived {} cold card(s)", moved.len()),
                )
            } else {
                None
            };
            Ok((moved, warn))
        })?;

        let mut out = vec![
            ("dry_run", J::Bool(false)),
            ("days", J::Int(days)),
            ("count", J::Int(moved.len() as i64)),
            (
                "cards",
                J::Arr(
                    moved
                        .iter()
                        .map(|m| {
                            cand_json(
                                &(m.0.clone(), m.1.clone(), m.2.clone(), m.3.clone()),
                                Some(m.4.clone()),
                            )
                        })
                        .collect(),
                ),
            ),
        ];
        if let Some(w) = git_warn {
            out.push(("warnings", J::Arr(vec![J::Str(w)])));
        }
        Ok(J::obj(out))
    }
}

/// Extract a project folder basename from an AGY SessionStart JSON payload.
fn detect_agy_project(stdin_json: &str) -> Option<String> {
    let payload: serde_json::Value = serde_json::from_str(stdin_json.trim()).ok()?;
    let mut cands: Vec<String> = Vec::new();
    if let Some(ws) = payload.get("workspacePaths").and_then(|v| v.as_array()) {
        for item in ws {
            if let Some(s) = item.as_str() {
                if !s.is_empty() {
                    cands.push(s.to_string());
                }
            }
        }
    }
    if let Some(cwd) = payload.get("cwd").and_then(|v| v.as_str()) {
        if !cwd.is_empty() {
            cands.push(cwd.to_string());
        }
    }
    let local_user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default()
        .to_lowercase();
    for raw in cands {
        let name = raw
            .trim()
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .trim();
        let lower = name.to_lowercase();
        if !name.is_empty()
            && !matches!(lower.as_str(), "scratch" | "home" | "workspace" | "users")
            && (local_user.is_empty() || lower != local_user)
        {
            return Some(name.to_string());
        }
    }
    None
}

/// Render a compact plain-text brief from `brief()` JSON output for SessionStart hooks.
fn format_brief_text(data: &J) -> String {
    fn get_str<'a>(obj: &'a J, k: &str) -> &'a str {
        obj.get(k).and_then(|v| v.as_str()).unwrap_or("")
    }
    let get_int = |obj: &J, k: &str| match obj.get(k) {
        Some(J::Int(i)) => *i,
        _ => 0,
    };
    let proj_cards = get_int(data, "project_cards");
    if proj_cards == 0 {
        return String::new();
    }
    let project = get_str(data, "project");
    let total_cards = get_int(data, "total_active_cards");
    let total_stale = get_int(data, "total_stale_count");
    let stale_scope = get_str(data, "stale_scope");
    let mut lines: Vec<String> = vec![format!(
        "[MemCore] project={} ({} card(s) / {} total, {} stale global).",
        project, proj_cards, total_cards, total_stale
    )];
    if let Some(J::Arr(cards)) = data.get("top_cards") {
        for c in cards.iter().take(5) {
            let slug = get_str(c, "slug");
            let ctype = get_str(c, "type");
            let title = get_str(c, "title");
            let wtu = get_str(c, "when_to_use");
            if wtu.is_empty() {
                lines.push(format!("- `{}` [{}] {}", slug, ctype, title));
            } else {
                lines.push(format!("- `{}` [{}] {} — when: {}", slug, ctype, title, wtu));
            }
        }
    }
    if stale_scope == "project" {
        if let Some(J::Arr(items)) = data.get("stale") {
            let slugs: Vec<String> = items
                .iter()
                .take(4)
                .map(|s| get_str(s, "slug"))
                .filter(|s| !s.is_empty())
                .map(|s| format!("`{}`", s))
                .collect();
            if !slugs.is_empty() {
                lines.push(format!(
                    "- [STALE:project '{}'] {} — verify source before trusting.",
                    project,
                    slugs.join(", ")
                ));
            }
        }
    }
    lines.push("Use `brain_read(project=..., query=..., slug=..., compact=true)` for details; `brain_save` only for verified durable facts/decisions/lessons/preferences.".to_string());
    lines.join("\n")
}
