# 0005. An explicit start, and a proxy origin for the web app

Date: 2026-12-03

Status: accepted (QUA-99). Supersedes the parts of
[0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md) about the on-demand start,
`serve` and its take-over, the kept port, and strict mode. The rest of 0004 stands: the socket,
the home policy, the states of §2, the stop by generation, the pairing and the token per data
folder, and no service in the product.

## Context

After 0004, any command started the server when none answered. `quadratique serve --take-over`
ran it in the foreground for a supervisor, and first stopped a server that a command had started.
The web app's port was kept in `server.port` and asked for again at each start, or chosen by the
system when another program held it. Strict mode (`quadratique server strict on`) gave a fresh
port and a new token at each start, for a machine whose other accounts are not trusted. The web
app answered only under its numeric address, `127.0.0.1:<port>`.

The owner reaches the web app through Caddy at `http://quadratique.localhost`. That setup did not
work well:

| # | Problem |
| --- | --- |
| P1 | The proxy needs a fixed target. The kept port is fixed only while no other program takes it; then the server moves, and the proxy points at nothing. |
| P2 | The server answered only its numeric `Host`, so a request through the proxy, with `Host: quadratique.localhost`, got `403`. |
| P3 | An implicit start takes no flags. A server that a command started has the settings that were saved, or none; a setting given to one start had to be saved for the next one, behind the user's back. |
| P4 | A unit had to stop a server that a command started first (`--take-over`), and a command could start a second kind of server while the unit was down. |
| P5 | A new install had many steps and settings: `ui --open`, the kept port, strict mode, and a unit that the person wrote from a template. |

The owner's goal, in their words: "there should be exactly 3 actions for a new install: start the
server with the ui with a single command; set a systemd service so that the server and ui persist
between reboots with a single command; configure caddy ONCE so that the custom url works."

## Decision

The owner's decisions (2026-12-03, QUA-99) are fixed:

1. **Starting the server is explicit, and in one place.** `quadratique server start` (the
   capability `server.start`) is the only way to start it. No other command or MCP tool starts
   one. In the owner's words: "if the service needs to be started with `quadratique start` first,
   so be it". An implicit start cannot take server flags, and the server may gain flags later.
   Nothing is saved behind the user's back: the flags you pass are the settings.
2. **Strict mode is removed.** In the owner's words: "useless, get rid of that".
3. **Any origin name is accepted.** The browser's token is the protection. The server does not
   check that the origin's name is local (no `.localhost`-only rule).
4. **An explicit port.** `--ui <port>` names the web app's port on the command, and so in the
   unit, so that the proxy's target never moves. The kept port and its machinery go.
5. **Every command is a catalog capability**, `server.start` and `server.pair` included.
6. **The product installs no service.** The decision of pull request #59 stands. The README gives
   the unit, and the LaunchAgent, as one command that the person pastes once.
7. **Agents keep working without a human.** When no server runs, an agent starts it itself:
   `quadratique server start`, or the MCP tool `server.start`, with no input.

### The commands

| Command | What it does |
| --- | --- |
| `server start [--ui <port>] [--origin <url>]` | Starts the server in the background and answers once it serves: `started: true`, `pid`, `log`. With `--ui`, also `ui`, `web` (the address to open: the origin when given, else `http://127.0.0.1:<port>/`), `origin` when given, and a pairing link (`url`, `link`, `opened`). |
| `server start --foreground [--ui <port>] [--origin <url>]` | Runs the server in this process until SIGINT, SIGTERM or a stop request, for systemd or launchd. Its identity says `started: foreground`; the background child says `background`. |
| `server pair` | A pairing link from the running server. `NoUi` when it runs without `--ui`. |
| `server status`, `server stop`, `server sign-out` | As in 0004, without `addressKept`, `lasting` or strict. None starts a server. |
| every other command, and `init` | With no server: exit 4, "No Quadratique server runs. Run `quadratique server start`, then run this command again." |
| `quadratique mcp` | Starts with no server. Its tools, with none, answer that no server runs and to call `server.start` with no input. |

