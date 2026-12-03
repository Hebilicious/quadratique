import { describe, expect, it } from "vitest";

import type { Change, Missed } from "../core/quadratique.ts";
import { liveBrowser, shareLive, type LiveBrowser } from "./live.ts";
import type { Snapshot } from "./saved-views.machine.ts";

/** A stream that never ends by itself, as the server's: the test pushes items and ends it. */
function stream<T>() {
  const items: T[] = [];
  let ended = false;
  let wake = (): void => {};
  return {
    push: (item: T) => {
      items.push(item);
      wake();
    },
    end: () => {
      ended = true;
      wake();
    },
    iterable: (async function* () {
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
    })(),
  };
}

const change = (commit: string): Change => ({
  cursor: commit,
  truncated: false,
  payload: {
    commit,
    at: "2026-11-26T10:00:00Z",
    operation: "issue.create",
    author: { kind: "human", name: "tester" },
    issues: [],
    projects: [],
  },
});

/** A tab of one browser: the real Web Locks and BroadcastChannel of Node, under a name of the test's own. */
function tab(name: string) {
  const opened: (string | undefined)[] = [];
  const issueStreams: ReturnType<typeof stream<Change>>[] = [];
  const browser = liveBrowser(globalThis, name);
  if (browser === undefined) {
    throw new Error("Node has Web Locks and BroadcastChannel");
  }
  let granted = (): void => {};
  const holds = new Promise<void>((resolve) => {
    granted = resolve;
  });
  const watched: LiveBrowser = {
    ...browser,
    hold: (onGranted) =>
      browser.hold(() => {
        onGranted();
        granted();
      }),
  };
  const live = shareLive(
    {
      changes: async (cursor) => {
        opened.push(cursor);
        const made = stream<Change>();
        issueStreams.push(made);
        return made.iterable;
      },
      viewChanges: async () => stream<Snapshot>().iterable,
    },
    watched,
  );
  return {
    live,
    holds,
    opened,
    issueStreams,
    follow: async (cursor?: string) => {
      const abort = new AbortController();
      const items = await live.sources.changes(cursor, abort.signal);
      return items[Symbol.asyncIterator]();
    },
  };
}

const next = async <T>(items: AsyncIterator<T>) => await items.next();

describe("the live streams shared by the tabs of one browser", () => {
  it("only the tab that holds the lock opens the stream, and the others get each change from it", async () => {
    const holder = tab("live-one");
    await holder.holds;
    const follower = tab("live-one");
    const held = await holder.follow();
    const followed = await follower.follow();

    holder.issueStreams[0]?.push(change("c1"));

    expect(await next(held)).toEqual({ done: false, value: change("c1") });
    expect(await next(followed)).toEqual({ done: false, value: change("c1") });
    expect(holder.opened).toEqual([undefined]);
    expect(follower.opened).toEqual([]);
    holder.live.dispose();
    follower.live.dispose();
  });

  it("when the holder closes, the next tab resumes the stream from its cursor, and the others read again what they may have missed", async () => {
    const first = tab("live-handover");
    await first.holds;
    const second = tab("live-handover");
    const third = tab("live-handover");
    await first.follow();
    const secondFollowed = await second.follow();
    const thirdFollowed = await third.follow();
    first.issueStreams[0]?.push(change("c1"));
    expect((await next(secondFollowed)).value).toEqual(change("c1"));
    expect((await next(thirdFollowed)).value).toEqual(change("c1"));

    first.live.dispose();
    await second.holds;

    expect(await next(secondFollowed)).toEqual({ done: true, value: undefined });
    expect(await next(thirdFollowed)).toEqual({ done: true, value: undefined });
    const resumed = await second.follow("c1");
    expect(second.opened).toEqual(["c1"]);
    const refollowed = await third.follow("c1");
    second.issueStreams[0]?.push(change("c2"));
    expect((await next(refollowed)).value).toEqual({ missed: true } satisfies Missed);
    expect((await next(refollowed)).value).toEqual(change("c2"));
    expect((await next(resumed)).value).toEqual(change("c2"));
    expect(third.opened).toEqual([]);
    second.live.dispose();
    third.live.dispose();
  });

  it("a tab opened while another holds the stream follows it once the holder says it is open", async () => {
    const holder = tab("live-late");
    await holder.holds;
    await holder.follow();
    const late = tab("live-late");

    const followed = await late.follow();
    holder.issueStreams[0]?.push(change("c1"));

    expect((await next(followed)).value).toEqual(change("c1"));
    holder.live.dispose();
    late.live.dispose();
  });

  it("when the holder's stream ends, refused or broken, what the others follow ends too, and they wait for it to open again", async () => {
    const holder = tab("live-refused");
    await holder.holds;
    await holder.follow();
    const follower = tab("live-refused");
    const followed = await follower.follow();

    holder.issueStreams[0]?.end();

    expect(await next(followed)).toEqual({ done: true, value: undefined });
    const waiting = follower.follow("c0");
    await holder.follow();
    const again = await waiting;
    expect((await next(again)).value).toEqual({ missed: true });
    holder.live.dispose();
    follower.live.dispose();
  });

  it("a browser without Web Locks or BroadcastChannel gives each tab its own streams", () => {
    expect(liveBrowser({ navigator: {}, BroadcastChannel })).toBeUndefined();
    expect(liveBrowser({ navigator })).toBeUndefined();
    const sources = {
      changes: async () => stream<Change>().iterable,
      viewChanges: async () => stream<Snapshot>().iterable,
    };
    expect(shareLive(sources, undefined).sources).toBe(sources);
  });
});
