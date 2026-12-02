use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use acid_cat_core::cli::exit;
use acid_cat_core::{App, CallFailure, Kind, RunError};
use quadratique_server::app::declared::{
    command, command_with_output, command_without_input, command_without_input_or_output,
};
use quadratique_server::domain::Binding;
use quadratique_server::server::{self, Paths, ServerError};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::background::{self, Home, Stopped};
use crate::{caller, mcp};

/// The command line's own capabilities, which it runs in its process: the catalog describes each one.
pub fn capabilities(app: App<()>) -> App<()> {
    app.capability(
        command::<(), ServeInput>("server.run")
            .finish_after_cancel()
            .run(|input, call| {
                let cancel = call.cancel_token().clone();
                async move { ended(serve(input, cancel).await) }
            }),
    )
    .capability(
        command_without_input::<(), Value>("server.status")
            .run(|(), _| async { ended(server_command(ServerCommand::Status).await) }),
    )
    .capability(
        command_without_input::<(), Value>("server.stop")
            .run(|(), _| async { ended(server_command(ServerCommand::Stop).await) }),
    )
    .capability(
        command_without_input::<(), Value>("server.strict.on")
            .run(|(), _| async { ended(server_command(ServerCommand::Strict(true)).await) }),
    )
    .capability(
        command_without_input::<(), Value>("server.strict.off")
            .run(|(), _| async { ended(server_command(ServerCommand::Strict(false)).await) }),
    )
    .capability(
        command_without_input::<(), Value>("server.sign-out")
            .run(|(), _| async { ended(server_command(ServerCommand::SignOut).await) }),
    )
    .capability(
        command_with_output::<(), UiInput, Value>("server.ui")
            .run(|input, _| async move { ended(ui(input.open).await) }),
    )
    .capability(
        command_with_output::<(), crate::init::Request, Value>("workspace.init")
            .run(|request, _| async move { ended(crate::init::init(request).await) }),
    )
    .capability(
        command_with_output::<(), InitTextInput, String>("workspace.init-text")
            .run(|input, _| async move { ended(crate::init::text(&input.file)) }),
    )
    .capability(
        command_with_output::<(), crate::upgrade::Request, Value>("program.upgrade")
            .run(|request, _| async move { ended(crate::upgrade::upgrade(request).await) }),
    )
    .capability(
        command_without_input_or_output::<()>("mcp.serve")
            .run(|(), _| async { ended(mcp_command().await) }),
    )
}

/// The input of `server.run`.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct ServeInput {
    port: Option<u16>,
    #[serde(default)]
    take_over: bool,
}

/// The input of `server.ui`.
#[derive(Deserialize)]
struct UiInput {
    #[serde(default)]
    open: bool,
}

/// The input of `workspace.init-text`.
#[derive(Deserialize)]
struct InitTextInput {
    file: String,
}

/// A command ends with its value, or with the call failure that refuses it.
fn ended<T>(answer: Result<T, CallFailure>) -> Result<T, RunError<Value>> {
    answer.map_err(RunError::CallFailure)
}

pub fn refused(kind: Kind, message: impl Into<String>) -> CallFailure {
    CallFailure::new(kind, message)
}

