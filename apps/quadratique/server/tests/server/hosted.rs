use std::io::BufRead;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use quadratique_core::auth::jwt::test_support::{
    P256SigningKey, p256_signing_key, sign_es256, sign_rs256, test_jwks,
};
use quadratique_core::auth::oauth::OAuthProviderConfig;
use quadratique_core::auth::{format_utc_seconds, hex_lower};
use quadratique_core::forge::crypto::hmac_sha256;
use quadratique_core::forge::{ForgeCredentials, ForgeWebhookSecrets};
use quadratique_core::git::remote::ForgeKind;
use quadratique_server::hosted::{
    self, HostedCfAccessOptions, HostedError, HostedForgeOptions, HostedOAuthOptions, HostedServer,
    HostedServerOptions, TlsSource,
};
use quadratique_server::web::WebApp;
use rustls::pki_types::{CertificateDer, ServerName};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::support::{
    RawResponse, assert_stream_closes, private_home, raw_http_on, sse_open_on, within,
    ws_read_text, ws_send_text, ws_upgrade_on,
};

fn cap_value(resp: &RawResponse) -> Value {
    assert_eq!(
        resp.status, 200,
        "unexpected HTTP {}: {}",
        resp.status, resp.body
    );
    let parsed: Value = serde_json::from_str(&resp.body)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}): {}", resp.body));
    assert_eq!(
        parsed["ok"],
        Value::Bool(true),
        "capability failed: {}",
        resp.body
    );
    parsed["value"].clone()
}

fn test_cert() -> (String, String, CertificateDer<'static>) {
    let generated =
        rcgen::generate_simple_self_signed(["localhost".to_owned(), "127.0.0.1".to_owned()])
            .expect("generate self-signed cert");
    let cert_pem = generated.cert.pem();
    let key_pem = generated.signing_key.serialize_pem();
    let cert_der = CertificateDer::from(generated.cert.der().as_ref().to_vec());
    (cert_pem, key_pem, cert_der)
}

