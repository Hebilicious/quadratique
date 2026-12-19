import { assertTestCoverage, createSut, testPaths } from "@xstate/test/paths";
import { afterEach, describe, test, vi } from "vitest";
import { createActor, waitFor } from "xstate";

import type { Change, Head, Quadratique } from "../core/quadratique.ts";
import { atSecond, demo, HANG_GUARD, summary } from "../test/fixtures.ts";
import { boardMachine } from "./board.machine.ts";
import { boardModel } from "./board.model.ts";
import type { ConnectionPhase } from "./connection.machine.ts";
import type { IssueSummary } from "./model.ts";
import { projectScope } from "./view.ts";

const issueAt = (revision: number, ready: boolean): IssueSummary =>
  summary("DEM-1", {
    revision,
    ready,
    status: revision >= 2 ? "in-progress" : "todo",
  });

const changeOf = (
  revision: number,
  issues: readonly IssueSummary[],
  gap?: "truncated" | "cut",
): Change => ({
  cursor: `c${String(revision)}`,
  truncated: gap === "truncated",
  payload: {
    commit: `c${String(revision)}`,
    at: atSecond(revision),
    operation: "issue.update",
    author: { kind: "agent", name: "mbt" },
    issues: issues.map((issue) => ({ issue })),
    projects: [],
    ...(gap === "cut" ? { cut: true } : {}),
  },
});

interface PendingStream {
  readonly cursor: string | undefined;
  readonly open: () => void;
  readonly fail: () => void;
  readonly push: (change: Change) => void;
  readonly close: () => void;
}

class ControllableStream {
  readonly openings: PendingStream[] = [];
  active: PendingStream | undefined;

  readonly changes: Quadratique["changes"] = async (cursor, signal) => {
    const queue: Change[] = [];
    let closed = false;
    let wake: (() => void) | undefined;
    let resolveOpen!: () => void;
    let rejectOpen!: (error: Error) => void;
    const gate = new Promise<void>((resolve, reject) => {
      resolveOpen = resolve;
      rejectOpen = reject;
    });

    const handle: PendingStream = {
      cursor,
      open: () => {
        this.active = handle;
        resolveOpen();
      },
      fail: () => {
        rejectOpen(new Error("connection refused"));
      },
      push: (change) => {
        queue.push(change);
        wake?.();
      },
      close: () => {
        closed = true;
        wake?.();
      },
    };
    this.openings.push(handle);
    signal.addEventListener(
      "abort",
      () => {
        closed = true;
        wake?.();
      },
      { once: true },
    );

    await gate;
    return (async function* () {
      while (!signal.aborted) {
        const next = queue.shift();
        if (next !== undefined) {
          yield next;
        } else if (closed) {
          return;
        } else {
          await new Promise<void>((resolve) => {
            wake = resolve;
          });
        }
      }
    })();
  };
}

const connectionStateOf = (snapshot: {
  matches: (state: "reconnecting" | { following: "live" }) => boolean;
}): ConnectionPhase => {
  if (snapshot.matches("reconnecting")) {
    return "reconnecting";
  }
  return snapshot.matches({ following: "live" }) ? "live" : "connecting";
};

const issuesViewOf = (snapshot: {
  matches: (state: { issues: "unselected" | "ready" | "past" }) => boolean;
}): "unselected" | "live" | "past" => {
  if (snapshot.matches({ issues: "ready" })) {
    return "live";
  }
  if (snapshot.matches({ issues: "past" })) {
    return "past";
  }
  return "unselected";
};

