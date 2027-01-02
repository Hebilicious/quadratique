# 0006. Multiplayer architecture: plain SQLite event log, shared core, and dual hosting

Date: 2026-12-08 (revised after Round 1 and Round 2 design reviews)

Status: accepted (`QUA-152`, not yet implemented). Keeps
[0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md) and
[0005](0005-explicit-start-and-a-proxy-origin.md) intact for local solo mode. Amends
[0001](0001-stacked-on.md) (rules 8, 9, and 18 for hosted mode only; solo mode stays intact),
[0002](0002-claims-of-agents-that-ended.md) (rule 2 `HolderKey` for multi-user/multi-machine
claims), and [AGENTS.md](../../AGENTS.md) ("No code for earlier releases" for event-log upcasting,
portable `store export`/`import`, and the one-time `doltlite` cutover). Revises
[docs/prd.md](../prd.md) to allow collaboration among trusted teammates, replace `doltlite` with
plain SQLite plus an append-only event log across all modes, and supersede the unfinished
remote-access sketch of PRD M7.

## Context

Quadratique works well for one person overseeing many AI agents on one machine. Four properties tie
today's server to a single machine and a single user:

1. **Storage (`doltlite`).** The server embeds `doltlite` (`apps/quadratique/server/src/store/`).
   `doltlite` gives versioned commits, `dolt_diff_*`, and `dolt_at_*` time-travel queries, but
   blocks Windows (`QUA-47`), bloats without `dolt_gc` (`QUA-125`), and fights serverless hosts.
2. **Local git subprocesses.** Merge detection (`git/watcher.rs`), post-merge CI checks
   (`git/checks.rs`, `git/watcher.rs`), `issue.advance` (`app/advance.rs`), `issue.get` work links
   (`app/issues.rs`), and `stacked-on` branch ancestry (`app/ancestry.rs`) shell out to `git` / `gh`
   or read files in a local checkout. `projects.repository` stores a local filesystem path, and
   `HolderKey` pairs an actor name with a local `worktree` path (`domain/issue.rs`).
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
| DO rows written / mutation | **19.3 rows** (~5,200/day) | **~4–6 rows** (~16k–25k/day) | **100,000 rows/day** Free (hard cap) |
| DO rows read / live event | N/A | **0 SQL reads** (in-memory projection + warm graph) | **5,000,000 rows/day** Free |
| Storage per issue | ~82 KB post-`dolt_gc` | ~5–15 KB (excl. pruned epochs) | **1 GB/DO** Free (5 GB/acct), **10 GB/DO** Paid |
| Isolate memory | Whole store in RAM (44 MB post-GC) | Slim graph + summary snapshots | 128 MB per isolate |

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
- **No baked-in communication features.** Chat, mentions, online presence, and private-vs-shared
  saved-view permissions remain non-goals. Hosted workspaces support opt-in, admin-managed
  outgoing webhook notifications (`notification.*`) for high-signal events while remaining quiet
  by default.
- **Public automation contract = AcidCat `issue.changed` + `history.query`, not internal patches.**
  External scripts and bots subscribe to the AcidCat-versioned `issue.changed` event stream and
  query `history.query`. Internal storage patches (`events.patch`) stay private to the store so
  schema migrations never break external consumers.

### 2. Replace `doltlite` with DO-efficient plain SQLite + append-only event log

Local mode, VPS/Docker mode, and Cloudflare Durable Objects all run **one** storage engine: plain
SQLite storing materialized current-state tables plus a typed append-only `events` log, written
atomically in one SQLite transaction per capability call.

#### 2.1 Removing `asOf` from internal hot paths (zero user-facing feature loss)

Today the server uses `dolt_at_*` across internal paths — write answer readbacks (`app/mod.rs:162`,
`lifecycle.rs:425`), the `issue.changed` live stream and cursor resume (`changed.rs:142`,
`changed.rs:229-245`), and the `view.changed` live stream (`views.rs:238`) — and `View::table()`
routes 25 SQL queries through `dolt_at_<table>` (`view.rs:84-89`). In addition, the live Web UI
passes `{ asOf: head.commit }` 4+ times on every tab load for pagination consistency
(`board.machine.ts:98`, `board.machine.ts:140-148`). Inside a Durable Object there is no `ATTACH`
or second in-memory SQLite database. Before swapping engines:

1. **Write responses** (`app/mod.rs`, `lifecycle.rs`): build the returned summary from inside the
   write transaction instead of opening a second `AsOf::Commit(hash)` reader afterwards.
2. **Caller-neutral `changed_delta` for `issue.changed` and `view.changed`** (`app/changed.rs`,
   `app/views.rs`):
   - `IssueSummary.ready`, `notReady` (`mine` vs `claimed`, `assigned`), `blockedBy`, and
     `ChangedIssue.fields` depend on the subscribing `Caller` (`domain/readiness.rs:41-82`), and
     the web UI overwrites `context.issues[id]` directly (`board.machine.ts:276-283`). Storing a
     single caller-rendered payload would stamp the writer's readiness onto other subscribers.
   - Instead, each write transaction computes and stores a **caller-neutral `changed_delta`**: the
     affected `IssueRecord`s / stored summary data, stored field changes, and pre/post wait-graph
     deltas (or the full `SavedViews` list on `view.*` commits).
   - On live broadcast, each subscriber projects `(ready, notReady, blockedBy, fields)` in memory
     against the warm `ReadinessGraph` (**0 SQL reads** per broadcast).
   - On cursor resume (`seq > cursor_seq`), the follower replays stored `changed_delta` rows in
     memory against the reconstructed `ReadinessGraph` from `cursor_seq` (or emits `truncated: true`
     if the cursor predates retained hot events).
3. **True user-facing `--asOf` (G4 preserved everywhere, including DOs):**
   - **Live `head` fast path:** When `target_seq == head_seq`, read directly from live SQLite tables
     with zero snapshot decompression. When `head_seq - target_seq` is small (e.g. ≤16 commits, such
     as a commit landing mid-pagination on the Web UI), reverse-apply those few patches in memory
     against live SQLite.
   - **Slim `BoardSnapshot` replay for historical `--asOf`:** `issue.list --asOf` and the History UI
     load the nearest compressed `BoardSnapshot` at `seq <= target_seq`, apply `events.patch` rows
     in `(snapshot.seq, target_seq]` in Rust, and evaluate filters, sorting, and `domain::readiness`
     in memory. `BoardSnapshot` holds **structure and summaries only** (projects, workflows, issue
     summaries without long bodies/notes, relations, materialized columns — ~250 B/issue, ~25 MB at
     100k issues, safely inside the 128 MB DO isolate).
   - **Per-issue body replay for `issue.get --asOf`:** Full bodies (`description`, `acceptance`,
     `evidence`, `notes`, `imported_links`, `git_landings`) are reconstructed on demand for the
     requested issue by replaying only that issue's rows via `event_subjects (issue_id, seq)`.

#### 2.2 Schema & metering efficiency for Durable Objects

Cloudflare meters **every modified B-tree index as an additional row written** (unchanged indexed
columns add **0** writes on `UPDATE`) and enforces **5M rows read/day** Free, **100k rows
written/day** Free, **1 GB/DO** Free (5 GB/account), **8 MB max BLOB/row**, **100 max bound
parameters per query**, **100 KB max SQL statement**, and **50-byte max `LIKE`/`GLOB` pattern**.
The SQLite schema balances write cost against the 5M/day read cap:

- **Versioned current-state tables:** `projects`, `statuses`, `issues`, `notes`, `relations`,
  `sources`, `imported_links`, `imported_relations`, `git_landings`, `held_merges`, `saved_views`,
  `users`.
  - **Materialize hot historical lookups as current-state columns:** `issues.last_claim_branch`,
    `issues.last_claim_seq`, `issues.last_landing_seq`, and `projects.bound_since` replace
    arbitrary-age history scans (`history.rs:134-218`, `app/issues.rs:303-322`), keeping hot queries
    out of cold history epochs.
  - **Smart indexing (avoid read cliffs without inflating routine writes):**
    - Use `WITHOUT ROWID` on `TEXT`/compound-PK tables (`projects`, `statuses`, `relations`,
      `imported_links`, `imported_relations`, `event_subjects`, `event_project_subjects`).
    - Store an issue's `labels` as a JSON array column on `issues` (eliminates the join table +
      index).
    - **Keep** `issues_by_order (sort_order, project_id, number)`, partial
      `issues_by_parent (parent) WHERE parent IS NOT NULL`, partial
      `UNIQUE (client_key) WHERE client_key IS NOT NULL`, and `relations_by_target (target)`: they
      add **0 billed writes** to `claim`, `release`, `finish`, `add_note`, and status/body updates,
      while preventing 50k-row table scans on `issue.list`, `issue.get`, and `issue.create --key`.