fn tls_connector(cert_der: &CertificateDer<'static>) -> TlsConnector {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert_der.clone()).expect("add test root cert");
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("TLS versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

async fn connect_tls(addr: SocketAddr, cert_der: &CertificateDer<'static>) -> TlsStream<TcpStream> {
    let stream = TcpStream::connect(addr).await.expect("connect TCP");
    let server_name = ServerName::try_from("127.0.0.1".to_owned()).expect("valid server name");
    tls_connector(cert_der)
        .connect(server_name, stream)
        .await
        .expect("TLS handshake")
}

async fn https_request(
    addr: SocketAddr,
    cert_der: &CertificateDer<'static>,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> RawResponse {
    let mut tls = connect_tls(addr, cert_der).await;
    raw_http_on(&mut tls, addr, method, path, headers, body.as_bytes()).await
}

async fn open_wss(
    addr: SocketAddr,
    cert_der: &CertificateDer<'static>,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<TlsStream<TcpStream>, u16> {
    let mut tls = connect_tls(addr, cert_der).await;
    ws_upgrade_on(&mut tls, addr, path, headers).await?;
    Ok(tls)
}

async fn open_https_sse(
    addr: SocketAddr,
    cert_der: &CertificateDer<'static>,
    bearer: &str,
) -> TlsStream<TcpStream> {
    let mut tls = connect_tls(addr, cert_der).await;
    sse_open_on(&mut tls, addr, bearer).await;
    tls
}

async fn oauth_session_cookie(
    addr: SocketAddr,
    cert_der: &CertificateDer<'static>,
    code: &str,
) -> String {
    let login = https_request(addr, cert_der, "GET", "/auth/login", &[], "").await;
    assert_eq!(login.status, 302);
    let state_cookie = login
        .set_cookie("quadratique_oauth_state")
        .expect("state cookie");
    let callback = https_request(
        addr,
        cert_der,
        "GET",
        &format!("/auth/callback?code={code}&state={state_cookie}"),
        &[("Cookie", &format!("quadratique_oauth_state={state_cookie}"))],
        "",
    )
    .await;
    assert_eq!(callback.status, 302);
    let sess_val = callback
        .set_cookie("quadratique_session")
        .expect("session cookie");
    format!("quadratique_session={sess_val}")
}

async fn spawn_http_mock<F>(handler: F) -> (SocketAddr, tokio::task::JoinHandle<()>)
where
    F: Fn(&str, &str, &str) -> (u16, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock server");
    let addr = listener.local_addr().expect("mock addr");
    let handler = Arc::new(handler);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut content_len = 0usize;
                let mut header_end = None;
                loop {
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if header_end.is_none()
                        && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let head = String::from_utf8_lossy(&raw[..pos]);
                        for line in head.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && raw.len() >= end + content_len
                    {
                        break;
                    }
                }
                let Some(end) = header_end else {
                    return;
                };
                let head = String::from_utf8_lossy(&raw[..end]);
                let first_line = head.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let target = parts.next().unwrap_or("/");
                let body = String::from_utf8_lossy(&raw[end..]).into_owned();
                let (status, resp_body) = handler(method, target, &body);
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (addr, task)
}

fn base_options(
    data_dir: &std::path::Path,
    cert_pem: String,
    key_pem: String,
    web_dir: &std::path::Path,
) -> HostedServerOptions {
    HostedServerOptions {
        data_dir: data_dir.to_path_buf(),
        listen: "127.0.0.1:0".parse().expect("loopback"),
        public_origin: None,
        tls: Some(TlsSource::Pem { cert_pem, key_pem }),
        behind_proxy: false,
        web_app: WebApp::Directory(web_dir.to_path_buf()),
        max_connections: 128,
        request_limit: Duration::from_secs(10),
        cf_access: None,
        oauth: None,
        allow_token_only: false,
        bootstrap_token: None,
        forge: None,
        device_poll_interval_secs: None,
        extra_root_certs: Vec::new(),
    }
}

fn temp_web_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("web dir");
    std::fs::write(
        dir.path().join("index.html"),
        "<!doctype html><html><head><title>Quadratique Hosted Test</title></head><body>ok</body></html>",
    )
    .expect("write index.html");
    dir
}

#[tokio::test]
async fn hosted_https_serves_health_web_ui_rejects_plaintext_and_enforces_startup_guards() {
    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();
    let cert_file = tempfile::NamedTempFile::new().expect("cert file");
    std::fs::write(cert_file.path(), &cert_pem).expect("write cert file");

    let mut opts = base_options(home.path(), cert_pem.clone(), key_pem.clone(), web.path());
    opts.allow_token_only = true;
    let server = HostedServer::start(opts)
        .await
        .expect("hosted server starts");
    assert!(server.is_tls());
    assert!(server.public_origin().is_https());

    hosted::healthcheck(
        server.address(),
        Some(server.public_origin()),
        Some(cert_file.path()),
    )
    .await
    .expect("TLS healthcheck passes");

    let (other_cert_pem, _, _) = test_cert();
    let other_cert_file = tempfile::NamedTempFile::new().expect("other cert file");
    std::fs::write(other_cert_file.path(), &other_cert_pem).expect("write other cert");
    let mismatch = hosted::healthcheck(
        server.address(),
        Some(server.public_origin()),
        Some(other_cert_file.path()),
    )
    .await
    .expect_err("mismatched leaf cert rejected");
    assert!(
        mismatch.contains("TLS healthcheck handshake failed"),
        "{mismatch}"
    );

    let health = https_request(server.address(), &cert_der, "GET", "/health", &[], "").await;
    assert_eq!(health.status, 200);
    let parsed: Value = serde_json::from_str(&health.body).expect("json health");
    assert_eq!(parsed["status"], "ok");
    assert_eq!(parsed["schema"], quadratique_server::store::SCHEMA_VERSION);

    let root = https_request(server.address(), &cert_der, "GET", "/", &[], "").await;
    assert_eq!(root.status, 200);
    assert!(root.body.contains("Quadratique Hosted Test"));

    let deep = https_request(server.address(), &cert_der, "GET", "/all/board", &[], "").await;
    assert_eq!(deep.status, 200);
    assert!(deep.body.contains("Quadratique Hosted Test"));

    let mut plain = TcpStream::connect(server.address()).await.expect("connect");
    plain
        .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .await
        .expect("write plaintext");
    let mut reply = Vec::new();
    let _ = plain.read_to_end(&mut reply).await;
    assert!(!String::from_utf8_lossy(&reply).contains("HTTP/1.1 200"));

    let mut second_opts = base_options(home.path(), cert_pem.clone(), key_pem.clone(), web.path());
    second_opts.allow_token_only = true;
    assert!(matches!(
        HostedServer::start(second_opts).await,
        Err(HostedError::Owned(_))
    ));

    let git_parent = tempfile::tempdir().expect("git dir");
    std::fs::create_dir(git_parent.path().join(".git")).expect("mkdir .git");
    std::fs::write(
        git_parent.path().join(".git/HEAD"),
        "ref: refs/heads/main\n",
    )
    .expect("write HEAD");
    let mut git_opts = base_options(
        &git_parent.path().join("data"),
        cert_pem.clone(),
        key_pem.clone(),
        web.path(),
    );
    git_opts.allow_token_only = true;
    assert!(matches!(
        HostedServer::start(git_opts).await,
        Err(HostedError::Store(_))
    ));

    let sym_parent = tempfile::tempdir().expect("sym dir");
    let sym_target = sym_parent.path().join("real");
    let sym_link = sym_parent.path().join("link");
    std::fs::create_dir(&sym_target).expect("mkdir");
    std::os::unix::fs::symlink(&sym_target, &sym_link).expect("symlink");
    let mut sym_opts = base_options(&sym_link, cert_pem.clone(), key_pem.clone(), web.path());
    sym_opts.allow_token_only = true;
    assert!(matches!(
        HostedServer::start(sym_opts).await,
        Err(HostedError::Config(_))
    ));

    let loose_dir = tempfile::tempdir().expect("loose dir");
    std::fs::set_permissions(loose_dir.path(), std::fs::Permissions::from_mode(0o755))
        .expect("chmod 0755");
    let mut loose_opts = base_options(loose_dir.path(), cert_pem, key_pem, web.path());
    loose_opts.allow_token_only = true;
    let loose_err = HostedServer::start(loose_opts)
        .await
        .err()
        .expect("0755 data directory rejected");
    assert!(
        loose_err.to_string().contains("unsafe permissions"),
        "{loose_err}"
    );

    server.shutdown_draining(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn hosted_https_authenticates_cf_access_with_live_jwks_rotation_and_service_token() {
    let key1 = p256_signing_key();
    let key2 = P256SigningKey::from_slice(&[11u8; 32]).expect("key2");
    let jwks_state = Arc::new(Mutex::new(test_jwks(key1.verifying_key())));
    let jwks_state_srv = Arc::clone(&jwks_state);

    let (jwks_addr, jwks_task) = spawn_http_mock(move |_, path, _| {
        if path == "/cdn-cgi/access/certs" {
            (200, jwks_state_srv.lock().unwrap().clone())
        } else {
            (404, "{}".into())
        }
    })
    .await;

    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();
    let issuer = "https://team.cloudflareaccess.com";
    let audience = "aud-vps-test";

    let mut opts = base_options(home.path(), cert_pem, key_pem, web.path());
    opts.cf_access = Some(HostedCfAccessOptions {
        issuer: issuer.into(),
        audience: audience.into(),
        jwks_url: Some(format!("http://{jwks_addr}/cdn-cgi/access/certs")),
        jwks_override: None,
    });
    let server = HostedServer::start(opts)
        .await
        .expect("start CF Access server");
    let exp = Timestamp::now().as_second() + 600;

    let admin_jwt = sign_rs256(
        &json!({ "alg": "RS256", "kid": "rsa-1" }),
        &json!({
            "iss": issuer,
            "aud": [audience],
            "exp": exp,
            "sub": "cf-1",
            "email": "alice@example.com",
            "name": "Alice"
        }),
    );
    let create_proj = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/project.create",
        &[
            ("Cf-Access-Jwt-Assertion", &admin_jwt),
            ("Content-Type", "application/json"),
        ],
        r#"{"key":"CF","name":"CF"}"#,
    )
    .await;
    let _ = cap_value(&create_proj);

    let p2_point = key2.verifying_key().to_sec1_bytes();
    let x = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        &p2_point[1..33],
    );
    let y = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        &p2_point[33..65],
    );
    *jwks_state.lock().unwrap() = json!({
        "keys": [{ "kty": "EC", "kid": "ec-rotated", "alg": "ES256", "use": "sig", "crv": "P-256", "x": x, "y": y }]
    })
    .to_string();

    let rotated_service_jwt = sign_es256(
        &key2,
        &json!({ "alg": "ES256", "kid": "ec-rotated" }),
        &json!({
            "iss": issuer,
            "aud": audience,
            "exp": exp,
            "common_name": "ci-bot@vps"
        }),
    );
    let created = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/issue.create",
        &[
            ("Cf-Access-Jwt-Assertion", &rotated_service_jwt),
            ("Content-Type", "application/json"),
        ],
        r#"{"project":"CF","title":"Rotated Key","acceptance":"Passes"}"#,
    )
    .await;
    let created_json = cap_value(&created);
    let created_id = created_json["issue"]["id"]
        .as_str()
        .expect("created issue id");
    let shown = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/issue.get",
        &[
            ("Cf-Access-Jwt-Assertion", &rotated_service_jwt),
            ("Content-Type", "application/json"),
        ],
        &json!({ "issue": created_id }).to_string(),
    )
    .await;
    let shown_json = cap_value(&shown);
    assert_eq!(
        shown_json["issue"]["createdBy"]["principal"],
        json!({ "kind": "token", "id": "ci-bot@vps" })
    );

    jwks_task.abort();
    server.shutdown_draining(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn hosted_https_oauth_admin_bootstrap_cli_tokens_wss_subscriptions_and_revocation() {
    let (oauth_addr, oauth_task) = spawn_http_mock(|method, path, body| {
        if method == "POST" && path == "/login/oauth/access_token" {
            return (200, r#"{"access_token":"at-alice"}"#.into());
        }
        if method == "GET" && path == "/api/v1/user" {
            return (
                200,
                r#"{"username":"alice","email":"alice@example.com","full_name":"Alice"}"#.into(),
            );
        }
        let _ = body;
        (404, "{}".into())
    })
    .await;

    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();
    let mut opts = base_options(home.path(), cert_pem, key_pem, web.path());
    opts.oauth = Some(HostedOAuthOptions {
        provider: OAuthProviderConfig::forgejo(&format!("http://{oauth_addr}"), "cid", "csec"),
        admin_login: Some("alice".into()),
        session_ttl_secs: 3600,
        http_override: None,
    });
    let server = HostedServer::start(opts).await.expect("start OAuth server");
    let origin = server.public_origin().to_string();

    let cookie = oauth_session_cookie(server.address(), &cert_der, "c1").await;

    let ticket_resp = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/auth/ws-ticket",
        &[("Cookie", &cookie), ("Origin", &origin)],
        "",
    )
    .await;
    assert_eq!(ticket_resp.status, 200, "{}", ticket_resp.body);
    let ws_ticket = serde_json::from_str::<Value>(&ticket_resp.body).unwrap()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();

    let mut wss = open_wss(
        server.address(),
        &cert_der,
        &format!("/web/events?ticket={ws_ticket}"),
        &[("Origin", &origin)],
    )
    .await
    .expect("WSS upgraded");
    ws_send_text(&mut wss, r#"{"type":"connection_init"}"#).await;
    let ack = ws_read_text(&mut wss).await;
    assert!(ack.contains("connection_ack"), "got {ack}");
    ws_send_text(
        &mut wss,
        r#"{"type":"subscribe","id":"sub1","event":"issue.changed","input":{}}"#,
    )
    .await;

    let create_proj = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/project.create",
        &[
            ("Cookie", &cookie),
            ("Origin", &origin),
            ("Content-Type", "application/json"),
        ],
        r#"{"key":"VPS","name":"VPS"}"#,
    )
    .await;
    let _ = cap_value(&create_proj);
    let create_issue = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/issue.create",
        &[
            ("Cookie", &cookie),
            ("Origin", &origin),
            ("Content-Type", "application/json"),
        ],
        r#"{"project":"VPS","title":"Live WSS","acceptance":"Event received"}"#,
    )
    .await;
    let _ = cap_value(&create_issue);

    let event_frame = within("WSS issue.changed VPS-1", async {
        loop {
            let msg = ws_read_text(&mut wss).await;
            if msg.contains("VPS-1") {
                return msg;
            }
        }
    })
    .await;
    assert!(event_frame.contains("VPS-1"), "{event_frame}");

    let logout = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/auth/logout",
        &[("Cookie", &cookie), ("Origin", &origin)],
        "",
    )
    .await;
    assert_eq!(logout.status, 200);
    assert_stream_closes(wss, "WSS connection after logout").await;

    let outside_dir = tempfile::tempdir().expect("outside token dir");
    let token_path = outside_dir.path().join("cli.token");
    let now = Timestamp::now();
    let cookie2 = oauth_session_cookie(server.address(), &cert_der, "c2").await;

    let create_tok = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/token.create",
        &[
            ("Cookie", &cookie2),
            ("Origin", &origin),
            ("Content-Type", "application/json"),
        ],
        &json!({
            "label": "vps-cli",
            "file": token_path.to_str().unwrap(),
        })
        .to_string(),
    )
    .await;
    let _ = cap_value(&create_tok);
    let raw_tok = std::fs::read_to_string(&token_path)
        .unwrap()
        .trim()
        .to_owned();
    let mode = std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let sse = open_https_sse(server.address(), &cert_der, &raw_tok).await;
    let revoke_tok = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/token.revoke",
        &[
            ("Authorization", &format!("Bearer {raw_tok}")),
            ("Content-Type", "application/json"),
        ],
        r#"{"label":"vps-cli"}"#,
    )
    .await;
    let _ = cap_value(&revoke_tok);
    assert_stream_closes(sse, "HTTPS SSE stream after token.revoke").await;

    let _ = format_utc_seconds(now);
    oauth_task.abort();
    server.shutdown_draining(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn hosted_https_forge_webhooks_and_periodic_reconciliation_timer() {
    type MockForgeState = Option<(String, Vec<(String, String)>)>;
    let sha1 = format!("{:040x}", 1);
    let sha2 = format!("{:040x}", 2);
    let sha3 = format!("{:040x}", 3);
    let tree_root = format!("{:040x}", 99);

    let mock_state: Arc<Mutex<MockForgeState>> = Arc::new(Mutex::new(None));
    let mock_state_srv = Arc::clone(&mock_state);
    let s1 = sha1.clone();
    let tr = tree_root.clone();

    let (forge_addr, forge_task) = spawn_http_mock(move |_, path, _| {
        let state = mock_state_srv.lock().unwrap().clone();
        if path.ends_with("/repos/acme/demo/commits/main") {
            return match state {
                Some((head_sha, _)) => (200, json!({ "sha": head_sha }).to_string()),
                None => (404, "{}".into()),
            };
        }
        if path.contains("/repos/acme/demo/compare/") {
            let Some((_, commits)) = state else {
                return (404, "{}".into());
            };
            let commit_items: Vec<Value> = commits
                .iter()
                .map(|(sha, msg)| json!({ "sha": sha, "commit": { "message": msg } }))
                .collect();
            return (
                200,
                json!({
                    "status": "ahead",
                    "ahead_by": commit_items.len(),
                    "merge_base_commit": { "sha": s1 },
                    "commits": commit_items,
                })
                .to_string(),
            );
        }
        if path.contains("/repos/acme/demo/git/commits/") {
            return (200, json!({ "tree": { "sha": tr } }).to_string());
        }
        if path.contains("/repos/acme/demo/git/trees/") {
            return (200, json!({ "truncated": false, "tree": [] }).to_string());
        }
        (404, "{}".into())
    })
    .await;

    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();
    let mut opts = base_options(home.path(), cert_pem, key_pem, web.path());
    opts.allow_token_only = true;
    opts.forge = Some(HostedForgeOptions {
        credentials: ForgeCredentials::default().with_token(
            "github.com",
            ForgeKind::GitHub,
            format!("http://{forge_addr}"),
            "gh-token",
        ),
        webhook_secrets: ForgeWebhookSecrets {
            github: Some("wh-secret".into()),
            ..Default::default()
        },
        reconcile_interval: Some(Duration::from_millis(50)),
    });
    let server = HostedServer::start(opts).await.expect("start forge server");

    let raw_tok = "qdt_admin_forge_test".to_owned();
    let now = Timestamp::now();
    server
        .store()
        .auth_write({
            let raw_tok = raw_tok.clone();
            move |db| {
                let u = quadratique_server::auth::store::AuthStore::ensure_cf_access_user(
                    db,
                    "usr-1",
                    "alice",
                    Some("alice@example.com"),
                    None,
                    now,
                )?;
                quadratique_server::auth::store::AuthStore::create_token(
                    db,
                    "tok-1",
                    Some(&u.id),
                    "cli",
                    &raw_tok,
                    now,
                    None,
                )
            }
        })
        .await
        .expect("seed token");

    let auth_header = format!("Bearer {raw_tok}");
    let create_proj = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/project.create",
        &[
            ("Authorization", &auth_header),
            ("Content-Type", "application/json"),
        ],
        r#"{"key":"FORGE","name":"Forge","remote":"https://github.com/acme/demo","defaultBranch":"main"}"#,
    )
    .await;
    let _ = cap_value(&create_proj);

    let wf = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/project.update",
        &[
            ("Authorization", &auth_header),
            ("Quadratique-Actor", r#"{"kind":"human","name":"alice"}"#),
            ("Content-Type", "application/json"),
        ],
        &json!({
            "project": "FORGE",
            "workflow": {
                "statuses": [
                    { "key": "todo", "name": "todo", "category": "unstarted" },
                    { "key": "started", "name": "started", "category": "started" },
                    { "key": "merged", "name": "merged", "category": "completed" }
                ],
                "moves": {
                    "claim": "started",
                    "review": "started",
                    "merge": "merged",
                    "release": "todo"
                }
            }
        })
        .to_string(),
    )
    .await;
    let _ = cap_value(&wf);

    for title in ["Webhook issue", "Missed webhook issue"] {
        let resp = https_request(
            server.address(),
            &cert_der,
            "POST",
            "/api/capabilities/issue.create",
            &[
                ("Authorization", &auth_header),
                ("Content-Type", "application/json"),
            ],
            &json!({ "project": "FORGE", "title": title, "acceptance": "Ok" }).to_string(),
        )
        .await;
        let _ = cap_value(&resp);
    }

    let webhook_body = json!({
        "ref": "refs/heads/main",
        "before": sha1,
        "after": sha2,
        "repository": { "html_url": "https://github.com/acme/demo" },
        "commits": [{ "id": sha2, "message": "fix: one\n\nRefs: FORGE-1" }]
    })
    .to_string();
    let sig = format!(
        "sha256={}",
        hex_lower(&hmac_sha256(b"wh-secret", webhook_body.as_bytes()))
    );
    let wh_resp = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/webhooks/github",
        &[
            ("Content-Type", "application/json"),
            ("X-GitHub-Event", "push"),
            ("X-GitHub-Delivery", "dlv-1"),
            ("X-Hub-Signature-256", &sig),
        ],
        &webhook_body,
    )
    .await;
    assert_eq!(wh_resp.status, 200, "{}", wh_resp.body);
    let wh_json: Value = serde_json::from_str(&wh_resp.body).unwrap();
    assert_eq!(wh_json["landedCommits"], 1);

    let i1 = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/issue.get",
        &[
            ("Authorization", &auth_header),
            ("Content-Type", "application/json"),
        ],
        r#"{"issue":"FORGE-1"}"#,
    )
    .await;
    assert_eq!(cap_value(&i1)["issue"]["status"], "merged");

    *mock_state.lock().unwrap() = Some((
        sha3.clone(),
        vec![(sha3.clone(), "fix: missed webhook\n\nRefs: FORGE-2".into())],
    ));

    within("periodic reconcile timer settles FORGE-2", async {
        loop {
            let i2 = https_request(
                server.address(),
                &cert_der,
                "POST",
                "/api/capabilities/issue.get",
                &[
                    ("Authorization", &auth_header),
                    ("Content-Type", "application/json"),
                ],
                r#"{"issue":"FORGE-2"}"#,
            )
            .await;
            let status = serde_json::from_str::<Value>(&i2.body)
                .ok()
                .filter(|v| v["ok"] == Value::Bool(true))
                .and_then(|v| v["value"]["issue"]["status"].as_str().map(str::to_owned));
            if status.as_deref() == Some("merged") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;

    forge_task.abort();
    server.shutdown_draining(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn hosted_server_binary_starts_over_tls_passes_healthcheck_and_drains_on_sigterm() {
    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();
    let tls_dir = tempfile::tempdir().expect("tls dir");
    let cert_path = tls_dir.path().join("cert.pem");
    let key_path = tls_dir.path().join("key.pem");
    std::fs::write(&cert_path, &cert_pem).expect("write cert");
    std::fs::write(&key_path, &key_pem).expect("write key");

    let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind free port");
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let origin = format!("https://127.0.0.1:{port}");

    let bin = env!("CARGO_BIN_EXE_quadratique-server");
    let mut child = Command::new(bin)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args([
            "--data-dir",
            home.path().to_str().unwrap(),
            "--listen",
            &addr.to_string(),
            "--public-origin",
            &origin,
            "--tls-cert",
            cert_path.to_str().unwrap(),
            "--tls-key",
            key_path.to_str().unwrap(),
            "--web-dir",
            web.path().to_str().unwrap(),
            "--allow-token-only",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn quadratique-server");

    let stderr = child.stderr.take().expect("stderr");
    let mut reader = std::io::BufReader::new(stderr);
    let mut startup_line = String::new();
    let read_res = within("binary startup line", async {
        tokio::task::spawn_blocking(move || {
            reader.read_line(&mut startup_line).map(|_| startup_line)
        })
        .await
        .expect("join")
    })
    .await
    .expect("read stderr");
    assert!(
        read_res.contains("mode tls"),
        "unexpected startup stderr: {read_res}"
    );

    let addr_hc = addr.to_string();
    let origin_hc = origin.clone();
    let cert_path_hc = cert_path.clone();
    let hc_output = tokio::task::spawn_blocking(move || {
        Command::new(bin)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .args([
                "healthcheck",
                "--listen",
                &addr_hc,
                "--public-origin",
                &origin_hc,
                "--tls-cert",
                cert_path_hc.to_str().unwrap(),
            ])
            .output()
            .expect("run healthcheck")
    })
    .await
    .expect("join hc");
    assert!(
        hc_output.status.success(),
        "healthcheck failed: {}",
        String::from_utf8_lossy(&hc_output.stderr)
    );

    let health = https_request(addr, &cert_der, "GET", "/health", &[], "").await;
    assert_eq!(health.status, 200);
    assert!(health.body.contains("\"ok\""));

    let root = https_request(addr, &cert_der, "GET", "/", &[], "").await;
    assert_eq!(root.status, 200);
    assert!(root.body.contains("Quadratique Hosted Test"));

    let pid = rustix::process::Pid::from_raw(child.id() as i32).expect("valid pid");
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("send SIGTERM");

    let status = within("child exit on SIGTERM", async move {
        tokio::task::spawn_blocking(move || child.wait().expect("wait child"))
            .await
            .expect("join wait")
    })
    .await;
    assert!(
        status.success(),
        "child exited non-zero on SIGTERM: {status}"
    );
}

#[tokio::test]
async fn hosted_healthcheck_pins_ca_signed_leaf_and_shutdown_bounds_stuck_reconcile() {
    let ca_key = rcgen::KeyPair::generate().expect("ca key");
    let mut ca_params =
        rcgen::CertificateParams::new(["Quadratique Test CA".to_owned()]).expect("ca params");
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca_issuer = rcgen::CertifiedIssuer::self_signed(ca_params, ca_key).expect("ca issuer");

    let leaf_key = rcgen::KeyPair::generate().expect("leaf key");
    let leaf_params =
        rcgen::CertificateParams::new(["localhost".to_owned(), "127.0.0.1".to_owned()])
            .expect("leaf params");
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &ca_issuer)
        .expect("sign leaf");
    let leaf_pem = leaf_cert.pem();
    let leaf_key_pem = leaf_key.serialize_pem();
    let ca_der = CertificateDer::from(ca_issuer.der().as_ref().to_vec());

    let home = private_home();
    let web = temp_web_dir();
    let leaf_file = tempfile::NamedTempFile::new().expect("leaf file");
    std::fs::write(leaf_file.path(), &leaf_pem).expect("write leaf only pem");

    let forge_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind slow forge");
    let forge_addr = forge_listener.local_addr().expect("addr");
    let hit_reconcile = Arc::new(tokio::sync::Notify::new());
    let hit_reconcile_srv = Arc::clone(&hit_reconcile);
    let forge_task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = forge_listener.accept().await else {
                return;
            };
            let hit = Arc::clone(&hit_reconcile_srv);
            tokio::spawn(async move {
                let mut req_buf = [0u8; 1024];
                let n = stream.read(&mut req_buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&req_buf[..n]);
                if head.contains("/git/trees/") {
                    let body = json!({ "truncated": false, "tree": [] }).to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    return;
                }
                hit.notify_one();
                tokio::time::sleep(Duration::from_secs(5)).await;
            });
        }
    });

    let mut opts = base_options(home.path(), leaf_pem, leaf_key_pem, web.path());
    opts.allow_token_only = true;
    opts.forge = Some(HostedForgeOptions {
        credentials: ForgeCredentials::default().with_token(
            "github.com",
            ForgeKind::GitHub,
            format!("http://{forge_addr}"),
            "gh-token",
        ),
        webhook_secrets: ForgeWebhookSecrets::default(),
        reconcile_interval: Some(Duration::from_millis(20)),
    });
    let server = HostedServer::start(opts)
        .await
        .expect("start server with CA-signed leaf cert");

    hosted::healthcheck(
        server.address(),
        Some(server.public_origin()),
        Some(leaf_file.path()),
    )
    .await
    .expect("CA-signed leaf-only cert passes pinned healthcheck");

    let raw_tok = "qdt_slow_reconcile_test";
    let now = Timestamp::now();
    server
        .store()
        .auth_write(move |db| {
            let u = quadratique_server::auth::store::AuthStore::ensure_cf_access_user(
                db, "usr-slow", "alice", None, None, now,
            )?;
            quadratique_server::auth::store::AuthStore::create_token(
                db,
                "tok-slow",
                Some(&u.id),
                "cli",
                raw_tok,
                now,
                None,
            )
        })
        .await
        .expect("seed user token");

    let create_proj = https_request(
        server.address(),
        &ca_der,
        "POST",
        "/api/capabilities/project.create",
        &[
            ("Authorization", &format!("Bearer {raw_tok}")),
            ("Content-Type", "application/json"),
        ],
        r#"{"key":"SLOW","name":"Slow","remote":"https://github.com/acme/slow","defaultBranch":"main"}"#,
    )
    .await;
    let _ = cap_value(&create_proj);

    within(
        "reconcile hits hung forge endpoint",
        hit_reconcile.notified(),
    )
    .await;

    let start = std::time::Instant::now();
    server.shutdown_draining(Duration::from_millis(150)).await;
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "shutdown_draining blocked on slow reconcile: {elapsed:?}"
    );
    forge_task.abort();
}

#[tokio::test]
async fn bootstrap_token_auth_session_store_routes_and_redacts_debug() {
    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();
    let boot_secret = "bootstrap-token-secret-value-1234";

    let secret_file = tempfile::NamedTempFile::new().expect("secret file");
    std::fs::write(secret_file.path(), format!("{boot_secret}\n")).expect("write secret");
    let short_file = tempfile::NamedTempFile::new().expect("short file");
    std::fs::write(short_file.path(), "too-short").expect("write short");

    let home_str = home.path().to_str().unwrap().to_owned();
    let web_str = web.path().to_str().unwrap().to_owned();
    let secret_str = secret_file.path().to_str().unwrap().to_owned();
    let short_str = short_file.path().to_str().unwrap().to_owned();
    let env_map = |extra: &[(&str, &str)]| {
        let mut pairs: Vec<(String, String)> = vec![
            ("QUADRATIQUE_HOME".to_owned(), home_str.clone()),
            ("QUADRATIQUE_WEB".to_owned(), web_str.clone()),
            (
                "QUADRATIQUE_PUBLIC_ORIGIN".to_owned(),
                "https://board.example.com".to_owned(),
            ),
            ("QUADRATIQUE_BEHIND_PROXY".to_owned(), "true".to_owned()),
        ];
        for (k, v) in extra {
            pairs.push(((*k).to_owned(), (*v).to_owned()));
        }
        move |name: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| std::ffi::OsString::from(v))
        }
    };

    let cfg = quadratique_server::hosted::HostedConfig::from_args_and_env(
        &[],
        env_map(&[("QUADRATIQUE_BOOTSTRAP_TOKEN_FILE", &secret_str)]),
    )
    .expect("bootstrap token satisfies auth modes");
    assert!(!format!("{cfg:?}").contains(boot_secret));

    let err = quadratique_server::hosted::HostedConfig::from_args_and_env(
        &[],
        env_map(&[("QUADRATIQUE_BOOTSTRAP_TOKEN_FILE", &short_str)]),
    )
    .expect_err("short bootstrap token rejected");
    assert!(err.to_string().contains("16"), "{err}");

    let mut opts = base_options(home.path(), cert_pem, key_pem, web.path());
    opts.bootstrap_token = Some(boot_secret.to_owned());
    assert!(!format!("{opts:?}").contains(boot_secret));
    let server = HostedServer::start(opts)
        .await
        .expect("start hosted with bootstrap token");

    let unauth_sess =
        https_request(server.address(), &cert_der, "GET", "/auth/session", &[], "").await;
    assert_eq!(unauth_sess.status, 200);
    let parsed: Value = serde_json::from_str(&unauth_sess.body).unwrap();
    assert_eq!(parsed["hosted"], true);
    assert_eq!(parsed["authenticated"], false);

    let auth_header = format!("Bearer {boot_secret}");
    let auth_sess = https_request(
        server.address(),
        &cert_der,
        "GET",
        "/auth/session",
        &[("Authorization", &auth_header)],
        "",
    )
    .await;
    assert_eq!(auth_sess.status, 200);
    let parsed_auth: Value = serde_json::from_str(&auth_sess.body).unwrap();
    assert_eq!(parsed_auth["authenticated"], true);
    assert_eq!(parsed_auth["role"], "admin");

    let unauth_verify = https_request(
        server.address(),
        &cert_der,
        "GET",
        "/api/store/verify",
        &[],
        "",
    )
    .await;
    assert_eq!(unauth_verify.status, 401);

    let verify_ok = https_request(
        server.address(),
        &cert_der,
        "GET",
        "/api/store/verify",
        &[("Authorization", &auth_header)],
        "",
    )
    .await;
    assert_eq!(verify_ok.status, 200, "{}", verify_ok.body);
    let verify_json: Value = serde_json::from_str(&verify_ok.body).unwrap();
    assert_eq!(verify_json["fullReplayVerified"], true);

    server.shutdown_draining(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn hosted_rotating_bootstrap_token_invalidates_unused_ws_ticket() {
    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();

    let mut opts1 = base_options(home.path(), cert_pem.clone(), key_pem.clone(), web.path());
    opts1.bootstrap_token = Some("bootstrap-secret-one-12345".to_owned());
    let server1 = HostedServer::start(opts1).await.expect("start server 1");

    let ticket_resp = https_request(
        server1.address(),
        &cert_der,
        "POST",
        "/auth/ws-ticket",
        &[("Authorization", "Bearer bootstrap-secret-one-12345")],
        "",
    )
    .await;
    assert_eq!(ticket_resp.status, 200, "{}", ticket_resp.body);
    let old_ticket = serde_json::from_str::<Value>(&ticket_resp.body).unwrap()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    server1.shutdown_draining(Duration::from_millis(200)).await;

    let mut opts2 = base_options(home.path(), cert_pem, key_pem, web.path());
    opts2.bootstrap_token = Some("bootstrap-secret-two-67890".to_owned());
    let server2 = HostedServer::start(opts2).await.expect("start server 2");
    let origin2 = server2.public_origin().to_string();

    let stale_status = open_wss(
        server2.address(),
        &cert_der,
        &format!("/web/events?ticket={old_ticket}"),
        &[("Origin", &origin2)],
    )
    .await
    .expect_err("rotated bootstrap token must invalidate pre-minted ws-ticket");
    assert_eq!(stale_status, 401);

    let fresh_resp = https_request(
        server2.address(),
        &cert_der,
        "POST",
        "/auth/ws-ticket",
        &[("Authorization", "Bearer bootstrap-secret-two-67890")],
        "",
    )
    .await;
    assert_eq!(fresh_resp.status, 200, "{}", fresh_resp.body);
    let fresh_ticket = serde_json::from_str::<Value>(&fresh_resp.body).unwrap()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut fresh_ws = open_wss(
        server2.address(),
        &cert_der,
        &format!("/web/events?ticket={fresh_ticket}"),
        &[("Origin", &origin2)],
    )
    .await
    .expect("fresh ws-ticket succeeds after rotation");
    ws_send_text(&mut fresh_ws, r#"{"type":"connection_init"}"#).await;
    let ack = ws_read_text(&mut fresh_ws).await;
    assert!(ack.contains("connection_ack"), "got {ack}");

    server2.shutdown_draining(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn hosted_store_force_import_closes_live_wss_and_clears_webhook_deliveries() {
    let sha1 = format!("{:040x}", 11);
    let sha2 = format!("{:040x}", 12);
    let (forge_addr, forge_task) = spawn_http_mock(|_, _, _| (404, "{}".into())).await;

    let home = private_home();
    let web = temp_web_dir();
    let (cert_pem, key_pem, cert_der) = test_cert();
    let mut opts = base_options(home.path(), cert_pem, key_pem, web.path());
    opts.bootstrap_token = Some("bootstrap-import-secret-123".to_owned());
    opts.forge = Some(HostedForgeOptions {
        credentials: ForgeCredentials::default().with_token(
            "github.com",
            ForgeKind::GitHub,
            format!("http://{forge_addr}"),
            "gh-token",
        ),
        webhook_secrets: ForgeWebhookSecrets {
            github: Some("wh-secret".into()),
            ..Default::default()
        },
        reconcile_interval: None,
    });
    let server = HostedServer::start(opts).await.expect("start server");
    let origin = server.public_origin().to_string();
    let auth_header = "Bearer bootstrap-import-secret-123";
    let human_actor = r#"{"kind":"human","name":"alice"}"#;

    let create_proj = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/project.create",
        &[
            ("Authorization", auth_header),
            ("Quadratique-Actor", human_actor),
            ("Content-Type", "application/json"),
        ],
        r#"{"key":"IMP","name":"Import Test"}"#,
    )
    .await;
    let _ = cap_value(&create_proj);

    let set_remote = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/capabilities/project.update",
        &[
            ("Authorization", auth_header),
            ("Quadratique-Actor", human_actor),
            ("Content-Type", "application/json"),
        ],
        r#"{"project":"IMP","remote":"https://github.com/acme/import-demo"}"#,
    )
    .await;
    let _ = cap_value(&set_remote);

    let export_resp = https_request(
        server.address(),
        &cert_der,
        "GET",
        "/api/store/export",
        &[("Authorization", auth_header)],
        "",
    )
    .await;
    assert_eq!(export_resp.status, 200, "{}", export_resp.body);

    let webhook_body = json!({
        "ref": "refs/heads/main",
        "before": sha1,
        "after": sha2,
        "repository": { "html_url": "https://github.com/acme/import-demo" },
        "commits": [{ "id": sha2, "message": "chore: baseline" }]
    })
    .to_string();
    let sig = format!(
        "sha256={}",
        hex_lower(&hmac_sha256(b"wh-secret", webhook_body.as_bytes()))
    );
    let wh_first = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/webhooks/github",
        &[
            ("Content-Type", "application/json"),
            ("X-GitHub-Event", "push"),
            ("X-GitHub-Delivery", "dlv-import-reset"),
            ("X-Hub-Signature-256", &sig),
        ],
        &webhook_body,
    )
    .await;
    assert_eq!(wh_first.status, 200, "{}", wh_first.body);
    let first_json: Value = serde_json::from_str(&wh_first.body).unwrap();
    assert_eq!(first_json["duplicate"], false);

    let wh_dup = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/webhooks/github",
        &[
            ("Content-Type", "application/json"),
            ("X-GitHub-Event", "push"),
            ("X-GitHub-Delivery", "dlv-import-reset"),
            ("X-Hub-Signature-256", &sig),
        ],
        &webhook_body,
    )
    .await;
    assert_eq!(wh_dup.status, 200, "{}", wh_dup.body);
    let dup_json: Value = serde_json::from_str(&wh_dup.body).unwrap();
    assert_eq!(dup_json["duplicate"], true);

    let ticket_resp = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/auth/ws-ticket",
        &[("Authorization", auth_header)],
        "",
    )
    .await;
    assert_eq!(ticket_resp.status, 200, "{}", ticket_resp.body);
    let ticket = serde_json::from_str::<Value>(&ticket_resp.body).unwrap()["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut wss = open_wss(
        server.address(),
        &cert_der,
        &format!("/web/events?ticket={ticket}"),
        &[("Origin", &origin)],
    )
    .await
    .expect("open WSS before import");
    ws_send_text(&mut wss, r#"{"type":"connection_init"}"#).await;
    let ack = ws_read_text(&mut wss).await;
    assert!(ack.contains("connection_ack"), "got {ack}");

    let import_resp = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/api/store/import?force=true",
        &[
            ("Authorization", auth_header),
            ("Content-Type", "application/x-ndjson"),
        ],
        &export_resp.body,
    )
    .await;
    assert_eq!(import_resp.status, 200, "{}", import_resp.body);
    assert_stream_closes(wss, "hosted WSS closed on store import").await;

    let wh_after_import = https_request(
        server.address(),
        &cert_der,
        "POST",
        "/webhooks/github",
        &[
            ("Content-Type", "application/json"),
            ("X-GitHub-Event", "push"),
            ("X-GitHub-Delivery", "dlv-import-reset"),
            ("X-Hub-Signature-256", &sig),
        ],
        &webhook_body,
    )
    .await;
    assert_eq!(wh_after_import.status, 200, "{}", wh_after_import.body);
    let after_json: Value = serde_json::from_str(&wh_after_import.body).unwrap();
    assert_eq!(
        after_json["duplicate"], false,
        "force import must clear webhook_deliveries dedup table"
    );

    forge_task.abort();
    server.shutdown_draining(Duration::from_millis(200)).await;
}
