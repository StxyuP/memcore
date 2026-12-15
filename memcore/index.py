"""Ephemeral SQLite FTS5 trigram index and hidden per-scope Agent TOCs (.memcore/).

Everything under `.memcore/index.db` and `.memcore/indexes/` is derived from
the Markdown files in the Brain root and can be deleted and rebuilt in < 1s.
"""

from __future__ import annotations

import contextlib
import sqlite3
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path
from typing import Iterable

from .frontmatter import Card

SCHEMA_SQL = """
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cards (
    rel_path TEXT PRIMARY KEY,
    slug TEXT NOT NULL,
    scope TEXT NOT NULL,
    project TEXT NOT NULL,
    type TEXT NOT NULL,
    title TEXT NOT NULL,
    when_to_use TEXT NOT NULL,
    content TEXT NOT NULL,
    source_file TEXT NOT NULL,
    source_sha256 TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS card_stats (
    rel_path TEXT PRIMARY KEY,
    recall_count INTEGER NOT NULL DEFAULT 0,
    last_recalled TEXT NOT NULL DEFAULT ''
);

CREATE VIRTUAL TABLE IF NOT EXISTS cards_fts USING fts5(
    rel_path UNINDEXED,
    title,
    when_to_use,
    content,
    project,
    tokenize='trigram'
);
"""


def _connect(db_path: Path) -> sqlite3.Connection:
    db_path.parent.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(str(db_path), timeout=5.0)
    con.row_factory = sqlite3.Row
    con.execute("PRAGMA journal_mode=WAL")
    con.execute("PRAGMA synchronous=NORMAL")
    con.executescript(SCHEMA_SQL)
    return con


