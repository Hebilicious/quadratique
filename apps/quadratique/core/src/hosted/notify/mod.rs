mod discord;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use futures::future::BoxFuture;
use http::{Method, Uri};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use self::discord::DiscordWebhookFormatter;
pub use crate::app::checks::CHECKS_FAILED_OPERATION;
use crate::app::{
    CreateNotificationSink, NotificationSinkSummary, NotificationStoreError,
    NotificationTestResult, UpdateNotificationSink,
};
use crate::auth::csrf::Origin;
use crate::auth::{format_utc_seconds, hex_lower, non_empty_trimmed, random_secret};
use crate::domain::{Actor, Assignee, Moves};
use crate::forge::crypto::hmac_sha256;
use crate::forge::{ForgeHttpClient, ForgeHttpRequest};
use crate::store::bundle::{read_all_projects, read_slim_issue_by_project_number};
use crate::store::view::{parse_issue_key_number, resolve_live_project_id};
use crate::store::{
    BoardSnapshotState, Cells, Commit, IssueDelta, IssueSnapshot, Kind, Project, SqlBackend,
    SqlValue, Store, StoreError,
};

pub const DECISION_NEEDED_LABEL: &str = "decision-needed";
pub const SIGNATURE_HEADER: &str = "X-Quadratique-Signature-256";
pub const EVENT_HEADER: &str = "X-Quadratique-Event";
pub const NOTIFICATION_SINKS_META_KEY: &str = "notification_sinks";
pub const MAX_NOTIFICATION_SINKS: usize = 20;
pub const WEBHOOK_DELIVERY_TIMEOUT: Duration = Duration::from_secs(10);

const DISCORD_WEBHOOK_HOSTS: &[&str] = &[
    "discord.com",
    "discordapp.com",
    "ptb.discord.com",
    "canary.discord.com",
];

pub const DEFAULT_NOTIFICATION_EVENTS: [NotificationEvent; 4] = [
    NotificationEvent::HumanAssigned,
    NotificationEvent::DecisionNeeded,
    NotificationEvent::ReviewRequested,
    NotificationEvent::ChecksFailed,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationEvent {
    HumanAssigned,
    DecisionNeeded,
    ReviewRequested,
    ChecksFailed,
}

impl NotificationEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HumanAssigned => "human_assigned",
            Self::DecisionNeeded => "decision_needed",
            Self::ReviewRequested => "review_requested",
            Self::ChecksFailed => "checks_failed",
        }
    }

    pub fn default_set() -> BTreeSet<Self> {
        DEFAULT_NOTIFICATION_EVENTS.into_iter().collect()
    }
}

impl fmt::Display for NotificationEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SinkFormat {
    #[default]
    Json,
    Discord,
}

impl SinkFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Discord => "discord",
        }
    }

    pub fn into_formatter(self) -> Box<dyn WebhookFormatter> {
        match self {
            Self::Json => Box::new(JsonWebhookFormatter),
            Self::Discord => Box::new(DiscordWebhookFormatter),
        }
    }
}

impl fmt::Display for SinkFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn validate_webhook_url(raw: &str, format: SinkFormat) -> Result<(String, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("webhook URL must not be empty".into());
    }
    if trimmed.contains('#') {
        return Err("webhook URL must not contain a fragment".into());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("webhook URL must not contain whitespace or control characters".into());
    }
    let uri: Uri = trimmed
        .parse()
        .map_err(|_| "webhook URL is not a valid URI".to_owned())?;
    if uri.scheme_str() != Some("https") {
        return Err("webhook URL must use https".into());
    }
    let authority = uri
        .authority()
        .ok_or_else(|| "webhook URL is missing a host".to_owned())?;
    if authority.as_str().contains('@') {
        return Err("webhook URL must not embed credentials".into());
    }
    if let Some(port) = uri.port_u16()
        && port != 443
    {
        return Err("webhook URL must use default HTTPS port 443".into());
    }
    let raw_host = uri
        .host()
        .ok_or_else(|| "webhook URL is missing a host".to_owned())?;
    if raw_host.starts_with('[') || raw_host.ends_with(']') {
        return Err("webhook URL must use a DNS hostname, not an IP literal".into());
    }
    let host = raw_host.to_ascii_lowercase();
    if !is_public_dns_hostname(&host) {
        return Err("webhook URL must target a public DNS hostname".into());
    }
    if format == SinkFormat::Discord {
        if !DISCORD_WEBHOOK_HOSTS.contains(&host.as_str()) {
            return Err("discord format requires a discord.com webhook host".into());
        }
        if !is_discord_webhook_path(uri.path()) {
            return Err("discord format requires a /api/webhooks/<id>/<token> path".into());
        }
    }
    Ok((trimmed.to_owned(), host))
}

pub fn redact_webhook_host(url: &str) -> String {
    url.parse::<Uri>()
        .ok()
        .and_then(|uri| uri.host().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_else(|| "<invalid>".to_owned())
}

pub struct PreparedWebhookRequest {
    pub method: Method,
    pub url: String,
    pub host: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

pub fn prepare_webhook_request(
    request: ForgeHttpRequest,
) -> Result<PreparedWebhookRequest, String> {
    let (url, host) = validate_webhook_url(&request.url, SinkFormat::Json)
        .map_err(|_| "webhook URL rejected by security policy".to_owned())?;
    let mut headers = Vec::with_capacity(request.headers.len() + 2);
    let mut has_ct = false;
    for (k, v) in request.headers {
        if k.eq_ignore_ascii_case("host")
            || k.eq_ignore_ascii_case("connection")
            || k.eq_ignore_ascii_case("content-length")
            || k.eq_ignore_ascii_case("user-agent")
        {
            continue;
        }
        if k.eq_ignore_ascii_case("content-type") {
            has_ct = true;
        }
        headers.push((k, v));
    }
    if !has_ct {
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
    }
    headers.push((
        "user-agent".to_owned(),
        concat!("quadratique/", env!("CARGO_PKG_VERSION")).to_owned(),
    ));
    Ok(PreparedWebhookRequest {
        method: request.method,
        url,
        host,
        headers,
        body: request.body.unwrap_or_default(),
    })
}

fn is_public_dns_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || host.ends_with('.') {
        return false;
    }
    if host.parse::<IpAddr>().is_ok() {
        return false;
    }
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".home.arpa")
    {
        return false;
    }
    let mut label_count = 0usize;
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        if bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
            return false;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return false;
        }
        label_count += 1;
    }
    label_count >= 2
}

