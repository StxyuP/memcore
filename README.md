<div align="center">

<img src="assets/hero.svg" alt="MemCore — A Personal Brain in plain Markdown" width="100%" />

<h1>MemCore</h1>

<p><strong>A Personal Brain for AI agents — plain Markdown + Git as source of truth, a disposable SQLite FTS5 trigram index, and a 3-tool MCP server in one 3.91 MB Rust binary.</strong></p>

<p>
  <img alt="Language" src="https://img.shields.io/badge/Rust-2021-orange?style=flat-square&logo=rust" />
  <img alt="Version" src="https://img.shields.io/badge/version-4.3.1-22d3ee?style=flat-square" />
  <img alt="Binary" src="https://img.shields.io/badge/release_binary-3.91_MB-6366f1?style=flat-square" />
  <img alt="MCP" src="https://img.shields.io/badge/MCP-3_tools-10b981?style=flat-square" />
  <img alt="Tests" src="https://img.shields.io/badge/tests-24%2F24_passing-22c55e?style=flat-square" />
  <img alt="License" src="https://img.shields.io/badge/license-MIT-64748b?style=flat-square" />
</p>

<table>
  <tr>
    <td><a href="#in-action">In Action</a></td>
    <td><a href="#why-memcore">Why MemCore</a></td>
    <td><a href="#comparison">Comparison</a></td>
    <td><a href="#features">Features</a></td>
    <td><a href="#quick-start">Quick Start</a></td>
    <td><a href="#mcp-surface">MCP &amp; CLI</a></td>
  </tr>
</table>

</div>

<br/>

<a id="in-action"></a>
## In Action

<p align="center">
  <a href="assets/demo.gif"><img src="assets/demo.gif" width="100%" alt="MemCore v4.3 workflow: new chat forgets, AI saves decision to Markdown, browse in Obsidian Table and Graph, new chat recalls it automatically" /></a>
  <br/>
  <sub>Finish a task → AI saves it as plain Markdown → browse in Obsidian → the next chat remembers automatically.</sub>
</p>

<p align="center">
  <a href="assets/showcase-wikilinks.svg"><img src="assets/showcase-wikilinks.svg" width="100%" alt="Two-way supersedes and superseded_by wikilinks with automatic rewrite of sibling related links and zero ghost nodes" /></a>
  <br/>
  <sub><b>Two-way wikilink lineage:</b> replacing a note archives the old one, links both directions, and rewrites sibling references — zero ghost nodes in Obsidian Graph View.</sub>
</p>

<p align="center">
  <a href="assets/showcase-drift.svg"><img src="assets/showcase-drift.svg" width="100%" alt="SHA-256 source drift detection flags outdated memory on memcore brief in 114.6 ms" /></a>
  <br/>
  <sub><b>Code-aware drift alerts:</b> when a tracked source file changes, <code>memcore brief</code> flags the outdated note before the AI trusts it.</sub>
</p>

<p align="center">
  <a href="assets/showcase-disposable.svg"><img src="assets/showcase-disposable.svg" width="100%" alt="Edit in Obsidian, delete .memcore, rebuild in 132.3 ms, recall in 71.1 ms" /></a>
  <br/>
  <sub><b>Disposable index &amp; human control:</b> edit any card in Obsidian, wipe <code>.memcore/</code> completely, and rebuild everything from Markdown + Git.</sub>
</p>

> Try the self-documenting vault yourself in Obsidian: [`examples/demo-vault/`](examples/demo-vault/README.md) (`powershell -ExecutionPolicy Bypass -File .\examples\demo-vault\run_demo.ps1`).

<a id="why-memcore"></a>
## Why MemCore

Most AI memory systems bury what your agent knows inside opaque databases that silently rot, bloat, and contradict themselves over time. When a rule changes, you cannot open the file and fix it. When a vector store drifts, you cannot `git diff` it.

**MemCore flips the axis:**

- **Files outlive databases.** Every memory is a readable Markdown card with YAML frontmatter. Open it in Obsidian, VS Code, or any terminal. Edit, rename, or delete it — your edits *are* the truth.
- **Indexes are genuinely disposable.** `.memcore/` holds only derived caches (`index.db` and compact TOCs). Delete `.memcore/` anytime and MemCore rebuilds it transparently, while forgotten-claim vetoes survive in Git-tracked `archive/tombstones.jsonl`.
- **Memory is selective, not a diary.** A noisy brain poisons every turn. MemCore blocks commit/worklog spam, demands a trigger (`when_to_use`), flags near-duplicates on save, and archives superseded cards cleanly.
- **Zero runtime, zero daemon.** One stripped native binary (`3.91 MB`, bundled SQLite with FTS5) runs the CLI, MCP stdio server, and SessionStart hook directly. No Python, no Node, no virtualenv, no background service.

<a id="comparison"></a>
## MemCore vs. Typical Agent Memory Systems

