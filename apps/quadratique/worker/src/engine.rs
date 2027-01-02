use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use acid_cat_core::Application;
use acid_cat_core::http::ws::{
    ACK, ClientMessage, PONG, SubscribeRequest, close_codes, close_reason, error_frame,
    merge_init_headers, next_frame, parse_client_message, selected_subprotocol, subscribed_frame,
};
use acid_cat_core::http::{HttpOptions, HttpSurface};
use acid_cat_core::remote::{RequestBody, ResponseBody};
use acid_cat_core::{CallFailure, DEFAULT_BUFFER_LIMIT, Kind, Occurrence, Session};
use bytes::Bytes;
use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedSender};
use http::{HeaderMap, Request, Response, StatusCode, header};
use http_body_util::{BodyExt as _, Full};
use jiff::Timestamp;
use quadratique_core::app::{
    ACTOR_HEADER, ChangedFilter, Context, GitRuntime, NoGit, Refused, caller_of, is_view_operation,
    load_initial_deltas, prepare_changed_delta, project_filtered_changed, project_view_changed,
};
use quadratique_core::auth::csrf::Origin;
use quadratique_core::catalog::IssueChangedInput;
use quadratique_core::forge::api::ForgeCredentials;
use quadratique_core::forge::{
    ForgeHttpClient, ForgeService, ForgeWebhookSecrets, ReconcileReport,
};
use quadratique_core::hosted::{
    AUTH_BASE, CfAccessConfig, HostedCore, HostedCoreConfig, HostedResponse, Notification,
    Notifier, OAuthConfig, STORE_BASE, SURFACE_TARGETS, SurfaceTarget, WEBHOOKS_BASE,
    is_event_stream_headers, is_ws_upgrade_parts, path_has_prefix,
};
use quadratique_core::store::backend::{BackendWork, ReadWork, WriteWork};
use quadratique_core::store::migrate::MIGRATIONS;
use quadratique_core::store::snapshot::read_live_slim_state;
use quadratique_core::store::{
    AsOf, BoardSnapshotState, Bundle, Commit, CommitEvent, CommitReceiver, DeltaEntry,
    ExportReport, ImportReport, SqlBackend, Store, StoreCore, StoreDriver, StoreError,
    VerifyReport, read_head_seq,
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
        let headers = resp
            .standard_headers()
            .into_iter()
            .map(|(name, value)| (name.as_str().into(), value))
            .collect();
        Self {
            status: resp.status,
            headers,
            body: resp.body,
        }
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

    fn export_bundle<'a>(
        &'a self,
        gzip: bool,
    ) -> Pin<Box<dyn Future<Output = Result<(Vec<u8>, ExportReport), StoreError>> + Send + 'a>>
    {
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.core.export_bundle(gzip)
        })
    }

    fn import_bundle<'a>(
        &'a self,
        bundle: Bundle,
        force: bool,
    ) -> Pin<Box<dyn Future<Output = Result<ImportReport, StoreError>> + Send + 'a>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let report = guard.core.import_bundle(&bundle, force)?;
            guard.pending_broadcasts.clear();
            Ok(report)
        })
    }

    fn verify_bundle<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<VerifyReport, StoreError>> + Send + 'a>> {
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.core.verify()
        })
    }
}

pub struct WorkspaceEngineConfig {
    pub public_origin: Option<Origin>,
    pub cf_access: Option<CfAccessConfig>,
    pub oauth: Option<OAuthConfig>,
    pub bootstrap_token: Option<String>,
    pub device_poll_interval_secs: Option<i64>,
    pub forge: Option<WorkspaceForgeConfig>,
    pub notify_http: Option<Arc<dyn ForgeHttpClient>>,
}

pub struct WorkspaceForgeConfig {
    pub http: Arc<dyn ForgeHttpClient>,
    pub credentials: ForgeCredentials,
    pub webhook_secrets: ForgeWebhookSecrets,
}

