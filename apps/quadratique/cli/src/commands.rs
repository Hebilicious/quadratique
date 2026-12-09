use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use acid_cat_core::{App, CallFailure, Kind, RunResult, fail_call};
use quadratique_server::catalog::{
    FailureAlreadyRunningOrPortInUseOrRunsWithOtherSettings as StartFailure,
    FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound as RebindFailure,
    FailureClaimsHeldOrHumanOnlyOrKeyReserved as InitFailure, FailureNoUi, ProjectRebindInput,
    ServerStartInput, WorkspaceInitTextInputFile, auth_login, mcp_serve, program_upgrade,
    project_rebind, server_pair, server_sign_out, server_start, server_status, server_stop,
    workspace_export, workspace_import, workspace_init, workspace_init_text, workspace_verify,
};
use quadratique_server::domain::Binding;
use quadratique_server::server::{self, Paths, ProxyOrigin, ServerError, Ui};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

use crate::background::{self, Home, Stopped};
use crate::{caller, config, login, mcp};

/// The command line's own capabilities, which it runs in its process: the catalog declares each one.
pub fn capabilities(app: App<()>) -> App<()> {
    app.capability(server_start().finish_after_cancel().run(|input, call| {
        let cancel = call.cancel_token().clone();
        async move { answered_or_failed(start(input, cancel).await) }
    }))
    .capability(server_pair().run(|(), _| async { answered_or_failed(pair().await) }))
    .capability(
        server_status()
            .run(|(), _| async { answered(server_command(ServerCommand::Status).await) }),
    )
    .capability(
        server_stop().run(|(), _| async { answered(server_command(ServerCommand::Stop).await) }),
    )
    .capability(
        server_sign_out()
            .run(|(), _| async { answered(server_command(ServerCommand::SignOut).await) }),
    )
    .capability(workspace_init().run(|input, _| async move {
        answered_or_failed::<_, InitFailure>(crate::init::init(input).await)
    }))
    .capability(workspace_init_text().run(|input, _| async move {
        let name = match input.file {
            WorkspaceInitTextInputFile::SKILLMd => "SKILL.md",
            WorkspaceInitTextInputFile::AGENTSMd => "AGENTS.md",
        };
        crate::init::text(name).or_else(fail_call)
    }))
    .capability(
        workspace_export()
            .run(|input, _| async move { crate::store::export(input).await.or_else(fail_call) }),
    )
    .capability(
        workspace_import()
            .run(|input, _| async move { answered(crate::store::import(input).await) }),
    )
    .capability(workspace_verify().run(|(), _| async { answered(crate::store::verify().await) }))
    .capability(
        program_upgrade()
            .run(|input, _| async move { answered(crate::upgrade::upgrade(input).await) }),
    )
    .capability(auth_login().run(|input, _| async move { answered(login::login(input).await) }))
    .capability(
        project_rebind().run(|input, _| async move {
            answered_or_failed::<_, RebindFailure>(rebind(input).await)
        }),
    )
    .capability(mcp_serve().run(|(), _| async { mcp_command().await.or_else(fail_call) }))
}

/// A command's answer as its output, or the call failure that refuses it.
fn answered<O: DeserializeOwned, F>(answer: Result<Value, CallFailure>) -> RunResult<O, F> {
    match answer {
        Ok(value) => Ok(serde_json::from_value(value)?),
        Err(failure) => fail_call(failure),
    }
}

/// Why a command of the command line gave no answer: a failure of the catalog, or the call failure that refuses it.
pub enum Refusal<F> {
    Failure(F),
    Call(CallFailure),
}

impl<F> From<CallFailure> for Refusal<F> {
    fn from(failure: CallFailure) -> Refusal<F> {
        Refusal::Call(failure)
    }
}

