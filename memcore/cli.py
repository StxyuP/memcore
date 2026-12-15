"""CLI entry point with single error boundary."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from .gate import AdmissionError
from .mcp_server import serve_stdio
from .store import BrainStore


def _print(obj: object) -> None:
    print(json.dumps(obj, ensure_ascii=False, indent=2))


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(prog="memcore", description="MemCore Personal Brain CLI")
    parser.add_argument("--brain", type=Path, default=None, help="Override brain directory (default ~/.memcore/brain)")
    sub = parser.add_subparsers(dest="cmd", required=True)

    sub.add_parser("mcp", help="Run stdio MCP server (3 tools)")
    sub.add_parser("rebuild", help="Rebuild ephemeral .memcore/index.db and hidden indexes")
    sub.add_parser("doctor", help="Audit brain health (stale files, missing triggers, cold cards)")

    p_grad = sub.add_parser("graduate", help="List high-recall project cards ready to graduate to core/skills")
    p_grad.add_argument("--min-recalls", type=int, default=20)

    p_decay = sub.add_parser("decay", help="Archive cold zero-recall cards older than N days (never touches core/)")
    p_decay.add_argument("--days", type=int, default=60)
    p_decay.add_argument("--dry-run", action="store_true")

    p_read = sub.add_parser("read", help="Read index, search cards, or open a card by slug")
    p_read.add_argument("--project", default=None)
    p_read.add_argument("--query", default=None)
    p_read.add_argument("--slug", default=None)
    p_read.add_argument("--limit", type=int, default=8)

    p_save = sub.add_parser("save", help="Upsert a Markdown card through the admission gate")
    p_save.add_argument("--project", required=True)
    p_save.add_argument("--slug", required=True)
    p_save.add_argument("--type", required=True)
    p_save.add_argument("--when", required=True)
    p_save.add_argument("--content", required=True)
    p_save.add_argument("--source-file", default="")

    p_forget = sub.add_parser("forget", help="Archive a card and record a tombstone veto")
    p_forget.add_argument("--project", required=True)
    p_forget.add_argument("--slug", required=True)
    p_forget.add_argument("--reason", required=True)

    args = parser.parse_args(argv)
    store = BrainStore(args.brain)

    try:
        if args.cmd == "mcp":
            serve_stdio(args.brain)
        elif args.cmd == "rebuild":
            _print(store.rebuild())
        elif args.cmd == "doctor":
            _print(store.doctor())
        elif args.cmd == "graduate":
            _print(store.graduate(min_recalls=args.min_recalls))
        elif args.cmd == "decay":
            _print(store.decay(days=args.days, dry_run=args.dry_run))
        elif args.cmd == "read":
            _print(store.read(project=args.project, query=args.query, slug=args.slug, limit=args.limit))
        elif args.cmd == "save":
            _print(
                store.save(
                    project=args.project,
                    slug=args.slug,
                    card_type=args.type,
                    content=args.content,
                    when_to_use=args.when,
                    source_file=args.source_file,
                )
            )
        elif args.cmd == "forget":
            _print(store.forget(project=args.project, slug=args.slug, reason=args.reason))
    except (AdmissionError, FileNotFoundError, TimeoutError, ValueError) as exc:
        sys.exit(f"error: {exc}")


if __name__ == "__main__":
    main()
