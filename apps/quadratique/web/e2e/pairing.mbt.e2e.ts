import type { Page } from "@playwright/test";
import { assertTestCoverage, testPaths } from "@xstate/test/paths";
import { createPlaywrightSut } from "@xstate/test/playwright";
import type { EventFrom, SnapshotFrom } from "xstate";

import { pairingModel } from "./pairing.model.ts";
import { expect, notPaired, seedDemo, test } from "./workspace.ts";

const statusBadge = (page: Page) => page.getByRole("status");
const issueArticle = (page: Page) => page.getByRole("article");
const descriptionBox = (page: Page) =>
  issueArticle(page).getByRole("textbox", { name: "Description" });

test("browser pairing and draft survival follow the pairing model via createPlaywrightSut", async ({
  page,
  workspace,
}, testInfo) => {
  seedDemo(workspace);

  const expectedByState: Record<
    string,
    { readonly paired: boolean; readonly draft: string | null; readonly hash: string }
  > = {
    unpaired: { paired: false, draft: null, hash: "" },
    refused: { paired: false, draft: null, hash: "" },
    paired: { paired: true, draft: null, hash: "" },
    drafting: { paired: true, draft: "Kept across pairing", hash: "" },
  };

  const sut = createPlaywrightSut<
    Page,
    SnapshotFrom<typeof pairingModel>,
    EventFrom<typeof pairingModel>
  >(page, {
    testInfo,
    step: (name, body) => test.step(name, body),
    oracles: { pageError: true, unhandledRejection: true, http: 500 },
    reset: async (currentPage) => {
      await currentPage.goto(workspace.bookmark("/issues/DEM-1"));
      await currentPage.evaluate(() => {
        localStorage.clear();
      });
      await currentPage.goto(workspace.bookmark("/issues/DEM-1"));
      await expect(notPaired(currentPage)).toBeVisible();
    },
    settle: async () => undefined,
    events: {
      PAIR_VALID: async (currentPage) => {
        const response = currentPage.waitForResponse(
          (answer) => new URL(answer.url()).pathname === "/session",
        );
        await currentPage.goto(workspace.url("/issues/DEM-1"));
        expect((await response).status()).toBe(200);
        await expect(statusBadge(currentPage)).toHaveText("Live");
        await expect(issueArticle(currentPage)).toContainText("Serve the web app");
      },
      PAIR_BAD: async (currentPage) => {
        const response = currentPage.waitForResponse(
          (answer) => new URL(answer.url()).pathname === "/session",
        );
        await currentPage.evaluate(() => {
          location.hash = "#pair=fake-code";
        });
        expect((await response).status()).toBe(403);
        await expect(currentPage).toHaveURL(/\/issues\/DEM-1$/u);
      },
      EDIT_DRAFT: async (currentPage) => {
        await issueArticle(currentPage).getByRole("button", { name: "Edit description" }).click();
        await descriptionBox(currentPage).fill("Kept across pairing");
        await expect(descriptionBox(currentPage)).toHaveValue("Kept across pairing");
      },
      SIGN_OUT: async (currentPage) => {
        workspace.quadratique("human", workspace.repository, "server", "sign-out");
        await expect(notPaired(currentPage)).toBeVisible();
        await expect(statusBadge(currentPage)).toHaveCount(0);
      },
    },
    read: async (currentPage) => {
      const isPaired = (await statusBadge(currentPage).count()) > 0;
      const hasDraftBox = (await descriptionBox(currentPage).count()) > 0;
      const draft = hasDraftBox ? await descriptionBox(currentPage).inputValue() : null;
      return {
        paired: isPaired,
        draft,
        hash: new URL(currentPage.url()).hash,
      };
    },
    projectModel: (snapshot) => {
      const expected = expectedByState[String(snapshot.value)];
      if (expected === undefined) {
        throw new Error(`Unknown pairing state: ${String(snapshot.value)}`);
      }
      return expected;
    },
  });

  const { coverage } = await testPaths(pairingModel, {
    cover: {
      maxPaths: 3,
      maxStepsPerPath: 10,
      requirements: {
        "refused code from unpaired recovers with a valid link": [
          ({ event, snapshots }) =>
            event.type === "PAIR_BAD" && snapshots[0]?.matches("unpaired") === true,
          ({ event, snapshots }) =>
            event.type === "PAIR_VALID" && snapshots[0]?.matches("refused") === true,
        ],
        "re-pairing and bad codes preserve an unsaved draft": [
          ({ event }) => event.type === "EDIT_DRAFT",
          ({ event }) => event.type === "PAIR_VALID",
          ({ event }) => event.type === "PAIR_BAD",
          ({ event }) => event.type === "SIGN_OUT",
        ],
        "re-pairing and bad codes while paired keep the page live": [
          ({ event, snapshots }) =>
            event.type === "PAIR_VALID" && snapshots[0]?.matches("paired") === true,
          ({ event, snapshots }) =>
            event.type === "PAIR_BAD" && snapshots[0]?.matches("paired") === true,
          ({ event, snapshots }) =>
            event.type === "SIGN_OUT" && snapshots[0]?.matches("paired") === true,
        ],
      },
    },
    sut,
  });

  assertTestCoverage(coverage, { transitions: 1, stateNodes: 1, sutComparisons: 1 });
});
