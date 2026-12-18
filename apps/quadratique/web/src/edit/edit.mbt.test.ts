import { assertTestCoverage, createSut, testPaths } from "@xstate/test/paths";
import { describe, test } from "vitest";
import { createActor, waitFor, type StateValue } from "xstate";

import { Refused } from "../core/quadratique.ts";
import { HANG_GUARD, serializeStateValue } from "../test/fixtures.ts";
import { Drafts } from "./drafts.ts";
import { editMachine } from "./edit.machine.ts";
import { editModel } from "./edit.model.ts";

function createEditSut() {
  return createSut(editModel, {
    create: () => {
      const key = "DEM-1 Notes";
      const drafts = new Drafts();
      let pageRev = 1;
      let serverRev = 1;
      let landed = false;
      let savedCount = 0;
      let saveCalls = 0;
      let refreshCalls = 0;
      let pendingSave:
        | { base: number; settle: (outcome: "ok" | "refused" | "stale") => void }
        | undefined;

      const actor = createActor(
        editMachine({
          run: async (base) => {
            saveCalls += 1;
            const outcome = await new Promise<"ok" | "refused" | "stale">((settle) => {
              pendingSave = { base, settle };
            });
            if (outcome === "stale") {
              if (base >= serverRev) {
                throw new Error(
                  `Expected stale save base (${String(base)}) < serverRev (${String(serverRev)})`,
                );
              }
              throw new Refused("issue.update", { _tag: "Stale", revision: serverRev });
            }
            if (base !== serverRev) {
              throw new Error(
                `Expected save base (${String(base)}) === serverRev (${String(serverRev)})`,
              );
            }
            if (outcome === "refused") {
              throw new Refused("issue.update", { _tag: "Held" });
            }
            serverRev += 1;
            pageRev = serverRev;
            savedCount += 1;
          },
          revision: () => pageRev,
          refresh: () => {
            refreshCalls += 1;
          },
          saved: () => {
            drafts.drop(key);
            landed = false;
          },
          landed: () => landed,
        }),
      );
      actor.start();

      const waitSavePending = async () => {
        await waitFor(actor, () => pendingSave !== undefined, HANG_GUARD);
      };

      const settleSave = async (outcome: "ok" | "refused" | "stale", expected: StateValue) => {
        const current = pendingSave;
        if (current === undefined) {
          throw new Error("Expected an in-flight save");
        }
        pendingSave = undefined;
        current.settle(outcome);
        await waitFor(
          actor,
          (snapshot) => serializeStateValue(snapshot.value) === serializeStateValue(expected),
          HANG_GUARD,
        );
      };

      return {
        events: {
          START: () => {
            const snap = actor.getSnapshot();
            if (snap.matches("idle") || snap.matches("refused")) {
              drafts.keep(key, { text: "Draft", base: pageRev });
              landed = false;
            }
            actor.send({ type: "start" });
          },
          SUBMIT: async (_event, context) => {
            actor.send({ type: "submit" });
            if (context.snapshot.matches("saving")) {
              await waitSavePending();
            }
          },
          SAVE: async (_event, context) => {
            actor.send({ type: "save" });
            if (context.snapshot.matches("saving")) {
              await waitSavePending();
            }
          },
          CANCEL: () => {
            const snap = actor.getSnapshot();
            if (snap.matches("editing") || snap.matches("refused") || snap.matches("stale")) {
              drafts.drop(key);
              landed = false;
            }
            actor.send({ type: "cancel" });
          },
          SAVE_OK: async (_event, context) => {
            await settleSave("ok", context.snapshot.value);
          },
          SAVE_REFUSED: async (_event, context) => {
            await settleSave("refused", context.snapshot.value);
          },
          SAVE_STALE: async (_event, context) => {
            await settleSave("stale", context.snapshot.value);
          },
          REMOTE_CHANGE: () => {
            serverRev += 1;
            landed = false;
          },
          REMOTE_LANDED: () => {
            serverRev += 1;
            landed = true;
          },
          PAGE_REVISED: () => {
            pageRev = serverRev;
            actor.send({ type: "revised", revision: pageRev });
          },
        },
        read: () => ({
          state: serializeStateValue(actor.getSnapshot().value),
          hasDraft: drafts.get(key) !== undefined,
          savedCount,
          saveCalls,
          refreshCalls,
        }),
        dispose: () => {
          actor.stop();
        },
      };
    },
    projectModel: (snapshot) => ({
      state: serializeStateValue(snapshot.value),
      hasDraft: snapshot.context.hasDraft,
      savedCount: snapshot.context.savedCount,
      saveCalls: snapshot.context.saveCalls,
      refreshCalls: snapshot.context.refreshCalls,
    }),
  });
}

describe("edit model-based tests", () => {
  test("editMachine matches every reachable edge of the edit specification", async () => {
    const { coverage } = await testPaths(editModel, {
      pathGenerator: "edges",
      stopWhen: (snapshot) => snapshot.context.saveCalls >= 2,
      sut: createEditSut(),
    });

    assertTestCoverage(coverage, { transitions: 1, sutComparisons: 1 });
  });

  test("editMachine covers multi-step stale refresh, landed-draft, and refusal recovery", async () => {
    await testPaths(editModel, {
      serializeState: (snapshot) =>
        JSON.stringify({
          v: snapshot.value,
          stale: snapshot.context.serverRev > snapshot.context.pageRev,
          draft: snapshot.context.hasDraft,
          landed: snapshot.context.landed,
        }),
      cover: {
        maxStepsPerPath: 8,
        requirements: {
          "stale edit refreshes then saves on the new revision": [
            ({ event }) => event.type === "START",
            ({ event }) => event.type === "REMOTE_CHANGE",
            ({ event }) => event.type === "SAVE",
            ({ event }) => event.type === "SAVE_STALE",
            ({ event }) => event.type === "PAGE_REVISED",
            ({ event }) => event.type === "SAVE",
            ({ event }) => event.type === "SAVE_OK",
          ],
          "stale edit whose draft already landed clears draft without resaving": [
            ({ event }) => event.type === "START",
            ({ event }) => event.type === "REMOTE_LANDED",
            ({ event }) => event.type === "SAVE",
            ({ event }) => event.type === "SAVE_STALE",
            ({ event, snapshot }) => event.type === "PAGE_REVISED" && snapshot.matches("idle"),
          ],
          "refused save can retry and succeed": [
            ({ event }) => event.type === "SUBMIT",
            ({ event }) => event.type === "SAVE_REFUSED",
            ({ event }) => event.type === "SAVE",
            ({ event }) => event.type === "SAVE_OK",
          ],
        },
      },
      sut: createEditSut(),
    });
  });

  test("editMachine ignores unhandled events such as save while stale-refreshing or saving", async () => {
    await testPaths(editModel, {
      stopWhen: (snapshot) => snapshot.context.saveCalls >= 2,
      checkUnhandled: {
        SAVE: true,
        SUBMIT: true,
        START: true,
        CANCEL: true,
      },
      sut: createEditSut(),
    });
  });
});
