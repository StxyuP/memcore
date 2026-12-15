"""Admission gate: rejects worklog noise, enforces when_to_use, and checks tombstones."""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path

VALID_TYPES = frozenset({"decision", "lesson", "preference", "fact", "rule"})

WORKLOG_PATTERNS = re.compile(
    r"\b("
    r"round\s+\d+|"
    r"chaos\s+round|"
    r"commit\s+[0-9a-f]{6,40}|"
    r"pr\s*#?\d+\s*(merged|opened|verified|closed)|"
    r"audit\s+round|"
    r"pushed\s+to\s+\w+|"
    r"live\s+smoke\s+pass"
    r")\b",
    re.IGNORECASE,
)

SLUG_CLEAN_RE = re.compile(r"[^a-z0-9-]+")


class AdmissionError(ValueError):
    """Raised when a memory fails admission criteria."""


def normalize_slug(raw: str) -> str:
    slug = SLUG_CLEAN_RE.sub("-", (raw or "").strip().lower()).strip("-")
    slug = re.sub(r"-{2,}", "-", slug)
    if not slug or len(slug) < 2:
        raise AdmissionError("slug must contain at least 2 ASCII alphanumeric characters")
    return slug[:64].rstrip("-")


def normalize_project(raw: str | None) -> str:
    if not raw or not raw.strip():
        return "core"
    proj = SLUG_CLEAN_RE.sub("-", raw.strip().lower()).strip("-")
    if not proj:
        return "core"
    return proj[:48].rstrip("-")


def claim_hash(content: str) -> str:
    normalized = re.sub(r"\s+", " ", (content or "").strip().lower())
    return hashlib.sha256(normalized.encode("utf-8")).hexdigest()[:16]


def load_tombstones(tombstone_path: Path) -> set[str]:
    if not tombstone_path.exists():
        return set()
    hashes: set[str] = set()
    for line in tombstone_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            rec = json.loads(line)
            if h := rec.get("claim_hash"):
                hashes.add(str(h))
        except json.JSONDecodeError:
            continue
    return hashes


def append_tombstone(tombstone_path: Path, content: str, slug: str, reason: str, timestamp: str) -> str:
    tombstone_path.parent.mkdir(parents=True, exist_ok=True)
    h = claim_hash(content)
    rec = {
        "claim_hash": h,
        "slug": slug,
        "reason": reason,
        "forgotten_at": timestamp,
    }
    with tombstone_path.open("a", encoding="utf-8") as fh:
        fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
    return h


def validate_admission(
    *,
    card_type: str,
    content: str,
    when_to_use: str,
    tombstone_path: Path,
) -> tuple[str, str, str]:
    ctype = (card_type or "").strip().lower()
    if ctype not in VALID_TYPES:
        raise AdmissionError(f"type must be one of {sorted(VALID_TYPES)}, got {card_type!r}")

    body = (content or "").strip()
    if len(body) < 12:
        raise AdmissionError("content is too short (minimum 12 characters)")

    wtu = (when_to_use or "").strip()
    if len(wtu) < 5:
        raise AdmissionError("when_to_use is required (describe when this memory should trigger)")

    if WORKLOG_PATTERNS.search(body):
        raise AdmissionError(
            "rejected worklog/commit summary: keep round/commit history in git log, not in Brain"
        )

    h = claim_hash(body)
    if h in load_tombstones(tombstone_path):
        raise AdmissionError(f"rejected by tombstone veto (claim_hash={h})")

    return ctype, body, wtu
