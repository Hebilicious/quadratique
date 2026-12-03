# Quadratique

Quadratique is a local issue tracker for one human and many AI agents. Agents learn to use it
from the skill that `quadratique init` writes into a repository and from `quadratique instructions`.
This file is for whoever installs, runs or changes Quadratique.

One server owns the store. The `quadratique` command line, the MCP server (`quadratique mcp`) and
the web app all talk to it. `quadratique server start` starts it; no other command starts one.

## A new install in three steps

Once the binary is on your `PATH` (see "Install" or "Install from a release"), a new install is
three commands, each run once. They give you the web app at `http://quadratique.localhost`, a
server that runs again after a reboot, and agents that find it running.

### 1. Start the server

```sh
quadratique server start --ui 4000 --origin http://quadratique.localhost
```

This starts the server in the background and answers once it serves. Both flags are optional:

- With no flag, the server serves no web app: agents and commands reach it through the socket in
  its data folder, and it listens on no TCP port.
- `--ui 4000` serves the web app on `127.0.0.1:4000`, from the start of the server. The answer has
  a `link` with a one-time code that lets this browser in. When there is a desktop (`DISPLAY` or
  `WAYLAND_DISPLAY` is set on Linux; always on macOS), the command opens it, and says
  `"opened": true`. Otherwise open the `link` yourself within 60 seconds. `--ui 0` lets the system
  choose a free port, for tests and one-off servers: the address then changes at each start.
- `--origin http://quadratique.localhost` is the address that the browser uses through a reverse
  proxy (step 3). The web app then also answers there, and the link uses it. It needs `--ui`.

Nothing is saved: the flags you pass are the settings of that server, and the next start takes
only the flags it is given. A port that another program holds is refused with `PortInUse`, and
nothing keeps running.

When a server runs already, `server start` with the same flags, or with none, answers
`"started": false` and gives no link (`quadratique server pair` gives one). With other flags it is
refused with `RunsWithOtherSettings`: run `quadratique server stop` first.

Every other command needs a running server. With none, it starts nothing, exits with status 4 and
says:

```text
No Quadratique server runs. Run `quadratique server start`, then run this command again.
```

`quadratique mcp` starts without a server, and its tools answer that no server runs and to call
the MCP tool `server.start`. So an agent that finds no server starts one itself, with no flag:
nothing waits for a person.

### 2. Keep the server running after a reboot

Quadratique installs no service. One paste-once command sets up your system's own. It runs
`quadratique server start --foreground` with the same flags: the server runs in that process, as the
main process of the job, until the job stops it.

**Linux:** a systemd user unit, `~/.config/systemd/user/quadratique.service`:

```sh
mkdir -p ~/.config/systemd/user
cat > ~/.config/systemd/user/quadratique.service <<EOF
[Unit]
Description=Quadratique server

[Service]
ExecStart="$(command -v quadratique)" server start --foreground --ui 4000 --origin http://quadratique.localhost
Restart=on-failure
RestartPreventExitStatus=5

[Install]
WantedBy=default.target
EOF
quadratique server stop; systemctl --user daemon-reload && systemctl --user enable --now quadratique.service
```

The shell writes the absolute path of your binary into the file: check it with
`systemctl --user cat quadratique.service`. If a version manager keeps each version in its own
folder, as mise does, run the command again after each upgrade, so that the unit runs the new path.

`--foreground` refuses to start while another server runs (`AlreadyRunning`): the process that the
unit runs must be the server, and a server that you started yourself is never stopped behind your
back. So the command first stops the server of step 1, and the unit starts its own. From then on,
`quadratique server start` with the same flags, or with none, answers `"started": false`. A
foreground start makes no link: run `quadratique server pair` to let a browser in.

A user manager does not read your shell's profile: if your shell sets `QUADRATIQUE_HOME` or
`XDG_DATA_HOME`, add each as an `Environment=` line in `[Service]`, for example
`Environment=XDG_DATA_HOME=%h/data` (`%h` is your home folder), then run
`systemctl --user daemon-reload && systemctl --user restart quadratique.service`.

`Restart=on-failure` starts the server again after a crash. Status 5 is a data folder or a store that
the server refuses: starting it again cannot fix that, so `RestartPreventExitStatus=5` stops there,
and `systemctl --user status quadratique.service` shows why. The unit starts at login. To have it
start at boot rather than at login, run `loginctl enable-linger` once.

**macOS:** a LaunchAgent, `~/Library/LaunchAgents/quadratique.plist`:

```sh
mkdir -p ~/Library/LaunchAgents
cat > ~/Library/LaunchAgents/quadratique.plist <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>quadratique</string>
  <key>ProgramArguments</key>
  <array>
    <string>$(command -v quadratique)</string>
    <string>server</string>
    <string>start</string>
    <string>--foreground</string>
    <string>--ui</string>
    <string>4000</string>
    <string>--origin</string>
    <string>http://quadratique.localhost</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
</dict>
</plist>
EOF
quadratique server stop; launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/quadratique.plist
```

launchd does not read your shell's profile either: for `QUADRATIQUE_HOME` or `XDG_DATA_HOME`, add
an `EnvironmentVariables` dictionary with them. Unload it with
`launchctl bootout gui/$(id -u)/quadratique`. `RunAtLoad` starts it at login, and `KeepAlive` with
`SuccessfulExit` false starts it again only after a failure; a server that refuses its data folder
(status 5) is started again every 10 seconds until you fix the cause or unload it. This LaunchAgent
was written from launchd's documentation and not tested on a Mac.

With both, a clean `quadratique server stop` leaves the server stopped until the next login, or
until you start the job again (`systemctl --user start quadratique.service`, or
`launchctl kickstart gui/$(id -u)/quadratique`): the job counts an exit with status 0 as done. So
"Backups" holds as it is. `quadratique upgrade` stops a server that runs the binary it replaces,
and says to restart the job (see "Upgrade").

### 3. Reach the web app at its own address