| Dimension | MemCore | Opaque Vector / DB Memory |
|---|---|---|
| **Source of truth** | Plain Markdown + Git (Obsidian-native) | Binary/cloud DB requiring custom UIs |
| **Inspect & edit** | Open any `.md` file, `git diff`, revert | Query APIs or vendor dashboards |
| **Multilingual (incl. Thai)** | SQLite FTS5 `trigram` + `bm25` (zero model RAM) | Embedding models (disk/RAM/API cost) |
| **MCP context footprint** | **3 tools** (`brain_read`, `brain_save`, `brain_forget`) | Often 10–30 tool schemas injected every turn |
| **Noise control** | Built-in admission gate, tombstones, `supersedes`, `similar_existing` | Append-only piles that contradict themselves |
| **Code staleness** | SHA-256 `source_file` checks flag `[STALE]` on change/delete | No link to underlying source files |
| **Destructive-prune safety** | `decay` refuses to run on empty recall telemetry unless `--force` | Silent wipe if stats reset |
| **Runtime footprint** | Single `3.91 MB` Rust binary (zero daemon) | Python/Node server + vector DB process |

### Intentional Trade-Offs (Why No Vector / Embedding)

MemCore deliberately ships **without** vector search, embedding models, or a background server:

- **What you gain:** One `3.91 MB` binary, zero GPU/RAM overhead, zero API cost, predictable results you can debug in seconds, full Thai + English support via SQLite FTS5 `trigram`, and plain Markdown you can edit in Obsidian or `git diff`.
- **What you give up:** Lexical matching will miss pure synonym queries (for example, saving `"PASETO"` and searching `"login"`), the AI decides when to call `brain_save` rather than auto-extracting every chat message, and MemCore is built for solo local-first vaults (not multi-user cloud teams).

If you need fuzzy semantic recall, automatic conversation extraction, or team-scale cloud sync, pick a vector/graph memory service (e.g., Mem0, Zep, or Graphiti) instead.

<a id="features"></a>
## Features People Actually Keep

- **Compact 3-Tool MCP Footprint** — Only `brain_read`, `brain_save`, and `brain_forget` hit your prompt budget. Read full cards by `slug`, load a compact scope TOC (with `lessons_count`), or search with `compact: true` to return trimmed ~180-character snippets instead of full bodies.
- **Thai-Ready FTS5 Trigram Search** — Matches unspaced scripts like Thai out of the box with zero embedding weights. `bm25` explicitly weights `when_to_use` (`3.0`) above `title` (`1.5`), `content` (`1.0`), and `project` (`1.0`), with multi-term `AND` fallback for short queries under 3 characters.
- **Admission Gate + Conflict Control** — Rejects worklog/commit summaries, requires a `when_to_use` trigger, warns when `source_file` does not exist, surfaces `similar_existing` cards before duplicates pile up, and accepts `supersedes` to archive replaced knowledge to `archive/superseded/` without adding a tombstone.
- **Tracked Tombstones** — Forgotten claims write a hash to Git-tracked `archive/tombstones.jsonl` (not the gitignored cache), preventing agents from re-learning retired facts even after deleting `.memcore/` or cloning to a new machine.
- **Code-Aware Staleness** — Cards bound to a `source_file` store a cached SHA-256 fingerprint (keyed by path, size, and mtime) and flag `[STALE]` the moment the source changes or disappears.
- **Safe Lifecycle Maintenance** — `doctor` audits stale links, missing triggers, and zero-recall cards. `graduate` surfaces hot project cards ready for `core/` or reusable skills. `decay` archives cold zero-recall cards outside `core/` and refuses destructive runs when recall telemetry is absent unless `--force` is passed.
- **Crash-Safe Writes & Scoped Git Snapshots** — OS advisory file locks (auto-released if a writer crashes) plus temp-file rename prevent corrupted cards or bricked lockfiles. When the vault is a Git repo, snapshots stage *only* the files MemCore touched instead of sweeping unrelated drafts.
- **Zero-Python SessionStart Hooks** — `memcore brief --format agy` reads hook JSON from stdin and emits native `injectSteps` output with project card highlights and stale alerts straight from Rust.

<a id="quick-start"></a>
## Quick Start

### Option A: Download Prebuilt Binary (No Rust Required)

