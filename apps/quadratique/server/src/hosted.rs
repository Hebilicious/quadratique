use std::ffi::OsString;
use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::future::Future;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acid_cat_core::remote::{Handler, RequestBody, ResponseBody};
use bytes::Bytes;
use futures::future::BoxFuture;
use http::{Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use quadratique_core::app::{GitRuntime, NoGit, application};
use quadratique_core::auth::csrf::{Origin, parse_https_or_loopback_uri};
use quadratique_core::auth::oauth::OAuthProviderConfig;
use quadratique_core::auth::store::AuthError;
use quadratique_core::forge::{ForgeCredentials, ForgeService, ForgeWebhookSecrets};
use quadratique_core::git::remote::ForgeKind;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use serde_json::json;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

use crate::hosted_auth::{
    CfAccessConfig, DEFAULT_SESSION_TTL_SECS, HostedAuth, HostedAuthConfig, HttpJwksProvider,
    JwksProvider, NativeHttpClient, OAuthConfig, OAuthHttpClient, json_response, send_http1,
};
use crate::pairing::answer as text_response;
use crate::serve::{self, Served};
use crate::server::{self, DATABASE_FILE, LOCK_FILE, ServerError};
use crate::store::{SCHEMA_VERSION, Store, StoreError, refuse_git_work_tree};
use crate::web::{self, WebApp};

pub const HEALTH_PATH: &str = "/health";
pub const HOSTED_CONNECTIONS: usize = 512;
pub const MAX_HOSTED_CONNECTIONS: usize = 65_536;
pub const HOSTED_REQUEST_LIMIT: Duration = Duration::from_secs(30);
pub const MAX_REQUEST_TIMEOUT_SECS: u64 = 86_400;
pub const DEFAULT_RECONCILE_INTERVAL: Duration = Duration::from_secs(300);
const DEFAULT_TLS_LISTEN: &str = "0.0.0.0:8443";
const DEFAULT_PROXY_LISTEN: &str = "127.0.0.1:8080";
const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(5);
const HEALTHCHECK_MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum HostedError {
    #[error("invalid hosted server configuration: {0}")]
    Config(String),
    #[error("TLS configuration error: {0}")]
    Tls(String),
    #[error("another server owns the database at {}", .0.display())]
    Owned(PathBuf),
    #[error("the store cannot open: {0}")]
    Store(#[from] StoreError),
    #[error("auth initialization failed: {0}")]
    Auth(#[from] AuthError),
    #[error("I/O failure: {0}")]
    Io(#[from] std::io::Error),
    #[error("the application breaks the rules of AcidCat: {}", .0.join("; "))]
    Application(Vec<String>),
    #[error("the web app cannot be served: {0}")]
    WebApp(String),
}

#[derive(Clone, PartialEq, Eq)]
pub enum TlsSource {
    Files {
        cert_path: PathBuf,
        key_path: PathBuf,
    },
    Pem {
        cert_pem: String,
        key_pem: String,
    },
}

impl fmt::Debug for TlsSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TlsSource::Files {
                cert_path,
                key_path,
            } => f
                .debug_struct("TlsSource::Files")
                .field("cert_path", cert_path)
                .field("key_path", key_path)
                .finish(),
            TlsSource::Pem { .. } => f
                .debug_struct("TlsSource::Pem")
                .field("cert_pem", &"<redacted>")
                .field("key_pem", &"<redacted>")
                .finish(),
        }
    }
}

#[derive(Clone)]
pub struct HostedCfAccessOptions {
    pub issuer: String,
    pub audience: String,
    pub jwks_url: Option<String>,
    pub jwks_override: Option<Arc<dyn JwksProvider>>,
}

impl fmt::Debug for HostedCfAccessOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedCfAccessOptions")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field("jwks_url", &self.jwks_url)
            .field("has_jwks_override", &self.jwks_override.is_some())
            .finish()
    }
}

#[derive(Clone)]
pub struct HostedOAuthOptions {
    pub provider: OAuthProviderConfig,
    pub admin_login: Option<String>,
    pub session_ttl_secs: i64,
    pub http_override: Option<Arc<dyn OAuthHttpClient>>,
}

impl fmt::Debug for HostedOAuthOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedOAuthOptions")
            .field("kind", &self.provider.kind)
            .field("authorize_url", &self.provider.authorize_url)
            .field("token_url", &self.provider.token_url)
            .field("userinfo_url", &self.provider.userinfo_url)
            .field("admin_login", &self.admin_login)
            .field("session_ttl_secs", &self.session_ttl_secs)
            .finish()
    }
}

#[derive(Clone)]
pub struct HostedForgeOptions {
    pub credentials: ForgeCredentials,
    pub webhook_secrets: ForgeWebhookSecrets,
    pub reconcile_interval: Option<Duration>,
}

impl fmt::Debug for HostedForgeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedForgeOptions")
            .field("has_github_webhook", &self.webhook_secrets.github.is_some())
            .field("has_gitlab_webhook", &self.webhook_secrets.gitlab.is_some())
            .field(
                "has_forgejo_webhook",
                &self.webhook_secrets.forgejo.is_some(),
            )
            .field(
                "has_bitbucket_webhook",
                &self.webhook_secrets.bitbucket.is_some(),
            )
            .field("reconcile_interval", &self.reconcile_interval)
            .finish()
    }
}

#[derive(Clone)]
pub struct HostedServerOptions {
    pub data_dir: PathBuf,
    pub listen: SocketAddr,
    pub public_origin: Option<Origin>,
    pub tls: Option<TlsSource>,
    pub behind_proxy: bool,
    pub web_app: WebApp,
    pub max_connections: usize,
    pub request_limit: Duration,
    pub cf_access: Option<HostedCfAccessOptions>,
    pub oauth: Option<HostedOAuthOptions>,
    pub allow_token_only: bool,
    pub forge: Option<HostedForgeOptions>,
    pub device_poll_interval_secs: Option<i64>,
    pub extra_root_certs: Vec<CertificateDer<'static>>,
}

impl fmt::Debug for HostedServerOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedServerOptions")
            .field("data_dir", &self.data_dir)
            .field("listen", &self.listen)
            .field("public_origin", &self.public_origin)
            .field("tls", &self.tls)
            .field("behind_proxy", &self.behind_proxy)
            .field("web_app", &self.web_app)
            .field("max_connections", &self.max_connections)
            .field("request_limit", &self.request_limit)
            .field("cf_access", &self.cf_access)
            .field("oauth", &self.oauth)
            .field("allow_token_only", &self.allow_token_only)
            .field("forge", &self.forge)
            .field("device_poll_interval_secs", &self.device_poll_interval_secs)
            .field("extra_root_certs", &self.extra_root_certs.len())
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct HostedConfig {
    pub data_dir: PathBuf,
    pub listen: SocketAddr,
    pub public_origin: Origin,
    pub tls: Option<TlsSource>,
    pub behind_proxy: bool,
    pub web_app: WebApp,
    pub max_connections: usize,
    pub request_limit: Duration,
    pub cf_access: Option<HostedCfAccessOptions>,
    pub oauth: Option<HostedOAuthOptions>,
    pub allow_token_only: bool,
    pub forge: Option<HostedForgeOptions>,
    pub device_poll_interval_secs: Option<i64>,
}

impl HostedConfig {
    pub fn into_options(self) -> HostedServerOptions {
        HostedServerOptions {
            data_dir: self.data_dir,
            listen: self.listen,
            public_origin: Some(self.public_origin),
            tls: self.tls,
            behind_proxy: self.behind_proxy,
            web_app: self.web_app,
            max_connections: self.max_connections,
            request_limit: self.request_limit,
            cf_access: self.cf_access,
            oauth: self.oauth,
            allow_token_only: self.allow_token_only,
            forge: self.forge,
            device_poll_interval_secs: self.device_poll_interval_secs,
            extra_root_certs: Vec::new(),
        }
    }