Tell your reverse proxy, once, to send `quadratique.localhost` to the server's port. With
[Caddy](https://caddyserver.com), add this block to your Caddyfile and reload Caddy:

```caddy
http://quadratique.localhost {
	reverse_proxy 127.0.0.1:4000
}
```

Caddy passes the browser's `Host` and `Origin` on as the browser sent them, and the server checks
them: it answers `quadratique.localhost` because `--origin` names it. The `http://` prefix makes
Caddy serve plain HTTP, so the origin is exactly `http://quadratique.localhost`. If you let Caddy
serve HTTPS (`quadratique.localhost {` without the prefix), give `--origin https://quadratique.localhost`
in steps 1 and 2. Any other proxy works the same way if it passes `Host` and `Origin` unchanged, and
any name works as the origin: the browser's token protects the data (see "Who can talk to the
server").

The port stays the one you gave, at every start, so the proxy's target never moves. The web app also
answers at `http://127.0.0.1:4000/`. `quadratique server status` gives the port as `ui`, the origin
as `origin`, and the address to open as `web`: the origin, as `quadratique server pair` gives it.
Without `--origin`, `web` is the numeric address.

## Before you start

The install and every task run through [moon](https://moonrepo.dev/moon), with the tools that
`.prototools` pins: moon, Node.js, pnpm, Rust, Pkl and the Java runtime it needs, Python and uv.
[proto](https://moonrepo.dev/proto) installs them. The Rust build also needs a C compiler and the
zlib development files, because the store engine is compiled from C (on Debian or Ubuntu:
`sudo apt install build-essential zlib1g-dev`). Once, from the root of the repository:

```sh
proto use      # installs the pinned tools
pnpm install   # installs the JavaScript dependencies, including the acid-cat command
```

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

## Install

From the root of the repository:

```sh
moon run quadratique-install:install
```

This builds the release binary with the web app inside it, and copies it to
`$XDG_BIN_HOME/quadratique`, or `~/.local/bin/quadratique` when `XDG_BIN_HOME` is not set. That is
the whole install: it starts nothing and writes nothing else. Then follow "A new install in three
steps". Once it is done, the checkout is not needed: you can delete it.

A copy replaces the file whole. A server that runs the earlier copy keeps running it until it stops,
and `install.sh` says so when it finds one. The next command says that a server of another build
holds the data folder: run `quadratique server stop`, then start the new build with
`quadratique server start` and your flags, or restart your unit.

### Let a browser in

A browser needs a token before the web app shows it any data. You let a browser in once, with
nothing to type or copy, and it keeps the token: its tabs and bookmarks keep working across
restarts and upgrades. `quadratique server start --ui <port>` lets in the browser of the desktop
that runs it. For another browser, or for a server that runs already (a unit started it, for
example), run:

```sh
quadratique server pair
```

It gives the same kind of link, and opens it when there is a desktop. A server started without
`--ui` has no web app: `server pair` then fails with `NoUi`. A browser that was never let in shows
one sentence: "To open Quadratique in this browser, run `quadratique server pair` in a terminal."

How it works: the command asks the server, over its socket, for a one-time code, valid once and for
60 seconds. The link is the web app's address (the origin when the server has one, otherwise
`http://127.0.0.1:<port>/`) with `#pair=<code>`. When there is a desktop, the command writes the
link into a file of the data folder that only your account can read (`open-<random>.html`) and
opens that file, so the code never appears in a process list. The server removes the file once the
code is used or has expired, and at its next start. The answer always gives the link as `link`,
for a browser you start yourself or an SSH forward.

The page takes the code out of its address before anything else runs, and exchanges it at
`POST /session` for the token, which it saves in the browser and sends as `Authorization: Bearer`
on every request and on its live channel.

The answer says `"opened": true` once the opener (`xdg-open`, or `open` on macOS) ran and exited
without an error; that does not prove a browser read the file. A browser in a sandbox (Firefox as a
snap, a Flatpak browser) usually cannot read the data folder, and `xdg-open` may hand an `.html`
file to an editor. When the browser shows no web app, run `quadratique server pair` and open the
`link` it gives, within 60 seconds.

The server keeps the token in `web-token` in the data folder, mode `0600`. To sign every browser
out, run `quadratique server sign-out`: it makes a new token, and every live channel opened with
the earlier one delivers nothing more once the command answers and closes, so each open page
shows the sentence at once, and every other browser at its next request, until you run
`quadratique server pair` for it again.

Every request of the web app and its live channel needs the token: a request without it, or with
an earlier one, gets `401`, and the page shows the sentence.

### Use it over SSH

The web app listens on the loopback address of the machine that runs the server. To use it from
your own machine, forward the same port before you open the link:

1. On the remote machine, run `quadratique server start --ui <port>`, or `quadratique server pair`
   if its server runs already with the web app. With no desktop there, it opens nothing and gives
   `link`, with a code valid for 60 seconds.
2. On your machine, run `ssh -L <port>:127.0.0.1:<port> <host>` with that port.
3. Open the `link` in your browser within the 60 seconds. If the code expired, run
   `quadratique server pair` again.

Use the same port on both ends: the web app answers only under its own address,
`127.0.0.1:<port>`, and under the origin it was started with. If the remote server has an origin,
the link names it: open the same link with `http://127.0.0.1:<port>` in place of the origin. The
forward runs as you on the remote machine, so everyone who can connect to its local end reaches the
web app as you would; the page still needs the token. Do not forward the socket
(`ssh -L ./q.sock:<data folder>/server.sock`) unless you mean it: whoever can connect to the
forwarded socket can call every command as you, with no token.

## Install from a release

Each [GitHub release](https://github.com/Hebilicious/quadratique/releases) has a prebuilt binary,
with the web app inside it, for Linux on x86-64 and on arm64. It needs glibc 2.34 or newer and
`libgcc_s.so.1` (Ubuntu 22.04, Debian 12, RHEL 9, Fedora 35 or later have both), and no other
tool: no Rust, Node.js or proto.

Each platform has one archive, named for the version and the target, and its SHA-256 file:

| Platform | Archive |
|---|---|
| Linux x86-64 | `quadratique-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux arm64 | `quadratique-<version>-aarch64-unknown-linux-gnu.tar.gz` |

The archive has one folder, `quadratique-<version>-<target>/`, with the binary in `bin/quadratique`,
the script `install.sh`, this file and the license. `install.sh` copies the binary you give it to
`$XDG_BIN_HOME/quadratique`, or `~/.local/bin/quadratique`, as "Install" does. Download, check and
install a release (here 0.1.0 for x86-64; use `aarch64` for arm64):

```sh
version=0.1.0
archive=quadratique-$version-x86_64-unknown-linux-gnu
curl -fLO "https://github.com/Hebilicious/quadratique/releases/download/v$version/$archive.tar.gz"
curl -fLO "https://github.com/Hebilicious/quadratique/releases/download/v$version/$archive.tar.gz.sha256"
sha256sum -c "$archive.tar.gz.sha256"
tar -xzf "$archive.tar.gz"
sh "$archive/install.sh" "$archive/bin/quadratique"
```

To upgrade, run `quadratique upgrade` (see "Upgrade"). To uninstall, see "Uninstall".

### With mise

[mise](https://mise.jdx.dev) installs the binary from the GitHub releases. It picks the archive
for your platform from its name, checks it against the SHA-256 file, and unpacks the archive's
folder. It puts that folder's `bin/` on your `PATH`, so `quadratique` is the only command it adds:

```sh
mise use -g github:Hebilicious/quadratique
```

That is the whole install. `quadratique upgrade` prints the
mise command instead of replacing the binary. By default mise does not install a
release published less than 24 hours ago (its setting `minimum_release_age`); name the version to
install it earlier (`mise use -g github:Hebilicious/quadratique@0.1.0`).

### With cargo

From the first publication to crates.io on (not before), cargo builds and installs the binary,
with the web app inside it:

```sh
cargo install quadratique
```

This builds from source, so it needs Rust, a C compiler and the zlib development files (the store
engine is compiled from C; on Debian or Ubuntu: `sudo apt install build-essential zlib1g-dev`).
That is the whole install.

## Set up a repository

From inside a git repository:

```sh
quadratique init --key ABC --name "My project"
```

`init` writes the skill to `.agents/skills/quadratique/SKILL.md`, adds a
line to `AGENTS.md` that points agents to the skill, and creates the project bound to the
repository. Without `--key`, the key comes from the folder's name. The project's default branch
comes from `--default-branch`, else from the remote's `HEAD`, else from the branch checked out in
the main worktree. When none of these names a branch, as in a main worktree with a detached
`HEAD` and no `origin/HEAD`, the project gets `main`, and the answer's `defaultBranchFrom` says
"nothing in the repository names one: give --default-branch". Change it later with
`quadratique project update`.

A skill file you changed is left as it is: `init` replaces only a file that holds a text an
earlier build wrote (see "Update a repository's skill after an upgrade"). Of the setup files, `init` writes only the three
above, all inside the repository, and writes no agent configuration. Like any command, it needs a
running server (see "Start the server"): with none, it writes nothing and exits with status 4. The
server keeps its store in the data folder (see "Backups"), outside the repository. `init` makes no commit. Its answer has an optional `commit` field: the
`git add` and `git commit` to run for the setup files that `init` wrote, or that hold exactly its
own text and are not committed yet. A skill file you changed, which `init` left alone, is not in
that command. When every setup file is already committed, the answer has no `commit` field.

## Update a repository's skill after an upgrade

A new build can ship a new skill text. Bring a repository's setup to it with the same command,
from inside the repository:

```sh
quadratique init
```

The binary knows every skill text that a build of Quadratique wrote, by the SHA-256 of its bytes.
A skill file that holds one of them is replaced with this build's text, and the answer says
`updated: it held an earlier Quadratique text`. A skill file that holds any other bytes was changed
by a person: it is kept, and the answer says `different: yours is kept`. `init` replaces a file by
writing a new file beside it and renaming it over the old one, so another hard link to the old
file keeps its bytes. It checks the file again just before the write: a file that changed since
`init` read it, or one that appeared where there was none, is kept with a warning.

In `AGENTS.md`, the Quadratique line is a line that is exactly the instruction from its first
character, followed by nothing but spaces or tabs, outside any fenced code block. A quotation, an
indented line and an example inside a fence are left as they are.
Every other byte of the file stays as it is, line endings and a missing final newline included. A
file without the line gets it at its end, in the file's own line ending.

`quadratique init --dry-run` writes nothing: it creates no project, starts no server and runs no
git command that writes. It asks a server about the project only when one already runs; otherwise
its `project` is `{"lookedUp": false, "reason": "..."}`. Its answer has `"dryRun": true` and says per
file what `init` would do: `would create` (the file is missing), `unchanged` (it holds this build's
text), `would update: it holds an earlier Quadratique text`, `different: yours is kept` (a person
changed it), or `would fail: <reason>` when the file or its folder is not writable.

A kept file is also a warning. The answer then starts with a `warnings` list that names each
kept file and the command that prints this build's text of it, for example:

```json
{"warnings":[".agents/skills/quadratique/SKILL.md was kept: a person changed it, so it lacks this build's text. Merge that text into it: quadratique init print SKILL.md"],"files":{...}}
```

`quadratique init print SKILL.md` writes this build's `SKILL.md` to standard output as it is, not
wrapped in JSON, so that you or an agent can compare it with the kept file and merge the two.
`init print AGENTS.md` gives the line. `init print` needs
no repository and no server and writes nothing, so it works in a sandbox that cannot reach the
server. Any other name is refused with the list of names it knows.

## Who can talk to the server

The server listens in two places, each with its own rule.

The commands and `quadratique mcp` use the Unix socket `server.sock` in the data folder. File
permissions decide who connects there: the socket has mode `0600` in a folder of mode `0700`, so a
process of another account cannot reach it, while `root` passes those permissions and can call the
server like you. The server asks nothing more of a process on the socket.

The TCP listener on `127.0.0.1` serves only the web app. It opens at the start of the server, on
the port that `--ui` gives, and only then: a server started without `--ui` listens on no TCP port.
It answers two kinds of request, and gives `403` to every other:

- a request that names its own numeric address: `Host: 127.0.0.1:<port>`, and, when there is an
  `Origin`, `Origin: http://127.0.0.1:<port>`;
- with `--origin`, a request that names the origin: its host (and port) as `Host`, and the origin
  itself as `Origin`, as a reverse proxy passes them on from the browser.

Any other name gets `403`, `localhost` included: under the numeric address, `localhost` may
resolve to `[::1]`, where another account can listen on the same port. The origin may be any name
you choose; the server does not check that it is local. The name only decides where the web app
answers. The token protects the data. Anyone who reaches the listener
gets the app's pages and files, and only a request with the token gets data: `/web`, `/webmcp` and
their live channel answer `401` without it. The command line's routes and the control requests
(`/socket`, `/server` and below) answer `404` there. The listener does not ask which account connects:
another account of the machine that reaches it gets the public pages and files, and `401` for
every request of data, as a page without the token does. It serves at most 64 connections at once, and cuts
off one whose request has not arrived whole after 5 seconds; the next ones wait. So another account
can keep the web app's port busy, and your browser may then wait, but nothing it does there reaches
the socket: your commands and agents keep working. A forward that runs as you (`ssh -L`,
socat, the userland forwarders of rootless containers) lets whoever connects through it reach the
web app the same way.

The server runs on Linux and macOS with the same rules. On Windows it refuses to start, because
commands reach it only through a socket for one account, which Windows lacks until QUA-61.

The data folder must be private. The server and every command check it before they open a lock
file in it, touch the store or start a server. When the check refuses the folder, the command
exits with status 5 and says which rule failed and what to do. Nothing is changed for you: the
check never runs `chmod`. Each cause has its own fix:

| The message says | Do this |
| --- | --- |
| `<folder> is not private: its mode is 755 …` | `chmod 700 <folder>`. Quadratique 0.1 made the folder private itself; this release refuses a folder that a group or other accounts may use, and leaves it for you to change. |
| `<folder> gives access to another account: its ACL lets …` | Remove the ACL entry, not the mode. On Linux: `setfacl -b <folder>` (its entries), or `setfacl -k <folder>` (its default ACL). On macOS: `chmod -N <folder>`. The message names the command. |
| `another account can replace <folder above it> …` | That folder belongs to another account, or a group or other accounts may write it without the sticky bit. Remove their write access (`chmod go-w <folder>`) if the folder is yours, or set `QUADRATIQUE_HOME` to a folder that only you and root can change, such as one in your home folder. |
| `<link> is a link that another account could change …` | Name the folder without that link, or set `QUADRATIQUE_HOME` to a folder whose path has no link that another account owns. |
| `the server's socket would be … bytes long …` | Set `QUADRATIQUE_HOME` to a shorter folder. The path of `server.sock` may be at most 107 bytes on Linux and 103 on macOS. |
| `<folder>/server.sock is a regular file …` | Remove that entry yourself if nothing needs it. The server removes only a socket of your account on which no process listens any more. |

A missing data folder, and any missing folder above it, is made with mode `0700`.

The server also listens on the Unix socket `server.sock` in the data folder, with mode `0600`.
`server status` asks it there first, and reports one state: `running`, `starting` (a server holds
the folder and does not answer yet), `stalled`, `malformed`, `otherDatabase`, `newer` (upgrade this
command line), or `reachable: false` with the reason. `server stop` asks the server on the socket
to stop, and never signals it. Every other command, `quadratique mcp`, `init` and
`upgrade --skills` call the server on the socket too, and never over TCP: the command finds the
server there first, as `server status` does, and only then sends its call through the same socket.
So file permissions decide who can use the server from the command line: the socket's mode `0600`
in a folder of mode `0700`. No route of the command line answers on TCP: a tool that called `/socket` over TCP calls the socket instead
(`curl --unix-socket <data folder>/server.sock http://quadratique.invalid/socket/...`).

A server that answers `POST /server/stop` with a status other than `202` or `409` is not stopped:
`server stop` names the status and says how to end that server yourself (Ctrl-C in its terminal,
its supervisor, or `ps -p <pid> -o args` first). For `405`, it adds that the server may be a build of
`main` between the socket and the stop request (never released).

### The control protocol

The socket serves the command line's routes under `/socket`, the target `socket` of the catalog, as the commands call them (for example
`curl --unix-socket "$QUADRATIQUE_HOME/server.sock" http://quadratique.invalid/socket/capabilities`),
and two control requests, with any `Host` (use `quadratique.invalid`). A client must send each
request whole, head and body, within 5 seconds of opening the connection or of the end of the
previous answer, or the server closes the connection. An answer has no limit once its request has
arrived, because a call may wait and `watch` keeps its stream open. The web app's TCP listener has the same
limit. Each server start has a
**generation**, 32 hexadecimal digits that are new at each start. The protocol has a version,
`control`, apart from the interface of the commands. A server lists the control versions it answers
in `controls`. Two fields keep their meaning in every version: `generation` and `database`. A
command line checks them before it looks at the control versions, so it stops a newer server only in
its own folder and only by its generation. This is version 2: the command line's routes are on the
socket and nowhere else.

| Request | Answer |
| --- | --- |
| `GET /server` | `200` and the identity: `pid`, `database`, `interface`, `schema`, `generation`, `control`, `controls`, `executable` (`path`, `device`, `inode`), `started` (`background` for a server that `server start` started in the background, `foreground` for `server start --foreground`), and, when it was started with `--ui`, `web` (`http://127.0.0.1:<port>/`) and, with `--origin`, `origin`. |
| `POST /server/stop` with `{"generation": "<generation>"}` | `202 {"generation": …}` if it names this server's generation: the server has closed its listeners, and starts to shut down once this answer is sent. Open connections get up to 2 seconds, then the server closes its store and frees the folder. `409 {"generation": <the serving one>}` for any other generation: nothing stops. `400` for a body that is not that JSON. |

```sh
curl --unix-socket "$QUADRATIQUE_HOME/server.sock" http://quadratique.invalid/server
curl --unix-socket "$QUADRATIQUE_HOME/server.sock" -X POST \
  -d '{"generation":"<generation>"}' http://quadratique.invalid/server/stop
```

`server stop` reads the generation, asks that generation to stop, and waits up to 30 seconds for
the folder to be free. It answers `"stopped": true` with the `pid` and the `generation` it stopped.
The generation it reads first is the one it stops. If it must wait for `start.lock` and another
generation serves when it gets the lock, it stops nothing and names both. If the first look found a
server that was still starting, it stops the first generation that becomes ready. If the stop
request was sent and its answer was lost, `server stop` says the stop is not confirmed and whether
the folder's lock is still held. Run `server status` to see what serves then.
A server that does not answer, or does not let go in time, is never signalled: the message names
the folder, the log and the last known pid, and says how to end it yourself. With no pid known, find
the process that holds the folder's lock with `lsof -t <data folder>/server.lock` (Linux and macOS;
on Linux `fuser <data folder>/server.lock` works too), and check it with `ps -p <pid> -o args` before
you end it. Every start and every
stop holds `start.lock` in the data folder, so no other start slips in between a stop and the
start that follows it. A command never replaces a server that stalls, answers something malformed,
serves another database or speaks a newer control version: each has its own message.

If a unit runs the server with `RestartPreventExitStatus=5` (see "Keep the server running after a
reboot"), a refusal stops it, and the unit does not restart it. Fix the cause, then restart the
unit. `quadratique upgrade` checks the folder before it
looks for a release, and stops there with the reason and "Nothing was changed".

When no server runs, a command starts none. It fails with status 4 (`unavailable`) and says:

```text
No Quadratique server runs. Run `quadratique server start`, then run this command again.
```

An MCP tool answers with an error that says no server runs and to call the MCP tool
`server.start` with no input, then the tool again.

Some agent sandboxes forbid connections to the server's socket, hide the data folder, or make the
file system read-only, so that a command can neither reach the server nor start or stop one in the
data folder. A command run in such a sandbox, or by another account, fails, and starts, creates and
stops nothing:

```text
Cannot reach the Quadratique server from here: <reason>. Nothing was started. Call the Quadratique MCP tool `<tool>` with the same inputs instead. The MCP tools act from the folder this session started in; for work in another worktree, pass its absolute path as `worktree` to `issue.claim`; once that claim succeeds, later calls act from it. If this session has no Quadratique MCP tools, tell the human that its harness must start `quadratique mcp` as an MCP server.
```

The reason is the one the command met, for example "connecting to
/home/you/.local/share/quadratique/server.sock is not permitted", "this process cannot use
/home/you/.local/share/quadratique: Permission denied; a sandbox may be blocking it" (a sandbox
that hides the folder, or another account whose home folder is closed to it) or "this process
cannot write /home/you/.local/share/quadratique: Read-only file system; a sandbox may be blocking
it", or "this sandbox hides who owns /home, so this command cannot check that the data folder is
safe to use from here" (a user namespace that does not map root, as Codex's sandbox runs commands
in: the home policy still refuses the folder). Every command that would reach the server, `quadratique mcp` included, exits with status 4
(`unavailable`) for each of them, and `quadratique server status` answers `"reachable": false` with
the reason. `quadratique server start --foreground` is the server itself, not a caller: a data
folder it cannot use is a failure of its start, with status 5. This is the answer of a command whose capability is also
an MCP tool, and `<tool>` names that tool. Every other command that needs the server ends with
"Nothing was started. This command works only on the command line: run it outside the sandbox,
or ask the human to." Input the command line cannot match to a command (a typo after a group
word, a bare group, a flag other than `--json` before the command) ends with "Nothing was started. `quadratique --help`
lists the commands." `quadratique server start`, `server pair` and `server sign-out`, which people
run, end with "Nothing was started." and no advice. `quadratique server stop` ends with "Nothing was stopped." and no advice. `quadratique server
status` answers `"reachable": false` and the reason. `quadratique mcp` checks at its start and
exits on standard error with "Nothing was started.", before it offers any tool; if the server
becomes unreachable later, it writes each reason once to standard error. "Agents in a sandbox"
below says how to let such an agent work.

