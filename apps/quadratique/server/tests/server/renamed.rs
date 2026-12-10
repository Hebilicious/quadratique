//! History written before 0.2 names the finish `issue.close`.

use serde_json::Value;

fn operations(history: &Value) -> Vec<&str> {
    history["items"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|change| change["operation"].as_str().expect("an operation"))
        .collect()
}

mod in_process {
    use std::sync::Arc;

    use acid_cat_core::{Outcome, Session};
    use quadratique_server::app::{Context, application};
    use quadratique_server::domain::{Caller, WorkingCopy};
    use quadratique_server::store::{Author, Call, IssueFields, Store, StoreError};
    use serde_json::{Value, json};
    use tokio_util::sync::CancellationToken;

    use super::operations;
    use crate::support::within;

    const HUMAN: &str = r#"{"kind":"human","name":"sam"}"#;

    async fn invoke(session: &Session<Context>, id: &str, input: Value) -> Value {
        match within(id, session.invoke(id, input, &CancellationToken::new())).await {
            Outcome::Value(value) => value,
            other => panic!("{id} did not answer a value: {other:?}"),
        }
    }

    /// What a build before 0.2 wrote when the human closed an issue: the operation `issue.close`.
    async fn closed_by_an_older_build(store: &Store, issue: &str) {
        let call = Call::new(Author::new(HUMAN).expect("an author"), "issue.close");
        let issue = issue.to_owned();
        store
            .write(call, move |tx| {
                tx.set_status(&issue, "merged")?;
                tx.update_fields(
                    &issue,
                    &IssueFields {
                        evidence: Some(Some("checked by hand".into())),
                        ..IssueFields::default()
                    },
                )?;
                Ok::<_, StoreError>(())
            })
            .await
            .expect("the older build's commit");
    }

    #[tokio::test]
    async fn history_query_reads_a_finish_written_before_the_rename_beside_one_written_after() {
        let home = crate::support::private_home();
        let store = Store::open(home.path().join("workspace.sqlite")).expect("the store opens");
        let human = Caller {
            actor: serde_json::from_str(HUMAN).expect("an actor"),
            working_copy: WorkingCopy::default(),
        };
        let session = Session::open(
            &application().expect("the application"),
            "socket",
            Arc::new(quadratique_server::app::context(store.clone(), human)),
        );
        invoke(
            &session,
            "project.create",
            json!({ "key": "DEM", "name": "Demo" }),
        )
        .await;
        for title in ["Before the rename", "After the rename"] {
            invoke(
                &session,
                "issue.create",
                json!({ "project": "DEM", "title": title, "acceptance": "It is done." }),
            )
            .await;
        }

        closed_by_an_older_build(&store, "DEM-1").await;
        invoke(
            &session,
            "issue.finish",
            json!({ "issue": "DEM-2", "evidence": "checked by hand" }),
        )
        .await;

        let history = invoke(&session, "history.query", json!({ "project": "DEM" })).await;
        assert_eq!(
            operations(&history)[..2],
            ["issue.finish", "issue.close"],
            "{history}"
        );
        let items = history["items"].as_array().expect("a list");
        for (change, issue) in items[..2].iter().zip(["DEM-2", "DEM-1"]) {
            assert_eq!(change["issue"], issue, "{history}");
            assert!(
                change["fields"]
                    .as_array()
                    .expect("the changed fields")
                    .iter()
                    .any(|field| field["field"] == "status" && field["after"] == "\"merged\""),
                "{history}"
            );
        }
        for issue in ["DEM-1", "DEM-2"] {
            let shown = invoke(&session, "issue.get", json!({ "issue": issue })).await;
            assert_eq!(shown["issue"]["status"], "merged", "{shown}");
            assert_eq!(shown["issue"]["evidence"], "checked by hand", "{shown}");
        }
    }
}
