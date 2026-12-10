use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, PoisonError};

pub mod api;
pub mod crypto;
pub mod sync;
pub mod webhook;

pub use api::{ForgeApi, ForgeCredentials, ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse};
pub use sync::{ForgeGitRuntime, ForgeService, ReconcileReport};
pub use webhook::{
    ForgeWebhookSecrets, MergedPullRequest, WebhookDeliveryResult, WebhookError,
    record_webhook_delivery,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeCommit {
    pub sha: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ForgeError {
    #[error("forge API for {host} is not configured")]
    Unconfigured { host: String },
    #[error("forge HTTP request failed: {0}")]
    Transport(String),
    #[error("forge API returned {status} for {url}: {message}")]
    HttpStatus {
        status: u16,
        url: String,
        message: String,
    },
    #[error("invalid forge API response: {0}")]
    InvalidResponse(String),
    #[error("invalid forge private key: {0}")]
    InvalidKey(String),
}

pub(super) fn cache_get<K: Eq + Hash, V: Clone>(
    cache: &Mutex<HashMap<K, V>>,
    key: &K,
) -> Option<V> {
    cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(key)
        .cloned()
}

pub(super) fn cache_insert<K: Eq + Hash, V>(
    cache: &Mutex<HashMap<K, V>>,
    cap: usize,
    key: K,
    value: V,
) {
    let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= cap {
        guard.clear();
    }
    guard.insert(key, value);
}
