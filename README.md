<div align="center">

# 🟪 Quadratique

**A local issue tracker for one human and many AI agents in the same git repository.**

[![CI](https://github.com/Hebilicious/quadratique/actions/workflows/ci.yml/badge.svg)](https://github.com/Hebilicious/quadratique/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/quadratique)](https://crates.io/crates/quadratique)
[![Release](https://img.shields.io/github/v/release/Hebilicious/quadratique)](https://github.com/Hebilicious/quadratique/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Linux](https://img.shields.io/badge/Linux-FCC624?logo=linux&logoColor=black)
![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-B7410E?logo=rust&logoColor=white)
![Vue](https://img.shields.io/badge/Vue-4FC08D?logo=vuedotjs&logoColor=white)
![MCP](https://img.shields.io/badge/MCP-server-111111)
![Moon](https://img.shields.io/badge/monorepo-moon-6E56CF)

</div>

> [!WARNING]
> Quadratique is experimental and `0.x`. A minor release can change the commands and the store.
> Upgrade the command line, the server, the web app and the skill together.

## ✨ Why Quadratique

You run several coding agents on one machine. Each agent works in its own worktree. You need one
record of who works on what. You do not want a hosted service.

Quadratique gives you that record:

| Who | What they do |
| --- | --- |
| 🤖 Agents | Find ready work, claim an issue, write notes and finish the issue, from their own worktree |
| 🧑 You | Follow the board in the web app, answer the issues that wait on a person, review the work |
| 🌿 git | A merge moves the issue that the commit names (`Refs: ABC-12`). You do nothing |

Everything stays on your machine. The server listens only on `127.0.0.1`.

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

The agent reads this README and does the steps of [Install](#-install) and
[Set up a repository](#-set-up-a-repository). Read what it changes before you accept it.

## 📦 Install

You need Linux or macOS. On Linux, use a systemd user manager. On macOS, launchd does the same job.

### 1. Get the binary

Choose one method:

| Method | Command | Notes |
| --- | --- | --- |
| mise | `mise use -g github:Hebilicious/quadratique` | Linux, x86-64 and arm64 |
| cargo | `cargo install quadratique` | Linux and macOS. Builds from source: needs Rust, a C compiler and the zlib development files |
| Release archive | See [Install from a release](apps/quadratique/README.md#install-from-a-release) | Linux, x86-64 and arm64. Checks the SHA-256 |
| From source | See [Build from source](#build-from-source) | Linux and macOS |

The binary goes to `~/.local/bin/quadratique` (or `$XDG_BIN_HOME/quadratique`). That folder must
be on your `PATH`. The mise method puts its own folder on your `PATH`.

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

`init` does three things:

1. It writes the skill to `.agents/skills/quadratique/SKILL.md`. The skill teaches agents the
   workflow.
2. It adds one line to `AGENTS.md` that points agents to the skill.
3. It creates the project `ABC`, bound to the repository.

`init` makes no commit. Its answer gives the `git add` and `git commit` commands to run.

An agent that finds no server starts one itself (`quadratique server start`, or the MCP tool
`server.start`).

## 🧩 What is in the box

| Part | What it is |
| --- | --- |
| 🦀 Server | Rust. It owns the store (doltlite) and keeps the full history of each issue |
| 💻 Command line | `quadratique`. Every command prints JSON. `quadratique --help` lists them |
| 🤖 MCP server | `quadratique mcp`, for agents that use MCP tools |
| 🌐 Web app | Vue. List, board and issue pages, with live updates. The server serves it |
| 📘 Skill | The text that `quadratique init` writes, so that agents learn the workflow |
| 📊 Evaluation | A harness that compares Quadratique with the trackers lific and Beads |

## 📚 Documentation

| Document | Contents |
| --- | --- |
| [`apps/quadratique/README.md`](apps/quadratique/README.md) | Install, upgrade, uninstall, backups, security, agents in a sandbox, development and tests |
| [`apps/quadratique/eval/README.md`](apps/quadratique/eval/README.md) | How Quadratique is evaluated, and a saved comparison with lific and Beads |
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
proto use                              # installs moon, Node.js, pnpm, Rust, Pkl, Java, Python and uv
pnpm install                           # installs the JavaScript dependencies
moon run quadratique-install:install   # builds the binary and copies it to ~/.local/bin
```

Then go to [2. Start the server](#2-start-the-server).

### Layout

The repository is a [moon](https://moonrepo.dev/moon) workspace with a pnpm workspace. The product
is in `apps/quadratique/`, in six moon projects:

| Project | Contents |
| --- | --- |
| `quadratique-server` | The server and the store |
| `quadratique-cli` | The command line |
| `quadratique-catalog` | The AcidCat catalog of the commands, shared by the server and the web app |
| `quadratique-web` | The web app |
| `quadratique-install` | The install script |
| `quadratique-eval` | The evaluation harness |

Run every task through moon from the root, for example `moon run quadratique-server:test`.

## 📄 License

MIT. See [`LICENSE`](LICENSE).
