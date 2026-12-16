<div align="center">

<img src="assets/hero.svg" alt="MemCore — A Personal Brain in plain Markdown" width="100%" />

</div>

<br/>

> Most AI memory systems lock your knowledge inside opaque databases that grow louder, staler, and harder to trust over time.  
> **MemCore flips the axis:** your knowledge lives as readable Markdown files you can open, edit, prune, and version-control yourself. Everything else is a disposable index.

---

## Philosophy

1. **Files outlive databases.** Open your Brain in Obsidian, VS Code, or any terminal. Rename a file, rewrite a rule, delete a stale note—your edits *are* the truth.
2. **Indexes are disposable.** `.memcore/index.db` and hidden per-project tables of contents exist purely for speed. Delete them anytime; MemCore rebuilds them transparently on the next read.
3. **Memory is selective, not archival.** A good brain refuses noise. MemCore rejects commit diaries and demands a clear trigger (`when_to_use`) before anything earns a permanent slot.
4. **No runtime, no daemon.** One native binary reads the vault, syncs the index, and speaks MCP over stdio. No interpreter, no virtualenv, no resident process.

---

## Architecture

```mermaid
flowchart LR
    You["You (Obsidian · IDE · Git)"] <-->|Edit directly| Vault["Brain Vault (.md + YAML)"]
    Vault -.->|mtime+size diff, incremental| Index[".memcore/index.db (SQLite FTS5 Trigram)"]
    Index -->|Compact TOC & Search| MCP["MemCore MCP (3 Tools)"]
    MCP <-->|brain_read · brain_save · brain_forget| Agents["AI Agents (Antigravity · OpenCode · Codex · Hermes · Hark)"]
    MCP -->|Atomic write + OS lock| Vault
```

### Vault Layout

```text
~/.memcore/brain/
├── core/                  # Standing identity, machine specs, cross-project rules
├── projects/
│   ├── <project-a>/       # Scoped decisions, conventions, and domain constraints
│   └── <project-b>/
├── lessons/               # Cross-project gotchas and hard-won debugging insights
├── archive/               # Retired cards (preserved in Git, excluded from recall)
└── .memcore/              # Gitignored ephemeral cache (index.db, hidden TOCs, tombstones)
```

### Source Layout

```text
src/
├── frontmatter.rs   # Obsidian YAML card parser + renderer
├── gate.rs          # Admission gate: worklog filter, when_to_use, tombstones, slug rules
├── index.rs         # SQLite FTS5 trigram schema, full rebuild, incremental sync, search
├── json.rs          # Python-json-compatible serializer (byte-stable CLI/MCP output)
├── mcp.rs           # 3-tool stdio MCP server
├── store.rs         # Vault store: atomic writes, OS file lock, git snapshot, read/save/forget/decay
└── main.rs          # CLI (read · save · forget · rebuild · doctor · graduate · decay · mcp)
tests/memcore.rs     # Behaviour suite + incremental-index, lock and git-snapshot tests
```

---

## What Makes MemCore Different

| Capability | How It Works |
|---|---|
| **Obsidian-Native Auto-Sync** | Edit, rename, or delete any `.md` file directly in Obsidian—MemCore compares the vault signature and per-file `(mtime, size)` and re-parses only the cards that changed. |
| **Multilingual Without Heavy Weights** | Uses SQLite FTS5 `trigram` tokenization so unspaced scripts like **Thai** match substrings accurately with zero ONNX/vector RAM overhead. |
| **3-Tool MCP Footprint** | Exposes only `brain_read`, `brain_save`, and `brain_forget`—preserving context window budget instead of flooding every turn with dozens of schemas. |
| **Built-In Admission Gate** | Automatically blocks worklogs/commit summaries, requires a `when_to_use` trigger, upserts by stable slug, and enforces tombstone vetoes on forgotten claims. |
| **Code-Aware Staleness** | Cards bound to a `source_file` carry a SHA-256 fingerprint and flag `[STALE]` the moment the underlying file changes or disappears. |
| **One Native Binary** | Rust + bundled SQLite (FTS5 compiled in). No Python runtime, no editable-install shims, no namespace shadowing; the binary is ABI-independent across Python versions and platforms. |
| **Crash-Safe Writes** | OS-level advisory file lock (released automatically if a writer dies) + temp-file rename; a stale lock file can never brick the brain. |

---

## Anatomy of a Card

Every memory is a single, human-readable Markdown file with Obsidian-ready properties:

```markdown
---
slug: "heading-style"
type: "preference"
project: "acme-docs"
when_to_use: "When writing section headings or executive summaries for acme-docs"
source_file: ""
source_sha256: ""
updated_at: "2026-12-15"
tags:
  - acme-docs
  - memcore
  - preference
---

Use crisp, direct headings without decorative jargon in parentheses.
```

---

## Quick Start

### Build & Install (needs Rust toolchain)

```powershell
git clone https://github.com/StxyuP/memcore.git
cd memcore
cargo build --release          # -> target\release\memcore.exe
cargo install --path .         # puts memcore.exe on PATH (~/.cargo/bin)
cargo test --release           # behaviour + incremental-index + lock tests
```

### Wire into MCP (Hermes / Antigravity / OpenCode / Any Stdio Client)

```json
{
  "memcore": {
    "command": "memcore",
    "args": ["mcp"]
  }
}
```

### Everyday CLI

```powershell
memcore read --project acme-docs         # Load compact index for core + project
memcore read --query "ภาษาไทย"           # Thai/English trigram search
memcore doctor                           # Audit stale files, missing triggers, cold cards
memcore decay --days 60 --dry-run        # Preview cold zero-recall cards ready to archive
memcore graduate --min-recalls 20        # Find high-recall cards ready for core/skills
memcore rebuild                          # Force full rebuild of the ephemeral cache
memcore mcp                              # Run the 3-tool stdio MCP server
```

Environment overrides: `MEMCORE_BRAIN_DIR` (vault root), `MEMCORE_GIT` (git executable used for auto-snapshots).

---

<div align="center">

*Keep the knowledge. Discard the machinery.*

</div>
