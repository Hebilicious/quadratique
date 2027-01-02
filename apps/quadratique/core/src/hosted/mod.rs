pub mod config;
pub mod notify;
pub mod web;

pub use notify::{
    Notification, NotificationEvent, NotificationHub, NotificationSink, Notifier, SinkFormat,
    StoredSink, WebhookFormatter, redact_webhook_host, validate_webhook_url,
};

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use acid_cat_core::Application;
use acid_cat_core::remote::Refusal;
use futures::future::BoxFuture;
use futures::lock::Mutex as AsyncMutex;
use http::{HeaderName, Method, StatusCode, Uri, header};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::json;
use subtle::ConstantTimeEq as _;
use tokio_util::sync::CancellationToken;

use crate::app::{
    ACTOR_HEADER, AuthSessionInfo, Context, CreateNotificationSink, CredentialCreateError,
    CredentialStore, GitRuntime, NotificationSinkSummary, NotificationStore,
    NotificationStoreError, NotificationTestResult, SessionStore, Token, UpdateNotificationSink,
    caller_of,
};
use crate::auth::csrf::{
    OAUTH_STATE_COOKIE_NAME, Origin, SESSION_COOKIE_NAME, clear_cookie, cookie_value,
    format_cookie, validate_origin,
};
use crate::auth::jwt::{CfAccessIdentity, JwtError, verify_cf_access_jwt};
use crate::auth::oauth::{
    OAuthProviderConfig, build_authorize_url, parse_token_response, parse_userinfo,
    percent_encode_component, sanitize_redirect_to, token_exchange_body,
};
use crate::auth::store::{
    AllowlistEntry, AuthError, AuthStore, DevicePollOutcome, NewDeviceCode, NewWsTicket,
    OAuthLogin, RevocationEffect, Role, TokenScope, normalize_user_code,
};
use crate::auth::{format_utc_seconds, hex_lower, new_api_token_value, plus_seconds};
use crate::domain::{Actor, Binding, Caller, Principal, WorkingCopy, is_valid_token_label};
use crate::forge::{ForgeHttpClient, ForgeService, WebhookError};
use crate::store::{MAX_IMPORT_COMPRESSED_BYTES, Store, StoreError, prepare_import_bytes};

pub const API_BASE: &str = "/api";
pub const API_TARGET: &str = "socket";
pub const AUTH_BASE: &str = "/auth";
pub const STORE_BASE: &str = "/api/store";
pub const WEBHOOKS_BASE: &str = "/webhooks";
pub const STORE_IMPORT_MAX_BYTES: usize = MAX_IMPORT_COMPRESSED_BYTES;

pub struct SurfaceTarget {
    pub target: &'static str,
    pub base: &'static str,
    pub default_binding: Option<Binding>,
    pub expose_credentials: bool,
}

pub const SURFACE_TARGETS: [SurfaceTarget; 3] = [
    SurfaceTarget {
        target: web::WEB_TARGET,
        base: web::WEB_BASE,
        default_binding: Some(Binding::Web),
        expose_credentials: false,
    },
    SurfaceTarget {
        target: web::WEBMCP_TARGET,
        base: web::WEBMCP_BASE,
        default_binding: Some(Binding::WebMcp),
        expose_credentials: false,
    },
    SurfaceTarget {
        target: API_TARGET,
        base: API_BASE,
        default_binding: None,
        expose_credentials: true,
    },
];
pub const WEBHOOK_MAX_BYTES: usize = 2 * 1024 * 1024;
pub const DEVICE_START_MAX_BYTES: usize = 4096;
pub const DEVICE_APPROVE_MAX_BYTES: usize = 16 * 1024;
pub const ALLOWLIST_ADD_MAX_BYTES: usize = 64 * 1024;

const OAUTH_STATE_TTL_SECS: i64 = 600;
const DEVICE_CODE_TTL_SECS: i64 = 600;
const DEFAULT_DEVICE_POLL_INTERVAL_SECS: i64 = 5;
pub const DEFAULT_SESSION_TTL_SECS: i64 = 30 * 24 * 3600;
const DEFAULT_JWKS_TTL: Duration = Duration::from_secs(300);
const DEFAULT_JWKS_MIN_REFRESH: Duration = Duration::from_secs(30);
const WS_TICKET_TTL_SECS: i64 = 60;
const USER_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub trait RevocationSink: Send + Sync {
    fn revoke(&self, effect: &RevocationEffect);
}

pub struct NoopRevocationSink;

impl RevocationSink for NoopRevocationSink {
    fn revoke(&self, _effect: &RevocationEffect) {}
}

pub trait TokenFileHold: Send {
    fn keep(self: Box<Self>);
}

pub type TokenFileCreationResult = Result<(String, Box<dyn TokenFileHold>), CredentialCreateError>;

pub trait TokenFileCreator: Send + Sync {
    fn create<'a>(
        &'a self,
        label: &'a str,
        file: &'a str,
    ) -> BoxFuture<'a, TokenFileCreationResult>;
}

pub trait JwksProvider: Send + Sync {
    fn jwks(&self) -> BoxFuture<'_, Result<String, String>>;

    fn refresh_jwks(&self) -> BoxFuture<'_, Result<String, String>> {
        self.jwks()
    }
}

pub struct StaticJwks(pub String);

impl JwksProvider for StaticJwks {
    fn jwks(&self) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(std::future::ready(Ok(self.0.clone())))
    }
}

pub trait OAuthHttpClient: Send + Sync {
    fn post_form<'a>(
        &'a self,
        url: &'a str,
        form_body: &'a str,
    ) -> BoxFuture<'a, Result<String, String>>;

    fn get_json<'a>(
        &'a self,
        url: &'a str,
        bearer_token: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>>;
}

#[derive(Default)]
struct JwksCache {
    entry: Option<(Timestamp, String)>,
    last_refresh: Option<Timestamp>,
}

pub struct HttpJwksProvider {
    url: String,
    http: Arc<dyn OAuthHttpClient>,
    ttl: Duration,
    min_refresh_interval: Duration,
    cache: AsyncMutex<JwksCache>,
}

fn signed_duration(duration: Duration) -> SignedDuration {
    SignedDuration::new(
        i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        i32::try_from(duration.subsec_nanos()).unwrap_or(0),
    )
}

impl HttpJwksProvider {
    pub fn new(url: impl Into<String>, http: Arc<dyn OAuthHttpClient>) -> Self {
        Self {
            url: url.into(),
            http,
            ttl: DEFAULT_JWKS_TTL,
            min_refresh_interval: DEFAULT_JWKS_MIN_REFRESH,
            cache: AsyncMutex::new(JwksCache::default()),
        }
    }

    pub fn for_cf_access(
        issuer: &str,
        jwks_url_override: Option<&str>,
        http: Arc<dyn OAuthHttpClient>,
    ) -> Self {
        let url = jwks_url_override.map_or_else(
            || format!("{}/cdn-cgi/access/certs", issuer.trim_end_matches('/')),
            str::to_owned,
        );
        Self::new(url, http)
    }
}

impl JwksProvider for HttpJwksProvider {
    fn jwks(&self) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            let mut guard = self.cache.lock().await;
            let now = Timestamp::now();
            if let Some((fetched_at, body)) = guard.entry.as_ref()
                && now.duration_since(*fetched_at) < signed_duration(self.ttl)
            {
                return Ok(body.clone());
            }
            let body = self.http.get_json(&self.url, None).await?;
            guard.entry = Some((Timestamp::now(), body.clone()));
            Ok(body)
        })
    }

    fn refresh_jwks(&self) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            let mut guard = self.cache.lock().await;
            let now = Timestamp::now();
            if guard.last_refresh.is_some_and(|at| {
                now.duration_since(at) < signed_duration(self.min_refresh_interval)
            }) && let Some((_, body)) = guard.entry.as_ref()
            {
                return Ok(body.clone());
            }
            let body = self.http.get_json(&self.url, None).await?;
            let fetched = Timestamp::now();
            guard.entry = Some((fetched, body.clone()));
            guard.last_refresh = Some(fetched);
            Ok(body)
        })
    }
}

#[derive(Clone)]
pub struct CfAccessConfig {
    pub issuer: String,
    pub audience: String,
    pub jwks: Arc<dyn JwksProvider>,
}

#[derive(Clone)]
pub struct OAuthConfig {
    pub provider: OAuthProviderConfig,
    pub admin_login: Option<String>,
    pub http: Arc<dyn OAuthHttpClient>,
    pub session_ttl_secs: i64,
}

