# Developing Quadratique

This file is for whoever changes, tests or releases Quadratique. To install and run it, read
[`apps/quadratique/README.md`](../apps/quadratique/README.md), which the crates and the release
archives ship.

## Before you start

Install the tools as "Before you start" in [`apps/quadratique/README.md`](../apps/quadratique/README.md)
says.

The browser tests (`quadratique-web:e2e`) also need the Chromium that Playwright drives:

```sh
pnpm --filter quadratique-web exec playwright install chromium-headless-shell
```

The tests also call `jq`, `curl`, `flock` and `unshare --user`, so they need
those commands and unprivileged user namespaces. A test of a sandbox's user namespace also maps
your account in one (`unshare --user --map-user`); where that is refused, it says it is skipped,
unless `QUADRATIQUE_TEST_USER_NAMESPACES=required`, as CI sets it.

On a minimal Linux host, that Chromium also needs system libraries. On Debian or Ubuntu,
Playwright installs them (it asks for `sudo`):

```sh
pnpm --filter quadratique-web exec playwright install-deps chromium-headless-shell
```

## Tasks

`apps/` holds Quadratique, and `tools/` holds support and evaluation tools. The product is in `apps/quadratique/`, in these folders:

| Folder | What it is |
|---|---|
| `core` | The Tokio-free, wasm-compatible core: the SQLite event-log store logic, the domain rules, auth/forge logic and the AcidCat application |
| `server` | The Rust native library: the `rusqlite` SQLite store driver, the git watcher and the local + hosted HTTP server |
| `cli` | The `quadratique` binary: the command line, the MCP server, `quadratique login`, and `quadratique init` |
| `worker` | The Cloudflare Worker + Durable Object host (with `worker-tx-shim`) |
| `catalog` | The AcidCat catalog in Pkl, rendered to `quadratique.acidcat.json`, which the server and the web app both read |
| `web` | The web app (Vue, Effect, XState) that the server and Worker serve |
| `skill/quadratique` | The skill that `quadratique init` writes into a repository; the binary embeds it |
| `install` | The build, package and install scripts |
| `npm` | The npm packages: the launcher package `quadratique`, and `pack.mjs`, which makes one package per platform binary |

Tools live under `tools/`:

- [`tools/migrate-doltlite/`](../tools/migrate-doltlite/README.md) (`quadratique-migrate-doltlite` on crates.io): one-time `0.x` DoltLite (`workspace.db`) exporter for `1.0.0` SQLite import.
- [`tools/eval/`](../tools/eval/README.md): end-to-end runs and the evaluation harness (local and Cloudflare multiplayer), which nothing publishes.

Run every task through moon from the root, for example `moon run quadratique-server:test`:

| Task | What it does |
|---|---|
| `quadratique-core:check-wasm`, `quadratique-worker:check-wasm` | Checks `quadratique-core`, `quadratique-worker-tx-shim`, and `quadratique-worker` for `wasm32-unknown-unknown` |
| `quadratique-core:test`, `quadratique-server:test`, `quadratique-cli:test`, `quadratique-worker:test`, `quadratique-migrate-doltlite:test` | The Rust tests |
| `quadratique-core:lint`, `quadratique-server:lint`, `quadratique-cli:lint`, `quadratique-worker:lint`, `quadratique-migrate-doltlite:lint` | Clippy, denying warnings |
| `quadratique-core:fmt-check`, `quadratique-server:fmt-check`, `quadratique-cli:fmt-check`, `quadratique-worker:fmt-check`, `quadratique-migrate-doltlite:fmt-check` | rustfmt |
| `quadratique-catalog:write` | Renders `catalog/quadratique.pkl` to `catalog/quadratique.acidcat.json`. Run it after each change to the catalog |
| `quadratique-catalog:check` | Fails when the JSON is not what the Pkl renders, or when `acid-cat check --strict` refuses it |
| `quadratique-web:test`, `quadratique-web:e2e` | The web app's headless tests, and its journeys in Chromium against the real binary |
| `quadratique-web:typecheck`, `quadratique-web:lint`, `quadratique-web:format-check` | Static checks of the web app |
| `quadratique-install:test` | Installs on a temporary home: the binary serves with no source tree, and a release installs with no Rust toolchain over a running older build |
| `quadratique-npm:test` | Packs the npm packages with a stand-in binary, installs them from the tarballs, and runs the launcher |
| `quadratique-eval:test` | The evaluation harness's own tests |
| `quadratique-server:package-test` | The packaging preflight's cases, and how `build.rs` embeds the web app in the repository and in a packaged crate (see "The crates") |

