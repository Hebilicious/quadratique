mod agents_line;
mod background;
mod caller;
mod commands;
mod config;
mod forward;
mod init;
mod login;
mod mcp;
mod process;
mod route;
mod shipped;
mod store;
mod upgrade;

use std::sync::Arc;
use std::time::Duration;

use acid_cat_core::cli::{CliOptions, CliOutput, OutputForm, cli_main, exit};
use acid_cat_core::{CallFailure, Kind};
use quadratique_server::app::CATALOG_JSON;
use quadratique_server::catalog;
use quadratique_server::domain::Binding;
use quadratique_server::server;

#[tokio::main]
async fn main() {
    let tools = route::McpTools::of(&serde_json::from_str(CATALOG_JSON).unwrap_or_default());
    let server = forward::server(tools);
    // The command line runs its own commands, and forwards every other capability and event to the server.
    let app = commands::capabilities(catalog::application())
        .forward_rest(catalog::declarations(), move |_| server.clone())
        .build()
        .unwrap_or_else(|problems| {
            eprintln!(
                "quadratique: the command line does not conform: {}",
                problems.join("; ")
            );
            std::process::exit(exit::INTERNAL);
        });
    let options = CliOptions::new("quadratique", env!("CARGO_PKG_VERSION"))
        .output(CliOutput::new().switch(["--json"], OutputForm::Json))
        // `server start --foreground` drains its open connections after an interrupt before it ends.
        .interrupt_grace(server::DRAIN + Duration::from_secs(1));
    cli_main(app, Arc::new(()), options).await
}

/// Why the command line could not reach the server, before it becomes the message of one call.
pub(crate) enum RemoteError {
    /// The caller's process could not be detected.
    Caller(String),
    /// The home was refused.
    Home(background::LifeError),
    Config(String),
    /// No server runs, or it could not be reached.
    Server(background::LifeError),
    /// The client of the server could not be made.
    Client(String),
}

impl RemoteError {
    /// The call failure of a call that `mcp_tool` serves on MCP: a refusal of the home or the server names that tool,
    /// which an agent in a sandbox calls instead.
    pub(crate) fn for_a_command(&self, mcp_tool: &route::McpTool) -> CallFailure {
        match self {
            RemoteError::Caller(message) => CallFailure::new(Kind::InvalidInput, message.clone()),
            RemoteError::Home(error) => CallFailure::new(
                commands::home_refusal_kind(error),
                error.for_a_command(mcp_tool),
            ),
            RemoteError::Config(message) => CallFailure::new(Kind::InvalidInput, message.clone()),
            RemoteError::Server(error) => {
                CallFailure::new(Kind::Unavailable, error.for_a_command(mcp_tool))
            }
            RemoteError::Client(message) => CallFailure::new(Kind::Internal, message.clone()),
        }
    }
}

pub(crate) async fn remote_with_target() -> Result<
    (
        caller::Client,
        caller::Target,
        quadratique_server::domain::Caller,
    ),
    RemoteError,
> {
    let caller =
        caller::detect(Binding::Cli).map_err(|error| RemoteError::Caller(error.to_string()))?;
    let target = if let Some(workspace) =
        config::resolve_workspace(caller.working_copy.remote.as_deref())
            .map_err(|error| RemoteError::Config(error.to_string()))?
    {
        caller::Target::Remote(workspace)
    } else {
        let home = commands::home().map_err(RemoteError::Home)?;
        caller::Target::Local(background::find(&home).await.map_err(RemoteError::Server)?)
    };
    let caller = caller::with_machine_id(caller);
    let client = caller::client(&caller, &target).map_err(RemoteError::Client)?;
    Ok((client, target, caller))
}

pub(crate) async fn remote() -> Result<caller::Client, RemoteError> {
    remote_with_target().await.map(|(client, _, _)| client)
}
