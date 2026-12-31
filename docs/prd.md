# Quadratique — Product Requirements Document

Date: 2026-12-08 · Status: draft 2 (revised with [decision 0006](decisions/0006-multiplayer-architecture.md)).

Quadratique is an issue tracker for **one person or a small team of trusted collaborators working
with many AI agents**. It keeps every task, claim and change in one authoritative server (local for
solo use, or hosted on a VPS/Docker or Cloudflare Workers + Durable Objects for a team), shows the
work of all agents on one board, and follows each task from the first idea through the merge to
deployment and review.

## 1. Summary

Agents run in parallel, each in its own git worktree and branch. Quadratique tells each agent
what it can work on now, gives it the task atomically so no two agents take the same one,
records which agent, branch and worktree hold it, and keeps the full history of every
change. The human sees the whole picture in a fast, keyboard-first web app and is asked only
for decisions.

## 2. Goals and non-goals

### Goals
- **G1 — One board for parallel agents.** Every worktree and every agent reads and writes
  the same state, live.
- **G2 — Safe claims.** A claim is atomic; it records the agent, the git branch and the
  worktree.
- **G3 — Ready means ready.** Agents get only work whose blockers are closed.
- **G4 — Full history.** Every change has an author, a reason and an exact diff; the board
  at any past moment can be shown.
- **G5 — Beyond the merge.** A task continues after its branch is merged, through the
  statuses that the project's workflow names after `merged`, until it is done.
- **G6 — Clean agent integration.** One skill in the repository and one line in `AGENTS.md`
  that points to it; no hooks, no plugins, nothing written into agent configuration.
- **G7 — A UI a person enjoys.** List and board, keyboard first, live.
- **G8 — Effortless solo-to-team hosting.** The same tracker runs locally offline for solo use, or
  as a single-authority hosted board for trusted collaborators on either a VPS/Docker host or
  Cloudflare Workers + Durable Objects (free-tier self-hosting), with portable export/import
  (`store export` / `store import`) to move a workspace and its history between them.

### Non-goals
- Enterprise access control, per-field permissions, or adversarial multi-tenant RBAC between
  humans.
- Built-in communication features (chat, mentions, presence, private-vs-shared view permissions):
  hosted workspaces support opt-in, admin-managed outgoing webhook notifications (`notification.*`)
  for high-signal events while staying quiet by default; richer scripts and bots subscribe to the
  typed AcidCat `issue.changed` stream and `history.query`.
- Offline multi-master sync between local and remote stores.
- Orchestrating agents (starting, steering or scheduling them).
- Cycles, initiatives, capacity planning, SLAs.

## 3. Constraints

- Local-first for solo use (works offline); single-authority hosted server for teams (no sync).
- Backend in Rust, with a Tokio-free, wasm-compatible core shared by native and Cloudflare runtimes
  ([decision 0006](decisions/0006-multiplayer-architecture.md)).
- Storage: **SQLite** with an append-only event log and periodic snapshots (planned replacement for
  the current `doltlite` store per [decision 0006](decisions/0006-multiplayer-architecture.md)).
- Agent interface defined once as an **AcidCat** catalog
  (https://github.com/Hebilicious/acidcat), from which the CLI, the MCP server, HTTP (with
  WebSocket and SSE event subscriptions), and the page's WebMCP tools are generated.