#[derive(Clone, Default)]
pub struct HostedCoreConfig {
    pub public_origin: Arc<OnceLock<Origin>>,
    pub cf_access: Option<CfAccessConfig>,
    pub oauth: Option<OAuthConfig>,
    pub token_files: Option<Arc<dyn TokenFileCreator>>,
    pub device_poll_interval_secs: Option<i64>,
    pub forge: Option<Arc<ForgeService>>,
    pub notify_http: Option<Arc<dyn ForgeHttpClient>>,
    pub bootstrap_token: Option<String>,
}

#[derive(Clone, Debug)]
pub struct HostedResponse {
    pub status: StatusCode,
    pub headers: Vec<(HeaderName, String)>,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl HostedResponse {
    pub fn text(status: StatusCode, message: &str) -> Self {
        Self {
            status,
            headers: Vec::new(),
            content_type: "text/plain; charset=utf-8",
            body: message.as_bytes().to_vec(),
        }
    }

    pub fn json(status: StatusCode, value: &serde_json::Value) -> Self {
        Self {
            status,
            headers: Vec::new(),
            content_type: "application/json",
            body: value.to_string().into_bytes(),
        }
    }

    pub fn unauthorized(message: &str) -> Self {
        let body = json!({ "kind": "unavailable", "message": message }).to_string();
        Self {
            status: StatusCode::UNAUTHORIZED,
            headers: vec![(header::WWW_AUTHENTICATE, "Bearer".into())],
            content_type: "application/json",
            body: body.into_bytes(),
        }
    }

    pub fn forbidden(message: &str) -> Self {
        Self::text(StatusCode::FORBIDDEN, message)
    }

    pub fn frame_deny_html(html: String, csp: &'static str) -> Self {
        Self {
            status: StatusCode::OK,
            headers: vec![
                (header::CONTENT_SECURITY_POLICY, csp.into()),
                (header::X_FRAME_OPTIONS, "DENY".into()),
            ],
            content_type: "text/html; charset=utf-8",
            body: html.into_bytes(),
        }
    }

    pub fn redirect_with_cookies(location: &str, cookies: &[&str]) -> Self {
        let mut headers = vec![(header::LOCATION, location.to_owned())];
        for cookie in cookies {
            headers.push((header::SET_COOKIE, (*cookie).to_owned()));
        }
        Self {
            status: StatusCode::FOUND,
            headers,
            content_type: "text/plain; charset=utf-8",
            body: Vec::new(),
        }
    }

    pub fn standard_headers(&self) -> Vec<(HeaderName, String)> {
        let has_referrer_policy = self
            .headers
            .iter()
            .any(|(name, _)| *name == header::REFERRER_POLICY);
        let mut out = Vec::with_capacity(self.headers.len() + 3);
        out.push((header::CONTENT_TYPE, self.content_type.to_owned()));
        out.push((header::CACHE_CONTROL, "no-store".to_owned()));
        if !has_referrer_policy {
            out.push((header::REFERRER_POLICY, "no-referrer".to_owned()));
        }
        out.extend(self.headers.iter().cloned());
        out
    }
}

pub type HostedResult<T> = Result<T, Box<HostedResponse>>;

#[derive(Clone, Debug)]
pub struct AuthenticatedIdentity {
    pub principal: Principal,
    pub user_id: Option<String>,
    pub login: Option<String>,
    pub role: Option<Role>,
    pub session_id: Option<String>,
    pub token_id: Option<String>,
    pub auth_exp: Option<i64>,
}

impl AuthenticatedIdentity {
    pub fn tags(&self) -> Vec<String> {
        let mut tags = vec![self.principal.tag()];
        if let Some(tid) = &self.token_id {
            let tag = format!("token:{tid}");
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        if let Some(sid) = &self.session_id {
            tags.push(format!("session:{sid}"));
        }
        tags
    }
}

pub enum AuthOutcome {
    Authenticated(AuthenticatedIdentity),
    Unauthenticated(String),
}

#[derive(Clone)]
pub struct HostedCore {
    store: Store,
    app: Arc<Application<Context>>,
    git: Arc<dyn GitRuntime>,
    config: HostedCoreConfig,
    revocations: Arc<dyn RevocationSink>,
    notifications: Option<Arc<NotificationHub>>,
}

impl HostedCore {
    pub fn new(
        store: Store,
        app: Arc<Application<Context>>,
        git: Arc<dyn GitRuntime>,
        config: HostedCoreConfig,
        revocations: Arc<dyn RevocationSink>,
    ) -> Self {
        let notifications = config.notify_http.clone().map(|http| {
            Arc::new(NotificationHub::new(
                store.clone(),
                http,
                Arc::clone(&config.public_origin),
            ))
        });
        Self {
            store,
            app,
            git,
            config,
            revocations,
            notifications,
        }
    }

