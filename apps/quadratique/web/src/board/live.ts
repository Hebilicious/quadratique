import { createActor } from "xstate";

import type { Change, Missed, Quadratique } from "../core/quadratique.ts";
import { liveRoleMachine } from "./live.machine.ts";
import type { SavedViewPorts, Snapshot } from "./saved-views.machine.ts";

/** The two streams that never end; each one holds a connection of the browser while it is open. */
export interface LiveSources {
  readonly changes: Quadratique["changes"];
  readonly viewChanges: SavedViewPorts["changes"];
}

type Stream = "issue.changed" | "view.changed";

/** What the tabs of one browser say to each other on the channel. */
export type LiveMessage =
  /** A tab now holds the live streams: what the others followed from the former holder ends. */
  | { readonly type: "holder" }
  /** A tab that follows asks whether the holder's stream is open. */
  | { readonly type: "ask"; readonly stream: Stream }
  | { readonly type: "open"; readonly stream: Stream }
  | { readonly type: "lost"; readonly stream: Stream }
  | { readonly type: "item"; readonly stream: Stream; readonly item: unknown };

export interface LiveChannel {
  readonly postMessage: (message: LiveMessage) => void;
  readonly addEventListener: (
    type: "message",
    listener: (event: { readonly data: LiveMessage }) => void,
  ) => void;
  readonly close: () => void;
}

/** What the browser gives to share the live streams between its tabs. */
export interface LiveBrowser {
  /** Asks for the lock; calls `granted` once this tab holds it. The function it returns gives the lock back. */
  readonly hold: (granted: () => void) => () => void;
  readonly channel: () => LiveChannel;
}

const NAME = "quadratique.live";

/** The browser's Web Locks and BroadcastChannel under `name`, or `undefined` when it lacks one of them. */
export function liveBrowser(
  scope: { readonly navigator?: { readonly locks?: LockManager }; readonly BroadcastChannel?: unknown },
  name = NAME,
): LiveBrowser | undefined {
  const locks = scope.navigator?.locks;
  if (typeof locks?.request !== "function" || typeof scope.BroadcastChannel !== "function") {
    return undefined;
  }
  return {
    hold: (granted) => {
      const withdraw = new AbortController();
      let giveBack = (): void => {};
      const given = new Promise<void>((resolve) => {
        giveBack = resolve;
      });
      locks
        .request(name, { signal: withdraw.signal }, async () => {
          granted();
          await given;
        })
        .catch(() => {
          // Withdrawn before the browser gave the lock.
        });
      return () => {
        withdraw.abort();
        giveBack();
      };
    },
    channel: () => new BroadcastChannel(name),
  };
}

/** A subscription of a tab that follows: `stop` ends it, and its machine opens it again. */
interface Following {
  readonly stream: Stream;
  readonly hear: (message: LiveMessage) => void;
  readonly stop: () => void;
}

const MISSED: Missed = { missed: true };

/**
 * The live streams of one tab, shared with the other tabs of the browser. The tab that holds the lock opens the real
 * streams and forwards each item on the channel; the others follow the channel, and each tab applies an item the same
 * way whichever way it came. When the holder closes, the browser gives the lock to the next tab: what every tab
 * followed ends, and each machine opens its stream again as after any loss. The new holder resumes the issue stream
 * from its cursor; a tab that follows cannot resume from a cursor, so it hears that it may have missed changes and
 * reads them again. A browser without Web Locks or BroadcastChannel gives each tab its own streams.
 */
export function shareLive(
  sources: LiveSources,
  browser: LiveBrowser | undefined,
): { readonly sources: LiveSources; readonly dispose: () => void } {
  if (browser === undefined) {
    return { sources, dispose: () => {} };
  }
  const channel = browser.channel();
  let closed = false;
  const post = (message: LiveMessage) => {
    if (!closed) {
      channel.postMessage(message);
    }
  };
  const opened = new Set<Stream>();
  const followings = new Set<Following>();
  const stopFollowing = () => {
    for (const following of followings) {
      following.stop();
    }
  };

  const role = createActor(
    liveRoleMachine({
      hold: browser.hold,
      took: () => {
        stopFollowing();
        post({ type: "holder" });
      },
    }),
  );
  const holding = () => role.getSnapshot().matches("holding");

  channel.addEventListener("message", ({ data }) => {
    if (data.type === "holder") {
      stopFollowing();
    } else if (data.type === "ask") {
      if (holding() && opened.has(data.stream)) {
        post({ type: "open", stream: data.stream });
      }
    } else {
      for (const following of followings) {
        if (following.stream === data.stream) {
          following.hear(data);
        }
      }
    }
  });

  /** The holder's stream, each item forwarded to the other tabs. */
  const forwarded = <T>(stream: Stream, items: AsyncIterable<T>): AsyncIterable<T> => {
    opened.add(stream);
    post({ type: "open", stream });
    return (async function* () {
      try {
        for await (const item of items) {
          post({ type: "item", stream, item });
          yield item;
        }
      } finally {
        opened.delete(stream);
        post({ type: "lost", stream });
      }
    })();
  };

  /**
   * The holder's stream as the channel brings it. It opens once the holder's stream is open, and ends when the
   * holder's stream ends, when a tab takes the lock, or on `signal`.
   */
  const followed = async <T>(stream: Stream, signal: AbortSignal): Promise<AsyncIterable<T>> =>
    await new Promise((resolve, reject) => {
      if (signal.aborted || holding()) {
        reject(new Error(`${stream} is not followed`));
        return;
      }
      const items: T[] = [];
      let open = false;
      let ended = false;
      let wake = (): void => {};
      const end = () => {
        followings.delete(following);
        signal.removeEventListener("abort", end);
        ended = true;
        wake();
        if (!open) {
          reject(new Error(`${stream} is no longer followed`));
        }
      };
      const read = async function* () {
        while (true) {
          const next = items.shift();
          if (next !== undefined) {
            yield next;
          } else if (ended) {
            return;
          } else {
            await new Promise<void>((woken) => {
              wake = woken;
            });
          }
        }
      };
      const following: Following = {
        stream,
        stop: end,
        hear: (message) => {
          if (message.type === "item") {
            // BOUNDARY: the holder forwards the items that its own core decoded.
            items.push(message.item as T);
            wake();
          } else if (message.type === "open" && !open) {
            open = true;
            resolve(read());
          } else if (message.type === "lost" && open) {
            end();
          }
        },
      };
      followings.add(following);
      signal.addEventListener("abort", end);
      post({ type: "ask", stream });
    });

  role.start();
  return {
    sources: {
      changes: async (cursor, signal) => {
        if (holding()) {
          return forwarded("issue.changed", await sources.changes(cursor, signal));
        }
        const items = await followed<Change | Missed>("issue.changed", signal);
        if (cursor === undefined) {
          return items;
        }
        return (async function* () {
          yield MISSED;
          yield* items;
        })();
      },
      viewChanges: async (signal) =>
        holding()
          ? forwarded("view.changed", await sources.viewChanges(signal))
          : await followed<Snapshot>("view.changed", signal),
    },
    dispose: () => {
      role.stop();
      stopFollowing();
      closed = true;
      channel.close();
    },
  };
}