    pub fn from_args_and_env(
        args: &[String],
        read_env: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, HostedError> {
        let cli = CliOverrides::parse(args)?;
        let env_str = |name: &str| read_env_str(&read_env, name);

        let tls_cert = cli
            .tls_cert
            .or(env_str("QUADRATIQUE_TLS_CERT")?.map(PathBuf::from));
        let tls_key = cli
            .tls_key
            .or(env_str("QUADRATIQUE_TLS_KEY")?.map(PathBuf::from));
        let tls = match (tls_cert, tls_key) {
            (Some(cert_path), Some(key_path)) => Some(TlsSource::Files {
                cert_path,
                key_path,
            }),
            (None, None) => None,
            _ => {
                return Err(HostedError::Config(
                    "both --tls-cert/QUADRATIQUE_TLS_CERT and --tls-key/QUADRATIQUE_TLS_KEY must be provided together".into(),
                ));
            }
        };

        let behind_proxy = resolve_behind_proxy(cli.behind_proxy, &env_str)?;
        validate_transport_mode(tls.is_some(), behind_proxy)?;

        let listen = resolve_listen(cli.listen, &env_str, behind_proxy)?;
        let public_origin = resolve_optional_public_origin(cli.public_origin, &env_str)?
            .ok_or_else(|| {
                HostedError::Config("missing --public-origin or QUADRATIQUE_PUBLIC_ORIGIN".into())
            })?;
        validate_origin_for_tls(&public_origin, tls.is_some())?;

        let data_dir = resolve_data_dir(cli.data_dir, &read_env)?;

        let web_app = match cli.web_dir {
            Some(dir) => WebApp::Directory(dir),
            None => match env_str("QUADRATIQUE_WEB")? {
                Some(dir) => WebApp::Directory(PathBuf::from(dir)),
                None => WebApp::from_env(),
            },
        };

        let max_connections = match cli.max_connections {
            Some(n) => n,
            None => match env_str("QUADRATIQUE_MAX_CONNECTIONS")? {
                Some(raw) => parse_bounded(
                    "QUADRATIQUE_MAX_CONNECTIONS",
                    &raw,
                    1,
                    MAX_HOSTED_CONNECTIONS,
                )?,
                None => HOSTED_CONNECTIONS,
            },
        };

        let request_timeout_secs = match cli.request_timeout_secs {
            Some(n) => n,
            None => match env_str("QUADRATIQUE_REQUEST_TIMEOUT_SECS")? {
                Some(raw) => parse_bounded(
                    "QUADRATIQUE_REQUEST_TIMEOUT_SECS",
                    &raw,
                    1,
                    MAX_REQUEST_TIMEOUT_SECS,
                )?,
                None => HOSTED_REQUEST_LIMIT.as_secs(),
            },
        };

        let allow_token_only = match cli.allow_token_only {
            Some(v) => v,
            None => match env_str("QUADRATIQUE_ALLOW_TOKEN_ONLY")? {
                Some(raw) => parse_bool("QUADRATIQUE_ALLOW_TOKEN_ONLY", &raw)?,
                None => false,
            },
        };

        let cf_access = parse_cf_access(&env_str)?;
        let oauth = parse_oauth(&env_str)?;
        validate_auth_modes(cf_access.is_some(), oauth.is_some(), allow_token_only)?;

        let reconcile_secs = match cli.reconcile_interval_secs {
            Some(s) => Some(s),
            None => match env_str("QUADRATIQUE_RECONCILE_INTERVAL_SECS")? {
                Some(raw) => Some(parse_int("QUADRATIQUE_RECONCILE_INTERVAL_SECS", &raw)?),
                None => None,
            },
        };
        let forge = parse_forge(&env_str, reconcile_secs)?;

        let device_poll_interval_secs = match env_str("QUADRATIQUE_DEVICE_POLL_INTERVAL_SECS")? {
            Some(raw) => Some(parse_int("QUADRATIQUE_DEVICE_POLL_INTERVAL_SECS", &raw)?),
            None => None,
        };

        Ok(HostedConfig {
            data_dir,
            listen,
            public_origin,
            tls,
            behind_proxy,
            web_app,
            max_connections,
            request_limit: Duration::from_secs(request_timeout_secs),
            cf_access,
            oauth,
            allow_token_only,
            forge,
            device_poll_interval_secs,
        })
    }
}

#[derive(Default)]
struct CliOverrides {
    data_dir: Option<PathBuf>,
    listen: Option<String>,
    public_origin: Option<String>,
    tls_cert: Option<PathBuf>,
    tls_key: Option<PathBuf>,
    behind_proxy: Option<bool>,
    web_dir: Option<PathBuf>,
    max_connections: Option<usize>,
    request_timeout_secs: Option<u64>,
    reconcile_interval_secs: Option<u64>,
    allow_token_only: Option<bool>,
}

impl CliOverrides {
    fn parse(args: &[String]) -> Result<Self, HostedError> {
        let mut out = Self::default();
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_str();
            let (flag, inline) = match arg.split_once('=') {
                Some((f, v)) => (f, Some(v)),
                None => (arg, None),
            };
            let next_val = |i: &mut usize, inline: Option<&str>| -> Result<String, HostedError> {
                if let Some(v) = inline {
                    if v.trim().is_empty() {
                        return Err(HostedError::Config(format!("empty value for {flag}")));
                    }
                    return Ok(v.to_owned());
                }
                *i += 1;
                let Some(val) = args.get(*i) else {
                    return Err(HostedError::Config(format!("missing value after {flag}")));
                };
                if val.trim().is_empty() {
                    return Err(HostedError::Config(format!("empty value for {flag}")));
                }
                Ok(val.to_owned())
            };
            let next_bool = |inline: Option<&str>| -> Result<bool, HostedError> {
                match inline {
                    None => Ok(true),
                    Some(v) => parse_bool(flag, v),
                }
            };
            match flag {
                "--data-dir" => out.data_dir = Some(PathBuf::from(next_val(&mut i, inline)?)),
                "--listen" => out.listen = Some(next_val(&mut i, inline)?),
                "--public-origin" => out.public_origin = Some(next_val(&mut i, inline)?),
                "--tls-cert" => out.tls_cert = Some(PathBuf::from(next_val(&mut i, inline)?)),
                "--tls-key" => out.tls_key = Some(PathBuf::from(next_val(&mut i, inline)?)),
                "--behind-proxy" => out.behind_proxy = Some(next_bool(inline)?),
                "--web-dir" => out.web_dir = Some(PathBuf::from(next_val(&mut i, inline)?)),
                "--max-connections" => {
                    let raw = next_val(&mut i, inline)?;
                    out.max_connections =
                        Some(parse_bounded(flag, &raw, 1, MAX_HOSTED_CONNECTIONS)?);
                }
                "--request-timeout-secs" => {
                    let raw = next_val(&mut i, inline)?;
                    out.request_timeout_secs =
                        Some(parse_bounded(flag, &raw, 1, MAX_REQUEST_TIMEOUT_SECS)?);
                }
                "--reconcile-interval-secs" => {
                    let raw = next_val(&mut i, inline)?;
                    out.reconcile_interval_secs = Some(parse_int(flag, &raw)?);
                }
                "--allow-token-only" => out.allow_token_only = Some(next_bool(inline)?),
                other => {
                    return Err(HostedError::Config(format!("unknown option {other:?}")));
                }
            }
            i += 1;
        }
        Ok(out)
    }
}

pub struct HostedServer {
    address: SocketAddr,
    public_origin: Origin,
    is_tls: bool,
    data_dir: PathBuf,
    store: Store,
    auth: HostedAuth,
    forge: Option<Arc<ForgeService>>,
    served: Option<Served>,
    reconcile_stop: CancellationToken,
    reconcile_task: Option<JoinHandle<()>>,
}

