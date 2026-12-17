import type { Page } from "@playwright/test";
import { assertTestCoverage, testPaths } from "@xstate/test/paths";
import { createPlaywrightSut } from "@xstate/test/playwright";
import type { EventFrom, SnapshotFrom } from "xstate";

import { pairingModel } from "./pairing.model.ts";
import { expect, notPaired, seedDemo, test } from "./workspace.ts";

const live = (page: Page) => page.getByRole("status");
const issueTitle = (page: Page, title: string) =>
  page.getByRole("article").filter({ hasText: title });

const seed = seedDemo;

test("a person opens the link of server start once and is in: the code leaves the address, and a reload and a second tab need nothing", async ({
  page,
  context,
  workspace,
}) => {
  seed(workspace);

  await test.step("a browser that was never let in shows the one sentence", async () => {
    await page.goto(workspace.bookmark("/projects/DEM"));
    await expect(notPaired(page)).toBeVisible();
  });

  await test.step("the link of server start lets it in, and the code is gone from the address", async () => {
    await page.goto(workspace.url("/projects/DEM"));
    await expect(live(page)).toHaveText("Live");
    expect(new URL(page.url()).hash).toBe("");
    expect(new URL(page.url()).pathname).toBe("/projects/DEM");
    await expect(page.getByRole("listitem").filter({ hasText: "DEM-1" })).toBeVisible();
  });

  await test.step("a reload loads the board with nothing run", async () => {
    await page.reload();
    await expect(live(page)).toHaveText("Live");
  });

  await test.step("a second tab of a bookmark is in too", async () => {
    const other = await context.newPage();
    await other.goto(workspace.bookmark("/issues/DEM-1"));
    await expect(issueTitle(other, "Serve the web app")).toBeVisible();
    await other.close();
  });

  await test.step("a used link no longer lets another browser in", async () => {
    const link = workspace.url("/");
    const first = await context.browser()?.newContext();
    const second = await context.browser()?.newContext();
    if (first === undefined || second === undefined) {
      throw new Error("No browser for another context");
    }
    try {
      const one = await first.newPage();
      await one.goto(link);
      await expect(live(one)).toHaveText("Live");
      const two = await second.newPage();
      await two.goto(link);
      await expect(notPaired(two)).toBeVisible();
    } finally {
      await first.close();
      await second.close();
    }
  });
});

test("after the server restarts with the same --ui port, the open page and a bookmarked issue still work with nothing run", async ({
  page,
  context,
  workspace,
}) => {
  seed(workspace);
  const address = workspace.address;
  const port = Number(address.split(":").at(-1));

  await test.step("open the board through the link of server start", async () => {
    await page.goto(workspace.url("/projects/DEM"));
    await expect(live(page)).toHaveText("Live");
  });

  await test.step("the server stops and starts again with the same --ui port; the open page is live again", async () => {
    await workspace.stop();
    await expect(live(page)).toHaveText("Reconnecting");
    await workspace.start(port);
    expect(workspace.address).toBe(address);
    await expect(live(page)).toHaveText("Live");
  });

  await test.step("a bookmark of the issue opens in a new tab", async () => {
    const other = await context.newPage();
    await other.goto(`http://${address}/issues/DEM-1`);
    await expect(issueTitle(other, "Serve the web app")).toBeVisible();
    await other.close();
  });
});

test("a server started with --origin opens its link under the origin, where the board works, and still answers at its numeric address", async ({
  page,
  context,
  workspace,
}) => {
  seed(workspace);
  const port = Number(workspace.address.split(":").at(-1));
  // Chromium sends a name under localhost to the loopback interface, with that name in Host.
  const origin = `http://quadratique.localhost:${String(port)}`;
  await workspace.stop();
  await workspace.start(port, origin);

  await test.step("the link of server start opens under the origin, and the board is live there", async () => {
    const link = workspace.url("/projects/DEM");
    expect(new URL(link).origin).toBe(origin);
    await page.goto(link);
    await expect(live(page)).toHaveText("Live");
    expect(new URL(page.url()).origin).toBe(origin);
    await expect(page.getByRole("listitem").filter({ hasText: "DEM-1" })).toBeVisible();
  });

  await test.step("a change from the command line shows live under the origin", async () => {
    workspace.quadratique(
      "human",
      workspace.repository,
      "create",
      "--title",
      "Made under the origin",
      "--acceptance",
      "It is done.",
    );
    await expect(page.getByRole("listitem").filter({ hasText: "DEM-2" })).toBeVisible();
  });

  await test.step("a code of server pair, opened at the numeric address, lets that address in too", async () => {
    const link = new URL(workspace.pair());
    expect(link.origin).toBe(origin);
    link.host = workspace.address;
    link.pathname = "/issues/DEM-1";
    const other = await context.newPage();
    await other.goto(link.href);
    await expect(issueTitle(other, "Serve the web app")).toBeVisible();
    expect(new URL(other.url()).host).toBe(workspace.address);
    await other.close();
  });
});

