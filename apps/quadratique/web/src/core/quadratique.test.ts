import { createHash } from "node:crypto";
import { createServer, type IncomingMessage, type Server } from "node:http";
import type { Duplex } from "node:stream";

import { expect, onTestFinished, test } from "vitest";

import { openQuadratique } from "./quadratique.ts";

const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

interface MockWsClient {
  readonly socket: Duplex;
  readonly sendJson: (msg: unknown) => void;
  readonly closeWith: (code: number, reason?: string) => void;
}

function encodeFrame(opcode: number, payload: Buffer): Buffer {
  const len = payload.length;
  if (len < 126) {
    return Buffer.concat([Buffer.from([0x80 | opcode, len]), payload]);
  }
  const hdr = Buffer.alloc(4);
  hdr[0] = 0x80 | opcode;
  hdr[1] = 126;
  hdr.writeUInt16BE(len, 2);
  return Buffer.concat([hdr, payload]);
}

function attachWs(
  request: IncomingMessage,
  socket: Duplex,
  onText: (client: MockWsClient, text: string) => void,
  onClose?: () => void,
): MockWsClient {
  const key = request.headers["sec-websocket-key"];
  const accept = createHash("sha1")
    .update(`${String(key ?? "")}${WS_GUID}`)
    .digest("base64");
  socket.write(
    [
      "HTTP/1.1 101 Switching Protocols",
      "Upgrade: websocket",
      "Connection: Upgrade",
      `Sec-WebSocket-Accept: ${accept}`,
      "Sec-WebSocket-Protocol: acidcat.events.v1",
      "",
      "",
    ].join("\r\n"),
  );

  const client: MockWsClient = {
    socket,
    sendJson: (msg) => {
      if (!socket.destroyed) {
        socket.write(encodeFrame(0x1, Buffer.from(JSON.stringify(msg), "utf8")));
      }
    },
    closeWith: (code, reason = "") => {
      if (!socket.destroyed) {
        const text = Buffer.from(reason, "utf8");
        const payload = Buffer.alloc(2 + text.length);
        payload.writeUInt16BE(code, 0);
        text.copy(payload, 2);
        socket.write(encodeFrame(0x8, payload));
        socket.end();
      }
    },
  };

  let buf: Buffer = Buffer.alloc(0);
  socket.on("data", (chunk: Buffer) => {
    buf = Buffer.concat([buf, chunk]);
    while (buf.length >= 2) {
      const b0 = buf[0]!;
      const b1 = buf[1]!;
      const opcode = b0 & 0x0f;
      const masked = (b1 & 0x80) !== 0;
      let len = b1 & 0x7f;
      let offset = 2;
      if (len === 126) {
        if (buf.length < 4) return;
        len = buf.readUInt16BE(2);
        offset = 4;
      } else if (len === 127) {
        if (buf.length < 10) return;
        len = Number(buf.readBigUInt64BE(2));
        offset = 10;
      }
      const need = offset + (masked ? 4 : 0) + len;
      if (buf.length < need) return;
      const mask = masked ? buf.subarray(offset, offset + 4) : null;
      const raw = Buffer.from(buf.subarray(offset + (masked ? 4 : 0), need));
      if (mask !== null) {
        for (let i = 0; i < raw.length; i++) {
          raw[i] = raw[i]! ^ mask[i % 4]!;
        }
      }
      buf = buf.subarray(need);
      if (opcode === 0x1) {
        onText(client, raw.toString("utf8"));
      } else if (opcode === 0x8) {
        onClose?.();
        socket.end();
      }
    }
  });

  return client;
}

async function listenServer(server: Server, sockets: Set<Duplex>): Promise<number> {
  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", resolve);
  });
  onTestFinished(async () => {
    for (const sock of sockets) {
      sock.destroy();
    }
    await new Promise<void>((resolve) => {
      server.close(() => {
        resolve();
      });
    });
  });
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("The test server has no port");
  }
  return address.port;
}

test("the live connection opens only once the server has answered the subscription, after it registered its listener", async () => {
  let opened = false;
  const answered: boolean[] = [];
  const sockets = new Set<Duplex>();
  const server = createServer((_request, response) => {
    response.writeHead(404).end();
  });
  server.on("upgrade", (request, socket) => {
    if (request.url !== "/web/events") {
      socket.destroy();
      return;
    }
    sockets.add(socket);
    attachWs(request, socket, (client, text) => {
      const msg = JSON.parse(text) as { type: string; id?: string };
      if (msg.type === "connection_init") {
        client.sendJson({ type: "connection_ack" });
      } else if (msg.type === "subscribe" && msg.id !== undefined) {
        answered.push(opened);
        client.sendJson({ type: "subscribed", id: msg.id });
      }
    });
  });
  const port = await listenServer(server, sockets);
  const quadratique = await openQuadratique({
    origin: `http://127.0.0.1:${String(port)}`,
    access: { token: () => "the-token", unauthorized: () => undefined },
    modelContext: undefined,
    writable: () => true,
  });
  onTestFinished(async () => {
    await quadratique.dispose();
  });
  const abort = new AbortController();
  onTestFinished(() => {
    abort.abort();
  });

  await quadratique.changes(undefined, abort.signal);
  opened = true;

  expect(answered).toEqual([false]);
});

