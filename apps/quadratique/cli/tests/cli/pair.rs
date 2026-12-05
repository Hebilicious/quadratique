//! The web app as `server start --ui` serves it, and the links of `server pair` that let a browser in. Every request is
//! sent over TCP to 127.0.0.1 with the `Host` and the `Origin` the test names, as a browser, or a proxy that keeps them,
//! sends them.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use acid_cat_core::Outcome;
use acid_cat_core::http::HttpClient;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::support::{HANG_GUARD, HeldPort, Home, outside, typed_failure};

const ORIGIN: &str = "http://quadratique.localhost";
const PROXY_HOST: &str = "quadratique.localhost";

fn within<F: Future>(what: &str, future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(async { tokio::time::timeout(HANG_GUARD, future).await })
        .unwrap_or_else(|_| panic!("{what} did not end within the hang guard of {HANG_GUARD:?}"))
}

/// What a request names: the `Host`, and the `Origin` when there is one.
#[derive(Clone, Copy)]
struct Names<'a> {
    host: &'a str,
    origin: Option<&'a str>,
}

/// Sends a request to 127.0.0.1:`port` that names `names`, with the header lines `headers`, and returns the status and
/// the body.
fn exchange(port: u16, names: Names, head: &str, headers: &str, body: &str) -> (u16, String) {
    let origin = names
        .origin
        .map_or_else(String::new, |origin| format!("Origin: {origin}\r\n"));
    let request = format!(
        "{head} HTTP/1.1\r\nHost: {}\r\n{origin}{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        names.host,
        body.len()
    );
    let answer = within("a request to the web app", async move {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("a connection");
        stream
            .write_all(request.as_bytes())
            .await
            .expect("the request is sent");
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.expect("an answer");
        String::from_utf8_lossy(&answer).into_owned()
    });
    let (head, body) = answer.split_once("\r\n\r\n").expect("a head and a body");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("an HTTP status line, not {head:?}"));
    (status, body.to_owned())
}

/// The names of the web app's own numeric address: `Host: 127.0.0.1:<port>` and its origin.
fn numeric(port: u16) -> (String, String) {
    let host = format!("127.0.0.1:{port}");
    let origin = format!("http://{host}");
    (host, origin)
}

/// The status of a page of the app, which a browser asks for with no `Origin`.
fn page(port: u16, host: &str, path: &str) -> u16 {
    exchange(
        port,
        Names { host, origin: None },
        &format!("GET {path}"),
        "",
        "",
    )
    .0
}

/// What the page does with the code of a link: `POST /session`, for the token. `None` when it is refused.
fn redeem(port: u16, names: Names, link: &str) -> Option<String> {
    let (_, code) = link.split_once("#pair=").expect("a code in the link");
    let (status, answer) = exchange(
        port,
        names,
        "POST /session",
        "",
        &json!({ "code": code }).to_string(),
    );
    if status != 200 {
        assert_eq!(status, 403, "{answer}");
        return None;
    }
    let token = serde_json::from_str::<Value>(&answer).expect("a JSON answer")["token"]
        .as_str()
        .expect("a token")
        .to_owned();
    Some(token)
}

/// The status of `project.list` on the web target with the bearer `token`, under `names`.
fn listed_with(port: u16, names: Names, token: &str) -> u16 {
    exchange(
        port,
        names,
        "POST /web/capabilities/project.list",
        &format!("Authorization: Bearer {token}\r\n"),
        "{}",
    )
    .0
}

fn link_of(printed: &Value) -> String {
    printed["link"].as_str().expect("a link").to_owned()
}

