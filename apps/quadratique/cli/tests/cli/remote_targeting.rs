use std::io::BufRead;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use jiff::Timestamp;
use quadratique_server::app::{GitRuntime, NoGit, application};
use quadratique_server::auth::csrf::Origin;
use quadratique_server::auth::oauth::OAuthProviderConfig;
use quadratique_server::auth::plus_seconds;
use quadratique_server::auth::store::{AuthError, AuthStore, OAuthLogin};
use quadratique_server::domain::Actor;
use quadratique_server::hosted_auth::{
    HostedAuth, HostedAuthConfig, NativeHttpClient, OAuthConfig,
};
use quadratique_server::serve::{self, Served};
use quadratique_server::store::{AsOf, Author, Call, Store, export_store};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::mcp::Client as McpClient;
use crate::support::{Home, Repository, Run, git, git_stdout, outside};

struct HostedHarness {
    _runtime: tokio::runtime::Runtime,
    served: Served,
    origin: String,
    store: Store,
    _folder: tempfile::TempDir,
}

impl HostedHarness {
    fn start(session_token: &str) -> Self {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let folder = tempfile::Builder::new()
            .prefix("quadratique-hosted-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .expect("hosted dir");
        let db_path = folder.path().join("workspace.sqlite");
        let store = Store::open(&db_path).expect("open store");
        let app = application().expect("app builds");
        let git_rt: Arc<dyn GitRuntime> = Arc::new(NoGit);
        let public_origin = Arc::new(OnceLock::new());
        let config = HostedAuthConfig {
            public_origin: Arc::clone(&public_origin),
            cf_access: None,
            oauth: Some(OAuthConfig {
                provider: OAuthProviderConfig::github("id", "sec"),
                admin_login: Some("alice".into()),
                http: Arc::new(NativeHttpClient::default()),
                session_ttl_secs: 3600,
            }),
            data_folder: Some(folder.path().to_path_buf()),
            device_poll_interval_secs: Some(0),
            bootstrap_token: None,
            forge: None,
            notify_http: None,
        };
        let auth = HostedAuth::new(store.clone(), app, git_rt, config);
        let served = runtime
            .block_on(serve::serve(
                "127.0.0.1:0".parse().expect("loopback"),
                auth.routes(vec![]),
            ))
            .expect("serve hosted");
        let origin = served.url();
        let _ = public_origin.set(Origin::parse(&origin).expect("origin"));

        let raw_sess = session_token.to_owned();
        runtime.block_on(async {
            auth.bootstrap().await.expect("bootstrap");
            let now = Timestamp::now();
            store
                .auth_write(move |db| {
                    AuthStore::complete_oauth_login(
                        db,
                        OAuthLogin {
                            session_id: "sess-alice",
                            raw_session_token: &raw_sess,
                            new_user_id: "usr-alice",
                            login: "alice",
                            email: Some("alice@example.com"),
                            display_name: Some("Alice"),
                            user_agent: None,
                            now,
                            expires_at: plus_seconds(now, 3600),
                        },
                    )?;
                    Ok::<_, AuthError>(())
                })
                .await
                .expect("seed alice session");

            let author =
                Author::new(&serde_json::to_string(&Actor::human(Some("alice"))).expect("actor"))
                    .expect("author");
            let mut call = Call::new(author, "project.create");
            call.reason = Some("seed project".into());
            let workflow = quadratique_server::store::Workflow {
                statuses: vec![
                    quadratique_server::store::WorkflowStatus {
                        key: "todo".into(),
                        name: "To Do".into(),
                        category: "unstarted".into(),
                    },
                    quadratique_server::store::WorkflowStatus {
                        key: "in-progress".into(),
                        name: "In Progress".into(),
                        category: "started".into(),
                    },
                    quadratique_server::store::WorkflowStatus {
                        key: "in-review".into(),
                        name: "In Review".into(),
                        category: "started".into(),
                    },
                    quadratique_server::store::WorkflowStatus {
                        key: "merged".into(),
                        name: "Merged".into(),
                        category: "completed".into(),
                    },
                ],
                moves: serde_json::json!({
                    "claim": "in-progress",
                    "review": "in-review",
                    "merge": "merged",
                    "release": "todo"
                })
                .to_string(),
            };
            store
                .write(call, move |tx| {
                    tx.create_project(&quadratique_server::store::Project {
                        key: "DEM".into(),
                        name: "Demo".into(),
                        remote: Some("https://github.com/Org/Demo".into()),
                        default_branch: "main".into(),
                        extra: "{}".into(),
                        workflow,
                        ..quadratique_server::store::Project::default()
                    })?;
                    Ok::<_, quadratique_server::store::StoreError>(())
                })
                .await
                .expect("seed project");
        });

        Self {
            _runtime: runtime,
            served,
            origin,
            store,
            _folder: folder,
        }
    }

    fn http_post(&self, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
        self._runtime
            .block_on(raw_post(self.served.address, path, headers, body))
    }
}

async fn raw_post(
    address: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String) {
    let mut stream = TcpStream::connect(address).await.expect("connect");
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).await.expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read");
    let text = String::from_utf8_lossy(&raw);
    let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, resp_body.to_owned())
}

