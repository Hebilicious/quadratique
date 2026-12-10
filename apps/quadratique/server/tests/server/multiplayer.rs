use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt as _;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use acid_cat_core::http::{EventTransport, HttpClient};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use quadratique_core::auth::jwt::test_support::{
    P256SigningKey, sign_es256, sign_rs256, test_jwks,
};
use quadratique_server::app::{GitRuntime, application};
use quadratique_server::auth::csrf::Origin;
use quadratique_server::auth::oauth::OAuthProviderConfig;
use quadratique_server::auth::store::AuthStore;
use quadratique_server::git::runtime::LocalGitRuntime;
use quadratique_server::hosted_auth::{
    CfAccessConfig, HostedAuth, HostedAuthConfig, NativeHttpClient, OAuthConfig, StaticJwks,
};
use quadratique_server::serve;
use quadratique_server::store::Store;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::repository::{Repository, git};
use crate::support::{Running, Who, call, ids, private_home, reasons, within};

struct RawResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl RawResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn set_cookie(&self, name: &str) -> Option<String> {
        let prefix = format!("{name}=");
        for (k, v) in &self.headers {
            if k.eq_ignore_ascii_case("set-cookie")
                && let Some(rest) = v.strip_prefix(&prefix)
            {
                let value = rest.split(';').next().unwrap_or("");
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
        None
    }
}

async fn raw_http(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> RawResponse {
    let mut stream = TcpStream::connect(address).await.expect("connect TCP");
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() || method == "POST" {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).await.expect("write");

    let mut raw = Vec::new();
    within("raw HTTP response", stream.read_to_end(&mut raw))
        .await
        .expect("read");
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("u16");
    let headers = lines
        .filter_map(|line| {
            line.split_once(':')
                .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect();
    RawResponse {
        status,
        headers,
        body: body.to_owned(),
    }
}

async fn send_ws_text_frame(stream: &mut TcpStream, payload: &str) {
    let bytes = payload.as_bytes();
    let mut frame = vec![0x81u8];
    if bytes.len() < 126 {
        frame.push(0x80 | (bytes.len() as u8));
    } else {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    }
    let mask = [0x12u8, 0x34, 0x56, 0x78];
    frame.extend_from_slice(&mask);
    for (i, b) in bytes.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    stream.write_all(&frame).await.expect("write ws frame");
}

async fn read_ws_text_frame(stream: &mut TcpStream) -> String {
    let mut hdr = [0u8; 2];
    within("ws frame header", stream.read_exact(&mut hdr))
        .await
        .expect("ws header");
    let len_byte = hdr[1] & 0x7f;
    let len = if len_byte < 126 {
        len_byte as usize
    } else if len_byte == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).await.expect("ws len16");
        u16::from_be_bytes(ext) as usize
    } else {
        panic!("unexpected jumbo ws frame in test");
    };
    let mut payload = vec![0u8; len];
    within("ws frame payload", stream.read_exact(&mut payload))
        .await
        .expect("ws payload");
    String::from_utf8(payload).expect("utf8 ws payload")
}

async fn open_ws(
    address: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<TcpStream, u16> {
    let mut stream = TcpStream::connect(address).await.expect("connect WS TCP");
    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: {address}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write upgrade");

    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        let n = within("ws upgrade head", stream.read(&mut byte))
            .await
            .expect("read byte");
        if n == 0 {
            break;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf);
    let status: u16 = head
        .lines()
        .next()
        .expect("ws status line")
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("u16");
    if status != 101 {
        return Err(status);
    }
    Ok(stream)
}

async fn open_sse(addr: SocketAddr, bearer: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("connect SSE");
    let req = format!(
        "POST /api/events/issue.changed HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = [0u8; 256];
    let n = within("sse headers", stream.read(&mut buf))
        .await
        .expect("sse head");
    let head = String::from_utf8_lossy(&buf[..n]);
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    stream
}

async fn assert_stream_closes(mut stream: TcpStream, what: &str) {
    let closed = tokio::time::timeout(Duration::from_secs(2), async {
        let mut sink = [0u8; 64];
        loop {
            match stream.read(&mut sink).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    })
    .await;
    assert!(
        closed.is_ok(),
        "{what} did not close immediately on revocation"
    );
}

async fn spawn_mock_oauth_server() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock oauth");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stream);
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).await.is_err() {
                    return;
                }
                let mut content_len = 0usize;
                let mut auth_bearer = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.is_err() || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("authorization") {
                            auth_bearer = v.trim().to_owned();
                        }
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut body).await;
                }
                let body_str = String::from_utf8_lossy(&body);
                let (status, json_body) = if request_line.starts_with("POST /oauth/token") {
                    let token = if body_str.contains("code=code-alice") {
                        "oauth-tok-alice"
                    } else if body_str.contains("code=code-bob") {
                        "oauth-tok-bob"
                    } else {
                        "oauth-tok-mallory"
                    };
                    (
                        "200 OK",
                        json!({ "access_token": token, "token_type": "bearer" }).to_string(),
                    )
                } else if request_line.starts_with("GET /user/emails") {
                    let email = match auth_bearer.as_str() {
                        "Bearer oauth-tok-alice" => "alice@example.com",
                        "Bearer oauth-tok-bob" => "bob@example.com",
                        _ => "mallory@example.com",
                    };
                    (
                        "200 OK",
                        json!([{ "email": email, "primary": true, "verified": true }]).to_string(),
                    )
                } else if request_line.starts_with("GET /user") {
                    let login = match auth_bearer.as_str() {
                        "Bearer oauth-tok-alice" => "Alice",
                        "Bearer oauth-tok-bob" => "bob",
                        _ => "mallory",
                    };
                    (
                        "200 OK",
                        json!({ "login": login, "name": login }).to_string(),
                    )
                } else {
                    ("404 Not Found", "{}".into())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json_body}",
                    json_body.len()
                );
                let mut stream = reader.into_inner();
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (addr, handle)
}

struct HostedHarness {
    served: serve::Served,
    origin: String,
    store: Store,
    home: tempfile::TempDir,
    auth: HostedAuth,
}

impl HostedHarness {
    async fn start(cf_access: Option<CfAccessConfig>, oauth: Option<OAuthConfig>) -> Self {
        let home = private_home();
        let store = Store::open(home.path().join("workspace.sqlite")).expect("open store");
        let app = application().expect("app");
        let git: Arc<dyn GitRuntime> = Arc::new(LocalGitRuntime::without_watcher());
        let public_origin = Arc::new(OnceLock::new());
        let config = HostedAuthConfig {
            public_origin: Arc::clone(&public_origin),
            cf_access,
            oauth,
            data_folder: Some(home.path().to_path_buf()),
            device_poll_interval_secs: None,
        };
        let auth = HostedAuth::new(store.clone(), app, git, config);
        let served = serve::serve(
            "127.0.0.1:0".parse().expect("loopback"),
            auth.routes(vec![]),
        )
        .await
        .expect("serve hosted");
        let origin = served.url();
        let _ = public_origin.set(Origin::parse(&origin).expect("origin"));
        auth.bootstrap().await.expect("bootstrap");
        Self {
            served,
            origin,
            store,
            home,
            auth,
        }
    }

