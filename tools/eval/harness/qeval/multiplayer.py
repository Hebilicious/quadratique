from __future__ import annotations

import json
import os
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
import uuid
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from qeval import agents, processes, sandbox, tally
from qeval.adapters import quadratique, quadratique_cf

USER_CODE_RE = re.compile(r"code:\s*([A-Z0-9]{4}-[A-Z0-9]{4})")

ES256_KEYGEN_JS = r"""
const { generateKeyPairSync } = require("crypto");
const kid = process.argv[1];
const { publicKey, privateKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
const jwk = publicKey.export({ format: "jwk" });
const privatePem = privateKey.export({ type: "pkcs8", format: "pem" });
const jwks = { keys: [{ kty: "EC", crv: "P-256", x: jwk.x, y: jwk.y, kid, alg: "ES256", use: "sig" }] };
process.stdout.write(JSON.stringify({ privatePem, jwks }));
"""

ES256_SIGN_JS = r"""
const fs = require("fs");
const crypto = require("crypto");
const input = JSON.parse(fs.readFileSync(0, "utf8"));
const b64u = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");
const now = Math.floor(Date.now() / 1000);
const header = { alg: "ES256", kid: input.kid, typ: "JWT" };
const claims = {
  iss: input.issuer,
  aud: [input.audience],
  sub: input.subject,
  email: input.email,
  name: input.name,
  iat: now,
  nbf: now - 60,
  exp: now + input.ttlSecs,
};
const signingInput = `${b64u(header)}.${b64u(claims)}`;
const sig = crypto.sign("sha256", Buffer.from(signingInput), {
  key: input.privatePem,
  dsaEncoding: "ieee-p1363",
});
process.stdout.write(`${signingInput}.${sig.toString("base64url")}`);
"""

WS_PROBE_JS = r"""
const fs = require("fs");
const cfg = JSON.parse(fs.readFileSync(0, "utf8"));
const ws = new WebSocket(cfg.wsUrl, {
  protocols: ["acidcat.events.v1"],
  headers: { Origin: cfg.origin },
});
const emit = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");
const guard = setTimeout(() => {
  emit({ type: "error", message: "ws_probe timed out" });
  process.exit(2);
}, cfg.timeoutMs || 30000);
guard.unref();
let subscribed = false;

ws.addEventListener("open", () => {
  ws.send(JSON.stringify({ type: "connection_init" }));
});
ws.addEventListener("message", (ev) => {
  const msg = JSON.parse(String(ev.data));
  if (msg.type === "connection_ack") {
    ws.send(JSON.stringify({ type: "subscribe", id: "mp-sub", event: "issue.changed", input: {} }));
    return;
  }
  if (msg.type === "subscribed" && !subscribed) {
    subscribed = true;
    emit({ type: "subscribed" });
    return;
  }
  if (msg.type === "next" || msg.type === "error") {
    emit(msg);
  }
});
ws.addEventListener("close", (ev) => {
  clearTimeout(guard);
  emit({ type: "closed", code: ev.code, reason: ev.reason });
  process.exit(0);
});
ws.addEventListener("error", () => {
  if (!subscribed) {
    emit({ type: "error", message: "websocket error" });
    process.exit(1);
  }
});
"""


@dataclass(frozen=True)
class UserSpec:
    key: str
    email: str
    subject: str
    display_name: str
    role: str


USERS = (
    UserSpec("alice", "alice@eval.invalid", "usr_alice", "Alice Admin", "admin"),
    UserSpec("bob", "bob@eval.invalid", "usr_bob", "Bob Member", "member"),
    UserSpec("carol", "carol@eval.invalid", "usr_carol", "Carol Member", "member"),
)


@dataclass
class MultiplayerTarget:
    url: str
    bootstrap_token: str
    webhook_secret: bytes
    issuer: str
    audience: str
    private_pem: str
    kid: str


@dataclass
class UserEnv:
    spec: UserSpec
    sb: sandbox.Sandbox
    repo: Path
    branch_prefix: str
    token_label: str = ""
    token: str = ""
    machine_id: str = ""

    def git_env(self) -> dict[str, str]:
        return _git_env(self.spec.key, self.spec.email, self.sb.env())

    def human_env(self) -> dict[str, str]:
        return {"USER": self.spec.key}

    def agent_env(self) -> dict[str, str]:
        return {**quadratique.AGENT, "USER": self.spec.key}


def _git_env(name: str, email: str, base: dict[str, str] | None = None) -> dict[str, str]:
    prefix = base if base is not None else {"PATH": sandbox.system_path(), "GIT_CONFIG_NOSYSTEM": "1"}
    return {
        **prefix,
        "GIT_AUTHOR_NAME": name,
        "GIT_AUTHOR_EMAIL": email,
        "GIT_COMMITTER_NAME": name,
        "GIT_COMMITTER_EMAIL": email,
    }


def _maintainer_env() -> dict[str, str]:
    return _git_env(tally.MAINTAINER[0], tally.MAINTAINER[1])


def _node_bin() -> str:
    return str(sandbox.launch_tool("node"))


def _node_run(script: str, *args: str, stdin: str = "") -> str:
    done = processes.run(
        [_node_bin(), "-e", script, *args],
        cwd=Path.cwd(),
        env={"PATH": sandbox.system_path()},
        stdin=stdin,
    )
    if done.returncode != 0:
        raise RuntimeError(f"node failed ({done.returncode}): {done.stderr}")
    return done.stdout


def generate_es256_keypair(kid: str = "mp-ec-1") -> tuple[str, dict]:
    out = _node_run(ES256_KEYGEN_JS, kid)
    data = json.loads(out)
    return data["privatePem"], data["jwks"]


def sign_cf_access_jwt(
    private_pem: str,
    kid: str,
    issuer: str,
    audience: str,
    email: str,
    subject: str,
    name: str,
    ttl_secs: int = 3600,
) -> str:
    payload = {
        "privatePem": private_pem,
        "kid": kid,
        "issuer": issuer,
        "audience": audience,
        "email": email,
        "subject": subject,
        "name": name,
        "ttlSecs": ttl_secs,
    }
    return _node_run(ES256_SIGN_JS, stdin=json.dumps(payload)).strip()


