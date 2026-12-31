use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use futures::future::{BoxFuture, Either, select};
use futures::lock::Mutex as AsyncMutex;
use http::{HeaderMap, HeaderName, HeaderValue, Method as HttpMethod, StatusCode, Uri, header};
use quadratique_core::app::application;
use quadratique_core::forge::{ForgeHttpClient, ForgeHttpRequest, ForgeHttpResponse};
use quadratique_core::hosted::config::{
    parse_bool, parse_bootstrap_token, parse_cf_access, parse_forge, parse_int, parse_oauth,
    parse_public_origin, validate_auth_modes,
};
use quadratique_core::hosted::notify::{
    WEBHOOK_DELIVERY_TIMEOUT, prepare_webhook_request, redact_webhook_host,
};
use quadratique_core::hosted::web::{
    STATIC_SECURITY_HEADERS, WEB_BASE, WEBMCP_BASE, is_deep_link, static_cache_control,
};
use quadratique_core::hosted::{
    API_BASE, AUTH_BASE, OAuthHttpClient, WEBHOOKS_BASE, is_ws_upgrade_parts, path_has_prefix,
};
use worker::send::{SendFuture, SendWrapper};
use worker::*;

use crate::engine::{
    HttpOut, RawHttpResponse, WorkspaceEngine, WorkspaceEngineConfig, WorkspaceForgeConfig,
    WsIncoming,
};
use crate::sql::DoSqlBackend;
use crate::ws::{DoHost, WsSocket};

struct WorkerFetchClient;

impl WorkerFetchClient {
    async fn send_fetch(
        &self,
        method: Method,
        url: &str,
        headers_vec: &[(&str, &str)],
        body: Option<String>,
    ) -> std::result::Result<(u16, Vec<(String, String)>, String), String> {
        let url_owned = url.to_owned();
        let host = redact_webhook_host(url);
        let headers_owned: Vec<(String, String)> = headers_vec
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        SendFuture::new(async move {
            let mut init = RequestInit::new();
            init.with_method(method);
            let headers = Headers::new();
            let mut has_accept = false;
            let mut has_ua = false;
            for (k, v) in &headers_owned {
                if k.eq_ignore_ascii_case("accept") {
                    has_accept = true;
                }
                if k.eq_ignore_ascii_case("user-agent") {
                    has_ua = true;
                }
                headers
                    .append(k, v)
                    .map_err(|e| format!("invalid header {k}: {e}"))?;
            }
            if !has_accept {
                headers
                    .set("accept", "application/json")
                    .map_err(|e| e.to_string())?;
            }
            if !has_ua {
                headers
                    .set(
                        "user-agent",
                        concat!("quadratique/", env!("CARGO_PKG_VERSION")),
                    )
                    .map_err(|e| e.to_string())?;
            }
            init.with_headers(headers);
            if let Some(raw_body) = body {
                init.with_body(Some(wasm_bindgen::JsValue::from_str(&raw_body)));
            }
            let req = Request::new_with_init(&url_owned, &init)
                .map_err(|_| format!("invalid URL ({host})"))?;
            let mut resp = Fetch::Request(req)
                .send()
                .await
                .map_err(|_| format!("fetch to {host} failed"))?;
            let status = resp.status_code();
            let resp_headers: Vec<(String, String)> = resp.headers().entries().collect();
            let text = resp
                .text()
                .await
                .map_err(|_| format!("reading response from {host} failed"))?;
            Ok((status, resp_headers, text))
        })
        .await
    }
}

struct WorkerWebhookFetchClient;