/// A command's answer as its output, its failure, or the call failure that refuses it.
pub fn answered_or_failed<O: DeserializeOwned, F>(
    answer: Result<Value, Refusal<F>>,
) -> RunResult<O, F> {
    match answer {
        Ok(value) => Ok(serde_json::from_value(value)?),
        Err(Refusal::Failure(failure)) => Err(acid_cat_core::RunError::Failure(failure)),
        Err(Refusal::Call(failure)) => fail_call(failure),
    }
}

pub fn refused(kind: Kind, message: impl Into<String>) -> CallFailure {
    CallFailure::new(kind, message)
}

/// A home this process cannot reach is `unavailable` for every caller of the server, as a socket it cannot reach is;
/// any other refusal of the home is `internal`.
pub fn home_refusal_kind(error: &background::LifeError) -> Kind {
    match error {
        background::LifeError::Unreachable { .. } => Kind::Unavailable,
        _ => Kind::Internal,
    }
}

pub fn home() -> Result<Home, background::LifeError> {
    let paths =
        Paths::from_env().map_err(|error| background::LifeError::Refused(error.to_string()))?;
    Home::new(paths)
}

/// The home when its data folder exists, for a command that only reads: it creates nothing. A missing data folder has
/// no server and no store.
pub fn existing_home() -> Result<Option<Home>, String> {
    let paths = Paths::from_env().map_err(|error| error.to_string())?;
    let folder = paths.database.parent().unwrap_or(std::path::Path::new("/"));
    match std::fs::symlink_metadata(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Home::new(paths)
            .map(Some)
            .map_err(|error| error.to_string()),
    }
}

/// The settings of a start: its flags, checked. Nothing is saved: the flags are the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The web app's port, 0 letting the system choose; nothing for no web app.
    pub ui: Option<u16>,
    pub origin: Option<ProxyOrigin>,
}

impl Settings {
    pub fn of(input: &ServerStartInput) -> Result<Settings, CallFailure> {
        let ui = match input.ui.map(u16::try_from) {
            None => None,
            Some(Ok(port)) => Some(port),
            Some(Err(_)) => {
                return Err(refused(Kind::InvalidInput, "ui is a port from 0 to 65535"));
            }
        };
        let origin = match input.origin.as_deref() {
            None => None,
            Some(_) if ui.is_none() => {
                return Err(refused(
                    Kind::InvalidInput,
                    "origin needs ui: the proxy origin is an address of the web app, which only --ui serves; give both, for example --ui 4000 --origin http://quadratique.localhost",
                ));
            }
            Some(text) => {
                Some(ProxyOrigin::parse(text).map_err(|why| refused(Kind::InvalidInput, why))?)
            }
        };
        Ok(Settings { ui, origin })
    }

    /// The arguments `server start --foreground` gets after it, for the server started in the background.
    fn arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        if let Some(port) = self.ui {
            arguments.extend(["--ui".to_owned(), port.to_string()]);
        }
        if let Some(origin) = &self.origin {
            arguments.extend(["--origin".to_owned(), origin.to_string()]);
        }
        arguments
    }

    fn ui(&self) -> Option<Ui> {
        self.ui
            .map(|port| Ui::on_port(port).with_origin(self.origin.clone()))
    }

    /// Whether the server of `identity` runs with these settings. No flag at all asks for no setting, so any server
    /// that runs is fine; port 0 asks for a web app on any port.
    fn met_by(&self, identity: &server::Identity) -> bool {
        let Some(port) = self.ui else {
            return true;
        };
        let running = identity.web_address().map(|address| address.port());
        let same_port = match port {
            0 => running.is_some(),
            port => running == Some(port),
        };
        same_port && identity.origin == self.origin.as_ref().map(ToString::to_string)
    }
}

/// What a server's identity says about its settings, as `server start` and `server status` give them. `web` is the
/// address a person opens, as `server pair` gives it: the proxy origin when the server has one, else the numeric
/// address. `ui` gives the port, so the numeric address that a proxy targets.
fn described(value: &mut Value, identity: &server::Identity) {
    if let Some(address) = identity.web_address() {
        value["ui"] = json!(address.port());
    }
    if let Some(origin) = &identity.origin {
        value["origin"] = json!(origin);
        value["web"] = json!(format!("{origin}/"));
    } else if let Some(web) = &identity.web {
        value["web"] = json!(web);
    }
}

