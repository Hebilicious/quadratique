mod advance;
mod ancestry;
mod board;
mod caller;
mod catalog;
mod changed;
pub mod checks;
mod command_line;
mod cursor;
mod history;
mod human_word;
mod import;
mod instructions;
mod issues;
pub mod landings;
mod lifecycle;
mod links;
mod model;
mod notifications;
pub mod ports;
mod projects;
mod sessions;
mod tokens;
mod views;

use std::sync::Arc;

use acid_cat_core::{Application, Defect, Emitted, NoFailure, RunError, RunResult};
use futures::{Stream, StreamExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::domain::{Caller, Failure};
use crate::store::{
    AsOf, Author, Call, CommitEvent, CommitReceiver, Kind, Store, StoreError, Tx, View, Written,
};
use model::IssueSummary;

pub use board::board_loads_on_this_thread;
pub use caller::{
    ACTOR_HEADER, BRANCH_HEADER, HEAD_HEADER, MACHINE_HEADER, REMOTE_HEADER, REPOSITORY_HEADER,
    WORKTREE_HEADER, caller_of, decode_header, encode_header,
};
pub use catalog::{CATALOG_JSON, input_refusal, interface};
pub use changed::{
    ChangedFilter, Payload as IssueChangedPayload, PreparedDelta, emit_changed, is_too_old,
    load_initial_deltas, prepare_changed_delta, project_changed_payload, project_filtered_changed,
};
pub use ports::{
    AdvanceGitError, AuthSessionInfo, CreateNotificationSink, CredentialCreateError,
    CredentialStore, DeployedCommitHistory, GitRuntime, GitWorkLinks, NoGit,
    NotificationSinkSummary, NotificationStore, NotificationStoreError, NotificationTestResult,
    SessionStore, Token, UpdateNotificationSink,
};
pub use views::{ChangedPayload as ViewChangedPayload, is_view_operation, project_view_changed};

type IssueReader<R> = fn(&View<'_>, &str, &Caller) -> Result<R, Refused>;

pub struct Context {
    store: Option<Store>,
    caller: Caller,
    git: Arc<dyn GitRuntime>,
    credentials: Option<Arc<dyn CredentialStore>>,
    sessions: Option<Arc<dyn SessionStore>>,
    notifications: Option<Arc<dyn NotificationStore>>,
    revoked: Option<CancellationToken>,
}

impl Context {
    pub fn new(store: impl Into<Store>, caller: Caller) -> Context {
        Context {
            store: Some(store.into()),
            caller,
            git: Arc::new(NoGit),
            credentials: None,
            sessions: None,
            notifications: None,
            revoked: None,
        }
    }

    pub fn with_git(self, git: Arc<dyn GitRuntime>) -> Context {
        Context { git, ..self }
    }

    pub fn with_credentials(self, credentials: Arc<dyn CredentialStore>) -> Context {
        Context {
            credentials: Some(credentials),
            ..self
        }
    }

    pub fn with_sessions(self, sessions: Arc<dyn SessionStore>) -> Context {
        Context {
            sessions: Some(sessions),
            ..self
        }
    }

    pub fn with_notifications(self, notifications: Arc<dyn NotificationStore>) -> Context {
        Context {
            notifications: Some(notifications),
            ..self
        }
    }

    pub fn with_revocation(self, revoked: CancellationToken) -> Context {
        Context {
            revoked: Some(revoked),
            ..self
        }
    }

    pub fn git(&self) -> &dyn GitRuntime {
        &*self.git
    }

    fn credentials(&self) -> Result<&dyn CredentialStore, Refused> {
        self.credentials.as_deref().ok_or_else(|| {
            Refused::defect("this route has no credentials: only the command line manages tokens")
        })
    }

    fn sessions(&self) -> Result<&dyn SessionStore, Refused> {
        self.sessions.as_deref().ok_or_else(|| {
            Refused::defect("this route has no sessions: only hosted sessions can be managed")
        })
    }

    fn notifications(&self) -> Result<&dyn NotificationStore, Refused> {
        self.notifications.as_deref().ok_or_else(|| {
            Refused::defect(
                "this route has no notifications: only hosted workspaces manage notification sinks",
            )
        })
    }

    pub(crate) fn revocation(&self) -> Option<&CancellationToken> {
        self.revoked.as_ref()
    }

    fn store(&self) -> Result<&Store, Refused> {
        self.store.as_ref().ok_or_else(|| {
            Refused::defect("this process has no store: its command line calls the server")
        })
    }

    fn call(&self, operation: &str, reason: Option<String>) -> Result<Call, Refused> {
        let record = serde_json::to_string(&self.caller.actor).map_err(Refused::defect)?;
        let mut call = Call::new(Author::new(&record)?, operation);
        call.reason = reason;
        call.branch = self.caller.working_copy.branch.clone();
        call.worktree = self.caller.working_copy.worktree.clone();
        Ok(call)
    }

    async fn write<T, F>(
        &self,
        operation: &str,
        reason: Option<String>,
        work: F,
    ) -> Result<Written<T>, Refused>
    where
        T: Send + 'static,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, Refused> + Send + 'static,
    {
        self.store()?
            .write(self.call(operation, reason)?, work)
            .await
    }

    async fn read<T, F>(&self, as_of: AsOf, work: F) -> Result<T, Refused>
    where
        T: Send + 'static,
        F: for<'c> FnOnce(&View<'c>) -> Result<T, Refused> + Send + 'static,
    {
        self.store()?.read(as_of, work).await
    }

    async fn write_issue<T, F>(
        &self,
        operation: &str,
        reason: Option<String>,
        work: F,
    ) -> Result<(T, IssueSummary), Refused>
    where
        T: Send + 'static,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<(T, String), Refused> + Send + 'static,
    {
        self.write_then_read(operation, reason, work, board::summary)
            .await
    }

    async fn write_then_read<T, R, F>(
        &self,
        operation: &str,
        reason: Option<String>,
        work: F,
        answer: IssueReader<R>,
    ) -> Result<(T, R), Refused>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<(T, String), Refused> + Send + 'static,
    {
        let caller = self.caller.clone();
        let written = self
            .write(operation, reason, move |tx| {
                let (value, id) = work(tx)?;
                tx.flush_revisions()?;
                let seen = answer(tx, &id, &caller)?;
                Ok((value, seen))
            })
            .await?;
        Ok(written.value)
    }
}

pub fn application() -> Result<Arc<Application<Context>>, Vec<String>> {
    let default_workflow = catalog::default_workflow().map_err(|problem| vec![problem])?;
    crate::catalog::application()
        .capability(instructions::instructions())
        .capability(projects::list())
        .capability(projects::create(default_workflow))
        .capability(projects::rename())
        .capability(projects::update())
        .capability(issues::ready())
        .capability(issues::list())
        .capability(issues::get())
        .capability(issues::create())
        .capability(issues::update())
        .capability(lifecycle::claim())
        .capability(lifecycle::release())
        .capability(lifecycle::finish_one())
        .capability(lifecycle::finish_several())
        .capability(links::link())
        .capability(import::import())
        .capability(advance::advance())
        .capability(history::query())
        .capability(tokens::create())
        .capability(tokens::list())
        .capability(tokens::revoke())
        .capability(sessions::list())
        .capability(sessions::revoke())
        .capability(notifications::list())
        .capability(notifications::create())
        .capability(notifications::update())
        .capability(notifications::delete())
        .capability(notifications::test())
        .capability(views::list())
        .capability(views::save())
        .capability(views::rename())
        .capability(views::delete())
        .event(changed::event())
        .event(views::event())
        // The command line runs the rest itself.
        .forward_rest(crate::catalog::declarations(), |_| command_line::provider())
        .build()
}

/// `text` cut to its first `most` characters.
pub(crate) fn at_most(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((cut, _)) => text[..cut].to_owned(),
        None => text.to_owned(),
    }
}

