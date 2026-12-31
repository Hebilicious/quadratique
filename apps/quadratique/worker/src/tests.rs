use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use acid_cat_core::http::ws::SUBPROTOCOL;
use futures::future::BoxFuture;
use http::{Method, Request, StatusCode};
use jiff::Timestamp;
use quadratique_core::app::application;
use quadratique_core::auth::csrf::Origin;
use quadratique_core::auth::jwt::test_support::{p256_signing_key, sign_rs256, test_jwks};
use quadratique_core::auth::oauth::OAuthProviderConfig;
use quadratique_core::auth::store::{AuthStore, Role};
use quadratique_core::domain::{Actor, ActorKind, Caller, Principal, WorkingCopy};
use quadratique_core::forge::api::ForgeCredentials;
use quadratique_core::forge::{
    ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse, ForgeWebhookSecrets,
};
use quadratique_core::git::remote::ForgeKind;
use quadratique_core::hosted::{CfAccessConfig, OAuthConfig, OAuthHttpClient, StaticJwks};
use quadratique_core::store::backend::{SqlBackend, SqlRow, SqlValue, TxFailure};
use quadratique_core::store::{GitWatch, NewIssue, Project, StoreError, Workflow, WorkflowStatus};
use rusqlite::{Connection, Row, params_from_iter};
use serde_json::{Value, json};

use crate::engine::{
    HttpOut, RawHttpResponse, WorkspaceEngine, WorkspaceEngineConfig, WorkspaceForgeConfig,
    WsIncoming,
};
use crate::sql::split_sql_statements;
use crate::ws::{DoHost, MAX_WS_ATTACHMENT_BYTES, WsAttachment, WsSocket, WsSubscription};

struct CountingRusqliteBackend {
    conn: Mutex<Connection>,
    query_calls: AtomicUsize,
    rows_read: AtomicUsize,
}

impl CountingRusqliteBackend {
    fn open_in_memory() -> Self {
        let conn = Connection::open_in_memory().expect("open in-memory sqlite");
        Self {
            conn: Mutex::new(conn),
            query_calls: AtomicUsize::new(0),
            rows_read: AtomicUsize::new(0),
        }
    }

    fn reset_counts(&self) {
        self.query_calls.store(0, Ordering::SeqCst);
        self.rows_read.store(0, Ordering::SeqCst);
    }

    fn query_calls(&self) -> usize {
        self.query_calls.load(Ordering::SeqCst)
    }

    fn rows_read(&self) -> usize {
        self.rows_read.load(Ordering::SeqCst)
    }
}

struct SqlParam<'a>(&'a SqlValue);

impl rusqlite::ToSql for SqlParam<'_> {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        use rusqlite::types::{ToSqlOutput, ValueRef};
        Ok(match self.0 {
            SqlValue::Null => ToSqlOutput::Borrowed(ValueRef::Null),
            SqlValue::Integer(n) => ToSqlOutput::Borrowed(ValueRef::Integer(*n)),
            SqlValue::Real(r) => ToSqlOutput::Borrowed(ValueRef::Real(*r)),
            SqlValue::Text(s) => ToSqlOutput::Borrowed(ValueRef::Text(s.as_bytes())),
            SqlValue::Blob(b) => ToSqlOutput::Borrowed(ValueRef::Blob(b.as_slice())),
        })
    }
}

fn read_row(row: &Row<'_>, column_count: usize) -> rusqlite::Result<SqlRow> {
    use rusqlite::types::ValueRef;
    let mut values = Vec::with_capacity(column_count);
    for idx in 0..column_count {
        let value = match row.get_ref(idx)? {
            ValueRef::Null => SqlValue::Null,
            ValueRef::Integer(n) => SqlValue::Integer(n),
            ValueRef::Real(r) => SqlValue::Real(r),
            ValueRef::Text(b) => SqlValue::Text(String::from_utf8_lossy(b).into_owned()),
            ValueRef::Blob(b) => SqlValue::Blob(b.to_vec()),
        };
        values.push(value);
    }
    Ok(SqlRow(values))
}

impl SqlBackend for CountingRusqliteBackend {
    fn query(&self, sql: &str, params: &[SqlValue]) -> Result<Vec<SqlRow>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn
            .prepare_cached(sql)
            .map_err(|e| StoreError::Engine(e.to_string()))?;
        let cols = stmt.column_count();
        let rows = stmt
            .query_map(params_from_iter(params.iter().map(SqlParam)), |row| {
                read_row(row, cols)
            })
            .map_err(|e| StoreError::Engine(e.to_string()))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| StoreError::Engine(e.to_string()))?;
        self.query_calls.fetch_add(1, Ordering::SeqCst);
        self.rows_read.fetch_add(rows.len(), Ordering::SeqCst);
        Ok(rows)
    }

    fn query_one(&self, sql: &str, params: &[SqlValue]) -> Result<Option<SqlRow>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn
            .prepare_cached(sql)
            .map_err(|e| StoreError::Engine(e.to_string()))?;
        let cols = stmt.column_count();
        let mut rows = stmt
            .query(params_from_iter(params.iter().map(SqlParam)))
            .map_err(|e| StoreError::Engine(e.to_string()))?;
        let row = rows
            .next()
            .map_err(|e| StoreError::Engine(e.to_string()))?
            .map(|r| read_row(r, cols))
            .transpose()
            .map_err(|e| StoreError::Engine(e.to_string()))?;
        self.query_calls.fetch_add(1, Ordering::SeqCst);
        if row.is_some() {
            self.rows_read.fetch_add(1, Ordering::SeqCst);
        }
        Ok(row)
    }

    fn execute(&self, sql: &str, params: &[SqlValue]) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn
            .prepare_cached(sql)
            .map_err(|e| StoreError::Engine(e.to_string()))?;
        stmt.execute(params_from_iter(params.iter().map(SqlParam)))
            .map_err(|e| StoreError::Engine(e.to_string()))
    }

    fn execute_batch(&self, sql: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        for stmt in split_sql_statements(sql) {
            conn.execute_batch(&stmt)
                .map_err(|e| StoreError::Engine(e.to_string()))?;
        }
        Ok(())
    }

    fn last_insert_rowid(&self) -> i64 {
        self.conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_insert_rowid()
    }

    fn run_in_transaction(
        &self,
        work: &mut dyn FnMut(&dyn SqlBackend) -> Result<(), TxFailure>,
    ) -> Result<(), StoreError> {
        {
            let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
            conn.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| StoreError::Engine(e.to_string()))?;
        }
        match work(self) {
            Ok(()) => {
                let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
                conn.execute_batch("COMMIT")
                    .map_err(|e| StoreError::Engine(e.to_string()))?;
                Ok(())
            }
            Err(TxFailure::Aborted) => {
                let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = conn.execute_batch("ROLLBACK");
                Ok(())
            }
            Err(TxFailure::Store(err)) => {
                let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }
}

#[derive(Default)]
struct MockWsState {
    tags: Vec<String>,
    attachment: Option<String>,
    sent: VecDeque<String>,
    closed: Option<(u16, String)>,
}

#[derive(Clone, Default)]
struct MockWsSocket {
    state: Arc<Mutex<MockWsState>>,
}

impl MockWsSocket {
    fn drain_sent(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sent
            .drain(..)
            .collect()
    }

    fn closed(&self) -> Option<(u16, String)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed
            .clone()
    }
}

