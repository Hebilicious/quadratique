import type { Page } from "@playwright/test";
import { assertTestCoverage, testPaths } from "@xstate/test/paths";
import { createPlaywrightSut } from "@xstate/test/playwright";
import type { EventFrom, SnapshotFrom } from "xstate";

import { reconnectModel } from "./reconnect.model.ts";
import { expect, seedDemo, test } from "./workspace.ts";

const statusBadge = (page: Page) => page.getByRole("status");
const todoRows = (page: Page) => page.getByRole("list", { name: "Todo" }).getByRole("listitem");
const row = (page: Page, status: string, issue: string) =>
  page.getByRole("list", { name: status }).getByRole("listitem").filter({ hasText: issue });

test("the open list reconnects after the server restarts at the same address, and shows what changed while it was down", async ({
  page,
  workspace,
}) => {
  const { repository } = workspace;
  const port = Number(workspace.address.split(":").at(-1));

  await test.step("seed a project with an issue, and open its list", async () => {
    workspace.quadratique(
      "human",
      repository,
      "project",
      "create",
      "--key",
      "DEM",
      "--name",
      "Demo",
    );
    workspace.quadratique(
      "human",
      repository,
      "create",
      "--title",
      "Serve the web app",
      "--acceptance",
      "It is done.",
    );
    await page.goto(workspace.url());
    await expect(page.getByRole("status")).toHaveText("Live");
    await expect(row(page, "Todo", "DEM-1")).toBeVisible();
  });

  let loads = 0;
  page.on("load", () => {
    loads += 1;
  });

  await test.step("the server stops, and the page says it reconnects", async () => {
    await workspace.stop();
    await expect(page.getByRole("status")).toHaveText("Reconnecting");
  });

  await test.step("while the page's server is down, an issue is created on the same data", async () => {
    await workspace.start();
    workspace.quadratique(
      "human",
      repository,
      "create",
      "--title",
      "Made while the page was away",
      "--acceptance",
      "It is done.",
    );
    await workspace.stop();
  });

  await test.step("the server starts again at the page's address; the page is live and shows the issue made meanwhile", async () => {
    await workspace.start(port);
    await expect(page.getByRole("status")).toHaveText("Live");
    await expect(row(page, "Todo", "DEM-2")).toContainText("Made while the page was away");
  });

  await test.step("a change made after the reconnection appears live", async () => {
    workspace.quadratique(
      "human",
      repository,
      "create",
      "--title",
      "Made after the reconnection",
      "--acceptance",
      "It is done.",
    );
    await expect(row(page, "Todo", "DEM-3")).toContainText("Made after the reconnection");
  });

  expect(loads).toBe(0);
});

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
