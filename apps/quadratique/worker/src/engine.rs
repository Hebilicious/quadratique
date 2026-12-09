use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use acid_cat_core::Application;
use acid_cat_core::http::ws::{
    ACK, ClientMessage, PONG, SubscribeRequest, close_codes, close_reason, error_frame,
    is_ws_upgrade, merge_init_headers, next_frame, parse_client_message, selected_subprotocol,
    subscribed_frame,
};
use acid_cat_core::http::{HttpOptions, HttpSurface};
use acid_cat_core::remote::{RequestBody, ResponseBody};
use acid_cat_core::{CallFailure, DEFAULT_BUFFER_LIMIT, Kind, Occurrence, Session};
use bytes::Bytes;
use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedSender};
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt as _, Full};
use jiff::Timestamp;
use quadratique_core::app::{
    ACTOR_HEADER, ChangedFilter, Context, GitRuntime, NoGit, Refused, caller_of, emit_changed,
    is_too_old, is_view_operation, load_initial_deltas, prepare_changed_delta,
    project_changed_payload, project_view_changed,
};
use quadratique_core::auth::csrf::Origin;
use quadratique_core::catalog::IssueChangedInput;
use quadratique_core::domain::Binding;
use quadratique_core::forge::api::ForgeCredentials;
use quadratique_core::forge::{
    ForgeHttpClient, ForgeService, ForgeWebhookSecrets, ReconcileReport,
};
use quadratique_core::hosted::web::{WEB_BASE, WEB_TARGET, WEBMCP_BASE, WEBMCP_TARGET};
use quadratique_core::hosted::{
    API_BASE, API_TARGET, AUTH_BASE, AuthOutcome, CfAccessConfig, HostedCore, HostedCoreConfig,
    HostedResponse, OAuthConfig, WEBHOOK_MAX_BYTES, WEBHOOKS_BASE, check_origin_header,
    has_session_cookie, query_param,
};
use quadratique_core::store::backend::{BackendWork, ReadWork, WriteWork};
use quadratique_core::store::migrate::MIGRATIONS;
use quadratique_core::store::snapshot::read_live_slim_state;
use quadratique_core::store::{
    AsOf, BoardSnapshotState, Commit, CommitEvent, CommitReceiver, DeltaEntry, SqlBackend, Store,
    StoreCore, StoreDriver, StoreError, read_head_seq,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::ws::{
    DoHost, DoRevocationSink, MAX_SUBSCRIPTIONS_PER_WS, WsAttachment, WsSocket, WsSubscription,
};

const DEFAULT_MAXIMUM_WS_BYTES: usize = 1_048_576;

pub enum WsIncoming {
    Text(String),
    Binary,
}

#[derive(Debug)]
pub enum HttpOut {
    Response(RawHttpResponse),
    WsAccepted { subprotocol: Option<&'static str> },
}

#[derive(Clone, Debug)]
pub struct RawHttpResponse {
    pub status: StatusCode,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RawHttpResponse {
    pub fn from_hosted(resp: HostedResponse) -> Self {
        let mut headers = Vec::with_capacity(resp.headers.len() + 3);
        headers.push((
            header::CONTENT_TYPE.as_str().into(),
            resp.content_type.into(),
        ));
        headers.push((header::CACHE_CONTROL.as_str().into(), "no-store".into()));
        headers.push((
            header::REFERRER_POLICY.as_str().into(),
            "no-referrer".into(),
        ));
        for (name, value) in resp.headers {
            headers.push((name.as_str().into(), value));
        }
        Self {
            status: resp.status,
            headers,
            body: resp.body,
        }
    }

    pub fn unauthorized(msg: &str) -> Self {
        Self::from_hosted(HostedResponse::unauthorized(msg))
    }
}

struct DriverState<B> {
    core: StoreCore<B>,
    subscribers: Vec<UnboundedSender<CommitEvent>>,
    pending_broadcasts: Vec<Commit>,
}

pub struct DoStoreDriver<B> {
    state: Mutex<DriverState<B>>,
}

impl<B: SqlBackend + Send + 'static> DoStoreDriver<B> {
    pub fn open(backend: B) -> Result<Arc<Self>, StoreError> {
        let core = StoreCore::open(backend, "do:workspace.sqlite", MIGRATIONS)?;
        Ok(Arc::new(Self {
            state: Mutex::new(DriverState {
                core,
                subscribers: Vec::new(),
                pending_broadcasts: Vec::new(),
            }),
        }))
    }

    pub fn with_backend<R>(&self, work: impl FnOnce(&B) -> R) -> R {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        work(guard.core.backend())
    }

    pub fn drain_pending_commits(&self) -> Vec<Commit> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut guard.pending_broadcasts)
    }

    pub fn read_board_snapshot(&self) -> Result<BoardSnapshotState, StoreError> {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(read_live_slim_state(guard.core.backend())?.to_board_snapshot_state())
    }

    pub fn head_seq(&self) -> Result<i64, StoreError> {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        read_head_seq(guard.core.backend())
    }

    pub fn date_next_commit(&self, at: Timestamp) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.core.date_next_commit(at);
    }

    fn publish_commit(state: &mut DriverState<B>, commit: &Commit) {
        let event = CommitEvent::Commit(Box::new(commit.clone()));
        state
            .subscribers
            .retain(|tx| tx.unbounded_send(event.clone()).is_ok());
        state.pending_broadcasts.push(commit.clone());
    }
}

