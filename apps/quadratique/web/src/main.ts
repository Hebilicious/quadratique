import "virtual:cssforge.css";
import "./page.css";
import { findHost } from "@acid-cat/core-effect/WebMcp";
import { createVaporApp } from "vue";
import { createActor } from "xstate";

import App from "./app.vue";
import { boardMachine } from "./board/board.machine.ts";
import { commandsMachine, type Command } from "./board/commands.machine.ts";
import { savedViewsMachine } from "./board/saved-views.machine.ts";
import { openQuadratique } from "./core/quadratique.ts";
import type { Access } from "./core/server.ts";
import { Drafts } from "./edit/drafts.ts";
import { keysMachine } from "./keys/keys.machine.ts";
import { ALL, shiftPlan, shownGroups } from "./board/view.ts";
import { atPast, createRouter, paths, switched } from "./route.ts";
import { vaporComponent } from "./vapor.ts";
import { workspaceKey } from "./workspace.ts";
import { pairingMachine, type AppSession } from "./pairing/pairing.machine.ts";
import {
  NOT_PAIRED_AFTER,
  NOT_PAIRED_BEFORE,
  PAIR_COMMAND,
  TOKEN_KEY,
  redeem,
  takeCode,
  tokenStore,
} from "./pairing/pairing.ts";

// The one-time code leaves the address before anything else reads it.
const code = takeCode(window);
const router = createRouter(window);
const tokens = tokenStore(() => localStorage);
const root = document.getElementById("app") ?? document.body;

async function startApp(access: Access, mount: HTMLElement): Promise<() => Promise<void>> {
  const quadratique = await openQuadratique({
    origin: location.origin,
    access,
    modelContext: findHost(),
    writable: () => !atPast(router.route.value),
  });

  const board = createActor(boardMachine(quadratique));
  const commands = createActor(
    commandsMachine({
      quadratique,
      current: (issue) => {
        const { issues, now } = board.getSnapshot().context;
        return issues[issue] ?? now[issue];
      },
      settle: (issues) => {
        board.send({ type: "settled", issues });
      },
    }),
  );
  const keys = createActor(
    keysMachine({
      goToWaiting: () => {
        router.go(paths.waiting());
      },
      goToNow: () => {
        router.go(paths.now());
      },
      goToHistory: () => {
        const route = router.route.value;
        router.go(
          paths.history(
            route.view === "list" || route.view === "board" || route.view === "history"
              ? route.scope
              : ALL,
          ),
        );
      },
      focusSearch: () => {
        document.getElementById("filter-text")?.focus();
      },
      open: (issue) => {
        router.go(paths.issue(issue));
      },
      switchView: () => {
        const other = switched(router.route.value);
        if (other !== undefined) {
          router.go(other);
        }
      },
      shift: (ids, by) => {
        const route = router.route.value;
        if (route.view !== "list" && route.view !== "board") {
          return;
        }
        const { projects, issues, milestones } = board.getSnapshot().context;
        const groups = shownGroups({
          grouping: route.query.group,
          filter: route.query.filter,
          scope: route.scope,
          projects,
          issues,
          milestones,
        });
        commands.send({
          type: "run",
          commands: ids.flatMap((id): Command[] => {
            const issue = issues[id];
            return issue === undefined
              ? []
              : [
                  {
                    kind: "shift",
                    issue: id,
                    by,
                    plan: shiftPlan(route.query.group, groups, issue, { projects, milestones }),
                  },
                ];
          }),
        });
      },
    }),
  );
  const savedViews = createActor(savedViewsMachine(quadratique.views));

  board.start();
  commands.start();
  keys.start();
  savedViews.start();

  const app = createVaporApp(vaporComponent(App));
  app.provide(workspaceKey, {
    quadratique,
    board,
    keys,
    commands,
    savedViews,
    router,
    drafts: new Drafts(),
  });
  app.mount(mount);
  return async () => {
    app.unmount();
    for (const actor of [savedViews, keys, commands, board]) {
      actor.stop();
    }
    await quadratique.dispose();
  };
}

/** Starts the app; ending it before it has started ends it as soon as it has. */
function mountApp(
  token: () => string,
  unauthorized: () => void,
  wsTicket?: () => Promise<string>,
): () => boolean {
  const mount = document.createElement("div");
  root.replaceChildren(mount);
  let ended = false;
  let close: (() => Promise<void>) | undefined;
  void startApp(
    wsTicket !== undefined ? { token, wsTicket, unauthorized } : { token, unauthorized },
    mount,
  ).then(
    (started) => {
      if (ended) {
        void started();
      } else {
        close = started;
      }
    },
    (error: unknown) => {
      reportError(error);
    },
  );
  return () => {
    if (ended) {
      return false;
    }
    ended = true;
    void close?.();
    mount.remove();
    return true;
  };
}