test("after server sign-out every tab shows the one sentence, and quadratique server pair lets the browser in again", async ({
  page,
  context,
  workspace,
}) => {
  seed(workspace);
  await page.goto(workspace.url("/projects/DEM"));
  await expect(live(page)).toHaveText("Live");
  const other = await context.newPage();
  await other.goto(workspace.bookmark("/projects/DEM"));
  await expect(live(other)).toHaveText("Live");

  await test.step("the token is rotated; the next request of a tab is refused, and both tabs show the sentence", async () => {
    workspace.quadratique("human", workspace.repository, "server", "sign-out");
    await page.reload();
    await expect(notPaired(page)).toBeVisible();
    await expect(notPaired(other)).toBeVisible();
    expect(await page.evaluate(() => localStorage.getItem("quadratique.token"))).toBeNull();
  });

  await test.step("the link of quadratique server pair lets the browser in again, in both tabs", async () => {
    await page.goto(workspace.url("/projects/DEM"));
    await expect(live(page)).toHaveText("Live");
    await expect(live(other)).toHaveText("Live");
  });
});

test("after server sign-out an open board that only listens shows the one sentence without a reload, and stops reconnecting", async ({
  page,
  workspace,
}) => {
  seed(workspace);
  await page.goto(workspace.url("/projects/DEM"));
  await expect(live(page)).toHaveText("Live");

  workspace.quadratique("human", workspace.repository, "server", "sign-out");

  await expect(notPaired(page)).toBeVisible();
  await expect(live(page)).toHaveCount(0);
  expect(await page.evaluate(() => localStorage.getItem("quadratique.token"))).toBeNull();
});

test("a second link of quadratique server pair, or a fake one, reaches an open tab without losing what the person typed", async ({
  page,
  workspace,
}) => {
  seed(workspace);
  const issue = page.getByRole("article");
  const description = issue.getByRole("textbox", { name: "Description" });
  await page.goto(workspace.url("/issues/DEM-1"));
  await expect(issue).toContainText("Serve the web app");
  await issue.getByRole("button", { name: "Edit description" }).click();
  await description.fill("Typed and not saved");

  await test.step("a second link of quadratique server pair is exchanged while the page keeps the draft", async () => {
    const exchanged = page.waitForResponse(
      (answer) => new URL(answer.url()).pathname === "/session",
    );
    await page.goto(workspace.url("/issues/DEM-1"));
    expect((await exchanged).status()).toBe(200);
    await expect(page).toHaveURL(/\/issues\/DEM-1$/u);
    await expect(description).toHaveValue("Typed and not saved");
  });

  await test.step("a fake code is refused and changes nothing but the address", async () => {
    const refused = page.waitForResponse((answer) => new URL(answer.url()).pathname === "/session");
    await page.evaluate(() => {
      location.hash = "#pair=fake";
    });
    expect((await refused).status()).toBe(403);
    await expect(page).toHaveURL(/\/issues\/DEM-1$/u);
    await expect(description).toHaveValue("Typed and not saved");
    await expect(notPaired(page)).toHaveCount(0);
  });
});

test("after server sign-out, a new link of quadratique server pair reaches the open tab, which keeps the draft and saves it with the new token", async ({
  page,
  workspace,
}) => {
  seed(workspace);
  const issue = page.getByRole("article");
  const description = issue.getByRole("textbox", { name: "Description" });
  await page.goto(workspace.url("/issues/DEM-1"));
  await expect(issue).toContainText("Serve the web app");
  await issue.getByRole("button", { name: "Edit description" }).click();
  await description.fill("Kept across the sign-out");
  workspace.quadratique("human", workspace.repository, "server", "sign-out");

  const exchanged = page.waitForResponse((answer) => new URL(answer.url()).pathname === "/session");
  await page.goto(workspace.url("/issues/DEM-1"));
  expect((await exchanged).status()).toBe(200);
  await expect(description).toHaveValue("Kept across the sign-out");

  await issue.getByRole("button", { name: "Save", exact: true }).click();
  await expect(description).toHaveCount(0);
  await expect(issue).toContainText("Kept across the sign-out");
  await expect(notPaired(page)).toHaveCount(0);
});

test("browser pairing and draft survival follow the pairing model via createPlaywrightSut", async ({
  page,
  workspace,
}, testInfo) => {
  seed(workspace);
  const issueArticle = (currentPage: Page) => currentPage.getByRole("article");
  const descriptionBox = (currentPage: Page) =>
    issueArticle(currentPage).getByRole("textbox", { name: "Description" });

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
        await expect(live(currentPage)).toHaveText("Live");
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
        await expect(live(currentPage)).toHaveCount(0);
      },
    },
    read: async (currentPage) => {
      const isPaired = (await live(currentPage).count()) > 0;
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
