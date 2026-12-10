import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createSign, generateKeyPairSync } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WORKER_DIR = path.resolve(HERE, "..");
const REPO_ROOT = path.resolve(WORKER_DIR, "../../..");
const TMP_DIR = path.join(REPO_ROOT, ".tmp", "wrangler-e2e");

function base64Url(buf) {
  return Buffer.from(buf).toString("base64url");
}

async function freePort() {
  return await new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("failed to allocate ephemeral port"));
        return;
      }
      const { port } = addr;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
  });
}

function signJwt(privateKey, claims) {
  const header = base64Url(JSON.stringify({ alg: "RS256", typ: "JWT", kid: "e2e-rsa-1" }));
  const payload = base64Url(JSON.stringify(claims));
  const input = `${header}.${payload}`;
  const signer = createSign("RSA-SHA256");
  signer.update(input);
  signer.end();
  const sig = signer.sign(privateKey).toString("base64url");
  return `${input}.${sig}`;
}

async function waitForHealth(origin, child, logs) {
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`wrangler dev exited early (${child.exitCode}):\n${logs.join("")}`);
    }
    try {
      const resp = await fetch(`${origin}/health`);
      if (resp.status === 200) {
        const body = await resp.json();
        if (body.status === "ok") {
          return;
        }
      }
    } catch {
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`timed out waiting for ${origin}/health:\n${logs.join("")}`);
}

function openWs(url, origin) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url, {
      protocols: ["acidcat.events.v1"],
      headers: { Origin: origin },
    });
    const queue = [];
    let waiter = null;
    let closeInfo = null;
    let closeWaiter = null;

    ws.addEventListener("open", () => {
      resolve({
        ws,
        nextMessage: (timeoutMs = 10_000) => {
          if (queue.length > 0) {
            return Promise.resolve(queue.shift());
          }
          if (closeInfo !== null) {
            return Promise.reject(new Error(`ws closed (${closeInfo.code}) before message`));
          }
          return new Promise((res, rej) => {
            const timer = setTimeout(() => {
              waiter = null;
              rej(new Error(`timed out waiting for WS message (${timeoutMs}ms)`));
            }, timeoutMs);
            waiter = {
              res: (val) => {
                clearTimeout(timer);
                res(val);
              },
              rej: (err) => {
                clearTimeout(timer);
                rej(err);
              },
            };
          });
        },
        waitClose: (timeoutMs = 10_000) => {
          if (closeInfo !== null) {
            return Promise.resolve(closeInfo);
          }
          return new Promise((res, rej) => {
            const timer = setTimeout(() => {
              closeWaiter = null;
              rej(new Error(`timed out waiting for WS close (${timeoutMs}ms)`));
            }, timeoutMs);
            closeWaiter = (info) => {
              clearTimeout(timer);
              res(info);
            };
          });
        },
      });
    });

    ws.addEventListener("message", (event) => {
      const parsed = JSON.parse(String(event.data));
      if (waiter !== null) {
        const current = waiter;
        waiter = null;
        current.res(parsed);
      } else {
        queue.push(parsed);
      }
    });

    ws.addEventListener("close", (event) => {
      closeInfo = { code: event.code, reason: event.reason };
      if (waiter !== null) {
        const current = waiter;
        waiter = null;
        current.rej(new Error(`ws closed with ${event.code}: ${event.reason}`));
      }
      if (closeWaiter !== null) {
        const current = closeWaiter;
        closeWaiter = null;
        current(closeInfo);
      }
    });

    ws.addEventListener("error", () => {
      if (ws.readyState === WebSocket.CONNECTING) {
        reject(new Error("WebSocket failed during handshake"));
      }
    });
  });
}