#[derive(Debug)]
pub enum Refused {
    Failure(Value),
    Store(StoreError),
    Defect(String),
}

impl Refused {
    fn tagged(tag: &str) -> Refused {
        Refused::Failure(json!({ "_tag": tag }))
    }

    fn not_found(kind: Kind, id: &str) -> Refused {
        Refused::Failure(json!({ "_tag": "NotFound", "kind": kind.to_string(), "id": id }))
    }

    fn defect(error: impl std::fmt::Display) -> Refused {
        Refused::Defect(error.to_string())
    }
}

impl From<StoreError> for Refused {
    fn from(error: StoreError) -> Refused {
        match error {
            StoreError::NotFound { kind, id } => Refused::not_found(kind, &id),
            StoreError::UnknownCommit(commit) => {
                Refused::Failure(json!({ "_tag": "UnknownCommit", "commit": commit }))
            }
            StoreError::BadCursor => Refused::tagged("BadCursor"),
            StoreError::RepositoryBound(project) => {
                Refused::Failure(json!({ "_tag": "RepositoryBound", "project": project }))
            }
            StoreError::KeyReserved(project) => {
                Refused::Failure(json!({ "_tag": "KeyReserved", "project": project }))
            }
            other => Refused::Store(other),
        }
    }
}

impl From<Failure> for Refused {
    fn from(failure: Failure) -> Refused {
        match serde_json::to_value(failure) {
            Ok(value) => Refused::Failure(value),
            Err(error) => Refused::defect(error),
        }
    }
}

