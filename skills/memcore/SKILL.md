---
name: memcore
description: >-
  MemCore Personal Brain: Markdown+Git source of truth (~/.memcore/brain) with
  ephemeral SQLite FTS5 trigram cache and 3-tool MCP surface (brain_read, brain_save, brain_forget).
  Use for durable cross-session facts, decisions, lessons, and preferences.
license: MIT
metadata:
  version: "4.3.1"
---

# MemCore — Personal Brain

Markdown files in `~/.memcore/brain` (optionally linked into Obsidian) are the canonical source of truth. Everything under `.memcore/` (`index.db`, `indexes/`) is ephemeral and auto-rebuilds transparently whenever files change in Obsidian or Git.

## Runtime MCP Tools (3 Tools)

- `brain_read(project?, query?, slug?, compact?)`
  - No `query`/`slug`: loads compact index for `core` + `project` (plus `lessons_count`).
  - With `slug`: reads a specific card, checks `source_file` SHA-256 staleness, and returns `supersedes` / `superseded_by` / `related` / `backlinks` when present.
  - With `query`: searches Thai/English content via FTS5 `trigram` (`compact: true` returns snippets).
- `brain_save(project, slug, type, content, when_to_use, source_file?, supersedes?, related?)`
  - Upserts by `project + slug` (overwrites existing file; Git tracks history; preserves existing links when omitted).
  - Enforces admission gate: rejects worklogs/commit summaries, requires `when_to_use`, respects tombstone vetoes (`archive/tombstones.jsonl`), returns `similar_existing` hints, writes two-way Obsidian wikilinks for `supersedes` (archiving the old card to `archive/superseded/` and rewriting incoming `related`/`supersedes` refs, reported in `updated_links`), and curated `related` refs.
- `brain_forget(project, slug, reason)`
  - Archives the card out of active recall and records a tombstone hash.

## Admission Invariants

- **Never store worklogs or commit summaries:** Round-by-round progress belongs in `git log`, not in the Brain.
- **Always specify `when_to_use`:** If you cannot state when a memory should trigger, do not save it.
- **Upsert by stable slug:** Update the existing card when ground truth changes instead of stacking duplicates.
- **Ground-truth only:** Save only verified `decision`, `lesson`, `preference`, `fact`, or `rule` cards.

## Maintenance CLI

- `memcore rebuild` — Rebuild ephemeral `.memcore/index.db` and hidden indexes.
- `memcore doctor` — Audit stale `source_file` links, missing triggers, and zero-recall cards.
- `memcore decay --days 60 [--dry-run]` — Archive cold zero-recall project/lesson cards older than N days (never touches `core/`).
- `memcore graduate --min-recalls 20` — Surface high-recall project cards ready for `core/` or Skills.
- `memcore mcp` — Run the 3-tool stdio MCP server.

## Engine

Single Rust binary installed on `PATH` (e.g. `~/.cargo/bin/memcore` from `https://github.com/StxyuP/memcore`, rebuild with `cargo install --path .`). No Python runtime; MCP stdio via `memcore mcp`. Index is incremental (`files` table tracks mtime+size, only changed cards re-parse); writes use an OS advisory lock plus temp-file rename; `save`/`forget`/`decay` auto-commit a git snapshot when the vault has `.git`.

Hermes memory provider: `hermes/plugins/memcore` is a thin adapter (`provider.py`) that talks JSON-RPC to `memcore mcp`; active via `memory.provider: memcore` with `default_project: hermes`. After changing it, `hermes plugins doctor memcore` checks import/registration and the gateway needs a restart. Antigravity's MCP config (`~/.gemini/antigravity/mcp_config.json`) also points at `memcore.exe mcp`.