fn is_discord_webhook_path(path: &str) -> bool {
    let rest = if let Some(after) = path.strip_prefix("/api/webhooks/") {
        after
    } else if let Some(after_v) = path.strip_prefix("/api/v") {
        let Some((ver, tail)) = after_v.split_once("/webhooks/") else {
            return false;
        };
        if ver.is_empty() || !ver.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        tail
    } else {
        return false;
    };
    let mut parts = rest.split('/').filter(|part| !part.is_empty());
    let Some(id) = parts.next() else {
        return false;
    };
    let Some(token) = parts.next() else {
        return false;
    };
    id.bytes().all(|b| b.is_ascii_digit()) && !token.is_empty()
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSink {
    pub id: String,
    pub name: String,
    pub format: SinkFormat,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    pub events: BTreeSet<NotificationEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<i64>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

impl fmt::Debug for StoredSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredSink")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("format", &self.format)
            .field("url_host", &redact_webhook_host(&self.url))
            .field("has_secret", &self.secret.is_some())
            .field("events", &self.events)
            .field("project_id", &self.project_id)
            .field("enabled", &self.enabled)
            .finish()
    }
}

impl StoredSink {
    pub fn summary(&self, projects: &BTreeMap<i64, String>) -> NotificationSinkSummary {
        NotificationSinkSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            format: self.format.as_str().to_owned(),
            url_host: redact_webhook_host(&self.url),
            has_secret: self.secret.is_some(),
            events: self.events.iter().map(|e| e.as_str().to_owned()).collect(),
            project: self.project_id.and_then(|pid| projects.get(&pid).cloned()),
            enabled: self.enabled,
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            created_by: self.created_by.clone(),
            updated_by: self.updated_by.clone(),
        }
    }

    fn into_http_sink(self, http: Arc<dyn ForgeHttpClient>) -> HttpWebhookSink {
        HttpWebhookSink::new(
            self.name,
            self.url,
            self.secret,
            self.events,
            self.project_id,
            self.format.into_formatter(),
            http,
        )
    }
}

pub fn read_stored_sinks(backend: &dyn SqlBackend) -> Result<Vec<StoredSink>, StoreError> {
    let raw = backend
        .query_one(
            "SELECT value FROM meta WHERE key = ?1",
            &[SqlValue::Text(NOTIFICATION_SINKS_META_KEY.into())],
        )?
        .and_then(|row| Cells(&row).opt_text(0));
    let Some(json) = raw else {
        return Ok(Vec::new());
    };
    serde_json::from_str::<Vec<StoredSink>>(&json).map_err(|error| StoreError::InvalidJson {
        what: "notification_sinks",
        message: error.to_string(),
    })
}

pub fn write_stored_sinks(
    backend: &dyn SqlBackend,
    sinks: &[StoredSink],
) -> Result<(), StoreError> {
    let json = serde_json::to_string(sinks).map_err(|error| StoreError::InvalidJson {
        what: "notification_sinks",
        message: error.to_string(),
    })?;
    backend.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
        &[
            SqlValue::Text(NOTIFICATION_SINKS_META_KEY.into()),
            SqlValue::Text(json),
        ],
    )?;
    Ok(())
}

fn read_project_keys(backend: &dyn SqlBackend) -> Result<BTreeMap<i64, String>, StoreError> {
    let rows = backend.query("SELECT id, key FROM projects", &[])?;
    Ok(rows
        .iter()
        .map(|row| {
            let cells = Cells(row);
            (cells.int(0), cells.text(1))
        })
        .collect())
}