impl HostedServer {
    pub async fn start(options: HostedServerOptions) -> Result<Self, HostedError> {
        validate_transport_mode(options.tls.is_some(), options.behind_proxy)?;
        if let Some(origin) = &options.public_origin {
            validate_origin_for_tls(origin, options.tls.is_some())?;
        }
        validate_auth_modes(
            options.cf_access.is_some(),
            options.oauth.is_some(),
            options.allow_token_only,
        )?;
        if options.max_connections == 0 || options.max_connections > MAX_HOSTED_CONNECTIONS {
            return Err(HostedError::Config(format!(
                "max_connections must be between 1 and {MAX_HOSTED_CONNECTIONS}"
            )));
        }
        if options.request_limit.is_zero()
            || options.request_limit > Duration::from_secs(MAX_REQUEST_TIMEOUT_SECS)
        {
            return Err(HostedError::Config(format!(
                "request_limit must be between 1s and {MAX_REQUEST_TIMEOUT_SECS}s"
            )));
        }

        let tls_acceptor = options.tls.as_ref().map(load_tls_acceptor).transpose()?;
        let (canonical_dir, lock_owner) = prepare_data_dir(&options.data_dir, &options.web_app)?;

        let store = Store::open(canonical_dir.join(DATABASE_FILE))?;
        store.hold_until_closed(Arc::clone(&lock_owner));

        let http_client = Arc::new(
            NativeHttpClient::with_extra_root_certs(options.extra_root_certs)
                .map_err(HostedError::Tls)?,
        );

        let forge_runtime_info = options.forge.map(|f| {
            let service = Arc::new(ForgeService::new(
                store.clone().into(),
                http_client.clone(),
                f.credentials,
                f.webhook_secrets,
            ));
            let interval = f.reconcile_interval.filter(|d| !d.is_zero());
            (service, interval)
        });
        let forge = forge_runtime_info
            .as_ref()
            .map(|(service, _)| Arc::clone(service));
        let git: Arc<dyn GitRuntime> = match &forge {
            Some(service) => service.runtime(),
            None => Arc::new(NoGit),
        };

        let public_origin_cell = Arc::new(std::sync::OnceLock::new());
        let cf_access = options.cf_access.map(|cf| {
            let jwks = cf.jwks_override.unwrap_or_else(|| {
                Arc::new(HttpJwksProvider::for_cf_access(
                    &cf.issuer,
                    cf.jwks_url.as_deref(),
                    http_client.clone(),
                ))
            });
            CfAccessConfig {
                issuer: cf.issuer,
                audience: cf.audience,
                jwks,
            }
        });
        let oauth = options.oauth.map(|oa| OAuthConfig {
            provider: oa.provider,
            admin_login: oa.admin_login,
            http: oa.http_override.unwrap_or_else(|| http_client.clone()),
            session_ttl_secs: oa.session_ttl_secs,
        });
        let auth_config = HostedAuthConfig {
            public_origin: Arc::clone(&public_origin_cell),
            cf_access,
            oauth,
            data_folder: Some(canonical_dir.clone()),
            device_poll_interval_secs: options.device_poll_interval_secs,
            forge: forge.clone(),
        };

        let app = application().map_err(HostedError::Application)?;
        let auth = HostedAuth::new(store.clone(), app, git, auth_config);
        auth.bootstrap().await?;

        let listener = TcpListener::bind(options.listen).await?;
        let address = listener.local_addr()?;
        let is_tls = tls_acceptor.is_some();
        let public_origin = options.public_origin.unwrap_or_else(|| {
            let scheme = if is_tls { "https" } else { "http" };
            let local = loopback_if_unspecified(address);
            let host = match local.ip() {
                IpAddr::V4(v4) => v4.to_string(),
                IpAddr::V6(v6) => format!("[{v6}]"),
            };
            Origin {
                scheme: scheme.into(),
                host,
                port: local.port(),
            }
        });
        let _ = public_origin_cell.set(public_origin.clone());

        let routes = auth.routes(vec![
            (HEALTH_PATH.into(), Arc::new(HealthHandler)),
            (web::APP_BASE.into(), web::files(options.web_app)),
        ]);
        let served = serve::serve_on_tls(
            listener,
            tls_acceptor,
            routes,
            options.max_connections,
            options.request_limit,
        )?;

        let reconcile_stop = CancellationToken::new();
        let reconcile_task = forge_runtime_info.and_then(|(service, interval)| {
            interval.map(|every| spawn_reconcile_loop(service, every, reconcile_stop.clone()))
        });

        Ok(HostedServer {
            address,
            public_origin,
            is_tls,
            data_dir: canonical_dir,
            store,
            auth,
            forge,
            served: Some(served),
            reconcile_stop,
            reconcile_task,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn public_origin(&self) -> &Origin {
        &self.public_origin
    }

    pub fn is_tls(&self) -> bool {
        self.is_tls
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn auth(&self) -> &HostedAuth {
        &self.auth
    }

    pub fn forge(&self) -> Option<&Arc<ForgeService>> {
        self.forge.as_ref()
    }

    pub async fn shutdown_draining(mut self, within: Duration) {
        let deadline = tokio::time::Instant::now() + within;
        self.reconcile_stop.cancel();
        if let Some(mut served) = self.served.take() {
            served.drain(within).await;
            served.close().await;
        }
        if let Some(mut handle) = self.reconcile_task.take()
            && tokio::time::timeout_at(deadline, &mut handle)
                .await
                .is_err()
        {
            handle.abort();
        }
    }
}

impl Drop for HostedServer {
    fn drop(&mut self) {
        self.reconcile_stop.cancel();
        if let Some(handle) = self.reconcile_task.take() {
            handle.abort();
        }
    }
}

pub async fn until_stopped(server: HostedServer, cancelled: impl Future<Output = ()>) {
    tokio::select! {
        () = server::wait_for_stop_signal() => {}
        () = cancelled => {}
    }
    server.shutdown_draining(server::DRAIN).await;
}

#[derive(Debug, PartialEq, Eq)]
struct HealthcheckTarget {
    listen: SocketAddr,
    public_origin: Option<Origin>,
    tls_cert: Option<PathBuf>,
}

fn healthcheck_target_from_args_and_env(
    args: &[String],
    read_env: impl Fn(&str) -> Option<OsString>,
) -> Result<HealthcheckTarget, HostedError> {
    let cli = CliOverrides::parse(args)?;
    let env_str = |name: &str| read_env_str(&read_env, name);
    let tls_cert = cli
        .tls_cert
        .or(env_str("QUADRATIQUE_TLS_CERT")?.map(PathBuf::from));
    let tls_key = cli
        .tls_key
        .or(env_str("QUADRATIQUE_TLS_KEY")?.map(PathBuf::from));
    if tls_cert.is_none() && tls_key.is_some() {
        return Err(HostedError::Config(
            "--tls-key/QUADRATIQUE_TLS_KEY cannot be set without --tls-cert/QUADRATIQUE_TLS_CERT"
                .into(),
        ));
    }
    let behind_proxy = resolve_behind_proxy(cli.behind_proxy, &env_str)?;
    if tls_cert.is_some() && behind_proxy {
        validate_transport_mode(true, true)?;
    }
    let listen = resolve_listen(cli.listen, &env_str, behind_proxy && tls_cert.is_none())?;
    let public_origin = resolve_optional_public_origin(cli.public_origin, &env_str)?;
    if let Some(origin) = &public_origin {
        validate_origin_for_tls(origin, tls_cert.is_some())?;
    }
    Ok(HealthcheckTarget {
        listen,
        public_origin,
        tls_cert,
    })
}

pub async fn healthcheck_from_env(
    args: &[String],
    read_env: impl Fn(&str) -> Option<OsString>,
) -> Result<(), String> {
    let target = healthcheck_target_from_args_and_env(args, read_env).map_err(|e| e.to_string())?;
    healthcheck(
        target.listen,
        target.public_origin.as_ref(),
        target.tls_cert.as_deref(),
    )
    .await
}

pub async fn healthcheck(
    addr: SocketAddr,
    origin: Option<&Origin>,
    tls_cert_path: Option<&Path>,
) -> Result<(), String> {
    let connect_addr = loopback_if_unspecified(addr);
    let host_header = origin.map_or_else(|| connect_addr.to_string(), Origin::authority);
    let sni_host = origin.map_or_else(
        || connect_addr.ip().to_string(),
        |o| {
            o.host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_owned()
        },
    );
    let request = Request::builder()
        .method(Method::GET)
        .uri(HEALTH_PATH)
        .header(http::header::HOST, &host_header)
        .header(http::header::CONNECTION, "close")
        .body(Full::new(Bytes::new()))
        .map_err(|e| e.to_string())?;
    let display_uri: Uri = format!(
        "{}://{host_header}{HEALTH_PATH}",
        if tls_cert_path.is_some() {
            "https"
        } else {
            "http"
        }
    )
    .parse()
    .map_err(|e| format!("invalid healthcheck URI: {e}"))?;

    tokio::time::timeout(HEALTHCHECK_TIMEOUT, async move {
        let stream = TcpStream::connect(connect_addr)
            .await
            .map_err(|e| format!("connecting to {connect_addr} failed: {e}"))?;
        let response = if let Some(cert_path) = tls_cert_path {
            let mut certs = read_cert_pem(cert_path)?;
            let expected_leaf = certs.swap_remove(0);
            let provider = rustls::crypto::ring::default_provider();
            let verifier = Arc::new(PinnedLeafVerifier {
                expected_leaf,
                algs: provider.signature_verification_algorithms,
            });
            let tls_config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .map_err(|e| format!("TLS config failed: {e}"))?
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth();
            let name = ServerName::try_from(sni_host.clone())
                .map_err(|e| format!("invalid TLS server name {sni_host:?}: {e}"))?;
            let tls_stream = tokio_rustls::TlsConnector::from(Arc::new(tls_config))
                .connect(name, stream)
                .await
                .map_err(|e| format!("TLS healthcheck handshake failed: {e}"))?;
            send_http1(TokioIo::new(tls_stream), request, &display_uri).await?
        } else {
            send_http1(TokioIo::new(stream), request, &display_uri).await?
        };
        let status = response.status();
        let bytes = Limited::new(response.into_body(), HEALTHCHECK_MAX_BYTES)
            .collect()
            .await
            .map_err(|e| format!("reading healthcheck response failed: {e}"))?
            .to_bytes();
        if status != StatusCode::OK {
            return Err(format!("healthcheck returned HTTP {status}"));
        }
        let parsed: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|e| format!("healthcheck returned invalid JSON: {e}"))?;
        if parsed["status"].as_str() != Some("ok") {
            return Err(format!("unexpected healthcheck status payload: {parsed}"));
        }
        Ok(())
    })
    .await
    .map_err(|_| "healthcheck timed out".to_owned())?
}

#[derive(Debug)]
struct PinnedLeafVerifier {
    expected_leaf: CertificateDer<'static>,
    algs: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl rustls::client::danger::ServerCertVerifier for PinnedLeafVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        use subtle::ConstantTimeEq as _;
        if bool::from(end_entity.as_ref().ct_eq(self.expected_leaf.as_ref())) {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algs.supported_schemes()
    }
}

struct HealthHandler;

impl Handler for HealthHandler {
    fn handle(&self, request: Request<RequestBody>) -> BoxFuture<'static, Response<ResponseBody>> {
        let resp = match *request.method() {
            Method::GET | Method::HEAD => {
                let mut r = json_response(
                    StatusCode::OK,
                    &json!({ "status": "ok", "schema": SCHEMA_VERSION }),
                );
                if *request.method() == Method::HEAD {
                    *r.body_mut() = Full::new(Bytes::new()).boxed_unsync();
                }
                r
            }
            _ => text_response(StatusCode::METHOD_NOT_ALLOWED, "method not allowed"),
        };
        Box::pin(std::future::ready(resp))
    }
}

fn spawn_reconcile_loop(
    forge: Arc<ForgeService>,
    interval_duration: Duration,
    stop: CancellationToken,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval_duration);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                _ = ticker.tick() => {
                    match forge.reconcile_all().await {
                        Ok(report) => {
                            for err in report.errors {
                                eprintln!("quadratique server reconcile warning: {err}");
                            }
                        }
                        Err(err) => {
                            eprintln!("quadratique server reconcile failed: {err}");
                        }
                    }
                }
            }
        }
    })
}

