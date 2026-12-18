import { createMachine, types } from "xstate";

export const lifecycleModel = createMachine({
  id: "issueLifecycle",
  schemas: {
    events: {
      AGENT_A_CLAIM: types<Record<string, never>>(),
      AGENT_B_CLAIM: types<Record<string, never>>(),
      AGENT_A_RELEASE: types<Record<string, never>>(),
      AGENT_B_RELEASE: types<Record<string, never>>(),
      HUMAN_RELEASE: types<Record<string, never>>(),
      AGENT_A_FINISH: types<Record<string, never>>(),
      AGENT_B_FINISH: types<Record<string, never>>(),
      HUMAN_FINISH: types<Record<string, never>>(),
      HUMAN_DONE: types<Record<string, never>>(),
      HUMAN_CANCEL: types<Record<string, never>>(),
      HUMAN_REOPEN: types<Record<string, never>>(),
      STALE_UPDATE: types<Record<string, never>>(),
    },
  },
  initial: "todo",
  states: {
    todo: {
      on: {
        AGENT_A_CLAIM: { target: "inProgress" },
        HUMAN_FINISH: { target: "merged" },
        HUMAN_CANCEL: { target: "canceled" },
      },
    },
    inProgress: {
      on: {
        AGENT_A_RELEASE: { target: "todo" },
        HUMAN_RELEASE: { target: "todo" },
        AGENT_A_FINISH: { target: "inReview" },
        HUMAN_FINISH: { target: "merged" },
        HUMAN_CANCEL: { target: "canceled" },
      },
    },
    inReview: {
      on: {
        AGENT_A_RELEASE: { target: "todo" },
        AGENT_B_RELEASE: { target: "inReviewUnclaimed" },
        HUMAN_FINISH: { target: "merged" },
        HUMAN_CANCEL: { target: "canceled" },
      },
    },
    inReviewUnclaimed: {
      on: {
        HUMAN_FINISH: { target: "merged" },
        HUMAN_REOPEN: { target: "todo" },
        HUMAN_CANCEL: { target: "canceled" },
      },
    },
    merged: {
      on: {
        HUMAN_DONE: { target: "done" },
        HUMAN_REOPEN: { target: "todo" },
        HUMAN_CANCEL: { target: "canceled" },
      },
    },
    done: {
      on: {
        HUMAN_REOPEN: { target: "todo" },
        HUMAN_CANCEL: { target: "canceled" },
      },
    },
    canceled: {
      on: {
        HUMAN_REOPEN: { target: "todo" },
      },
    },
  },
});
