use std::collections::{BTreeMap, BTreeSet};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvanceGitError {
    NotInRepository { commit: String },
    NotOnDefaultBranch { commit: String },
    ScanFailed(String),
    NoWatcher,
}

#[derive(Debug, Clone)]
pub struct DeployedCommitHistory {
    pub binding: String,
    pub default_branch: String,
    pub reachable: BTreeSet<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GitWorkLinks {
    pub pull_request: Option<String>,
    pub commit_urls: BTreeMap<String, String>,
}

pub trait GitRuntime: Send + Sync {
    fn default_branch(&self, repository: &str) -> Option<String>;

    fn canonical_remote<'a>(
        &'a self,
        _repository: &'a str,
        _default_branch: &'a str,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(std::future::ready(None))
    }

    fn branch_tip<'a>(
        &'a self,
        repository: &'a str,
        branch: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>>;

    fn contained_branches<'a>(
        &'a self,
        repository: &'a str,
        branch: &'a str,
        bases: &'a [String],
    ) -> BoxFuture<'a, Result<BTreeSet<String>, String>>;

    fn contained_remote_branches<'a>(
        &'a self,
        _project_key: &'a str,
        _remote: &'a str,
        _head_sha: &'a str,
        _bases: &'a [String],
    ) -> BoxFuture<'a, Result<BTreeSet<String>, String>> {
        Box::pin(std::future::ready(Ok(BTreeSet::new())))
    }

    fn confirm_deployed<'a>(
        &'a self,
        project_key: &'a str,
        commit: &'a str,
        candidates: &'a BTreeSet<String>,
    ) -> BoxFuture<'a, Result<DeployedCommitHistory, AdvanceGitError>>;

    fn work_links<'a>(
        &'a self,
        _repository: &'a str,
        remote: Option<&'a str>,
        default_branch: &'a str,
        pull_request_branch: Option<&'a str>,
        commits: &'a [String],
    ) -> BoxFuture<'a, GitWorkLinks> {
        let links = remote
            .and_then(crate::git::remote::parse_remote)
            .map(|canonical| canonical.work_links(default_branch, pull_request_branch, commits))
            .unwrap_or_default();
        Box::pin(std::future::ready(links))
    }

    fn is_remote(&self) -> bool {
        false
    }

    fn has_watcher(&self) -> bool {
        false
    }

    fn look_project<'a>(&'a self, _project_key: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

#[derive(Debug, Default)]
pub struct NoGit;

impl GitRuntime for NoGit {
    fn default_branch(&self, _repository: &str) -> Option<String> {
        None
    }

    fn branch_tip<'a>(
        &'a self,
        _repository: &'a str,
        _branch: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    fn contained_branches<'a>(
        &'a self,
        _repository: &'a str,
        _branch: &'a str,
        _bases: &'a [String],
    ) -> BoxFuture<'a, Result<BTreeSet<String>, String>> {
        Box::pin(std::future::ready(Ok(BTreeSet::new())))
    }

    fn confirm_deployed<'a>(
        &'a self,
        _project_key: &'a str,
        _commit: &'a str,
        _candidates: &'a BTreeSet<String>,
    ) -> BoxFuture<'a, Result<DeployedCommitHistory, AdvanceGitError>> {
        Box::pin(std::future::ready(Err(AdvanceGitError::NoWatcher)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub label: String,
    pub created: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CredentialCreateError {
    #[error("the path of the token's file is relative")]
    NotAbsolute,
    #[error("the token's file would be in the server's data folder")]
    InDataFolder,
    #[error("a token has the label")]
    LabelTaken,
    #[error("something is already at the path of the token's file")]
    FileExists,
    #[error("the token cannot be created: {0}")]
    Io(String),
}

pub trait CredentialStore: Send + Sync {
    fn create<'a>(
        &'a self,
        label: &'a str,
        file: &'a str,
    ) -> BoxFuture<'a, Result<Token, CredentialCreateError>>;

    fn list(&self) -> BoxFuture<'_, Result<Vec<Token>, String>>;

    fn revoke<'a>(&'a self, label: &'a str) -> BoxFuture<'a, Result<bool, String>>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthSessionInfo {
    pub id: String,
    pub created_at: String,
    pub expires_at: String,
    pub last_seen_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    pub current: bool,
}

pub trait SessionStore: Send + Sync {
    fn list(&self) -> BoxFuture<'_, Result<Vec<AuthSessionInfo>, String>>;

    fn revoke<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<bool, String>>;
}