function openApp(token: string, unauthorized: () => void): AppSession {
  let current = token;
  const end = mountApp(() => current, unauthorized);
  return {
    end: () => {
      end();
    },
    use: (next) => {
      current = next;
    },
  };
}

function showNotice(fill: (sentence: HTMLParagraphElement) => void): void {
  const sentence = document.createElement("p");
  fill(sentence);
  const page = document.createElement("main");
  page.className = "not-paired";
  page.append(sentence);
  root.replaceChildren(page);
}

function showNotPaired(): void {
  showNotice((sentence) => {
    const command = document.createElement("code");
    command.textContent = PAIR_COMMAND;
    sentence.append(NOT_PAIRED_BEFORE, command, NOT_PAIRED_AFTER);
  });
}

interface SessionStatus {
  readonly hosted?: boolean;
  readonly authenticated?: boolean;
  readonly oauth?: boolean;
}

function showHostedSignIn(oauth: boolean): void {
  showNotice((sentence) => {
    if (oauth) {
      const link = document.createElement("a");
      link.href = `/auth/login?redirect=${encodeURIComponent(location.pathname + location.search)}`;
      link.textContent = "Sign in to open this workspace";
      sentence.append(link, ".");
    } else {
      sentence.textContent =
        "Sign in with Cloudflare Access or your workspace identity to open Quadratique.";
    }
  });
}

function startHosted(oauth: boolean): void {
  let end = (): boolean => true;
  const unauthorized = (): void => {
    if (end()) {
      showHostedSignIn(oauth);
    }
  };
  const wsTicket = async (): Promise<string> => {
    const res = await fetch("/auth/ws-ticket", {
      method: "POST",
      credentials: "same-origin",
      headers: { accept: "application/json" },
    });
    if (res.status === 401) {
      unauthorized();
      throw new Error("Unauthorized.");
    }
    if (!res.ok) {
      throw new Error(`ws-ticket failed (${String(res.status)})`);
    }
    const body = (await res.json()) as { ticket?: unknown };
    if (typeof body.ticket !== "string" || body.ticket.length === 0) {
      throw new Error("Invalid ws-ticket response.");
    }
    return body.ticket;
  };
  end = mountApp(() => "", unauthorized, wsTicket);
}

function startLocalPairing(initialCode: string | undefined): void {
  const pairing = createActor(
    pairingMachine(
      {
        redeem: async (pairCode) => await redeem(location.origin, pairCode),
        save: tokens.save,
        drop: tokens.drop,
        open: openApp,
      },
      { code: initialCode, saved: tokens.saved() },
    ),
  );
  pairing.subscribe((snapshot) => {
    if (snapshot.matches("unpaired") || snapshot.matches("refused")) {
      showNotPaired();
    }
  });
  // Another tab that pairs, or that drops a refused token, changes the saved token: this tab follows.
  window.addEventListener("storage", (event) => {
    if (event.key !== TOKEN_KEY && event.key !== null) {
      return;
    }
    const token = tokens.saved();
    pairing.send(token === undefined ? { type: "cleared" } : { type: "stored", token });
  });
  // A link of quadratique server pair opened in a tab that shows this address already changes only the fragment.
  window.addEventListener("hashchange", () => {
    const next = takeCode(window);
    if (next !== undefined) {
      // The router read the address with the code in it: it reads it again without.
      router.replace(location.pathname + location.search + location.hash);
      pairing.send({ type: "code", code: next });
    }
  });
  pairing.start();
}

async function boot(): Promise<void> {
  if (code !== undefined || tokens.saved() !== undefined) {
    startLocalPairing(code);
    return;
  }
  try {
    const res = await fetch("/auth/session", {
      credentials: "same-origin",
      headers: { accept: "application/json" },
    });
    if (res.ok) {
      const status = (await res.json()) as SessionStatus;
      if (status.hosted === true) {
        if (status.authenticated === true) {
          startHosted(status.oauth === true);
        } else {
          showHostedSignIn(status.oauth === true);
        }
        return;
      }
    }
  } catch {}
  startLocalPairing(undefined);
}

void boot();
