import type { Page } from "@playwright/test";
import { assertTestCoverage, testPaths } from "@xstate/test/paths";
import { createPlaywrightSut } from "@xstate/test/playwright";
import type { EventFrom, SnapshotFrom } from "xstate";

import { reconnectModel } from "./reconnect.model.ts";
import { expect, seedDemo, test } from "./workspace.ts";

const statusBadge = (page: Page) => page.getByRole("status");
const todoRows = (page: Page) => page.getByRole("list", { name: "Todo" }).getByRole("listitem");

test("browser live list reconnects and catches up across empty and out-of-band reconnects via createPlaywrightSut", async ({
  page,
  workspace,
}, testInfo) => {
  seedDemo(workspace);
  const port = Number(workspace.address.split(":").at(-1));
  let loads = 0;
  let totalIssues = 1;
  let baseline = 1;

  page.on("load", () => {
    loads += 1;
  });

  const sut = createPlaywrightSut<
    Page,
    SnapshotFrom<typeof reconnectModel>,
    EventFrom<typeof reconnectModel>
  >(page, {
    testInfo,
    step: (name, body) => test.step(name, body),
    oracles: { pageError: true, unhandledRejection: true, http: 500 },
    reset: async (currentPage) => {
      baseline = totalIssues;
      await currentPage.goto(workspace.url("/projects/DEM"));
      await expect(statusBadge(currentPage)).toHaveText("Live");
      await expect(todoRows(currentPage)).toHaveCount(totalIssues);
      loads = 0;
    },
    settle: async () => undefined,
    events: {
      CREATE_LIVE: async (currentPage) => {
        totalIssues += 1;
        workspace.quadratique(
          "human",
          workspace.repository,
          "create",
          "--title",
          `Live issue ${String(totalIssues)}`,
          "--acceptance",
          "It is done.",
        );
        await expect(todoRows(currentPage)).toHaveCount(totalIssues);
      },
      STOP_SERVER: async (currentPage) => {
        await workspace.stop();
        await expect(statusBadge(currentPage)).toHaveText("Reconnecting");
      },
      CREATE_WHILE_DOWN: async () => {
        totalIssues += 1;
        await workspace.start();
        workspace.quadratique(
          "human",
          workspace.repository,
          "create",
          "--title",
          `Offline issue ${String(totalIssues)}`,
          "--acceptance",
          "It is done.",
        );
        await workspace.stop();
      },
      START_SERVER: async (currentPage) => {
        await workspace.start(port);
        await expect(statusBadge(currentPage)).toHaveText("Live");
        await expect(todoRows(currentPage)).toHaveCount(totalIssues);
      },
    },
    read: async (currentPage) => ({
      phase: (await statusBadge(currentPage).textContent())?.trim() ?? "",
      visibleDelta: (await todoRows(currentPage).count()) - baseline,
      loads,
    }),
    projectModel: (snapshot) => ({
      phase: snapshot.matches("live") ? "Live" : "Reconnecting",
      visibleDelta: snapshot.context.visibleDelta,
      loads: 0,
    }),
  });

  const { coverage } = await testPaths(reconnectModel, {
    cover: {
      maxPaths: 2,
      maxStepsPerPath: 7,
      requirements: {
        "reconnect with no offline mutations keeps list live without reload": [
          ({ event }) => event.type === "STOP_SERVER",
          ({ event }) => event.type === "START_SERVER",
          ({ event }) => event.type === "CREATE_LIVE",
        ],
        "reconnect after offline mutation catches up then receives live updates": [
          ({ event }) => event.type === "STOP_SERVER",
          ({ event }) => event.type === "CREATE_WHILE_DOWN",
          ({ event }) => event.type === "START_SERVER",
          ({ event }) => event.type === "CREATE_LIVE",
        ],
      },
    },
    sut,
  });

  assertTestCoverage(coverage, { transitions: 1, stateNodes: 1, sutComparisons: 1 });
});
