# Changelog

## [1.2.0](https://github.com/Hebilicious/quadratique/compare/v1.1.1...v1.2.0) (2027-01-02)

### Features

- add Markdown rendering, due/milestone & multi-founder readability, and board polish ([#158](https://github.com/Hebilicious/quadratique/pull/158), [`e64cdc6`](https://github.com/Hebilicious/quadratique/commit/e64cdc647df9bb64770d09feb1dac985e8e1ea76))

  Refs: QUA-184

- add DB-backed admin-managed outgoing notification sinks ([#157](https://github.com/Hebilicious/quadratique/pull/157), [`44d44a9`](https://github.com/Hebilicious/quadratique/commit/44d44a98869c287aa96f479ed8d3d5b54cd6aadf))

  Store outgoing notification sinks in an unversioned workspace meta row
  (schema v1, capped at 20, excluded from portable store exports, disabled
  and unscoped on store import --force) and manage them at runtime through
  five hosted admin-only AcidCat capabilities (cli/socket only):
  notification.list, notification.create, notification.update,
  notification.delete, and notification.test.

  Harden outbound webhook delivery on both native server and Cloudflare
  Worker runtimes (public HTTPS:443 DNS-only URL validation, Discord host
  and path allowlist, native DNS-pinned IPv4/IPv6 global-routable check,
  Worker RequestRedirect::Manual + 10s timeout + body skip, host-only
  redacted errors, write-only URLs and HMAC secrets) with cached
  NotificationHub dispatch and project-only commit lookups.

  Refs: QUA-186

- add IssueSummary due/milestone, non-git project ergonomics, and QUADRATIQUE_TOKEN ([#156](https://github.com/Hebilicious/quadratique/pull/156), [`3bbbb15`](https://github.com/Hebilicious/quadratique/commit/3bbbb15ce24aa4750bd3bb993283ba9f268c8b30))

  Refs: QUA-185

### Fixes

- prepare schema v1->v2 migration path and add query-plan guards ([#164](https://github.com/Hebilicious/quadratique/pull/164), [`9a6e4c1`](https://github.com/Hebilicious/quadratique/commit/9a6e4c10735d0740c454bf12a1fdb40c4a45af69))

  - Initialize fresh empty stores (version == 0) directly at current_schema
    in one transaction with 0 events so non-force store imports succeed
    after future schema bumps.
  - Derive TARGET_SCHEMA_VERSION from SCHEMA_VERSION, parameterize bundle
    export/import/verify over target_schema and migrations, and upcast
    v1..=target_schema bundles on import (preserving 1.1.0 backups and
    quadratique-migrate-doltlite v1 exports while rejecting newer schemas
    and verifying state integrity against replayed events).
  - Isolate the synthetic v1->v2 proptest from production MIGRATIONS.len()
    and add end-to-end v1/v2 bundle export/import/upcast/tamper tests.
  - Add schema_integrity_and_hot_query_explain_plans asserting PRAGMA
    integrity_check, PRAGMA foreign_key_check, and EXPLAIN QUERY PLAN
    index usage across 18 hot queries after ANALYZE on populated tables.

  Refs: QUA-189

## [1.1.1](https://github.com/Hebilicious/quadratique/compare/v1.1.0...v1.1.1) (2027-01-02)

### Fixes

- send Referrer-Policy: same-origin on device page ([#160](https://github.com/Hebilicious/quadratique/pull/160), [`ae1062b`](https://github.com/Hebilicious/quadratique/commit/ae1062b8c1e59b01dbbdc4bd141dc9cf2c35cee2))

  HostedResponse::standard_headers() now omits the default Referrer-Policy: no-referrer when a response already sets Referrer-Policy, and GET /auth/device sets Referrer-Policy: same-origin so browsers send the real Origin header instead of Origin: null on same-origin POST /auth/device/approve form submissions.

  Refs: QUA-187

## [1.1.0](https://github.com/Hebilicious/quadratique/compare/v1.0.1...v1.1.0) (2026-12-24)

### Features

- allow releasing held in-progress claims on the human's words ([#153](https://github.com/Hebilicious/quadratique/pull/153), [`324dad2`](https://github.com/Hebilicious/quadratique/commit/324dad28ea1421133a7b9350bda6d43f6fb47c60))

  * feat: allow releasing held in-progress claims on the human's words

  Amend ADR 0002 rule 4 so an agent session can release another agent's before-review claim with --humanWords and --confidence, moving the issue to the workflow's release status at high confidence with full freed-claim and human-word audit notes, or leaving it for the human at medium/low confidence.

  Refs: QUA-182

  * test(cli): update earlier skill fixture count to 18

  Refs: QUA-182

  ---------

## [1.0.1](https://github.com/Hebilicious/quadratique/compare/v1.0.0...v1.0.1) (2026-12-19)

### Fixes

- keep connectionPhase in reconnecting during retry attempts ([#151](https://github.com/Hebilicious/quadratique/pull/151), [`7d10892`](https://github.com/Hebilicious/quadratique/commit/7d10892dac33424aede5af7c8a8d70387d7b5bee))

  * fix(web): keep connectionPhase in reconnecting during retry attempts

  Refs: QUA-181

  * test(web): share ControllableStream fixture across board tests

  Refs: QUA-181

  ---------

## [1.0.0](https://github.com/Hebilicious/quadratique/compare/v0.12.4...v1.0.0) (2026-12-19)

### Features

- rework eval harness for local SQLite, Cloudflare Worker, and Muse driver ([#141](https://github.com/Hebilicious/quadratique/pull/141), [`dc200a0`](https://github.com/Hebilicious/quadratique/commit/dc200a0a873f130049d17d82bd2de25eea21bcbc))

  Refs: QUA-168

- add hosted bootstrap auth, remote store transfer, web auth, and muse detection ([#140](https://github.com/Hebilicious/quadratique/pull/140), [`2dd916f`](https://github.com/Hebilicious/quadratique/commit/2dd916f3c5d4943777d3b140d0dee91d0f3db912))

  Refs: QUA-167

- add Cloudflare Worker and Durable Object runtime shell ([#139](https://github.com/Hebilicious/quadratique/pull/139), [`d791651`](https://github.com/Hebilicious/quadratique/commit/d79165144778520fdba5607ece63425748cd850a))

  * feat: add Cloudflare Worker and Durable Object runtime shell

  * fix: harden Worker SQL/attachments/alarm and deduplicate hosted helpers

  * chore: reuse into_http_response and remove dead test bindings

  ---------

- add VPS and Docker hosted HTTPS server shell ([#138](https://github.com/Hebilicious/quadratique/pull/138), [`b2ae6ae`](https://github.com/Hebilicious/quadratique/commit/b2ae6ae049173c87e7d76d6d51c6242f64e9cef1))

  * feat: add VPS and Docker hosted HTTPS server shell

  Refs: QUA-164

  * fix: harden QUA-164 Docker compose, healthcheck pinning, JWKS rotation, and drain

  Refs: QUA-164

  ---------

- add hosted forge adapter, webhooks, and ancestry checks ([#137](https://github.com/Hebilicious/quadratique/pull/137), [`07d45a6`](https://github.com/Hebilicious/quadratique/commit/07d45a66d0fa29df161c2c05f20d568aa73803de))

  * feat: add hosted forge adapter, webhooks, and ancestry checks

  * fix: harden QUA-163 webhook retries, watch locking, pagination, and hybrid remote repos

  * refactor: deduplicate QUA-163 remote bindings, forge caches, and webhook parsing

  ---------

- CLI and MCP remote workspace targeting, device-code login, and cached-remote auto-routing ([#136](https://github.com/Hebilicious/quadratique/pull/136), [`447d1ea`](https://github.com/Hebilicious/quadratique/commit/447d1ea3a0ba4e17e105bf99898dedfd0df38614))

  * feat: CLI and MCP remote workspace targeting, device-code login, and cached-remote auto-routing

  * fix: harden QUA-162 config permissions, device login security, and remote routing

  ---------

- add multiplayer domain, canonical remotes, and hosted auth ([#135](https://github.com/Hebilicious/quadratique/pull/135), [`6abcf0d`](https://github.com/Hebilicious/quadratique/commit/6abcf0d73fd6b9ced759317ae747efad4bed9984))

  * feat: add multiplayer domain, canonical remotes, and hosted auth

  * fix: address QUA-161 adversarial review findings

  ---------

- extract Tokio-free wasm32-compatible quadratique-core crate ([#134](https://github.com/Hebilicious/quadratique/pull/134), [`01b6f81`](https://github.com/Hebilicious/quadratique/commit/01b6f81ba197db37f421faaebb2317640544bdba))
- replace doltlite with plain SQLite event-log store ([#133](https://github.com/Hebilicious/quadratique/pull/133), [`301d277`](https://github.com/Hebilicious/quadratique/commit/301d27722d31d21b9af88e5c0efb03b260ce7928))

- stable internal ids, renamable project keys, and reserved old keys ([#129](https://github.com/Hebilicious/quadratique/pull/129), [`6648531`](https://github.com/Hebilicious/quadratique/commit/6648531bab5afbf963a6171642188f2f2280ce49))

  Refs: QUA-130

### Fixes

- resolve tracked remote branch from branch.<default>.merge in checks watcher ([#147](https://github.com/Hebilicious/quadratique/pull/147), [`b9b2a38`](https://github.com/Hebilicious/quadratique/commit/b9b2a383c7aef9f2ee2be271bc6e98425e38aa61))

  * fix: resolve tracked remote branch from branch.<default>.merge in checks watcher

  Resolve the remote branch name from branch.<default_branch>.merge (stripping refs/heads/, falling back to project.default_branch when unset or not under refs/heads/) and use it for both the remote tracking ref lookup and GitHub check-suite filtering in watcher::check.

  Refs: QUA-178

  * test: deduplicate checks watcher test call log and fallback cases

  Refs: QUA-178

  ---------

## [0.12.4](https://github.com/Hebilicious/quadratique/compare/v0.12.3...v0.12.4) (2026-12-08)


### Bug Fixes

* document GitHub squash_merge_commit_message Refs quirk in skill ([#127](https://github.com/Hebilicious/quadratique/issues/127)) ([67b0fdf](https://github.com/Hebilicious/quadratique/commit/67b0fdf275458bf2bd1a350f0be9142ebd3c665f))

## [0.12.3](https://github.com/Hebilicious/quadratique/compare/v0.12.2...v0.12.3) (2026-12-08)


### Bug Fixes

* back off GitHub check polling and skip empty check-runs ([#124](https://github.com/Hebilicious/quadratique/issues/124)) ([19a05da](https://github.com/Hebilicious/quadratique/commit/19a05daba16d6fb3b1dc93a554b0f86290e0c51b))

## [0.12.2](https://github.com/Hebilicious/quadratique/compare/v0.12.1...v0.12.2) (2026-12-07)


### Bug Fixes

* detect push-triggered workflows before waiting on post-merge checks ([#121](https://github.com/Hebilicious/quadratique/issues/121)) ([b4918c9](https://github.com/Hebilicious/quadratique/commit/b4918c9cb56c119e1ce8b276ed9d78c16c4e5ff4))

## [0.12.1](https://github.com/Hebilicious/quadratique/compare/v0.12.0...v0.12.1) (2026-12-07)


### Bug Fixes

* detect Antigravity and T3 Code host variables as agent actors ([#119](https://github.com/Hebilicious/quadratique/issues/119)) ([4ac356d](https://github.com/Hebilicious/quadratique/commit/4ac356dbbd4f5683582f917a654bda84011a7601))

## [0.12.0](https://github.com/Hebilicious/quadratique/compare/v0.11.1...v0.12.0) (2026-12-06)


### Features

* the checks move puts a merged issue in done when its landing commit's checks pass ([#110](https://github.com/Hebilicious/quadratique/issues/110)) ([3e75947](https://github.com/Hebilicious/quadratique/commit/3e75947056e95091b21f21dca7c986848bb30888))

## [0.11.1](https://github.com/Hebilicious/quadratique/compare/v0.11.0...v0.11.1) (2026-12-05)


### Bug Fixes

* the web app answers at http://localhost:&lt;ui&gt; ([#112](https://github.com/Hebilicious/quadratique/issues/112)) ([f6bb26a](https://github.com/Hebilicious/quadratique/commit/f6bb26a71710810c4fff06779ceea1dc6481230d))

## [0.11.0](https://github.com/Hebilicious/quadratique/compare/v0.10.0...v0.11.0) (2026-12-05)


### ⚠ BREAKING CHANGES

* issue list filters on labels with --where and drops --labels ([#109](https://github.com/Hebilicious/quadratique/issues/109))
* issue list filters on the fields of an issue with --where ([#105](https://github.com/Hebilicious/quadratique/issues/105))

### Features

* issue list filters on labels with --where and drops --labels ([#109](https://github.com/Hebilicious/quadratique/issues/109)) ([31f7e22](https://github.com/Hebilicious/quadratique/commit/31f7e22a0c3e9482878bc616b51de36f4e001de4))
* issue list filters on the fields of an issue with --where ([#105](https://github.com/Hebilicious/quadratique/issues/105)) ([03ba93c](https://github.com/Hebilicious/quadratique/commit/03ba93c31671aac794e18867255a276f10e6c3ab))


### Bug Fixes

* an issue.list cursor belongs to its milestone filter ([#108](https://github.com/Hebilicious/quadratique/issues/108)) ([5ea8e93](https://github.com/Hebilicious/quadratique/commit/5ea8e9361bef864a0f54461f012fefb22c3a1e21))
* the status icon tells In progress, In review and Merged apart ([#107](https://github.com/Hebilicious/quadratique/issues/107)) ([cb4df1b](https://github.com/Hebilicious/quadratique/commit/cb4df1b59d68bde2c3805f72807f6ee7196f3165))

## [0.10.0](https://github.com/Hebilicious/quadratique/compare/v0.9.0...v0.10.0) (2026-12-04)


### Features

* distribute quadratique through npm ([#100](https://github.com/Hebilicious/quadratique/issues/100)) ([a334ae5](https://github.com/Hebilicious/quadratique/commit/a334ae58ac10f859ec9e870b912f25c6e315579e))

## [0.9.0](https://github.com/Hebilicious/quadratique/compare/v0.8.0...v0.9.0) (2026-12-03)


### Features

* **web:** dialogs, the command menu and every select use joki-ui ([#96](https://github.com/Hebilicious/quadratique/issues/96)) ([de31493](https://github.com/Hebilicious/quadratique/commit/de31493dc3eebd43f8682d4127f7dd65c5a17a69))


### Bug Fixes

* server status and server start give the address to open as web, the origin when the server has one ([#95](https://github.com/Hebilicious/quadratique/issues/95)) ([613d19c](https://github.com/Hebilicious/quadratique/commit/613d19c0389d9a3e045721b8b7c374371748b400))

## [0.8.0](https://github.com/Hebilicious/quadratique/compare/v0.7.0...v0.8.0) (2026-12-03)


### ⚠ BREAKING CHANGES

* starting the server is explicit: server start --ui <port> --origin <url>, and a new install is three steps ([#92](https://github.com/Hebilicious/quadratique/issues/92))

### Features

* starting the server is explicit: server start --ui &lt;port&gt; --origin &lt;url&gt;, and a new install is three steps ([#92](https://github.com/Hebilicious/quadratique/issues/92)) ([70edd58](https://github.com/Hebilicious/quadratique/commit/70edd58274f618927f59023a5a775959093213f5))

## [0.7.0](https://github.com/Hebilicious/quadratique/compare/v0.6.0...v0.7.0) (2026-12-03)


### ⚠ BREAKING CHANGES

* the capability findings.import is issue.import, and `quadratique findings import --tool <name> --findings <json>` is `quadratique issue import --source <name> --issues <json>`; `--issues -` reads the issues from standard input. issue.list takes source instead of tool (`quadratique issue list --source linter`), and an issue's source is { name, key } instead of { tool, key }. An imported issue no longer takes decision: assign it to the human and name the keys it blocks in relations, [{ kind: blocks | related | duplicate, key }]. description is optional, and links are plain references. TooManyBlocks is TooManyRelations. A store opened by this release migrates to schema version 4, which an earlier release refuses.

### Features

* findings import is issue import, with relations by key, read from standard input ([4d5f1d5](https://github.com/Hebilicious/quadratique/commit/4d5f1d5983b8b4f1414d6e8432649b40508dbc93))

## [0.6.0](https://github.com/Hebilicious/quadratique/compare/v0.5.0...v0.6.0) (2026-12-03)


### Features

* the store collects its garbage chunks with dolt_gc ([#85](https://github.com/Hebilicious/quadratique/issues/85)) ([633654b](https://github.com/Hebilicious/quadratique/commit/633654bffe8c2a196ce7037c8bc4e3a7978fe7b4))

## [0.5.0](https://github.com/Hebilicious/quadratique/compare/v0.4.0...v0.5.0) (2026-12-03)


### ⚠ BREAKING CHANGES

* `quadratique init --print <file>` is now `quadratique init print <file>`: a document output needs its own capability. Every other command line stays as it was.

### Features

* the server serves the command line's routes as the target socket ([#76](https://github.com/Hebilicious/quadratique/issues/76)) ([317115e](https://github.com/Hebilicious/quadratique/commit/317115e064fb101eeba02e2dc933f5c1edad01f7))


### Bug Fixes

* NotFinished declares its failure as one of the failures of issue.finish ([#83](https://github.com/Hebilicious/quadratique/issues/83)) ([d1e5876](https://github.com/Hebilicious/quadratique/commit/d1e5876928afe874997ef94d9a247fe3676265ef))


### Miscellaneous Chores

* depend on acid-cat-core 0.10.0, with the command line's own commands in the catalog ([#77](https://github.com/Hebilicious/quadratique/issues/77)) ([49b8111](https://github.com/Hebilicious/quadratique/commit/49b81114fe3aee6214ed73eea0c429f5c33f0615))

## [0.4.0](https://github.com/Hebilicious/quadratique/compare/v0.3.0...v0.4.0) (2026-12-02)


### ⚠ BREAKING CHANGES

* issue.create no longer takes `origin`: pass `discoveredFrom` (`quadratique create --discoveredFrom ABC-12`). It adds the same `discovered-from` link as before.
* drop the compatibility with earlier releases ([#72](https://github.com/Hebilicious/quadratique/issues/72))
* `install.sh` only copies the binary to `$XDG_BIN_HOME/quadratique` (or `~/.local/bin/quadratique`); it no longer writes, enables or restarts `quadratique.service`, and the release archive has no `uninstall.sh`. A server of the earlier build keeps running it until `quadratique server stop` (`install.sh` and `quadratique upgrade` after mise say so), and the next command starts the new build. `quadratique upgrade` no longer runs `systemctl`: a unit that an earlier install wrote keeps working, stays inactive after a clean stop until the next login, and can be kept, stopped or removed as the README's "A unit that an earlier install wrote" says; "Keep the server up after a reboot" gives a unit and a LaunchAgent that run `serve --take-over`.
* every copy of quadratique on a machine must be upgraded together. A command line of release 0.2 or 0.3 against this release's server says "the server of this home speaks control version 2, which this command line does not know. Nothing was started. Upgrade this command line." (its MCP server answers each tool call only "The capability failed."), and this release's command line against a 0.2 or 0.3 server says that a server of an earlier release holds the home and to run `quadratique server stop`, which stops it. Scripts that called `/cli` over TCP call the socket: `curl --unix-socket <data folder>/server.sock http://quadratique.invalid/cli/...`. The web app requires its token: run `quadratique ui --open` once per browser. No server writes `server.json`, and `server status` has no `url` or `runtime` (`web` while the web app listens). The web app's TCP port opens at the server's start only when the data folder holds a web token (after a first `quadratique ui`, or in a data folder that a 0.3 server ran), and otherwise at the first `quadratique ui`; `quadratique server strict on` keeps it closed until `ui`.

### Features

* create takes --stackedOn, and --origin is --discoveredFrom ([#70](https://github.com/Hebilicious/quadratique/issues/70)) ([171db1b](https://github.com/Hebilicious/quadratique/commit/171db1bb61016c2db0772a2ccb5ce5a5f15a873b))
* drop the compatibility with earlier releases ([#72](https://github.com/Hebilicious/quadratique/issues/72)) ([f0cbc99](https://github.com/Hebilicious/quadratique/commit/f0cbc995df6a80ebbf8a9e6e248a9d47ad5e1343))
* every command and quadratique mcp reach the server over its Unix socket ([#51](https://github.com/Hebilicious/quadratique/issues/51)) ([14d6ab3](https://github.com/Hebilicious/quadratique/commit/14d6ab351da3693fce37e71bfdfc9c32d1a85b68))
* installing is putting the binary on the PATH, and the README says how to keep the server up ([#59](https://github.com/Hebilicious/quadratique/issues/59)) ([1f13ddc](https://github.com/Hebilicious/quadratique/commit/1f13ddc1f8c525cc0ffbd270de51ccaeb03975fb))
* quadratique issue list filters by milestone ([#73](https://github.com/Hebilicious/quadratique/issues/73)) ([88fbe58](https://github.com/Hebilicious/quadratique/commit/88fbe5894b3a57faf269c119276033029f1abcbe))
* the server serves on macOS, and the kernel caller check is deleted ([#57](https://github.com/Hebilicious/quadratique/issues/57)) ([223ddcf](https://github.com/Hebilicious/quadratique/commit/223ddcfd04398f66faa32ce364ebe947f7b08572))
* the skill is one file ([#68](https://github.com/Hebilicious/quadratique/issues/68)) ([607e12c](https://github.com/Hebilicious/quadratique/commit/607e12c9d60d20d57e5569c79c1f25dc89c0966f))
* the TCP listener serves only the web app, and only with the token ([#56](https://github.com/Hebilicious/quadratique/issues/56)) ([e066002](https://github.com/Hebilicious/quadratique/commit/e06600204ec8ba136e5fed4cdc52521edf5f92aa))


### Bug Fixes

* a Refs commit that lands before the finish moves the issue to merged ([#66](https://github.com/Hebilicious/quadratique/issues/66)) ([a2b41e9](https://github.com/Hebilicious/quadratique/commit/a2b41e927a3699047770ecfc5906ecd8049c3f9a))
* a sign-out ends the event streams of the earlier web token ([#52](https://github.com/Hebilicious/quadratique/issues/52)) ([f0007b0](https://github.com/Hebilicious/quadratique/commit/f0007b01a96ca0be5627f29bc0a2174c727bcc12))
* a stop that shuts the socket down no longer pins the socket's accept loop to its thread ([#54](https://github.com/Hebilicious/quadratique/issues/54)) ([8a66ba1](https://github.com/Hebilicious/quadratique/commit/8a66ba1d655f1701ee16f2f05ebb8029627f6d9b))
* in a sandbox that hides who owns the folders above the data folder, a command says so and names its MCP tool ([#55](https://github.com/Hebilicious/quadratique/issues/55)) ([75d430e](https://github.com/Hebilicious/quadratique/commit/75d430ef7f91d0204703e895c556328dfb8b7f32))

## [0.3.0](https://github.com/Hebilicious/quadratique/compare/v0.2.0...v0.3.0) (2026-11-26)


### Features

* an agent moves an issue assigned to the human on the human's words, at high confidence ([#44](https://github.com/Hebilicious/quadratique/issues/44)) ([cc8051e](https://github.com/Hebilicious/quadratique/commit/cc8051ee581e3b357e0db6a8355a39279d606504))
* quadratique ui pairs the web app with a token the page saves and sends on every request ([#43](https://github.com/Hebilicious/quadratique/issues/43)) ([1196fce](https://github.com/Hebilicious/quadratique/commit/1196fce59d8b86c7d7ecfda7b18b41502a8f4480))
* the web app keeps its address across restarts by default ([#41](https://github.com/Hebilicious/quadratique/issues/41)) ([a90d71e](https://github.com/Hebilicious/quadratique/commit/a90d71e46933b7c6af671044bf647ada39576b04))

## [0.2.0](https://github.com/Hebilicious/quadratique/compare/v0.1.0...v0.2.0) (2026-11-26)


### ⚠ BREAKING CHANGES

* the command `close` and the capabilities `issue.close` and `issues.close` are now `finish`, `issue.finish` and `issues.finish`. The old names still answer on the command line and over HTTP until the release after 0.2, with one line on standard error that names `finish`. MCP offers only `issue.finish`. The refusal of `issues.finish` is `NotFinished`.
* a Quadratique data folder that a group or other accounts may use, that an ACL entry shares, that sits under a folder another account can change, or whose socket path is longer than the system allows is refused with exit status 5 instead of being made private. Run what the message names: `chmod 700 <folder>` for its mode; `setfacl -b <folder>` or `setfacl -k <folder>` (Linux) or `chmod -N <folder>` (macOS) for an ACL entry; `chmod go-w <parent>`, or another `QUADRATIQUE_HOME`, for a parent that another account can change; a shorter `QUADRATIQUE_HOME` for a socket path that is too long. Then restart the service if one runs the server.

### Features

* `finish` is the verb that hands finished work to review ([#42](https://github.com/Hebilicious/quadratique/issues/42)) ([9104b31](https://github.com/Hebilicious/quadratique/commit/9104b31503336475930fc06f64f8711e73def099))
* `quadratique init` updates a skill that an earlier build wrote ([#17](https://github.com/Hebilicious/quadratique/issues/17)) ([9928721](https://github.com/Hebilicious/quadratique/commit/99287218cfd8802ceaeb0d698c57571c7033dfeb))
* any agent may release a claim in review, and a session acts on its claims from any worktree ([#20](https://github.com/Hebilicious/quadratique/issues/20)) ([f0b3930](https://github.com/Hebilicious/quadratique/commit/f0b3930f199b5a3a32abcff5e71776eceaf3bfb5))
* quadratique upgrade installs the latest release and reports each repository's skill ([#26](https://github.com/Hebilicious/quadratique/issues/26)) ([5734d07](https://github.com/Hebilicious/quadratique/commit/5734d0707e9c2d00d08c74bbc7181f7bb2cd8add))
* saved views live in the server's store, not in the browser's storage ([#35](https://github.com/Hebilicious/quadratique/issues/35)) ([5f74460](https://github.com/Hebilicious/quadratique/commit/5f74460755872798fa17c5fa306ec8f1f86c1734))
* stop and take-over are requests on the server's socket, addressed to one generation ([#36](https://github.com/Hebilicious/quadratique/issues/36)) ([e2dc702](https://github.com/Hebilicious/quadratique/commit/e2dc7023bb9e46e22081b1efd71066cf76f97429))
* the command line stops a server of release 0.1 only with proof from /proc ([#38](https://github.com/Hebilicious/quadratique/issues/38)) ([d56e5cd](https://github.com/Hebilicious/quadratique/commit/d56e5cdd0953e8df4e6e03d298827bb980cd2751))
* the server also listens on a Unix socket in its data folder, and server status uses it ([#34](https://github.com/Hebilicious/quadratique/issues/34)) ([09e4894](https://github.com/Hebilicious/quadratique/commit/09e4894316dc189bbd3734251979f9f1fd98f352))


### Bug Fixes

* a dropped server stops listening before it frees its home ([#27](https://github.com/Hebilicious/quadratique/issues/27)) ([b6a840e](https://github.com/Hebilicious/quadratique/commit/b6a840ef04216f8804d342419f9c7c2e0de7edb0))
* a refused listener shutdown is logged, and its test needs no pidfd ([#33](https://github.com/Hebilicious/quadratique/issues/33)) ([64e2129](https://github.com/Hebilicious/quadratique/commit/64e2129f1890c89708878a0d651a2ffdb0b20b97))
* Quadratique builds and tests on macOS and Windows, and refuses to serve there without a caller check ([#21](https://github.com/Hebilicious/quadratique/issues/21)) ([5076224](https://github.com/Hebilicious/quadratique/commit/50762244511e85854a9dcb31f4b7358cccab159f))
* quadratique upgrade stops the home's server by the generation it saw, over the socket ([#39](https://github.com/Hebilicious/quadratique/issues/39)) ([28fb7f9](https://github.com/Hebilicious/quadratique/commit/28fb7f91d37a7d518a0ddfc3bf816c07ac4f779f))
* SQLite without allocation accounting, faster findings.import, and server tests far from their hang guard ([#24](https://github.com/Hebilicious/quadratique/issues/24)) ([dc9ea43](https://github.com/Hebilicious/quadratique/commit/dc9ea43af96ceda74edde6398bf4d91a846364c4))

## [0.1.0](https://github.com/Hebilicious/quadratique/compare/v0.1.0...v0.1.0) (2026-11-25)


### ⚠ BREAKING CHANGES

* rename to quadratique ([#9](https://github.com/Hebilicious/quadratique/issues/9))

### Features

* `issue list --claim mine` lists every claim of the caller's session ([#12](https://github.com/Hebilicious/quadratique/issues/12)) ([57e4140](https://github.com/Hebilicious/quadratique/commit/57e414044b81fd417fe46048e95f8d19ce44b334))
* `quadratique close` closes several issues with the same evidence ([#13](https://github.com/Hebilicious/quadratique/issues/13)) ([acbb941](https://github.com/Hebilicious/quadratique/commit/acbb9415a19a58f38ffaa0fa75a099e286ce74a0))
* an issue shows its branch, pull request and landed commits from local git ([#16](https://github.com/Hebilicious/quadratique/issues/16)) ([fb067cf](https://github.com/Hebilicious/quadratique/commit/fb067cffcdb6e59ba55443425e4111ab352829a9))
* the skill says what a lead does with a claim whose holder ended ([#14](https://github.com/Hebilicious/quadratique/issues/14)) ([f4e2319](https://github.com/Hebilicious/quadratique/commit/f4e231913c5bdfc12906891042884575dd4e717b))


### Bug Fixes

* two server process tests assert what the server promises ([#15](https://github.com/Hebilicious/quadratique/issues/15)) ([19bca6d](https://github.com/Hebilicious/quadratique/commit/19bca6d7084b33d84231b741f894e57dcbde03be))


### Miscellaneous Chores

* rename to quadratique ([#9](https://github.com/Hebilicious/quadratique/issues/9)) ([3b8a755](https://github.com/Hebilicious/quadratique/commit/3b8a755e7a25473f17e3bbce818dd5f665ec071d))
