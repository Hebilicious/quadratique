# 0005. A saved port and origin, no strict mode, and a service command

Date: 2026-11-29

Status: accepted by the owner's words (QUA-99). Supersedes, in
[0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md): decision 4 ("the service leaves the product"),
decision 8 and the strict setting of §4 ("Port policy", the per-start bearer), and the rule of §4 that only
`127.0.0.1:<port>` is a valid `Host`. The rest of 0004 stands.

## Context

The owner wants to reach the web app through Caddy at `http://quadratique.localhost`. Record 0004 refused that by
design: every request on TCP needed `Host: 127.0.0.1:<port>`, `POST /session` needed `Origin:
http://127.0.0.1:<port>`, and the link of `quadratique ui` named that address, so the browser saved its token there.

A first design (pull request 64, first revision) added `quadratique server origin set|clear`, accepted only names
under `.localhost`, and made the origin and strict mode refuse each other. The owner rejected it as too complicated:

> there should be exactly 3 actions for a new install: start the server with the ui with a single command; set a
> systemd service so that the server and ui persist between reboots with a single command; configure caddy ONCE so
> that the custom url works.

The owner's decisions (2026-11-29) are fixed:

1. No separate commands for settings: "you don't need 2 commands when a flag is enough". The origin and the port are
   flags, saved and reused.
2. Strict mode is "useless, get rid of that": `server strict on|off`, the bearer made per start, and the fresh ports
   of `served-ports` go, with their documentation and tests.
3. The origin may name any host: the browser's token is the protection.
4. "just pass an explicit port and then re-use it": the port is explicit and kept, so the proxy's target never moves.
5. Installing the service is one command. This reverses 0004's decision 4.

Caddy's documentation of `reverse_proxy`: "By default, Caddy passes through incoming headers—including Host—to the
backend without modifications", except three `X-Forwarded-*` headers that it sets. `Origin` passes the same way, and a
`text/event-stream` answer is flushed at once. So the server must accept the name the browser used.

## Decision

**The three actions.**

| Action | Command | What it does |
| --- | --- | --- |
| 1 | `quadratique ui --open --port 4000 --origin http://quadratique.localhost` | starts the server if none runs, saves both flags, pairs the browser at the origin |
| 2 | `quadratique service install` | writes, enables and restarts a systemd user unit (a LaunchAgent on macOS) that runs this binary's `serve --take-over` |
| 3 | one Caddy site, `reverse_proxy 127.0.0.1:4000` | the README shows it; `server status` gives the target as `address` |

**Saved flags.** `ui` and `serve` take `--port <port>` and `--origin <origin>`. Each one given is written to the data
folder before the server is asked for anything: `server.port` (the file that already kept the port) and `origin`.
Every start reads both: a server that a command starts, `serve` in the unit, and `ui` without flags. So the unit names
no flag that could go out of date. `--port 0` forgets the saved port; `--origin ""` forgets the origin.

**A running server applies them at the next pairing.** `POST /server/pair` first reads both files again. The origin
changes at once. A saved port that differs from the one the listener has, and from the one the server read before,
makes the listener move: it binds the new port, serves there, then closes the earlier listener and its connections. A
port that another program holds refuses the pairing with the reason, and the web app stays where it was. So `ui
--port` never restarts a server that a unit owns, and the code it hands out always belongs to the server that answers.

**The port.** With none saved, the first start takes a port the system chooses and saves it (as 0004's kept port
did). A fixed default port was considered and not taken: every data folder would ask for the same one, so two homes on
one machine, and the tests, which run many servers at once, would compete for it. When another program holds the
saved port at a start, the server takes a port the system chooses for that start only, says so in its log, and does
not overwrite `server.port`: the next start asks for the saved port again, so a proxy's target does not move.

**The origin.** `http` or `https`, a host (a name, an IPv4 address, or an IPv6 address in brackets), and a port when it
is not the scheme's own; no user name, path, query or fragment. The scheme and the host are lowered, and a port of 80
for `http` or 443 for `https` is dropped, as browsers drop it. The guard (`web.rs` `SameOrigin`) accepts two pairs and
nothing else: `Host` `127.0.0.1:<port>` with `Origin` `http://127.0.0.1:<port>`, and `Host` the origin's authority
with `Origin` the origin. A page of one calling under the other's `Host` is refused. The other rules of 0004 §4 (one
`Host` header, an absolute-form request line of the same authority, one `Origin` at most, the bearer on the data
targets) stand. `ui` links to `<origin>/#pair=<code>`, so the browser keeps its token at the origin it uses. The
identity keeps `web` as `http://127.0.0.1:<port>/`, which `addressKept` and older command lines read, and gains
`origin`; `server status` gives the origin as `web` and the numeric address as `address`.