impl WsSocket for MockWsSocket {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn send_text(&self, text: &str) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closed.is_some() {
            return Err("socket closed".into());
        }
        state.sent.push_back(text.to_owned());
        Ok(())
    }

    fn close(&self, code: u16, reason: &str) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closed.is_none() {
            state.closed = Some((code, reason.to_owned()));
        }
        Ok(())
    }

    fn raw_attachment(&self) -> Result<Option<String>, String> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .attachment
            .clone())
    }

    fn set_raw_attachment(&self, raw: &str) -> Result<(), String> {
        if raw.len() > MAX_WS_ATTACHMENT_BYTES {
            return Err("exceeds DO 2048-byte limit".into());
        }
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .attachment = Some(raw.to_owned());
        Ok(())
    }
}

#[derive(Default)]
struct MockDoHost {
    sockets: Mutex<Vec<MockWsSocket>>,
}

impl DoHost for MockDoHost {
    fn accept_websocket(
        &self,
        socket: Box<dyn WsSocket>,
        tags: &[&str],
        raw_attachment: &str,
    ) -> Result<(), String> {
        let mock = socket
            .as_any()
            .downcast_ref::<MockWsSocket>()
            .ok_or_else(|| "expected MockWsSocket".to_owned())?
            .clone();
        mock.set_raw_attachment(raw_attachment)?;
        mock.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tags = tags.iter().map(|s| (*s).to_owned()).collect();
        self.sockets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(mock);
        Ok(())
    }

    fn get_websockets(&self) -> Vec<Box<dyn WsSocket>> {
        self.sockets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|s| s.closed().is_none())
            .cloned()
            .map(|s| Box::new(s) as Box<dyn WsSocket>)
            .collect()
    }

    fn get_websockets_with_tag(&self, tag: &str) -> Vec<Box<dyn WsSocket>> {
        self.sockets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|s| {
                let g = s.state.lock().unwrap_or_else(PoisonError::into_inner);
                g.closed.is_none() && g.tags.iter().any(|t| t == tag)
            })
            .cloned()
            .map(|s| Box::new(s) as Box<dyn WsSocket>)
            .collect()
    }
}

struct UnusedOAuthHttp;
impl OAuthHttpClient for UnusedOAuthHttp {
    fn post_form<'a>(&'a self, _u: &'a str, _f: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("unused".into()) })
    }
    fn get_json<'a>(
        &'a self,
        _u: &'a str,
        _b: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("unused".into()) })
    }
}

#[derive(Default)]
struct MockForgeHttp {
    routes: Mutex<BTreeMap<String, (u16, String)>>,
}

impl MockForgeHttp {
    fn respond(&self, url: impl Into<String>, status: u16, body: impl Into<String>) {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(url.into(), (status, body.into()));
    }
}

impl ForgeHttpClient for MockForgeHttp {
    fn send<'a>(
        &'a self,
        request: ForgeHttpRequest,
    ) -> BoxFuture<'a, Result<ForgeHttpResponse, String>> {
        Box::pin(async move {
            let map = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((status, body)) = map.get(&request.url) {
                Ok(ForgeHttpResponse {
                    status: *status,
                    headers: Vec::new(),
                    body: body.clone(),
                })
            } else {
                Ok(ForgeHttpResponse {
                    status: 404,
                    headers: Vec::new(),
                    body: json!({ "message": "not found" }).to_string(),
                })
            }
        })
    }
}

fn demo_workflow() -> Workflow {
    Workflow {
        statuses: vec![
            WorkflowStatus {
                key: "backlog".into(),
                name: "Backlog".into(),
                category: "backlog".into(),
            },
            WorkflowStatus {
                key: "todo".into(),
                name: "Todo".into(),
                category: "unstarted".into(),
            },
            WorkflowStatus {
                key: "in-progress".into(),
                name: "In Progress".into(),
                category: "started".into(),
            },
            WorkflowStatus {
                key: "in-review".into(),
                name: "In Review".into(),
                category: "started".into(),
            },
            WorkflowStatus {
                key: "done".into(),
                name: "Done".into(),
                category: "completed".into(),
            },
        ],
        moves: r#"{"claim":"in-progress","review":"in-review","merge":"done","release":"todo"}"#
            .into(),
    }
}

fn req_parts(method: Method, uri: &str, headers: &[(&str, &str)]) -> http::request::Parts {
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    builder.body(()).unwrap().into_parts().0
}

async fn call_cap(
    engine: &WorkspaceEngine<CountingRusqliteBackend>,
    cap: &str,
    bearer: &str,
    actor_name: &str,
    input: Value,
) -> (StatusCode, Value) {
    let actor = json!({ "kind": "human", "name": actor_name }).to_string();
    let uri = format!("/api/capabilities/{cap}");
    let body = serde_json::to_vec(&input).unwrap();
    let auth = format!("Bearer {bearer}");
    let parts = req_parts(
        Method::POST,
        &uri,
        &[
            ("host", "board.example.com"),
            ("authorization", &auth),
            ("content-type", "application/json"),
            ("quadratique-actor", &actor),
        ],
    );
    match engine.handle_http(parts, body, None).await {
        HttpOut::Response(raw) => {
            let val = serde_json::from_slice(&raw.body).unwrap_or(Value::Null);
            (raw.status, val)
        }
        HttpOut::WsAccepted { .. } => panic!("expected HTTP response"),
    }
}

async fn connect_ws(
    engine: &WorkspaceEngine<CountingRusqliteBackend>,
    uri: &str,
    headers: &[(&str, &str)],
    init_headers: Option<Value>,
) -> MockWsSocket {
    let sock = MockWsSocket::default();
    let mut all_headers = vec![
        ("host", "board.example.com"),
        ("upgrade", "websocket"),
        ("connection", "Upgrade"),
        ("sec-websocket-protocol", SUBPROTOCOL),
    ];
    all_headers.extend_from_slice(headers);
    let parts = req_parts(Method::GET, uri, &all_headers);
    match engine
        .handle_http(parts, Vec::new(), Some(Box::new(sock.clone())))
        .await
    {
        HttpOut::WsAccepted { subprotocol } => {
            assert_eq!(subprotocol, Some(SUBPROTOCOL));
        }
        HttpOut::Response(raw) => panic!(
            "expected WS upgrade, got {}: {}",
            raw.status,
            String::from_utf8_lossy(&raw.body)
        ),
    }
    let init = json!({
        "type": "connection_init",
        "headers": init_headers.unwrap_or_else(|| json!({})),
    });
    engine
        .on_ws_message(&sock, WsIncoming::Text(init.to_string()))
        .await;
    let ack = sock.drain_sent();
    assert_eq!(ack, vec![acid_cat_core::http::ws::ACK]);
    sock
}

