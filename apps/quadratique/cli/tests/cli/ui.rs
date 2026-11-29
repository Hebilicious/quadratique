use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use acid_cat_core::Outcome;
use acid_cat_core::http::HttpClient;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::support::{HANG_GUARD, Home, await_until, outside};

fn within<F: Future>(what: &str, future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(async { tokio::time::timeout(HANG_GUARD, future).await })
        .unwrap_or_else(|_| panic!("{what} did not end within the hang guard of {HANG_GUARD:?}"))
}

fn origin(url: &str) -> &str {
    url.strip_suffix('/').expect("a URL that ends with /")
}

fn status_of(url: &str) -> u16 {
    status_at(url, "/")
}

fn status_at(url: &str, path: &str) -> u16 {
    let path = path.to_owned();
    let address = origin(url)
        .strip_prefix("http://")
        .expect("an http URL")
        .to_owned();
    let head = within("a request for the page", async move {
        let mut stream = TcpStream::connect(&address).await.expect("a connection");
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
        stream
            .write_all(request.as_bytes())
            .await
            .expect("the request is sent");
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.expect("an answer");
        String::from_utf8_lossy(&answer).into_owned()
    });
    head.split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("an HTTP status line, not {head:?}"))
}

/// Sends `request`, with `{host}` replaced by the server's address, and returns the status and the body.
fn exchange(url: &str, request: &str) -> (u16, String) {
    let address = origin(url)
        .strip_prefix("http://")
        .expect("an http URL")
        .to_owned();
    let request = request.replace("{host}", &address);
    let answer = within("a request to the server", async move {
        let mut stream = TcpStream::connect(&address).await.expect("a connection");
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
        .expect("a status");
    (status, body.to_owned())
}

fn link_of(printed: &Value) -> String {
    printed["link"].as_str().expect("a link").to_owned()
}

/// The link a bootstrap file sends the browser to.
fn opened_link(bootstrap: &str) -> String {
    let page = std::fs::read_to_string(bootstrap).expect("the bootstrap file");
    let start = page.find("url=").expect("a refresh") + "url=".len();
    let end = page[start..].find('"').expect("the end of the refresh") + start;
    page[start..end].to_owned()
}

/// What the page does with the code of a link: `POST /session`, for the token.
fn redeem(link: &str) -> String {
    let (url, code) = link.split_once("#pair=").expect("a code in the link");
    let body = json!({ "code": code }).to_string();
    let (status, answer) = exchange(
        url,
        &format!(
            "POST /session HTTP/1.1\r\nHost: {{host}}\r\nOrigin: http://{{host}}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(status, 200, "{answer}");
    serde_json::from_str::<Value>(&answer).expect("a JSON answer")["token"]
        .as_str()
        .expect("a token")
        .to_owned()
}

/// The status of `project.list` on the web target with the bearer `token`.
fn listed_with(url: &str, token: &str) -> u16 {
    exchange(
        url,
        &format!(
            "POST /web/capabilities/project.list HTTP/1.1\r\nHost: {{host}}\r\nOrigin: http://{{host}}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        ),
    )
    .0
}

/// A client of the web app's `route`, as the page sends its calls with the bearer `token`, claiming to be `claimed`.
fn client(url: &str, token: &str, route: &str, claimed: &Value) -> HttpClient {
    HttpClient::new(&format!("{}{route}", origin(url)))
        .and_then(|client| client.header("Origin", origin(url)))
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

fn fake_opener(directory: &Path, opened: &Path) {
    let script = directory.join("xdg-open");
    let opened = opened.display();
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s' \"$1\" > '{opened}.part' && mv '{opened}.part' '{opened}'\n"
        ),
    )
    .expect("a fake opener");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("an executable opener");
}

fn await_file(path: &Path) -> String {
    let deadline = Instant::now() + HANG_GUARD;
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "{} was not written within the hang guard",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn ui_starts_the_server_prints_the_address_of_the_web_app_and_opens_it_when_asked() {
    let home = Home::new();
    let elsewhere = outside();
    let app = elsewhere.path().join("dist");
    std::fs::create_dir(&app).expect("a folder for the built app");
    std::fs::write(app.join("index.html"), "<title>Quadratique</title>").expect("an index page");
    let bin = elsewhere.path().join("bin");
    std::fs::create_dir(&bin).expect("a folder for the fake opener");
    let opened = elsewhere.path().join("opened");
    fake_opener(&bin, &opened);
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let printed = home
        .quadratique(elsewhere.path())
        .env("QUADRATIQUE_WEB", &app.display().to_string())
        .args(["ui"])
        .run()
        .ok();
    let url = printed["url"].as_str().expect("a URL").to_owned();
    let link = link_of(&printed);
    assert_eq!(
        printed,
        json!({ "url": url, "link": link, "opened": false, "addressKept": true })
    );
    assert!(link.starts_with(&format!("{url}#pair=")), "{link}");
    assert_eq!(status_of(&url), 200, "the page at {url}");

    let reopened = home
        .quadratique(elsewhere.path())
        .env("PATH", &path)
        .args(["ui", "--open"])
        .run()
        .ok();
    assert_eq!(
        reopened,
        json!({ "url": url, "opened": true, "addressKept": true })
    );
    let bootstrap = await_file(&opened);
    assert!(
        Path::new(&bootstrap).starts_with(home.path()),
        "the opener got {bootstrap}"
    );
    assert!(
        opened_link(&bootstrap).starts_with(&format!("{url}#pair=")),
        "{bootstrap}"
    );
}

#[test]
fn the_web_route_acts_as_the_servers_login_and_webmcp_as_the_agent_browser_whatever_a_page_claims()
{
    let home = Home::new();
    let elsewhere = outside();
    let printed = home
        .quadratique(elsewhere.path())
        .env("USER", "ada")
        .args(["ui"])
        .run()
        .ok();
    let url = printed["url"].as_str().expect("a URL").to_owned();
    let token = redeem(&link_of(&printed));
    let page = client(
        &url,
        &token,
        "/web",
        &json!({ "kind": "agent", "name": "claude-code@elsewhere", "harness": "claude-code" }),
    );
    let agent = client(
        &url,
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
fn ui_open_reports_an_opener_that_fails_with_its_exit_code() {
    let home = Home::new();
    let elsewhere = outside();
    let bin = elsewhere.path().join("bin");
    std::fs::create_dir(&bin).expect("a folder for the fake opener");
    let script = bin.join("xdg-open");
    std::fs::write(&script, "#!/bin/sh\nexit 3\n").expect("a failing opener");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("an executable opener");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let refused = home
        .quadratique(elsewhere.path())
        .env("PATH", &path)
        .args(["ui", "--open"])
        .run();

    assert_ne!(refused.code, 0, "{refused:?}");
    assert!(refused.stderr.contains("exited with code 3"), "{refused:?}");
}

fn built_app(elsewhere: &Path) -> String {
    let app = elsewhere.join("dist");
    std::fs::create_dir(&app).expect("a folder for the built app");
    std::fs::write(app.join("index.html"), "<title>Quadratique</title>").expect("an index page");
    app.display().to_string()
}

fn ui_url(home: &Home, elsewhere: &Path, app: &str) -> Value {
    home.quadratique(elsewhere)
        .env("QUADRATIQUE_WEB", app)
        .args(["ui"])
        .run()
        .ok()
}

fn url_of(printed: &Value) -> String {
    printed["url"].as_str().expect("a URL").to_owned()
}

fn stop(home: &Home, elsewhere: &Path) {
    home.quadratique(elsewhere)
        .args(["server", "stop"])
        .run()
        .ok();
}

#[test]
fn by_default_after_a_restart_the_web_app_has_the_same_address_and_an_issue_page_opened_before_still_loads()
 {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let before = ui_url(&home, elsewhere.path(), &app);
    let url = url_of(&before);
    assert_eq!(
        status_at(&url, "/issues/ABC-1"),
        200,
        "the issue page at {url}"
    );
    let kept = std::fs::read_to_string(home.path().join("server.port")).expect("a kept port");

    stop(&home, elsewhere.path());
    let after = ui_url(&home, elsewhere.path(), &app);

    assert_eq!(
        (&after["url"], &after["addressKept"]),
        (&json!(url), &json!(true)),
        "{after}"
    );
    assert_eq!(format!("http://127.0.0.1:{}/", kept.trim()), url);
    assert_eq!(
        status_at(&url, "/issues/ABC-1"),
        200,
        "the issue page at {url}"
    );
}

#[test]
fn when_the_saved_port_is_taken_ui_opens_another_address_for_this_start_only() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let bin = elsewhere.path().join("bin");
    std::fs::create_dir(&bin).expect("a folder for the fake opener");
    let opened = elsewhere.path().join("opened");
    fake_opener(&bin, &opened);
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let before = url_of(&ui_url(&home, elsewhere.path(), &app));
    stop(&home, elsewhere.path());
    let previous = origin(&before)
        .strip_prefix("http://")
        .expect("an http URL");
    let squatter = std::net::TcpListener::bind(previous).expect("the kept port, now free");

    let reopened = home
        .quadratique(elsewhere.path())
        .env("QUADRATIQUE_WEB", &app)
        .env("PATH", &path)
        .args(["ui", "--open"])
        .run()
        .ok();

    let after = url_of(&reopened);
    assert_ne!(after, before);
    assert_eq!(
        reopened,
        json!({ "url": after, "opened": true, "addressKept": false })
    );
    assert!(
        opened_link(&await_file(&opened)).starts_with(&format!("{after}#pair=")),
        "the opener got another address"
    );
    assert_eq!(
        status_at(&after, "/issues/ABC-1"),
        200,
        "the issue page at {after}"
    );
    stop(&home, elsewhere.path());
    drop(squatter);
    assert_eq!(
        url_of(&ui_url(&home, elsewhere.path(), &app)),
        before,
        "the next start did not ask for the saved port"
    );
}

fn server_status(home: &Home, elsewhere: &Path) -> Value {
    home.quadratique(elsewhere)
        .args(["server", "status"])
        .run()
        .ok()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
}

/// `serve --port <port>` saves the port: that server, and every later one, a server a command starts included, listens
/// there.
#[test]
fn serve_with_a_port_saves_it_for_every_later_start() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let port = free_port();
    let serving = home
        .quadratique(elsewhere.path())
        .env("QUADRATIQUE_WEB", &app)
        .args(["serve", "--port", &port.to_string()])
        .spawn();
    await_until("the server on the given port answers", || {
        server_status(&home, elsewhere.path())["running"] == true
    });

    let printed = ui_url(&home, elsewhere.path(), &app);
    stop(&home, elsewhere.path());
    serving.finish();
    let later = ui_url(&home, elsewhere.path(), &app);
    stop(&home, elsewhere.path());

    let url = format!("http://127.0.0.1:{port}/");
    assert_eq!(printed["url"], url, "{printed}");
    assert_eq!(printed["addressKept"], true, "{printed}");
    assert_eq!(later["url"], url, "a server started by a command: {later}");
}

#[test]
fn a_server_that_could_not_keep_its_port_says_its_address_is_not_kept() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    std::fs::create_dir(home.path().join("server.port")).expect("a folder where server.port goes");

    let printed = ui_url(&home, elsewhere.path(), &app);
    let status = server_status(&home, elsewhere.path());
    stop(&home, elsewhere.path());
    let stopped = server_status(&home, elsewhere.path());

    assert_eq!(printed["addressKept"], false, "{printed}");
    assert_eq!(status["addressKept"], false, "{status}");
    assert_eq!(
        stopped["addressKept"], true,
        "with no server, addressKept says what the next start does: {stopped}"
    );
}

#[test]
fn a_browser_let_in_by_ui_stays_in_across_a_restart_until_server_sign_out() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let printed = ui_url(&home, elsewhere.path(), &app);
    let url = url_of(&printed);
    let token = redeem(&link_of(&printed));
    assert_eq!(listed_with(&url, &token), 200);
    let file = std::fs::read_to_string(home.path().join("web-token")).expect("the token file");
    assert_eq!(file.trim(), token);

    stop(&home, elsewhere.path());
    let after = ui_url(&home, elsewhere.path(), &app);
    assert_eq!(url_of(&after), url);
    assert_eq!(
        listed_with(&url, &token),
        200,
        "a restart signed the browser out"
    );

    let signed_out = home
        .quadratique(elsewhere.path())
        .args(["server", "sign-out"])
        .run()
        .ok();
    assert_eq!(signed_out["signedOut"], json!(true), "{signed_out}");
    assert!(!signed_out.to_string().contains(&token));
    assert_eq!(listed_with(&url, &token), 401);
    let again = redeem(&link_of(&ui_url(&home, elsewhere.path(), &app)));
    assert_ne!(again, token);
    assert_eq!(listed_with(&url, &again), 200);
}

#[test]
fn a_running_server_says_its_address_is_kept_only_while_the_next_start_would_ask_for_it() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let first = ui_url(&home, elsewhere.path(), &app);
    assert_eq!(first["addressKept"], true, "{first}");

    std::fs::write(home.path().join("server.port"), "9\n").expect("server.port edited by hand");
    let after_edit = server_status(&home, elsewhere.path());
    std::fs::remove_file(home.path().join("server.port")).expect("server.port removed by hand");
    let after_removal = ui_url(&home, elsewhere.path(), &app);
    stop(&home, elsewhere.path());

    assert_eq!(after_edit["addressKept"], false, "{after_edit}");
    assert_eq!(after_removal["addressKept"], false, "{after_removal}");
}

/// A reverse proxy as Caddy's `reverse_proxy` is by default: it passes the bytes of each connection to `target`
/// unchanged, `Host` and `Origin` included. It runs until the test ends.
fn proxy(listener: std::net::TcpListener, target: String) {
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let Ok(client) = client else { return };
            let Ok(server) = std::net::TcpStream::connect(&target) else {
                return;
            };
            let (mut from_client, mut to_server) = (
                client.try_clone().expect("the client side"),
                server.try_clone().expect("the server side"),
            );
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from_client, &mut to_server);
                let _ = to_server.shutdown(std::net::Shutdown::Write);
            });
            let (mut from_server, mut to_client) = (server, client);
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from_server, &mut to_client);
                let _ = to_client.shutdown(std::net::Shutdown::Write);
            });
        }
    });
}

