# 0006. Multiplayer architecture: plain SQLite event log, shared core, and dual hosting

Date: 2026-12-08

Status: accepted (`QUA-152`, not yet implemented). Keeps
[0001](0001-stacked-on.md), [0002](0002-claims-of-agents-that-ended.md),
[0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md), and
[0005](0005-explicit-start-and-a-proxy-origin.md) intact for local solo mode. Revises
[docs/prd.md](../prd.md) to allow multi-user collaboration among trusted teammates, replace
`doltlite` with plain SQLite plus an append-only event log across all modes, and supersede the
unfinished remote-access sketch of PRD M7.

## Context

Quadratique works well for one person overseeing many AI agents on one machine. Four properties tie
today's server to a single machine and a single user:

1. **Storage (`doltlite`).** The server embeds `doltlite` (`apps/quadratique/server/src/store/`).
   `doltlite` gives versioned commits, `dolt_diff_*`, and `dolt_at_*` time-travel queries, but
   blocks Windows (`QUA-47`), bloats without `dolt_gc` (`QUA-125`), and fights serverless hosts.
2. **Local git subprocesses.** Merge detection (`git/watcher.rs`), post-merge CI checks
   (`git/checks.rs`, `git/watcher.rs`), and `stacked-on` branch ancestry (`app/ancestry.rs`) all
   shell out to `git` / `gh` or read files in a local checkout. `projects.repository` stores a
   local filesystem path, and `HolderKey` pairs an actor name with a local `worktree` path
   (`domain/issue.rs`).
3. **Host-local trust.** Commands reach the server over a `0600` Unix socket ([0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md))
   with self-declared `quadratique-actor` headers (`app/caller.rs`).
4. **Single-human domain.** `Assignee` is `Human | Agent { role }` (`domain/issue.rs`) with no
   concept of *which* human.

A spike (`QUA-124`, `spikes/doltlite-wasm/`) tested whether `doltlite` can run as wasm inside a
Cloudflare Durable Object on a custom `sqlite3_vfs` backed by DO SQLite (`vfs_blocks`, 16 KiB).
Measured locally against `wrangler dev` (50 writes) and against a real store of 537 issues and
2,330 commits (`QUA-125`):

| Measure | `doltlite` wasm VFS | DO SQLite action log | Cloudflare Free limit |
| --- | --- | --- | --- |
| Wasm bundle | 3.43 MB (1.31 MB gzip) | Small (Rust domain only) | 64 MiB uncompressed |
| Local work per write | ~12 ms | ~1.5 ms | 10 ms Worker CPU / 30 s DO CPU |
| DO rows written per write | **19.3 rows** (~5,200 writes/day) | **1 row** (~100,000 writes/day) | **100,000 rows/day** (hard error) |
| Storage per issue | ~82 KB post-`dolt_gc` (~19 KB/commit) | ~10–15 KB | 1 GB/DO Free, 10 GB/DO Paid |
| Isolate memory | Whole store in RAM (44 MB post-GC) without a page-cache VFS | Minimal (SQLite outside wasm) | 128 MB per isolate |

Running `dolt_gc` inside a Durable Object would also rewrite the entire store file and burn
thousands of billed row writes per compaction. Meanwhile, an audit of `apps/quadratique/server/src/`
shows that Quadratique uses **none** of Dolt's branching, merging, or remote features — only
`dolt_commit`, `dolt_status`, `dolt_gc`, `dolt_log`, `dolt_diff_*`, and `dolt_at_*` — and every
mutation already passes through ~25 write methods on `Tx` (`server/src/store/tx.rs`,
`store/saved_views.rs`, and `store/git.rs`).

We want Quadratique to support small teams of trusted collaborators overseeing their agents, with
**both** a zero-cost Cloudflare Workers/DO self-hosting story (for easy OSS adoption) and a
single-binary VPS/Docker self-hosting story, without maintaining two divergent backends.

## Decisions

### 1. Trusted-collaborator model, single authority, and open event log

- **Server as single authority.** For a shared workspace, the hosted server is the sole writer:
  claims are first-come first-served, issue numbers are server-assigned, and history is ordered by
  the server. Local solo mode remains a separate local store; there is no offline multi-master sync.