def rebuild_index(
    brain_root: Path,
    cards: Iterable[tuple[str, Card]],
    *,
    vault_sig: str = "",
) -> dict[str, int]:
    """Rebuild `.memcore/index.db` and `.memcore/indexes/*.md` from Markdown SoT.

    Preserves existing `card_stats` (recall_count) across rebuilds.
    """
    meta_dir = brain_root / ".memcore"
    db_path = meta_dir / "index.db"
    indexes_dir = meta_dir / "indexes"
    indexes_dir.mkdir(parents=True, exist_ok=True)

    card_list = list(cards)
    by_scope: dict[str, list[tuple[str, Card]]] = defaultdict(list)

    with contextlib.closing(_connect(db_path)) as con:
        with con:
            con.execute("DELETE FROM cards")
            con.execute("DELETE FROM cards_fts")
            if vault_sig:
                con.execute(
                    "INSERT OR REPLACE INTO meta (key, value) VALUES ('vault_sig', ?)",
                    (vault_sig,),
                )
            for rel_path, card in card_list:
                con.execute(
                    """
                    INSERT INTO cards (
                        rel_path, slug, scope, project, type, title,
                        when_to_use, content, source_file, source_sha256, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        rel_path,
                        card.slug,
                        card.scope,
                        card.project,
                        card.type,
                        card.title,
                        card.when_to_use,
                        card.content,
                        card.source_file,
                        card.source_sha256,
                        card.updated_at,
                    ),
                )
                con.execute(
                    """
                    INSERT INTO cards_fts (rel_path, title, when_to_use, content, project)
                    VALUES (?, ?, ?, ?, ?)
                    """,
                    (rel_path, card.title, card.when_to_use, card.content, card.project),
                )
                con.execute(
                    "INSERT OR IGNORE INTO card_stats (rel_path, recall_count, last_recalled) VALUES (?, 0, '')",
                    (rel_path,),
                )
                by_scope[card.scope].append((rel_path, card))

        # Remove stale hidden index files
        for old in indexes_dir.glob("*.md"):
            old.unlink()

        stats_map = {
            r["rel_path"]: r["recall_count"]
            for r in con.execute("SELECT rel_path, recall_count FROM card_stats")
        }

    # Generate hidden per-scope TOC files for Agents (kept out of Obsidian root view)
    for scope, items in sorted(by_scope.items()):
        items.sort(key=lambda pair: (-stats_map.get(pair[0], 0), pair[1].slug))
        safe_name = scope.replace("/", "__")
        lines = [f"# Index: {scope} ({len(items)} cards)", ""]
        for rel_path, card in items:
            wtu = f" — when: {card.when_to_use}" if card.when_to_use else ""
            lines.append(f"- `{card.slug}` [`{card.type}`] {card.title}{wtu}")
        (indexes_dir / f"{safe_name}.md").write_text("\n".join(lines) + "\n", encoding="utf-8")

    return {"cards_indexed": len(card_list), "scopes": len(by_scope)}


def record_recall(brain_root: Path, rel_paths: list[str]) -> None:
    if not rel_paths:
        return
    db_path = brain_root / ".memcore" / "index.db"
    if not db_path.exists():
        return
    now = datetime.now(timezone.utc).isoformat(timespec="seconds")
    with contextlib.closing(_connect(db_path)) as con:
        with con:
            for rp in rel_paths:
                con.execute(
                    """
                    INSERT INTO card_stats (rel_path, recall_count, last_recalled)
                    VALUES (?, 1, ?)
                    ON CONFLICT(rel_path) DO UPDATE SET
                        recall_count = recall_count + 1,
                        last_recalled = excluded.last_recalled
                    """,
                    (rp, now),
                )


def seed_recall_count(brain_root: Path, rel_path: str, count: int) -> None:
    if count <= 0:
        return
    db_path = brain_root / ".memcore" / "index.db"
    with contextlib.closing(_connect(db_path)) as con:
        with con:
            con.execute(
                """
                INSERT INTO card_stats (rel_path, recall_count, last_recalled)
                VALUES (?, ?, '')
                ON CONFLICT(rel_path) DO UPDATE SET
                    recall_count = MAX(recall_count, excluded.recall_count)
                """,
                (rel_path, count),
            )


def search_cards(
    brain_root: Path,
    query: str,
    *,
    project: str | None = None,
    limit: int = 8,
) -> list[dict]:
    db_path = brain_root / ".memcore" / "index.db"
    if not db_path.exists():
        return []

    q = (query or "").strip()
    if not q:
        return []

    with contextlib.closing(_connect(db_path)) as con:
        rows = []
        # FTS5 trigram requires tokens of length >= 3; quote terms safely.
        terms = [t for t in q.split() if len(t) >= 3]
        if terms:
            fts_expr = " AND ".join('"' + t.replace('"', '""') + '"' for t in terms)
            sql = """
                SELECT c.rel_path, c.slug, c.scope, c.project, c.type, c.title,
                       c.when_to_use, c.content, c.source_file, c.source_sha256,
                       COALESCE(s.recall_count, 0) AS recall_count,
                       bm25(cards_fts, 1.5, 3.0, 1.0, 1.0) AS rank
                FROM cards_fts
                JOIN cards c ON c.rel_path = cards_fts.rel_path
                LEFT JOIN card_stats s ON s.rel_path = c.rel_path
                WHERE cards_fts MATCH ?
            """
            params: list = [fts_expr]
            if project:
                sql += " AND (c.project = ? OR c.scope = 'core')"
                params.append(project)
            sql += " ORDER BY rank ASC, recall_count DESC LIMIT ?"
            params.append(limit)
            try:
                rows = con.execute(sql, params).fetchall()
            except sqlite3.OperationalError:
                rows = []

        # Fallback to substring LIKE (handles 1-2 char queries or multi-term OR)
        if not rows:
            like = f"%{q}%"
            sql = """
                SELECT c.rel_path, c.slug, c.scope, c.project, c.type, c.title,
                       c.when_to_use, c.content, c.source_file, c.source_sha256,
                       COALESCE(s.recall_count, 0) AS recall_count
                FROM cards c
                LEFT JOIN card_stats s ON s.rel_path = c.rel_path
                WHERE (c.title LIKE ? OR c.when_to_use LIKE ? OR c.content LIKE ?)
            """
            params = [like, like, like]
            if project:
                sql += " AND (c.project = ? OR c.scope = 'core')"
                params.append(project)
            sql += " ORDER BY recall_count DESC LIMIT ?"
            params.append(limit)
            rows = con.execute(sql, params).fetchall()

        return [dict(r) for r in rows]


def get_meta(brain_root: Path, key: str) -> str:
    db_path = brain_root / ".memcore" / "index.db"
    if not db_path.exists():
        return ""
    with contextlib.closing(_connect(db_path)) as con:
        row = con.execute("SELECT value FROM meta WHERE key = ?", (key,)).fetchone()
        return str(row["value"]) if row else ""


def get_stats(brain_root: Path) -> list[dict]:
    db_path = brain_root / ".memcore" / "index.db"
    if not db_path.exists():
        return []
    with contextlib.closing(_connect(db_path)) as con:
        rows = con.execute(
            """
            SELECT c.rel_path, c.slug, c.scope, c.project, c.type, c.title,
                   c.when_to_use, c.source_file, c.source_sha256, c.updated_at,
                   COALESCE(s.recall_count, 0) AS recall_count,
                   COALESCE(s.last_recalled, '') AS last_recalled
            FROM cards c
            LEFT JOIN card_stats s ON s.rel_path = c.rel_path
            ORDER BY recall_count DESC, c.rel_path ASC
            """
        ).fetchall()
        return [dict(r) for r in rows]
