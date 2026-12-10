use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use acid_cat_core::Application;
use acid_cat_core::http::{HttpOptions, HttpSurface};
use acid_cat_core::remote::{Handler, Refusal, RequestBody, ResponseBody, Routes};
use bytes::Bytes;
use futures::future::BoxFuture;
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri, header};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use jiff::Timestamp;
use quadratique_core::app::{
    ACTOR_HEADER, AuthSessionInfo, Context, CredentialCreateError, CredentialStore, GitRuntime,
    SessionStore, Token, caller_of,
};
use quadratique_core::auth::csrf::{
    OAUTH_STATE_COOKIE_NAME, Origin, SESSION_COOKIE_NAME, clear_cookie, cookie_value,
    format_cookie, parse_https_or_loopback_uri, validate_origin,
};
use quadratique_core::auth::jwt::{CfAccessIdentity, JwtError, verify_cf_access_jwt};
use quadratique_core::auth::oauth::{
    OAuthProviderConfig, build_authorize_url, parse_token_response, parse_userinfo,
    percent_encode_component, sanitize_redirect_to, token_exchange_body,
};
use quadratique_core::auth::store::{
    AllowlistEntry, AuthError, AuthStore, DevicePollOutcome, NewDeviceCode, NewWsTicket,
    OAuthLogin, RevocationEffect, Role, TokenScope, normalize_user_code,
};
use quadratique_core::auth::{format_utc_seconds, plus_seconds};
use quadratique_core::domain::{
    Actor, Binding, Caller, FIXED_ACTOR_NAMES, Principal, WorkingCopy, is_valid_token_label,
};
use quadratique_core::forge::{
    ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse, ForgeService, WebhookError,
};
use serde::Deserialize;
use serde_json::json;
use subtle::ConstantTimeEq as _;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use crate::credentials::{create_token_file, validate_token_file};
use crate::pairing::{
    BodyError, answer as text_response, ends_when_replaced, is_event_stream, no_store_response,
    read_bounded, read_bounded_checked, unauthorized_message as unauthorized_response,
};
use crate::serve::{ConnectionRevoker, on_end};
use crate::store::Store;
use crate::web::{WEB_BASE, WEB_TARGET, WEBMCP_BASE, WEBMCP_TARGET};

pub const API_BASE: &str = "/api";
pub const API_TARGET: &str = "socket";
pub const AUTH_BASE: &str = "/auth";
pub const WEBHOOKS_BASE: &str = "/webhooks";
const WEBHOOK_MAX_BYTES: usize = 2 * 1024 * 1024;

const OAUTH_STATE_TTL_SECS: i64 = 600;
const DEVICE_CODE_TTL_SECS: i64 = 600;
const DEFAULT_DEVICE_POLL_INTERVAL_SECS: i64 = 5;
pub(crate) const DEFAULT_SESSION_TTL_SECS: i64 = 30 * 24 * 3600;
const DEFAULT_JWKS_TTL: Duration = Duration::from_secs(300);
const DEFAULT_JWKS_MIN_REFRESH: Duration = Duration::from_secs(30);
const WS_TICKET_TTL_SECS: i64 = 60;
const HTTP_CLIENT_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_CLIENT_MAX_BYTES: usize = 1024 * 1024;
const USER_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Default)]
struct RegistryState {
    next_id: u64,
    by_tag: HashMap<String, HashMap<u64, CancellationToken>>,
}

#[derive(Default)]
pub struct CancellationRegistry {
    state: Mutex<RegistryState>,
}

pub struct CancellationGuard {
    registry: Arc<CancellationRegistry>,
    id: u64,
    tags: Vec<String>,
}

impl Drop for CancellationGuard {
    fn drop(&mut self) {
        if self.tags.is_empty() {
            return;
        }
        let mut state = self
            .registry
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for tag in &self.tags {
            if let Some(entries) = state.by_tag.get_mut(tag) {
                entries.remove(&self.id);
                if entries.is_empty() {
                    state.by_tag.remove(tag);
                }
            }
        }
    }
}

impl CancellationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        self: &Arc<Self>,
        tags: &[String],
        token: CancellationToken,
    ) -> CancellationGuard {
        if tags.is_empty() || token.is_cancelled() {
            return CancellationGuard {
                registry: Arc::clone(self),
                id: 0,
                tags: Vec::new(),
            };
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.next_id = state.next_id.wrapping_add(1);
        let id = state.next_id;
        for tag in tags {
            state
                .by_tag
                .entry(tag.clone())
                .or_default()
                .insert(id, token.clone());
        }
        CancellationGuard {
            registry: Arc::clone(self),
            id,
            tags: tags.to_vec(),
        }
    }

    pub fn revoke(&self, effect: &RevocationEffect) {
        let tags = effect.tags();
        if tags.is_empty() {
            return;
        }
        let mut cancelled = Vec::new();
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for tag in tags {
                if let Some(entries) = state.by_tag.remove(&tag) {
                    cancelled.extend(entries.into_values());
                }
            }
        }
        for token in cancelled {
            token.cancel();
        }
    }

    pub fn active_registrations(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_tag
            .values()
            .map(HashMap::len)
            .sum()
    }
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

#[derive(Default)]
struct JwksCache {
    entry: Option<(Instant, String)>,
    last_refresh: Option<Instant>,
}

pub struct HttpJwksProvider {
    url: String,
    http: Arc<dyn OAuthHttpClient>,
    ttl: Duration,
    min_refresh_interval: Duration,
    cache: tokio::sync::Mutex<JwksCache>,
}

impl HttpJwksProvider {
    pub fn new(url: impl Into<String>, http: Arc<dyn OAuthHttpClient>) -> Self {
        Self {
            url: url.into(),
            http,
            ttl: DEFAULT_JWKS_TTL,
            min_refresh_interval: DEFAULT_JWKS_MIN_REFRESH,
            cache: tokio::sync::Mutex::new(JwksCache::default()),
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
            if let Some((fetched_at, body)) = guard.entry.as_ref()
                && fetched_at.elapsed() < self.ttl
            {
                return Ok(body.clone());
            }
            let body = self.http.get_json(&self.url, None).await?;
            guard.entry = Some((Instant::now(), body.clone()));
            Ok(body)
        })
    }

    fn refresh_jwks(&self) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            let mut guard = self.cache.lock().await;
            if guard
                .last_refresh
                .is_some_and(|at| at.elapsed() < self.min_refresh_interval)
                && let Some((_, body)) = guard.entry.as_ref()
            {
                return Ok(body.clone());
            }
            let body = self.http.get_json(&self.url, None).await?;
            let now = Instant::now();
            guard.entry = Some((now, body.clone()));
            guard.last_refresh = Some(now);
            Ok(body)
        })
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