fn loopback_if_unspecified(addr: SocketAddr) -> SocketAddr {
    match addr.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, addr.port()))
        }
        IpAddr::V6(v6) if v6.is_unspecified() => {
            SocketAddr::from((Ipv6Addr::LOCALHOST, addr.port()))
        }
        _ => addr,
    }
}

fn parse_cert_pem(bytes: &[u8]) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs = CertificateDer::pem_slice_iter(bytes)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("invalid TLS certificate PEM: {error}"))?;
    if certs.is_empty() {
        return Err("TLS certificate PEM contains no certificates".into());
    }
    Ok(certs)
}

fn read_cert_pem(path: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("reading TLS cert {}: {error}", path.display()))?;
    parse_cert_pem(&bytes).map_err(|error| format!("{} ({error})", path.display()))
}

fn load_tls_acceptor(source: &TlsSource) -> Result<TlsAcceptor, HostedError> {
    let (certs, key_bytes) = match source {
        TlsSource::Files {
            cert_path,
            key_path,
        } => {
            let certs = read_cert_pem(cert_path).map_err(HostedError::Tls)?;
            let key = std::fs::read(key_path).map_err(|error| {
                HostedError::Tls(format!("reading TLS key {}: {error}", key_path.display()))
            })?;
            (certs, key)
        }
        TlsSource::Pem { cert_pem, key_pem } => {
            let certs = parse_cert_pem(cert_pem.as_bytes()).map_err(HostedError::Tls)?;
            (certs, key_pem.as_bytes().to_vec())
        }
    };
    let key = PrivateKeyDer::from_pem_slice(&key_bytes)
        .map_err(|error| HostedError::Tls(format!("invalid TLS private key PEM: {error}")))?;
    let mut server_config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| HostedError::Tls(error.to_string()))?
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .map_err(|error| {
        HostedError::Tls(format!("invalid TLS certificate or private key: {error}"))
    })?;
    server_config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(server_config)))
}

fn prepare_data_dir(
    data_dir: &Path,
    web_app: &WebApp,
) -> Result<(PathBuf, Arc<File>), HostedError> {
    refuse_git_work_tree(data_dir)?;
    match std::fs::symlink_metadata(data_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(HostedError::Config(format!(
                    "data directory {} must not be a symlink",
                    data_dir.display()
                )));
            }
            if !meta.is_dir() {
                return Err(HostedError::Config(format!(
                    "data path {} is not a directory",
                    data_dir.display()
                )));
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut builder = DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt as _;
                builder.mode(0o700);
            }
            builder.create(data_dir)?;
        }
        Err(error) => return Err(HostedError::Io(error)),
    }
    let canonical = std::fs::canonicalize(data_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let meta = std::fs::metadata(&canonical)?;
        let euid = rustix::process::geteuid().as_raw();
        if meta.uid() != euid {
            return Err(HostedError::Config(format!(
                "data directory {} is owned by uid {}, expected {}",
                canonical.display(),
                meta.uid(),
                euid
            )));
        }
        let mode = meta.permissions().mode();
        if mode & 0o077 != 0 {
            return Err(HostedError::Config(format!(
                "data directory {} has unsafe permissions {:04o}; expected owner-only mode 0700",
                canonical.display(),
                mode & 0o7777
            )));
        }
    }
    refuse_git_work_tree(&canonical)?;
    web::refuse_overlap(web_app, &canonical).map_err(HostedError::WebApp)?;

    let lock_path = canonical.join(LOCK_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&lock_path)
        && meta.file_type().is_symlink()
    {
        return Err(HostedError::Config(format!(
            "lock file {} must not be a symlink",
            lock_path.display()
        )));
    }
    let mut lock_options = OpenOptions::new();
    lock_options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        lock_options
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let lock = lock_options.open(&lock_path)?;
    match lock.try_lock() {
        Ok(()) => Ok((canonical, Arc::new(lock))),
        Err(TryLockError::WouldBlock) => Err(HostedError::Owned(canonical.join(DATABASE_FILE))),
        Err(TryLockError::Error(error)) => Err(HostedError::Io(error)),
    }
}

fn validate_transport_mode(has_tls: bool, behind_proxy: bool) -> Result<(), HostedError> {
    if has_tls && behind_proxy {
        return Err(HostedError::Config(
            "TLS certificate/key and --behind-proxy/QUADRATIQUE_BEHIND_PROXY cannot both be enabled".into(),
        ));
    }
    if !has_tls && !behind_proxy {
        return Err(HostedError::Config(
            "hosted server requires HTTPS TLS (--tls-cert and --tls-key) or explicit --behind-proxy / QUADRATIQUE_BEHIND_PROXY=true".into(),
        ));
    }
    Ok(())
}

