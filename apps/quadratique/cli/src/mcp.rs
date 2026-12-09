use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};

use acid_cat_core::mcp::{McpStdioOptions, serve_stdio};
use acid_cat_core::{
    Application, Availability, CallFailure, Defect, Kind, OccurrenceStream, Outcome, Provider,
    RunError, RunResult, SubscribeOptions,
};
use futures::FutureExt;
use futures::future::BoxFuture;
use quadratique_server::catalog;
use quadratique_server::domain::{Binding, Caller};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::background::{self, Home};
use crate::{caller, commands};

const TARGET: &str = "mcp";

pub struct Upstream {
    home: Home,
    session: Session,
    reported: Mutex<HashSet<String>>,
}

/// Where the session acts: the folder it started in, until a claim that names a worktree is taken; then that
/// worktree, until another such claim is taken. Such claims take turns from sending to settling, so they settle in the
/// order they were sent; other calls act as the current caller without waiting for a turn.
struct Session {
    caller: Mutex<Caller>,
    turn: tokio::sync::Mutex<()>,
}

enum Claim {
    Taken,
    Refused,
}

impl Session {
    fn new(caller: Caller) -> Session {
        Session {
            caller: Mutex::new(caller),
            turn: tokio::sync::Mutex::new(()),
        }
    }

    fn caller(&self) -> Caller {
        self.caller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The caller of a call. For the calls where the branch decides whether an issue can be
    /// started, its branch is the one its worktree has now: the worktree may have switched
    /// branch since the session started.
    fn caller_for(&self, id: &str) -> Caller {
        let mut caller = self.caller();
        if matches!(id, "issue.ready" | "issue.claim")
            && let Some(worktree) = &caller.working_copy.worktree
        {
            caller.working_copy.branch = caller::branch_in(std::path::Path::new(worktree));
        }
        caller
    }

    async fn claim_from<Sent>(
        &self,
        from: Caller,
        send: impl FnOnce(Caller) -> Sent,
    ) -> Sent::Output
    where
        Sent: Future<Output = RunResult<Value, Value>>,
    {
        let _turn = self.turn.lock().await;
        let answer = send(from.clone()).await;
        let claim = if answer.is_ok() {
            Claim::Taken
        } else {
            Claim::Refused
        };
        self.settle(from, claim);
        answer
    }

    fn settle(&self, from: Caller, claim: Claim) {
        match claim {
            Claim::Taken => {
                *self
                    .caller
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = from;
            }
            Claim::Refused => {}
        }
    }
}

impl Upstream {
    pub fn new(home: Home, caller: Caller) -> Upstream {
        Upstream {
            home,
            session: Session::new(caller),
            reported: Mutex::new(HashSet::new()),
        }
    }

    async fn invoke(&self, id: &str, input: &Value) -> RunResult<Value, Value> {
        match (id, input.get("worktree").and_then(Value::as_str)) {
            ("issue.claim", Some(named)) => {
                let (from, worktree) = caller::claim_from(Binding::Mcp, named)
                    .map_err(|error| Defect::new(error.to_string()))?;
                let mut input = input.clone();
                input["worktree"] = json!(worktree);
                self.session
                    .claim_from(
                        from,
                        |from| async move { self.send(&from, id, &input).await },
                    )
                    .await
            }
            _ => self.send(&self.session.caller_for(id), id, input).await,
        }
    }

    async fn send(&self, caller: &Caller, id: &str, input: &Value) -> RunResult<Value, Value> {
        let client = self
            .client(caller)
            .await
            .map_err(Unreached::into_run_error)?;
        let outcome = client
            .invoke_or_lost(id, input)
            .await
            .map_err(|lost| Defect::new(lost.for_a_tool()))?;
        match outcome {
            Outcome::Value(value) => Ok(value),
            Outcome::Failure(failure) => Err(RunError::Failure(failure)),
            Outcome::CallFailure(failure) => Err(RunError::Defect(Defect::new(format!(
                "the server answered {}: {}",
                failure.kind.as_str(),
                failure.message
            )))),
        }
    }

    /// The client of the server that runs. With none, the agent is told to call `server.start`.
    async fn client(&self, caller: &Caller) -> Result<caller::Client, Unreached> {
        let endpoint = background::find(&self.home)
            .await
            .map_err(|error| match error {
                background::LifeError::NoServer => Unreached::NoServer,
                error => Unreached::Defect(Defect::new(error.to_string())),
            })?;
        caller::client(caller, &endpoint).map_err(|error| Unreached::Defect(Defect::new(error)))
    }