    pub fn notifications(&self) -> Option<&Arc<NotificationHub>> {
        self.notifications.as_ref()
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn app(&self) -> &Arc<Application<Context>> {
        &self.app
    }

    pub fn git(&self) -> &Arc<dyn GitRuntime> {
        &self.git
    }

    pub fn config(&self) -> &HostedCoreConfig {
        &self.config
    }

    pub fn public_origin(&self) -> &Arc<OnceLock<Origin>> {
        &self.config.public_origin
    }

    pub fn revocations(&self) -> &Arc<dyn RevocationSink> {
        &self.revocations
    }

    pub async fn bootstrap(&self) -> Result<(), AuthError> {
        let now = Timestamp::now();
        let admin_login = self
            .config
            .oauth
            .as_ref()
            .and_then(|o| o.admin_login.clone());
        let bootstrap_token = self.config.bootstrap_token.clone();
        self.store
            .unversioned_write(move |db| {
                if let Some(login) = admin_login.as_deref() {
                    AuthStore::bootstrap_admin(db, login, now)?;
                }
                AuthStore::sync_bootstrap_token(db, bootstrap_token.as_deref(), now)
            })
            .await
    }

    pub fn expected_origin(&self) -> HostedResult<&Origin> {
        self.config.public_origin.get().ok_or_else(|| {
            Box::new(HostedResponse::text(
                StatusCode::SERVICE_UNAVAILABLE,
                "server public origin is not configured",
            ))
        })
    }

    pub fn caller_for_parts(
        parts: &http::request::Parts,
        default_binding: Option<Binding>,
        login: Option<&str>,
        principal: Principal,
    ) -> Result<Caller, Refusal> {
        let caller = match default_binding {
            Some(binding) if !parts.headers.contains_key(ACTOR_HEADER) => {
                let empty = BTreeMap::new();
                let actor = Actor::detect(&empty, binding, None, login)
                    .map_err(|e| Refusal::new(400, e.to_string()))?;
                Caller {
                    actor,
                    working_copy: WorkingCopy::default(),
                }
            }
            _ => caller_of(&parts.headers)?,
        };
        Ok(caller.with_principal(principal))
    }

    pub fn context_for_identity(
        &self,
        parts: &http::request::Parts,
        default_binding: Option<Binding>,
        expose_credentials: bool,
        identity: &AuthenticatedIdentity,
        cancel_token: CancellationToken,
    ) -> Result<Context, Refusal> {
        let caller = Self::caller_for_parts(
            parts,
            default_binding,
            identity.login.as_deref(),
            identity.principal.clone(),
        )?;
        let role = identity.role.unwrap_or(Role::Member);
        let mut ctx = Context::new(self.store.clone(), caller)
            .with_git(Arc::clone(&self.git))
            .with_revocation(cancel_token)
            .with_sessions(Arc::new(HostedSessionStore {
                store: self.store.clone(),
                user_id: identity.user_id.clone(),
                role,
                current_session_id: identity.session_id.clone(),
                revocations: Arc::clone(&self.revocations),
            }));
        if expose_credentials {
            ctx = ctx.with_credentials(Arc::new(HostedCredentials {
                store: self.store.clone(),
                token_files: self.config.token_files.clone(),
                user_id: identity.user_id.clone(),
                revocations: Arc::clone(&self.revocations),
            }));
            if let Some(hub) = &self.notifications {
                ctx = ctx.with_notifications(Arc::new(HostedNotificationStore {
                    hub: Arc::clone(hub),
                    role,
                    actor_name: identity.login.clone(),
                }));
            }
        }
        Ok(ctx)
    }

    pub async fn authenticate(
        &self,
        parts: &http::request::Parts,
        allow_ws_ticket: bool,
    ) -> HostedResult<AuthOutcome> {
        let now = Timestamp::now();
        if let Some(cf) = &self.config.cf_access
            && let Some(jwt) = single_header(&parts.headers, "cf-access-jwt-assertion")?
        {
            let jwks = match cf.jwks.jwks().await {
                Ok(jwks) => jwks,
                Err(error) => {
                    return Ok(AuthOutcome::Unauthenticated(format!(
                        "failed to fetch JWKS: {error}"
                    )));
                }
            };
            let verified = match verify_cf_access_jwt(jwt, &jwks, &cf.issuer, &cf.audience, now) {
                Ok(v) => v,
                Err(JwtError::KeyNotFound) => {
                    let refreshed = match cf.jwks.refresh_jwks().await {
                        Ok(jwks) => jwks,
                        Err(error) => {
                            return Ok(AuthOutcome::Unauthenticated(format!(
                                "failed to refresh JWKS: {error}"
                            )));
                        }
                    };
                    match verify_cf_access_jwt(jwt, &refreshed, &cf.issuer, &cf.audience, now) {
                        Ok(v) => v,
                        Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
                    }
                }
                Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
            };
            let auth_exp = Some(verified.expires_at);
            return match verified.identity {
                CfAccessIdentity::ServiceToken { common_name, .. } => {
                    let principal = Principal::Token {
                        id: common_name.clone(),
                    };
                    Ok(AuthOutcome::Authenticated(AuthenticatedIdentity {
                        principal,
                        user_id: None,
                        login: Some(common_name),
                        role: Some(Role::Member),
                        session_id: None,
                        token_id: None,
                        auth_exp,
                    }))
                }
                CfAccessIdentity::User {
                    email,
                    subject,
                    display_name,
                } => {
                    let candidate_id = subject
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| random_secret(16));
                    let login = email.to_ascii_lowercase();
                    let user = match self
                        .store
                        .unversioned_write(move |db| {
                            AuthStore::ensure_cf_access_user(
                                db,
                                &candidate_id,
                                &login,
                                Some(&email),
                                display_name.as_deref(),
                                now,
                            )
                        })
                        .await
                    {
                        Ok(user) => user,
                        Err(error) => {
                            return Ok(AuthOutcome::Unauthenticated(error.to_string()));
                        }
                    };
                    let principal = Principal::User {
                        id: user.id.clone(),
                    };
                    Ok(AuthOutcome::Authenticated(AuthenticatedIdentity {
                        principal,
                        user_id: Some(user.id),
                        login: Some(user.login),
                        role: Some(user.role),
                        session_id: None,
                        token_id: None,
                        auth_exp,
                    }))
                }
            };
        }

        if let Some(auth_header) = single_header(&parts.headers, header::AUTHORIZATION.as_str())? {
            let Some(bearer) = auth_header.strip_prefix("Bearer ").map(str::trim) else {
                return Ok(AuthOutcome::Unauthenticated(
                    "unsupported authorization scheme".into(),
                ));
            };
            let bearer = bearer.to_owned();
            let verified = match self
                .store
                .unversioned_read(move |db| AuthStore::verify_token(db, &bearer, now))
                .await
            {
                Ok(Some(v)) => v,
                Ok(None) => return Ok(AuthOutcome::Unauthenticated("invalid token".into())),
                Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
            };
            let auth_exp = verified
                .token
                .expires_at
                .as_deref()
                .and_then(parse_exp_secs);
            let login = verified.user.as_ref().map(|u| u.login.clone());
            let role = AuthStore::role_for_token(&verified.token.id, verified.user.map(|u| u.role));
            return Ok(AuthOutcome::Authenticated(AuthenticatedIdentity {
                principal: verified.principal,
                user_id: verified.token.user_id,
                login,
                role,
                session_id: None,
                token_id: Some(verified.token.id),
                auth_exp,
            }));
        }

        if allow_ws_ticket && let Some(raw_ticket) = query_param(&parts.uri, "ticket") {
            let verified = match self
                .store
                .unversioned_write(move |db| AuthStore::consume_ws_ticket(db, &raw_ticket, now))
                .await
            {
                Ok(Some(v)) => v,
                Ok(None) => return Ok(AuthOutcome::Unauthenticated("invalid ticket".into())),
                Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
            };
            let user_id = verified.principal.user_id().map(str::to_owned);
            let auth_exp = verified.auth_expires_at.as_deref().and_then(parse_exp_secs);
            return Ok(AuthOutcome::Authenticated(AuthenticatedIdentity {
                principal: verified.principal,
                user_id,
                login: Some(verified.actor_name),
                role: verified.role,
                session_id: verified.session_id,
                token_id: verified.token_id,
                auth_exp,
            }));
        }

        if let Some(cookie) = single_header(&parts.headers, header::COOKIE.as_str())?
            && let Some(raw_session) = cookie_value(cookie, SESSION_COOKIE_NAME)
        {
            let raw_session = raw_session.to_owned();
            let verified = match self
                .store
                .unversioned_read(move |db| AuthStore::verify_oauth_session(db, &raw_session, now))
                .await
            {
                Ok(Some(v)) => v,
                Ok(None) => return Ok(AuthOutcome::Unauthenticated("invalid session".into())),
                Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
            };
            let (session, needs_touch) = verified;
            if needs_touch {
                let sid = session.session_id.clone();
                let _ = self
                    .store
                    .unversioned_write(move |db| AuthStore::touch_oauth_session(db, &sid, now))
                    .await;
            }
            let principal = Principal::User {
                id: session.user.id.clone(),
            };
            let auth_exp = parse_exp_secs(&session.expires_at);
            return Ok(AuthOutcome::Authenticated(AuthenticatedIdentity {
                principal,
                user_id: Some(session.user.id),
                login: Some(session.user.login),
                role: Some(session.user.role),
                session_id: Some(session.session_id),
                token_id: None,
                auth_exp,
            }));
        }

        Ok(AuthOutcome::Unauthenticated(
            "authentication required".into(),
        ))
    }

    async fn authenticate_with_origin(
        &self,
        parts: &http::request::Parts,
        require_origin: bool,
        allow_ws_ticket: bool,
    ) -> HostedResult<AuthenticatedIdentity> {
        let expected = self.expected_origin()?;
        check_origin_header(&parts.headers, expected, require_origin)?;
        match self.authenticate(parts, allow_ws_ticket).await? {
            AuthOutcome::Authenticated(identity) => Ok(identity),
            AuthOutcome::Unauthenticated(msg) => Err(Box::new(HostedResponse::unauthorized(&msg))),
        }
    }

    pub async fn authorize_surface_request(
        &self,
        parts: &mut http::request::Parts,
        is_ws: bool,
    ) -> HostedResult<AuthenticatedIdentity> {
        let is_unsafe = !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        let has_cookie = has_session_cookie(&parts.headers);
        let has_ticket = is_ws && query_param(&parts.uri, "ticket").is_some();
        let require_origin = (has_cookie && is_unsafe) || (is_ws && (has_cookie || has_ticket));
        let identity = self
            .authenticate_with_origin(parts, require_origin, is_ws)
            .await?;
        parts.headers.remove(header::ORIGIN);
        parts.headers.remove(header::AUTHORIZATION);
        parts.headers.remove(header::COOKIE);
        parts.headers.remove("cf-access-jwt-assertion");
        Ok(identity)
    }

    pub fn auth_body_limit(method: &Method, path: &str) -> Option<usize> {
        let suffix = path.strip_prefix(AUTH_BASE).unwrap_or("");
        match (method, suffix) {
            (&Method::POST, "/device") | (&Method::POST, "/device/token") => {
                Some(DEVICE_START_MAX_BYTES)
            }
            (&Method::POST, "/device/approve") => Some(DEVICE_APPROVE_MAX_BYTES),
            (&Method::POST, "/allowlist") => Some(ALLOWLIST_ADD_MAX_BYTES),
            _ => None,
        }
    }

    pub async fn handle_auth_request(
        &self,
        parts: &http::request::Parts,
        body: Option<&[u8]>,
    ) -> HostedResponse {
        let path = parts.uri.path();
        let suffix = path.strip_prefix(AUTH_BASE).unwrap_or("");
        let require_body = || {
            body.ok_or_else(|| {
                HostedResponse::text(StatusCode::BAD_REQUEST, "invalid request body")
            })
        };
        match (&parts.method, suffix) {
            (&Method::GET, "/session") => self.handle_session_status(parts).await,
            (&Method::GET, "/login") => self.handle_oauth_login(parts).await,
            (&Method::GET, "/callback") => self.handle_oauth_callback(parts).await,
            (&Method::POST, "/logout") => self.handle_logout(parts).await,
            (&Method::POST, "/ws-ticket") => self.handle_ws_ticket(parts).await,
            (&Method::POST, "/device") => match require_body() {
                Ok(bytes) => self.handle_device_start(bytes).await,
                Err(resp) => resp,
            },
            (&Method::GET, "/device") => self.handle_device_page(parts).await,
            (&Method::POST, "/device/approve") => match require_body() {
                Ok(bytes) => self.handle_device_approve(parts, bytes).await,
                Err(resp) => resp,
            },
            (&Method::POST, "/device/token") => match require_body() {
                Ok(bytes) => self.handle_device_token(bytes).await,
                Err(resp) => resp,
            },
            (&Method::GET, "/allowlist") => self.handle_allowlist_list(parts).await,
            (&Method::POST, "/allowlist") => match require_body() {
                Ok(bytes) => self.handle_allowlist_add(parts, bytes).await,
                Err(resp) => resp,
            },
            (&Method::DELETE, rest) if path_has_prefix(rest, "/allowlist") => {
                self.handle_allowlist_remove(parts, rest).await
            }
            _ => HostedResponse::text(StatusCode::NOT_FOUND, "unknown auth route"),
        }
    }

