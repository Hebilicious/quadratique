import { createMachine, types } from "xstate";

export interface ReconnectModelContext {
  readonly serverDelta: number;
  readonly visibleDelta: number;
}

export const reconnectModel = createMachine({
  id: "browserReconnect",
  schemas: {
    context: types<ReconnectModelContext>(),
    events: {
      CREATE_LIVE: types<Record<string, never>>(),
      STOP_SERVER: types<Record<string, never>>(),
      CREATE_WHILE_DOWN: types<Record<string, never>>(),
      START_SERVER: types<Record<string, never>>(),
    },
  },
  context: { serverDelta: 0, visibleDelta: 0 },
  initial: "live",
  states: {
    live: {
      on: {
        CREATE_LIVE: ({ context }) =>
          context.serverDelta < 3
            ? {
                context: {
                  serverDelta: context.serverDelta + 1,
                  visibleDelta: context.serverDelta + 1,
                },
              }
            : undefined,
        STOP_SERVER: { target: "reconnecting" },
      },
    },
    reconnecting: {
      on: {
        CREATE_WHILE_DOWN: ({ context }) =>
          context.serverDelta < 3
            ? { context: { serverDelta: context.serverDelta + 1 } }
            : undefined,
        START_SERVER: ({ context }) => ({
          target: "live",
          context: { visibleDelta: context.serverDelta },
        }),
      },
    },
  },
});