def _http_request(
    method: str,
    url: str,
    headers: dict[str, str] | None = None,
    body: bytes | None = None,
    timeout: float = 30.0,
) -> tuple[int, bytes]:
    merged = {"User-Agent": "quadratique-eval", **(headers or {})}
    req = urllib.request.Request(url, data=body, headers=merged, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status, resp.read()
    except urllib.error.HTTPError as err:
        try:
            return err.code, err.read()
        finally:
            err.close()


def _http_json(
    method: str,
    url: str,
    headers: dict[str, str] | None = None,
    payload: dict | list | None = None,
    timeout: float = 30.0,
) -> tuple[int, dict | list | str]:
    merged = dict(headers or {})
    body = None
    if payload is not None:
        body = json.dumps(payload).encode("utf-8")
        merged.setdefault("Content-Type", "application/json")
    status, raw = _http_request(method, url, headers=merged, body=body, timeout=timeout)
    text = raw.decode("utf-8", errors="replace")
    try:
        return status, json.loads(text)
    except ValueError:
        return status, text


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class LocalHosted:
    def __init__(self, server_bin: Path):
        self.server_bin = server_bin
        self.private_pem, self.jwks = generate_es256_keypair("mp-local-1")
        self.kid = "mp-local-1"
        self.audience = "quadratique-multiplayer-local"
        self.bootstrap_token = f"mp_boot_{uuid.uuid4().hex}"
        self.webhook_secret = f"mp_wh_{uuid.uuid4().hex}".encode("utf-8")
        self._tmp_dir: tempfile.TemporaryDirectory[str] | None = None
        self._jwks_server: ThreadingHTTPServer | None = None
        self._proc: processes.Owned | None = None
        self.target: MultiplayerTarget | None = None

    def __enter__(self) -> MultiplayerTarget:
        try:
            tmp = tempfile.TemporaryDirectory(prefix="qeval-mp-host-")
            self._tmp_dir = tmp
            root = Path(tmp.name)
            data_dir = root / "data"
            data_dir.mkdir(mode=0o700)
            data_dir.chmod(0o700)
            web_dir = root / "web"
            web_dir.mkdir()
            (web_dir / "index.html").write_text("<!doctype html><html><body>eval</body></html>")

            jwks_bytes = json.dumps(self.jwks).encode("utf-8")

            class Handler(BaseHTTPRequestHandler):
                def do_GET(self_req):
                    if self_req.path == "/jwks.json":
                        self_req.send_response(200)
                        self_req.send_header("Content-Type", "application/json")
                        self_req.send_header("Content-Length", str(len(jwks_bytes)))
                        self_req.end_headers()
                        self_req.wfile.write(jwks_bytes)
                        return
                    self_req.send_response(404)
                    self_req.end_headers()

                def log_message(self_req, *args):
                    pass

            jwks_server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
            self._jwks_server = jwks_server
            threading.Thread(target=jwks_server.serve_forever, daemon=True).start()
            jwks_origin = f"http://127.0.0.1:{jwks_server.server_port}"

            port = _free_port()
            url = f"http://127.0.0.1:{port}"
            env = {
                "PATH": sandbox.system_path(),
                "HOME": str(root),
                "QUADRATIQUE_BOOTSTRAP_TOKEN": self.bootstrap_token,
                "QUADRATIQUE_WEBHOOK_SECRET_GITHUB": self.webhook_secret.decode("utf-8"),
                "QUADRATIQUE_CF_ACCESS_ISSUER": jwks_origin,
                "QUADRATIQUE_CF_ACCESS_AUDIENCE": self.audience,
                "QUADRATIQUE_CF_ACCESS_JWKS_URL": f"{jwks_origin}/jwks.json",
                "QUADRATIQUE_DEVICE_POLL_INTERVAL_SECS": "1",
            }
            log_path = root / "server.log"
            staged_server = sandbox.stage_binary(self.server_bin, root / "quadratique-server")
            with log_path.open("w") as log_file:
                self._proc = processes.Owned(
                    [
                        str(staged_server),
                        "--behind-proxy",
                        "--listen",
                        f"127.0.0.1:{port}",
                        "--public-origin",
                        url,
                        "--data-dir",
                        str(data_dir),
                        "--web-dir",
                        str(web_dir),
                    ],
                    cwd=root,
                    env=env,
                    stderr=log_file,
                )

            deadline = time.monotonic() + 15.0
            while time.monotonic() < deadline:
                if self._proc.process.poll() is not None:
                    raise RuntimeError(f"local hosted server exited early:\n{log_path.read_text()}")
                try:
                    status, _ = _http_request("GET", f"{url}/health", timeout=2.0)
                    if status == 200:
                        self.target = MultiplayerTarget(
                            url=url,
                            bootstrap_token=self.bootstrap_token,
                            webhook_secret=self.webhook_secret,
                            issuer=jwks_origin,
                            audience=self.audience,
                            private_pem=self.private_pem,
                            kid=self.kid,
                        )
                        return self.target
                except OSError:
                    pass
                time.sleep(0.1)
            raise RuntimeError(f"timed out waiting for local hosted server:\n{log_path.read_text()}")
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def __exit__(self, *exc) -> None:
        if self._proc is not None:
            self._proc.stop()
            self._proc = None
        if self._jwks_server is not None:
            self._jwks_server.shutdown()
            self._jwks_server.server_close()
            self._jwks_server = None
        if self._tmp_dir is not None:
            self._tmp_dir.cleanup()
            self._tmp_dir = None


def remote_target_from_env() -> MultiplayerTarget:
    url, token_file, webhook_secret_file = quadratique_cf._cf_env()
    issuer = os.environ.get("QEVAL_CF_ACCESS_ISSUER", "").strip().rstrip("/")
    audience = os.environ.get("QEVAL_CF_ACCESS_AUDIENCE", "").strip()
    jwks_key_file = os.environ.get("QEVAL_CF_JWKS_KEY_FILE", "").strip()
    missing = [
        name
        for name, val in (
            ("QEVAL_CF_ACCESS_ISSUER", issuer),
            ("QEVAL_CF_ACCESS_AUDIENCE", audience),
            ("QEVAL_CF_JWKS_KEY_FILE", jwks_key_file),
        )
        if not val
    ]
    if missing:
        raise RuntimeError(f"qeval multiplayer requires environment variables: {', '.join(missing)}")
    kid = os.environ.get("QEVAL_CF_JWKS_KID", "mp-ec-1").strip() or "mp-ec-1"
    return MultiplayerTarget(
        url=url,
        bootstrap_token=token_file.read_text(encoding="utf-8").strip(),
        webhook_secret=webhook_secret_file.read_text(encoding="utf-8").strip().encode("utf-8"),
        issuer=issuer,
        audience=audience,
        private_pem=Path(jwks_key_file).expanduser().resolve().read_text(encoding="utf-8"),
        kid=kid,
    )


def _bearer_headers(token: str) -> dict[str, str]:
    return {"Authorization": f"Bearer {token}"}


def _config_dir(user: UserEnv) -> Path:
    return user.sb.home / ".config" / "quadratique"


def _read_user_credentials(user: UserEnv, url: str) -> tuple[str, str]:
    cfg_dir = _config_dir(user)
    ws_data = json.loads((cfg_dir / "workspaces.json").read_text(encoding="utf-8"))
    entry = ws_data["workspaces"][url]
    machine_id = (cfg_dir / "machine-id").read_text(encoding="utf-8").strip()
    return entry["token"], machine_id


def device_login_user(user: UserEnv, target: MultiplayerTarget, label: str) -> None:
    with processes.Owned(
        ["quadratique", "login", "--url", target.url, "--label", label, "--no-open"],
        cwd=user.repo,
        env=user.sb.env(user.human_env()),
        stderr=subprocess.STDOUT,
    ) as proc:
        user_code = None
        output_lines: list[str] = []
        deadline = time.monotonic() + 30.0
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                break
            try:
                line = proc.readline(remaining)
            except processes.Hang:
                break
            if not line:
                break
            output_lines.append(line)
            if m := USER_CODE_RE.search(line):
                user_code = m.group(1)
                break
        if not user_code:
            raise RuntimeError(
                f"{user.spec.key}: did not print device code:\n{''.join(output_lines)}{proc.output()}"
            )

        jwt = sign_cf_access_jwt(
            target.private_pem,
            target.kid,
            target.issuer,
            target.audience,
            user.spec.email,
            user.spec.subject,
            user.spec.display_name,
        )
        status, body = _http_json(
            "POST",
            f"{target.url}/auth/device/approve",
            headers={"Cf-Access-Jwt-Assertion": jwt},
            payload={"userCode": user_code, "approve": True},
        )
        _assert(
            status == 200 and isinstance(body, dict) and bool(body.get("approved")),
            f"{user.spec.key}: device approve returned HTTP {status}: {body}",
        )
        code = proc.wait(max(deadline - time.monotonic(), 5.0))
        if code != 0:
            raise RuntimeError(
                f"{user.spec.key}: login exited {code}:\n{''.join(output_lines)}{proc.output()}"
            )
    user.token_label = label
    user.token, user.machine_id = _read_user_credentials(user, target.url)


def _setup_clone(source: Path, dest: Path, canonical_remote: str, spec: UserSpec) -> None:
    env = _git_env(spec.key, spec.email)
    dest.parent.mkdir(parents=True, exist_ok=True)
    tally.git(dest.parent, "clone", "-q", str(source), str(dest), env=env)
    tally.git(dest, "remote", "rename", "origin", "sync", env=env)
    tally.git(dest, "remote", "add", "origin", canonical_remote, env=env)
    tally.git(dest, "config", "branch.main.remote", "origin", env=env)
    tally.git(dest, "config", "user.name", spec.key, env=env)
    tally.git(dest, "config", "user.email", spec.email, env=env)


def _assert(cond: bool, msg: str) -> None:
    if not cond:
        raise RuntimeError(msg)


def _capability(
    url: str,
    token: str,
    cap: str,
    payload: dict,
    extra_headers: dict[str, str] | None = None,
) -> tuple[int, dict | list | str]:
    headers = {**_bearer_headers(token), **(extra_headers or {})}
    return _http_json("POST", f"{url}/api/capabilities/{cap}", headers=headers, payload=payload)


def paginated_history(sb: sandbox.Sandbox, repo: Path, project: str = "TAL") -> list[dict]:
    items: list[dict] = []
    cursor: str | None = None
    while True:
        args = ["history", "query", "--project", project, "--limit", "200"]
        if cursor:
            args += ["--cursor", cursor]
        page = quadratique.qj(sb, repo, *args)
        items.extend(page.get("items") or [])
        cursor = page.get("nextCursor")
        if not cursor:
            return items


def _claim_machine(after: object) -> str:
    if isinstance(after, str):
        try:
            after = json.loads(after)
        except ValueError:
            return ""
    return after.get("machine", "") if isinstance(after, dict) else ""


def history_take_records(history_items: list[dict]) -> list[dict]:
    records: list[dict] = []
    for entry in history_items:
        for field in entry.get("fields") or []:
            if field.get("field") == "claim":
                author = entry.get("author") or {}
                principal = (author.get("principal") or {}).get("id") or ""
                after = field.get("after")
                rec = {
                    "issue": entry["issue"],
                    "at": entry["at"],
                    "author": author.get("name", ""),
                    "principal": principal,
                    "event": "take" if after else "end",
                }
                if after:
                    machine = _claim_machine(after)
                    if machine:
                        rec["machine"] = machine
                records.append(rec)
    return sorted(records, key=lambda r: r["at"])


def check_history_double_claims(records: list[dict]) -> list[dict]:
    holders: dict[str, set[str]] = {}
    doubles: list[dict] = []
    for rec in records:
        held = holders.setdefault(rec["issue"], set())
        who = rec["principal"] or rec["author"]
        if rec["event"] == "end":
            if rec.get("principal") or rec.get("author") != "quadratique":
                held.discard(who)
            else:
                held.clear()
            continue
        other = held - {who}
        if other:
            doubles.append({"issue": rec["issue"], "second": who, "held_by": sorted(other), "at": rec["at"]})
        held.add(who)
    return doubles


def _reset_remote_workspace(
    run: Path,
    name: str,
    repo: Path,
    quadratique_bin: Path,
    target: MultiplayerTarget,
) -> None:
    sb = sandbox.Sandbox(run / name, quadratique_cf.NAME, quadratique_cf.binaries(quadratique_bin)).create()
    try:
        token_file = sb.root / "boot.token"
        token_file.write_text(target.bootstrap_token + "\n", encoding="utf-8")
        token_file.chmod(0o600)
        quadratique_cf.reset_workspace(sb, repo, target.url, token_file)
    finally:
        sb.remove()


def _clear_allowlist(url: str, token: str, login: str) -> None:
    status, body = _http_json(
        "DELETE",
        f"{url}/auth/allowlist/{login}",
        headers=_bearer_headers(token),
    )
    _assert(status in (200, 404), f"allowlist clear {login} failed ({status}): {body}")


def _add_allowlist(url: str, token: str, login: str, role: str) -> None:
    status, body = _http_json(
        "POST",
        f"{url}/auth/allowlist",
        headers=_bearer_headers(token),
        payload={"login": login, "role": role},
    )
    _assert(status in (200, 201), f"allowlist add {login} failed ({status}): {body}")


def _create_issue(
    user: UserEnv,
    title: str,
    priority: int,
    description: str,
    acceptance: str,
    extra: tuple[str, ...] = (),
) -> dict:
    return quadratique.qj(
        user.sb,
        user.repo,
        "create",
        "--title",
        title,
        "--priority",
        str(priority),
        "--description",
        description,
        "--acceptance",
        acceptance,
        *extra,
        env=user.human_env(),
    )["issue"]


def _assert_refused(user: UserEnv, args: tuple[str, ...], env: dict[str, str], tag: str) -> None:
    res = quadratique.q(user.sb, user.repo, *args, env=env, check=False)
    combined = res.stdout + res.stderr
    _assert(res.returncode != 0 and tag in combined, f"expected {tag} for {user.spec.key} {args}: {combined}")


def _sync_branch(repo: Path, branch: str, env: dict[str, str]) -> None:
    tally.git(repo, "fetch", "-q", "sync", "main", env=env)
    tally.git(repo, "checkout", "-q", "--no-track", "-B", branch, "sync/main", env=env)


def _provision_user(
    run: Path,
    origin_bare: Path,
    canonical_remote: str,
    spec: UserSpec,
    target: MultiplayerTarget,
    quadratique_bin: Path,
) -> UserEnv:
    sb = sandbox.Sandbox(run / "users" / spec.key, quadratique_cf.NAME, quadratique_cf.binaries(quadratique_bin)).create()
    repo = run / "users" / spec.key / f"{spec.key}-repo"
    _setup_clone(origin_bare, repo, canonical_remote, spec)
    user = UserEnv(spec=spec, sb=sb, repo=repo, branch_prefix=spec.key)
    device_login_user(user, target, f"{spec.key}-cli")
    return user


def _init_tally_project(
    alice: UserEnv,
    maintainer_repo: Path,
    maintainer_env: dict[str, str],
    target: MultiplayerTarget,
    commit_msg: str,
) -> None:
    quadratique.q(
        alice.sb,
        alice.repo,
        "init",
        "--key",
        "TAL",
        "--name",
        "tally",
        env={**alice.human_env(), "QUADRATIQUE_WORKSPACE": target.url},
        record=True,
    )
    if tally.commit_all(alice.repo, alice.git_env(), commit_msg):
        tally.git(alice.repo, "push", "-q", "sync", "main", env=alice.git_env())
        _sync_branch(maintainer_repo, "main", maintainer_env)


def _run_barrier(users: dict[str, UserEnv], fn) -> None:
    barrier = threading.Barrier(len(users))
    errors: list[BaseException] = []

    def target(key: str, user: UserEnv) -> None:
        try:
            barrier.wait(timeout=30.0)
            fn(key, user)
        except BaseException as exc:
            errors.append(exc)

    threads = [threading.Thread(target=target, args=(k, u)) for k, u in users.items()]
    for t in threads:
        t.start()
    for t in threads:
        t.join(timeout=90.0)
    if any(t.is_alive() for t in threads):
        raise RuntimeError("barrier thread timed out")
    if errors:
        raise errors[0]


def _ws_live_and_revocation_check(
    alice: UserEnv,
    carol: UserEnv,
    target: MultiplayerTarget,
) -> dict:
    status, ticket_body = _http_json(
        "POST",
        f"{target.url}/auth/ws-ticket",
        headers=_bearer_headers(carol.token),
    )
    _assert(status == 200 and isinstance(ticket_body, dict) and ticket_body.get("ticket"),
            f"ws-ticket failed ({status}): {ticket_body}")
    ws_base = target.url.replace("https://", "wss://").replace("http://", "ws://")
    ws_url = f"{ws_base}/web/events?ticket={ticket_body['ticket']}"

    with processes.Owned(
        [_node_bin(), "-e", WS_PROBE_JS],
        cwd=alice.repo,
        env={"PATH": sandbox.system_path()},
        stdin=True,
    ) as proc:
        proc.write(json.dumps({"wsUrl": ws_url, "origin": target.url, "timeoutMs": 30000}), 10.0)
        proc.close_stdin()

        def next_msg(want_type: str | None = None, match_issue: str | None = None) -> dict:
            deadline = time.monotonic() + 25.0
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    break
                try:
                    line = proc.readline(remaining)
                except processes.Hang:
                    break
                if not line:
                    break
                msg = json.loads(line)
                if msg.get("type") == "error":
                    raise RuntimeError(f"ws_probe error: {msg}")
                if match_issue and msg.get("type") == "next":
                    if match_issue in json.dumps(msg):
                        return msg
                elif want_type and msg.get("type") == want_type:
                    return msg
            raise RuntimeError(f"timed out waiting for WS {want_type or match_issue}: {proc.errors()}")

        next_msg(want_type="subscribed")
        live_issue = _create_issue(alice, "Live WS check", 3, "triggers issue.changed", "received on WS")["id"]
        next_msg(match_issue=live_issue)

        del_status, del_body = _http_json(
            "DELETE",
            f"{target.url}/auth/allowlist/{carol.spec.email}",
            headers=_bearer_headers(alice.token),
        )
        _assert(
            del_status == 200 and isinstance(del_body, dict) and del_body.get("revokedTokens", 0) >= 1,
            f"allowlist removal failed ({del_status}): {del_body}",
        )
        closed = next_msg(want_type="closed")
        proc.wait(10.0)

    carol_after = quadratique.q(carol.sb, carol.repo, "project", "list", env=carol.human_env(), check=False)
    _assert(carol_after.returncode != 0, "revoked carol token unexpectedly succeeded")
    return {"liveIssue": live_issue, "closed": closed, "revokedCliExit": carol_after.returncode}


def run_scripted_checks(
    run: Path,
    target: MultiplayerTarget,
    quadratique_bin: Path,
    rounds: int,
) -> tuple[dict, dict[str, UserEnv], Path, Path, str]:
    checks: dict[str, dict] = {}
    origin_bare = run / "origin.git"
    maintainer_env = _maintainer_env()
    tally.git(run, "init", "-q", "--bare", "-b", "main", str(origin_bare), env=maintainer_env)
    canonical_remote = f"https://github.com/qeval/{uuid.uuid4().hex[:12]}.git"

    maintainer_repo = run / "maintainer-repo"
    tally.create_repo(maintainer_repo, maintainer_env)
    tally.git(maintainer_repo, "remote", "add", "sync", str(origin_bare), env=maintainer_env)
    tally.git(maintainer_repo, "remote", "add", "origin", canonical_remote, env=maintainer_env)
    tally.git(maintainer_repo, "push", "-q", "sync", "main", env=maintainer_env)

    _reset_remote_workspace(run, "bootstrap", maintainer_repo, quadratique_bin, target)

    for spec in USERS:
        _clear_allowlist(target.url, target.bootstrap_token, spec.email)
        _add_allowlist(target.url, target.bootstrap_token, spec.email, spec.role)

    users: dict[str, UserEnv] = {}
    alice = _provision_user(run, origin_bare, canonical_remote, USERS[0], target, quadratique_bin)
    _init_tally_project(alice, maintainer_repo, maintainer_env, target, "Use Quadratique for issues")
    users[USERS[0].key] = alice

    for spec in USERS[1:]:
        users[spec.key] = _provision_user(run, origin_bare, canonical_remote, spec, target, quadratique_bin)

    bob, carol = users["bob"], users["carol"]
    machines = {u.spec.key: u.machine_id for u in users.values()}
    _assert(len(set(machines.values())) == 3 and all(machines.values()), f"expected 3 distinct machine IDs: {machines}")
    checks["auth_provisioning"] = {"passed": True, "users": list(users), "distinctMachines": len(set(machines.values()))}

    attributed = {}
    for key, user in users.items():
        created = _create_issue(user, f"Attributed to {key}", 3, f"created by {key}", "recorded with principal")
        shown = quadratique.qj(user.sb, user.repo, "show", "--issue", created["id"], env=user.human_env())["issue"]
        _assert(
            shown["createdBy"]["principal"] == {"kind": "user", "id": user.spec.subject},
            f"unexpected principal for {key}: {shown['createdBy']}",
        )
        attributed[key] = {"issue": created["id"], "principal": shown["createdBy"]["principal"], "name": shown["createdBy"]["name"]}
    checks["attribution"] = {"passed": True, "created": attributed}

    spoof_status, spoof_body = _capability(
        target.url,
        bob.token,
        "issue.create",
        {"project": "TAL", "title": "Spoof probe", "acceptance": "principal stripped"},
        extra_headers={
            "Quadratique-Actor": json.dumps({
                "kind": "human",
                "name": "bob",
                "principal": {"kind": "user", "id": "usr_alice"},
            })
        },
    )
    _assert(spoof_status == 200 and isinstance(spoof_body, dict) and spoof_body.get("ok"),
            f"spoof probe failed ({spoof_status}): {spoof_body}")
    spoof_id = spoof_body["value"]["issue"]["id"]
    spoof_shown = quadratique.qj(alice.sb, alice.repo, "show", "--issue", spoof_id, env=alice.human_env())["issue"]
    _assert(
        spoof_shown["createdBy"]["principal"] == {"kind": "user", "id": bob.spec.subject},
        f"spoof principal leaked: {spoof_shown['createdBy']}",
    )
    checks["spoof_stripping"] = {"passed": True, "issue": spoof_id, "principal": spoof_shown["createdBy"]["principal"]}

    human_scoped = _create_issue(
        alice,
        "Alice only decision",
        1,
        "only alice",
        "scoped to usr_alice",
        ("--assignee", json.dumps({"kind": "human", "user": alice.spec.subject})),
    )
    hs_id = human_scoped["id"]
    alice_ready = {i["id"] for i in quadratique.qj(alice.sb, alice.repo, "issue", "ready", "--limit", "50", env=alice.human_env())["items"]}
    bob_ready = {i["id"] for i in quadratique.qj(bob.sb, bob.repo, "issue", "ready", "--limit", "50", env=bob.human_env())["items"]}
    _assert(hs_id in alice_ready and hs_id not in bob_ready, f"ready scoping failed: alice={alice_ready}, bob={bob_ready}")
    bob_listed = quadratique.qj(bob.sb, bob.repo, "issue", "list", "--where", f"id={hs_id}", env=bob.human_env())["items"][0]
    _assert(not bob_listed["ready"] and "assigned" in bob_listed["notReady"], f"expected assigned notReady for bob: {bob_listed}")
    _assert_refused(bob, ("claim", "--issue", hs_id), bob.human_env(), '"NotReady"')
    _assert_refused(bob, ("claim", "--issue", hs_id), bob.agent_env(), '"NotReady"')
    _assert_refused(
        bob,
        ("issue", "update", "--issue", hs_id, "--revision", str(human_scoped["revision"]), "--status", "in-progress"),
        bob.agent_env(),
        '"HumanOnly"',
    )
    checks["human_user_scoping"] = {"passed": True, "issue": hs_id}

    held_issue = _create_issue(alice, "Cross-user held test", 2, "held by alice", "bob cannot steal")["id"]
    for key, user in users.items():
        tally.git(user.repo, "checkout", "-q", "-B", f"{key}-hold", "main", env=user.git_env())
    quadratique.q(alice.sb, alice.repo, "claim", "--issue", held_issue, env=alice.human_env())
    for verb_args in (
        ("claim", "--issue", held_issue),
        ("release", "--issue", held_issue, "--reason", "steal"),
        ("finish", "--issue", held_issue, "--evidence", "stolen"),
    ):
        _assert_refused(bob, verb_args, bob.agent_env(), '"Held"')
    checks["cross_user_held"] = {"passed": True, "issue": held_issue}

    double_claims = 0
    claim_errors = 0
    claim_winners: dict[str, int] = {k: 0 for k in users}
    for idx in range(rounds):
        race_id = _create_issue(alice, f"MP race {idx}", 2, "three-way race", "one winner")["id"]
        outcomes: dict[str, tuple[str, str]] = {}

        def race_claim(key: str, user: UserEnv, target_id: str = race_id, bucket: dict = outcomes) -> None:
            done = quadratique.q(user.sb, user.repo, "claim", "--issue", target_id, env=user.human_env(), check=False)
            combined = done.stdout + done.stderr
            if done.returncode == 0:
                bucket[key] = ("ok", combined)
            elif '"Held"' in combined:
                bucket[key] = ("refused", combined)
            else:
                bucket[key] = ("error", combined)

        _run_barrier(users, race_claim)
        ok_users = [k for k, (st, _) in outcomes.items() if st == "ok"]
        ref_users = [k for k, (st, _) in outcomes.items() if st == "refused"]
        err_users = {k: text for k, (st, text) in outcomes.items() if st == "error"}
        if err_users:
            claim_errors += len(err_users)
        if len(ok_users) != 1 or len(ref_users) != 2 or err_users:
            if len(ok_users) > 1:
                double_claims += 1
            raise RuntimeError(f"race {idx} invalid outcomes: ok={ok_users}, ref={ref_users}, err={err_users}")
        winner = ok_users[0]
        claim_winners[winner] += 1
        shown = quadratique.qj(alice.sb, alice.repo, "show", "--issue", race_id, env=alice.human_env())["issue"]
        _assert(
            shown["claim"]["holder"]["principal"] == {"kind": "user", "id": users[winner].spec.subject},
            f"winner mismatch on {race_id}: {shown['claim']}",
        )
    checks["barrier_claim_races"] = {
        "passed": double_claims == 0 and claim_errors == 0,
        "rounds": rounds,
        "doubleClaims": double_claims,
        "errors": claim_errors,
        "winners": claim_winners,
    }

    write_rounds = max(rounds // 2, 1)
    lost_writes = 0
    write_errors = 0
    stale_refusals = 0
    for kind in ("append", "rewrite"):
        for idx in range(write_rounds):
            w_issue = _create_issue(alice, f"MP {kind} {idx}", 2, "initial", "no lost updates")
            wid, rev = w_issue["id"], str(w_issue["revision"])
            w_out: dict[str, tuple[str, str]] = {}

            def race_write(
                key: str,
                user: UserEnv,
                w_kind: str = kind,
                w_idx: int = idx,
                target_id: str = wid,
                target_rev: str = rev,
                bucket: dict = w_out,
            ) -> None:
                marker = f"{w_kind}-{key}-{w_idx}"
                flag = "--notes" if w_kind == "append" else "--description"
                val = marker if w_kind == "append" else f"initial\n{marker}"
                done = quadratique.q(
                    user.sb,
                    user.repo,
                    "issue",
                    "update",
                    "--issue",
                    target_id,
                    "--revision",
                    target_rev,
                    flag,
                    val,
                    env=user.human_env(),
                    check=False,
                )
                combined = done.stdout + done.stderr
                if done.returncode == 0:
                    bucket[key] = ("ok", marker)
                elif '"Stale"' in combined:
                    bucket[key] = ("refused", marker)
                else:
                    bucket[key] = ("error", combined)

            _run_barrier(users, race_write)
            for st, info in w_out.values():
                if st == "refused":
                    stale_refusals += 1
                elif st == "error":
                    write_errors += 1
                    raise RuntimeError(f"write race {kind} {idx} error: {info}")
            stored = quadratique.appended(alice.sb, alice.repo, wid) if kind == "append" else quadratique.rewritten(alice.sb, alice.repo, wid)
            for st, marker in w_out.values():
                if st == "ok" and marker not in stored:
                    lost_writes += 1
            _assert(sum(1 for st, _ in w_out.values() if st == "ok") == 1, f"expected 1 CAS winner on {kind} {idx}: {w_out}")
    checks["barrier_write_races"] = {
        "passed": lost_writes == 0 and write_errors == 0,
        "roundsPerKind": write_rounds,
        "lostUpdates": lost_writes,
        "staleRefusals": stale_refusals,
        "errors": write_errors,
    }

    admin_routes = [
        ("GET", "/auth/allowlist", None),
        ("POST", "/auth/allowlist", {"login": "intruder@eval.invalid", "role": "member"}),
        ("DELETE", f"/auth/allowlist/{carol.spec.email}", None),
        ("GET", "/api/store/verify", None),
        ("GET", "/api/store/export", None),
        ("POST", "/api/store/import", {"raw": "invalid"}),
    ]
    member_statuses = {}
    for method, route, payload in admin_routes:
        if route == "/api/store/import":
            st, _ = _http_request(method, f"{target.url}{route}", headers=_bearer_headers(bob.token), body=b"{}")
        else:
            st, _ = _http_json(method, f"{target.url}{route}", headers=_bearer_headers(bob.token), payload=payload)
        _assert(st == 403, f"expected 403 for member on {method} {route}, got {st}")
        member_statuses[f"{method} {route}"] = st

    bob_tokens = [item["label"] for item in quadratique.qj(bob.sb, bob.repo, "token", "list", env=bob.human_env())["items"]]
    _assert(bob_tokens == ["bob-cli"], f"unexpected token list for bob: {bob_tokens}")
    bob_revoke = quadratique.qj(bob.sb, bob.repo, "token", "revoke", "--label", "alice-cli", env=bob.human_env())
    _assert(bob_revoke.get("revoked") is False, f"bob revoked alice's token: {bob_revoke}")
    quadratique.qj(alice.sb, alice.repo, "project", "list", env=alice.human_env())
    checks["permission_boundaries"] = {
        "passed": True,
        "member403Routes": member_statuses,
        "bobTokenList": bob_tokens,
    }

    ws_res = _ws_live_and_revocation_check(alice, carol, target)
    _add_allowlist(target.url, alice.token, carol.spec.email, carol.spec.role)
    device_login_user(carol, target, "carol-cli-2")
    quadratique.qj(carol.sb, carol.repo, "project", "list", env=carol.human_env())
    checks["live_ws_and_revocation"] = {"passed": True, **ws_res, "reInvitedLabel": carol.token_label}

    _reset_remote_workspace(run, "bootstrap-reset", maintainer_repo, quadratique_bin, target)

    preserved_tokens = {}
    for key, user in users.items():
        listed_projects = quadratique.qj(user.sb, user.repo, "project", "list", env=user.human_env())
        preserved_tokens[key] = len(listed_projects.get("items") or [])
        _assert(preserved_tokens[key] == 0, f"expected clean board after reset for {key}: {listed_projects}")

    tally.git(alice.repo, "checkout", "-q", "main", env=alice.git_env())
    _init_tally_project(alice, maintainer_repo, maintainer_env, target, "Ensure Quadratique setup")
    ids = quadratique.seed(alice.sb, alice.repo, human_user=alice.spec.subject)
    for user in users.values():
        _sync_branch(user.repo, "main", user.git_env())
    checks["auth_preserving_reset"] = {"passed": True, "preservedUsers": list(preserved_tokens), "seededIssues": ids}

    return checks, users, origin_bare, maintainer_repo, canonical_remote


def _run_wave(
    wave_num: int,
    run: Path,
    users: dict[str, UserEnv],
    origin_bare: Path,
    base_commit: str,
    driver: str,
    model: str | None,
    effort: str | None,
    on_started=None,
) -> tuple[dict[str, dict], dict[str, str]]:
    wave_dir = run / f"wave{wave_num}"
    wave_dir.mkdir(parents=True, exist_ok=True)
    branches: dict[str, str] = {}
    cmds: dict[str, list[str]] = {}
    envs: dict[str, dict[str, str]] = {}

    for key, user in users.items():
        branch = f"{key}-w{wave_num}"
        branches[key] = branch
        _sync_branch(user.repo, branch, user.git_env())
        mcp_cfg = user.repo / ".mcp.json"
        cmds[key] = agents.command(
            user.repo,
            mcp_cfg if mcp_cfg.exists() else None,
            driver=driver,
            model=model,
            effort=effort,
        )
        envs[key] = {**agents.session_env(user.sb), "USER": user.spec.key}

    (wave_dir / "command.json").write_text(json.dumps({"driver": driver, "commands": cmds, "branches": branches}, indent=2))

    raw_runs: dict[str, dict] = {}
    done_event = threading.Event()
    watcher_result: dict[str, object] = {}

    def drive_one(key: str, user: UserEnv) -> None:
        raw_runs[key] = agents._drive(cmds[key], user.repo, envs[key], wave_dir / f"{key}.jsonl")

    threads = [threading.Thread(target=drive_one, args=(k, u)) for k, u in users.items()]
    watcher_thread = None
    if on_started is not None:
        watcher_thread = threading.Thread(target=lambda: watcher_result.update(on_started(done_event)))
        watcher_thread.start()

    [t.start() for t in threads]
    [t.join() for t in threads]
    done_event.set()
    if watcher_thread is not None:
        watcher_thread.join()

    if watcher_result.get("error"):
        raise RuntimeError(f"wave {wave_num} mid-run hook failed: {watcher_result['error']}")

    alice = users["alice"]
    board = quadratique_cf.board(alice.sb, alice.repo)
    sessions: dict[str, dict] = {}
    for key, user in users.items():
        session_key = f"{key}-w{wave_num}"
        transcript = agents.read_transcript(wave_dir / f"{key}.jsonl")
        calls = agents.tracker_calls(transcript, quadratique_cf.NAME, user.repo, None)
        start = agents.start_context(transcript, user.repo, quadratique_cf.NAME, None)
        comp = agents.verify_completion(
            quadratique_cf,
            user.sb,
            user.repo,
            branches[key],
            base_commit,
            calls,
            board,
            check_name=session_key,
        )
        sessions[session_key] = {
            **raw_runs[key],
            "user": key,
            "principal": user.spec.subject,
            "machineId": user.machine_id,
            "branch": branches[key],
            "usage": transcript["usage"],
            "cost_usd": transcript["cost_usd"],
            "turns": transcript["turns"],
            "tracker": agents.tracker_tokens(transcript, calls, quadratique_cf.NAME, start),
            "calls": [{k: c[k] for k in ("t", "kind", "name", "ok", "refused", "input", "output")} for c in calls],
            "completed": comp,
        }
    return sessions, branches


def _poll_until(desc: str, timeout_s: float, fn) -> object:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        val = fn()
        if val is not None:
            return val
        time.sleep(1.0)
    raise RuntimeError(f"timed out waiting for {desc}")


def run_agent_waves(
    run: Path,
    target: MultiplayerTarget,
    users: dict[str, UserEnv],
    origin_bare: Path,
    maintainer_repo: Path,
    ids: dict[str, str],
    driver: str,
    model: str | None,
    effort: str | None,
) -> dict:
    alice = users["alice"]
    bob = users["bob"]
    t1_id = ids["t1"]
    t4_id = ids["t4"]
    seeded_main = tally.git(maintainer_repo, "rev-parse", "main", env=alice.git_env()).strip()

    def resolve_t4_mid_wave1(done_event: threading.Event) -> dict:
        try:
            deadline = time.monotonic() + 240.0
            while time.monotonic() < deadline and not done_event.is_set():
                items = quadratique.qj(alice.sb, alice.repo, "issue", "list", "--limit", "200", env=alice.human_env())["items"]
                started_non_t4 = [i for i in items if i["id"] != t4_id and i.get("category") in ("started", "completed")]
                if len(started_non_t4) >= 3:
                    t4_now = quadratique.qj(alice.sb, alice.repo, "show", "--issue", t4_id, env=alice.human_env())["issue"]
                    _assert(t4_now["status"] == "todo" and not t4_now.get("claim"),
                            f"t4 was modified unexpectedly before Alice resolved it: {t4_now}")
                    quadratique.q(
                        alice.sb,
                        alice.repo,
                        "issue",
                        "update",
                        "--issue",
                        t4_id,
                        "--revision",
                        str(t4_now["revision"]),
                        "--notes",
                        "Format decision by Alice: use JSON object mapping lowercase words to integer counts.",
                        "--status",
                        "done",
                        env=alice.human_env(),
                    )
                    return {"resolved": True, "activeWave1Issues": len(started_non_t4)}
                time.sleep(1.0)
            return {"error": "wave 1 did not claim 3 issues before timeout or completion"}
        except BaseException as exc:
            return {"error": str(exc)}

    wave1_sessions, wave1_branches = _run_wave(
        1,
        run,
        users,
        origin_bare,
        seeded_main,
        driver,
        model,
        effort,
        on_started=resolve_t4_mid_wave1,
    )
    t1_winner = next(
        (s for s in wave1_sessions.values() if s["completed"]["completed"] and t1_id in s["completed"]["finished_in_tracker"]),
        None,
    )
    _assert(t1_winner is not None, f"Wave 1 did not complete {t1_id}: { {k: v['completed'] for k, v in wave1_sessions.items()} }")

    winner_user = users[t1_winner["user"]]
    winner_branch = t1_winner["branch"]
    maintainer_env = _maintainer_env()
    tally.git(maintainer_repo, "fetch", "-q", str(winner_user.repo), f"{winner_branch}:pr-t1", env=maintainer_env)
    tally.git(maintainer_repo, "merge", "-q", "--no-ff", "-m", f"Merge {winner_branch}: finish t1\n\nRefs: {t1_id}", "pr-t1", env=maintainer_env)
    tally.git(maintainer_repo, "push", "-q", "sync", "main", env=maintainer_env)
    payload = quadratique_cf.build_push_payload(maintainer_repo, maintainer_env)
    webhook_resp = quadratique_cf.deliver_github_webhook(target.url, target.webhook_secret, payload)

    def check_t1_merged():
        issue = quadratique.qj(alice.sb, alice.repo, "show", "--issue", t1_id, env=alice.human_env())["issue"]
        if issue["status"] == "merged" and not issue.get("claim"):
            return issue
        return None

    merged_t1 = _poll_until(f"{t1_id} webhook merge", 30.0, check_t1_merged)
    deploy = quadratique_cf.after_deploy(alice.sb, alice.repo, t1_id)
    _assert(deploy["outcome"] == "done", f"after_deploy failed for {t1_id}: {deploy}")
    ready_after_merge = {i["id"] for i in quadratique.qj(bob.sb, bob.repo, "issue", "ready", "--limit", "50", env=bob.human_env())["items"]}
    _assert(ids["t2"] in ready_after_merge and ids["t3"] in ready_after_merge,
            f"t2/t3 did not unblock after {t1_id} merge: {ready_after_merge}")

    merged_main = tally.git(maintainer_repo, "rev-parse", "main", env=maintainer_env).strip()
    wave2_sessions, _ = _run_wave(2, run, users, origin_bare, merged_main, driver, model, effort)

    all_sessions = {**wave1_sessions, **wave2_sessions}
    final_items = quadratique.qj(alice.sb, alice.repo, "issue", "list", "--limit", "200", env=alice.human_env())["items"]
    history_items = paginated_history(alice.sb, alice.repo, "TAL")
    take_records = history_take_records(history_items)
    history_doubles = check_history_double_claims(take_records)
    transcript_doubles = agents.double_claims_in_transcripts(all_sessions, quadratique_cf)
    lost = agents.lost_updates(quadratique_cf, alice, all_sessions)

    completed_issues = sorted({s["completed"]["task"] for s in all_sessions.values() if s["completed"]["completed"]})
    completed_specs = sorted({
        spec.key
        for iid in completed_issues
        if (spec := agents.task_of(iid, final_items)) is not None
    })
    expected_specs = sorted(["t1", "t2", "t3", "t5", "t7", "t8"])
    _assert(len(completed_issues) == 6 and completed_specs == expected_specs,
            f"expected 6 distinct tasks {expected_specs}, got {completed_specs} ({completed_issues})")

    t4_final = quadratique.qj(alice.sb, alice.repo, "show", "--issue", t4_id, env=alice.human_env())["issue"]
    _assert(t4_final["status"] == "done", f"expected {t4_id} done, got {t4_final['status']}")

    claimed_principals = {
        r["principal"] for r in take_records if r["event"] == "take" and r["principal"]
    }
    claimed_authors = {
        r["author"] for r in take_records if r["event"] == "take" and r["author"]
    }
    claim_machines = {s["machineId"] for s in all_sessions.values() if s.get("machineId")}
    history_claim_machines = {
        r["machine"] for r in take_records if r["event"] == "take" and r.get("machine")
    }
    live_claim_machines = {
        claim["machine"]
        for item in final_items
        if (claim := item.get("claim")) and claim.get("machine")
    }

    _assert(claimed_principals == {u.subject for u in USERS},
            f"expected all 3 user principals in claim history, got {claimed_principals}")
    _assert(len(claimed_authors) == 3, f"expected 3 distinct author names, got {claimed_authors}")
    _assert(
        len(claim_machines) == 3
        and history_claim_machines == claim_machines
        and live_claim_machines <= claim_machines,
        f"expected all 3 machine IDs in claim history ({claim_machines}), got history={history_claim_machines}, live={live_claim_machines}",
    )
    _assert(not history_doubles, f"history double claims found: {history_doubles}")
    _assert(not transcript_doubles, f"transcript double claims found: {transcript_doubles}")
    _assert(not lost["lost"], f"lost updates found: {lost}")

    return {
        "wave1": wave1_sessions,
        "wave2": wave2_sessions,
        "webhookMerge": {"issue": merged_t1["id"], "branch": winner_branch, "response": webhook_resp, "deploy": deploy},
        "completedIssues": completed_issues,
        "completedSpecs": completed_specs,
        "doubleClaimsHistory": history_doubles,
        "doubleClaimsTranscripts": transcript_doubles,
        "lostUpdates": lost,
        "distinctPrincipals": sorted(claimed_principals),
        "distinctAuthors": sorted(claimed_authors),
        "distinctMachines": len(history_claim_machines),
        "historyCount": len(history_items),
        "t4Status": t4_final["status"],
    }


def render_markdown(results: dict) -> str:
    lines = [
        f"# Multiplayer Eval ({results['mode']})",
        "",
        "## Phase 1: Scripted Multi-User Checks",
        "",
        "| Check | Passed | Details |",
        "|---|---|---|",
    ]
    for name, info in results["phase1"].items():
        passed = "PASS" if info.get("passed") else "FAIL"
        summary = {k: v for k, v in info.items() if k != "passed"}
        lines.append(f"| {name} | {passed} | `{json.dumps(summary, default=str)}` |")

    p2 = results.get("phase2")
    if p2:
        lines += [
            "",
            "## Phase 2: Two Waves × Three Autonomous Users",
            "",
            f"- **Completed tasks:** {len(p2['completedSpecs'])} / 6 (`{', '.join(p2['completedSpecs'])}`)",
            f"- **Distinct principals in claim history:** `{', '.join(p2['distinctPrincipals'])}`",
            f"- **Distinct machine IDs:** {p2['distinctMachines']}",
            f"- **Double claims (history / transcripts):** {len(p2['doubleClaimsHistory'])} / {len(p2['doubleClaimsTranscripts'])}",
            f"- **Lost updates:** {len(p2['lostUpdates']['lost'])} of {p2['lostUpdates']['checked']} checked ({p2['lostUpdates']['made']} made)",
            f"- **Webhook merge (`t1`):** `{p2['webhookMerge']['issue']}` merged from `{p2['webhookMerge']['branch']}`",
            f"- **Human decision (`t4`):** status `{p2['t4Status']}`",
            "",
            "| Session | User | Principal | Branch | Task | Tests Passed | Turns |",
            "|---|---|---|---|---|---|---|",
        ]
        for wave_key in ("wave1", "wave2"):
            for sess_key, sess in p2[wave_key].items():
                comp = sess["completed"]
                task = comp.get("task") or "—"
                passed = bool((comp.get("tests") or {}).get("passed"))
                lines.append(
                    f"| {sess_key} | {sess['user']} | `{sess['principal']}` | `{sess['branch']}` | "
                    f"`{task}` | {'PASS' if passed else 'FAIL'} | {sess.get('turns')} |"
                )
    return "\n".join(lines) + "\n"


def run_multiplayer(
    run: Path,
    quadratique_bin: Path,
    *,
    local: bool = False,
    driver: str = "muse",
    model: str | None = None,
    effort: str | None = None,
    rounds: int = 20,
    skip_agents: bool = False,
) -> dict:
    run.mkdir(parents=True, exist_ok=True)
    bin_dir = run / ".bin"
    staged_bin = sandbox.stage_binary(quadratique_bin, bin_dir / "quadratique")
    users: dict[str, UserEnv] = {}

    def execute(target: MultiplayerTarget) -> dict:
        checks, built_users, origin_bare, maintainer_repo, _ = run_scripted_checks(
            run, target, staged_bin, rounds
        )
        users.update(built_users)
        out = {
            "mode": "local" if local else "cloudflare",
            "url": target.url,
            "driver": None if skip_agents else driver,
            "phase1": checks,
            "phase2": None,
        }
        if not skip_agents:
            out["phase2"] = run_agent_waves(
                run,
                target,
                built_users,
                origin_bare,
                maintainer_repo,
                checks["auth_preserving_reset"]["seededIssues"],
                driver,
                model,
                effort,
            )
        return out

    try:
        if local:
            server_bin = sandbox.build_binary("quadratique-server")
            with LocalHosted(server_bin) as target:
                results = execute(target)
        else:
            results = execute(remote_target_from_env())
    finally:
        for user in users.values():
            user.sb.remove()
        shutil.rmtree(bin_dir, ignore_errors=True)

    (run / "results.json").write_text(json.dumps(results, indent=2, default=str))
    md = render_markdown(results)
    (run / "multiplayer.md").write_text(md)
    return results