    fn client(&self, path: &str) -> HttpClient {
        HttpClient::new(&format!("{}{path}", self.origin))
            .expect("client")
            .header("Origin", &self.origin)
            .expect("origin header")
    }
}

async fn oauth_cookie(address: SocketAddr, code: &str, redirect: Option<&str>) -> RawResponse {
    let login_path = match redirect {
        Some(target) => format!("/auth/login?redirect={target}"),
        None => "/auth/login".into(),
    };
    let login = raw_http(address, "GET", &login_path, &[], "").await;
    assert_eq!(login.status, 302, "login failed: {}", login.body);
    let location = login.header("location").expect("Location");
    let state = location
        .split('&')
        .find_map(|kv| kv.strip_prefix("state="))
        .expect("state query");
    let state_cookie = login
        .set_cookie("quadratique_oauth_state")
        .expect("oauth state cookie");
    let callback_path = format!("/auth/callback?code={code}&state={state}");
    let cookie_header = format!("quadratique_oauth_state={state_cookie}");
    raw_http(
        address,
        "GET",
        &callback_path,
        &[("Cookie", &cookie_header)],
        "",
    )
    .await
}

#[tokio::test]
async fn hosted_principal_stamping_strips_spoofed_header_and_keeps_declared_agent_metadata() {
    let harness = HostedHarness::start(None, None).await;
    let now = jiff::Timestamp::now();
    harness
        .store
        .auth_write(move |db| {
            let user = AuthStore::ensure_cf_access_user(
                db,
                "usr-alice",
                "alice",
                Some("alice@example.com"),
                None,
                now,
            )?;
            AuthStore::create_token(
                db,
                "tok-alice",
                Some(&user.id),
                "alice-cli",
                "qdt_alice_secret",
                now,
                None,
            )?;
            AuthStore::create_token(db, "tok-ci", None, "ci-bot", "qdt_ci_secret", now, None)?;
            Ok::<_, quadratique_server::auth::store::AuthError>(())
        })
        .await
        .expect("seed auth");

    let unauth_raw = raw_http(
        harness.served.address,
        "POST",
        "/api/capabilities/project.list",
        &[("Content-Type", "application/json")],
        "{}",
    )
    .await;
    assert_eq!(unauth_raw.status, 401);

    let spoofed_actor = json!({
        "kind": "agent",
        "name": "[sec]claude-code(t3)@w1",
        "role": "sec",
        "harness": "claude-code",
        "host": "t3",
        "session": "s-real",
        "principal": { "kind": "user", "id": "evil-spoofed" }
    })
    .to_string();
    let alice_client = harness
        .client("/api")
        .header("Authorization", "Bearer qdt_alice_secret")
        .unwrap()
        .header("Quadratique-Actor", &spoofed_actor)
        .unwrap();

    call(
        &alice_client,
        "project.create",
        json!({ "key": "DEM", "name": "Demo" }),
    )
    .await
    .expect("create project");
    let created = call(
        &alice_client,
        "issue.create",
        json!({ "project": "DEM", "title": "Auth check", "acceptance": "Verified." }),
    )
    .await
    .expect("create issue");
    let created_id = created["issue"]["id"].as_str().unwrap();
    let shown = call(&alice_client, "issue.get", json!({ "issue": created_id }))
        .await
        .expect("get issue");
    let author = &shown["issue"]["createdBy"];
    assert_eq!(author["kind"], "agent");
    assert_eq!(author["harness"], "claude-code");
    assert_eq!(author["host"], "t3");
    assert_eq!(
        author["principal"],
        json!({ "kind": "user", "id": "usr-alice" })
    );

    let ci_client = harness
        .client("/api")
        .header("Authorization", "Bearer qdt_ci_secret")
        .unwrap();
    let ci_created = call(
        &ci_client,
        "issue.create",
        json!({ "project": "DEM", "title": "CI issue", "acceptance": "Done." }),
    )
    .await
    .expect("ci create");
    let ci_id = ci_created["issue"]["id"].as_str().unwrap();
    let ci_shown = call(&ci_client, "issue.get", json!({ "issue": ci_id }))
        .await
        .expect("ci get");
    assert_eq!(
        ci_shown["issue"]["createdBy"]["principal"],
        json!({ "kind": "token", "id": "tok-ci" })
    );
}

