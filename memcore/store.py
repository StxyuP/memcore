"""Canonical Markdown Brain store with atomic writes, file locking, and staleness checks."""

from __future__ import annotations

import contextlib
import hashlib
import os
import shutil
import subprocess
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Iterator

from .frontmatter import Card, parse_card, render_card
from .gate import (
    AdmissionError,
    append_tombstone,
    normalize_project,
    normalize_slug,
    validate_admission,
)
from .index import get_meta, get_stats, rebuild_index, record_recall, search_cards

ACTIVE_TOP_DIRS = ("core", "lessons", "projects")


def default_brain_root() -> Path:
    env = os.environ.get("MEMCORE_BRAIN_DIR")
    if env:
        return Path(env).expanduser().resolve()
    return (Path.home() / ".memcore" / "brain").resolve()


def file_sha256(path_str: str) -> str:
    if not path_str:
        return ""
    p = Path(path_str).expanduser()
    if not p.is_file():
        return "MISSING"
    h = hashlib.sha256()
    with p.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()[:16]


def is_stale(source_file: str, recorded_sha: str) -> bool:
    if not source_file:
        return False
    current = file_sha256(source_file)
    if current == "MISSING":
        return True
    if not recorded_sha:
        return False
    return current != recorded_sha


@contextlib.contextmanager
def brain_lock(brain_root: Path, timeout_sec: float = 5.0) -> Iterator[None]:
    lock_path = brain_root / ".memcore" / ".write.lock"
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    deadline = time.monotonic() + timeout_sec
    fd = None
    while True:
        try:
            fd = os.open(str(lock_path), os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            os.write(fd, f"{os.getpid()}\n".encode("ascii"))
            break
        except FileExistsError:
            if time.monotonic() >= deadline:
                raise TimeoutError(f"could not acquire brain lock at {lock_path}")
            time.sleep(0.05)
    try:
        yield
    finally:
        if fd is not None:
            os.close(fd)
        with contextlib.suppress(FileNotFoundError):
            lock_path.unlink()


class BrainStore:
    def __init__(self, root: Path | None = None) -> None:
        self.root = (root or default_brain_root()).resolve()
        self.meta_dir = self.root / ".memcore"
        self.tombstone_path = self.meta_dir / "tombstones.jsonl"
        self.indexes_dir = self.meta_dir / "indexes"

    def ensure_layout(self) -> None:
        for sub in ("core", "lessons", "projects", "archive", ".memcore/indexes"):
            (self.root / sub).mkdir(parents=True, exist_ok=True)
        gi = self.root / ".gitignore"
        if not gi.exists():
            gi.write_text(".memcore/\n", encoding="utf-8")

    def _git_snapshot(self, message: str) -> None:
        if not (self.root / ".git").exists():
            return
        try:
            subprocess.run(
                ["git", "-C", str(self.root), "add", "-A"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=5,
                check=False,
            )
            subprocess.run(
                ["git", "-C", str(self.root), "commit", "-m", message],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=5,
                check=False,
            )
        except (OSError, subprocess.SubprocessError):
            pass

    def _scope_for(self, project: str, card_type: str = "") -> str:
        if project == "core":
            return "core"
        if project == "lessons":
            return "lessons"
        return f"projects/{project}"

    def _card_path(self, scope: str, slug: str) -> Path:
        return self.root / scope / f"{slug}.md"

    def iter_cards(self) -> list[tuple[str, Card]]:
        results: list[tuple[str, Card]] = []
        if not self.root.exists():
            return results
        for top in ACTIVE_TOP_DIRS:
            base = self.root / top
            if not base.exists():
                continue
            for md in sorted(base.rglob("*.md")):
                if md.name.startswith("_"):
                    continue
                rel = md.relative_to(self.root).as_posix()
                scope = md.parent.relative_to(self.root).as_posix()
                card = parse_card(md.read_text(encoding="utf-8"), slug=md.stem, scope=scope)
                results.append((rel, card))
        return results

    def _vault_signature(self) -> str:
        count = 0
        max_mtime = 0
        total_size = 0
        if self.root.exists():
            for top in ACTIVE_TOP_DIRS:
                base = self.root / top
                if not base.exists():
                    continue
                for md in base.rglob("*.md"):
                    if md.name.startswith("_"):
                        continue
                    st = md.stat()
                    count += 1
                    total_size += st.st_size
                    if st.st_mtime_ns > max_mtime:
                        max_mtime = st.st_mtime_ns
        return f"{count}:{max_mtime}:{total_size}"

    def rebuild(self) -> dict[str, int]:
        self.ensure_layout()
        sig = self._vault_signature()
        return rebuild_index(self.root, self.iter_cards(), vault_sig=sig)

    def _ensure_index(self) -> None:
        if not (self.meta_dir / "index.db").exists():
            self.rebuild()
            return
        if get_meta(self.root, "vault_sig") != self._vault_signature():
            self.rebuild()

    def read(
        self,
        *,
        project: str | None = None,
        query: str | None = None,
        slug: str | None = None,
        limit: int = 8,
    ) -> dict:
        self._ensure_index()
        proj = normalize_project(project) if project else None

        # Mode 1: Read a specific card by slug
        if slug:
            norm_slug = normalize_slug(slug)
            candidates: list[Path] = []
            if proj:
                candidates.append(self._card_path(self._scope_for(proj), norm_slug))
            candidates.extend(self.root.glob(f"core/{norm_slug}.md"))
            candidates.extend(self.root.glob(f"lessons/{norm_slug}.md"))
            candidates.extend(self.root.glob(f"projects/*/{norm_slug}.md"))

            seen: set[Path] = set()
            for p in candidates:
                if p in seen or not p.is_file():
                    continue
                seen.add(p)
                rel = p.relative_to(self.root).as_posix()
                scope = p.parent.relative_to(self.root).as_posix()
                card = parse_card(p.read_text(encoding="utf-8"), slug=p.stem, scope=scope)
                record_recall(self.root, [rel])
                return {
                    "mode": "card",
                    "rel_path": rel,
                    "slug": card.slug,
                    "project": card.project,
                    "type": card.type,
                    "when_to_use": card.when_to_use,
                    "source_file": card.source_file,
                    "stale": is_stale(card.source_file, card.source_sha256),
                    "content": card.content,
                }
            return {"mode": "card", "found": False, "slug": norm_slug}

        # Mode 2: Hybrid trigram/substring search
        if query and query.strip():
            hits = search_cards(self.root, query, project=proj, limit=limit)
            record_recall(self.root, [h["rel_path"] for h in hits])
            for h in hits:
                h["stale"] = is_stale(h["source_file"], h["source_sha256"])
            return {"mode": "search", "query": query, "count": len(hits), "results": hits}

        # Mode 3: Progressive disclosure TOC (core + requested project)
        sections: list[str] = []
        scopes_to_load = ["core"]
        if proj and proj != "core":
            scopes_to_load.append(self._scope_for(proj))
        for sc in scopes_to_load:
            idx_file = self.indexes_dir / f"{sc.replace('/', '__')}.md"
            if idx_file.is_file():
                sections.append(idx_file.read_text(encoding="utf-8").strip())

        available_projects = sorted(
            d.name for d in (self.root / "projects").iterdir() if d.is_dir()
        ) if (self.root / "projects").exists() else []

        return {
            "mode": "index",
            "loaded_scopes": scopes_to_load,
            "available_projects": available_projects,
            "index": "\n\n".join(sections),
        }

    def save(
        self,
        *,
        project: str,
        slug: str,
        card_type: str,
        content: str,
        when_to_use: str,
        source_file: str = "",
    ) -> dict:
        self.ensure_layout()
        proj = normalize_project(project)
        norm_slug = normalize_slug(slug)
        ctype, body, wtu = validate_admission(
            card_type=card_type,
            content=content,
            when_to_use=when_to_use,
            tombstone_path=self.tombstone_path,
        )

        scope = self._scope_for(proj, ctype)
        target = self._card_path(scope, norm_slug)
        sha = file_sha256(source_file) if source_file else ""
        if sha == "MISSING":
            sha = ""
        today = datetime.now(timezone.utc).strftime("%Y-%m-%d")

        card = Card(
            slug=norm_slug,
            scope=scope,
            type=ctype,
            project=proj,
            when_to_use=wtu,
            content=body,
            source_file=source_file.strip(),
            source_sha256=sha,
            updated_at=today,
        )
        rendered = render_card(card)

        with brain_lock(self.root):
            action = "updated" if target.exists() else "created"
            target.parent.mkdir(parents=True, exist_ok=True)
            tmp = target.with_suffix(".md.tmp")
            tmp.write_text(rendered, encoding="utf-8")
            os.replace(tmp, target)
            self.rebuild()
            self._git_snapshot(f"brain({action}): {target.relative_to(self.root).as_posix()}")

        return {
            "action": action,
            "rel_path": target.relative_to(self.root).as_posix(),
            "slug": norm_slug,
            "project": proj,
            "type": ctype,
        }

    def forget(self, *, project: str, slug: str, reason: str) -> dict:
        self.ensure_layout()
        proj = normalize_project(project)
        norm_slug = normalize_slug(slug)
        scope = self._scope_for(proj)
        target = self._card_path(scope, norm_slug)

        if not target.is_file():
            raise FileNotFoundError(f"card not found: {scope}/{norm_slug}.md")

        card = parse_card(target.read_text(encoding="utf-8"), slug=norm_slug, scope=scope)
        now = datetime.now(timezone.utc).isoformat(timespec="seconds")
        archive_dest = self.root / "archive" / f"{proj}__{norm_slug}.md"

        with brain_lock(self.root):
            archive_dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.move(str(target), str(archive_dest))
            h = append_tombstone(self.tombstone_path, card.content, norm_slug, reason, now)
            self.rebuild()
            self._git_snapshot(f"brain(forget): {scope}/{norm_slug}.md")

        return {
            "action": "forgotten",
            "archived_to": archive_dest.relative_to(self.root).as_posix(),
            "tombstone_hash": h,
        }

    def doctor(self) -> dict:
        self._ensure_index()
        rows = get_stats(self.root)
        stale = []
        missing_wtu = []
        zero_recall = []
        for r in rows:
            if is_stale(r["source_file"], r["source_sha256"]):
                stale.append({"rel_path": r["rel_path"], "source_file": r["source_file"]})
            if not (r["when_to_use"] or "").strip():
                missing_wtu.append(r["rel_path"])
            if (r["recall_count"] or 0) == 0:
                zero_recall.append(r["rel_path"])
        return {
            "brain_root": str(self.root),
            "total_active_cards": len(rows),
            "stale_count": len(stale),
            "stale": stale[:20],
            "missing_when_to_use_count": len(missing_wtu),
            "zero_recall_count": len(zero_recall),
        }

    def graduate(self, min_recalls: int = 20) -> list[dict]:
        self._ensure_index()
        return [
            {
                "rel_path": r["rel_path"],
                "slug": r["slug"],
                "project": r["project"],
                "recall_count": r["recall_count"],
                "title": r["title"],
            }
            for r in get_stats(self.root)
            if (r["recall_count"] or 0) >= min_recalls and r["scope"] != "core"
        ]

    def decay(self, *, days: int = 60, dry_run: bool = False) -> dict:
        self._ensure_index()
        if days < 0:
            raise ValueError("days must be >= 0")
        cutoff = time.time() - (days * 86400)
        candidates: list[dict] = []

        for r in get_stats(self.root):
            if r["scope"] == "core" or (r["recall_count"] or 0) > 0:
                continue
            card_path = self.root / r["rel_path"]
            if not card_path.is_file():
                continue
            updated = (r["updated_at"] or "").strip()
            ts = card_path.stat().st_mtime
            if updated:
                with contextlib.suppress(ValueError):
                    ts = datetime.strptime(updated[:10], "%Y-%m-%d").replace(tzinfo=timezone.utc).timestamp()
            if ts <= cutoff:
                candidates.append(
                    {
                        "rel_path": r["rel_path"],
                        "project": r["project"],
                        "slug": r["slug"],
                        "updated_at": updated,
                    }
                )

        if dry_run or not candidates:
            return {"dry_run": dry_run, "days": days, "count": len(candidates), "cards": candidates}

        moved: list[dict] = []
        with brain_lock(self.root):
            for item in candidates:
                src = self.root / item["rel_path"]
                if not src.is_file():
                    continue
                dest = self.root / "archive" / "decayed" / f"{item['project']}__{item['slug']}.md"
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.move(str(src), str(dest))
                moved.append({**item, "archived_to": dest.relative_to(self.root).as_posix()})
            self.rebuild()
            if moved:
                self._git_snapshot(f"brain(decay): archived {len(moved)} cold card(s)")

        return {"dry_run": False, "days": days, "count": len(moved), "cards": moved}