/// `server start`: in the background, the answer once the server serves; with `foreground`, the server itself, until
/// SIGINT, SIGTERM, a stop request or an interrupt, which cancels the call.
pub async fn start(
    input: ServerStartInput,
    cancel: CancellationToken,
) -> Result<Value, Refusal<StartFailure>> {
    let settings = Settings::of(&input)?;
    // Nothing is created in the data folder for a server that cannot serve here.
    if cfg!(not(unix)) {
        return Err(refused(Kind::Unavailable, ServerError::Unsupported.to_string()).into());
    }
    if input.foreground.unwrap_or_default() {
        return foreground(&settings, cancel).await;
    }
    let home = home().map_err(|error| refused(home_refusal_kind(&error), error.to_string()))?;
    let ready_to_spawn = || port_is_free(settings.ui);
    let start = background::start(&home, &settings.arguments(), ready_to_spawn)
        .await
        .map_err(|error| refused(start_refusal_kind(&error), error.to_string()))?
        .map_err(Refusal::Failure)?;
    let (identity, began) = match start {
        background::Start::Began(identity) => (identity, true),
        background::Start::Found(identity) => (identity, false),
    };
    if !settings.met_by(&identity) {
        return Err(Refusal::Failure(StartFailure::RunsWithOtherSettings {
            pid: identity.pid.into(),
            ui: identity.web_address().map(|address| address.port().into()),
            origin: identity.origin.clone(),
            message: format!(
                "the server of this home (pid {}) runs with other settings: {}. Run `quadratique server stop`, then start it again with the settings you want",
                identity.pid,
                settings_of(&identity)
            ),
        }));
    }
    let mut answer = json!({ "started": began, "pid": identity.pid, "log": home.log() });
    described(&mut answer, &identity);
    if began && identity.web.is_some() {
        let link = link(&home).await.map_err(Refusal::Call)?;
        merge(&mut answer, link);
    } else if identity.web.is_some() {
        answer["pair"] = json!("run `quadratique server pair` for a link that lets a browser in");
    }
    Ok(answer)
}

/// The settings of the server of `identity`, in the words of its flags.
fn settings_of(identity: &server::Identity) -> String {
    match (identity.web_address(), &identity.origin) {
        (None, _) => "no web app".to_owned(),
        (Some(address), None) => format!("--ui {}", address.port()),
        (Some(address), Some(origin)) => format!("--ui {} --origin {origin}", address.port()),
    }
}

fn port_is_free(ui: Option<u16>) -> Result<(), StartFailure> {
    let Some(port) = ui.filter(|port| *port != 0) else {
        return Ok(());
    };
    let in_use = [
        std::net::IpAddr::from(std::net::Ipv4Addr::LOCALHOST),
        std::net::IpAddr::from(std::net::Ipv6Addr::LOCALHOST),
    ]
    .into_iter()
    .any(|address| {
        std::net::TcpListener::bind((address, port))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::AddrInUse)
    });
    if in_use {
        Err(port_in_use(port))
    } else {
        Ok(())
    }
}

fn port_in_use(port: u16) -> StartFailure {
    StartFailure::PortInUse {
        port: port.into(),
        message: ServerError::PortInUse(port).to_string(),
    }
}

/// A start that the home or a server of it refuses: `unavailable` when this process cannot reach it, `internal` when the
/// home policy refuses the data folder, and `unavailable` for a server that is in the way.
fn start_refusal_kind(error: &background::LifeError) -> Kind {
    match error {
        background::LifeError::Refused(_) | background::LifeError::Io(_) => Kind::Internal,
        _ => Kind::Unavailable,
    }
}