impl<B: SqlBackend + Send + 'static> StoreDriver for DoStoreDriver<B> {
    fn write_erased<'a>(
        &'a self,
        call: quadratique_core::store::Call,
        work: WriteWork,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Commit>, StoreError>> + Send + 'a>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let commit = guard.core.write_erased_with_hook(&call, work, || {})?;
            if let Some(ref committed) = commit {
                Self::publish_commit(&mut guard, committed);
            }
            Ok(commit)
        })
    }

    fn read_erased<'a>(
        &'a self,
        as_of: AsOf,
        work: ReadWork,
    ) -> Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>> {
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.core.read(&as_of, work)
        })
    }

    fn subscribe(&self) -> CommitReceiver {
        self.subscribe_at().1
    }

    fn subscribe_at(&self) -> (i64, CommitReceiver) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let seq = guard.core.hydrated_seq();
        let (tx, rx) = mpsc::unbounded();
        guard.subscribers.push(tx);
        (seq, rx.boxed())
    }

    fn unversioned_read_erased<'a>(
        &'a self,
        work: BackendWork,
    ) -> Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>> {
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            work(guard.core.backend())
        })
    }

    fn unversioned_write_erased<'a>(
        &'a self,
        work: BackendWork,
    ) -> Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>> {
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            work(guard.core.backend())
        })
    }
}

pub struct WorkspaceEngineConfig {
    pub public_origin: Option<Origin>,
    pub cf_access: Option<CfAccessConfig>,
    pub oauth: Option<OAuthConfig>,
    pub device_poll_interval_secs: Option<i64>,
    pub forge: Option<WorkspaceForgeConfig>,
}

pub struct WorkspaceForgeConfig {
    pub http: Arc<dyn ForgeHttpClient>,
    pub credentials: ForgeCredentials,
    pub webhook_secrets: ForgeWebhookSecrets,
}

pub struct WorkspaceEngine<B> {
    driver: Arc<DoStoreDriver<B>>,
    core: Arc<HostedCore>,
    forge: Option<Arc<ForgeService>>,
    host: Arc<dyn DoHost>,
    board_state: Mutex<Option<BoardSnapshotState>>,
}

struct SurfaceTarget {
    target: &'static str,
    base: &'static str,
    default_binding: Option<Binding>,
    expose_credentials: bool,
}