impl ForgeHttpClient for WorkerWebhookFetchClient {
    fn send<'a>(
        &'a self,
        request: ForgeHttpRequest,
    ) -> BoxFuture<'a, std::result::Result<ForgeHttpResponse, String>> {
        Box::pin(async move {
            let prepared = prepare_webhook_request(request)?;
            let method = match prepared.method.as_str() {
                "POST" => Method::Post,
                "PUT" => Method::Put,
                "PATCH" => Method::Patch,
                other => return Err(format!("unsupported webhook HTTP method {other}")),
            };
            let validated_url = prepared.url;
            let host = prepared.host;
            let headers_owned = prepared.headers;
            let body = prepared.body;
            SendFuture::new(async move {
                let mut init = RequestInit::new();
                init.with_method(method);
                init.with_redirect(RequestRedirect::Manual);
                let headers = Headers::new();
                for (k, v) in &headers_owned {
                    headers
                        .append(k, v)
                        .map_err(|_| format!("invalid header ({host})"))?;
                }
                init.with_headers(headers);
                init.with_body(Some(wasm_bindgen::JsValue::from_str(&body)));
                let req = Request::new_with_init(&validated_url, &init)
                    .map_err(|_| format!("invalid webhook request ({host})"))?;
                let fetch_req = Fetch::Request(req);
                let fetch_fut = fetch_req.send();
                let timeout_fut = Delay::from(WEBHOOK_DELIVERY_TIMEOUT);
                futures::pin_mut!(fetch_fut, timeout_fut);
                let resp = match select(fetch_fut, timeout_fut).await {
                    Either::Left((result, _)) => {
                        result.map_err(|_| format!("webhook delivery failed ({host})"))?
                    }
                    Either::Right(((), _)) => {
                        return Err(format!("webhook delivery timed out ({host})"));
                    }
                };
                Ok(ForgeHttpResponse {
                    status: resp.status_code(),
                    headers: Vec::new(),
                    body: String::new(),
                })
            })
            .await
        })
    }
}

impl OAuthHttpClient for WorkerFetchClient {
    fn post_form<'a>(
        &'a self,
        url: &'a str,
        form_body: &'a str,
    ) -> BoxFuture<'a, std::result::Result<String, String>> {
        let form = form_body.to_owned();
        Box::pin(async move {
            let (status, _, text) = self
                .send_fetch(
                    Method::Post,
                    url,
                    &[("content-type", "application/x-www-form-urlencoded")],
                    Some(form),
                )
                .await?;
            if !(200..300).contains(&status) {
                let host = redact_webhook_host(url);
                return Err(format!("{host} answered {status}"));
            }
            Ok(text)
        })
    }

    fn get_json<'a>(
        &'a self,
        url: &'a str,
        bearer_token: Option<&'a str>,
    ) -> BoxFuture<'a, std::result::Result<String, String>> {
        Box::pin(async move {
            let mut extra = Vec::new();
            let auth;
            if let Some(token) = bearer_token {
                auth = format!("Bearer {token}");
                extra.push(("authorization", auth.as_str()));
            }
            let (status, _, text) = self.send_fetch(Method::Get, url, &extra, None).await?;
            if !(200..300).contains(&status) {
                let host = redact_webhook_host(url);
                return Err(format!("{host} answered {status}"));
            }
            Ok(text)
        })
    }
}

impl ForgeHttpClient for WorkerFetchClient {
    fn send<'a>(
        &'a self,
        request: ForgeHttpRequest,
    ) -> BoxFuture<'a, std::result::Result<ForgeHttpResponse, String>> {
        Box::pin(async move {
            let method = match request.method.as_str() {
                "GET" => Method::Get,
                "POST" => Method::Post,
                "PUT" => Method::Put,
                "PATCH" => Method::Patch,
                "DELETE" => Method::Delete,
                "HEAD" => Method::Head,
                other => return Err(format!("unsupported forge HTTP method {other}")),
            };
            let mut hdrs: Vec<(&str, &str)> = request
                .headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let has_ct = hdrs
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
            if request.body.is_some() && !has_ct {
                hdrs.push(("content-type", "application/json"));
            }
            let (status, headers, body) = self
                .send_fetch(method, &request.url, &hdrs, request.body)
                .await?;
            Ok(ForgeHttpResponse {
                status,
                headers,
                body,
            })
        })
    }
}

struct CloudflareWsSocket {
    ws: WebSocket,
}

impl CloudflareWsSocket {
    fn new(ws: WebSocket) -> Self {
        Self { ws }
    }
}

impl WsSocket for CloudflareWsSocket {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn send_text(&self, text: &str) -> std::result::Result<(), String> {
        self.ws.send_with_str(text).map_err(|e| e.to_string())
    }

    fn close(&self, code: u16, reason: &str) -> std::result::Result<(), String> {
        self.ws
            .close(Some(code), Some(reason))
            .map_err(|e| e.to_string())
    }