- **Append-only `events` log (versioned mutations only):**
  - `events (seq INTEGER PRIMARY KEY, commit_id TEXT NOT NULL, schema_version INTEGER NOT NULL, at TEXT NOT NULL, author TEXT NOT NULL, operation TEXT NOT NULL, reason TEXT, branch TEXT, worktree TEXT, patch TEXT NOT NULL, changed_delta TEXT NOT NULL)`, where `patch` stores reversible `{before, after}` field/row deltas (supporting both forward snapshot replay and short reverse-patch `--asOf` deltas).
  - **Index-free `commit_id` with unique 7-char prefixes:** New commits format `commit_id` as 16
    lowercase hex chars: `<7-hex-permute28(seq)><9-hex-nonce>`, using a fixed bijective 28-bit
    permutation on `seq` (covering $2^{28} \approx 268\text{M}$ commits). Every commit has a
    distinct, non-sequential 7-char display prefix (`moment-banner.vue:25`, `as_of.rs:42`), and
    `AsOf::Commit(prefix)` (7–64 hex chars, `view.rs:604-621`) inverts the first 7 hex digits to
    `seq`, does a 1-row PK lookup, and checks `commit_id.starts_with(prefix)` — **0 secondary index
    writes per commit**. Imported `doltlite` hashes live in a static, read-only
    `imported_commits (commit_id TEXT PRIMARY KEY, seq INTEGER NOT NULL) WITHOUT ROWID` populated
    once during `store import` (consulted on fallback, **0 ongoing writes**).
  - **Per-issue and per-project history indexes:**
    - `event_subjects (issue_id INTEGER NOT NULL, seq INTEGER NOT NULL, PRIMARY KEY (issue_id, seq)) WITHOUT ROWID`
    - `event_project_subjects (project_id INTEGER NOT NULL, seq INTEGER NOT NULL, PRIMARY KEY (project_id, seq)) WITHOUT ROWID`
    Non-project commits (`view.*`, `schema.migrated`) write no row in `event_project_subjects` and
    are skipped by `history.query` (`Change.project` stays non-null).
  - **Time lookup without full scan:** `AsOf::Time(t)` binary-searches `events.seq` (~16 PK reads,
    leveraging strictly monotonic `at`) rather than scanning `WHERE at <= ?`.
  - Typical single-issue mutations (`claim`, `update`, `finish`) write **~4–6 billed DO rows**
    (~16k–25k mutations/day on Free's 100k limit).
- **Warm DO `ReadinessGraph` cache (rollback-safe, resolved-aware):**
  - Hydrate compact `(issue_id, project_id, parent_id, status, category, claim_branch)` nodes plus
    `relations` and `projects` (~3 MB at 100k issues with integer IDs from `QUA-130`) on cold start.
    Keeping resolved nodes (or resolved nodes incident to any active `parent`/`blocks`/`stacked-on`
    edge) preserves `Canceled` vs `Completed` stacked bases (ADR 0001 Rule 3), `AncestorBlocker`
    walks (`waits.rs:88-95`), `WaitGraph::find_cycle()`, and reopenings.
  - **Rollback safety:** `Tx` stages graph deltas in memory and applies them to `ReadinessGraph`
    **only after `SqlBackend::transaction` commits** (invalidating/rehydrating on panic or error).
- **Versioned, chunked snapshots (pure-Rust compression + retention):**
  - `snapshots (seq INTEGER PRIMARY KEY, schema_version INTEGER NOT NULL, chunk_count INTEGER NOT NULL)`
    and `snapshot_chunks (seq INTEGER NOT NULL, idx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (seq, idx)) WITHOUT ROWID`
    store pure-Rust compressed (`flate2` with `rust_backend`, already in `apps/quadratique/Cargo.toml`, or
    `lz4_flex` — never C `zstd-sys`) slim `BoardSnapshot`s in 1 MiB chunks (well under DO's 8 MB
    BLOB cap), written every N commits (e.g. 500), at every schema migration, and at cold-epoch
    boundaries.
  - **Retention:** Retain only the latest 2–4 hot snapshots in DO SQLite (pruning superseded hot
    snapshots in small batches) plus immutable epoch boundary snapshots in R2.
- **Unversioned operational tables:** `meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID`
  (stores `schema_version` cleanly across native and DO without relying on `PRAGMA user_version`),
  `git_watch`, `git_upstream`, `git_work`, `claim_starts`, `webhook_deliveries`, `tokens`,
  `oauth_sessions`. Polling ticks and webhook receipts never append to `events`.
- **Batching bound parameters:** Queries with variable `IN (...)` lists chunk at ≤90 parameters to
  stay under DO's 100-parameter limit.
- **Monotonic `Clock` invariant:** Keep `Clock` (`store/clock.rs`) strictly increasing across every
  commit, because `Date.now()` in Workers does not advance during synchronous execution and
  `changed.rs:162` orders events by `at`.

#### 2.3 Backend traits & DO atomicity invariant

- **Synchronous `SqlBackend` trait** (`exec`, `query`, `transaction`):
  - Native (local + VPS): `rusqlite` (`BEGIN IMMEDIATE` ... `COMMIT`).
  - Cloudflare DO: DO `sql.exec()` rejects raw `BEGIN`/`SAVEPOINT`, and `workers-rs` 0.9.0 exposes
    only async `Storage::transaction`, so the dedicated Worker crate wraps JS
    `ctx.storage.transactionSync(cb)` via a scoped-callback `wasm-bindgen` shim (keeping
    `unsafe_code = "forbid"` in `quadratique-core`, with the narrow `unsafe` isolated to the Worker
    shim crate).
- **Async `HistoryStore` trait:** Cold R2 epoch reads run exclusively on async read-only paths
  (`history.query`, deep `--asOf`, deep cursor resume), never inside `SqlBackend::transaction`.
- **Atomicity invariant:** A Durable Object only serializes between `await`s. Every capability's
  read-decide-write MUST run inside one synchronous `SqlBackend::transaction` closure with zero
  `await`s. Any async I/O (such as forge API calls in hosted mode) runs *outside* the transaction,
  and the transaction re-checks `revision` / current state before committing.

#### 2.4 Reconciling schema migrations with the immutable event log (`AGENTS.md` amended)

- **Current-state tables** continue to obey `AGENTS.md` strictly: every code rename renames the
  live table/column in a schema migration — live tables never retain old names.
- **Versioned patches & snapshots:** Every `events` row and `snapshots` header carries
  `schema_version`. When a schema migration runs (whether rename-only like `imported_issues.sql` or
  data-transforming like `checks_move.sql`), it:
  1. Migrates live SQLite tables,
  2. Writes a `schema.migrated` marker event at that `seq`,
  3. Writes a fresh post-migration `BoardSnapshot` at the new `schema_version`, and
  4. Registers pure `upcast_patch(from_version, patch)` and
     `migrate_snapshot(from_version, &mut BoardSnapshot)` functions used only when replaying older
     events/snapshots across a `schema.migrated` boundary.
- **Segmented replay integrity:** In CI, a property test replays `0..=HEAD` across migrations into
  `BoardSnapshot` and asserts equality with live tables. In production (including after cold-epoch
  pruning), `quadratique store verify` and epoch sealing verify that replaying
  `(last_snapshot_seq..=HEAD)` matches live current-state tables.
- **`AGENTS.md` updated in this PR** to explicitly permit these three narrow exceptions: event/snapshot
  upcasting, the one-time `doltlite` cutover guard, and portable `store export`/`import`.

#### 2.5 Migrating existing `doltlite` stores & solo-to-hosted transfer (standalone migrator)

A `doltlite` file starts with the 4-byte header `CTLD` (not `"SQLite format 3\0"`), so plain SQLite
cannot open it, and `program.upgrade` runs inside the *already-installed* binary
(`upgrade/mod.rs:362`, where `version >= running` passes `store_opens()` and overwrites the binary
on disk before the new binary runs). Rather than shipping a `0.x-last` release dance or a runtime
binary downloader inside the main binary, keep the main binary **100% pure SQLite** from `1.0.0`
onward:

1. **New SQLite filename (preserves backup):** The SQLite engine stores data in `workspace.sqlite`,
   leaving any existing `workspace.db` (`CTLD`) untouched as a backup.
2. **Standalone `quadratique-migrate-doltlite` package/tool:** A small, separately published CLI
   (never linked into `quadratique`, `quadratique-server`, or the Cloudflare Worker) reads a
   `doltlite` `workspace.db` (`dolt_log`, `dolt_diff_*`, current tables) and writes the portable
   JSONL bundle (current state + full history: `commit_id`, `at`, `author`, `operation`, `reason`,
   patches). Because it is standalone and pinned to reading `doltlite`, anyone upgrading from
   `<= 0.12.2` — even after skipping 10+ releases — runs the same one-shot export.
3. **Pure SQLite `1.0.0` binary + 5-line `CTLD` guard:** `1.0.0` drops `doltlite` and
   `spikes/doltlite-wasm/`, resets `SCHEMA_RELEASES` for the SQLite engine (preventing
   `--allow-downgrade` from mapping SQLite schema 1 to `0.1.0`), and ships `quadratique store export`
   and `quadratique store import <path.jsonl>` (which also powers solo-to-hosted workspace transfer,
   PRD G8, and maps pre-import open claims to a `machine` ID). If the CLI or server sees a `CTLD`
   `workspace.db` with no `workspace.sqlite`, a ~5-line check refuses cleanly with an actionable
   error giving the exact `quadratique-migrate-doltlite` → `quadratique store import` commands so a
   human or agent can migrate in one step. Ongoing SQLite schema migrations and `upcast_patch` /
   `migrate_snapshot` stay linked in-process (e.g. an internal `migrations` module/crate inside
   `quadratique-core`) so Cloudflare Durable Objects auto-migrate on wake and `--asOf` /
   `history.query` can upcast at runtime.

### 3. Shared core and three thin runtime shells

Invert `app/`'s dependencies on `crate::git`, `tokio::sync::broadcast`, and `spawn_blocking` behind
narrow traits into `quadratique-core`. Prerequisites for compiling `quadratique-core` to
`wasm32-unknown-unknown`:

- **`ACID-127` (AcidCat `core-rust` wasm feature-gating):** `acid-cat-core` 0.18.0 unconditionally
  compiles `tokio` (`net`, `rt-multi-thread`, `signal`, `io-std`, `time`), `hyper-util` (`tokio`),
  `rustls`/`ring`, and `tokio-tungstenite`. Feature-gate native transports in `acid-cat-core` so
  `Application`, `Session`, generated catalog handlers, and transport-agnostic HTTP/WS framing build
  with `--no-default-features` on `wasm32-unknown-unknown`.
- **Wasm-safe crate features:** Use `flate2` (`rust_backend`), `jiff` (`js` feature on wasm),
  `getrandom` (`wasm_js` backend on wasm), and `jsonschema` (`default-features = false`).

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
  fan-out reads on `issue.list`. Dropped.
- **Single sharding axis — Cold History Epochs (designed now, built when needed):**
  - Materializing `last_claim_branch`, `last_claim_seq`, `last_landing_seq`, and
    `projects.bound_since` (§2.2) ensures no hot query reads arbitrary-age events.
  - Once `events` exceeds a size/count watermark, the Workspace DO seals an immutable epoch
    `[seq_a..seq_b]` plus its slim boundary `BoardSnapshot` to **R2** (10 GB free, zero DO row-write
    billing on cold reads), then prunes the sealed rows from hot SQLite in bounded batches.
  - Deep `history.query`, `--asOf`, and stream resume read transparently through the async
    `HistoryStore` trait (or emit `truncated: true` if a cursor predates retained hot events).
  - **Scale ceiling:** One Workspace DO + cold R2 epochs comfortably supports tens to hundreds of
    thousands of issues on Free (1 GB DO + 10 GB R2) and 1M+ on Paid (10 GB DO + R2). Workspaces
    exceeding one DO's ceiling move to the **VPS/Docker shell** via `store export` / `store import`.
- **Invariants locked in now:** Stable internal IDs (`QUA-130`), strictly monotonic `seq`,
  materialized hot columns (§2.2), and the `HistoryStore` trait.

### 5. Git integration: keep solo intact, add forge-backed hosted mode

Keep solo's local git implementation untouched (preserving [0001](0001-stacked-on.md) and local
multi-worktree refs) and define a hosted forge adapter over shared domain transitions:

- **Canonical repository identity (`projects.remote`):** Derive from the **default branch's tracked
  remote** (extending `server/src/git/remote.rs` beyond `github.com` to support GitLab subgroups,
  Forgejo/Gitea, Bitbucket, and updating `webAddress` in `catalog/quadratique.pkl:62`), with an
  explicit `--remote` override for fork workflows where `main` tracks a personal fork. Normalize
  SSH/HTTPS, `.git` suffix, case-insensitive hosts, and `insteadOf` rewrites. Local-only repos
  without a remote fall back to a local path in solo mode. Migrating an existing local binding to a
  canonical remote runs via a CLI rebind step that **preserves `projects.bound_since`** so existing
  claims and landings remain attributed to the repository.
- **Claim identity (`HolderKey`, amending [0002](0002-claims-of-agents-that-ended.md) rule 2):**
  `claim.worktree` stays informational UI metadata. Each client machine generates one stable
  `machine` ID stored in `$XDG_CONFIG_HOME/quadratique/` (`0700` dir, `0600` files — distinct from
  `Actor.host`, which names T3 Code). Authenticate to `Principal::User(id)` or `Principal::Token(id)`
  (workspace automation token). Claim ownership matches:
  - `(principal, actor.kind, harness, session)` for sessioned agents, or
  - `(principal, actor.kind, actor.name, machine, worktree)` as fallback (for humans and the
    sessionless harnesses in `actor.rs:67-90`), preserving ADR 0002 Rule 2's separation between a
    human and their own local agents and between distinct agents in the same worktree.
