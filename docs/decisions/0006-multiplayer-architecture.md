# 0006. Multiplayer architecture: plain SQLite event log, shared core, and dual hosting

Date: 2026-12-08 (revised after design review)

Status: accepted (`QUA-152`, not yet implemented). Keeps
[0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md) and
[0005](0005-explicit-start-and-a-proxy-origin.md) intact for local solo mode. Amends
[0001](0001-stacked-on.md) (rules 8, 9, and 18 for hosted mode only; solo mode stays intact) and
[0002](0002-claims-of-agents-that-ended.md) (rule 2 `HolderKey` for multi-user/multi-machine claims).
Revises [docs/prd.md](../prd.md) to allow collaboration among trusted teammates, replace `doltlite`
with plain SQLite plus an append-only event log across all modes, and supersede the unfinished
remote-access sketch of PRD M7.

## Context

Quadratique works well for one person overseeing many AI agents on one machine. Four properties tie
today's server to a single machine and a single user:

1. **Storage (`doltlite`).** The server embeds `doltlite` (`apps/quadratique/server/src/store/`).
   `doltlite` gives versioned commits, `dolt_diff_*`, and `dolt_at_*` time-travel queries, but
   blocks Windows (`QUA-47`), bloats without `dolt_gc` (`QUA-125`), and fights serverless hosts.
2. **Local git subprocesses.** Merge detection (`git/watcher.rs`), post-merge CI checks
   (`git/checks.rs`, `git/watcher.rs`), `issue.advance` (`app/advance.rs`), and `stacked-on` branch
   ancestry (`app/ancestry.rs`) all shell out to `git` / `gh` or read files in a local checkout.
   `projects.repository` stores a local filesystem path, and `HolderKey` pairs an actor name with a
   local `worktree` path (`domain/issue.rs`).
3. **Host-local trust.** Commands reach the server over a `0600` Unix socket
   ([0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md)) with self-declared
   `quadratique-actor` headers (`app/caller.rs`).
4. **Single-human domain.** `Assignee` is `Human | Agent { role }` (`domain/issue.rs`) with no
   concept of *which* human.

A spike (`QUA-124`, `spikes/doltlite-wasm/`) tested running `doltlite` as wasm inside a Cloudflare
Durable Object on a custom `sqlite3_vfs` backed by DO SQLite (`vfs_blocks`, 16 KiB). Measured
locally against `wrangler dev` (50 writes) and against a real store of 537 issues and 2,330 commits
(`QUA-125`), alongside Cloudflare's published Durable Object SQLite limits:

| Measure | `doltlite` wasm VFS | DO-tuned SQLite event log | Cloudflare DO SQLite limit |
| --- | --- | --- | --- |
| Wasm bundle | 3.43 MB (1.31 MB gzip) | Small (Rust core only) | 64 MiB uncompressed |
| Local work per write | ~12 ms | ~1.5 ms (action insert baseline) | 10 ms Worker CPU / 30 s DO CPU |
| DO rows written / mutation | **19.3 rows** (~5,200/day) | **~3–5 rows** (~20k–33k/day) | **100,000 rows/day** Free (hard cap) |
| DO rows read / live event | N/A | **0 SQL reads** (precomputed payload + warm cache) | **50,000,000 rows/day** Free |
| Storage per issue | ~82 KB post-`dolt_gc` | ~5–15 KB (excl. pruned epochs) | 5 GB total Free / 10 GB/DO Paid |
| Isolate memory | Whole store in RAM (44 MB post-GC) | Warm active-graph cache only | 128 MB per isolate |

Running `dolt_gc` inside a Durable Object would rewrite the entire store file and burn thousands of
billed row writes per compaction. Meanwhile, `apps/quadratique/server/src/` uses **none** of Dolt's
branching, merging, or remote features — only `dolt_commit`, `dolt_status`, `dolt_gc`, `dolt_log`,
`dolt_diff_*`, and `dolt_at_*` — and every mutation already passes through ~25 write methods on `Tx`
(`server/src/store/tx.rs`, `store/saved_views.rs`, `store/git.rs`).