- **Trusted teammates, not enterprise RBAC.** Multiplayer targets collaborators working together in
  the same team or company, overseeing agents that do most of the implementation work. Keep
  `is_human()` permissive: any authenticated human member can release a stuck claim, update an
  issue, or resolve a decision.
- **No baked-in communication features.** Notifications, mentions, online presence, and
  private-vs-shared saved-view permissions remain non-goals. Instead, Quadratique exposes its
  durable append-only event log and live AcidCat event stream so teams can trivially wire Slack
  pings, custom triggers, or automation on top.

### 2. Replace `doltlite` with plain SQLite + append-only event log across all modes

Local mode, VPS/Docker mode, and Cloudflare Durable Objects all use **one** storage design: plain
SQLite storing materialized current-state tables plus a typed append-only `events` log, written
atomically in one SQLite transaction per capability call.

- **Schema shape:**
  - Current-state tables (`projects`, `statuses`, `issues`, `notes`, `labels`, `relations`,
    `sources`, `imported_links`, `imported_relations`, `git_landings`, `held_merges`,
    `saved_views`, `users`, etc.) serve live queries directly with standard SQL indexes.
  - `events (seq INTEGER PRIMARY KEY, commit_id TEXT UNIQUE, at TEXT, author TEXT, operation TEXT, reason TEXT, branch TEXT, worktree TEXT, subjects TEXT, patch TEXT)`
    records every capability call that mutates state, with exact `{before, after}` field/row patches.
  - `event_subjects (seq, project, issue)` indexes per-issue and per-project history (replacing
    `commit_index` / `commit_subjects`).
  - `snapshots (seq INTEGER PRIMARY KEY, data BLOB)` stores periodic compressed state snapshots
    (e.g. every N events) for bounded-time historical reconstruction.
- **Preserving PRD G4 (history & `--asOf`):**
  - `history.query` reads `events` + `event_subjects` directly, giving author, timestamp, operation,
    reason, and exact field diffs without virtual-table scans.
  - `--asOf` reconstructs the board at any `seq` or timestamp either by reverse-applying patches
    from current state (fast for recent history) or replaying forward from the nearest snapshot
    (bounded for deep history).
  - `last_claim` and `last_landing` query `events` directly.
- **Correctness invariant:** Every mutation method on `Tx` records its exact delta in the same
  transaction. A property test replays `events` from `seq = 0` into a fresh SQLite database and
  asserts full equality with the current-state tables.
- **Backend trait:** All store SQL runs through a thin synchronous `SqlBackend` trait (`exec`,
  `query`, `transaction`), implemented by `rusqlite` on native targets (local + VPS) and by
  Cloudflare's `worker::SqlStorage` inside Durable Objects.
- **Trade-offs accepted:**
  - SQL-level `dolt_branch` / `dolt_merge` (never implemented in Quadratique) are dropped.
  - New tables or columns added to `Tx` must also emit event patches (checked by the replay test).
  - `spikes/doltlite-wasm/` is superseded throwaway evidence and will be removed once the SQLite
    store lands.
  - Moving off `doltlite` eliminates the `wasi-sdk` C cross-compile toolchain, cuts storage ~10×
    and DO row writes ~19×, and unblocks native Windows support (`QUA-47`).

### 3. Shared core and three thin runtime shells

Extract the Tokio-free, wasm-compatible core (`domain/`, `app/`, AcidCat capability/event handlers,
and the SQLite event-log `store/`) so all three deployment modes run the same application logic:

| Shell | SQLite backend | Transport & Auth | Git & CI signals |
| --- | --- | --- | --- |
| **Local solo daemon** | `rusqlite` (local file) | Unix socket + local TCP UI ([0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md), [0005](0005-explicit-start-and-a-proxy-origin.md)) | Local git/forge poller |
| **VPS / Docker server** | `rusqlite` (persistent disk/volume) | HTTPS listener + CF Access or forge OAuth + CLI tokens; AcidCat WS & SSE | Forge webhooks |
| **Cloudflare Worker + DO** | DO native `SqlStorage` | Worker edge + CF Access or forge OAuth + CLI tokens; AcidCat WebSocket Hibernation | Forge webhooks |