- **Solo mode (unchanged):** Keeps local `git/watcher.rs`, `git/checks.rs` (including `QUA-151`'s
  local `.github/workflows` check), `app/advance.rs`, `app/issues.rs` `InGit::work()`, and
  `app/ancestry.rs` (ADR 0001 intact).
- **Hosted mode (Forge App / token: Webhooks + Forge API):**
  - Hosted mode pairs **forge webhooks** (push, PR merged, check_suite/workflow_run/status) with
    **forge API reads** (GitHub App installation tokens for GitHub; project/group API tokens for
    GitLab, Forgejo/Gitea, and Bitbucket).
  - **Landings (amending 0001 rule 18 for hosted mode):** On `claim`, the CLI/MCP records
    `tip_at_start` from the **claimed branch's ref** (never blindly `HEAD`, so an MCP session naming
    another worktree records the right commit). On PR-merged or default-branch `push` webhooks:
    - For squash/merge PRs, check `tip_at_start` reachability against `pr.head.sha` via forge
      compare API while recording `pr.merge_commit_sha` (the default-branch commit) in
      `git_landings` for post-merge checks and `issue.advance`.
    - **Missed-webhook & large-push reconciliation:** A periodic Durable Object Alarm (or VPS timer)
      compares the last-seen default-branch SHA against the forge's current head and walks any gap
      via the forge compare API so failed webhooks or truncated >250-commit push payloads never lose
      a landing.
  - **Post-merge checks (`QUA-151`):** On landing, inspect workflow files at the landing commit via
    the forge tree/contents API (cached by tree SHA) so repos without push workflows advance
    immediately. On `check_suite`/`status` webhooks, fetch the commit's aggregated check-suites/runs
    and commit statuses on `default_branch` and evaluate through `Verdict::of` (`git/checks.rs:48`)
    rather than advancing from a single suite in isolation.
  - **`issue.advance`:** Check `compare(target...default_branch)` is `identical`/`ahead`, then query
    `compare(landing.git_commit...target)` only for the distinct landing commits of unresolved
    issues currently between `merge` and the target status (`app/advance.rs:73-84`).
  - **Hosted `issue.get` `Work` links:** Build commit/PR URLs from `projects.remote` and stored
    `git_landings` / `git_work` without shelling out to local `git`.
  - **`stacked-on` ancestry (amending 0001 rules 8–9 for hosted mode):** The CLI and `quadratique mcp`
    send `quadratique-head: <claimed-branch-tip-sha>` on requests. Whenever `board.branches_to_check`
    is non-empty (0 cost when no `in-review` `stacked-on` link exists), the hosted server checks
    `compare({base_branch}...{caller_head_sha})` via the forge API (cached by
    `(project, base_tip, caller_head_sha)`). Immediately after `git switch -c layer-2 layer-1`,
    `caller_head_sha` is `layer-1`'s pushed SHA, so `issue.ready`, `issue.list`, `issue.get`, `mcp`,
    and `issue.claim` all work in **one RPC** without pushing an empty branch first, while failing
    closed when `caller_head_sha` is absent (WebMCP / cloud agents) or not on the forge descending
    from `base_branch`.