## Agents in a sandbox

Where an agent's shell runs decides whether the `quadratique` command works there:

| Where the command runs | What happens |
| --- | --- |
| A Claude Code shell without a sandbox | Every command works: it reaches the server on its socket, as in your own terminal. |
| Codex's sandbox, default policy | No command that needs the data folder works; `--help` and `--version` answer. The sandbox runs the command in a user namespace that does not map root, so every folder of root, such as `/home`, shows as owned by the kernel's overflow uid (65534), which may stand for root or for another account. Quadratique cannot check that the data folder is safe, still refuses it, and answers "Cannot reach the Quadratique server from here: this sandbox hides who owns /home …" with the MCP tool to call, and exits with status 4. Past that, the sandbox refuses to connect to a Unix socket (`Operation not permitted`). |
| Codex's sandbox with `network_access = true` | The socket and the loopback interface both connect, but the command meets the same answer about the data folder first, and exits with status 4. |

Codex starts its MCP servers outside the sandbox, so a Codex session can use Quadratique through
`quadratique mcp`. A command whose sandbox blocks the socket, hides the data folder or who owns
the folders above it, or makes it read-only answers "Cannot reach the Quadratique server from here", names the MCP tool to call
instead, and tells the agent to ask you for the tools when the session has none. A command that
has no MCP tool says that it works only on the command line, to run outside the sandbox.