function createBoardSut() {
  return createSut(boardModel, {
    create: () => {
      const stream = new ControllableStream();
      let serverRev = 1;
      const headOf = (rev: number): Head => ({ commit: `c${String(rev)}`, at: atSecond(rev) });

      const actor = createActor(
        boardMachine({
          projects: async () => [demo],
          head: async (_signal, asOf) => (asOf === undefined ? headOf(serverRev) : headOf(1)),
          matching: async (filter) => {
            if (filter.project !== "DEM") {
              return [];
            }
            const rev = filter.asOf === "c1" ? 1 : serverRev;
            return [issueAt(rev, true)];
          },
          issue: async () => {
            throw new Error("Unused in board sync test");
          },
          history: async () => ({ items: [] }),
          changes: stream.changes,
        }),
      );
      actor.start();

      const connection = () => {
        const child = actor.getSnapshot().children.connection;
        if (child === undefined) {
          throw new Error("Board has no connection child");
        }
        return child;
      };

      const settleIssues = async (expectedView: "unselected" | "live" | "past") => {
        const target = expectedView === "live" ? "ready" : expectedView;
        await waitFor(actor, (snapshot) => snapshot.matches({ issues: target }), HANG_GUARD);
      };

      const settleConnection = async (expected: ConnectionPhase) => {
        await waitFor(
          connection(),
          (snapshot) => connectionStateOf(snapshot) === expected,
          HANG_GUARD,
        );
      };

      const settleChange = async (nextRev: number, gap?: "truncated" | "cut") => {
        if (
          connectionStateOf(connection().getSnapshot()) !== "live" ||
          stream.active === undefined
        ) {
          throw new Error("Expected a live stream before delivering a change");
        }
        serverRev = nextRev;
        const payload =
          gap === undefined
            ? changeOf(nextRev, [issueAt(nextRev, true)])
            : changeOf(nextRev, [], gap);
        stream.active.push(payload);
        await waitFor(
          connection(),
          (snapshot) => snapshot.context.cursor === `c${String(nextRev)}`,
          HANG_GUARD,
        );
        if (
          actor.getSnapshot().context.scope !== undefined &&
          actor.getSnapshot().context.at === undefined
        ) {
          await waitFor(
            actor,
            (snapshot) =>
              snapshot.matches({ issues: "ready" }) &&
              snapshot.context.issues["DEM-1"]?.revision === nextRev,
            HANG_GUARD,
          );
        }
      };

      return {
        events: {
          STREAM_OPEN: async (_event, context) => {
            await waitFor(connection(), () => stream.openings.length > 0, HANG_GUARD);
            const latest = stream.openings.at(-1);
            latest?.open();
            await settleConnection("live");
            if (context.snapshot.matches({ view: "live" })) {
              await waitFor(
                actor,
                (snapshot) =>
                  snapshot.matches({ issues: "ready" }) &&
                  snapshot.context.issues["DEM-1"]?.revision ===
                    context.snapshot.context.visibleRev,
                HANG_GUARD,
              );
            }
          },
          STREAM_DROP: async () => {
            const phase = connectionStateOf(connection().getSnapshot());
            if (phase === "connecting") {
              await waitFor(connection(), () => stream.openings.length > 0, HANG_GUARD);
              stream.openings.at(-1)?.fail();
            } else if (phase === "live") {
              stream.active?.close();
            }
            await settleConnection("reconnecting");
          },
          RETRY_TIMER: async () => {
            const before = stream.openings.length;
            await vi.advanceTimersByTimeAsync(10_000);
            await settleConnection("connecting");
            await waitFor(connection(), () => stream.openings.length > before, HANG_GUARD);
          },
          SELECT_LIVE: async () => {
            actor.send({ type: "select", scope: projectScope("DEM"), at: undefined });
            await settleIssues("live");
          },
          SELECT_PAST: async () => {
            actor.send({ type: "select", scope: projectScope("DEM"), at: atSecond(1) });
            await settleIssues("past");
          },
          UNSELECT: async () => {
            actor.send({ type: "select", scope: undefined, at: undefined });
            await settleIssues("unselected");
          },
          LIVE_CHANGE: async (_event, context) => {
            await settleChange(context.snapshot.context.serverRev);
          },
          GAP_TRUNCATED: async (_event, context) => {
            await settleChange(context.snapshot.context.serverRev, "truncated");
          },
          GAP_CUT: async (_event, context) => {
            await settleChange(context.snapshot.context.serverRev, "cut");
          },
          STALE_SETTLED: () => {
            const current = actor.getSnapshot().context.issues["DEM-1"];
            const rev = current?.revision ?? 1;
            actor.send({ type: "settled", issues: [issueAt(rev, false)] });
          },
          SERVER_ADVANCE_OFFLINE: (_event, context) => {
            serverRev = context.snapshot.context.serverRev;
          },
        },
        read: () => {
          const snap = actor.getSnapshot();
          const issue = snap.context.issues["DEM-1"];
          return {
            connection: connectionStateOf(connection().getSnapshot()),
            view: issuesViewOf(snap),
            visibleRev: issue?.revision ?? null,
            visibleReady: issue?.ready ?? null,
          };
        },
        dispose: () => {
          actor.stop();
        },
      };
    },
    projectModel: (snapshot) => {
      const value = snapshot.value as {
        connection: ConnectionPhase;
        view: "unselected" | "live" | "past";
      };
      return {
        connection: value.connection,
        view: value.view,
        visibleRev: snapshot.context.visibleRev,
        visibleReady: snapshot.context.visibleReady,
      };
    },
  });
}

describe("board and connection model-based tests", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  test("boardMachine and connectionMachine match every reachable edge of the sync spec", async () => {
    vi.useFakeTimers();

    const { coverage } = await testPaths(boardModel, {
      pathGenerator: "edges",
      stopWhen: (snapshot) => snapshot.context.serverRev >= 3,
      sut: createBoardSut(),
    });

    assertTestCoverage(coverage, { transitions: 1, sutComparisons: 1 });
  });

  test("boardMachine and connectionMachine cover multi-step reconnect, gap, and past isolation flows", async () => {
    vi.useFakeTimers();

    await testPaths(boardModel, {
      stopWhen: (snapshot) => snapshot.context.serverRev >= 3,
      cover: {
        maxStepsPerPath: 8,
        requirements: {
          "drops while connecting, advances offline, retries after backoff, and resyncs on open": [
            ({ event }) => event.type === "SELECT_LIVE",
            ({ event }) => event.type === "STREAM_DROP",
            ({ event }) => event.type === "SERVER_ADVANCE_OFFLINE",
            ({ event }) => event.type === "RETRY_TIMER",
            ({ event }) => event.type === "STREAM_OPEN",
          ],
          "past moment ignores live changes then catches up on return to live": [
            ({ event }) => event.type === "STREAM_OPEN",
            ({ event }) => event.type === "SELECT_PAST",
            ({ event }) => event.type === "LIVE_CHANGE",
            ({ event }) => event.type === "SELECT_LIVE",
          ],
          "recovers from a truncated gap then resists stale settled answer": [
            ({ event, snapshot }) =>
              event.type === "GAP_TRUNCATED" &&
              snapshot.matches({ connection: "live", view: "live" }),
            ({ event, snapshot }) =>
              event.type === "STALE_SETTLED" &&
              snapshot.matches({ connection: "live", view: "live" }),
          ],
        },
      },
      sut: createBoardSut(),
    });
  });

  test("boardMachine ignores unhandled view events without altering visible state", async () => {
    vi.useFakeTimers();

    await testPaths(boardModel, {
      stopWhen: (snapshot) => snapshot.context.serverRev >= 2,
      checkUnhandled: {
        STALE_SETTLED: true,
        SELECT_LIVE: true,
        SELECT_PAST: true,
        UNSELECT: true,
      },
      sut: createBoardSut(),
    });
  });
});
