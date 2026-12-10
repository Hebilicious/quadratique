from __future__ import annotations

import base64
import json
import tempfile
import unittest
from pathlib import Path

from qeval import multiplayer, sandbox


def _b64u_decode(segment: str) -> bytes:
    padding = "=" * (-len(segment) % 4)
    return base64.urlsafe_b64decode(segment + padding)


class TestMultiplayerHelpers(unittest.TestCase):
    def test_es256_keygen_and_jwt_signing(self) -> None:
        private_pem, jwks = multiplayer.generate_es256_keypair("test-kid-1")
        self.assertIn("BEGIN PRIVATE KEY", private_pem)
        self.assertEqual(len(jwks["keys"]), 1)
        jwk = jwks["keys"][0]
        self.assertEqual(jwk["kty"], "EC")
        self.assertEqual(jwk["crv"], "P-256")
        self.assertEqual(jwk["kid"], "test-kid-1")
        self.assertEqual(jwk["alg"], "ES256")

        token = multiplayer.sign_cf_access_jwt(
            private_pem,
            "test-kid-1",
            "https://issuer.example",
            "aud-eval",
            "alice@eval.invalid",
            "usr_alice",
            "Alice Admin",
            ttl_secs=600,
        )
        parts = token.split(".")
        self.assertEqual(len(parts), 3)
        header = json.loads(_b64u_decode(parts[0]))
        claims = json.loads(_b64u_decode(parts[1]))
        sig = _b64u_decode(parts[2])

        self.assertEqual(header, {"alg": "ES256", "kid": "test-kid-1", "typ": "JWT"})
        self.assertEqual(claims["iss"], "https://issuer.example")
        self.assertEqual(claims["aud"], ["aud-eval"])
        self.assertEqual(claims["sub"], "usr_alice")
        self.assertEqual(claims["email"], "alice@eval.invalid")
        self.assertEqual(claims["name"], "Alice Admin")
        self.assertEqual(claims["exp"] - claims["iat"], 600)
        self.assertEqual(claims["nbf"], claims["iat"] - 60)
        self.assertEqual(len(sig), 64)

    def test_history_double_claims_detection(self) -> None:
        clean_history = [
            {
                "issue": "TAL-1",
                "at": "2026-12-10T10:00:00Z",
                "author": {"name": "alice", "principal": {"kind": "user", "id": "usr_alice"}},
                "fields": [{"field": "claim", "after": json.dumps({"holder": "alice", "machine": "m-alice"})}],
            },
            {
                "issue": "TAL-1",
                "at": "2026-12-10T10:01:00Z",
                "author": {"name": "alice", "principal": {"kind": "user", "id": "usr_alice"}},
                "fields": [{"field": "claim", "after": None}],
            },
            {
                "issue": "TAL-1",
                "at": "2026-12-10T10:02:00Z",
                "author": {"name": "bob", "principal": {"kind": "user", "id": "usr_bob"}},
                "fields": [{"field": "claim", "after": {"holder": "bob", "machine": "m-bob"}}],
            },
            {
                "issue": "TAL-1",
                "at": "2026-12-10T10:03:00Z",
                "author": {"name": "quadratique"},
                "fields": [{"field": "claim", "after": None}],
            },
            {
                "issue": "TAL-1",
                "at": "2026-12-10T10:04:00Z",
                "author": {"name": "carol", "principal": {"kind": "user", "id": "usr_carol"}},
                "fields": [{"field": "claim", "after": json.dumps({"holder": "carol", "machine": "m-carol"})}],
            },
        ]
        clean_records = multiplayer.history_take_records(clean_history)
        self.assertEqual(len(clean_records), 5)
        self.assertEqual(
            {r["machine"] for r in clean_records if r["event"] == "take"},
            {"m-alice", "m-bob", "m-carol"},
        )
        self.assertEqual(multiplayer.check_history_double_claims(clean_records), [])

        overlapping_history = [
            {
                "issue": "TAL-2",
                "at": "2026-12-10T10:00:00Z",
                "author": {"name": "alice", "principal": {"kind": "user", "id": "usr_alice"}},
                "fields": [{"field": "claim", "after": {"holder": "alice"}}],
            },
            {
                "issue": "TAL-2",
                "at": "2026-12-10T10:00:05Z",
                "author": {"name": "bob", "principal": {"kind": "user", "id": "usr_bob"}},
                "fields": [{"field": "claim", "after": {"holder": "bob"}}],
            },
            {
                "issue": "TAL-2",
                "at": "2026-12-10T10:00:10Z",
                "author": {"name": "alice", "principal": {"kind": "user", "id": "usr_alice"}},
                "fields": [{"field": "claim", "after": None}],
            },
            {
                "issue": "TAL-2",
                "at": "2026-12-10T10:00:15Z",
                "author": {"name": "carol", "principal": {"kind": "user", "id": "usr_carol"}},
                "fields": [{"field": "claim", "after": {"holder": "carol"}}],
            },
        ]
        overlap_records = multiplayer.history_take_records(overlapping_history)
        doubles = multiplayer.check_history_double_claims(overlap_records)
        self.assertEqual(len(doubles), 2)
        self.assertEqual(doubles[0]["second"], "usr_bob")
        self.assertEqual(doubles[0]["held_by"], ["usr_alice"])
        self.assertEqual(doubles[1]["second"], "usr_carol")
        self.assertEqual(doubles[1]["held_by"], ["usr_bob"])

    def test_render_markdown_includes_phase1_and_phase2(self) -> None:
        sample = {
            "mode": "cloudflare",
            "phase1": {
                "auth_provisioning": {"passed": True, "distinctMachines": 3},
                "attribution": {"passed": False, "reason": "mismatch"},
            },
            "phase2": {
                "completedSpecs": ["t1", "t2", "t3", "t5", "t7", "t8"],
                "distinctPrincipals": ["usr_alice", "usr_bob", "usr_carol"],
                "distinctMachines": 3,
                "doubleClaimsHistory": [],
                "doubleClaimsTranscripts": [],
                "lostUpdates": {"lost": [], "checked": 6, "made": 6},
                "webhookMerge": {"issue": "TAL-1", "branch": "alice-w1"},
                "t4Status": "done",
                "wave1": {
                    "alice-w1": {
                        "user": "alice",
                        "principal": "usr_alice",
                        "branch": "alice-w1",
                        "turns": 9,
                        "completed": {"task": "TAL-1", "tests": {"passed": True}},
                    }
                },
                "wave2": {
                    "bob-w2": {
                        "user": "bob",
                        "principal": "usr_bob",
                        "branch": "bob-w2",
                        "turns": 7,
                        "completed": {"task": "TAL-2", "tests": {"passed": False}},
                    }
                },
            },
        }
        md = multiplayer.render_markdown(sample)
        self.assertIn("# Multiplayer Eval (cloudflare)", md)
        self.assertIn("| auth_provisioning | PASS |", md)
        self.assertIn("| attribution | FAIL |", md)
        self.assertIn("## Phase 2: Two Waves × Three Autonomous Users", md)
        self.assertIn("6 / 6 (`t1, t2, t3, t5, t7, t8`)", md)
        self.assertIn("| alice-w1 | alice | `usr_alice` | `alice-w1` | `TAL-1` | PASS | 9 |", md)
        self.assertIn("| bob-w2 | bob | `usr_bob` | `bob-w2` | `TAL-2` | FAIL | 7 |", md)


