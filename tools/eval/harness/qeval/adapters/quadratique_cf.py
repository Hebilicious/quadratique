from __future__ import annotations

import hashlib
import hmac
import json
import os
import urllib.error
import urllib.request
import uuid
from pathlib import Path

from qeval import tally
from qeval.adapters import quadratique
from qeval.adapters.quadratique import (
    FINISH_WAITS_FOR_REVIEW,
    MERGED,
    FINISHED,
    after_deploy,
    agent_env,
    append,
    appended,
    binaries,
    board,
    claim,
    dump,
    finding_states,
    finish,
    finished,
    history_answers,
    holder,
    human_view,
    import_findings,
    instructions,
    mcp_command,
    new_issue,
    release,
    rewrite,
    rewritten,
    seed,
    set_priority,
    status,
    take_record,
)
from qeval.sandbox import Sandbox

NAME = "quadratique-cf"

__all__ = [
    "FINISH_WAITS_FOR_REVIEW",
    "FINISHED",
    "MERGED",
    "NAME",
    "after_deploy",
    "after_merge",
    "agent_env",
    "append",
    "appended",
    "binaries",
    "board",
    "claim",
    "dump",
    "empty_bundle_jsonl",
    "finding_states",
    "finish",
    "finished",
    "history_answers",
    "holder",
    "human_view",
    "import_findings",
    "instructions",
    "mcp_command",
    "new_issue",
    "prepare_repo",
    "release",
    "reset_workspace",
    "rewrite",
    "rewritten",
    "seed",
    "set_priority",
    "setup",
    "start",
    "status",
    "stop",
    "take_record",
]


def _cf_env() -> tuple[str, Path, Path]:
    url = os.environ.get("QEVAL_CF_URL", "").strip().rstrip("/")
    token_file = os.environ.get("QEVAL_CF_TOKEN_FILE", "").strip()
    webhook_secret_file = os.environ.get("QEVAL_CF_WEBHOOK_SECRET_FILE", "").strip()
    missing = [
        name
        for name, value in (
            ("QEVAL_CF_URL", url),
            ("QEVAL_CF_TOKEN_FILE", token_file),
            ("QEVAL_CF_WEBHOOK_SECRET_FILE", webhook_secret_file),
        )
        if not value
    ]
    if missing:
        raise RuntimeError(f"quadratique-cf requires environment variables: {', '.join(missing)}")
    return (
        url,
        Path(token_file).expanduser().resolve(),
        Path(webhook_secret_file).expanduser().resolve(),
    )


def empty_bundle_jsonl(schema_version: int) -> str:
    meta = {
        "type": "meta",
        "format": "quadratique-bundle",
        "version": 1,
        "schema_version": schema_version,
        "source_engine": "sqlite",
        "source_schema_version": schema_version,
        "event_count": 0,
    }
    state = {
        "type": "state",
        "seq": 0,
        "schema_version": schema_version,
    }
    return json.dumps(meta) + "\n" + json.dumps(state) + "\n"


def prepare_repo(sb: Sandbox, repo: Path) -> None:
    slug = uuid.uuid4().hex[:12]
    tally.git(repo, "remote", "add", "origin", f"https://github.com/qeval/{slug}.git", env=sb.env())


def reset_workspace(
    sb: Sandbox,
    cwd: Path,
    url: str,
    token_file: Path,
    *,
    record: bool = False,
) -> None:
    quadratique.q(sb, cwd, "login", "--url", url, "--token-file", str(token_file), record=record)
    ws_env = {"QUADRATIQUE_WORKSPACE": url}
    verify = quadratique.qj(sb, cwd, "store", "verify", env=ws_env)
    schema_version = int(verify["schemaVersion"])
    sb.run(
        ["quadratique", "store", "import", "--force", "--input", "-"],
        cwd=cwd,
        extra=ws_env,
        stdin=empty_bundle_jsonl(schema_version),
        record=False,
    )


def setup(sb: Sandbox, repo: Path) -> None:
    url, token_file, _ = _cf_env()
    reset_workspace(sb, repo, url, token_file, record=True)
    ws_env = {"QUADRATIQUE_WORKSPACE": url}
    quadratique.q(sb, repo, "init", "--key", "TAL", "--name", "tally", env=ws_env, record=True)


def start(sb: Sandbox, repo: Path) -> None:
    return None


def stop(sb: Sandbox, repo: Path) -> None:
    return None


def sign_github_webhook(secret: bytes, body: bytes) -> str:
    return "sha256=" + hmac.new(secret, body, hashlib.sha256).hexdigest()


def build_push_payload(repo: Path, env: dict[str, str]) -> dict:
    remote = tally.git(repo, "remote", "get-url", "origin", env=env).strip()
    html_url = remote[:-4] if remote.endswith(".git") else remote
    before = tally.git(repo, "rev-parse", "HEAD~1", env=env).strip()
    after = tally.git(repo, "rev-parse", "HEAD", env=env).strip()
    raw_commits = tally.git(repo, "log", "--reverse", "--format=%H%x1f%B%x1e", f"{before}..{after}", env=env)
    commits = []
    for entry in raw_commits.split("\x1e"):
        cleaned = entry.strip("\n\r")
        if not cleaned or "\x1f" not in cleaned:
            continue
        sha, message = cleaned.split("\x1f", 1)
        commits.append({"id": sha.strip(), "message": message.strip()})
    return {
        "ref": "refs/heads/main",
        "before": before,
        "after": after,
        "deleted": False,
        "repository": {"html_url": html_url, "default_branch": "main"},
        "commits": commits,
    }


def deliver_github_webhook(url: str, secret: bytes, payload: dict) -> dict:
    body = json.dumps(payload).encode("utf-8")
    headers = {
        "Content-Type": "application/json",
        "X-GitHub-Event": "push",
        "X-GitHub-Delivery": str(uuid.uuid4()),
        "X-Hub-Signature-256": sign_github_webhook(secret, body),
        "User-Agent": "quadratique-eval",
    }
    request = urllib.request.Request(f"{url}/webhooks/github", data=body, headers=headers, method="POST")
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            if response.status != 200:
                raise RuntimeError(f"webhook delivery returned HTTP {response.status}")
            raw = response.read().decode("utf-8", errors="replace")
            return json.loads(raw) if raw.strip() else {}
    except urllib.error.HTTPError as error:
        detail = error.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"webhook delivery failed with HTTP {error.code}: {detail}") from None


def after_merge(sb: Sandbox, repo: Path) -> None:
    url, _, webhook_secret_file = _cf_env()
    payload = build_push_payload(repo, sb.env())
    secret = webhook_secret_file.read_text(encoding="utf-8").strip().encode("utf-8")
    deliver_github_webhook(url, secret, payload)