/// The server, in this process. A server that runs already is refused: the process that a supervisor runs must be the
/// server, and a server that a person started on purpose is never stopped from here.
async fn foreground(
    settings: &Settings,
    cancel: CancellationToken,
) -> Result<Value, Refusal<StartFailure>> {
    let home = home().map_err(|error| refused(Kind::Internal, error.to_string()))?;
    // Every start holds `start.lock` until its server is ready. The server that `server start` starts in the
    // background runs while the command that spawned it holds the lock for it, after it looked.
    let in_the_background = std::env::var(background::STARTED_VARIABLE)
        .is_ok_and(|value| value == background::IN_THE_BACKGROUND);
    let (taken, started) = if in_the_background {
        (None, server::Started::Background)
    } else {
        let taken = background::reserve_start(&home)
            .await
            .map_err(|error| refused(Kind::Unavailable, error.to_string()))?;
        refuse_a_running_server(&home).await?;
        (Some(taken), server::Started::Foreground)
    };
    // The start gets what is left of the deadline of the command that reserved it.
    let left = taken
        .as_ref()
        .map_or(server::START_LIMIT, background::StartLockHeld::left);
    eprintln!(
        "quadratique server: pid {}, database {}",
        std::process::id(),
        home.prepared().database().display()
    );
    match server::start_by_within(home.prepared(), settings.ui(), started, left).await {
        Ok(server) => {
            drop(taken);
            let pid = std::process::id();
            server::until_stopped(server, cancel.cancelled()).await;
            Ok(json!({ "started": true, "pid": pid, "stopped": true }))
        }
        Err(ServerError::PortInUse(port)) => Err(Refusal::Failure(port_in_use(port))),
        Err(error @ ServerError::Owned(_)) => {
            Err(refused(Kind::Unavailable, error.to_string()).into())
        }
        Err(error) => Err(refused(Kind::Internal, error.to_string()).into()),
    }
}

/// With `start.lock` held: a server that answers is in the way, and so is any row in which nothing may be started.
#[cfg(unix)]
async fn refuse_a_running_server(home: &Home) -> Result<(), Refusal<StartFailure>> {
    use background::Observed;

    match background::observe(home)
        .await
        .map_err(|error| refused(Kind::Unavailable, error.to_string()))?
    {
        Observed::Serving { identity } | Observed::Newer(identity) => {
            Err(Refusal::Failure(StartFailure::AlreadyRunning {
                pid: identity.pid.into(),
                message: format!(
                    "a server of this home runs already (pid {}, {}), and this process serves only when none runs. Run `quadratique server stop`, then start again",
                    identity.pid,
                    settings_of(&identity)
                ),
            }))
        }
        // A server that holds the home and does not answer is stopping: the start waits for it to let go.
        Observed::Free | Observed::Starting { .. } => Ok(()),
        refused_row => Err(refused(
            Kind::Unavailable,
            background::refusal_to_start(home, refused_row),
        )
        .into()),
    }
}

#[cfg(not(unix))]
async fn refuse_a_running_server(_home: &Home) -> Result<(), Refusal<StartFailure>> {
    Err(refused(Kind::Unavailable, ServerError::Unsupported.to_string()).into())
}

fn merge(answer: &mut Value, more: Map<String, Value>) {
    if let Some(answer) = answer.as_object_mut() {
        answer.extend(more);
    }
}

/// `server pair`: a link for one more browser, from the server that runs.
async fn pair() -> Result<Value, Refusal<FailureNoUi>> {
    let home = home().map_err(|error| refused(home_refusal_kind(&error), error.to_string()))?;
    background::find(&home)
        .await
        .map_err(|error| refused(find_refusal_kind(&error), error.to_string()))?;
    #[cfg(unix)]
    {
        let identity = server::identity_over_socket(home.prepared())
            .await
            .map_err(|unanswered| {
                refused(
                    Kind::Unavailable,
                    format!(
                        "the server on {} gave no identity: {}",
                        home.prepared().socket().display(),
                        unanswered.describe()
                    ),
                )
            })?;
        if identity.web.is_none() {
            return Err(Refusal::Failure(FailureNoUi::NoUi {
                message: server::NO_WEB_APP.to_owned(),
            }));
        }
    }
    Ok(Value::Object(link(&home).await?))
}