class TestLocalHostedMultiplayer(unittest.TestCase):
    def test_local_hosted_enter_cleans_up_on_failure(self) -> None:
        host = multiplayer.LocalHosted(Path("/nonexistent/quadratique-server"))
        with self.assertRaises(FileNotFoundError):
            host.__enter__()
        self.assertIsNone(host._tmp_dir)
        self.assertIsNone(host._jwks_server)
        self.assertIsNone(host._proc)

    def test_local_hosted_phase1(self) -> None:
        qbin = sandbox.build_quadratique()
        expected_checks = (
            "auth_provisioning",
            "attribution",
            "spoof_stripping",
            "human_user_scoping",
            "cross_user_held",
            "barrier_claim_races",
            "barrier_write_races",
            "permission_boundaries",
            "live_ws_and_revocation",
            "auth_preserving_reset",
        )
        with tempfile.TemporaryDirectory(prefix="qeval-mp-test-") as tmp:
            run_dir = Path(tmp) / "run"
            results = multiplayer.run_multiplayer(
                run_dir,
                qbin,
                local=True,
                rounds=3,
                skip_agents=True,
            )
            self.assertEqual(results["mode"], "local")
            self.assertIsNone(results["phase2"])
            self.assertEqual(set(results["phase1"]), set(expected_checks))
            for name in expected_checks:
                self.assertTrue(results["phase1"][name]["passed"], f"{name} failed: {results['phase1'][name]}")
            self.assertTrue((run_dir / "results.json").exists())
            self.assertTrue((run_dir / "multiplayer.md").exists())