Removed: `serve`, `serve --take-over`, `serve --port`, `ui`, `ui --open`, `server strict on` and
`off`, the files `server.port`, `served-ports` and `strict`, the identity's `addressKept`, and the
per-start bearer of strict mode. Under the rule "No code for earlier releases" (`AGENTS.md`), those
files left in a data folder are ignored, and nothing reads them.

### The guard of the web app

The TCP listener opens at the start of the server when, and only when, it has `--ui`. It accepts
three pairs of `Host` and `Origin`, and gives `403` to every other request:

| Pair | `Host` | `Origin`, when the request has one |
| --- | --- | --- |
| The numeric address | `127.0.0.1:<port>` | `http://127.0.0.1:<port>` |
| `localhost` | `localhost:<port>` | `http://localhost:<port>` |
| The proxy origin (with `--origin`) | the origin's authority, such as `quadratique.localhost` | the origin, such as `http://quadratique.localhost` |

A request names one `Host`, and its `Origin` must be the origin of that `Host`: a page of the proxy
origin calls under the proxy origin, never under the numeric address. Caddy passes `Host` and
`Origin` on as the browser sent them, so a plain `reverse_proxy 127.0.0.1:<port>` works.

Any name is accepted as an origin, because the name does not protect the data: `/web`, `/webmcp`
and their live channel need the token in every case, and a page served under a name that another
party controls still gets no token without a pairing code. A rule that accepts only `.localhost`
would refuse a real setup (a name on the tailnet, a name in `/etc/hosts`) and add nothing the token
does not already give.

`localhost` was refused at first: it may resolve to `[::1]`, where another account could listen on
the same port number while the server held only `127.0.0.1`. A bookmark of
`http://localhost:<port>` could then reach that account's page, which could read what the browser
saved for that origin, the token included. The server now also binds the same port of `[::1]`,
without listening, when the machine has IPv6 loopback, so no other account can listen there, and
it accepts `localhost:<port>` (QUA-146). A port that another program holds on `[::1]` is
`PortInUse`. An origin that the person names with `--origin` is different: the person chose where
it points, and the proxy in front of it.

`--origin` needs `--ui` (exit 3). The origin is `http` or `https`, a host, and a port when it is
not the scheme's own; one with a path, a query, a fragment or a user name is refused (exit 3).

### The implementer's choices

These were not decided by the owner. The implementer chose them, for the reasons given.

1. **Which running server satisfies `server start`.** With no flags, any running server is fine:
   `started: false`. With flags, a server with the same flags is fine (`started: false`), and a
   server with other flags is refused with `RunsWithOtherSettings`, which says to run
   `server stop` first. `--ui 0` lets the system choose a port, and matches any running UI port
   with the same origin. Reason: an agent that starts the server with no input must never fail
   because a person started it with flags, and a person who asks for flags must never get a server
   without them in silence. `--ui 0` serves tests and one-off servers, where the port does not
   matter.
2. **`--foreground` refuses any running server** (`AlreadyRunning`, exit 1) instead of taking it
   over. Reason: the process that a supervisor runs must be the server itself, and a server that a
   person started on purpose is never stopped behind their back. With no implicit start, the only
   server a unit can meet is one a person started. The unit command in the README therefore runs
   `quadratique server stop` before `systemctl --user enable --now`, so that step 1 then step 2
   work in that order. This replaces what `serve --take-over` protected.
3. **When a link is opened.** `server start --ui` opens the pairing link only when there is a
   desktop: `DISPLAY` or `WAYLAND_DISPLAY` set and not empty on Linux, always on macOS. It always
   returns the link. A server that runs already gives no link; `server pair` gives one. A
   foreground start makes no link. Reason: a terminal on a desktop should need nothing more, a
   terminal over SSH must not try to open a browser, and a boot should neither open a browser nor
   write a pairing code into a log.
4. **`upgrade` starts no server.** It stops a server that ran the replaced binary. For a background
   server it gives the `server start` command with that server's flags; for a foreground server it
   says to restart the unit, the LaunchAgent, or the terminal's command. Reason: decision 1, and
   the upgrade cannot know which supervisor runs a foreground server.
