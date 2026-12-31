use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use acid_cat_core::http::HttpClient;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use futures::future::BoxFuture;
use http::Method;
use jiff::Timestamp;
use quadratique_core::forge::crypto::hmac_sha256;
use quadratique_core::forge::{
    ForgeCredentials, ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse, ForgeService,
    ForgeWebhookSecrets,
};
use quadratique_server::app::{GitRuntime, application};
use quadratique_server::auth::csrf::Origin;
use quadratique_server::auth::hex_lower;
use quadratique_server::auth::store::AuthStore;
use quadratique_server::git::remote::ForgeKind;
use quadratique_server::hosted_auth::{HostedAuth, HostedAuthConfig, NativeHttpClient};
use quadratique_server::serve::{self, Served};
use quadratique_server::store::Store;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use crate::support::{RawResponse, call, ids, private_home, raw_http, raw_http_bytes, within};

type Responder = Box<dyn Fn(&ForgeHttpRequest) -> ForgeHttpResponse + Send + Sync>;

struct MockForge {
    requests: Mutex<Vec<ForgeHttpRequest>>,
    responder: Mutex<Responder>,
}

impl MockForge {
    fn new<F>(f: F) -> Arc<Self>
    where
        F: Fn(&ForgeHttpRequest) -> ForgeHttpResponse + Send + Sync + 'static,
    {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
            responder: Mutex::new(Box::new(f)),
        })
    }

    fn set_responder<F>(&self, f: F)
    where
        F: Fn(&ForgeHttpRequest) -> ForgeHttpResponse + Send + Sync + 'static,
    {
        *self.responder.lock().unwrap() = Box::new(f);
    }

    fn take_requests(&self) -> Vec<ForgeHttpRequest> {
        std::mem::take(&mut self.requests.lock().unwrap())
    }
}

impl ForgeHttpClient for MockForge {
    fn send<'a>(
        &'a self,
        request: ForgeHttpRequest,
    ) -> BoxFuture<'a, Result<ForgeHttpResponse, String>> {
        self.requests.lock().unwrap().push(request.clone());
        let resp = (self.responder.lock().unwrap())(&request);
        Box::pin(std::future::ready(Ok(resp)))
    }
}

fn mock_json(status: u16, value: Value) -> ForgeHttpResponse {
    ForgeHttpResponse {
        status,
        headers: Vec::new(),
        body: value.to_string(),
    }
}

fn sha(n: u32) -> String {
    format!("{n:040x}")
}

fn sign_hex(secret: &str, body: &[u8], prefixed: bool) -> String {
    let hex = hex_lower(&hmac_sha256(secret.as_bytes(), body));
    if prefixed {
        format!("sha256={hex}")
    } else {
        hex
    }
}

struct ForgeHarness {
    served: Served,
    origin: String,
    store: Store,
    _home: TempDir,
    forge: Arc<ForgeService>,
    mock: Arc<MockForge>,
}

impl ForgeHarness {
    async fn start<F>(secrets: ForgeWebhookSecrets, responder: F) -> Self
    where
        F: Fn(&ForgeHttpRequest) -> ForgeHttpResponse + Send + Sync + 'static,
    {
        let credentials = ForgeCredentials::default()
            .with_token(
                "github.com",
                ForgeKind::GitHub,
                "https://api.github.com",
                "gh-tok",
            )
            .with_token(
                "gitlab.com",
                ForgeKind::GitLab,
                "https://gitlab.com/api/v4",
                "gl-tok",
            )
            .with_token(
                "codeberg.org",
                ForgeKind::Forgejo,
                "https://codeberg.org/api/v1",
                "fj-tok",
            )
            .with_token(
                "bitbucket.org",
                ForgeKind::Bitbucket,
                "https://api.bitbucket.org/2.0",
                "bb-tok",
            );
        Self::start_with_credentials(credentials, secrets, responder).await
    }