pub fn report_to(stderr: &mut dyn FnMut(&str), kind: Kind, message: impl Into<String>) -> i32 {
    stderr(&CallFailure::new(kind, message).to_json().to_string());
    match kind {
        Kind::UnknownCapability => exit::UNKNOWN_CAPABILITY,
        Kind::InvalidInput => exit::INVALID_INPUT,
        Kind::Unavailable => exit::UNAVAILABLE,
        Kind::Internal => exit::INTERNAL,
        Kind::Cancelled => exit::CANCELLED,
    }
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

/// The server runs until SIGTERM, a stop request, or an interrupt, which cancels the call.
async fn serve(input: ServeInput, cancel: CancellationToken) -> Result<(), CallFailure> {
    let listen = match input.port {
        None => server::Listen::Home,
        Some(port) => server::Listen::On(std::net::SocketAddr::from((
            std::net::Ipv4Addr::LOCALHOST,
            port,
        ))),
    };
    let take_over = input.take_over;
    // Nothing is created in the data folder for a server that cannot serve here.
    if cfg!(not(unix)) {
        return Err(refused(
            Kind::Unavailable,
            ServerError::Unsupported.to_string(),
        ));
    }
    let home = home().map_err(|error| refused(Kind::Internal, error.to_string()))?;
    eprintln!(
        "quadratique serve: pid {}, database {}",
        std::process::id(),
        home.prepared().database().display()
    );
    let started = match std::env::var(background::STARTED_VARIABLE) {
        Ok(value) if value == background::ON_DEMAND => server::Started::OnDemand,
        _ => server::Started::Serve,
    };
    // Every start holds `start.lock` until its server is ready. A server started on demand runs while the command
    // that spawned it holds the lock for it.
    let reserved = match (take_over, started) {
        (true, _) => background::take_over(&home).await.map(Some),
        (false, server::Started::Serve) => background::reserve_start(&home).await.map(Some),
        (false, server::Started::OnDemand) => Ok(None),
    };
    let taken = reserved.map_err(|error| refused(Kind::Unavailable, error.to_string()))?;
    // The start gets what is left of the deadline of the command that reserved it, so a take-over keeps one deadline.
    let left = taken
        .as_ref()
        .map_or(server::START_LIMIT, background::StartLockHeld::left);
    match server::start_by_within(home.prepared(), listen, started, left).await {
        Ok(server) => {
            drop(taken);
            server::until_stopped(server, cancel.cancelled()).await;
            Ok(())
        }
        Err(error @ ServerError::Owned(_)) => Err(refused(Kind::Unavailable, error.to_string())),
        Err(error) => Err(refused(Kind::Internal, error.to_string())),
    }
}

enum ServerCommand {
    Status,
    Stop,
    Strict(bool),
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
                _ => Err(refused(
                    Kind::Unavailable,
                    background::LifeError::Unreachable { reason }.to_string(),
                )),
            };
        }
        Err(error) => return Err(refused(Kind::Internal, error.to_string())),
    };
    let answer = match command {
        ServerCommand::Status => status(&home).await,
        ServerCommand::Stop => stop(&home).await,
        ServerCommand::Strict(on) => set_strict(&home, on).await,
        ServerCommand::SignOut => {
            return sign_out(&home)
                .await
                .map_err(|message| refused(Kind::Unavailable, message));
        }
    };
    answer.map_err(|error| refused(Kind::Unavailable, error.to_string()))
}

/// `addressKept` comes from the running server when one answered; with none, it says what the next start does.
fn located(home: &Home, mut value: Value) -> Value {
    if value.get("addressKept").is_none() {
        value["addressKept"] = json!(!server::strict(home.prepared()));
    }
    value["log"] = json!(home.log());
    value
}

/// One answer for each state of the record's table (§2), from the same observation that `ensure`, `stop` and
/// `serve --take-over` act on.
#[cfg(unix)]
async fn status(home: &Home) -> Result<Value, background::LifeError> {
    use background::Observed;

    let database = home.prepared().database();
    let value = match background::observe(home).await? {
        Observed::Serving { identity, .. } => answered_over_socket(home, &identity),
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
        Observed::Unreachable(reason) => unreachable(home, reason),
        Observed::Starting { reason } => {
            let mut value = json!({ "running": false, "starting": true, "database": database });
            if let Some(reason) = reason {
                value["reason"] = json!(reason);
            }
            value
        }
        Observed::Free => json!({ "running": false, "database": database }),
    };
    Ok(located(home, value))
}

/// No command reaches a server on Windows yet (QUA-61).
#[cfg(not(unix))]
async fn status(_home: &Home) -> Result<Value, background::LifeError> {
    Err(background::LifeError::Unsupported)
}

#[cfg(unix)]
fn answered_over_socket(home: &Home, identity: &server::Identity) -> Value {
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
    if let Some(kept) = kept_by(home, identity) {
        value["addressKept"] = json!(kept);
    }
    if let Some(web) = &identity.web {
        value["web"] = json!(web);
    }
    value
}

#[cfg(unix)]
fn unreachable(home: &Home, reason: String) -> Value {
    json!({
        "reachable": false,
        "reason": reason,
        "database": home.prepared().database(),
    })
}

