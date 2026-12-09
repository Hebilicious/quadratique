use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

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
    format_cookie, validate_origin,
};
use quadratique_core::auth::jwt::{CfAccessIdentity, verify_cf_access_jwt};
use quadratique_core::auth::oauth::{
    OAuthProviderConfig, build_authorize_url, parse_token_response, parse_userinfo,
    sanitize_redirect_to, token_exchange_body,
};
use quadratique_core::auth::store::{
    AllowlistEntry, AuthError, AuthStore, NewWsTicket, OAuthLogin, RevocationEffect, Role,
    TokenScope,
};
use quadratique_core::auth::{format_utc_seconds, plus_seconds};
use quadratique_core::domain::{Actor, Binding, Caller, FIXED_ACTOR_NAMES, Principal, WorkingCopy};
use serde::Deserialize;
use serde_json::json;
use subtle::ConstantTimeEq as _;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use crate::credentials::{create_token_file, validate_token_file};
use crate::pairing::{
    answer as text_response, ends_when_replaced, is_event_stream, no_store_response, read_bounded,
    unauthorized_message as unauthorized_response,
};
use crate::serve::{ConnectionRevoker, on_end};
use crate::store::Store;
use crate::web::{WEB_BASE, WEB_TARGET, WEBMCP_BASE, WEBMCP_TARGET};

pub const API_BASE: &str = "/api";
pub const API_TARGET: &str = "socket";
pub const AUTH_BASE: &str = "/auth";

const OAUTH_STATE_TTL_SECS: i64 = 600;
const DEFAULT_SESSION_TTL_SECS: i64 = 30 * 24 * 3600;
const WS_TICKET_TTL_SECS: i64 = 60;
const HTTP_CLIENT_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_CLIENT_MAX_BYTES: usize = 1024 * 1024;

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

pub struct NativeHttpClient {
    tls: Arc<rustls::ClientConfig>,
}

impl Default for NativeHttpClient {
    fn default() -> Self {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let tls = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        Self { tls: Arc::new(tls) }
    }
}

impl NativeHttpClient {
    async fn send_request(
        &self,
        method: Method,
        url: &str,
        body: Option<String>,
        bearer: Option<&str>,
    ) -> Result<String, String> {
        let uri: Uri = url
            .parse()
            .map_err(|error| format!("invalid URL {url}: {error}"))?;
        let host = uri
            .host()
            .ok_or_else(|| format!("{url} has no host"))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        let secure = match uri.scheme_str() {
            Some("https") => true,
            Some("http") if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") => false,
            Some(scheme) => {
                return Err(format!(
                    "refusing non-HTTPS OAuth URL with scheme {scheme:?}"
                ));
            }
            None => return Err(format!("OAuth URL {url} missing scheme")),
        };
        let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
        let stream = TcpStream::connect((host.as_str(), port))
            .await
            .map_err(|error| format!("connecting to {host}:{port} failed: {error}"))?;
        let path = uri.path_and_query().map_or("/", |pq| pq.as_str());
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, uri.authority().map_or("", |a| a.as_str()))
            .header(header::ACCEPT, "application/json")
            .header(
                header::USER_AGENT,
                concat!("quadratique/", env!("CARGO_PKG_VERSION")),
            )
            .header(header::CONNECTION, "close");
        if let Some(token) = bearer {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let payload = if let Some(form) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
            Full::new(Bytes::from(form)).boxed_unsync()
        } else {
            Full::new(Bytes::new()).boxed_unsync()
        };
        let request = builder.body(payload).map_err(|e| e.to_string())?;
        let failed = |error: hyper::Error| format!("requesting {uri} failed: {error}");

        let response = if !secure {
            let (mut sender, connection) =
                hyper::client::conn::http1::handshake(TokioIo::new(stream))
                    .await
                    .map_err(failed)?;
            tokio::spawn(connection);
            sender.send_request(request).await.map_err(failed)?
        } else {
            let name = rustls::pki_types::ServerName::try_from(host.clone())
                .map_err(|error| format!("invalid TLS host {host}: {error}"))?;
            let tls = tokio_rustls::TlsConnector::from(Arc::clone(&self.tls))
                .connect(name, stream)
                .await
                .map_err(|error| format!("TLS with {host} failed: {error}"))?;
            let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
                .await
                .map_err(failed)?;
            tokio::spawn(connection);
            sender.send_request(request).await.map_err(failed)?
        };
        let status = response.status();
        let bytes = Limited::new(response.into_body(), HTTP_CLIENT_MAX_BYTES)
            .collect()
            .await
            .map_err(|error| format!("reading response from {uri} failed: {error}"))?
            .to_bytes();
        if !status.is_success() {
            return Err(format!("{uri} answered {status}"));
        }
        String::from_utf8(bytes.to_vec()).map_err(|_| format!("{uri} returned non-UTF-8 response"))
    }
}

impl OAuthHttpClient for NativeHttpClient {
    fn post_form<'a>(
        &'a self,
        url: &'a str,
        form_body: &'a str,
    ) -> BoxFuture<'a, Result<String, String>> {
        let form = form_body.to_owned();
        Box::pin(async move {
            tokio::time::timeout(
                HTTP_CLIENT_TIMEOUT,
                self.send_request(Method::POST, url, Some(form), None),
            )
            .await
            .map_err(|_| format!("{url} timed out"))?
        })
    }

    fn get_json<'a>(
        &'a self,
        url: &'a str,
        bearer_token: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            tokio::time::timeout(
                HTTP_CLIENT_TIMEOUT,
                self.send_request(Method::GET, url, None, bearer_token),
            )
            .await
            .map_err(|_| format!("{url} timed out"))?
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
    let query = uri.query()?;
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

fn json_response(status: StatusCode, value: &serde_json::Value) -> Response<ResponseBody> {
    no_store_response(status, "application/json", value.to_string())
}

fn forbidden_response(message: &str) -> Response<ResponseBody> {
    text_response(StatusCode::FORBIDDEN, message)
}
