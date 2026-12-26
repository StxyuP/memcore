//! Port of the v4 Python test suite + incremental-index, lock and MCP parity tests.

use memcore::frontmatter::{parse_card, render_card, Card};
use memcore::gate::{claim_hash, normalize_project, normalize_slug, validate_admission};
use memcore::json::J;
use memcore::mcp;
use memcore::store::{find_git, with_brain_lock, BrainStore};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

fn tmp_root(name: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("memcore-tests")
        .join(name);
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    base.join("brain")
}

fn jget<'a>(j: &'a J, key: &str) -> &'a J {
    j.get(key).unwrap_or_else(|| panic!("missing key {}", key))
}

fn jstr(j: &J, key: &str) -> String {
    jget(j, key).as_str().unwrap().to_string()
}

fn jint(j: &J, key: &str) -> i64 {
    match jget(j, key) {
        J::Int(i) => *i,
        other => panic!("expected int, got {:?}", other),
    }
}

fn jbool(j: &J, key: &str) -> bool {
    match jget(j, key) {
        J::Bool(b) => *b,
        other => panic!("expected bool, got {:?}", other),
    }
}

fn jarr<'a>(j: &'a J, key: &str) -> &'a Vec<J> {
    match jget(j, key) {
        J::Arr(v) => v,
        other => panic!("expected array, got {:?}", other),
    }
}

#[test]
fn admission_rejects_worklog_and_missing_when() {
    let st = BrainStore::new(Some(tmp_root("admission")));
    let e = st
        .save(
            "demo-app",
            "round-23-log",
            "fact",
            "Demo Round 23: handler now has validators (commit 8b65da7 pushed).",
            "When editing demo-app",
            "",
        )
        .unwrap_err();
    assert!(e.contains("rejected worklog/commit summary"), "got: {e}");
    let e = st
        .save(
            "demo-app",
            "no-trigger",
            "lesson",
            "Always close SQLite connections before cleanup on Windows.",
            "",
            "",
        )
        .unwrap_err();
    assert!(e.contains("when_to_use is required"), "got: {e}");
}

#[test]
fn upsert_by_slug_and_thai_trigram_search() {
    let st = BrainStore::new(Some(tmp_root("upsert")));
    let r1 = st
        .save(
            "demo-docs",
            "heading-style",
            "preference",
            "มาตรฐานการเขียนหัวข้อเอกสารต้องสั้นกระชับและตรงประเด็น",
            "เมื่อเขียนหัวข้อเอกสารในโปรเจกต์ demo-docs",
            "",
        )
        .unwrap();
    assert_eq!(jstr(&r1, "action"), "created");
    let r2 = st
        .save(
            "demo-docs",
            "heading-style",
            "preference",
            "มาตรฐานการเขียนหัวข้อเอกสารต้องสั้นกระชับและหลีกเลี่ยงศัพท์ฟุ่มเฟือย",
            "เมื่อเขียนหัวข้อเอกสารในโปรเจกต์ demo-docs",
            "",
        )
        .unwrap();
    assert_eq!(jstr(&r2, "action"), "updated");
    assert_eq!(st.iter_cards().len(), 1);

    let hits = st.read(Some("demo-docs"), Some("หัวข้อ"), None, 8).unwrap();
    assert_eq!(jint(&hits, "count"), 1);
    let results = jarr(&hits, "results");
    assert_eq!(jstr(&results[0], "slug"), "heading-style");
}

#[test]
fn forget_archives_and_tombstone_vetoes_relearn() {
    let root = tmp_root("forget");
    let st = BrainStore::new(Some(root.clone()));
    let body = "Never hardcode delegation model in runner config; inherit active session model.";
    st.save("core", "delegate-rule", "rule", body, "When configuring task delegation", "")
        .unwrap();
    let out = st.forget("core", "delegate-rule", "obsolete test").unwrap();
    assert_eq!(jstr(&out, "action"), "forgotten");
    let archived = root.join(jstr(&out, "archived_to"));
    assert!(archived.is_file());
    assert_eq!(st.iter_cards().len(), 0);

    let e = st
        .save("core", "delegate-rule-again", "rule", body, "When configuring task delegation", "")
        .unwrap_err();
    assert!(e.contains("rejected by tombstone veto"), "got: {e}");
}

