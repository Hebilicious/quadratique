//! The server, as the provider of every capability and event that the command line forwards. It finds the server on
//! the first call that reaches it, and never starts one: with no server, each call fails `unavailable` and names
//! `quadratique server start`.

use std::sync::Arc;

use acid_cat_core::{
    Availability, CallFailure, OccurrenceStream, Outcome, Provider, ProviderCall, SubscribeOptions,
    lazy_provider_with,
};
use futures::FutureExt;
use futures::future::BoxFuture;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::RemoteError;
use crate::caller::Target;
use crate::config::RemoteWorkspace;
use crate::route::{McpTool, McpTools};

struct RemoteCacheProvider {
    inner: Arc<dyn Provider>,
    caller: quadratique_server::domain::Caller,
    workspace: RemoteWorkspace,
}

impl Provider for RemoteCacheProvider {
    fn capabilities<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<(String, Availability)>, CallFailure>> {
        self.inner.capabilities(cancel)
    }

    fn invoke<'a>(
        &'a self,
        id: &'a str,
        input: Value,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        let should_refresh = matches!(id, "project.create" | "project.update");
        async move {
            let outcome = self.inner.invoke(id, input, cancel).await;
            if should_refresh
                && matches!(outcome, Outcome::Value(_))
                && let Err(msg) =
                    crate::login::refresh_remote_cache(&self.caller, &self.workspace).await
            {
                eprintln!(
                    "warning: failed to refresh cached remotes for {}: {msg}",
                    self.workspace.url
                );
            }
            outcome
        }
        .boxed()
    }

    fn subscribe<'a>(
        &'a self,
        id: &'a str,
        input: Value,
        options: SubscribeOptions,
    ) -> BoxFuture<'a, Result<OccurrenceStream, CallFailure>> {
        self.inner.subscribe(id, input, options)
    }
}

/// When the server cannot be reached, each call's refusal names the MCP tool that an agent in a sandbox calls instead.
pub fn server(tools: McpTools) -> Arc<dyn Provider> {
    lazy_provider_with(
        || async {
            let (client, target, caller) = crate::remote_with_target().await?;
            let inner: Arc<dyn Provider> = Arc::new(client.http());
            Ok(match target {
                Target::Local(_) => inner,
                Target::Remote(workspace) => Arc::new(RemoteCacheProvider {
                    inner,
                    caller,
                    workspace,
                }),
            })
        },
        move |error: &RemoteError, call| {
            let tool = match call {
                ProviderCall::Invoke { id, input } => tools.for_call(id, input),
                ProviderCall::Capabilities
                | ProviderCall::Subscribe { .. }
                | ProviderCall::State { .. }
                | ProviderCall::Observe => McpTool::Absent,
            };
            error.for_a_command(&tool)
        },
    )
}