We want Quadratique to support small teams of trusted collaborators overseeing their agents, with
**both** a free-tier Cloudflare Workers/DO self-hosting story (for easy OSS adoption) and a
single-binary VPS/Docker self-hosting story, without maintaining two divergent backends.

## Decisions

### 1. Trusted-collaborator model, single authority, and typed automation stream

- **Server as single authority.** For a shared workspace, the hosted server is the sole writer:
  claims are first-come first-served, issue numbers are server-assigned, and history is ordered by
  the server. Local solo mode remains a separate local store; there is no offline multi-master sync.
- **Trusted teammates, not enterprise RBAC.** Multiplayer targets collaborators working together in
  the same team or company, overseeing agents that do most of the implementation work. Keep
  `is_human()` permissive: any authenticated human member can release a stuck claim, update an
  issue, or resolve a decision.
- **No baked-in communication features.** Notifications, mentions, online presence, and
  private-vs-shared saved-view permissions remain non-goals.
- **Public automation contract = AcidCat `issue.changed`, not internal patches.** External scripts
  and bots subscribe to the AcidCat-versioned `issue.changed` event stream (and `history.query`).
  Internal storage patches (`events.patch`) stay private to the store so schema migrations never
  break external consumers.

### 2. Replace `doltlite` with DO-efficient plain SQLite + append-only event log

Local mode, VPS/Docker mode, and Cloudflare Durable Objects all run **one** storage engine: plain
SQLite storing materialized current-state tables plus a typed append-only `events` log, written
atomically in one SQLite transaction per capability call.

#### 2.1 Removing `asOf` from internal hot paths (zero user-facing feature loss)

Today the server uses `dolt_at_*` on three hot paths (`changed.rs:229-245`, `changed.rs:142`,
`app/mod.rs:162`, `lifecycle.rs:425`, `views.rs:238`), and `View::table()` routes 25 SQL queries
through `dolt_at_<table>` (`view.rs:84-89`). Inside a Durable Object there is no `ATTACH` or second
in-memory SQLite database. Before swapping engines, remove internal `asOf` reads:

1. **Write responses** (`app/mod.rs`, `lifecycle.rs`, `views.rs`): build the returned summary from
   inside the write transaction instead of opening a second `AsOf::Commit(hash)` reader afterwards.
2. **Live `issue.changed` stream and cursor resume** (`app/changed.rs`): compute each mutation's
   changed issue summaries and field list **once** inside the write transaction, store the typed
   `issue.changed` payload alongside the event row, and broadcast it directly. Subscribers never
   re-read the whole board twice (`computed()` at `N-1` and `N`), and cursor resume streams stored
   `issue.changed` payloads for `seq > cursor_seq`.
3. **True user-facing `--asOf` (G4 preserved everywhere, including DOs):** User/agent `--asOf`
   queries (`issue.list --asOf`, `issue.get --asOf`, `project.list --asOf`, History UI) run through
   an **in-memory Rust `BoardSnapshot` replay engine**: load the nearest compressed snapshot at
   `seq <= target_seq`, apply `events.patch` rows in `(snapshot.seq, target_seq]` in Rust, and
   evaluate filters, sorting, and `domain::readiness` over that `BoardSnapshot`. This requires zero
   DO row writes, zero second SQLite database, zero SQLite-wasm bundle, and doubles as the replay
   engine for integrity tests.

#### 2.2 Schema & metering efficiency for Durable Objects

Cloudflare meters **every modified B-tree index as an additional row written** and enforces an
**8 MB max BLOB/row**, **100 max bound parameters per query**, **100 KB max SQL statement**, and
**50-byte max `LIKE`/`GLOB` pattern**. The SQLite schema is designed around those limits:

- **Versioned current-state tables:** `projects`, `statuses`, `issues`, `notes`, `relations`,
  `sources`, `imported_links`, `imported_relations`, `git_landings`, `held_merges`, `saved_views`,
  `users`.
  - **Materialize hot historical lookups as current-state columns:** `issues.last_claim_branch`,
    `issues.last_landing_seq`, and `projects.bound_since` replace arbitrary-age history scans
    (`history.rs:525-609`), keeping hot queries out of cold history epochs.
  - **Cut write amplification:** Use `WITHOUT ROWID` on `TEXT`/compound-PK tables (`projects`,
    `statuses`, `relations`, `imported_links`, `imported_relations`, `event_subjects`). Store an
    issue's `labels` as a JSON array column on `issues` instead of a separate join table + secondary
    index. Keep secondary indexes minimal (only PK + `UNIQUE(project_id, number)` on `issues`).
- **Append-only `events` log (versioned mutations only):**
  - `events (seq INTEGER PRIMARY KEY, commit_id TEXT NOT NULL, schema_version INTEGER NOT NULL, at TEXT NOT NULL, author TEXT NOT NULL, operation TEXT NOT NULL, reason TEXT, branch TEXT, worktree TEXT, patch TEXT NOT NULL, changed_payload TEXT NOT NULL)`.
  - **Index-free `commit_id` lookup:** `commit_id` is 16 lowercase hex chars formatted as
    `<8-hex-seq><8-hex-nonce>` (preserving the 7–64 lowercase hex format expected by `as_of()` in
    `issues.rs:32` and `view.rs:604`, and stream cursors). Looking up by `commit_id` decodes `seq`
    from the prefix, performs a 1-row primary-key lookup, and verifies exact equality — **saving 1
    billed index write on every commit**.
  - `event_subjects (issue_id INTEGER NOT NULL, seq INTEGER NOT NULL, project_id INTEGER NOT NULL, PRIMARY KEY (issue_id, seq)) WITHOUT ROWID`
    supports per-issue history in 1 row write per affected issue (project/board history filters
    `events` directly by `seq DESC`).
  - Typical single-issue mutations (`claim`, `update`, `finish`) write **~3–5 billed DO rows**
    instead of 19.3 (`doltlite`) or 10–15 (naive indexed SQLite).
- **Warm DO read cache:** Keep an in-memory `ReadinessGraph` cache (active projects, open issues,
  open relations) inside the warm DO, hydrated once on cold start from open issues and updated
  incrementally inside each write transaction. Combined with precomputed `changed_payload`, routine
  `issue.ready` checks and live broadcasts incur **0 full-board SQL reads**.