Grab the latest release from **[GitHub Releases](https://github.com/StxyuP/memcore/releases/latest)** (`memcore-v4.3.1-windows-x86_64.zip`, or Linux/macOS builds as published by the release workflow), extract `memcore.exe` / `memcore` onto your `PATH`, and run `memcore rebuild`.

### Option B: Build from Source

```powershell
git clone https://github.com/StxyuP/memcore.git && cd memcore && cargo install --path . && cargo test --release
```

Requires a Rust toolchain. `cargo install --path .` installs `memcore.exe` (or `memcore`) onto `~/.cargo/bin`.

### Wire into Any MCP Client

```json
{
  "memcore": {
    "command": "memcore",
    "args": ["mcp"]
  }
}
```

### Wire as a Native Antigravity SessionStart Hook (No Python)

```json
{
  "memcore-session-brief": {
    "SessionStart": [
      {
        "type": "command",
        "command": "bin/memcore.exe brief --limit 5 --format agy",
        "timeout": 10
      }
    ]
  }
}
```

<a id="mcp-surface"></a>
## MCP Surface & Everyday CLI

### MCP Tools (3 Total)

| Tool | Purpose | Key Options |
|---|---|---|
| `brain_read` | Index TOC, exact card lookup (with `backlinks`), or FTS5 search | `project?`, `query?`, `slug?`, `limit?`, `compact?` |
| `brain_save` | Gate-checked upsert with duplicate hints & 2-way wikilinks | `project`, `slug`, `type`, `content`, `when_to_use`, `source_file?`, `supersedes?`, `related?` |
| `brain_forget` | Archive card and record tracked tombstone | `project`, `slug`, `reason` |

### CLI Commands (9 Total)

```powershell
memcore read --project my-app                      # Load compact index (core + project + lessons_count)
memcore read --query "ภาษาไทย" --compact           # Thai/English trigram search with trimmed snippets
memcore save --project my-app --slug api-mode `
  --type decision --when "When editing API client" `
  --content "Use stdio JSON-RPC for local calls." `
  --supersedes old-api-mode                        # Upsert + archive superseded card cleanly
memcore forget --project my-app --slug old-note `
  --reason "No longer valid"                       # Archive + record veto in archive/tombstones.jsonl
memcore brief --project my-app --format agy        # Emit SessionStart injectSteps JSON directly
memcore doctor                                     # Audit stale links, missing triggers, zero-recall cards
memcore decay --days 60 --dry-run                  # Preview cold cards (live run guarded without telemetry)
memcore graduate --min-recalls 20                  # List high-recall cards ready for core/ or skills
memcore rebuild                                    # Force full rebuild of disposable .memcore/ index
memcore mcp                                        # Run the 3-tool stdio MCP server
```

Environment overrides: `MEMCORE_BRAIN_DIR` (vault root), `MEMCORE_GIT` (git binary for snapshots), `MEMCORE_AGY_DISABLE=1` (suppress SessionStart brief).

<a id="architecture"></a>
## Architecture

```mermaid
flowchart LR
    You["You (Obsidian · IDE · Git)"] <-->|Edit directly| Vault["Brain Vault (.md + YAML)"]
    Vault -.->|mtime+size diff, incremental| Index[".memcore/index.db (Disposable FTS5)"]
    Index -->|Compact TOC & Snippets| MCP["MemCore MCP (3 Tools)"]
    MCP <-->|brain_read · brain_save · brain_forget| Agents["AI Agents"]
    MCP -->|OS lock + atomic write| Vault
    MCP -->|Tracked veto hashes| Tomb["archive/tombstones.jsonl"]
```

### Vault Layout

```text
~/.memcore/brain/
├── core/                  # Standing identity, machine specs, cross-project rules
├── projects/<name>/       # Scoped decisions, conventions, and domain constraints
├── lessons/               # Cross-project gotchas and hard-won debugging insights
├── archive/
│   ├── tombstones.jsonl   # Git-tracked veto hashes (survive .memcore/ wipes)
│   ├── superseded/        # Replaced cards archived via supersedes
│   └── decayed/           # Cold zero-recall cards archived via decay
└── .memcore/              # Gitignored disposable cache (index.db, hidden TOCs)
```

### Card Format

```markdown
---
slug: "heading-style"
type: "preference"
project: "acme-docs"
when_to_use: "When writing section headings or executive summaries for acme-docs"
source_file: ""
source_sha256: ""
updated_at: "2026-12-26"
tags:
  - acme-docs
  - memcore
  - preference
---

Use crisp, direct headings without decorative jargon in parentheses.
```

Supports standard YAML double-quoted strings, single-quoted escapes (`''`), inline/block tag lists, and folded/literal multiline blocks (`>`, `|`) edited in Obsidian.

### Source Layout (`src/` — 8 files)

```text
src/
├── frontmatter.rs   # YAML frontmatter parser + renderer (incl. block scalars & '' escapes)
├── gate.rs          # Admission gate: worklog filter, when_to_use, tombstones, slug rules
├── index.rs         # SQLite FTS5 trigram index, 5-column bm25, snippets, similarity search
├── json.rs          # Deterministic insertion-ordered JSON serializer
├── mcp.rs           # 3-tool stdio MCP server
├── store.rs         # Vault store: OS lock, atomic writes, scoped git snapshot, brief/decay/supersede
├── main.rs          # 9-command CLI
└── lib.rs           # Library crate exports
tests/memcore.rs     # 24 behavior, wikilink, concurrency, migration, ranking, and MCP tests
```

### Verified Footprint

- **Release binary:** `3.91 MB` (LTO, stripped, single native executable)
- **CLI search cold-start:** `71.1 ms` (`memcore read --query "human-verified" --compact --limit 3`, Windows process spawn included)
- **Full rebuild:** `132.3 ms` after wiping `.memcore/`
- **Tests:** `24/24` passing via `cargo test`

<div align="center">

<br/>

*Keep the knowledge. Discard the machinery.*

</div>