    pub fn preflight_webhook(
        &self,
        parts: &http::request::Parts,
    ) -> Result<String, HostedResponse> {
        if parts.method != Method::POST {
            return Err(HostedResponse::text(
                StatusCode::METHOD_NOT_ALLOWED,
                "method not allowed",
            ));
        }
        let Some(forge_name) = parts
            .uri
            .path()
            .strip_prefix(WEBHOOKS_BASE)
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|name| !name.is_empty() && !name.contains('/'))
            .map(str::to_owned)
        else {
            return Err(HostedResponse::text(
                StatusCode::NOT_FOUND,
                "unknown webhook route",
            ));
        };
        if self.config.forge.is_none() {
            return Err(HostedResponse::text(
                StatusCode::NOT_FOUND,
                "webhooks are not configured",
            ));
        }
        Ok(forge_name)
    }

    pub async fn dispatch_webhook(
        &self,
        forge_name: &str,
        parts: &http::request::Parts,
        bytes: &[u8],
    ) -> HostedResponse {
        if bytes.len() > WEBHOOK_MAX_BYTES {
            return HostedResponse::text(
                StatusCode::PAYLOAD_TOO_LARGE,
                "webhook payload too large",
            );
        }
        let Some(forge) = self.config.forge.as_ref() else {
            return HostedResponse::text(StatusCode::NOT_FOUND, "webhooks are not configured");
        };
        let headers = header_pairs(&parts.headers);
        match forge.handle_webhook(forge_name, &headers, bytes).await {
            Ok(report) => HostedResponse::json(StatusCode::OK, &json!(report)),
            Err(WebhookError::UnknownForge(_) | WebhookError::Unconfigured(_)) => {
                HostedResponse::text(
                    StatusCode::NOT_FOUND,
                    "unknown or unconfigured webhook forge",
                )
            }
            Err(WebhookError::InvalidSignature) => {
                HostedResponse::text(StatusCode::UNAUTHORIZED, "invalid webhook signature")
            }
            Err(WebhookError::BadRequest(msg)) => {
                HostedResponse::text(StatusCode::BAD_REQUEST, &msg)
            }
            Err(WebhookError::Internal(_)) => HostedResponse::text(
                StatusCode::INTERNAL_SERVER_ERROR,
                "webhook processing failed",
            ),
        }
    }

    pub fn is_store_import(method: &Method, path: &str) -> bool {
        method == Method::POST && path.strip_prefix(STORE_BASE) == Some("/import")
    }

    pub fn store_body_limit(method: &Method, path: &str) -> Option<usize> {
        Self::is_store_import(method, path).then_some(STORE_IMPORT_MAX_BYTES)
    }

    pub async fn handle_store_request(
        &self,
        parts: &http::request::Parts,
        body: Option<&[u8]>,
    ) -> HostedResponse {
        let is_unsafe = !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        let require_origin = has_session_cookie(&parts.headers) && is_unsafe;
        if let Err(response) = self.require_admin(parts, require_origin).await {
            return *response;
        }
        let suffix = parts.uri.path().strip_prefix(STORE_BASE).unwrap_or("");
        match (&parts.method, suffix) {
            (&Method::GET, "/export") => {
                let wants_gzip = accepts_gzip(&parts.headers);
                match self.store.export_bundle(wants_gzip).await {
                    Ok((bytes, _report)) => HostedResponse {
                        status: StatusCode::OK,
                        headers: if wants_gzip {
                            vec![(header::CONTENT_ENCODING, "gzip".into())]
                        } else {
                            Vec::new()
                        },
                        content_type: "application/x-ndjson",
                        body: bytes,
                    },
                    Err(error) => HostedResponse::json(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &json!({ "kind": "internal", "message": error.to_string() }),
                    ),
                }
            }
            (&Method::POST, "/import") => {
                let Some(bytes) = body else {
                    return HostedResponse::text(StatusCode::BAD_REQUEST, "invalid request body");
                };
                let force = query_param(&parts.uri, "force").as_deref() == Some("true");
                let is_gzip = is_gzip_encoded(&parts.headers);
                let bundle = match prepare_import_bytes(bytes, is_gzip) {
                    Ok(bundle) => bundle,
                    Err(error) => {
                        return HostedResponse::json(
                            StatusCode::BAD_REQUEST,
                            &json!({ "kind": "invalid-input", "message": error.to_string() }),
                        );
                    }
                };
                match self.store.import_bundle(bundle, force).await {
                    Ok(report) => {
                        if let Some(forge) = &self.config.forge {
                            forge.clear_caches();
                        }
                        if let Some(hub) = &self.notifications {
                            let _ = hub.disable_all_on_import().await;
                        }
                        HostedResponse::json(
                            StatusCode::OK,
                            &json!({
                                "sourceEngine": report.source_engine,
                                "sourceSchemaVersion": report.source_schema_version,
                                "schemaVersion": report.schema_version,
                                "eventCount": report.event_count,
                                "projectCount": report.project_count,
                                "issueCount": report.issue_count,
                                "headCommitId": report.head_commit_id,
                            }),
                        )
                    }
                    Err(StoreError::StoreExists(path)) => HostedResponse::json(
                        StatusCode::CONFLICT,
                        &json!({
                            "kind": "invalid-input",
                            "message": StoreError::StoreExists(path).to_string(),
                        }),
                    ),
                    Err(error) => HostedResponse::json(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &json!({ "kind": "internal", "message": error.to_string() }),
                    ),
                }
            }
            (&Method::GET, "/verify") => match self.store.verify_bundle().await {
                Ok(report) => HostedResponse::json(
                    StatusCode::OK,
                    &json!({
                        "schemaVersion": report.schema_version,
                        "eventCount": report.event_count,
                        "minSeq": report.min_seq,
                        "headSeq": report.head_seq,
                        "fullReplayVerified": report.full_replay_verified,
                        "snapshotTailVerified": report.snapshot_tail_verified,
                    }),
                ),
                Err(error @ (StoreError::Corrupt(_) | StoreError::Damaged { .. })) => {
                    HostedResponse::json(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        &json!({ "kind": "unavailable", "message": error.to_string() }),
                    )
                }
                Err(error) => HostedResponse::json(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &json!({ "kind": "internal", "message": error.to_string() }),
                ),
            },
            _ => HostedResponse::text(StatusCode::NOT_FOUND, "unknown store route"),
        }
    }

    async fn handle_session_status(&self, parts: &http::request::Parts) -> HostedResponse {
        let oauth = self.config.oauth.is_some();
        let cf_access = self.config.cf_access.is_some();
        match self.authenticate(parts, false).await {
            Ok(AuthOutcome::Authenticated(identity)) => HostedResponse::json(
                StatusCode::OK,
                &json!({
                    "hosted": true,
                    "authenticated": true,
                    "oauth": oauth,
                    "cfAccess": cf_access,
                    "login": identity.login,
                    "role": identity.role.map(|r| r.as_str()),
                }),
            ),
            Ok(AuthOutcome::Unauthenticated(_)) | Err(_) => HostedResponse::json(
                StatusCode::OK,
                &json!({
                    "hosted": true,
                    "authenticated": false,
                    "oauth": oauth,
                    "cfAccess": cf_access,
                }),
            ),
        }
    }

    pub async fn handle_webhook_request(
        &self,
        parts: &http::request::Parts,
        bytes: &[u8],
    ) -> HostedResponse {
        let forge_name = match self.preflight_webhook(parts) {
            Ok(name) => name,
            Err(response) => return response,
        };
        self.dispatch_webhook(&forge_name, parts, bytes).await
    }