#[test]
fn source_file_sha256_staleness_and_rebuild_idempotency() {
    let root = tmp_root("stale");
    let st = BrainStore::new(Some(root.clone()));
    let src = root.parent().unwrap().join("sample.py");
    fs::write(&src, "VALUE = 1\n").unwrap();

    st.save(
        "memcore",
        "sample-fact",
        "fact",
        "sample.py defines VALUE = 1 as the baseline constant.",
        "When reading sample.py constants",
        src.to_str().unwrap(),
    )
    .unwrap();
    let before = st.read(Some("memcore"), None, Some("sample-fact"), 8).unwrap();
    assert!(!jbool(&before, "stale"));

    fs::write(&src, "VALUE = 2\n").unwrap();
    let after = st.read(Some("memcore"), None, Some("sample-fact"), 8).unwrap();
    assert!(jbool(&after, "stale"));

    fs::remove_file(root.join(".memcore").join("index.db")).unwrap();
    let (cards, _scopes) = st.rebuild().unwrap();
    assert_eq!(cards, 1);
    let idx = st.read(Some("memcore"), None, None, 8).unwrap();
    assert!(jstr(&idx, "index").contains("sample-fact"));
}

#[test]
fn source_sha_cache_reuses_hash_until_stat_changes() {
    let root = tmp_root("shacache");
    let st = BrainStore::new(Some(root.clone()));
    let src = root.parent().unwrap().join("cached_source.py");
    fs::write(&src, "VALUE = 1\n").unwrap();

    st.save(
        "memcore",
        "cached-sha",
        "fact",
        "cached_source.py holds VALUE = 1 for the cache test.",
        "When checking the source sha cache",
        src.to_str().unwrap(),
    )
    .unwrap();
    let before = st.read(Some("memcore"), None, Some("cached-sha"), 8).unwrap();
    assert!(!jbool(&before, "stale"));

    let key = src.to_string_lossy().to_string();
    let meta = fs::metadata(&src).unwrap();
    let first = memcore::index::get_source_sha(&root, &key, meta.len() as i64, memcore::index::mtime_ns(&meta))
        .expect("read populates the source_hashes cache");

    fs::write(&src, "VALUE = 2\n").unwrap();
    let after = st.read(Some("memcore"), None, Some("cached-sha"), 8).unwrap();
    assert!(jbool(&after, "stale"));
    let meta2 = fs::metadata(&src).unwrap();
    let second = memcore::index::get_source_sha(&root, &key, meta2.len() as i64, memcore::index::mtime_ns(&meta2))
        .expect("changed stat refreshes the cache row");
    assert_ne!(first, second);
}

#[test]
fn mcp_exposes_exactly_three_tools() {
    let st = BrainStore::new(Some(tmp_root("mcp")));
    let msg: serde_json::Value =
        serde_json::from_str(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).unwrap();
    let resp = mcp::handle_request(&st, &msg).unwrap();
    let tools = jarr(jget(&resp, "result"), "tools");
    let names: Vec<String> = tools.iter().map(|t| jstr(t, "name")).collect();
    assert_eq!(names, vec!["brain_read", "brain_save", "brain_forget"]);

    let save_msg: serde_json::Value = serde_json::from_str(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"brain_save","arguments":{"project":"core","slug":"machine-spec","type":"fact","content":"Workstation with 4-core CPU and 8GB RAM.","when_to_use":"When sizing local models or memory-heavy tools"}}}"#,
    )
    .unwrap();
    let resp = mcp::handle_request(&st, &save_msg).unwrap();
    let content = jarr(jget(&resp, "result"), "content");
    let text = jstr(&content[0], "text");
    assert!(text.contains("\"action\": \"created\""), "got: {text}");
}

#[test]
fn auto_rebuild_on_external_obsidian_edit() {
    let root = tmp_root("obsidian");
    let st = BrainStore::new(Some(root.clone()));
    st.save(
        "core",
        "obsidian-note",
        "fact",
        "Initial note content before manual Obsidian edit.",
        "When testing external edits",
        "",
    )
    .unwrap();
    let md_path = root.join("core").join("obsidian-note.md");
    let text = fs::read_to_string(&md_path)
        .unwrap()
        .replace("Initial note", "Edited in Obsidian");
    fs::write(&md_path, text).unwrap();

    let hits = st.read(None, Some("Obsidian"), None, 8).unwrap();
    assert_eq!(jint(&hits, "count"), 1);
    assert!(jstr(&jarr(&hits, "results")[0], "content").contains("Edited in Obsidian"));

    fs::remove_file(&md_path).unwrap();
    let after = st.read(None, Some("Obsidian"), None, 8).unwrap();
    assert_eq!(jint(&after, "count"), 0);
}

