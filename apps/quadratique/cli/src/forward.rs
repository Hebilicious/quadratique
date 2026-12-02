//! The server, as the provider of every capability and event that the command line forwards. It finds or starts the
//! server on the first call that reaches it, so a command that the command line runs itself, or `--help`, never
//! starts one.

use std::sync::Arc;

use acid_cat_core::http::HttpClient;
use acid_cat_core::{
    Availability, CallFailure, OccurrenceStream, Outcome, Provider, SubscribeOptions,
};
use futures::FutureExt;
use futures::future::BoxFuture;
use serde_json::Value;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use crate::route::{McpTool, McpTools};

pub fn server(tools: McpTools) -> Arc<dyn Provider> {
    Arc::new(Server {
        tools,
        client: OnceCell::new(),
    })
}

struct Server {
    tools: McpTools,
    client: OnceCell<Result<HttpClient, CallFailure>>,
}

impl Server {
    /// The client of the server, which the first call finds or starts. A refusal names the MCP tool that an agent in
    /// a sandbox calls instead.
    async fn client(&self, mcp_tool: McpTool) -> Result<&HttpClient, CallFailure> {
        self.client
            .get_or_init(
                || async move { crate::remote(mcp_tool).await.map(|client| client.http()) },
            )
            .await
            .as_ref()
            .map_err(Clone::clone)
    }
}

impl Provider for Server {
    fn capabilities<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<(String, Availability)>, CallFailure>> {
        async move { Provider::capabilities(self.client(McpTool::Absent).await?, cancel).await }
            .boxed()
    }

    fn invoke<'a>(
        &'a self,
        id: &'a str,
        input: Value,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        async move {
            match self.client(self.tools.for_call(id, &input)).await {
                Ok(client) => Provider::invoke(client, id, input, cancel).await,
                Err(failure) => Outcome::CallFailure(failure),
            }
        }
        .boxed()
    }

    fn subscribe<'a>(
        &'a self,
        id: &'a str,
        input: Value,
        options: SubscribeOptions,
    ) -> BoxFuture<'a, Result<OccurrenceStream, CallFailure>> {
        async move {
            Provider::subscribe(self.client(McpTool::Absent).await?, id, input, options).await
        }
        .boxed()
    }
}