- **Chunked snapshots:** `snapshot_chunks (seq INTEGER NOT NULL, idx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (seq, idx)) WITHOUT ROWID`
  stores zstd-compressed `BoardSnapshot`s in 1 MiB chunks (well under DO's 8 MB BLOB cap), written
  every N commits (e.g. 500) and at cold-epoch boundaries.
- **Unversioned operational tables:** `meta` (1-row `key`/`value` `WITHOUT ROWID`, holding
  `schema_version` instead of relying on `PRAGMA user_version` in DOs), `git_watch`, `git_upstream`,
  `git_work`, `claim_starts`, `webhook_deliveries`, `tokens`, `oauth_sessions`. Polling ticks and
  webhook receipts never append to `events`.
- **Batching bound parameters:** Queries with variable `IN (...)` lists chunk at ≤90 parameters to
  stay under DO's 100-parameter limit.
- **Monotonic `Clock` invariant:** Keep `Clock` (`store/clock.rs`) strictly increasing across every
  commit, because `Date.now()` in Workers does not advance during synchronous execution and
  `changed.rs:162` orders events by `at`.

#### 2.3 Backend trait & DO atomicity invariant

- **Synchronous `SqlBackend` trait:** Exposes `exec`, `query`, and `transaction`.
  - Native (local + VPS): `rusqlite` (`BEGIN IMMEDIATE` ... `COMMIT`).
  - Cloudflare DO: DO `sql.exec()` rejects raw `BEGIN`/`SAVEPOINT`, and `workers-rs` 0.9.0 exposes
    only async `Storage::transaction`, so the DO backend wraps JS `ctx.storage.transactionSync(cb)`
    via a thin `wasm-bindgen` binding.
- **Atomicity invariant:** A Durable Object only serializes between `await`s. Every capability's
  read-decide-write MUST run inside one synchronous `SqlBackend::transaction` closure with zero
  `await`s. Any async I/O (such as forge API calls in hosted mode) runs *outside* the transaction,
  and the transaction re-checks `revision` / current state before committing.

#### 2.4 Reconciling schema migrations with the immutable event log (`AGENTS.md` amendment)

- **Current-state tables** continue to obey `AGENTS.md` strictly: every code rename renames the
  current-state table/column in a schema migration — live tables never retain old names.
- **Event patches are versioned:** Every `events` row stores `schema_version`. When a schema
  migration runs, it writes a `schema.migrated` marker event at that `seq` and registers a pure
  in-memory `upcast_patch(from_version, patch)` function used only by the `BoardSnapshot` replay
  engine and `history.query` reader. Sealed cold epochs remain immutable; live tables stay clean.
  This is an explicit, narrow amendment to `AGENTS.md`'s store-rename rule for append-only history.
- **Segmented replay integrity:** In CI, a property test replays `0..=HEAD` across migrations into
  `BoardSnapshot` and asserts full equality with live current-state tables. In production (including
  after Axis 1 prunes older epochs), `quadratique store verify` and epoch sealing verify that
  replaying `(last_snapshot_seq..=HEAD)` matches live current-state tables.

#### 2.5 Migrating existing `doltlite` stores & solo-to-hosted transfer (breaking cutover)

A `doltlite` file uses Dolt's chunk-store binary format, which plain SQLite cannot open. Rather than
linking `doltlite` into the SQLite binary (which would keep its C build and Windows blocker), we use
one clean breaking cutover powered by a portable export/import format that also serves solo-to-hosted
migration (PRD G8):

1. **Last `doltlite` release** ships `quadratique store export <path.jsonl>`, which reads the
   `doltlite` database (`dolt_log`, `dolt_diff_*`, current tables) and writes a portable JSONL
   bundle containing current state plus full commit history (`commit_id`, `at`, `author`,
   `operation`, `reason`, patches).
2. **First SQLite release** (breaking bump) removes `doltlite` and `spikes/doltlite-wasm/`, and
   ships `quadratique store import <path.jsonl>` to create a new SQLite store preserving all issues,
   IDs, history, and `--asOf` state.
3. **`program.upgrade` & startup guard:** Plain SQLite files start with the 16-byte header
   `"SQLite format 3\0"`. When `program.upgrade` or the SQLite server sees an existing non-SQLite
   (`doltlite`) store file, it refuses with a clear, agent-executable two-step command sequence
   (export with the previous binary, upgrade, import). Once past that cutover, `AGENTS.md`'s "No
   code for earlier releases" holds normally for all SQLite schema versions.

### 3. Shared core and three thin runtime shells

Invert `app/`'s dependencies on `crate::git`, `tokio::sync::broadcast`, and `spawn_blocking` behind
narrow traits (and verify `jsonschema` builds cleanly on `wasm32-unknown-unknown`, or swap to a
wasm-safe validator) so all three deployment modes run the same `quadratique-core`:

| Shell | SQLite backend | Transport & Auth | Git & CI signals |
| --- | --- | --- | --- |
| **Local solo daemon** | `rusqlite` (local file) | Unix socket + local TCP UI ([0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md), [0005](0005-explicit-start-and-a-proxy-origin.md)) | Existing local git/forge poller (unchanged) |
| **VPS / Docker server** | `rusqlite` (disk volume) | HTTPS + CF Access or forge OAuth + CLI tokens; AcidCat WS & SSE | Forge webhooks + forge API |
| **Cloudflare Worker + DO** | DO native `SqlStorage` (`transactionSync`) | Worker edge + CF Access or forge OAuth + CLI tokens; AcidCat WebSocket Hibernation | Forge webhooks + forge API |

### 4. Durable Object topology and cold-history sharding (no Project Shard DOs)

- **One Durable Object per workspace.** Quadratique's readiness graph, `/all`, `/now`,
  `issue.list --claim mine`, `saved_views`, `Subject::Board` history, and unique project keys
  (`QUA-130`) are workspace-wide. Keeping one workspace in one DO preserves single-transaction
  atomicity and zero-hop queries.
- **No Project Shard DOs.** Sharding live issues across Project DOs would still funnel global `seq`
  through one Coordinator, break single-transaction atomicity on cross-project claims, and force
  fan-out reads on `issue.list` (which returns `description`/`acceptance`/`evidence`). We drop it.
- **Single sharding axis — Cold History Epochs (designed now, built when needed):**
  - Materializing `last_claim_branch`, `last_landing_seq`, and `projects.bound_since` (§2.2) ensures
    no hot query reads arbitrary-age events.
  - Once `events` exceeds a size/count watermark, the Workspace DO writes an immutable epoch
    `[seq_a..seq_b]` plus its boundary `BoardSnapshot` to **R2** (10 GB free, zero DO row-write
    billing on cold reads) or a cold `HistoryDO`, then prunes the sealed rows from hot SQLite.
  - Deep `history.query`, `--asOf`, and stream resume read transparently through a `HistoryStore`
    trait (or signal `truncated: true` if a cursor predates retained hot events and cold replay is
    skipped). Note that pruning rows counts toward DO row writes, so sealing runs in bounded batches.
  - **Scale ceiling:** One Workspace DO + cold R2 epochs comfortably supports hundreds of thousands of
    issues on Free (5 GB DO pool + 10 GB R2) and 1M+ on Paid (10 GB DO + R2). Workspaces that ever
    exceed one DO's throughput move to the **VPS/Docker shell** using `store export` / `store import`.
- **Invariants locked in now:** Stable internal IDs (`QUA-130`), strictly monotonic `seq`,
  materialized hot columns (§2.2), and the `HistoryStore` trait.

### 5. Git integration: keep solo intact, add forge-backed hosted mode

Forcing solo mode onto webhook-style recorded SHAs would regress local multi-worktree refs and
contradict [0001](0001-stacked-on.md). Instead, keep solo's local git implementation intact and
define a clean hosted forge adapter over shared domain transitions:

- **Canonical repository identity (`projects.remote`):** Derive from the **default branch's tracked
  remote** (reusing `server/src/git/remote.rs`, not hardcoded `origin`, so fork workflows match
  upstream). Normalize SSH/HTTPS, `.git` suffix, case-insensitive forge hosts, and git `insteadOf`
  rewrites (via `git remote get-url`). Local-only repos with no remote fall back to a local path in
  solo mode. Existing local solo bindings migrate via a CLI rebind step (SQL cannot compute git
  remotes).
- **Claim identity (`HolderKey`, amending [0002](0002-claims-of-agents-that-ended.md) rule 2):**
  `claim.worktree` stays as informational UI metadata. Each client machine generates one stable
  `machine` ID stored in the user's private Quadratique config folder (distinct from `Actor.host`,
  which names T3 Code). Claim ownership matches `(verified_user, harness, session)` for agents,
  falling back to `(verified_user, machine, worktree)` when an agent has no session ID or for
  humans. In local solo mode, `verified_user` defaults to the OS login.