### 6. Authentication, assignees, CLI targeting, and AcidCat WebSockets

- **Verified principal + intentionally self-declared `ActorKind`:**
  - Every hosted request authenticates `Principal::User(user_id)` or `Principal::Token(token_id)`
    and stamps it onto `Actor`.
  - `ActorKind` (`human` vs `agent`) and agent metadata (`harness`, `host`, `hostThread`, `model`,
    `role`, `session`) remain **intentionally self-declared** under that verified principal: local
    agents use their human's `quadratique login` credential and act under that human's
    responsibility, and `HumanOnly` stays an advisory safety rail against accidental agent moves.
- **Hosted auth & security contract:**
  - **Cloudflare Access:** Validate `Cf-Access-Jwt-Assertion` signature against the team's JWKS
    certs, verify `iss`, `aud`, and `exp`, and set `workers_dev = false` so `*.workers.dev` cannot
    bypass Access. Service-token JWTs (empty `email`/`sub`) identify via `common_name` as
    `Principal::Token`. Human membership is just-in-time from the Access policy (first user = admin).
  - **Built-in Forge OAuth:** Bootstrap the first admin via a deploy-time env var (`ADMIN_LOGIN`),
    and restrict login to an admin-managed allowlist (org/repo collaborators or invited users).
    Store hashed browser sessions in unversioned `oauth_sessions` with `session.list` /
    `session.revoke` scoped to the caller's `user_id` (admin for workspace tokens). Removing a user
    from the allowlist cascades revocation across all their `oauth_sessions`, personal `tokens`, and
    open WebSockets.
  - **Cookie CSRF & Browser WebSockets:** Enforce exact `Origin` validation on **all**
    cookie-authenticated HTTP `POST` endpoints (`/web/*`, `/webmcp/*`, `/auth/ws-ticket`) as well as
    WebSocket upgrade (preventing cross-site `POST` and WebSocket hijacking from sibling
    subdomains). Browser WebSockets authenticate via either an `HttpOnly; SameSite=Lax; Secure`
    session cookie or a short-lived single-use ticket minted over authenticated HTTPS
    (`POST /auth/ws-ticket`).
  - **DO WebSocket Hibernation & revocation:** Accept hibernated sockets with tags
    `acceptWebSocket(ws, ["session:<id>", "token:<id>", "user:<id>"])` and persist
    `{ caller, auth_exp, filter }` via `ws.serializeAttachment`, so revoking a session, token, or
    user immediately closes hibernated WebSockets via `ctx.getWebSockets(tag)` (matching ADR 0004's
    sign-out guarantee).
  - **CLI & MCP tokens:** `quadratique login` (device-code flow) or personal/workspace tokens.
    `token.create` keeps `--file` (`0600`) locally and never prints raw secrets to stdout/JSON.
  - **Forge webhooks:** Exempt `/webhooks/<forge>` from user auth / CF Access; verify each forge's
    signature or shared secret in constant time (HMAC for GitHub/Forgejo/Gitea/Bitbucket;
    `X-Gitlab-Token` for GitLab) and deduplicate `delivery_id` in unversioned `webhook_deliveries`
    with a bounded retention window (e.g. 7 days, pruned lazily).
