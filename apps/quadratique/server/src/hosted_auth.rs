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
use quadratique_core::app::{Context, CredentialCreateError, GitRuntime};
use quadratique_core::auth::csrf::{Origin, parse_https_or_loopback_uri};
use quadratique_core::auth::store::{AuthError, RevocationEffect};
use quadratique_core::domain::FIXED_ACTOR_NAMES;
use quadratique_core::forge::{ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse, ForgeService};
pub use quadratique_core::hosted::{
    API_BASE, API_TARGET, AUTH_BASE, AuthOutcome, AuthenticatedIdentity, CfAccessConfig,
    DEFAULT_SESSION_TTL_SECS, HostedCore, HostedCoreConfig, HostedResponse, HttpJwksProvider,
    JwksProvider, OAuthConfig, OAuthHttpClient, RevocationSink, STORE_BASE, STORE_IMPORT_MAX_BYTES,
    SURFACE_TARGETS, StaticJwks, SurfaceTarget, TokenFileCreator, TokenFileHold, WEBHOOK_MAX_BYTES,
    WEBHOOKS_BASE, check_origin_header, has_session_cookie, header_pairs, is_ws_upgrade_parts,
    query_param,
};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use crate::credentials::{create_token_file, validate_token_file};
use crate::pairing::{
    BodyError, answer as text_response, ends_when_replaced, is_event_stream, read_bounded,
    read_bounded_checked,
};
use crate::serve::{ConnectionRevoker, on_end};
use crate::store::Store;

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

    pub fn revoke_all(&self) {
        let mut cancelled = Vec::new();
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for (_, entries) in state.by_tag.drain() {
                cancelled.extend(entries.into_values());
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

impl RevocationSink for CancellationRegistry {
    fn revoke(&self, effect: &RevocationEffect) {
        CancellationRegistry::revoke(self, effect);
    }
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
    Ok(rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| format!("TLS config failed: {error}"))?
    .with_root_certificates(roots)
    .with_no_client_auth())
}

#[derive(Debug, Clone, Copy)]
pub struct HttpLimits {
    pub timeout: Duration,
    pub max_bytes: usize,
}

impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            timeout: HTTP_CLIENT_TIMEOUT,
            max_bytes: HTTP_CLIENT_MAX_BYTES,
        }
    }
}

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
        let (status, resp_headers, bytes) = self
            .send_bytes(
                method,
                url,
                body.map(|(ct, s)| (ct, s.into_bytes())),
                bearer,
                extra_headers,
                HttpLimits::default(),
            )
            .await?;
        let text =
            String::from_utf8(bytes).map_err(|_| format!("{url} returned non-UTF-8 response"))?;
        Ok((status, resp_headers, text))
    }

    pub async fn send_bytes(
        &self,
        method: Method,
        url: &str,
        body: Option<(&str, Vec<u8>)>,
        bearer: Option<&str>,
        extra_headers: &[(&str, &str)],
        limits: HttpLimits,
    ) -> Result<(StatusCode, Vec<(String, String)>, Vec<u8>), String> {
        let owned_headers: Vec<(String, String)> = extra_headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let url_owned = url.to_owned();
        let bearer_owned = bearer.map(str::to_owned);
        tokio::time::timeout(limits.timeout, async move {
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
            let bytes = Limited::new(response.into_body(), limits.max_bytes)
                .collect()
                .await
                .map_err(|error| format!("reading response from {uri} failed: {error}"))?
                .to_bytes()
                .to_vec();
            Ok((status, resp_headers, bytes))
        })
        .await
        .map_err(|_| format!("{url} timed out"))?
    }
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

struct NativeTokenFiles {
    data_folder: Option<PathBuf>,
}

impl TokenFileCreator for NativeTokenFiles {
    fn create<'a>(
        &'a self,
        label: &'a str,
        file: &'a str,
    ) -> BoxFuture<'a, Result<(String, Box<dyn TokenFileHold>), CredentialCreateError>> {
        let data_folder = self.data_folder.clone();
        let label = label.to_owned();
        let file_path = PathBuf::from(file);
        Box::pin(async move {
            let (value, guard) = tokio::task::spawn_blocking(move || {
                validate_token_file(data_folder.as_deref(), &file_path)?;
                if FIXED_ACTOR_NAMES.contains(&label.as_str()) {
                    return Err(CredentialCreateError::LabelTaken);
                }
                create_token_file(&file_path)
            })
            .await
            .map_err(|e| CredentialCreateError::Io(e.to_string()))??;
            Ok((value, Box::new(guard) as Box<dyn TokenFileHold>))
        })
    }
}

