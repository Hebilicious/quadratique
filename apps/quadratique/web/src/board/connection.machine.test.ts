import { afterEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { createActor, waitFor } from "xstate";

import type { Change, Quadratique } from "../core/quadratique.ts";
import { HANG_GUARD } from "../test/fixtures.ts";
import { connectionMachine, connectionPhase } from "./connection.machine.ts";

interface Opening {
  readonly open: () => void;
  readonly fail: () => void;
  readonly close: () => void;
}

function createConnection() {
  const openings: Opening[] = [];
  const changes: Quadratique["changes"] = async (_cursor, signal) => {
    let resolveOpen!: () => void;
    let rejectOpen!: (error: Error) => void;
    let closeStream: (() => void) | undefined;
    let closed = false;
    const gate = new Promise<void>((resolve, reject) => {
      resolveOpen = resolve;
      rejectOpen = reject;
    });

    openings.push({
      open: () => resolveOpen(),
      fail: () => rejectOpen(new Error("connection refused")),
      close: () => {
        closed = true;
        closeStream?.();
      },
    });

    signal.addEventListener(
      "abort",
      () => {
        closed = true;
        closeStream?.();
      },
      { once: true },
    );

    await gate;
    return {
      [Symbol.asyncIterator](): AsyncIterator<Change> {
        return {
          next: async () => {
            if (!closed && !signal.aborted) {
              await new Promise<void>((resolve) => {
                closeStream = resolve;
              });
            }
            return { value: undefined, done: true };
          },
        };
      },
    };
  };

  const actor = createActor(connectionMachine({ changes }));
  actor.start();
  onTestFinished(() => {
    actor.stop();
  });
  return { actor, openings };
}

describe("connectionPhase", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  test("starts in connecting, stays reconnecting across retry attempts, and returns to live on open", async () => {
    vi.useFakeTimers();
    const { actor, openings } = createConnection();

    await waitFor(actor, () => openings.length === 1, HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("connecting");

    openings[0]!.fail();
    await waitFor(actor, (snapshot) => snapshot.matches("reconnecting"), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    await vi.advanceTimersByTimeAsync(1_000);
    await waitFor(actor, () => openings.length === 2, HANG_GUARD);
    expect(actor.getSnapshot().matches({ following: "connecting" })).toBe(true);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    openings[1]!.open();
    await waitFor(actor, (snapshot) => snapshot.matches({ following: "live" }), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("live");

    openings[1]!.close();
    await waitFor(actor, (snapshot) => snapshot.matches("reconnecting"), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    await vi.advanceTimersByTimeAsync(1_000);
    await waitFor(actor, () => openings.length === 3, HANG_GUARD);
    expect(actor.getSnapshot().matches({ following: "connecting" })).toBe(true);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    openings[2]!.fail();
    await waitFor(actor, (snapshot) => snapshot.matches("reconnecting"), HANG_GUARD);
    await vi.advanceTimersByTimeAsync(2_000);
    await waitFor(actor, () => openings.length === 4, HANG_GUARD);
    expect(actor.getSnapshot().matches({ following: "connecting" })).toBe(true);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    openings[3]!.open();
    await waitFor(actor, (snapshot) => snapshot.matches({ following: "live" }), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("live");
  });
});