    async fn start_with_credentials<F>(
        credentials: ForgeCredentials,
        secrets: ForgeWebhookSecrets,
        responder: F,
    ) -> Self
    where
        F: Fn(&ForgeHttpRequest) -> ForgeHttpResponse + Send + Sync + 'static,
    {
        let home = private_home();
        let store = Store::open(home.path().join("workspace.sqlite")).expect("open store");
        let mock = MockForge::new(responder);
        let forge = Arc::new(ForgeService::new(
            store.clone().into(),
            mock.clone(),
            credentials,
            secrets,
        ));
        let git: Arc<dyn GitRuntime> = forge.runtime();
        let public_origin = Arc::new(OnceLock::new());
        let config = HostedAuthConfig {
            public_origin: Arc::clone(&public_origin),
            cf_access: None,
            oauth: None,
            data_folder: Some(home.path().to_path_buf()),
            device_poll_interval_secs: None,
            bootstrap_token: None,
            forge: Some(Arc::clone(&forge)),
            notify_http: None,
        };
        let app = application().expect("app");
        let auth = HostedAuth::new(store.clone(), app, git, config);
        let served = serve::serve(
            "127.0.0.1:0".parse().expect("loopback"),
            auth.routes(vec![]),
        )
        .await
        .expect("serve");
        let origin = served.url();
        let _ = public_origin.set(Origin::parse(&origin).expect("origin"));

        let now = Timestamp::now();
        store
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
                Ok::<_, quadratique_server::auth::store::AuthError>(())
            })
            .await
            .expect("seed auth");

        Self {
            served,
            origin,
            store,
            _home: home,
            forge,
            mock,
        }
    }

    fn human_client(&self) -> HttpClient {
        let actor = json!({ "kind": "human", "name": "alice" }).to_string();
        HttpClient::new(&format!("{}/api", self.origin))
            .expect("client")
            .header("Origin", &self.origin)
            .unwrap()
            .header("Authorization", "Bearer qdt_alice_secret")
            .unwrap()
            .header("Quadratique-Actor", &actor)
            .unwrap()
    }

    fn agent_client(&self, branch: &str, remote: &str, head: Option<&str>) -> HttpClient {
        let actor = json!({
            "kind": "agent",
            "name": format!("claude-code(t3)@{branch}"),
            "harness": "claude-code",
            "host": "t3",
        })
        .to_string();
        let mut client = HttpClient::new(&format!("{}/api", self.origin))
            .expect("client")
            .header("Origin", &self.origin)
            .unwrap()
            .header("Authorization", "Bearer qdt_alice_secret")
            .unwrap()
            .header("Quadratique-Actor", &actor)
            .unwrap()
            .header("Quadratique-Remote", remote)
            .unwrap()
            .header("Quadratique-Worktree", &format!("/worktrees/{branch}"))
            .unwrap()
            .header("Quadratique-Branch", branch)
            .unwrap();
        if let Some(sha) = head {
            client = client.header("Quadratique-Head", sha).unwrap();
        }
        client
    }

    async fn create_remote_project(
        &self,
        key: &str,
        remote: &str,
        statuses: &[(&str, &str)],
        moves: Value,
    ) {
        let client = self.human_client();
        call(
            &client,
            "project.create",
            json!({
                "key": key,
                "name": format!("Project {key}"),
                "remote": remote,
                "defaultBranch": "main",
            }),
        )
        .await
        .expect("project.create");
        let statuses: Vec<Value> = statuses
            .iter()
            .map(|(k, cat)| json!({ "key": k, "name": k, "category": cat }))
            .collect();
        call(
            &client,
            "project.update",
            json!({
                "project": key,
                "workflow": { "statuses": statuses, "moves": moves },
            }),
        )
        .await
        .expect("project.update");
    }

    async fn create_standard_project(&self, key: &str, remote: &str) {
        self.create_remote_project(
            key,
            remote,
            &[
                ("todo", "unstarted"),
                ("in-progress", "started"),
                ("in-review", "started"),
                ("merged", "completed"),
                ("canceled", "canceled"),
            ],
            json!({ "claim": "in-progress", "review": "in-review", "merge": "merged", "release": "todo" }),
        )
        .await;
    }

    async fn create_issue(&self, project: &str, title: &str) -> String {
        call(
            &self.human_client(),
            "issue.create",
            json!({ "project": project, "title": title, "acceptance": "Ok" }),
        )
        .await
        .unwrap()["issue"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn git_watch(&self, project: &str) -> quadratique_core::store::GitWatch {
        let key = project.to_owned();
        self.store
            .read::<_, quadratique_server::store::StoreError, _>(
                quadratique_server::store::AsOf::Now,
                move |view| view.git_watch(&key),
            )
            .await
            .unwrap()
            .unwrap()
    }

    async fn webhook(&self, forge: &str, headers: &[(&str, &str)], body: &str) -> RawResponse {
        raw_http(
            self.served.address,
            "POST",
            &format!("/webhooks/{forge}"),
            headers,
            body,
        )
        .await
    }

    async fn send_github(&self, event: &str, delivery_id: &str, payload: Value) -> RawResponse {
        let body = payload.to_string();
        let sig = sign_hex("gh-sec", body.as_bytes(), true);
        self.webhook(
            "github",
            &[
                ("Content-Type", "application/json"),
                ("X-GitHub-Event", event),
                ("X-GitHub-Delivery", delivery_id),
                ("X-Hub-Signature-256", &sig),
            ],
            &body,
        )
        .await
    }
}

fn default_secrets() -> ForgeWebhookSecrets {
    ForgeWebhookSecrets {
        github: Some("gh-sec".into()),
        gitlab: Some("gl-sec".into()),
        forgejo: Some("fj-sec".into()),
        bitbucket: Some("bb-sec".into()),
    }
}

#[tokio::test]
async fn webhooks_are_auth_exempt_verify_all_forges_reject_tampering_oversized_and_deduplicate() {
    let partial_secrets = ForgeWebhookSecrets {
        github: Some("gh-sec".into()),
        gitlab: Some("gl-sec".into()),
        forgejo: Some("fj-sec".into()),
        bitbucket: None,
    };
    let h_partial = ForgeHarness::start(partial_secrets, |_| mock_json(404, json!({}))).await;
    let api_unauth = raw_http(
        h_partial.served.address,
        "POST",
        "/api/capabilities/project.list",
        &[("Content-Type", "application/json")],
        "{}",
    )
    .await;
    assert_eq!(api_unauth.status, 401);

    let unconfigured = h_partial
        .webhook("bitbucket", &[("X-Event-Key", "repo:push")], "{}")
        .await;
    assert_eq!(unconfigured.status, 404);

    let unknown = h_partial.webhook("sourcehut", &[], "{}").await;
    assert_eq!(unknown.status, 404);

    let extra_segment = h_partial.webhook("github/extra", &[], "{}").await;
    assert_eq!(extra_segment.status, 404);

    let wrong_method = raw_http(h_partial.served.address, "GET", "/webhooks/github", &[], "").await;
    assert_eq!(wrong_method.status, 405);

    let harness = ForgeHarness::start(default_secrets(), |req| {
        if req.url.ends_with("/commits/main") {
            return mock_json(200, json!({ "sha": sha(1) }));
        }
        if req.url.ends_with("/refs/branches/main") {
            return mock_json(200, json!({ "target": { "hash": sha(1) } }));
        }
        if req.url.contains("/repositories/Team/Svc/commits/?include=") {
            return mock_json(200, json!({ "values": [{ "hash": sha(10) }] }));
        }
        mock_json(404, json!({}))
    })
    .await;
    harness
        .create_standard_project("DEM", "https://github.com/Org/Repo")
        .await;
    let issue_id = harness.create_issue("DEM", "Webhook test").await;

    let gh_payload = json!({
        "ref": "refs/heads/main",
        "before": sha(1),
        "after": sha(2),
        "repository": { "html_url": "https://github.com/Org/Repo" },
        "commits": [{ "id": sha(2), "message": format!("feat: ship\n\nRefs: {issue_id}") }]
    })
    .to_string();
    let gh_sig = sign_hex("gh-sec", gh_payload.as_bytes(), true);

    let bad_sig = harness
        .webhook(
            "github",
            &[
                ("X-GitHub-Event", "push"),
                ("X-GitHub-Delivery", "gh-1"),
                ("X-Hub-Signature-256", "sha256=deadbeef"),
            ],
            &gh_payload,
        )
        .await;
    assert_eq!(bad_sig.status, 401);

    let dup_sig_header = harness
        .webhook(
            "github",
            &[
                ("X-GitHub-Event", "push"),
                ("X-GitHub-Delivery", "gh-1"),
                ("X-Hub-Signature-256", &gh_sig),
                ("X-Hub-Signature-256", &gh_sig),
            ],
            &gh_payload,
        )
        .await;
    assert_eq!(dup_sig_header.status, 401);

    let huge = vec![b'a'; 2 * 1024 * 1024 + 1];
    let oversized = raw_http_bytes(
        harness.served.address,
        "POST",
        "/webhooks/github",
        &[("Content-Type", "application/json")],
        &huge,
    )
    .await;
    assert_eq!(oversized.status, 413);

    harness.mock.take_requests();
    let first = harness
        .webhook(
            "github",
            &[
                ("X-GitHub-Event", "push"),
                ("X-GitHub-Delivery", "gh-1"),
                ("X-Hub-Signature-256", &gh_sig),
            ],
            &gh_payload,
        )
        .await;
    assert_eq!(first.status, 200, "{}", first.body);
    let first_json: Value = serde_json::from_str(&first.body).unwrap();
    assert_eq!(first_json["duplicate"], false);
    assert_eq!(first_json["project"], "DEM");
    assert_eq!(first_json["landedCommits"], 1);

    harness.mock.take_requests();
    let dup = harness
        .webhook(
            "github",
            &[
                ("X-GitHub-Event", "push"),
                ("X-GitHub-Delivery", "gh-1"),
                ("X-Hub-Signature-256", &gh_sig),
            ],
            &gh_payload,
        )
        .await;
    assert_eq!(dup.status, 200);
    let dup_json: Value = serde_json::from_str(&dup.body).unwrap();
    assert_eq!(dup_json["duplicate"], true);
    assert_eq!(dup_json["landedCommits"], 0);
    assert!(harness.mock.take_requests().is_empty());

    let shown = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": issue_id }),
    )
    .await
    .unwrap();
    assert_eq!(shown["issue"]["status"], "merged");

    let gl_ping = harness
        .webhook(
            "gitlab",
            &[
                ("X-Gitlab-Event", "Tag Push Hook"),
                ("X-Gitlab-Token", "gl-sec"),
                ("X-Gitlab-Event-UUID", "gl-1"),
            ],
            "{}",
        )
        .await;
    assert_eq!(gl_ping.status, 200);

    let fj_body = json!({ "zen": "ok" }).to_string();
    let fj_sig = sign_hex("fj-sec", fj_body.as_bytes(), false);
    let gitea_res = harness
        .webhook(
            "gitea",
            &[
                ("X-Gitea-Event", "ping"),
                ("X-Gitea-Delivery", "gt-1"),
                ("X-Gitea-Signature", &fj_sig),
            ],
            &fj_body,
        )
        .await;
    assert_eq!(gitea_res.status, 200);
    let forgejo_res = harness
        .webhook(
            "forgejo",
            &[
                ("X-Forgejo-Event", "ping"),
                ("X-Forgejo-Delivery", "fj-1"),
                ("X-Forgejo-Signature", &fj_sig),
            ],
            &fj_body,
        )
        .await;
    assert_eq!(forgejo_res.status, 200);
    let forgejo_dup = harness
        .webhook(
            "forgejo",
            &[
                ("X-Forgejo-Event", "ping"),
                ("X-Forgejo-Delivery", "gt-1"),
                ("X-Forgejo-Signature", &fj_sig),
            ],
            &fj_body,
        )
        .await;
    assert_eq!(forgejo_dup.status, 200);
    let forgejo_dup_json: Value = serde_json::from_str(&forgejo_dup.body).unwrap();
    assert_eq!(forgejo_dup_json["duplicate"], true);

    harness
        .create_standard_project("BBP", "https://bitbucket.org/Team/Svc")
        .await;
    let bb_issue = harness.create_issue("BBP", "BB work").await;
    let bb_payload = json!({
        "repository": { "links": { "html": { "href": "https://bitbucket.org/Team/Svc" } } },
        "push": {
            "changes": [
                {
                    "old": { "type": "branch", "name": "feat-bb", "target": { "hash": sha(1) } },
                    "new": { "type": "branch", "name": "feat-bb", "target": { "hash": sha(10) } },
                    "commits": [{ "hash": sha(10), "message": "wip" }]
                },
                {
                    "old": { "type": "branch", "name": "main", "target": { "hash": sha(1) } },
                    "new": { "type": "branch", "name": "main", "target": { "hash": sha(11) } },
                    "commits": [{ "hash": sha(11), "message": format!("Refs: {bb_issue}") }]
                }
            ]
        }
    })
    .to_string();
    let bb_sig = sign_hex("bb-sec", bb_payload.as_bytes(), true);
    let bb_res = harness
        .webhook(
            "bitbucket",
            &[
                ("X-Event-Key", "repo:push"),
                ("X-Request-UUID", "bb-1"),
                ("X-Hub-Signature", &bb_sig),
            ],
            &bb_payload,
        )
        .await;
    assert_eq!(bb_res.status, 200, "{}", bb_res.body);
    let bb_shown = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": bb_issue }),
    )
    .await
    .unwrap();
    assert_eq!(bb_shown["issue"]["status"], "merged");
    let watch = harness.git_watch("BBP").await;
    assert_eq!(watch.tip, sha(11));
    assert!(
        watch
            .work
            .iter()
            .any(|w| w.branch == "feat-bb" && w.tip == sha(10))
    );
}