fn make_engine(
    forge: Option<Arc<MockForgeHttp>>,
) -> (WorkspaceEngine<CountingRusqliteBackend>, Arc<MockDoHost>) {
    let host = Arc::new(MockDoHost::default());
    let backend = CountingRusqliteBackend::open_in_memory();
    let app = application().expect("catalog valid");
    let forge_cfg = forge.map(|http| WorkspaceForgeConfig {
        http,
        credentials: ForgeCredentials::default().with_token(
            "github.com",
            ForgeKind::GitHub,
            "https://api.github.com",
            "ghp_test",
        ),
        webhook_secrets: ForgeWebhookSecrets::default(),
    });
    let config = WorkspaceEngineConfig {
        public_origin: Some(Origin::parse("https://board.example.com").unwrap()),
        cf_access: Some(CfAccessConfig {
            issuer: "https://team.cloudflareaccess.com".into(),
            audience: "aud-quad".into(),
            jwks: Arc::new(StaticJwks(test_jwks(p256_signing_key().verifying_key()))),
        }),
        oauth: Some(OAuthConfig {
            provider: OAuthProviderConfig::github("cid", "csec"),
            admin_login: Some("alice".into()),
            http: Arc::new(UnusedOAuthHttp),
            session_ttl_secs: 3600,
        }),
        device_poll_interval_secs: None,
        bootstrap_token: None,
        forge: forge_cfg,
        notify_http: None,
    };
    let engine = WorkspaceEngine::open(backend, app, Arc::clone(&host) as Arc<dyn DoHost>, config)
        .expect("open workspace engine");
    (engine, host)
}

#[test]
fn attachment_stays_under_2048_bytes_and_rejects_oversize() {
    let caller = Caller {
        actor: Actor {
            kind: ActorKind::Human,
            name: "alice".into(),
            role: None,
            harness: None,
            host: None,
            host_thread: None,
            model: None,
            session: None,
            parent: None,
            principal: Some(Principal::User {
                id: "usr_alice".into(),
            }),
        },
        working_copy: WorkingCopy::default(),
    };
    let mut att = WsAttachment {
        initialized: true,
        target: "web".into(),
        login: Some("alice".into()),
        caller,
        auth_exp: Some(2_000_000_000),
        filter: vec![WsSubscription {
            id: "sub-1".into(),
            event: "issue.changed".into(),
            issue: None,
            project: Some("DEM".into()),
            max_age_ms: None,
            after_gap: false,
        }],
    };
    let encoded = att.to_compact_json().expect("fits well inside 2048");
    assert!(
        encoded.len() <= MAX_WS_ATTACHMENT_BYTES,
        "encoded len {} > 2048",
        encoded.len()
    );
    assert!(
        WsAttachment::from_compact_json(&encoded).is_ok(),
        "roundtrips cleanly"
    );

    att.filter.push(WsSubscription {
        id: "huge".into(),
        event: "issue.changed".into(),
        issue: Some("X".repeat(2_000)),
        project: None,
        max_age_ms: None,
        after_gap: false,
    });
    let err = att
        .to_compact_json()
        .expect_err("oversized attachment must be rejected before serializeAttachment");
    assert!(err.contains("2048"), "{err}");
}

