use jiff::{SignedDuration, Timestamp};
use quadratique_server::auth::plus_seconds;
use quadratique_server::auth::store::{
    AuthError, AuthStore, DevicePollOutcome, NewDeviceCode, NewWsTicket, OAuthLogin, Role,
    TokenScope, normalize_user_code,
};
use quadratique_server::domain::Principal;
use quadratique_server::store::{AsOf, export_store, import_store, verify_store};

use crate::support::open;

#[tokio::test]
async fn bootstrap_cf_access_oauth_allowlist_cascade_and_token_precedence() {
    let board = open();
    let t0 = Timestamp::from_second(1_700_000_000).unwrap();

    board
        .store
        .auth_write(move |db| AuthStore::bootstrap_admin(db, "Alice", t0))
        .await
        .expect("bootstrap");

    let non_allowlisted = board
        .store
        .auth_write(move |db| {
            AuthStore::complete_oauth_login(
                db,
                OAuthLogin {
                    session_id: "sess-mallory",
                    raw_session_token: "raw-mallory",
                    new_user_id: "usr-mallory",
                    login: "mallory",
                    email: Some("m@example.com"),
                    display_name: None,
                    user_agent: None,
                    now: t0,
                    expires_at: plus_seconds(t0, 3600),
                },
            )
        })
        .await;
    assert!(matches!(non_allowlisted, Err(AuthError::Forbidden(_))));

    let (alice, alice_sess) = board
        .store
        .auth_write(move |db| {
            AuthStore::complete_oauth_login(
                db,
                OAuthLogin {
                    session_id: "sess-alice",
                    raw_session_token: "raw-alice",
                    new_user_id: "usr-alice",
                    login: "alice",
                    email: Some("alice@example.com"),
                    display_name: Some("Alice"),
                    user_agent: Some("Browser/1"),
                    now: t0,
                    expires_at: plus_seconds(t0, 3600),
                },
            )
        })
        .await
        .expect("alice allowlisted");
    assert_eq!(alice.role, Role::Admin);
    assert_eq!(alice_sess.id, "sess-alice");

    board
        .store
        .auth_write(move |db| AuthStore::bootstrap_admin(db, "latecomer", t0))
        .await
        .expect("noop");
    let entries = board
        .store
        .auth_read(AuthStore::list_allowlist)
        .await
        .expect("allowlist");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].login, "alice");

    board
        .store
        .auth_write(move |db| AuthStore::add_allowlist(db, "Bob", Role::Member, Some("alice"), t0))
        .await
        .expect("add bob");
    let (bob, _) = board
        .store
        .auth_write(move |db| {
            AuthStore::complete_oauth_login(
                db,
                OAuthLogin {
                    session_id: "sess-bob",
                    raw_session_token: "raw-bob",
                    new_user_id: "usr-bob",
                    login: "bob",
                    email: None,
                    display_name: None,
                    user_agent: None,
                    now: t0,
                    expires_at: plus_seconds(t0, 3600),
                },
            )
        })
        .await
        .expect("bob logs in");
    assert_eq!(bob.role, Role::Member);

    let bob_id = bob.id.clone();
    board
        .store
        .auth_write(move |db| {
            AuthStore::create_token(db, "tok-bob-1", Some(&bob_id), "cli", "secret-1", t0, None)?;
            AuthStore::create_token(
                db,
                "tok-shared",
                None,
                "shared-ci",
                "secret-shared",
                t0,
                None,
            )?;
            AuthStore::issue_ws_ticket(
                db,
                NewWsTicket {
                    id: "wst-bob-sess",
                    raw_ticket: "raw-wst-sess",
                    principal: &Principal::User { id: bob_id.clone() },
                    session_id: Some("sess-bob"),
                    token_id: None,
                    actor_name: "bob",
                    now: t0,
                    expires_at: plus_seconds(t0, 60),
                },
            )?;
            AuthStore::issue_ws_ticket(
                db,
                NewWsTicket {
                    id: "wst-bob-bearer",
                    raw_ticket: "raw-wst-bearer",
                    principal: &Principal::User { id: bob_id.clone() },
                    session_id: None,
                    token_id: Some("tok-bob-1"),
                    actor_name: "bob",
                    now: t0,
                    expires_at: plus_seconds(t0, 60),
                },
            )?;
            Ok::<_, AuthError>(())
        })
        .await
        .expect("tokens & tickets");

    let dup = board
        .store
        .auth_write({
            let bob_id = bob.id.clone();
            move |db| {
                AuthStore::create_token(db, "tok-dup", Some(&bob_id), "cli", "secret-dup", t0, None)
            }
        })
        .await;
    assert!(matches!(dup, Err(AuthError::Conflict(_))));

    let t1 = t0 + SignedDuration::from_secs(5);
    let bob_id = bob.id.clone();
    let (_, revoked_first) = board
        .store
        .auth_write({
            let bob_id = bob_id.clone();
            move |db| AuthStore::revoke_token(db, "cli", TokenScope::User(&bob_id), t1)
        })
        .await
        .expect("revoke first");
    assert!(revoked_first);
    board
        .store
        .auth_write({
            let bob_id = bob_id.clone();
            move |db| {
                AuthStore::create_token(db, "tok-bob-2", Some(&bob_id), "cli", "secret-2", t1, None)
            }
        })
        .await
        .expect("recreate after revoke");

    let (_, revoked_second) = board
        .store
        .auth_write({
            let bob_id = bob_id.clone();
            move |db| AuthStore::revoke_token(db, "cli", TokenScope::User(&bob_id), t1)
        })
        .await
        .expect("revoke second by label targets active one");
    assert!(revoked_second);

    board
        .store
        .auth_write({
            let bob_id = bob_id.clone();
            move |db| {
                AuthStore::create_token(db, "tok-bob-3", Some(&bob_id), "cli", "secret-3", t1, None)
            }
        })
        .await
        .expect("recreate third");

    let t2 = t0 + SignedDuration::from_secs(10);
    let effect = board
        .store
        .auth_write(move |db| AuthStore::remove_allowlist(db, "bob", t2))
        .await
        .expect("remove bob");
    assert_eq!(effect.session_ids, vec!["sess-bob"]);
    assert_eq!(effect.token_ids, vec!["tok-bob-3"]);
    assert_eq!(effect.principal_ids, vec![bob.id.clone()]);

    assert!(
        board
            .store
            .auth_read(move |db| AuthStore::verify_oauth_session(db, "raw-bob", t2))
            .await
            .expect("read")
            .is_none()
    );
    assert!(
        board
            .store
            .auth_read(move |db| AuthStore::verify_token(db, "secret-3", t2))
            .await
            .expect("read")
            .is_none()
    );
    assert!(
        board
            .store
            .auth_write(move |db| AuthStore::consume_ws_ticket(db, "raw-wst-sess", t2))
            .await
            .expect("write")
            .is_none()
    );
    assert!(
        board
            .store
            .auth_write(move |db| AuthStore::consume_ws_ticket(db, "raw-wst-bearer", t2))
            .await
            .expect("write")
            .is_none()
    );
    assert!(
        board
            .store
            .auth_read(move |db| AuthStore::verify_oauth_session(db, "raw-alice", t2))
            .await
            .expect("read")
            .is_some()
    );
    assert!(
        board
            .store
            .auth_read(move |db| AuthStore::verify_token(db, "secret-shared", t2))
            .await
            .expect("read")
            .is_some()
    );

    board.project("DEM").await;
    board.issue("DEM", "Issue 1").await;
    let mut bundle = Vec::new();
    export_store(board.store.path(), &mut bundle).expect("export");
    let bundle_text = String::from_utf8(bundle.clone()).expect("utf8 bundle");
    assert!(!bundle_text.contains("raw-alice"));
    assert!(!bundle_text.contains("secret-shared"));
    assert!(!bundle_text.contains("oauth_sessions"));

    let imported_dir = tempfile::tempdir().expect("imported dir");
    let imported_db = imported_dir.path().join("workspace.sqlite");
    import_store(
        std::io::BufReader::new(bundle.as_slice()),
        &imported_db,
        false,
    )
    .expect("import");
    let verify = verify_store(&imported_db).expect("verify");
    assert!(verify.full_replay_verified);

    let reopened = quadratique_server::store::Store::open(&imported_db).expect("open imported");
    assert!(
        reopened
            .auth_read(AuthStore::list_users)
            .await
            .expect("list users")
            .is_empty()
    );
    assert!(
        reopened
            .auth_read(AuthStore::list_allowlist)
            .await
            .expect("list allowlist")
            .is_empty()
    );
    assert_eq!(
        reopened
            .read(AsOf::Now, |view| view.project("DEM"))
            .await
            .expect("project exists")
            .expect("DEM")
            .key,
        "DEM"
    );
}