#[tokio::test]
async fn webhooks_and_reconciliation_settle_push_squash_pr_held_merges_and_over_250_commits() {
    let tip_a1 = sha(10);
    let tip_a2 = sha(11);
    let squash_a = sha(12);
    let main_0 = sha(1);
    let main_265 = sha(265);
    let missed_sha = sha(200);
    let b_start = sha(30);
    let squash_b = sha(31);

    let t1 = tip_a1.clone();
    let t2 = tip_a2.clone();
    let sq_a = squash_a.clone();
    let m0 = main_0.clone();
    let b0 = b_start.clone();
    let sq_b = squash_b.clone();

    let harness = ForgeHarness::start(default_secrets(), move |req| {
        if req.url.ends_with("/commits/main") {
            return mock_json(200, json!({ "sha": m0 }));
        }
        if req.url.contains(&format!("/compare/{t1}...{t2}")) {
            return mock_json(
                200,
                json!({ "status": "ahead", "base_commit": { "sha": t1 } }),
            );
        }
        if req.url.contains(&format!("/compare/{t1}...{sq_a}")) {
            return mock_json(
                200,
                json!({ "status": "diverged", "base_commit": { "sha": t1 } }),
            );
        }
        if req.url.contains(&format!("/compare/{b0}...{sq_b}")) {
            return mock_json(
                200,
                json!({ "status": "identical", "base_commit": { "sha": b0 } }),
            );
        }
        mock_json(404, json!({}))
    })
    .await;

    harness
        .create_standard_project("DEM", "https://github.com/Org/Repo")
        .await;

    let init_push = harness
        .send_github(
            "push",
            "init-main",
            json!({
                "ref": "refs/heads/main",
                "before": sha(999),
                "after": main_0,
                "repository": { "html_url": "https://github.com/Org/Repo" },
                "commits": [{ "id": main_0, "message": "init" }]
            }),
        )
        .await;
    assert_eq!(init_push.status, 200);

    let a_id = harness.create_issue("DEM", "Feature A").await;
    let b_id = harness.create_issue("DEM", "Base B").await;
    let c_id = harness.create_issue("DEM", "Child C").await;
    let d_id = harness.create_issue("DEM", "Missed D").await;

    let agent_a = harness.agent_client("feat-a", "https://github.com/Org/Repo", Some(&tip_a1));
    call(&agent_a, "issue.claim", json!({ "issue": a_id }))
        .await
        .unwrap();
    call(
        &agent_a,
        "issue.finish",
        json!({ "issue": a_id, "evidence": "done" }),
    )
    .await
    .unwrap();

    let feat_a_push = harness
        .send_github(
            "push",
            "push-feat-a",
            json!({
                "ref": "refs/heads/feat-a",
                "before": tip_a1,
                "after": tip_a2,
                "repository": { "html_url": "https://github.com/Org/Repo" },
                "commits": [{ "id": tip_a2, "message": "squash candidate" }]
            }),
        )
        .await;
    assert_eq!(feat_a_push.status, 200);

    let pr_a = harness
        .send_github(
            "pull_request",
            "pr-a",
            json!({
                "action": "closed",
                "repository": { "html_url": "https://github.com/Org/Repo" },
                "pull_request": {
                    "merged": true,
                    "merge_commit_sha": squash_a,
                    "base": { "ref": "main" },
                    "head": { "ref": "feat-a", "sha": tip_a2 },
                    "title": "Squash A",
                    "body": ""
                }
            }),
        )
        .await;
    assert_eq!(pr_a.status, 200, "{}", pr_a.body);

    let a_shown = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": a_id }),
    )
    .await
    .unwrap();
    assert_eq!(a_shown["issue"]["status"], "merged");
    assert_eq!(
        a_shown["issue"]["work"],
        json!({
            "branch": "feat-a",
            "pullRequest": "https://github.com/Org/Repo/pull/feat-a",
            "commits": [{
                "commit": squash_a,
                "url": format!("https://github.com/Org/Repo/commit/{squash_a}"),
            }],
        })
    );
    let watch_after_pr = harness.git_watch("DEM").await;
    assert_eq!(watch_after_pr.tip, main_0);

    call(
        &harness.human_client(),
        "issue.link",
        json!({ "issue": c_id, "kind": "stacked-on", "target": b_id }),
    )
    .await
    .unwrap();
    let agent_b = harness.agent_client("feat-b", "https://github.com/Org/Repo", Some(&b_start));
    call(&agent_b, "issue.claim", json!({ "issue": b_id }))
        .await
        .unwrap();
    call(
        &agent_b,
        "issue.finish",
        json!({ "issue": b_id, "evidence": "b ready" }),
    )
    .await
    .unwrap();

    let c_push = harness
        .send_github(
            "push",
            "push-c",
            json!({
                "ref": "refs/heads/main",
                "before": main_0,
                "after": sha(2),
                "repository": { "html_url": "https://github.com/Org/Repo" },
                "commits": [{ "id": sha(2), "message": format!("feat: c\n\nRefs: {c_id}") }]
            }),
        )
        .await;
    assert_eq!(c_push.status, 200);
    let c_held = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": c_id }),
    )
    .await
    .unwrap();
    assert_eq!(c_held["issue"]["status"], "todo");

    let pr_b = harness
        .send_github(
            "pull_request",
            "pr-b",
            json!({
                "action": "closed",
                "repository": { "html_url": "https://github.com/Org/Repo" },
                "pull_request": {
                    "merged": true,
                    "merge_commit_sha": squash_b,
                    "base": { "ref": "main" },
                    "head": { "ref": "feat-b", "sha": b_start },
                    "title": "Merge B",
                    "body": ""
                }
            }),
        )
        .await;
    assert_eq!(pr_b.status, 200);
    assert_eq!(
        call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": b_id })
        )
        .await
        .unwrap()["issue"]["status"],
        "merged"
    );
    assert_eq!(
        call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": c_id })
        )
        .await
        .unwrap()["issue"]["status"],
        "merged"
    );

    let m265 = main_265.clone();
    let d_key = d_id.clone();
    let m_missed = missed_sha.clone();
    harness.mock.set_responder(move |req| {
        if req.url.ends_with("/commits/main") {
            return mock_json(200, json!({ "sha": m265 }));
        }
        if req.url.contains("/compare/") {
            let sample: Vec<Value> = (166..=265)
                .rev()
                .map(|i| json!({ "sha": sha(i), "commit": { "message": format!("c{i}") } }))
                .collect();
            return mock_json(200, json!({ "total_commits": 265, "commits": sample }));
        }
        if req.url.contains("/commits?") {
            let page: usize = req.url.rsplit("page=").next().unwrap().parse().unwrap();
            let range: Vec<u32> = match page {
                1 => (166..=265).rev().collect(),
                2 => (66..=165).rev().collect(),
                _ => (2..=65).rev().collect(),
            };
            let list: Vec<Value> = range
                .into_iter()
                .map(|i| {
                    let s = sha(i);
                    let msg = if s == m_missed {
                        format!("missed\n\nRefs: {d_key}")
                    } else {
                        format!("c{i}")
                    };
                    json!({ "sha": s, "commit": { "message": msg } })
                })
                .collect();
            return mock_json(200, Value::Array(list));
        }
        mock_json(404, json!({}))
    });

    let report = harness.forge.reconcile_all().await.unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.reconciled, 1);
    assert_eq!(
        call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": d_id })
        )
        .await
        .unwrap()["issue"]["status"],
        "merged"
    );
}