test("while the page shows a past moment, no changing call leaves the page, and reads still do", async () => {
  const asked: string[] = [];
  const sockets = new Set<Duplex>();
  const server = createServer((request, response) => {
    asked.push(request.url ?? "");
    response.writeHead(404).end();
  });
  const port = await listenServer(server, sockets);
  const quadratique = await openQuadratique({
    origin: `http://127.0.0.1:${String(port)}`,
    access: { token: () => "the-token", unauthorized: () => undefined },
    modelContext: undefined,
    writable: () => false,
  });
  onTestFinished(async () => {
    await quadratique.dispose();
  });
  const signal = new AbortController().signal;

  await expect(
    quadratique.create(
      { project: "DEM", title: "Written to the past", acceptance: "It is done." },
      signal,
    ),
  ).rejects.toThrow();
  await expect(
    quadratique.update({ issue: "DEM-1", revision: 1, patch: { priority: 1 } }, signal),
  ).rejects.toThrow();
  await expect(quadratique.projects(signal)).rejects.toThrow();

  expect(asked).toEqual(["/web/capabilities/project.list"]);
});

test("every request, the event stream included, carries the bearer, and a 401 tells the page", async () => {
  const bearers: (string | undefined)[] = [];
  const sockets = new Set<Duplex>();
  const server = createServer((request, response) => {
    bearers.push(request.headers.authorization);
    response.writeHead(401, { "content-type": "application/json" });
    response.end(JSON.stringify({ kind: "unavailable", message: "Not paired." }));
  });
  server.on("upgrade", (request, socket) => {
    if (request.url !== "/web/events") {
      socket.destroy();
      return;
    }
    sockets.add(socket);
    attachWs(request, socket, (client, text) => {
      const msg = JSON.parse(text) as { type: string; headers?: Record<string, string> };
      if (msg.type === "connection_init") {
        bearers.push(msg.headers?.["Authorization"] ?? msg.headers?.["authorization"]);
        client.closeWith(4401, "Not paired.");
      }
    });
  });
  const port = await listenServer(server, sockets);
  let refusals = 0;
  const quadratique = await openQuadratique({
    origin: `http://127.0.0.1:${String(port)}`,
    access: {
      token: () => "the-token",
      unauthorized: () => {
        refusals += 1;
      },
    },
    modelContext: undefined,
    writable: () => true,
  });
  onTestFinished(async () => {
    await quadratique.dispose();
  });
  const signal = new AbortController().signal;

  await expect(quadratique.projects(signal)).rejects.toThrow();
  await expect(quadratique.changes(undefined, signal)).rejects.toThrow();

  expect(bearers).toEqual(["Bearer the-token", "Bearer the-token"]);
  expect(refusals).toBe(2);
});

test("each request reads the token the page holds now, and keeps its own headers", async () => {
  const seen: { bearer: string | undefined; type: string | undefined }[] = [];
  const sockets = new Set<Duplex>();
  const server = createServer((request, response) => {
    seen.push({
      bearer: request.headers.authorization,
      type: request.headers["content-type"],
    });
    response.writeHead(404).end();
  });
  const port = await listenServer(server, sockets);
  let token = "first";
  const quadratique = await openQuadratique({
    origin: `http://127.0.0.1:${String(port)}`,
    access: { token: () => token, unauthorized: () => undefined },
    modelContext: undefined,
    writable: () => true,
  });
  onTestFinished(async () => {
    await quadratique.dispose();
  });
  const signal = new AbortController().signal;

  await expect(quadratique.projects(signal)).rejects.toThrow();
  token = "second";
  await expect(quadratique.projects(signal)).rejects.toThrow();

  expect(seen).toEqual([
    { bearer: "Bearer first", type: "application/json" },
    { bearer: "Bearer second", type: "application/json" },
  ]);
});

