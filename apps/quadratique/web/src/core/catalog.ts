import * as App from "@acid-cat/core-effect/App";
import * as Capability from "@acid-cat/core-effect/Capability";
import * as Event from "@acid-cat/core-effect/Event";
import * as Session from "@acid-cat/core-effect/Session";
import { CallFailureError, isCallFailure } from "@acid-cat/spec-ts";
import type { CatalogDocument, Emitted, Occurrence } from "@acid-cat/spec-ts";
import { Effect, Stream } from "effect";

import shared from "quadratique-catalog/quadratique.acidcat.json" with { type: "json" };
import { application, declarations } from "./catalog.generated.ts";
import { Server } from "./server.ts";

export const sharedCatalog: CatalogDocument = shared;

export const PAGE_TARGETS: readonly string[] = ["web", "webmcp"];

const onThePage = (declared: { readonly audience: readonly string[] }): boolean =>
  declared.audience.some((target) => PAGE_TARGETS.includes(target));

const forward = (id: string) => (input: unknown) =>
  Effect.gen(function* () {
    const target = yield* Session.Target;
    const server = yield* Server;
    const outcome = yield* server.client(target).invoke(id, input);
    if (isCallFailure(outcome)) {
      return yield* Effect.die(new CallFailureError(outcome));
    }
    if (outcome.ok) {
      return outcome.value;
    }
    return yield* Effect.fail(outcome.error);
  });

/**
 * A declaration with no input schema makes a capability with no input, as the catalog declares it. A capability with
 * state would need its state source here: the page has none, and its catalog would leave the state out.
 */
function pageCapability({ state, ...declared }: Capability.Forwarded) {
  if (state !== undefined) {
    throw new Error(`The capability ${declared.id} has state, which the page cannot forward`);
  }
  const run = forward(declared.id);
  return declared.input === undefined
    ? Capability.make({ ...declared, input: undefined, run })
    : Capability.make({ ...declared, input: declared.input, run });
}

const pageCapabilities = declarations.capabilities.filter(onThePage).map(pageCapability);

const emitted = (occurrence: Occurrence): Emitted => ({
  data: occurrence.data,
  eventId: occurrence.eventId,
  timestamp: occurrence.timestamp,
  ...(occurrence.cursor === undefined ? {} : { cursor: occurrence.cursor }),
  ...(occurrence.truncated === true ? { truncated: true } : {}),
});

const subscribe = (id: string) => (subscription: unknown, resume: Event.Resume) =>
  Stream.unwrap(
    Effect.gen(function* () {
      const target = yield* Session.Target;
      const server = yield* Server;
      const occurrences = yield* server.client(target).subscribe(id, subscription, resume);
      server.listenerRegistered(target, id);
      return Stream.orDie(Stream.map(occurrences, emitted));
    }).pipe(Effect.orDie),
  );

/** A declaration with no input schema makes an event with no input, as the catalog declares it. */
function pageEvent(declared: Event.Forwarded) {
  return declared.input === undefined
    ? Event.make({ ...declared, input: undefined, subscribe: subscribe(declared.id) })
    : Event.make({ ...declared, input: declared.input, subscribe: subscribe(declared.id) });
}

const pageEvents = declarations.events.filter(onThePage).map(pageEvent);

export const app = App.make({
  ...application,
  capabilities: pageCapabilities,
  events: pageEvents,
});