#[test]
fn decay_archives_old_zero_recall_and_protects_core() {
    let root = tmp_root("decay");
    let st = BrainStore::new(Some(root.clone()));
    st.save(
        "demo-app",
        "old-unused",
        "fact",
        "Old project note that was never recalled once.",
        "When checking legacy notes",
        "",
    )
    .unwrap();
    st.save(
        "core",
        "standing-core-rule",
        "rule",
        "Standing core rule must never be archived by decay.",
        "Always active",
        "",
    )
    .unwrap();
    for rel in [
        "projects/demo-app/old-unused.md",
        "core/standing-core-rule.md",
    ] {
        let p = root.join(rel);
        let text = fs::read_to_string(&p).unwrap();
        fs::write(&p, text.replace("updated_at: \"2026-", "updated_at: \"2020-")).unwrap();
    }

    let dry = st.decay(60, true, false).unwrap();
    assert_eq!(jint(&dry, "count"), 1);
    assert_eq!(jstr(&jarr(&dry, "cards")[0], "slug"), "old-unused");

    let real = st.decay(60, false, true).unwrap();
    assert_eq!(jint(&real, "count"), 1);
    assert!(root
        .join("archive")
        .join("decayed")
        .join("demo-app__old-unused.md")
        .is_file());
    assert!(root.join("core").join("standing-core-rule.md").is_file());
}

#[test]
/// Verify decay refuses destructive runs when recall telemetry is empty, unless force=true.
fn decay_refuses_without_recall_telemetry() {
    let root = tmp_root("decayguard");
    let st = BrainStore::new(Some(root.clone()));
    st.save(
        "demo-app",
        "cold-card",
        "fact",
        "Card stored before index.db wipe.",
        "When testing decay safety",
        "",
    )
    .unwrap();
    let p = root.join("projects/demo-app/cold-card.md");
    let text = fs::read_to_string(&p).unwrap();
    fs::write(&p, text.replace("updated_at: \"2026-", "updated_at: \"2020-")).unwrap();
    let err = st.decay(60, false, false).unwrap_err();
    assert!(err.contains("decay refused"), "got: {err}");
    assert!(p.is_file());
}

#[test]
/// Verify legacy .memcore/tombstones.jsonl migrates to tracked archive/tombstones.jsonl.
fn tombstones_migrate_out_of_ephemeral_dir() {
    let root = tmp_root("tombmigrate");
    let legacy = root.join(".memcore").join("tombstones.jsonl");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    let body = "Claim that must stay vetoed after rebuilding index.";
    let h = claim_hash(body);
    fs::write(
        &legacy,
        format!(
            "{{\"claim_hash\": \"{}\", \"slug\": \"old\", \"reason\": \"test\", \"forgotten_at\": \"2026-01-01T00:00:00+00:00\"}}\n",
            h
        ),
    )
    .unwrap();
    let st = BrainStore::new(Some(root.clone()));
    st.ensure_layout().unwrap();
    assert!(!legacy.exists());
    assert!(root.join("archive").join("tombstones.jsonl").is_file());
    fs::remove_dir_all(root.join(".memcore")).unwrap();
    let err = st
        .save("core", "reborn", "rule", body, "When checking veto survival", "")
        .unwrap_err();
    assert!(err.contains("tombstone veto"), "got: {err}");
}

#[test]
/// Verify bm25 weights prioritize when_to_use matches and mixed short/long queries succeed.
fn search_ranks_when_to_use_and_handles_short_terms() {
    let root = tmp_root("searchrank");
    let st = BrainStore::new(Some(root));
    st.save(
        "demo",
        "body-only",
        "fact",
        "alpha beta gamma delta guide for general notes and v5 flag",
        "Unrelated trigger for general lookup",
        "",
    )
    .unwrap();
    st.save(
        "demo",
        "wtu-match",
        "lesson",
        "Check config precedence before changing defaults.",
        "When debugging alpha settings in demo",
        "",
    )
    .unwrap();
    let hits = st.read(Some("demo"), Some("alpha"), None, 8).unwrap();
    let results = jarr(&hits, "results");
    assert_eq!(jstr(&results[0], "slug"), "wtu-match");

    let mixed = st.read(Some("demo"), Some("alpha v5"), None, 8).unwrap();
    assert_eq!(jint(&mixed, "count"), 1);
    assert_eq!(jstr(&jarr(&mixed, "results")[0], "slug"), "body-only");
}