- **User-scoped assignees & `/now` matching:** Extend `Assignee` to
  `Human { user: Option<UserId> } | Agent { role }` so issues and decisions route to any human or a
  specific teammate while keeping lifecycle moves permissive among trusted teammates (§1). Update
  `issue.list` filtering (`store/view.rs:216-219`) so `assignee: { kind: "human" }` matches **all**
  human-assigned issues (including user-scoped ones) so `/now` (`board.machine.ts:143-146`) never
  hides teammate-assigned decisions.
- **CLI/MCP remote targeting (preserving PRD G6):** Local Unix socket remains the default for solo
  projects. Remote workspace URLs, credentials, `machine` ID, and a cached map of each workspace's
  bound canonical remotes live in `$XDG_CONFIG_HOME/quadratique/` (`0700` dir / `0600` files), never
  in a committed repository file (preserving PRD G6's minimal repo footprint). `quadratique login`
  refreshes the workspace's bound canonical remotes so Teammate #2 cloning a repository that already
  has the skill and `AGENTS.md` committed routes straight to the hosted workspace without needing
  `quadratique init` or accidentally triggering a local server start.
- **AcidCat WebSocket event subscriptions (`ACID-109`, complete):** AcidCat's HTTP surface supports
  multiplexed WebSocket event subscriptions alongside SSE (`ACID-109`), enabling Cloudflare DO
  WebSocket Hibernation and removing HTTP/1.1 per-origin browser tab limits (`QUA-94`).

## Implementation order and prerequisites

1. **Prerequisites (in parallel):**
   - `ACID-109`: WebSocket event subscriptions on AcidCat's HTTP surface (**done**).
   - `ACID-127`: Feature-gate `acid-cat-core` native transports so `Application`/`Session`/HTTP+WS
     framing compile on `wasm32-unknown-unknown`.
   - `QUA-130`: Stable internal IDs for projects and issues.
   - **Pre-migration hot-path cleanup (on current `doltlite`):** Remove internal `asOf` reads from
     write responses, `changed.rs`, and `views.rs` (§2.1), and materialize `last_claim_branch`,
     `last_claim_seq`, `last_landing_seq`, and `projects.bound_since` (§2.2).
2. **SQLite store cutover + standalone migrator:** Publish the standalone
   `quadratique-migrate-doltlite` exporter; release `1.0.0` replacing `doltlite` with the DO-tuned
   plain SQLite + `events` + slim `BoardSnapshot` store (`workspace.sqlite`, pure-Rust `flate2`),
   `store export` / `store import`, the 5-line `CTLD` pointer error, reset `SCHEMA_RELEASES`, and
   delete `spikes/doltlite-wasm/`. Clears the upstream storage blocker for Windows (`QUA-47`;
   Windows named-pipe/home policy in `QUA-61` remains separate).
3. **Core extraction:** Invert `app/`'s dependencies on `crate::git`, `tokio`, and `spawn_blocking`
   into `quadratique-core` and verify `wasm32-unknown-unknown` builds cleanly with `ACID-127`.
4. **Multiplayer domain, auth & CLI targeting:** Verified `Principal` on `Actor`, user-scoped
   `Assignee::Human` + `/now` filter fix, `machine` ID + updated `HolderKey`, canonical
   `projects.remote` + CLI rebind preserving `bound_since`, auth layers (CF Access, OAuth +
   `oauth_sessions` + `ADMIN_LOGIN`, `quadratique login`/tokens), and CLI cached-remote auto-routing.
5. **Hosted forge integration & runtime shells:** Forge App/token webhook + API adapter (landings,
   squash merges, DO alarm reconciliation, checks/`QUA-151`, `issue.advance`, hosted `Work` links,
   `quadratique-head` hosted `stacked-on`), VPS/Docker HTTPS shell, and Cloudflare Worker + Durable
   Object deployment template (1 DO per workspace, `transactionSync` shim, DO WebSocket Hibernation
   with revocation tags).
6. **Cold history epochs (deferred until needed):** Seal old `events` + slim boundary snapshot to R2
   behind async `HistoryStore`.

## Consequences

- **One codebase, one SQLite store, three deployment targets:** Solo local, VPS/Docker, and
  free-tier Cloudflare Workers/DO share the same Rust core, AcidCat catalog, and SQLite schema.
- **No free-tier cliff and zero user-facing feature loss:** Caller-neutral `changed_delta`, warm
  rollback-safe `ReadinessGraph`, `target_seq == head_seq` fast path, slim versioned
  `BoardSnapshot`s + per-issue body replay, bijective 7-char `commit_id`, unchanged secondary
  indexes, DO WebSocket Hibernation, and cold R2 history epochs fit Cloudflare Free's 1 GB DO / 5M
  reads / 100k writes limits while preserving full G4 history and `--asOf`.
- **Solo mode stays uncompromised:** Local git watching and local-ref `stacked-on` remain intact,
  while hosted mode uses forge webhooks + API reads + alarm reconciliation.
- **Lean product surface:** Trusted-collaborator semantics and AcidCat's typed `issue.changed`
  stream avoid notification/RBAC bloat while enabling external automation.
- **Smooth, pure-binary breaking cutover:** `workspace.sqlite` leaves `workspace.db` as a backup,
  the standalone `quadratique-migrate-doltlite` tool handles upgrades from any `0.x` release
  (even after skipping many releases) without keeping migration/download code in the main binary,
  and the same `store export`/`import` bundle powers solo-to-hosted workspace migration.
