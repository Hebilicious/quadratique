use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;

use super::ForgeCommit;
use super::crypto::{verify_hmac_sha256_hex, verify_shared_secret};
use crate::auth::{format_utc_seconds, hash_secret, plus_seconds};
use crate::git::remote::normalize_remote;
use crate::store::backend::{SqlBackend, SqlValue, in_transaction};
use crate::store::error::StoreError;

const WEBHOOK_RETENTION_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Clone, Debug, Default)]
pub struct ForgeWebhookSecrets {
    pub github: Option<String>,
    pub gitlab: Option<String>,
    pub forgejo: Option<String>,
    pub bitbucket: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebhookError {
    #[error("unknown webhook forge {0:?}")]
    UnknownForge(String),
    #[error("webhooks are not configured for {0}")]
    Unconfigured(String),
    #[error("invalid webhook signature or secret")]
    InvalidSignature,
    #[error("invalid webhook payload: {0}")]
    BadRequest(String),
    #[error("webhook processing failed: {0}")]
    Internal(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDeliveryResult {
    pub delivery_id: String,
    pub duplicate: bool,
    pub project: Option<String>,
    pub landed_commits: usize,
    pub checks_evaluated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedPullRequest {
    pub remote: String,
    pub base_branch: String,
    pub head_branch: String,
    pub head_sha: Option<String>,
    pub merge_commit_sha: String,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeEvent {
    Push {
        remote: String,
        branch: String,
        before: Option<String>,
        after: String,
        commits: Vec<ForgeCommit>,
        truncated: bool,
        deleted: bool,
    },
    PullRequestMerged(MergedPullRequest),
    CheckUpdated {
        remote: String,
    },
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedWebhook {
    pub forge_tag: &'static str,
    pub delivery_id: String,
    pub events: Vec<ForgeEvent>,
}

#[derive(Clone, Copy)]
enum ProviderRoute {
    GitHub,
    GitLab,
    Forgejo,
    Bitbucket,
}

impl ProviderRoute {
    fn parse(raw: &str) -> Option<(Self, &'static str)> {
        match raw.to_ascii_lowercase().as_str() {
            "github" => Some((Self::GitHub, "github")),
            "gitlab" => Some((Self::GitLab, "gitlab")),
            "forgejo" | "gitea" => Some((Self::Forgejo, "forgejo")),
            "bitbucket" => Some((Self::Bitbucket, "bitbucket")),
            _ => None,
        }
    }
}

pub fn verify_and_parse(
    forge: &str,
    secrets: &ForgeWebhookSecrets,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<VerifiedWebhook, WebhookError> {
    let Some((route, forge_tag)) = ProviderRoute::parse(forge) else {
        return Err(WebhookError::UnknownForge(forge.to_owned()));
    };
    let secret = match route {
        ProviderRoute::GitHub => secrets.github.as_deref(),
        ProviderRoute::GitLab => secrets.gitlab.as_deref(),
        ProviderRoute::Forgejo => secrets.forgejo.as_deref(),
        ProviderRoute::Bitbucket => secrets.bitbucket.as_deref(),
    }
    .filter(|s| !s.is_empty())
    .ok_or_else(|| WebhookError::Unconfigured(forge.to_owned()))?;

    let verified = match route {
        ProviderRoute::GitHub => first_header(headers, &["x-hub-signature-256"])
            .is_some_and(|sig| verify_hmac_sha256_hex(secret, body, sig, true)),
        ProviderRoute::GitLab => first_header(headers, &["x-gitlab-token"])
            .is_some_and(|tok| verify_shared_secret(secret, tok)),
        ProviderRoute::Forgejo => {
            if let Some(sig) = first_header(headers, &["x-forgejo-signature", "x-gitea-signature"])
            {
                verify_hmac_sha256_hex(secret, body, sig, false)
            } else {
                first_header(headers, &["x-hub-signature-256"])
                    .is_some_and(|sig| verify_hmac_sha256_hex(secret, body, sig, true))
            }
        }
        ProviderRoute::Bitbucket => first_header(headers, &["x-hub-signature"])
            .is_some_and(|sig| verify_hmac_sha256_hex(secret, body, sig, true)),
    };
    if !verified {
        return Err(WebhookError::InvalidSignature);
    }

    let payload: Value =
        serde_json::from_slice(body).map_err(|e| WebhookError::BadRequest(e.to_string()))?;

    let (delivery_headers, require_delivery, event_headers, event_err): (
        &[&str],
        bool,
        &[&str],
        &str,
    ) = match route {
        ProviderRoute::GitHub => (
            &["x-github-delivery"],
            true,
            &["x-github-event"],
            "missing X-GitHub-Event header",
        ),
        ProviderRoute::Forgejo => (
            &[
                "x-forgejo-delivery",
                "x-gitea-delivery",
                "x-github-delivery",
            ],
            false,
            &["x-forgejo-event", "x-gitea-event", "x-github-event"],
            "missing Forgejo/Gitea event header",
        ),
        ProviderRoute::GitLab => (
            &["x-gitlab-event-uuid", "x-gitlab-webhook-uuid"],
            false,
            &["x-gitlab-event"],
            "missing X-Gitlab-Event header",
        ),
        ProviderRoute::Bitbucket => (
            &["x-request-uuid", "x-hook-uuid"],
            false,
            &["x-event-key"],
            "missing X-Event-Key header",
        ),
    };
    let delivery_id = match first_header(headers, delivery_headers) {
        Some(id) => id.to_owned(),
        None if require_delivery => {
            return Err(WebhookError::BadRequest(
                "missing X-GitHub-Delivery header".into(),
            ));
        }
        None => body_digest_hex(body),
    };
    let event_name = first_header(headers, event_headers)
        .ok_or_else(|| WebhookError::BadRequest(event_err.into()))?;

    let events = match extract_repo_remote(&payload) {
        None => vec![ForgeEvent::Ignored],
        Some(remote) => match route {
            ProviderRoute::GitHub => parse_github_like_event(remote, event_name, &payload, false),
            ProviderRoute::Forgejo => parse_github_like_event(remote, event_name, &payload, true),
            ProviderRoute::GitLab => parse_gitlab_event(remote, event_name, &payload),
            ProviderRoute::Bitbucket => parse_bitbucket_event(remote, event_name, &payload),
        },
    };
    Ok(VerifiedWebhook {
        forge_tag,
        delivery_id,
        events,
    })
}

pub fn record_webhook_delivery(
    backend: &dyn SqlBackend,
    forge: &str,
    delivery_id: &str,
    now: Timestamp,
) -> Result<bool, StoreError> {
    let now_str = format_utc_seconds(now);
    let cutoff = format_utc_seconds(plus_seconds(now, -WEBHOOK_RETENTION_SECS));
    in_transaction(backend, |tx| {
        tx.execute(
            "DELETE FROM webhook_deliveries WHERE received_at <= ?1",
            &[SqlValue::from(cutoff.as_str())],
        )?;
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO webhook_deliveries (forge, delivery_id, received_at) VALUES (?1, ?2, ?3)",
            &[
                SqlValue::from(forge),
                SqlValue::from(delivery_id),
                SqlValue::from(now_str.as_str()),
            ],
        )?;
        Ok(inserted == 1)
    })
}

pub fn delete_webhook_delivery(
    backend: &dyn SqlBackend,
    forge: &str,
    delivery_id: &str,
) -> Result<(), StoreError> {
    backend.execute(
        "DELETE FROM webhook_deliveries WHERE forge = ?1 AND delivery_id = ?2",
        &[SqlValue::from(forge), SqlValue::from(delivery_id)],
    )?;
    Ok(())
}

fn parse_github_like_event(
    remote: String,
    event_name: &str,
    payload: &Value,
    is_forgejo: bool,
) -> Vec<ForgeEvent> {
    match event_name {
        "ping" => vec![ForgeEvent::Ignored],
        "push" => parse_git_push(remote, payload, false).into_iter().collect(),
        "pull_request" => {
            let action = payload["action"].as_str().unwrap_or_default();
            let pr = &payload["pull_request"];
            let merged = pr["merged"].as_bool().unwrap_or(false);
            let closed = action == "closed" || (is_forgejo && action == "merged");
            if !closed || !merged {
                return vec![ForgeEvent::Ignored];
            }
            let Some(merge_commit_sha) = opt_sha(&pr["merge_commit_sha"]) else {
                return vec![ForgeEvent::Ignored];
            };
            let (Some(base_branch), Some(head_branch)) = (
                non_empty_str(&pr["base"]["ref"]),
                non_empty_str(&pr["head"]["ref"]),
            ) else {
                return vec![ForgeEvent::Ignored];
            };
            vec![ForgeEvent::PullRequestMerged(MergedPullRequest {
                remote,
                base_branch,
                head_branch,
                head_sha: opt_sha(&pr["head"]["sha"]),
                merge_commit_sha,
                title: pr["title"].as_str().unwrap_or_default().to_owned(),
                body: pr["body"].as_str().unwrap_or_default().to_owned(),
            })]
        }
        "check_suite" | "workflow_run" | "check_run" | "status" => {
            vec![ForgeEvent::CheckUpdated { remote }]
        }
        _ => vec![ForgeEvent::Ignored],
    }
}

fn parse_gitlab_event(remote: String, event_name: &str, payload: &Value) -> Vec<ForgeEvent> {
    match event_name {
        "Push Hook" => parse_git_push(remote, payload, true).into_iter().collect(),
        "Merge Request Hook" => {
            let attrs = &payload["object_attributes"];
            let state = attrs["state"].as_str().unwrap_or_default();
            let action = attrs["action"].as_str().unwrap_or_default();
            if state != "merged" && action != "merge" {
                vec![ForgeEvent::Ignored]
            } else if let (Some(merge_commit_sha), Some(base_branch), Some(head_branch)) = (
                opt_sha(&attrs["merge_commit_sha"]),
                non_empty_str(&attrs["target_branch"]),
                non_empty_str(&attrs["source_branch"]),
            ) {
                vec![ForgeEvent::PullRequestMerged(MergedPullRequest {
                    remote,
                    base_branch,
                    head_branch,
                    head_sha: opt_sha(&attrs["last_commit"]["id"]),
                    merge_commit_sha,
                    title: attrs["title"].as_str().unwrap_or_default().to_owned(),
                    body: attrs["description"].as_str().unwrap_or_default().to_owned(),
                })]
            } else {
                vec![ForgeEvent::Ignored]
            }
        }
        "Pipeline Hook" | "Job Hook" | "Build Hook" => vec![ForgeEvent::CheckUpdated { remote }],
        _ => vec![ForgeEvent::Ignored],
    }
}

fn parse_bitbucket_event(remote: String, event_name: &str, payload: &Value) -> Vec<ForgeEvent> {
    match event_name {
        "repo:push" => {
            let mut out = Vec::new();
            for change in payload["push"]["changes"].as_array().into_iter().flatten() {
                let is_branch = change["new"]["type"].as_str() == Some("branch")
                    || change["old"]["type"].as_str() == Some("branch");
                if !is_branch {
                    continue;
                }
                let deleted =
                    change["closed"].as_bool().unwrap_or(false) || change["new"].is_null();
                let Some(branch) = non_empty_str(&change["new"]["name"])
                    .or_else(|| non_empty_str(&change["old"]["name"]))
                else {
                    continue;
                };
                let before = opt_sha(&change["old"]["target"]["hash"]);
                let after = if deleted {
                    opt_sha(&change["new"]["target"]["hash"]).unwrap_or_else(|| "0".repeat(40))
                } else {
                    let Some(sha) = opt_sha(&change["new"]["target"]["hash"]) else {
                        continue;
                    };
                    sha
                };
                let commits = parse_commits(&change["commits"], "hash");
                let truncated = change["truncated"].as_bool().unwrap_or(false);
                out.push(ForgeEvent::Push {
                    remote: remote.clone(),
                    branch,
                    before,
                    after,
                    commits,
                    truncated,
                    deleted,
                });
            }
            if out.is_empty() {
                vec![ForgeEvent::Ignored]
            } else {
                out
            }
        }
        "pullrequest:fulfilled" => {
            let pr = &payload["pullrequest"];
            if let (Some(merge_commit_sha), Some(base_branch), Some(head_branch)) = (
                opt_sha(&pr["merge_commit"]["hash"]),
                non_empty_str(&pr["destination"]["branch"]["name"]),
                non_empty_str(&pr["source"]["branch"]["name"]),
            ) {
                vec![ForgeEvent::PullRequestMerged(MergedPullRequest {
                    remote,
                    base_branch,
                    head_branch,
                    head_sha: opt_sha(&pr["source"]["commit"]["hash"]),
                    merge_commit_sha,
                    title: pr["title"].as_str().unwrap_or_default().to_owned(),
                    body: pr["description"].as_str().unwrap_or_default().to_owned(),
                })]
            } else {
                vec![ForgeEvent::Ignored]
            }
        }
        "repo:commit_status_created" | "repo:commit_status_updated" => {
            vec![ForgeEvent::CheckUpdated { remote }]
        }
        _ => vec![ForgeEvent::Ignored],
    }
}

fn parse_git_push(remote: String, payload: &Value, is_gitlab: bool) -> Option<ForgeEvent> {
    let git_ref = payload["ref"].as_str()?;
    let branch = git_ref.strip_prefix("refs/heads/")?.trim();
    if branch.is_empty() {
        return None;
    }
    let after_raw = payload["after"]
        .as_str()
        .or_else(|| payload["checkout_sha"].as_str())
        .unwrap_or_default();
    let deleted = payload["deleted"].as_bool().unwrap_or(false) || is_zero_sha(after_raw);
    let after = if deleted {
        opt_sha_str(after_raw).unwrap_or_else(|| "0".repeat(40))
    } else {
        opt_sha_str(after_raw)?
    };
    let before = opt_sha(&payload["before"]);
    let commits = parse_commits(&payload["commits"], "id");
    let truncated = if is_gitlab {
        payload["total_commits_count"]
            .as_u64()
            .is_some_and(|total| total as usize > commits.len())
            || (!deleted && commits.is_empty())
    } else {
        !deleted && (commits.is_empty() || commits.len() >= 20)
    };
    Some(ForgeEvent::Push {
        remote,
        branch: branch.to_owned(),
        before,
        after,
        commits,
        truncated,
        deleted,
    })
}

fn non_empty_str(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_commits(array: &Value, sha_field: &str) -> Vec<ForgeCommit> {
    array
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(ForgeCommit {
                sha: opt_sha(&c[sha_field])?,
                message: c["message"].as_str().unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

fn extract_repo_remote(payload: &Value) -> Option<String> {
    let candidates = [
        payload["repository"]["html_url"].as_str(),
        payload["repository"]["clone_url"].as_str(),
        payload["repository"]["url"].as_str(),
        payload["repository"]["links"]["html"]["href"].as_str(),
        payload["project"]["web_url"].as_str(),
        payload["project"]["git_http_url"].as_str(),
    ];
    for candidate in candidates.into_iter().flatten() {
        if let Some(normalized) = normalize_remote(candidate) {
            return Some(normalized);
        }
    }
    None
}

fn opt_sha(value: &Value) -> Option<String> {
    opt_sha_str(value.as_str()?)
}

fn opt_sha_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_zero_sha(trimmed) || !(trimmed.len() == 40 || trimmed.len() == 64) {
        return None;
    }
    trimmed
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then(|| trimmed.to_ascii_lowercase())
}

pub fn is_zero_sha(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty() && trimmed.bytes().all(|b| b == b'0')
}

fn body_digest_hex(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    hash_secret(&text)
}

fn first_header<'a>(headers: &'a [(String, String)], names: &[&str]) -> Option<&'a str> {
    for name in names {
        let mut found = None;
        for (k, v) in headers {
            if k.eq_ignore_ascii_case(name) {
                if found.is_some() {
                    return None;
                }
                found = Some(v.trim());
            }
        }
        if let Some(value) = found.filter(|s| !s.is_empty()) {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::auth::hex_lower;
    use crate::forge::crypto::hmac_sha256;

    #[test]
    fn webhook_verification_rejects_bad_signatures_and_parses_all_four_forges() {
        let secrets = ForgeWebhookSecrets {
            github: Some("gh-sec".into()),
            gitlab: Some("gl-sec".into()),
            forgejo: Some("fj-sec".into()),
            bitbucket: Some("bb-sec".into()),
        };

        let gh_body = serde_json::to_vec(&json!({
            "ref": "refs/heads/main",
            "before": "1".repeat(40),
            "after": "2".repeat(40),
            "repository": { "html_url": "https://github.com/Owner/Repo" },
            "commits": [{ "id": "2".repeat(40), "message": "feat: one\n\nRefs: DEM-1" }]
        }))
        .unwrap();
        let gh_sig = format!("sha256={}", hex_lower(&hmac_sha256(b"gh-sec", &gh_body)));

        assert_eq!(
            verify_and_parse(
                "github",
                &secrets,
                &[
                    ("X-GitHub-Event".into(), "push".into()),
                    ("X-GitHub-Delivery".into(), "del-1".into()),
                    ("X-Hub-Signature-256".into(), "sha256=deadbeef".into()),
                ],
                &gh_body,
            ),
            Err(WebhookError::InvalidSignature)
        );
        let gh_parsed = verify_and_parse(
            "github",
            &secrets,
            &[
                ("X-GitHub-Event".into(), "push".into()),
                ("X-GitHub-Delivery".into(), "del-1".into()),
                ("X-Hub-Signature-256".into(), gh_sig),
            ],
            &gh_body,
        )
        .unwrap();
        assert_eq!(gh_parsed.delivery_id, "del-1");
        assert!(matches!(
            gh_parsed.events.as_slice(),
            [ForgeEvent::Push { branch, .. }] if branch == "main"
        ));

        let gl_body = serde_json::to_vec(&json!({
            "project": { "web_url": "https://gitlab.com/Org/Sub/App" },
            "object_attributes": {
                "state": "merged",
                "target_branch": "main",
                "source_branch": "feat-x",
                "merge_commit_sha": "3".repeat(40),
                "last_commit": { "id": "4".repeat(40) },
                "title": "Merge feat",
                "description": "Refs: DEM-2"
            }
        }))
        .unwrap();
        let gl_parsed = verify_and_parse(
            "gitlab",
            &secrets,
            &[
                ("X-Gitlab-Event".into(), "Merge Request Hook".into()),
                ("X-Gitlab-Token".into(), "gl-sec".into()),
                ("X-Gitlab-Event-UUID".into(), "gl-uuid-1".into()),
            ],
            &gl_body,
        )
        .unwrap();
        assert!(matches!(
            gl_parsed.events.as_slice(),
            [ForgeEvent::PullRequestMerged(pr)] if pr.head_branch == "feat-x"
        ));

        let fj_body = serde_json::to_vec(&json!({
            "repository": { "html_url": "https://codeberg.org/Org/Tool" },
            "sha": "5".repeat(40),
        }))
        .unwrap();
        let fj_sig = hex_lower(&hmac_sha256(b"fj-sec", &fj_body));
        let fj_parsed = verify_and_parse(
            "gitea",
            &secrets,
            &[
                ("X-Gitea-Event".into(), "status".into()),
                ("X-Gitea-Delivery".into(), "fj-1".into()),
                ("X-Gitea-Signature".into(), fj_sig),
            ],
            &fj_body,
        )
        .unwrap();
        assert_eq!(fj_parsed.forge_tag, "forgejo");
        assert!(matches!(
            fj_parsed.events.as_slice(),
            [ForgeEvent::CheckUpdated { .. }]
        ));

        let bb_body = serde_json::to_vec(&json!({
            "repository": { "links": { "html": { "href": "https://bitbucket.org/Team/Svc" } } },
            "push": {
                "changes": [{
                    "old": { "type": "branch", "name": "main", "target": { "hash": "1".repeat(40) } },
                    "new": { "type": "branch", "name": "main", "target": { "hash": "6".repeat(40) } },
                    "commits": [{ "hash": "6".repeat(40), "message": "Refs: DEM-3" }]
                }]
            }
        }))
        .unwrap();
        let bb_sig = format!("sha256={}", hex_lower(&hmac_sha256(b"bb-sec", &bb_body)));
        let bb_parsed = verify_and_parse(
            "bitbucket",
            &secrets,
            &[
                ("X-Event-Key".into(), "repo:push".into()),
                ("X-Request-UUID".into(), "bb-1".into()),
                ("X-Hub-Signature".into(), bb_sig),
            ],
            &bb_body,
        )
        .unwrap();
        assert!(matches!(
            bb_parsed.events.as_slice(),
            [ForgeEvent::Push { branch, .. }] if branch == "main"
        ));

        let bb_missing_hash = serde_json::to_vec(&json!({
            "repository": { "links": { "html": { "href": "https://bitbucket.org/Team/Svc" } } },
            "push": {
                "changes": [{
                    "old": { "type": "branch", "name": "main", "target": { "hash": "1".repeat(40) } },
                    "new": { "type": "branch", "name": "main" }
                }]
            }
        }))
        .unwrap();
        let bb_missing_sig = format!(
            "sha256={}",
            hex_lower(&hmac_sha256(b"bb-sec", &bb_missing_hash))
        );
        let bb_missing_parsed = verify_and_parse(
            "bitbucket",
            &secrets,
            &[
                ("X-Event-Key".into(), "repo:push".into()),
                ("X-Request-UUID".into(), "bb-missing".into()),
                ("X-Hub-Signature".into(), bb_missing_sig),
            ],
            &bb_missing_hash,
        )
        .unwrap();
        assert_eq!(bb_missing_parsed.events, vec![ForgeEvent::Ignored]);
    }
}
