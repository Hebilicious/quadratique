# 0005. A named origin behind a reverse proxy

Date: 2026-11-29

Status: proposed (QUA-99), until the owner reviews the pull request. Amends §4 of [0004](0004-a-socket-for-commands-and-a-token-for-the-browser.md),
"Routes on TCP" and "Pairing contract": the server answers one more `Host` and one more `Origin`
when the owner sets them.

## Context

The owner wants to reach the web app at `http://quadratique.localhost`, through Caddy
(`reverse_proxy 127.0.0.1:<port>`), as other local services on the machine are reached. Record 0004
refuses that by design:

| Rule of 0004 | What it does to a request through the proxy |
| --- | --- |
| Every request on TCP needs `Host: 127.0.0.1:<port>` exactly (`web.rs` `SameOrigin`) | Caddy passes the client's `Host` on unchanged by default, so the server sees `Host: quadratique.localhost` and answers `403` |
| `POST /session` needs `Origin: http://127.0.0.1:<port>` exactly | the page at the proxy sends `Origin: http://quadratique.localhost`: `403` |
| The link of `quadratique ui` and the bootstrap file name `http://127.0.0.1:<port>/` | the browser pairs, and saves its token, at the numeric origin; the page at the proxy has none |

The `Host` check exists against DNS rebinding: a site of the internet whose name is made to resolve
to `127.0.0.1` sends its own name as `Host`, and is refused. `localhost` was refused too, because it
may resolve to `[::1]`, where another account can listen on the same port.

Caddy's documentation of `reverse_proxy`: "By default, Caddy passes through incoming headers—including
Host—to the backend without modifications", except three `X-Forwarded-*` headers that it sets. It does
not name `Origin`, which the same rule passes on. A response of type `text/event-stream` is flushed at
once, so the live channel works with no option. Reverse proxies in general do the same by default for
an HTTP upstream; the server must therefore accept the name the browser used, not a rewritten one.

## Decision

1. **One setting.** `quadratique server origin set <origin>` writes the origin to `origin` in the
   data folder (written as every file of the home is: `home::write_atomically`, mode `0600`).
   `quadratique server origin clear` removes it. Like strict, neither starts a server, and a start
   reads the setting once, under the home's lock; it applies from the next start.
2. **Only names under `localhost`.** The origin is `http` or `https`, a host that is `localhost` or
   ends in `.localhost`, and a port when it is not the scheme's own. No user name, no path other
   than `/`, no query, no fragment. The scheme and host are lowered, and a port of 80 for `http` or
   443 for `https` is dropped, as browsers drop it from `Host` and `Origin`. Anything else is refused
   with the reason. Browsers resolve `localhost` and its subdomains to the loopback interface
   without DNS (RFC 6761 §6.3; Chrome and Firefox do), so no site of the internet can be given that
   name, and the `Host` check still refuses every rebinding site. A name that DNS resolves is
   refused for exactly that reason.
3. **The guard.** With the setting, `SameOrigin` accepts two pairs and nothing else: `Host`
   `127.0.0.1:<port>` with `Origin` `http://127.0.0.1:<port>`, and `Host` the set authority with
   `Origin` the set origin. A page of one calling under the other's `Host` is refused, as is another
   name, the set host with a port it was not given, and the set host with the other scheme. Every
   other rule of 0004 §4 (one `Host` header, an absolute-form request line of the same authority, one
   `Origin` at most, `POST /session` with an `Origin`, the bearer on the data targets) is unchanged.
4. **Pairing at the set origin.** `quadratique ui` and `ui --open` link to `<origin>/#pair=<code>`, so
   the browser redeems the code and saves its token at the origin it will use. The identity
   (`GET /server`) keeps `web` as `http://127.0.0.1:<port>/`, which `addressKept` and older command
   lines read, and gains `origin` once the web app listens. `quadratique server status` gives the
   origin as `web`, and the numeric address, the proxy's upstream, as `address`.
