import { createMachine, types } from "xstate";

export interface EditModelContext {
  readonly pageRev: number;
  readonly serverRev: number;
  readonly hasDraft: boolean;
  readonly landed: boolean;
  readonly savedCount: number;
  readonly saveCalls: number;
  readonly refreshCalls: number;
}

export const editModel = createMachine({
  id: "editModel",
  schemas: {
    context: types<EditModelContext>(),
    events: {
      START: types<Record<string, never>>(),
      SUBMIT: types<Record<string, never>>(),
      SAVE: types<Record<string, never>>(),
      CANCEL: types<Record<string, never>>(),
      SAVE_OK: types<Record<string, never>>(),
      SAVE_REFUSED: types<Record<string, never>>(),
      SAVE_STALE: types<Record<string, never>>(),
      REMOTE_CHANGE: types<Record<string, never>>(),
      REMOTE_LANDED: types<Record<string, never>>(),
      PAGE_REVISED: types<Record<string, never>>(),
    },
  },
  context: {
    pageRev: 1,
    serverRev: 1,
    hasDraft: false,
    landed: false,
    savedCount: 0,
    saveCalls: 0,
    refreshCalls: 0,
  },
  initial: "idle",
  states: {
    idle: {
      on: {
        START: () => ({ target: "editing", context: { hasDraft: true, landed: false } }),
        SUBMIT: ({ context }) => ({
          target: "saving",
          context: { saveCalls: context.saveCalls + 1 },
        }),
        REMOTE_CHANGE: ({ context }) =>
          context.serverRev === context.pageRev && context.serverRev < 3
            ? { context: { serverRev: context.serverRev + 1, landed: false } }
            : undefined,
      },
    },
    editing: {
      on: {
        SAVE: ({ context }) => ({
          target: "saving",
          context: { saveCalls: context.saveCalls + 1 },
        }),
        CANCEL: () => ({ target: "idle", context: { hasDraft: false, landed: false } }),
        REMOTE_CHANGE: ({ context }) =>
          context.serverRev === context.pageRev && context.serverRev < 3
            ? { context: { serverRev: context.serverRev + 1, landed: false } }
            : undefined,
        REMOTE_LANDED: ({ context }) =>
          context.serverRev === context.pageRev && context.serverRev < 3
            ? { context: { serverRev: context.serverRev + 1, landed: true } }
            : undefined,
      },
    },
    saving: {
      on: {
        SAVE_OK: ({ context }) =>
          context.serverRev === context.pageRev
            ? {
                target: "idle",
                context: {
                  pageRev: context.serverRev + 1,
                  serverRev: context.serverRev + 1,
                  hasDraft: false,
                  landed: false,
                  savedCount: context.savedCount + 1,
                },
              }
            : undefined,
        SAVE_REFUSED: ({ context }) =>
          context.serverRev === context.pageRev ? { target: "refused" } : undefined,
        SAVE_STALE: ({ context }) =>
          context.serverRev > context.pageRev
            ? { target: "stale.refreshing", context: { refreshCalls: context.refreshCalls + 1 } }
            : undefined,
      },
    },
    refused: {
      on: {
        START: () => ({ target: "editing", context: { hasDraft: true } }),
        SUBMIT: ({ context }) => ({
          target: "saving",
          context: { saveCalls: context.saveCalls + 1 },
        }),
        SAVE: ({ context }) => ({
          target: "saving",
          context: { saveCalls: context.saveCalls + 1 },
        }),
        CANCEL: () => ({ target: "idle", context: { hasDraft: false, landed: false } }),
      },
    },
    stale: {
      initial: "refreshing",
      states: {
        refreshing: {
          on: {
            PAGE_REVISED: ({ context }) =>
              context.landed
                ? {
                    target: "#editModel.idle",
                    context: { pageRev: context.serverRev, hasDraft: false, landed: false },
                  }
                : {
                    target: "refreshed",
                    context: { pageRev: context.serverRev },
                  },
          },
        },
        refreshed: {
          on: {
            SAVE: ({ context }) => ({
              target: "#editModel.saving",
              context: { saveCalls: context.saveCalls + 1 },
            }),
            SUBMIT: ({ context }) => ({
              target: "#editModel.saving",
              context: { saveCalls: context.saveCalls + 1 },
            }),
          },
        },
      },
      on: {
        CANCEL: () => ({ target: "idle", context: { hasDraft: false, landed: false } }),
      },
    },
  },
});