pub struct NativeHttpClient {
    tls: Arc<rustls::ClientConfig>,
}

impl Default for NativeHttpClient {
    fn default() -> Self {
        Self::with_extra_root_certs(Vec::new()).expect("default TLS root certs are valid")
    }
}

fn build_client_tls_config(
    extra: Vec<rustls::pki_types::CertificateDer<'static>>,
) -> Result<rustls::ClientConfig, String> {
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    for cert in extra {
        roots
            .add(cert)
            .map_err(|error| format!("invalid extra root certificate: {error}"))?;
    }
    rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|error| format!("TLS config failed: {error}"))?
        .with_root_certificates(roots)
        .with_no_client_auth()
        .pipe_ok()
}

trait PipeOk: Sized {
    fn pipe_ok<E>(self) -> Result<Self, E> {
        Ok(self)
    }
}

impl PipeOk for rustls::ClientConfig {}

impl NativeHttpClient {
    pub fn with_extra_root_certs(
        extra: Vec<rustls::pki_types::CertificateDer<'static>>,
    ) -> Result<Self, String> {
        let tls = build_client_tls_config(extra)?;
        Ok(Self { tls: Arc::new(tls) })
    }
    pub async fn post_json(
        &self,
        url: &str,
        json_body: &str,
    ) -> Result<(StatusCode, String), String> {
        let body = json_body.to_owned();
        let (status, _, text) = self
            .send_raw(
                Method::POST,
                url,
                Some(("application/json", body)),
                None,
                &[],
            )
            .await?;
        Ok((status, text))
    }

    async fn send_request(
        &self,
        method: Method,
        url: &str,
        body: Option<String>,
        bearer: Option<&str>,
    ) -> Result<String, String> {
        let content = body.map(|form| ("application/x-www-form-urlencoded", form));
        let (status, _, text) = self.send_raw(method, url, content, bearer, &[]).await?;
        if !status.is_success() {
            return Err(format!("{url} answered {status}"));
        }
        Ok(text)
    }

    async fn send_raw(
        &self,
        method: Method,
        url: &str,
        body: Option<(&str, String)>,
        bearer: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> Result<(StatusCode, Vec<(String, String)>, String), String> {
        let owned_headers: Vec<(String, String)> = extra_headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let url_owned = url.to_owned();
        let bearer_owned = bearer.map(str::to_owned);
        tokio::time::timeout(HTTP_CLIENT_TIMEOUT, async move {
            let uri: Uri = url_owned
                .parse()
                .map_err(|error| format!("invalid URL {url_owned}: {error}"))?;
            let (secure, host, port) = parse_https_or_loopback_uri(&uri)?;
            let stream = TcpStream::connect((host.as_str(), port))
                .await
                .map_err(|error| format!("connecting to {host}:{port} failed: {error}"))?;
            let path = uri.path_and_query().map_or("/", |pq| pq.as_str());
            let has_header = |target: &str| {
                owned_headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case(target))
            };
            let mut builder = Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, uri.authority().map_or("", |a| a.as_str()))
                .header(header::CONNECTION, "close");
            if !has_header("accept") {
                builder = builder.header(header::ACCEPT, "application/json");
            }
            if !has_header("user-agent") {
                builder = builder.header(
                    header::USER_AGENT,
                    concat!("quadratique/", env!("CARGO_PKG_VERSION")),
                );
            }
            if let Some(token) = bearer_owned {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            for (k, v) in &owned_headers {
                if k.eq_ignore_ascii_case("host")
                    || k.eq_ignore_ascii_case("connection")
                    || (body.is_some() && k.eq_ignore_ascii_case("content-length"))
                {
                    continue;
                }
                builder = builder.header(k.as_str(), v.as_str());
            }
            let payload = if let Some((content_type, raw_body)) = body {
                if !has_header("content-type") {
                    builder = builder.header(header::CONTENT_TYPE, content_type);
                }
                Full::new(Bytes::from(raw_body))
            } else {
                Full::new(Bytes::new())
            };
            let request = builder.body(payload).map_err(|e| e.to_string())?;

            let response = if !secure {
                send_http1(TokioIo::new(stream), request, &uri).await?
            } else {
                let name = rustls::pki_types::ServerName::try_from(host.clone())
                    .map_err(|error| format!("invalid TLS host {host}: {error}"))?;
                let tls = tokio_rustls::TlsConnector::from(Arc::clone(&self.tls))
                    .connect(name, stream)
                    .await
                    .map_err(|error| format!("TLS with {host} failed: {error}"))?;
                send_http1(TokioIo::new(tls), request, &uri).await?
            };
            let status = response.status();
            let resp_headers = header_pairs(response.headers());
            let bytes = Limited::new(response.into_body(), HTTP_CLIENT_MAX_BYTES)
                .collect()
                .await
                .map_err(|error| format!("reading response from {uri} failed: {error}"))?
                .to_bytes();
            let text = String::from_utf8(bytes.to_vec())
                .map_err(|_| format!("{uri} returned non-UTF-8 response"))?;
            Ok((status, resp_headers, text))
        })
        .await
        .map_err(|_| format!("{url} timed out"))?
    }
}

fn header_pairs(headers: &http::HeaderMap) -> Vec<(String, String)> {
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

pub(crate) async fn send_http1<IO>(
    io: IO,
    request: Request<Full<Bytes>>,
    uri: &Uri,
) -> Result<Response<hyper::body::Incoming>, String>
where
    IO: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let failed = |error: hyper::Error| format!("requesting {uri} failed: {error}");
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(failed)?;
    tokio::spawn(connection);
    sender.send_request(request).await.map_err(failed)
}

impl OAuthHttpClient for NativeHttpClient {
    fn post_form<'a>(
        &'a self,
        url: &'a str,
        form_body: &'a str,
    ) -> BoxFuture<'a, Result<String, String>> {
        let form = form_body.to_owned();
        Box::pin(async move { self.send_request(Method::POST, url, Some(form), None).await })
    }

    fn get_json<'a>(
        &'a self,
        url: &'a str,
        bearer_token: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            self.send_request(Method::GET, url, None, bearer_token)
                .await
        })
    }
}