/// The setting applies from the next start of the server: neither turning it on nor off starts or changes one.
async fn set_strict(home: &Home, on: bool) -> Result<Value, background::LifeError> {
    server::set_strict(home.prepared(), on)
        .map_err(|error| home.unusable(error, background::Attempt::Start))?;
    Ok(located(
        home,
        json!({ "strict": on, "from": "the next start of the server" }),
    ))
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

async fn ui(open: bool) -> Result<Value, CallFailure> {
    let home = home().map_err(|error| refused(home_refusal_kind(&error), error.to_string()))?;
    let paired = pair(&home, open)
        .await
        .map_err(|message| refused(Kind::Unavailable, message))?;
    let kept = address_kept(&home).await;
    let url = paired.url.clone();
    let answer = match (open, paired.file) {
        (false, _) | (true, None) => {
            json!({ "url": url, "link": paired.link, "opened": false, "addressKept": kept })
        }
        (true, Some(file)) => match open_in_browser(&file.display().to_string()).await {
            Ok(Launch::Opened) => json!({ "url": url, "opened": true, "addressKept": kept }),
            Ok(Launch::Requested) => {
                json!({ "url": url, "opened": false, "launch": "requested", "addressKept": kept })
            }
            Ok(Launch::Failed(status)) => {
                let ended = match status.code() {
                    Some(code) => format!("exited with code {code}"),
                    None => format!("ended: {status}"),
                };
                return Err(refused(
                    Kind::Unavailable,
                    format!(
                        "the browser opener {OPENER} {ended}; run `quadratique ui` for a link to open yourself"
                    ),
                ));
            }
            Err(error) => {
                return Err(refused(
                    Kind::Unavailable,
                    format!(
                        "the browser did not open ({error}); run `quadratique ui` for a link to open yourself"
                    ),
                ));
            }
        },
    };
    Ok(answer)
}

/// A one-time link to the web app, from the server itself over its socket, so that the code only ever reaches a
/// listener of this home's server.
#[cfg(unix)]
async fn pair(home: &Home, open: bool) -> Result<quadratique_server::pairing::Issued, String> {
    background::ensure(home)
        .await
        .map_err(|error| error.to_string())?;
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
async fn pair(home: &Home, _open: bool) -> Result<quadratique_server::pairing::Issued, String> {
    background::ensure(home)
        .await
        .map_err(|error| error.to_string())?;
    Err(
        "pairing the web app needs the server's socket, which Windows does not have yet (QUA-61)"
            .to_owned(),
    )
}

/// A new token for the web app: every browser is signed out, and `quadratique ui` pairs it again.
async fn sign_out(home: &Home) -> Result<Value, String> {
    background::ensure(home)
        .await
        .map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        match server::sign_out_over_socket(home.prepared()).await {
            Ok(server::Asked::Answered(signed_out)) => Ok(located(
                home,
                json!({ "signedOut": signed_out.signed_out, "lasting": signed_out.lasting }),
            )),
            Ok(server::Asked::Refused(reason)) => Err(reason),
            Err(unanswered) => Err(format!(
                "the server on {} did not sign out: {}",
                home.prepared().socket().display(),
                unanswered.describe()
            )),
        }
    }
    #[cfg(not(unix))]
    Err(
        "signing out needs the server's socket, which Windows does not have yet (QUA-61)"
            .to_owned(),
    )
}

/// Whether the next start of the server asks for the address of the server that runs now ([`server::address_kept`]);
/// with no answer from a server that says, what the next start does.
async fn address_kept(home: &Home) -> bool {
    #[cfg(unix)]
    if let Ok(identity) = server::identity_over_socket(home.prepared()).await
        && let Some(kept) = kept_by(home, &identity)
    {
        return kept;
    }
    !server::strict(home.prepared())
}

/// What the running server said when its web app began to listen, checked against the home as it is now; nothing
/// from a server whose web app does not listen.
#[cfg(unix)]
fn kept_by(home: &Home, identity: &server::Identity) -> Option<bool> {
    let said = identity.address_kept?;
    let port = identity.web_address()?.port();
    Some(server::address_kept(home.prepared(), said, port))
}

const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};
const OPENER_LIMIT: Duration = Duration::from_secs(5);

enum Launch {
    Opened,
    Failed(ExitStatus),
    Requested,
}

async fn open_in_browser(url: &str) -> std::io::Result<Launch> {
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

async fn mcp_command() -> Result<(), CallFailure> {
    let caller = caller::detect(Binding::Mcp)
        .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?;
    let home = home().map_err(|error| refused(home_refusal_kind(&error), error.to_string()))?;
    // AcidCat shows an agent only that a tool failed: what the agent cannot fix by calling again stops the MCP server
    // at its start, with the reason, which the harness shows.
    if let Err(error @ background::LifeError::Unreachable { .. }) = background::ensure(&home).await
    {
        return Err(refused(Kind::Unavailable, error.to_string()));
    }
    mcp::serve(mcp::Upstream::new(home, caller))
        .await
        .map_err(|problems| refused(Kind::Internal, problems.join("; ")))
}
