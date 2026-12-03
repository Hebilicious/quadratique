import { createCallbackLogic, setup, types } from "xstate";

export interface LiveRolePorts {
  /** Asks for the lock that one tab of the browser holds; calls `granted` once this tab holds it. The function it
   * returns gives the lock back, or withdraws the request. */
  readonly hold: (granted: () => void) => () => void;
  /** This tab now holds the live streams: it tells the other tabs, and ends what it followed from the holder. */
  readonly took: () => void;
}

/**
 * Which tab of the browser holds the live streams. A tab `follows` until the browser gives it the lock, then `holds`
 * it until the app ends: the browser gives the lock to the next tab when the holder's page closes or crashes. A
 * holder never goes back to following, so the lock is asked for once, for the whole life of the actor.
 */
export function liveRoleMachine(ports: LiveRolePorts) {
  const lock = createCallbackLogic<{ type: "never" }>(({ sendBack }) =>
    ports.hold(() => {
      sendBack({ type: "granted" });
    }),
  );
  return setup({
    schemas: { events: { granted: types<void>() } },
    actors: { lock },
  }).createMachine({
    id: "liveRole",
    invoke: { src: "lock" },
    initial: "following",
    states: {
      following: { on: { granted: { target: "holding" } } },
      holding: { entry: (_, enq) => enq(ports.took) },
    },
  });
}