const SURFACE_TARGETS: [SurfaceTarget; 3] = [
    SurfaceTarget {
        target: WEB_TARGET,
        base: WEB_BASE,
        default_binding: Some(Binding::Web),
        expose_credentials: false,
    },
    SurfaceTarget {
        target: WEBMCP_TARGET,
        base: WEBMCP_BASE,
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

impl<B: SqlBackend + Send + 'static> WorkspaceEngine<B> {
    pub fn open(
        backend: B,
        app: Arc<Application<Context>>,
        host: Arc<dyn DoHost>,
        config: WorkspaceEngineConfig,
    ) -> Result<Self, StoreError> {
        let driver = DoStoreDriver::open(backend)?;
        let store = Store::from_driver(Arc::clone(&driver) as Arc<dyn StoreDriver>);
        let forge = config.forge.map(|f| {
            Arc::new(ForgeService::new(
                store.clone(),
                f.http,
                f.credentials,
                f.webhook_secrets,
            ))
        });
        let git: Arc<dyn GitRuntime> = match &forge {
            Some(service) => service.runtime(),
            None => Arc::new(NoGit),
        };
        let revocations = Arc::new(DoRevocationSink::new(Arc::clone(&host)));
        let origin_cell = Arc::new(std::sync::OnceLock::new());
        if let Some(origin) = config.public_origin {
            let _ = origin_cell.set(origin);
        }
        let core = Arc::new(HostedCore::new(
            store,
            app,
            git,
            HostedCoreConfig {
                public_origin: origin_cell,
                cf_access: config.cf_access,
                oauth: config.oauth,
                token_files: None,
                device_poll_interval_secs: config.device_poll_interval_secs,
                forge: forge.clone(),
            },
            revocations,
        ));
        Ok(Self {
            driver,
            core,
            forge,
            host,
            board_state: Mutex::new(None),
        })
    }

    pub async fn bootstrap(&self) -> Result<(), String> {
        self.core.bootstrap().await.map_err(|e| e.to_string())
    }

    pub fn core(&self) -> &Arc<HostedCore> {
        &self.core
    }

    pub fn driver(&self) -> &Arc<DoStoreDriver<B>> {
        &self.driver
    }

    pub fn has_warm_board_state(&self) -> bool {
        self.board_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    pub fn clear_warm_board_state(&self) {
        *self
            .board_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub fn maybe_set_origin_from_request(&self, parts: &http::request::Parts) {
        if self.core.public_origin().get().is_some() {
            return;
        }
        let host = parts
            .headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .or_else(|| parts.uri.authority().map(|a| a.as_str()));
        let Some(host) = host else {
            return;
        };
        let proto = parts
            .headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .or_else(|| parts.uri.scheme_str())
            .unwrap_or("https");
        let raw = format!("{proto}://{host}");
        if let Some(origin) = Origin::parse(&raw) {
            let _ = self.core.public_origin().set(origin);
        }
    }

    pub async fn handle_http(
        &self,
        parts: http::request::Parts,
        body: Vec<u8>,
        ws_pair: Option<Box<dyn WsSocket>>,
    ) -> HttpOut {
        self.maybe_set_origin_from_request(&parts);
        let path = parts.uri.path().to_owned();

        if path == "/health" {
            return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::json(
                StatusCode::OK,
                &json!({ "status": "ok" }),
            )));
        }

        if path == AUTH_BASE || path.starts_with(&format!("{AUTH_BASE}/")) {
            if let Some(limit) = HostedCore::auth_body_limit(&parts.method, &path)
                && body.len() > limit
            {
                return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                    StatusCode::BAD_REQUEST,
                    "invalid request body",
                )));
            }
            let body_opt = HostedCore::auth_body_limit(&parts.method, &path).map(|_| body);
            let resp = self
                .core
                .handle_auth_request(&parts, body_opt.as_deref())
                .await;
            return HttpOut::Response(RawHttpResponse::from_hosted(resp));
        }

        if path == WEBHOOKS_BASE || path.starts_with(&format!("{WEBHOOKS_BASE}/")) {
            if body.len() > WEBHOOK_MAX_BYTES {
                return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "webhook payload too large",
                )));
            }
            let resp = self.core.handle_webhook_request(&parts, &body).await;
            self.flush_broadcasts();
            return HttpOut::Response(RawHttpResponse::from_hosted(resp));
        }

        let Some(target) = SURFACE_TARGETS
            .iter()
            .find(|t| path == t.base || path.starts_with(&format!("{}/", t.base)))
        else {
            return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                StatusCode::NOT_FOUND,
                "not found",
            )));
        };

        let expected = match self.core.expected_origin() {
            Ok(origin) => origin.clone(),
            Err(resp) => return HttpOut::Response(RawHttpResponse::from_hosted(*resp)),
        };

        let sub_path = path.strip_prefix(target.base).unwrap_or("");
        if is_ws_request(&parts) {
            if sub_path != "/events" {
                return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                    StatusCode::NOT_FOUND,
                    "unknown event route",
                )));
            }
            return self
                .handle_ws_upgrade(parts, target, &expected, ws_pair)
                .await;
        }

        self.handle_surface_http(parts, body, target, &expected)
            .await
    }

    async fn handle_surface_http(
        &self,
        mut parts: http::request::Parts,
        body: Vec<u8>,
        target: &SurfaceTarget,
        expected: &Origin,
    ) -> HttpOut {
        let is_unsafe = !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        let has_cookie = has_session_cookie(&parts.headers);
        if let Err(resp) = check_origin_header(&parts.headers, expected, has_cookie && is_unsafe) {
            return HttpOut::Response(RawHttpResponse::from_hosted(*resp));
        }
        parts.headers.remove(header::ORIGIN);

        let identity = match self.core.authenticate(&parts, false).await {
            Ok(AuthOutcome::Authenticated { identity, .. }) => identity,
            Ok(AuthOutcome::Unauthenticated(msg)) => {
                return HttpOut::Response(RawHttpResponse::unauthorized(&msg));
            }
            Err(resp) => return HttpOut::Response(RawHttpResponse::from_hosted(*resp)),
        };

        parts.headers.remove(header::AUTHORIZATION);
        parts.headers.remove(header::COOKIE);
        parts.headers.remove("cf-access-jwt-assertion");

        let ctx = match self.core.context_for_identity(
            &parts,
            target.default_binding,
            target.expose_credentials,
            &identity,
            CancellationToken::new(),
        ) {
            Ok(ctx) => Arc::new(ctx),
            Err(refusal) => {
                return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::json(
                    StatusCode::from_u16(refusal.status).unwrap_or(StatusCode::BAD_REQUEST),
                    &json!({ "kind": "invalid-input", "message": refusal.message }),
                )));
            }
        };

        let surface = HttpSurface::new(
            Arc::clone(self.core.app()),
            ctx,
            HttpOptions {
                target: target.target.into(),
                base: target.base.into(),
                ..HttpOptions::default()
            },
        );

        let req_body: RequestBody = Full::new(Bytes::from(body))
            .map_err(|never| -> acid_cat_core::remote::BoxError { match never {} })
            .boxed_unsync();
        let req = Request::from_parts(parts, req_body);
        let resp = surface.handle(req).await;
        self.flush_broadcasts();

        if is_event_stream_response(&resp) {
            return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                StatusCode::NOT_IMPLEMENTED,
                "SSE streams are unsupported on Worker HTTP responses; use WebSocket transport",
            )));
        }

        match collect_response(resp).await {
            Ok(raw) => HttpOut::Response(raw),
            Err(err) => HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                StatusCode::INTERNAL_SERVER_ERROR,
                &err,
            ))),
        }
    }

    async fn handle_ws_upgrade(
        &self,
        mut parts: http::request::Parts,
        target: &SurfaceTarget,
        expected: &Origin,
        ws_pair: Option<Box<dyn WsSocket>>,
    ) -> HttpOut {
        let has_cookie = has_session_cookie(&parts.headers);
        let has_ticket = query_param(&parts.uri, "ticket").is_some();
        if let Err(resp) = check_origin_header(&parts.headers, expected, has_cookie || has_ticket) {
            return HttpOut::Response(RawHttpResponse::from_hosted(*resp));
        }
        parts.headers.remove(header::ORIGIN);

        let (identity, tags) = match self.core.authenticate(&parts, true).await {
            Ok(AuthOutcome::Authenticated { identity, tags }) => (identity, tags),
            Ok(AuthOutcome::Unauthenticated(msg)) => {
                return HttpOut::Response(RawHttpResponse::unauthorized(&msg));
            }
            Err(resp) => return HttpOut::Response(RawHttpResponse::from_hosted(*resp)),
        };

        let caller = match HostedCore::caller_for_parts(
            &parts,
            target.default_binding,
            identity.login.as_deref(),
            identity.principal,
        ) {
            Ok(caller) => caller,
            Err(refusal) => {
                return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                    StatusCode::from_u16(refusal.status).unwrap_or(StatusCode::BAD_REQUEST),
                    &refusal.message,
                )));
            }
        };

        let attachment = WsAttachment {
            initialized: false,
            target: target.target.to_owned(),
            login: identity.login,
            caller,
            auth_exp: identity.auth_exp,
            filter: Vec::new(),
        };
        let raw_attachment = match attachment.to_compact_json() {
            Ok(encoded) => encoded,
            Err(err) => {
                return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                    StatusCode::BAD_REQUEST,
                    &err,
                )));
            }
        };

        let Some(socket) = ws_pair else {
            return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                StatusCode::INTERNAL_SERVER_ERROR,
                "WebSocket pair not provided by Worker runtime",
            )));
        };

        let subprotocol = selected_subprotocol(&parts.headers);
        let tag_refs: Vec<&str> = tags.iter().map(String::as_str).collect();
        if let Err(err) = self
            .host
            .accept_websocket(socket, &tag_refs, &raw_attachment)
        {
            return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                StatusCode::INTERNAL_SERVER_ERROR,
                &err,
            )));
        }
        HttpOut::WsAccepted { subprotocol }
    }

    pub async fn on_ws_message(&self, socket: &dyn WsSocket, message: WsIncoming) {
        let mut att = match socket.get_attachment() {
            Ok(Some(att)) => att,
            _ => {
                let _ = close_socket(socket, close_codes::BAD_REQUEST, "missing socket state");
                return;
            }
        };

        if att.is_expired_at(Timestamp::now()) {
            let _ = close_socket(socket, close_codes::UNAUTHORIZED, "authentication expired");
            return;
        }

        let text = match message {
            WsIncoming::Binary => {
                let _ = close_socket(socket, close_codes::BAD_REQUEST, "Expected a text frame.");
                return;
            }
            WsIncoming::Text(text) if text.len() > DEFAULT_MAXIMUM_WS_BYTES => {
                let _ = close_socket(
                    socket,
                    close_codes::MESSAGE_TOO_BIG,
                    "The message is too large.",
                );
                return;
            }
            WsIncoming::Text(text) => text,
        };

        let Some(parsed) = parse_client_message(&text) else {
            let _ = close_socket(socket, close_codes::BAD_REQUEST, "Invalid message.");
            return;
        };

        match parsed {
            ClientMessage::Ping => {
                let _ = socket.send_text(PONG);
            }
            ClientMessage::Pong => {}
            ClientMessage::ConnectionInit { headers } => {
                if att.initialized {
                    let _ = close_socket(
                        socket,
                        close_codes::TOO_MANY_INITS,
                        "Too many initialisation requests.",
                    );
                    return;
                }
                let map = headers.as_ref().and_then(|v| v.as_object());
                let Ok(merged) = merge_init_headers(&HeaderMap::new(), map) else {
                    let _ = close_socket(socket, close_codes::BAD_REQUEST, "Invalid headers.");
                    return;
                };
                if let Err(reason) = apply_init_headers(&mut att, &merged) {
                    let _ = close_socket(socket, close_codes::BAD_REQUEST, &reason);
                    return;
                }
                att.initialized = true;
                if let Err(reason) = socket.set_attachment(&att) {
                    let _ = close_socket(socket, close_codes::BAD_REQUEST, &reason);
                    return;
                }
                let _ = socket.send_text(ACK);
            }
            ClientMessage::Subscribe(request) => {
                if !att.initialized {
                    let _ = close_socket(socket, close_codes::UNAUTHORIZED, "Unauthorized.");
                    return;
                }
                if att.filter.iter().any(|s| s.id == request.id) {
                    let _ = close_socket(
                        socket,
                        close_codes::SUBSCRIBER_ALREADY_EXISTS,
                        &format!("Subscriber for {} already exists.", request.id),
                    );
                    return;
                }
                self.handle_subscribe(socket, &mut att, *request).await;
            }
            ClientMessage::Complete { id } => {
                let before = att.filter.len();
                att.filter.retain(|sub| sub.id != id);
                if att.filter.len() != before {
                    let _ = socket.set_attachment(&att);
                }
            }
        }
    }

    async fn handle_subscribe(
        &self,
        socket: &dyn WsSocket,
        att: &mut WsAttachment,
        request: SubscribeRequest,
    ) {
        let ctx = Arc::new(Context::new(self.core.store().clone(), att.caller.clone()));
        let session =
            Session::with_buffer_limit(self.core.app(), &att.target, ctx, DEFAULT_BUFFER_LIMIT);
        let cancel = CancellationToken::new();
        let opts = match request.subscribe_options(&session, cancel) {
            Ok(opts) => opts,
            Err(failure) => {
                let _ = socket.send_text(&error_frame(&request.id, &failure));
                return;
            }
        };
        let cursor = opts.cursor.clone();
        let max_age_ms = opts.max_age_ms.and_then(|v| {
            if v.is_finite() && v >= 0.0 && v.fract() == 0.0 {
                Some(v as u64)
            } else {
                None
            }
        });
        if let Err(failure) = session.subscribe(&request.event, request.input.clone(), opts) {
            let _ = socket.send_text(&error_frame(&request.id, &failure));
            return;
        }
        session.close();

        if att.filter.len() >= MAX_SUBSCRIPTIONS_PER_WS {
            let _ = socket.send_text(&error_frame(
                &request.id,
                &CallFailure::new(
                    Kind::InvalidInput,
                    "too many active subscriptions on this socket",
                ),
            ));
            return;
        }

        let (issue, project) = if request.event == "issue.changed" {
            let parsed: IssueChangedInput =
                serde_json::from_value(request.input).unwrap_or(IssueChangedInput {
                    issue: None,
                    project: None,
                });
            (parsed.issue, parsed.project)
        } else {
            (None, None)
        };

        att.filter.push(WsSubscription {
            id: request.id.clone(),
            event: request.event.clone(),
            issue,
            project,
            max_age_ms,
            after_gap: false,
        });
        if let Err(err) = socket.set_attachment(att) {
            att.filter.pop();
            let _ = socket.send_text(&error_frame(
                &request.id,
                &CallFailure::new(Kind::InvalidInput, err),
            ));
            return;
        }

        let _ = socket.send_text(&subscribed_frame(&request.id));

        if request.event == "issue.changed"
            && let Some(cursor) = cursor
        {
            let sub = att.filter.last().cloned().expect("just pushed");
            match self.replay_from_cursor(socket, att, &sub, &cursor) {
                Ok(after_gap) => {
                    if after_gap
                        && let Some(last) = att.filter.last_mut()
                        && last.id == sub.id
                    {
                        last.after_gap = true;
                        let _ = socket.set_attachment(att);
                    }
                }
                Err(failure) => {
                    att.filter.retain(|s| s.id != sub.id);
                    let _ = socket.set_attachment(att);
                    let _ = socket.send_text(&error_frame(&sub.id, &failure));
                }
            }
        }
    }

    fn replay_from_cursor(
        &self,
        socket: &dyn WsSocket,
        att: &WsAttachment,
        sub: &WsSubscription,
        cursor: &str,
    ) -> Result<bool, CallFailure> {
        let head_seq = self
            .driver
            .head_seq()
            .map_err(|e| CallFailure::new(Kind::Internal, e.to_string()))?;
        let cursor_owned = cursor.to_owned();
        let (mut state, mut after_gap, pending) = {
            let guard = self
                .driver
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard
                .core
                .read(&AsOf::Now, move |view| {
                    load_initial_deltas(view, Some(&cursor_owned), head_seq)
                })
                .map_err(|r| call_failure_from_refused(Kind::InvalidInput, r))?
        };

        let mut filter = ChangedFilter {
            issue: sub.issue.clone(),
            project: sub.project.clone(),
            target_issue_id: None,
            target_project_id: None,
        };
        filter.resolve_targets(&state);

        for entry in pending {
            let Some(delta) = entry.delta.as_ref() else {
                after_gap = true;
                state.seq = entry.seq;
                continue;
            };
            let before = state.clone();
            state.apply_forward(delta);
            state.seq = entry.seq;
            if is_too_old(sub.max_age_ms, &entry.at) {
                after_gap = true;
                continue;
            }
            filter.resolve_targets(&state);
            let prepared = prepare_changed_delta(delta, &before, &state)
                .map_err(|r| call_failure_from_refused(Kind::Internal, r))?;
            if let Some(payload) =
                project_changed_payload(&prepared, &entry, &state, &att.caller, &filter)
                    .map_err(|r| call_failure_from_refused(Kind::Internal, r))?
            {
                let truncated = std::mem::take(&mut after_gap);
                let occ = occurrence_from_emitted(
                    "issue.changed",
                    emit_changed(&entry, payload, truncated),
                )?;
                let _ = socket.send_text(&next_frame(&sub.id, &occ));
            }
        }

        if state.seq == head_seq {
            let mut warm = self
                .board_state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *warm = Some(state);
        }
        Ok(after_gap)
    }

    pub fn flush_broadcasts(&self) {
        let pending = self.driver.drain_pending_commits();
        if pending.is_empty() {
            return;
        }
        self.prime_warm_board_state(&pending);
        for commit in &pending {
            self.broadcast_commit(commit);
        }
    }

    fn prime_warm_board_state(&self, pending: &[Commit]) {
        let Some(last) = pending.last() else {
            return;
        };
        let tail_start = pending
            .iter()
            .rposition(|commit| commit.delta.is_none())
            .map_or(0, |index| index + 1);
        let tail = &pending[tail_start..];
        let Some(first_tail) = tail.first() else {
            return;
        };
        if !tail.windows(2).all(|pair| pair[0].seq + 1 == pair[1].seq) {
            return;
        }

        let now = Timestamp::now();
        let has_issue_subscriber = self.host.get_websockets().into_iter().any(|socket| {
            let Ok(Some(att)) = socket.get_attachment() else {
                return false;
            };
            !att.is_expired_at(now)
                && att.initialized
                && att.filter.iter().any(|sub| sub.event == "issue.changed")
        });
        if !has_issue_subscriber {
            return;
        }

        {
            let warm = self
                .board_state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if warm
                .as_ref()
                .is_some_and(|state| state.seq + 1 == pending[0].seq)
            {
                return;
            }
        }

        let Ok(mut state) = self.driver.read_board_snapshot() else {
            return;
        };
        if state.seq != last.seq {
            return;
        }
        for commit in tail.iter().rev() {
            let Some(delta) = commit.delta.as_deref() else {
                return;
            };
            state.apply_backward(delta);
            state.seq = commit.seq - 1;
        }
        if state.seq + 1 == first_tail.seq {
            let mut warm = self
                .board_state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *warm = Some(state);
        }
    }

    pub fn broadcast_commit(&self, commit: &Commit) {
        let now = Timestamp::now();
        let sockets = self.host.get_websockets();
        let mut active: Vec<(Box<dyn WsSocket>, WsAttachment)> = Vec::new();
        let mut wants_issue = false;
        let mut wants_view = false;

        for socket in sockets {
            let Ok(Some(att)) = socket.get_attachment() else {
                continue;
            };
            if att.is_expired_at(now) {
                let _ = close_socket(
                    &*socket,
                    close_codes::UNAUTHORIZED,
                    "authentication expired",
                );
                continue;
            }
            if !att.initialized || att.filter.is_empty() {
                continue;
            }
            for sub in &att.filter {
                match sub.event.as_str() {
                    "issue.changed" => wants_issue = true,
                    "view.changed" => wants_view = true,
                    _ => {}
                }
            }
            active.push((socket, att));
        }

        if wants_view
            && is_view_operation(&commit.operation)
            && let Some(Ok(emitted)) = project_view_changed(commit)
            && let Ok(occ) = occurrence_from_emitted("view.changed", emitted)
        {
            for (socket, att) in &active {
                for sub in &att.filter {
                    if sub.event == "view.changed" {
                        let _ = socket.send_text(&next_frame(&sub.id, &occ));
                    }
                }
            }
        }

        if !wants_issue {
            return;
        }

        let Some(delta) = commit.delta.as_deref() else {
            self.clear_warm_board_state();
            for (socket, att) in &mut active {
                let mut touched = false;
                for sub in &mut att.filter {
                    if sub.event == "issue.changed" && !sub.after_gap {
                        sub.after_gap = true;
                        touched = true;
                    }
                }
                if touched {
                    let _ = socket.set_attachment(att);
                }
            }
            return;
        };

        let (after, prepared) = {
            let mut warm = self
                .board_state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let (before, after_state) = match warm.as_mut() {
                Some(state) if state.seq + 1 == commit.seq => {
                    let before = state.clone();
                    state.apply_forward(delta);
                    state.seq = commit.seq;
                    (before, state.clone())
                }
                _ => {
                    let Ok(after_state) = self.driver.read_board_snapshot() else {
                        return;
                    };
                    if after_state.seq != commit.seq {
                        return;
                    }
                    let mut before = after_state.clone();
                    before.apply_backward(delta);
                    before.seq = commit.seq - 1;
                    *warm = Some(after_state.clone());
                    (before, after_state)
                }
            };
            let Ok(prepared) = prepare_changed_delta(delta, &before, &after_state) else {
                return;
            };
            (after_state, prepared)
        };

        let entry = DeltaEntry {
            seq: commit.seq,
            hash: commit.hash.clone(),
            at: commit.at.clone(),
            author: commit.author.clone(),
            operation: commit.operation.clone(),
            reason: commit.reason.clone(),
            delta: commit.delta.as_deref().cloned(),
        };

        for (socket, att) in &mut active {
            let caller = att.caller.clone();
            let mut attachment_dirty = false;
            for sub in &mut att.filter {
                if sub.event != "issue.changed" {
                    continue;
                }
                if is_too_old(sub.max_age_ms, &entry.at) {
                    if !sub.after_gap {
                        sub.after_gap = true;
                        attachment_dirty = true;
                    }
                    continue;
                }
                let mut filter = ChangedFilter {
                    issue: sub.issue.clone(),
                    project: sub.project.clone(),
                    target_issue_id: None,
                    target_project_id: None,
                };
                filter.resolve_targets(&after);
                if let Ok(Some(payload)) =
                    project_changed_payload(&prepared, &entry, &after, &caller, &filter)
                {
                    let truncated = if sub.after_gap {
                        sub.after_gap = false;
                        attachment_dirty = true;
                        true
                    } else {
                        false
                    };
                    if let Ok(occ) = occurrence_from_emitted(
                        "issue.changed",
                        emit_changed(&entry, payload, truncated),
                    ) {
                        let _ = socket.send_text(&next_frame(&sub.id, &occ));
                    }
                }
            }
            if attachment_dirty {
                let _ = socket.set_attachment(att);
            }
        }
    }

    pub async fn run_alarm(&self) -> Result<Option<ReconcileReport>, String> {
        let Some(forge) = &self.forge else {
            return Ok(None);
        };
        let report = forge.reconcile_all().await.map_err(|e| e.to_string())?;
        self.flush_broadcasts();
        Ok(Some(report))
    }
}

