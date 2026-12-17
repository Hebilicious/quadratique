import { createMachine, types } from "xstate";

export interface PairingModelContext {
  readonly token: string | null;
  readonly pendingCode: string | null;
  readonly saved: string | null;
  readonly appToken: string | null;
  readonly appRestarts: number;
}

export const tokenFor = (code: string): string => `token-${code}`;

export const pairingModel = createMachine({
  id: "pairingModel",
  schemas: {
    context: types<PairingModelContext>(),
    events: {
      CODE: types<{ code: string }>(),
      RESOLVE_CODE: types<Record<string, never>>(),
      REJECT_CODE: types<Record<string, never>>(),
      UNAUTHORIZED: types<Record<string, never>>(),
      STORED: types<{ token: string }>(),
      CLEARED: types<Record<string, never>>(),
    },
  },
  context: {
    token: null,
    pendingCode: null,
    saved: null,
    appToken: null,
    appRestarts: 0,
  },
  initial: "unpaired",
  states: {
    unpaired: {
      on: {
        CODE: ({ event }) => ({
          target: "redeeming",
          context: { pendingCode: event.code },
        }),
        STORED: ({ context, event }) => ({
          target: "paired.running",
          context: {
            token: event.token,
            saved: event.token,
            appToken: event.token,
            appRestarts: context.appRestarts + 1,
          },
        }),
      },
    },
    redeeming: {
      on: {
        CODE: ({ event }) => ({
          target: "redeeming",
          reenter: true,
          context: { pendingCode: event.code },
        }),
        RESOLVE_CODE: ({ context }) => {
          const next = tokenFor(context.pendingCode ?? "");
          return {
            target: "paired.running",
            context: {
              token: next,
              pendingCode: null,
              saved: next,
              appToken: next,
              appRestarts: context.appRestarts + 1,
            },
          };
        },
        REJECT_CODE: ({ context }) =>
          context.token === null
            ? { target: "refused", context: { pendingCode: null } }
            : {
                target: "paired.running",
                context: {
                  pendingCode: null,
                  appToken: context.token,
                  appRestarts: context.appRestarts + 1,
                },
              },
        STORED: ({ event }) => ({
          context: { token: event.token, saved: event.token },
        }),
        CLEARED: () => ({
          context: { token: null, saved: null },
        }),
      },
    },
    refused: {
      on: {
        CODE: ({ event }) => ({
          target: "redeeming",
          context: { pendingCode: event.code },
        }),
        STORED: ({ context, event }) => ({
          target: "paired.running",
          context: {
            token: event.token,
            saved: event.token,
            appToken: event.token,
            appRestarts: context.appRestarts + 1,
          },
        }),
      },
    },
    paired: {
      initial: "running",
      states: {
        running: {
          on: {
            CODE: ({ event }) => ({
              target: "exchanging.trusted",
              context: { pendingCode: event.code },
            }),
            UNAUTHORIZED: ({ context }) => ({
              target: "#pairingModel.unpaired",
              context: {
                token: null,
                saved: context.saved === context.token ? null : context.saved,
                appToken: null,
              },
            }),
            CLEARED: () => ({
              target: "#pairingModel.unpaired",
              context: { token: null, saved: null, appToken: null },
            }),
          },
        },
        exchanging: {
          initial: "trusted",
          states: {
            trusted: {
              on: {
                UNAUTHORIZED: ({ context }) => ({
                  target: "refused",
                  context: {
                    token: null,
                    saved: context.saved === context.token ? null : context.saved,
                  },
                }),
                CLEARED: () => ({
                  target: "refused",
                  context: { token: null, saved: null },
                }),
                REJECT_CODE: () => ({
                  target: "#pairingModel.paired.running",
                  context: { pendingCode: null },
                }),
                CODE: ({ event }) => ({
                  target: "#pairingModel.paired.exchanging.trusted",
                  reenter: true,
                  context: { pendingCode: event.code },
                }),
              },
            },
            refused: {
              on: {
                REJECT_CODE: () => ({
                  target: "#pairingModel.unpaired",
                  context: { token: null, pendingCode: null, appToken: null },
                }),
                CODE: ({ event }) => ({
                  target: "#pairingModel.redeeming",
                  context: { pendingCode: event.code, appToken: null },
                }),
              },
            },
          },
          on: {
            RESOLVE_CODE: ({ context }) => {
              const next = tokenFor(context.pendingCode ?? "");
              const changed = next !== context.token;
              return {
                target: "#pairingModel.paired.running",
                context: {
                  token: next,
                  pendingCode: null,
                  saved: changed ? next : context.saved,
                  appToken: changed ? next : context.appToken,
                },
              };
            },
          },
        },
      },
      on: {
        STORED: ({ context, event }) =>
          event.token === context.token
            ? undefined
            : {
                target: "paired.running",
                reenter: true,
                context: {
                  token: event.token,
                  pendingCode: null,
                  saved: event.token,
                  appToken: event.token,
                  appRestarts: context.appRestarts + 1,
                },
              },
      },
    },
  },
});