## Continuous integration

The workflow [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) runs on every pull
request and on every push to `main`. On `ubuntu-latest`, it installs the tools that `.prototools`
pins, the JavaScript dependencies from the lockfile and Playwright's Chromium, then runs every
task of the table above in one `moon run`. Nothing is left out: the runner has the commands that
the tests call, and lets an unprivileged process create a user namespace.

Optional macOS portability checks live in their own workflow,
[`.github/workflows/ci-macos.yml`](../.github/workflows/ci-macos.yml), triggered on pushes to
`main`, pull requests, and `workflow_dispatch`. Keeping it separate lets Linux CI and merges
proceed even when GitHub's macOS runner pool has capacity shortages.

## See a change in the web app

The installed binary serves the copy of the web app embedded in it at build time, so it never
shows a change you make. To see one, run a debug build. It is built without embedded assets and
reads the web app from `web/dist` of its source tree at each request.

From the root of the repository:

```sh
moon run quadratique-web:build quadratique-cli:build
```

Then, from `apps/quadratique` (the Rust workspace, the folder with `Cargo.lock`), start that
build's server on a throwaway data folder, so that it neither touches your store nor competes with the installed
server:

```sh
export QUADRATIQUE_HOME="$(mktemp -d)"
target/debug/quadratique server start --ui 0   # starts this build's server and opens the web app
```

`--ui 0` takes a port the system chooses, so it does not compete with your own server's port. With
a desktop, the command opens the page with `xdg-open` (or `open` on macOS); without one, open the
`link` it gives.

While it runs, `moon run quadratique-web:dev` rebuilds `web/dist` whenever a source changes; reload
the page to see each build. Stop the server with `target/debug/quadratique server stop`, in the same
shell. A binary of any build serves another folder when the variable `QUADRATIQUE_WEB` names it in
the environment of the command that starts the server. Give an absolute path: the server runs in
its data folder and reads a relative path from there, so the page would answer 503.

## Releases

