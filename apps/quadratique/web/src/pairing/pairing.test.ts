import { assertTestCoverage, createSut, testPaths } from "@xstate/test/paths";
import { describe, test } from "vitest";
import { createActor, waitFor, type StateValue } from "xstate";

import { HANG_GUARD, memoryStorage, serializeStateValue } from "../test/fixtures.ts";
import { pairingMachine } from "./pairing.machine.ts";
import { pairingModel, tokenFor } from "./pairing.model.ts";
import { TOKEN_KEY, tokenStore } from "./pairing.ts";

function createPairingSut() {
  return createSut(pairingModel, {
    create: () => {
      const { values: backing, storage } = memoryStorage();
      const tokens = tokenStore(() => storage);

      const pending: { code: string; settle: (ok: boolean) => void }[] = [];
      let appToken: string | null = null;
      let appRestarts = 0;
      let unauthorized: (() => void) | undefined;

      const actor = createActor(
        pairingMachine(
          {
            redeem: async (code) => {
              const ok = await new Promise<boolean>((settle) => {
                pending.push({ code, settle });
              });
              if (!ok) {
                throw new Error("refused");
              }
              return tokenFor(code);
            },
            save: tokens.save,
            drop: tokens.drop,
            open: (token, onUnauthorized) => {
              appToken = token;
              appRestarts += 1;
              unauthorized = onUnauthorized;
              return {
                end: () => {
                  appToken = null;
                },
                use: (next) => {
                  appToken = next;
                },
              };
            },
          },
          { code: undefined, saved: undefined },
        ),
      );
      actor.start();

      const waitRedeemQueued = async (expectedCount: number) => {
        await waitFor(actor, () => pending.length >= expectedCount, HANG_GUARD);
      };

      const settleActiveRedeem = async (ok: boolean, expectedState: StateValue) => {
        const active = pending.at(-1);
        if (active === undefined) {
          throw new Error("Expected an active redemption");
        }
        active.settle(ok);
        await waitFor(
          actor,
          (snapshot) => serializeStateValue(snapshot.value) === serializeStateValue(expectedState),
          HANG_GUARD,
        );
      };

      return {
        events: {
          CODE: async ({ code }, context) => {
            const before = pending.length;
            actor.send({ type: "code", code });
            if (
              context.snapshot.matches("redeeming") ||
              context.snapshot.matches({ paired: "exchanging" })
            ) {
              await waitRedeemQueued(before + 1);
            }
          },
          RESOLVE_CODE: async (_event, context) => {
            await settleActiveRedeem(true, context.snapshot.value);
          },
          REJECT_CODE: async (_event, context) => {
            await settleActiveRedeem(false, context.snapshot.value);
          },
          UNAUTHORIZED: () => {
            if (unauthorized !== undefined && appToken !== null) {
              unauthorized();
            } else {
              actor.send({ type: "unauthorized" });
            }
          },
          STORED: ({ token }) => {
            const current = actor.getSnapshot();
            const isSameWhilePaired = current.matches("paired") && current.context.token === token;
            if (!isSameWhilePaired) {
              backing.set(TOKEN_KEY, token);
            }
            actor.send({ type: "stored", token });
          },
          CLEARED: () => {
            backing.delete(TOKEN_KEY);
            actor.send({ type: "cleared" });
          },
        },
        read: () => ({
          state: serializeStateValue(actor.getSnapshot().value),
          saved: tokens.saved() ?? null,
          appToken,
          appRestarts,
        }),
        dispose: () => {
          actor.stop();
        },
      };
    },
    projectModel: (snapshot) => ({
      state: serializeStateValue(snapshot.value),
      saved: snapshot.context.saved,
      appToken: snapshot.context.appToken,
      appRestarts: snapshot.context.appRestarts,
    }),
  });
}

const pairingEvents = {
  CODE: [
    { case: "c1", generate: () => ({ code: "c1" }) },
    { case: "c2", generate: () => ({ code: "c2" }) },
  ],
  STORED: [
    { case: "token-c1", generate: () => ({ token: "token-c1" }) },
    { case: "token-c2", generate: () => ({ token: "token-c2" }) },
  ],
};

const pairingCases = {
  CODE: [{ code: "c1" }, { code: "c2" }],
  STORED: [{ token: "token-c1" }, { token: "token-c2" }],
};

describe("pairing model-based tests", () => {
  test("pairingMachine matches the pairing specification across every reachable edge", async () => {
    const { coverage } = await testPaths(pairingModel, {
      cases: pairingCases,
      stopWhen: (snapshot) => snapshot.context.appRestarts >= 2,
      sut: createPairingSut(),
    });

    assertTestCoverage(coverage, { transitions: 1, sutComparisons: 1 });
  });

  test("pairingMachine covers multi-step exchange and recovery sequences", async () => {
    await testPaths(pairingModel, {
      events: pairingEvents,
      samples: 1,
      serializeState: (snapshot) =>
        JSON.stringify({
          v: snapshot.value,
          t: snapshot.context.token,
          p: snapshot.context.pendingCode,
          s: snapshot.context.saved,
          a: snapshot.context.appToken,
        }),
      cover: {
        maxStepsPerPath: 8,
        requirements: {
          "401 during exchange outlived by valid code keeps app running without restart": [
            ({ event, snapshots }) =>
              event.type === "UNAUTHORIZED" &&
              snapshots[0]?.matches({ paired: { exchanging: "trusted" } }) === true,
            ({ event, snapshots, snapshot }) =>
              event.type === "RESOLVE_CODE" &&
              snapshot.matches({ paired: "running" }) &&
              snapshots[0]?.context.appRestarts === snapshots[1]?.context.appRestarts,
          ],
          "401 during exchange followed by refused code unpairs": [
            ({ event, snapshots }) =>
              event.type === "UNAUTHORIZED" &&
              snapshots[0]?.matches({ paired: { exchanging: "trusted" } }) === true,
            ({ event, snapshot }) => event.type === "REJECT_CODE" && snapshot.matches("unpaired"),
          ],
          "stored token during redeeming rescues a rejected code": [
            ({ event, snapshot }) => event.type === "CODE" && snapshot.matches("redeeming"),
            ({ event }) => event.type === "STORED",
            ({ event, snapshot }) =>
              event.type === "REJECT_CODE" && snapshot.matches({ paired: "running" }),
          ],
          "second code replaces an in-flight redemption": [
            ({ event, snapshot }) => event.type === "CODE" && snapshot.matches("redeeming"),
            ({ event, snapshot }) => event.type === "CODE" && snapshot.matches("redeeming"),
            ({ event, snapshot }) =>
              event.type === "RESOLVE_CODE" && snapshot.matches({ paired: "running" }),
          ],
        },
      },
      sut: createPairingSut(),
    });
  });

  test("pairingMachine ignores unhandled events without mutating state or storage", async () => {
    await testPaths(pairingModel, {
      cases: pairingCases,
      stopWhen: (snapshot) => snapshot.context.appRestarts >= 2,
      checkUnhandled: {
        UNAUTHORIZED: true,
        CLEARED: true,
        STORED: true,
      },
      sut: createPairingSut(),
    });
  });
});