fn validate_origin_for_tls(origin: &Origin, has_tls: bool) -> Result<(), HostedError> {
    let uri: Uri = origin
        .to_string()
        .parse()
        .map_err(|error| HostedError::Config(format!("invalid public origin {origin}: {error}")))?;
    parse_https_or_loopback_uri(&uri).map_err(HostedError::Config)?;
    if has_tls && !origin.is_https() {
        return Err(HostedError::Config(format!(
            "public origin {origin} must use https:// when TLS is enabled"
        )));
    }
    Ok(())
}

fn read_env_str(
    read_env: &impl Fn(&str) -> Option<OsString>,
    name: &str,
) -> Result<Option<String>, HostedError> {
    let Some(val) = read_env(name) else {
        return Ok(None);
    };
    let s = val
        .into_string()
        .map_err(|_| HostedError::Config(format!("{name} is not valid UTF-8")))?;
    let trimmed = s.trim();
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

fn resolve_behind_proxy(
    cli_value: Option<bool>,
    env_str: &impl Fn(&str) -> Result<Option<String>, HostedError>,
) -> Result<bool, HostedError> {
    match cli_value {
        Some(v) => Ok(v),
        None => match env_str("QUADRATIQUE_BEHIND_PROXY")? {
            Some(raw) => parse_bool("QUADRATIQUE_BEHIND_PROXY", &raw),
            None => Ok(false),
        },
    }
}

fn resolve_listen(
    cli_listen: Option<String>,
    env_str: &impl Fn(&str) -> Result<Option<String>, HostedError>,
    default_proxy_listen: bool,
) -> Result<SocketAddr, HostedError> {
    let listen_raw = cli_listen
        .or(env_str("QUADRATIQUE_LISTEN")?)
        .unwrap_or_else(|| {
            if default_proxy_listen {
                DEFAULT_PROXY_LISTEN.to_owned()
            } else {
                DEFAULT_TLS_LISTEN.to_owned()
            }
        });
    listen_raw.parse().map_err(|error| {
        HostedError::Config(format!("invalid listen address {listen_raw:?}: {error}"))
    })
}

fn resolve_optional_public_origin(
    cli_origin: Option<String>,
    env_str: &impl Fn(&str) -> Result<Option<String>, HostedError>,
) -> Result<Option<Origin>, HostedError> {
    cli_origin
        .or(env_str("QUADRATIQUE_PUBLIC_ORIGIN")?)
        .map(|raw| parse_public_origin(&raw))
        .transpose()
}

fn validate_auth_modes(
    has_cf_access: bool,
    has_oauth: bool,
    allow_token_only: bool,
) -> Result<(), HostedError> {
    if !has_cf_access && !has_oauth && !allow_token_only {
        return Err(HostedError::Config(
            "hosted server requires Cloudflare Access, built-in OAuth, or explicit --allow-token-only / QUADRATIQUE_ALLOW_TOKEN_ONLY=true".into(),
        ));
    }
    Ok(())
}

fn parse_public_origin(raw: &str) -> Result<Origin, HostedError> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_suffix('/').unwrap_or(trimmed);
    let uri: Uri = stripped
        .parse()
        .map_err(|error| HostedError::Config(format!("invalid public origin {raw:?}: {error}")))?;
    parse_https_or_loopback_uri(&uri).map_err(HostedError::Config)?;
    if !uri.path().is_empty() && uri.path() != "/" {
        return Err(HostedError::Config(format!(
            "public origin {raw:?} must not contain a path"
        )));
    }
    if uri.query().is_some() {
        return Err(HostedError::Config(format!(
            "public origin {raw:?} must not contain a query string"
        )));
    }
    Origin::parse(stripped).ok_or_else(|| {
        HostedError::Config(format!(
            "invalid public origin {raw:?}: expected http(s)://host[:port]"
        ))
    })
}

fn validate_url(name: &str, raw: &str) -> Result<String, HostedError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let uri: Uri = trimmed
        .parse()
        .map_err(|error| HostedError::Config(format!("invalid URL in {name}: {error}")))?;
    parse_https_or_loopback_uri(&uri)
        .map_err(|why| HostedError::Config(format!("invalid URL in {name}: {why}")))?;
    Ok(trimmed.to_owned())
}

fn resolve_data_dir(
    cli_dir: Option<PathBuf>,
    read_env: &impl Fn(&str) -> Option<OsString>,
) -> Result<PathBuf, HostedError> {
    if let Some(dir) = cli_dir {
        return Ok(std::path::absolute(dir)?);
    }
    match server::resolve_data_dir_from_variables(read_env) {
        Ok((dir, _)) => Ok(dir),
        Err(ServerError::NoHome) => Err(HostedError::Config(
            "missing --data-dir or QUADRATIQUE_HOME".into(),
        )),
        Err(ServerError::Io(error)) => Err(HostedError::Io(error)),
        Err(other) => Err(HostedError::Config(other.to_string())),
    }
}

fn parse_bool(name: &str, raw: &str) -> Result<bool, HostedError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Ok(true),
        "0" | "false" | "no" => Ok(false),
        _ => Err(HostedError::Config(format!(
            "{name} must be a boolean (true/false/1/0), got {raw:?}"
        ))),
    }
}

fn parse_int<T: std::str::FromStr>(name: &str, raw: &str) -> Result<T, HostedError> {
    raw.trim()
        .parse::<T>()
        .map_err(|_| HostedError::Config(format!("{name} must be a valid integer, got {raw:?}")))
}

fn parse_bounded<T>(name: &str, raw: &str, min: T, max: T) -> Result<T, HostedError>
where
    T: std::str::FromStr + PartialOrd + fmt::Display,
{
    let val: T = parse_int(name, raw)?;
    if val < min || val > max {
        return Err(HostedError::Config(format!(
            "{name} must be between {min} and {max}, got {val}"
        )));
    }
    Ok(val)
}

fn read_secret<'a>(
    env_str: &impl Fn(&str) -> Result<Option<String>, HostedError>,
    var: &'a str,
    file_var: &'a str,
) -> Result<Option<String>, HostedError> {
    let direct = env_str(var)?;
    let file = env_str(file_var)?;
    match (direct, file) {
        (Some(_), Some(_)) => Err(HostedError::Config(format!(
            "cannot set both {var} and {file_var}"
        ))),
        (Some(val), None) => Ok(Some(val)),
        (None, Some(path)) => {
            let content = std::fs::read_to_string(&path).map_err(|error| {
                HostedError::Config(format!("reading secret file {file_var}={path:?}: {error}"))
            })?;
            let trimmed = content.trim();
            if trimmed.is_empty() {
                return Err(HostedError::Config(format!(
                    "secret file {file_var}={path:?} is empty"
                )));
            }
            Ok(Some(trimmed.to_owned()))
        }
        (None, None) => Ok(None),
    }
}

fn parse_cf_access(
    env_str: &impl Fn(&str) -> Result<Option<String>, HostedError>,
) -> Result<Option<HostedCfAccessOptions>, HostedError> {
    let issuer = env_str("QUADRATIQUE_CF_ACCESS_ISSUER")?;
    let audience = env_str("QUADRATIQUE_CF_ACCESS_AUDIENCE")?;
    let jwks_url = env_str("QUADRATIQUE_CF_ACCESS_JWKS_URL")?;
    match (issuer, audience, jwks_url) {
        (None, None, None) => Ok(None),
        (Some(issuer), Some(audience), jwks_url) => {
            let issuer = validate_url("QUADRATIQUE_CF_ACCESS_ISSUER", &issuer)?;
            let jwks_url = jwks_url
                .map(|url| validate_url("QUADRATIQUE_CF_ACCESS_JWKS_URL", &url))
                .transpose()?;
            Ok(Some(HostedCfAccessOptions {
                issuer,
                audience,
                jwks_url,
                jwks_override: None,
            }))
        }
        _ => Err(HostedError::Config(
            "QUADRATIQUE_CF_ACCESS_ISSUER and QUADRATIQUE_CF_ACCESS_AUDIENCE must both be set when configuring Cloudflare Access".into(),
        )),
    }
}