Give Codex the tools once, for every session of your account:

```sh
codex mcp add quadratique --env AI_AGENT=codex -- quadratique mcp
```

This writes `[mcp_servers.quadratique]` with `command`, `args` and `env` to `~/.codex/config.toml`.
Codex does not pass its own environment to an MCP server, so Quadratique cannot tell that the
caller is Codex: without `AI_AGENT=codex` the session's changes are by `agent@<folder>`, with
it by `codex@<folder>`.

The MCP server takes the project, the branch and the worktree from the folder where Codex
starts the session. An agent that works in another worktree names it in the claim
(`issue.claim` with `worktree`, the worktree's absolute path). The MCP server then sends the
claim from that worktree. Once the claim is taken, the session acts from that worktree until
another claim that names a worktree is taken. A claim that fails leaves the session where it
was. The server refuses a `worktree` that is not a worktree of the project's repository.

If the answer to such a claim is lost (the tool call ends in an error), the claim may still be
recorded while the session acts from the old folder. Read the issue (`issue.get`) to see whether
the claim is recorded, then repeat the same claim: the server changes nothing, and the session
moves to the worktree.

Letting the sandbox reach the network (`network_access = true` under `[sandbox_workspace_write]`
in `~/.codex/config.toml`) does not make the command work in it today, as the table says, and it
lets every sandboxed command of every Codex session reach the network. Use the MCP tools.

The table was measured on 2026-11-26 on Linux 7.2 with Claude Code 2.1.332, and with codex-cli
0.172.0 through `codex sandbox`, which runs a command under the sandbox policy that a session
uses. The Codex rows were measured with the build that brought the "this sandbox hides who owns"
answer (QUA-84); Quadratique 0.2.0 and 0.3.0 refuse the same data folder there as if another
account owned `/home` ("another account can replace /home: it belongs to another account (uid
65534) …") and exit with status 5. These facts were measured earlier with codex-cli 0.171.0 in a Codex
session and not again: the MCP tools working in a sandboxed session while the command was
blocked, the project taken from the session's folder, the actor names with and without
`AI_AGENT`, and what `codex mcp add` writes. A `.codex/config.toml` inside a project folder was
not listed by `codex mcp list`, so this section names only the file in your home.

## Agent tokens

An agent token names one agent, by a label, for an agent that will work from another machine
than the one that runs the server. No route accepts a token yet.
Only the command line manages tokens: no web page and no MCP tool can.

```sh
quadratique token create --label deploy --file /home/you/secrets/deploy.token
quadratique token list
quadratique token revoke --label deploy
```

`create` writes the token's value, `qdt_` followed by 43 characters, to the file that `--file`
names. The path must be absolute, and nothing may be at it yet: the server creates the file with
mode `0600` and refuses a path where a file or a link already is (`FileExists`), and a relative
path (`NotAbsolute`). The file cannot be in the data folder itself (`InDataFolder`), where the
server's own files would overwrite or remove it; a link to that folder counts as the folder. The value is in that file and nowhere else: not in the command's output,
not in the server's log, not in the store. The label is the agent's name. It follows the rule of a
role: lowercase letters, digits and single hyphens, at most 32 characters. Two tokens cannot share
a label, and no token can take the name of one of the server's own actors, `quadratique`, `agent`,
`browser` or `human` (`LabelTaken`).

`list` gives each token's label and the moment it was created. `revoke` forgets the token at
once, and answers `"revoked": false` when no token had the label. It does not delete the file.

The server keeps only the SHA-256 of each value, with its label and date, in `credentials.json`
beside `workspace.db` (mode `0600`). It is not in the store, so restoring a backup of
`workspace.db` brings back no revoked token. Restoring a copy of `credentials.json` brings back
the tokens it lists, including ones you revoked after the copy was made: after you restore one,
revoke every token it lists and create new ones. A `credentials.json` that is not a credentials
file stops the server from starting, with a message that names it.

## Move issues after a deploy

A project can name statuses after `merged`, such as `deployed` (change its workflow with
`quadratique project update --workflow`). A deploy script on the machine that runs the server
moves the issues of the commit it deployed:

```sh
quadratique issue advance --project DEM --commit "$(git rev-parse HEAD)" --status deployed
```

The command answers `{ "moved": …, "left": … }`, each a count and the first 200 issue ids.

- **Moved:** every issue that is unresolved, is in `merged` or a later status before `deployed`,
  that you may move (an agent cannot move an issue assigned to you, nor one another agent holds),
  and whose every landing is that commit or an ancestor of it. They move to `deployed` in one commit
  of the store, with the operation `issue.advance` and the git commit in its reason.
- **Left:** the unresolved issues before `deployed` that have a landing and did not move: one still
  in review or moved back to `in-progress`, one you may not move, or one that landed again after
  that commit (a later commit with `Refs: DEM-12`): an older deploy never moves newer work. An
  empty `left` means no such issue stayed behind. Issues already in `deployed` or later, and
  resolved issues, are in neither list. Running the same line again moves nothing and answers
  the same `left`: the issues that stayed behind stay behind until they land in a deployed commit
  or someone moves them.
- **Missed:** an issue whose landing the server never saw. It sees a landing when it looks at the
  repository after `git fetch` or a merge; it does not see one from before its first look at the
  project, or a branch deleted before its next look. A squash merge without `Refs: DEM-12` names no
  issue. After
  a rewrite of the default branch, an issue whose old landing is no longer in its history is never
  moved. Move such an issue yourself.

The command first looks at the repository, so it sees a merge you fetched a moment ago. That look
records the merges it finds even when the command then refuses. The command fails, and moves
nothing, when the commit is not in your clone or is a tag's id rather than the commit's
(`NotInRepository`: fetch first), when neither the default branch nor its upstream contains it
(`NotOnDefaultBranch`, such as a preview deploy of a branch), when git fails or takes too long
(`ScanFailed`), when the status does not come after `merged` (`NotAfterMerge`), or when the
project is bound to another repository or default branch during the command
(`RepositoryChanged`). A change to the workflow during the command fails it only when the status
stops being valid. The command asks the watcher for a look of its own; that request waits in the
watcher's queue behind any look already running, and the command's write waits for the store.
Neither wait has a limit. Each git command, in that look and in the checks after it, is stopped
after 10 seconds. Only processes of your own account reach this
command; the MCP server of agents does not offer it.

## Import issues from another system

Another system, such as a linter, a scanner or an error tracker, keeps its issues in Quadratique
with `issue import`. Each issue it gives has a `key` in that system, its source. Importing again
updates the issue of each key instead of creating another, and a complete import finishes the
issues whose key is gone:

```sh
quadratique issue import --source linter --issues - --project ABC < issues.json
```

Here `issues.json` is a file that the other system writes; a pipe from it works the same way.
`--issues -` reads the issues from standard input. They can also be the value itself
(`--issues '[...]'`), but Linux limits one argument to 128 KiB, so a large import gives
"argument list too long" there.

`--issues` takes a JSON array. Each issue has a `key` and a `title`, and can have a
`description`, an `assignee`, a `priority`, `labels`, `links` (references, such as files) and
`relations`. A relation names another key of the same source, `{ "kind": "blocks", "key": "K2" }`,
of kind `blocks`, `related` or `duplicate`; it is the relation that `issue link` makes, and the
import adds and removes only the relations it made, never one made by hand. The type `ImportedIssue` in
[`catalog/quadratique.pkl`](catalog/quadratique.pkl) describes every field, and
[`server/tests/fixtures/import/review.json`](server/tests/fixtures/import/review.json) is an
example. An import holds every issue of the source for the project, so it finishes the issues it
lacks. For an import that holds only some of them, pass `--complete=false`: it finishes nothing.
`quadratique issue list --source linter` lists the issues of a source.
Without `--project`, the project is the one bound to the repository. Only the command line and the web
app can import issues; the MCP server of agents does not offer it.

## Upgrade

```sh
quadratique upgrade
```

Upgrade every copy of `quadratique` on the machine: a command line of an earlier release cannot use
this release's server, and says to upgrade the command line; this release's command line takes a
server of an earlier release as one of another build, and says to run `quadratique server stop`.

`upgrade` asks the GitHub API for the latest release and compares it with the running binary.
When the release is newer, it:

1. checks that the store can be opened by the release (see below), that the binary is not inside
   a git working tree, and that no other account can replace files in its folder: the folder and
   every folder above it belong to you or to root, no group and no other account can write the
   folder, and a folder above it may be writable by a group or by others only when it is sticky,
   as `/tmp` is;
2. takes a lock in that folder (`.quadratique-upgrade.lock`), held until the server is stopped
   and the repositories are reported, so that one upgrade at a time works on the binary;
3. downloads the archive for this platform from github.com, which redirects to
   `release-assets.githubusercontent.com` (or `objects.githubusercontent.com`,
   `github-releases.githubusercontent.com`); no other host is reached, and only over HTTPS;
4. checks the archive against the SHA-256 that the GitHub API gives for it (`digest`);
5. writes the new binary into a private folder beside the running one, runs that very file (on
   Linux through its open descriptor) with `--version` in an empty environment from `/`, checks
   the store schema again, and renames the binary over the running one.

Then it stops the server of this home if that server ran the replaced file. It starts no server
itself: its answer says how to start the new build. It finds the server on the home's socket, as every command does,
never over TCP, and it signals no process:

1. Before the rename, it takes `start.lock` and reads the server's identity on the socket (see
   "The control protocol"): its `generation` and its `executable`, the device, inode and path of
   the file it was started from. It holds `start.lock` through the rename and the stop, so no
   server starts in between unseen.