#[test]
/// Verify YAML folded and literal blocks plus doubled single quotes parse cleanly.
fn frontmatter_parses_yaml_block_scalars_and_single_quotes() {
    let raw = "---\nslug: 'o''reilly-note'\ntype: \"lesson\"\nproject: \"core\"\nwhen_to_use: >-\n  When editing\n  Obsidian frontmatter\nsource_file: \"\"\nsource_sha256: \"\"\nupdated_at: \"2026-12-26\"\ntags: [core, lesson]\n---\n\nBody line here.\n";
    let card = parse_card(raw, "fallback", "core");
    assert_eq!(card.slug, "o'reilly-note");
    assert_eq!(card.when_to_use, "When editing Obsidian frontmatter");
    assert_eq!(card.tags, vec!["core", "lesson"]);
}

#[test]
fn auto_git_snapshot_preserves_version_history() {
    let root = tmp_root("git");
    let st = BrainStore::new(Some(root.clone()));
    st.ensure_layout().unwrap();
    let Some(git) = find_git() else {
        eprintln!("SKIP: no usable git binary found");
        return;
    };
    let run = |args: &[&str]| {
        let status = Command::new(&git)
            .arg("-C")
            .arg(&root)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", args);
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);

    st.save(
        "demo-app",
        "api-rule",
        "decision",
        "Version 1: use REST JSON endpoints for all client calls.",
        "When designing demo-app APIs",
        "",
    )
    .unwrap();
    st.save(
        "demo-app",
        "api-rule",
        "decision",
        "Version 2: use stdio JSON-RPC for local agent calls.",
        "When designing demo-app APIs",
        "",
    )
    .unwrap();
    let out = Command::new(&git)
        .arg("-C")
        .arg(&root)
        .args(["log", "--oneline"])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "log: {log}");
    assert!(lines[0].contains("brain(updated): projects/demo-app/api-rule.md"));
    assert!(lines[1].contains("brain(created): projects/demo-app/api-rule.md"));
}

#[test]
fn incremental_sync_only_reindexes_changed_files() {
    let root = tmp_root("incremental");
    let st = BrainStore::new(Some(root.clone()));
    for i in 0..3 {
        st.save(
            "inc",
            &format!("card-{}", i),
            "fact",
            &format!("Incremental card number {} with unique body token-{}.", i, i),
            "When testing incremental sync",
            "",
        )
        .unwrap();
    }
    // Nothing changed on disk -> zero files re-parsed.
    assert_eq!(st.sync().unwrap(), 0);

    // Touch one card's content -> exactly one file re-parsed.
    let one = root.join("projects").join("inc").join("card-1.md");
    let text = fs::read_to_string(&one).unwrap().replace("unique body", "EDITED body");
    fs::write(&one, text).unwrap();
    assert_eq!(st.sync().unwrap(), 1);

    let hits = st.read(Some("inc"), Some("EDITED"), None, 8).unwrap();
    assert_eq!(jint(&hits, "count"), 1);

    // Deleting a file drops it from the index on the next sync.
    fs::remove_file(root.join("projects").join("inc").join("card-2.md")).unwrap();
    assert_eq!(st.sync().unwrap(), 0);
    let hits = st.read(Some("inc"), Some("token-2"), None, 8).unwrap();
    assert_eq!(jint(&hits, "count"), 0);
    assert_eq!(st.iter_cards().len(), 2);
}

#[test]
fn stale_python_lockfile_does_not_block_rust_writes() {
    let root = tmp_root("stalelock");
    let st = BrainStore::new(Some(root.clone()));
    st.ensure_layout().unwrap();
    // A leftover O_EXCL lock file from a crashed Python writer used to brick
    // every later save (5s timeout, forever). The Rust engine uses an OS lock,
    // so a plain leftover file must be harmless.
    fs::write(root.join(".memcore").join(".write.lock"), "99999\n").unwrap();
    let t0 = Instant::now();
    st.save(
        "core",
        "after-stale-lock",
        "fact",
        "Saving must succeed even when a stale lock file exists on disk.",
        "When testing lock recovery",
        "",
    )
    .unwrap();
    assert!(t0.elapsed().as_secs_f64() < 2.0);
}