5. **`quadratique mcp` starts with no server**, and its tools say to call `server.start`. Reason:
   decision 7. A harness starts the MCP server before any work, so an MCP server that refused to
   start would leave the agent with no way to start Quadratique.
6. **Exit statuses.** Status 5 still means a data folder or a store that the server refuses, so a
   unit keeps `RestartPreventExitStatus=5`. `RunsWithOtherSettings`, `AlreadyRunning` and
   `PortInUse` exit with status 1. Reason: a unit restarts on status 1, which is right for a port
   that another program held for a moment, and stops on 5, which no restart can fix.

### A new install

1. `quadratique server start --ui 4000 --origin http://quadratique.localhost`.
2. One pasted command writes `~/.config/systemd/user/quadratique.service` with
   `ExecStart=<absolute path> server start --foreground --ui 4000 --origin http://quadratique.localhost`,
   `Restart=on-failure`, `RestartPreventExitStatus=5` and `WantedBy=default.target`, then runs
   `quadratique server stop; systemctl --user daemon-reload && systemctl --user enable --now quadratique.service`.
   On macOS, the same command writes the LaunchAgent `~/Library/LaunchAgents/quadratique.plist`
   (label `quadratique`) and loads it with `launchctl bootstrap`.
3. Caddy, once: `http://quadratique.localhost { reverse_proxy 127.0.0.1:4000 }`.

## Consequences

- The proxy's target never moves (P1), and the web app answers through it (P2).
- A start's settings are its flags, and nothing is saved (P3). A server that an agent started with
  no input has no web app; a person who wants one stops it and starts it with `--ui`, or lets the
  unit run it.
- A unit needs no take-over (P4): `--foreground` refuses a running server, and the pasted command
  stops the server of step 1 first.
- A new install is three commands (P5).
- Every command except `server start` fails when no server runs. After a reboot without a unit,
  the first command of a person says to run `server start`; an agent starts the server itself.
- A unit that releases 0.1 to 0.3 wrote runs `serve --take-over`, which no longer exists. It fails
  at its next start, with status 2 from the command line, and `Restart=on-failure` tries it again.
  Under "No code for earlier releases" nothing detects it: the person replaces it with the unit of
  the README.
- With a fixed port and no strict mode, the residual risk of 0004's §4 remains for a machine with
  other accounts: while the server is down, another account can bind the port and serve a page to
  a bookmark. The fix is the same, without strict mode: `quadratique server sign-out`, and clear
  the site data of that origin in the browser. A proxy changes nothing here: it sends a bookmark's
  requests to whatever listens on the port.

## What this supersedes in 0004

| 0004 | Now |
| --- | --- |
| Decision 7 and decision 8: the kept port by default, and strict mode as the opt-in | No kept port and no strict mode. `--ui <port>` names the port. |
| §2: "every start holds `start.lock`: an on-demand start, `quadratique serve`, and `serve --take-over`", and the columns "ensure (every command)" and "`serve --take-over`" of the state table | Every start is `server start`, background or foreground, and holds `start.lock`. A command that finds no server fails; `--foreground` refuses a running server. |
| §3, "Start: on demand, by any command", and "Started with `serve`" | `server start` only. A foreground server is restarted the way it was started. |
| §4, "Port policy", and the strict column of the threat analysis | Removed. The rest of the threat analysis stands for the fixed port. |
| §4, "Routes on TCP": only the exact numeric `Host` | The numeric pair, the `localhost` pair (QUA-146), and the proxy origin's pair with `--origin`. |
| §4, the pairing contract's `ui` and `ui --open`, strict's per-start bearer | `server start --ui` and `server pair`; one bearer per data folder only. |
| §4, "When the listener opens" (QUA-58): at the start when `web-token` exists, else at the first pairing | At the start when, and only when, the server has `--ui`. |
| §6, `serve --take-over` for a 0.2 upgrader, and the leftover unit | Removed under "No code for earlier releases". |
