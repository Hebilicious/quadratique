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
        _remote: Option<&'a str>,
        _default_branch: &'a str,
        _pull_request_branch: Option<&'a str>,
        _commits: &'a [String],
    ) -> BoxFuture<'a, GitWorkLinks> {
        Box::pin(std::future::ready(GitWorkLinks::default()))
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationSinkSummary {
    pub id: String,
    pub name: String,
    pub format: String,
    pub url_host: String,
    pub has_secret: bool,
    pub events: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateNotificationSink {
    pub name: String,
    pub url: String,
    pub format: Option<crate::hosted::SinkFormat>,
    pub secret: Option<String>,
    pub events: Option<Vec<crate::hosted::NotificationEvent>>,
    pub project: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateNotificationSink {
    pub id: String,
    pub name: Option<String>,
    pub url: Option<String>,
    pub format: Option<crate::hosted::SinkFormat>,
    pub secret: Option<String>,
    pub clear_secret: bool,
    pub events: Option<Vec<crate::hosted::NotificationEvent>>,
    pub project: Option<String>,
    pub clear_project: bool,
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationTestResult {
    pub id: String,
    pub delivered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

#[derive(Debug, thiserror::Error)]
pub enum NotificationStoreError {
    #[error("admin role required")]
    AdminOnly,
    #[error("no {kind} {id}")]
    NotFound {
        kind: crate::store::Kind,
        id: String,
    },
    #[error("a notification sink already has the name {0}")]
    NameTaken(String),
    #[error("at most {0} notification sinks are allowed per workspace")]
    TooManySinks(usize),
    #[error("invalid webhook URL: {0}")]
    InvalidWebhookUrl(String),
    #[error("{0}")]
    Defect(String),
}

pub trait NotificationStore: Send + Sync {
    fn list(&self) -> BoxFuture<'_, Result<Vec<NotificationSinkSummary>, NotificationStoreError>>;

    fn create<'a>(
        &'a self,
        input: CreateNotificationSink,
    ) -> BoxFuture<'a, Result<NotificationSinkSummary, NotificationStoreError>>;

    fn update<'a>(
        &'a self,
        input: UpdateNotificationSink,
    ) -> BoxFuture<'a, Result<NotificationSinkSummary, NotificationStoreError>>;

    fn delete<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool, NotificationStoreError>>;

    fn test<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<NotificationTestResult, NotificationStoreError>>;
}