    fn raw_attachment(&self) -> std::result::Result<Option<String>, String> {
        self.ws
            .deserialize_attachment::<String>()
            .map_err(|e| e.to_string())
    }

    fn set_raw_attachment(&self, raw: &str) -> std::result::Result<(), String> {
        self.ws.serialize_attachment(raw).map_err(|e| e.to_string())
    }
}

struct CloudflareDoHost {
    state: SendWrapper<State>,
}

impl DoHost for CloudflareDoHost {
    fn accept_websocket(
        &self,
        socket: Box<dyn WsSocket>,
        tags: &[&str],
        raw_attachment: &str,
    ) -> std::result::Result<(), String> {
        let cf_ws = socket
            .as_any()
            .downcast_ref::<CloudflareWsSocket>()
            .ok_or_else(|| "unexpected socket wrapper".to_owned())?;
        self.state.accept_websocket_with_tags(&cf_ws.ws, tags);
        cf_ws.set_raw_attachment(raw_attachment)?;
        Ok(())
    }

    fn get_websockets(&self) -> Vec<Box<dyn WsSocket>> {
        self.state
            .get_websockets()
            .into_iter()
            .map(|ws| Box::new(CloudflareWsSocket::new(ws)) as Box<dyn WsSocket>)
            .collect()
    }

    fn get_websockets_with_tag(&self, tag: &str) -> Vec<Box<dyn WsSocket>> {
        self.state
            .get_websockets_with_tag(tag)
            .into_iter()
            .map(|ws| Box::new(CloudflareWsSocket::new(ws)) as Box<dyn WsSocket>)
            .collect()
    }
}