#[tokio::test]
async fn cf_access_jit_roles_and_session_scoping() {
    let board = open();
    let t0 = Timestamp::from_second(1_700_000_000).unwrap();

    let first = board
        .store
        .auth_write(move |db| {
            AuthStore::ensure_cf_access_user(
                db,
                "cf-1",
                "first@example.com",
                Some("first@example.com"),
                Some("First"),
                t0,
            )
        })
        .await
        .expect("first cf user");
    let second = board
        .store
        .auth_write(move |db| {
            AuthStore::ensure_cf_access_user(
                db,
                "cf-2",
                "second@example.com",
                Some("second@example.com"),
                Some("Second"),
                t0,
            )
        })
        .await
        .expect("second cf user");
    assert_eq!(first.role, Role::Admin);
    assert_eq!(second.role, Role::Member);

    board
        .store
        .auth_write(move |db| {
            AuthStore::add_allowlist(db, "first@example.com", Role::Admin, None, t0)?;
            AuthStore::complete_oauth_login(
                db,
                OAuthLogin {
                    session_id: "sess-1",
                    raw_session_token: "raw-1",
                    new_user_id: &first.id,
                    login: "first@example.com",
                    email: None,
                    display_name: None,
                    user_agent: None,
                    now: t0,
                    expires_at: plus_seconds(t0, 3600),
                },
            )?;
            AuthStore::issue_ws_ticket(
                db,
                NewWsTicket {
                    id: "wst-1",
                    raw_ticket: "raw-wst-1",
                    principal: &Principal::User {
                        id: first.id.clone(),
                    },
                    session_id: Some("sess-1"),
                    token_id: None,
                    actor_name: "first@example.com",
                    now: t0,
                    expires_at: plus_seconds(t0, 60),
                },
            )?;
            Ok::<_, AuthError>(())
        })
        .await
        .expect("session + ticket");

    let wrong_owner = board
        .store
        .auth_write({
            let other = second.id.clone();
            move |db| AuthStore::revoke_oauth_session(db, Some(&other), "sess-1", t0)
        })
        .await;
    assert!(matches!(wrong_owner, Err(AuthError::NotFound(_))));

    let first_ticket = board
        .store
        .auth_write(move |db| AuthStore::consume_ws_ticket(db, "raw-wst-1", t0))
        .await
        .expect("consume")
        .expect("valid ticket");
    assert_eq!(first_ticket.session_id.as_deref(), Some("sess-1"));
    assert!(
        board
            .store
            .auth_write(move |db| AuthStore::consume_ws_ticket(db, "raw-wst-1", t0))
            .await
            .expect("replay")
            .is_none()
    );
}

