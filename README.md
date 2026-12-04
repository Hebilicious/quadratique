# Quadratique

Quadratique is a local issue tracker for one human and many AI agents that work in the same git
repository. Agents claim issues, record what they did and finish them from their own worktrees.
The human follows the board in a web app, answers the issues that wait on a person, and reviews
the work. Quadratique watches the repository, so a merge moves the issue it names.

Quadratique is for a developer who runs several coding agents on one machine and wants one record
of who works on what, with no hosted service.

It has these parts:

- A server, written in Rust, that owns the store (doltlite) and listens only on `127.0.0.1`.
- The `quadratique` command line, and an MCP server for agents (`quadratique mcp`).
- A web app (Vue) that the server serves.
- A skill that `quadratique init` writes into a repository, so agents learn to use Quadratique.
- An install script that copies the binary, and starts and installs nothing.
- An evaluation harness that compares Quadratique with the trackers lific and Beads.

## Quick start

You need:

- Linux or macOS. On Linux, a systemd user manager (`systemctl --user status` answers) keeps the
  server running after a reboot; on macOS, launchd does.
- git, a C compiler and the zlib development files: the store engine is compiled from C. On
  Debian or Ubuntu: `sudo apt install git build-essential zlib1g-dev`.
- [proto](https://moonrepo.dev/proto), which installs the other tools at the versions that
  `.prototools` pins.

```sh
git clone https://github.com/Hebilicious/quadratique
cd quadratique
proto use                            # installs moon, Node.js, pnpm, Rust, Pkl, Java, Python and uv
pnpm install                         # installs the JavaScript dependencies
moon run quadratique-install:install   # builds the binary and installs it
```

To install a prebuilt binary instead, with no toolchain, see "Install from a release" in
[`apps/quadratique/README.md`](apps/quadratique/README.md).

The install puts the binary in `~/.local/bin/quadratique` (or `$XDG_BIN_HOME/quadratique`): that
folder must be on your `PATH`. Then three steps, each once:

1. Start the server, with the web app on port 4000 and the address your browser will use:

   ```sh
   quadratique server start --ui 4000 --origin http://quadratique.localhost
   ```

   It opens a link that lets this browser in (without a desktop, open the `link` it gives). Both
   flags are optional: with none, the server serves agents and commands only. Nothing is saved:
   the flags are the settings.
2. Keep it running after a reboot: paste the command of "Keep the server running after a reboot" in
   [`apps/quadratique/README.md`](apps/quadratique/README.md). It writes a systemd user unit (or a
   LaunchAgent on macOS) that runs `quadratique server start --foreground` with the same flags.
3. Tell Caddy, once, to send the address to the port:

   ```caddy
   http://quadratique.localhost {
   	reverse_proxy 127.0.0.1:4000
   }
   ```

The web app is then at `http://quadratique.localhost`. Agents that find no server running start it
themselves (`quadratique server start`, or the MCP tool `server.start`). Then, in the git
repository where your agents work:

```sh
quadratique init --key ABC --name "My project"
```

`init` writes the skill to `.agents/skills/quadratique/`, adds one line to `AGENTS.md` and creates
the project.

## Documentation

- [`apps/quadratique/README.md`](apps/quadratique/README.md): install, upgrade, uninstall, backups,
  security and agents in a sandbox.
- [`docs/development.md`](docs/development.md): how to develop, test and release Quadratique.
- [`tools/eval/README.md`](tools/eval/README.md): how Quadratique is evaluated,
  and a saved comparison with lific and Beads.
- [`docs/prd.md`](docs/prd.md): the product requirements: goals, data model, lifecycle and
  milestones.
- [`docs/decisions/`](docs/decisions/): the decision records.

## Repository layout

The repository is a [moon](https://moonrepo.dev/moon) workspace with a pnpm workspace. `apps/`
holds what ships and `tools/` what does not. The product is in `apps/quadratique/`, in five moon
projects: `quadratique-server`, `quadratique-cli`, `quadratique-catalog`, `quadratique-web` and
`quadratique-install`. The evaluation is the moon project `quadratique-eval`, in `tools/eval/`. Run every task
through moon from the root, for example `moon run quadratique-server:test`.

## License

MIT. See [`LICENSE`](LICENSE).