fn read_worker_env(env: &Env, name: &str) -> std::result::Result<Option<String>, String> {
    let raw = match env.var(name) {
        Ok(val) => val.to_string(),
        Err(_) => return Ok(None),
    };
    let trimmed = raw.trim();
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

fn parse_worker_config(
    env: &Env,
) -> std::result::Result<(WorkspaceEngineConfig, Option<Duration>), String> {
    let env_str = |name: &str| read_worker_env(env, name);
    let public_origin = env_str("QUADRATIQUE_PUBLIC_ORIGIN")?
        .map(|raw| parse_public_origin(&raw))
        .transpose()?;
    let allow_token_only = env_str("QUADRATIQUE_ALLOW_TOKEN_ONLY")?
        .map(|raw| parse_bool("QUADRATIQUE_ALLOW_TOKEN_ONLY", &raw))
        .transpose()?
        .unwrap_or(false);

    let fetch_client: Arc<WorkerFetchClient> = Arc::new(WorkerFetchClient);
    let cf_access = parse_cf_access(&env_str)?
        .map(|cf| cf.into_config(Arc::clone(&fetch_client) as Arc<dyn OAuthHttpClient>));
    let oauth = parse_oauth(&env_str, None)?
        .map(|oa| oa.into_config(Arc::clone(&fetch_client) as Arc<dyn OAuthHttpClient>));
    let bootstrap_token = parse_bootstrap_token(&env_str, None)?;
    validate_auth_modes(
        cf_access.is_some(),
        oauth.is_some(),
        allow_token_only,
        bootstrap_token.is_some(),
    )?;

    let reconcile_secs = env_str("QUADRATIQUE_RECONCILE_INTERVAL_SECS")?
        .map(|raw| parse_int("QUADRATIQUE_RECONCILE_INTERVAL_SECS", &raw))
        .transpose()?;
    let (forge, reconcile_interval) = match parse_forge(&env_str, None, reconcile_secs)? {
        Some(f) => (
            Some(WorkspaceForgeConfig {
                http: fetch_client,
                credentials: f.credentials,
                webhook_secrets: f.webhook_secrets,
            }),
            f.reconcile_interval,
        ),
        None => (None, None),
    };
    let device_poll_interval_secs = env_str("QUADRATIQUE_DEVICE_POLL_INTERVAL_SECS")?
        .map(|raw| parse_int("QUADRATIQUE_DEVICE_POLL_INTERVAL_SECS", &raw))
        .transpose()?;

    Ok((
        WorkspaceEngineConfig {
            public_origin,
            cf_access,
            oauth,
            bootstrap_token,
            device_poll_interval_secs,
            forge,
            notify_http: Some(Arc::new(WorkerWebhookFetchClient)),
        },
        reconcile_interval,
    ))
}

type LoadedEngine = (Arc<WorkspaceEngine<DoSqlBackend>>, Option<Duration>);

#[durable_object]
pub struct WorkspaceDo {
    host: Arc<CloudflareDoHost>,
    env: Env,
    engine: AsyncMutex<Option<LoadedEngine>>,
}

impl WorkspaceDo {
    async fn ensure_engine(&self) -> Result<LoadedEngine> {
        let mut guard = self.engine.lock().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let outcome = self.init_engine().await.map_err(Error::RustError)?;
        if let (_, Some(interval)) = &outcome
            && !interval.is_zero()
            && self.host.state.storage().get_alarm().await?.is_none()
        {
            self.host.state.storage().set_alarm(*interval).await?;
        }
        *guard = Some(outcome.clone());
        Ok(outcome)
    }

    async fn init_engine(
        &self,
    ) -> std::result::Result<(Arc<WorkspaceEngine<DoSqlBackend>>, Option<Duration>), String> {
        let (config, interval) = parse_worker_config(&self.env)?;
        let backend = DoSqlBackend::new(self.host.state.storage());
        let app = application().map_err(|errs| errs.join("; "))?;
        let host: Arc<dyn DoHost> = Arc::clone(&self.host) as Arc<dyn DoHost>;
        let host_for_notify = Arc::clone(&self.host);
        let engine = WorkspaceEngine::open(backend, app, host, config)
            .map_err(|e| e.to_string())?
            .with_notify_spawner(Arc::new(move |notifier, batch| {
                host_for_notify.state.wait_until(async move {
                    for err in notifier.deliver_all(batch).await {
                        console_warn!("quadratique worker notify delivery failed: {err}");
                    }
                });
            }));
        let engine = Arc::new(engine);
        engine.bootstrap().await?;
        Ok((engine, interval))
    }
}

impl DurableObject for WorkspaceDo {
    fn new(state: State, env: Env) -> Self {
        if let Ok(pair) = WebSocketRequestResponsePair::new(
            acid_cat_core::http::ws::PING,
            acid_cat_core::http::ws::PONG,
        ) {
            state.set_websocket_auto_response(&pair);
        }
        Self {
            host: Arc::new(CloudflareDoHost {
                state: SendWrapper::new(state),
            }),
            env,
            engine: AsyncMutex::new(None),
        }
    }

    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let (engine, _) = self.ensure_engine().await?;
        let parts = request_parts(&req)?;
        let is_ws = is_ws_upgrade_parts(&parts);

        if is_ws {
            let pair = WebSocketPair::new()?;
            let out = engine
                .handle_http(
                    parts,
                    Vec::new(),
                    Some(Box::new(CloudflareWsSocket::new(pair.server))),
                )
                .await;
            return match out {
                HttpOut::WsAccepted { subprotocol } => {
                    let mut resp = Response::from_websocket(pair.client)?;
                    if let Some(proto) = subprotocol {
                        let headers = Headers::new();
                        headers.set("sec-websocket-protocol", proto)?;
                        resp = resp.with_headers(headers);
                    }
                    Ok(resp)
                }
                HttpOut::Response(raw) => raw_to_worker_response(raw),
            };
        }

        let body = req.bytes().await?;
        match engine.handle_http(parts, body, None).await {
            HttpOut::Response(raw) => raw_to_worker_response(raw),
            HttpOut::WsAccepted { .. } => Response::error("unexpected WebSocket response", 500),
        }
    }

    async fn alarm(&self) -> Result<Response> {
        let (engine, interval) = self.ensure_engine().await?;
        if let Some(d) = interval
            && !d.is_zero()
        {
            self.host.state.storage().set_alarm(d).await?;
        }
        match engine.run_alarm().await {
            Ok(_) => Response::ok("ok"),
            Err(err) => Response::error(err, 500),
        }
    }

    async fn websocket_message(
        &self,
        ws: WebSocket,
        message: WebSocketIncomingMessage,
    ) -> Result<()> {
        let (engine, _) = self.ensure_engine().await?;
        let incoming = match message {
            WebSocketIncomingMessage::String(text) => WsIncoming::Text(text),
            WebSocketIncomingMessage::Binary(_) => WsIncoming::Binary,
        };
        let socket = CloudflareWsSocket::new(ws);
        engine.on_ws_message(&socket, incoming).await;
        Ok(())
    }

    async fn websocket_close(
        &self,
        _ws: WebSocket,
        _code: usize,
        _reason: String,
        _was_clean: bool,
    ) -> Result<()> {
        Ok(())
    }

    async fn websocket_error(&self, ws: WebSocket, _error: Error) -> Result<()> {
        let _ = ws.close(Some(1011), Some("websocket error"));
        Ok(())
    }
}