#[tokio::test]
async fn cf_access_admin_respects_allowlist_and_demotes_on_removal() {
    let board = open();
    let t0 = Timestamp::from_second(1_700_000_000).unwrap();

    board
        .store
        .auth_write(move |db| AuthStore::bootstrap_admin(db, "alice", t0))
        .await
        .expect("bootstrap");

    let outsider = board
        .store
        .auth_write(move |db| {
            AuthStore::ensure_cf_access_user(
                db,
                "cf-outsider",
                "mallory@example.com",
                Some("mallory@example.com"),
                Some("Mallory"),
                t0,
            )
        })
        .await
        .expect("cf outsider");
    assert_eq!(outsider.role, Role::Member);

    let (alice, _) = board
        .store
        .auth_write(move |db| {
            AuthStore::complete_oauth_login(
                db,
                OAuthLogin {
                    session_id: "sess-a",
                    raw_session_token: "raw-a",
                    new_user_id: "usr-a",
                    login: "alice",
                    email: Some("alice@example.com"),
                    display_name: None,
                    user_agent: None,
                    now: t0,
                    expires_at: plus_seconds(t0, 3600),
                },
            )
        })
        .await
        .expect("alice login");
    assert_eq!(alice.role, Role::Admin);

    board
        .store
        .auth_write(move |db| AuthStore::remove_allowlist(db, "alice", t0))
        .await
        .expect("remove alice");

    let alice_after = board
        .store
        .auth_write(move |db| {
            AuthStore::ensure_cf_access_user(
                db,
                "usr-a",
                "alice",
                Some("alice@example.com"),
                None,
                t0,
            )
        })
        .await
        .expect("cf alice after removal");
    assert_eq!(alice_after.role, Role::Member);
}