2. After the rename, a server whose `executable` is the replaced file is asked to stop that
   generation (`POST /server/stop`). If the answer is `409`, another generation serves now, and
   nothing is stopped: the answer says so. A server that runs another file (another install) is
   left running, and `server` says which file it runs.
3. A server that `server start` started in the background is stopped, and the answer (in
   `warnings`) gives the command that starts the new build with the same flags, for example
   `quadratique server start --ui 4000 --origin http://quadratique.localhost`.
4. A server started with `server start --foreground` (a unit, a LaunchAgent, or a terminal) is
   stopped the same way, and the answer says to restart it the way you started it:
   `systemctl --user restart quadratique.service`, `launchctl kickstart -k gui/$(id -u)/quadratique`,
   or `quadratique server start --foreground` with its flags in its terminal. The unit of "Keep the
   server running after a reboot" does not start again by itself: the server exits with status 0,
   which `Restart=on-failure` leaves alone.
5. When no server runs, the answer's `server` says to run `quadratique server start` to start the
   new build.

Its answer says the version it left (`from`), the one it reached (`to`), and in `server` what it
did, or in `warnings` what you must do. Run again, it answers `"upToDate": true` and changes
nothing. When an earlier run was stopped between the rename and the stop, the next run finishes
it: the lock file holds the device and inode of the file that run replaced, and the next run stops
the server that says, on the socket, that it was started from the binary's path and from that file
while the path now holds another. It reads that record only when no other account can change the
install folder.
`quadratique upgrade --check` says the installed and the latest version and changes nothing: it
creates neither a missing data folder nor the install lock.