#[test]
fn held_os_lock_times_out_then_releases() {
    let root = tmp_root("lockheld");
    let st = BrainStore::new(Some(root.clone()));
    st.ensure_layout().unwrap();
    let lock_path = root.join(".memcore").join(".write.lock");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    let mut held = fd_lock::RwLock::new(file);
    let guard = held.write().unwrap();

    let err = with_brain_lock(&root, 0.2, || Ok(())).unwrap_err();
    assert!(err.contains("could not acquire brain lock"), "got: {err}");
    drop(guard);
    with_brain_lock(&root, 1.0, || Ok(())).unwrap();
}

#[test]
fn frontmatter_render_parse_roundtrip_and_gate_helpers() {
    let card = Card {
        slug: "demo-card".into(),
        scope: "projects/demo".into(),
        ctype: "decision".into(),
        project: "demo".into(),
        when_to_use: "When testing \"quotes\" and ไทย".into(),
        content: "# Title line\nBody with `code` and ไทย".into(),
        source_file: "C:\\tmp\\a.py".into(),
        source_sha256: "abc123".into(),
        updated_at: "2026-12-16".into(),
        tags: vec![],
        supersedes: String::new(),
        superseded_by: String::new(),
        related: vec![],
        legacy_id: String::new(),
    };
    let rendered = render_card(&card);
    assert!(rendered.contains("tags:\n  - decision\n  - demo\n  - memcore"));
    let parsed = parse_card(&rendered, "file-stem", "projects/demo");
    assert_eq!(parsed.slug, "demo-card");
    assert_eq!(parsed.ctype, "decision");
    assert_eq!(parsed.project, "demo");
    assert_eq!(parsed.when_to_use, card.when_to_use);
    assert_eq!(parsed.content, card.content);
    assert_eq!(parsed.title(), "Title line");
    assert_eq!(render_card(&parsed), rendered);

    assert_eq!(normalize_slug("--Hello World--").unwrap(), "hello-world");
    assert!(normalize_slug("a").is_err());
    assert_eq!(normalize_project(None), "core");
    assert_eq!(normalize_project(Some(" My Project ")), "my-project");
    assert_eq!(claim_hash("  Hello   World "), claim_hash("hello world"));

    let tmp = root_tmp("gate");
    let err = validate_admission("diary", "some long enough content", "when needed", &tmp).unwrap_err();
    assert!(err.contains("type must be one of"), "got: {err}");
    let ok = validate_admission("fact", "  some long enough content  ", "when needed", &tmp).unwrap();
    assert_eq!(ok.0, "fact");
    assert_eq!(ok.1, "some long enough content");
}

#[test]
/// Verify brief() returns compact project-scoped counts and stale alerts.
fn brief_is_compact_and_flags_stale_source() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("memcore-tests")
        .join("brief");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("tracked.txt");
    fs::write(&src, "v1\n").unwrap();

    let st = BrainStore::new(Some(dir.join("brain")));
    st.save(
        "demo-proj",
        "demo-decision",
        "decision",
        "Keep session brief under one kilobyte for fast startup.",
        "When starting a session in demo-proj",
        &src.to_string_lossy(),
    )
    .unwrap();
    st.save(
        "other-proj",
        "other-fact",
        "fact",
        "Unrelated project card must not inflate demo-proj top_cards.",
        "When working on other-proj",
        "",
    )
    .unwrap();

    fs::write(&src, "v2\n").unwrap();
    let j = st.brief(Some("demo-proj"), 5).unwrap();
    let rendered = memcore::json::py_pretty(&j);
    assert!(rendered.len() < 1500, "brief too large: {}", rendered.len());
    assert!(rendered.contains("\"project\": \"demo-proj\""), "{rendered}");
    assert!(rendered.contains("\"project_cards\": 1"), "{rendered}");
    assert!(rendered.contains("\"total_active_cards\": 2"), "{rendered}");
    assert!(rendered.contains("\"total_stale_count\": 1"), "{rendered}");
    assert!(rendered.contains("\"stale_scope\": \"project\""), "{rendered}");
    assert!(rendered.contains("demo-decision"), "{rendered}");
    assert!(!rendered.contains("other-fact"), "{rendered}");
}

