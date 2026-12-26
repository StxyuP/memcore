"""Antigravity SessionStart hook that injects a compact MemCore project brief."""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import sys
from typing import Any


def resolve_memcore_bin() -> str | None:
    """Locate the memcore native binary via env override, plugin bin/, PATH, or cargo bin."""
    override = os.environ.get("MEMCORE_BIN", "").strip()
    if override and pathlib.Path(override).is_file():
        return override
    exe = "memcore.exe" if os.name == "nt" else "memcore"
    plugin_root = pathlib.Path(os.environ.get("PLUGIN_ROOT") or pathlib.Path(__file__).resolve().parent.parent)
    for cand in (
        plugin_root / "bin" / exe,
        pathlib.Path.home() / ".cargo" / "bin" / exe,
    ):
        if cand.is_file():
            return str(cand)
    return shutil.which("memcore")


def detect_project_name(payload: dict[str, Any]) -> str:
    """Extract a normalized project folder basename from workspacePaths or cwd."""
    ws = payload.get("workspacePaths")
    candidates: list[str] = []
    if isinstance(ws, list):
        candidates.extend(str(p) for p in ws if p)
    cwd = payload.get("cwd")
    if cwd:
        candidates.append(str(cwd))
    for raw in candidates:
        name = pathlib.Path(raw).name.strip()
        if name and name.lower() not in {"scratch", "home", "workspace", "gugmn"}:
            return name
    return ""


def format_brief(data: dict[str, Any]) -> str:
    """Render a compact single-block summary from memcore brief JSON output."""
    project = str(data.get("project") or "")
    proj_cards = int(data.get("project_cards") or 0)
    total_cards = int(data.get("total_active_cards") or 0)
    total_stale = int(data.get("total_stale_count") or 0)
    stale_scope = str(data.get("stale_scope") or "global")
    top_cards = data.get("top_cards") or []
    stale_items = data.get("stale") or []

    if proj_cards == 0:
        return ""

    lines: list[str] = [
        f"[MemCore] project={project} ({proj_cards} card(s) / {total_cards} total, {total_stale} stale global)."
    ]
    for c in top_cards[:5]:
        slug = str(c.get("slug") or "")
        ctype = str(c.get("type") or "")
        title = str(c.get("title") or "")
        wtu = str(c.get("when_to_use") or "")
        hint = f" — when: {wtu}" if wtu else ""
        lines.append(f"- `{slug}` [{ctype}] {title}{hint}")

    if stale_items and stale_scope == "project":
        stale_slugs = ", ".join(f"`{s.get('slug', '')}`" for s in stale_items[:4] if s.get("slug"))
        if stale_slugs:
            lines.append(f"- [STALE:project '{project}'] {stale_slugs} — verify source before trusting.")

    lines.append("Use `brain_read(project=..., query=..., slug=...)` for details; `brain_save` only for verified durable facts/decisions/lessons/preferences.")
    return "\n".join(lines)


def main() -> int:
    """Read SessionStart payload on stdin and emit strict AGY injectSteps JSON."""
    if os.environ.get("MEMCORE_AGY_DISABLE", "").strip() == "1":
        sys.stdout.write("{}\n")
        return 0
    try:
        raw = sys.stdin.read()
        payload = json.loads(raw) if raw.strip() else {}
        if not isinstance(payload, dict):
            payload = {}
    except Exception:
        sys.stdout.write("{}\n")
        return 0

    exe = resolve_memcore_bin()
    if not exe:
        sys.stdout.write("{}\n")
        return 0

    project = detect_project_name(payload)
    cmd = [exe, "brief", "--limit", "5"]
    if project:
        cmd.extend(["--project", project])

    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=5,
            check=False,
        )
        if proc.returncode != 0 or not proc.stdout.strip():
            sys.stdout.write("{}\n")
            return 0
        data = json.loads(proc.stdout)
        text = format_brief(data)
    except Exception:
        sys.stdout.write("{}\n")
        return 0

    if not text:
        sys.stdout.write("{}\n")
        return 0

    result = {
        "injectSteps": [
            {
                "systemMessage": {
                    "systemMessage": text,
                }
            }
        ]
    }
    sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