- **Solo mode (unchanged):** Keeps local `git/watcher.rs`, `git/checks.rs` (including `QUA-151`'s
  local `.github/workflows` check), `app/advance.rs`, and `app/ancestry.rs` (ADR 0001 intact).
- **Hosted mode (Forge App / token: Webhooks + Forge API):**
  - Webhooks alone cannot check `tip_at_start` reachability (0001 rule 18), detect repos with no
    push workflows (`QUA-151`), or compute `issue.advance` ancestry. Hosted mode therefore pairs
    **forge webhooks** (push, PR merged, check_suite/workflow_run/status) with **forge API reads**
    (a GitHub App installation token for GitHub; project/group API tokens for GitLab, Forgejo/Gitea,
    and Bitbucket).
  - **Landings (amending 0001 rule 18 for hosted mode):** On `claim`, the CLI records `tip_at_start`
    (its current `HEAD` SHA). On a PR-merged or default-branch `push` webhook, the hosted adapter
    matches `Refs:` trailers and PR head branch names, using the forge compare API to confirm
    `tip_at_start` reachability when available (or PR-merge branch attribution where a forge lacks
    compare), then feeds `app/landings.rs`.
  - **Post-merge checks (`QUA-151`):** On landing, check workflow files at the landing commit via
    the forge tree/contents API (cached by tree SHA) so repos without push workflows advance
    immediately instead of waiting forever; otherwise advance on `check_suite` / `workflow_run`
    webhooks (feeding `app/checks.rs`).
  - **`issue.advance`:** Uses the forge compare API in hosted mode to find commits reachable from
    the target SHA.
  - **`stacked-on` ancestry (amending 0001 rules 8–9 for hosted mode):** Hosted servers have no
    local checkout. On `issue.ready`, `issue.list`, and `issue.get`, the CLI checks local ancestry
    against fetched remote tracking refs (`refs/remotes/<tracked>/<base>`) and fails closed when
    absent or when the caller has no local worktree (WebMCP / cloud agents). On `issue.claim`, the
    hosted server additionally verifies via the forge compare API that the caller's pushed branch
    descends from each `in-review` base's current pushed tip before committing the claim inside the
    transaction.