fn require_project_id(backend: &dyn SqlBackend, key: &str) -> Result<i64, NotificationStoreError> {
    resolve_live_project_id(backend, key)?.ok_or_else(|| NotificationStoreError::NotFound {
        kind: Kind::Project,
        id: key.to_owned(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotificationCommit {
    pub seq: i64,
    pub hash: String,
    pub operation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotificationIssue {
    pub id: String,
    pub project: String,
    pub title: String,
    pub status: String,
    pub priority: i64,
    pub labels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Notification {
    pub event: NotificationEvent,
    pub commit: NotificationCommit,
    pub at: String,
    pub actor: Value,
    pub issue: NotificationIssue,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip)]
    pub project_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormattedPayload {
    pub content_type: &'static str,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

pub trait WebhookFormatter: Send + Sync {
    fn kind(&self) -> &'static str;
    fn format(&self, notification: &Notification) -> FormattedPayload;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct JsonWebhookFormatter;

impl WebhookFormatter for JsonWebhookFormatter {
    fn kind(&self) -> &'static str {
        "json"
    }

    fn format(&self, notification: &Notification) -> FormattedPayload {
        let body = serde_json::to_string(notification).unwrap_or_else(|_| "{}".to_owned());
        FormattedPayload {
            content_type: "application/json",
            headers: vec![(
                EVENT_HEADER.to_owned(),
                notification.event.as_str().to_owned(),
            )],
            body,
        }
    }
}

pub trait NotificationSink: Send + Sync {
    fn name(&self) -> &str;
    fn accepts(&self, event: NotificationEvent) -> bool;
    fn accepts_project(&self, _project_id: Option<i64>) -> bool {
        true
    }
    fn deliver<'a>(&'a self, notification: &'a Notification) -> BoxFuture<'a, Result<(), String>>;
}

pub struct HttpWebhookSink {
    name: String,
    url: String,
    url_host: String,
    secret: Option<String>,
    events: BTreeSet<NotificationEvent>,
    project_id: Option<i64>,
    formatter: Box<dyn WebhookFormatter>,
    http: Arc<dyn ForgeHttpClient>,
}

impl HttpWebhookSink {
    pub fn new(
        name: String,
        url: String,
        secret: Option<String>,
        events: BTreeSet<NotificationEvent>,
        project_id: Option<i64>,
        formatter: Box<dyn WebhookFormatter>,
        http: Arc<dyn ForgeHttpClient>,
    ) -> Self {
        let url_host = redact_webhook_host(&url);
        Self {
            name,
            url,
            url_host,
            secret,
            events,
            project_id,
            formatter,
            http,
        }
    }

    pub fn send_status<'a>(
        &'a self,
        notification: &'a Notification,
    ) -> BoxFuture<'a, Result<u16, String>> {
        Box::pin(async move {
            let formatted = self.formatter.format(notification);
            let mut headers = Vec::with_capacity(formatted.headers.len() + 2);
            headers.push(("Content-Type".to_owned(), formatted.content_type.to_owned()));
            headers.extend(formatted.headers);
            if let Some(secret) = &self.secret {
                headers.push((
                    SIGNATURE_HEADER.to_owned(),
                    sign_webhook_payload(secret, formatted.body.as_bytes()),
                ));
            }
            let request = ForgeHttpRequest {
                method: Method::POST,
                url: self.url.clone(),
                headers,
                body: Some(formatted.body),
            };
            let response = self
                .http
                .send(request)
                .await
                .map_err(|_| format!("delivery failed ({})", self.url_host))?;
            Ok(response.status)
        })
    }
}

impl NotificationSink for HttpWebhookSink {
    fn name(&self) -> &str {
        &self.name
    }

    fn accepts(&self, event: NotificationEvent) -> bool {
        self.events.contains(&event)
    }

    fn accepts_project(&self, project_id: Option<i64>) -> bool {
        match self.project_id {
            Some(expected) => project_id == Some(expected),
            None => true,
        }
    }

    fn deliver<'a>(&'a self, notification: &'a Notification) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let status = self.send_status(notification).await?;
            if (200..300).contains(&status) {
                Ok(())
            } else {
                Err(format!("HTTP {status} ({})", self.url_host))
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryError {
    pub sink: String,
    pub event: NotificationEvent,
    pub issue_id: String,
    pub message: String,
}

impl fmt::Display for DeliveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} sink for {} on {}: {}",
            self.sink, self.event, self.issue_id, self.message
        )
    }
}

pub fn sign_webhook_payload(secret: &str, body: &[u8]) -> String {
    format!(
        "sha256={}",
        hex_lower(&hmac_sha256(secret.as_bytes(), body))
    )
}

#[derive(Clone)]
pub struct Notifier {
    sinks: Vec<Arc<dyn NotificationSink>>,
    accepted_events: BTreeSet<NotificationEvent>,
    public_origin: Arc<OnceLock<Origin>>,
}

impl Notifier {
    pub fn new(
        sinks: Vec<Arc<dyn NotificationSink>>,
        public_origin: Arc<OnceLock<Origin>>,
    ) -> Self {
        let accepted_events = DEFAULT_NOTIFICATION_EVENTS
            .into_iter()
            .filter(|event| sinks.iter().any(|sink| sink.accepts(*event)))
            .collect();
        Self {
            sinks,
            accepted_events,
            public_origin,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sinks.is_empty() || self.accepted_events.is_empty()
    }

    pub fn may_trigger(&self, commit: &Commit) -> bool {
        if self.is_empty() {
            return false;
        }
        if commit.operation == CHECKS_FAILED_OPERATION
            && self
                .accepted_events
                .contains(&NotificationEvent::ChecksFailed)
        {
            return true;
        }
        let Some(delta) = commit.delta.as_deref() else {
            return false;
        };
        delta.issues.iter().any(|change| {
            let Some(after) = change.after.as_ref() else {
                return false;
            };
            let before = change.before.as_ref();
            (self
                .accepted_events
                .contains(&NotificationEvent::HumanAssigned)
                && is_human_assigned_change(before, after))
                || (self
                    .accepted_events
                    .contains(&NotificationEvent::DecisionNeeded)
                    && is_decision_needed_added(before, after))
                || (self
                    .accepted_events
                    .contains(&NotificationEvent::ReviewRequested)
                    && before.is_none_or(|prev| prev.status != after.status))
        })
    }

    pub fn detect(&self, commit: &Commit, board: &BoardSnapshotState) -> Vec<Notification> {
        if self.is_empty() {
            return Vec::new();
        }
        detect_notifications(
            commit,
            board,
            &self.accepted_events,
            self.public_origin.get(),
        )
    }

    pub fn detect_with_backend(
        &self,
        commit: &Commit,
        backend: &dyn SqlBackend,
    ) -> Result<Vec<Notification>, StoreError> {
        if !self.may_trigger(commit) {
            return Ok(Vec::new());
        }
        let projects: BTreeMap<i64, Project> = read_all_projects(backend)?
            .into_iter()
            .map(|(id, row)| (id, row.to_project()))
            .collect();
        Ok(detect_notifications_with(
            commit,
            &projects,
            |display_id| read_single_issue_snapshot(backend, &projects, display_id),
            &self.accepted_events,
            self.public_origin.get(),
        ))
    }

    pub async fn deliver(&self, notification: &Notification) -> Vec<DeliveryError> {
        let mut errors = Vec::new();
        for sink in &self.sinks {
            if !sink.accepts(notification.event) || !sink.accepts_project(notification.project_id) {
                continue;
            }
            if let Err(message) = sink.deliver(notification).await {
                errors.push(DeliveryError {
                    sink: sink.name().to_owned(),
                    event: notification.event,
                    issue_id: notification.issue.id.clone(),
                    message,
                });
            }
        }
        errors
    }

    pub async fn deliver_all(&self, notifications: Vec<Notification>) -> Vec<DeliveryError> {
        let mut errors = Vec::new();
        for notification in &notifications {
            errors.extend(self.deliver(notification).await);
        }
        errors
    }
}

pub struct NotificationHub {
    store: Store,
    http: Arc<dyn ForgeHttpClient>,
    public_origin: Arc<OnceLock<Origin>>,
    cache: RwLock<Option<Arc<Notifier>>>,
}

impl NotificationHub {
    pub fn new(
        store: Store,
        http: Arc<dyn ForgeHttpClient>,
        public_origin: Arc<OnceLock<Origin>>,
    ) -> Self {
        Self {
            store,
            http,
            public_origin,
            cache: RwLock::new(None),
        }
    }

    fn build_notifier(&self, stored: &[StoredSink]) -> Arc<Notifier> {
        let sinks = stored
            .iter()
            .filter(|sink| sink.enabled)
            .cloned()
            .map(|sink| {
                Arc::new(sink.into_http_sink(Arc::clone(&self.http))) as Arc<dyn NotificationSink>
            })
            .collect();
        Arc::new(Notifier::new(sinks, Arc::clone(&self.public_origin)))
    }

    fn replace_cache(&self, stored: &[StoredSink]) {
        let notifier = self.build_notifier(stored);
        let mut guard = self.cache.write().unwrap_or_else(PoisonError::into_inner);
        *guard = Some(notifier);
    }

    pub fn cached_notifier(&self) -> Option<Arc<Notifier>> {
        self.cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn cache_if_empty(&self, stored: &[StoredSink]) -> Arc<Notifier> {
        let notifier = self.build_notifier(stored);
        let mut guard = self.cache.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = guard.as_ref() {
            return Arc::clone(existing);
        }
        *guard = Some(Arc::clone(&notifier));
        notifier
    }

    pub fn sync_notifier_from_backend(
        &self,
        backend: &dyn SqlBackend,
    ) -> Result<Arc<Notifier>, StoreError> {
        if let Some(existing) = self.cached_notifier() {
            return Ok(existing);
        }
        let stored = read_stored_sinks(backend)?;
        Ok(self.cache_if_empty(&stored))
    }

    pub async fn current_notifier(&self) -> Result<Arc<Notifier>, StoreError> {
        if let Some(existing) = self.cached_notifier() {
            return Ok(existing);
        }
        let stored = self.store.unversioned_read(read_stored_sinks).await?;
        Ok(self.cache_if_empty(&stored))
    }

    pub async fn disable_all_on_import(&self) -> Result<(), StoreError> {
        let now = format_utc_seconds(Timestamp::now());
        let updated = self
            .store
            .unversioned_write(move |db| {
                let mut sinks = read_stored_sinks(db)?;
                if !sinks.is_empty() {
                    for sink in &mut sinks {
                        sink.enabled = false;
                        sink.project_id = None;
                        sink.updated_at = now.clone();
                    }
                    write_stored_sinks(db, &sinks)?;
                }
                Ok::<_, StoreError>(sinks)
            })
            .await?;
        self.replace_cache(&updated);
        Ok(())
    }

    pub async fn list(&self) -> Result<Vec<NotificationSinkSummary>, NotificationStoreError> {
        let (sinks, projects) = self
            .store
            .unversioned_read(|db| {
                Ok::<_, StoreError>((read_stored_sinks(db)?, read_project_keys(db)?))
            })
            .await
            .map_err(|e| NotificationStoreError::Defect(e.to_string()))?;
        let mut items: Vec<_> = sinks.iter().map(|s| s.summary(&projects)).collect();
        items.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        Ok(items)
    }

    pub async fn create(
        &self,
        actor_name: Option<String>,
        input: CreateNotificationSink,
    ) -> Result<NotificationSinkSummary, NotificationStoreError> {
        let format = input.format.unwrap_or_default();
        let (url, _) = validate_webhook_url(&input.url, format)
            .map_err(NotificationStoreError::InvalidWebhookUrl)?;
        let events = collect_event_set(input.events)?;
        let secret = non_empty_trimmed(input.secret.as_deref());
        let enabled = input.enabled.unwrap_or(true);
        let id = format!(
            "snk_{}",
            random_secret(12).map_err(|e| NotificationStoreError::Defect(e.to_string()))?
        );
        let now = format_utc_seconds(Timestamp::now());
        let name = input.name;
        let project_key = input.project;

        let (summary, all_sinks) = self
            .store
            .unversioned_write(move |db| {
                let mut sinks = read_stored_sinks(db)?;
                if sinks.len() >= MAX_NOTIFICATION_SINKS {
                    return Err(NotificationStoreError::TooManySinks(MAX_NOTIFICATION_SINKS));
                }
                if sinks.iter().any(|s| s.name == name) {
                    return Err(NotificationStoreError::NameTaken(name));
                }
                let project_id = project_key
                    .as_deref()
                    .map(|key| require_project_id(db, key))
                    .transpose()?;
                let sink = StoredSink {
                    id,
                    name,
                    format,
                    url,
                    secret,
                    events,
                    project_id,
                    enabled,
                    created_at: now.clone(),
                    updated_at: now,
                    created_by: actor_name.clone(),
                    updated_by: actor_name,
                };
                let projects = read_project_keys(db)?;
                let summary = sink.summary(&projects);
                sinks.push(sink);
                write_stored_sinks(db, &sinks)?;
                Ok((summary, sinks))
            })
            .await?;

        self.replace_cache(&all_sinks);
        Ok(summary)
    }

    pub async fn update(
        &self,
        actor_name: Option<String>,
        input: UpdateNotificationSink,
    ) -> Result<NotificationSinkSummary, NotificationStoreError> {
        let format_override = input.format;
        let events_override = match input.events {
            Some(list) => Some(collect_event_set(Some(list))?),
            None => None,
        };
        let now = format_utc_seconds(Timestamp::now());

        let (summary, all_sinks) = self
            .store
            .unversioned_write(move |db| {
                let mut sinks = read_stored_sinks(db)?;
                let Some(pos) = sinks.iter().position(|s| s.id == input.id) else {
                    return Err(NotificationStoreError::NotFound {
                        kind: Kind::Notification,
                        id: input.id,
                    });
                };
                if let Some(ref new_name) = input.name
                    && sinks
                        .iter()
                        .enumerate()
                        .any(|(i, s)| i != pos && &s.name == new_name)
                {
                    return Err(NotificationStoreError::NameTaken(new_name.clone()));
                }

                let next_format = format_override.unwrap_or(sinks[pos].format);
                let next_url = match input.url.as_deref() {
                    Some(raw) => {
                        let (validated, _) = validate_webhook_url(raw, next_format)
                            .map_err(NotificationStoreError::InvalidWebhookUrl)?;
                        validated
                    }
                    None => {
                        if format_override.is_some() {
                            validate_webhook_url(&sinks[pos].url, next_format)
                                .map_err(NotificationStoreError::InvalidWebhookUrl)?;
                        }
                        sinks[pos].url.clone()
                    }
                };
                let next_project_id = if input.clear_project {
                    None
                } else if let Some(ref key) = input.project {
                    Some(require_project_id(db, key)?)
                } else {
                    sinks[pos].project_id
                };

                let sink = &mut sinks[pos];
                if let Some(new_name) = input.name {
                    sink.name = new_name;
                }
                sink.format = next_format;
                sink.url = next_url;
                if input.clear_secret {
                    sink.secret = None;
                } else if input.secret.is_some() {
                    sink.secret = non_empty_trimmed(input.secret.as_deref());
                }
                if let Some(events) = events_override {
                    sink.events = events;
                }
                sink.project_id = next_project_id;
                if let Some(enabled) = input.enabled {
                    sink.enabled = enabled;
                }
                sink.updated_at = now;
                sink.updated_by = actor_name;

                let projects = read_project_keys(db)?;
                let summary = sink.summary(&projects);
                write_stored_sinks(db, &sinks)?;
                Ok((summary, sinks))
            })
            .await?;

        self.replace_cache(&all_sinks);
        Ok(summary)
    }

    pub async fn delete(&self, id: &str) -> Result<bool, NotificationStoreError> {
        let target = id.to_owned();
        let all_sinks = self
            .store
            .unversioned_write(move |db| {
                let mut sinks = read_stored_sinks(db)?;
                let before = sinks.len();
                sinks.retain(|s| s.id != target);
                if sinks.len() == before {
                    return Err(NotificationStoreError::NotFound {
                        kind: Kind::Notification,
                        id: target,
                    });
                }
                write_stored_sinks(db, &sinks)?;
                Ok(sinks)
            })
            .await?;
        self.replace_cache(&all_sinks);
        Ok(true)
    }

    pub async fn test(
        &self,
        actor_name: Option<String>,
        id: &str,
    ) -> Result<NotificationTestResult, NotificationStoreError> {
        let target = id.to_owned();
        let stored =
            self.store
                .unversioned_read(move |db| {
                    let sinks = read_stored_sinks(db)?;
                    sinks.into_iter().find(|s| s.id == target).ok_or(
                        NotificationStoreError::NotFound {
                            kind: Kind::Notification,
                            id: target,
                        },
                    )
                })
                .await?;

        let event = stored
            .events
            .iter()
            .next()
            .copied()
            .unwrap_or(NotificationEvent::ReviewRequested);
        let sink_id = stored.id.clone();
        let http_sink = stored.into_http_sink(Arc::clone(&self.http));
        let actor_label = actor_name.unwrap_or_else(|| "admin".into());
        let notification = Notification {
            event,
            commit: NotificationCommit {
                seq: 0,
                hash: "0000000".into(),
                operation: "notification.test".into(),
                reason: Some("Synthetic test notification".into()),
            },
            at: format_utc_seconds(Timestamp::now()),
            actor: serde_json::json!({ "kind": "human", "name": actor_label }),
            issue: NotificationIssue {
                id: "TEST-1".into(),
                project: "TEST".into(),
                title: "Test notification from Quadratique".into(),
                status: "in-review".into(),
                priority: 3,
                labels: Vec::new(),
                assignee: None,
            },
            url: issue_url(self.public_origin.get(), "TEST-1"),
            project_id: None,
        };

        match http_sink.send_status(&notification).await {
            Ok(status) => Ok(NotificationTestResult {
                id: sink_id,
                delivered: (200..300).contains(&status),
                status: Some(status),
            }),
            Err(_) => Ok(NotificationTestResult {
                id: sink_id,
                delivered: false,
                status: None,
            }),
        }
    }
}

impl From<StoreError> for NotificationStoreError {
    fn from(error: StoreError) -> Self {
        NotificationStoreError::Defect(error.to_string())
    }
}

fn collect_event_set(
    raw: Option<Vec<NotificationEvent>>,
) -> Result<BTreeSet<NotificationEvent>, NotificationStoreError> {
    let Some(list) = raw else {
        return Ok(NotificationEvent::default_set());
    };
    let set: BTreeSet<NotificationEvent> = list.into_iter().collect();
    if set.is_empty() {
        return Err(NotificationStoreError::Defect(
            "notification event filter must specify at least one valid event".into(),
        ));
    }
    Ok(set)
}

pub fn detect_notifications(
    commit: &Commit,
    board: &BoardSnapshotState,
    enabled: &BTreeSet<NotificationEvent>,
    public_origin: Option<&Origin>,
) -> Vec<Notification> {
    detect_notifications_with(
        commit,
        &board.projects,
        |display_id| {
            board
                .resolve_issue_id(display_id)
                .and_then(|id| board.issues.get(&id).cloned())
        },
        enabled,
        public_origin,
    )
}

fn detect_notifications_with(
    commit: &Commit,
    projects: &BTreeMap<i64, Project>,
    lookup_issue: impl Fn(&str) -> Option<IssueSnapshot>,
    enabled: &BTreeSet<NotificationEvent>,
    public_origin: Option<&Origin>,
) -> Vec<Notification> {
    if enabled.is_empty() {
        return Vec::new();
    }

    let actor = parse_actor_value(&commit.author);
    let commit_meta = NotificationCommit {
        seq: commit.seq,
        hash: commit.hash.clone(),
        operation: commit.operation.clone(),
        reason: commit.reason.clone(),
    };
    let is_checks_failed = commit.operation == CHECKS_FAILED_OPERATION
        && enabled.contains(&NotificationEvent::ChecksFailed);

    let mut out = Vec::new();
    let mut emitted_checks_failed: BTreeSet<String> = BTreeSet::new();

    if let Some(delta) = commit.delta.as_deref() {
        for change in &delta.issues {
            let Some(after) = change.after.as_ref() else {
                continue;
            };
            let project = resolve_project(after.project_id, projects, delta);
            let issue = build_notification_issue(after, project);
            let url = issue_url(public_origin, &issue.id);

            for event in triggered_events_for_delta(change, project, enabled, is_checks_failed) {
                if event == NotificationEvent::ChecksFailed {
                    emitted_checks_failed.insert(issue.id.clone());
                }
                out.push(Notification {
                    event,
                    commit: commit_meta.clone(),
                    at: commit.at.clone(),
                    actor: actor.clone(),
                    issue: issue.clone(),
                    url: url.clone(),
                    project_id: Some(after.project_id),
                });
            }
        }
    }

    if is_checks_failed {
        for display_id in &commit.issues {
            if emitted_checks_failed.contains(display_id) {
                continue;
            }
            let (issue, project_id) = if let Some(snap) = lookup_issue(display_id) {
                let project = projects.get(&snap.project_id);
                (
                    build_notification_issue(&snap, project),
                    Some(snap.project_id),
                )
            } else {
                let project_key = display_id
                    .split_once('-')
                    .map(|(k, _)| k.to_owned())
                    .or_else(|| commit.projects.first().cloned())
                    .unwrap_or_default();
                let pid = find_project_by_key(projects, &project_key).map(|p| p.id);
                (
                    NotificationIssue {
                        id: display_id.clone(),
                        project: project_key,
                        title: display_id.clone(),
                        status: "unknown".into(),
                        priority: 0,
                        labels: Vec::new(),
                        assignee: None,
                    },
                    pid,
                )
            };
            let url = issue_url(public_origin, &issue.id);
            out.push(Notification {
                event: NotificationEvent::ChecksFailed,
                commit: commit_meta.clone(),
                at: commit.at.clone(),
                actor: actor.clone(),
                issue,
                url,
                project_id,
            });
        }
    }

    out
}

fn find_project_by_key<'a>(projects: &'a BTreeMap<i64, Project>, key: &str) -> Option<&'a Project> {
    projects
        .values()
        .find(|p| p.key == key || p.old_keys.iter().any(|old| old == key))
}

fn read_single_issue_snapshot(
    backend: &dyn SqlBackend,
    projects: &BTreeMap<i64, Project>,
    display_id: &str,
) -> Option<IssueSnapshot> {
    let (key, number) = parse_issue_key_number(display_id)?;
    let project = find_project_by_key(projects, key)?;
    read_slim_issue_by_project_number(backend, project.id, number)
        .ok()
        .flatten()
        .map(|slim| IssueSnapshot::from(&slim))
}

fn triggered_events_for_delta(
    change: &IssueDelta,
    project: Option<&Project>,
    enabled: &BTreeSet<NotificationEvent>,
    is_checks_failed: bool,
) -> Vec<NotificationEvent> {
    let Some(after) = change.after.as_ref() else {
        return Vec::new();
    };
    let before = change.before.as_ref();
    let mut events = Vec::new();

    if enabled.contains(&NotificationEvent::HumanAssigned)
        && is_human_assigned_change(before, after)
    {
        events.push(NotificationEvent::HumanAssigned);
    }

    if enabled.contains(&NotificationEvent::DecisionNeeded)
        && is_decision_needed_added(before, after)
    {
        events.push(NotificationEvent::DecisionNeeded);
    }

    if enabled.contains(&NotificationEvent::ReviewRequested)
        && let Some(review_status) = project.and_then(review_status_of)
        && after.status == review_status
        && before.is_none_or(|prev| prev.status != review_status)
    {
        events.push(NotificationEvent::ReviewRequested);
    }

    if is_checks_failed {
        events.push(NotificationEvent::ChecksFailed);
    }

    events
}

fn resolve_project<'a>(
    project_id: i64,
    projects: &'a BTreeMap<i64, Project>,
    delta: &'a crate::store::ChangedDelta,
) -> Option<&'a Project> {
    projects.get(&project_id).or_else(|| {
        delta
            .projects
            .iter()
            .find(|p| p.project_id == project_id)
            .and_then(|p| p.after.as_ref())
    })
}