fn project_bound_since_from_jsonl(jsonl: &str, project_key: &str) -> i64 {
    let state_line = jsonl.lines().nth(1).expect("state line in JSONL export");
    let state: Value = serde_json::from_str(state_line).expect("state JSON");
    state["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .find(|p| p["key"] == project_key)
        .and_then(|p| p["bound_since"].as_i64())
        .expect("project bound_since present")
}

fn hosted_bound_since(hosted: &HostedHarness, project_key: &str) -> i64 {
    let mut buf = Vec::new();
    export_store(&hosted._folder.path().join("workspace.sqlite"), &mut buf)
        .expect("export hosted store");
    let jsonl = String::from_utf8(buf).expect("utf8 bundle");
    project_bound_since_from_jsonl(&jsonl, project_key)
}

fn read_user_code_from_stderr(stderr: impl std::io::Read) -> String {
    let mut reader = std::io::BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read stderr");
        assert!(n > 0, "stderr closed before printing user code");
        if let Some((_, code)) = line.trim().rsplit_once("enter code: ") {
            return code.trim().to_owned();
        }
    }
}

fn spawn_login(
    home: &Home,
    xdg: &Path,
    cwd: &Path,
    url: &str,
    label: Option<&str>,
) -> std::process::Child {
    let mut args = vec!["--json", "login", "--url", url, "--no-open"];
    if let Some(label) = label {
        args.extend(["--label", label]);
    }
    std::process::Command::new(crate::support::BINARY)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", xdg)
        .env("USER", "alice")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn login")
}

fn approve_device_code(
    hosted: &HostedHarness,
    session_token: &str,
    user_code: &str,
    approve: bool,
) {
    let cookie = format!("quadratique_session={session_token}");
    let body = json!({ "userCode": user_code, "approve": approve }).to_string();
    let (status, resp_body) = hosted.http_post(
        "/auth/device/approve",
        &[("Cookie", &cookie), ("Origin", &hosted.origin)],
        &body,
    );
    assert_eq!(status, 200, "{resp_body}");
}

fn login_hosted(
    hosted: &HostedHarness,
    session_token: &str,
    xdg: &Path,
    cwd: &Path,
    label: Option<&str>,
) -> Value {
    let home = Home::new();
    let mut child = spawn_login(&home, xdg, cwd, &hosted.origin, label);
    let user_code = read_user_code_from_stderr(child.stderr.take().expect("stderr"));
    let cookie = format!("quadratique_session={session_token}");
    let body = json!({ "userCode": user_code, "approve": true }).to_string();

    let (unauth_status, _) = hosted.http_post("/auth/device/approve", &[], &body);
    assert_eq!(unauth_status, 401);

    let (csrf_status, _) = hosted.http_post(
        "/auth/device/approve",
        &[("Cookie", &cookie), ("Origin", "https://evil.example")],
        &body,
    );
    assert_eq!(csrf_status, 403);

    approve_device_code(hosted, session_token, &user_code, true);

    let output = child.wait_with_output().expect("wait login");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr_tail = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "login failed: stdout={stdout} stderr={stderr_tail}"
    );
    assert!(
        !stdout.contains("qdt_") && !stderr_tail.contains("qdt_"),
        "login leaked raw token: stdout={stdout} stderr={stderr_tail}"
    );
    serde_json::from_str(&stdout).expect("json output")
}

