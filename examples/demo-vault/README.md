# MemCore Self-Documenting Showcase Vault

A clean, zero-PII Obsidian vault that uses **MemCore itself** as the demo project — opening this vault teaches what MemCore does while proving every mechanic live:

- **Plain Markdown + Git (`core/why-plain-markdown`):** AI remembers across sessions in readable files you own.
- **Only 3 MCP tools (`core/three-tool-mcp`):** `brain_read`, `brain_save`, `brain_forget`.
- **Disposable index (`lessons/disposable-index`):** Delete `.memcore/` anytime and rebuild from Markdown + Git.
- **Stale-source drift (`lessons/stale-source-check`):** Editing `src/search.rs` triggers an alert on `memcore brief`.
- **Two-way wikilink lineage (`v4.3.1`):** Superseding `search-engine-v1` with `fts5-trigram-search` links both cards together AND rewrites incoming `related:` links on other active cards (`session-start-hook`, `obsidian-human-window`) — **zero ghost nodes in Graph View**.

## Run the Live Demo (Windows / PowerShell)

```powershell
# Interactive step-by-step mode (press Enter between beats for recording)
powershell -ExecutionPolicy Bypass -File .\examples\demo-vault\run_demo.ps1

# Automated smoke test (runs cleanly in C:\demo\memcore-vault)
powershell -ExecutionPolicy Bypass -File .\examples\demo-vault\run_demo.ps1 -Auto
```

Pass `-VaultDir <path>` to target a custom folder. The repo template never gets a nested `.git/`.

## Graph View Color Legend

| Color | Scope |
| --- | --- |
| Cyan | `core/` — core principles & MCP surface |
| Amber | `lessons/` — engineering lessons |
| Emerald | `projects/` — active MemCore design cards |
| Red | `archive/superseded/` — replaced decisions linked via `superseded_by` |