fn apply_init_headers(att: &mut WsAttachment, merged: &HeaderMap) -> Result<(), String> {
    if merged.contains_key(ACTOR_HEADER) {
        let verified_principal = att.caller.actor.principal.clone();
        let mut parsed = caller_of(merged).map_err(|r| r.message)?;
        parsed.actor.principal = verified_principal;
        att.caller = parsed;
        return Ok(());
    }
    let parsed = caller_of(merged).map_err(|r| r.message)?;
    att.caller.working_copy = parsed.working_copy;
    Ok(())
}

fn call_failure_from_refused(kind: Kind, refused: Refused) -> CallFailure {
    let message = match refused {
        Refused::Failure(value) => value.to_string(),
        Refused::Store(error) => error.to_string(),
        Refused::Defect(message) => message,
    };
    CallFailure::new(kind, message)
}

fn occurrence_from_emitted<P: serde::Serialize>(
    name: &str,
    emitted: acid_cat_core::Emitted<P>,
) -> Result<Occurrence, CallFailure> {
    let data = serde_json::to_value(emitted.data)
        .map_err(|e| CallFailure::new(Kind::Internal, e.to_string()))?;
    Ok(Occurrence {
        event_id: emitted.event_id.unwrap_or_default(),
        name: name.to_owned(),
        timestamp: emitted.timestamp.unwrap_or_default(),
        data,
        cursor: emitted.cursor,
        truncated: emitted.truncated,
    })
}

fn close_socket(socket: &dyn WsSocket, code: u16, reason: &str) -> Result<(), String> {
    let safe_reason = close_reason(reason);
    socket.close(code, &safe_reason)
}

fn is_ws_request(parts: &http::request::Parts) -> bool {
    let req = Request::from_parts(parts.clone(), ());
    is_ws_upgrade(&req)
}

fn is_event_stream_response(response: &Response<ResponseBody>) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"))
}

async fn collect_response(resp: Response<ResponseBody>) -> Result<RawHttpResponse, String> {
    let (parts, body) = resp.into_parts();
    let collected = body
        .collect()
        .await
        .map_err(|never| -> String { match never {} })?;
    let bytes = collected.to_bytes().to_vec();
    let mut headers = Vec::new();
    let seen: BTreeSet<&'static str> = BTreeSet::new();
    let _ = seen;
    for (name, value) in &parts.headers {
        let val = String::from_utf8_lossy(value.as_bytes()).into_owned();
        headers.push((name.as_str().to_owned(), val));
    }
    Ok(RawHttpResponse {
        status: parts.status,
        headers,
        body: bytes,
    })
}