    fn unreached(&self, unreached: Unreached) -> CallFailure {
        match unreached {
            Unreached::NoServer => no_server(),
            Unreached::Defect(defect) => self.defect(&defect),
        }
    }

    /// AcidCat passes the outcome of a forwarded call through as it is, so a problem of the forwarder is answered here
    /// as AcidCat answers a defect: the agent gets `internal` and `The capability failed.`, and the harness's log on
    /// standard error gets each reason once.
    fn defect(&self, defect: &Defect) -> CallFailure {
        let reason = defect.to_string();
        let first = self
            .reported
            .lock()
            .map(|mut reported| reported.insert(reason.clone()))
            .unwrap_or(true);
        if first {
            eprintln!("quadratique mcp: {reason}");
        }
        CallFailure::new(Kind::Internal, "The capability failed.")
    }

    fn outcome(&self, result: RunResult<Value, Value>) -> Outcome {
        match result {
            Ok(value) => Outcome::Value(value),
            Err(RunError::Failure(failure)) => Outcome::Failure(failure),
            Err(RunError::CallFailure(failure)) => Outcome::CallFailure(failure),
            Err(RunError::Defect(defect)) => Outcome::CallFailure(self.defect(&defect)),
        }
    }
}

/// Why a tool could not reach the server.
enum Unreached {
    /// No server runs: the agent starts one with the tool `server.start`.
    NoServer,
    Defect(Defect),
}

impl Unreached {
    fn into_run_error(self) -> RunError<Value> {
        match self {
            Unreached::NoServer => RunError::CallFailure(no_server()),
            Unreached::Defect(defect) => RunError::Defect(defect),
        }
    }
}

fn no_server() -> CallFailure {
    CallFailure::new(Kind::Unavailable, background::NO_SERVER_FOR_A_TOOL)
}

/// The server, as the provider of each tool: every call acts as the session's caller.
impl Provider for Upstream {
    fn capabilities<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<(String, Availability)>, CallFailure>> {
        async move {
            match self.client(&self.session.caller()).await {
                Ok(client) => Provider::capabilities(&client.http(), cancel).await,
                Err(unreached) => Err(self.unreached(unreached)),
            }
        }
        .boxed()
    }

    fn invoke<'a>(
        &'a self,
        id: &'a str,
        input: Value,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        async move { self.outcome(Upstream::invoke(self, id, &input).await) }.boxed()
    }

    fn subscribe<'a>(
        &'a self,
        id: &'a str,
        input: Value,
        options: SubscribeOptions,
    ) -> BoxFuture<'a, Result<OccurrenceStream, CallFailure>> {
        async move {
            match self.client(&self.session.caller()).await {
                Ok(client) => Provider::subscribe(&client.http(), id, input, options).await,
                Err(unreached) => Err(self.unreached(unreached)),
            }
        }
        .boxed()
    }
}

pub async fn serve(upstream: Upstream) -> Result<(), Vec<String>> {
    let app = application(Arc::new(upstream))?;
    let options = McpStdioOptions {
        // The tools list no output schema, and each answer comes as its JSON text only.
        text_only: true,
        target: TARGET.into(),
        ..McpStdioOptions::new("quadratique", env!("CARGO_PKG_VERSION"))
    };
    serve_stdio(app, Arc::new(()), options).await;
    Ok(())
}