#[tokio::test]
async fn hosted_post_merge_checks_cache_workflows_tree_and_aggregate_verdicts() {
    #[derive(Clone)]
    struct CheckScenario {
        run_status: &'static str,
        run_conclusion: Option<&'static str>,
        commit_status: &'static str,
    }
    let state = Arc::new(Mutex::new(HashMap::<String, CheckScenario>::new()));
    let state_ref = Arc::clone(&state);

    let c_plain = sha(101);
    let c_wf1 = sha(102);
    let c_wf2 = sha(103);
    let push_yaml = BASE64_STD.encode(b"on: push\njobs: {}\n");

    let cp = c_plain.clone();
    let cw1 = c_wf1.clone();
    let cw2 = c_wf2.clone();
    let harness = ForgeHarness::start(default_secrets(), move |req| {
        if req.url.ends_with(&format!("/git/commits/{cp}")) {
            return mock_json(200, json!({ "tree": { "sha": "tree-plain" } }));
        }
        if req.url.ends_with(&format!("/git/commits/{cw1}")) {
            return mock_json(200, json!({ "tree": { "sha": "tree-root-1" } }));
        }
        if req.url.ends_with(&format!("/git/commits/{cw2}")) {
            return mock_json(200, json!({ "tree": { "sha": "tree-root-2" } }));
        }
        if req.url.ends_with("/git/trees/tree-plain") {
            return mock_json(200, json!({ "truncated": false, "tree": [{ "path": "README.md", "type": "blob", "sha": "r1" }] }));
        }
        if req.url.ends_with("/git/trees/tree-root-1") || req.url.ends_with("/git/trees/tree-root-2") {
            return mock_json(200, json!({ "truncated": false, "tree": [{ "path": ".github", "type": "tree", "sha": if req.url.ends_with("1") { "gh-1" } else { "gh-2" } }] }));
        }
        if req.url.ends_with("/git/trees/gh-1") || req.url.ends_with("/git/trees/gh-2") {
            return mock_json(200, json!({ "truncated": false, "tree": [{ "path": "workflows", "type": "tree", "sha": "wf-shared" }] }));
        }
        if req.url.ends_with("/git/trees/wf-shared") {
            return mock_json(200, json!({ "truncated": false, "tree": [{ "path": "ci.yml", "type": "blob", "sha": "blob-push" }] }));
        }
        if req.url.ends_with("/git/blobs/blob-push") {
            return mock_json(200, json!({ "content": push_yaml }));
        }
        if req.url.contains("/check-suites") {
            return mock_json(200, json!({ "check_suites": [{ "id": 77, "head_branch": "main" }] }));
        }
        if let Some(commit_sha) = [&cp, &cw1, &cw2].into_iter().find(|c| req.url.contains(*c)) {
            let scenario = state_ref
                .lock()
                .unwrap()
                .get(commit_sha)
                .cloned()
                .unwrap_or(CheckScenario {
                    run_status: "in_progress",
                    run_conclusion: None,
                    commit_status: "success",
                });
            if req.url.contains("/check-runs") {
                if *commit_sha == cp {
                    return mock_json(200, json!({ "check_runs": [] }));
                }
                return mock_json(
                    200,
                    json!({ "check_runs": [{
                        "name": "ci",
                        "status": scenario.run_status,
                        "conclusion": scenario.run_conclusion,
                        "html_url": "https://github.com/Org/Checks/actions/runs/1",
                        "app": { "slug": "github-actions" },
                        "check_suite": { "id": 77 }
                    }] }),
                );
            }
            if req.url.contains("/status") {
                if *commit_sha == cp {
                    return mock_json(200, json!({ "statuses": [] }));
                }
                return mock_json(
                    200,
                    json!({ "statuses": [{
                        "context": "deploy-preview",
                        "state": scenario.commit_status,
                        "target_url": "https://ci.example/1"
                    }] }),
                );
            }
        }
        mock_json(404, json!({}))
    })
    .await;

    harness
        .create_remote_project(
            "CHK",
            "https://github.com/Org/Checks",
            &[
                ("todo", "unstarted"),
                ("in-progress", "started"),
                ("in-review", "started"),
                ("merged", "started"),
                ("done", "completed"),
                ("canceled", "canceled"),
            ],
            json!({ "claim": "in-progress", "review": "in-review", "merge": "merged", "checks": "done", "release": "todo" }),
        )
        .await;

    let i_plain = harness.create_issue("CHK", "No workflows").await;
    let i_wf1 = harness.create_issue("CHK", "WF 1").await;
    let i_wf2 = harness.create_issue("CHK", "WF 2").await;

    assert_eq!(
        harness
            .send_github(
                "push",
                "chk-plain",
                json!({
                    "ref": "refs/heads/main",
                    "after": c_plain,
                    "repository": { "html_url": "https://github.com/Org/Checks" },
                    "commits": [{ "id": c_plain, "message": format!("Refs: {i_plain}") }]
                }),
            )
            .await
            .status,
        200
    );
    assert_eq!(
        call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": i_plain })
        )
        .await
        .unwrap()["issue"]["status"],
        "done"
    );

    state.lock().unwrap().insert(
        c_wf1.clone(),
        CheckScenario {
            run_status: "in_progress",
            run_conclusion: None,
            commit_status: "success",
        },
    );
    harness.mock.take_requests();
    assert_eq!(
        harness
            .send_github(
                "push",
                "chk-wf1",
                json!({
                    "ref": "refs/heads/main",
                    "before": c_plain,
                    "after": c_wf1,
                    "repository": { "html_url": "https://github.com/Org/Checks" },
                    "commits": [{ "id": c_wf1, "message": format!("Refs: {i_wf1}") }]
                }),
            )
            .await
            .status,
        200
    );
    let first_reqs = harness.mock.take_requests();
    assert!(
        first_reqs
            .iter()
            .any(|r| r.url.ends_with("/git/blobs/blob-push"))
    );
    assert_eq!(
        call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": i_wf1 })
        )
        .await
        .unwrap()["issue"]["status"],
        "merged"
    );

    state.lock().unwrap().insert(
        c_wf2.clone(),
        CheckScenario {
            run_status: "completed",
            run_conclusion: Some("success"),
            commit_status: "success",
        },
    );
    harness.mock.take_requests();
    assert_eq!(
        harness
            .send_github(
                "push",
                "chk-wf2",
                json!({
                    "ref": "refs/heads/main",
                    "before": c_wf1,
                    "after": c_wf2,
                    "repository": { "html_url": "https://github.com/Org/Checks" },
                    "commits": [{ "id": c_wf2, "message": format!("Refs: {i_wf2}") }]
                }),
            )
            .await
            .status,
        200
    );
    let second_reqs = harness.mock.take_requests();
    assert!(!second_reqs.iter().any(|r| r.url.contains("/git/blobs/")));
    assert_eq!(
        call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": i_wf2 })
        )
        .await
        .unwrap()["issue"]["status"],
        "done"
    );

    state.lock().unwrap().insert(
        c_wf1.clone(),
        CheckScenario {
            run_status: "completed",
            run_conclusion: Some("success"),
            commit_status: "failure",
        },
    );
    for del in ["chk-fail-1", "chk-fail-2"] {
        assert_eq!(
            harness
                .send_github(
                    "status",
                    del,
                    json!({
                        "sha": c_wf1,
                        "repository": { "html_url": "https://github.com/Org/Checks" }
                    }),
                )
                .await
                .status,
            200
        );
    }
    let failed_issue = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": i_wf1 }),
    )
    .await
    .unwrap();
    assert_eq!(failed_issue["issue"]["status"], "merged");
    assert_eq!(failed_issue["issue"]["notes"].as_array().unwrap().len(), 1);

    state.lock().unwrap().insert(
        c_wf1.clone(),
        CheckScenario {
            run_status: "completed",
            run_conclusion: Some("success"),
            commit_status: "success",
        },
    );
    assert_eq!(
        harness
            .send_github(
                "check_suite",
                "chk-pass-1",
                json!({
                    "check_suite": { "head_sha": c_wf1 },
                    "repository": { "html_url": "https://github.com/Org/Checks" }
                }),
            )
            .await
            .status,
        200
    );
    let passed_issue = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": i_wf1 }),
    )
    .await
    .unwrap();
    assert_eq!(passed_issue["issue"]["status"], "done");
    let evidence = passed_issue["issue"]["evidence"].as_str().unwrap();
    assert!(evidence.contains("ci"), "{evidence}");
    assert!(evidence.contains("deploy-preview"), "{evidence}");
}

