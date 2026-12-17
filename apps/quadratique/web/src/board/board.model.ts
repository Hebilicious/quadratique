import { createMachine, types } from "xstate";

export interface BoardModelContext {
  readonly serverRev: number;
  readonly visibleRev: number | null;
  readonly visibleReady: boolean | null;
  readonly hasCursor: boolean;
}

const advanceServer = ({ context }: { readonly context: BoardModelContext }) =>
  context.serverRev < 3
    ? { context: { serverRev: context.serverRev + 1, hasCursor: true } }
    : undefined;

const applyLiveUpdate = ({
  context,
  value,
}: {
  readonly context: BoardModelContext;
  readonly value: unknown;
}) =>
  typeof value === "object" &&
  value !== null &&
  "connection" in value &&
  value.connection === "live" &&
  context.serverRev < 3
    ? { context: { visibleRev: context.serverRev + 1, visibleReady: true } }
    : undefined;

export const boardModel = createMachine({
  id: "boardModel",
  schemas: {
    context: types<BoardModelContext>(),
    events: {
      STREAM_OPEN: types<Record<string, never>>(),
      STREAM_DROP: types<Record<string, never>>(),
      RETRY_TIMER: types<Record<string, never>>(),
      SELECT_LIVE: types<Record<string, never>>(),
      SELECT_PAST: types<Record<string, never>>(),
      UNSELECT: types<Record<string, never>>(),
      LIVE_CHANGE: types<Record<string, never>>(),
      GAP_TRUNCATED: types<Record<string, never>>(),
      GAP_CUT: types<Record<string, never>>(),
      STALE_SETTLED: types<Record<string, never>>(),
      SERVER_ADVANCE_OFFLINE: types<Record<string, never>>(),
    },
  },
  context: {
    serverRev: 1,
    visibleRev: null,
    visibleReady: null,
    hasCursor: false,
  },
  type: "parallel",
  states: {
    connection: {
      initial: "connecting",
      states: {
        connecting: {
          on: {
            STREAM_OPEN: ({ context, value }) => {
              const viewingLive =
                typeof value === "object" && "view" in value && value.view === "live";
              return {
                target: "live",
                context:
                  viewingLive && !context.hasCursor
                    ? { visibleRev: context.serverRev, visibleReady: true }
                    : {},
              };
            },
            STREAM_DROP: { target: "reconnecting" },
          },
        },
        live: {
          on: {
            STREAM_DROP: { target: "reconnecting" },
            LIVE_CHANGE: advanceServer,
            GAP_TRUNCATED: advanceServer,
            GAP_CUT: advanceServer,
          },
        },
        reconnecting: {
          on: {
            RETRY_TIMER: { target: "connecting" },
            SERVER_ADVANCE_OFFLINE: ({ context }) =>
              context.serverRev < 3 ? { context: { serverRev: context.serverRev + 1 } } : undefined,
          },
        },
      },
    },
    view: {
      initial: "unselected",
      states: {
        unselected: {
          on: {
            SELECT_LIVE: ({ context }) => ({
              target: "live",
              context: { visibleRev: context.serverRev, visibleReady: true },
            }),
            SELECT_PAST: () => ({
              target: "past",
              context: { visibleRev: 1, visibleReady: true },
            }),
          },
        },
        live: {
          on: {
            UNSELECT: () => ({
              target: "unselected",
              context: { visibleRev: null, visibleReady: null },
            }),
            SELECT_PAST: () => ({
              target: "past",
              context: { visibleRev: 1, visibleReady: true },
            }),
            LIVE_CHANGE: applyLiveUpdate,
            GAP_TRUNCATED: applyLiveUpdate,
            GAP_CUT: applyLiveUpdate,
            STALE_SETTLED: ({ context }) => (context.visibleRev !== null ? {} : undefined),
          },
        },
        past: {
          on: {
            SELECT_LIVE: ({ context }) => ({
              target: "live",
              context: { visibleRev: context.serverRev, visibleReady: true },
            }),
            UNSELECT: () => ({
              target: "unselected",
              context: { visibleRev: null, visibleReady: null },
            }),
          },
        },
      },
    },
  },
});