A refusal before the upgrade takes its lock ends with "Nothing was changed.". From the lock on, the
lock file exists and leftovers of an earlier run may be removed, so a refusal ends with "The
installed binary was not changed.".

Any failure before the rename leaves the running binary in place, and the error says so (see above
for its two endings): a download that fails, an archive that does not match its digest, a release without
an archive for this platform, an archive with an entry outside its folder, a new binary that does
not run or says another version. `upgrade` never installs an older release than the running one
unless you pass `--allow-downgrade`, and does not run as root.

Each binary knows the store schema it opens. A newer release opens every schema the running build
knows. For an older release, the binary keeps a table of the first release of each schema; a
downgrade is refused when the store has a schema the release does not know: its server could not
start. The schema comes from the home's server when one answers on the socket, else from the store
file.

When mise or cargo installed the binary, `upgrade` replaces nothing. It answers that manager's
command in `run` (`mise upgrade --bump github:Hebilicious/quadratique`, or
`cargo install --root <root> quadratique`) and, after it, `quadratique upgrade --skills`. It tells
them from where the binary is: inside a mise `installs/<tool>/<version>/` folder whose
`.mise.backend.toml` names this repository, or in a `bin/` folder beside a `.crates2.json` that
lists the `quadratique` package. When a sign of a manager does not hold up (a marker that cannot be
read or names another tool), it replaces nothing and says why.

`upgrade` defends against other accounts on the machine and against the network. A process of
your own account already holds your files and is outside what it defends against. The digest
comes from the GitHub API, not from the place that serves the archive. What is still trusted:
GitHub, and whoever can publish a release of `Hebilicious/quadratique`.