async function main() {
  const webIndex = path.join(REPO_ROOT, "apps", "quadratique", "web", "dist", "index.html");
  if (!fs.existsSync(webIndex)) {
    throw new Error(`Missing built web app at ${webIndex}; run \`moon run quadratique-web:build\` first.`);
  }
  if (process.env.QUADRATIQUE_WORKER_SKIP_BUILD !== "1") {
    execFileSync("worker-build", ["--release"], { cwd: WORKER_DIR, stdio: "inherit" });
  }

  fs.rmSync(TMP_DIR, { recursive: true, force: true });
  fs.mkdirSync(TMP_DIR, { recursive: true });

  const { publicKey, privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  const jwk = publicKey.export({ format: "jwk" });
  const jwksBody = JSON.stringify({
    keys: [{ ...jwk, kid: "e2e-rsa-1", alg: "RS256", use: "sig" }],
  });

  const jwksServer = http.createServer((req, res) => {
    if (req.url === "/jwks.json") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(jwksBody);
      return;
    }
    res.writeHead(404).end();
  });

  let workerProc = null;
  let openClientWs = null;

  try {
    await new Promise((resolve) => jwksServer.listen(0, "127.0.0.1", resolve));
    const jwksAddr = jwksServer.address();
    assert(jwksAddr && typeof jwksAddr !== "string");
    const jwksUrl = `http://127.0.0.1:${jwksAddr.port}/jwks.json`;

    const port = await freePort();
    const origin = `http://127.0.0.1:${port}`;
    const stateDir = path.join(TMP_DIR, "state");

    const logs = [];
    workerProc = spawn(
      "pnpm",
      [
        "--filter",
        "quadratique-worker",
        "exec",
        "wrangler",
        "dev",
        "--local",
        "--ip",
        "127.0.0.1",
        "--port",
        String(port),
        "--inspector-port",
        "0",
        "--persist-to",
        stateDir,
        "--var",
        "QUADRATIQUE_CF_ACCESS_ISSUER:https://team.cloudflareaccess.com",
        "--var",
        "QUADRATIQUE_CF_ACCESS_AUDIENCE:aud-quad",
        "--var",
        `QUADRATIQUE_CF_ACCESS_JWKS_URL:${jwksUrl}`,
        "--var",
        `QUADRATIQUE_PUBLIC_ORIGIN:${origin}`,
      ],
      {
        cwd: REPO_ROOT,
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    workerProc.stdout.on("data", (d) => logs.push(String(d)));
    workerProc.stderr.on("data", (d) => logs.push(String(d)));

    await waitForHealth(origin, workerProc, logs);

    for (const spaPath of ["/", "/now"]) {
      const resp = await fetch(`${origin}${spaPath}`);
      assert.equal(resp.status, 200, `GET ${spaPath}`);
      assert(resp.headers.get("content-type")?.includes("text/html"));
      assert(resp.headers.get("content-security-policy")?.includes("default-src 'self'"));
      assert.equal(resp.headers.get("x-content-type-options"), "nosniff");
      assert.equal(resp.headers.get("referrer-policy"), "no-referrer");
      assert.equal(resp.headers.get("cache-control"), "no-cache");
      const html = await resp.text();
      assert(html.includes("<div id=\"app\"></div>") || html.includes("<html"), html);
    }

    const sessionResp = await fetch(`${origin}/session`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ code: "nope" }),
    });
    assert.equal(sessionResp.status, 404);

    const unauth = await fetch(`${origin}/api/capabilities/project.list`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({}),
    });
    assert.equal(unauth.status, 401);

    const exp = Math.floor(Date.now() / 1000) + 3600;
    const aliceJwt = signJwt(privateKey, {
      iss: "https://team.cloudflareaccess.com",
      aud: ["aud-quad"],
      exp,
      email: "alice@example.com",
      sub: "sub_alice",
    });
    const aliceHeaders = {
      "cf-access-jwt-assertion": aliceJwt,
      "quadratique-actor": JSON.stringify({ kind: "human", name: "alice" }),
      "content-type": "application/json",
    };

    const callCap = async (cap, input, headers = aliceHeaders) => {
      const resp = await fetch(`${origin}/api/capabilities/${cap}`, {
        method: "POST",
        headers,
        body: JSON.stringify(input),
      });
      assert.equal(resp.status, 200, `${cap} HTTP ${resp.status}`);
      const json = await resp.json();
      assert.equal(json.ok, true, `${cap}: ${JSON.stringify(json)}`);
      return json.value;
    };

    await callCap("project.create", { key: "DEM", name: "Demo" });
    const created = await callCap("issue.create", {
      project: "DEM",
      title: "Live DO issue",
      acceptance: "Works end to end",
    });
    assert.equal(created.issue.id, "DEM-1");
    assert.equal(created.issue.revision, 1);

    const updated = await callCap("issue.update", {
      issue: "DEM-1",
      revision: 1,
      priority: 2,
    });
    assert.equal(updated.issue.priority, 2);
    assert.equal(updated.issue.revision, 2);

    const listed = await callCap("issue.list", {});
    assert.equal(listed.items.length, 1);
    assert.equal(listed.items[0].priority, 2);

    const inviteResp = await fetch(`${origin}/auth/allowlist`, {
      method: "POST",
      headers: {
        "cf-access-jwt-assertion": aliceJwt,
        "content-type": "application/json",
      },
      body: JSON.stringify({ login: "bob@example.com", role: "member" }),
    });
    assert(inviteResp.status === 200 || inviteResp.status === 201, `allowlist ${inviteResp.status}`);

    const bobJwt = signJwt(privateKey, {
      iss: "https://team.cloudflareaccess.com",
      aud: ["aud-quad"],
      exp,
      email: "bob@example.com",
      sub: "sub_bob",
    });
    const ticketResp = await fetch(`${origin}/auth/ws-ticket`, {
      method: "POST",
      headers: { "cf-access-jwt-assertion": bobJwt },
    });
    assert.equal(ticketResp.status, 200);
    const { ticket } = await ticketResp.json();
    assert(typeof ticket === "string" && ticket.length > 0);

    const wsUrl = `${origin.replace("http://", "ws://")}/api/events?ticket=${encodeURIComponent(ticket)}`;
    const client = await openWs(wsUrl, origin);
    openClientWs = client.ws;

    client.ws.send(
      JSON.stringify({
        type: "connection_init",
        headers: {
          "quadratique-actor": JSON.stringify({ kind: "human", name: "bob" }),
        },
      }),
    );
    assert.deepEqual(await client.nextMessage(), { type: "connection_ack" });

    client.ws.send(JSON.stringify({ type: "ping" }));
    assert.deepEqual(await client.nextMessage(), { type: "pong" });

    client.ws.send(
      JSON.stringify({
        type: "subscribe",
        id: "sub-1",
        event: "issue.changed",
        input: {},
      }),
    );
    assert.deepEqual(await client.nextMessage(), { type: "subscribed", id: "sub-1" });

    await callCap("issue.update", {
      issue: "DEM-1",
      revision: 2,
      title: "Updated via live DO",
    });
    const liveNext = await client.nextMessage();
    assert.equal(liveNext.type, "next");
    assert.equal(liveNext.id, "sub-1");
    assert.equal(liveNext.payload.data.issues[0].issue.title, "Updated via live DO");

    const delResp = await fetch(`${origin}/auth/allowlist/bob@example.com`, {
      method: "DELETE",
      headers: { "cf-access-jwt-assertion": aliceJwt },
    });
    assert.equal(delResp.status, 200);

    const closed = await client.waitClose();
    assert.equal(closed.code, 4401);
    openClientWs = null;

    console.log("worker.e2e.mjs: ALL CHECKS PASSED");
  } finally {
    if (openClientWs !== null) {
      try {
        openClientWs.close();
      } catch {
      }
    }
    if (workerProc !== null && workerProc.exitCode === null) {
      workerProc.kill("SIGTERM");
      await new Promise((resolve) => {
        const timer = setTimeout(() => {
          if (workerProc.exitCode === null) {
            workerProc.kill("SIGKILL");
          }
          resolve();
        }, 3_000);
        workerProc.once("exit", () => {
          clearTimeout(timer);
          resolve();
        });
      });
    }
    await new Promise((resolve) => jwksServer.close(() => resolve()));
    fs.rmSync(TMP_DIR, { recursive: true, force: true });
  }
}

await main();
