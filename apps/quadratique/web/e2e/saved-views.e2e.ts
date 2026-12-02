import { createServer } from "node:net";

import type { Page } from "@playwright/test";

import { expect, test } from "./workspace.ts";

test.use({ viewport: { width: 1440, height: 900 } });

const viewNames = (page: Page) =>
  page
    .getByRole("navigation")
    .getByRole("link")
    .filter({ has: page.locator(".nav-key", { hasText: "≡" }) })
    .locator(".nav-name");

/**
 * Holds `port` on the loopback interface so that the system cannot give it to the next server. When another process
 * already holds it, that process keeps it from the next server just as well. An open page reconnects to the old
 * address meanwhile: the holder drops each connection at once, since `close` waits for every open one.
 */
async function hold(port: number): Promise<{ readonly release: () => Promise<void> }> {
  const holder = createServer((connection) => {
    connection.destroy();
  });
  const held = await new Promise<boolean>((resolve) => {
    holder.once("error", () => {
      resolve(false);
    });
    holder.listen(port, "127.0.0.1", () => {
      resolve(true);
    });
  });
  return {
    release: async () => {
      if (held) {
        await new Promise<void>((resolve) => {
          holder.close(() => {
            resolve();
          });
        });
      }
    },
  };
}

const portOf = (address: string): number => Number(address.split(":").at(-1));

test("saved views live in the server: one page's view shows in another, and survives a restart on another port", async ({
  context,
  page,
  workspace,
}) => {
  const { repository } = workspace;

  await test.step("seed a project, open its list", async () => {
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
    await page.goto(workspace.url("/projects/DEM"));
    await expect(page.getByRole("status")).toHaveText("Live");
    await expect(viewNames(page)).toHaveCount(0);
  });

  const other = await context.newPage();

  await test.step("a view saved in one page shows in another page of the same server", async () => {
    await other.goto(workspace.url("/projects/DEM"));
    await expect(other.getByRole("status")).toHaveText("Live");
    await expect(viewNames(other)).toHaveCount(0);

    await page.goto(workspace.url("/projects/DEM?ready=true"));
    await expect(page.getByRole("status")).toHaveText("Live");
    await page.getByRole("button", { name: "Save view" }).click();
    await page.getByLabel("Name of the view").fill("Ready");
    await page.keyboard.press("Enter");
    await expect(page.getByRole("navigation").getByRole("link", { name: "Ready" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    await expect(viewNames(other)).toHaveText(["Ready"]);
  });

  await test.step("a rename in the other page shows in the first", async () => {
    await other.getByRole("button", { name: "Rename or delete the view Ready" }).click();
    await other.getByLabel("New name of the view Ready").fill("Ready now");
    await other.keyboard.press("Enter");
    await expect(viewNames(page)).toHaveText(["Ready now"]);
  });

  await test.step("after a restart of the server on another port, a page of the new address shows the same views", async () => {
    const before = portOf(workspace.address);
    await other.close();
    await workspace.stop();
    const old = await hold(before);
    try {
      await workspace.start();
    } finally {
      await old.release();
    }
    const port = portOf(workspace.address);
    expect(port).not.toBe(before);
    await page.goto(workspace.url("/projects/DEM"));
    await expect(page).toHaveURL(new RegExp(`^http://[^/]+:${String(port)}/`, "u"));
    await expect(page.getByRole("status")).toHaveText("Live");
    await expect(viewNames(page)).toHaveText(["Ready now"]);
  });
});
