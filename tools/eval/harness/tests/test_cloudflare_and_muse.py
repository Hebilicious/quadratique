from __future__ import annotations

import hashlib
import hmac
import json
import os
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from unittest import mock

from qeval import agents, report, sandbox, tally
from qeval.adapters import quadratique_cf


class EmptyBundleAndPayload(unittest.TestCase):
    def test_empty_bundle_jsonl_matches_bundle_contract(self):
        lines = quadratique_cf.empty_bundle_jsonl(7).splitlines()
        self.assertEqual(len(lines), 2)
        meta = json.loads(lines[0])
        state = json.loads(lines[1])
        self.assertEqual(meta["type"], "meta")
        self.assertEqual(meta["format"], "quadratique-bundle")
        self.assertEqual(meta["version"], 1)
        self.assertEqual(meta["schema_version"], 7)
        self.assertEqual(meta["event_count"], 0)
        self.assertEqual(state, {"type": "state", "seq": 0, "schema_version": 7})

    def test_after_merge_builds_signed_push_webhook_with_branch_refs(self):
        received = {}

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                length = int(self.headers["Content-Length"])
                raw = self.rfile.read(length)
                received["path"] = self.path
                received["event"] = self.headers["X-GitHub-Event"]
                received["delivery"] = self.headers["X-GitHub-Delivery"]
                received["sig"] = self.headers["X-Hub-Signature-256"]
                received["body"] = raw
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b"{}")

            def log_message(self, *args):
                pass

        server = HTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                repo = root / "tally"
                env = {
                    "PATH": os.environ["PATH"],
                    "GIT_AUTHOR_NAME": "a",
                    "GIT_AUTHOR_EMAIL": "a@example.invalid",
                    "GIT_COMMITTER_NAME": "a",
                    "GIT_COMMITTER_EMAIL": "a@example.invalid",
                }
                tally.create_repo(repo, env)
                sb = sandbox.Sandbox(root / "sb", "quadratique-cf", {}).create()
                try:
                    quadratique_cf.prepare_repo(sb, repo)
                    tally.git(repo, "checkout", "-q", "-b", "agent-a", env=env)
                    (repo / "tally" / "__init__.py").write_text('__version__ = "0.1.0"\n')
                    tally.git(repo, "commit", "-q", "-am", "Add version\n\nRefs: TAL-8", env=env)
                    tally.git(repo, "checkout", "-q", "main", env=env)
                    tally.git(repo, "merge", "-q", "--no-ff", "-m", "Merge agent-a", "agent-a", env=env)

                    token_file = root / "token"
                    secret_file = root / "secret"
                    token_file.write_text("bootstrap-secret-123456\n")
                    secret_file.write_text("webhook-secret-xyz\n")
                    with mock.patch.dict(os.environ, {
                        "QEVAL_CF_URL": f"http://127.0.0.1:{server.server_port}",
                        "QEVAL_CF_TOKEN_FILE": str(token_file),
                        "QEVAL_CF_WEBHOOK_SECRET_FILE": str(secret_file),
                    }):
                        quadratique_cf.after_merge(sb, repo)
                finally:
                    sb.remove()
        finally:
            server.shutdown()
            server.server_close()

        self.assertEqual(received["path"], "/webhooks/github")
        self.assertEqual(received["event"], "push")
        self.assertTrue(received["delivery"])
        expected_sig = "sha256=" + hmac.new(b"webhook-secret-xyz", received["body"], hashlib.sha256).hexdigest()
        self.assertEqual(received["sig"], expected_sig)
        payload = json.loads(received["body"])
        self.assertEqual(payload["ref"], "refs/heads/main")
        self.assertTrue(payload["repository"]["html_url"].startswith("https://github.com/qeval/"))
        self.assertFalse(payload["repository"]["html_url"].endswith(".git"))
        self.assertTrue(any("Refs: TAL-8" in c["message"] for c in payload["commits"]))


