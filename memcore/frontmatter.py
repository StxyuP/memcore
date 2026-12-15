"""Zero-dependency YAML frontmatter serializer and parser for Obsidian-friendly Markdown cards."""

from __future__ import annotations

import json
import re
from dataclasses import dataclass, field


@dataclass
class Card:
    slug: str
    scope: str  # "core", "lessons", or "projects/<name>"
    type: str
    project: str
    when_to_use: str
    content: str
    source_file: str = ""
    source_sha256: str = ""
    updated_at: str = ""
    tags: list[str] = field(default_factory=list)
    legacy_id: str = ""

    @property
    def title(self) -> str:
        for line in self.content.splitlines():
            s = line.strip().lstrip("#").strip()
            if s:
                return s[:100]
        return self.slug


def _yaml_str(val: str) -> str:
    return json.dumps(val or "", ensure_ascii=False)


def _parse_scalar(raw: str) -> str:
    raw = raw.strip()
    if not raw:
        return ""
    if (raw.startswith('"') and raw.endswith('"')) or (raw.startswith("'") and raw.endswith("'")):
        if raw.startswith('"'):
            try:
                return str(json.loads(raw))
            except json.JSONDecodeError:
                return raw[1:-1]
        return raw[1:-1]
    return raw


def _parse_list(raw: str) -> list[str]:
    raw = raw.strip()
    if raw.startswith("[") and raw.endswith("]"):
        inner = raw[1:-1].strip()
        if not inner:
            return []
        return [_parse_scalar(part) for part in inner.split(",") if part.strip()]
    return []


def render_card(card: Card) -> str:
    tags = card.tags or sorted({t for t in ("memcore", card.type, card.project) if t})
    tag_lines = "\n".join(f"  - {t}" for t in tags)
    lines = [
        "---",
        f"slug: {_yaml_str(card.slug)}",
        f"type: {_yaml_str(card.type)}",
        f"project: {_yaml_str(card.project)}",
        f"when_to_use: {_yaml_str(card.when_to_use)}",
        f"source_file: {_yaml_str(card.source_file)}",
        f"source_sha256: {_yaml_str(card.source_sha256)}",
        f"updated_at: {_yaml_str(card.updated_at)}",
    ]
    if card.legacy_id:
        lines.append(f"legacy_id: {_yaml_str(card.legacy_id)}")
    lines.append("tags:")
    lines.append(tag_lines)
    lines.append("---")
    lines.append("")
    lines.append(card.content.strip())
    lines.append("")
    return "\n".join(lines)


_FM_RE = re.compile(r"\A---\r?\n(.*?)\r?\n---\r?\n?", re.DOTALL)


def parse_card(text: str, *, slug: str, scope: str) -> Card:
    meta: dict[str, str] = {}
    tags: list[str] = []
    body = text

    m = _FM_RE.match(text)
    if m:
        fm_block = m.group(1)
        body = text[m.end() :]
        in_tags = False
        for line in fm_block.splitlines():
            if in_tags:
                stripped = line.strip()
                if stripped.startswith("- "):
                    tags.append(_parse_scalar(stripped[2:]))
                    continue
                in_tags = False
            if ":" not in line:
                continue
            key, val = line.split(":", 1)
            key = key.strip()
            val = val.strip()
            if key == "tags":
                if val.startswith("["):
                    tags = _parse_list(val)
                else:
                    in_tags = True
            else:
                meta[key] = _parse_scalar(val)

    return Card(
        slug=meta.get("slug") or slug,
        scope=scope,
        type=meta.get("type") or "fact",
        project=meta.get("project") or ("core" if scope == "core" else scope.split("/")[-1]),
        when_to_use=meta.get("when_to_use") or "",
        content=body.strip(),
        source_file=meta.get("source_file") or "",
        source_sha256=meta.get("source_sha256") or "",
        updated_at=meta.get("updated_at") or "",
        tags=tags,
        legacy_id=meta.get("legacy_id") or "",
    )