fn request_parts(req: &Request) -> Result<http::request::Parts> {
    let url = req.url()?;
    let method =
        HttpMethod::from_str(req.method().as_ref()).map_err(|e| Error::RustError(e.to_string()))?;
    let path_and_query = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    let uri = Uri::from_str(&path_and_query).map_err(|e| Error::RustError(e.to_string()))?;
    let mut builder = http::Request::builder().method(method).uri(uri);
    let headers_map = builder.headers_mut().expect("fresh request builder");
    *headers_map = HeaderMap::new();
    for (name, value) in req.headers().entries() {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            // Cloudflare Workers owns response compression and treats Response::from_bytes as unencoded unless encodeBody: "manual".
            if hn == header::ACCEPT_ENCODING {
                continue;
            }
            headers_map.append(hn, hv);
        }
    }
    Ok(builder
        .body(())
        .map_err(|e| Error::RustError(e.to_string()))?
        .into_parts()
        .0)
}

fn raw_to_worker_response(raw: RawHttpResponse) -> Result<Response> {
    let headers = Headers::new();
    for (name, value) in raw.headers {
        let _ = headers.append(&name, &value);
    }
    let resp = if raw.body.is_empty() {
        Response::empty()?
    } else {
        Response::from_bytes(raw.body)?
    };
    Ok(resp.with_status(raw.status.as_u16()).with_headers(headers))
}

fn is_do_path(path: &str) -> bool {
    path == "/health"
        || [AUTH_BASE, WEBHOOKS_BASE, API_BASE, WEB_BASE, WEBMCP_BASE]
            .iter()
            .any(|base| path_has_prefix(path, base))
}

fn with_security_headers(resp: Response, path: &str) -> Result<Response> {
    let headers = Headers::new();
    for (name, value) in resp.headers().entries() {
        let _ = headers.append(&name, &value);
    }
    for (name, value) in STATIC_SECURITY_HEADERS {
        headers.set(name, value)?;
    }
    let status = StatusCode::from_u16(resp.status_code()).unwrap_or(StatusCode::OK);
    let cache = static_cache_control(status, path.starts_with("/assets/"));
    headers.set(header::CACHE_CONTROL.as_str(), cache)?;
    Ok(resp.with_headers(headers))
}

#[event(fetch)]
pub async fn main(req: Request, env: Env, _ctx: worker::Context) -> Result<Response> {
    let path = req.path();
    if is_do_path(&path) {
        let stub = env.durable_object("WORKSPACE")?.get_by_name("default")?;
        return stub.fetch_with_request(req).await;
    }

    if path == "/session" || path.starts_with("/session/") {
        return with_security_headers(Response::error("No such file.", 404)?, &path);
    }

    let method = req.method();
    if method != Method::Get && method != Method::Head {
        if is_deep_link(&path) {
            let mut resp = Response::error("Only GET and HEAD.", 405)?;
            resp = with_security_headers(resp, &path)?;
            resp.headers_mut().set("allow", "GET, HEAD")?;
            return Ok(resp);
        }
        return with_security_headers(Response::error("No such file.", 404)?, &path);
    }

    let assets = env.assets("ASSETS")?;
    let mut url = req.url()?;
    let resp = assets.fetch_request(req).await?;
    if resp.status_code() != 404 || !is_deep_link(&path) {
        return with_security_headers(resp, &path);
    }

    url.set_path("/index.html");
    url.set_query(None);
    let mut init = RequestInit::new();
    init.with_method(method);
    let index_req = Request::new_with_init(url.as_str(), &init)?;
    let index_resp = assets.fetch_request(index_req).await?;
    with_security_headers(index_resp, "/index.html")
}