fn port_of(printed: &Value) -> u16 {
    printed["ui"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .expect("the port of the web app")
}

/// A client of the web app's `route`, as the page sends its calls with the bearer `token`, claiming to be `claimed`.
fn client(port: u16, token: &str, route: &str, claimed: &Value) -> HttpClient {
    let (_, origin) = numeric(port);
    HttpClient::new(&format!("{origin}{route}"))
        .and_then(|client| client.header("Origin", &origin))
        .and_then(|client| client.header("Authorization", &format!("Bearer {token}")))
        .and_then(|client| client.header("Quadratique-Actor", &claimed.to_string()))
        .expect("a client of the route")
}

fn ok(client: &HttpClient, id: &str, input: Value) -> Value {
    match within(id, client.invoke(id, &input)) {
        Outcome::Value(value) => value,
        other => panic!("{id} {input} failed: {other:?}"),
    }
}

fn built_app(elsewhere: &Path) -> String {
    let app = elsewhere.join("dist");
    std::fs::create_dir(&app).expect("a folder for the built app");
    std::fs::write(app.join("index.html"), "<title>Quadratique</title>").expect("an index page");
    app.display().to_string()
}

/// `server start` with `flags`, serving the built app at `app`.
fn start_with_app(home: &Home, elsewhere: &Path, app: &str, flags: &[&str]) -> Value {
    home.quadratique(elsewhere)
        .env("QUADRATIQUE_WEB", app)
        .args(["server", "start"])
        .args(flags)
        .run()
        .ok()
}

fn stop(home: &Home, elsewhere: &Path) {
    let stopped = home
        .quadratique(elsewhere)
        .args(["server", "stop"])
        .run()
        .ok();
    assert_eq!(stopped["stopped"], true, "{stopped}");
}

fn pair(home: &Home, elsewhere: &Path) -> Value {
    home.quadratique(elsewhere)
        .args(["server", "pair"])
        .run()
        .ok()
}

/// A folder with an `xdg-open` that runs `script`, and the search path that finds it first.
fn opener(elsewhere: &Path, script: &str) -> String {
    let bin = elsewhere.join("bin");
    std::fs::create_dir(&bin).expect("a folder for the fake opener");
    let opener = bin.join("xdg-open");
    std::fs::write(&opener, format!("#!/bin/sh\n{script}\n")).expect("a fake opener");
    std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755))
        .expect("an executable opener");
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

/// An opener that writes the file it gets to `opened`, whole, and exits 0.
fn recording_opener(elsewhere: &Path) -> (String, PathBuf) {
    let opened = elsewhere.join("opened");
    let shown = opened.display();
    let path = opener(
        elsewhere,
        &format!("printf '%s' \"$1\" > '{shown}.part' && mv '{shown}.part' '{shown}'"),
    );
    (path, opened)
}

/// The link a bootstrap file sends the browser to.
fn opened_link(bootstrap: &str) -> String {
    let page = std::fs::read_to_string(bootstrap).expect("the bootstrap file");
    let start = page.find("url=").expect("a refresh") + "url=".len();
    let end = page[start..].find('"').expect("the end of the refresh") + start;
    page[start..end].to_owned()
}

/// The file the opener got, which it wrote before it exited: `opened: true` says it exited.
fn take_opened(opened: &Path) -> String {
    let bootstrap = std::fs::read_to_string(opened).expect("the opener got a file");
    std::fs::remove_file(opened).expect("the record of the opener goes");
    bootstrap
}

#[test]
fn server_start_with_ui_serves_the_web_app_and_gives_a_link_that_lets_one_browser_in_once() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());

    let started = start_with_app(&home, elsewhere.path(), &app, &["--ui", "0"]);

    let port = port_of(&started);
    let (host, origin) = numeric(port);
    let url = format!("{origin}/");
    let link = link_of(&started);
    let folder = home.path().canonicalize().expect("a real path");
    assert_eq!(
        started,
        json!({
            "started": true,
            "pid": home.served_pid().expect("the server answers"),
            "log": folder.join("server.log"),
            "ui": port,
            "web": url,
            "url": url,
            "link": link,
            "opened": false,
        })
    );
    assert!(link.starts_with(&format!("{url}#pair=")), "{link}");
    assert_eq!(page(port, &host, "/"), 200);
    assert_eq!(page(port, &host, "/issues/ABC-1"), 200, "a deep link");
    let names = Names {
        host: &host,
        origin: Some(&origin),
    };
    let token = redeem(port, names, &link).expect("the link lets the browser in");
    assert_eq!(listed_with(port, names, &token), 200);
    assert_eq!(redeem(port, names, &link), None, "the link served twice");
}

#[test]
fn server_pair_gives_a_new_link_each_time_and_each_lets_one_browser_in_once() {
    let home = Home::new();
    let elsewhere = outside();
    let port = port_of(&home.start_server(&["--ui", "0"]));
    let (host, origin) = numeric(port);
    let names = Names {
        host: &host,
        origin: Some(&origin),
    };

    let first = pair(&home, elsewhere.path());
    let second = pair(&home, elsewhere.path());

    let url = format!("{origin}/");
    for paired in [&first, &second] {
        assert_eq!(
            paired,
            &json!({ "url": url, "link": link_of(paired), "opened": false })
        );
    }
    assert_ne!(link_of(&first), link_of(&second));
    for paired in [&first, &second] {
        let token = redeem(port, names, &link_of(paired)).expect("the link lets the browser in");
        assert_eq!(listed_with(port, names, &token), 200);
        assert_eq!(redeem(port, names, &link_of(paired)), None);
    }
}

