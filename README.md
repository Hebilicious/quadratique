<div align="center">

# 🟪 Quadratique

**An issue tracker for one human and many AI agents — local on your machine or hosted for your team.**

[![CI](https://github.com/Hebilicious/quadratique/actions/workflows/ci.yml/badge.svg)](https://github.com/Hebilicious/quadratique/actions/workflows/ci.yml)
[![npm](https://img.shields.io/npm/v/quadratique)](https://www.npmjs.com/package/quadratique)
[![crates.io](https://img.shields.io/crates/v/quadratique)](https://crates.io/crates/quadratique)
[![Release](https://img.shields.io/github/v/release/Hebilicious/quadratique)](https://github.com/Hebilicious/quadratique/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Linux](https://img.shields.io/badge/Linux-FCC624?logo=linux&logoColor=black)
![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-B7410E?logo=rust&logoColor=white)
![Vue](https://img.shields.io/badge/Vue-4FC08D?logo=vuedotjs&logoColor=white)
![MCP](https://img.shields.io/badge/MCP-server-111111)
[![AcidCat](https://img.shields.io/badge/built_with-AcidCat-ff69b4)](https://github.com/Hebilicious/acidcat)
[![SQLite](https://img.shields.io/badge/store-SQLite-003B57?logo=sqlite&logoColor=white)](https://sqlite.org)
![Moon](https://img.shields.io/badge/monorepo-moon-6E56CF)

</div>

> [!NOTE]
> Upgrade the command line, the server, the web app and the skill together. Upgrading from `0.x` DoltLite (`workspace.db`)? See `quadratique-migrate-doltlite` in [`apps/quadratique/README.md`](apps/quadratique/README.md#backups).

## ✨ Why Quadratique

You run several coding agents across worktrees or machines and need one record of who works on what. Quadratique runs **locally** on your machine (over a Unix socket and `127.0.0.1`) or **hosted** (Docker / VPS or Cloudflare Workers + Durable Objects), and local and hosted repositories coexist on the same machine:

| Who | What they do |
| --- | --- |
| 🤖 Agents | Find ready work, claim an issue, write notes and finish the issue, from their own worktree |
| 🧑 You | Follow the board in the web app, answer the issues that wait on a person, review the work |
| 🌿 git | A merge moves the issue that the commit names (`Refs: ABC-12`) to merged. When the checks of that commit pass (via `gh` locally or forge webhooks when hosted), the issue moves to done |

## 🔄 How an issue moves

```mermaid
flowchart LR
  todo["📋 Todo"] -- "agent claims" --> progress["🛠️ In progress"]
  progress -- "agent finishes" --> review["👀 In review"]
  review -- "you merge" --> merged["🌿 Merged"]
  merged -- "deploy or check" --> done["✅ Done"]
  progress -. "agent releases" .-> todo
```

Two claims on one issue cannot both win. After the merge, a project can add more statuses, for
example a deploy, before done.

## 🚀 Start with a prompt

The quickest start: ask your coding agent. Open the agent in the repository where you want
Quadratique, and paste this prompt:

```text
Set up Quadratique (https://github.com/Hebilicious/quadratique) as the issue tracker for this project.
```

For a **hosted workspace**, sign in once first (`quadratique login --url https://...`) and include your workspace URL in the prompt so the agent runs `QUADRATIQUE_WORKSPACE=https://... quadratique init`. The agent reads this README and does the steps of [Install](#-install) and
[Set up a repository](#-set-up-a-repository). Read what it changes before you accept it.

## 📦 Install

You need Linux or macOS. On Linux, use a systemd user manager. On macOS, launchd does the same job.
Support for Windows is in progress.

### 1. Get the binary

Choose one method:

| Method | Command | Notes |
| --- | --- | --- |
| npm | `npm install --global quadratique` | Linux on x86-64 and arm64, macOS on arm64. Needs Node.js 18 or newer |
| mise | `mise use -g github:Hebilicious/quadratique` | Linux, x86-64 and arm64 |
| cargo | `cargo install quadratique` | Linux and macOS. Builds from source: needs Rust, a C compiler and the zlib development files |
| Release archive | See [Install from a release](apps/quadratique/README.md#install-from-a-release) | Linux, x86-64 and arm64. Checks the SHA-256 |
| From source | See [Build from source](#build-from-source) | Linux and macOS |

Every prebuilt binary has the web app inside it. Prebuilt binaries for macOS on x64 are in
progress: on that platform, use cargo or build from source.

The release archive and the build from source put the binary in `~/.local/bin/quadratique` (or
`$XDG_BIN_HOME/quadratique`). That folder must be on your `PATH`. npm, mise and cargo put the
command on your `PATH` themselves.

### 2. Start the server

```sh
quadratique server start --ui 4000 --origin http://quadratique.localhost
```

- `--ui 4000` serves the web app on port 4000.
- `--origin` is the address that your browser uses.
- The command opens a link that lets this browser in. With no desktop, open the `link` that it
  prints, in 60 seconds or less.

Both flags are optional. With no flag, the server serves only agents and commands. The server saves
no settings: the flags are the settings.

### 3. Keep the server running after a reboot

Paste the command in
[Keep the server running after a reboot](apps/quadratique/README.md#2-keep-the-server-running-after-a-reboot).
It writes a systemd user unit (Linux) or a LaunchAgent (macOS) with the same flags.

### 4. Give the web app its own address

Tell your reverse proxy to send the address to the port. With [Caddy](https://caddyserver.com):

```caddy
http://quadratique.localhost {
	reverse_proxy 127.0.0.1:4000
}
```

Open `http://quadratique.localhost`. ✅

## 🗂️ Set up a repository

In the git repository where your agents work:

```sh
quadratique init --key ABC --name "My project"
```

For a **hosted workspace**, after you sign in once on the machine (`quadratique login --url https://...`), agents onboard a new repository with:

```sh
QUADRATIQUE_WORKSPACE=https://... quadratique init --key ABC --name "My project"
```

`init` does three things:

1. It writes the skill to `.agents/skills/quadratique/SKILL.md`. The skill teaches agents the
   workflow.
2. It adds one line to `AGENTS.md` that points agents to the skill.
3. It creates the project `ABC`, bound to the repository (and, when hosted, caches its canonical remotes in `$XDG_CONFIG_HOME/quadratique/workspaces.json` so later commands in that repo auto-route remotely while your other repositories stay local).

`init` makes no commit. Its answer gives the `git add` and `git commit` commands to run.

In local mode, an agent that finds no server starts one itself (`quadratique server start`, or the MCP tool `server.start`). Never start a local server for a hosted workspace.

## 🧩 What is in the box

```mermaid
flowchart LR
  agents["🤖 Agents<br/>quadratique CLI · MCP"] -- "Unix socket" --> server
  web["🌐 Web app<br/>Vue Vapor · Effect · XState"] -- "HTTP + token<br/>live channel" --> server
  server["🦀 Quadratique server<br/>Rust · AcidCat"] --> store[("🗃️ SQLite<br/>one file, append-only event log")]
  server -. "reads refs and commit messages" .-> git["🌿 git repository"]
```

One process, the **server**, owns everything. Every other part is a client of it.

| Part | What it is |
| --- | --- |
| 🦀 **Server** | Rust, on Tokio and hyper. It holds the issue lifecycle: ready work, atomic claims, statuses, relations. It is the only process that opens the store. It listens on a Unix socket for commands, and on `127.0.0.1` for the web app only when you start it with `--ui` |
| 🗃️ **Store** | Plain [SQLite](https://sqlite.org) with an append-only event log and periodic compressed snapshots, in one file. Each mutation records its author, timestamp, operation, reason and structural patch in sequence. So each issue has its full history: who changed what, when, and the exact field diff |
| 🐱 **Catalog** | [AcidCat](https://github.com/Hebilicious/acidcat) describes every operation of Quadratique once, in Pkl: its input, its output and its failures. The server, the command line, the MCP tools and the web app all use this one catalog. So a command and the MCP tool of the same name take the same input and give the same errors |
| 💻 **Command line** | `quadratique`. A thin client of the server. Every command prints JSON. `quadratique --help` lists them |
| 🤖 **MCP server** | `quadratique mcp`. It gives agents the same operations as MCP tools. An agent that finds no server starts one with the tool `server.start` |
| 🌐 **Web app** | Vue Vapor, Effect, XState and joki-ui. List, board and issue pages with live updates. The binary has it inside. A browser gets in once, with a one-time link, and keeps its token |
| 🌿 **git watcher** | The server reads the refs and the commit messages of each repository. It never writes to them. A commit with `Refs: ABC-12` that lands on the default branch moves the issue to merged, even after a squash. When every check of that commit passes on GitHub, the issue moves on to the workflow's `checks` status (`done` by default). The server reads the checks with the [GitHub CLI](https://cli.github.com) (`gh`): it must be installed and signed in where the server runs. Without `gh`, or for a repository that is not on github.com, the issue stays in merged until someone moves it |
| 📘 **Skill** | The text that `quadratique init` writes into a repository, so that agents learn the workflow |

## 💡 Inspiration

Quadratique takes ideas from these trackers. [`docs/prd.md`](docs/prd.md) lists what it takes and
what it leaves.

| Tracker | What Quadratique takes from it |
| --- | --- |
| [Linear](https://linear.app) | Status categories with named statuses inside them, priority 0 to 4, sub-issues, `blocks` relations, and a list and board that you use with the keyboard |
| [Beads](https://github.com/gastownhall/beads) | A dependency graph where only some links block, "ready" as the main query, the atomic claim, `discovered-from` links, and one store for all worktrees |
| [lific](https://github.com/VoidNullable/lific) | One server that owns one database, a web app and MCP built in, an identity for each agent, and closing an issue with evidence |

Quadratique adds what none of them has: it knows git and worktrees, an issue lives on after the
merge, and every change is a database commit with its diff. The
[evaluation](tools/eval/README.md) runs the same agent sessions on Quadratique, lific and Beads, and
compares the results.

## 📚 Documentation

| Document | Contents |
| --- | --- |
| [`apps/quadratique/README.md`](apps/quadratique/README.md) | Install, upgrade, uninstall, backups, security, agents in a sandbox |
| [`docs/development.md`](docs/development.md) | How to develop, test and release Quadratique |
| [`tools/eval/README.md`](tools/eval/README.md) | How Quadratique is evaluated, and a saved comparison with lific and Beads |
| [`docs/prd.md`](docs/prd.md) | The product requirements: goals, data model, lifecycle and milestones |
| [`docs/decisions/`](docs/decisions/) | The decision records |

## 🛠️ Development

### Build from source

You need:

- git, a C compiler and the zlib development files. The store engine is compiled from C. On Debian
  or Ubuntu: `sudo apt install git build-essential zlib1g-dev`.
- [proto](https://moonrepo.dev/proto). It installs the other tools at the versions that
  `.prototools` pins.

```sh
git clone https://github.com/Hebilicious/quadratique
cd quadratique
proto use                              # installs moon, Node.js, pnpm, Rust, Pkl, Java, Python, uv and Nushell
pnpm install                           # installs the JavaScript dependencies
moon run quadratique-install:install   # builds the binary and copies it to ~/.local/bin
```

Then go to [2. Start the server](#2-start-the-server).

### Layout

The repository is a [moon](https://moonrepo.dev/moon) workspace with a pnpm workspace. `apps/`
holds Quadratique itself, and `tools/` holds support and evaluation tools.

| Project | Folder | Contents | Ships |
| --- | --- | --- | --- |
| `quadratique-core` | `apps/quadratique/core` | The Tokio-free, wasm-compatible domain rules, store logic and AcidCat application | ✅ crates.io |
| `quadratique-server` | `apps/quadratique/server` | The native server (local socket + hosted TLS/OAuth/proxy modes) and SQLite driver | ✅ crates.io, Dockerfile / compose |
| `quadratique-cli` | `apps/quadratique/cli` | The command line and the MCP server | ✅ crates.io, npm, release archives |
| `quadratique-worker` | `apps/quadratique/worker` | The Cloudflare Worker + Durable Object host (with `worker-tx-shim`) | ☁️ Cloudflare Workers (`wrangler`) |
| `quadratique-catalog` | `apps/quadratique/catalog` | The AcidCat catalog, shared by the server and the web app | ✅ inside the binary & worker |
| `quadratique-web` | `apps/quadratique/web` | The web app | ✅ inside the binary & worker |
| `quadratique-install` | `apps/quadratique/install` | The build, package and install scripts | ✅ release archives |
| `quadratique-npm` | `apps/quadratique/npm` | The npm packages | ✅ npm |
| `quadratique-migrate-doltlite` | `tools/migrate-doltlite` | One-time `0.x` DoltLite (`workspace.db`) exporter for `1.0.0` SQLite import | ✅ crates.io |
| `quadratique-eval` | `tools/eval` | The evaluation harness (local and Cloudflare multiplayer) | ❌ |

Run every task through moon from the root, for example `moon run quadratique-server:test`.
[`docs/development.md`](docs/development.md) lists the tasks.

## 📄 License

MIT. See [`LICENSE`](LICENSE).
