//! The server, as the provider of every capability and event that the command line forwards. It finds the server on
//! the first call that reaches it, and never starts one: with no server, each call fails `unavailable` and names
//! `quadratique server start`.

use std::sync::Arc;

use acid_cat_core::{Provider, ProviderCall, lazy_provider_with};

use crate::RemoteError;
use crate::route::{McpTool, McpTools};

/// When the server cannot be reached, each call's refusal names the MCP tool that an agent in a sandbox calls instead.
pub fn server(tools: McpTools) -> Arc<dyn Provider> {
    lazy_provider_with(
        || async {
            crate::remote()
                .await
                .map(|client| Arc::new(client.http()) as Arc<dyn Provider>)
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