#[tokio::test]
async fn oauth_states_evicts_oldest_past_cap_and_token_scope_isolates_tickets() {
    let board = open();
    let t0 = Timestamp::from_second(1_700_000_000).unwrap();

    board
        .store
        .auth_write(move |db| {
            for i in 0..1030 {
                let state = format!("state-{i}");
                let exp = plus_seconds(t0, 600 + i);
                AuthStore::store_oauth_state(db, &state, Some("/"), "ver", t0, exp)?;
            }
            Ok::<_, AuthError>(())
        })
        .await
        .expect("seed states");

    let count: i64 = board
        .store
        .auth_read(|db| {
            Ok::<_, AuthError>(
                db.query_one("SELECT count(*) FROM oauth_states", &[])?
                    .map(|r| quadratique_core::store::Cells(&r).int(0))
                    .unwrap(),
            )
        })
        .await
        .unwrap();
    assert_eq!(count, 1024);

    assert!(matches!(
        board
            .store
            .auth_write(move |db| AuthStore::consume_oauth_state(db, "state-0", t0))
            .await,
        Err(AuthError::Forbidden(_))
    ));
    assert!(
        board
            .store
            .auth_write(move |db| AuthStore::consume_oauth_state(db, "state-1029", t0))
            .await
            .is_ok()
    );

    board
        .store
        .auth_write(move |db| {
            AuthStore::add_allowlist(db, "alice", Role::Admin, None, t0)?;
            AuthStore::complete_oauth_login(
                db,
                OAuthLogin {
                    session_id: "sess-a",
                    raw_session_token: "raw-a",
                    new_user_id: "usr-a",
                    login: "alice",
                    email: None,
                    display_name: None,
                    user_agent: None,
                    now: t0,
                    expires_at: plus_seconds(t0, 3600),
                },
            )?;
            AuthStore::create_token(db, "tok-a", Some("usr-a"), "a-cli", "sec-a", t0, None)?;
            AuthStore::create_token(db, "tok-ws", None, "ws-ci", "sec-ws", t0, None)?;
            AuthStore::issue_ws_ticket(
                db,
                NewWsTicket {
                    id: "wst-personal",
                    raw_ticket: "raw-wst-personal",
                    principal: &Principal::User { id: "usr-a".into() },
                    session_id: None,
                    token_id: Some("tok-a"),
                    actor_name: "alice",
                    now: t0,
                    expires_at: plus_seconds(t0, 60),
                },
            )?;
            AuthStore::issue_ws_ticket(
                db,
                NewWsTicket {
                    id: "wst-ws",
                    raw_ticket: "raw-wst-ws",
                    principal: &Principal::Token {
                        id: "tok-ws".into(),
                    },
                    session_id: None,
                    token_id: Some("tok-ws"),
                    actor_name: "ws-ci",
                    now: t0,
                    expires_at: plus_seconds(t0, 60),
                },
            )?;
            Ok::<_, AuthError>(())
        })
        .await
        .expect("seed tokens");

    let ws_tokens = board
        .store
        .auth_read(|db| AuthStore::list_tokens(db, TokenScope::Workspace, true))
        .await
        .unwrap();
    assert_eq!(ws_tokens.len(), 1);
    assert_eq!(ws_tokens[0].id, "tok-ws");

    let cross_revoke = board
        .store
        .auth_write(move |db| AuthStore::revoke_token(db, "tok-a", TokenScope::Workspace, t0))
        .await;
    assert!(matches!(cross_revoke, Err(AuthError::NotFound(_))));

    let (eff_personal, rev_personal) = board
        .store
        .auth_write(move |db| AuthStore::revoke_token(db, "a-cli", TokenScope::User("usr-a"), t0))
        .await
        .unwrap();
    assert!(rev_personal);
    assert_eq!(eff_personal.token_ids, vec!["tok-a"]);
    assert!(
        board
            .store
            .auth_write(move |db| AuthStore::consume_ws_ticket(db, "raw-wst-personal", t0))
            .await
            .unwrap()
            .is_none()
    );

    let (eff_ws, rev_ws) = board
        .store
        .auth_write(move |db| AuthStore::revoke_token(db, "ws-ci", TokenScope::Workspace, t0))
        .await
        .unwrap();
    assert!(rev_ws);
    assert_eq!(eff_ws.token_ids, vec!["tok-ws"]);
    assert!(
        board
            .store
            .auth_write(move |db| AuthStore::consume_ws_ticket(db, "raw-wst-ws", t0))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn device_codes_lifecycle_slow_down_denial_cap_and_allowlist_removal() {
    let board = open();
    let t0 = Timestamp::from_second(1_700_000_000).unwrap();

    assert_eq!(normalize_user_code("abcd efgh"), Some("ABCD-EFGH".into()));
    assert_eq!(normalize_user_code("abc"), None);

    board
        .store
        .auth_write(move |db| {
            AuthStore::add_allowlist(db, "alice", Role::Admin, None, t0)?;
            AuthStore::complete_oauth_login(
                db,
                OAuthLogin {
                    session_id: "sess-a",
                    raw_session_token: "raw-a",
                    new_user_id: "usr-a",
                    login: "alice",
                    email: None,
                    display_name: None,
                    user_agent: None,
                    now: t0,
                    expires_at: plus_seconds(t0, 3600),
                },
            )?;
            Ok::<_, AuthError>(())
        })
        .await
        .expect("seed user");

    board
        .store
        .auth_write(move |db| {
            AuthStore::create_device_code(
                db,
                NewDeviceCode {
                    raw_device_code: "dev-1",
                    user_code: "ab23cd45",
                    token_label: Some("laptop"),
                    interval_secs: 5,
                    now: t0,
                    expires_at: plus_seconds(t0, 600),
                },
            )
        })
        .await
        .expect("create device code");

    let pending = board
        .store
        .auth_read(move |db| AuthStore::find_pending_device_code(db, "AB23-CD45", t0))
        .await
        .unwrap()
        .expect("pending record");
    assert_eq!(pending.user_code, "AB23-CD45");

    let p1 = board
        .store
        .auth_write(move |db| {
            AuthStore::exchange_device_code(db, "dev-1", "tok-1", "qdt_sec1", "cli", t0)
        })
        .await
        .unwrap();
    assert_eq!(p1, DevicePollOutcome::AuthorizationPending);

    let p2 = board
        .store
        .auth_write(move |db| {
            AuthStore::exchange_device_code(
                db,
                "dev-1",
                "tok-1",
                "qdt_sec1",
                "cli",
                plus_seconds(t0, 2),
            )
        })
        .await
        .unwrap();
    assert_eq!(p2, DevicePollOutcome::SlowDown);

    let p3 = board
        .store
        .auth_write(move |db| {
            AuthStore::exchange_device_code(
                db,
                "dev-1",
                "tok-1",
                "qdt_sec1",
                "cli",
                plus_seconds(t0, 7),
            )
        })
        .await
        .unwrap();
    assert_eq!(p3, DevicePollOutcome::SlowDown);

    let p4 = board
        .store
        .auth_write(move |db| {
            AuthStore::exchange_device_code(
                db,
                "dev-1",
                "tok-1",
                "qdt_sec1",
                "cli",
                plus_seconds(t0, 22),
            )
        })
        .await
        .unwrap();
    assert_eq!(p4, DevicePollOutcome::AuthorizationPending);

    let approved = board
        .store
        .auth_write(move |db| {
            AuthStore::decide_device_code(db, "ab23-cd45", "usr-a", true, plus_seconds(t0, 23))
        })
        .await
        .unwrap();
    assert!(approved);

    let second_decide = board
        .store
        .auth_write(move |db| {
            AuthStore::decide_device_code(db, "ab23-cd45", "usr-a", false, plus_seconds(t0, 23))
        })
        .await
        .unwrap();
    assert!(!second_decide);

    let exchanged = board
        .store
        .auth_write(move |db| {
            AuthStore::exchange_device_code(
                db,
                "dev-1",
                "tok-1",
                "qdt_sec1",
                "cli",
                plus_seconds(t0, 24),
            )
        })
        .await
        .unwrap();
    let DevicePollOutcome::Approved { token, user } = exchanged else {
        panic!("expected approved outcome, got {exchanged:?}");
    };
    assert_eq!(token.label, "laptop");
    assert_eq!(user.login, "alice");

    let replay = board
        .store
        .auth_write(move |db| {
            AuthStore::exchange_device_code(
                db,
                "dev-1",
                "tok-replay",
                "qdt_sec_r",
                "cli",
                plus_seconds(t0, 25),
            )
        })
        .await
        .unwrap();
    assert_eq!(replay, DevicePollOutcome::ExpiredToken);

    let verified = board
        .store
        .auth_read(move |db| AuthStore::verify_token(db, "qdt_sec1", plus_seconds(t0, 25)))
        .await
        .unwrap()
        .expect("token verifies");
    assert_eq!(verified.token.id, "tok-1");
    assert_eq!(verified.principal.user_id(), Some("usr-a"));

    board
        .store
        .auth_write(move |db| {
            AuthStore::create_device_code(
                db,
                NewDeviceCode {
                    raw_device_code: "dev-2",
                    user_code: "EF67GH89",
                    token_label: Some("laptop"),
                    interval_secs: 0,
                    now: plus_seconds(t0, 11),
                    expires_at: plus_seconds(t0, 611),
                },
            )?;
            AuthStore::decide_device_code(db, "EF67-GH89", "usr-a", true, plus_seconds(t0, 12))
        })
        .await
        .unwrap();
    let DevicePollOutcome::Approved { token: token2, .. } = board
        .store
        .auth_write(move |db| {
            AuthStore::exchange_device_code(
                db,
                "dev-2",
                "tok-2",
                "qdt_sec2",
                "cli",
                plus_seconds(t0, 12),
            )
        })
        .await
        .unwrap()
    else {
        panic!("expected second approval with suffixed label");
    };
    assert_eq!(token2.label, "laptop-2");

    board
        .store
        .auth_write(move |db| {
            AuthStore::create_device_code(
                db,
                NewDeviceCode {
                    raw_device_code: "dev-deny",
                    user_code: "JK23LM45",
                    token_label: None,
                    interval_secs: 0,
                    now: t0,
                    expires_at: plus_seconds(t0, 600),
                },
            )?;
            AuthStore::decide_device_code(db, "JK23-LM45", "usr-a", false, plus_seconds(t0, 1))
        })
        .await
        .unwrap();
    assert_eq!(
        board
            .store
            .auth_write(move |db| {
                AuthStore::exchange_device_code(
                    db,
                    "dev-deny",
                    "tok-d",
                    "qdt_secd",
                    "cli",
                    plus_seconds(t0, 2),
                )
            })
            .await
            .unwrap(),
        DevicePollOutcome::AccessDenied
    );

    board
        .store
        .auth_write(move |db| {
            AuthStore::create_device_code(
                db,
                NewDeviceCode {
                    raw_device_code: "dev-rm",
                    user_code: "NP23QR45",
                    token_label: None,
                    interval_secs: 0,
                    now: t0,
                    expires_at: plus_seconds(t0, 600),
                },
            )?;
            AuthStore::decide_device_code(db, "NP23-QR45", "usr-a", true, plus_seconds(t0, 1))?;
            AuthStore::remove_allowlist(db, "alice", plus_seconds(t0, 2))
        })
        .await
        .unwrap();
    assert_eq!(
        board
            .store
            .auth_write(move |db| {
                AuthStore::exchange_device_code(
                    db,
                    "dev-rm",
                    "tok-rm",
                    "qdt_secrm",
                    "cli",
                    plus_seconds(t0, 3),
                )
            })
            .await
            .unwrap(),
        DevicePollOutcome::ExpiredToken
    );

    board
        .store
        .auth_write(move |db| {
            for i in 0..1024 {
                let code = format!("dc-{i}");
                let uc = format!("{:04X}{:04X}", i / 100, i % 100 + 1000);
                AuthStore::create_device_code(
                    db,
                    NewDeviceCode {
                        raw_device_code: &code,
                        user_code: &uc,
                        token_label: None,
                        interval_secs: 0,
                        now: t0,
                        expires_at: plus_seconds(t0, 600 + i),
                    },
                )?;
            }
            Ok::<_, AuthError>(())
        })
        .await
        .unwrap();
    let over_cap = board
        .store
        .auth_write(move |db| {
            AuthStore::create_device_code(
                db,
                NewDeviceCode {
                    raw_device_code: "dc-over-cap",
                    user_code: "ZZZZ9999",
                    token_label: None,
                    interval_secs: 0,
                    now: t0,
                    expires_at: plus_seconds(t0, 1200),
                },
            )
        })
        .await
        .unwrap_err();
    assert!(matches!(over_cap, AuthError::TooManyRequests));
    assert_eq!(count_rows(&board.store, "device_codes").await, 1024);
    assert_eq!(
        board
            .store
            .auth_write(move |db| {
                AuthStore::exchange_device_code(
                    db,
                    "dc-0",
                    "tok-c0",
                    "qdt_secc0",
                    "cli",
                    plus_seconds(t0, 1),
                )
            })
            .await
            .unwrap(),
        DevicePollOutcome::AuthorizationPending
    );
}

#[tokio::test]
async fn webhook_deliveries_deduplicate_per_forge_prune_after_7_days_and_stay_excluded_from_export()
{
    use quadratique_server::forge::webhook::record_webhook_delivery;

    let board = open();
    board.project("DEM").await;
    let t0 = Timestamp::from_second(1_700_000_000).unwrap();

    let first = board
        .store
        .auth_write(move |db| record_webhook_delivery(db, "github", "del-1", t0))
        .await
        .unwrap();
    assert!(first);

    let dup = board
        .store
        .auth_write(move |db| record_webhook_delivery(db, "github", "del-1", plus_seconds(t0, 30)))
        .await
        .unwrap();
    assert!(!dup);

    let other_forge = board
        .store
        .auth_write(move |db| record_webhook_delivery(db, "gitea", "del-1", plus_seconds(t0, 30)))
        .await
        .unwrap();
    assert!(other_forge);

    let mut bundle = Vec::new();
    export_store(board.store.path(), &mut bundle).unwrap();
    let bundle_text = String::from_utf8(bundle.clone()).unwrap();
    assert!(!bundle_text.contains("webhook_deliveries"));

    let imported_dir = tempfile::tempdir().unwrap();
    let imported_db = imported_dir.path().join("workspace.sqlite");
    import_store(
        std::io::BufReader::new(bundle.as_slice()),
        &imported_db,
        false,
    )
    .unwrap();
    let verify = verify_store(&imported_db).unwrap();
    assert!(verify.full_replay_verified);

    let imported = quadratique_server::store::Store::open(&imported_db).unwrap();
    assert_eq!(count_rows(&imported, "webhook_deliveries").await, 0);

    let after_retention = plus_seconds(t0, 7 * 24 * 60 * 60 + 60);
    let pruned_new = board
        .store
        .auth_write(move |db| record_webhook_delivery(db, "github", "del-2", after_retention))
        .await
        .unwrap();
    assert!(pruned_new);

    assert_eq!(count_rows(&board.store, "webhook_deliveries").await, 1);

    let redelivered_after_expiry = board
        .store
        .auth_write(move |db| {
            record_webhook_delivery(db, "github", "del-1", plus_seconds(after_retention, 1))
        })
        .await
        .unwrap();
    assert!(redelivered_after_expiry);
}

async fn count_rows(store: &quadratique_server::store::Store, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    store
        .auth_read(move |db| {
            Ok::<_, quadratique_server::store::StoreError>(
                db.query_one(&sql, &[])?
                    .map(|r| quadratique_core::store::Cells(&r).int(0))
                    .unwrap(),
            )
        })
        .await
        .unwrap()
}