#[derive(Clone, Default)]
pub struct HostedAuthConfig {
    pub public_origin: Arc<OnceLock<Origin>>,
    pub cf_access: Option<CfAccessConfig>,
    pub oauth: Option<OAuthConfig>,
    pub data_folder: Option<PathBuf>,
    pub device_poll_interval_secs: Option<i64>,
    pub forge: Option<Arc<ForgeService>>,
    pub bootstrap_token: Option<String>,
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
    core: Arc<HostedCore>,
    revocations: Arc<CancellationRegistry>,
}

#[derive(Clone)]
struct RequestExtensionIdentity {
    identity: AuthenticatedIdentity,
    cancel_token: CancellationToken,
}

impl HostedAuth {
    pub fn new(
        store: Store,
        app: Arc<Application<Context>>,
        git: Arc<dyn GitRuntime>,
        config: HostedAuthConfig,
    ) -> Self {
        let revocations = Arc::new(CancellationRegistry::new());
        let token_files: Arc<dyn TokenFileCreator> = Arc::new(NativeTokenFiles {
            data_folder: config.data_folder,
        });
        let core = Arc::new(HostedCore::new(
            store.into(),
            app,
            git,
            HostedCoreConfig {
                public_origin: config.public_origin,
                cf_access: config.cf_access,
                oauth: config.oauth,
                token_files: Some(token_files),
                device_poll_interval_secs: config.device_poll_interval_secs,
                forge: config.forge,
                bootstrap_token: config.bootstrap_token,
            },
            Arc::clone(&revocations) as Arc<dyn RevocationSink>,
        ));
        Self { core, revocations }
    }

    pub async fn bootstrap(&self) -> Result<(), AuthError> {
        self.core.bootstrap().await
    }

    pub fn public_origin(&self) -> &Arc<OnceLock<Origin>> {
        self.core.public_origin()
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
                STORE_BASE.into(),
                Arc::new(StoreRoutes(Arc::clone(&shared))) as Arc<dyn Handler>,
            ),
        ];
        for surface in &SURFACE_TARGETS {
            routes.push((surface.base.into(), shared.protected_surface(surface)));
        }
        if shared.core.config().forge.is_some() {
            routes.push((
                WEBHOOKS_BASE.into(),
                Arc::new(WebhookRoutes(Arc::clone(&shared))) as Arc<dyn Handler>,
            ));
        }
        routes.extend(extra_public);
        routes
    }

    fn protected_surface(self: &Arc<Self>, target: &SurfaceTarget) -> Arc<dyn Handler> {
        let core = Arc::clone(&self.core);
        let default_binding = target.default_binding;
        let expose_credentials = target.expose_credentials;
        let surface = HttpSurface::with_request_context(
            Arc::clone(self.core.app()),
            move |parts: &http::request::Parts| {
                let outcome = parts
                    .extensions
                    .get::<RequestExtensionIdentity>()
                    .cloned()
                    .ok_or_else(|| Refusal::new(401, "authentication required"))
                    .and_then(|ext| {
                        core.context_for_identity(
                            parts,
                            default_binding,
                            expose_credentials,
                            &ext.identity,
                            ext.cancel_token,
                        )
                    });
                std::future::ready(outcome)
            },
            HttpOptions {
                target: target.target.into(),
                base: target.base.into(),
                ..HttpOptions::default()
            },
        );
        Arc::new(HostedGuard {
            auth: Arc::clone(self),
            surface: Arc::new(surface),
        })
    }
}

struct HostedGuard {
    auth: Arc<HostedAuth>,
    surface: Arc<HttpSurface<Context>>,
}