/// `request` sent to the proxy at `proxy_port`, as a browser at `origin` sends it: `{host}` is the origin's authority.
fn through_proxy(proxy_port: u16, origin: &str, request: &str) -> (u16, String) {
    let authority = origin.strip_prefix("http://").expect("an http origin");
    let request = request.replace("{host}", authority);
    exchange_at(&format!("127.0.0.1:{proxy_port}"), &request)
}

fn exchange_at(address: &str, request: &str) -> (u16, String) {
    let (address, request) = (address.to_owned(), request.to_owned());
    let answer = within("a request through the proxy", async move {
        let mut stream = TcpStream::connect(&address).await.expect("a connection");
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
        .expect("a status");
    (status, body.to_owned())
}

fn ui_with(home: &Home, elsewhere: &Path, app: &str, flags: &[&str]) -> crate::support::Run {
    home.quadratique(elsewhere)
        .env("QUADRATIQUE_WEB", app)
        .args(["ui"])
        .args(flags)
        .run()
}

/// The owner's proxy listens at a name and passes each request on, `Host` and `Origin` unchanged, to the web app's
/// port. One command saves both: `ui --port <port> --origin <origin>` starts the server there, links to the origin,
/// and the page pairs and calls there; `server status` gives both addresses; the numeric address still answers, and
/// nothing else does. A server that a command starts later uses both again.
#[test]
fn behind_a_reverse_proxy_one_ui_command_saves_the_port_and_the_origin_and_pairs_there() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port for the proxy");
    let proxy_port = listener.local_addr().expect("its address").port();
    let named = format!("http://quadratique.localhost:{proxy_port}");
    let port = free_port();
    let address = format!("http://127.0.0.1:{port}/");
    proxy(listener, format!("127.0.0.1:{port}"));

    let printed = ui_with(
        &home,
        elsewhere.path(),
        &app,
        &[
            "--port",
            &port.to_string(),
            "--origin",
            &format!("{named}/"),
        ],
    )
    .ok();
    let status = server_status(&home, elsewhere.path());

    assert_eq!(printed["url"], format!("{named}/"), "{printed}");
    assert!(
        link_of(&printed).starts_with(&format!("{named}/#pair=")),
        "{printed}"
    );
    assert_eq!(status["web"], format!("{named}/"), "{status}");
    assert_eq!(status["address"], address, "{status}");
    let code = link_of(&printed)
        .split_once("#pair=")
        .map(|(_, code)| code.to_owned())
        .expect("a code");
    let body = json!({ "code": code }).to_string();
    let (redeemed, answer) = through_proxy(
        proxy_port,
        &named,
        &format!(
            "POST /session HTTP/1.1\r\nHost: {{host}}\r\nOrigin: http://{{host}}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(redeemed, 200, "{answer}");
    let token = serde_json::from_str::<Value>(&answer).expect("a JSON answer")["token"]
        .as_str()
        .expect("a token")
        .to_owned();
    let call = |host: &str, origin: &str| {
        exchange_at(
            &format!("127.0.0.1:{proxy_port}"),
            &format!(
                "POST /web/capabilities/project.list HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            ),
        )
        .0
    };
    let authority = named.strip_prefix("http://").expect("an http origin");
    let numeric = format!("127.0.0.1:{port}");
    assert_eq!(call(authority, &named), 200, "the page at {named}");
    assert_eq!(
        through_proxy(
            proxy_port,
            &named,
            "GET /issues/ABC-1 HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .0,
        200,
        "the issue page at {named}"
    );
    assert_eq!(listed_with(&address, &token), 200, "the page at {address}");
    let other = format!("other.localhost:{proxy_port}");
    for (host, origin) in [
        (authority, format!("http://{numeric}")),
        (numeric.as_str(), named.clone()),
        (authority, format!("https://{authority}")),
        (
            "quadratique.localhost",
            "http://quadratique.localhost".to_owned(),
        ),
        (other.as_str(), format!("http://{other}")),
    ] {
        assert_eq!(call(host, &origin), 403, "Host {host}, Origin {origin}");
    }

    stop(&home, elsewhere.path());
    let later = ui_url(&home, elsewhere.path(), &app);
    stop(&home, elsewhere.path());
    assert_eq!(later["url"], format!("{named}/"), "a later start: {later}");
}

/// `ui --origin ""` forgets the origin, and the running server applies it at once: `ui` links to the numeric address
/// again, and `server status` gives it alone.
#[test]
fn ui_with_an_empty_origin_forgets_it_at_once() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let named = ui_with(
        &home,
        elsewhere.path(),
        &app,
        &["--origin", "http://quadratique.localhost"],
    )
    .ok();

    let cleared = ui_with(&home, elsewhere.path(), &app, &["--origin", ""]).ok();
    let status = server_status(&home, elsewhere.path());
    stop(&home, elsewhere.path());

    assert_eq!(named["url"], "http://quadratique.localhost/", "{named}");
    let url = url_of(&cleared);
    assert!(url.starts_with("http://127.0.0.1:"), "{cleared}");
    assert_eq!(status["web"], json!(url), "{status}");
    assert_eq!(status.get("address"), None, "{status}");
    assert!(!home.path().join("origin").exists());
}

/// `ui --port <port>` with a server running, which a supervisor may have started: the server moves its web app to the
/// port, with no restart, and keeps it.
#[test]
fn ui_with_a_new_port_moves_the_running_web_app_there() {
    let home = Home::new();
    let elsewhere = outside();
    let app = built_app(elsewhere.path());
    let before = url_of(&ui_url(&home, elsewhere.path(), &app));
    let pid = server_status(&home, elsewhere.path())["pid"].clone();
    let port = free_port();

    let moved = ui_with(
        &home,
        elsewhere.path(),
        &app,
        &["--port", &port.to_string()],
    )
    .ok();
    let status = server_status(&home, elsewhere.path());
    stop(&home, elsewhere.path());

    let url = format!("http://127.0.0.1:{port}/");
    assert_ne!(before, url);
    assert_eq!(moved["url"], url, "{moved}");
    assert_eq!(moved["addressKept"], true, "{moved}");
    assert_eq!(status["pid"], pid, "the server was restarted: {status}");
}

#[test]
fn an_origin_that_is_not_only_a_scheme_a_host_and_a_port_is_refused_and_says_why() {
    let home = Home::new();
    let elsewhere = outside();

    for (given, why) in [
        (
            "quadratique.localhost",
            "does not start with http:// or https://",
        ),
        ("http://quadratique.localhost/app", "has a path"),
        ("http://me@quadratique.localhost", "has a user name"),
        ("http://quadratique.localhost:99999", "has a port (99999)"),
    ] {
        let refused = home
            .quadratique(elsewhere.path())
            .args(["ui", "--origin", given])
            .run();
        assert_eq!(refused.code, 3, "{given}: {refused:?}");
        assert!(refused.stderr.contains("invalid-input"), "{refused:?}");
        assert!(refused.stderr.contains(why), "{given}: {refused:?}");
    }
    assert!(!home.path().join("origin").exists());
    let status = server_status(&home, elsewhere.path());
    assert_eq!(
        status["running"], false,
        "a refused flag started a server: {status}"
    );
}

/// A fake `systemctl` and `loginctl` that record their arguments, one call per line.
fn fake_service_manager(bin: &Path, calls: &Path, linger: &str) {
    std::fs::create_dir_all(bin).expect("a folder for the fakes");
    for (name, answer) in [("systemctl", ""), ("loginctl", linger)] {
        let script = bin.join(name);
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"{name} $*\" >> '{}'\nprintf '%s' '{answer}'\n",
                calls.display()
            ),
        )
        .expect("a fake");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("an executable fake");
    }
}

/// `service install` writes a user unit that runs this binary's `serve --take-over` with the installer's data folder,
/// replaces one an earlier install wrote, enables and restarts it, and says whether it starts at login or at boot.
/// `service uninstall` disables it and removes the file; a second one changes nothing.
#[test]
fn service_install_writes_enables_and_restarts_the_unit_and_uninstall_removes_it() {
    let home = Home::new();
    let elsewhere = outside();
    let bin = elsewhere.path().join("bin");
    let calls = elsewhere.path().join("calls");
    fake_service_manager(&bin, &calls, "no");
    let config = elsewhere.path().join("config");
    let unit = config.join("systemd/user/quadratique.service");
    std::fs::create_dir_all(unit.parent().expect("its folder")).expect("the unit folder");
    std::fs::write(
        &unit,
        "[Service]\nExecStart=/old/quadratique serve --take-over\n",
    )
    .expect("an earlier install's unit");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let service = |action: &str| {
        home.quadratique(elsewhere.path())
            .env("PATH", &path)
            .env("XDG_CONFIG_HOME", &config.display().to_string())
            .args(["service", action])
            .run()
    };

    let installed = service("install").ok();
    let text = std::fs::read_to_string(&unit).expect("the unit");
    let installed_calls = std::fs::read_to_string(&calls).expect("the calls");
    std::fs::remove_file(&calls).expect("the calls are cleared");
    let removed = service("uninstall").ok();
    let removed_calls = std::fs::read_to_string(&calls).expect("the calls");
    let again = service("uninstall").ok();

    assert_eq!(installed["starts"], "at login", "{installed}");
    assert!(
        installed["atBoot"]
            .as_str()
            .is_some_and(|advice| advice.contains("loginctl enable-linger")),
        "{installed}"
    );
    assert!(text.contains("serve --take-over\n"), "{text}");
    assert!(!text.contains("/old/quadratique"), "{text}");
    assert!(
        text.contains(&format!(
            "Environment=\"QUADRATIQUE_HOME={}\"",
            home.path().display()
        )),
        "{text}"
    );
    assert!(text.contains("WantedBy=default.target"), "{text}");
    let uid = quadratique_server::home::own_account();
    assert_eq!(
        installed_calls,
        format!(
            "systemctl --user daemon-reload\nsystemctl --user enable quadratique.service\nsystemctl --user restart quadratique.service\nloginctl show-user {uid} --property=Linger --value\n"
        )
    );
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(!unit.exists());
    assert_eq!(
        removed_calls,
        "systemctl --user disable --now quadratique.service\nsystemctl --user daemon-reload\n"
    );
    assert_eq!(again["removed"], false, "{again}");
}