    async fn handle_oauth_login(&self, parts: &http::request::Parts) -> HostedResponse {
        let Some(oauth) = &self.config.oauth else {
            return HostedResponse::text(StatusCode::NOT_FOUND, "OAuth is not configured");
        };
        let expected = match self.expected_origin() {
            Ok(origin) => origin,
            Err(response) => return *response,
        };
        let origin_str = expected.to_string();
        let redirect_to = sanitize_redirect_to(query_param(&parts.uri, "redirect").as_deref());
        let state = random_secret(24);
        let verifier = random_secret(32);
        let now = Timestamp::now();
        let exp = plus_seconds(now, OAUTH_STATE_TTL_SECS);
        if let Err(error) = self
            .store
            .unversioned_write({
                let state = state.clone();
                let redirect_to = redirect_to.clone();
                let verifier = verifier.clone();
                move |db| {
                    AuthStore::store_oauth_state(
                        db,
                        &state,
                        Some(&redirect_to),
                        &verifier,
                        now,
                        exp,
                    )
                }
            })
            .await
        {
            return HostedResponse::text(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
        }
        let callback_uri = format!("{origin_str}{AUTH_BASE}/callback");
        let target = build_authorize_url(&oauth.provider, &callback_uri, &state, &verifier);
        let cookie = format_cookie(
            OAUTH_STATE_COOKIE_NAME,
            &state,
            OAUTH_STATE_TTL_SECS,
            expected.is_https(),
            AUTH_BASE,
        );
        HostedResponse::redirect_with_cookies(&target, &[&cookie])
    }

    async fn handle_oauth_callback(&self, parts: &http::request::Parts) -> HostedResponse {
        let Some(oauth) = &self.config.oauth else {
            return HostedResponse::text(StatusCode::NOT_FOUND, "OAuth is not configured");
        };
        let expected = match self.expected_origin() {
            Ok(origin) => origin.clone(),
            Err(response) => return *response,
        };
        let origin_str = expected.to_string();
        let Some(code) = query_param(&parts.uri, "code") else {
            return HostedResponse::text(StatusCode::BAD_REQUEST, "missing code");
        };
        let Some(query_state) = query_param(&parts.uri, "state") else {
            return HostedResponse::text(StatusCode::FORBIDDEN, "missing OAuth state");
        };
        let cookie_state = single_header(&parts.headers, header::COOKIE.as_str())
            .ok()
            .flatten()
            .and_then(|raw| cookie_value(raw, OAUTH_STATE_COOKIE_NAME));
        let Some(cookie_state) = cookie_state else {
            return HostedResponse::text(StatusCode::FORBIDDEN, "missing OAuth state cookie");
        };
        if !bool::from(cookie_state.as_bytes().ct_eq(query_state.as_bytes())) {
            return HostedResponse::text(StatusCode::FORBIDDEN, "OAuth state mismatch");
        }

        let now = Timestamp::now();
        let state_record = match self
            .store
            .unversioned_write({
                let state = query_state.clone();
                move |db| AuthStore::consume_oauth_state(db, &state, now)
            })
            .await
        {
            Ok(rec) => rec,
            Err(error) => return HostedResponse::text(StatusCode::FORBIDDEN, &error.to_string()),
        };

        let callback_uri = format!("{origin_str}{AUTH_BASE}/callback");
        let form = token_exchange_body(
            &oauth.provider,
            &code,
            &callback_uri,
            &state_record.code_verifier,
        );
        let token_body = match oauth.http.post_form(&oauth.provider.token_url, &form).await {
            Ok(body) => body,
            Err(error) => return HostedResponse::text(StatusCode::BAD_GATEWAY, &error),
        };
        let access_token = match parse_token_response(&token_body) {
            Ok(t) => t,
            Err(error) => return HostedResponse::text(StatusCode::BAD_GATEWAY, &error.to_string()),
        };
        let user_json = match oauth
            .http
            .get_json(&oauth.provider.userinfo_url, Some(&access_token))
            .await
        {
            Ok(body) => body,
            Err(error) => return HostedResponse::text(StatusCode::BAD_GATEWAY, &error),
        };
        let emails_json = if let Some(emails_url) = &oauth.provider.emails_url {
            oauth
                .http
                .get_json(emails_url, Some(&access_token))
                .await
                .ok()
        } else {
            None
        };
        let profile = match parse_userinfo(oauth.provider.kind, &user_json, emails_json.as_deref())
        {
            Ok(p) => p,
            Err(error) => return HostedResponse::text(StatusCode::BAD_GATEWAY, &error.to_string()),
        };

        let ttl = if oauth.session_ttl_secs > 0 {
            oauth.session_ttl_secs
        } else {
            DEFAULT_SESSION_TTL_SECS
        };
        let raw_session = random_secret(32);
        let session_id = format!("sess_{}", random_secret(16));
        let new_user_id = format!("usr_{}", random_secret(16));
        let user_agent = single_header(&parts.headers, header::USER_AGENT.as_str())
            .ok()
            .flatten()
            .map(str::to_owned);
        let exp = plus_seconds(now, ttl);

        if let Err(error) = self
            .store
            .unversioned_write({
                let sid = session_id.clone();
                let raw_session = raw_session.clone();
                let new_user_id = new_user_id.clone();
                move |db| {
                    AuthStore::complete_oauth_login(
                        db,
                        OAuthLogin {
                            session_id: &sid,
                            raw_session_token: &raw_session,
                            new_user_id: &new_user_id,
                            login: &profile.login,
                            email: profile.email.as_deref(),
                            display_name: profile.display_name.as_deref(),
                            user_agent: user_agent.as_deref(),
                            now,
                            expires_at: exp,
                        },
                    )
                }
            })
            .await
        {
            let status = match error {
                AuthError::Forbidden(_) => StatusCode::FORBIDDEN,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            return HostedResponse::text(status, &error.to_string());
        }

        let redirect_target = sanitize_redirect_to(state_record.redirect_to.as_deref());
        let session_cookie = format_cookie(
            SESSION_COOKIE_NAME,
            &raw_session,
            ttl,
            expected.is_https(),
            "/",
        );
        let state_clear = clear_cookie(OAUTH_STATE_COOKIE_NAME, expected.is_https(), AUTH_BASE);
        HostedResponse::redirect_with_cookies(&redirect_target, &[&session_cookie, &state_clear])
    }

    async fn handle_logout(&self, parts: &http::request::Parts) -> HostedResponse {
        let expected = match self.expected_origin() {
            Ok(origin) => origin.clone(),
            Err(response) => return *response,
        };
        if let Err(response) = check_origin_header(&parts.headers, &expected, true) {
            return *response;
        }
        if let Ok(Some(cookie)) = single_header(&parts.headers, header::COOKIE.as_str())
            && let Some(raw_session) = cookie_value(cookie, SESSION_COOKIE_NAME)
        {
            let raw_session = raw_session.to_owned();
            let now = Timestamp::now();
            if let Ok(effect) = self
                .store
                .unversioned_write(move |db| AuthStore::logout_oauth_session(db, &raw_session, now))
                .await
            {
                self.revocations.revoke(&effect);
            }
        }
        let cleared = clear_cookie(SESSION_COOKIE_NAME, expected.is_https(), "/");
        let mut response = HostedResponse::json(StatusCode::OK, &json!({ "loggedOut": true }));
        response.headers.push((header::SET_COOKIE, cleared));
        response
    }

    async fn handle_ws_ticket(&self, parts: &http::request::Parts) -> HostedResponse {
        let identity = match self
            .authenticate_with_origin(parts, has_session_cookie(&parts.headers), false)
            .await
        {
            Ok(identity) => identity,
            Err(response) => return *response,
        };

        let now = Timestamp::now();
        let exp = plus_seconds(now, WS_TICKET_TTL_SECS);
        let raw_ticket = random_secret(32);
        let ticket_id = format!("wst_{}", random_secret(12));
        let actor_name = identity
            .login
            .unwrap_or_else(|| identity.principal.id().to_owned());
        let principal = identity.principal;
        let session_id = identity.session_id;
        let token_id = identity.token_id;
        if let Err(error) = self
            .store
            .unversioned_write({
                let raw_ticket = raw_ticket.clone();
                move |db| {
                    AuthStore::issue_ws_ticket(
                        db,
                        NewWsTicket {
                            id: &ticket_id,
                            raw_ticket: &raw_ticket,
                            principal: &principal,
                            session_id: session_id.as_deref(),
                            token_id: token_id.as_deref(),
                            actor_name: &actor_name,
                            now,
                            expires_at: exp,
                        },
                    )
                }
            })
            .await
        {
            return HostedResponse::text(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
        }
        HostedResponse::json(
            StatusCode::OK,
            &json!({
                "ticket": raw_ticket,
                "expiresAt": format_utc_seconds(exp),
            }),
        )
    }

    async fn handle_device_start(&self, bytes: &[u8]) -> HostedResponse {
        let expected = match self.expected_origin() {
            Ok(origin) => origin.clone(),
            Err(response) => return *response,
        };
        let label = if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            None
        } else {
            let Ok(parsed) = serde_json::from_slice::<DeviceStartBody>(bytes) else {
                return HostedResponse::text(StatusCode::BAD_REQUEST, "invalid JSON body");
            };
            if let Some(ref l) = parsed.label
                && !is_valid_token_label(l)
            {
                return HostedResponse::text(
                    StatusCode::BAD_REQUEST,
                    "token label must be a 1-32 char lowercase slug and not a reserved actor name",
                );
            }
            parsed.label
        };
        let interval = self
            .config
            .device_poll_interval_secs
            .unwrap_or(DEFAULT_DEVICE_POLL_INTERVAL_SECS)
            .max(0);
        let raw_device_code = random_secret(32);
        let now = Timestamp::now();
        let exp = plus_seconds(now, DEVICE_CODE_TTL_SECS);
        for _ in 0..5 {
            let user_code = random_user_code();
            let res = self
                .store
                .unversioned_write({
                    let raw = raw_device_code.clone();
                    let uc = user_code.clone();
                    let lbl = label.clone();
                    move |db| {
                        AuthStore::create_device_code(
                            db,
                            NewDeviceCode {
                                raw_device_code: &raw,
                                user_code: &uc,
                                token_label: lbl.as_deref(),
                                interval_secs: interval,
                                now,
                                expires_at: exp,
                            },
                        )
                    }
                })
                .await;
            match res {
                Ok(rec) => {
                    let verification_uri = format!("{expected}{AUTH_BASE}/device");
                    let verification_uri_complete =
                        format!("{verification_uri}?user_code={}", rec.user_code);
                    return HostedResponse::json(
                        StatusCode::OK,
                        &json!({
                            "deviceCode": raw_device_code,
                            "userCode": rec.user_code,
                            "verificationUri": verification_uri,
                            "verificationUriComplete": verification_uri_complete,
                            "expiresIn": DEVICE_CODE_TTL_SECS,
                            "interval": interval,
                        }),
                    );
                }
                Err(AuthError::Conflict(_)) => continue,
                Err(AuthError::TooManyRequests) => {
                    let mut response = HostedResponse::text(
                        StatusCode::TOO_MANY_REQUESTS,
                        "too many pending device logins; retry later",
                    );
                    response.headers.push((header::RETRY_AFTER, "60".into()));
                    return response;
                }
                Err(_) => {
                    return HostedResponse::text(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal server error",
                    );
                }
            }
        }
        HostedResponse::text(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to allocate user code",
        )
    }

    async fn handle_device_page(&self, parts: &http::request::Parts) -> HostedResponse {
        let raw_code = query_param(&parts.uri, "user_code");
        let normalized_code = raw_code.as_deref().and_then(normalize_user_code);
        let wants_json = accepts_json(&parts.headers);
        let identity = match self.authenticate(parts, false).await {
            Ok(AuthOutcome::Authenticated(identity)) => identity,
            Ok(AuthOutcome::Unauthenticated(msg)) => {
                if !wants_json && self.config.oauth.is_some() {
                    let next = match &normalized_code {
                        Some(code) => format!("{AUTH_BASE}/device?user_code={code}"),
                        None => format!("{AUTH_BASE}/device"),
                    };
                    let login = format!(
                        "{AUTH_BASE}/login?redirect={}",
                        percent_encode_component(&next)
                    );
                    return HostedResponse::redirect_with_cookies(&login, &[]);
                }
                return HostedResponse::unauthorized(&msg);
            }
            Err(response) => return *response,
        };
        if identity.user_id.is_none() {
            return HostedResponse::text(StatusCode::FORBIDDEN, "user authentication required");
        }
        let now = Timestamp::now();
        let pending = if let Some(code) = normalized_code.clone() {
            match self
                .store
                .unversioned_read(move |db| AuthStore::find_pending_device_code(db, &code, now))
                .await
            {
                Ok(found) => found,
                Err(error) => {
                    return HostedResponse::text(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &error.to_string(),
                    );
                }
            }
        } else {
            None
        };
        if wants_json {
            return HostedResponse::json(
                StatusCode::OK,
                &json!({
                    "userCode": normalized_code,
                    "pending": pending.is_some(),
                    "login": identity.login,
                }),
            );
        }
        let escaped_code = html_escape(normalized_code.as_deref().unwrap_or(""));
        let escaped_login = html_escape(identity.login.as_deref().unwrap_or("user"));
        let note = match (&normalized_code, &pending) {
            (Some(_), Some(_)) => "Confirm the code shown in your terminal:",
            (Some(_), None) => "That code is invalid or expired. Check your terminal:",
            (None, _) => "Enter the code shown in your terminal:",
        };
        let html = format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Quadratique Device Login</title>\
             <style>body{{font-family:system-ui,sans-serif;max-width:440px;margin:4rem auto;padding:0 1rem}}\
             input{{font:600 1.25rem monospace;padding:.5rem;width:100%;box-sizing:border-box;text-transform:uppercase}}\
             .actions{{display:flex;gap:.75rem;margin-top:1rem}}button{{padding:.6rem 1.1rem;font-size:1rem;cursor:pointer}}</style></head>\
             <body><h1>Approve CLI Login</h1><p>Signed in as <strong>{escaped_login}</strong>.</p><p>{note}</p>\
             <form method=\"POST\" action=\"{AUTH_BASE}/device/approve\">\
             <input name=\"user_code\" value=\"{escaped_code}\" placeholder=\"XXXX-XXXX\" required maxlength=\"16\" autocomplete=\"off\">\
             <div class=\"actions\"><button type=\"submit\" name=\"decision\" value=\"approve\">Approve</button>\
             <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button></div></form></body></html>"
        );
        let mut response = HostedResponse::frame_deny_html(
            html,
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'",
        );
        // Fetch sets Origin: null on same-origin POST forms from no-referrer documents.
        response
            .headers
            .push((header::REFERRER_POLICY, "same-origin".into()));
        response
    }

    async fn handle_device_approve(
        &self,
        parts: &http::request::Parts,
        bytes: &[u8],
    ) -> HostedResponse {
        let identity = match self
            .authenticate_with_origin(parts, has_session_cookie(&parts.headers), false)
            .await
        {
            Ok(identity) => identity,
            Err(response) => return *response,
        };
        let Some(user_id) = identity.user_id else {
            return HostedResponse::text(StatusCode::FORBIDDEN, "user authentication required");
        };
        if identity.token_id.is_some() {
            return HostedResponse::text(
                StatusCode::FORBIDDEN,
                "device login must be approved from an interactive browser session",
            );
        }
        let is_json_ct = parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("application/json"));
        let (raw_code, approve) = if is_json_ct
            || bytes
                .iter()
                .find(|b| !b.is_ascii_whitespace())
                .is_some_and(|&b| b == b'{')
        {
            let Ok(parsed) = serde_json::from_slice::<DeviceApproveBody>(bytes) else {
                return HostedResponse::text(
                    StatusCode::BAD_REQUEST,
                    "expected JSON with userCode",
                );
            };
            (parsed.user_code, parsed.approve.unwrap_or(true))
        } else {
            let Ok(form) = std::str::from_utf8(bytes) else {
                return HostedResponse::text(StatusCode::BAD_REQUEST, "invalid form body");
            };
            let Some(code) = form_param(form, "user_code") else {
                return HostedResponse::text(StatusCode::BAD_REQUEST, "missing user_code");
            };
            let approve = !matches!(form_param(form, "decision").as_deref(), Some("deny"));
            (code, approve)
        };
        let Some(code) = normalize_user_code(&raw_code) else {
            return HostedResponse::text(StatusCode::BAD_REQUEST, "invalid user_code");
        };
        let now = Timestamp::now();
        match self
            .store
            .unversioned_write({
                let code = code.clone();
                move |db| AuthStore::decide_device_code(db, &code, &user_id, approve, now)
            })
            .await
        {
            Ok(true) => {
                if is_json_ct || accepts_json(&parts.headers) {
                    HostedResponse::json(
                        StatusCode::OK,
                        &json!({ "approved": approve, "userCode": code }),
                    )
                } else {
                    let word = if approve { "approved" } else { "denied" };
                    let escaped_code = html_escape(&code);
                    let html = format!(
                        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Quadratique Device Login</title></head>\
                         <body><h1>Device {word}</h1><p>Code <code>{escaped_code}</code> has been {word}. You can return to your terminal.</p></body></html>"
                    );
                    HostedResponse::frame_deny_html(
                        html,
                        "default-src 'none'; frame-ancestors 'none'",
                    )
                }
            }
            Ok(false) => {
                HostedResponse::text(StatusCode::NOT_FOUND, "unknown or expired user code")
            }
            Err(error) => {
                HostedResponse::text(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
            }
        }
    }

    async fn handle_device_token(&self, bytes: &[u8]) -> HostedResponse {
        let Ok(parsed) = serde_json::from_slice::<DeviceTokenBody>(bytes) else {
            return HostedResponse::json(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "invalid_request" }),
            );
        };
        if parsed.device_code.trim().is_empty() {
            return HostedResponse::json(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "invalid_request" }),
            );
        }
        let Ok(raw_token) = new_api_token_value() else {
            return HostedResponse::text(
                StatusCode::INTERNAL_SERVER_ERROR,
                "random generator unavailable",
            );
        };
        let token_id = format!("tok_{}", random_secret(16));
        let mut suffix = [0u8; 4];
        if getrandom::fill(&mut suffix).is_err() {
            return HostedResponse::text(
                StatusCode::INTERNAL_SERVER_ERROR,
                "random generator unavailable",
            );
        }
        let default_label = format!("cli-{}", hex_lower(&suffix));
        let now = Timestamp::now();
        match self
            .store
            .unversioned_write(move |db| {
                AuthStore::exchange_device_code(
                    db,
                    &parsed.device_code,
                    &token_id,
                    &raw_token,
                    &default_label,
                    now,
                )
                .map(|outcome| (outcome, raw_token))
            })
            .await
        {
            Ok((DevicePollOutcome::AuthorizationPending, _)) => HostedResponse::json(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "authorization_pending" }),
            ),
            Ok((DevicePollOutcome::SlowDown, _)) => {
                HostedResponse::json(StatusCode::BAD_REQUEST, &json!({ "error": "slow_down" }))
            }
            Ok((DevicePollOutcome::AccessDenied, _)) => HostedResponse::json(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "access_denied" }),
            ),
            Ok((DevicePollOutcome::ExpiredToken, _)) => HostedResponse::json(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "expired_token" }),
            ),
            Ok((DevicePollOutcome::Approved { token, user }, raw_token)) => HostedResponse::json(
                StatusCode::OK,
                &json!({
                    "token": raw_token,
                    "tokenLabel": token.label,
                    "user": {
                        "id": user.id,
                        "login": user.login,
                    },
                }),
            ),
            Err(error) => {
                HostedResponse::text(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
            }
        }
    }

    async fn require_admin(
        &self,
        parts: &http::request::Parts,
        require_origin: bool,
    ) -> HostedResult<AuthenticatedIdentity> {
        let identity = self
            .authenticate_with_origin(parts, require_origin, false)
            .await?;
        if identity.role == Some(Role::Admin) {
            Ok(identity)
        } else {
            Err(Box::new(HostedResponse::text(
                StatusCode::FORBIDDEN,
                "admin role required",
            )))
        }
    }

    async fn handle_allowlist_list(&self, parts: &http::request::Parts) -> HostedResponse {
        if let Err(response) = self.require_admin(parts, false).await {
            return *response;
        }
        match self.store.unversioned_read(AuthStore::list_allowlist).await {
            Ok(entries) => {
                let items: Vec<_> = entries.iter().map(allowlist_entry_json).collect();
                HostedResponse::json(StatusCode::OK, &json!({ "items": items }))
            }
            Err(error) => {
                HostedResponse::text(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
            }
        }
    }

    async fn handle_allowlist_add(
        &self,
        parts: &http::request::Parts,
        bytes: &[u8],
    ) -> HostedResponse {
        let has_cookie = has_session_cookie(&parts.headers);
        let caller = match self.require_admin(parts, has_cookie).await {
            Ok(caller) => caller,
            Err(response) => return *response,
        };
        let Ok(input) = serde_json::from_slice::<AllowlistAddBody>(bytes) else {
            return HostedResponse::text(StatusCode::BAD_REQUEST, "expected JSON with login");
        };
        let role = match input.role.as_deref() {
            None => Role::Member,
            Some(raw) => match Role::parse(raw) {
                Some(role) => role,
                None => {
                    return HostedResponse::text(
                        StatusCode::BAD_REQUEST,
                        "role must be admin or member",
                    );
                }
            },
        };
        let now = Timestamp::now();
        let invited_by = caller.login;
        match self
            .store
            .unversioned_write(move |db| {
                AuthStore::add_allowlist(db, &input.login, role, invited_by.as_deref(), now)
            })
            .await
        {
            Ok(entry) => HostedResponse::json(StatusCode::OK, &allowlist_entry_json(&entry)),
            Err(error) => HostedResponse::text(StatusCode::BAD_REQUEST, &error.to_string()),
        }
    }

    async fn handle_allowlist_remove(
        &self,
        parts: &http::request::Parts,
        suffix: &str,
    ) -> HostedResponse {
        let has_cookie = has_session_cookie(&parts.headers);
        if let Err(response) = self.require_admin(parts, has_cookie).await {
            return *response;
        }
        let login = suffix
            .strip_prefix("/allowlist/")
            .map(percent_decode)
            .filter(|s| !s.is_empty())
            .or_else(|| query_param(&parts.uri, "login"));
        let Some(login) = login else {
            return HostedResponse::text(StatusCode::BAD_REQUEST, "missing login to remove");
        };
        let now = Timestamp::now();
        match self
            .store
            .unversioned_write({
                let login = login.clone();
                move |db| AuthStore::remove_allowlist(db, &login, now)
            })
            .await
        {
            Ok(effect) => {
                self.revocations.revoke(&effect);
                HostedResponse::json(
                    StatusCode::OK,
                    &json!({
                        "removed": login.trim().to_ascii_lowercase(),
                        "revokedSessions": effect.session_ids.len(),
                        "revokedTokens": effect.token_ids.len(),
                    }),
                )
            }
            Err(AuthError::NotFound(msg)) => HostedResponse::text(StatusCode::NOT_FOUND, &msg),
            Err(error) => {
                HostedResponse::text(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
            }
        }
    }
}

#[derive(Deserialize)]
struct DeviceStartBody {
    label: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceApproveBody {
    #[serde(alias = "user_code")]
    user_code: String,
    #[serde(default)]
    approve: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceTokenBody {
    #[serde(alias = "device_code")]
    device_code: String,
}

#[derive(Deserialize)]
struct AllowlistAddBody {
    login: String,
    #[serde(default)]
    role: Option<String>,
}

struct HostedSessionStore {
    store: Store,
    user_id: Option<String>,
    role: Role,
    current_session_id: Option<String>,
    revocations: Arc<dyn RevocationSink>,
}

impl SessionStore for HostedSessionStore {
    fn list(&self) -> BoxFuture<'_, Result<Vec<AuthSessionInfo>, String>> {
        let Some(user_id) = self.user_id.clone() else {
            return Box::pin(std::future::ready(Ok(Vec::new())));
        };
        let store = self.store.clone();
        let current = self.current_session_id.clone();
        Box::pin(async move {
            let now = Timestamp::now();
            let rows = store
                .unversioned_read(move |db| AuthStore::list_oauth_sessions(db, &user_id, now))
                .await
                .map_err(|e| e.to_string())?;
            Ok(rows
                .into_iter()
                .map(|r| AuthSessionInfo {
                    current: current.as_deref() == Some(r.id.as_str()),
                    id: r.id,
                    created_at: r.created_at,
                    expires_at: r.expires_at,
                    last_seen_at: r.last_seen_at,
                    user_agent: r.user_agent,
                })
                .collect())
        })
    }

    fn revoke<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        if self.user_id.is_none() && self.role != Role::Admin {
            return Box::pin(std::future::ready(Err("not_found".into())));
        }
        let store = self.store.clone();
        let owner = (self.role != Role::Admin)
            .then(|| self.user_id.clone())
            .flatten();
        let session_id = session_id.to_owned();
        let revocations = Arc::clone(&self.revocations);
        Box::pin(async move {
            let now = Timestamp::now();
            let outcome = store
                .unversioned_write(move |db| {
                    AuthStore::revoke_oauth_session(db, owner.as_deref(), &session_id, now)
                })
                .await;
            match outcome {
                Ok((effect, revoked)) => {
                    revocations.revoke(&effect);
                    Ok(revoked)
                }
                Err(AuthError::NotFound(_)) => Err("not_found".into()),
                Err(error) => Err(error.to_string()),
            }
        })
    }
}

struct HostedNotificationStore {
    hub: Arc<NotificationHub>,
    role: Role,
    actor_name: Option<String>,
}

impl HostedNotificationStore {
    fn require_admin(&self) -> Result<(), NotificationStoreError> {
        if self.role == Role::Admin {
            Ok(())
        } else {
            Err(NotificationStoreError::AdminOnly)
        }
    }
}

impl NotificationStore for HostedNotificationStore {
    fn list(&self) -> BoxFuture<'_, Result<Vec<NotificationSinkSummary>, NotificationStoreError>> {
        if let Err(err) = self.require_admin() {
            return Box::pin(std::future::ready(Err(err)));
        }
        let hub = Arc::clone(&self.hub);
        Box::pin(async move { hub.list().await })
    }

    fn create<'a>(
        &'a self,
        input: CreateNotificationSink,
    ) -> BoxFuture<'a, Result<NotificationSinkSummary, NotificationStoreError>> {
        if let Err(err) = self.require_admin() {
            return Box::pin(std::future::ready(Err(err)));
        }
        let hub = Arc::clone(&self.hub);
        let actor_name = self.actor_name.clone();
        Box::pin(async move { hub.create(actor_name, input).await })
    }

    fn update<'a>(
        &'a self,
        input: UpdateNotificationSink,
    ) -> BoxFuture<'a, Result<NotificationSinkSummary, NotificationStoreError>> {
        if let Err(err) = self.require_admin() {
            return Box::pin(std::future::ready(Err(err)));
        }
        let hub = Arc::clone(&self.hub);
        let actor_name = self.actor_name.clone();
        Box::pin(async move { hub.update(actor_name, input).await })
    }

    fn delete<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool, NotificationStoreError>> {
        if let Err(err) = self.require_admin() {
            return Box::pin(std::future::ready(Err(err)));
        }
        let hub = Arc::clone(&self.hub);
        let id = id.to_owned();
        Box::pin(async move { hub.delete(&id).await })
    }

    fn test<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<NotificationTestResult, NotificationStoreError>> {
        if let Err(err) = self.require_admin() {
            return Box::pin(std::future::ready(Err(err)));
        }
        let hub = Arc::clone(&self.hub);
        let actor_name = self.actor_name.clone();
        let id = id.to_owned();
        Box::pin(async move { hub.test(actor_name, &id).await })
    }
}