/// A refusal of a command that needs a running server: no server, or one it cannot reach, is `unavailable`.
fn find_refusal_kind(error: &background::LifeError) -> Kind {
    match error {
        background::LifeError::Refused(_) | background::LifeError::Io(_) => Kind::Internal,
        _ => Kind::Unavailable,
    }
}

/// A one-time link to the web app, from the server itself over its socket, so that the code only ever reaches a
/// listener of this home's server; opened when there is a desktop.
async fn link(home: &Home) -> Result<Map<String, Value>, CallFailure> {
    let open = has_desktop();
    let issued = issue(home, open)
        .await
        .map_err(|message| refused(Kind::Unavailable, message))?;
    let mut answer = Map::new();
    answer.insert("url".into(), json!(issued.url));
    answer.insert("link".into(), json!(issued.link));
    let opened = match issued.file {
        None => false,
        Some(file) => match open_in_browser(&file.display().to_string()).await {
            Ok(Launch::Opened) => true,
            Ok(Launch::Requested) => {
                answer.insert("launch".into(), json!("requested"));
                false
            }
            Ok(Launch::Failed(status)) => {
                let ended = match status.code() {
                    Some(code) => format!("exited with code {code}"),
                    None => format!("ended: {status}"),
                };
                answer.insert(
                    "warning".into(),
                    json!(format!(
                        "the browser opener {OPENER} {ended}; open the link yourself"
                    )),
                );
                false
            }
            Err(error) => {
                answer.insert(
                    "warning".into(),
                    json!(format!(
                        "the browser did not open ({error}); open the link yourself"
                    )),
                );
                false
            }
        },
    };
    answer.insert("opened".into(), json!(opened));
    Ok(answer)
}