#[test]
fn server_pair_without_ui_is_refused_and_with_no_server_is_unavailable() {
    let home = Home::new();
    let elsewhere = outside();

    let no_server = home
        .quadratique(elsewhere.path())
        .args(["server", "pair"])
        .run();
    assert_eq!(no_server.code, 4, "{no_server:?}");
    assert!(home.servers().is_empty());

    home.start_server(&[]);
    let no_ui = home
        .quadratique(elsewhere.path())
        .args(["server", "pair"])
        .run();
    assert_eq!(no_ui.code, 1, "{no_ui:?}");
    let failure = typed_failure(&no_ui);
    assert_eq!(failure["_tag"], "NoUi", "{failure}");
    assert!(
        failure["message"]
            .as_str()
            .is_some_and(|message| message.contains("quadratique server start --ui")),
        "{failure}"
    );
}

#[test]
fn with_a_desktop_server_start_and_server_pair_hand_the_opener_a_bootstrap_file_with_the_link() {
    let home = Home::new();
    let elsewhere = outside();
    let (path, opened) = recording_opener(elsewhere.path());
    let with_desktop = |args: &[&str]| {
        home.quadratique(elsewhere.path())
            .env("PATH", &path)
            .env("DISPLAY", ":0")
            .args(args)
            .run()
            .ok()
    };

    let started = with_desktop(&["server", "start", "--ui", "0"]);
    let start_file = take_opened(&opened);
    let paired = with_desktop(&["server", "pair"]);
    let pair_file = take_opened(&opened);

    let url = started["url"].as_str().expect("a URL").to_owned();
    assert_eq!(started["opened"], true, "{started}");
    assert_eq!(
        paired,
        json!({ "url": url, "link": link_of(&paired), "opened": true })
    );
    for bootstrap in [&start_file, &pair_file] {
        assert!(
            Path::new(bootstrap).starts_with(home.path().canonicalize().expect("a real path")),
            "the opener got {bootstrap}"
        );
        assert!(
            opened_link(bootstrap).starts_with(&format!("{url}#pair=")),
            "{bootstrap}"
        );
    }
}

#[test]
fn without_a_desktop_no_opener_runs() {
    let home = Home::new();
    let elsewhere = outside();
    let (path, opened) = recording_opener(elsewhere.path());

    let started = home
        .quadratique(elsewhere.path())
        .env("PATH", &path)
        .env("DISPLAY", "")
        .args(["server", "start", "--ui", "0"])
        .run()
        .ok();

    assert_eq!(started["opened"], false, "{started}");
    assert!(started.get("warning").is_none(), "{started}");
    assert!(!opened.exists(), "the opener ran");
}

#[test]
fn an_opener_that_fails_gives_opened_false_with_a_warning_and_the_server_runs() {
    let home = Home::new();
    let elsewhere = outside();
    let path = opener(elsewhere.path(), "exit 3");
    let with_desktop = |args: &[&str]| {
        home.quadratique(elsewhere.path())
            .env("PATH", &path)
            .env("WAYLAND_DISPLAY", "wayland-0")
            .args(args)
            .run()
            .ok()
    };

    let started = with_desktop(&["server", "start", "--ui", "0"]);
    let paired = with_desktop(&["server", "pair"]);

    for answer in [&started, &paired] {
        assert_eq!(answer["opened"], false, "{answer}");
        assert!(
            answer["warning"]
                .as_str()
                .is_some_and(|warning| warning.contains("exited with code 3")),
            "{answer}"
        );
        assert!(answer["link"].is_string(), "{answer}");
    }
    assert_eq!(
        home.served_pid(),
        started["pid"].as_u64().map(|pid| pid as u32)
    );
}