The first start of a new binary upgrades the store to that binary's schema, one commit per
step. A binary refuses a store newer than the schema it knows. Back up the store (see "Backups") before you upgrade, so that you can go back to the older binary
with the store as it was.

### `close` is now `finish`

Release 0.2 renames the command that hands finished work to review, with its evidence:
`quadratique close` is now `quadratique finish`, the capabilities `issue.close` and `issues.close`
are now `issue.finish` and `issues.finish`, and the refusal `NotClosed` of several issues is now
`NotFinished`. On GitHub, closing an issue without a merge drops it; here the work is done and
waits for review, so the new word says that.

The old names still work in 0.2 and go away in the release after it. `quadratique close`,
`quadratique issue close`, `quadratique issues close` and `quadratique call issue.close` do what
they did and answer what they answered, `NotClosed` included; after the answer or the refusal,
which go to standard output, they add one line on standard error:
`` quadratique: `close` is now `finish`; `close` goes away in the release after 0.2. ``. Over
HTTP, `issue.close` and `issues.close` answer as before. The MCP tool is `issue.finish` only: an
MCP client reads the tools from the server at each start, so an agent whose MCP session was open
during the upgrade restarts it to see `issue.finish`.

Every finish now writes the history operation `issue.finish`, whichever name was called. History
written before 0.2 keeps `issue.close`; `history query` shows both as they were written, and the
web app reads both as "finished with evidence". An older build shows `issue.finish` as it is
written, in `history query` and in its web app. Update each repository's skill with
`quadratique init` (see "Update a repository's skill after an upgrade"); scripts that call
`quadratique close` need `finish` before the release after 0.2.

### The repositories after an upgrade

`upgrade` writes into no repository, because a repository may take changes only through a branch
and a pull request. Its answer has a `skills` report, which the new binary makes. It starts no
server: when one answers on the home's socket, the server lists the projects; otherwise, when a store
exists, the command reads it once, read-only, and the store engine may leave its lock file
(`.workspace.db-lock`) beside it, which the engine creates for any reader. Then it reads the main
checkout of each project's repository, as `quadratique init --dry-run` does. It lists

