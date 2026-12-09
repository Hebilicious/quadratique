use std::sync::Arc;

pub use quadratique_core::app::*;

use crate::domain::Caller;
use crate::git::runtime::LocalGitRuntime;
use crate::git::watcher::Looks;

pub use crate::git::runtime::branch_checks_in;

pub fn context(store: impl Into<quadratique_core::store::Store>, caller: Caller) -> Context {
    Context::new(store, caller).with_git(Arc::new(LocalGitRuntime::without_watcher()))
}

pub fn watching(
    store: impl Into<quadratique_core::store::Store>,
    caller: Caller,
    looks: Looks,
) -> Context {
    Context::new(store, caller).with_git(Arc::new(LocalGitRuntime::watching(looks)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use acid_cat_core::{Outcome, Session, SubscribeOptions};
    use jiff::{SignedDuration, Timestamp};
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    use crate::app::{application, context};
    use crate::domain::{Caller, WorkingCopy};
    use crate::store::{Author, Call, NewIssue, Store};

    const HUMAN: &str = r#"{"kind":"human","name":"sam"}"#;
    const HANG_GUARD: Duration = Duration::from_secs(60);
    const MAX_AGE: SignedDuration = SignedDuration::from_hours(1);

    async fn create_commit(store: &Store, title: &str) -> crate::store::Commit {
        let issue = NewIssue {
            project: "DEM".into(),
            title: title.into(),
            status: "todo".into(),
            created_by: HUMAN.into(),
            ..NewIssue::default()
        };
        let call = Call::new(Author::new(HUMAN).expect("an author"), "issue.create");
        store
            .write(call, move |tx| tx.create_issue(&issue).map(|_| ()))
            .await
            .expect("the write ends")
            .commit
            .expect("commit recorded")
    }

    async fn create(store: &Store, title: &str) {
        let _ = create_commit(store, title).await;
    }

    #[tokio::test]
    async fn a_cursor_whose_commit_delta_is_missing_falls_back_with_truncated() {
        let home = tempfile::tempdir().expect("a temporary directory");
        let store = Store::open(home.path().join("workspace.sqlite")).expect("the store opens");
        let human = Caller {
            actor: serde_json::from_str(HUMAN).expect("an actor"),
            working_copy: WorkingCopy::default(),
        };
        let app = application().expect("the application");
        let session = Session::open(&app, "socket", Arc::new(context(store.clone(), human)));
        let created = session
            .invoke(
                "project.create",
                json!({ "key": "DEM", "name": "Demo" }),
                &CancellationToken::new(),
            )
            .await;
        assert!(matches!(created, Outcome::Value(_)), "{created:?}");

        let first_commit = create_commit(&store, "One").await;
        let second_commit = create_commit(&store, "Two").await;
        store
            .clear_delta_at(second_commit.seq)
            .await
            .expect("clear changed_delta");

        let mut resumed = session
            .subscribe(
                "issue.changed",
                json!({}),
                SubscribeOptions {
                    cursor: Some(first_commit.hash),
                    ..SubscribeOptions::default()
                },
            )
            .expect("the resumed subscription starts");
        create(&store, "AfterGap").await;

        let next_event = tokio::time::timeout(HANG_GUARD, resumed.next())
            .await
            .expect("an occurrence within the hang guard")
            .expect("the subscription goes on")
            .expect("an occurrence");
        assert_eq!(next_event.data["issues"][0]["issue"]["id"], "DEM-3");
        assert!(next_event.truncated, "{next_event:?}");
    }

    #[tokio::test]
    async fn a_live_occurrence_older_than_max_age_is_skipped_and_the_next_one_is_truncated() {
        let home = tempfile::tempdir().expect("a temporary directory");
        let store = Store::open(home.path().join("workspace.sqlite")).expect("the store opens");
        let human = Caller {
            actor: serde_json::from_str(HUMAN).expect("an actor"),
            working_copy: WorkingCopy::default(),
        };
        let app = application().expect("the application");
        let session = Session::open(&app, "socket", Arc::new(context(store.clone(), human)));
        let created = session
            .invoke(
                "project.create",
                json!({ "key": "DEM", "name": "Demo" }),
                &CancellationToken::new(),
            )
            .await;
        assert!(matches!(created, Outcome::Value(_)), "{created:?}");
        let mut live = session
            .subscribe(
                "issue.changed",
                json!({}),
                SubscribeOptions {
                    max_age_ms: Some(MAX_AGE.as_secs_f64() * 1000.0),
                    ..SubscribeOptions::default()
                },
            )
            .expect("the subscription starts");

        store.date_next_commit(Timestamp::now() - MAX_AGE * 2);
        create(&store, "Aged").await;
        create(&store, "Fresh").await;

        let first = tokio::time::timeout(HANG_GUARD, live.next())
            .await
            .expect("an occurrence within the hang guard")
            .expect("the subscription goes on")
            .expect("an occurrence");
        assert_eq!(first.data["issues"][0]["issue"]["title"], "Fresh");
        assert!(first.truncated, "{first:?}");
    }
}