struct HostedCredentials {
    store: Store,
    token_files: Option<Arc<dyn TokenFileCreator>>,
    user_id: Option<String>,
    revocations: Arc<dyn RevocationSink>,
}

impl CredentialStore for HostedCredentials {
    fn create<'a>(
        &'a self,
        label: &'a str,
        file: &'a str,
    ) -> BoxFuture<'a, Result<Token, CredentialCreateError>> {
        let Some(token_files) = self.token_files.clone() else {
            return Box::pin(std::future::ready(Err(CredentialCreateError::Io(
                "file-based token creation is not available in Worker mode".into(),
            ))));
        };
        let store = self.store.clone();
        let user_id = self.user_id.clone();
        let label = label.to_owned();
        let file = file.to_owned();
        Box::pin(async move {
            let (value, guard) = token_files.create(&label, &file).await?;
            let token_id = format!("tok_{}", random_secret(16));
            let now = Timestamp::now();
            let created = store
                .unversioned_write(move |db| {
                    AuthStore::create_token(
                        db,
                        &token_id,
                        user_id.as_deref(),
                        &label,
                        &value,
                        now,
                        None,
                    )
                })
                .await;
            match created {
                Ok(record) => {
                    guard.keep();
                    Ok(Token {
                        label: record.label,
                        created: record.created_at,
                    })
                }
                Err(AuthError::Conflict(_)) => Err(CredentialCreateError::LabelTaken),
                Err(error) => Err(CredentialCreateError::Io(error.to_string())),
            }
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Token>, String>> {
        let store = self.store.clone();
        let user_id = self.user_id.clone();
        Box::pin(async move {
            let rows = store
                .unversioned_read(move |db| {
                    let scope = user_id
                        .as_deref()
                        .map_or(TokenScope::Workspace, TokenScope::User);
                    AuthStore::list_tokens(db, scope, true)
                })
                .await
                .map_err(|e| e.to_string())?;
            Ok(rows
                .into_iter()
                .map(|r| Token {
                    label: r.label,
                    created: r.created_at,
                })
                .collect())
        })
    }

    fn revoke<'a>(&'a self, label: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        let store = self.store.clone();
        let user_id = self.user_id.clone();
        let label = label.to_owned();
        let revocations = Arc::clone(&self.revocations);
        Box::pin(async move {
            let now = Timestamp::now();
            match store
                .unversioned_write(move |db| {
                    let scope = user_id
                        .as_deref()
                        .map_or(TokenScope::Workspace, TokenScope::User);
                    AuthStore::revoke_token(db, &label, scope, now)
                })
                .await
            {
                Ok((effect, revoked)) => {
                    revocations.revoke(&effect);
                    Ok(revoked)
                }
                Err(AuthError::NotFound(_)) => Ok(false),
                Err(error) => Err(error.to_string()),
            }
        })
    }
}

