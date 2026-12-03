import type { Page } from "@playwright/test";

import { expect, test } from "./workspace.ts";

const TABS = 10;

const row = (page: Page, status: string, issue: string) =>
  page.getByRole("list", { name: status }).getByRole("listitem").filter({ hasText: issue });

test("ten tabs of one browser stay live, and stay live when the tab that holds the live connection closes", async ({
  context,
  page,
  workspace,
}) => {
  const { repository } = workspace;
  const create = (title: string) => {
    workspace.quadratique(
      "human",
      repository,
      "create",
      "--title",
      title,
      "--acceptance",
      "It is done.",
    );
  };

  await test.step("seed a project with an issue", () => {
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
    create("Serve the web app");
  });

  const tabs: Page[] = [page];
  await test.step(`open ${String(TABS)} tabs: each one loads and is live`, async () => {
    await page.goto(workspace.url());
    await expect(page.getByRole("status")).toHaveText("Live");
    while (tabs.length < TABS) {
      const tab = await context.newPage();
      await test.step(`tab ${String(tabs.length + 1)}`, async () => {
        await tab.goto(workspace.bookmark());
        await expect(tab.getByRole("status")).toHaveText("Live");
        await expect(row(tab, "Todo", "DEM-1")).toBeVisible();
      });
      tabs.push(tab);
    }
  });

  await test.step("an issue created on the command line shows in every tab", async () => {
    create("Made while ten tabs watch");
    for (const tab of tabs) {
      await expect(row(tab, "Todo", "DEM-2")).toContainText("Made while ten tabs watch");
    }
  });

  await test.step("a request in any tab answers: the first and the last tab open an issue", async () => {
    for (const tab of [tabs[0], tabs.at(-1)].filter((tab) => tab !== undefined)) {
      await row(tab, "Todo", "DEM-1").getByRole("link", { name: "DEM-1" }).click();
      await expect(tab.getByRole("article", { name: "DEM-1 Serve the web app" })).toBeVisible();
      await tab.goBack();
      await expect(row(tab, "Todo", "DEM-1")).toBeVisible();
    }
  });

  await test.step("the first tab, which holds the live connection, closes; the others stay live", async () => {
    await tabs.shift()?.close();
    create("Made after the first tab closed");
    for (const tab of tabs) {
      await expect(row(tab, "Todo", "DEM-3")).toContainText("Made after the first tab closed");
      await expect(tab.getByRole("status")).toHaveText("Live");
    }
  });
});