class MuseTranscriptAndCloudflareFamily(unittest.TestCase):
    def test_muse_command_and_transcript_normalize_for_quadratique_cf(self):
        cmd = agents.command(Path("/tmp/wt"), None, driver="muse", model="muse-spark-1.3", effort="medium")
        self.assertEqual(cmd[:5], ["muse", "exec", "--json", "--model", "muse-spark-1.3"])
        self.assertIn("--reasoning-effort", cmd)
        self.assertIn("--workspace", cmd)

        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            wt = root / "wt"
            (wt / ".agents" / "skills" / "quadratique").mkdir(parents=True)
            (wt / "AGENTS.md").write_text(tally.FILES["AGENTS.md"] + "\nWe use Quadratique.\n")
            (wt / ".agents" / "skills" / "quadratique" / "SKILL.md").write_text("# quadratique skill")

            transcript_path = root / "agent-a.jsonl"
            events = [
                {
                    "schema_version": 1,
                    "payload_type": "tool.result",
                    "_received": 10.0,
                    "payload": {
                        "call_id": "c1",
                        "text": "Read text file `AGENTS.md`.\n1| We use Quadratique.\n",
                        "correlation_facts": {"outcome": "success", "tool_name": "read_file"},
                    },
                },
                {
                    "schema_version": 1,
                    "payload_type": "tool.result",
                    "_received": 10.5,
                    "payload": {
                        "call_id": "c1b",
                        "text": "<read-skill-result name=\"quadratique\" status=\"ok\">\n<metadata>\npath: /tmp/wt/.agents/skills/quadratique/SKILL.md\n</metadata>\n# quadratique skill\n</read-skill-result>",
                        "correlation_facts": {"outcome": "success", "tool_name": "read_skill"},
                    },
                },
                {
                    "schema_version": 1,
                    "payload_type": "tool.result",
                    "_received": 11.0,
                    "payload": {
                        "call_id": "c2",
                        "text": json.dumps({
                            "command": "quadratique claim --issue TAL-1",
                            "output": json.dumps({"issue": {"id": "TAL-1", "claim": {"holder": {"name": "muse@agent-a"}}}}),
                            "exit_code": 0,
                        }),
                        "correlation_facts": {"outcome": "success", "tool_name": "bash"},
                    },
                },
                {
                    "schema_version": 1,
                    "payload_type": "tool.result",
                    "_received": 12.0,
                    "payload": {
                        "call_id": "c3",
                        "text": json.dumps({
                            "command": 'quadratique finish --issue TAL-1 --evidence "All unit tests passed locally"',
                            "output": json.dumps({"issue": {"id": "TAL-1", "status": "in-review"}}),
                            "exit_code": 0,
                        }),
                        "correlation_facts": {"outcome": "success", "tool_name": "bash"},
                    },
                },
                {
                    "schema_version": 1,
                    "payload_type": "run.usage",
                    "_received": 13.0,
                    "payload": {
                        "calls": 4,
                        "models": [{"input_tokens": 100, "cached_tokens": 40, "output_tokens": 25}],
                    },
                },
            ]
            transcript_path.write_text("\n".join(json.dumps(e) for e in events) + "\n")

            parsed = agents.read_transcript(transcript_path)
            self.assertIsNone(parsed["first_request_input"])
            self.assertEqual(parsed["turns"], 4)
            self.assertEqual(parsed["usage"], {"input_tokens": 100, "cache_read_input_tokens": 40, "output_tokens": 25})
            self.assertEqual(parsed["uses"][0]["input"]["file_path"], "/AGENTS.md")
            self.assertEqual(parsed["uses"][1]["input"]["file_path"], "/tmp/wt/.agents/skills/quadratique/SKILL.md")

            calls = agents.tracker_calls(parsed, "quadratique-cf", wt, None)
            reads = [c for c in calls if c["kind"] == "read"]
            self.assertEqual(reads[0]["input"]["files"], ["AGENTS.md"])
            self.assertEqual(reads[1]["input"]["files"], [".agents/skills/quadratique/SKILL.md"])
            self.assertEqual(agents.issues_by(calls, "quadratique-cf", "take"), [(11.0, "TAL-1")])
            self.assertEqual(agents.issues_by(calls, "quadratique-cf", "finish"), [(12.0, "TAL-1")])
            take_call = next(c for c in calls if c["t"] == 11.0)
            self.assertTrue(agents.took(take_call, "TAL-1", "quadratique-cf"))
            finish_call = next(c for c in calls if c["t"] == 12.0)
            self.assertEqual(
                agents.confirmed_texts(finish_call, "quadratique-cf"),
                [("TAL-1", ["All unit tests passed locally"], True)],
            )


class DynamicReport(unittest.TestCase):
    @staticmethod
    def _agent_run(first_request_input: int | None) -> dict:
        return {
            "sessions": {
                "agent-a": {
                    "completed": {"completed": True, "task": "t1"},
                    "double_claims": 0,
                    "lost_updates": {"lost": [], "checked": 1, "made": 1},
                    "tracker": {
                        "start_total": 39,
                        "instruction_reads": 0,
                        "schema_fetches": 0,
                        "instructions_command": {"lower": 0, "upper": 0},
                        "call_input": {"lower": 100, "upper": 100},
                        "call_output": {"lower": 50, "upper": 50},
                        "first_request_input": first_request_input,
                    },
                },
            },
            "double_claims_transcripts": 0,
        }

    def test_table_renders_local_and_cloudflare_comparison_without_changing_default_columns(self):
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            (run / "results.json").write_text(json.dumps({
                "setup": {
                    "quadratique": {"steps": ["quadratique server start", "quadratique init --key TAL --name tally"],
                                    "files": ["A\tAGENTS.md"]},
                    "quadratique-cf": {"steps": ["quadratique login ...", "quadratique init --key TAL --name tally"],
                                       "files": ["A\tAGENTS.md"]},
                },
            }))
            md = report.write(run)
        lines = md.splitlines()
        self.assertEqual(lines[0], "| Measure | Quadratique | Quadratique (Cloudflare) | Quadratique | How it was measured |")
        self.assertIn("tied with quadratique-cf", md)

    def test_first_request_input_none_renders_not_reported_without_false_win(self):
        with tempfile.TemporaryDirectory() as folder:
            both_none = Path(folder) / "both-none"
            both_none.mkdir()
            (both_none / "results.json").write_text(json.dumps({
                "agents": {
                    "quadratique": self._agent_run(None),
                    "quadratique-cf": self._agent_run(None),
                },
            }))
            md_none = report.write(both_none)

            mixed = Path(folder) / "mixed"
            mixed.mkdir()
            (mixed / "results.json").write_text(json.dumps({
                "agents": {
                    "quadratique": self._agent_run(12000),
                    "quadratique-cf": self._agent_run(None),
                },
            }))
            md_mixed = report.write(mixed)

        row_none = next(l for l in md_none.splitlines() if "First request's input tokens, as billed" in l)
        self.assertIn("| not reported | not reported |  |", row_none)

        row_mixed = next(l for l in md_mixed.splitlines() if "First request's input tokens, as billed" in l)
        self.assertIn("| 12,000 | not reported | quadratique-cf not compared (no value) |", row_mixed)


if __name__ == "__main__":
    unittest.main()