#[test]
fn with_an_origin_the_web_app_answers_under_it_its_numeric_address_and_localhost_and_nothing_else()
{
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());

    let started = start_with_app(
        &home,
        elsewhere.path(),
        &app,
        &["--ui", "0", "--origin", ORIGIN],
    );

    let port = port_of(&started);
    let (host, origin) = numeric(port);
    assert_eq!(
        (&started["url"], &started["origin"], &started["web"]),
        (
            &json!(format!("{ORIGIN}/")),
            &json!(ORIGIN),
            &json!(format!("{ORIGIN}/"))
        ),
        "{started}"
    );
    assert!(
        link_of(&started).starts_with(&format!("{ORIGIN}/#pair=")),
        "{started}"
    );
    assert_eq!(
        page(port, &host, "/"),
        200,
        "the page at its numeric address"
    );
    assert_eq!(page(port, PROXY_HOST, "/"), 200, "the page at the origin");
    let localhost = format!("localhost:{port}");
    let localhost_origin = format!("http://{localhost}");
    assert_eq!(page(port, &localhost, "/"), 200, "the page at localhost");
    assert_eq!(page(port, "other.localhost", "/"), 403, "another name");
    assert_eq!(
        page(port, "localhost", "/"),
        403,
        "localhost without the port"
    );

    let at_numeric = Names {
        host: &host,
        origin: Some(&origin),
    };
    let at_proxy = Names {
        host: PROXY_HOST,
        origin: Some(ORIGIN),
    };
    let at_localhost = Names {
        host: &localhost,
        origin: Some(&localhost_origin),
    };
    let token = redeem(port, at_proxy, &link_of(&started)).expect("the link lets the browser in");
    assert_eq!(listed_with(port, at_numeric, &token), 200);
    assert_eq!(listed_with(port, at_proxy, &token), 200);
    assert_eq!(listed_with(port, at_localhost, &token), 200);
    for refused in [
        Names {
            host: &host,
            origin: Some(ORIGIN),
        },
        Names {
            host: PROXY_HOST,
            origin: Some(&origin),
        },
        Names {
            host: &localhost,
            origin: Some(&origin),
        },
        Names {
            host: &host,
            origin: Some(&localhost_origin),
        },
        Names {
            host: "other.localhost",
            origin: Some("http://other.localhost"),
        },
    ] {
        assert_eq!(
            listed_with(port, refused, &token),
            403,
            "Host {} with Origin {:?}",
            refused.host,
            refused.origin
        );
    }
}

#[test]
fn the_web_route_acts_as_the_servers_login_and_webmcp_as_the_agent_browser_whatever_a_page_claims()
{
    let home = Home::new();
    let elsewhere = outside();
    let started = home
        .quadratique(elsewhere.path())
        .env("USER", "ada")
        .args(["server", "start", "--ui", "0"])
        .run()
        .ok();
    let port = port_of(&started);
    let (host, origin) = numeric(port);
    let names = Names {
        host: &host,
        origin: Some(&origin),
    };
    let token = redeem(port, names, &link_of(&started)).expect("the link lets the browser in");
    let page = client(
        port,
        &token,
        "/web",
        &json!({ "kind": "agent", "name": "claude-code@elsewhere", "harness": "claude-code" }),
    );
    let agent = client(
        port,
        &token,
        "/webmcp",
        &json!({ "kind": "human", "name": "sam" }),
    );

    ok(
        &page,
        "project.create",
        json!({ "key": "WEB", "name": "Web" }),
    );
    let by_page = ok(
        &page,
        "issue.create",
        json!({ "project": "WEB", "title": "From the page", "acceptance": "It is done." }),
    );
    let by_agent = ok(
        &agent,
        "issue.create",
        json!({ "project": "WEB", "title": "From an agent in the browser", "acceptance": "It is done." }),
    );

    let creator = |created: &Value| {
        let id = created["issue"]["id"].as_str().expect("an issue id");
        ok(&page, "issue.get", json!({ "issue": id }))["issue"]["createdBy"].clone()
    };
    assert_eq!(creator(&by_page), json!({ "kind": "human", "name": "ada" }));
    assert_eq!(
        creator(&by_agent),
        json!({ "kind": "agent", "name": "browser", "harness": "browser" })
    );
}

#[test]
fn a_browser_let_in_stays_in_across_a_restart_until_server_sign_out() {
    let home = Home::new();
    let elsewhere = outside();
    let held = HeldPort::new();
    let ui = held.port.to_string();
    let started = home.start_server(&["--ui", &ui]);
    assert_eq!(port_of(&started), held.port, "{started}");
    let (host, origin) = numeric(held.port);
    let names = Names {
        host: &host,
        origin: Some(&origin),
    };
    let token = redeem(held.port, names, &link_of(&started)).expect("the link lets the browser in");
    assert_eq!(listed_with(held.port, names, &token), 200);
    let file = std::fs::read_to_string(home.path().join("web-token")).expect("the token file");
    assert_eq!(file.trim(), token);

    stop(&home, elsewhere.path());
    let restarted = home.start_server(&["--ui", &ui]);
    assert_eq!(restarted["started"], true, "{restarted}");
    assert_eq!(
        listed_with(held.port, names, &token),
        200,
        "a restart signed the browser out"
    );

    let signed_out = home
        .quadratique(elsewhere.path())
        .args(["server", "sign-out"])
        .run()
        .ok();
    let folder = home.path().canonicalize().expect("a real path");
    assert_eq!(
        signed_out,
        json!({ "signedOut": true, "log": folder.join("server.log") })
    );
    assert_eq!(listed_with(held.port, names, &token), 401);
    let again = redeem(held.port, names, &link_of(&pair(&home, elsewhere.path())))
        .expect("a new link lets the browser in");
    assert_ne!(again, token);
    assert_eq!(listed_with(held.port, names, &again), 200);
}
