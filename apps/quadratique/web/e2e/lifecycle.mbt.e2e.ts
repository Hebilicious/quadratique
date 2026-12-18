import { assertTestCoverage, testPaths, type TestSut } from "@xstate/test/paths";
import type { EventFrom, SnapshotFrom } from "xstate";

import { openQuadratique, Refused, type Quadratique } from "../src/core/quadratique.ts";
import { lifecycleModel } from "./lifecycle.model.ts";
import { test, type Workspace } from "./workspace.ts";

interface LifecycleObservation {
  readonly status: string;
  readonly category: string;
  readonly claimed: boolean;
}

const expectedByState: Record<string, LifecycleObservation> = {
  todo: { status: "todo", category: "unstarted", claimed: false },
  inProgress: { status: "in-progress", category: "started", claimed: true },
  inReview: { status: "in-review", category: "started", claimed: true },
  inReviewUnclaimed: { status: "in-review", category: "started", claimed: false },
  merged: { status: "merged", category: "started", claimed: false },
  done: { status: "done", category: "completed", claimed: false },
  canceled: { status: "canceled", category: "canceled", claimed: false },
};

async function openClient(workspace: Workspace): Promise<Quadratique> {
  const link = new URL(workspace.url("/"));
  const code = link.hash.slice("#pair=".length);
  const response = await fetch(new URL("/session", link.origin), {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: link.origin },
    body: JSON.stringify({ code }),
  });
  if (response.status !== 200) {
    throw new Error(`POST /session failed with status ${String(response.status)}`);
  }
  const { token } = (await response.json()) as { token: string };
  return await openQuadratique({
    origin: link.origin,
    access: {
      token: () => token,
      unauthorized: () => {
        throw new Error("Unexpected 401 during lifecycle test");
      },
    },
    modelContext: undefined,
    writable: () => true,
  });
}

function createLifecycleSut(
  workspace: Workspace,
  client: Quadratique,
  agentA: string,
  agentB: string,
): TestSut<SnapshotFrom<typeof lifecycleModel>, EventFrom<typeof lifecycleModel>> {
  let created = 0;

  return {
    create: () => {
      let issueId: string | undefined;
      const signal = new AbortController().signal;

      const ensureIssue = async (): Promise<string> => {
        if (issueId !== undefined) {
          return issueId;
        }
        created += 1;
        const summary = await client.create(
          {
            project: "DEM",
            title: `Lifecycle ${String(created)}`,
            acceptance: "Transitions match the model.",
          },
          signal,
        );
        issueId = summary.id;
        return issueId;
      };

      const cli = async (dir: string, ...args: string[]): Promise<{ ok: boolean }> => {
        const id = await ensureIssue();
        const outcome = workspace.tryQuadratique("agent", dir, ...args, "--issue", id);
        return { ok: outcome.ok };
      };

      const attempt = async (action: () => Promise<unknown>): Promise<{ ok: boolean }> => {
        try {
          await action();
          return { ok: true };
        } catch (error) {
          if (error instanceof Refused) {
            return { ok: false };
          }
          throw error;
        }
      };

      const updateStatus = async (status: string): Promise<{ ok: boolean }> => {
        const id = await ensureIssue();
        const current = await client.issue(id, signal);
        return await attempt(
          async () =>
            await client.update(
              { issue: id, revision: current.revision, patch: { status } },
              signal,
            ),
        );
      };

      const handlers: Record<
        EventFrom<typeof lifecycleModel>["type"],
        () => Promise<{ ok: boolean }>
      > = {
        AGENT_A_CLAIM: async () => await cli(agentA, "claim"),
        AGENT_B_CLAIM: async () => await cli(agentB, "claim"),
        AGENT_A_RELEASE: async () => await cli(agentA, "release", "--reason", "handback"),
        AGENT_B_RELEASE: async () => await cli(agentB, "release", "--reason", "ended"),
        HUMAN_RELEASE: async () => {
          const id = await ensureIssue();
          return await attempt(async () => await client.release(id, signal));
        },
        AGENT_A_FINISH: async () => await cli(agentA, "finish", "--evidence", "verified by A"),
        AGENT_B_FINISH: async () => await cli(agentB, "finish", "--evidence", "verified by B"),
        HUMAN_FINISH: async () => {
          const id = await ensureIssue();
          return await attempt(
            async () => await client.finish({ issue: id, evidence: "verified by human" }, signal),
          );
        },
        HUMAN_DONE: async () => await updateStatus("done"),
        HUMAN_CANCEL: async () => await updateStatus("canceled"),
        HUMAN_REOPEN: async () => await updateStatus("todo"),
        STALE_UPDATE: async () => {
          const id = await ensureIssue();
          return await attempt(
            async () =>
              await client.update({ issue: id, revision: 0, patch: { title: "stale" } }, signal),
          );
        },
      };

      return {
        send: async (event) => await handlers[event.type](),
        read: async (): Promise<LifecycleObservation> => {
          const id = await ensureIssue();
          const current = await client.issue(id, signal);
          return {
            status: current.status,
            category: current.category,
            claimed: current.claim !== undefined,
          };
        },
      };
    },
    accepted: (result) => (result as { ok: boolean }).ok,
    projectModel: (snapshot): LifecycleObservation => {
      const state = String(snapshot.value);
      const expected = expectedByState[state];
      if (expected === undefined) {
        throw new Error(`Unknown lifecycle state: ${state}`);
      }
      return expected;
    },
  };
}

test("issue lifecycle API and CLI follow the state model and reject off-model transitions", async ({
  workspace,
}) => {
  workspace.quadratique(
    "human",
    workspace.repository,
    "project",
    "create",
    "--key",
    "DEM",
    "--name",
    "Demo",
  );
  const agentA = await workspace.worktree("agent-a", "feat-a");
  const agentB = await workspace.worktree("agent-b", "feat-b");
  const client = await openClient(workspace);

  try {
    const sut = createLifecycleSut(workspace, client, agentA, agentB);

    await test.step("every reachable lifecycle transition matches the server", async () => {
      const { coverage } = await testPaths(lifecycleModel, {
        pathGenerator: "edges",
        sut,
      });

      assertTestCoverage(coverage, { transitions: 1, stateNodes: 1, sutComparisons: 1 });
    });

    await test.step("server rejects off-model claims, finishes, peer releases, and stale updates without mutating state", async () => {
      await testPaths(lifecycleModel, {
        checkUnhandled: {
          AGENT_A_CLAIM: ({ snapshot }) =>
            !snapshot.matches("inProgress") && !snapshot.matches("inReview"),
          AGENT_B_CLAIM: ({ snapshot }) => !snapshot.matches("todo"),
          AGENT_A_FINISH: ({ snapshot }) =>
            snapshot.matches("todo") ||
            snapshot.matches("inReviewUnclaimed") ||
            snapshot.matches("canceled"),
          AGENT_B_FINISH: ({ snapshot }) =>
            !snapshot.matches("merged") && !snapshot.matches("done"),
          AGENT_B_RELEASE: ({ snapshot }) => snapshot.matches("inProgress"),
          HUMAN_FINISH: ({ snapshot }) => snapshot.matches("canceled"),
          STALE_UPDATE: true,
        },
        sut,
      });
    });
  } finally {
    await client.dispose();
  }
});
