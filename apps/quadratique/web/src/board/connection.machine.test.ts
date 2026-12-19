import { afterEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { createActor, waitFor } from "xstate";

import { ControllableStream, HANG_GUARD } from "../test/fixtures.ts";
import { connectionMachine, connectionPhase } from "./connection.machine.ts";

describe("connectionPhase", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  test("starts in connecting, stays reconnecting across retry attempts, and returns to live on open", async () => {
    vi.useFakeTimers();
    const stream = new ControllableStream();
    const actor = createActor(connectionMachine({ changes: stream.changes }));
    actor.start();
    onTestFinished(() => {
      actor.stop();
    });

    await waitFor(actor, () => stream.openings.length === 1, HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("connecting");

    stream.openings[0]!.fail();
    await waitFor(actor, (snapshot) => snapshot.matches("reconnecting"), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    await vi.advanceTimersByTimeAsync(1_000);
    await waitFor(actor, () => stream.openings.length === 2, HANG_GUARD);
    expect(actor.getSnapshot().matches({ following: "connecting" })).toBe(true);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    stream.openings[1]!.open();
    await waitFor(actor, (snapshot) => snapshot.matches({ following: "live" }), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("live");

    stream.openings[1]!.close();
    await waitFor(actor, (snapshot) => snapshot.matches("reconnecting"), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    await vi.advanceTimersByTimeAsync(1_000);
    await waitFor(actor, () => stream.openings.length === 3, HANG_GUARD);
    expect(actor.getSnapshot().matches({ following: "connecting" })).toBe(true);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    stream.openings[2]!.fail();
    await waitFor(actor, (snapshot) => snapshot.matches("reconnecting"), HANG_GUARD);
    await vi.advanceTimersByTimeAsync(2_000);
    await waitFor(actor, () => stream.openings.length === 4, HANG_GUARD);
    expect(actor.getSnapshot().matches({ following: "connecting" })).toBe(true);
    expect(connectionPhase(actor.getSnapshot())).toBe("reconnecting");

    stream.openings[3]!.open();
    await waitFor(actor, (snapshot) => snapshot.matches({ following: "live" }), HANG_GUARD);
    expect(connectionPhase(actor.getSnapshot())).toBe("live");
  });
});
