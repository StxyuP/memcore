import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from memcore.gate import AdmissionError
from memcore.mcp_server import handle_request
from memcore.store import BrainStore


class TestMemCore(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name) / "brain"
        self.store = BrainStore(self.root)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_admission_rejects_worklog_and_missing_when(self) -> None:
        with self.assertRaises(AdmissionError):
            self.store.save(
                project="demo-app",
                slug="round-23-log",
                card_type="fact",
                content="Demo Round 23: handler now has validators (commit 8b65da7 pushed).",
                when_to_use="When editing demo-app",
            )
        with self.assertRaises(AdmissionError):
            self.store.save(
                project="demo-app",
                slug="no-trigger",
                card_type="lesson",
                content="Always close SQLite connections before cleanup on Windows.",
                when_to_use="",
            )

    def test_upsert_by_slug_and_thai_trigram_search(self) -> None:
        res1 = self.store.save(
            project="demo-docs",
            slug="heading-style",
            card_type="preference",
            content="มาตรฐานการเขียนหัวข้อเอกสารต้องสั้นกระชับและตรงประเด็น",
            when_to_use="เมื่อเขียนหัวข้อเอกสารในโปรเจกต์ demo-docs",
        )
        self.assertEqual(res1["action"], "created")

        # Upsert same slug overwrites rather than stacking duplicates
        res2 = self.store.save(
            project="demo-docs",
            slug="heading-style",
            card_type="preference",
            content="มาตรฐานการเขียนหัวข้อเอกสารต้องสั้นกระชับและหลีกเลี่ยงศัพท์ฟุ่มเฟือย",
            when_to_use="เมื่อเขียนหัวข้อเอกสารในโปรเจกต์ demo-docs",
        )
        self.assertEqual(res2["action"], "updated")
        self.assertEqual(len(self.store.iter_cards()), 1)

        # Thai substring inside unspaced Thai phrase (where unicode61 fails, trigram succeeds)
        hits = self.store.read(query="หัวข้อ", project="demo-docs")
        self.assertEqual(hits["count"], 1)
        self.assertEqual(hits["results"][0]["slug"], "heading-style")

    def test_forget_archives_and_tombstone_vetoes_relearn(self) -> None:
        body = "Never hardcode delegation model in runner config; inherit active session model."
        self.store.save(
            project="core",
            slug="delegate-rule",
            card_type="rule",
            content=body,
            when_to_use="When configuring task delegation",
        )
        out = self.store.forget(project="core", slug="delegate-rule", reason="obsolete test")
        self.assertEqual(out["action"], "forgotten")
        self.assertTrue((self.root / out["archived_to"]).is_file())
        self.assertEqual(len(self.store.iter_cards()), 0)

        with self.assertRaises(AdmissionError):
            self.store.save(
                project="core",
                slug="delegate-rule-again",
                card_type="rule",
                content=body,
                when_to_use="When configuring task delegation",
            )

    def test_source_file_sha256_staleness_and_rebuild_idempotency(self) -> None:
        src = Path(self._tmp.name) / "sample.py"
        src.write_text("VALUE = 1\n", encoding="utf-8")

        self.store.save(
            project="memcore",
            slug="sample-fact",
            card_type="fact",
            content="sample.py defines VALUE = 1 as the baseline constant.",
            when_to_use="When reading sample.py constants",
            source_file=str(src),
        )
        card_before = self.store.read(project="memcore", slug="sample-fact")
        self.assertFalse(card_before["stale"])

        # Mutate source file -> card must immediately flag stale
        src.write_text("VALUE = 2\n", encoding="utf-8")
        card_after = self.store.read(project="memcore", slug="sample-fact")
        self.assertTrue(card_after["stale"])

        # Delete ephemeral index.db completely and rebuild from Markdown SoT
        (self.root / ".memcore" / "index.db").unlink()
        rebuilt = self.store.rebuild()
        self.assertEqual(rebuilt["cards_indexed"], 1)
        idx = self.store.read(project="memcore")
        self.assertIn("sample-fact", idx["index"])

    def test_mcp_exposes_exactly_three_tools(self) -> None:
        resp = handle_request(self.store, {"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
        names = [t["name"] for t in resp["result"]["tools"]]
        self.assertEqual(names, ["brain_read", "brain_save", "brain_forget"])

        save_resp = handle_request(
            self.store,
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "brain_save",
                    "arguments": {
                        "project": "core",
                        "slug": "machine-spec",
                        "type": "fact",
                        "content": "Workstation with 4-core CPU and 8GB RAM.",
                        "when_to_use": "When sizing local models or memory-heavy tools",
                    },
                },
            },
        )
        payload = json.loads(save_resp["result"]["content"][0]["text"])
        self.assertEqual(payload["action"], "created")

    def test_auto_rebuild_on_external_obsidian_edit(self) -> None:
        self.store.save(
            project="core",
            slug="obsidian-note",
            card_type="fact",
            content="Initial note content before manual Obsidian edit.",
            when_to_use="When testing external edits",
        )
        # Simulate user editing the Markdown file directly in Obsidian
        md_path = self.root / "core" / "obsidian-note.md"
        text = md_path.read_text(encoding="utf-8").replace("Initial note", "Edited in Obsidian")
        md_path.write_text(text, encoding="utf-8")

        # Next read must detect signature drift and auto-rebuild transparently
        hits = self.store.read(query="Obsidian")
        self.assertEqual(hits["count"], 1)
        self.assertIn("Edited in Obsidian", hits["results"][0]["content"])

        # Simulate user deleting the file directly in Obsidian
        md_path.unlink()
        hits_after = self.store.read(query="Obsidian")
        self.assertEqual(hits_after["count"], 0)

    def test_decay_archives_old_zero_recall_and_protects_core(self) -> None:
        self.store.save(
            project="demo-app",
            slug="old-unused",
            card_type="fact",
            content="Old project note that was never recalled once.",
            when_to_use="When checking legacy notes",
        )
        self.store.save(
            project="core",
            slug="standing-core-rule",
            card_type="rule",
            content="Standing core rule must never be archived by decay.",
            when_to_use="Always active",
        )
        # Backdate both cards to 2020-01-01
        for rel in ("projects/demo-app/old-unused.md", "core/standing-core-rule.md"):
            p = self.root / rel
            p.write_text(
                p.read_text(encoding="utf-8").replace('updated_at: "2026-', 'updated_at: "2020-'),
                encoding="utf-8",
            )

        dry = self.store.decay(days=60, dry_run=True)
        self.assertEqual(dry["count"], 1)
        self.assertEqual(dry["cards"][0]["slug"], "old-unused")

        real = self.store.decay(days=60, dry_run=False)
        self.assertEqual(real["count"], 1)
        self.assertTrue((self.root / "archive" / "decayed" / "demo-app__old-unused.md").is_file())
        self.assertTrue((self.root / "core" / "standing-core-rule.md").is_file())

    def test_auto_git_snapshot_preserves_version_history(self) -> None:
        self.store.ensure_layout()
        subprocess.run(["git", "-C", str(self.root), "init", "-b", "main"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["git", "-C", str(self.root), "config", "user.email", "test@example.com"], check=True)
        subprocess.run(["git", "-C", str(self.root), "config", "user.name", "Test"], check=True)

        self.store.save(
            project="demo-app",
            slug="api-rule",
            card_type="decision",
            content="Version 1: use REST JSON endpoints for all client calls.",
            when_to_use="When designing demo-app APIs",
        )
        self.store.save(
            project="demo-app",
            slug="api-rule",
            card_type="decision",
            content="Version 2: use stdio JSON-RPC for local agent calls.",
            when_to_use="When designing demo-app APIs",
        )
        log = subprocess.check_output(
            ["git", "-C", str(self.root), "log", "--oneline"], text=True
        ).strip().splitlines()
        self.assertEqual(len(log), 2)
        self.assertIn("brain(updated): projects/demo-app/api-rule.md", log[0])
        self.assertIn("brain(created): projects/demo-app/api-rule.md", log[1])


if __name__ == "__main__":
    unittest.main()