fn review_status_of(project: &Project) -> Option<String> {
    serde_json::from_str::<Moves>(&project.workflow.moves)
        .ok()
        .map(|moves| moves.review)
}

fn parse_assignee(raw: &str) -> Option<Assignee> {
    serde_json::from_str::<Assignee>(raw).ok()
}

fn is_human_assigned_change(before: Option<&IssueSnapshot>, after: &IssueSnapshot) -> bool {
    let after_assignee = after.assignee.as_deref().and_then(parse_assignee);
    if !matches!(after_assignee, Some(Assignee::Human { .. })) {
        return false;
    }
    let before_assignee = before
        .and_then(|b| b.assignee.as_deref())
        .and_then(parse_assignee);
    before_assignee != after_assignee
}

fn has_decision_needed_label(labels: &[String]) -> bool {
    labels
        .iter()
        .any(|label| label.eq_ignore_ascii_case(DECISION_NEEDED_LABEL))
}

fn is_decision_needed_added(before: Option<&IssueSnapshot>, after: &IssueSnapshot) -> bool {
    has_decision_needed_label(&after.labels)
        && !before.is_some_and(|b| has_decision_needed_label(&b.labels))
}

fn build_notification_issue(
    snapshot: &IssueSnapshot,
    project: Option<&Project>,
) -> NotificationIssue {
    let project_key = project
        .map(|p| p.key.clone())
        .unwrap_or_else(|| format!("PROJECT-{}", snapshot.project_id));
    let id = format!("{project_key}-{}", snapshot.number);
    NotificationIssue {
        id,
        project: project_key,
        title: snapshot.title.clone(),
        status: snapshot.status.clone(),
        priority: snapshot.priority,
        labels: snapshot.labels.clone(),
        assignee: snapshot.assignee.as_deref().and_then(parse_assignee),
    }
}