/// Whether a browser can open here: a graphical session on Linux, and always on macOS.
pub(crate) fn has_desktop() -> bool {
    if cfg!(target_os = "macos") {
        return true;
    }
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

#[cfg(unix)]
async fn issue(home: &Home, open: bool) -> Result<quadratique_server::pairing::Issued, String> {
    match server::pair_over_socket(home.prepared(), open).await {
        Ok(server::Asked::Answered(issued)) => Ok(issued),
        Ok(server::Asked::Refused(reason)) => Err(reason),
        Err(unanswered) => Err(format!(
            "the server on {} gave no link: {}",
            home.prepared().socket().display(),
            unanswered.describe()
        )),
    }
}

/// Pairing goes through the socket, which Windows does not have yet (QUA-61).
#[cfg(not(unix))]
async fn issue(_home: &Home, _open: bool) -> Result<quadratique_server::pairing::Issued, String> {
    Err(
        "pairing the web app needs the server's socket, which Windows does not have yet (QUA-61)"
            .to_owned(),
    )
}

enum ServerCommand {
    Status,
    Stop,
    SignOut,
}

async fn server_command(command: ServerCommand) -> Result<Value, CallFailure> {
    let home = match home() {
        Ok(home) => home,
        Err(background::LifeError::Unreachable { reason }) => {
            return match command {
                ServerCommand::Status => {
                    let database = Paths::from_env().map(|paths| paths.database).ok();
                    Ok(json!({ "reachable": false, "reason": reason, "database": database }))
                }
                ServerCommand::Stop => Err(refused(
                    Kind::Unavailable,
                    background::LifeError::UnreachableToStop { reason }.to_string(),
                )),
                ServerCommand::SignOut => Err(refused(
                    Kind::Unavailable,
                    background::LifeError::Unreachable { reason }.to_string(),
                )),
            };
        }
        Err(error) => return Err(refused(Kind::Internal, error.to_string())),
    };
    match command {
        ServerCommand::Status => status(&home)
            .await
            .map_err(|error| refused(Kind::Unavailable, error.to_string())),
        ServerCommand::Stop => stop(&home)
            .await
            .map_err(|error| refused(Kind::Unavailable, error.to_string())),
        ServerCommand::SignOut => sign_out(&home).await,
    }
}

fn located(home: &Home, mut value: Value) -> Value {
    value["log"] = json!(home.log());
    value
}

/// One answer for each state of the record's table (§2), from the same observation that `find`, `start` and `stop` act
/// on.
#[cfg(unix)]
async fn status(home: &Home) -> Result<Value, background::LifeError> {
    use background::Observed;

    let database = home.prepared().database();
    let value = match background::observe(home).await? {
        Observed::Serving { identity, .. } => answered_over_socket(&identity),
        Observed::OtherDatabase(identity) => json!({
            "otherDatabase": identity.database,
            "pid": identity.pid,
            "database": database,
        }),
        Observed::Newer(identity) => json!({
            "newer": true,
            "control": identity.control,
            "pid": identity.pid,
            "generation": identity.generation,
            "reason": format!(
                "the server of this home speaks control version {}, which this build does not know: upgrade this command line",
                identity.control.unwrap_or_default()
            ),
            "database": database,
        }),
        Observed::Malformed(why) => json!({
            "malformed": true,
            "reason": format!("the server's identity on {} is not valid: {why}", home.prepared().socket().display()),
            "database": database,
        }),
        Observed::Stalled => json!({
            "stalled": true,
            "reason": format!(
                "the server on {} accepted a connection and gave no full answer within {:?}",
                home.prepared().socket().display(),
                server::PROBE_LIMIT
            ),
            "database": database,
        }),
        Observed::Unreachable(reason) => json!({
            "reachable": false,
            "reason": reason,
            "database": database,
        }),
        Observed::Starting { reason } => {
            let mut value = json!({ "running": false, "starting": true, "database": database });
            if let Some(reason) = reason {
                value["reason"] = json!(reason);
            }
            value
        }
        Observed::Free => json!({
            "running": false,
            "database": database,
            "start": "quadratique server start",
        }),
    };
    Ok(located(home, value))
}

/// No command reaches a server on Windows yet (QUA-61).
#[cfg(not(unix))]
async fn status(_home: &Home) -> Result<Value, background::LifeError> {
    Err(background::LifeError::Unsupported)
}

#[cfg(unix)]
fn answered_over_socket(identity: &server::Identity) -> Value {
    let same = background::of_this_build(identity);
    let mut value = json!({
        "running": true,
        "sameInterface": same,
        "pid": identity.pid,
        "database": identity.database,
        "generation": identity.generation,
        "control": identity.control,
        "started": identity.started,
    });
    if !same {
        value["interface"] = json!(identity.interface);
    }
    described(&mut value, identity);
    value
}

async fn stop(home: &Home) -> Result<Value, background::LifeError> {
    let value = match background::stop(home).await? {
        Stopped::Ended { pid, generation } => {
            json!({ "stopped": true, "pid": pid, "generation": generation })
        }
        Stopped::NotRunning => json!({ "stopped": false }),
        Stopped::Closing { pid, generation } => {
            json!({ "stopped": false, "stopping": true, "pid": pid, "generation": generation })
        }
    };
    Ok(located(home, value))
}

/// A new token for the web app: every browser is signed out, and `quadratique server pair` lets one in again.
async fn sign_out(home: &Home) -> Result<Value, CallFailure> {
    background::find(home)
        .await
        .map_err(|error| refused(find_refusal_kind(&error), error.to_string()))?;
    #[cfg(unix)]
    {
        match server::sign_out_over_socket(home.prepared()).await {
            Ok(server::Asked::Answered(signed_out)) => {
                Ok(located(home, json!({ "signedOut": signed_out.signed_out })))
            }
            Ok(server::Asked::Refused(reason)) => Err(refused(Kind::Unavailable, reason)),
            Err(unanswered) => Err(refused(
                Kind::Unavailable,
                format!(
                    "the server on {} did not sign out: {}",
                    home.prepared().socket().display(),
                    unanswered.describe()
                ),
            )),
        }
    }
    #[cfg(not(unix))]
    Err(refused(
        Kind::Unavailable,
        "signing out needs the server's socket, which Windows does not have yet (QUA-61)",
    ))
}

const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};
const OPENER_LIMIT: Duration = Duration::from_secs(5);