/// The catalog's application: `server.start` runs in this process, and every other capability and event is forwarded
/// to `upstream`. The MCP server serves the target `mcp` of it.
fn application(upstream: Arc<dyn Provider>) -> Result<Arc<Application<()>>, Vec<String>> {
    catalog::application()
        .capability(catalog::server_start().run(|input, _| async move {
            if input.foreground.unwrap_or_default() {
                return acid_cat_core::fail_call(CallFailure::new(
                    Kind::InvalidInput,
                    "foreground is for a terminal or a supervisor, never for an agent: call server.start without it",
                ));
            }
            commands::answered_or_failed(commands::start(input, CancellationToken::new()).await)
        }))
        .forward_rest(catalog::declarations(), move |_| upstream.clone())
        .build()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use quadratique_server::domain::{Actor, ActorKind, Caller, WorkingCopy};
    use serde_json::json;
    use tokio::sync::oneshot;

    use super::Session;

    fn caller_in(worktree: &str) -> Caller {
        Caller {
            actor: Actor {
                kind: ActorKind::Agent,
                name: format!("agent@{worktree}"),
                principal: None,
                role: None,
                harness: None,
                host: None,
                host_thread: None,
                parent: None,
                model: None,
                session: None,
            },
            working_copy: WorkingCopy {
                repository: Some("/demo/.git".into()),
                worktree: Some(worktree.into()),
                branch: Some(worktree.into()),
                ..WorkingCopy::default()
            },
        }
    }

    fn git(directory: &std::path::Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .current_dir(directory)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdout(std::process::Stdio::null())
            .status()
            .expect("git runs");
        assert!(status.success(), "git {args:?}");
    }

    #[test]
    fn ready_and_claim_act_from_the_branch_the_worktree_has_at_the_call() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let worktree = folder.path();
        git(worktree, &["init", "--quiet", "--initial-branch=parse"]);
        git(
            worktree,
            &["commit", "--quiet", "--allow-empty", "--message", "init"],
        );
        let session = Session::new(caller_in(&worktree.display().to_string()));

        git(worktree, &["switch", "--quiet", "--create", "docs"]);
        let branch = |id: &str| session.caller_for(id).working_copy.branch;
        assert_eq!(branch("issue.ready").as_deref(), Some("docs"));
        assert_eq!(branch("issue.claim").as_deref(), Some("docs"));
        git(worktree, &["switch", "--quiet", "--detach"]);
        assert_eq!(branch("issue.ready"), None);
        assert_eq!(
            branch("issue.list").as_deref(),
            Some(worktree.display().to_string().as_str()),
            "other calls keep the branch read at the start"
        );
    }

    async fn let_every_ready_task_run() {
        for _ in 0..32 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_claim_sent_while_an_earlier_one_awaits_its_reply_settles_after_it_and_wins() {
        let session = Arc::new(Session::new(caller_in("/main")));
        let (reply_to_a, a_replied) = oneshot::channel::<()>();
        let (a_sent, a_was_sent) = oneshot::channel::<()>();
        let first = tokio::spawn({
            let session = Arc::clone(&session);
            async move {
                session
                    .claim_from(caller_in("/one"), |_| async move {
                        let _ = a_sent.send(());
                        let _ = a_replied.await;
                        Ok(json!({}))
                    })
                    .await
            }
        });
        a_was_sent.await.expect("claim A is sent");
        let second = tokio::spawn({
            let session = Arc::clone(&session);
            async move {
                session
                    .claim_from(caller_in("/two"), |_| async { Ok(json!({})) })
                    .await
            }
        });
        let_every_ready_task_run().await;
        assert_eq!(
            session.caller(),
            caller_in("/main"),
            "a call during claim A acts from where the session was"
        );

        reply_to_a
            .send(())
            .expect("claim A still waits for its reply");
        first
            .await
            .expect("claim A ends")
            .expect("claim A is taken");
        second
            .await
            .expect("claim B ends")
            .expect("claim B is taken");

        assert_eq!(session.caller(), caller_in("/two"));
    }

    #[test]
    fn the_tools_are_the_catalog_of_the_mcp_target_that_the_server_serves_but_for_their_outputs() {
        let nowhere = crate::forward::server(crate::route::McpTools::of(&json!({})));
        let forwarded = super::application(nowhere).expect("the forwarding application builds");
        let served = quadratique_server::app::application().expect("the server's application");
        let (forwarded, served) = (
            forwarded.target_catalog(super::TARGET),
            served.target_catalog(super::TARGET),
        );
        let without_outputs = |view: &serde_json::Value| {
            let mut capabilities = view["capabilities"].clone();
            for capability in capabilities
                .as_object_mut()
                .expect("capabilities")
                .values_mut()
            {
                capability
                    .as_object_mut()
                    .expect("a capability")
                    .remove("output");
            }
            capabilities
        };
        assert!(!without_outputs(&served).as_object().unwrap().is_empty());
        assert_eq!(without_outputs(&forwarded), without_outputs(&served));
        assert_eq!(forwarded["targets"], served["targets"]);
        let types = forwarded["$defs"].as_object().expect("the view has types");
        for (name, schema) in types {
            assert_eq!(schema, &served["$defs"][name], "{name}");
        }
    }
}
