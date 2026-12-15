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

---

## Architecture

```mermaid
flowchart LR
    You["You (Obsidian · IDE · Git)"] <-->|Edit directly| Vault["Brain Vault (.md + YAML)"]
    Vault -.->|Auto-sync on change| Index[".memcore/index.db (FTS5 Trigram)"]
    Index -->|Compact TOC & Search| MCP["MemCore MCP (3 Tools)"]
    MCP <-->|brain_read · brain_save · brain_forget| Agents["AI Agents (Antigravity · OpenCode · Codex · Hermes)"]
    MCP -->|Atomic write + lock| Vault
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

---

## What Makes MemCore Different

| Capability | How It Works |
|---|---|
| **Obsidian-Native Auto-Sync** | Edit, rename, or delete any `.md` file directly in Obsidian—MemCore detects vault signature drift and silently refreshes the index in milliseconds. |
| **Multilingual Without Heavy Weights** | Uses SQLite FTS5 `trigram` tokenization so unspaced scripts like **Thai** match substrings accurately with zero ONNX/vector RAM overhead. |
| **3-Tool MCP Footprint** | Exposes only `brain_read`, `brain_save`, and `brain_forget`—preserving context window budget instead of flooding every turn with dozens of schemas. |
| **Built-In Admission Gate** | Automatically blocks worklogs/commit summaries, requires a `when_to_use` trigger, upserts by stable slug, and enforces tombstone vetoes on forgotten claims. |
| **Code-Aware Staleness** | Cards bound to a `source_file` carry a SHA-256 fingerprint and flag `[STALE]` the moment the underlying file changes or disappears. |
| **Zero External Dependencies** | Pure Python 3.11+ standard library. No fragile virtualenvs, no vector daemons, no schema migration debt. |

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

### Install (Git Clone)

```powershell
git clone https://github.com/StxyuP/memcore.git
cd memcore
pip install -e .
```

### Wire into MCP (Antigravity / OpenCode / Any Stdio Client)

```json
{
  "memcore": {
    "command": "python",
    "args": ["-m", "memcore.mcp_server"]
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
memcore rebuild                          # Force-rebuild ephemeral cache (<1s)
```

---

<div align="center">

*Keep the knowledge. Discard the machinery.*

</div>