/// The same JSON value as another type: a domain type as the type that the catalog generates for
/// it, or the other way.
fn retyped<T: DeserializeOwned>(value: impl Serialize) -> Result<T, serde_json::Error> {
    serde_json::from_value(serde_json::to_value(value)?)
}

/// The outcome of a capability's work, as the value and the failure types that the catalog
/// generates for the capability.
fn finish<T: Serialize, O: DeserializeOwned, F: DeserializeOwned>(
    outcome: Result<T, Refused>,
) -> RunResult<O, F> {
    ended(outcome, |failure| F::deserialize(failure).ok())
}

/// The outcome of the work of a capability that the catalog gives no failures.
fn finish_without_failures<T: Serialize, O: DeserializeOwned>(
    outcome: Result<T, Refused>,
) -> RunResult<O, NoFailure> {
    ended(outcome, |_| None)
}

fn ended<T: Serialize, O: DeserializeOwned, F>(
    outcome: Result<T, Refused>,
    declared: impl FnOnce(&Value) -> Option<F>,
) -> RunResult<O, F> {
    match outcome {
        Ok(value) => Ok(retyped(value)?),
        Err(Refused::Failure(failure)) => Err(match declared(&failure) {
            Some(failure) => RunError::Failure(failure),
            None => RunError::Defect(Defect::new(format!(
                "the failure {failure} is not in the failures of the capability"
            ))),
        }),
        Err(Refused::Store(error)) => Err(RunError::Defect(Defect::from(error))),
        Err(Refused::Defect(message)) => Err(RunError::Defect(Defect::new(message))),
    }
}

pub(super) async fn next_commit_or_revoked(
    commits: &mut CommitReceiver,
    revoked: Option<&CancellationToken>,
) -> Option<CommitEvent> {
    match revoked {
        Some(token) => {
            if token.is_cancelled() {
                return None;
            }
            let next = commits.next();
            let cancelled = token.cancelled();
            futures::pin_mut!(next, cancelled);
            match futures::future::select(next, cancelled).await {
                futures::future::Either::Left((item, _)) => item,
                futures::future::Either::Right(((), _)) => None,
            }
        }
        None => commits.next().await,
    }
}