- UI built with **heb-stack** (https://github.com/Hebilicious/heb-stack): Vue Vapor, Effect,
  XState, cssforge.
- Quadratique was first built inside another repository under the name Quadratic. On
  2026-11-25 it moved to its own repository, https://github.com/Hebilicious/quadratique, under
  the name Quadratique.

## 4. Users

| User | Needs |
|---|---|
| The human(s) | One view of all work across their agents; only decisions reach them; fast triage by keyboard |
| Agents | The next ready task, an atomic claim, clear acceptance criteria, a short workflow text, JSON output |
| Other tools | Import of findings (e.g. a linter or a checker), events (deploys) that move issues on after the merge, and subscribing to `issue.changed` / `history.query` for custom automation |

## 5. Prior art, and what Quadratique takes from it

| Tool | Take | Leave |
|---|---|---|
| **Linear** | Status categories with named statuses inside them; priority 0–4; float sort order; sub-issues; `blocks` relations; keyboard-first list and board; saved views; branch names containing the issue ID | Teams, cycles, initiatives, triage |
| **Beads** | A dependency graph where only some links block; "ready" as the main query; atomic claim; `discovered-from` links; one shared store for all worktrees | Gates on external events; hooks and plugins written into each agent's configuration; several install paths that must detect each other; no UI; unbounded scope |
| **Backlog.md** | "Ready" computed, never stored, failing closed; a short instruction pointer in `AGENTS.md`; a browser board | Task state stored per branch, invisible to other worktrees until a merge; body sections as markers agents can break |
| **lific** | One server owning one database; a web UI and MCP built in; an identity per agent; a "workable" filter; closing with evidence | No git awareness; history as an activity log only |

What Quadratique adds that none of them has:
1. **Git and worktrees:** claims record branch and worktree; merges are detected by watching the
   local repository or receiving forge webhooks; commits link to issues through `Refs: ABC-12`.
2. **Life after the merge:** `merged` is a status, and the workflow can name more after it.
3. **Real history:** every change is recorded with its author, reason, and exact field diff, with
   `--asOf` time-travel.
4. **Findings from other tools become issues automatically** (§10).
5. **The AcidCat interface and the heb-stack UI.**

## 6. Architecture

```
agents (CLI, MCP) ─┐
web UI (heb-stack) ├──▶ Quadratique runtime (local / VPS / Cloudflare DO)
importers, hooks  ─┘         │
                             ├──▶ quadratique-core (Rust) ──▶ SQLite (state + event log)
                             └──▶ git signals (local repo watcher OR forge webhooks)
```

- **One authoritative server owns the workspace database.** The CLI, the MCP server, the web UI
  and external subscribers all talk to it. Nothing else opens the database file.
- **One recorded event per capability call that changes something.** Each mutation writes current
  state and appends an immutable event (author, timestamp, operation, reason, exact field diffs)
  in one SQLite transaction. Internal patches stay private to the store; external automation
  consumes the typed `issue.changed` stream and `history.query`.
- **Claims are atomic** because every agent writes through the single workspace authority (a single
  writer on native SQLite, or a single-threaded Durable Object on Cloudflare) in one transaction.
- **Numbered IDs** (`ABC-12`) derive from a renamable project key and a server-assigned number; old keys still resolve to the current ID.
- **Live updates:** the server streams each committed event (`issue.changed`, typed and versioned by
  AcidCat) to the UI, CLI `watch`, and external automation over AcidCat WebSockets or SSE.
- **Local vs. hosted access:**
  - In **local solo mode**, CLI and MCP connect over a `0600` Unix socket in the private data
    folder and the web UI uses a paired bearer token over local TCP
    ([0004](decisions/0004-a-socket-for-commands-and-a-token-for-the-browser.md),
    [0005](decisions/0005-explicit-start-and-a-proxy-origin.md)).
  - In **hosted multiplayer mode**, every request authenticates to a verified workspace user. See
    [decision 0006](decisions/0006-multiplayer-architecture.md) for auth, storage, hosted forge
    integration, and Durable Object cold-history sharding.

## 7. Data model

- **Workspace → project → issue.** A project has a renamable prefix (`ABC`, with old keys still resolving) and an optional canonical
  repository remote (`github.com/owner/repo`, falling back to a local path when a repo has no
  remote).
- **Issue fields:** title; status; priority (0 none, 1 urgent … 4 low); labels; parent
  (sub-issues, any depth); milestone; sort order (a float); due date (optional);
  assignee (any human, a specific user, or an agent role); claim (verified user + agent metadata,
  branch, optional head SHA, worktree, since).
- **Body as separate fields**, never markers in one text: description, acceptance criteria,
  notes, evidence. The acceptance criteria are required when an issue is created.
- **Relations:** `blocks`, `related`, `duplicate`, `discovered-from`, `stacked-on`. Only
  `blocks`, `stacked-on` and parent/child affect readiness (`stacked-on`: see
  [decision 0001](decisions/0001-stacked-on.md)).
- **Ready** is computed, never stored, and fails closed: an unclear blocker blocks.
- **Status categories:** backlog, unstarted, started, completed, canceled; each project names
  its statuses inside them.
- **Actor identity:** every human and agent actor carries an identity (OS login in solo mode;
  verified workspace user plus self-declared agent metadata in hosted mode).

## 8. Lifecycle

Default workflow for a code project:

`backlog → todo → in progress → in review → merged → done`

- `merged` is in the started category: the work is in the default branch but not finished.
- A project whose work has steps after the merge (a deploy, a check) names them as statuses
  after `merged`, and a script, an agent or the human moves the issue on to done; a project
  with no such step is done at merge. Work to check after the merge is a new issue that the
  first one blocks, so it becomes ready when the first is done.
- **Merge and check detection** without git hooks: local mode watches repository refs and checks,
  and hosted mode pairs forge webhooks with forge API reads through the same landing and check
  handlers ([decision 0006](decisions/0006-multiplayer-architecture.md)). Both match `Refs: ABC-12`
  trailers and issue IDs in branch names (`abc-12-short-title`).

## 9. Agent interface (AcidCat catalog, first draft)

| Capability | Read-only | What it does |
|---|---|---|
| `issue.list` | yes | Filtered list (status, label, project, assignee, ready) |
| `issue.ready` | yes | Unclaimed issues whose blockers are all closed, in order |
| `issue.get` | yes | One issue with relations and events |
| `issue.create` | no | Create; idempotent with a client key |
| `issue.update` | no | Change fields or status |
| `issue.claim` | no | Atomic; fails if held; records actor (OS login in solo mode; verified user in hosted mode, plus agent metadata), branch, and worktree. An MCP session outside the worktree names it (`worktree`) and acts from it |
| `issue.release` | no | Give a claim back |
| `issue.link` | no | Add or remove a relation |
| `issue.finish` | no | Finish with evidence (what was checked); named `issue.close` before 0.2 |
| `issue.import` | no | Import the issues of another system (a linter, a checker, a scanner, an error tracker): each key becomes an issue; a complete import finishes the issues whose key is gone |
| `issue.advance` | no | Move to a later status every issue that landed up to a commit of the default branch and waits after the merge (local git ancestry in solo mode; forge compare API with authenticated token in hosted mode) |
| `history.query` | yes | Changes to an issue or the board, as of a time or commit, with authors |
| `workspace.instructions` | yes | The command reference for agents, and who the caller is |
| `token.create` | no | Create a token for an agent or automation (on the machine that runs the server in solo mode; authenticated user/admin in hosted mode), written only to a new `0600` file locally, never printed to stdout |
| `token.list` | yes | Every token's label and dates, never its value (local machine in solo mode; caller's tokens / admin in hosted mode) |
| `token.revoke` | no | End a token and close its open live streams (local machine in solo mode; caller's tokens / admin in hosted mode) |
| `session.list` | yes | Hosted OAuth mode (planned): list the caller's active browser sessions and dates |
| `session.revoke` | no | Hosted OAuth mode (planned): end a browser session and close its open live streams |
| event `issue.changed` | – | Live stream for the UI, `watch`, and external automation |

- **Discovery**, in three steps, each read only when it is needed: one line in a repository's
  `AGENTS.md` ("We use Quadratique for issues: every task is an issue there. Use the
  `quadratique` skill (`.agents/skills/quadratique/SKILL.md`) for anything about tasks."); the
  skill in the repository's skills folder, which says when to use Quadratique and how the work
  flows from a plan to a merge; and `quadratique instructions`, which prints the commands and who
  the caller is. Nothing else is written into agent configuration.
- The CLI derives the project, canonical remote, branch and worktree from the working directory
  (`git rev-parse --git-common-dir`, `--abbrev-ref HEAD`, `git remote get-url`).
- Every command takes `--json`.

## 10. Issue import

Another system that emits issues as JSON, such as a checker and its findings, can feed
Quadratique with `issue.import`. The import turns each of its issues into an issue with
links (for example fact IDs or files) and relations, and closes it when the next complete import
no longer holds it.

| Imported | Issue | Closes when |
|---|---|---|
| An issue of the source | One issue per key, with the source's name | A complete import no longer holds it |
| A decision only a person can make | An issue assigned to the human; the source names the keys it blocks in `relations` | A complete import no longer holds it |
| An issue that comes back | Its issue returns to the first unstarted status | As above |
| An issue the human overruled | Its canceled issue stays canceled | – |

Effects: agents never work over an undecided question (its issue blocks them); the human sees
only decisions; a change that a checker verifies is `merged` when it lands and done when the
checker reports nothing for it.

## 11. Web UI

- List and board over the same order; group by status, priority, label, project, milestone
  or parent; saved views (filters only).
- Keyboard first: `C` create, `J/K` move, `X` select, `Cmd K` command menu, `Space` peek,
  `Cmd B` list/board, `G I` / `G M` go to.
- Live updates; every card shows its claim (agent, branch, worktree).
- A **now** view: what every agent is doing, and what waits on the human.
- A **history** view: the board as it was at any moment; who changed what.

## 12. Evaluation: hill-climbing against lific and Beads

Quadratique, lific and Beads run the same scripted scenarios, and Quadratique is improved until
it wins or ties on each measure, except two that were accepted after the first evaluation: one
setup step more than Beads (since then tied), and a whole MCP tool list larger than lific's. A
change is kept only if the scores improve. The harness and the latest results are in
[`tools/eval/README.md`](../tools/eval/README.md).

- **Scenarios:** several agents in parallel worktrees pick ready work, claim, hit a blocker,
  discover a new issue, finish, merge, move the issue on after a deploy; the human triages from the UI; a checker
  produces findings.
- **Measures:**
  - tasks completed without human help;
  - double claims and lost updates (target: zero);
  - tokens agents spend on the tracker (instructions, tool schemas, calls);
  - setup steps and files written into the repository;
  - time for the human to answer "what is every agent doing, and what waits on me?";
  - history questions answered correctly ("who changed this, when, on which branch?").

## 13. Milestones

| M | Content | Exit |
|---|---|---|
| M0 | The AcidCat catalog and the event schema | Approved |
| M1 | Server, doltlite store, CLI | Create, claim, ready, close and history from the CLI; tests prove claims are atomic under concurrent agents |
| M2 | MCP server, `instructions`, the skill, the `AGENTS.md` line in a first repository | An agent in a worktree takes a ready issue and closes it with evidence |
| M3 | Web UI: list, board, issue page, keys, live updates, now view | A real backlog is run from the UI for a week |
| M4 | Git awareness: ref watcher, `Refs:` trailers, branch names, `merged` | Merging a branch moves its issue to `merged` with no manual step |
| M5 | The findings importer | Checker findings open and close issues |
| M6 | Evaluation harness against lific and Beads | Quadratique wins or ties on every measure but two, which were accepted: one setup step more than Beads (since then tied), and a whole MCP tool list larger than lific's |
| M7 | Remote access (superseded for multiplayer by M9 / [decision 0006](decisions/0006-multiplayer-architecture.md)). Built from M7: Part 1's local listener (later replaced by [0004](decisions/0004-a-socket-for-commands-and-a-token-for-the-browser.md)) and agent tokens, and Part 3's `issue.advance` | Deploy scripts advance issues by commit; remaining remote access moves to M9 |
| M8 | Quadratique in T3 Code (proposal): a tracker for T3's issues feature that reads and writes through the `web` target as the human; threads linked to the issues their agents claim | In T3 on a phone, the human lists a project's issues, opens one with its notes, moves it, and sees the thread that claimed it with no manual link |
| M9 | Multiplayer & unified SQLite store ([decision 0006](decisions/0006-multiplayer-architecture.md); `ACID-109` done, prerequisite `ACID-127`): SQLite event-log store + `store export`/`import`, shared wasm-safe core, forge webhooks + API for hosted mode, verified user auth, and VPS/Docker + Cloudflare Workers/DO hosting | Trusted collaborators and their agents share one hosted board (free on Cloudflare or self-hosted on a VPS) with live updates, forge landings/checks, and full `--asOf` history |

## 14. Success metrics

- Zero double claims and zero lost updates in the evaluation scenarios.
- Fewer tokens per completed task than lific and Beads.
- No file written into a repository except the skill and the one `AGENTS.md` line.
- The human answers "what waits on me?" in one screen.

## 15. Risks

| Risk | Mitigation |
|---|---|
| Event-log drift from materialized SQLite state | Replay-equivalence tests proving the event log reproduces current state ([decision 0006](decisions/0006-multiplayer-architecture.md)) |
| Cloudflare Free-tier limits | DO-tuned SQLite schema + warm read cache, AcidCat WebSocket hibernation, cold history epochs, and VPS/Docker alternative ([decision 0006](decisions/0006-multiplayer-architecture.md)) |
| Local server is not running | Explicit `quadratique server start` (agents start it themselves); documented user service keeps it up |
| Agents ignore the tracker | `instructions` is short; `issue.ready` is the easiest way to find work |
| Scope creep toward orchestration or team chat | Non-goals; evaluation measures only tracking; typed `issue.changed` stream handles external notifications/automation |