A pull request is squash-merged, and its title, which becomes the commit on `main`, is a
[Conventional Commit](https://www.conventionalcommits.org). Only `feat:` (a minor release) and
`fix:` (a patch release) make a release; `perf:`, `revert:`, `refactor:`, `chore:`, `docs:`,
`style:`, `ci:`, `test:` and `build:` do not. A breaking change (`!` after the type, or a
`BREAKING CHANGE:` footer) makes a release under any of these types: before 1.0.0, a minor one.

[release-please](https://github.com/googleapis/release-please) makes the releases from those
commits. The workflow [`.github/workflows/release.yml`](../.github/workflows/release.yml)
runs on every push to `main`:

1. release-please opens or updates the release pull request. It sets the new version in
   `Cargo.toml`, `Cargo.lock`, the three `package.json` files and the npm package's
   `npm/quadratique/package.json` (its version and the version of each platform package) together, and adds the changes to `CHANGELOG.md`. It writes the pull request again at every
   push (`always-update`), also when the push adds nothing to the changelog, so the pull request
   always contains `main`.
2. When that pull request is merged, release-please creates the tag `v<version>` on the merge
   commit and a draft GitHub release.
3. A job that checks out nothing names the release to finish: the release whose tag is `v` and
   the version that `.release-please-manifest.json` says at the pushed commit, found by its exact
   tag, even when release-please failed after it made the draft. It builds a draft only when the
   tag points at the commit that was released. A published release with its four files needs
   no build; a published release without them fails this job and is not changed. For a draft or
   a complete release, the job also names the commit to publish the crates from: the commit that
   the tag points at, which must be the commit that the release records as its target. A public
   release whose tag was moved fails this job, and nothing is published.
4. Linux binaries (`linux-binaries`) and the macOS binary (`macos-binary`) build in separate jobs
   from that commit by its SHA, after checking that the tag points at it: Linux on x86-64 and arm64
   on the oldest hosted Ubuntu (22.04), and macOS on arm64 on `macos-latest`. Each job builds the
   web app and the release binary with it inside, keeps the bare binary as a workflow artifact for
   npm, and holds no token. On Linux it also keeps the archive and its SHA-256 file
   (`install/package.nu` makes the archive) and prints the libraries and the newest glibc that the
   binary needs. macOS gets no archive yet: `package.nu` needs GNU tar and sha256sum (QUA-36).
   Because `macos-binary` is separate from `linux-binaries`, GitHub release publication and
   crates.io do not wait on `macos-latest`. Then "pack the npm packages" runs `npm/pack.mjs` once
   both `linux-binaries` and `macos-binary` succeed and keeps the four tarballs (one per platform,
   and `quadratique`) with `packages.json`, which records the integrity of each. It holds no token.
5. A last job, which checks out nothing and runs no project code, checks that the four files are
   there and that each archive matches its SHA-256 file. It works on the release by its ID and
   changes files only while the release is a draft: it removes any file whose name or digest is
   not one of the four, uploads the missing ones, checks the four digests, checks the tag again,
   and only then publishes the release. On a release that is already public it changes nothing:
   it succeeds when the four digests match and fails otherwise.
6. Once the release is public, or at once for a release that was already complete, three jobs
   publish the crates that crates.io lacks, `quadratique-core`, `quadratique-server` then
   `quadratique`, so that crates.io never holds back the release:
   - "crates to publish" reads crates.io's index and names the crates that lack the release's
     version. When all three are there, the next two jobs do not run.
   - "build the crates" checks out the tag's commit by its SHA, checks that all three crates have
     the release's version, builds the web app, stages it in the server crate and runs
     `preflight.nu` (the steps of the task `quadratique-server:preflight`, which moon does not
     run in a workflow), then runs `cargo package --workspace`, which builds each crate from its
     package, and records the SHA-256 of each package. It runs project code, so it holds no
     token.
   - "publish the crates to crates.io" runs the checkout, rustup and cargo, and no project code:
     no install script, no moon task, no build. It reads the index again, packages the missing
     crates with `cargo package --no-verify` and the staged web app of the build job, and stops
     unless each package has the SHA-256 that the build job recorded. Only then does it get a
     crates.io token through Trusted Publishing (`rust-lang/crates-io-auth-action`), which lasts
     30 minutes and is revoked when the job ends, and runs `cargo publish --no-verify`. cargo
     uploads the core first, then the server, waiting up to 60 seconds per dependency for the index
     to list it before uploading the crate that depends on it. Last, the index must record the
     recorded SHA-256 for all three crates.

   A crate version that the index already lists, with the recorded SHA-256, is skipped. When the
   index already lists all three crates, nothing is built and nothing compares their bytes. No job
   holds an App token and a crates.io token together, and no secret is stored for crates.io.
7. Once the release is public, "publish the npm packages" publishes the tarballs that npm lacks:
   the three platform packages first and `quadratique` last, so that `quadratique` never names a
   package that npm lacks. It checks out only `.prototools`, runs no project code and no package
   script (`npm publish --ignore-scripts` on each tarball), and checks each tarball against the
   integrity that the pack job recorded. A version that npm already holds with that integrity is
   skipped; with another one, the job fails and publishes nothing more. It runs only in a run that
   built the binaries: for a release that was already complete when the run started, it does not
   run. When it fails, run the failed jobs of the same run again: the artifacts are still there.

The workflow writes with tokens of a GitHub App, not with `GITHUB_TOKEN`: GitHub starts no
workflow for a tag that `GITHUB_TOKEN` pushes, and holds the checks of a pull request that it
opens. Each token is for this repository only: release-please's can write contents and pull
requests; the two other jobs' tokens can write contents only (a token needs write access to see a
draft release). The workflow reads the App's client ID from the repository variable
`RELEASE_APP_CLIENT_ID` and its private key from the secret `RELEASE_APP_PRIVATE_KEY`.

crates.io accepts the publish job's token because each crate has a Trusted Publishing
configuration on crates.io: repository owner `Hebilicious`, repository name `quadratique`,
workflow file `release.yml`, environment `crates-io`. That job runs in the repository's
environment `crates-io`, which accepts only runs on `main` and asks nobody for anything: no
reviewer, no wait. It exists because crates.io does not check the branch and this workflow also
runs on pull requests; GitHub refuses the environment to a pull request, so a pull request that
edits the workflow gets no crates.io token.

npm accepts the npm job the same way: each of the four packages (`quadratique`,
`@quadratique/linux-x64`, `@quadratique/linux-arm64`, `@quadratique/darwin-arm64`) has a trusted
publisher on npmjs.com with organization or user `Hebilicious`, repository `quadratique`, workflow
file `release.yml` and environment `npm`. The job runs in the repository's environment `npm`,
which accepts only runs on `main`. No npm token is stored. Trusted publishing needs npm 11.5.1 or
newer; the job uses the Node.js that `.prototools` pins, whose npm is newer. npm adds a
provenance statement to each version on its own.

npm lets you add a trusted publisher only to a package that exists. To add a new platform package,
publish its first version once by hand, from your machine, logged in to npm as an owner of the
organization `quadratique`, then add its trusted publisher:

```sh
npm login
nu apps/quadratique/npm/reserve.nu @quadratique/<platform>
npm trust github @quadratique/<platform> --file release.yml --repo Hebilicious/quadratique --env npm --allow-publish --yes
```

`reserve.nu` publishes version `0.0.0` of each package it is given, holding only a README that
says to install `quadratique`. npm asks for your second factor in the browser for each publish and
each trust. A new trusted publisher must publish once within two days, or npm drops it: add it
shortly before a release.

A pull request that changes the release workflow, its configuration, `.github/release-tests/`,
`install/` or `npm/` builds the archives and the npm packages too, as workflow artifacts, and releases nothing. It also runs
`node .github/release-tests/release-please.cjs`, which runs release-please as the pinned action
bundles it on this configuration and checks that it opens `chore(release): release <version>` and
that the merged pull request yields the draft release `v<version>`, and
`nu .github/release-tests/steps.nu`, which runs the jobs' scripts against a fake `gh`, a fake
crates.io index and a fake `cargo`. Both run locally too, with no token.

### When a release stops half-way

The release stays a draft until its publish job has attached and checked the four files, so a
failure never leaves a public release without its archives. The crates are published after the
release, so a crates.io failure never holds back the release's files.

- **A job failed** (a flaky runner, a network error, release-please after it made the draft): in
  the workflow run, use "Re-run failed jobs". The builds run again on the same commit, replace
  their artifacts, and the publish job replaces only the files that are wrong.
- **A crates job failed:** use "Re-run failed jobs". The publish job reads crates.io's index
  again and publishes only the crates that it does not list, so a run that published
  `quadratique-server` and `quadratique`. Before you run it again, look at
  `https://crates.io/crates/quadratique-core/<version>`,
  `https://crates.io/crates/quadratique-server/<version>` and
  `https://crates.io/crates/quadratique/<version>`: a version that crates.io shows but the job's
  log says is missing from the index is still on its way to the index; wait a minute. If the job
  fails at the token step, check the crate's Trusted Publishing configuration on crates.io
  (Settings, Trusted Publishing): it must name `Hebilicious`, `quadratique`, `release.yml` and
  `crates-io`. Also check that the repository's environment `crates-io` still allows `main`. If
  it stops because a package's SHA-256 is not the one the build job recorded, nothing was
  published: run all the jobs of the workflow again, not only the failed one. The GitHub release
  is already public with its files at this point; the crates jobs never change it.
- **The run is too old to re-run:** push any commit to `main` (a `docs:` or `chore:` one releases
  nothing). This works only while `.release-please-manifest.json` on `main` still names the
  stopped release: the workflow finishes the draft of the manifest's version, and publishes the
  crates that crates.io lacks at that version. Once a later release pull request is merged, the
  manifest names the later version, and a push works on that one only.
- **An older release stopped after the manifest moved on:** for its GitHub release, use the "By
  hand" steps below. For its crates, there is no way today: crates.io gives a token only to this
  workflow on `main`, and the workflow publishes only the manifest's version. Its crates stay
  unpublished unless the owner decides otherwise; the next release's crates are published as
  usual.
- **By hand**, if the workflow cannot run, in this order:
  1. On each platform: `git checkout refs/tags/v<version>`, `moon run quadratique-web:build`,
     then `nu apps/quadratique/install/build.nu apps/quadratique/web/dist apps/quadratique/target`
     and `nu apps/quadratique/install/package.nu <binary> <version> <target triple> <folder>`.
  2. Put the four files in one folder and check them there: `sha256sum --check --strict *.sha256`.
  3. Check that the release is still a draft:
     `gh release view v<version> --json isDraft --jq .isDraft` must print `true`. If it prints
     `false`, stop: do not change a public release's files.
  4. `gh release upload v<version> <the four files> --clobber`.
  5. Check the attached digests against the local files:
     `gh release view v<version> --json assets --jq '.assets[] | "\(.name) \(.digest)"'` must
     list exactly the four files, each with `sha256:` and the hash that `sha256sum` prints for it.
  6. Only then: `gh release edit v<version> --draft=false`.

## The crates

The command line, the server and its shared core are the crates `quadratique`, `quadratique-server` and
`quadratique-core`. All three inherit `publish = true` from `[workspace.package]`. Each crate
carries the files it reads at build time: the catalog JSON, the skill and the license are links in
the crate to the files of the repository, and `cargo package` copies their content.

The web app is embedded in every binary that people install, and in none that you build in the
repository without asking:

- A packaged crate, as crates.io serves it, embeds the copy of the built web app it carries in
  `server/web-dist` (ignored by git), which `moon run quadratique-server:stage-web` writes. Its
  `build.rs` fails, and says to stage it, when that copy is missing, and ignores
  `QUADRATIQUE_WEB_DIST`. It tells a package from the repository by `server/moon.yml`, which the
  package leaves out.
- In the repository, the release build (`install/build.nu`) asks for it with the feature
  `embedded-web`, which embeds the folder that `QUADRATIQUE_WEB_DIST` names, else `web/dist`.
- Any other build in the repository embeds nothing and reads `web/dist` at each request, as "See a
  change in the web app" describes.

`moon run quadratique-server:preflight` first builds the web app and stages it (it depends on
`stage-web`), then fails when a crate lacks the staged web app (or it is not the current build of
`web/dist`), the catalog JSON, a skill file or the licence. It also catches a checkout without
symbolic links, where git writes each link as a plain file holding a path. It is a task for a
person's machine: `stage-web` and `preflight` have `runInCI: false`, so in a workflow moon answers
"No tasks found" for them, and the Release workflow runs their steps itself.
`moon run quadratique-server:package-test` checks the preflight's cases and each case of
`build.rs`, on a copy of the crates that it stages and packages itself: it leaves this checkout's
`server/web-dist` as it was.

## What a maintainer does for a release

What a maintainer does for a release, and what happens on its own:

1. Merge pull requests into `main` with Conventional Commit titles (see "Releases"). When one of
   them releases, release-please opens or updates the release pull request on its own.
2. Review and merge the release pull request. The tag, the draft release, the archives and the
   publication of the release follow on their own; check that the run of the workflow
   `Release` is green and that the release lists four files.

The same run publishes both crates to crates.io (step 6 of "Releases"): no token from a person
is needed. Check that its job "publish the crates to crates.io" is green and that crates.io shows
the new version of `quadratique-core`, `quadratique-server` and `quadratique`. Release 0.2.0 is the first release
published this way; 0.1.0 was published by hand.
