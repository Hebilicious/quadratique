mod agents_line;
mod background;
mod caller;
mod commands;
mod init;
mod mcp;
mod process;
mod route;
mod shipped;
mod upgrade;

use std::sync::Arc;
use std::time::Duration;

use acid_cat_core::cli::{CliOptions, CliOutput, OutputForm, exit, run_cli_process};
use acid_cat_core::{Application, CallFailure, Kind, Provider};
use quadratique_server::app::CATALOG_JSON;
use quadratique_server::app::declared::{app, declarations, runs_in_the_command_line};
use quadratique_server::domain::Binding;
use quadratique_server::server;

/// The target that the command line serves.
const CLI_TARGET: &str = "cli";

fn main() {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("quadratique: no async runtime: {error}");
            std::process::exit(exit::INTERNAL);
        }
    };
    let code = runtime.block_on(run(std::env::args().skip(1).collect()));
    drop(runtime);
    std::process::exit(code);
}

async fn run(args: Vec<String>) -> i32 {
    let catalog = serde_json::from_str(CATALOG_JSON).unwrap_or_default();
    let words = route::Words::of(&catalog, CLI_TARGET);
    if let Some(message) = words.human_words_on_several(&args) {
        eprintln!("{message}");
        return exit::INVALID_INPUT;
    }
    let server: Arc<dyn Provider> = if words.call_the_server(&args) {
        match remote(words.mcp_tool(&args)).await {
            Ok(client) => Arc::new(client.http()),
            Err(failure) => return fail(failure),
        }
    } else {
        route::not_called()
    };
    let app = match application(server) {
        Ok(app) => app,
        Err(problems) => return fail(CallFailure::new(Kind::Internal, problems.join("; "))),
    };
    let options = CliOptions::new("quadratique", env!("CARGO_PKG_VERSION"))
        .output(CliOutput::new().switch(["--json"], OutputForm::Json))
        // `serve` drains its open connections after an interrupt before it ends.
        .interrupt_grace(server::DRAIN + Duration::from_secs(1));
    let renamed = words.renamed(&args);
    let code = run_cli_process(app, Arc::new(()), options, args).await;
    // After an answer or a refusal, which both go to standard output; any other failure keeps standard error as its
    // one JSON line.
    if renamed && matches!(code, exit::VALUE | exit::FAILURE) {
        eprintln!("{}", route::RENAMED_POINTER);
    }
    code
}

/// The command line runs its own commands, and forwards every other capability and event to the server.
fn application(server: Arc<dyn Provider>) -> Result<Arc<Application<()>>, Vec<String>> {
    commands::capabilities(app())
        .forward_rest(
            declarations(|id| !runs_in_the_command_line(id)),
            move |_| server.clone(),
        )
        .build()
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

fn fail(failure: CallFailure) -> i32 {
    commands::report_to(
        &mut |line| eprintln!("{line}"),
        failure.kind,
        failure.message,
    )
}
