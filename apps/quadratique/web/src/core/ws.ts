import * as Session from "@acid-cat/core-effect/Session";
import type * as Provider from "@acid-cat/core-effect/Provider";
import {
  CALL_FAILURE_KINDS,
  callFailure,
  isOccurrence,
  type CallFailure,
  type CallFailureKind,
  type Occurrence,
  type Resume,
} from "@acid-cat/spec-ts";
import { Effect, Stream } from "effect";

import type { Access } from "./server.ts";

const SUBPROTOCOL = "acidcat.events.v1";
const CLOSE_NORMAL = 1000;
const CLOSE_UNAUTHORIZED = 4401;

const notAnAnswer = callFailure(
  "internal",
  "The server gave an answer that the HTTP surface does not give.",
);
const broken = callFailure("internal", "The connection to the server broke.");
const isHeaderValue = (text: string): boolean => /^[\t\x20-\x7e]*$/.test(text);

interface SubChannel {
  readonly iterable: AsyncIterable<Occurrence>;
  readonly subscribedPromise: Promise<void>;
  readonly resolveSubscribed: () => void;
  readonly push: (occ: Occurrence) => void;
  readonly complete: () => void;
  readonly fail: (err: Session.CallFailed) => void;
}

interface ConnectionState {
  readonly ws: WebSocket;
  readonly token: string;
  readonly subs: Map<string, SubChannel>;
  readonly readyPromise: Promise<void>;
  ready: boolean;
  closed: boolean;
}

function toWsUrl(base: string): string {
  const url = new URL(`${base}/events`);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  return url.href;
}

