"""Minimal zero-dependency stdio MCP server exposing exactly 3 runtime tools."""

from __future__ import annotations

import json
import sys
from pathlib import Path

from . import __version__
from .gate import AdmissionError
from .store import BrainStore

TOOLS = [
    {
        "name": "brain_read",
        "description": (
            "Read MemCore Personal Brain. "
            "Without query/slug: returns compact index of core + project cards. "
            "With slug: reads a specific Markdown card (with staleness check). "
            "With query: searches across cards with Thai-safe FTS5 trigram."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "project": {"type": "string", "description": "Project name or 'core' / 'lessons'."},
                "query": {"type": "string", "description": "Search query (Thai or English)."},
                "slug": {"type": "string", "description": "Exact card slug to read."},
                "limit": {"type": "integer", "description": "Max search results (default 8)."},
            },
        },
    },
    {
        "name": "brain_save",
        "description": (
            "Upsert a verified Markdown card in MemCore Brain. "
            "Enforces admission gate: rejects worklogs/commit summaries and requires when_to_use."
        ),
        "inputSchema": {
            "type": "object",
            "required": ["project", "slug", "type", "content", "when_to_use"],
            "properties": {
                "project": {"type": "string", "description": "Target project name, 'core', or 'lessons'."},
                "slug": {"type": "string", "description": "Stable kebab-case topic slug (upserts if exists)."},
                "type": {
                    "type": "string",
                    "enum": ["decision", "lesson", "preference", "fact", "rule"],
                },
                "content": {"type": "string", "description": "Concise, concrete Markdown content."},
                "when_to_use": {"type": "string", "description": "Trigger condition describing when to recall this card."},
                "source_file": {"type": "string", "description": "Optional source file path for SHA-256 staleness tracking."},
            },
        },
    },
    {
        "name": "brain_forget",
        "description": "Archive a card out of active recall and record a tombstone veto so it is not re-learned.",
        "inputSchema": {
            "type": "object",
            "required": ["project", "slug", "reason"],
            "properties": {
                "project": {"type": "string"},
                "slug": {"type": "string"},
                "reason": {"type": "string"},
            },
        },
    },
]


def handle_request(store: BrainStore, msg: dict) -> dict | None:
    method = msg.get("method")
    req_id = msg.get("id")
    params = msg.get("params") or {}

    if method == "notifications/initialized":
        return None

    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": params.get("protocolVersion", "2024-11-05"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "memcore", "version": __version__},
            },
        }

    if method == "ping":
        return {"jsonrpc": "2.0", "id": req_id, "result": {}}

    if method == "tools/list":
        return {"jsonrpc": "2.0", "id": req_id, "result": {"tools": TOOLS}}

    if method == "tools/call":
        name = params.get("name")
        args = params.get("arguments") or {}
        try:
            if name == "brain_read":
                out = store.read(
                    project=args.get("project"),
                    query=args.get("query"),
                    slug=args.get("slug"),
                    limit=int(args.get("limit", 8)),
                )
            elif name == "brain_save":
                out = store.save(
                    project=args["project"],
                    slug=args["slug"],
                    card_type=args["type"],
                    content=args["content"],
                    when_to_use=args["when_to_use"],
                    source_file=args.get("source_file", ""),
                )
            elif name == "brain_forget":
                out = store.forget(
                    project=args["project"],
                    slug=args["slug"],
                    reason=args["reason"],
                )
            else:
                return {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "isError": True,
                        "content": [{"type": "text", "text": f"Unknown tool: {name}"}],
                    },
                }
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{"type": "text", "text": json.dumps(out, ensure_ascii=False, indent=2)}],
                },
            }
        except (AdmissionError, KeyError, FileNotFoundError, TimeoutError, ValueError) as exc:
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "isError": True,
                    "content": [{"type": "text", "text": f"error: {exc}"}],
                },
            }

    if req_id is None:
        return None

    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {"code": -32601, "message": f"Method not found: {method}"},
    }


def serve_stdio(brain_root: Path | None = None) -> None:
    store = BrainStore(brain_root)
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        resp = handle_request(store, msg)
        if resp is not None:
            sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    serve_stdio()