### 4. Durable Object topology and horizontal sharding design

- **Default topology: one Durable Object per workspace**, not one per project.
  - Quadratique's workspace graph spans projects: cross-project `relations` (`blocks`, `stacked-on`),
    workspace-wide `/all` and `/now` views, `issue.list --claim mine`, global `saved_views`,
    `Subject::Board` history, and unique project keys (`QUA-130`) / repo bindings.
  - Keeping one workspace in one DO preserves single-transaction atomicity and zero-hop queries for
    all of these.
- **Why horizontal sharding is designed now (implemented when needed):**
  - At ~10–15 KB/issue (including full history), a single DO holds ~70k–100k issues on Free (1 GB)
    and ~700k–1M on Paid (10 GB). 70k is too low as an architectural ceiling.
- **Two-axis sharding design:**
  1. **Axis 1 — Cold History Sharding (primary growth lever):** 80–90% of storage is historical
     events and old closed issues. Once `events` passes a size or count watermark, the Workspace DO
     seals an immutable epoch `[seq_a..seq_b]` plus its boundary snapshot into a numbered cold
     store (`HistoryDO(workspace, epoch)` or an R2 object), then prunes those sealed rows from the
     hot DO. Live reads, claims, and recent history stay inside the single Workspace DO; deep
     `history.query` / `--asOf` reads transparently through a `HistoryStore` trait. This stretches
     a single 1 GB Free DO well past 500k issues.
  2. **Axis 2 — Project Shard Mode (if live state ever outgrows one DO):** A **Workspace
     Coordinator DO** owns workspace metadata, users/tokens, project registry, cross-project
     `relations`, and a compact `issue_index` (id, project, status, category, priority, order,
     assignee, claim summary — ~300 B/issue, >3M issues/GB). **Project Shard DOs** own full issue
     bodies (`description`, `acceptance`, `evidence`, `notes`), `labels`, `sources`, and project
     events. In the default unsharded mode, Coordinator and Shard are the same DO with zero RPC
     hops; sharding activates per project via a routing entry in the Coordinator.
- **Invariants locked in now:** Stable internal IDs for projects and issues (`QUA-130`), strictly
  monotonic `seq` across events, and a `HistoryStore` trait boundary between hot queries and
  historical event/snapshot reads.

### 5. Unified solo + multi git integration

Every git-aware feature works in both local solo mode and remote multiplayer mode through the same
domain rules:

- **Canonical repository identity.** `projects.remote` stores a normalized canonical remote
  identifier (for example `github.com/owner/repo`), derived automatically by the CLI from
  `git remote get-url`. Local-only repositories with no remote fall back to a local path in solo
  mode. Local machine paths never appear as the shared project binding.
- **Claim identity (`HolderKey`).** `claim.worktree` stays as informational metadata shown in the
  UI. Claim ownership matches `(verified_user, harness, session)` for agents, falling back to
  `(verified_user, machine, worktree)` when an agent has no session ID or for humans. In local solo
  mode, `verified_user` defaults to the OS login.
- **Merges and post-merge checks.** Define two transport-agnostic internal inputs:
  - `RepoEvent::Landed { remote, default_branch, commits }` (feeds `app/landings.rs`)
  - `RepoEvent::Checks { remote, commit, state, checks }` (feeds `app/checks.rs`)
  Local solo mode produces these from the existing local git/forge watcher; hosted modes produce
  them from verified forge webhooks (GitHub, GitLab, Forgejo/Gitea, Bitbucket). Each project
  stores its forge kind and webhook secret.
- **`stacked-on` branch ancestry.** When an issue moves to `in-review` (`issue.finish`), the claim
  records the branch's `head_sha` (kept fresh by push webhooks or subsequent calls). On
  `issue.ready`, `issue.list`, and `issue.claim`, the CLI/MCP client — which always runs inside the
  caller's local git worktree — runs `git merge-base --is-ancestor <base_sha> HEAD` locally and
  sends the verified base SHAs. Neither solo nor hosted servers need a local checkout or per-list
  forge API calls.