#[tokio::test]
async fn hosted_issue_advance_and_work_links_are_bounded_and_cross_forge() {
    let sha_a = sha(1);
    let sha_b = sha(2);
    let sha_c = sha(3);
    let sha_off = sha(4);
    let sha_unknown = sha(5);

    let sa = sha_a.clone();
    let sb = sha_b.clone();
    let sc = sha_c.clone();
    let soff = sha_off.clone();
    let harness = ForgeHarness::start(default_secrets(), move |req| {
        if req.url.contains(&format!("/compare/{sb}...main")) {
            return mock_json(
                200,
                json!({ "status": "ahead", "base_commit": { "sha": sb } }),
            );
        }
        if req.url.contains(&format!("/compare/{soff}...main")) {
            return mock_json(200, json!({ "status": "diverged" }));
        }
        if req.url.contains(&format!("/compare/{sa}...{sb}")) {
            return mock_json(
                200,
                json!({ "status": "ahead", "base_commit": { "sha": sa } }),
            );
        }
        if req.url.contains(&format!("/compare/{sc}...{sb}")) {
            return mock_json(200, json!({ "status": "diverged" }));
        }
        mock_json(404, json!({}))
    })
    .await;

    harness
        .create_remote_project(
            "ADV",
            "https://github.com/Org/Adv",
            &[
                ("todo", "unstarted"),
                ("in-progress", "started"),
                ("in-review", "started"),
                ("merged", "started"),
                ("deployed", "started"),
                ("done", "completed"),
                ("canceled", "canceled"),
            ],
            json!({ "claim": "in-progress", "review": "in-review", "merge": "merged", "release": "todo" }),
        )
        .await;

    let mut issue_ids = Vec::new();
    for title in ["Done 1", "Merge A", "Merge B", "Merge C"] {
        issue_ids.push(harness.create_issue("ADV", title).await);
    }

    assert_eq!(
        harness
            .send_github(
                "push",
                "adv-land-all",
                json!({
                    "ref": "refs/heads/main",
                    "before": sha(90),
                    "after": sha_c,
                    "repository": { "html_url": "https://github.com/Org/Adv" },
                    "commits": [
                        { "id": sha(10), "message": format!("Refs: {}", issue_ids[0]) },
                        { "id": sha_a, "message": format!("Refs: {}", issue_ids[1]) },
                        { "id": sha_b, "message": format!("Refs: {}", issue_ids[2]) },
                        { "id": sha_c, "message": format!("Refs: {}", issue_ids[3]) },
                    ]
                }),
            )
            .await
            .status,
        200
    );
    let rev0 = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": issue_ids[0] }),
    )
    .await
    .unwrap()["issue"]["revision"]
        .as_i64()
        .unwrap();
    call(
        &harness.human_client(),
        "issue.update",
        json!({ "issue": issue_ids[0], "status": "done", "revision": rev0 }),
    )
    .await
    .unwrap();

    let missing_err = call(
        &harness.human_client(),
        "issue.advance",
        json!({ "project": "ADV", "commit": sha_unknown, "status": "deployed" }),
    )
    .await
    .unwrap_err();
    assert_eq!(
        missing_err,
        json!({ "_tag": "NotInRepository", "commit": sha_unknown })
    );

    let off_branch_err = call(
        &harness.human_client(),
        "issue.advance",
        json!({ "project": "ADV", "commit": sha_off, "status": "deployed" }),
    )
    .await
    .unwrap_err();
    assert_eq!(
        off_branch_err,
        json!({ "_tag": "NotOnDefaultBranch", "commit": sha_off })
    );

    harness.mock.take_requests();
    let adv = call(
        &harness.human_client(),
        "issue.advance",
        json!({ "project": "ADV", "commit": sha_b, "status": "deployed" }),
    )
    .await
    .unwrap();
    let reqs = harness.mock.take_requests();
    assert_eq!(
        reqs.len(),
        3,
        "{:?}",
        reqs.iter().map(|r| &r.url).collect::<Vec<_>>()
    );
    let moved_ids: Vec<String> = serde_json::from_value(adv["moved"]["issues"].clone()).unwrap();
    let left_ids: Vec<String> = serde_json::from_value(adv["left"]["issues"].clone()).unwrap();
    assert_eq!(adv["moved"]["count"], 2);
    assert_eq!(adv["left"]["count"], 1);
    assert_eq!(moved_ids, vec![issue_ids[1].clone(), issue_ids[2].clone()]);
    assert_eq!(left_ids, vec![issue_ids[3].clone()]);

    for (key, forge_name, remote, pr_expected, commit_expected) in [
        (
            "GLW",
            "gitlab",
            "https://gitlab.com/Org/App",
            "https://gitlab.com/Org/App/-/tree/feat-w",
            format!("https://gitlab.com/Org/App/-/commit/{}", sha(51)),
        ),
        (
            "FJW",
            "forgejo",
            "https://codeberg.org/Org/App",
            "https://codeberg.org/Org/App/compare/main...feat-w",
            format!("https://codeberg.org/Org/App/commit/{}", sha(52)),
        ),
        (
            "BBW",
            "bitbucket",
            "https://bitbucket.org/Org/App",
            "https://bitbucket.org/Org/App/branch/feat-w",
            format!("https://bitbucket.org/Org/App/commits/{}", sha(53)),
        ),
    ] {
        harness.create_standard_project(key, remote).await;
        let issue = harness.create_issue(key, "Cross forge").await;
        let agent = harness.agent_client("feat-w", remote, None);
        call(&agent, "issue.claim", json!({ "issue": issue }))
            .await
            .unwrap();
        let in_review = call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": issue }),
        )
        .await
        .unwrap();
        assert_eq!(in_review["issue"]["work"]["pullRequest"], pr_expected);

        let land_sha = match forge_name {
            "gitlab" => sha(51),
            "forgejo" => sha(52),
            _ => sha(53),
        };
        let (headers, payload): (Vec<(&str, String)>, Value) = match forge_name {
            "gitlab" => (
                vec![
                    ("X-Gitlab-Event", "Push Hook".into()),
                    ("X-Gitlab-Token", "gl-sec".into()),
                    ("X-Gitlab-Event-UUID", format!("del-{key}")),
                ],
                json!({
                    "ref": "refs/heads/main",
                    "checkout_sha": land_sha,
                    "project": { "web_url": remote },
                    "commits": [{ "id": land_sha, "message": format!("Refs: {issue}") }],
                    "total_commits_count": 1
                }),
            ),
            "forgejo" => {
                let payload = json!({
                    "ref": "refs/heads/main",
                    "after": land_sha,
                    "repository": { "html_url": remote },
                    "commits": [{ "id": land_sha, "message": format!("Refs: {issue}") }]
                });
                let sig = sign_hex("fj-sec", payload.to_string().as_bytes(), false);
                (
                    vec![
                        ("X-Forgejo-Event", "push".into()),
                        ("X-Forgejo-Delivery", format!("del-{key}")),
                        ("X-Forgejo-Signature", sig),
                    ],
                    payload,
                )
            }
            _ => {
                let payload = json!({
                    "repository": { "links": { "html": { "href": remote } } },
                    "push": {
                        "changes": [{
                            "new": { "type": "branch", "name": "main", "target": { "hash": land_sha } },
                            "commits": [{ "hash": land_sha, "message": format!("Refs: {issue}") }]
                        }]
                    }
                });
                let sig = sign_hex("bb-sec", payload.to_string().as_bytes(), true);
                (
                    vec![
                        ("X-Event-Key", "repo:push".into()),
                        ("X-Request-UUID", format!("del-{key}")),
                        ("X-Hub-Signature", sig),
                    ],
                    payload,
                )
            }
        };
        let header_refs: Vec<(&str, &str)> =
            headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let res = harness
            .webhook(forge_name, &header_refs, &payload.to_string())
            .await;
        assert_eq!(res.status, 200, "{forge_name}: {}", res.body);
        let merged = call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": issue }),
        )
        .await
        .unwrap();
        assert_eq!(
            merged["issue"]["work"]["commits"][0]["url"],
            commit_expected
        );
    }
}

