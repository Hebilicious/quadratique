#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
let outDir = "";
let recordVideo = false;
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--out" && args[i + 1]) {
    outDir = path.resolve(args[++i]);
  } else if (args[i] === "--video") {
    recordVideo = true;
  }
}
if (!outDir) {
  console.error("Usage: verify-ui.mjs --out <dir> [--video]");
  process.exit(2);
}

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(scriptDir, "../../../..");
const webRequire = createRequire(path.join(repoRoot, "apps/quadratique/web/package.json"));
const { chromium } = webRequire("@playwright/test");
const bin = path.join(repoRoot, "apps/quadratique/target/debug/quadratique");
if (!fs.existsSync(bin)) {
  console.error(`Missing binary at ${bin}. Build it first.`);
  process.exit(1);
}

fs.mkdirSync(outDir, { recursive: true });
const runHome = fs.mkdtempSync(path.join(os.tmpdir(), "quadratique-verify-"));
fs.chmodSync(runHome, 0o700);
const workRepo = fs.mkdtempSync(path.join(os.tmpdir(), "quadratique-verify-repo-"));

const envFor = (extra = {}) => ({
  PATH: process.env.PATH ?? "",
  HOME: runHome,
  QUADRATIQUE_HOME: runHome,
  DISPLAY: "",
  WAYLAND_DISPLAY: "",
  ...extra,
});

const runBin = (cmdArgs, { cwd = runHome, env = {} } = {}) =>
  JSON.parse(
    execFileSync(bin, cmdArgs, {
      cwd,
      env: envFor(env),
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }),
  );