fn login_token_file(home: &Home, xdg: &Path, cwd: &Path, url: &str, token_file: &Path) -> Run {
    home.quadratique(cwd)
        .without_env("QUADRATIQUE_HOME")
        .env("XDG_CONFIG_HOME", &xdg.display().to_string())
        .env("USER", "alice")
        .args([
            "--json",
            "login",
            "--url",
            url,
            "--token-file",
            &token_file.display().to_string(),
        ])
        .run()
}

#[test]
fn device_code_login_permissions_auto_routing_mcp_and_head_tip() {
    let sess_token = "sess_raw_alice_secret";
    let hosted = HostedHarness::start(sess_token);
    let xdg = outside();
    let elsewhere = outside();

    let login_json = login_hosted(
        &hosted,
        sess_token,
        xdg.path(),
        elsewhere.path(),
        Some("laptop"),
    );
    assert_eq!(login_json["url"], hosted.origin);
    assert_eq!(login_json["user"], "alice");
    assert_eq!(login_json["tokenLabel"], "laptop");
    assert_eq!(
        login_json["remotes"],
        json!(["https://github.com/Org/Demo"])
    );

    let config_dir = xdg.path().join("quadratique");
    let machine_file = config_dir.join("machine-id");
    let workspaces_file = config_dir.join("workspaces.json");
    assert_eq!(
        std::fs::metadata(&config_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(&machine_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(&workspaces_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let machine_id = std::fs::read_to_string(&machine_file)
        .unwrap()
        .trim()
        .to_owned();
    assert!(machine_id.starts_with("mach_"));

    let repo = Repository::new();
    let c_main = git_stdout(&repo.root, &["rev-parse", "HEAD"]);
    git(
        &repo.root,
        &[
            "config",
            "url.git@GitHub.com:.insteadOf",
            "https://alias.example/",
        ],
    );
    git(
        &repo.root,
        &[
            "remote",
            "add",
            "origin",
            "https://alias.example/Org/Demo.git",
        ],
    );

    let wt_feat = repo.worktree("feat");
    git(
        &wt_feat,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            "feature work",
        ],
    );
    let c_feat = git_stdout(&wt_feat, &["rev-parse", "HEAD"]);
    assert_ne!(c_main, c_feat);

    let blocked_home = elsewhere.path().join("not-a-dir");
    std::fs::write(&blocked_home, "blocked").unwrap();
    let dummy_home = Home::new();

    let created = dummy_home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args(["create", "--title", "Hosted Issue", "--acceptance", "Done"])
        .run()
        .ok();
    let dem1 = created["issue"]["id"].as_str().unwrap().to_owned();
    assert_eq!(dem1, "DEM-1");
    assert_eq!(
        std::fs::read_to_string(&machine_file).unwrap().trim(),
        machine_id,
        "machine-id stayed stable across invocations"
    );
    assert!(
        git_stdout(&repo.root, &["status", "--porcelain"]).is_empty(),
        "no files written into git repository"
    );
    assert!(dummy_home.servers().is_empty());

    let mut mcp = McpClient::start(
        dummy_home
            .quadratique(&repo.root)
            .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
            .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
            .args(["mcp"])
            .spawn_interactive(),
    );
    let ready = mcp.tool("issue.ready", json!({}));
    assert_eq!(ready["items"][0]["id"], dem1);
    let refused_start = mcp.refusal("server.start", json!({}));
    assert!(
        refused_start.contains("hosted workspace"),
        "{refused_start}"
    );
    assert!(dummy_home.servers().is_empty());
    let claimed = mcp.tool(
        "issue.claim",
        json!({
            "issue": dem1,
            "worktree": wt_feat.display().to_string(),
        }),
    );
    assert_eq!(claimed["issue"]["claim"]["machine"], machine_id);
    assert_eq!(claimed["issue"]["claim"]["branch"], "feat");
    assert_eq!(mcp.finish().code, 0);

    let claims = hosted._runtime.block_on(async {
        hosted
            .store
            .read(AsOf::Now, |view| {
                view.claimed_work("DEM", "https://github.com/Org/Demo")
            })
            .await
            .unwrap()
    });
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].issue, "DEM-1");
    assert_eq!(claims[0].branch, "feat");
    assert_eq!(claims[0].tip_at_start, c_feat);
    assert!(dummy_home.servers().is_empty());

    let dem2 = dummy_home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args(["create", "--title", "CLI Issue", "--acceptance", "Done"])
        .run()
        .ok()["issue"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    git(
        &wt_feat,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            "feature work 2",
        ],
    );
    let c_feat2 = git_stdout(&wt_feat, &["rev-parse", "HEAD"]);
    dummy_home
        .quadratique(&wt_feat)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args(["claim", "--issue", &dem2])
        .run()
        .ok();
    let claims2 = hosted._runtime.block_on(async {
        hosted
            .store
            .read(AsOf::Now, |view| {
                view.claimed_work("DEM", "https://github.com/Org/Demo")
            })
            .await
            .unwrap()
    });
    let claim2 = claims2
        .iter()
        .find(|c| c.issue == dem2)
        .expect("dem2 claim");
    assert_eq!(claim2.tip_at_start, c_feat2);

    let bound_before = hosted_bound_since(&hosted, "DEM");
    dummy_home
        .quadratique(&wt_feat)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args(["release", "--issue", &dem1])
        .run()
        .ok();
    dummy_home
        .quadratique(&wt_feat)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args(["release", "--issue", &dem2])
        .run()
        .ok();
    let rebound = dummy_home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args([
            "project",
            "rebind",
            "--project",
            "DEM",
            "--remote",
            "https://github.com/Org/DemoMoved.git",
        ])
        .run()
        .ok();
    assert_eq!(rebound["remote"], "https://github.com/Org/DemoMoved");
    assert!(rebound["repository"].is_null());
    let bound_after = hosted_bound_since(&hosted, "DEM");
    assert_eq!(bound_before, bound_after);
    let cached_text = std::fs::read_to_string(&workspaces_file).unwrap();
    assert!(cached_text.contains("https://github.com/Org/DemoMoved"));

    let no_remote_rebind = dummy_home
        .quadratique(elsewhere.path())
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args(["project", "rebind", "--project", "DEM"])
        .run();
    assert_ne!(no_remote_rebind.code, 0);

    let new_remote_repo = Repository::new();
    git(
        &new_remote_repo.root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/Org/SecondProject.git",
        ],
    );
    let created_second = dummy_home
        .quadratique(&new_remote_repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args(["project", "create", "--key", "SEC", "--name", "Second"])
        .run()
        .ok();
    assert!(created_second["repository"].is_null());
    let auto_second = dummy_home
        .quadratique(&new_remote_repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args(["project", "list"])
        .run()
        .ok();
    assert!(
        auto_second["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["key"] == "SEC")
    );

    let local_home = Home::started();
    let local_repo = Repository::new();
    let local_project = local_home
        .quadratique(&local_repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .args(["project", "create", "--key", "LOC", "--name", "Local"])
        .run()
        .ok();
    assert_eq!(local_project["key"], "LOC");

    let mut deny_child = spawn_login(
        &dummy_home,
        xdg.path(),
        elsewhere.path(),
        &hosted.origin,
        None,
    );
    let deny_code = read_user_code_from_stderr(deny_child.stderr.take().unwrap());
    approve_device_code(&hosted, sess_token, &deny_code, false);
    let deny_out = deny_child.wait_with_output().unwrap();
    assert!(!deny_out.status.success());

    let tok_file = elsewhere.path().join("alice.tok");
    let created_tok = dummy_home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args([
            "token",
            "create",
            "--label",
            "manual",
            "--file",
            &tok_file.display().to_string(),
        ])
        .run()
        .ok();
    assert_eq!(created_tok["label"], "manual");
    let raw_tok = std::fs::read_to_string(&tok_file).unwrap();
    let tf_out = login_token_file(
        &dummy_home,
        xdg.path(),
        elsewhere.path(),
        &hosted.origin,
        &tok_file,
    );
    assert_eq!(tf_out.code, 0, "{} {}", tf_out.stdout, tf_out.stderr);
    assert!(!tf_out.stdout.contains(raw_tok.trim()) && !tf_out.stderr.contains(raw_tok.trim()));

    let hosted2 = HostedHarness::start("sess_raw_alice_secret_2");
    hosted2._runtime.block_on(async {
        let now = jiff::Timestamp::now();
        hosted2
            .store
            .auth_write(move |db| {
                AuthStore::create_token(
                    db,
                    "tok-2",
                    Some("usr-alice"),
                    "tok2",
                    "qdt_second_workspace_tok",
                    now,
                    None,
                )
            })
            .await
            .unwrap();
    });
    let tok2_file = elsewhere.path().join("second.tok");
    std::fs::write(&tok2_file, "qdt_second_workspace_tok\n").unwrap();
    login_token_file(
        &dummy_home,
        xdg.path(),
        elsewhere.path(),
        &hosted2.origin,
        &tok2_file,
    )
    .ok();
    dummy_home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted2.origin)
        .args([
            "project",
            "rebind",
            "--project",
            "DEM",
            "--remote",
            "https://github.com/Org/DemoMoved.git",
        ])
        .run()
        .ok();
    git(
        &repo.root,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/Org/DemoMoved.git",
        ],
    );
    let ambiguous = dummy_home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .args(["project", "list"])
        .run();
    assert_ne!(ambiguous.code, 0, "ambiguous remote must fail closed");
    assert!(
        ambiguous.stderr.contains(&hosted.origin) && ambiguous.stderr.contains(&hosted2.origin),
        "{}",
        ambiguous.stderr
    );
    let disambiguated = dummy_home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_HOME", &blocked_home.display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args(["project", "list"])
        .run()
        .ok();
    assert_eq!(disambiguated["items"][0]["key"], "DEM");
}

#[test]
fn solo_cli_project_rebind_preserves_bound_since_and_sets_canonical_remote() {
    let home = Home::started();
    let xdg = outside();
    let repo = Repository::new();

    home.quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .args(["project", "create", "--key", "SOLO", "--name", "Solo"])
        .run()
        .ok();

    git(
        &repo.root,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:Hebilicious/solo-demo.git",
        ],
    );
    let rebound = home
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .args([
            "project",
            "rebind",
            "--project",
            "SOLO",
            "--reason",
            "add remote",
        ])
        .run()
        .ok();
    assert_eq!(
        rebound["remote"],
        "https://github.com/Hebilicious/solo-demo"
    );

    let exported1 = home
        .quadratique(&repo.root)
        .args(["store", "export", "--output", "-"])
        .run();
    assert_eq!(exported1.code, 0, "{}", exported1.stderr);
    let bound_first = project_bound_since_from_jsonl(&exported1.stdout, "SOLO");

    let repo_moved = Repository::new();
    git(
        &repo_moved.root,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.com/team/sub/repo.git",
        ],
    );
    let rebound2 = home
        .quadratique(&repo_moved.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .args(["project", "rebind", "--project", "SOLO"])
        .run()
        .ok();
    assert_eq!(rebound2["remote"], "https://gitlab.com/team/sub/repo");
    let exported2 = home
        .quadratique(&repo_moved.root)
        .args(["store", "export", "--output", "-"])
        .run();
    assert_eq!(exported2.code, 0, "{}", exported2.stderr);
    let bound_second = project_bound_since_from_jsonl(&exported2.stdout, "SOLO");
    assert_eq!(bound_first, bound_second);
}

#[test]
fn remote_store_import_verify_and_export_round_trip_through_cli() {
    let local = Home::started();
    let seed_dir = outside();
    local
        .quadratique(seed_dir.path())
        .args(["project", "create", "--key", "MIG", "--name", "Migrated"])
        .run()
        .ok();
    local
        .quadratique(seed_dir.path())
        .args([
            "issue",
            "create",
            "--project",
            "MIG",
            "--title",
            "Moved to CF",
            "--acceptance",
            "verified remotely",
        ])
        .run()
        .ok();
    local
        .quadratique(seed_dir.path())
        .args(["server", "stop"])
        .run()
        .ok();
    let bundle_file = seed_dir.path().join("seed.jsonl");
    local
        .quadratique(seed_dir.path())
        .args(["store", "export", &bundle_file.display().to_string()])
        .run()
        .ok();

    let hosted = HostedHarness::start("sess-alice-remote-store");
    let xdg = outside();
    let repo = Repository::new();
    let bootstrap_secret = "bootstrap-cli-remote-store-secret";
    let token_file = outside();
    let tok_path = token_file.path().join("tok");
    std::fs::write(&tok_path, bootstrap_secret).expect("write token");
    let now = Timestamp::now();
    hosted._runtime.block_on(async {
        hosted
            .store
            .auth_write(move |db| {
                quadratique_server::auth::store::AuthStore::sync_bootstrap_token(
                    db,
                    Some(bootstrap_secret),
                    now,
                )
            })
            .await
            .expect("seed bootstrap token");
    });

    let login = local
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .args([
            "login",
            "--url",
            &hosted.origin,
            "--token-file",
            &tok_path.display().to_string(),
        ])
        .run()
        .ok();
    assert_eq!(login["url"], hosted.origin);

    let non_forced = local
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args(["store", "import", &bundle_file.display().to_string()])
        .run();
    assert_ne!(non_forced.code, 0, "{non_forced:?}");
    assert!(
        non_forced.stderr.contains("--force"),
        "expected --force hint: {non_forced:?}"
    );

    let imported = local
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args([
            "store",
            "import",
            "--force",
            &bundle_file.display().to_string(),
        ])
        .run()
        .ok();
    assert_eq!(imported["workspace"], hosted.origin);
    assert_eq!(imported["eventCount"], 2);
    assert_eq!(imported["issueCount"], 1);

    let verified = local
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args(["store", "verify"])
        .run()
        .ok();
    assert_eq!(verified["workspace"], hosted.origin);
    assert_eq!(verified["fullReplayVerified"], true);
    assert_eq!(verified["eventCount"], 2);

    let listed = local
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args(["issue", "list", "--where", "project=MIG"])
        .run()
        .ok();
    assert_eq!(listed["items"][0]["title"], "Moved to CF");

    let exported_path = seed_dir.path().join("remote-out.jsonl");
    let exported = local
        .quadratique(&repo.root)
        .env("XDG_CONFIG_HOME", &xdg.path().display().to_string())
        .env("QUADRATIQUE_WORKSPACE", &hosted.origin)
        .args(["store", "export", &exported_path.display().to_string()])
        .run()
        .ok();
    assert_eq!(exported["workspace"], hosted.origin);
    assert_eq!(exported["eventCount"], 2);
    assert_eq!(exported["issueCount"], 1);
    let raw_out = std::fs::read_to_string(&exported_path).expect("read remote export");
    assert_eq!(raw_out.lines().count(), 4);
}
