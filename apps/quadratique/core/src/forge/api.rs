use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use futures::future::BoxFuture;
use http::Method;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

use super::crypto::sign_github_app_jwt;
use super::{ForgeCommit, ForgeError};
use crate::auth::oauth::percent_encode_component;
use crate::auth::plus_seconds;
use crate::git::checks::{
    Check, CheckRuns, CheckSuites, CombinedStatus, Found, State, branch_suite_ids, checks_from,
    parse_github_json,
};
use crate::git::remote::{CanonicalRemote, ForgeKind};
use crate::git::workflows::may_trigger_on_push;

const MAX_COMMIT_PAGES: usize = 20;
const MAX_CHECK_PAGES: usize = 10;
const MAX_TREE_CACHE: usize = 1024;
const GITHUB_API_VERSION: &str = "2022-11-28";

#[derive(Clone, Debug)]
pub struct ForgeHttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ForgeHttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

pub trait ForgeHttpClient: Send + Sync {
    fn send<'a>(
        &'a self,
        request: ForgeHttpRequest,
    ) -> BoxFuture<'a, Result<ForgeHttpResponse, String>>;
}

#[derive(Clone)]
pub enum ForgeAuth {
    GitHubApp {
        app_id: String,
        installation_id: String,
        private_key_pem: String,
    },
    Bearer(String),
}