**No strict mode.** The bearer is one per data folder, always kept in `web-token`. A data folder that has a `strict` or
`served-ports` file from an earlier build keeps them, unread.

**The service.** On Linux, `service install` writes `$XDG_CONFIG_HOME/systemd/user/quadratique.service` (else
`~/.config/…`), the path that releases 0.1 to 0.3 used, so it replaces their unit. The unit runs `"<this binary>" serve
--take-over`, carries `QUADRATIQUE_HOME` and `XDG_DATA_HOME` from the installer's environment when they are set,
restarts after a failure but not after status 5 (a refused data folder), and is wanted by `default.target`. Then
`systemctl --user daemon-reload`, `enable`, and `restart` (which starts a stopped unit and moves a running one to the new
file). The answer says whether it starts at login or at boot (`loginctl show-user <uid> --property=Linger`), and gives
`loginctl enable-linger` for boot. `service uninstall` runs `disable --now`, removes the file and reloads. On macOS the
same commands write and load `~/Library/LaunchAgents/quadratique.serve.plist` through `launchctl bootout` and
`bootstrap`. Both commands may run again. The binary's path is the one this process runs; a package manager that puts
each version at a new path (mise) needs `service install` again after an upgrade, and the README says so.

## Threat analysis

B is another account on the same machine.

| What | Before (0004) | Now |
| --- | --- | --- |
| A site of the internet whose name resolves to `127.0.0.1` | refused by `Host` | the same, unless the owner saves an origin whose DNS that site controls: the owner chooses the name |
| B binds the port while the server is down | possible on the kept port; strict mode avoided it | possible on the saved port, and on a proxy's port above 1023; the README says so, and what to do (sign out, clear the site's data) |
| B reads the stored bearer through such a page | a bearer that still works, unless strict | the same: the owner chose convenience (0004 decision 7) and now drops the opt-in |
| Anyone who reaches the proxy | — | reaches the page and its files, as at the port; no data without the bearer. The README gives Caddy's `default_bind 127.0.0.1 [::1]` |

## Tests

| What | Where |
| --- | --- |
| Accepted and refused origins, with the reason | `server/src/server/origin.rs`; `cli/tests/cli/ui.rs` `an_origin_that_is_not_only_a_scheme_a_host_and_a_port_is_refused_and_says_why` |
| Every route under the origin and under the numeric address; crossed and other `Host` and `Origin` refused; any host may be saved | `server/tests/server/web.rs` `with_a_named_origin_every_route_answers_under_it_as_under_the_numeric_address`, `a_named_https_origin_is_served_with_its_own_scheme_only`, `a_saved_origin_may_name_any_host`; the route table test refuses `Host: quadratique.localhost` without one |
| A running server applies a saved port and origin at a pairing, with no restart; a port another program holds is refused | `a_pairing_applies_a_port_and_an_origin_saved_while_the_server_runs`, `a_saved_port_that_another_program_holds_is_refused_and_the_web_app_stays`; `ui_with_a_new_port_moves_the_running_web_app_there` |
| One `ui` command, through a proxy that passes bytes on unchanged, as Caddy does: link, pairing, calls, `status`, and a later start | `behind_a_reverse_proxy_one_ui_command_saves_the_port_and_the_origin_and_pairs_there` |
| `serve --port` saves the port for a server that a command starts later | `serve_with_a_port_saves_it_for_every_later_start` |
| A saved port that another program holds at a start is used again at the next start | `server/tests/server/address.rs` `when_the_saved_port_is_taken_the_server_listens_on_another_for_this_start_only`; `ui.rs` `when_the_saved_port_is_taken_ui_opens_another_address_for_this_start_only` |
| `--origin ""` forgets the origin at once | `ui_with_an_empty_origin_forgets_it_at_once` |
| The unit and the agent; install over an earlier unit, the calls, linger, uninstall twice | `cli/src/service.rs` unit tests; `service_install_writes_enables_and_restarts_the_unit_and_uninstall_removes_it` with a fake `systemctl` and `loginctl`. The unit passes `systemd-analyze verify --user`. The LaunchAgent is untested on a Mac |