const git = (cmdArgs, cwd = workRepo) =>
  execFileSync("git", cmdArgs, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();

let serverStarted = false;
try {
  git(["init", "-b", "main"]);
  git(["config", "user.email", "verify@example.com"]);
  git(["config", "user.name", "Verifier"]);
  fs.writeFileSync(path.join(workRepo, "README.md"), "# Observatory\n");
  git(["add", "README.md"]);
  git(["commit", "-m", "init"]);
  git(["remote", "add", "origin", "https://github.com/observerly/observatory.git"]);
  const wtPath = path.join(workRepo, ".worktrees/feat-ephemeris");
  git(["worktree", "add", wtPath, "-b", "feat/ephemeris", "main"]);

  const started = runBin(["server", "start", "--ui", "0"]);
  serverStarted = true;
  const pairLink = started.link;
  const webUrl = started.web;

  const status = runBin(["server", "status"]);
  if (!status.running || !String(status.database).startsWith(runHome)) {
    throw new Error(`Doctor failed: ${JSON.stringify(status)}`);
  }

  runBin(["project", "create", "--key", "OBS", "--name", "Observatory"], { cwd: workRepo });
  runBin(["project", "create", "--key", "BIZ", "--name", "Operations", "--noRemote"], {
    cwd: workRepo,
  });

  const dayOffset = (days) => {
    const d = new Date(Date.now() + days * 86_400_000);
    return d.toISOString().slice(0, 10);
  };

  const richDescription = [
    "# Ephemeris & Sky Map Pipeline",
    "",
    "Ensure **QUADRATIQUE_TOKEN** and *snake_case* configs work cleanly alongside OBS-2 and OBS-3.",
    "",
    "## Rollout Checklist",
    "- [x] Verify catalog schemas and generated clients",
    "- [ ] Confirm dark/light 7-column board fit at 1440px",
    "- [ ] Publish preview Worker to staging",
    "",
    "### Security & Performance Budget",
    "| Check | Target | Status |",
    "| :--- | ---: | :--- |",
    "| Raw HTML `<img src=x onerror=alert(1)>` | Escaped text | Verified |",
    "| 1,000-issue board search | < 100 ms | 69 ms |",
    "",
    "> Follow OBS-2 for webhook delivery and [Docs](https://example.com/a_b) for deployment notes.",
    "",
    "```ts",
    "export const safe = '<script>alert(1)</script>';",
    "```",
  ].join("\n");

  const seed = [
    {
      project: "OBS",
      title: "Ship ephemeris pipeline and Markdown detail",
      description: richDescription,
      acceptance: "- All 7 columns fit at 1440x900\n- Zero raw HTML injection",
      priority: 1,
      labels: ["ui", "markdown", "p0"],
      milestone: "Launch",
      due: dayOffset(-2),
      assignee: { kind: "human", user: "emmanuel" },
      status: "in-progress",
    },
    {
      project: "OBS",
      title: "Wire abstract notification sinks for Worker",
      acceptance: "Pluggable NotificationSink and WebhookFormatter pass tests",
      priority: 2,
      labels: ["hosted", "webhooks"],
      milestone: "Launch",
      due: dayOffset(2),
      assignee: { kind: "human", user: "michael" },
      status: "in-review",
    },
    {
      project: "OBS",
      title: "Benchmark 1,000-issue board hydration",
      acceptance: "Zero N+1 milestone fetches",
      priority: 3,
      labels: ["performance"],
      milestone: "Q2",
      due: dayOffset(14),
      status: "todo",
    },
    {
      project: "OBS",
      title: "Automate Worker staging smoke test",
      acceptance: "Smoke check runs after deploy",
      priority: 2,
      labels: ["ci"],
      milestone: "Launch",
      due: dayOffset(3),
      assignee: { kind: "agent", role: "engineer" },
      status: "todo",
    },
    {
      project: "OBS",
      title: "Audit legacy migration checklist",
      acceptance: "Completed before launch",
      priority: 4,
      labels: ["ops"],
      milestone: "Launch",
      due: dayOffset(-10),
      status: "done",
    },
    {
      project: "OBS",
      title: "Explore telescope dome telemetry stream",
      acceptance: "Proposal written",
      priority: 3,
      labels: ["research"],
      status: "backlog",
    },
    {
      project: "OBS",
      title: "Verify canary deployment after merge",
      acceptance: "Green checks on default branch",
      priority: 2,
      labels: ["ci"],
      milestone: "Launch",
      status: "merged",
    },
    {
      project: "OBS",
      title: "Deprecated legacy webhook format",
      acceptance: "Superseded",
      priority: 4,
      due: dayOffset(-5),
      status: "canceled",
    },
    {
      project: "BIZ",
      title: "Finalize Q2 partner onboarding deck",
      acceptance: "Approved by founders",
      priority: 2,
      labels: ["decision-needed"],
      milestone: "Q2",
      due: dayOffset(1),
      assignee: { kind: "human", user: "emmanuel" },
      status: "todo",
    },
  ];

  const createdIds = [];
  for (const item of seed) {
    const cmd = [
      "create",
      "--project",
      item.project,
      "--title",
      item.title,
      "--acceptance",
      item.acceptance,
      "--priority",
      String(item.priority),
    ];
    if (item.description) cmd.push("--description", item.description);
    if (item.milestone) cmd.push("--milestone", item.milestone);
    if (item.due) cmd.push("--due", item.due);
    if (item.labels) {
      for (const label of item.labels) cmd.push("--labels", label);
    }
    if (item.assignee) cmd.push("--assignee", JSON.stringify(item.assignee));
    const created = runBin(cmd, { cwd: workRepo });
    const id = created.issue.id;
    createdIds.push(id);
    if (item.status && item.status !== "todo") {
      runBin(
        [
          "issue",
          "update",
          "--issue",
          id,
          "--revision",
          String(created.issue.revision),
          "--status",
          item.status,
        ],
        { cwd: workRepo },
      );
    }
  }

  runBin(["claim", "--issue", "OBS-3"], {
    cwd: wtPath,
    env: { AI_AGENT: "claude-code" },
  });

  const browser = await chromium.launch({ headless: true });
  const consoleErrors = [];
  const pageErrors = [];

  const attachListeners = (page) => {
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => pageErrors.push(err.message));
  };

  const ctx = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    colorScheme: "light",
    ...(recordVideo
      ? { recordVideo: { dir: outDir, size: { width: 1440, height: 900 } } }
      : {}),
  });
  const page = await ctx.newPage();
  attachListeners(page);

  await page.goto(pairLink, { waitUntil: "networkidle" });
  await page.getByRole("status").filter({ hasText: "Live" }).waitFor({ timeout: 15_000 });

  await page.goto(`${webUrl}projects/OBS/board`, { waitUntil: "networkidle" });
  await page.getByRole("region", { name: "Canceled" }).waitFor({ timeout: 15_000 });
  const boardMetrics = await page.evaluate(() => {
    const board = document.querySelector(".board");
    const done = document.querySelector('[aria-label="Done"]')?.getBoundingClientRect();
    const canceled = document.querySelector('[aria-label="Canceled"]')?.getBoundingClientRect();
    return {
      boardScrollWidth: board?.scrollWidth ?? 0,
      boardClientWidth: board?.clientWidth ?? 0,
      doneRight: done ? Math.round(done.right) : 0,
      canceledRight: canceled ? Math.round(canceled.right) : 0,
      viewportWidth: window.innerWidth,
    };
  });
  if (boardMetrics.doneRight > 1440 || boardMetrics.canceledRight > 1440) {
    throw new Error(`1440px 7-column fit failed: ${JSON.stringify(boardMetrics)}`);
  }
  await page.screenshot({ path: path.join(outDir, "01-board-light-1440.png") });

  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForTimeout(150);
  await page.screenshot({ path: path.join(outDir, "02-board-dark-1440.png") });

  await page.emulateMedia({ colorScheme: "light" });
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.waitForTimeout(150);
  const narrowMetrics = await page.evaluate(() => {
    const board = document.querySelector(".board");
    return {
      scrollWidth: board?.scrollWidth ?? 0,
      clientWidth: board?.clientWidth ?? 0,
    };
  });
  await page.screenshot({ path: path.join(outDir, "03-board-narrow-1024.png") });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${webUrl}all`, { waitUntil: "networkidle" });
  await page.getByRole("link", { name: "OBS-1" }).waitFor({ timeout: 15_000 });
  await page.screenshot({ path: path.join(outDir, "04-list-light-1440.png") });

  await page.goto(`${webUrl}all?assignee=human%3Aemmanuel`, { waitUntil: "networkidle" });
  await page.getByRole("link", { name: "OBS-1" }).waitFor({ timeout: 15_000 });
  await page.screenshot({ path: path.join(outDir, "05-list-filtered-emmanuel-1440.png") });

  await page.goto(`${webUrl}issues/OBS-1`, { waitUntil: "networkidle" });
  await page.getByRole("heading", { name: "Ephemeris & Sky Map Pipeline" }).waitFor({ timeout: 15_000 });
  const xssCheck = await page.evaluate(() => ({
    injectedImgs: document.querySelectorAll('.markdown img[src="x"]').length,
    injectedScripts: document.querySelectorAll(".markdown script").length,
    issueLinks: [...document.querySelectorAll(".markdown .issue-link")].map((a) => a.textContent),
  }));
  if (xssCheck.injectedImgs > 0 || xssCheck.injectedScripts > 0) {
    throw new Error(`XSS check failed: ${JSON.stringify(xssCheck)}`);
  }
  await page.screenshot({ path: path.join(outDir, "06-detail-light-1440.png") });

  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForTimeout(150);
  await page.screenshot({ path: path.join(outDir, "07-detail-dark-1440.png") });

  await page.emulateMedia({ colorScheme: "light" });
  await page.goto(`${webUrl}now`, { waitUntil: "networkidle" });
  await page.getByRole("heading", { name: /Needs human input/u }).waitFor({ timeout: 15_000 });
  await page.screenshot({ path: path.join(outDir, "08-now-light-1440.png") });

  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForTimeout(150);
  await page.screenshot({ path: path.join(outDir, "09-now-dark-1440.png") });

  let videoPath = null;
  const video = page.video();
  await ctx.close();
  if (video) {
    const raw = await video.path();
    const target = path.join(outDir, "walkthrough.webm");
    if (fs.existsSync(raw)) {
      fs.renameSync(raw, target);
      videoPath = target;
    }
  }
  await browser.close();

  if (consoleErrors.length > 0 || pageErrors.length > 0) {
    throw new Error(
      `Browser errors detected: console=${JSON.stringify(consoleErrors)} page=${JSON.stringify(pageErrors)}`,
    );
  }

  console.log(
    JSON.stringify(
      {
        ok: true,
        outDir,
        boardMetrics,
        narrowMetrics,
        xssCheck,
        videoPath,
        screenshots: fs
          .readdirSync(outDir)
          .filter((f) => f.endsWith(".png"))
          .sort(),
      },
      null,
      2,
    ),
  );
} finally {
  if (serverStarted) {
    try {
      execFileSync(bin, ["server", "stop"], {
        cwd: runHome,
        env: envFor(),
        stdio: "ignore",
      });
    } catch {}
  }
  fs.rmSync(runHome, { recursive: true, force: true });
  fs.rmSync(workRepo, { recursive: true, force: true });
}