function makeChannel(): SubChannel {
  const buffer: Occurrence[] = [];
  let waiter: {
    resolve: (result: IteratorResult<Occurrence>) => void;
    reject: (reason: unknown) => void;
  } | null = null;
  let ended = false;
  let failure: Session.CallFailed | null = null;
  let ackSettled = false;

  let resolveSub!: () => void;
  let rejectSub!: (err: Session.CallFailed) => void;
  const subscribedPromise = new Promise<void>((resolve, reject) => {
    resolveSub = resolve;
    rejectSub = reject;
  });
  subscribedPromise.catch(() => undefined);

  const resolveSubscribed = (): void => {
    if (!ackSettled) {
      ackSettled = true;
      resolveSub();
    }
  };

  const push = (occ: Occurrence): void => {
    if (ended) {
      return;
    }
    if (waiter !== null) {
      const current = waiter;
      waiter = null;
      current.resolve({ value: occ, done: false });
    } else {
      buffer.push(occ);
    }
  };

  const complete = (): void => {
    if (!ackSettled) {
      ackSettled = true;
      rejectSub(new Session.CallFailed(broken));
    }
    if (ended) {
      return;
    }
    ended = true;
    if (waiter !== null) {
      const current = waiter;
      waiter = null;
      current.resolve({ value: undefined, done: true });
    }
  };

  const fail = (err: Session.CallFailed): void => {
    if (!ackSettled) {
      ackSettled = true;
      rejectSub(err);
    }
    if (ended) {
      return;
    }
    ended = true;
    failure = err;
    if (waiter !== null) {
      const current = waiter;
      waiter = null;
      current.reject(err);
    }
  };

  const iterable: AsyncIterable<Occurrence> = {
    [Symbol.asyncIterator]: () => ({
      next: () => {
        const queued = buffer.shift();
        if (queued !== undefined) {
          return Promise.resolve({ value: queued, done: false });
        }
        if (failure !== null) {
          const err = failure;
          failure = null;
          return Promise.reject(err);
        }
        if (ended) {
          return Promise.resolve({ value: undefined, done: true });
        }
        return new Promise<IteratorResult<Occurrence>>((resolve, reject) => {
          waiter = { resolve, reject };
        });
      },
    }),
  };

  return {
    iterable,
    subscribedPromise,
    resolveSubscribed,
    push,
    complete,
    fail,
  };
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function asCallFailure(value: unknown): CallFailure | null {
  const obj = asRecord(value);
  if (
    obj === null ||
    typeof obj["kind"] !== "string" ||
    typeof obj["message"] !== "string" ||
    !(CALL_FAILURE_KINDS as readonly string[]).includes(obj["kind"])
  ) {
    return null;
  }
  return { kind: obj["kind"] as CallFailureKind, message: obj["message"] };
}

export function wsSubscriber(base: string, access: Access): Provider.Shape["subscribe"] {
  const wsUrl = toWsUrl(base);
  let nextSubId = 0;
  let current: ConnectionState | null = null;

  const closeConnection = (conn: ConnectionState, err: Session.CallFailed): void => {
    if (!conn.closed) {
      conn.closed = true;
    }
    if (current === conn) {
      current = null;
    }
    const pending = [...conn.subs.values()];
    conn.subs.clear();
    for (const ch of pending) {
      ch.fail(err);
    }
    try {
      if (conn.ws.readyState === WebSocket.CONNECTING || conn.ws.readyState === WebSocket.OPEN) {
        conn.ws.close(CLOSE_NORMAL);
      }
    } catch {}
  };

  const maybeCloseIdle = (conn: ConnectionState): void => {
    if (conn.subs.size === 0 && !conn.closed) {
      closeConnection(conn, new Session.CallFailed(broken));
    }
  };

  const openConnection = (token: string): ConnectionState => {
    const ws = new WebSocket(wsUrl, [SUBPROTOCOL]);
    const subs = new Map<string, SubChannel>();
    let resolveReady!: () => void;
    let rejectReady!: (err: Session.CallFailed) => void;
    const readyPromise = new Promise<void>((resolve, reject) => {
      resolveReady = resolve;
      rejectReady = reject;
    });
    readyPromise.catch(() => undefined);

    const conn: ConnectionState = {
      ws,
      token,
      subs,
      readyPromise,
      ready: false,
      closed: false,
    };

    ws.addEventListener("open", () => {
      if (conn.closed) {
        return;
      }
      const frame: Record<string, unknown> = { type: "connection_init" };
      if (token.length > 0) {
        frame["headers"] = { Authorization: `Bearer ${token}` };
      }
      try {
        ws.send(JSON.stringify(frame));
      } catch {}
    });

    ws.addEventListener("message", (event) => {
      if (typeof event.data !== "string") {
        return;
      }
      let parsed: unknown;
      try {
        parsed = JSON.parse(event.data);
      } catch {
        return;
      }
      const msg = asRecord(parsed);
      if (msg === null || typeof msg["type"] !== "string") {
        return;
      }
      switch (msg["type"]) {
        case "connection_ack": {
          conn.ready = true;
          resolveReady();
          break;
        }
        case "ping": {
          if (ws.readyState === WebSocket.OPEN) {
            try {
              ws.send(JSON.stringify({ type: "pong" }));
            } catch {}
          }
          break;
        }
        case "pong":
          break;
        case "subscribed": {
          if (typeof msg["id"] === "string") {
            conn.subs.get(msg["id"])?.resolveSubscribed();
          }
          break;
        }
        case "next": {
          if (typeof msg["id"] === "string" && isOccurrence(msg["payload"])) {
            conn.subs.get(msg["id"])?.push(msg["payload"]);
          }
          break;
        }
        case "complete": {
          if (typeof msg["id"] === "string") {
            const sub = conn.subs.get(msg["id"]);
            if (sub !== undefined) {
              conn.subs.delete(msg["id"]);
              sub.complete();
              maybeCloseIdle(conn);
            }
          }
          break;
        }
        case "error": {
          if (typeof msg["id"] === "string") {
            const sub = conn.subs.get(msg["id"]);
            if (sub !== undefined) {
              conn.subs.delete(msg["id"]);
              const failure = asCallFailure(msg["payload"]) ?? notAnAnswer;
              sub.fail(new Session.CallFailed(failure));
              maybeCloseIdle(conn);
            }
          }
          break;
        }
      }
    });

    ws.addEventListener("close", (event) => {
      if (event.code === CLOSE_UNAUTHORIZED) {
        access.unauthorized();
      }
      const err =
        event.code === CLOSE_UNAUTHORIZED
          ? new Session.CallFailed(
              callFailure("unavailable", event.reason.length > 0 ? event.reason : "Unauthorized."),
            )
          : new Session.CallFailed(broken);
      if (!conn.ready) {
        rejectReady(err);
      }
      closeConnection(conn, err);
    });

    current = conn;
    return conn;
  };

  const getOrOpenConnection = (token: string): ConnectionState => {
    if (
      current !== null &&
      !current.closed &&
      current.token === token &&
      current.ws.readyState <= WebSocket.OPEN
    ) {
      return current;
    }
    if (current !== null) {
      closeConnection(current, new Session.CallFailed(broken));
    }
    return openConnection(token);
  };

  const finalizeSubscription = (conn: ConnectionState, subId: string): void => {
    const sub = conn.subs.get(subId);
    if (sub === undefined) {
      return;
    }
    conn.subs.delete(subId);
    sub.complete();
    if (conn.ready && conn.ws.readyState === WebSocket.OPEN) {
      try {
        conn.ws.send(JSON.stringify({ type: "complete", id: subId }));
      } catch {}
    }
    maybeCloseIdle(conn);
  };

  return (id: string, input: unknown, resume: Resume = {}) =>
    Effect.gen(function* () {
      if (resume.cursor !== undefined && !isHeaderValue(resume.cursor)) {
        return yield* new Session.CallFailed(
          callFailure(
            "invalid-input",
            "The cursor must contain only visible ASCII characters, spaces and tabs.",
          ),
        );
      }
      const subId = `sub-${String(++nextSubId)}`;
      const conn = getOrOpenConnection(access.token());
      const channel = makeChannel();
      conn.subs.set(subId, channel);

      yield* Effect.addFinalizer(() =>
        Effect.sync(() => {
          finalizeSubscription(conn, subId);
        }),
      );

      yield* Effect.tryPromise({
        try: async () => {
          await conn.readyPromise;
          if (conn.closed || conn.ws.readyState !== WebSocket.OPEN) {
            throw new Session.CallFailed(broken);
          }
          const subscribeMsg: Record<string, unknown> = {
            type: "subscribe",
            id: subId,
            event: id,
            input,
          };
          if (resume.cursor !== undefined) {
            subscribeMsg["cursor"] = resume.cursor;
          }
          if (resume.maxAgeMs !== undefined) {
            subscribeMsg["maxAgeMs"] = resume.maxAgeMs;
          }
          conn.ws.send(JSON.stringify(subscribeMsg));
          await channel.subscribedPromise;
        },
        catch: (cause) =>
          cause instanceof Session.CallFailed ? cause : new Session.CallFailed(broken),
      });

      return Stream.fromAsyncIterable(channel.iterable, (cause) =>
        cause instanceof Session.CallFailed ? cause : new Session.CallFailed(broken),
      );
    });
}
