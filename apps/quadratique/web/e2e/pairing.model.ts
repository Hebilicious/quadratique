import { createMachine, types } from "xstate";

export const pairingModel = createMachine({
  id: "browserPairing",
  schemas: {
    events: {
      PAIR_VALID: types<Record<string, never>>(),
      PAIR_BAD: types<Record<string, never>>(),
      EDIT_DRAFT: types<Record<string, never>>(),
      SIGN_OUT: types<Record<string, never>>(),
    },
  },
  initial: "unpaired",
  states: {
    unpaired: {
      on: {
        PAIR_VALID: { target: "paired" },
        PAIR_BAD: { target: "refused" },
      },
    },
    refused: {
      on: {
        PAIR_VALID: { target: "paired" },
      },
    },
    paired: {
      on: {
        EDIT_DRAFT: { target: "drafting" },
        PAIR_VALID: { target: "paired" },
        PAIR_BAD: { target: "paired" },
        SIGN_OUT: { target: "unpaired" },
      },
    },
    drafting: {
      on: {
        PAIR_VALID: { target: "drafting" },
        PAIR_BAD: { target: "drafting" },
        SIGN_OUT: { target: "unpaired" },
      },
    },
  },
});