pub(crate) enum Launch {
    Opened,
    Failed(ExitStatus),
    Requested,
}

pub(crate) async fn open_in_browser(url: &str) -> std::io::Result<Launch> {
    let mut opener = tokio::process::Command::new(OPENER)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    match tokio::time::timeout(OPENER_LIMIT, opener.wait()).await {
        Ok(status) => {
            let status = status?;
            Ok(if status.success() {
                Launch::Opened
            } else {
                Launch::Failed(status)
            })
        }
        Err(_) => Ok(Launch::Requested),
    }
}

async fn rebind(input: ProjectRebindInput) -> Result<Value, Refusal<RebindFailure>> {
    let (client, target, caller) = crate::remote_with_target()
        .await
        .map_err(|error| Refusal::Call(error.for_a_command(&crate::route::McpTool::Absent)))?;
    let remote = input.remote.or_else(|| caller.working_copy.remote.clone());
    let bind_repository = match (&target, &caller.working_copy.repository) {
        (caller::Target::Remote(_), _) => {
            if remote.is_none() {
                return Err(Refusal::Call(refused(
                    Kind::InvalidInput,
                    "Could not detect a git remote here. Pass --remote <url> to rebind a hosted project.",
                )));
            }
            false
        }
        (caller::Target::Local(_), Some(_)) => true,
        (caller::Target::Local(_), None) => remote.is_none(),
    };
    let mut payload = Map::new();
    payload.insert("project".into(), json!(input.project));
    payload.insert("bindRepository".into(), json!(bind_repository));
    payload.insert("preserveBoundSince".into(), json!(true));
    if let Some(remote) = remote {
        payload.insert("remote".into(), json!(remote));
    }
    if let Some(reason) = input.reason {
        payload.insert("reason".into(), json!(reason));
    }
    match client
        .invoke("project.update", &Value::Object(payload))
        .await
    {
        acid_cat_core::Outcome::Value(value) => {
            if let caller::Target::Remote(ws) = target
                && let Err(msg) = login::refresh_remote_cache(&caller, &ws).await
            {
                eprintln!(
                    "warning: rebound project, but failed to refresh cached workspace remotes for {}: {msg}",
                    ws.url
                );
            }
            Ok(value)
        }
        acid_cat_core::Outcome::Failure(failure) => {
            let typed = serde_json::from_value::<RebindFailure>(failure)
                .map_err(|error| refused(Kind::Internal, error.to_string()))?;
            Err(Refusal::Failure(typed))
        }
        acid_cat_core::Outcome::CallFailure(failure) => Err(Refusal::Call(failure)),
    }
}

/// `quadratique mcp` starts with no server: its tools say how to start one. What the agent cannot fix by calling again
/// stops the MCP server at its start, with the reason, which the harness shows.
async fn mcp_command() -> Result<(), CallFailure> {
    let caller = caller::detect(Binding::Mcp)
        .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?;
    if config::resolve_workspace(caller.working_copy.remote.as_deref())
        .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?
        .is_some()
    {
        return mcp::serve(mcp::Upstream::new(None, caller))
            .await
            .map_err(|problems| refused(Kind::Internal, problems.join("; ")));
    }
    let home = home().map_err(|error| refused(home_refusal_kind(&error), error.to_string()))?;
    if let Err(error @ background::LifeError::Unreachable { .. }) = background::find(&home).await {
        return Err(refused(Kind::Unavailable, error.to_string()));
    }
    mcp::serve(mcp::Upstream::new(Some(home), caller))
        .await
        .map_err(|problems| refused(Kind::Internal, problems.join("; ")))
}