5. **Strict mode and the setting exclude each other.** Strict mode gives the web app a new address
   at each start, so that no future pairing uses an origin that another account may have served
   (0004 §4, "Threat analysis"). A proxy's name is the same at every start, and the proxy's upstream
   cannot follow a moving port. So `server origin set` is refused while strict is on, and `server
   strict on` is refused while an origin is set; each names the command to run first. A home that
   has both anyway, by a hand edit, is strict: the origin is not served.
6. **The port.** The proxy needs a fixed upstream. The README says to run `serve --take-over --port
   <port>` in the unit with the kept port, so that a server that a command starts while the unit is
   stopped listens on the same port.

## Threat analysis

B is another account on the same machine; C is anyone on the network.

| What | Without the setting | With it |
| --- | --- | --- |
| A rebinding site in the owner's browser | refused by `Host` | the same: it cannot have a `.localhost` name |
| B listens on the proxy's port while the proxy is down, and serves a page at the origin | — | possible on a port above 1023, as on the server's kept port (0004 W1); not on 80 or 443, which only root may bind. The README says so |
| B listens on `[::1]` at the proxy's port | — | the browser may try `[::1]` first for a `.localhost` name. A proxy that listens on both loopback addresses (Caddy's `default_bind 127.0.0.1 [::1]`, which the README shows) holds both |
| C reaches the proxy | — | only when the proxy listens beyond loopback; the README's example binds loopback only. The page is public anyway, and the data needs the bearer |
| B or C sends `Host: quadratique.localhost` to the port | the page and its files, as at the numeric address; no data without the bearer | the same |
| The stored bearer | at `http://127.0.0.1:<port>` | also at the set origin, once a browser pairs there. A sign-out rotates the one bearer, which ends both |

What the proxy itself sees: every request and the bearer in its headers. It runs as root or as the
owner, as the owner chose; the setting gives it nothing it could not read from the loopback traffic.

## Alternatives

| Alternative | Why not |
| --- | --- |
| Ask the owner to rewrite `Host` in the proxy (`header_up Host 127.0.0.1:<port>`) | The `Origin` of the page is still the proxy's, so `POST /session` and every data call stay refused; rewriting `Origin` too would make the server trust whatever the proxy forwards, from any page. And the link of `ui` still names the numeric origin |
| Trust `X-Forwarded-Host` | Any client of the port can send it. The server cannot tell the proxy from another process |
| Accept any `.localhost` name, with no setting | One setting names one origin: a page of `evil.localhost`, served by another local program, would otherwise be a same-origin caller |
| Several origins | One proxy name is the case asked for. A list can come later without changing the file's meaning for one line |
| A revision of 0004 | 0004 is long and records a finished cutover; the earlier records were superseded or amended by new ones |

## Tests

| What | Where |
| --- | --- |
| Accepted and refused origins, with the reason | `server/src/server/origin.rs` unit tests; `cli/tests/cli/ui.rs` `an_origin_other_than_a_name_under_localhost_is_refused_and_says_why` |
| Every route under the set origin and the numeric address; every crossed or other `Host` and `Origin` refused; the link and the identity | `server/tests/server/web.rs` `with_a_named_origin_every_route_answers_under_it_as_under_the_numeric_address`, `a_named_https_origin_is_served_with_its_own_scheme_only` |
| A `.localhost` name without the setting | the route table test refuses `Host: quadratique.localhost` |
| Strict wins in a hand-edited home | `a_home_with_both_strict_and_a_named_origin_is_strict` |
| The exclusion, both ways | `cli/tests/cli/ui.rs` `strict_mode_and_a_named_origin_refuse_each_other` |
| End to end through a proxy that passes bytes on unchanged, as Caddy does: `ui` links to the origin, the page pairs and calls there, `status` gives `web` and `address` | `behind_a_reverse_proxy_the_web_app_pairs_and_answers_at_the_named_origin` |
| `origin clear` applies from the next start | `after_server_origin_clear_the_next_start_answers_only_at_its_numeric_address` |