### 6. Authentication, assignees, CLI routing, and AcidCat WebSockets

- **Verified principals.** Hosted modes never trust self-declared `quadratique-actor` headers for
  user identity:
  - **Web UI:** Cloudflare Access (`Cf-Access-Jwt-Assertion`) for zero-config SSO, or built-in
    forge OAuth (GitHub/GitLab/OIDC).
  - **CLI & MCP:** `quadratique login` (device-code flow) or workspace-scoped personal/agent tokens
    (and Cloudflare Access service tokens when behind Access).
  - The server stamps a verified `user` ID onto `Actor` on every request; `harness`, `host`,
    `hostThread`, `model`, `role`, and `session` stay self-declared agent metadata under that user.
- **User-scoped assignees.** Extend `Assignee` from `Human | Agent { role }` to
  `Human { user: Option<UserId> } | Agent { role }` so work and decisions can be assigned either to
  any human or to a specific collaborator, while keeping lifecycle moves permissive for trusted
  human teammates (§1).
- **CLI/MCP remote targeting.** Keep the local Unix socket as the default for solo projects. Allow
  binding a repository or profile to a remote workspace URL (with credentials stored in the user's
  private config folder, outside the git tree, preserving PRD G6's minimal repo footprint).
- **AcidCat WebSocket event subscriptions (`ACID-109`).** Open HTTP/SSE streams prevent Cloudflare
  Durable Object hibernation and bill wall-clock duration continuously; they also hit HTTP/1.1
  per-origin browser tab limits (`QUA-94`). AcidCat's HTTP surface will add multiplexed WebSocket
  event subscriptions alongside SSE (`ACID-109`) with browser-compatible authentication. Cloudflare
  DOs will use the WebSocket Hibernation API; local and VPS servers benefit from the same
  transport.

## Implementation order and prerequisites

1. **Prerequisites (can run in parallel):**
   - `ACID-109`: WebSocket event subscriptions on AcidCat's HTTP surface across all cores.
   - `QUA-130`: Stable internal IDs for projects and issues (required for clean sharding and key
     renames).
2. **Store migration:** Replace `doltlite` with plain SQLite + append-only `events` + snapshots
   behind `SqlBackend` and `HistoryStore`, with replay-equivalence tests; remove
   `spikes/doltlite-wasm/` and unblock `QUA-47` (Windows).
3. **Core extraction:** Separate Tokio-free/wasm-safe `quadratique-core` from the native runtime
   shell.
4. **Unified git model:** Canonical `projects.remote`, verified-user `HolderKey`, transport-agnostic
   `RepoEvent::Landed` / `RepoEvent::Checks`, client-verified `stacked-on` ancestry.
5. **Multiplayer domain & auth:** Verified `user` on `Actor`, user-scoped `Assignee::Human`,
   auth middleware (CF Access + OAuth + `quadratique login` / tokens), and CLI remote targeting.
6. **Hosted shells:** VPS/Docker HTTPS server mode + Cloudflare Workers/DO deployment template
   (1 DO per workspace, forge webhook endpoints, DO WebSocket Hibernation).
7. **Horizontal sharding (deferred until needed):** Axis 1 (cold history epochs in History DOs / R2)
   first, then Axis 2 (Project Shard DOs).

## Consequences

- **One codebase, one store, three deployment targets.** Solo local, self-hosted VPS/Docker, and
  free-tier Cloudflare Workers/DO all run the same Rust domain, AcidCat catalog, and SQLite schema.
- **No free-tier cliff.** Plain SQLite + event log fits Cloudflare Free's 100k rows/day and 128 MB
  RAM limits comfortably for small teams, WebSocket Hibernation avoids idle DO duration billing,
  and cold history sharding removes the 1 GB per-DO ceiling when workspaces grow.
- **Lean product surface.** Skipping built-in notifications, presence, and RBAC keeps Quadratique
  focused on human-overseen agent coordination while the event log enables arbitrary external
  integrations.
- **Windows unblocked.** Dropping `doltlite` removes the upstream Windows build blocker (`QUA-47`).
