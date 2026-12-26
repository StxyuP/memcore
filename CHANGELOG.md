# Changelog

All notable changes to MemCore are documented here.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [4.3.1] - 2026-12-26

### Added
- **Two-way Obsidian wikilink lineage (`589f319`).** `brain_save(..., supersedes=...)` writes `supersedes: "[[archive/superseded/<proj>__<slug>|<slug>]]"` on the replacement card and `superseded_by` on the archived card.
- **Curated `related` refs & `backlinks` (`589f319`).** Optional `related` array (`brain_save` / `--related`) resolves targets as path-safe wikilinks (warning if missing, preserving existing links on updates); `brain_read` by `slug` returns `backlinks`.
- **Automatic incoming link rewrite on supersede (`589f319`).** Active cards referencing a superseded note via `related` or `supersedes` are rewritten to point at `archive/superseded/...` in the same lock and reported in `updated_links` (zero ghost nodes in Obsidian Graph View).
- **Self-documenting demo vault (`918659e`).** Added `examples/demo-vault/` with Obsidian Graph/Properties configs, `Brain.base` dashboard, and `run_demo.ps1`.
- **Cross-platform GitHub Release workflow & MIT `LICENSE` (`49f6307`, `d582eb2`).** Automated `v*` tag builds for Windows x86_64, Linux x86_64, and macOS arm64 with `SHA256SUMS.txt`.
- **README showcase (`f153090`, `83c20d0`, `f43dce8`, `8a361b3`).** Added full-clip workflow GIF (`22.83s`, `12.5 fps`, `1.71 MB`), 3 feature showcase SVGs, upgraded `hero.svg`, vector `architecture.svg`, and explicit no-vector trade-offs.

### Fixed
- **Cross-platform `detect_agy_project()` separator handling (`17c6e42`).** Split on both `/` and `\` so Linux/macOS CI parses Windows paths cleanly; removed hardcoded username.
- **Skill portability & `updated_links` docs (`4e5a233`).** Removed private local paths from `skills/memcore/SKILL.md` and `agy-plugin/skills/memcore/SKILL.md`.

### Verified
- `cargo test`: `24/24` passed across Windows, Linux, and macOS CI (`v4.3.1`).
- Release binary: `3.91 MB` stripped LTO executable.

## [4.2.0] - 2026-12-26

### Added
- **Native `memcore brief --format agy` (`6205661`).** Removed the Python SessionStart hook wrapper in `agy-plugin/hooks.json`.
- **`supersedes`, `similar_existing` hints, `compact` snippets, and `lessons_count` (`c47d912`).** Exposed on CLI and MCP while keeping the surface at exactly 3 tools.

### Fixed
- **Core correctness & durability (`4d50f62`).** Aligned 5-column `bm25` weights so `when_to_use` carries `3.0`, moved tombstones from gitignored `.memcore/` to tracked `archive/tombstones.jsonl` with auto-migration, guarded `decay` against empty recall telemetry unless `--force`, scoped `git_snapshot` to touched paths, and supported YAML block scalars (`>`, `|`) and doubled single quotes (`''`).

### Changed
- Rewrote `README.md` (`b30e9b3`) and consolidated remote branches onto `main`.

## [4.1.x] - 2026-12-16

### Added
- Single Rust binary rewrite (`2b1b032`), cached `source_file` SHA-256 (`15d92b3`), compact `brief` subcommand (`66a8ede`), and Antigravity plugin bundle (`1e0baac`).
