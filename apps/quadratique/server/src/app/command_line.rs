//! The capabilities that the `quadratique` command line runs in its own process. The server's catalog declares them,
//! so that every build has one catalog, but no target that the server serves has them: each call that reaches the
//! server anyway is refused.

use std::sync::Arc;

use acid_cat_core::{
    Availability, CallFailure, Kind, OccurrenceStream, Outcome, Provider, SubscribeOptions,
};
use futures::FutureExt;
use futures::future::BoxFuture;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

pub(super) fn provider() -> Arc<dyn Provider> {
    Arc::new(OnlyInTheCommandLine)
}

struct OnlyInTheCommandLine;

fn refusal(id: &str) -> CallFailure {
    CallFailure::new(
        Kind::UnknownCapability,
        format!("{id} runs only in the quadratique command line"),
    )
}

impl Provider for OnlyInTheCommandLine {
    fn capabilities<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<(String, Availability)>, CallFailure>> {
        std::future::ready(Ok(Vec::new())).boxed()
    }

    fn invoke<'a>(
        &'a self,
        id: &'a str,
        _input: Value,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        std::future::ready(Outcome::CallFailure(refusal(id))).boxed()
    }

    fn subscribe<'a>(
        &'a self,
        id: &'a str,
        _input: Value,
        _options: SubscribeOptions,
    ) -> BoxFuture<'a, Result<OccurrenceStream, CallFailure>> {
        std::future::ready(Err(refusal(id))).boxed()
    }
}