pub fn path_has_prefix(path: &str, base: &str) -> bool {
    path == base
        || path
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub fn is_ws_upgrade_parts(parts: &http::request::Parts) -> bool {
    parts.method == Method::GET
        && parts
            .headers
            .get(header::UPGRADE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("websocket"))
}

pub fn is_event_stream_headers(headers: &http::HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"))
}

pub fn check_origin_header(
    headers: &http::HeaderMap,
    expected: &Origin,
    require_origin: bool,
) -> HostedResult<()> {
    let origin = single_header_with(headers, header::ORIGIN.as_str(), HostedResponse::forbidden)?;
    validate_origin(origin, expected, require_origin)
        .map_err(|e| Box::new(HostedResponse::forbidden(&e.to_string())))
}

pub fn has_session_cookie(headers: &http::HeaderMap) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|c| cookie_value(c, SESSION_COOKIE_NAME).is_some())
}

pub fn query_param(uri: &Uri, wanted: &str) -> Option<String> {
    form_param(uri.query()?, wanted)
}

pub fn header_pairs(headers: &http::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_owned(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect()
}

fn parse_exp_secs(raw: &str) -> Option<i64> {
    raw.parse::<Timestamp>().ok().map(Timestamp::as_second)
}

fn allowlist_entry_json(entry: &AllowlistEntry) -> serde_json::Value {
    json!({
        "login": entry.login,
        "role": entry.role.as_str(),
        "invitedBy": entry.invited_by,
        "createdAt": entry.created_at,
    })
}

fn single_header<'a>(headers: &'a http::HeaderMap, name: &str) -> HostedResult<Option<&'a str>> {
    single_header_with(headers, name, HostedResponse::unauthorized)
}