impl ForgeHttpClient for NativeHttpClient {
    fn send<'a>(
        &'a self,
        request: ForgeHttpRequest,
    ) -> BoxFuture<'a, Result<ForgeHttpResponse, String>> {
        Box::pin(async move {
            let header_refs: Vec<(&str, &str)> = request
                .headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let body = request.body.map(|b| ("application/json", b));
            let (status, headers, body) = self
                .send_raw(request.method, &request.url, body, None, &header_refs)
                .await?;
            Ok(ForgeHttpResponse {
                status: status.as_u16(),
                headers,
                body,
            })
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
pub struct HostedAuthConfig {
    pub public_origin: Arc<OnceLock<Origin>>,
    pub cf_access: Option<CfAccessConfig>,
    pub oauth: Option<OAuthConfig>,
    pub data_folder: Option<PathBuf>,
    pub device_poll_interval_secs: Option<i64>,
    pub forge: Option<Arc<ForgeService>>,
}

impl HostedAuthConfig {
    pub fn with_origin(origin: Origin) -> Self {
        let cell = Arc::new(OnceLock::new());
        let _ = cell.set(origin);
        Self {
            public_origin: cell,
            ..Self::default()
        }
    }
}

#[derive(Clone)]
pub struct HostedAuth {
    store: Store,
    app: Arc<Application<Context>>,
    git: Arc<dyn GitRuntime>,
    config: HostedAuthConfig,
    revocations: Arc<CancellationRegistry>,
}

type HttpResult<T> = Result<T, Box<Response<ResponseBody>>>;

#[derive(Clone)]
struct AuthenticatedRequest {
    principal: Principal,
    user_id: Option<String>,
    login: Option<String>,
    role: Option<Role>,
    session_id: Option<String>,
    token_id: Option<String>,
    cancel_token: CancellationToken,
}

enum AuthOutcome {
    Authenticated {
        identity: AuthenticatedRequest,
        tags: Vec<String>,
    },
    Unauthenticated(String),
}

impl HostedAuth {
    pub fn new(
        store: Store,
        app: Arc<Application<Context>>,
        git: Arc<dyn GitRuntime>,
        config: HostedAuthConfig,
    ) -> Self {
        Self {
            store,
            app,
            git,
            config,
            revocations: Arc::new(CancellationRegistry::new()),
        }
    }

    pub async fn bootstrap(&self) -> Result<(), AuthError> {
        let Some(oauth) = &self.config.oauth else {
            return Ok(());
        };
        let Some(admin_login) = oauth.admin_login.clone() else {
            return Ok(());
        };
        let now = Timestamp::now();
        self.store
            .auth_write(move |db| AuthStore::bootstrap_admin(db, &admin_login, now))
            .await
    }

    pub fn public_origin(&self) -> &Arc<OnceLock<Origin>> {
        &self.config.public_origin
    }

    pub fn revocations(&self) -> &Arc<CancellationRegistry> {
        &self.revocations
    }

    pub fn routes(&self, extra_public: Routes) -> Routes {
        let shared = Arc::new(self.clone());
        let mut routes: Routes = vec![
            (
                AUTH_BASE.into(),
                Arc::new(AuthRoutes(Arc::clone(&shared))) as Arc<dyn Handler>,
            ),
            (
                WEB_BASE.into(),
                shared.protected_surface(WEB_TARGET, WEB_BASE, Some(Binding::Web), false),
            ),
            (
                WEBMCP_BASE.into(),
                shared.protected_surface(WEBMCP_TARGET, WEBMCP_BASE, Some(Binding::WebMcp), false),
            ),
            (
                API_BASE.into(),
                shared.protected_surface(API_TARGET, API_BASE, None, true),
            ),
        ];
        if shared.config.forge.is_some() {
            routes.push((
                WEBHOOKS_BASE.into(),
                Arc::new(WebhookRoutes(Arc::clone(&shared))) as Arc<dyn Handler>,
            ));
        }
        routes.extend(extra_public);
        routes
    }

    fn protected_surface(
        self: &Arc<Self>,
        target: &'static str,
        base: &'static str,
        default_binding: Option<Binding>,
        expose_credentials: bool,
    ) -> Arc<dyn Handler> {
        let auth = Arc::clone(self);
        let store = self.store.clone();
        let git = Arc::clone(&self.git);
        let data_folder = self.config.data_folder.clone();
        let revocations = Arc::clone(&self.revocations);

        let surface = HttpSurface::with_request_context(
            Arc::clone(&self.app),
            move |parts: &http::request::Parts| {
                let outcome = parts
                    .extensions
                    .get::<AuthenticatedRequest>()
                    .cloned()
                    .ok_or_else(|| Refusal::new(401, "authentication required"))
                    .and_then(|identity| {
                        let caller = caller_for_parts(
                            parts,
                            default_binding,
                            identity.login.as_deref(),
                            identity.principal,
                        )?;
                        let role = identity.role.unwrap_or(Role::Member);
                        let mut ctx = Context::new(store.clone(), caller)
                            .with_git(Arc::clone(&git))
                            .with_revocation(identity.cancel_token)
                            .with_sessions(Arc::new(HostedSessionStore {
                                store: store.clone(),
                                user_id: identity.user_id.clone(),
                                role,
                                current_session_id: identity.session_id.clone(),
                                revocations: Arc::clone(&revocations),
                            }));
                        if expose_credentials {
                            ctx = ctx.with_credentials(Arc::new(HostedCredentials {
                                store: store.clone(),
                                data_folder: data_folder.clone(),
                                user_id: identity.user_id,
                                revocations: Arc::clone(&revocations),
                            }));
                        }
                        Ok(ctx)
                    });
                std::future::ready(outcome)
            },
            HttpOptions {
                target: target.into(),
                base: base.into(),
                ..HttpOptions::default()
            },
        );
        Arc::new(HostedGuard {
            auth,
            surface: Arc::new(surface),
        })
    }

    fn expected_origin(&self) -> HttpResult<&Origin> {
        self.config.public_origin.get().ok_or_else(|| {
            Box::new(text_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "server public origin is not configured",
            ))
        })
    }

    async fn authenticate(
        &self,
        parts: &http::request::Parts,
        allow_ws_ticket: bool,
    ) -> HttpResult<AuthOutcome> {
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
            return match verified.identity {
                CfAccessIdentity::ServiceToken { common_name, .. } => {
                    let principal = Principal::Token {
                        id: common_name.clone(),
                    };
                    let tags = vec![principal.tag()];
                    Ok(AuthOutcome::Authenticated {
                        identity: AuthenticatedRequest {
                            principal,
                            user_id: None,
                            login: Some(common_name.clone()),
                            role: Some(Role::Member),
                            session_id: None,
                            token_id: None,
                            cancel_token: CancellationToken::new(),
                        },
                        tags,
                    })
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
                        .auth_write(move |db| {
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
                    let tags = vec![principal.tag()];
                    Ok(AuthOutcome::Authenticated {
                        identity: AuthenticatedRequest {
                            principal,
                            user_id: Some(user.id),
                            login: Some(user.login),
                            role: Some(user.role),
                            session_id: None,
                            token_id: None,
                            cancel_token: CancellationToken::new(),
                        },
                        tags,
                    })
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
                .auth_read(move |db| AuthStore::verify_token(db, &bearer, now))
                .await
            {
                Ok(Some(v)) => v,
                Ok(None) => return Ok(AuthOutcome::Unauthenticated("invalid token".into())),
                Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
            };
            let token_id = verified.token.id.clone();
            let mut tags = vec![format!("token:{token_id}")];
            if let Some(uid) = &verified.token.user_id {
                tags.push(format!("user:{uid}"));
            }
            return Ok(AuthOutcome::Authenticated {
                identity: AuthenticatedRequest {
                    principal: verified.principal,
                    user_id: verified.token.user_id,
                    login: verified.user.as_ref().map(|u| u.login.clone()),
                    role: verified.user.map(|u| u.role),
                    session_id: None,
                    token_id: Some(token_id),
                    cancel_token: CancellationToken::new(),
                },
                tags,
            });
        }

        if allow_ws_ticket && let Some(raw_ticket) = query_param(&parts.uri, "ticket") {
            let verified = match self
                .store
                .auth_write(move |db| AuthStore::consume_ws_ticket(db, &raw_ticket, now))
                .await
            {
                Ok(Some(v)) => v,
                Ok(None) => return Ok(AuthOutcome::Unauthenticated("invalid ticket".into())),
                Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
            };
            let mut tags = vec![verified.principal.tag()];
            let user_id = verified.principal.user_id().map(str::to_owned);
            if let Some(tid) = &verified.token_id {
                let tag = format!("token:{tid}");
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
            if let Some(sid) = &verified.session_id {
                tags.push(format!("session:{sid}"));
            }
            return Ok(AuthOutcome::Authenticated {
                identity: AuthenticatedRequest {
                    principal: verified.principal,
                    user_id,
                    login: Some(verified.actor_name),
                    role: verified.role,
                    session_id: verified.session_id,
                    token_id: verified.token_id,
                    cancel_token: CancellationToken::new(),
                },
                tags,
            });
        }

        if let Some(cookie) = single_header(&parts.headers, header::COOKIE.as_str())?
            && let Some(raw_session) = cookie_value(cookie, SESSION_COOKIE_NAME)
        {
            let raw_session = raw_session.to_owned();
            let verified = match self
                .store
                .auth_read(move |db| AuthStore::verify_oauth_session(db, &raw_session, now))
                .await
            {
                Ok(Some(v)) => v,
                Ok(None) => return Ok(AuthOutcome::Unauthenticated("invalid session".into())),
                Err(error) => return Ok(AuthOutcome::Unauthenticated(error.to_string())),
            };
            let (session, needs_touch) = verified;
            if needs_touch {
                let sid = session.session_id.clone();
                let store = self.store.clone();
                tokio::spawn(async move {
                    let _ = store
                        .auth_write(move |db| AuthStore::touch_oauth_session(db, &sid, now))
                        .await;
                });
            }
            let principal = Principal::User {
                id: session.user.id.clone(),
            };
            let sid = session.session_id.clone();
            let tags = vec![format!("session:{sid}"), principal.tag()];
            return Ok(AuthOutcome::Authenticated {
                identity: AuthenticatedRequest {
                    principal,
                    user_id: Some(session.user.id),
                    login: Some(session.user.login),
                    role: Some(session.user.role),
                    session_id: Some(sid),
                    token_id: None,
                    cancel_token: CancellationToken::new(),
                },
                tags,
            });
        }

        Ok(AuthOutcome::Unauthenticated(
            "authentication required".into(),
        ))
    }
}

fn caller_for_parts(
    parts: &http::request::Parts,
    default_binding: Option<Binding>,
    login: Option<&str>,
    principal: Principal,
) -> Result<Caller, Refusal> {
    let caller = match default_binding {
        Some(binding) if !parts.headers.contains_key(ACTOR_HEADER) => {
            let empty = std::collections::BTreeMap::new();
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

struct HostedGuard {
    auth: Arc<HostedAuth>,
    surface: Arc<HttpSurface<Context>>,
}

impl Handler for HostedGuard {
    fn handle(
        &self,
        mut request: Request<RequestBody>,
    ) -> BoxFuture<'static, Response<ResponseBody>> {
        let auth = Arc::clone(&self.auth);
        let surface = Arc::clone(&self.surface);
        Box::pin(async move {
            let expected = match auth.expected_origin() {
                Ok(origin) => origin.clone(),
                Err(response) => return *response,
            };
            let is_ws = is_ws_upgrade(&request);
            let is_unsafe = !matches!(
                *request.method(),
                Method::GET | Method::HEAD | Method::OPTIONS
            );
            let has_cookie = has_session_cookie(request.headers());
            let has_ticket = is_ws && query_param(request.uri(), "ticket").is_some();
            let require_origin = (has_cookie && is_unsafe) || (is_ws && (has_cookie || has_ticket));

            if let Err(response) = check_origin_header(request.headers(), &expected, require_origin)
            {
                return *response;
            }
            request.headers_mut().remove(header::ORIGIN);

            let (mut parts, body) = request.into_parts();
            let (mut identity, tags) = match auth.authenticate(&parts, is_ws).await {
                Ok(AuthOutcome::Authenticated { identity, tags }) => (identity, tags),
                Ok(AuthOutcome::Unauthenticated(msg)) => return unauthorized_response(&msg),
                Err(response) => return *response,
            };

            let conn_revoker = parts.extensions.get::<ConnectionRevoker>().cloned();
            if is_ws && let Some(revoker) = &conn_revoker {
                identity.cancel_token = revoker.token();
            }
            let guard = auth
                .revocations
                .register(&tags, identity.cancel_token.clone());
            let cancel_token = identity.cancel_token.clone();

            parts.headers.remove(header::AUTHORIZATION);
            parts.headers.remove(header::COOKIE);
            parts.headers.remove("cf-access-jwt-assertion");
            parts.extensions.insert(identity);

            let sanitized = Request::from_parts(parts, body);
            let response = surface.handle(sanitized).await;
            if is_ws {
                if response.status() == StatusCode::SWITCHING_PROTOCOLS
                    && let Some(revoker) = conn_revoker
                {
                    revoker.hold(guard);
                }
                response
            } else if is_event_stream(&response) {
                ends_when_replaced(response, cancel_token)
                    .map(|body| on_end(body, move || drop(guard)))
            } else {
                drop(guard);
                response
            }
        })
    }
}

struct AuthRoutes(Arc<HostedAuth>);

impl Handler for AuthRoutes {
    fn handle(&self, request: Request<RequestBody>) -> BoxFuture<'static, Response<ResponseBody>> {
        let auth = Arc::clone(&self.0);
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let path = parts.uri.path().to_owned();
            let suffix = path.strip_prefix(AUTH_BASE).unwrap_or("");
            match (&parts.method, suffix) {
                (&Method::GET, "/login") => handle_oauth_login(&auth, &parts).await,
                (&Method::GET, "/callback") => handle_oauth_callback(&auth, &parts).await,
                (&Method::POST, "/logout") => handle_logout(&auth, &parts).await,
                (&Method::POST, "/ws-ticket") => handle_ws_ticket(&auth, &parts).await,
                (&Method::POST, "/device") => handle_device_start(Arc::clone(&auth), body).await,
                (&Method::GET, "/device") => handle_device_page(&auth, &parts).await,
                (&Method::POST, "/device/approve") => {
                    handle_device_approve(Arc::clone(&auth), parts, body).await
                }
                (&Method::POST, "/device/token") => {
                    handle_device_token(Arc::clone(&auth), body).await
                }
                (&Method::GET, "/allowlist") => handle_allowlist_list(&auth, &parts).await,
                (&Method::POST, "/allowlist") => {
                    handle_allowlist_add(Arc::clone(&auth), parts, body).await
                }
                (&Method::DELETE, rest)
                    if rest == "/allowlist" || rest.starts_with("/allowlist/") =>
                {
                    handle_allowlist_remove(&auth, &parts, rest).await
                }
                _ => text_response(StatusCode::NOT_FOUND, "unknown auth route"),
            }
        })
    }
}

struct WebhookRoutes(Arc<HostedAuth>);

impl Handler for WebhookRoutes {
    fn handle(&self, request: Request<RequestBody>) -> BoxFuture<'static, Response<ResponseBody>> {
        let auth = Arc::clone(&self.0);
        Box::pin(handle_webhook_route(auth, request))
    }
}

async fn handle_webhook_route(
    auth: Arc<HostedAuth>,
    request: Request<RequestBody>,
) -> Response<ResponseBody> {
    let (parts, body) = request.into_parts();
    if parts.method != Method::POST {
        return text_response(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let Some(forge_name) = parts
        .uri
        .path()
        .strip_prefix(WEBHOOKS_BASE)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .map(str::to_owned)
    else {
        return text_response(StatusCode::NOT_FOUND, "unknown webhook route");
    };
    let Some(forge) = auth.config.forge.clone() else {
        return text_response(StatusCode::NOT_FOUND, "webhooks are not configured");
    };
    let headers = header_pairs(&parts.headers);
    let bytes = match read_bounded_checked(body, WEBHOOK_MAX_BYTES).await {
        Ok(bytes) => bytes,
        Err(BodyError::TooLarge) => {
            return text_response(StatusCode::PAYLOAD_TOO_LARGE, "webhook payload too large");
        }
        Err(BodyError::Invalid) => {
            return text_response(StatusCode::BAD_REQUEST, "invalid webhook body");
        }
    };
    match forge.handle_webhook(&forge_name, &headers, &bytes).await {
        Ok(report) => json_response(StatusCode::OK, &json!(report)),
        Err(WebhookError::UnknownForge(_) | WebhookError::Unconfigured(_)) => text_response(
            StatusCode::NOT_FOUND,
            "unknown or unconfigured webhook forge",
        ),
        Err(WebhookError::InvalidSignature) => {
            text_response(StatusCode::UNAUTHORIZED, "invalid webhook signature")
        }
        Err(WebhookError::BadRequest(msg)) => text_response(StatusCode::BAD_REQUEST, &msg),
        Err(WebhookError::Internal(_)) => text_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "webhook processing failed",
        ),
    }
}

async fn handle_oauth_login(
    auth: &HostedAuth,
    parts: &http::request::Parts,
) -> Response<ResponseBody> {
    let Some(oauth) = &auth.config.oauth else {
        return text_response(StatusCode::NOT_FOUND, "OAuth is not configured");
    };
    let expected = match auth.expected_origin() {
        Ok(origin) => origin,
        Err(response) => return *response,
    };
    let origin_str = expected.to_string();
    let redirect_to = sanitize_redirect_to(query_param(&parts.uri, "redirect").as_deref());
    let state = random_secret(24);
    let verifier = random_secret(32);
    let now = Timestamp::now();
    let exp = plus_seconds(now, OAUTH_STATE_TTL_SECS);
    if let Err(error) = auth
        .store
        .auth_write({
            let state = state.clone();
            let redirect_to = redirect_to.clone();
            let verifier = verifier.clone();
            move |db| {
                AuthStore::store_oauth_state(db, &state, Some(&redirect_to), &verifier, now, exp)
            }
        })
        .await
    {
        return text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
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
    redirect_with_cookies(&target, &[&cookie])
}

async fn handle_oauth_callback(
    auth: &HostedAuth,
    parts: &http::request::Parts,
) -> Response<ResponseBody> {
    let Some(oauth) = &auth.config.oauth else {
        return text_response(StatusCode::NOT_FOUND, "OAuth is not configured");
    };
    let expected = match auth.expected_origin() {
        Ok(origin) => origin.clone(),
        Err(response) => return *response,
    };
    let origin_str = expected.to_string();
    let Some(code) = query_param(&parts.uri, "code") else {
        return text_response(StatusCode::BAD_REQUEST, "missing code");
    };
    let Some(query_state) = query_param(&parts.uri, "state") else {
        return text_response(StatusCode::FORBIDDEN, "missing OAuth state");
    };
    let cookie_state = single_header(&parts.headers, header::COOKIE.as_str())
        .ok()
        .flatten()
        .and_then(|raw| cookie_value(raw, OAUTH_STATE_COOKIE_NAME));
    let Some(cookie_state) = cookie_state else {
        return text_response(StatusCode::FORBIDDEN, "missing OAuth state cookie");
    };
    if !bool::from(cookie_state.as_bytes().ct_eq(query_state.as_bytes())) {
        return text_response(StatusCode::FORBIDDEN, "OAuth state mismatch");
    }

    let now = Timestamp::now();
    let state_record = match auth
        .store
        .auth_write({
            let state = query_state.clone();
            move |db| AuthStore::consume_oauth_state(db, &state, now)
        })
        .await
    {
        Ok(rec) => rec,
        Err(error) => return text_response(StatusCode::FORBIDDEN, &error.to_string()),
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
        Err(error) => return text_response(StatusCode::BAD_GATEWAY, &error),
    };
    let access_token = match parse_token_response(&token_body) {
        Ok(t) => t,
        Err(error) => return text_response(StatusCode::BAD_GATEWAY, &error.to_string()),
    };
    let user_json = match oauth
        .http
        .get_json(&oauth.provider.userinfo_url, Some(&access_token))
        .await
    {
        Ok(body) => body,
        Err(error) => return text_response(StatusCode::BAD_GATEWAY, &error),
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
    let profile = match parse_userinfo(oauth.provider.kind, &user_json, emails_json.as_deref()) {
        Ok(p) => p,
        Err(error) => return text_response(StatusCode::BAD_GATEWAY, &error.to_string()),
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

    if let Err(error) = auth
        .store
        .auth_write({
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
        return text_response(status, &error.to_string());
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
    redirect_with_cookies(&redirect_target, &[&session_cookie, &state_clear])
}

async fn handle_logout(auth: &HostedAuth, parts: &http::request::Parts) -> Response<ResponseBody> {
    let expected = match auth.expected_origin() {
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
        if let Ok(effect) = auth
            .store
            .auth_write(move |db| AuthStore::logout_oauth_session(db, &raw_session, now))
            .await
        {
            auth.revocations.revoke(&effect);
        }
    }
    let cleared = clear_cookie(SESSION_COOKIE_NAME, expected.is_https(), "/");
    let mut response = json_response(StatusCode::OK, &json!({ "loggedOut": true }));
    if let Ok(ck) = HeaderValue::from_str(&cleared) {
        response.headers_mut().append(header::SET_COOKIE, ck);
    }
    response
}

async fn handle_ws_ticket(
    auth: &HostedAuth,
    parts: &http::request::Parts,
) -> Response<ResponseBody> {
    let expected = match auth.expected_origin() {
        Ok(origin) => origin.clone(),
        Err(response) => return *response,
    };
    let require_origin = has_session_cookie(&parts.headers);
    if let Err(response) = check_origin_header(&parts.headers, &expected, require_origin) {
        return *response;
    }
    let identity = match auth.authenticate(parts, false).await {
        Ok(AuthOutcome::Authenticated { identity, .. }) => identity,
        Ok(AuthOutcome::Unauthenticated(msg)) => return unauthorized_response(&msg),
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
    if let Err(error) = auth
        .store
        .auth_write({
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
        return text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
    }
    json_response(
        StatusCode::OK,
        &json!({
            "ticket": raw_ticket,
            "expiresAt": format_utc_seconds(exp),
        }),
    )
}

#[derive(Deserialize)]
struct DeviceStartBody {
    label: Option<String>,
}

async fn handle_device_start(auth: Arc<HostedAuth>, body: RequestBody) -> Response<ResponseBody> {
    let expected = match auth.expected_origin() {
        Ok(origin) => origin.clone(),
        Err(response) => return *response,
    };
    let Some(bytes) = read_bounded(body, 4096).await else {
        return text_response(StatusCode::BAD_REQUEST, "invalid request body");
    };
    let label = if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else {
        let Ok(parsed) = serde_json::from_slice::<DeviceStartBody>(&bytes) else {
            return text_response(StatusCode::BAD_REQUEST, "invalid JSON body");
        };
        if let Some(ref l) = parsed.label
            && !is_valid_token_label(l)
        {
            return text_response(
                StatusCode::BAD_REQUEST,
                "token label must be a 1-32 char lowercase slug and not a reserved actor name",
            );
        }
        parsed.label
    };
    let interval = auth
        .config
        .device_poll_interval_secs
        .unwrap_or(DEFAULT_DEVICE_POLL_INTERVAL_SECS)
        .max(0);
    let raw_device_code = random_secret(32);
    let now = Timestamp::now();
    let exp = plus_seconds(now, DEVICE_CODE_TTL_SECS);
    for _ in 0..5 {
        let user_code = random_user_code();
        let res = auth
            .store
            .auth_write({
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
                return json_response(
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
                let mut response = text_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many pending device logins; retry later",
                );
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
                return response;
            }
            Err(_) => {
                return text_response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error");
            }
        }
    }
    text_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        "failed to allocate user code",
    )
}

async fn handle_device_page(
    auth: &HostedAuth,
    parts: &http::request::Parts,
) -> Response<ResponseBody> {
    let raw_code = query_param(&parts.uri, "user_code");
    let normalized_code = raw_code.as_deref().and_then(normalize_user_code);
    let wants_json = accepts_json(&parts.headers);
    let identity = match auth.authenticate(parts, false).await {
        Ok(AuthOutcome::Authenticated { identity, .. }) => identity,
        Ok(AuthOutcome::Unauthenticated(msg)) => {
            if !wants_json && auth.config.oauth.is_some() {
                let next = match &normalized_code {
                    Some(code) => format!("{AUTH_BASE}/device?user_code={code}"),
                    None => format!("{AUTH_BASE}/device"),
                };
                let login = format!(
                    "{AUTH_BASE}/login?redirect={}",
                    percent_encode_component(&next)
                );
                return redirect_with_cookies(&login, &[]);
            }
            return unauthorized_response(&msg);
        }
        Err(response) => return *response,
    };
    if identity.user_id.is_none() {
        return text_response(StatusCode::FORBIDDEN, "user authentication required");
    }
    let now = Timestamp::now();
    let pending = if let Some(code) = normalized_code.clone() {
        match auth
            .store
            .auth_read(move |db| AuthStore::find_pending_device_code(db, &code, now))
            .await
        {
            Ok(found) => found,
            Err(error) => {
                return text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
            }
        }
    } else {
        None
    };
    if wants_json {
        return json_response(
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
    frame_deny_html_response(
        html,
        "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'",
    )
}

fn frame_deny_html_response(html: String, csp: &'static str) -> Response<ResponseBody> {
    let mut response = no_store_response(StatusCode::OK, "text/html; charset=utf-8", html);
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    response
        .headers_mut()
        .insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceApproveBody {
    #[serde(alias = "user_code")]
    user_code: String,
    #[serde(default)]
    approve: Option<bool>,
}

async fn handle_device_approve(
    auth: Arc<HostedAuth>,
    parts: http::request::Parts,
    body: RequestBody,
) -> Response<ResponseBody> {
    let expected = match auth.expected_origin() {
        Ok(origin) => origin.clone(),
        Err(response) => return *response,
    };
    let require_origin = has_session_cookie(&parts.headers);
    if let Err(response) = check_origin_header(&parts.headers, &expected, require_origin) {
        return *response;
    }
    let identity = match auth.authenticate(&parts, false).await {
        Ok(AuthOutcome::Authenticated { identity, .. }) => identity,
        Ok(AuthOutcome::Unauthenticated(msg)) => return unauthorized_response(&msg),
        Err(response) => return *response,
    };
    let Some(user_id) = identity.user_id else {
        return text_response(StatusCode::FORBIDDEN, "user authentication required");
    };
    if identity.token_id.is_some() {
        return text_response(
            StatusCode::FORBIDDEN,
            "device login must be approved from an interactive browser session",
        );
    }
    let Some(bytes) = read_bounded(body, 16 * 1024).await else {
        return text_response(StatusCode::BAD_REQUEST, "invalid request body");
    };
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
        let Ok(parsed) = serde_json::from_slice::<DeviceApproveBody>(&bytes) else {
            return text_response(StatusCode::BAD_REQUEST, "expected JSON with userCode");
        };
        (parsed.user_code, parsed.approve.unwrap_or(true))
    } else {
        let Ok(form) = std::str::from_utf8(&bytes) else {
            return text_response(StatusCode::BAD_REQUEST, "invalid form body");
        };
        let Some(code) = form_param(form, "user_code") else {
            return text_response(StatusCode::BAD_REQUEST, "missing user_code");
        };
        let approve = !matches!(form_param(form, "decision").as_deref(), Some("deny"));
        (code, approve)
    };
    let Some(code) = normalize_user_code(&raw_code) else {
        return text_response(StatusCode::BAD_REQUEST, "invalid user_code");
    };
    let now = Timestamp::now();
    match auth
        .store
        .auth_write({
            let code = code.clone();
            move |db| AuthStore::decide_device_code(db, &code, &user_id, approve, now)
        })
        .await
    {
        Ok(true) => {
            if is_json_ct || accepts_json(&parts.headers) {
                json_response(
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
                frame_deny_html_response(html, "default-src 'none'; frame-ancestors 'none'")
            }
        }
        Ok(false) => text_response(StatusCode::NOT_FOUND, "unknown or expired user code"),
        Err(error) => text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceTokenBody {
    #[serde(alias = "device_code")]
    device_code: String,
}

async fn handle_device_token(auth: Arc<HostedAuth>, body: RequestBody) -> Response<ResponseBody> {
    let Some(bytes) = read_bounded(body, 4096).await else {
        return text_response(StatusCode::BAD_REQUEST, "invalid request body");
    };
    let Ok(parsed) = serde_json::from_slice::<DeviceTokenBody>(&bytes) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({ "error": "invalid_request" }),
        );
    };
    if parsed.device_code.trim().is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({ "error": "invalid_request" }),
        );
    }
    let raw_token = match crate::credentials::new_value() {
        Ok(v) => v,
        Err(error) => return text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    };
    let token_id = format!("tok_{}", random_secret(16));
    let mut suffix = [0u8; 4];
    getrandom::fill(&mut suffix).expect("OS CSPRNG available");
    let default_label = format!("cli-{}", quadratique_core::auth::hex_lower(&suffix));
    let now = Timestamp::now();
    match auth
        .store
        .auth_write(move |db| {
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
        Ok((DevicePollOutcome::AuthorizationPending, _)) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({ "error": "authorization_pending" }),
        ),
        Ok((DevicePollOutcome::SlowDown, _)) => {
            json_response(StatusCode::BAD_REQUEST, &json!({ "error": "slow_down" }))
        }
        Ok((DevicePollOutcome::AccessDenied, _)) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({ "error": "access_denied" }),
        ),
        Ok((DevicePollOutcome::ExpiredToken, _)) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({ "error": "expired_token" }),
        ),
        Ok((DevicePollOutcome::Approved { token, user }, raw_token)) => json_response(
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
        Err(error) => text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

fn random_user_code() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("OS CSPRNG available");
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

async fn require_admin(
    auth: &HostedAuth,
    parts: &http::request::Parts,
    require_origin: bool,
) -> HttpResult<AuthenticatedRequest> {
    let expected = auth.expected_origin()?.clone();
    check_origin_header(&parts.headers, &expected, require_origin)?;
    match auth.authenticate(parts, false).await? {
        AuthOutcome::Authenticated { identity, .. } if identity.role == Some(Role::Admin) => {
            Ok(identity)
        }
        AuthOutcome::Authenticated { .. } => Err(Box::new(text_response(
            StatusCode::FORBIDDEN,
            "admin role required",
        ))),
        AuthOutcome::Unauthenticated(msg) => Err(Box::new(unauthorized_response(&msg))),
    }
}

async fn handle_allowlist_list(
    auth: &HostedAuth,
    parts: &http::request::Parts,
) -> Response<ResponseBody> {
    if let Err(response) = require_admin(auth, parts, false).await {
        return *response;
    }
    match auth.store.auth_read(AuthStore::list_allowlist).await {
        Ok(entries) => {
            let items: Vec<_> = entries.iter().map(allowlist_entry_json).collect();
            json_response(StatusCode::OK, &json!({ "items": items }))
        }
        Err(error) => text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

#[derive(Deserialize)]
struct AllowlistAddBody {
    login: String,
    #[serde(default)]
    role: Option<String>,
}

async fn handle_allowlist_add(
    auth: Arc<HostedAuth>,
    parts: http::request::Parts,
    body: RequestBody,
) -> Response<ResponseBody> {
    let has_cookie = has_session_cookie(&parts.headers);
    let caller = match require_admin(&auth, &parts, has_cookie).await {
        Ok(caller) => caller,
        Err(response) => return *response,
    };
    let Some(bytes) = read_bounded(body, 64 * 1024).await else {
        return text_response(StatusCode::BAD_REQUEST, "invalid request body");
    };
    let Ok(input) = serde_json::from_slice::<AllowlistAddBody>(&bytes) else {
        return text_response(StatusCode::BAD_REQUEST, "expected JSON with login");
    };
    let role = match input.role.as_deref() {
        None => Role::Member,
        Some(raw) => match Role::parse(raw) {
            Some(role) => role,
            None => return text_response(StatusCode::BAD_REQUEST, "role must be admin or member"),
        },
    };
    let now = Timestamp::now();
    let invited_by = caller.login;
    match auth
        .store
        .auth_write(move |db| {
            AuthStore::add_allowlist(db, &input.login, role, invited_by.as_deref(), now)
        })
        .await
    {
        Ok(entry) => json_response(StatusCode::OK, &allowlist_entry_json(&entry)),
        Err(error) => text_response(StatusCode::BAD_REQUEST, &error.to_string()),
    }
}

async fn handle_allowlist_remove(
    auth: &HostedAuth,
    parts: &http::request::Parts,
    suffix: &str,
) -> Response<ResponseBody> {
    let has_cookie = has_session_cookie(&parts.headers);
    if let Err(response) = require_admin(auth, parts, has_cookie).await {
        return *response;
    }
    let login = suffix
        .strip_prefix("/allowlist/")
        .map(percent_decode)
        .filter(|s| !s.is_empty())
        .or_else(|| query_param(&parts.uri, "login"));
    let Some(login) = login else {
        return text_response(StatusCode::BAD_REQUEST, "missing login to remove");
    };
    let now = Timestamp::now();
    match auth
        .store
        .auth_write({
            let login = login.clone();
            move |db| AuthStore::remove_allowlist(db, &login, now)
        })
        .await
    {
        Ok(effect) => {
            auth.revocations.revoke(&effect);
            json_response(
                StatusCode::OK,
                &json!({
                    "removed": login.trim().to_ascii_lowercase(),
                    "revokedSessions": effect.session_ids.len(),
                    "revokedTokens": effect.token_ids.len(),
                }),
            )
        }
        Err(AuthError::NotFound(msg)) => text_response(StatusCode::NOT_FOUND, &msg),
        Err(error) => text_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

struct HostedSessionStore {
    store: Store,
    user_id: Option<String>,
    role: Role,
    current_session_id: Option<String>,
    revocations: Arc<CancellationRegistry>,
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
                .auth_read(move |db| AuthStore::list_oauth_sessions(db, &user_id, now))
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
                .auth_write(move |db| {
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

struct HostedCredentials {
    store: Store,
    data_folder: Option<PathBuf>,
    user_id: Option<String>,
    revocations: Arc<CancellationRegistry>,
}

impl CredentialStore for HostedCredentials {
    fn create<'a>(
        &'a self,
        label: &'a str,
        file: &'a str,
    ) -> BoxFuture<'a, Result<Token, CredentialCreateError>> {
        let store = self.store.clone();
        let data_folder = self.data_folder.clone();
        let user_id = self.user_id.clone();
        let label = label.to_owned();
        let file_path = PathBuf::from(file);
        Box::pin(async move {
            let path_for_write = file_path.clone();
            let label_check = label.clone();
            let (value, guard) = tokio::task::spawn_blocking(move || {
                validate_token_file(data_folder.as_deref(), &path_for_write)?;
                if FIXED_ACTOR_NAMES.contains(&label_check.as_str()) {
                    return Err(CredentialCreateError::LabelTaken);
                }
                create_token_file(&path_for_write)
            })
            .await
            .map_err(|e| CredentialCreateError::Io(e.to_string()))??;

            let token_id = format!("tok_{}", random_secret(16));
            let now = Timestamp::now();
            let created = store
                .auth_write(move |db| {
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
                .auth_read(move |db| {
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
                .auth_write(move |db| {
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

fn is_ws_upgrade<B>(request: &Request<B>) -> bool {
    request.method() == Method::GET
        && request
            .headers()
            .get(header::UPGRADE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("websocket"))
}

fn allowlist_entry_json(entry: &AllowlistEntry) -> serde_json::Value {
    json!({
        "login": entry.login,
        "role": entry.role.as_str(),
        "invitedBy": entry.invited_by,
        "createdAt": entry.created_at,
    })
}

fn check_origin_header(
    headers: &http::HeaderMap,
    expected: &Origin,
    require_origin: bool,
) -> HttpResult<()> {
    let origin = single_header_with(headers, header::ORIGIN.as_str(), forbidden_response)?;
    validate_origin(origin, expected, require_origin)
        .map_err(|e| Box::new(forbidden_response(&e.to_string())))
}

fn has_session_cookie(headers: &http::HeaderMap) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|c| cookie_value(c, SESSION_COOKIE_NAME).is_some())
}

fn single_header<'a>(headers: &'a http::HeaderMap, name: &str) -> HttpResult<Option<&'a str>> {
    single_header_with(headers, name, unauthorized_response)
}

fn single_header_with<'a>(
    headers: &'a http::HeaderMap,
    name: &str,
    on_err: fn(&str) -> Response<ResponseBody>,
) -> HttpResult<Option<&'a str>> {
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

fn query_param(uri: &Uri, wanted: &str) -> Option<String> {
    form_param(uri.query()?, wanted)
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
    quadratique_core::auth::random_secret(num_bytes).expect("OS CSPRNG available")
}

fn redirect_with_cookies(location: &str, cookies: &[&str]) -> Response<ResponseBody> {
    let mut response = no_store_response(StatusCode::FOUND, "text/plain; charset=utf-8", "");
    if let Ok(loc) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, loc);
    }
    for cookie in cookies {
        if let Ok(ck) = HeaderValue::from_str(cookie) {
            response.headers_mut().append(header::SET_COOKIE, ck);
        }
    }
    response
}

pub(crate) fn json_response(
    status: StatusCode,
    value: &serde_json::Value,
) -> Response<ResponseBody> {
    no_store_response(status, "application/json", value.to_string())
}

fn forbidden_response(message: &str) -> Response<ResponseBody> {
    text_response(StatusCode::FORBIDDEN, message)
}