test("multiplexes subscriptions over one WebSocket, answers ping, sends complete on abort, and handles mid-stream 4401", async () => {
  let upgrades = 0;
  let clientClosedCount = 0;
  let pongReceived = false;
  const completedIds: string[] = [];
  let activeClient: MockWsClient | null = null;
  let resolvePong!: () => void;
  const pongPromise = new Promise<void>((r) => {
    resolvePong = r;
  });
  let resolveTwoSubs!: () => void;
  const twoSubsPromise = new Promise<void>((r) => {
    resolveTwoSubs = r;
  });
  let resolveFirstComplete!: () => void;
  const firstCompletePromise = new Promise<void>((r) => {
    resolveFirstComplete = r;
  });
  let resolveClosed!: () => void;
  const closedPromise = new Promise<void>((r) => {
    resolveClosed = r;
  });

  const subIds: string[] = [];
  const sockets = new Set<Duplex>();
  const server = createServer((_request, response) => {
    response.writeHead(404).end();
  });
  server.on("upgrade", (request, socket) => {
    upgrades += 1;
    sockets.add(socket);
    activeClient = attachWs(
      request,
      socket,
      (client, text) => {
        const msg = JSON.parse(text) as { type: string; id?: string; event?: string };
        if (msg.type === "connection_init") {
          client.sendJson({ type: "connection_ack" });
        } else if (msg.type === "subscribe" && msg.id !== undefined) {
          subIds.push(msg.id);
          client.sendJson({ type: "subscribed", id: msg.id });
          if (subIds.length === 2) {
            resolveTwoSubs();
          }
        } else if (msg.type === "pong") {
          pongReceived = true;
          resolvePong();
        } else if (msg.type === "complete" && msg.id !== undefined) {
          completedIds.push(msg.id);
          resolveFirstComplete();
        }
      },
      () => {
        clientClosedCount += 1;
        resolveClosed();
      },
    );
  });
  const port = await listenServer(server, sockets);
  let unauthorizedCalls = 0;
  const quadratique = await openQuadratique({
    origin: `http://127.0.0.1:${String(port)}`,
    access: {
      token: () => "tok-1",
      unauthorized: () => {
        unauthorizedCalls += 1;
      },
    },
    modelContext: undefined,
    writable: () => true,
  });
  onTestFinished(async () => {
    await quadratique.dispose();
  });

  const abortChanges = new AbortController();
  const abortViews = new AbortController();
  await quadratique.changes(undefined, abortChanges.signal);
  await quadratique.views.changes(abortViews.signal);
  await twoSubsPromise;

  expect(upgrades).toBe(1);
  activeClient!.sendJson({ type: "ping" });
  await pongPromise;
  expect(pongReceived).toBe(true);

  abortChanges.abort();
  await firstCompletePromise;
  expect(completedIds.length).toBe(1);

  abortViews.abort();
  await closedPromise;
  expect(clientClosedCount).toBe(1);

  const abortMid = new AbortController();
  const changes2 = await quadratique.changes(undefined, abortMid.signal);
  const nextPromise = changes2[Symbol.asyncIterator]().next();
  activeClient!.closeWith(4401, "revoked");
  await expect(nextPromise).rejects.toThrow();
  expect(unauthorizedCalls).toBe(1);
});

test("hosted access omits empty bearer headers on HTTP and connects WS with a one-time ticket", async () => {
  const seenHttpAuth: Array<string | undefined> = [];
  const seenWsUrls: Array<string | undefined> = [];
  const seenInitHeaders: Array<unknown> = [];
  let resolveSub!: () => void;
  const subPromise = new Promise<void>((resolve) => {
    resolveSub = resolve;
  });

  const sockets = new Set<Duplex>();
  const server = createServer((request, response) => {
    seenHttpAuth.push(request.headers["authorization"]);
    if (request.url === "/web/capabilities/project.list" && request.method === "POST") {
      response
        .writeHead(200, { "content-type": "application/json" })
        .end(JSON.stringify({ ok: true, value: { items: [] } }));
      return;
    }
    response.writeHead(404).end();
  });
  server.on("upgrade", (request, socket) => {
    seenWsUrls.push(request.url);
    sockets.add(socket);
    attachWs(request, socket, (client, text) => {
      const msg = JSON.parse(text) as { type: string; id?: string; headers?: unknown };
      if (msg.type === "connection_init") {
        seenInitHeaders.push(msg.headers);
        client.sendJson({ type: "connection_ack" });
      } else if (msg.type === "subscribe" && msg.id !== undefined) {
        client.sendJson({ type: "subscribed", id: msg.id });
        resolveSub();
      }
    });
  });

  const port = await listenServer(server, sockets);
  let ticketCalls = 0;
  const quadratique = await openQuadratique({
    origin: `http://127.0.0.1:${String(port)}`,
    access: {
      token: () => "",
      wsTicket: async () => {
        ticketCalls += 1;
        return "wst-secret-123";
      },
      unauthorized: () => undefined,
    },
    modelContext: undefined,
    writable: () => true,
  });
  onTestFinished(async () => {
    await quadratique.dispose();
  });

  const abortHttp = new AbortController();
  const projects = await quadratique.projects(abortHttp.signal);
  expect(projects).toEqual([]);
  expect(seenHttpAuth).toEqual([undefined]);

  const abortWs = new AbortController();
  const abortWs2 = new AbortController();
  await quadratique.changes(undefined, abortWs.signal);
  await quadratique.views.changes(abortWs2.signal);
  await subPromise;
  expect(ticketCalls).toBe(1);
  expect(seenWsUrls).toEqual(["/web/events?ticket=wst-secret-123"]);
  expect(seenInitHeaders).toEqual([undefined]);
  abortWs.abort();
  abortWs2.abort();
});