pub type NotificationSpawner = Arc<dyn Fn(Arc<Notifier>, Vec<Notification>) + Send + Sync>;

pub struct WorkspaceEngine<B> {
    driver: Arc<DoStoreDriver<B>>,
    core: Arc<HostedCore>,
    forge: Option<Arc<ForgeService>>,
    host: Arc<dyn DoHost>,
    board_state: Mutex<Option<BoardSnapshotState>>,
    notify_spawner: Option<NotificationSpawner>,
}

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
                notify_http: config.notify_http,
                bootstrap_token: config.bootstrap_token,
            },
            revocations,
        ));
        Ok(Self {
            driver,
            core,
            forge,
            host,
            board_state: Mutex::new(None),
            notify_spawner: None,
        })
    }

    pub fn with_notify_spawner(mut self, spawner: NotificationSpawner) -> Self {
        self.notify_spawner = Some(spawner);
        self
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

        if path_has_prefix(&path, AUTH_BASE) {
            let body_opt = match bounded_route_body(
                HostedCore::auth_body_limit(&parts.method, &path),
                &body,
                StatusCode::BAD_REQUEST,
                "invalid request body",
            ) {
                Ok(body_opt) => body_opt,
                Err(resp) => return resp,
            };
            let resp = self.core.handle_auth_request(&parts, body_opt).await;
            return HttpOut::Response(RawHttpResponse::from_hosted(resp));
        }

        if path_has_prefix(&path, WEBHOOKS_BASE) {
            let resp = self.core.handle_webhook_request(&parts, &body).await;
            self.flush_broadcasts();
            return HttpOut::Response(RawHttpResponse::from_hosted(resp));
        }

        if path_has_prefix(&path, STORE_BASE) {
            let body_opt = match bounded_route_body(
                HostedCore::store_body_limit(&parts.method, &path),
                &body,
                StatusCode::PAYLOAD_TOO_LARGE,
                "store bundle payload too large",
            ) {
                Ok(body_opt) => body_opt,
                Err(resp) => return resp,
            };
            let is_import = HostedCore::is_store_import(&parts.method, &path);
            let resp = self.core.handle_store_request(&parts, body_opt).await;
            if is_import && resp.status.is_success() {
                self.clear_warm_board_state();
                let _ = self.driver.drain_pending_commits();
                for ws in self.host.get_websockets() {
                    let _ = close_socket(&*ws, 1012, "store replaced");
                }
            }
            return HttpOut::Response(RawHttpResponse::from_hosted(resp));
        }

        let Some(target) = SURFACE_TARGETS
            .iter()
            .find(|t| path_has_prefix(&path, t.base))
        else {
            return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                StatusCode::NOT_FOUND,
                "not found",
            )));
        };

        let sub_path = path.strip_prefix(target.base).unwrap_or("");
        if is_ws_upgrade_parts(&parts) {
            if sub_path != "/events" {
                return HttpOut::Response(RawHttpResponse::from_hosted(HostedResponse::text(
                    StatusCode::NOT_FOUND,
                    "unknown event route",
                )));
            }
            return self.handle_ws_upgrade(parts, target, ws_pair).await;
        }

        self.handle_surface_http(parts, body, target).await
    }

    async fn handle_surface_http(
        &self,
        mut parts: http::request::Parts,
        body: Vec<u8>,
        target: &SurfaceTarget,
    ) -> HttpOut {
        let identity = match self.core.authorize_surface_request(&mut parts, false).await {
            Ok(identity) => identity,
            Err(resp) => return HttpOut::Response(RawHttpResponse::from_hosted(*resp)),
        };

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

        if is_event_stream_headers(resp.headers()) {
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
        ws_pair: Option<Box<dyn WsSocket>>,
    ) -> HttpOut {
        let identity = match self.core.authorize_surface_request(&mut parts, true).await {
            Ok(identity) => identity,
            Err(resp) => return HttpOut::Response(RawHttpResponse::from_hosted(*resp)),
        };
        let tags = identity.tags();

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
                        let _ = persist_attachment(socket, att);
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
            let prepared = prepare_changed_delta(delta, &before, &state)
                .map_err(|r| call_failure_from_refused(Kind::Internal, r))?;
            if let Some(emitted) = project_filtered_changed(
                &prepared,
                &entry,
                &state,
                &att.caller,
                &mut filter,
                sub.max_age_ms,
                &mut after_gap,
            )
            .map_err(|r| call_failure_from_refused(Kind::Internal, r))?
            {
                let occ = occurrence_from_emitted("issue.changed", emitted)?;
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
        self.dispatch_notifications(&pending);
    }

    fn dispatch_notifications(&self, pending: &[Commit]) {
        let (Some(hub), Some(spawner)) = (self.core.notifications(), &self.notify_spawner) else {
            return;
        };
        let notifier = match self
            .driver
            .with_backend(|backend| hub.sync_notifier_from_backend(backend))
        {
            Ok(notifier) => notifier,
            Err(_) => return,
        };
        if !pending.iter().any(|commit| notifier.may_trigger(commit)) {
            return;
        }
        let notifications = self.driver.with_backend(|backend| {
            let mut batch = Vec::new();
            for commit in pending {
                if notifier.may_trigger(commit)
                    && let Ok(found) = notifier.detect_with_backend(commit, backend)
                {
                    batch.extend(found);
                }
            }
            batch
        });
        if !notifications.is_empty() {
            spawner(notifier, notifications);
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
                    let _ = persist_attachment(&**socket, att);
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

        let entry = DeltaEntry::from_commit_ref(commit);

        for (socket, att) in &mut active {
            let caller = att.caller.clone();
            let mut attachment_dirty = false;
            let mut queued = Vec::new();
            for sub in &mut att.filter {
                if sub.event != "issue.changed" {
                    continue;
                }
                let mut filter = ChangedFilter {
                    issue: sub.issue.clone(),
                    project: sub.project.clone(),
                    target_issue_id: None,
                    target_project_id: None,
                };
                let was_after_gap = sub.after_gap;
                if let Ok(Some(emitted)) = project_filtered_changed(
                    &prepared,
                    &entry,
                    &after,
                    &caller,
                    &mut filter,
                    sub.max_age_ms,
                    &mut sub.after_gap,
                ) && let Ok(occ) = occurrence_from_emitted("issue.changed", emitted)
                {
                    queued.push(next_frame(&sub.id, &occ));
                }
                if sub.after_gap != was_after_gap {
                    attachment_dirty = true;
                }
            }
            if attachment_dirty && !persist_attachment(&**socket, att) {
                continue;
            }
            for frame in queued {
                let _ = socket.send_text(&frame);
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

fn persist_attachment(socket: &dyn WsSocket, att: &WsAttachment) -> bool {
    if socket.set_attachment(att).is_err() {
        let _ = close_socket(socket, 1011, "attachment limit exceeded");
        return false;
    }
    true
}

fn bounded_route_body<'a>(
    limit: Option<usize>,
    body: &'a [u8],
    status: StatusCode,
    message: &str,
) -> Result<Option<&'a [u8]>, HttpOut> {
    match limit {
        Some(limit) if body.len() > limit => Err(HttpOut::Response(RawHttpResponse::from_hosted(
            HostedResponse::text(status, message),
        ))),
        Some(_) => Ok(Some(body)),
        None => Ok(None),
    }
}

fn close_socket(socket: &dyn WsSocket, code: u16, reason: &str) -> Result<(), String> {
    let safe_reason = close_reason(reason);
    socket.close(code, &safe_reason)
}

async fn collect_response(resp: Response<ResponseBody>) -> Result<RawHttpResponse, String> {
    let (parts, body) = resp.into_parts();
    let collected = body
        .collect()
        .await
        .map_err(|never| -> String { match never {} })?;
    let bytes = collected.to_bytes().to_vec();
    let mut headers = Vec::new();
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
