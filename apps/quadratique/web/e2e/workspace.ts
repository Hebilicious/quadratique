import { execFile, spawnSync } from "node:child_process";
import { chmod, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, URL } from "node:url";

import { test as base, type Locator, type Page } from "@playwright/test";

import { NOT_PAIRED_AFTER, NOT_PAIRED_BEFORE, PAIR_COMMAND } from "../src/pairing/pairing.ts";
import { HANG_GUARD_MS } from "./hang-guard.ts";

export const NOT_PAIRED = `${NOT_PAIRED_BEFORE}${PAIR_COMMAND}${NOT_PAIRED_AFTER}`;

export const notPaired = (page: Page): Locator => page.getByText(NOT_PAIRED);

export function seedDemo(workspace: Workspace): void {
  const { repository } = workspace;
  workspace.quadratique("human", repository, "project", "create", "--key", "DEM", "--name", "Demo");
  workspace.quadratique(
    "human",
    repository,
    "create",
    "--title",
    "Serve the web app",
    "--acceptance",
    "It is done.",
  );
}

const BINARY = fileURLToPath(
  new URL(
    `../../target/debug/quadratique${process.platform === "win32" ? ".exe" : ""}`,
    import.meta.url,
  ),
);
const BUILT_APP = fileURLToPath(new URL("../dist", import.meta.url));

export type Who = "human" | "agent";

/** The server this workspace started: where its links open, and the link of its start until a page uses it. */
interface Running {
  readonly pid: number;
  readonly url: string;
  readonly link?: string;
}

const gitEnvironment = (root: string) => ({
  PATH: process.env["PATH"] ?? "",
  HOME: root,
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_CONFIG_GLOBAL: "/dev/null",
});

export class Workspace {
  readonly home: string;
  readonly repository: string;
  /** Holds the browser openers the command line finds first on its PATH: see `noOpeners`. */
  readonly openers: string;
  private running: Running | undefined;
  address = "";

  constructor(readonly root: string) {
    this.home = join(root, "home");
    this.repository = join(root, "demo");
    this.openers = join(root, "openers");
  }

  async setUp(): Promise<void> {
    // The server refuses a home that a group or other accounts may use.
    await mkdir(this.home, { mode: 0o700 });
    await this.noOpeners();
    await this.repositoryAt(this.repository);
    await this.start();
  }

  /**
   * `server start --ui` and `server pair` hand their link to the browser opener when there is a desktop, which macOS
   * always has. A real browser would then redeem the one-time code before the journey's page does. Openers that open
   * nothing come first on the command line's PATH, so every link reaches only the journey's page.
   */
  private async noOpeners(): Promise<void> {
    await mkdir(this.openers);
    for (const opener of ["open", "xdg-open"]) {
      const path = join(this.openers, opener);
      await writeFile(path, "#!/bin/sh\nexit 0\n");
      await chmod(path, 0o755);
    }
  }

  async repositoryAt(path: string): Promise<string> {
    await mkdir(path);
    await this.git(path, "init", "--quiet", "--initial-branch=main");
    await this.git(path, "commit", "--quiet", "--allow-empty", "--message", "init");
    return path;
  }

  /**
   * Starts the server as a person does, with `quadratique server start --ui <port>`: `0` lets the system choose the
   * port, and the same port again restarts it at the address an open page knows. With `origin`, the web app also answers
   * under that address, and its links open there. Returns the numeric address of the web app.
   */
  async start(port = 0, origin?: string): Promise<string> {
    if (this.running !== undefined) {
      throw new Error("The workspace's server already runs");
    }
    const answer = this.quadratique(
      "human",
      this.root,
      "server",
      "start",
      "--ui",
      String(port),
      ...(origin === undefined ? [] : ["--origin", origin]),
    );
    if (
      typeof answer !== "object" ||
      answer === null ||
      !("pid" in answer) ||
      !("web" in answer) ||
      !("url" in answer) ||
      !("link" in answer) ||
      typeof answer.pid !== "number" ||
      typeof answer.web !== "string" ||
      typeof answer.url !== "string" ||
      typeof answer.link !== "string"
    ) {
      throw new Error(
        `quadratique server start gave no pid, web, url and link: ${JSON.stringify(answer)}`,
      );
    }
    this.running = { pid: answer.pid, url: answer.url, link: answer.link };
    this.address = new URL(answer.web).host;
    return this.address;
  }

  /** Stops the server with `quadratique server stop`, which answers once the server has let go of the home. */
  async stop(): Promise<void> {
    const running = this.running;
    if (running === undefined) {
      return;
    }
    this.running = undefined;
    const result = spawnSync(BINARY, ["server", "stop"], {
      cwd: this.root,
      encoding: "utf8",
      env: this.environment("human"),
      timeout: HANG_GUARD_MS,
    });
    if (result.status !== 0) {
      // A server left running would outlive the journey and its home: it ends here, and the journey fails.
      spawnSync("kill", ["-KILL", String(running.pid)]);
      throw new Error(`quadratique server stop exited ${String(result.status)}: ${result.stderr}`);
    }
  }

  async worktree(directory: string, branch: string, repository = this.repository): Promise<string> {
    const path = join(this.root, directory);
    await this.git(repository, "worktree", "add", "--quiet", "-b", branch, path);
    return path;
  }