- `current`: the repositories whose skill is this build's;
- `older`: each repository whose skill holds an earlier build's text, with the command to run
  there (`cd <repository> && quadratique init`, see "Update a repository's skill after an
  upgrade");
- `kept`: each repository with a skill file that a person changed, with a warning that names the
  file and the command that prints this build's text of it (`quadratique init print SKILL.md`),
  for an agent to merge with the custom instructions;
- `noSkill`: the repositories whose main checkout holds no skill. When a worktree or another
  branch holds it, run `quadratique init --dry-run` there;
- `bare`, `missing` and `errors`: bare repositories, repositories that are no longer on this
  machine, and what could not be read.

`quadratique upgrade --skills` makes the same report, without the network.

To build from an up-to-date checkout instead, run `moon run quadratique-install:install` from its
root: it replaces the binary. Then stop the server that runs the earlier build
(`quadratique server stop`) and start the new one with `quadratique server start` and your flags,
or restart your unit.

## Uninstall

1. If you set up a unit or a LaunchAgent (see "Keep the server running after a reboot"), disable
   and remove it. A unit: `systemctl --user disable --now quadratique.service`, then
   `rm ~/.config/systemd/user/quadratique.service` and `systemctl --user daemon-reload`. A
   LaunchAgent: `launchctl bootout gui/$(id -u)/quadratique`, then
   `rm ~/Library/LaunchAgents/quadratique.plist`.
2. Stop the server: `quadratique server stop`.
3. Remove the binary: `rm ~/.local/bin/quadratique` (or `$XDG_BIN_HOME/quadratique`).

The store stays in the data folder (see "Backups"); remove that folder too to delete every issue.

## Backups

The whole store is one file, `workspace.db`, in `~/.local/share/quadratique/`
(`$XDG_DATA_HOME/quadratique/` when `XDG_DATA_HOME` is set, or the folder `QUADRATIQUE_HOME` names).
Run the commands below in a shell with the same `XDG_DATA_HOME` and `QUADRATIQUE_HOME` as your
other commands: otherwise they act on another store. To back the store up, stop the server, check
that it stopped, and copy the file that `server status` names:

```sh
quadratique server stop
quadratique server status      # must say "running": false; note the path under "database"
cp "<the database path from server status>" /path/to/backups/workspace-$(date +%F).db
```

`quadratique server stop` stops the server whoever started it; a unit with `Restart=on-failure`
does not restart a server that stopped this way. While the server is stopped, an agent that needs
it starts it again (`quadratique server start`, or the MCP tool `server.start`), so copy the file
when no agent is working. There is no backup command.

To restore, stop the server the same way, check that it stopped, and copy a backup over the
file that `server status` names. Never copy over the file while a server runs: the server then fails with
"database disk image is malformed" and the store does not open, until you stop the server and
copy the backup over it again. The backup file itself is not harmed.

## Develop

The source has these parts:

| Folder | What it is |
|---|---|
| `server` | The Rust library: the store (doltlite), the domain rules, the git watcher and the HTTP server |
| `cli` | The `quadratique` binary: the command line, the MCP server and `quadratique init` |
| `catalog` | The AcidCat catalog in Pkl, rendered to `quadratique.acidcat.json`, which the server and the web app both read |
| `web` | The web app (Vue, Effect, XState) that the server serves |
| `skill/quadratique` | The skill that `quadratique init` writes into a repository; the binary embeds it |
| `install` | The build, package and install scripts |
| `eval` | The evaluation: end-to-end runs and a harness that compares Quadratique with other trackers |

Run every task through moon, for example `moon run quadratique-server:test`:

| Task | What it does |
|---|---|
| `quadratique-server:test`, `quadratique-cli:test` | The Rust tests |
| `quadratique-server:lint`, `quadratique-cli:lint` | Clippy, denying warnings |
| `quadratique-server:fmt-check`, `quadratique-cli:fmt-check` | rustfmt |
| `quadratique-catalog:write` | Renders `catalog/quadratique.pkl` to `catalog/quadratique.acidcat.json`. Run it after each change to the catalog |
| `quadratique-catalog:check` | Fails when the JSON is not what the Pkl renders, or when `acid-cat check --strict` refuses it |
| `quadratique-web:test`, `quadratique-web:e2e` | The web app's headless tests, and its journeys in Chromium against the real binary |
| `quadratique-web:typecheck`, `quadratique-web:lint`, `quadratique-web:format-check` | Static checks of the web app |
| `quadratique-install:test` | Installs on a temporary home: the binary serves with no source tree, and a release installs with no Rust toolchain over a running older build |
| `quadratique-eval:test` | The evaluation harness's own tests |
| `quadratique-server:package-test` | The packaging preflight's cases, and how `build.rs` embeds the web app in the repository and in a packaged crate (see "The crates") |

### Continuous integration

The workflow [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) runs on every pull
request and on every push to `main`. On `ubuntu-latest`, it installs the tools that `.prototools`
pins, the JavaScript dependencies from the lockfile and Playwright's Chromium, then runs every
task of the table above in one `moon run`. Nothing is left out: the runner has the commands that
the tests call, and lets an unprivileged process create a user namespace.

### See a change in the web app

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

### Releases

A pull request is squash-merged, and its title, which becomes the commit on `main`, is a
[Conventional Commit](https://www.conventionalcommits.org). Only `feat:` (a minor release) and
`fix:` (a patch release) make a release; `perf:`, `revert:`, `refactor:`, `chore:`, `docs:`,
`style:`, `ci:`, `test:` and `build:` do not. A breaking change (`!` after the type, or a
`BREAKING CHANGE:` footer) makes a release under any of these types: before 1.0.0, a minor one.

[release-please](https://github.com/googleapis/release-please) makes the releases from those
commits. The workflow [`.github/workflows/release.yml`](../../.github/workflows/release.yml)
runs on every push to `main`:

1. release-please opens or updates the release pull request. It sets the new version in
   `Cargo.toml`, `Cargo.lock`, the three `package.json` files, `pyproject.toml` and `uv.lock`
   together, and adds the changes to `CHANGELOG.md`. It writes the pull request again at every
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
4. One job per platform checks out that commit by its SHA, checks that the tag points at it,
   builds the web app and the release binary with it inside on the oldest hosted Ubuntu (22.04),
   and keeps the archive and its SHA-256 file as workflow artifacts. `install/package.sh` makes
   the archive. The job prints the libraries and the newest glibc that the binary needs. It holds
   no token.
5. A last job, which checks out nothing and runs no project code, checks that the four files are
   there and that each archive matches its SHA-256 file. It works on the release by its ID and
   changes files only while the release is a draft: it removes any file whose name or digest is
   not one of the four, uploads the missing ones, checks the four digests, checks the tag again,
   and only then publishes the release. On a release that is already public it changes nothing:
   it succeeds when the four digests match and fails otherwise.
6. Once the release is public, or at once for a release that was already complete, three jobs
   publish the crates that crates.io lacks, `quadratique-server` then `quadratique`, so that
   crates.io never holds back the release:
   - "crates to publish" reads crates.io's index and names the crates that lack the release's
     version. When both are there, the next two jobs do not run.
   - "build the crates" checks out the tag's commit by its SHA, checks that both crates have the
     release's version, builds the web app, stages it in the server crate and runs
     `preflight.sh` (the steps of the task `quadratique-server:preflight`, which moon does not
     run in a workflow), then runs `cargo package --workspace`, which builds each crate from its
     package, and records the SHA-256 of each package. It runs project code, so it holds no
     token.
   - "publish the crates to crates.io" runs the checkout, rustup and cargo, and no project code:
     no install script, no moon task, no build. It reads the index again, packages the missing
     crates with `cargo package --no-verify` and the staged web app of the build job, and stops
     unless each package has the SHA-256 that the build job recorded. Only then does it get a
     crates.io token through Trusted Publishing (`rust-lang/crates-io-auth-action`), which lasts
     30 minutes and is revoked when the job ends, and runs `cargo publish --no-verify`. cargo
     uploads the server first and waits up to 60 seconds for the index to list it before it
     uploads the command line. Last, the index must record the recorded SHA-256 for both crates.

   A crate version that the index already lists, with the recorded SHA-256, is skipped. When the
   index already lists both crates, nothing is built and nothing compares their bytes. No job
   holds an App token and a crates.io token together, and no secret is stored for crates.io.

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

A pull request that changes the release workflow, its configuration, `.github/release-tests/` or
`install/` builds the archives too, as workflow artifacts, and releases nothing. It also runs
`node .github/release-tests/release-please.cjs`, which runs release-please as the pinned action
bundles it on this configuration and checks that it opens `chore(release): release <version>` and
that the merged pull request yields the draft release `v<version>`, and
`bash .github/release-tests/steps.sh`, which runs the jobs' scripts against a fake `gh`, a fake
crates.io index and a fake `cargo`. Both run locally too, with no token.

#### When a release stops half-way

The release stays a draft until its publish job has attached and checked the four files, so a
failure never leaves a public release without its archives. The crates are published after the
release, so a crates.io failure never holds back the release's files.

- **A job failed** (a flaky runner, a network error, release-please after it made the draft): in
  the workflow run, use "Re-run failed jobs". The builds run again on the same commit, replace
  their artifacts, and the publish job replaces only the files that are wrong.
- **A crates job failed:** use "Re-run failed jobs". The publish job reads crates.io's index
  again and publishes only the crates that it does not list, so a run that published
  `quadratique-server` and then failed publishes only `quadratique`. Before you run it again,
  look at `https://crates.io/crates/quadratique-server/<version>` and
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
     then `sh apps/quadratique/install/build.sh apps/quadratique/web/dist apps/quadratique/target`
     and `sh apps/quadratique/install/package.sh <binary> <version> <target triple> <folder>`.
  2. Put the four files in one folder and check them there: `sha256sum --check --strict *.sha256`.
  3. Check that the release is still a draft:
     `gh release view v<version> --json isDraft --jq .isDraft` must print `true`. If it prints
     `false`, stop: do not change a public release's files.
  4. `gh release upload v<version> <the four files> --clobber`.
  5. Check the attached digests against the local files:
     `gh release view v<version> --json assets --jq '.assets[] | "\(.name) \(.digest)"'` must
     list exactly the four files, each with `sha256:` and the hash that `sha256sum` prints for it.
  6. Only then: `gh release edit v<version> --draft=false`.

### The crates

The command line and the server are the crates `quadratique` and `quadratique-server`. Both
inherit `publish = true` from `[workspace.package]`. Each crate
carries the files it reads at build time: the catalog JSON, the skill and the license are links in
the crate to the files of the repository, and `cargo package` copies their content.

The web app is embedded in every binary that people install, and in none that you build in the
repository without asking:

- A packaged crate, as crates.io serves it, embeds the copy of the built web app it carries in
  `server/web-dist` (ignored by git), which `moon run quadratique-server:stage-web` writes. Its
  `build.rs` fails, and says to stage it, when that copy is missing, and ignores
  `QUADRATIQUE_WEB_DIST`. It tells a package from the repository by `server/moon.yml`, which the
  package leaves out.
- In the repository, the release build (`install/build.sh`) asks for it with the feature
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

## Releasing

What a maintainer does for a release, and what happens on its own:

1. Merge pull requests into `main` with Conventional Commit titles (see "Releases"). When one of
   them releases, release-please opens or updates the release pull request on its own.
2. Review and merge the release pull request. The tag, the draft release, the archives and the
   publication of the release follow on their own; check that the run of the workflow
   `Release` is green and that the release lists four files.

The same run publishes both crates to crates.io (step 6 of "Releases"): no token from a person
is needed. Check that its job "publish the crates to crates.io" is green and that crates.io shows
the new version of `quadratique-server` and `quadratique`. Release 0.2.0 is the first release
published this way; 0.1.0 was published by hand.

## License

Quadratique is released under the MIT License. See [`LICENSE`](../../LICENSE).