fn parse_oauth(
    env_str: &impl Fn(&str) -> Result<Option<String>, HostedError>,
) -> Result<Option<HostedOAuthOptions>, HostedError> {
    let provider_kind = env_str("QUADRATIQUE_OAUTH_PROVIDER")?;
    let client_id = env_str("QUADRATIQUE_OAUTH_CLIENT_ID")?;
    let client_secret = read_secret(
        env_str,
        "QUADRATIQUE_OAUTH_CLIENT_SECRET",
        "QUADRATIQUE_OAUTH_CLIENT_SECRET_FILE",
    )?;
    let admin_login = match env_str("ADMIN_LOGIN")? {
        Some(v) => Some(v),
        None => env_str("QUADRATIQUE_ADMIN_LOGIN")?,
    };
    let Some(provider_raw) = provider_kind else {
        if client_id.is_some() || client_secret.is_some() || admin_login.is_some() {
            return Err(HostedError::Config(
                "QUADRATIQUE_OAUTH_PROVIDER is required when OAuth client or ADMIN_LOGIN variables are set".into(),
            ));
        }
        return Ok(None);
    };
    let client_id = client_id.ok_or_else(|| {
        HostedError::Config(
            "QUADRATIQUE_OAUTH_CLIENT_ID is required with QUADRATIQUE_OAUTH_PROVIDER".into(),
        )
    })?;
    let client_secret = client_secret.ok_or_else(|| {
        HostedError::Config(
            "QUADRATIQUE_OAUTH_CLIENT_SECRET or _FILE is required with QUADRATIQUE_OAUTH_PROVIDER"
                .into(),
        )
    })?;

    let provider = match provider_raw.to_ascii_lowercase().as_str() {
        "github" => {
            if let Some(base) = env_str("QUADRATIQUE_OAUTH_BASE_URL")? {
                let base = validate_url("QUADRATIQUE_OAUTH_BASE_URL", &base)?;
                let mut cfg = OAuthProviderConfig::github(client_id, client_secret);
                cfg.authorize_url = format!("{base}/login/oauth/authorize");
                cfg.token_url = format!("{base}/login/oauth/access_token");
                cfg.userinfo_url = format!("{base}/api/v3/user");
                cfg.emails_url = Some(format!("{base}/api/v3/user/emails"));
                cfg
            } else {
                OAuthProviderConfig::github(client_id, client_secret)
            }
        }
        "gitlab" => {
            let base = env_str("QUADRATIQUE_OAUTH_BASE_URL")?
                .unwrap_or_else(|| "https://gitlab.com".into());
            let base = validate_url("QUADRATIQUE_OAUTH_BASE_URL", &base)?;
            OAuthProviderConfig::gitlab(&base, client_id, client_secret)
        }
        "forgejo" | "gitea" => {
            let base = env_str("QUADRATIQUE_OAUTH_BASE_URL")?.ok_or_else(|| {
                HostedError::Config(
                    "QUADRATIQUE_OAUTH_BASE_URL is required for forgejo/gitea OAuth".into(),
                )
            })?;
            let base = validate_url("QUADRATIQUE_OAUTH_BASE_URL", &base)?;
            OAuthProviderConfig::forgejo(&base, client_id, client_secret)
        }
        "custom" => {
            let required_url = |var: &str| -> Result<String, HostedError> {
                let raw = env_str(var)?.ok_or_else(|| {
                    HostedError::Config(format!("{var} is required for custom OAuth"))
                })?;
                validate_url(var, &raw)
            };
            let authorize_url = required_url("QUADRATIQUE_OAUTH_AUTHORIZE_URL")?;
            let token_url = required_url("QUADRATIQUE_OAUTH_TOKEN_URL")?;
            let userinfo_url = required_url("QUADRATIQUE_OAUTH_USERINFO_URL")?;
            let emails_url = env_str("QUADRATIQUE_OAUTH_EMAILS_URL")?
                .map(|u| validate_url("QUADRATIQUE_OAUTH_EMAILS_URL", &u))
                .transpose()?;
            let scope = env_str("QUADRATIQUE_OAUTH_SCOPE")?.unwrap_or_else(|| "read:user".into());
            OAuthProviderConfig {
                kind: quadratique_core::auth::oauth::OAuthProviderKind::Custom,
                authorize_url,
                token_url,
                userinfo_url,
                emails_url,
                client_id,
                client_secret,
                scope,
            }
        }
        other => {
            return Err(HostedError::Config(format!(
                "unknown QUADRATIQUE_OAUTH_PROVIDER {other:?} (expected github, gitlab, forgejo, gitea, or custom)"
            )));
        }
    };

    let session_ttl_secs = match env_str("QUADRATIQUE_SESSION_TTL_SECS")? {
        Some(raw) => parse_bounded("QUADRATIQUE_SESSION_TTL_SECS", &raw, 1, i64::MAX)?,
        None => DEFAULT_SESSION_TTL_SECS,
    };

    Ok(Some(HostedOAuthOptions {
        provider,
        admin_login,
        session_ttl_secs,
        http_override: None,
    }))
}

