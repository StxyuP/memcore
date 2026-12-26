param(
    [switch]$Auto,
    [string]$VaultDir = "",
    [string]$MemcoreBin = ""
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Split-Path -Parent (Split-Path -Parent $ScriptDir)

if (-not $VaultDir) {
    $VaultDir = "C:\demo\memcore-vault"
}

if (-not $MemcoreBin) {
    $Cmd = Get-Command memcore -ErrorAction SilentlyContinue
    if ($Cmd) {
        $MemcoreBin = $Cmd.Source
    } else {
        $MemcoreBin = Join-Path $RepoRoot "target\release\memcore.exe"
    }
}

function Pause-Beat {
    param([string]$Title)
    Write-Host ""
    Write-Host "========================================" -ForegroundColor Cyan
    Write-Host " $Title" -ForegroundColor Cyan
    Write-Host "========================================" -ForegroundColor Cyan
    if (-not $Auto) {
        Read-Host "Press Enter to run this beat"
    }
}

function Invoke-MemCore {
    param([string[]]$MemArgs)
    & $MemcoreBin --brain $VaultDir @MemArgs
    if ($LASTEXITCODE -ne 0) {
        throw "memcore failed with exit code $LASTEXITCODE"
    }
}

# Reset clean working copy (never creates a nested .git inside the repo template).
if (Test-Path $VaultDir) {
    Remove-Item -Path $VaultDir -Recurse -Force
}
New-Item -ItemType Directory -Path $VaultDir -Force | Out-Null
Copy-Item -Path (Join-Path $ScriptDir ".obsidian") -Destination $VaultDir -Recurse
Copy-Item -Path (Join-Path $ScriptDir "Brain.base") -Destination $VaultDir
Copy-Item -Path (Join-Path $ScriptDir "README.md") -Destination $VaultDir
New-Item -ItemType Directory -Path (Join-Path $VaultDir "src") -Force | Out-Null
Copy-Item -Path (Join-Path $ScriptDir "src\search.rs") -Destination (Join-Path $VaultDir "src\search.rs")
Copy-Item -Path (Join-Path $ScriptDir "src\mcp_surface.rs") -Destination (Join-Path $VaultDir "src\mcp_surface.rs")

git -C $VaultDir init -b main | Out-Null
git -C $VaultDir config user.email "demo@memcore.local"
git -C $VaultDir config user.name "MemCore Demo"

$SearchFile = Join-Path $VaultDir "src\search.rs"
$McpFile = Join-Path $VaultDir "src\mcp_surface.rs"

Pause-Beat "BEAT 0 - Seed self-documenting MemCore brain"
Invoke-MemCore @("save", "--project", "core", "--slug", "why-plain-markdown", "--type", "rule",
    "--when", "When explaining why MemCore does not use a black-box vector DB",
    "--content", "MemCore stores agent memory as plain Markdown + Git so you can read, edit, and audit everything directly in Obsidian.")
Invoke-MemCore @("save", "--project", "core", "--slug", "three-tool-mcp", "--type", "decision",
    "--when", "When connecting MemCore to AI coding agents over MCP",
    "--content", "Expose only 3 MCP tools (brain_read, brain_save, brain_forget) so agents stay fast and focused with minimal token overhead.",
    "--source-file", $McpFile,
    "--related", "core/why-plain-markdown")
Invoke-MemCore @("save", "--project", "lessons", "--slug", "disposable-index", "--type", "lesson",
    "--when", "When troubleshooting index.db corruption or schema changes",
    "--content", "Keep SQLite FTS5 strictly disposable inside .memcore/. Delete it anytime and memcore rebuild restores everything from Markdown + Git.",
    "--related", "core/why-plain-markdown")
Invoke-MemCore @("save", "--project", "lessons", "--slug", "stale-source-check", "--type", "lesson",
    "--when", "When an AI agent relies on an older architecture note",
    "--content", "Save source_file SHA-256 hashes on every decision so MemCore warns the agent immediately when code changes.",
    "--related", "core/why-plain-markdown")
Invoke-MemCore @("save", "--project", "memcore", "--slug", "search-engine-v1", "--type", "decision",
    "--when", "When choosing how MemCore searches past notes",
    "--content", "Initial design used simple keyword matching for English notes only.",
    "--source-file", $SearchFile,
    "--related", "core/why-plain-markdown,lessons/stale-source-check")
Invoke-MemCore @("save", "--project", "memcore", "--slug", "session-start-hook", "--type", "decision",
    "--when", "When a new AI chat session opens in a project",
    "--content", "The SessionStart hook runs native memcore brief to inject key project memory and stale-source alerts before the first prompt.",
    "--related", "core/three-tool-mcp,search-engine-v1")

Write-Host ""
Write-Host "Open this folder in Obsidian now (Graph View + Brain.base):" -ForegroundColor Green
Write-Host "  $VaultDir" -ForegroundColor Yellow

Pause-Beat "BEAT 1 - Live Save: agent explains Obsidian window -> card appears live"
Invoke-MemCore @("save", "--project", "memcore", "--slug", "obsidian-human-window", "--type", "fact",
    "--when", "When users want to inspect or edit what the AI remembers",
    "--content", "Open the brain folder in Obsidian to browse live Properties, Brain.base tables, and Graph View lineage without extra tooling.",
    "--related", "core/why-plain-markdown,search-engine-v1")
Write-Host "Git log:" -ForegroundColor DarkGray
git -C $VaultDir log -2 --oneline

Pause-Beat "BEAT 2 - Source Drift: edit src/search.rs -> brief catches stale card"
Set-Content -Path $SearchFile -Value "// Minimal demo stub representing MemCore's search engine module.`npub const SEARCH_BACKEND: &str = `"fts5-trigram`";`npub const SUPPORTS_THAI_TRIGRAM: bool = true;`n" -NoNewline
Invoke-MemCore @("brief", "--project", "memcore", "--limit", "5")

Pause-Beat "BEAT 3 - Supersede Live: upgrade to FTS5 trigram (2-way links + auto-rewrite!)"
Invoke-MemCore @("save", "--project", "memcore", "--slug", "fts5-trigram-search", "--type", "decision",
    "--when", "When searching MemCore notes in English or Thai",
    "--content", "Use SQLite FTS5 trigram search with compact snippets (~180 chars) so Thai and English recall works accurately in under 100 ms.",
    "--source-file", $SearchFile,
    "--supersedes", "search-engine-v1",
    "--related", "core/why-plain-markdown,lessons/disposable-index,session-start-hook")

Write-Host "--- New card ---" -ForegroundColor DarkGray
Get-Content (Join-Path $VaultDir "projects\memcore\fts5-trigram-search.md") -TotalCount 16
Write-Host "--- Archived card (superseded_by) ---" -ForegroundColor DarkGray
Get-Content (Join-Path $VaultDir "archive\superseded\memcore__search-engine-v1.md") -TotalCount 16
Write-Host "--- Rewritten related link on session-start-hook (zero ghost node!) ---" -ForegroundColor DarkGray
Get-Content (Join-Path $VaultDir "projects\memcore\session-start-hook.md") -TotalCount 16

Pause-Beat "BEAT 4 - Human Control & Disposable Index: edit card -> wipe .memcore -> rebuild"
$NewCardPath = Join-Path $VaultDir "projects\memcore\fts5-trigram-search.md"
$CardText = Get-Content $NewCardPath -Raw
Set-Content -Path $NewCardPath -Value ($CardText.TrimEnd() + "`n`nReviewed status: human-verified in Obsidian.`n") -NoNewline

Remove-Item -Path (Join-Path $VaultDir ".memcore") -Recurse -Force
Invoke-MemCore @("rebuild")
Invoke-MemCore @("read", "--project", "memcore", "--query", "human-verified", "--compact", "--limit", "3")
Invoke-MemCore @("read", "--project", "memcore", "--slug", "why-plain-markdown")

Write-Host ""
Write-Host "Demo complete. Inspect Git lineage anytime:" -ForegroundColor Green
git -C $VaultDir log --oneline