#[tokio::test]
async fn hosted_stacked_on_uses_single_rpc_head_cache_and_invalidates_on_push() {
    let a_tip_1 = sha(10);
    let a_tip_2 = sha(11);
    let good_head = sha(20);
    let bad_head = sha(21);
    let active_a_tip = Arc::new(Mutex::new(a_tip_1.clone()));
    let tip_ref = Arc::clone(&active_a_tip);
    let good = good_head.clone();

    let harness = ForgeHarness::start(default_secrets(), move |req| {
        if req.url.ends_with("/commits/main") {
            return mock_json(200, json!({ "sha": sha(1) }));
        }
        if req.url.contains("/compare/feat-a...") {
            let current_tip = tip_ref.lock().unwrap().clone();
            if req.url.contains(&good) && current_tip == sha(10) {
                return mock_json(
                    200,
                    json!({ "status": "ahead", "base_commit": { "sha": current_tip } }),
                );
            }
            return mock_json(
                200,
                json!({ "status": "diverged", "base_commit": { "sha": current_tip } }),
            );
        }
        mock_json(404, json!({}))
    })
    .await;

    let remote = "https://github.com/Org/Stack";
    harness.create_standard_project("STK", remote).await;

    let a_id = harness.create_issue("STK", "Base A").await;
    let b_id = harness.create_issue("STK", "Stacked B").await;

    harness.mock.take_requests();
    let initial_ready = call(
        &harness.agent_client("feat-b", remote, None),
        "issue.ready",
        json!({ "limit": 20 }),
    )
    .await
    .unwrap();
    assert!(ids(&initial_ready["items"]).contains(&a_id));
    assert!(harness.mock.take_requests().is_empty());

    let agent_a = harness.agent_client("feat-a", remote, Some(&a_tip_1));
    call(&agent_a, "issue.claim", json!({ "issue": a_id }))
        .await
        .unwrap();
    call(
        &agent_a,
        "issue.finish",
        json!({ "issue": a_id, "evidence": "ready" }),
    )
    .await
    .unwrap();
    call(
        &harness.human_client(),
        "issue.link",
        json!({ "issue": b_id, "kind": "stacked-on", "target": a_id }),
    )
    .await
    .unwrap();

    harness.mock.take_requests();
    let no_head_ready = call(
        &harness.agent_client("feat-b", remote, None),
        "issue.ready",
        json!({ "limit": 20 }),
    )
    .await
    .unwrap();
    assert!(!ids(&no_head_ready["items"]).contains(&b_id));
    assert!(harness.mock.take_requests().is_empty());

    let no_head_claim = call(
        &harness.agent_client("feat-b", remote, None),
        "issue.claim",
        json!({ "issue": b_id }),
    )
    .await
    .unwrap_err();
    assert_eq!(no_head_claim["_tag"], "NotReady", "{no_head_claim}");
    assert!(harness.mock.take_requests().is_empty());

    let wrong_ready = call(
        &harness.agent_client("feat-b", remote, Some(&bad_head)),
        "issue.ready",
        json!({ "limit": 20 }),
    )
    .await
    .unwrap();
    assert!(!ids(&wrong_ready["items"]).contains(&b_id));
    let wrong_reqs = harness.mock.take_requests();
    assert_eq!(
        wrong_reqs.len(),
        1,
        "{:?}",
        wrong_reqs.iter().map(|r| &r.url).collect::<Vec<_>>()
    );

    harness.mock.take_requests();
    let good_ready = call(
        &harness.agent_client("feat-b", remote, Some(&good_head)),
        "issue.ready",
        json!({ "limit": 20 }),
    )
    .await
    .unwrap();
    assert!(ids(&good_ready["items"]).contains(&b_id));
    let good_reqs = harness.mock.take_requests();
    assert_eq!(
        good_reqs.len(),
        1,
        "{:?}",
        good_reqs.iter().map(|r| &r.url).collect::<Vec<_>>()
    );

    let agent_b_good = harness.agent_client("feat-b", remote, Some(&good_head));
    let listed = call(&agent_b_good, "issue.list", json!({})).await.unwrap();
    let b_listed = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == b_id)
        .unwrap();
    assert_eq!(b_listed["ready"], true);
    let shown = call(&agent_b_good, "issue.get", json!({ "issue": b_id }))
        .await
        .unwrap();
    assert_eq!(shown["issue"]["ready"], true);
    assert!(harness.mock.take_requests().is_empty());

    *active_a_tip.lock().unwrap() = a_tip_2.clone();
    let feat_a_push = harness
        .send_github(
            "push",
            "stk-push-a2",
            json!({
                "ref": "refs/heads/feat-a",
                "before": a_tip_1,
                "after": a_tip_2,
                "repository": { "html_url": remote },
                "commits": [{ "id": a_tip_2, "message": "more work" }]
            }),
        )
        .await;
    assert_eq!(feat_a_push.status, 200);

    harness.mock.take_requests();
    let stale_ready = call(&agent_b_good, "issue.ready", json!({ "limit": 20 }))
        .await
        .unwrap();
    assert!(!ids(&stale_ready["items"]).contains(&b_id));
    assert_eq!(harness.mock.take_requests().len(), 1);

    let stale_claim = call(&agent_b_good, "issue.claim", json!({ "issue": b_id }))
        .await
        .unwrap_err();
    assert_eq!(stale_claim["_tag"], "NotReady", "{stale_claim}");

    *active_a_tip.lock().unwrap() = a_tip_1;
    let feat_a_back = harness
        .send_github(
            "push",
            "stk-push-a1-again",
            json!({
                "ref": "refs/heads/feat-a",
                "before": a_tip_2,
                "after": sha(10),
                "repository": { "html_url": remote },
                "commits": [{ "id": sha(10), "message": "reset" }]
            }),
        )
        .await;
    assert_eq!(feat_a_back.status, 200);
    let ok_claim = call(&agent_b_good, "issue.claim", json!({ "issue": b_id }))
        .await
        .unwrap();
    assert_eq!(ok_claim["issue"]["status"], "in-progress");
}