fn issue_url(public_origin: Option<&Origin>, issue_id: &str) -> Option<String> {
    public_origin.map(|origin| format!("{origin}/issues/{issue_id}"))
}

fn parse_actor_value(raw: &str) -> Value {
    serde_json::from_str::<Value>(raw).unwrap_or_else(|_| Value::String(raw.to_owned()))
}

pub(super) fn format_actor_label(actor: &Value) -> String {
    if let Ok(parsed) = serde_json::from_value::<Actor>(actor.clone()) {
        return parsed.name;
    }
    actor
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| actor.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_owned()
}

pub(super) fn format_assignee_label(assignee: Option<&Assignee>) -> String {
    match assignee {
        Some(Assignee::Human { user: Some(user) }) => format!("human ({user})"),
        Some(Assignee::Human { user: None }) => "human".to_owned(),
        Some(Assignee::Agent { role }) => format!("agent ({role})"),
        None => "unassigned".to_owned(),
    }
}

pub(super) fn format_priority(priority: i64) -> &'static str {
    match priority {
        1 => "Urgent (P1)",
        2 => "High (P2)",
        3 => "Medium (P3)",
        4 => "Low (P4)",
        _ => "None",
    }
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() && max_chars > 1 {
        let mut trimmed: String = taken.chars().take(max_chars - 1).collect();
        trimmed.push('…');
        trimmed
    } else {
        taken
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Arc, Mutex, OnceLock};

    use futures::future::BoxFuture;
    use serde_json::{Value, json};

    use super::*;
    use crate::auth::csrf::Origin;
    use crate::forge::crypto::verify_hmac_sha256_hex;
    use crate::forge::{ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse};
    use crate::store::{
        BoardSnapshotState, ChangedDelta, Claim, Commit, IssueDelta, IssueSnapshot, Project,
        Workflow, WorkflowStatus,
    };

    type MockHttpHandler =
        Box<dyn Fn(&ForgeHttpRequest) -> Result<ForgeHttpResponse, String> + Send + Sync>;

    struct MockHttp {
        requests: Mutex<Vec<ForgeHttpRequest>>,
        handler: MockHttpHandler,
    }

    impl MockHttp {
        fn with_handler(
            handler: impl Fn(&ForgeHttpRequest) -> Result<ForgeHttpResponse, String>
            + Send
            + Sync
            + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                requests: Mutex::new(Vec::new()),
                handler: Box::new(handler),
            })
        }

        fn recorded(&self) -> Vec<ForgeHttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl ForgeHttpClient for MockHttp {
        fn send<'a>(
            &'a self,
            request: ForgeHttpRequest,
        ) -> BoxFuture<'a, Result<ForgeHttpResponse, String>> {
            Box::pin(async move {
                self.requests.lock().unwrap().push(request.clone());
                (self.handler)(&request)
            })
        }
    }

    struct RecordingSink {
        name: &'static str,
        events: BTreeSet<NotificationEvent>,
        project_id: Option<i64>,
        received: Mutex<Vec<Notification>>,
    }

    impl NotificationSink for RecordingSink {
        fn name(&self) -> &str {
            self.name
        }

        fn accepts(&self, event: NotificationEvent) -> bool {
            self.events.contains(&event)
        }

        fn accepts_project(&self, project_id: Option<i64>) -> bool {
            match self.project_id {
                Some(expected) => project_id == Some(expected),
                None => true,
            }
        }

        fn deliver<'a>(
            &'a self,
            notification: &'a Notification,
        ) -> BoxFuture<'a, Result<(), String>> {
            let item = notification.clone();
            Box::pin(async move {
                self.received.lock().unwrap().push(item);
                Ok(())
            })
        }
    }

    fn sample_project(id: i64, key: &str, review_status: &str) -> Project {
        Project {
            id,
            key: key.into(),
            old_keys: Vec::new(),
            name: format!("{key} Project"),
            repository: None,
            remote: None,
            default_branch: "main".into(),
            extra: "{}".into(),
            workflow: Workflow {
                statuses: vec![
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
                        key: review_status.into(),
                        name: "In Review".into(),
                        category: "started".into(),
                    },
                    WorkflowStatus {
                        key: "done".into(),
                        name: "Done".into(),
                        category: "completed".into(),
                    },
                ],
                moves: json!({
                    "claim": "in-progress",
                    "review": review_status,
                    "merge": "done",
                    "release": "todo",
                })
                .to_string(),
            },
        }
    }

    fn sample_issue(id: i64, project_id: i64, number: i64) -> IssueSnapshot {
        IssueSnapshot {
            issue_id: id,
            project_id,
            number,
            title: "Ship webhook alerts".into(),
            status: "todo".into(),
            priority: 2,
            assignee: None,
            parent_id: None,
            milestone: None,
            order: 1.0,
            due: None,
            labels: Vec::new(),
            claim: None,
            last_claim_branch: None,
            revision: 1,
            updated_at: "2026-04-17T12:00:00Z".into(),
        }
    }

    fn sample_commit(
        seq: i64,
        operation: &str,
        reason: Option<&str>,
        issues: Vec<String>,
        delta: Option<ChangedDelta>,
    ) -> Commit {
        Commit {
            seq,
            hash: format!("{seq:07x}"),
            at: "2026-04-17T12:00:00Z".into(),
            author: r#"{"kind":"agent","name":"claude-code@feat"}"#.into(),
            operation: operation.into(),
            reason: reason.map(str::to_owned),
            branch: Some("feat/notify".into()),
            worktree: None,
            projects: vec!["OBS".into()],
            issues,
            delta: delta.map(Arc::new),
        }
    }

    fn sample_board(project: Project, issue: IssueSnapshot) -> BoardSnapshotState {
        let mut projects = BTreeMap::new();
        projects.insert(project.id, project);
        let mut issues = BTreeMap::new();
        issues.insert(issue.issue_id, issue);
        BoardSnapshotState {
            seq: 1,
            projects,
            issues,
            relations: BTreeSet::new(),
        }
    }

    #[test]
    fn webhook_url_validation_enforces_https_public_host_and_discord_rules() {
        assert!(validate_webhook_url("https://hooks.example.com/events", SinkFormat::Json).is_ok());
        assert!(
            validate_webhook_url("https://hooks.example.com:443/events?a=1", SinkFormat::Json)
                .is_ok()
        );
        assert!(
            validate_webhook_url(
                "https://discord.com/api/webhooks/123456789/secret-token",
                SinkFormat::Discord
            )
            .is_ok()
        );
        assert!(
            validate_webhook_url(
                "https://canary.discord.com/api/v10/webhooks/123456789/secret-token",
                SinkFormat::Discord
            )
            .is_ok()
        );

        for bad in [
            "http://hooks.example.com/events",
            "http://127.0.0.1:8080/hook",
            "https://127.0.0.1/hook",
            "https://[::1]/hook",
            "https://localhost/hook",
            "https://service.local/hook",
            "https://db.internal/hook",
            "https://hooks.example.com:8443/hook",
            "https://user:pass@hooks.example.com/hook",
            "https://hooks.example.com/hook#frag",
            "https://singlelabel/hook",
        ] {
            assert!(
                validate_webhook_url(bad, SinkFormat::Json).is_err(),
                "expected {bad:?} to be rejected"
            );
        }

        assert!(
            validate_webhook_url(
                "https://evil.example.com/api/webhooks/1/tok",
                SinkFormat::Discord
            )
            .is_err()
        );
        assert!(
            validate_webhook_url("https://discord.com/not-a-webhook", SinkFormat::Discord).is_err()
        );
        assert_eq!(
            redact_webhook_host("https://discord.com/api/webhooks/12345/super-secret-token"),
            "discord.com"
        );
    }

    #[test]
    fn routine_claim_and_unchanged_fields_emit_nothing() {
        let project = sample_project(1, "OBS", "in-review");
        let before = sample_issue(10, 1, 7);
        let mut after = before.clone();
        after.status = "in-progress".into();
        after.claim = Some(Claim {
            holder: r#"{"kind":"agent","name":"codex"}"#.into(),
            branch: "feat/x".into(),
            worktree: "/tmp/wt".into(),
            machine: None,
            since: "2026-04-17T12:00:00Z".into(),
        });
        let commit = sample_commit(
            2,
            "issue.claim",
            None,
            vec!["OBS-7".into()],
            Some(ChangedDelta {
                projects: Vec::new(),
                issues: vec![IssueDelta {
                    issue_id: 10,
                    before: Some(before),
                    after: Some(after.clone()),
                    fields: vec!["status".into(), "claim".into()],
                }],
                relations_added: Vec::new(),
                relations_removed: Vec::new(),
                saved_views: None,
            }),
        );
        let board = sample_board(project, after);
        let found = detect_notifications(&commit, &board, &NotificationEvent::default_set(), None);
        assert!(found.is_empty(), "expected no notifications, got {found:?}");
    }

    #[test]
    fn human_assigned_decision_needed_and_review_requested_fire_only_on_transitions() {
        let project = sample_project(1, "OBS", "in-review");
        let before = sample_issue(10, 1, 4);
        let mut after = before.clone();
        after.status = "in-review".into();
        after.assignee = Some(r#"{"kind":"human","user":"heb"}"#.into());
        after.labels = vec!["decision-needed".into(), "backend".into()];

        let commit = sample_commit(
            3,
            "issue.update",
            Some("Needs architecture call"),
            vec!["OBS-4".into()],
            Some(ChangedDelta {
                projects: Vec::new(),
                issues: vec![IssueDelta {
                    issue_id: 10,
                    before: Some(before),
                    after: Some(after.clone()),
                    fields: vec!["status".into(), "assignee".into(), "labels".into()],
                }],
                relations_added: Vec::new(),
                relations_removed: Vec::new(),
                saved_views: None,
            }),
        );
        let origin = Origin::parse("https://board.observerly.com").unwrap();
        let board = sample_board(project.clone(), after.clone());
        let found = detect_notifications(
            &commit,
            &board,
            &NotificationEvent::default_set(),
            Some(&origin),
        );
        let events: Vec<_> = found.iter().map(|n| n.event).collect();
        assert_eq!(
            events,
            vec![
                NotificationEvent::HumanAssigned,
                NotificationEvent::DecisionNeeded,
                NotificationEvent::ReviewRequested,
            ]
        );
        assert_eq!(
            found[0].url.as_deref(),
            Some("https://board.observerly.com/issues/OBS-4")
        );
        assert_eq!(found[0].project_id, Some(1));

        let mut after_edit = after.clone();
        after_edit.title = "Edited title while still in review".into();
        let repeat_commit = sample_commit(
            4,
            "issue.update",
            None,
            vec!["OBS-4".into()],
            Some(ChangedDelta {
                projects: Vec::new(),
                issues: vec![IssueDelta {
                    issue_id: 10,
                    before: Some(after),
                    after: Some(after_edit.clone()),
                    fields: vec!["title".into()],
                }],
                relations_added: Vec::new(),
                relations_removed: Vec::new(),
                saved_views: None,
            }),
        );
        let board2 = sample_board(project, after_edit);
        let repeat = detect_notifications(
            &repeat_commit,
            &board2,
            &NotificationEvent::default_set(),
            Some(&origin),
        );
        assert!(
            repeat.is_empty(),
            "expected no duplicate alerts: {repeat:?}"
        );
    }

    #[test]
    fn checks_failed_emits_notification_even_without_issue_delta() {
        let project = sample_project(1, "OBS", "in-review");
        let issue = sample_issue(10, 1, 9);
        let commit = sample_commit(
            5,
            CHECKS_FAILED_OPERATION,
            Some("CI workflow build failed on main"),
            vec!["OBS-9".into()],
            None,
        );
        let board = sample_board(project, issue);
        let found = detect_notifications(&commit, &board, &NotificationEvent::default_set(), None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].event, NotificationEvent::ChecksFailed);
        assert_eq!(found[0].issue.id, "OBS-9");
        assert_eq!(found[0].project_id, Some(1));
    }

    #[test]
    fn http_webhook_sink_delivers_signed_json_and_discord_embeds_and_redacts_errors() {
        let http = MockHttp::with_handler(|req| {
            if req.url.contains("fail-host") {
                return Err(format!("secret url leak {}", req.url));
            }
            if req.url.contains("status-500") {
                return Ok(ForgeHttpResponse {
                    status: 500,
                    headers: Vec::new(),
                    body: "internal secret stack trace".into(),
                });
            }
            Ok(ForgeHttpResponse {
                status: 204,
                headers: Vec::new(),
                body: String::new(),
            })
        });
        let origin = Arc::new(OnceLock::new());
        let _ = origin.set(Origin::parse("https://board.observerly.com").unwrap());

        let json_sink = Arc::new(HttpWebhookSink::new(
            "ci-json".into(),
            "https://hooks.example.com/quadratique".into(),
            Some("top-secret-key".into()),
            NotificationEvent::default_set(),
            None,
            SinkFormat::Json.into_formatter(),
            Arc::clone(&http) as Arc<dyn ForgeHttpClient>,
        ));
        let discord_sink = Arc::new(HttpWebhookSink::new(
            "ops-discord".into(),
            "https://discord.com/api/webhooks/12345/super-secret-token".into(),
            None,
            BTreeSet::from([NotificationEvent::HumanAssigned]),
            Some(1),
            SinkFormat::Discord.into_formatter(),
            Arc::clone(&http) as Arc<dyn ForgeHttpClient>,
        ));
        let wrong_project_sink = Arc::new(RecordingSink {
            name: "other-project",
            events: NotificationEvent::default_set(),
            project_id: Some(99),
            received: Mutex::new(Vec::new()),
        });
        let failing_transport = Arc::new(HttpWebhookSink::new(
            "broken-net".into(),
            "https://fail-host.example.com/secret/token-xyz".into(),
            None,
            NotificationEvent::default_set(),
            None,
            SinkFormat::Json.into_formatter(),
            Arc::clone(&http) as Arc<dyn ForgeHttpClient>,
        ));
        let failing_status = Arc::new(HttpWebhookSink::new(
            "broken-500".into(),
            "https://status-500.example.com/secret/token-abc".into(),
            None,
            NotificationEvent::default_set(),
            None,
            SinkFormat::Json.into_formatter(),
            Arc::clone(&http) as Arc<dyn ForgeHttpClient>,
        ));

        let notifier = Notifier::new(
            vec![
                json_sink,
                discord_sink,
                Arc::clone(&wrong_project_sink) as Arc<dyn NotificationSink>,
                failing_transport,
                failing_status,
            ],
            origin,
        );
        let notification = Notification {
            event: NotificationEvent::HumanAssigned,
            commit: NotificationCommit {
                seq: 11,
                hash: "000000b".into(),
                operation: "issue.update".into(),
                reason: Some("Founder signoff".into()),
            },
            at: "2026-04-17T12:00:00Z".into(),
            actor: json!({ "kind": "agent", "name": "claude-code" }),
            issue: NotificationIssue {
                id: "OBS-12".into(),
                project: "OBS".into(),
                title: "Approve public launch".into(),
                status: "in-review".into(),
                priority: 1,
                labels: vec!["decision-needed".into()],
                assignee: Some(Assignee::Human {
                    user: Some("emmanuel".into()),
                }),
            },
            url: Some("https://board.observerly.com/issues/OBS-12".into()),
            project_id: Some(1),
        };

        let errors = futures::executor::block_on(notifier.deliver(&notification));
        assert_eq!(errors.len(), 2);
        for err in &errors {
            assert!(!err.message.contains("token-xyz"), "leaked token: {err}");
            assert!(!err.message.contains("token-abc"), "leaked token: {err}");
            assert!(!err.message.contains("stack trace"), "leaked body: {err}");
        }
        assert!(wrong_project_sink.received.lock().unwrap().is_empty());

        let reqs = http.recorded();
        let json_req = reqs
            .iter()
            .find(|r| r.url == "https://hooks.example.com/quadratique")
            .unwrap();
        let body = json_req.body.as_deref().unwrap();
        let sig = json_req
            .headers
            .iter()
            .find(|(k, _)| k == SIGNATURE_HEADER)
            .map(|(_, v)| v.as_str())
            .unwrap();
        assert!(verify_hmac_sha256_hex(
            "top-secret-key",
            body.as_bytes(),
            sig,
            true
        ));

        let discord_req = reqs
            .iter()
            .find(|r| r.url.starts_with("https://discord.com/api/webhooks/"))
            .unwrap();
        let embed_body: Value = serde_json::from_str(discord_req.body.as_deref().unwrap()).unwrap();
        assert_eq!(
            embed_body["embeds"][0]["title"],
            "[OBS-12] Approve public launch"
        );
    }
}