impl Handler for HostedGuard {
    fn handle(&self, request: Request<RequestBody>) -> BoxFuture<'static, Response<ResponseBody>> {
        let auth = Arc::clone(&self.auth);
        let surface = Arc::clone(&self.surface);
        Box::pin(async move {
            let (mut parts, body) = request.into_parts();
            let is_ws = is_ws_upgrade_parts(&parts);
            let identity = match auth.core.authorize_surface_request(&mut parts, is_ws).await {
                Ok(identity) => identity,
                Err(response) => return into_http_response(*response),
            };
            let tags = identity.tags();

            let conn_revoker = parts.extensions.get::<ConnectionRevoker>().cloned();
            let cancel_token = if is_ws && let Some(revoker) = &conn_revoker {
                revoker.token()
            } else {
                CancellationToken::new()
            };
            let guard = auth.revocations.register(&tags, cancel_token.clone());

            parts.extensions.insert(RequestExtensionIdentity {
                identity,
                cancel_token: cancel_token.clone(),
            });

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
        let core = Arc::clone(&self.0.core);
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let bytes =
                if let Some(limit) = HostedCore::auth_body_limit(&parts.method, parts.uri.path()) {
                    let Some(bytes) = read_bounded(body, limit).await else {
                        return text_response(StatusCode::BAD_REQUEST, "invalid request body");
                    };
                    Some(bytes)
                } else {
                    None
                };
            let response = core.handle_auth_request(&parts, bytes.as_deref()).await;
            into_http_response(response)
        })
    }
}

async fn read_checked_body(
    body: RequestBody,
    limit: usize,
    too_large_message: &str,
    invalid_message: &str,
) -> Result<Vec<u8>, Box<Response<ResponseBody>>> {
    match read_bounded_checked(body, limit).await {
        Ok(bytes) => Ok(bytes),
        Err(BodyError::TooLarge) => Err(Box::new(text_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            too_large_message,
        ))),
        Err(BodyError::Invalid) => Err(Box::new(text_response(
            StatusCode::BAD_REQUEST,
            invalid_message,
        ))),
    }
}

struct StoreRoutes(Arc<HostedAuth>);

impl Handler for StoreRoutes {
    fn handle(&self, request: Request<RequestBody>) -> BoxFuture<'static, Response<ResponseBody>> {
        let auth = Arc::clone(&self.0);
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let bytes = if let Some(limit) =
                HostedCore::store_body_limit(&parts.method, parts.uri.path())
            {
                match read_checked_body(
                    body,
                    limit,
                    "store bundle payload too large",
                    "invalid request body",
                )
                .await
                {
                    Ok(bytes) => Some(bytes),
                    Err(resp) => return *resp,
                }
            } else {
                None
            };
            let is_import = HostedCore::is_store_import(&parts.method, parts.uri.path());
            let response = auth
                .core
                .handle_store_request(&parts, bytes.as_deref())
                .await;
            if is_import && response.status.is_success() {
                auth.revocations.revoke_all();
            }
            into_http_response(response)
        })
    }
}

struct WebhookRoutes(Arc<HostedAuth>);

impl Handler for WebhookRoutes {
    fn handle(&self, request: Request<RequestBody>) -> BoxFuture<'static, Response<ResponseBody>> {
        let core = Arc::clone(&self.0.core);
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let forge_name = match core.preflight_webhook(&parts) {
                Ok(name) => name,
                Err(response) => return into_http_response(response),
            };
            let bytes = match read_checked_body(
                body,
                WEBHOOK_MAX_BYTES,
                "webhook payload too large",
                "invalid webhook body",
            )
            .await
            {
                Ok(bytes) => bytes,
                Err(resp) => return *resp,
            };
            let response = core.dispatch_webhook(&forge_name, &parts, &bytes).await;
            into_http_response(response)
        })
    }
}

pub(crate) fn into_http_response(hosted: HostedResponse) -> Response<ResponseBody> {
    let std_headers = hosted.standard_headers();
    let mut response = Response::new(Full::new(Bytes::from(hosted.body)).boxed_unsync());
    *response.status_mut() = hosted.status;
    for (name, value) in std_headers {
        if let Ok(hv) = HeaderValue::from_str(&value) {
            response.headers_mut().append(name, hv);
        }
    }
    response
}

pub(crate) fn json_response(
    status: StatusCode,
    value: &serde_json::Value,
) -> Response<ResponseBody> {
    into_http_response(HostedResponse::json(status, value))
}
