import type { StateValue } from "xstate";

import type { IssueSummary, Project } from "../board/model.ts";
import type { Change, Quadratique } from "../core/quadratique.ts";

export const HANG_GUARD = { timeout: 30_000 };

export const atSecond = (second: number): string =>
  `2026-11-18T10:00:${String(second).padStart(2, "0")}.000Z`;

export const serializeStateValue = (value: StateValue): string =>
  typeof value === "string" ? value : JSON.stringify(value);

export function memoryStorage(): {
  readonly values: Map<string, string>;
  readonly storage: Storage;
} {
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => {
      values.set(key, value);
    },
    removeItem: (key: string) => {
      values.delete(key);
    },
  } as unknown as Storage;
  return { values, storage };
}

export const demo: Project = {
  key: "DEM",
  name: "Demo",
  workflow: {
    statuses: [
      { key: "backlog", name: "Backlog", category: "backlog" },
      { key: "todo", name: "Todo", category: "unstarted" },
      { key: "doing", name: "Doing", category: "started" },
      { key: "checking", name: "Checking", category: "started" },
      { key: "landed", name: "Landed", category: "started" },
      { key: "done", name: "Done", category: "completed" },
    ],
    moves: { claim: "doing", review: "checking", merge: "landed", release: "todo" },
  },
};

export function summary(id: string, fields: Partial<IssueSummary> = {}): IssueSummary {
  return {
    id,
    project: "DEM",
    title: `Issue ${id}`,
    status: "todo",
    category: "unstarted",
    priority: 0,
    labels: [],
    ready: true,
    blockedBy: [],
    order: 1,
    revision: 1,
    ...fields,
  };
}

export class Calls<T> {
  private readonly received: T[] = [];
  private readonly waiting = new Map<number, (call: T) => void>();

  add(call: T): void {
    this.received.push(call);
    this.waiting.get(this.received.length)?.(call);
  }

  async nth(count: number): Promise<T> {
    const known = this.received[count - 1];
    if (known !== undefined) {
      return known;
    }
    return await new Promise<T>((resolve) => {
      this.waiting.set(count, resolve);
    });
  }
}

export interface PendingStream {
  readonly cursor: string | undefined;
  readonly open: () => void;
  readonly fail: () => void;
  readonly push: (change: Change) => void;
  readonly close: () => void;
}

export class ControllableStream {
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