#[tokio::test]
async fn native_http_client_implements_forge_http_client_live() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let mut reader = BufReader::new(socket);
        let mut request_line = String::new();
        reader.read_line(&mut request_line).await.unwrap();
        assert_eq!(request_line.trim(), "POST /repos/a/b HTTP/1.1");
        let mut headers = Vec::new();
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
            }
        }
        assert!(
            headers
                .iter()
                .any(|(k, v)| k == "authorization" && v == "Bearer test-jwt")
        );
        assert!(
            headers
                .iter()
                .any(|(k, v)| k == "x-github-api-version" && v == "2022-11-28")
        );
        let mut body_buf = vec![0u8; content_length];
        tokio::io::AsyncReadExt::read_exact(&mut reader, &mut body_buf)
            .await
            .unwrap();
        assert_eq!(String::from_utf8(body_buf).unwrap(), r#"{"ok":true}"#);

        let body = r#"{"token":"ghs_live"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nLink: <http://{addr}/next>; rel=\"next\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        reader
            .into_inner()
            .write_all(resp.as_bytes())
            .await
            .unwrap();
    });

    let client = NativeHttpClient::default();
    let response = within(
        "NativeHttpClient::send",
        client.send(ForgeHttpRequest {
            method: Method::POST,
            url: format!("http://{addr}/repos/a/b"),
            headers: vec![
                ("authorization".into(), "Bearer test-jwt".into()),
                ("x-github-api-version".into(), "2022-11-28".into()),
            ],
            body: Some(r#"{"ok":true}"#.into()),
        }),
    )
    .await
    .expect("send succeeds");

    assert_eq!(response.status, 200);
    assert!(
        response
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("link") && v.contains("rel=\"next\""))
    );
    assert_eq!(response.body, r#"{"token":"ghs_live"}"#);
    server.await.unwrap();
}