/// The occurrences of an event, with each payload as the type that the catalog generates for it.
fn emitted<P: Serialize, G: DeserializeOwned>(
    occurrences: impl Stream<Item = Result<Emitted<P>, Defect>>,
) -> impl Stream<Item = Result<Emitted<G>, Defect>> {
    occurrences.map(|occurrence| {
        let occurrence = occurrence?;
        Ok(Emitted {
            data: retyped(occurrence.data)?,
            event_id: occurrence.event_id,
            timestamp: occurrence.timestamp,
            cursor: occurrence.cursor,
            truncated: occurrence.truncated,
        })
    })
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;

    use acid_cat_core::{Outcome, Session};
    use futures::future::BoxFuture;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    use super::{Context, CredentialCreateError, CredentialStore, Token, application, interface};
    use crate::domain::{Caller, WorkingCopy};
    use crate::store::{
        AsOf, Call, Commit, CommitReceiver, ReadWork, Store, StoreDriver, StoreError, WriteWork,
    };

    pub(super) struct StubDriver;

    impl StoreDriver for StubDriver {
        fn write_erased<'a>(
            &'a self,
            _call: Call,
            _work: WriteWork,
        ) -> Pin<Box<dyn Future<Output = Result<Option<Commit>, StoreError>> + Send + 'a>> {
            Box::pin(std::future::ready(Err(StoreError::Closed)))
        }

        fn read_erased<'a>(
            &'a self,
            _as_of: AsOf,
            _work: ReadWork,
        ) -> Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>> {
            Box::pin(std::future::ready(Err(StoreError::Closed)))
        }

        fn subscribe(&self) -> CommitReceiver {
            Box::pin(futures::stream::empty())
        }

        fn subscribe_at(&self) -> (i64, CommitReceiver) {
            (0, Box::pin(futures::stream::empty()))
        }
    }

    struct StubCredentials;

    impl CredentialStore for StubCredentials {
        fn create<'a>(
            &'a self,
            _label: &'a str,
            _file: &'a str,
        ) -> BoxFuture<'a, Result<Token, CredentialCreateError>> {
            Box::pin(std::future::ready(Err(CredentialCreateError::LabelTaken)))
        }

        fn list(&self) -> BoxFuture<'_, Result<Vec<Token>, String>> {
            Box::pin(std::future::ready(Ok(vec![Token {
                label: "ci".into(),
                created: "2026-01-01T00:00:00Z".into(),
            }])))
        }

        fn revoke<'a>(&'a self, _label: &'a str) -> BoxFuture<'a, Result<bool, String>> {
            Box::pin(std::future::ready(Ok(false)))
        }
    }

    #[test]
    fn project_create_refuses_a_remote_together_with_no_remote() {
        let app = application().expect("core application builds cleanly");
        let caller = Caller {
            actor: crate::domain::Actor::human(Some("sam")),
            working_copy: WorkingCopy::default(),
        };
        let context = Context::new(Store::from_driver(Arc::new(StubDriver)), caller);
        let session = Session::open(&app, "socket", Arc::new(context));
        let outcome = futures::executor::block_on(session.invoke(
            "project.create",
            json!({ "key": "BIZ", "name": "Business", "remote": "https://github.com/Org/Repo", "noRemote": true }),
            &CancellationToken::new(),
        ));
        match outcome {
            Outcome::CallFailure(failure) => {
                assert_eq!(
                    failure.kind,
                    acid_cat_core::Kind::InvalidInput,
                    "{failure:?}"
                );
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[test]
    fn application_builds_and_invokes_without_tokio() {
        let _ = interface();
        let app = application().expect("core application builds cleanly");
        let caller = Caller {
            actor: crate::domain::Actor::without_header(),
            working_copy: WorkingCopy::default(),
        };
        let store = Store::from_driver(Arc::new(StubDriver));
        let context = Context::new(store, caller).with_credentials(Arc::new(StubCredentials));
        let session = Session::open(&app, "socket", Arc::new(context));
        let outcome = futures::executor::block_on(session.invoke(
            "token.list",
            json!({}),
            &CancellationToken::new(),
        ));
        match outcome {
            Outcome::Value(value) => assert_eq!(value["items"][0]["label"], "ci"),
            other => panic!("unexpected outcome: {other:?}"),
        }
    }
}