#[test]
/// Verify save_with_supersede archives the replaced card and surfaces similar_existing hints.
fn save_supersedes_and_surfaces_similar_cards() {
    let root = tmp_root("supersede");
    let st = BrainStore::new(Some(root.clone()));
    st.save(
        "demo-app",
        "api-transport-rest",
        "decision",
        "Use REST JSON endpoints for local client calls.",
        "When designing demo-app transport",
        "",
    )
    .unwrap();
    let dup = st
        .save(
            "demo-app",
            "api-transport-note",
            "decision",
            "Local client calls can use stdio transport instead.",
            "When reviewing demo-app transport",
            "",
        )
        .unwrap();
    assert!(!jarr(&dup, "similar_existing").is_empty());

    let rep = st
        .save_with_supersede(
            "demo-app",
            "api-transport-rpc",
            "decision",
            "Standardize on stdio JSON-RPC for all local client calls.",
            "When designing demo-app transport",
            "",
            "api-transport-rest",
        )
        .unwrap();
    assert_eq!(
        jstr(&rep, "superseded"),
        "archive/superseded/demo-app__api-transport-rest.md"
    );
    assert!(root
        .join("archive/superseded/demo-app__api-transport-rest.md")
        .is_file());
    assert!(!root.join("projects/demo-app/api-transport-rest.md").exists());

    let new_raw = fs::read_to_string(root.join("projects/demo-app/api-transport-rpc.md")).unwrap();
    assert!(
        new_raw.contains("supersedes: \"[[archive/superseded/demo-app__api-transport-rest|api-transport-rest]]\""),
        "new card missing supersedes link: {new_raw}"
    );
    let old_raw =
        fs::read_to_string(root.join("archive/superseded/demo-app__api-transport-rest.md"))
            .unwrap();
    assert!(
        old_raw.contains("superseded_by: \"[[projects/demo-app/api-transport-rpc|api-transport-rpc]]\""),
        "archived card missing superseded_by backlink: {old_raw}"
    );
}

#[test]
/// Verify curated related wikilinks, backlinks on read, missing-target warnings, and update preservation.
fn related_wikilinks_backlinks_and_update_preserves_lineage() {
    let root = tmp_root("wikilinks");
    let st = BrainStore::new(Some(root.clone()));
    st.save(
        "core",
        "global-rule",
        "rule",
        "Prefer plain Markdown files with auditable frontmatter.",
        "When designing storage formats",
        "",
    )
    .unwrap();
    st.save(
        "demo-app",
        "auth-policy",
        "decision",
        "Use short-lived access tokens signed with Ed25519.",
        "When touching authentication",
        "",
    )
    .unwrap();

    let created = st
        .save_with_links(
            "demo-app",
            "token-ttl",
            "decision",
            "Set access token TTL to 15 minutes with refresh rotation.",
            "When configuring JWT expiry",
            "",
            "",
            &[
                "core/global-rule".into(),
                "auth-policy".into(),
                "missing-card".into(),
            ],
        )
        .unwrap();
    let warns = jarr(&created, "warnings");
    assert!(
        warns
            .iter()
            .any(|w| w.as_str().unwrap_or("").contains("related target not found")),
        "expected missing related warning, got: {:?}",
        warns
    );
    let rels = jarr(&created, "related");
    assert_eq!(rels.len(), 2);

    let read_target = st.read(Some("demo-app"), None, Some("auth-policy"), 8).unwrap();
    let backlinks = jarr(&read_target, "backlinks");
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backlinks[0].as_str().unwrap(), "projects/demo-app/token-ttl.md");

    // Updating the card without passing related must preserve existing links.
    st.save(
        "demo-app",
        "token-ttl",
        "decision",
        "Set access token TTL to 10 minutes with strict refresh rotation.",
        "When configuring JWT expiry",
        "",
    )
    .unwrap();
    let updated_card = st.read(Some("demo-app"), None, Some("token-ttl"), 8).unwrap();
    assert_eq!(jarr(&updated_card, "related").len(), 2);
}