impl std::fmt::Debug for ForgeAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ForgeAuth::GitHubApp {
                app_id,
                installation_id,
                ..
            } => f
                .debug_struct("GitHubApp")
                .field("app_id", app_id)
                .field("installation_id", installation_id)
                .field("private_key_pem", &"[REDACTED]")
                .finish(),
            ForgeAuth::Bearer(_) => f.debug_tuple("Bearer").field(&"[REDACTED]").finish(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ForgeHostConfig {
    pub forge: ForgeKind,
    pub api_base: String,
    pub auth: ForgeAuth,
}

#[derive(Clone, Debug, Default)]
pub struct ForgeCredentials {
    hosts: BTreeMap<String, ForgeHostConfig>,
}

impl ForgeCredentials {
    pub fn default_github_api_base(host: &str) -> String {
        let lower = host.to_ascii_lowercase();
        if lower == "github.com" {
            "https://api.github.com".to_owned()
        } else {
            format!("https://{lower}/api/v3")
        }
    }

    pub fn with_host(mut self, host: impl Into<String>, config: ForgeHostConfig) -> Self {
        self.hosts.insert(host.into().to_ascii_lowercase(), config);
        self
    }

    pub fn with_github_app(
        self,
        host: &str,
        app_id: impl Into<String>,
        installation_id: impl Into<String>,
        private_key_pem: impl Into<String>,
    ) -> Self {
        let lower = host.to_ascii_lowercase();
        let api_base = Self::default_github_api_base(&lower);
        self.with_host(
            lower,
            ForgeHostConfig {
                forge: ForgeKind::GitHub,
                api_base,
                auth: ForgeAuth::GitHubApp {
                    app_id: app_id.into(),
                    installation_id: installation_id.into(),
                    private_key_pem: private_key_pem.into(),
                },
            },
        )
    }

    pub fn with_token(
        self,
        host: &str,
        forge: ForgeKind,
        api_base: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        self.with_host(
            host.to_ascii_lowercase(),
            ForgeHostConfig {
                forge,
                api_base: api_base.into().trim_end_matches('/').to_owned(),
                auth: ForgeAuth::Bearer(token.into()),
            },
        )
    }

    pub fn get(&self, host: &str) -> Option<&ForgeHostConfig> {
        self.hosts.get(&host.to_ascii_lowercase())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AncestorCheck {
    pub found: bool,
    pub is_ancestor: bool,
    pub ancestor_sha: Option<String>,
}

#[derive(Clone)]
struct CachedToken {
    token: String,
    refresh_at: Timestamp,
}

pub struct ForgeApi {
    http: Arc<dyn ForgeHttpClient>,
    credentials: ForgeCredentials,
    github_tokens: Mutex<HashMap<String, CachedToken>>,
}

impl ForgeApi {
    pub fn new(http: Arc<dyn ForgeHttpClient>, credentials: ForgeCredentials) -> Self {
        Self {
            http,
            credentials,
            github_tokens: Mutex::new(HashMap::new()),
        }
    }

    fn host_config(&self, remote: &CanonicalRemote) -> Result<&ForgeHostConfig, ForgeError> {
        self.credentials
            .get(&remote.host)
            .ok_or_else(|| ForgeError::Unconfigured {
                host: remote.host.clone(),
            })
    }

    async fn bearer_for(&self, host: &str, cfg: &ForgeHostConfig) -> Result<String, ForgeError> {
        match &cfg.auth {
            ForgeAuth::Bearer(token) => Ok(token.clone()),
            ForgeAuth::GitHubApp {
                app_id,
                installation_id,
                private_key_pem,
            } => {
                let now = Timestamp::now();
                if let Ok(guard) = self.github_tokens.lock()
                    && let Some(cached) = guard.get(host)
                    && now < cached.refresh_at
                {
                    return Ok(cached.token.clone());
                }
                let jwt = sign_github_app_jwt(app_id, private_key_pem, now)?;
                let url = format!(
                    "{}/app/installations/{installation_id}/access_tokens",
                    cfg.api_base
                );
                let resp = self
                    .http
                    .send(ForgeHttpRequest {
                        method: Method::POST,
                        url: url.clone(),
                        headers: github_headers(&jwt),
                        body: Some("{}".into()),
                    })
                    .await
                    .map_err(ForgeError::Transport)?;
                if !(200..300).contains(&resp.status) {
                    return Err(http_status_err(&url, &resp));
                }
                let parsed: Value = parse_json(&resp.body)?;
                let token = parsed["token"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| ForgeError::InvalidResponse("missing token".into()))?
                    .to_owned();
                let exp = parsed["expires_at"]
                    .as_str()
                    .and_then(|s| s.parse::<Timestamp>().ok())
                    .unwrap_or_else(|| plus_seconds(now, 3600));
                let refresh_at = plus_seconds(exp, -300);
                if let Ok(mut guard) = self.github_tokens.lock() {
                    guard.insert(
                        host.to_owned(),
                        CachedToken {
                            token: token.clone(),
                            refresh_at,
                        },
                    );
                }
                Ok(token)
            }
        }
    }

    async fn get(
        &self,
        remote: &CanonicalRemote,
        url: &str,
    ) -> Result<ForgeHttpResponse, ForgeError> {
        let cfg = self.host_config(remote)?;
        let resp = self.get_once(remote, cfg, url).await?;
        if resp.status == 401 && matches!(cfg.auth, ForgeAuth::GitHubApp { .. }) {
            if let Ok(mut guard) = self.github_tokens.lock() {
                guard.remove(&remote.host);
            }
            return self.get_once(remote, cfg, url).await;
        }
        Ok(resp)
    }

    async fn get_once(
        &self,
        remote: &CanonicalRemote,
        cfg: &ForgeHostConfig,
        url: &str,
    ) -> Result<ForgeHttpResponse, ForgeError> {
        let token = self.bearer_for(&remote.host, cfg).await?;
        let headers = match cfg.forge {
            ForgeKind::GitHub => github_headers(&token),
            ForgeKind::GitLab => vec![
                ("user-agent".into(), "quadratique".into()),
                ("private-token".into(), token),
                ("accept".into(), "application/json".into()),
            ],
            ForgeKind::Forgejo => vec![
                ("user-agent".into(), "quadratique".into()),
                ("authorization".into(), format!("token {token}")),
                ("accept".into(), "application/json".into()),
            ],
            ForgeKind::Bitbucket => vec![
                ("user-agent".into(), "quadratique".into()),
                ("authorization".into(), format!("Bearer {token}")),
                ("accept".into(), "application/json".into()),
            ],
        };
        self.http
            .send(ForgeHttpRequest {
                method: Method::GET,
                url: url.to_owned(),
                headers,
                body: None,
            })
            .await
            .map_err(ForgeError::Transport)
    }

    async fn get_ok(
        &self,
        remote: &CanonicalRemote,
        url: &str,
    ) -> Result<Option<ForgeHttpResponse>, ForgeError> {
        let resp = self.get(remote, url).await?;
        if matches!(resp.status, 404 | 422) {
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err(http_status_err(url, &resp));
        }
        Ok(Some(resp))
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        remote: &CanonicalRemote,
        url: &str,
    ) -> Result<Option<T>, ForgeError> {
        let Some(resp) = self.get_ok(remote, url).await? else {
            return Ok(None);
        };
        parse_json(&resp.body).map(Some)
    }

    pub async fn default_branch_head(
        &self,
        remote: &CanonicalRemote,
        branch: &str,
    ) -> Result<Option<String>, ForgeError> {
        let cfg = self.host_config(remote)?;
        let enc_branch = percent_encode_component(branch);
        let url = match cfg.forge {
            ForgeKind::GitHub => repo_url(cfg, remote, &format!("commits/{enc_branch}")),
            ForgeKind::GitLab => {
                repo_url(cfg, remote, &format!("repository/branches/{enc_branch}"))
            }
            ForgeKind::Forgejo => repo_url(cfg, remote, &format!("branches/{enc_branch}")),
            ForgeKind::Bitbucket => repo_url(cfg, remote, &format!("refs/branches/{enc_branch}")),
        };
        let Some(json) = self.get_json::<Value>(remote, &url).await? else {
            return Ok(None);
        };
        let sha = match cfg.forge {
            ForgeKind::GitHub => json["sha"].as_str(),
            ForgeKind::GitLab | ForgeKind::Forgejo => json["commit"]["id"].as_str(),
            ForgeKind::Bitbucket => json["target"]["hash"].as_str(),
        };
        Ok(sha.map(|s| s.to_ascii_lowercase()))
    }

    pub async fn is_ancestor(
        &self,
        remote: &CanonicalRemote,
        ancestor: &str,
        descendant: &str,
    ) -> Result<AncestorCheck, ForgeError> {
        let cfg = self.host_config(remote)?;
        let enc_anc = percent_encode_component(ancestor);
        let enc_desc = percent_encode_component(descendant);
        let url = match cfg.forge {
            ForgeKind::GitHub => repo_url(
                cfg,
                remote,
                &format!("compare/{enc_anc}...{enc_desc}?per_page=1"),
            ),
            ForgeKind::GitLab => repo_url(
                cfg,
                remote,
                &format!("repository/compare?from={enc_desc}&to={enc_anc}&straight=true"),
            ),
            ForgeKind::Forgejo => repo_url(cfg, remote, &format!("compare/{enc_desc}...{enc_anc}")),
            ForgeKind::Bitbucket => repo_url(
                cfg,
                remote,
                &format!("commits/?include={enc_anc}&exclude={enc_desc}&pagelen=1"),
            ),
        };
        let Some(json) = self.get_json::<Value>(remote, &url).await? else {
            return Ok(AncestorCheck {
                found: false,
                is_ancestor: false,
                ancestor_sha: None,
            });
        };
        let same = ancestor.eq_ignore_ascii_case(descendant);
        match cfg.forge {
            ForgeKind::GitHub => Ok(AncestorCheck {
                found: true,
                is_ancestor: matches!(
                    json["status"].as_str().unwrap_or_default(),
                    "identical" | "ahead"
                ),
                ancestor_sha: json["base_commit"]["sha"]
                    .as_str()
                    .map(|s| s.to_ascii_lowercase()),
            }),
            ForgeKind::GitLab => {
                let commits = json["commits"]
                    .as_array()
                    .ok_or_else(|| ForgeError::InvalidResponse("missing compare commits".into()))?;
                Ok(AncestorCheck {
                    found: true,
                    is_ancestor: same || commits.is_empty(),
                    ancestor_sha: json["commit"]["id"]
                        .as_str()
                        .map(|s| s.to_ascii_lowercase()),
                })
            }
            ForgeKind::Forgejo => {
                let commits = json["commits"].as_array().map(Vec::len).unwrap_or(0);
                let total = json["total_commits"].as_u64().unwrap_or(commits as u64);
                Ok(AncestorCheck {
                    found: true,
                    is_ancestor: same || (total == 0 && commits == 0),
                    ancestor_sha: None,
                })
            }
            ForgeKind::Bitbucket => {
                let values = json["values"]
                    .as_array()
                    .ok_or_else(|| ForgeError::InvalidResponse("missing commits values".into()))?;
                Ok(AncestorCheck {
                    found: true,
                    is_ancestor: same || values.is_empty(),
                    ancestor_sha: None,
                })
            }
        }
    }

    pub async fn commits_between(
        &self,
        remote: &CanonicalRemote,
        old_sha: &str,
        new_sha: &str,
    ) -> Result<Vec<ForgeCommit>, ForgeError> {
        if old_sha.eq_ignore_ascii_case(new_sha) {
            return Ok(Vec::new());
        }
        let cfg = self.host_config(remote)?;
        if cfg.forge == ForgeKind::GitHub {
            let compare_url = repo_url(
                cfg,
                remote,
                &format!(
                    "compare/{}...{}?per_page=100",
                    percent_encode_component(old_sha),
                    percent_encode_component(new_sha),
                ),
            );
            if let Some(json) = self.get_json::<Value>(remote, &compare_url).await? {
                let total = json["total_commits"].as_u64().unwrap_or(0) as usize;
                let commits = parse_github_commits_array(&json["commits"]);
                if total <= commits.len() {
                    return Ok(commits);
                }
            }
        }
        self.paginate_commits_to(remote, cfg, old_sha, new_sha)
            .await
    }

    async fn paginate_commits_to(
        &self,
        remote: &CanonicalRemote,
        cfg: &ForgeHostConfig,
        old_sha: &str,
        new_sha: &str,
    ) -> Result<Vec<ForgeCommit>, ForgeError> {
        let mut collected = Vec::new();
        let mut next_bitbucket: Option<String> = None;
        let enc_new = percent_encode_component(new_sha);
        for page in 1..=MAX_COMMIT_PAGES {
            let url = match cfg.forge {
                ForgeKind::GitHub => repo_url(
                    cfg,
                    remote,
                    &format!("commits?sha={enc_new}&per_page=100&page={page}"),
                ),
                ForgeKind::GitLab => repo_url(
                    cfg,
                    remote,
                    &format!("repository/commits?ref_name={enc_new}&per_page=100&page={page}"),
                ),
                ForgeKind::Forgejo => repo_url(
                    cfg,
                    remote,
                    &format!("commits?sha={enc_new}&limit=100&page={page}"),
                ),
                ForgeKind::Bitbucket => match next_bitbucket.take() {
                    Some(u) => u,
                    None if page == 1 => {
                        repo_url(cfg, remote, &format!("commits/{enc_new}?pagelen=100"))
                    }
                    None => break,
                },
            };
            let Some(json) = self.get_json::<Value>(remote, &url).await? else {
                break;
            };
            let items = match cfg.forge {
                ForgeKind::GitHub | ForgeKind::Forgejo => parse_github_commits_array(&json),
                ForgeKind::GitLab => parse_flat_commits(&json, "id"),
                ForgeKind::Bitbucket => {
                    next_bitbucket = match json["next"].as_str().filter(|s| !s.is_empty()) {
                        Some(next) => {
                            if !url_matches_api_base(next, &cfg.api_base) {
                                return Err(ForgeError::InvalidResponse(
                                    "off-origin pagination link".into(),
                                ));
                            }
                            Some(next.to_owned())
                        }
                        None => None,
                    };
                    parse_flat_commits(&json["values"], "hash")
                }
            };
            if items.is_empty() {
                break;
            }
            let page_len = items.len();
            let mut hit_old = false;
            for item in items {
                if item.sha.eq_ignore_ascii_case(old_sha) {
                    hit_old = true;
                    break;
                }
                collected.push(item);
            }
            if hit_old || (cfg.forge == ForgeKind::Bitbucket && next_bitbucket.is_none()) {
                break;
            }
            if page == MAX_COMMIT_PAGES
                && ((cfg.forge == ForgeKind::Bitbucket && next_bitbucket.is_some())
                    || (cfg.forge != ForgeKind::Bitbucket && page_len >= 100))
            {
                return Err(ForgeError::InvalidResponse(
                    "commit history gap exceeded pagination limit".into(),
                ));
            }
        }
        collected.reverse();
        Ok(collected)
    }

    pub async fn commit_checks(
        &self,
        remote: &CanonicalRemote,
        commit_sha: &str,
        default_branch: &str,
    ) -> Result<Found, ForgeError> {
        let cfg = self.host_config(remote)?;
        match cfg.forge {
            ForgeKind::GitHub => {
                let Some(suites) = self
                    .get_paginated::<CheckSuites>(
                        remote,
                        &format!(
                            "{}/repos/{}/commits/{}/check-suites?per_page=100",
                            cfg.api_base, remote.path, commit_sha
                        ),
                        &cfg.api_base,
                        "check suites",
                    )
                    .await?
                else {
                    return Ok(Found::Unknown);
                };
                let suite_ids = branch_suite_ids(suites, default_branch);
                let runs = if suite_ids.is_empty() {
                    Vec::new()
                } else {
                    let Some(runs) = self
                        .get_paginated::<CheckRuns>(
                            remote,
                            &format!(
                                "{}/repos/{}/commits/{}/check-runs?per_page=100",
                                cfg.api_base, remote.path, commit_sha
                            ),
                            &cfg.api_base,
                            "check runs",
                        )
                        .await?
                    else {
                        return Ok(Found::Unknown);
                    };
                    runs
                };
                let Some(statuses) = self
                    .get_paginated::<CombinedStatus>(
                        remote,
                        &format!(
                            "{}/repos/{}/commits/{}/status?per_page=100",
                            cfg.api_base, remote.path, commit_sha
                        ),
                        &cfg.api_base,
                        "commit statuses",
                    )
                    .await?
                else {
                    return Ok(Found::Unknown);
                };
                Ok(Found::Checks(checks_from(&suite_ids, runs, statuses)))
            }
            ForgeKind::GitLab => {
                let enc = percent_encode_component(&remote.path);
                let enc_branch = percent_encode_component(default_branch);
                let Some(statuses_resp) = self
                    .get_ok(
                        remote,
                        &format!(
                            "{}/projects/{enc}/repository/commits/{commit_sha}/statuses?per_page=100",
                            cfg.api_base
                        ),
                    )
                    .await?
                else {
                    return Ok(Found::Unknown);
                };
                let statuses: Vec<Value> = serde_json::from_str(&statuses_resp.body)
                    .map_err(|e| ForgeError::InvalidResponse(e.to_string()))?;
                let mut checks: Vec<Check> = statuses
                    .into_iter()
                    .map(|s| Check {
                        name: s["name"].as_str().unwrap_or("status").to_owned(),
                        state: parse_gitlab_state(s["status"].as_str().unwrap_or_default()),
                        url: s["target_url"]
                            .as_str()
                            .filter(|u| !u.is_empty())
                            .map(str::to_owned),
                        from_actions: false,
                    })
                    .collect();
                if let Some(pipe_resp) = self
                    .get_ok(
                        remote,
                        &format!(
                            "{}/projects/{enc}/pipelines?sha={commit_sha}&ref={enc_branch}&per_page=20",
                            cfg.api_base
                        ),
                    )
                    .await?
                {
                    let pipes: Vec<Value> = serde_json::from_str(&pipe_resp.body)
                        .map_err(|e| ForgeError::InvalidResponse(e.to_string()))?;
                    if let Some(latest) = pipes.into_iter().max_by_key(|p| p["id"].as_u64().unwrap_or(0)) {
                        checks.push(Check {
                            name: format!("pipeline-{}", latest["id"].as_u64().unwrap_or(0)),
                            state: parse_gitlab_state(latest["status"].as_str().unwrap_or_default()),
                            url: latest["web_url"]
                                .as_str()
                                .filter(|u| !u.is_empty())
                                .map(str::to_owned),
                            from_actions: false,
                        });
                    }
                }
                Ok(Found::Checks(checks))
            }
            ForgeKind::Forgejo => {
                let Some(resp) = self
                    .get_ok(
                        remote,
                        &format!(
                            "{}/repos/{}/commits/{commit_sha}/status?limit=100",
                            cfg.api_base, remote.path
                        ),
                    )
                    .await?
                else {
                    return Ok(Found::Unknown);
                };
                let status: CombinedStatus =
                    parse_github_json("commit statuses", resp.body.as_bytes())
                        .map_err(ForgeError::InvalidResponse)?;
                Ok(Found::Checks(
                    status.statuses.into_iter().map(Check::from).collect(),
                ))
            }
            ForgeKind::Bitbucket => {
                let Some(resp) = self
                    .get_ok(
                        remote,
                        &format!(
                            "{}/repositories/{}/commit/{commit_sha}/statuses?pagelen=100",
                            cfg.api_base, remote.path
                        ),
                    )
                    .await?
                else {
                    return Ok(Found::Unknown);
                };
                let json: Value = serde_json::from_str(&resp.body)
                    .map_err(|e| ForgeError::InvalidResponse(e.to_string()))?;
                let checks = json["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| Check {
                        name: s["name"]
                            .as_str()
                            .or_else(|| s["key"].as_str())
                            .unwrap_or("status")
                            .to_owned(),
                        state: match s["state"].as_str().unwrap_or_default() {
                            "SUCCESSFUL" => State::Passed,
                            "INPROGRESS" => State::Running,
                            _ => State::Failed,
                        },
                        url: s["url"]
                            .as_str()
                            .filter(|u| !u.is_empty())
                            .map(str::to_owned),
                        from_actions: false,
                    })
                    .collect();
                Ok(Found::Checks(checks))
            }
        }
    }

    pub async fn expects_actions(
        &self,
        remote: &CanonicalRemote,
        commit_sha: &str,
        tree_cache: &Mutex<HashMap<(String, String), bool>>,
    ) -> Result<bool, ForgeError> {
        let cfg = self.host_config(remote)?;
        if cfg.forge != ForgeKind::GitHub {
            return Ok(false);
        }
        let Some(commit_resp) = self
            .get_ok(
                remote,
                &format!(
                    "{}/repos/{}/git/commits/{commit_sha}",
                    cfg.api_base, remote.path
                ),
            )
            .await?
        else {
            return Ok(true);
        };
        let commit_json: Value = serde_json::from_str(&commit_resp.body)
            .map_err(|e| ForgeError::InvalidResponse(e.to_string()))?;
        let Some(root_tree_sha) = commit_json["tree"]["sha"].as_str() else {
            return Ok(true);
        };
        let root_key = format!("root:{root_tree_sha}");
        if let Some(cached) = cache_get(tree_cache, &remote.url, &root_key) {
            return Ok(cached);
        }

        let Some(root_tree) = self.git_tree(remote, &cfg.api_base, root_tree_sha).await? else {
            return Ok(true);
        };
        if root_tree.truncated {
            return Ok(true);
        }
        let Some(gh_dir) = find_tree_entry(&root_tree.tree, ".github", "tree") else {
            cache_insert(tree_cache, &remote.url, &root_key, false);
            return Ok(false);
        };
        let gh_key = format!("gh:{}", gh_dir.sha);
        if let Some(cached) = cache_get(tree_cache, &remote.url, &gh_key) {
            cache_insert(tree_cache, &remote.url, &root_key, cached);
            return Ok(cached);
        }
        let Some(gh_tree) = self.git_tree(remote, &cfg.api_base, &gh_dir.sha).await? else {
            return Ok(true);
        };
        if gh_tree.truncated {
            return Ok(true);
        }
        let Some(wf_dir) = find_tree_entry(&gh_tree.tree, "workflows", "tree") else {
            cache_insert(tree_cache, &remote.url, &gh_key, false);
            cache_insert(tree_cache, &remote.url, &root_key, false);
            return Ok(false);
        };
        let wf_key = format!("wf:{}", wf_dir.sha);
        if let Some(cached) = cache_get(tree_cache, &remote.url, &wf_key) {
            cache_insert(tree_cache, &remote.url, &gh_key, cached);
            cache_insert(tree_cache, &remote.url, &root_key, cached);
            return Ok(cached);
        }

        let Some(wf_tree) = self.git_tree(remote, &cfg.api_base, &wf_dir.sha).await? else {
            return Ok(true);
        };
        if wf_tree.truncated {
            return Ok(true);
        }

        let mut expects = false;
        for entry in wf_tree.tree {
            if entry.kind != "blob" || !is_yaml_filename(&entry.path) {
                continue;
            }
            let Some(blob_resp) = self
                .get_ok(
                    remote,
                    &format!(
                        "{}/repos/{}/git/blobs/{}",
                        cfg.api_base, remote.path, entry.sha
                    ),
                )
                .await?
            else {
                return Ok(true);
            };
            let blob: GitBlob = serde_json::from_str(&blob_resp.body)
                .map_err(|e| ForgeError::InvalidResponse(e.to_string()))?;
            let compact: String = blob
                .content
                .bytes()
                .filter(|b| !b.is_ascii_whitespace())
                .map(char::from)
                .collect();
            let decoded = match BASE64_STD.decode(compact.as_bytes()) {
                Ok(bytes) => bytes,
                Err(_) => return Ok(true),
            };
            if may_trigger_on_push(&decoded) {
                expects = true;
                break;
            }
        }
        cache_insert(tree_cache, &remote.url, &wf_key, expects);
        cache_insert(tree_cache, &remote.url, &gh_key, expects);
        cache_insert(tree_cache, &remote.url, &root_key, expects);
        Ok(expects)
    }

    async fn git_tree(
        &self,
        remote: &CanonicalRemote,
        api_base: &str,
        tree_sha: &str,
    ) -> Result<Option<GitTree>, ForgeError> {
        let Some(resp) = self
            .get_ok(
                remote,
                &format!("{api_base}/repos/{}/git/trees/{tree_sha}", remote.path),
            )
            .await?
        else {
            return Ok(None);
        };
        serde_json::from_str(&resp.body)
            .map(Some)
            .map_err(|e| ForgeError::InvalidResponse(e.to_string()))
    }

    async fn get_paginated<T: serde::de::DeserializeOwned>(
        &self,
        remote: &CanonicalRemote,
        first_url: &str,
        expected_prefix: &str,
        what: &str,
    ) -> Result<Option<Vec<T>>, ForgeError> {
        let mut pages = Vec::new();
        let mut next = Some(first_url.to_owned());
        for _ in 0..MAX_CHECK_PAGES {
            let Some(url) = next.take() else {
                break;
            };
            let Some(resp) = self.get_ok(remote, &url).await? else {
                return Ok(None);
            };
            match next_link_url(&resp.headers, expected_prefix) {
                LinkPage::None => next = None,
                LinkPage::Next(u) => next = Some(u),
                LinkPage::Invalid => return Ok(None),
            }
            pages.push(
                parse_github_json::<T>(what, resp.body.as_bytes())
                    .map_err(ForgeError::InvalidResponse)?,
            );
        }
        if next.is_some() {
            return Ok(None);
        }
        Ok(Some(pages))
    }
}

#[derive(Deserialize)]
struct GitTree {
    #[serde(default)]
    truncated: bool,
    tree: Vec<GitTreeEntry>,
}

#[derive(Deserialize)]
struct GitTreeEntry {
    path: String,
    #[serde(rename = "type")]
    kind: String,
    sha: String,
}

#[derive(Deserialize)]
struct GitBlob {
    content: String,
}

fn github_headers(bearer: &str) -> Vec<(String, String)> {
    vec![
        ("authorization".into(), format!("Bearer {bearer}")),
        ("accept".into(), "application/vnd.github+json".into()),
        ("x-github-api-version".into(), GITHUB_API_VERSION.into()),
        ("user-agent".into(), "quadratique".into()),
    ]
}

fn http_status_err(url: &str, resp: &ForgeHttpResponse) -> ForgeError {
    ForgeError::HttpStatus {
        status: resp.status,
        url: url.to_owned(),
        message: resp.body.chars().take(200).collect(),
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(body: &str) -> Result<T, ForgeError> {
    serde_json::from_str(body).map_err(|e| ForgeError::InvalidResponse(e.to_string()))
}

fn repo_url(cfg: &ForgeHostConfig, remote: &CanonicalRemote, suffix: &str) -> String {
    match cfg.forge {
        ForgeKind::GitHub | ForgeKind::Forgejo => {
            format!("{}/repos/{}/{suffix}", cfg.api_base, remote.path)
        }
        ForgeKind::GitLab => format!(
            "{}/projects/{}/{suffix}",
            cfg.api_base,
            percent_encode_component(&remote.path)
        ),
        ForgeKind::Bitbucket => {
            format!("{}/repositories/{}/{suffix}", cfg.api_base, remote.path)
        }
    }
}

fn parse_flat_commits(val: &Value, sha_field: &str) -> Vec<ForgeCommit> {
    val.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(ForgeCommit {
                sha: c[sha_field].as_str()?.to_ascii_lowercase(),
                message: c["message"].as_str().unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

fn find_tree_entry<'a>(
    entries: &'a [GitTreeEntry],
    path: &str,
    kind: &str,
) -> Option<&'a GitTreeEntry> {
    entries
        .iter()
        .find(|entry| entry.path == path && entry.kind == kind)
}

fn is_yaml_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".yml") || lower.ends_with(".yaml")
}

fn cache_get(
    cache: &Mutex<HashMap<(String, String), bool>>,
    remote_url: &str,
    sha: &str,
) -> Option<bool> {
    super::cache_get(cache, &(remote_url.to_owned(), sha.to_owned()))
}

fn cache_insert(
    cache: &Mutex<HashMap<(String, String), bool>>,
    remote_url: &str,
    sha: &str,
    value: bool,
) {
    super::cache_insert(
        cache,
        MAX_TREE_CACHE,
        (remote_url.to_owned(), sha.to_owned()),
        value,
    );
}

fn parse_github_commits_array(val: &Value) -> Vec<ForgeCommit> {
    val.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(ForgeCommit {
                sha: c["sha"].as_str()?.to_ascii_lowercase(),
                message: c["commit"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect()
}

fn parse_gitlab_state(status: &str) -> State {
    match status {
        "success" | "skipped" | "manual" => State::Passed,
        "created" | "waiting_for_resource" | "preparing" | "pending" | "running" => State::Running,
        _ => State::Failed,
    }
}

fn url_matches_api_base(url: &str, api_base: &str) -> bool {
    let base = api_base.trim_end_matches('/');
    url.strip_prefix(base)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || rest.starts_with('?'))
}

enum LinkPage {
    None,
    Next(String),
    Invalid,
}

fn next_link_url(headers: &[(String, String)], expected_prefix: &str) -> LinkPage {
    for (name, value) in headers {
        if !name.eq_ignore_ascii_case("link") {
            continue;
        }
        for part in value.split(',') {
            let mut segments = part.split(';');
            let Some(url_part) = segments.next().map(str::trim) else {
                continue;
            };
            let is_next = segments.any(|s| {
                let s = s.trim();
                s == r#"rel="next""# || s == "rel=next"
            });
            if is_next
                && let Some(url) = url_part.strip_prefix('<').and_then(|s| s.strip_suffix('>'))
            {
                if url_matches_api_base(url, expected_prefix) {
                    return LinkPage::Next(url.to_owned());
                }
                return LinkPage::Invalid;
            }
        }
    }
    LinkPage::None
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rsa::pkcs8::{EncodePrivateKey, LineEnding};
    use rsa::sha2::Sha256 as RsaSha256;
    use serde_json::json;

    use super::*;
    use crate::auth::jwt::test_support::rsa_private_key;

    type StubHandler = Box<dyn Fn(&ForgeHttpRequest, usize) -> ForgeHttpResponse + Send + Sync>;

    struct StubHttp {
        calls: AtomicUsize,
        requests: Mutex<Vec<ForgeHttpRequest>>,
        handler: StubHandler,
    }

    impl StubHttp {
        fn new<F>(handler: F) -> Arc<Self>
        where
            F: Fn(&ForgeHttpRequest, usize) -> ForgeHttpResponse + Send + Sync + 'static,
        {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                requests: Mutex::new(Vec::new()),
                handler: Box::new(handler),
            })
        }

        fn take_requests(&self) -> Vec<ForgeHttpRequest> {
            std::mem::take(&mut self.requests.lock().unwrap())
        }
    }

    impl ForgeHttpClient for StubHttp {
        fn send<'a>(
            &'a self,
            request: ForgeHttpRequest,
        ) -> BoxFuture<'a, Result<ForgeHttpResponse, String>> {
            let idx = self.calls.fetch_add(1, Ordering::SeqCst);
            self.requests.lock().unwrap().push(request.clone());
            let resp = (self.handler)(&request, idx);
            Box::pin(std::future::ready(Ok(resp)))
        }
    }

    fn json_resp(status: u16, value: Value) -> ForgeHttpResponse {
        ForgeHttpResponse {
            status,
            headers: Vec::new(),
            body: value.to_string(),
        }
    }

    #[test]
    fn github_app_exchanges_jwt_caches_token_and_refreshes_after_401() {
        let key = rsa_private_key();
        let pub_key = key.to_public_key();
        let pem = key.to_pkcs8_pem(LineEnding::LF).unwrap();
        let remote = CanonicalRemote {
            forge: ForgeKind::GitHub,
            host: "github.com".into(),
            path: "Org/App".into(),
            url: "https://github.com/Org/App".into(),
        };
        let exp = crate::auth::format_utc_seconds(plus_seconds(Timestamp::now(), 3600));
        let token_calls = Arc::new(AtomicUsize::new(0));
        let get_calls = Arc::new(AtomicUsize::new(0));
        let token_calls_ref = Arc::clone(&token_calls);
        let get_calls_ref = Arc::clone(&get_calls);

        let http = StubHttp::new(move |req, _| {
            if req.url.ends_with("/app/installations/99/access_tokens") {
                let n = token_calls_ref.fetch_add(1, Ordering::SeqCst);
                let auth = req
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                    .unwrap()
                    .1
                    .strip_prefix("Bearer ")
                    .unwrap();
                let parts: Vec<&str> = auth.split('.').collect();
                let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(parts[2])
                    .unwrap();
                pub_key
                    .pkcs1v15_verify::<RsaSha256>(
                        format!("{}.{}", parts[0], parts[1]).as_bytes(),
                        &sig,
                    )
                    .unwrap();
                let tok = if n == 0 { "ghs_one" } else { "ghs_two" };
                return json_resp(201, json!({ "token": tok, "expires_at": exp }));
            }
            let g = get_calls_ref.fetch_add(1, Ordering::SeqCst);
            if g == 2 {
                return ForgeHttpResponse {
                    status: 401,
                    headers: Vec::new(),
                    body: "expired".into(),
                };
            }
            json_resp(200, json!({ "sha": "aa".repeat(20) }))
        });

        let api = ForgeApi::new(
            http.clone(),
            ForgeCredentials::default().with_github_app("github.com", "42", "99", pem.as_str()),
        );
        let sha1 = futures::executor::block_on(api.default_branch_head(&remote, "main")).unwrap();
        let sha2 = futures::executor::block_on(api.default_branch_head(&remote, "main")).unwrap();
        let sha3 = futures::executor::block_on(api.default_branch_head(&remote, "main")).unwrap();
        assert_eq!(
            sha1.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(sha2, sha1);
        assert_eq!(sha3, sha1);
        assert_eq!(token_calls.load(Ordering::SeqCst), 2);
        assert_eq!(get_calls.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn commits_between_paginates_past_250_and_rejects_off_origin_pagination_links() {
        let gh_remote = CanonicalRemote {
            forge: ForgeKind::GitHub,
            host: "github.com".into(),
            path: "Org/App".into(),
            url: "https://github.com/Org/App".into(),
        };
        let old_sha = format!("{:040x}", 9000);
        let new_sha = format!("{:040x}", 260);
        let http = StubHttp::new(move |req, _| {
            if req.url.contains("/compare/") {
                let page: Vec<Value> = (161..=260)
                    .rev()
                    .map(|i| json!({ "sha": format!("{i:040x}"), "commit": { "message": format!("c{i}") } }))
                    .collect();
                return json_resp(200, json!({ "total_commits": 260, "commits": page }));
            }
            if req.url.contains("/commits?") {
                let page_num: usize = req.url.rsplit("page=").next().unwrap().parse().unwrap();
                let range: Vec<usize> = match page_num {
                    1 => (161..=260).rev().collect(),
                    2 => (61..=160).rev().collect(),
                    _ => {
                        let mut v: Vec<usize> = (1..=60).rev().collect();
                        v.push(9000);
                        v
                    }
                };
                let items: Vec<Value> = range
                    .into_iter()
                    .map(|i| json!({ "sha": format!("{i:040x}"), "commit": { "message": format!("c{i}") } }))
                    .collect();
                return json_resp(200, Value::Array(items));
            }
            if req.url.contains("/commits/abc/check-suites") {
                return json_resp(
                    200,
                    json!({ "check_suites": [{ "id": 7, "head_branch": "main" }] }),
                );
            }
            if req.url.contains("/commits/abc/check-runs") {
                return json_resp(
                    200,
                    json!({ "check_runs": [{
                        "name": "ci",
                        "status": "completed",
                        "conclusion": "success",
                        "html_url": "https://github.com/run/1",
                        "app": { "slug": "github-actions" },
                        "check_suite": { "id": 7 }
                    }] }),
                );
            }
            if req.url.contains("/commits/abc/status") {
                if req.url.contains("page=2") {
                    return ForgeHttpResponse {
                        status: 200,
                        headers: vec![(
                            "Link".into(),
                            "<https://api.github.com.evil.com/steal>; rel=\"next\"".into(),
                        )],
                        body: json!({ "statuses": [{ "context": "deploy", "state": "success", "target_url": "" }] }).to_string(),
                    };
                }
                return ForgeHttpResponse {
                    status: 200,
                    headers: vec![(
                        "Link".into(),
                        "<https://api.github.com/repos/Org/App/commits/abc/status?per_page=100&page=2>; rel=\"next\"".into(),
                    )],
                    body: json!({ "statuses": [{ "context": "lint", "state": "success", "target_url": "" }] }).to_string(),
                };
            }
            json_resp(404, json!({}))
        });

        let api = ForgeApi::new(
            http.clone(),
            ForgeCredentials::default().with_token(
                "github.com",
                ForgeKind::GitHub,
                "https://api.github.com",
                "tok",
            ),
        );
        let commits =
            futures::executor::block_on(api.commits_between(&gh_remote, &old_sha, &new_sha))
                .unwrap();
        assert_eq!(commits.len(), 260);
        assert_eq!(commits[0].sha, format!("{:040x}", 1));
        assert_eq!(commits[259].sha, format!("{:040x}", 260));

        let checks =
            futures::executor::block_on(api.commit_checks(&gh_remote, "abc", "main")).unwrap();
        assert_eq!(checks, Found::Unknown);
        assert!(
            !http
                .take_requests()
                .iter()
                .any(|r| r.url.contains("evil.com"))
        );

        let bb_remote = CanonicalRemote {
            forge: ForgeKind::Bitbucket,
            host: "bitbucket.org".into(),
            path: "team/app".into(),
            url: "https://bitbucket.org/team/app".into(),
        };
        let bb_evil_next = Arc::new(Mutex::new(false));
        let bb_evil_flag = Arc::clone(&bb_evil_next);
        let bb_http = StubHttp::new(move |req, _| {
            if !req.url.contains("cursor=") {
                let page: Vec<Value> = (101..=260)
                    .rev()
                    .map(|i| json!({ "hash": format!("{i:040x}"), "message": format!("b{i}") }))
                    .collect();
                return json_resp(
                    200,
                    json!({
                        "values": page,
                        "next": "https://api.bitbucket.org/2.0/repositories/team/app/commits/main?cursor=p2"
                    }),
                );
            }
            let page: Vec<Value> = (1..=100)
                .rev()
                .map(|i| json!({ "hash": format!("{i:040x}"), "message": format!("b{i}") }))
                .collect();
            let next_val = if *bb_evil_flag.lock().unwrap() {
                Value::String(
                    "https://api.bitbucket.org.evil.com/2.0/repositories/team/app/commits/main"
                        .into(),
                )
            } else {
                Value::Null
            };
            json_resp(200, json!({ "values": page, "next": next_val }))
        });
        let bb_api = ForgeApi::new(
            bb_http.clone(),
            ForgeCredentials::default().with_token(
                "bitbucket.org",
                ForgeKind::Bitbucket,
                "https://api.bitbucket.org/2.0",
                "bbtok",
            ),
        );
        let bb_commits =
            futures::executor::block_on(bb_api.commits_between(&bb_remote, &old_sha, &new_sha))
                .unwrap();
        assert_eq!(bb_commits.len(), 260);
        assert_eq!(bb_commits[0].sha, format!("{:040x}", 1));

        *bb_evil_next.lock().unwrap() = true;
        let off_origin_err =
            futures::executor::block_on(bb_api.commits_between(&bb_remote, &old_sha, &new_sha))
                .unwrap_err();
        assert!(matches!(off_origin_err, ForgeError::InvalidResponse(_)));
        assert!(
            !bb_http
                .take_requests()
                .iter()
                .any(|r| r.url.contains("evil.com"))
        );

        let gl_remote = CanonicalRemote {
            forge: ForgeKind::GitLab,
            host: "gitlab.com".into(),
            path: "org/app".into(),
            url: "https://gitlab.com/org/app".into(),
        };
        let gl_http = StubHttp::new(|req, _| {
            if req.url.contains("/statuses") {
                return json_resp(200, json!([]));
            }
            if req.url.contains("/pipelines") {
                return json_resp(
                    200,
                    json!([
                        { "id": 10, "status": "failed", "web_url": "https://gitlab.com/p/10" },
                        { "id": 11, "status": "success", "web_url": "https://gitlab.com/p/11" }
                    ]),
                );
            }
            json_resp(404, json!({}))
        });
        let gl_api = ForgeApi::new(
            gl_http,
            ForgeCredentials::default().with_token(
                "gitlab.com",
                ForgeKind::GitLab,
                "https://gitlab.com/api/v4",
                "gltok",
            ),
        );
        let gl_checks =
            futures::executor::block_on(gl_api.commit_checks(&gl_remote, "abc", "main")).unwrap();
        assert_eq!(
            gl_checks,
            Found::Checks(vec![Check {
                name: "pipeline-11".into(),
                state: State::Passed,
                url: Some("https://gitlab.com/p/11".into()),
                from_actions: false,
            }])
        );
    }

    #[test]
    fn expects_actions_caches_root_github_and_workflows_trees() {
        let remote = CanonicalRemote {
            forge: ForgeKind::GitHub,
            host: "github.com".into(),
            path: "Org/App".into(),
            url: "https://github.com/Org/App".into(),
        };
        let http = StubHttp::new(move |req, _| {
            if req.url.ends_with("/git/commits/c1") || req.url.ends_with("/git/commits/c2") {
                return json_resp(200, json!({ "tree": { "sha": "root-a" } }));
            }
            if req.url.ends_with("/git/commits/c3") {
                return json_resp(200, json!({ "tree": { "sha": "root-b" } }));
            }
            if req.url.ends_with("/git/commits/c4") {
                return json_resp(200, json!({ "tree": { "sha": "root-c" } }));
            }
            if req.url.ends_with("/git/trees/root-a") || req.url.ends_with("/git/trees/root-b") {
                return json_resp(
                    200,
                    json!({ "truncated": false, "tree": [{ "path": ".github", "type": "tree", "sha": "gh-1" }] }),
                );
            }
            if req.url.ends_with("/git/trees/root-c") {
                return json_resp(
                    200,
                    json!({ "truncated": false, "tree": [{ "path": ".github", "type": "tree", "sha": "gh-2" }] }),
                );
            }
            if req.url.ends_with("/git/trees/gh-1") || req.url.ends_with("/git/trees/gh-2") {
                return json_resp(
                    200,
                    json!({ "truncated": false, "tree": [{ "path": "workflows", "type": "tree", "sha": "wf-1" }] }),
                );
            }
            if req.url.ends_with("/git/trees/wf-1") {
                return json_resp(
                    200,
                    json!({ "truncated": false, "tree": [{ "path": "ci.yml", "type": "blob", "sha": "blob-1" }] }),
                );
            }
            if req.url.ends_with("/git/blobs/blob-1") {
                let b64 = BASE64_STD.encode(b"on: push\njobs: {}\n");
                return json_resp(200, json!({ "content": b64 }));
            }
            json_resp(404, json!({}))
        });

        let api = ForgeApi::new(
            http.clone(),
            ForgeCredentials::default().with_token(
                "github.com",
                ForgeKind::GitHub,
                "https://api.github.com",
                "tok",
            ),
        );
        let cache = Mutex::new(HashMap::new());

        assert!(futures::executor::block_on(api.expects_actions(&remote, "c1", &cache)).unwrap());
        assert_eq!(http.take_requests().len(), 5);

        assert!(futures::executor::block_on(api.expects_actions(&remote, "c2", &cache)).unwrap());
        assert_eq!(http.take_requests().len(), 1);

        assert!(futures::executor::block_on(api.expects_actions(&remote, "c3", &cache)).unwrap());
        assert_eq!(http.take_requests().len(), 2);

        assert!(futures::executor::block_on(api.expects_actions(&remote, "c4", &cache)).unwrap());
        assert_eq!(http.take_requests().len(), 3);
    }
}