  revision(issue: string): string {
    const shown = this.quadratique("human", this.repository, "show", "--issue", issue);
    const answered =
      typeof shown === "object" && shown !== null && "issue" in shown ? shown.issue : undefined;
    if (typeof answered !== "object" || answered === null || !("revision" in answered)) {
      throw new Error(`quadratique show gave no revision for ${issue}`);
    }
    return String(answered.revision);
  }

  /**
   * The address of `path` with a one-time code, as a person's first visit opens it: the link that `server start` gave,
   * the first time, and then a link of `quadratique server pair`.
   */
  url(path = "/"): string {
    const link = new URL(this.link());
    const code = link.hash;
    if (!code.startsWith("#pair=")) {
      throw new Error("The pairing link has no code");
    }
    const url = new URL(path, link);
    // The page's own fragment, such as `#finish`, follows the code.
    url.hash = url.hash === "" ? code : `${code}&${url.hash.slice(1)}`;
    return url.href;
  }

  /** The address of `path` with no code, as a bookmark keeps it. */
  bookmark(path = "/"): string {
    if (this.running === undefined) {
      throw new Error("The workspace's server does not run");
    }
    return new URL(path, this.running.url).href;
  }

  /** A link with a one-time code: the one of the start while it is unused, else a new one of `quadratique server pair`. */
  private link(): string {
    const running = this.running;
    if (running === undefined) {
      throw new Error("The workspace's server does not run");
    }
    if (running.link !== undefined) {
      const link = running.link;
      this.running = { pid: running.pid, url: running.url };
      return link;
    }
    return this.pair();
  }

  /** The link of `quadratique server pair`. */
  pair(): string {
    const answer = this.quadratique("human", this.repository, "server", "pair");
    if (
      typeof answer !== "object" ||
      answer === null ||
      !("link" in answer) ||
      typeof answer.link !== "string"
    ) {
      throw new Error("quadratique server pair gave no link");
    }
    return answer.link;
  }

  tryQuadratique(
    who: Who,
    directory: string,
    ...args: string[]
  ):
    | { readonly ok: true; readonly body: unknown }
    | { readonly ok: false; readonly stderr: string; readonly status: number | null } {
    const result = spawnSync(BINARY, args, {
      cwd: directory,
      encoding: "utf8",
      env: this.environment(who),
      timeout: HANG_GUARD_MS,
    });
    if (result.status !== 0) {
      return { ok: false, stderr: result.stderr, status: result.status };
    }
    return { ok: true, body: JSON.parse(result.stdout) };
  }

  quadratique(who: Who, directory: string, ...args: string[]): unknown {
    const outcome = this.tryQuadratique(who, directory, ...args);
    if (!outcome.ok) {
      throw new Error(
        `quadratique ${args.join(" ")} exited ${String(outcome.status)}: ${outcome.stderr}`,
      );
    }
    return outcome.body;
  }

  async git(directory: string, ...args: string[]): Promise<void> {
    await new Promise<void>((resolve, reject) => {
      execFile(
        "git",
        ["-c", "user.name=Test", "-c", "user.email=test@example.invalid", ...args],
        { cwd: directory, env: gitEnvironment(this.root), timeout: HANG_GUARD_MS },
        (error) => {
          if (error === null) {
            resolve();
          } else {
            reject(error);
          }
        },
      );
    });
  }

  async gitOutput(directory: string, ...args: string[]): Promise<string> {
    return await new Promise<string>((resolve, reject) => {
      execFile(
        "git",
        args,
        { cwd: directory, env: gitEnvironment(this.root), timeout: HANG_GUARD_MS },
        (error, stdout) => {
          if (error === null) {
            resolve(stdout.trim());
          } else {
            reject(error);
          }
        },
      );
    });
  }

  private environment(who: Who): NodeJS.ProcessEnv {
    return {
      ...gitEnvironment(this.root),
      QUADRATIQUE_HOME: this.home,
      QUADRATIQUE_WEB: BUILT_APP,
      PATH: `${this.openers}:${process.env["PATH"] ?? ""}`,
      USER: "tester",
      ...(who === "agent" ? { CLAUDECODE: "1" } : {}),
    };
  }

  async dispose(): Promise<void> {
    const failures: unknown[] = [];
    try {
      await this.stop();
    } catch (error) {
      failures.push(error);
    }
    try {
      await rm(this.root, { recursive: true, force: true, maxRetries: 3 });
    } catch (error) {
      failures.push(error);
    }
    if (failures.length > 0) {
      throw new AggregateError(failures, "The workspace was not cleaned up");
    }
  }
}

export const test = base.extend<{ workspace: Workspace }>({
  // oxlint-disable-next-line no-empty-pattern -- Playwright reads a fixture's dependencies from this object pattern, so it must be one, even empty.
  workspace: async ({}, use) => {
    const workspace = new Workspace(await mkdtemp(join(tmpdir(), "quadratique-journey-")));
    try {
      await workspace.setUp();
      await use(workspace);
    } finally {
      await workspace.dispose();
    }
  },
});

export { expect } from "@playwright/test";

/** Chooses an option of a joki-ui select: opens it from its trigger and presses the option. */
export async function choose(trigger: Locator, option: string | RegExp): Promise<void> {
  await trigger.click();
  await trigger
    .page()
    .getByRole("option", { name: option, exact: typeof option === "string" })
    .click();
}
