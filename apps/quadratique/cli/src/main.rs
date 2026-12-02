mod agents_line;
mod background;
mod caller;
mod commands;
mod forward;
mod init;
mod mcp;
mod process;
mod route;
mod shipped;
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
        // `serve` drains its open connections after an interrupt before it ends.
        .interrupt_grace(server::DRAIN + Duration::from_secs(1));
    cli_main(app, Arc::new(()), options).await
}

pub(crate) async fn remote(mcp_tool: route::McpTool) -> Result<caller::Client, CallFailure> {
    let caller = caller::detect(Binding::Cli)
        .map_err(|error| CallFailure::new(Kind::InvalidInput, error.to_string()))?;
    let home = commands::home().map_err(|error| {
        CallFailure::new(
            commands::home_refusal_kind(&error),
            error.for_a_command(&mcp_tool),
        )
    })?;
    let endpoint = background::ensure(&home)
        .await
        .map_err(|error| CallFailure::new(Kind::Unavailable, error.for_a_command(&mcp_tool)))?;
    caller::client(&caller, &endpoint).map_err(|message| CallFailure::new(Kind::Internal, message))
}