#[tokio::test]
async fn user_scoped_human_assignee_matches_human_filter_live_and_as_of_and_allows_trusted_humans()
{
    let harness = HostedHarness::start(None, None).await;
    let now = jiff::Timestamp::now();
    harness
        .store
        .auth_write(move |db| {
            AuthStore::ensure_cf_access_user(db, "usr-bob", "bob", None, None, now)?;
            AuthStore::create_token(db, "tok-bob", Some("usr-bob"), "bob", "qdt_bob", now, None)?;
            Ok::<_, quadratique_server::auth::store::AuthError>(())
        })
        .await
        .expect("seed bob");

    let bob_human = harness
        .client("/api")
        .header("Authorization", "Bearer qdt_bob")
        .unwrap()
        .header("Quadratique-Actor", r#"{"kind":"human","name":"bob"}"#)
        .unwrap();
    let bob_agent = harness
        .client("/api")
        .header("Authorization", "Bearer qdt_bob")
        .unwrap()
        .header(
            "Quadratique-Actor",
            r#"{"kind":"agent","name":"claude-code@w1","harness":"claude-code"}"#,
        )
        .unwrap();

    call(
        &bob_human,
        "project.create",
        json!({ "key": "DEM", "name": "Demo" }),
    )
    .await
    .expect("project");

    let i1 = call(
        &bob_human,
        "issue.create",
        json!({
            "project": "DEM",
            "title": "Any human",
            "acceptance": "Done",
            "assignee": { "kind": "human" }
        }),
    )
    .await
    .unwrap()["issue"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let c2 = call(
        &bob_human,
        "issue.create",
        json!({
            "project": "DEM",
            "title": "For Alice",
            "acceptance": "Done",
            "assignee": { "kind": "human", "user": "alice" }
        }),
    )
    .await
    .unwrap();
    let i2 = c2["issue"]["id"].as_str().unwrap().to_owned();
    let rev2 = c2["issue"]["revision"].as_i64().unwrap();
    let _i3 = call(
        &bob_human,
        "issue.create",
        json!({
            "project": "DEM",
            "title": "Security role",
            "acceptance": "Done",
            "assignee": { "kind": "agent", "role": "security" }
        }),
    )
    .await
    .unwrap();

    let commit_before = call(&bob_human, "history.query", json!({ "limit": 1 }))
        .await
        .unwrap()["items"][0]["commit"]
        .as_str()
        .unwrap()
        .to_owned();

    call(
        &bob_human,
        "issue.update",
        json!({ "issue": i2, "revision": rev2, "title": "For Alice updated" }),
    )
    .await
    .expect("bob updates teammate issue");

    let live_human = call(
        &bob_human,
        "issue.list",
        json!({ "assignee": { "kind": "human" } }),
    )
    .await
    .unwrap();
    assert_eq!(ids(&live_human["items"]), vec![i1.clone(), i2.clone()]);

    let as_of_human = call(
        &bob_human,
        "issue.list",
        json!({ "assignee": { "kind": "human" }, "asOf": commit_before }),
    )
    .await
    .unwrap();
    assert_eq!(ids(&as_of_human["items"]), vec![i1.clone(), i2.clone()]);

    let only_alice = call(
        &bob_human,
        "issue.list",
        json!({ "assignee": { "kind": "human", "user": "alice" } }),
    )
    .await
    .unwrap();
    assert_eq!(ids(&only_alice["items"]), vec![i2.clone()]);

    let agent_refused = call(
        &bob_agent,
        "issue.update",
        json!({ "issue": i2, "revision": rev2 + 1, "status": "done" }),
    )
    .await;
    assert_eq!(agent_refused.unwrap_err()["_tag"], "HumanOnly");
}

#[tokio::test]
async fn machine_id_and_holder_key_isolate_claims_across_machines_and_principals_live_and_as_of() {
    let harness = HostedHarness::start(None, None).await;
    let now = jiff::Timestamp::now();
    harness
        .store
        .auth_write(move |db| {
            AuthStore::ensure_cf_access_user(db, "usr-a", "alice", None, None, now)?;
            AuthStore::ensure_cf_access_user(db, "usr-b", "bob", None, None, now)?;
            AuthStore::create_token(db, "tok-a", Some("usr-a"), "a", "qdt_a", now, None)?;
            AuthStore::create_token(db, "tok-b", Some("usr-b"), "b", "qdt_b", now, None)?;
            Ok::<_, quadratique_server::auth::store::AuthError>(())
        })
        .await
        .expect("seed");

    let make_agent = |token: &str,
                      machine: &str,
                      worktree: &str,
                      branch: &str,
                      harness_name: Option<&str>,
                      session: Option<&str>| {
        let mut actor = json!({
            "kind": "agent",
            "name": "agent@demo",
        });
        if let Some(h) = harness_name {
            actor["harness"] = json!(h);
        }
        if let Some(s) = session {
            actor["session"] = json!(s);
        }
        harness
            .client("/api")
            .header("Authorization", &format!("Bearer {token}"))
            .unwrap()
            .header("Quadratique-Actor", &actor.to_string())
            .unwrap()
            .header("Quadratique-Repository", "/repo/.git")
            .unwrap()
            .header("Quadratique-Worktree", worktree)
            .unwrap()
            .header("Quadratique-Branch", branch)
            .unwrap()
            .header("Quadratique-Machine", machine)
            .unwrap()
    };

    let a_m1 = make_agent("qdt_a", "laptop-1", "/w/demo", "feat-1", None, None);
    let a_m2 = make_agent("qdt_a", "laptop-2", "/w/demo", "feat-1", None, None);
    let b_m1 = make_agent("qdt_b", "laptop-1", "/w/demo", "feat-1", None, None);

    call(
        &a_m1,
        "project.create",
        json!({ "key": "DEM", "name": "Demo" }),
    )
    .await
    .unwrap();
    let i1 = call(
        &a_m1,
        "issue.create",
        json!({ "project": "DEM", "title": "Sessionless claim", "acceptance": "Done" }),
    )
    .await
    .unwrap()["issue"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let claimed = call(&a_m1, "issue.claim", json!({ "issue": i1 }))
        .await
        .expect("claim m1");
    assert_eq!(claimed["issue"]["claim"]["machine"], "laptop-1");
    assert_eq!(
        claimed["issue"]["claim"]["holder"]["principal"],
        json!({ "kind": "user", "id": "usr-a" })
    );

    assert_eq!(
        call(&a_m2, "issue.claim", json!({ "issue": i1 }))
            .await
            .unwrap_err()["_tag"],
        "Held"
    );
    assert_eq!(
        call(&b_m1, "issue.claim", json!({ "issue": i1 }))
            .await
            .unwrap_err()["_tag"],
        "Held"
    );
    call(
        &a_m1,
        "issue.finish",
        json!({ "issue": i1, "evidence": "done" }),
    )
    .await
    .expect("original machine finishes");

    let i2 = call(
        &a_m1,
        "issue.create",
        json!({ "project": "DEM", "title": "Sessioned claim", "acceptance": "Done" }),
    )
    .await
    .unwrap()["issue"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let sess_a1 = make_agent(
        "qdt_a",
        "laptop-1",
        "/w/one",
        "feat",
        Some("claude-code"),
        Some("s-shared"),
    );
    let sess_a2 = make_agent(
        "qdt_a",
        "laptop-2",
        "/w/two",
        "feat",
        Some("claude-code"),
        Some("s-shared"),
    );
    let sess_b = make_agent(
        "qdt_b",
        "laptop-1",
        "/w/one",
        "feat",
        Some("claude-code"),
        Some("s-shared"),
    );

    call(&sess_a1, "issue.claim", json!({ "issue": i2 }))
        .await
        .expect("alice claims i2");
    let as_of_claim = call(&sess_a1, "history.query", json!({ "limit": 1 }))
        .await
        .unwrap()["items"][0]["commit"]
        .as_str()
        .unwrap()
        .to_owned();

    assert_eq!(
        call(&sess_b, "issue.claim", json!({ "issue": i2 }))
            .await
            .unwrap_err()["_tag"],
        "Held"
    );
    call(&sess_a2, "issue.claim", json!({ "issue": i2 }))
        .await
        .expect("alice other worktree keeps session");

    call(
        &sess_a1,
        "issue.finish",
        json!({ "issue": i2, "evidence": "done" }),
    )
    .await
    .expect("finish");
    let a_ready = call(
        &sess_a2,
        "issue.get",
        json!({ "issue": i2, "asOf": as_of_claim }),
    )
    .await
    .unwrap();
    let b_ready = call(
        &sess_b,
        "issue.get",
        json!({ "issue": i2, "asOf": as_of_claim }),
    )
    .await
    .unwrap();
    assert!(reasons(&a_ready["issue"]["notReady"]).contains("mine"));
    assert!(reasons(&b_ready["issue"]["notReady"]).contains("claimed"));
}

#[tokio::test]
async fn canonical_remotes_normalize_override_preserve_bound_since_and_keep_github_checks_only() {
    let running = crate::support::start().await;
    let repo = Repository::new();
    git(
        &repo.root,
        &[
            "remote",
            "add",
            "origin",
            "git@gitlab.com:Org/Sub/Group/app.git",
        ],
    );
    git(&repo.root, &["config", "branch.main.remote", "origin"]);
    git(
        &repo.root,
        &["config", "branch.main.merge", "refs/heads/main"],
    );

    let caller = Who {
        actor: Some(json!({ "kind": "human", "name": "sam" })),
        repository: Some(repo.common_dir()),
        worktree: Some(repo.root.display().to_string()),
        branch: Some("main".into()),
    };

    let created = running
        .ok(
            &caller,
            "project.create",
            json!({
                "key": "GLB",
                "name": "GitLab Subgroup",
                "remote": "ssh://git@codeberg.org/Owner/Forked.git"
            }),
        )
        .await;
    assert_eq!(created["remote"], "https://codeberg.org/Owner/Forked");

    let invalid = running
        .failure(
            &caller,
            "project.update",
            json!({ "project": "GLB", "remote": "file:///tmp/repo.git" }),
        )
        .await;
    assert_eq!(invalid["_tag"], "InvalidRemote");

    let updated_gl = running
        .ok(
            &caller,
            "project.update",
            json!({ "project": "GLB", "remote": "git@gitlab.com:Org/Sub/Group/app.git" }),
        )
        .await;
    assert_eq!(updated_gl["remote"], "https://gitlab.com/Org/Sub/Group/app");

    let updated_bb = running
        .ok(
            &caller,
            "project.update",
            json!({ "project": "GLB", "remote": "git@bitbucket.org:Team/Service.git" }),
        )
        .await;
    assert_eq!(updated_bb["remote"], "https://bitbucket.org/Team/Service");

    let local_only = Repository::new();
    let local_caller = Who {
        actor: Some(json!({ "kind": "human", "name": "sam" })),
        repository: Some(local_only.common_dir()),
        worktree: Some(local_only.root.display().to_string()),
        branch: Some("main".into()),
    };
    running
        .ok(
            &local_caller,
            "project.create",
            json!({ "key": "LOC", "name": "Local First" }),
        )
        .await;
    let issue_id = running
        .ok(
            &local_caller,
            "issue.create",
            json!({ "project": "LOC", "title": "Held during rebind", "acceptance": "Yes" }),
        )
        .await["issue"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let feat_wt = local_only.worktree("rebind-branch");
    let agent = Who {
        actor: Some(
            json!({ "kind": "agent", "name": "claude-code@rebind-branch", "harness": "claude-code" }),
        ),
        repository: Some(local_only.common_dir()),
        worktree: Some(feat_wt.display().to_string()),
        branch: Some("rebind-branch".into()),
    };
    running
        .ok(&agent, "issue.claim", json!({ "issue": issue_id }))
        .await;

    let before_rebind = running.server_bound_since("LOC").await;

    let rebound = running
        .ok(
            &local_caller,
            "project.update",
            json!({
                "project": "LOC",
                "remote": "https://github.com/Owner/LocalMigrated.git",
                "preserveBoundSince": true
            }),
        )
        .await;
    assert_eq!(rebound["remote"], "https://github.com/Owner/LocalMigrated");
    assert_eq!(running.server_bound_since("LOC").await, before_rebind);

    let gl_repo = Repository::new();
    std::fs::create_dir_all(gl_repo.root.join(".github/workflows")).unwrap();
    std::fs::write(gl_repo.root.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
    git(
        &gl_repo.root,
        &["remote", "add", "origin", "https://gitlab.com/Org/Repo.git"],
    );
    git(&gl_repo.root, &["config", "branch.main.remote", "origin"]);
    let gl_caller = Who {
        actor: Some(json!({ "kind": "human", "name": "sam" })),
        repository: Some(gl_repo.common_dir()),
        worktree: Some(gl_repo.root.display().to_string()),
        branch: Some("main".into()),
    };
    running
        .ok(
            &gl_caller,
            "project.create",
            json!({ "key": "CHK", "name": "GitLab No GH Checks" }),
        )
        .await;
    let chk_issue = running
        .ok(
            &gl_caller,
            "issue.create",
            json!({ "project": "CHK", "title": "Non-GH", "acceptance": "Ok" }),
        )
        .await["issue"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let chk_wt = gl_repo.worktree("feat-gl");
    let chk_agent = Who {
        actor: Some(
            json!({ "kind": "agent", "name": "claude-code@feat-gl", "harness": "claude-code" }),
        ),
        repository: Some(gl_repo.common_dir()),
        worktree: Some(chk_wt.display().to_string()),
        branch: Some("feat-gl".into()),
    };
    running
        .ok(&chk_agent, "issue.claim", json!({ "issue": chk_issue }))
        .await;
    running
        .ok(
            &chk_agent,
            "issue.finish",
            json!({ "issue": chk_issue, "evidence": "ready" }),
        )
        .await;
    let shown = running
        .ok(&gl_caller, "issue.get", json!({ "issue": chk_issue }))
        .await;
    assert_eq!(
        shown["issue"]["work"]["pullRequest"],
        "https://gitlab.com/Org/Repo/-/tree/feat-gl"
    );
    assert!(shown["issue"].get("checks").is_none());
}

trait BoundSinceExt {
    async fn server_bound_since(&self, project: &str) -> Option<i64>;
}

impl BoundSinceExt for Running {
    async fn server_bound_since(&self, project: &str) -> Option<i64> {
        let project = project.to_owned();
        let db = self.home().join("workspace.sqlite");
        tokio::task::spawn_blocking(move || {
            let conn = rusqlite::Connection::open(db).ok()?;
            conn.query_row(
                "SELECT bound_since FROM projects WHERE key = ?1",
                [&project],
                |row| row.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten()
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn cf_access_jwt_jwks_verifies_rs256_es256_service_token_and_rejects_forgeries() {
    let p256_sk = P256SigningKey::from_slice(&[9u8; 32]).unwrap();
    let issuer = "https://team.cloudflareaccess.com";
    let audience = "aud-hosted-test";
    let cf = CfAccessConfig {
        issuer: issuer.into(),
        audience: audience.into(),
        jwks: Arc::new(StaticJwks(test_jwks(p256_sk.verifying_key()))),
    };
    let harness = HostedHarness::start(Some(cf), None).await;
    let exp = jiff::Timestamp::now().as_second() + 600;

    let admin_jwt = sign_rs256(
        &json!({ "alg": "RS256", "kid": "rsa-1" }),
        &json!({
            "iss": issuer,
            "aud": [audience],
            "exp": exp,
            "sub": "cf-admin",
            "email": "admin@example.com",
            "name": "Admin User"
        }),
    );
    let member_jwt = sign_es256(
        &p256_sk,
        &json!({ "alg": "ES256", "kid": "ec-1" }),
        &json!({
            "iss": issuer,
            "aud": [audience],
            "exp": exp,
            "sub": "cf-member",
            "email": "member@example.com"
        }),
    );
    let service_jwt = sign_es256(
        &p256_sk,
        &json!({ "alg": "ES256", "kid": "ec-1" }),
        &json!({
            "iss": issuer,
            "aud": audience,
            "exp": exp,
            "common_name": "deploy-bot"
        }),
    );

    let allowlist = raw_http(
        harness.served.address,
        "GET",
        "/auth/allowlist",
        &[("Cf-Access-Jwt-Assertion", &admin_jwt)],
        "",
    )
    .await;
    assert_eq!(allowlist.status, 200);

    let member_allowlist = raw_http(
        harness.served.address,
        "GET",
        "/auth/allowlist",
        &[("Cf-Access-Jwt-Assertion", &member_jwt)],
        "",
    )
    .await;
    assert_eq!(member_allowlist.status, 403);

    let service_client = harness
        .client("/api")
        .header("Cf-Access-Jwt-Assertion", &service_jwt)
        .unwrap();
    call(
        &service_client,
        "project.create",
        json!({ "key": "CF", "name": "CF" }),
    )
    .await
    .unwrap();
    let created = call(
        &service_client,
        "issue.create",
        json!({ "project": "CF", "title": "Service", "acceptance": "Ok" }),
    )
    .await
    .unwrap();
    let created_id = created["issue"]["id"].as_str().unwrap();
    let shown = call(&service_client, "issue.get", json!({ "issue": created_id }))
        .await
        .unwrap();
    assert_eq!(
        shown["issue"]["createdBy"]["principal"],
        json!({ "kind": "token", "id": "deploy-bot" })
    );

    let expired_jwt = sign_es256(
        &p256_sk,
        &json!({ "alg": "ES256", "kid": "ec-1" }),
        &json!({ "iss": issuer, "aud": [audience], "exp": 1_000_000, "email": "admin@example.com" }),
    );
    let wrong_aud = sign_es256(
        &p256_sk,
        &json!({ "alg": "ES256", "kid": "ec-1" }),
        &json!({ "iss": issuer, "aud": ["wrong"], "exp": exp, "email": "admin@example.com" }),
    );
    let none_jwt = format!(
        "{}.{}.x",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#),
        URL_SAFE_NO_PAD.encode(r#"{"iss":"https://team.cloudflareaccess.com","aud":"aud-hosted-test","exp":9999999999,"email":"admin@example.com"}"#)
    );
    for bad in [&expired_jwt, &wrong_aud, &none_jwt] {
        let resp = raw_http(
            harness.served.address,
            "POST",
            "/api/capabilities/project.list",
            &[
                ("Cf-Access-Jwt-Assertion", bad),
                ("Content-Type", "application/json"),
            ],
            "{}",
        )
        .await;
        assert_eq!(resp.status, 401, "expected 401 for bad jwt: {}", resp.body);
    }
}

#[tokio::test]
async fn oauth_allowlist_cascade_csrf_403_ws_ticket_sessions_and_token_create_file_0600() {
    let (oauth_addr, _oauth_task) = spawn_mock_oauth_server().await;
    let base = format!("http://{oauth_addr}");
    let oauth_provider = OAuthProviderConfig {
        authorize_url: format!("{base}/login/oauth/authorize"),
        token_url: format!("{base}/oauth/token"),
        userinfo_url: format!("{base}/user"),
        emails_url: Some(format!("{base}/user/emails")),
        ..OAuthProviderConfig::github("cid", "csecret")
    };
    let oauth_cfg = OAuthConfig {
        provider: oauth_provider,
        admin_login: Some("Alice".into()),
        http: Arc::new(NativeHttpClient::default()),
        session_ttl_secs: 3600,
    };
    let harness = HostedHarness::start(None, Some(oauth_cfg)).await;

    let evil_login = raw_http(
        harness.served.address,
        "GET",
        "/auth/login?redirect=//evil.example.com",
        &[],
        "",
    )
    .await;
    assert_eq!(evil_login.status, 302);
    let mallory_cb = oauth_cookie(harness.served.address, "code-mallory", None).await;
    assert_eq!(mallory_cb.status, 403);

    let alice_cb = oauth_cookie(harness.served.address, "code-alice", Some("/DEM/all")).await;
    assert_eq!(alice_cb.status, 302);
    assert_eq!(alice_cb.header("location"), Some("/DEM/all"));
    let alice_cookie_val = alice_cb
        .set_cookie("quadratique_session")
        .expect("alice session cookie");
    let alice_cookie = format!("quadratique_session={alice_cookie_val}");

    for (path, body) in [
        ("/web/capabilities/project.list", "{}"),
        ("/webmcp/capabilities/project.list", "{}"),
        ("/auth/logout", ""),
        ("/auth/ws-ticket", ""),
        ("/auth/allowlist", r#"{"login":"x"}"#),
    ] {
        let missing_origin = raw_http(
            harness.served.address,
            "POST",
            path,
            &[
                ("Cookie", &alice_cookie),
                ("Content-Type", "application/json"),
            ],
            body,
        )
        .await;
        assert_eq!(missing_origin.status, 403, "missing Origin on {path}");

        let bad_origin = raw_http(
            harness.served.address,
            "POST",
            path,
            &[
                ("Cookie", &alice_cookie),
                ("Origin", "http://127.0.0.1:1"),
                ("Content-Type", "application/json"),
            ],
            body,
        )
        .await;
        assert_eq!(bad_origin.status, 403, "bad Origin on {path}");

        let null_origin = raw_http(
            harness.served.address,
            "POST",
            path,
            &[
                ("Cookie", &alice_cookie),
                ("Origin", "null"),
                ("Content-Type", "application/json"),
            ],
            body,
        )
        .await;
        assert_eq!(null_origin.status, 403, "null Origin on {path}");
    }

    assert_eq!(
        open_ws(
            harness.served.address,
            "/web/events",
            &[("Cookie", &alice_cookie)]
        )
        .await
        .unwrap_err(),
        403
    );
    assert_eq!(
        open_ws(
            harness.served.address,
            "/web/events",
            &[("Cookie", &alice_cookie), ("Origin", "https://evil.test")]
        )
        .await
        .unwrap_err(),
        403
    );
    assert_eq!(
        open_ws(
            harness.served.address,
            "/web/events",
            &[("Cookie", &alice_cookie), ("Origin", "null")]
        )
        .await
        .unwrap_err(),
        403
    );

    let add_bob = raw_http(
        harness.served.address,
        "POST",
        "/auth/allowlist",
        &[
            ("Cookie", &alice_cookie),
            ("Origin", &harness.origin),
            ("Content-Type", "application/json"),
        ],
        r#"{"login":"bob","role":"member"}"#,
    )
    .await;
    assert_eq!(add_bob.status, 200, "{}", add_bob.body);

    let bob_cb = oauth_cookie(harness.served.address, "code-bob", None).await;
    assert_eq!(bob_cb.status, 302);
    let bob_cookie_val = bob_cb
        .set_cookie("quadratique_session")
        .expect("bob session");
    let bob_cookie = format!("quadratique_session={bob_cookie_val}");

    assert_eq!(
        raw_http(
            harness.served.address,
            "GET",
            "/auth/allowlist",
            &[("Cookie", &bob_cookie)],
            "",
        )
        .await
        .status,
        403
    );

    let alice_sessions = call(
        &harness
            .client("/web")
            .header("Cookie", &alice_cookie)
            .unwrap(),
        "session.list",
        json!({}),
    )
    .await
    .unwrap();
    let alice_sess_id = alice_sessions["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(alice_sessions["items"][0]["current"], true);

    let bob_web = harness
        .client("/web")
        .header("Cookie", &bob_cookie)
        .unwrap();
    let bob_sessions = call(&bob_web, "session.list", json!({})).await.unwrap();
    assert_eq!(bob_sessions["items"].as_array().unwrap().len(), 1);
    let bob_cannot_revoke_alice = call(
        &bob_web,
        "session.revoke",
        json!({ "session": alice_sess_id }),
    )
    .await;
    assert_eq!(bob_cannot_revoke_alice.unwrap_err()["_tag"], "NotFound");

    let token_dir = tempfile::tempdir().expect("token dir");
    let bob_token_file = token_dir.path().join("bob.token");
    let bob_api = harness
        .client("/api")
        .header("Cookie", &bob_cookie)
        .unwrap();
    let created_tok = call(
        &bob_api,
        "token.create",
        json!({ "label": "bob-cli", "file": bob_token_file.display().to_string() }),
    )
    .await
    .expect("token.create");
    let bob_raw_token = std::fs::read_to_string(&bob_token_file).expect("token file");
    assert!(bob_raw_token.starts_with("qdt_"));
    assert!(!created_tok.to_string().contains(&bob_raw_token));
    let mode = std::fs::metadata(&bob_token_file)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    assert_eq!(
        call(
            &bob_api,
            "token.create",
            json!({ "label": "rel", "file": "relative.tok" }),
        )
        .await
        .unwrap_err()["_tag"],
        "NotAbsolute"
    );
    assert_eq!(
        call(
            &bob_api,
            "token.create",
            json!({
                "label": "inside",
                "file": harness.home.path().join("bad.tok").display().to_string()
            }),
        )
        .await
        .unwrap_err()["_tag"],
        "InDataFolder"
    );
    assert_eq!(
        call(
            &bob_api,
            "token.create",
            json!({ "label": "exists", "file": bob_token_file.display().to_string() }),
        )
        .await
        .unwrap_err()["_tag"],
        "FileExists"
    );
    assert_eq!(
        call(
            &bob_api,
            "token.create",
            json!({
                "label": "bob-cli",
                "file": token_dir.path().join("dup.token").display().to_string()
            }),
        )
        .await
        .unwrap_err()["_tag"],
        "LabelTaken"
    );

    let ticket_resp = raw_http(
        harness.served.address,
        "POST",
        "/auth/ws-ticket",
        &[("Cookie", &bob_cookie), ("Origin", &harness.origin)],
        "",
    )
    .await;
    assert_eq!(ticket_resp.status, 200);
    let ticket_json: Value = serde_json::from_str(&ticket_resp.body).unwrap();
    let ws_ticket = ticket_json["ticket"].as_str().unwrap();

    assert_eq!(
        open_ws(
            harness.served.address,
            &format!("/web/events?ticket={ws_ticket}"),
            &[]
        )
        .await
        .unwrap_err(),
        403
    );

    let mut bob_ws = open_ws(
        harness.served.address,
        &format!("/web/events?ticket={ws_ticket}"),
        &[("Origin", &harness.origin)],
    )
    .await
    .expect("ws upgraded via ticket");
    send_ws_text_frame(&mut bob_ws, r#"{"type":"connection_init"}"#).await;
    let ack = read_ws_text_frame(&mut bob_ws).await;
    assert!(ack.contains("connection_ack"), "got {ack}");
    send_ws_text_frame(
        &mut bob_ws,
        r#"{"type":"subscribe","id":"s1","event":"issue.changed","input":{}}"#,
    )
    .await;

    assert_eq!(
        open_ws(
            harness.served.address,
            &format!("/web/events?ticket={ws_ticket}"),
            &[("Origin", &harness.origin)],
        )
        .await
        .unwrap_err(),
        401
    );

    let bob_sse = open_sse(harness.served.address, &bob_raw_token).await;

    let alice_ws_client = harness
        .client("/web")
        .header("Cookie", &alice_cookie)
        .unwrap()
        .events(EventTransport::WebSocket);
    let _alice_stream = alice_ws_client
        .subscribe("issue.changed", &json!({}), None, None)
        .await
        .expect("alice subscribe");

    let bob_unused_ticket_resp = raw_http(
        harness.served.address,
        "POST",
        "/auth/ws-ticket",
        &[("Cookie", &bob_cookie), ("Origin", &harness.origin)],
        "",
    )
    .await;
    let bob_unused_ticket =
        serde_json::from_str::<Value>(&bob_unused_ticket_resp.body).unwrap()["ticket"]
            .as_str()
            .unwrap()
            .to_owned();

    let rm = raw_http(
        harness.served.address,
        "DELETE",
        "/auth/allowlist/bob",
        &[("Cookie", &alice_cookie), ("Origin", &harness.origin)],
        "",
    )
    .await;
    assert_eq!(rm.status, 200, "{}", rm.body);

    assert_stream_closes(bob_ws, "bob WS").await;
    assert_stream_closes(bob_sse, "bob SSE").await;

    assert_eq!(
        open_ws(
            harness.served.address,
            &format!("/web/events?ticket={bob_unused_ticket}"),
            &[("Origin", &harness.origin)],
        )
        .await
        .unwrap_err(),
        401
    );
    assert_eq!(
        raw_http(
            harness.served.address,
            "POST",
            "/api/capabilities/project.list",
            &[
                ("Authorization", &format!("Bearer {bob_raw_token}")),
                ("Content-Type", "application/json"),
            ],
            "{}",
        )
        .await
        .status,
        401
    );

    let readd = raw_http(
        harness.served.address,
        "POST",
        "/auth/allowlist",
        &[
            ("Cookie", &alice_cookie),
            ("Origin", &harness.origin),
            ("Content-Type", "application/json"),
        ],
        r#"{"login":"bob"}"#,
    )
    .await;
    assert_eq!(readd.status, 200);
    let bob_cb2 = oauth_cookie(harness.served.address, "code-bob", None).await;
    let bob_cookie2 = format!(
        "quadratique_session={}",
        bob_cb2.set_cookie("quadratique_session").unwrap()
    );
    let bob_ws_ticket2 = serde_json::from_str::<Value>(
        &raw_http(
            harness.served.address,
            "POST",
            "/auth/ws-ticket",
            &[("Cookie", &bob_cookie2), ("Origin", &harness.origin)],
            "",
        )
        .await
        .body,
    )
    .unwrap()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut bob_ws2 = open_ws(
        harness.served.address,
        &format!("/web/events?ticket={bob_ws_ticket2}"),
        &[("Origin", &harness.origin)],
    )
    .await
    .expect("ws2");
    send_ws_text_frame(&mut bob_ws2, r#"{"type":"connection_init"}"#).await;
    let _ = read_ws_text_frame(&mut bob_ws2).await;

    let bob_web2 = harness
        .client("/web")
        .header("Cookie", &bob_cookie2)
        .unwrap();
    let bob_sid2 = call(&bob_web2, "session.list", json!({})).await.unwrap()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        call(&bob_web2, "session.revoke", json!({ "session": bob_sid2 }))
            .await
            .unwrap()["revoked"],
        true
    );
    assert_stream_closes(bob_ws2, "bob WS 2").await;

    let logout = raw_http(
        harness.served.address,
        "POST",
        "/auth/logout",
        &[("Cookie", &alice_cookie), ("Origin", &harness.origin)],
        "",
    )
    .await;
    assert_eq!(logout.status, 200);
    assert_eq!(
        raw_http(
            harness.served.address,
            "GET",
            "/auth/allowlist",
            &[("Cookie", &alice_cookie)],
            "",
        )
        .await
        .status,
        401
    );

    let alice_login3 = oauth_cookie(harness.served.address, "code-alice", None).await;
    let alice_cookie3 = format!(
        "quadratique_session={}",
        alice_login3.set_cookie("quadratique_session").unwrap()
    );
    let alice_api3 = harness
        .client("/api")
        .header("Cookie", &alice_cookie3)
        .unwrap();
    let tok_file2 = token_dir.path().join("alice-stream.token");
    call(
        &alice_api3,
        "token.create",
        json!({ "label": "alice-stream", "file": tok_file2.display().to_string() }),
    )
    .await
    .unwrap();
    let alice_bearer = std::fs::read_to_string(&tok_file2).unwrap();
    let alice_sse = open_sse(harness.served.address, &alice_bearer).await;
    assert_eq!(
        call(
            &alice_api3,
            "token.revoke",
            json!({ "label": "alice-stream" })
        )
        .await
        .unwrap()["revoked"],
        true
    );
    assert_stream_closes(alice_sse, "alice SSE").await;
}

#[tokio::test]
async fn token_ws_revocation_scoping_subdirectory_guard_and_zero_registry_leaks() {
    let harness = HostedHarness::start(None, None).await;
    let now = jiff::Timestamp::now();
    harness
        .store
        .auth_write(move |db| {
            AuthStore::add_allowlist(
                db,
                "alice",
                quadratique_server::auth::store::Role::Admin,
                None,
                now,
            )?;
            AuthStore::complete_oauth_login(
                db,
                quadratique_server::auth::store::OAuthLogin {
                    session_id: "sess-a",
                    raw_session_token: "raw-sess-a",
                    new_user_id: "usr-a",
                    login: "alice",
                    email: None,
                    display_name: None,
                    user_agent: None,
                    now,
                    expires_at: quadratique_server::auth::plus_seconds(now, 3600),
                },
            )?;
            AuthStore::create_token(
                db,
                "tok-alice",
                Some("usr-a"),
                "alice-cli",
                "qdt_alice_tok",
                now,
                None,
            )?;
            AuthStore::create_token(db, "tok-ws", None, "ws-ci", "qdt_ws_tok", now, None)?;
            Ok::<_, quadratique_server::auth::store::AuthError>(())
        })
        .await
        .expect("seed");

    let mint_ticket = |bearer: &str| {
        let addr = harness.served.address;
        let bearer = bearer.to_owned();
        async move {
            let resp = raw_http(
                addr,
                "POST",
                "/auth/ws-ticket",
                &[("Authorization", &format!("Bearer {bearer}"))],
                "",
            )
            .await;
            assert_eq!(resp.status, 200, "{}", resp.body);
            serde_json::from_str::<Value>(&resp.body).unwrap()["ticket"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };

    let personal_ticket_live = mint_ticket("qdt_alice_tok").await;
    let personal_ticket_unused = mint_ticket("qdt_alice_tok").await;
    let mut personal_ws = open_ws(
        harness.served.address,
        &format!("/web/events?ticket={personal_ticket_live}"),
        &[("Origin", &harness.origin)],
    )
    .await
    .expect("personal token WS");
    send_ws_text_frame(&mut personal_ws, r#"{"type":"connection_init"}"#).await;
    assert!(
        read_ws_text_frame(&mut personal_ws)
            .await
            .contains("connection_ack")
    );

    let alice_api = harness
        .client("/api")
        .header("Authorization", "Bearer qdt_alice_tok")
        .unwrap();
    assert_eq!(
        call(&alice_api, "token.revoke", json!({ "label": "alice-cli" }))
            .await
            .unwrap()["revoked"],
        true
    );
    assert_stream_closes(personal_ws, "personal token WS").await;
    assert_eq!(
        open_ws(
            harness.served.address,
            &format!("/web/events?ticket={personal_ticket_unused}"),
            &[("Origin", &harness.origin)],
        )
        .await
        .unwrap_err(),
        401
    );

    let ws_api = harness
        .client("/api")
        .header("Authorization", "Bearer qdt_ws_tok")
        .unwrap();
    let ws_web = harness
        .client("/web")
        .header("Authorization", "Bearer qdt_ws_tok")
        .unwrap();

    harness
        .store
        .auth_write(move |db| {
            AuthStore::create_token(
                db,
                "tok-alice-2",
                Some("usr-a"),
                "alice-secret-label",
                "qdt_alice_tok2",
                now,
                None,
            )?;
            Ok::<_, quadratique_server::auth::store::AuthError>(())
        })
        .await
        .expect("second alice token");

    let listed = call(&ws_api, "token.list", json!({})).await.unwrap();
    let labels: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, vec!["ws-ci"]);

    let sessions = call(&ws_web, "session.list", json!({})).await.unwrap();
    assert_eq!(sessions["items"], json!([]));
    assert_eq!(
        call(&ws_web, "session.revoke", json!({ "session": "sess-a" }))
            .await
            .unwrap_err()["_tag"],
        "NotFound"
    );

    let sub_path = harness
        .home
        .path()
        .join("nested")
        .join("sub")
        .join("bad.tok");
    let alice_api2 = harness
        .client("/api")
        .header("Authorization", "Bearer qdt_alice_tok2")
        .unwrap();
    assert_eq!(
        call(
            &alice_api2,
            "token.create",
            json!({ "label": "sub", "file": sub_path.display().to_string() }),
        )
        .await
        .unwrap_err()["_tag"],
        "InDataFolder"
    );

    let ws_ticket_live = mint_ticket("qdt_ws_tok").await;
    let ws_ticket_unused = mint_ticket("qdt_ws_tok").await;
    let mut ws_ws = open_ws(
        harness.served.address,
        &format!("/web/events?ticket={ws_ticket_live}"),
        &[("Origin", &harness.origin)],
    )
    .await
    .expect("workspace token WS");
    send_ws_text_frame(&mut ws_ws, r#"{"type":"connection_init"}"#).await;
    assert!(
        read_ws_text_frame(&mut ws_ws)
            .await
            .contains("connection_ack")
    );
    assert_eq!(
        call(&ws_api, "token.revoke", json!({ "label": "ws-ci" }))
            .await
            .unwrap()["revoked"],
        true
    );
    assert_stream_closes(ws_ws, "workspace token WS").await;
    assert_eq!(
        open_ws(
            harness.served.address,
            &format!("/web/events?ticket={ws_ticket_unused}"),
            &[("Origin", &harness.origin)],
        )
        .await
        .unwrap_err(),
        401
    );

    assert_eq!(harness.auth.revocations().active_registrations(), 0);
    call(&alice_api2, "project.list", json!({})).await.unwrap();
    assert_eq!(harness.auth.revocations().active_registrations(), 0);

    let sse = open_sse(harness.served.address, "qdt_alice_tok2").await;
    assert!(harness.auth.revocations().active_registrations() > 0);
    drop(sse);
    tokio::time::timeout(Duration::from_secs(2), async {
        while harness.auth.revocations().active_registrations() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("SSE registration cleaned on close");

    let t3 = mint_ticket("qdt_alice_tok2").await;
    let ws_idle = open_ws(
        harness.served.address,
        &format!("/web/events?ticket={t3}"),
        &[("Origin", &harness.origin)],
    )
    .await
    .expect("ws idle");
    assert!(harness.auth.revocations().active_registrations() > 0);
    drop(ws_idle);
    tokio::time::timeout(Duration::from_secs(2), async {
        while harness.auth.revocations().active_registrations() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("WS registration cleaned on close");
}

#[tokio::test]
async fn device_code_auth_endpoints_and_allowlist_removal_cascade() {
    let oauth = Some(OAuthConfig {
        provider: OAuthProviderConfig::github("id", "sec"),
        admin_login: Some("alice".into()),
        http: Arc::new(NativeHttpClient::default()),
        session_ttl_secs: 3600,
    });
    let harness = HostedHarness::start(None, oauth).await;
    let now = jiff::Timestamp::now();
    let exp = quadratique_server::auth::plus_seconds(now, 3600);
    harness
        .store
        .auth_write(move |db| {
            AuthStore::complete_oauth_login(
                db,
                quadratique_server::auth::store::OAuthLogin {
                    session_id: "sess-dev",
                    raw_session_token: "raw-sess-dev",
                    new_user_id: "usr-dev",
                    login: "alice",
                    email: None,
                    display_name: None,
                    user_agent: None,
                    now,
                    expires_at: exp,
                },
            )?;
            Ok::<_, quadratique_server::auth::store::AuthError>(())
        })
        .await
        .expect("seed alice");

    let redir = raw_http(
        harness.served.address,
        "GET",
        "/auth/device?user_code=ab23cd45",
        &[],
        "",
    )
    .await;
    assert_eq!(redir.status, 302);
    let loc = redir.header("location").expect("location");
    assert!(
        loc.contains("/auth/login?redirect=%2Fauth%2Fdevice%3Fuser_code%3DAB23-CD45"),
        "{loc}"
    );

    let page = raw_http(
        harness.served.address,
        "GET",
        "/auth/device?user_code=ab23cd45",
        &[("Cookie", "quadratique_session=raw-sess-dev")],
        "",
    )
    .await;
    assert_eq!(page.status, 200);
    assert!(page.body.contains("AB23-CD45"));
    assert!(page.header("content-security-policy").is_some_and(|csp| {
        csp.contains("form-action 'self'") && csp.contains("frame-ancestors 'none'")
    }));
    assert_eq!(page.header("x-frame-options"), Some("DENY"));

    let started = raw_http(
        harness.served.address,
        "POST",
        "/auth/device",
        &[("Content-Type", "application/json")],
        r#"{"label":"desk-1"}"#,
    )
    .await;
    assert_eq!(started.status, 200, "{}", started.body);
    let start_json: Value = serde_json::from_str(&started.body).unwrap();
    let device_code = start_json["deviceCode"].as_str().unwrap().to_owned();
    let user_code = start_json["userCode"].as_str().unwrap().to_owned();

    let pending = raw_http(
        harness.served.address,
        "POST",
        "/auth/device/token",
        &[("Content-Type", "application/json")],
        &json!({ "deviceCode": device_code }).to_string(),
    )
    .await;
    assert_eq!(pending.status, 400);
    assert_eq!(
        serde_json::from_str::<Value>(&pending.body).unwrap()["error"],
        "authorization_pending"
    );

    let slow = raw_http(
        harness.served.address,
        "POST",
        "/auth/device/token",
        &[("Content-Type", "application/json")],
        &json!({ "deviceCode": device_code }).to_string(),
    )
    .await;
    assert_eq!(slow.status, 400);
    assert_eq!(
        serde_json::from_str::<Value>(&slow.body).unwrap()["error"],
        "slow_down"
    );

    let approved = raw_http(
        harness.served.address,
        "POST",
        "/auth/device/approve",
        &[
            ("Cookie", "quadratique_session=raw-sess-dev"),
            ("Origin", &harness.origin),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        &format!("user_code={user_code}&decision=approve"),
    )
    .await;
    assert_eq!(approved.status, 200, "{}", approved.body);
    assert!(approved.body.contains("Device approved"));
    assert!(
        approved
            .header("content-security-policy")
            .is_some_and(|csp| csp.contains("frame-ancestors 'none'"))
    );
    assert_eq!(approved.header("x-frame-options"), Some("DENY"));

    let exchanged = raw_http(
        harness.served.address,
        "POST",
        "/auth/device/token",
        &[("Content-Type", "application/json")],
        &json!({ "deviceCode": device_code }).to_string(),
    )
    .await;
    assert_eq!(exchanged.status, 200, "{}", exchanged.body);
    let token_json: Value = serde_json::from_str(&exchanged.body).unwrap();
    let bearer = token_json["token"].as_str().unwrap().to_owned();
    assert_eq!(token_json["tokenLabel"], "desk-1");

    let api = harness
        .client("/api")
        .header("Authorization", &format!("Bearer {bearer}"))
        .unwrap();
    call(&api, "project.list", json!({})).await.unwrap();

    let hosted_proj = harness
        .client("/api")
        .header("Authorization", &format!("Bearer {bearer}"))
        .unwrap()
        .header("quadratique-repository", "/home/alice/client-repo/.git")
        .unwrap();
    let created_hosted = call(
        &hosted_proj,
        "project.create",
        json!({
            "key": "HST",
            "name": "Hosted No Path",
            "remote": "https://github.com/Org/HostedNoPath.git"
        }),
    )
    .await
    .unwrap();
    assert!(
        created_hosted["repository"].is_null(),
        "hosted project must not store client path: {created_hosted}"
    );

    let bearer_approve = raw_http(
        harness.served.address,
        "POST",
        "/auth/device/approve",
        &[
            ("Authorization", &format!("Bearer {bearer}")),
            ("Origin", &harness.origin),
            ("Content-Type", "application/json"),
        ],
        &json!({ "userCode": "ABCD-EFGH", "approve": true }).to_string(),
    )
    .await;
    assert_eq!(bearer_approve.status, 403);

    let started2 = raw_http(
        harness.served.address,
        "POST",
        "/auth/device",
        &[("Content-Type", "application/json")],
        "{}",
    )
    .await;
    let s2: Value = serde_json::from_str(&started2.body).unwrap();
    let dc2 = s2["deviceCode"].as_str().unwrap().to_owned();
    let uc2 = s2["userCode"].as_str().unwrap().to_owned();
    let ap2 = raw_http(
        harness.served.address,
        "POST",
        "/auth/device/approve",
        &[
            ("Cookie", "quadratique_session=raw-sess-dev"),
            ("Origin", &harness.origin),
            ("Content-Type", "application/json"),
            ("Accept", "application/json"),
        ],
        &json!({ "userCode": uc2, "approve": true }).to_string(),
    )
    .await;
    assert_eq!(ap2.status, 200);
    let removed = raw_http(
        harness.served.address,
        "DELETE",
        "/auth/allowlist/alice",
        &[
            ("Cookie", "quadratique_session=raw-sess-dev"),
            ("Origin", &harness.origin),
        ],
        "",
    )
    .await;
    assert_eq!(removed.status, 200);
    let expired = raw_http(
        harness.served.address,
        "POST",
        "/auth/device/token",
        &[("Content-Type", "application/json")],
        &json!({ "deviceCode": dc2 }).to_string(),
    )
    .await;
    assert_eq!(expired.status, 400);
    assert_eq!(
        serde_json::from_str::<Value>(&expired.body).unwrap()["error"],
        "expired_token"
    );
}