fn single_header_with<'a>(
    headers: &'a http::HeaderMap,
    name: &str,
    on_err: fn(&str) -> HostedResponse,
) -> HostedResult<Option<&'a str>> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (Some(v), None) => v
            .to_str()
            .map(Some)
            .map_err(|_| Box::new(on_err(&format!("invalid {name} header")))),
        (Some(_), Some(_)) => Err(Box::new(on_err(&format!("multiple {name} headers")))),
        (None, _) => Ok(None),
    }
}

fn form_param(query: &str, wanted: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == wanted {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn random_secret(num_bytes: usize) -> String {
    crate::auth::random_secret(num_bytes).expect("CSPRNG available")
}

fn random_user_code() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("CSPRNG available");
    let mut out = String::with_capacity(9);
    for (i, b) in bytes.into_iter().enumerate() {
        if i == 4 {
            out.push('-');
        }
        out.push(char::from(USER_CODE_ALPHABET[(b & 31) as usize]));
    }
    out
}

fn accepts_json(headers: &http::HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.to_ascii_lowercase().contains("application/json"))
}

fn accepts_gzip(headers: &http::HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| {
            v.split(',').any(|enc| {
                enc.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("gzip")
            })
        })
}

fn is_gzip_encoded(headers: &http::HeaderMap) -> bool {
    headers
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.to_ascii_lowercase().contains("gzip"))
}

fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn referrer_policies(resp: &HostedResponse) -> Vec<String> {
        resp.standard_headers()
            .into_iter()
            .filter(|(name, _)| *name == header::REFERRER_POLICY)
            .map(|(_, value)| value)
            .collect()
    }

    #[test]
    fn standard_headers_default_referrer_policy_and_allow_override() {
        assert_eq!(
            referrer_policies(&HostedResponse::text(StatusCode::OK, "ok")),
            vec!["no-referrer"]
        );
        assert_eq!(
            referrer_policies(&HostedResponse::json(StatusCode::OK, &json!({}))),
            vec!["no-referrer"]
        );
        assert_eq!(
            referrer_policies(&HostedResponse::redirect_with_cookies("/auth/login", &[])),
            vec!["no-referrer"]
        );
        assert_eq!(
            referrer_policies(&HostedResponse::frame_deny_html(
                "<html/>".into(),
                "default-src 'none'",
            )),
            vec!["no-referrer"]
        );

        let mut overridden =
            HostedResponse::frame_deny_html("<html/>".into(), "default-src 'none'");
        overridden
            .headers
            .push((header::REFERRER_POLICY, "same-origin".into()));
        assert_eq!(referrer_policies(&overridden), vec!["same-origin"]);
    }
}