#[tokio::test]
async fn hardened_webhooks_concurrency_rewind_guard_and_hybrid_remote_repos() {
    use quadratique_server::store::{Author, Call, ProjectChanges, StoreError};

    let t0 = sha(1);
    let t1 = sha(2);
    let t2 = sha(3);
    let feat_1_sha = sha(10);
    let feat_2_sha = sha(11);
    let hyb_base_tip = sha(20);
    let hyb_head_sha = sha(21);
    let hyb_land_sha = sha(22);

    let fail_compare = Arc::new(Mutex::new(true));
    let harness = ForgeHarness::start(default_secrets(), |_| mock_json(404, json!({}))).await;

    harness
        .create_standard_project("RTRY", "https://github.com/Org/Retry")
        .await;
    let rtry_issue = harness.create_issue("RTRY", "Retry delivery").await;

    harness.mock.set_responder({
        let fail_flag = Arc::clone(&fail_compare);
        let t0_c = t0.clone();
        let t1_c = t1.clone();
        let t2_c = t2.clone();
        let hyb_base_c = hyb_base_tip.clone();
        let hyb_head_c = hyb_head_sha.clone();
        let issue_ref = rtry_issue.clone();
        move |req| {
            if req.url.ends_with("/commits/main") {
                return mock_json(200, json!({ "sha": t0_c }));
            }
            if req.url.contains(&format!("/compare/{t0_c}...{t2_c}")) {
                if *fail_flag.lock().unwrap() {
                    return mock_json(500, json!({ "message": "upstream blip" }));
                }
                return mock_json(
                    200,
                    json!({
                        "status": "ahead",
                        "total_commits": 1,
                        "commits": [{ "sha": t2_c, "commit": { "message": format!("Refs: {issue_ref}") } }]
                    }),
                );
            }
            if req.url.contains(&format!("/compare/{t1_c}...{t2_c}")) {
                return mock_json(200, json!({ "status": "ahead", "base_commit": { "sha": t1_c } }));
            }
            if req.url.contains(&format!("/compare/hyb-a...{hyb_head_c}")) {
                return mock_json(
                    200,
                    json!({ "status": "ahead", "base_commit": { "sha": hyb_base_c } }),
                );
            }
            mock_json(404, json!({}))
        }
    });

    assert_eq!(
        harness
            .send_github(
                "push",
                "rtry-init",
                json!({
                    "ref": "refs/heads/main",
                    "before": sha(90),
                    "after": t0,
                    "repository": { "html_url": "https://github.com/Org/Retry" },
                    "commits": [{ "id": t0, "message": "init" }]
                }),
            )
            .await
            .status,
        200
    );

    let failed_push = harness
        .send_github(
            "push",
            "rtry-fail-then-ok",
            json!({
                "ref": "refs/heads/main",
                "before": t0,
                "after": t2,
                "repository": { "html_url": "https://github.com/Org/Retry" },
                "commits": []
            }),
        )
        .await;
    assert_eq!(failed_push.status, 500, "{}", failed_push.body);

    *fail_compare.lock().unwrap() = false;
    let retried_push = harness
        .send_github(
            "push",
            "rtry-fail-then-ok",
            json!({
                "ref": "refs/heads/main",
                "before": t0,
                "after": t2,
                "repository": { "html_url": "https://github.com/Org/Retry" },
                "commits": []
            }),
        )
        .await;
    assert_eq!(retried_push.status, 200, "{}", retried_push.body);
    let retried_json: Value = serde_json::from_str(&retried_push.body).unwrap();
    assert_eq!(retried_json["duplicate"], false);
    assert_eq!(retried_json["landedCommits"], 1);
    assert_eq!(
        call(
            &harness.human_client(),
            "issue.get",
            json!({ "issue": rtry_issue })
        )
        .await
        .unwrap()["issue"]["status"],
        "merged"
    );

    let (p1, p2) = tokio::join!(
        harness.send_github(
            "push",
            "conc-1",
            json!({
                "ref": "refs/heads/feat-conc-1",
                "before": t0,
                "after": feat_1_sha,
                "repository": { "html_url": "https://github.com/Org/Retry" },
                "commits": [{ "id": feat_1_sha, "message": "f1" }]
            }),
        ),
        harness.send_github(
            "push",
            "conc-2",
            json!({
                "ref": "refs/heads/feat-conc-2",
                "before": t0,
                "after": feat_2_sha,
                "repository": { "html_url": "https://github.com/Org/Retry" },
                "commits": [{ "id": feat_2_sha, "message": "f2" }]
            }),
        )
    );
    assert_eq!(p1.status, 200);
    assert_eq!(p2.status, 200);
    let watch = harness.git_watch("RTRY").await;
    assert_eq!(watch.tip, t2);
    assert!(
        watch
            .work
            .iter()
            .any(|w| w.branch == "feat-conc-1" && w.tip == feat_1_sha)
    );
    assert!(
        watch
            .work
            .iter()
            .any(|w| w.branch == "feat-conc-2" && w.tip == feat_2_sha)
    );

    let stale_rewind = harness
        .send_github(
            "push",
            "stale-late-push",
            json!({
                "ref": "refs/heads/main",
                "before": t0,
                "after": t1,
                "repository": { "html_url": "https://github.com/Org/Retry" },
                "commits": [{ "id": t1, "message": "late" }]
            }),
        )
        .await;
    assert_eq!(stale_rewind.status, 200);
    let stale_json: Value = serde_json::from_str(&stale_rewind.body).unwrap();
    assert_eq!(stale_json["landedCommits"], 0);
    assert_eq!(harness.git_watch("RTRY").await.tip, t2);

    let hyb_remote = "https://github.com/Org/Hybrid";
    harness.create_standard_project("HYB", hyb_remote).await;
    harness
        .store
        .write(
            Call::new(
                Author::new(r#"{"kind":"human","name":"alice"}"#).unwrap(),
                "test.bind",
            ),
            |tx| {
                tx.update_project(
                    "HYB",
                    &ProjectChanges {
                        repository: Some(Some("/alice/laptop/repo/.git".into())),
                        ..ProjectChanges::default()
                    },
                )?;
                Ok::<_, StoreError>(())
            },
        )
        .await
        .unwrap();

    let hyb_a = harness.create_issue("HYB", "Hybrid Base").await;
    let hyb_b = harness.create_issue("HYB", "Hybrid Child").await;
    let agent_a = harness
        .agent_client("hyb-a", hyb_remote, Some(&hyb_base_tip))
        .header("Quadratique-Repository", "/bob/workstation/repo/.git")
        .unwrap();
    call(&agent_a, "issue.claim", json!({ "issue": hyb_a }))
        .await
        .unwrap();
    call(
        &agent_a,
        "issue.finish",
        json!({ "issue": hyb_a, "evidence": "done" }),
    )
    .await
    .unwrap();
    call(
        &harness.human_client(),
        "issue.link",
        json!({ "issue": hyb_b, "kind": "stacked-on", "target": hyb_a }),
    )
    .await
    .unwrap();

    let agent_b_hybrid = harness
        .agent_client("hyb-b", hyb_remote, Some(&hyb_head_sha))
        .header("Quadratique-Repository", "/bob/workstation/repo/.git")
        .unwrap();
    let hyb_ready = call(&agent_b_hybrid, "issue.ready", json!({ "limit": 20 }))
        .await
        .unwrap();
    assert!(ids(&hyb_ready["items"]).contains(&hyb_b));
    let hyb_claimed = call(&agent_b_hybrid, "issue.claim", json!({ "issue": hyb_b }))
        .await
        .unwrap();
    assert_eq!(hyb_claimed["issue"]["status"], "in-progress");

    assert_eq!(
        harness
            .send_github(
                "push",
                "hyb-land-a",
                json!({
                    "ref": "refs/heads/main",
                    "before": sha(99),
                    "after": hyb_land_sha,
                    "repository": { "html_url": hyb_remote },
                    "commits": [{ "id": hyb_land_sha, "message": format!("Refs: {hyb_a}") }]
                }),
            )
            .await
            .status,
        200
    );
    let hyb_shown = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": hyb_a }),
    )
    .await
    .unwrap();
    assert_eq!(
        hyb_shown["issue"]["work"],
        json!({
            "branch": "hyb-a",
            "pullRequest": "https://github.com/Org/Hybrid/pull/hyb-a",
            "commits": [{
                "commit": hyb_land_sha,
                "url": format!("https://github.com/Org/Hybrid/commit/{hyb_land_sha}"),
            }],
        })
    );
}

#[tokio::test]
async fn webhook_only_deployment_settles_merge_without_forge_api_token() {
    let secrets = ForgeWebhookSecrets {
        github: Some("gh-sec".into()),
        ..ForgeWebhookSecrets::default()
    };
    let harness =
        ForgeHarness::start_with_credentials(ForgeCredentials::default(), secrets, |req| {
            panic!(
                "webhook-only forge must not call API: {} {}",
                req.method, req.url
            );
        })
        .await;

    let remote = "https://github.com/org/webhook-only";
    harness.create_standard_project("WHO", remote).await;
    let issue = harness.create_issue("WHO", "Land via push webhook").await;
    let agent = harness.agent_client("feat-who", remote, None);
    call(&agent, "issue.claim", json!({ "issue": issue }))
        .await
        .unwrap();
    call(
        &agent,
        "issue.finish",
        json!({ "issue": issue, "evidence": "ok" }),
    )
    .await
    .unwrap();

    let head = sha(77);
    let delivery = harness
        .send_github(
            "push",
            "who-1",
            json!({
                "ref": "refs/heads/main",
                "before": sha(76),
                "after": head,
                "repository": { "html_url": remote },
                "commits": [{ "id": head, "message": format!("Merge PR\n\nRefs: {issue}") }]
            }),
        )
        .await;
    assert_eq!(delivery.status, 200, "{}", delivery.body);
    let report: Value = serde_json::from_str(&delivery.body).unwrap();
    assert_eq!(report["landedCommits"], 1);

    let shown = call(
        &harness.human_client(),
        "issue.get",
        json!({ "issue": issue }),
    )
    .await
    .unwrap();
    assert_eq!(shown["issue"]["status"], "merged");
}