#[test]
/// Verify superseding a card rewrites incoming related links on other active cards.
fn supersede_rewrites_incoming_related_links() {
    let root = tmp_root("rewrite-links");
    let st = BrainStore::new(Some(root.clone()));
    st.save(
        "demo-app",
        "search-v1",
        "decision",
        "Use naive keyword matching for local search.",
        "When choosing search engine",
        "",
    )
    .unwrap();
    st.save_with_links(
        "demo-app",
        "session-hook",
        "decision",
        "Call search-v1 during SessionStart brief.",
        "When wiring hooks",
        "",
        "",
        &["search-v1".into()],
    )
    .unwrap();

    let rep = st
        .save_with_supersede(
            "demo-app",
            "search-v2",
            "decision",
            "Use FTS5 trigram search for Thai and English queries.",
            "When choosing search engine",
            "",
            "search-v1",
        )
        .unwrap();
    let updated = jarr(&rep, "updated_links");
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].as_str().unwrap(), "projects/demo-app/session-hook.md");

    let hook_raw = fs::read_to_string(root.join("projects/demo-app/session-hook.md")).unwrap();
    assert!(
        hook_raw.contains("[[archive/superseded/demo-app__search-v1|search-v1]]"),
        "expected rewritten archived link, got: {hook_raw}"
    );
    assert!(
        !hook_raw.contains("[[projects/demo-app/search-v1|"),
        "dangling link survived rewrite: {hook_raw}"
    );
}

#[test]
/// Verify compact search returns trimmed snippets without full content and index exposes lessons_count.
fn compact_search_and_lessons_count() {
    let st = BrainStore::new(Some(tmp_root("compact")));
    let long_body = format!(
        "{} NEEDLE_TOKEN {}",
        "prefix ".repeat(40),
        "suffix ".repeat(40)
    );
    st.save(
        "demo-app",
        "long-card",
        "fact",
        &long_body,
        "When testing compact snippets",
        "",
    )
    .unwrap();
    st.save(
        "lessons",
        "shared-lesson",
        "lesson",
        "Always check lock behavior on Windows.",
        "When touching file locks",
        "",
    )
    .unwrap();

    let hits = st
        .read_opts(Some("demo-app"), Some("NEEDLE_TOKEN"), None, 8, true)
        .unwrap();
    assert!(jbool(&hits, "compact"));
    let first = &jarr(&hits, "results")[0];
    assert!(first.get("content").is_none());
    let snip = jstr(first, "snippet");
    assert!(snip.contains("NEEDLE_TOKEN"), "got: {snip}");
    assert!(snip.chars().count() <= 184, "too long: {}", snip.chars().count());

    let idx = st.read(Some("demo-app"), None, None, 8).unwrap();
    assert_eq!(jint(&idx, "lessons_count"), 1);
}

#[test]
/// Verify save emits warnings instead of staying silent when source_file does not exist.
fn save_warns_on_missing_source_file() {
    let st = BrainStore::new(Some(tmp_root("missingsrc")));
    let out = st
        .save(
            "demo-app",
            "ghost-src",
            "fact",
            "Card pointing at a source file that does not exist.",
            "When testing missing source warning",
            "C:\\does-not-exist\\missing.rs",
        )
        .unwrap();
    let warns = jarr(&out, "warnings");
    assert!(warns.iter().any(|w| w.as_str().unwrap_or("").contains("source_file does not exist")));
}

#[test]
/// Verify brief_agy detects workspace basename from stdin JSON and emits AGY injectSteps.
fn brief_agy_detects_project_and_formats_inject_steps() {
    let st = BrainStore::new(Some(tmp_root("briefagy")));
    st.save(
        "demo-proj",
        "native-hook",
        "decision",
        "Run brief directly from the native Rust binary.",
        "When starting an AGY session",
        "",
    )
    .unwrap();
    let payload = r#"{"workspacePaths":["C:\\Users\\demo\\Workspace\\demo-proj"]}"#;
    let out = st.brief_agy(None, 5, payload).unwrap();
    let steps = jarr(&out, "injectSteps");
    assert_eq!(steps.len(), 1);
    let msg = jstr(jget(&steps[0], "systemMessage"), "systemMessage");
    assert!(msg.contains("project=demo-proj"), "{msg}");
    assert!(msg.contains("native-hook"), "{msg}");

    let empty = st.brief_agy(Some("unknown-proj"), 5, "{}").unwrap();
    assert_eq!(memcore::json::py_compact(&empty), "{}");
}

fn root_tmp(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("memcore-tests")
        .join(name);
    fs::create_dir_all(&dir).unwrap();
    dir.join("tombstones.jsonl")
}