### 6. Authentication, assignees, CLI targeting, and AcidCat WebSockets

- **Verified user principal + intentionally self-declared `ActorKind`:**
  - Every hosted request authenticates a verified **`user_id`** (or workspace automation token) and
    stamps it onto `Actor`.
  - `ActorKind` (`human` vs `agent`) and agent metadata (`harness`, `host`, `hostThread`, `model`,
    `role`, `session`) remain **intentionally self-declared** under that verified user: local agents
    use their human's `quadratique login` credential and act under that human's responsibility, and
    the `HumanOnly` gate stays an advisory safety rail against accidental agent moves (not a
    hostile security boundary).
- **Hosted auth & security contract:**
  - **Cloudflare Access:** Validate `Cf-Access-Jwt-Assertion` signature against the team's JWKS
    certs, verify `aud` and `exp`, and set `workers_dev = false` so `*.workers.dev` cannot bypass
    Access. Membership is just-in-time from the Access policy (first user is admin).
  - **Built-in Forge OAuth:** Restrict login to an admin-configured allowlist (org/repo
    collaborators or invited users). Store hashed browser sessions in unversioned `oauth_sessions`
    with explicit `session.list` / `session.revoke` capabilities; revoking a session or token
    immediately closes all open WebSocket streams bound to it (matching ADR 0004's sign-out rule).
  - **CLI & MCP:** `quadratique login` (device-code flow) or personal/workspace tokens (plus CF
    Access service tokens when behind Access). Any member manages their own tokens; workspace-level
    forge credentials and allowlists require admin.
  - **Browser WebSockets:** Enforce exact `Origin` validation on upgrade (preventing cross-site
    WebSocket hijacking) and authenticate via either an `HttpOnly; SameSite=Lax; Secure` session
    cookie or a short-lived single-use ticket minted over authenticated HTTPS (`POST /auth/ws-ticket`),
    aligned with `ACID-109`.
  - **Forge webhooks:** Exempt `/webhooks/<forge>` from user auth / CF Access; verify each forge's
    HMAC signature in constant time and deduplicate `delivery_id` in unversioned
    `webhook_deliveries` for replay protection.
- **User-scoped assignees:** Extend `Assignee` to `Human { user: Option<UserId> } | Agent { role }`
  so issues and decisions route to any human or a specific teammate, while keeping lifecycle moves
  permissive for trusted human teammates (§1).
- **CLI/MCP remote targeting (preserving PRD G6):** Local Unix socket remains the default for solo
  projects. Remote workspace URLs, credentials, machine ID, and repo→workspace bindings live in the
  user's private config folder (`~/.config/quadratique/`), never in a committed repository file
  (keeping PRD G6's minimal repo footprint: only the skill and one line in `AGENTS.md`). Running
  `quadratique init` while logged into a hosted workspace automatically matches an already-bound
  project by its canonical remote.
- **AcidCat WebSocket event subscriptions (`ACID-109`):** Long-lived SSE streams keep Cloudflare DO
  wall-clock duration billing active and hit HTTP/1.1 per-origin browser tab limits (`QUA-94`).
  AcidCat's HTTP surface adds multiplexed WebSocket event subscriptions alongside SSE (`ACID-109`).
  Cloudflare DOs use the WebSocket Hibernation API; local and VPS servers share the same protocol.

## Implementation order and prerequisites

1. **Prerequisites (in parallel):**
   - `ACID-109`: WebSocket event subscriptions on AcidCat's HTTP surface across all cores.
   - `QUA-130`: Stable internal IDs for projects and issues.
   - **Pre-migration hot-path cleanup (on current `doltlite`):** Remove internal `asOf` reads from
     write responses and `changed.rs` (§2.1), and materialize `last_claim_branch`,
     `last_landing_seq`, and `projects.bound_since` (§2.2).
2. **Export + SQLite store cutover:** Ship `store export` in the final `doltlite` release; then
   replace `doltlite` with the DO-tuned plain SQLite + `events` + `BoardSnapshot` store behind
   `SqlBackend` and `HistoryStore`, add `store import` and the `program.upgrade` cutover guard, and
   remove `spikes/doltlite-wasm/`. Removes the upstream storage blocker for Windows (`QUA-47`;
   Windows named-pipe/home policy in `QUA-61` remains separate).
3. **Core extraction:** Invert `app/`'s dependencies on `crate::git`, `tokio`, and `spawn_blocking`
   into `quadratique-core` and confirm `wasm32-unknown-unknown` builds cleanly.
4. **Multiplayer domain, auth & CLI targeting:** Verified `user_id` on `Actor`, user-scoped
   `Assignee::Human`, `machine` ID + updated `HolderKey`, canonical `projects.remote`, auth layers
   (CF Access, OAuth + `oauth_sessions`, `quadratique login`/tokens), and CLI remote targeting.
5. **Hosted forge integration & runtime shells:** Forge App/token webhook + API adapter
   (landings, checks/`QUA-151`, `issue.advance`, hosted `stacked-on`), VPS/Docker HTTPS shell, and
   Cloudflare Worker + Durable Object deployment template (1 DO per workspace, `transactionSync`,
   DO WebSocket Hibernation).
6. **Cold history epochs (deferred until needed):** Seal old `events` + boundary snapshot to R2 (or
   cold `HistoryDO`) behind `HistoryStore`.

## Consequences

- **One codebase, one SQLite store, three deployment targets:** Solo local, VPS/Docker, and
  free-tier Cloudflare Workers/DO share the same Rust core, AcidCat catalog, and SQLite schema.
- **No free-tier cliff and no user-facing feature loss:** Precomputed `issue.changed` payloads, a
  warm DO `ReadinessGraph` cache, minimal indexes (`WITHOUT ROWID`, index-free `commit_id`), DO
  WebSocket Hibernation, and cold R2 history epochs fit Cloudflare Free cleanly while keeping full
  G4 history and `--asOf` via in-memory `BoardSnapshot` replay.
- **Solo mode stays uncompromised:** Local git watching and local-ref `stacked-on` remain intact,
  while hosted mode uses proper forge webhooks + API reads.
- **Lean product surface:** Trusted-collaborator semantics and an AcidCat-typed `issue.changed`
  stream avoid notification/RBAC bloat while enabling external automation.
- **One explicit breaking cutover:** Moving off `doltlite` requires a one-time `store export` →
  upgrade → `store import` step (which agents can run automatically and which also powers
  solo-to-hosted workspace migration) and clears the upstream storage blocker for Windows (`QUA-47`).