#[test]
fn revocation_tag_closure_and_auth_exp_close_hibernated_sockets() {
    futures::executor::block_on(async {
        let (engine, _host) = make_engine(None);
        engine.bootstrap().await.expect("bootstrap");

        let now = Timestamp::now();
        let future = Timestamp::from_second(now.as_second() + 3600).unwrap();
        let near_exp = now.as_second() + 5;

        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                let alice = AuthStore::add_allowlist(db, "alice", Role::Admin, None, now)?;
                let _alice_cf =
                    AuthStore::add_allowlist(db, "alice@example.com", Role::Admin, None, now)?;
                let _bob = AuthStore::add_allowlist(db, "bob", Role::Member, Some("alice"), now)?;
                AuthStore::complete_oauth_login(
                    db,
                    quadratique_core::auth::store::OAuthLogin {
                        session_id: "sess_alice",
                        raw_session_token: "raw_sess_alice",
                        new_user_id: "usr_alice",
                        login: &alice.login,
                        email: None,
                        display_name: None,
                        user_agent: None,
                        now,
                        expires_at: future,
                    },
                )?;
                AuthStore::complete_oauth_login(
                    db,
                    quadratique_core::auth::store::OAuthLogin {
                        session_id: "sess_bob",
                        raw_session_token: "raw_sess_bob",
                        new_user_id: "usr_bob",
                        login: "bob",
                        email: None,
                        display_name: None,
                        user_agent: None,
                        now,
                        expires_at: future,
                    },
                )?;
                AuthStore::create_token(
                    db,
                    "tok_bob",
                    Some("usr_bob"),
                    "bob-cli",
                    "qdt_bob_secret",
                    now,
                    None,
                )?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed auth");

        let ws_sess = connect_ws(
            &engine,
            "/web/events",
            &[
                ("origin", "https://board.example.com"),
                ("cookie", "quadratique_session=raw_sess_alice"),
            ],
            None,
        )
        .await;
        let ws_bob_sess = connect_ws(
            &engine,
            "/web/events",
            &[
                ("origin", "https://board.example.com"),
                ("cookie", "quadratique_session=raw_sess_bob"),
            ],
            None,
        )
        .await;
        let ws_bob_tok = connect_ws(
            &engine,
            "/api/events",
            &[("authorization", "Bearer qdt_bob_secret")],
            Some(json!({ "quadratique-actor": r#"{"kind":"human","name":"bob"}"# })),
        )
        .await;

        let jwt = sign_rs256(
            &json!({ "alg": "RS256", "kid": "rsa-1" }),
            &json!({
                "iss": "https://team.cloudflareaccess.com",
                "aud": ["aud-quad"],
                "exp": near_exp,
                "email": "alice@example.com",
                "sub": "sub_alice",
            }),
        );
        let ws_expiring = connect_ws(
            &engine,
            "/api/events",
            &[("cf-access-jwt-assertion", &jwt)],
            Some(json!({ "quadratique-actor": r#"{"kind":"human","name":"alice"}"# })),
        )
        .await;

        let parts = req_parts(
            Method::POST,
            "/web/capabilities/session.revoke",
            &[
                ("host", "board.example.com"),
                ("cf-access-jwt-assertion", &jwt),
                ("content-type", "application/json"),
            ],
        );
        match engine
            .handle_http(
                parts,
                serde_json::to_vec(&json!({ "session": "sess_alice" })).unwrap(),
                None,
            )
            .await
        {
            HttpOut::Response(r) => {
                assert_eq!(r.status, StatusCode::OK);
                let body: Value = serde_json::from_slice(&r.body).unwrap();
                assert_eq!(body["ok"], json!(true), "{body}");
            }
            _ => panic!(),
        }
        assert_eq!(ws_sess.closed().map(|(c, _)| c), Some(4401));
        assert!(ws_bob_sess.closed().is_none());
        assert!(ws_bob_tok.closed().is_none());

        let del_parts = req_parts(
            Method::DELETE,
            "/auth/allowlist/bob",
            &[
                ("host", "board.example.com"),
                ("cf-access-jwt-assertion", &jwt),
            ],
        );
        match engine.handle_http(del_parts, Vec::new(), None).await {
            HttpOut::Response(r) => assert_eq!(r.status, StatusCode::OK),
            _ => panic!(),
        }
        assert_eq!(ws_bob_sess.closed().map(|(c, _)| c), Some(4401));
        assert_eq!(ws_bob_tok.closed().map(|(c, _)| c), Some(4401));

        let mut att = ws_expiring.get_attachment().unwrap().unwrap();
        att.auth_exp = Some(now.as_second() - 1);
        ws_expiring.set_attachment(&att).unwrap();
        engine
            .on_ws_message(
                &ws_expiring,
                WsIncoming::Text(acid_cat_core::http::ws::PING.into()),
            )
            .await;
        assert_eq!(ws_expiring.closed().map(|(c, _)| c), Some(4401));
    });
}

#[test]
fn zero_sql_reads_on_live_broadcasts_and_cold_hibernation_recovery() {
    futures::executor::block_on(async {
        let (engine, _host) = make_engine(None);
        engine.bootstrap().await.expect("bootstrap");

        let now = Timestamp::now();
        let future = Timestamp::from_second(now.as_second() + 3600).unwrap();
        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::create_token(db, "tok_a", None, "a", "qdt_a", now, Some(future))?;
                AuthStore::create_token(db, "tok_b", None, "b", "qdt_b", now, Some(future))?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed tokens");

        let (st, proj_resp) = call_cap(
            &engine,
            "project.create",
            "qdt_a",
            "alice",
            json!({
                "key": "DEM",
                "name": "Demo"
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{proj_resp}");
        assert_eq!(proj_resp["ok"], json!(true), "{proj_resp}");

        let ws_a = connect_ws(
            &engine,
            "/api/events",
            &[("authorization", "Bearer qdt_a")],
            Some(json!({
                "quadratique-actor": r#"{"kind":"human","name":"alice"}"#,
                "quadratique-worktree": "/w"
            })),
        )
        .await;
        let ws_b = connect_ws(
            &engine,
            "/api/events",
            &[("authorization", "Bearer qdt_b")],
            Some(json!({ "quadratique-actor": r#"{"kind":"human","name":"bob"}"# })),
        )
        .await;

        for (sock, sub_id) in [(&ws_a, "sub-a"), (&ws_b, "sub-b")] {
            engine
                .on_ws_message(
                    sock,
                    WsIncoming::Text(
                        json!({
                            "type": "subscribe",
                            "id": sub_id,
                            "event": "issue.changed",
                            "input": {}
                        })
                        .to_string(),
                    ),
                )
                .await;
            let frames = sock.drain_sent();
            assert_eq!(frames.len(), 1);
            assert!(frames[0].contains("subscribed"));
        }

        let (st, created) = call_cap(
            &engine,
            "issue.create",
            "qdt_a",
            "alice",
            json!({ "project": "DEM", "title": "First", "acceptance": "Done" }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let id = created["value"]["issue"]["id"].as_str().unwrap().to_owned();
        assert!(engine.has_warm_board_state());
        assert_eq!(ws_a.drain_sent().len(), 1);
        assert_eq!(ws_b.drain_sent().len(), 1);

        engine
            .driver()
            .with_backend(CountingRusqliteBackend::reset_counts);
        let _ = engine
            .core()
            .store()
            .write(
                quadratique_core::store::Call::new(
                    quadratique_core::store::Author::new(r#"{"kind":"human","name":"alice"}"#).unwrap(),
                    "issue.claim",
                ),
                {
                    let id = id.clone();
                    move |tx| {
                        tx.take_claim(
                            &id,
                            r#"{"kind":"human","name":"alice","principal":{"kind":"token","id":"tok_a"}}"#,
                            "alice",
                            "feat-1",
                            "/w",
                            None,
                        )
                    }
                },
            )
            .await
            .expect("claim write");
        engine
            .driver()
            .with_backend(CountingRusqliteBackend::reset_counts);
        engine.flush_broadcasts();
        assert_eq!(
            engine
                .driver()
                .with_backend(CountingRusqliteBackend::query_calls),
            0,
            "warm live DO broadcast must perform 0 SQL queries"
        );
        assert_eq!(
            engine
                .driver()
                .with_backend(CountingRusqliteBackend::rows_read),
            0,
            "warm live DO broadcast must perform 0 SQL reads"
        );

        let a_frames = ws_a.drain_sent();
        let b_frames = ws_b.drain_sent();
        assert_eq!(a_frames.len(), 1);
        assert_eq!(b_frames.len(), 1);
        let a_val: Value = serde_json::from_str(&a_frames[0]).unwrap();
        let b_val: Value = serde_json::from_str(&b_frames[0]).unwrap();
        assert_eq!(
            a_val["payload"]["data"]["issues"][0]["issue"]["notReady"],
            json!(["mine"])
        );
        assert_eq!(
            b_val["payload"]["data"]["issues"][0]["issue"]["notReady"],
            json!(["claimed"])
        );

        engine.clear_warm_board_state();
        let claim_rev = a_val["payload"]["data"]["issues"][0]["issue"]["revision"]
            .as_u64()
            .unwrap();
        let (st, upd) = call_cap(
            &engine,
            "issue.update",
            "qdt_a",
            "alice",
            json!({ "issue": id, "revision": claim_rev, "priority": 1 }),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{upd}");
        assert_eq!(upd["ok"], json!(true), "{upd}");
        assert!(engine.has_warm_board_state());
        assert_eq!(ws_a.drain_sent().len(), 1);
        assert_eq!(ws_b.drain_sent().len(), 1);

        engine
            .core()
            .store()
            .write(
                quadratique_core::store::Call::new(
                    quadratique_core::store::Author::new(r#"{"kind":"human","name":"alice"}"#)
                        .unwrap(),
                    "issue.update",
                ),
                move |tx| tx.set_status(&id, "in-progress"),
            )
            .await
            .expect("status write");
        engine
            .driver()
            .with_backend(CountingRusqliteBackend::reset_counts);
        engine.flush_broadcasts();
        assert_eq!(
            engine
                .driver()
                .with_backend(CountingRusqliteBackend::rows_read),
            0
        );
        assert_eq!(ws_a.drain_sent().len(), 1);
        assert_eq!(ws_b.drain_sent().len(), 1);

        engine.clear_warm_board_state();
        for (order, status) in [(2.0, "in-progress"), (3.0, "done")] {
            let issue_id = created["value"]["issue"]["id"].as_str().unwrap().to_owned();
            engine
                .core()
                .store()
                .write(
                    quadratique_core::store::Call::new(
                        quadratique_core::store::Author::new(r#"{"kind":"human","name":"alice"}"#)
                            .unwrap(),
                        "issue.update",
                    ),
                    move |tx| {
                        tx.set_order(&issue_id, order)?;
                        tx.set_status(&issue_id, status)?;
                        Ok::<_, StoreError>(true)
                    },
                )
                .await
                .expect("queued write");
        }
        engine.flush_broadcasts();
        let multi_a = ws_a.drain_sent();
        let multi_b = ws_b.drain_sent();
        assert_eq!(
            multi_a.len(),
            2,
            "must deliver both cold-wake commits: {multi_a:?}"
        );
        assert_eq!(
            multi_b.len(),
            2,
            "must deliver both cold-wake commits: {multi_b:?}"
        );
    });
}

#[test]
fn do_alarm_forge_reconciliation_settles_and_broadcasts() {
    futures::executor::block_on(async {
        let mock_forge = Arc::new(MockForgeHttp::default());
        mock_forge.respond(
            "https://api.github.com/repos/org/repo/commits/main",
            200,
            json!({ "sha": "sha_after_merge" }).to_string(),
        );
        mock_forge.respond(
            "https://api.github.com/repos/org/repo/compare/sha_before...sha_after_merge?per_page=100",
            200,
            json!({
                "status": "ahead",
                "total_commits": 1,
                "base_commit": { "sha": "sha_before" },
                "merge_base_commit": { "sha": "sha_before" },
                "commits": [{ "sha": "sha_merge_1", "commit": { "message": "fix: ship it\n\nRefs: DEM-1" } }]
            })
            .to_string(),
        );
        mock_forge.respond(
            "https://api.github.com/repos/org/repo/git/trees/sha_merge_1:.github/workflows?recursive=1",
            404,
            json!({ "message": "not found" }).to_string(),
        );
        mock_forge.respond(
            "https://api.github.com/repos/org/repo/commits/sha_merge_1/check-suites?per_page=100&page=1",
            200,
            json!({ "check_suites": [] }).to_string(),
        );
        mock_forge.respond(
            "https://api.github.com/repos/org/repo/commits/sha_merge_1/status?per_page=100&page=1",
            200,
            json!({ "statuses": [] }).to_string(),
        );

        let (engine, _host) = make_engine(Some(mock_forge));
        engine.bootstrap().await.expect("bootstrap");

        let now = Timestamp::now();
        let future = Timestamp::from_second(now.as_second() + 3600).unwrap();
        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::create_token(db, "tok_a", None, "a", "qdt_a", now, Some(future))?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed token");

        engine
            .core()
            .store()
            .write(
                quadratique_core::store::Call::new(
                    quadratique_core::store::Author::new(r#"{"kind":"human","name":"alice"}"#)
                        .unwrap(),
                    "project.create",
                ),
                |tx| {
                    tx.create_project(&Project {
                        key: "DEM".into(),
                        name: "Demo".into(),
                        remote: Some("https://github.com/org/repo".into()),
                        default_branch: "main".into(),
                        extra: "{}".into(),
                        workflow: demo_workflow(),
                        ..Project::default()
                    })?;
                    tx.create_issue(&NewIssue {
                        project: "DEM".into(),
                        title: "Land via alarm".into(),
                        status: "in-progress".into(),
                        created_by: r#"{"kind":"human","name":"alice"}"#.into(),
                        ..NewIssue::default()
                    })?;
                    tx.take_claim(
                        "DEM-1",
                        r#"{"kind":"human","name":"alice"}"#,
                        "alice",
                        "feat-1",
                        "/w",
                        None,
                    )?;
                    tx.save_git_watch(
                        "DEM",
                        &GitWatch {
                            repository: "https://github.com/org/repo".into(),
                            default_branch: "main".into(),
                            tip: "sha_before".into(),
                            upstream: None,
                            work: vec![],
                        },
                    )
                },
            )
            .await
            .expect("seed watched project");
        engine.flush_broadcasts();

        let ws = connect_ws(
            &engine,
            "/api/events",
            &[("authorization", "Bearer qdt_a")],
            Some(json!({ "quadratique-actor": r#"{"kind":"human","name":"alice"}"# })),
        )
        .await;
        engine
            .on_ws_message(
                &ws,
                WsIncoming::Text(
                    json!({
                        "type": "subscribe",
                        "id": "sub-1",
                        "event": "issue.changed",
                        "input": {}
                    })
                    .to_string(),
                ),
            )
            .await;
        let _ = ws.drain_sent();

        let report = engine
            .run_alarm()
            .await
            .expect("alarm runs")
            .expect("forge configured");
        assert_eq!(report.projects, 1);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.reconciled, 1);

        let frames = ws.drain_sent();
        assert_eq!(frames.len(), 1);
        assert!(frames[0].contains("\"done\""), "{}", frames[0]);
    });
}

#[test]
fn gap_attachment_persistence_failure_closes_socket() {
    futures::executor::block_on(async {
        let (engine, _host) = make_engine(None);
        engine.bootstrap().await.expect("bootstrap");

        let now = Timestamp::now();
        let future = Timestamp::from_second(now.as_second() + 3600).unwrap();
        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::create_token(db, "tok_a", None, "a", "qdt_a", now, Some(future))?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed token");

        let (st, _) = call_cap(
            &engine,
            "project.create",
            "qdt_a",
            "alice",
            json!({ "key": "GAP", "name": "Gap" }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let ws = connect_ws(
            &engine,
            "/api/events",
            &[("authorization", "Bearer qdt_a")],
            None,
        )
        .await;
        engine
            .on_ws_message(
                &ws,
                WsIncoming::Text(
                    json!({
                        "type": "subscribe",
                        "id": "sub-gap",
                        "event": "issue.changed",
                        "input": {},
                        "maxAgeMs": 0
                    })
                    .to_string(),
                ),
            )
            .await;
        let _ = ws.drain_sent();

        let mut att = ws.get_attachment().unwrap().unwrap();
        att.target = "X".repeat(1600);
        let base_len = att.to_compact_json().unwrap().len();
        assert!(base_len <= MAX_WS_ATTACHMENT_BYTES);
        let excess = MAX_WS_ATTACHMENT_BYTES - base_len;
        att.target.push_str(&"X".repeat(excess));
        assert_eq!(
            att.to_compact_json().unwrap().len(),
            MAX_WS_ATTACHMENT_BYTES
        );
        ws.set_attachment(&att).unwrap();

        let (st, created) = call_cap(
            &engine,
            "issue.create",
            "qdt_a",
            "alice",
            json!({ "project": "GAP", "title": "Exceeds cap on gap", "acceptance": "Closes 1011" }),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{created}");
        assert_eq!(ws.closed().map(|(code, _)| code), Some(1011));
        assert!(ws.drain_sent().is_empty());
    });
}

#[test]
fn now_and_all_sql_row_budget_on_1000_issue_store() {
    futures::executor::block_on(async {
        let (engine, _host) = make_engine(None);
        engine.bootstrap().await.expect("bootstrap");

        let now = Timestamp::now();
        let future = Timestamp::from_second(now.as_second() + 3600).unwrap();
        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::create_token(db, "tok_a", None, "a", "qdt_a", now, Some(future))?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed token");

        engine
            .core()
            .store()
            .write(
                quadratique_core::store::Call::new(
                    quadratique_core::store::Author::new(r#"{"kind":"human","name":"alice"}"#)
                        .unwrap(),
                    "issue.bulk",
                ),
                |tx| {
                    tx.create_project(&Project {
                        key: "BIG".into(),
                        name: "Big".into(),
                        default_branch: "main".into(),
                        extra: "{}".into(),
                        workflow: demo_workflow(),
                        ..Project::default()
                    })?;
                    for i in 0..1000 {
                        let active = i < 5;
                        tx.create_issue(&NewIssue {
                            project: "BIG".into(),
                            title: format!("Issue {i}"),
                            status: if active { "in-progress" } else { "backlog" }.into(),
                            assignee: active.then(|| r#"{"kind":"human"}"#.into()),
                            created_by: r#"{"kind":"human","name":"alice"}"#.into(),
                            ..NewIssue::default()
                        })?;
                    }
                    Ok::<_, StoreError>(())
                },
            )
            .await
            .expect("seed 1000 issues");

        engine
            .driver()
            .with_backend(CountingRusqliteBackend::reset_counts);
        for input in [
            json!({ "claim": "any", "limit": 100 }),
            json!({ "assignee": { "kind": "human" }, "where": [{ "field": "category", "op": "!=", "values": ["completed", "canceled"] }], "limit": 100 }),
            json!({ "where": [{ "field": "category", "op": "=", "values": ["started"] }], "limit": 100 }),
        ] {
            let (status, resp) = call_cap(&engine, "issue.list", "qdt_a", "alice", input).await;
            assert_eq!(status, StatusCode::OK, "{resp}");
            assert_eq!(resp["ok"], json!(true), "{resp}");
        }
        let now_reads = engine
            .driver()
            .with_backend(CountingRusqliteBackend::rows_read);
        assert!(
            now_reads <= 30,
            "expected <= 30 rows read for /now, got {now_reads}"
        );

        engine
            .driver()
            .with_backend(CountingRusqliteBackend::reset_counts);
        let direct_page = engine
            .core()
            .store()
            .read(quadratique_core::store::AsOf::Now, |view| {
                view.issues(&quadratique_core::store::IssueFilter::default(), None, 50)
            })
            .await
            .expect("direct /all page");
        assert_eq!(direct_page.items.len(), 50);
        let direct_reads = engine
            .driver()
            .with_backend(CountingRusqliteBackend::rows_read);
        assert!(
            direct_reads <= 55,
            "expected <= 55 rows read for direct View::issues page, got {direct_reads}"
        );

        engine
            .driver()
            .with_backend(CountingRusqliteBackend::reset_counts);
        let (status, body) = call_cap(
            &engine,
            "issue.list",
            "qdt_a",
            "alice",
            json!({ "limit": 50 }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["value"]["items"].as_array().unwrap().len(), 50);
        let all_reads = engine
            .driver()
            .with_backend(CountingRusqliteBackend::rows_read);
        assert!(
            all_reads <= 60,
            "expected <= 60 rows read for HTTP issue.list /all page, got {all_reads}"
        );
    });
}

#[test]
fn bootstrap_token_session_and_store_transfer_on_do() {
    futures::executor::block_on(async {
        let host = Arc::new(MockDoHost::default());
        let backend = CountingRusqliteBackend::open_in_memory();
        let app = application().expect("catalog valid");
        let bootstrap_secret = "bootstrap-secret-1234567890";
        let config = WorkspaceEngineConfig {
            public_origin: Some(Origin::parse("https://board.example.com").unwrap()),
            cf_access: None,
            oauth: None,
            bootstrap_token: Some(bootstrap_secret.into()),
            device_poll_interval_secs: None,
            forge: None,
            notify_http: None,
        };
        let engine =
            WorkspaceEngine::open(backend, app, Arc::clone(&host) as Arc<dyn DoHost>, config)
                .expect("open workspace engine");
        engine.bootstrap().await.expect("bootstrap");

        let unauth_parts = req_parts(
            Method::GET,
            "/auth/session",
            &[("host", "board.example.com")],
        );
        match engine.handle_http(unauth_parts, Vec::new(), None).await {
            HttpOut::Response(raw) => {
                assert_eq!(raw.status, StatusCode::OK);
                let body: Value = serde_json::from_slice(&raw.body).unwrap();
                assert_eq!(
                    body,
                    json!({
                        "hosted": true,
                        "authenticated": false,
                        "oauth": false,
                        "cfAccess": false,
                    })
                );
            }
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }

        let boot_auth = format!("Bearer {bootstrap_secret}");
        let auth_parts = req_parts(
            Method::GET,
            "/auth/session",
            &[("host", "board.example.com"), ("authorization", &boot_auth)],
        );
        match engine.handle_http(auth_parts, Vec::new(), None).await {
            HttpOut::Response(raw) => {
                assert_eq!(raw.status, StatusCode::OK);
                let body: Value = serde_json::from_slice(&raw.body).unwrap();
                assert_eq!(body["authenticated"], json!(true));
                assert_eq!(body["role"], json!("admin"));
            }
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }

        let now = Timestamp::now();
        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::create_token(
                    db,
                    "tok_plain",
                    None,
                    "worker",
                    "qdt_plain_secret",
                    now,
                    None,
                )?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed non-admin token");
        let plain_verify = req_parts(
            Method::GET,
            "/api/store/verify",
            &[
                ("host", "board.example.com"),
                ("authorization", "Bearer qdt_plain_secret"),
            ],
        );
        match engine.handle_http(plain_verify, Vec::new(), None).await {
            HttpOut::Response(raw) => assert_eq!(raw.status, StatusCode::FORBIDDEN),
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }

        let (status, created_proj) = call_cap(
            &engine,
            "project.create",
            bootstrap_secret,
            "admin",
            json!({ "key": "SRC", "name": "Source" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created_proj}");
        let (status, created_issue) = call_cap(
            &engine,
            "issue.create",
            bootstrap_secret,
            "admin",
            json!({
                "project": "SRC",
                "title": "Portable issue",
                "acceptance": "survives import",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created_issue}");

        let export_parts = req_parts(
            Method::GET,
            "/api/store/export",
            &[
                ("host", "board.example.com"),
                ("authorization", &boot_auth),
                ("accept-encoding", "gzip"),
            ],
        );
        let exported_gz =
            match engine.handle_http(export_parts, Vec::new(), None).await {
                HttpOut::Response(raw) => {
                    assert_eq!(raw.status, StatusCode::OK);
                    assert!(raw.headers.iter().any(|(k, v)| {
                        k.eq_ignore_ascii_case("content-encoding") && v == "gzip"
                    }));
                    raw.body
                }
                HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
            };

        let verify_parts = req_parts(
            Method::GET,
            "/api/store/verify",
            &[("host", "board.example.com"), ("authorization", &boot_auth)],
        );
        match engine.handle_http(verify_parts, Vec::new(), None).await {
            HttpOut::Response(raw) => {
                assert_eq!(raw.status, StatusCode::OK);
                let body: Value = serde_json::from_slice(&raw.body).unwrap();
                assert_eq!(body["fullReplayVerified"], json!(true));
                assert_eq!(body["snapshotTailVerified"], json!(true));
                assert_eq!(body["eventCount"], json!(2));
            }
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }

        let ticket_parts = req_parts(
            Method::POST,
            "/auth/ws-ticket",
            &[("host", "board.example.com"), ("authorization", &boot_auth)],
        );
        let ws_ticket = match engine.handle_http(ticket_parts, Vec::new(), None).await {
            HttpOut::Response(raw) => {
                assert_eq!(raw.status, StatusCode::OK);
                let body: Value = serde_json::from_slice(&raw.body).unwrap();
                body["ticket"].as_str().unwrap().to_owned()
            }
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        };
        let ws = connect_ws(
            &engine,
            &format!("/web/events?ticket={ws_ticket}"),
            &[("origin", "https://board.example.com")],
            None,
        )
        .await;
        engine
            .on_ws_message(
                &ws,
                WsIncoming::Text(
                    json!({
                        "type": "subscribe",
                        "id": "sub-warm",
                        "event": "issue.changed",
                        "input": {}
                    })
                    .to_string(),
                ),
            )
            .await;
        let sub_frames = ws.drain_sent();
        assert_eq!(sub_frames.len(), 1);
        assert!(sub_frames[0].contains("subscribed"), "{sub_frames:?}");
        let (status, _) = call_cap(
            &engine,
            "issue.create",
            bootstrap_secret,
            "admin",
            json!({
                "project": "SRC",
                "title": "Warm board",
                "acceptance": "warms board_state",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(!ws.drain_sent().is_empty());
        assert!(engine.has_warm_board_state());

        let no_force_parts = req_parts(
            Method::POST,
            "/api/store/import",
            &[
                ("host", "board.example.com"),
                ("authorization", &boot_auth),
                ("content-encoding", "gzip"),
            ],
        );
        match engine
            .handle_http(no_force_parts, exported_gz.clone(), None)
            .await
        {
            HttpOut::Response(raw) => assert_eq!(raw.status, StatusCode::CONFLICT),
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }

        let force_parts = req_parts(
            Method::POST,
            "/api/store/import?force=true",
            &[
                ("host", "board.example.com"),
                ("authorization", &boot_auth),
                ("content-encoding", "gzip"),
            ],
        );
        match engine.handle_http(force_parts, exported_gz, None).await {
            HttpOut::Response(raw) => {
                assert_eq!(raw.status, StatusCode::OK);
                let body: Value = serde_json::from_slice(&raw.body).unwrap();
                assert_eq!(body["eventCount"], json!(2));
                assert_eq!(body["issueCount"], json!(1));
            }
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }
        assert_eq!(ws.closed().map(|(c, _)| c), Some(1012));
        assert!(!engine.has_warm_board_state());

        let (status, post_issue) = call_cap(
            &engine,
            "issue.create",
            bootstrap_secret,
            "admin",
            json!({
                "project": "SRC",
                "title": "After import",
                "acceptance": "continues cleanly",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{post_issue}");
        let verify_after = req_parts(
            Method::GET,
            "/api/store/verify",
            &[("host", "board.example.com"), ("authorization", &boot_auth)],
        );
        match engine.handle_http(verify_after, Vec::new(), None).await {
            HttpOut::Response(raw) => {
                assert_eq!(raw.status, StatusCode::OK);
                let body: Value = serde_json::from_slice(&raw.body).unwrap();
                assert_eq!(body["fullReplayVerified"], json!(true));
                assert_eq!(body["eventCount"], json!(3));
            }
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }

        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::sync_bootstrap_token(db, None, now)?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("revoke bootstrap");
        let after_revoke = req_parts(
            Method::GET,
            "/api/store/verify",
            &[("host", "board.example.com"), ("authorization", &boot_auth)],
        );
        match engine.handle_http(after_revoke, Vec::new(), None).await {
            HttpOut::Response(raw) => assert_eq!(raw.status, StatusCode::UNAUTHORIZED),
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }
    });
}

#[test]
fn device_page_referrer_policy_and_approve_origin_check() {
    async fn send_http(
        engine: &WorkspaceEngine<CountingRusqliteBackend>,
        method: Method,
        uri: &str,
        extra_headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> RawHttpResponse {
        let mut headers = Vec::with_capacity(extra_headers.len() + 1);
        headers.push(("host", "board.example.com"));
        headers.extend_from_slice(extra_headers);
        let parts = req_parts(method, uri, &headers);
        match engine.handle_http(parts, body, None).await {
            HttpOut::Response(raw) => raw,
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }
    }

    fn referrer_policies(raw: &RawHttpResponse) -> Vec<&str> {
        raw.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("referrer-policy"))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    futures::executor::block_on(async {
        let (engine, _host) = make_engine(None);
        engine.bootstrap().await.expect("bootstrap");

        let now = Timestamp::now();
        let future = Timestamp::from_second(now.as_second() + 3600).unwrap();
        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::complete_oauth_login(
                    db,
                    quadratique_core::auth::store::OAuthLogin {
                        session_id: "sess_dev",
                        raw_session_token: "raw_sess_dev",
                        new_user_id: "usr_dev",
                        login: "alice",
                        email: None,
                        display_name: None,
                        user_agent: None,
                        now,
                        expires_at: future,
                    },
                )?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed oauth session");

        let started = send_http(
            &engine,
            Method::POST,
            "/auth/device",
            &[("content-type", "application/json")],
            b"{}".to_vec(),
        )
        .await;
        assert_eq!(started.status, StatusCode::OK);
        assert_eq!(referrer_policies(&started), vec!["no-referrer"]);
        let start_json: Value = serde_json::from_slice(&started.body).unwrap();
        let user_code = start_json["userCode"].as_str().unwrap().to_owned();

        let device_uri = format!("/auth/device?user_code={user_code}");
        let redir = send_http(&engine, Method::GET, &device_uri, &[], Vec::new()).await;
        assert_eq!(redir.status, StatusCode::FOUND);
        assert_eq!(referrer_policies(&redir), vec!["no-referrer"]);

        let json_page = send_http(
            &engine,
            Method::GET,
            &device_uri,
            &[
                ("cookie", "quadratique_session=raw_sess_dev"),
                ("accept", "application/json"),
            ],
            Vec::new(),
        )
        .await;
        assert_eq!(json_page.status, StatusCode::OK);
        assert_eq!(referrer_policies(&json_page), vec!["no-referrer"]);

        let html_page = send_http(
            &engine,
            Method::GET,
            &device_uri,
            &[("cookie", "quadratique_session=raw_sess_dev")],
            Vec::new(),
        )
        .await;
        assert_eq!(html_page.status, StatusCode::OK);
        assert_eq!(referrer_policies(&html_page), vec!["same-origin"]);

        let form_body = format!("user_code={user_code}&decision=approve").into_bytes();
        for bad_origin in [None, Some("null"), Some("https://evil.example")] {
            let mut headers = vec![
                ("cookie", "quadratique_session=raw_sess_dev"),
                ("content-type", "application/x-www-form-urlencoded"),
            ];
            if let Some(origin) = bad_origin {
                headers.push(("origin", origin));
            }
            let resp = send_http(
                &engine,
                Method::POST,
                "/auth/device/approve",
                &headers,
                form_body.clone(),
            )
            .await;
            assert_eq!(
                resp.status,
                StatusCode::FORBIDDEN,
                "expected 403 for origin {bad_origin:?}"
            );
        }

        let approved = send_http(
            &engine,
            Method::POST,
            "/auth/device/approve",
            &[
                ("cookie", "quadratique_session=raw_sess_dev"),
                ("origin", "https://board.example.com"),
                ("content-type", "application/x-www-form-urlencoded"),
            ],
            form_body,
        )
        .await;
        assert_eq!(approved.status, StatusCode::OK);
        assert_eq!(referrer_policies(&approved), vec!["no-referrer"]);
        assert!(String::from_utf8_lossy(&approved.body).contains("Device approved"));
    });
}

#[test]
fn workspace_engine_manages_db_backed_notification_sinks_and_dispatches_without_board_scan() {
    use futures::future::BoxFuture;
    use quadratique_core::forge::{ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse};
    use quadratique_core::hosted::NotificationEvent;
    use quadratique_core::hosted::notify::SIGNATURE_HEADER;

    struct CapturingHttp {
        requests: Mutex<Vec<ForgeHttpRequest>>,
    }

    impl ForgeHttpClient for CapturingHttp {
        fn send<'a>(
            &'a self,
            request: ForgeHttpRequest,
        ) -> BoxFuture<'a, Result<ForgeHttpResponse, String>> {
            Box::pin(async move {
                self.requests.lock().unwrap().push(request);
                Ok(ForgeHttpResponse {
                    status: 204,
                    headers: Vec::new(),
                    body: "secret-upstream-body-never-returned".into(),
                })
            })
        }
    }

    futures::executor::block_on(async {
        let host = Arc::new(MockDoHost::default());
        let app = application().expect("app");
        let bootstrap_secret = "qdt_notify_test_bootstrap_123456";
        let http = Arc::new(CapturingHttp {
            requests: Mutex::new(Vec::new()),
        });
        let queued = Arc::new(Mutex::new(Vec::new()));
        let queued_for_spawner = Arc::clone(&queued);
        let engine = WorkspaceEngine::open(
            CountingRusqliteBackend::open_in_memory(),
            app,
            Arc::clone(&host) as Arc<dyn DoHost>,
            WorkspaceEngineConfig {
                public_origin: Some(Origin::parse("https://board.example.com").unwrap()),
                cf_access: None,
                oauth: None,
                bootstrap_token: Some(bootstrap_secret.to_owned()),
                device_poll_interval_secs: None,
                forge: None,
                notify_http: Some(Arc::clone(&http) as Arc<dyn ForgeHttpClient>),
            },
        )
        .expect("open engine")
        .with_notify_spawner(Arc::new(move |notifier, batch| {
            queued_for_spawner.lock().unwrap().push((notifier, batch));
        }));
        engine.bootstrap().await.expect("bootstrap");

        let now = Timestamp::now();
        engine
            .core()
            .store()
            .unversioned_write(move |db| {
                AuthStore::create_token(
                    db,
                    "tok_member",
                    None,
                    "member-bot",
                    "qdt_member_notify_secret",
                    now,
                    None,
                )?;
                Ok::<_, quadratique_core::auth::store::AuthError>(())
            })
            .await
            .expect("seed member token");

        let (status, _) = call_cap(
            &engine,
            "project.create",
            bootstrap_secret,
            "admin",
            json!({ "key": "NTF", "name": "Notify" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call_cap(
            &engine,
            "project.create",
            bootstrap_secret,
            "admin",
            json!({ "key": "OTH", "name": "Other" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, denied) = call_cap(
            &engine,
            "notification.list",
            "qdt_member_notify_secret",
            "member",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{denied}");
        assert_eq!(denied["ok"], json!(false), "{denied}");
        assert_eq!(denied["error"]["_tag"], json!("AdminOnly"), "{denied}");

        let (status, bad_url) = call_cap(
            &engine,
            "notification.create",
            bootstrap_secret,
            "admin",
            json!({
                "name": "bad-http",
                "url": "http://127.0.0.1:8080/hook",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{bad_url}");
        assert_eq!(
            bad_url["error"]["_tag"],
            json!("InvalidWebhookUrl"),
            "{bad_url}"
        );

        let (status, created) = call_cap(
            &engine,
            "notification.create",
            bootstrap_secret,
            "admin",
            json!({
                "name": "ops-discord",
                "format": "discord",
                "url": "https://discord.com/api/webhooks/123456789/super-secret-discord-tok",
                "secret": "my-hmac-key",
                "events": ["human_assigned", "decision_needed"],
                "project": "NTF",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["ok"], json!(true), "{created}");
        let sink_id = created["value"]["id"].as_str().unwrap().to_owned();
        assert_eq!(created["value"]["urlHost"], json!("discord.com"));
        assert_eq!(created["value"]["hasSecret"], json!(true));
        assert_eq!(created["value"]["project"], json!("NTF"));
        assert!(!created.to_string().contains("super-secret-discord-tok"));
        assert!(!created.to_string().contains("my-hmac-key"));

        let (status, listed) = call_cap(
            &engine,
            "notification.list",
            bootstrap_secret,
            "admin",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["value"]["items"].as_array().unwrap().len(), 1);
        assert!(!listed.to_string().contains("super-secret-discord-tok"));

        let (status, tested) = call_cap(
            &engine,
            "notification.test",
            bootstrap_secret,
            "admin",
            json!({ "id": sink_id }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{tested}");
        assert_eq!(tested["value"]["delivered"], json!(true));
        assert_eq!(tested["value"]["status"], json!(204));
        assert!(!tested.to_string().contains("secret-upstream-body"));
        assert_eq!(http.requests.lock().unwrap().len(), 1);
        assert!(
            http.requests.lock().unwrap()[0]
                .headers
                .iter()
                .any(|(k, _)| k == SIGNATURE_HEADER)
        );
        http.requests.lock().unwrap().clear();

        let (status, _) = call_cap(
            &engine,
            "project.rename",
            bootstrap_secret,
            "admin",
            json!({ "project": "NTF", "key": "NFX" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, _) = call_cap(
            &engine,
            "issue.create",
            bootstrap_secret,
            "admin",
            json!({
                "project": "OTH",
                "title": "Other project human issue",
                "acceptance": "ignored by NFX-scoped sink",
                "assignee": { "kind": "human", "user": "heb" },
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let other_batches = std::mem::take(&mut *queued.lock().unwrap());
        for (notifier, batch) in other_batches {
            let errors = notifier.deliver_all(batch).await;
            assert!(errors.is_empty(), "{errors:?}");
        }
        assert!(
            http.requests.lock().unwrap().is_empty(),
            "scoped sink must ignore other projects"
        );

        let (status, _) = call_cap(
            &engine,
            "issue.create",
            bootstrap_secret,
            "admin",
            json!({
                "project": "NFX",
                "title": "Founder decision",
                "acceptance": "notifies after rename",
                "assignee": { "kind": "human", "user": "heb" },
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let batches = std::mem::take(&mut *queued.lock().unwrap());
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].1[0].event, NotificationEvent::HumanAssigned);
        assert_eq!(batches[0].1[0].issue.id, "NFX-1");
        assert!(
            !engine.has_warm_board_state(),
            "notification dispatch must not trigger full-board snapshot hydration"
        );
        for (notifier, batch) in batches {
            let errors = notifier.deliver_all(batch).await;
            assert!(errors.is_empty(), "{errors:?}");
        }
        assert_eq!(http.requests.lock().unwrap().len(), 1);
        http.requests.lock().unwrap().clear();

        let (status, updated) = call_cap(
            &engine,
            "notification.update",
            bootstrap_secret,
            "admin",
            json!({ "id": sink_id, "clearSecret": true }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["value"]["hasSecret"], json!(false));
        assert_eq!(updated["value"]["urlHost"], json!("discord.com"));
        assert_eq!(updated["value"]["project"], json!("NFX"));

        let boot_auth = format!("Bearer {bootstrap_secret}");
        let export_parts = req_parts(
            Method::GET,
            "/api/store/export",
            &[("host", "board.example.com"), ("authorization", &boot_auth)],
        );
        let exported = match engine.handle_http(export_parts, Vec::new(), None).await {
            HttpOut::Response(raw) => {
                assert_eq!(raw.status, StatusCode::OK);
                assert!(!String::from_utf8_lossy(&raw.body).contains("super-secret-discord-tok"));
                raw.body
            }
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        };

        let import_parts = req_parts(
            Method::POST,
            "/api/store/import?force=true",
            &[("host", "board.example.com"), ("authorization", &boot_auth)],
        );
        match engine.handle_http(import_parts, exported, None).await {
            HttpOut::Response(raw) => assert_eq!(raw.status, StatusCode::OK),
            HttpOut::WsAccepted { .. } => panic!("expected HTTP"),
        }

        let (status, after_import) = call_cap(
            &engine,
            "notification.list",
            bootstrap_secret,
            "admin",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(after_import["value"]["items"][0]["enabled"], json!(false));
        assert!(after_import["value"]["items"][0].get("project").is_none());

        let (status, deleted) = call_cap(
            &engine,
            "notification.delete",
            bootstrap_secret,
            "admin",
            json!({ "id": sink_id }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{deleted}");
        assert_eq!(deleted["value"]["deleted"], json!(true));
    });
}