fn parse_forge(
    env_str: &impl Fn(&str) -> Result<Option<String>, HostedError>,
    reconcile_secs: Option<u64>,
) -> Result<Option<HostedForgeOptions>, HostedError> {
    let mut credentials = ForgeCredentials::default();
    let mut has_any = false;

    let app_id = env_str("QUADRATIQUE_GITHUB_APP_ID")?;
    let installation_id = env_str("QUADRATIQUE_GITHUB_INSTALLATION_ID")?;
    let private_key_raw = read_secret(
        env_str,
        "QUADRATIQUE_GITHUB_PRIVATE_KEY",
        "QUADRATIQUE_GITHUB_PRIVATE_KEY_FILE",
    )?;
    let gh_token = read_secret(
        env_str,
        "QUADRATIQUE_GITHUB_TOKEN",
        "QUADRATIQUE_GITHUB_TOKEN_FILE",
    )?;
    let gh_host = env_str("QUADRATIQUE_GITHUB_HOST")?.unwrap_or_else(|| "github.com".into());
    let gh_api_base = env_str("QUADRATIQUE_GITHUB_API_BASE")?
        .map(|u| validate_url("QUADRATIQUE_GITHUB_API_BASE", &u))
        .transpose()?;

    match (app_id, installation_id, private_key_raw) {
        (Some(app_id), Some(installation_id), Some(key_raw)) => {
            if gh_token.is_some() {
                return Err(HostedError::Config(
                    "cannot set both GitHub App credentials and QUADRATIQUE_GITHUB_TOKEN".into(),
                ));
            }
            let private_key_pem = if key_raw.contains("\\n") && !key_raw.contains('\n') {
                key_raw.replace("\\n", "\n")
            } else {
                key_raw
            };
            credentials = match gh_api_base {
                Some(api_base) => credentials.with_host(
                    gh_host,
                    quadratique_core::forge::api::ForgeHostConfig {
                        forge: ForgeKind::GitHub,
                        api_base,
                        auth: quadratique_core::forge::api::ForgeAuth::GitHubApp {
                            app_id,
                            installation_id,
                            private_key_pem,
                        },
                    },
                ),
                None => {
                    credentials.with_github_app(&gh_host, app_id, installation_id, private_key_pem)
                }
            };
            has_any = true;
        }
        (None, None, None) => {
            if let Some(token) = gh_token {
                let api_base = gh_api_base
                    .unwrap_or_else(|| ForgeCredentials::default_github_api_base(&gh_host));
                credentials = credentials.with_token(&gh_host, ForgeKind::GitHub, api_base, token);
                has_any = true;
            }
        }
        _ => {
            return Err(HostedError::Config(
                "QUADRATIQUE_GITHUB_APP_ID, QUADRATIQUE_GITHUB_INSTALLATION_ID, and QUADRATIQUE_GITHUB_PRIVATE_KEY(_FILE) must all be set together".into(),
            ));
        }
    }

    for (token_var, token_file_var, host_var, default_host, api_var, forge, default_suffix) in [
        (
            "QUADRATIQUE_GITLAB_TOKEN",
            "QUADRATIQUE_GITLAB_TOKEN_FILE",
            "QUADRATIQUE_GITLAB_HOST",
            "gitlab.com",
            "QUADRATIQUE_GITLAB_API_BASE",
            ForgeKind::GitLab,
            "/api/v4",
        ),
        (
            "QUADRATIQUE_FORGEJO_TOKEN",
            "QUADRATIQUE_FORGEJO_TOKEN_FILE",
            "QUADRATIQUE_FORGEJO_HOST",
            "codeberg.org",
            "QUADRATIQUE_FORGEJO_API_BASE",
            ForgeKind::Forgejo,
            "/api/v1",
        ),
        (
            "QUADRATIQUE_BITBUCKET_TOKEN",
            "QUADRATIQUE_BITBUCKET_TOKEN_FILE",
            "QUADRATIQUE_BITBUCKET_HOST",
            "bitbucket.org",
            "QUADRATIQUE_BITBUCKET_API_BASE",
            ForgeKind::Bitbucket,
            "",
        ),
    ] {
        if let Some(token) = read_secret(env_str, token_var, token_file_var)? {
            let host = env_str(host_var)?.unwrap_or_else(|| default_host.to_owned());
            let api_base = match env_str(api_var)? {
                Some(u) => validate_url(api_var, &u)?,
                None if matches!(forge, ForgeKind::Bitbucket) => {
                    "https://api.bitbucket.org/2.0".to_owned()
                }
                None => format!("https://{host}{default_suffix}"),
            };
            credentials = credentials.with_token(&host, forge, api_base, token);
            has_any = true;
        }
    }

    let github_secret = read_secret(
        env_str,
        "QUADRATIQUE_WEBHOOK_SECRET_GITHUB",
        "QUADRATIQUE_WEBHOOK_SECRET_GITHUB_FILE",
    )?;
    let gitlab_secret = read_secret(
        env_str,
        "QUADRATIQUE_WEBHOOK_SECRET_GITLAB",
        "QUADRATIQUE_WEBHOOK_SECRET_GITLAB_FILE",
    )?;
    let forgejo_secret = match read_secret(
        env_str,
        "QUADRATIQUE_WEBHOOK_SECRET_FORGEJO",
        "QUADRATIQUE_WEBHOOK_SECRET_FORGEJO_FILE",
    )? {
        Some(s) => Some(s),
        None => read_secret(
            env_str,
            "QUADRATIQUE_WEBHOOK_SECRET_GITEA",
            "QUADRATIQUE_WEBHOOK_SECRET_GITEA_FILE",
        )?,
    };
    let bitbucket_secret = read_secret(
        env_str,
        "QUADRATIQUE_WEBHOOK_SECRET_BITBUCKET",
        "QUADRATIQUE_WEBHOOK_SECRET_BITBUCKET_FILE",
    )?;

    if github_secret.is_some()
        || gitlab_secret.is_some()
        || forgejo_secret.is_some()
        || bitbucket_secret.is_some()
    {
        has_any = true;
    }

    if !has_any {
        return Ok(None);
    }

    let reconcile_interval = match reconcile_secs {
        Some(0) => None,
        Some(secs) => Some(Duration::from_secs(secs)),
        None => Some(DEFAULT_RECONCILE_INTERVAL),
    };

    Ok(Some(HostedForgeOptions {
        credentials,
        webhook_secrets: ForgeWebhookSecrets {
            github: github_secret,
            gitlab: gitlab_secret,
            forgejo: forgejo_secret,
            bitbucket: bitbucket_secret,
        },
        reconcile_interval,
    }))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::time::Duration;

    use super::{DEFAULT_RECONCILE_INTERVAL, HostedConfig, TlsSource};

    fn env_from<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn parses_tls_and_secret_files_and_redacts_debug() {
        let dir = tempfile::tempdir().expect("tempdir");
        let oauth_secret = dir.path().join("oauth_secret");
        std::fs::write(&oauth_secret, "  super-oauth-secret-value\n").expect("write oauth secret");
        let wh_secret = dir.path().join("gh_webhook_secret");
        std::fs::write(&wh_secret, "whsec-very-secret\n").expect("write webhook secret");
        let app_key = dir.path().join("gh_app.pem");
        std::fs::write(
            &app_key,
            "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\n",
        )
        .expect("write app pem");

        let config = HostedConfig::from_args_and_env(
            &[
                "--max-connections".into(),
                "256".into(),
                "--reconcile-interval-secs=60".into(),
            ],
            env_from(&[
                ("QUADRATIQUE_HOME", dir.path().to_str().unwrap()),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com/"),
                ("QUADRATIQUE_TLS_CERT", "/etc/tls/cert.pem"),
                ("QUADRATIQUE_TLS_KEY", "/etc/tls/key.pem"),
                ("QUADRATIQUE_OAUTH_PROVIDER", "github"),
                ("QUADRATIQUE_OAUTH_CLIENT_ID", "cid-123"),
                (
                    "QUADRATIQUE_OAUTH_CLIENT_SECRET_FILE",
                    oauth_secret.to_str().unwrap(),
                ),
                ("ADMIN_LOGIN", "alice"),
                ("QUADRATIQUE_GITHUB_APP_ID", "42"),
                ("QUADRATIQUE_GITHUB_INSTALLATION_ID", "99"),
                (
                    "QUADRATIQUE_GITHUB_PRIVATE_KEY_FILE",
                    app_key.to_str().unwrap(),
                ),
                (
                    "QUADRATIQUE_WEBHOOK_SECRET_GITHUB_FILE",
                    wh_secret.to_str().unwrap(),
                ),
            ]),
        )
        .expect("config parses");

        assert_eq!(config.listen.to_string(), "0.0.0.0:8443");
        assert_eq!(
            config.public_origin.to_string(),
            "https://board.example.com"
        );
        assert_eq!(config.max_connections, 256);
        assert_eq!(
            config.forge.as_ref().unwrap().reconcile_interval,
            Some(Duration::from_secs(60))
        );
        let debug = format!("{config:?}");
        assert!(!debug.contains("super-oauth-secret-value"), "{debug}");
        assert!(!debug.contains("whsec-very-secret"), "{debug}");
        assert!(!debug.contains("BEGIN PRIVATE KEY"), "{debug}");

        let tls_pem = TlsSource::Pem {
            cert_pem: "cert-material".into(),
            key_pem: "key-material".into(),
        };
        let tls_dbg = format!("{tls_pem:?}");
        assert!(!tls_dbg.contains("key-material"), "{tls_dbg}");
    }

    #[test]
    fn rejects_insecure_and_contradictory_configs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().to_str().unwrap();

        let err = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
            ]),
        )
        .expect_err("requires tls or behind-proxy");
        assert!(err.to_string().contains("behind-proxy"), "{err}");

        let err = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_TLS_CERT", "/cert.pem"),
                ("QUADRATIQUE_TLS_KEY", "/key.pem"),
                ("QUADRATIQUE_BEHIND_PROXY", "true"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
            ]),
        )
        .expect_err("cannot combine tls and behind-proxy");
        assert!(err.to_string().contains("cannot both"), "{err}");

        let err = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "http://127.0.0.1:8443"),
                ("QUADRATIQUE_TLS_CERT", "/cert.pem"),
                ("QUADRATIQUE_TLS_KEY", "/key.pem"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
            ]),
        )
        .expect_err("tls requires https origin");
        assert!(err.to_string().contains("https://"), "{err}");

        let err = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_BEHIND_PROXY", "true"),
            ]),
        )
        .expect_err("requires an auth mode");
        assert!(err.to_string().contains("allow-token-only"), "{err}");

        let err = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_BEHIND_PROXY", "true"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
                (
                    "QUADRATIQUE_CF_ACCESS_ISSUER",
                    "https://team.cloudflareaccess.com",
                ),
            ]),
        )
        .expect_err("partial cf access rejected");
        assert!(err.to_string().contains("AUDIENCE"), "{err}");

        let cfg = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_BEHIND_PROXY", "true"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
                ("QUADRATIQUE_WEBHOOK_SECRET_GITEA", "sec"),
            ]),
        )
        .expect("gitea webhook fallback works");
        let forge = cfg.forge.expect("forge configured");
        assert_eq!(forge.webhook_secrets.forgejo.as_deref(), Some("sec"));
        assert_eq!(forge.reconcile_interval, Some(DEFAULT_RECONCILE_INTERVAL));
    }

    #[test]
    fn rejects_direct_and_file_secret_together() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret_file = dir.path().join("sec");
        std::fs::write(&secret_file, "file-sec").expect("write secret");
        let err = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", dir.path().to_str().unwrap()),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_BEHIND_PROXY", "true"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
                ("QUADRATIQUE_WEBHOOK_SECRET_GITHUB", "direct"),
                (
                    "QUADRATIQUE_WEBHOOK_SECRET_GITHUB_FILE",
                    secret_file.to_str().unwrap(),
                ),
            ]),
        )
        .expect_err("direct and _FILE together rejected");
        assert!(err.to_string().contains("cannot set both"), "{err}");
    }

    #[test]
    fn healthcheck_target_omits_tls_key_and_auth_and_rejects_contradictions() {
        let target = super::healthcheck_target_from_args_and_env(
            &[
                "--data-dir".into(),
                "/data".into(),
                "--allow-token-only".into(),
                "--max-connections".into(),
                "16".into(),
                "--tls-cert".into(),
                "/etc/tls/cert.pem".into(),
            ],
            env_from(&[]),
        )
        .expect("healthcheck parses without tls key or auth");
        assert_eq!(target.listen.to_string(), "0.0.0.0:8443");
        assert_eq!(target.public_origin, None);
        assert_eq!(
            target.tls_cert.as_deref(),
            Some(std::path::Path::new("/etc/tls/cert.pem"))
        );

        let proxy_target = super::healthcheck_target_from_args_and_env(
            &[],
            env_from(&[("QUADRATIQUE_BEHIND_PROXY", "true")]),
        )
        .expect("proxy healthcheck defaults");
        assert_eq!(proxy_target.listen.to_string(), "127.0.0.1:8080");
        assert_eq!(proxy_target.tls_cert, None);

        let err = super::healthcheck_target_from_args_and_env(
            &[
                "--tls-cert".into(),
                "/etc/tls/cert.pem".into(),
                "--behind-proxy".into(),
            ],
            env_from(&[]),
        )
        .expect_err("contradictory flags rejected");
        assert!(err.to_string().contains("cannot both be enabled"), "{err}");

        let tls_key_only = super::healthcheck_target_from_args_and_env(
            &["--tls-key".into(), "/etc/tls/key.pem".into()],
            env_from(&[]),
        )
        .expect_err("tls-key without tls-cert rejected");
        assert!(
            tls_key_only.to_string().contains("without"),
            "{tls_key_only}"
        );

        let with_both = super::healthcheck_target_from_args_and_env(
            &[
                "--tls-cert".into(),
                "/etc/tls/cert.pem".into(),
                "--tls-key".into(),
                "/etc/tls/key.pem".into(),
            ],
            env_from(&[]),
        )
        .expect("tls-cert with tls-key allowed");
        assert_eq!(
            with_both.tls_cert.as_deref(),
            Some(std::path::Path::new("/etc/tls/cert.pem"))
        );
    }

    #[test]
    fn rejects_excessive_connection_or_timeout_bounds_and_redacts_core_secrets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().to_str().unwrap();

        let err_conn = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_BEHIND_PROXY", "true"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
                ("QUADRATIQUE_MAX_CONNECTIONS", "18446744073709551615"),
            ]),
        )
        .expect_err("huge max connections rejected");
        assert!(
            err_conn.to_string().contains("must be between"),
            "{err_conn}"
        );

        let err_timeout = HostedConfig::from_args_and_env(
            &[],
            env_from(&[
                ("QUADRATIQUE_HOME", home),
                ("QUADRATIQUE_PUBLIC_ORIGIN", "https://board.example.com"),
                ("QUADRATIQUE_BEHIND_PROXY", "true"),
                ("QUADRATIQUE_ALLOW_TOKEN_ONLY", "true"),
                ("QUADRATIQUE_REQUEST_TIMEOUT_SECS", "18446744073709551615"),
            ]),
        )
        .expect_err("huge request timeout rejected");
        assert!(
            err_timeout.to_string().contains("must be between"),
            "{err_timeout}"
        );

        let bearer_dbg = format!(
            "{:?}",
            quadratique_core::forge::ForgeCredentials::default().with_token(
                "github.com",
                quadratique_core::git::remote::ForgeKind::GitHub,
                "https://api.github.com",
                "ghp_secret",
            )
        );
        assert!(!bearer_dbg.contains("ghp_secret"), "{bearer_dbg}");
        let app_dbg = format!(
            "{:?}",
            quadratique_core::forge::ForgeCredentials::default().with_github_app(
                "github.com",
                "1",
                "2",
                "PRIVATE KEY MATERIAL",
            )
        );
        assert!(!app_dbg.contains("PRIVATE KEY MATERIAL"), "{app_dbg}");
        let oauth_dbg = format!(
            "{:?}",
            quadratique_core::auth::oauth::OAuthProviderConfig::github("cid", "oauth-secret-val")
        );
        assert!(!oauth_dbg.contains("oauth-secret-val"), "{oauth_dbg}");
    }

    #[test]
    fn validate_origin_rejects_non_loopback_http_even_behind_proxy() {
        let non_loopback = super::Origin::parse("http://board.example.com").unwrap();
        let err = super::validate_origin_for_tls(&non_loopback, false)
            .expect_err("non-loopback http rejected");
        assert!(err.to_string().contains("non-HTTPS"), "{err}");

        let loopback = super::Origin::parse("http://127.0.0.1:8080").unwrap();
        super::validate_origin_for_tls(&loopback, false).expect("loopback http ok behind proxy");
        super::validate_origin_for_tls(&loopback, true)
            .expect_err("loopback http rejected when TLS enabled");
    }

    #[tokio::test]
    async fn jwks_provider_throttles_refresh_by_default_and_honors_zero_override() {
        use crate::hosted_auth::{HttpJwksProvider, JwksProvider, OAuthHttpClient};
        use futures::future::BoxFuture;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingJwksHttp {
            calls: AtomicUsize,
            body: std::sync::Mutex<&'static str>,
        }

        impl OAuthHttpClient for CountingJwksHttp {
            fn post_form<'a>(
                &'a self,
                _url: &'a str,
                _form_body: &'a str,
            ) -> BoxFuture<'a, Result<String, String>> {
                Box::pin(async { Err("unused".to_owned()) })
            }

            fn get_json<'a>(
                &'a self,
                _url: &'a str,
                _bearer: Option<&'a str>,
            ) -> BoxFuture<'a, Result<String, String>> {
                Box::pin(async move {
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    Ok((*self.body.lock().unwrap()).to_owned())
                })
            }
        }

        let http = Arc::new(CountingJwksHttp {
            calls: AtomicUsize::new(0),
            body: std::sync::Mutex::new(r#"{"keys":["k1"]}"#),
        });
        let provider = HttpJwksProvider::for_cf_access(
            "https://team.example.com",
            None,
            Arc::clone(&http) as Arc<dyn OAuthHttpClient>,
        );
        assert_eq!(provider.jwks().await.unwrap(), r#"{"keys":["k1"]}"#);
        assert_eq!(http.calls.load(Ordering::SeqCst), 1);

        *http.body.lock().unwrap() = r#"{"keys":["k2"]}"#;
        assert_eq!(provider.refresh_jwks().await.unwrap(), r#"{"keys":["k2"]}"#);
        assert_eq!(http.calls.load(Ordering::SeqCst), 2);

        *http.body.lock().unwrap() = r#"{"keys":["k3"]}"#;
        assert_eq!(provider.refresh_jwks().await.unwrap(), r#"{"keys":["k2"]}"#);
        assert_eq!(http.calls.load(Ordering::SeqCst), 2);
    }
}
