use serde_json::{Value, json};

use crate::support::{Running, start};

fn finding(key: &str, title: &str) -> Value {
    json!({
        "key": key,
        "title": title,
        "description": format!("{title}, as the checker reports it."),
    })
}

fn with(mut finding: Value, members: Value) -> Value {
    for (name, value) in members.as_object().expect("members") {
        finding[name] = value.clone();
    }
    finding
}

fn fact(id: &str) -> Value {
    json!({ "kind": "fact", "id": id })
}

async fn import(board: &Running, findings: Vec<Value>) -> Value {
    board
        .ok(
            &board.human(),
            "issue.import",
            json!({ "source": "linter", "issues": findings }),
        )
        .await
}

async fn import_partial(board: &Running, findings: Vec<Value>) -> Value {
    board
        .ok(
            &board.human(),
            "issue.import",
            json!({ "source": "linter", "issues": findings, "complete": false }),
        )
        .await
}

fn ids(answer: &Value, group: &str) -> Vec<String> {
    answer[group]["issues"]
        .as_array()
        .unwrap_or_else(|| panic!("no {group} in {answer}"))
        .iter()
        .map(|id| id.as_str().expect("an id").to_owned())
        .collect()
}

async fn issue_of(board: &Running, key: &str) -> Value {
    let listed = board
        .ok(
            &board.human(),
            "issue.list",
            json!({ "source": "linter", "limit": 200 }),
        )
        .await;
    for item in listed["items"].as_array().expect("issues") {
        let issue = board.get(item["id"].as_str().expect("an id")).await;
        if issue["source"]["key"] == key {
            return issue;
        }
    }
    panic!("no issue has the key {key}: {listed}");
}

async fn last_commit(board: &Running) -> Value {
    board
        .ok(&board.human(), "history.query", json!({ "limit": 1 }))
        .await["items"][0]["commit"]
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_new_finding_becomes_an_issue_with_its_source_and_links() {
    let board = start().await;
    board.project("DEM").await;

    let answer = import(
        &board,
        vec![with(
            finding("L204 f:49f3eaf2628a1f35", "Move the age to the baseline"),
            json!({
                "assignee": { "kind": "human" },
                "priority": 2,
                "labels": ["cosmos"],
                "links": [fact("cosmos.universe.age"), { "kind": "file", "id": "cosmos/universe.md" }],
            }),
        )],
    )
    .await;

    assert_eq!(answer["created"]["count"], 1, "{answer}");
    let issue = board.get(&ids(&answer, "created")[0]).await;
    assert_eq!(
        issue["source"],
        json!({ "name": "linter", "key": "L204 f:49f3eaf2628a1f35" })
    );
    assert_eq!(
        issue["links"],
        json!([fact("cosmos.universe.age"), { "kind": "file", "id": "cosmos/universe.md" }])
    );
    assert_eq!(issue["title"], "Move the age to the baseline");
    assert_eq!(issue.get("acceptance"), None, "{issue}");
    assert_eq!(
        issue["description"],
        "Move the age to the baseline, as the checker reports it."
    );
    assert_eq!(issue["status"], "todo");
    assert_eq!(issue["assignee"], json!({ "kind": "human" }));
    assert_eq!(issue["priority"], 2);
    assert_eq!(issue["labels"], json!(["cosmos"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_finding_changes_only_what_it_gives() {
    let board = start().await;
    board.project("DEM").await;
    import(
        &board,
        vec![with(
            finding("K1", "First title"),
            json!({ "labels": ["law"] }),
        )],
    )
    .await;
    let worker = board.agent("worker");
    let id = issue_of(&board, "K1").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    board
        .ok(&worker, "issue.claim", json!({ "issue": id }))
        .await;
    let revision = board.get(&id).await["revision"].clone();
    board
        .ok(
            &worker,
            "issue.update",
            json!({ "issue": id, "revision": revision, "acceptance": "The law is read first.", "notes": "Started." }),
        )
        .await;
    let other = board.issue("Made by hand").await;
    board
        .ok(
            &board.human(),
            "issue.link",
            json!({ "issue": id, "kind": "related", "target": other }),
        )
        .await;
    let before = board.get(&id).await;

    let answer = import(&board, vec![finding("K1", "Second title")]).await;

    assert_eq!(ids(&answer, "updated"), [id.as_str()], "{answer}");
    let after = board.get(&id).await;
    assert_eq!(after["title"], "Second title");
    assert_eq!(
        after["description"],
        "Second title, as the checker reports it."
    );
    for kept in [
        "status",
        "claim",
        "acceptance",
        "notes",
        "relations",
        "labels",
        "evidence",
    ] {
        assert_eq!(after[kept], before[kept], "{kept} changed");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_complete_run_finishes_the_issue_of_a_gone_finding_and_a_partial_run_does_not() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("K1", "Stays"), finding("K2", "Goes")]).await;
    let gone = issue_of(&board, "K2").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    board
        .ok(
            &board.agent("worker"),
            "issue.claim",
            json!({ "issue": gone }),
        )
        .await;

    let partial = import_partial(&board, vec![finding("K1", "Stays")]).await;

    assert_eq!(partial["finished"]["count"], 0, "{partial}");
    assert_eq!(board.get(&gone).await["status"], "in-progress");

    let complete = import(&board, vec![finding("K1", "Stays")]).await;

    assert_eq!(ids(&complete, "finished"), [gone.as_str()], "{complete}");
    let finished = board.get(&gone).await;
    assert_eq!(finished["status"], "done");
    assert!(finished.get("claim").is_none(), "{finished}");
    let evidence = finished["evidence"].as_str().expect("evidence");
    assert!(
        evidence.contains("complete import of linter") && evidence.contains("sam"),
        "{evidence}"
    );
    assert_eq!(issue_of(&board, "K1").await["status"], "todo");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finding_that_comes_back_reopens_its_finished_issue() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("K1", "Comes back")]).await;
    import(&board, vec![]).await;
    let id = issue_of(&board, "K1").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(board.get(&id).await["status"], "done");

    let answer = import(&board, vec![finding("K1", "Comes back")]).await;

    assert_eq!(ids(&answer, "reopened"), [id.as_str()], "{answer}");
    assert_eq!(board.get(&id).await["status"], "todo");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_canceled_issue_stays_canceled_whatever_the_run_reports() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("K1", "Overruled")]).await;
    let id = issue_of(&board, "K1").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let revision = board.get(&id).await["revision"].clone();
    board
        .ok(
            &board.human(),
            "issue.update",
            json!({ "issue": id, "revision": revision, "status": "canceled" }),
        )
        .await;

    let reported = import(&board, vec![finding("K1", "Overruled, retitled")]).await;
    let gone = import(&board, vec![]).await;

    assert_eq!(ids(&reported, "left"), [id.as_str()], "{reported}");
    assert_eq!(gone["finished"]["count"], 0, "{gone}");
    let issue = board.get(&id).await;
    assert_eq!(issue["status"], "canceled");
    assert_eq!(issue["title"], "Overruled");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_run_imported_twice_writes_no_second_commit() {
    let board = start().await;
    board.project("DEM").await;
    let run = vec![
        with(
            finding("D1", "Decide"),
            json!({ "relations": [relation("blocks", "K1")], "links": [fact("a")], "labels": ["law"] }),
        ),
        with(finding("K1", "Work"), json!({ "links": [fact("a")] })),
    ];
    import(&board, run.clone()).await;
    let commit = last_commit(&board).await;

    let again = import(&board, run).await;

    assert_eq!(last_commit(&board).await, commit);
    assert_eq!(again["left"]["count"], 2, "{again}");
    for group in ["created", "updated", "reopened", "finished"] {
        assert_eq!(again[group]["count"], 0, "{group}: {again}");
    }
}

fn relation(kind: &str, key: &str) -> Value {
    json!({ "kind": kind, "key": key })
}

#[tokio::test(flavor = "multi_thread")]
async fn an_issue_blocks_the_keys_it_names_until_an_import_names_them_no_longer() {
    let board = start().await;
    board.project("DEM").await;
    let blocking = with(
        finding("D1", "Decide the age"),
        json!({ "assignee": { "kind": "human" }, "relations": [relation("blocks", "K1")] }),
    );
    let blocked = finding("K1", "Reword the age");
    let beside = finding("K2", "Reword the season");
    import(
        &board,
        vec![blocking.clone(), blocked.clone(), beside.clone()],
    )
    .await;
    let blocker = issue_of(&board, "D1").await["id"].clone();
    let worker = board.agent("worker");

    assert_eq!(issue_of(&board, "K1").await["blockedBy"], json!([blocker]));
    assert_eq!(issue_of(&board, "K2").await["ready"], true);

    let silent = finding("D1", "Decide the age");
    import(&board, vec![silent, blocked.clone(), beside.clone()]).await;
    assert_eq!(
        issue_of(&board, "K1").await["blockedBy"],
        json!([blocker]),
        "an issue that leaves out relations keeps them"
    );

    let none = with(finding("D1", "Decide the age"), json!({ "relations": [] }));
    import(&board, vec![none, blocked.clone(), beside.clone()]).await;
    let freed = issue_of(&board, "K1").await;
    assert_eq!(freed["blockedBy"], json!([]), "{freed}");
    assert_eq!(freed["relations"], json!([]), "{freed}");

    import(&board, vec![blocking, blocked.clone(), beside.clone()]).await;
    assert_eq!(issue_of(&board, "K1").await["blockedBy"], json!([blocker]));

    import(&board, vec![blocked, beside]).await;
    assert_eq!(
        board.ready_ids(&worker, 50).await.len(),
        2,
        "both issues are ready once the blocker is finished"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn related_and_duplicate_relations_are_made_and_change_no_readiness() {
    let board = start().await;
    board.project("DEM").await;

    let answer = import(
        &board,
        vec![
            with(
                finding("K1", "One"),
                json!({ "relations": [relation("related", "K2"), relation("duplicate", "K3")] }),
            ),
            finding("K2", "Two"),
            finding("K3", "Three"),
        ],
    )
    .await;

    assert_eq!(answer["created"]["count"], 3, "{answer}");
    let one = issue_of(&board, "K1").await;
    let kinds: Vec<&str> = one["relations"]
        .as_array()
        .expect("relations")
        .iter()
        .map(|relation| relation["kind"].as_str().expect("a kind"))
        .collect();
    assert_eq!(kinds, ["duplicate", "related"], "{one}");
    assert_eq!(one["ready"], true, "{one}");
    assert_eq!(issue_of(&board, "K2").await["ready"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relation_may_name_a_key_that_an_earlier_import_brought() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("K1", "Work")]).await;

    let answer = import_partial(
        &board,
        vec![with(
            finding("D1", "Decide"),
            json!({ "relations": [relation("blocks", "K1")] }),
        )],
    )
    .await;

    assert_eq!(answer["created"]["count"], 1, "{answer}");
    let blocker = issue_of(&board, "D1").await["id"].clone();
    assert_eq!(issue_of(&board, "K1").await["blockedBy"], json!([blocker]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_relation_of_an_issue_that_changes_nothing_else_counts_it_as_updated() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("D1", "Decide"), finding("K1", "Work")]).await;

    let answer = import(
        &board,
        vec![
            with(
                finding("D1", "Decide"),
                json!({ "relations": [relation("blocks", "K1")] }),
            ),
            finding("K1", "Work"),
        ],
    )
    .await;

    let blocker = issue_of(&board, "D1").await["id"].clone();
    assert_eq!(answer["updated"]["issues"], json!([blocker]), "{answer}");
    assert_eq!(answer["left"]["count"], 1, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relation_made_by_hand_survives_every_import() {
    let board = start().await;
    board.project("DEM").await;
    let blocking = with(
        finding("D1", "Decide"),
        json!({ "relations": [relation("blocks", "K1")] }),
    );
    let work = finding("K1", "Work");
    import(&board, vec![finding("D1", "Decide"), work.clone()]).await;
    let blocker = issue_of(&board, "D1").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let work_id = issue_of(&board, "K1").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    board
        .ok(
            &board.human(),
            "issue.link",
            json!({ "issue": blocker, "kind": "blocks", "target": work_id }),
        )
        .await;

    import(&board, vec![blocking, work.clone()]).await;
    let none = with(finding("D1", "Decide"), json!({ "relations": [] }));
    import(&board, vec![none, work.clone()]).await;
    import(&board, vec![work]).await;

    let relations = board.get(&work_id).await["relations"].clone();
    assert_eq!(relations[0]["kind"], "blocks", "{relations}");
    assert_eq!(relations[0]["issue"], blocker, "{relations}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_block_that_would_close_a_cycle_refuses_the_import_and_changes_nothing() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("D1", "Decide"), finding("K1", "Work")]).await;
    let blocker = issue_of(&board, "D1").await["id"].clone();
    let work_id = issue_of(&board, "K1").await["id"].clone();
    board
        .ok(
            &board.human(),
            "issue.link",
            json!({ "issue": work_id, "kind": "blocks", "target": blocker }),
        )
        .await;
    let before = last_commit(&board).await;

    let failure = board
        .failure(
            &board.human(),
            "issue.import",
            json!({ "source": "linter", "issues": [
                with(finding("D1", "Decided"), json!({ "relations": [relation("blocks", "K1")] })),
                finding("K1", "Work"),
            ] }),
        )
        .await;

    assert_eq!(failure["_tag"], "Cycle", "{failure}");
    assert_eq!(last_commit(&board).await, before);
    assert_eq!(issue_of(&board, "D1").await["title"], "Decide");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relation_to_an_unknown_key_or_to_itself_refuses_the_import_and_changes_nothing() {
    let board = start().await;
    board.project("DEM").await;

    for (relations, expected) in [
        (
            json!([relation("blocks", "K9")]),
            json!({ "_tag": "UnknownKey", "key": "K9" }),
        ),
        (
            json!([relation("related", "K1")]),
            json!({ "_tag": "SelfLink", "key": "K1" }),
        ),
    ] {
        let failure = board
            .failure(
                &board.human(),
                "issue.import",
                json!({ "source": "linter", "issues": [
                    with(finding("K1", "Work"), json!({ "relations": relations })),
                ] }),
            )
            .await;

        assert_eq!(failure, expected);
        let listed = board
            .ok(&board.human(), "issue.list", json!({ "source": "linter" }))
            .await;
        assert_eq!(listed["items"], json!([]), "{expected}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_findings_with_one_key_are_refused_and_change_nothing() {
    let board = start().await;
    board.project("DEM").await;

    let failure = board
        .failure(
            &board.human(),
            "issue.import",
            json!({ "source": "linter", "issues": [finding("K1", "One"), finding("K1", "Two")] }),
        )
        .await;

    assert_eq!(failure, json!({ "_tag": "DuplicateKey", "key": "K1" }));
    let listed = board
        .ok(&board.human(), "issue.list", json!({ "source": "linter" }))
        .await;
    assert_eq!(listed["items"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reopened_issue_loses_the_evidence_that_the_import_wrote_at_its_finish() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("K1", "Comes back")]).await;
    import(&board, vec![]).await;
    let id = issue_of(&board, "K1").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert!(
        board.get(&id).await["evidence"].is_string(),
        "the finish wrote evidence"
    );

    import(&board, vec![finding("K1", "Comes back")]).await;

    let reopened = board.get(&id).await;
    assert_eq!(reopened["status"], "todo");
    assert!(reopened.get("evidence").is_none(), "{reopened}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reopened_issue_keeps_evidence_that_an_agent_wrote_after_the_import_finished_it() {
    let board = start().await;
    board.project("DEM").await;
    import(&board, vec![finding("K1", "Fixed by hand")]).await;
    import(&board, vec![]).await;
    let id = issue_of(&board, "K1").await["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let human = board.human();
    let revision = board.get(&id).await["revision"].clone();
    board
        .ok(
            &human,
            "issue.update",
            json!({ "issue": id, "revision": revision, "status": "todo" }),
        )
        .await;
    let worker = board.agent("worker");
    board
        .ok(&worker, "issue.claim", json!({ "issue": id }))
        .await;
    board
        .ok(
            &worker,
            "issue.finish",
            json!({ "issue": id, "evidence": "Reworded the span; cargo test passes." }),
        )
        .await;
    let revision = board.get(&id).await["revision"].clone();
    board
        .ok(
            &human,
            "issue.update",
            json!({ "issue": id, "revision": revision, "status": "done" }),
        )
        .await;

    import(&board, vec![finding("K1", "Fixed by hand")]).await;

    let reopened = board.get(&id).await;
    assert_eq!(reopened["status"], "todo");
    assert_eq!(
        reopened["evidence"], "Reworded the span; cargo test passes.",
        "{reopened}"
    );
}

/// `blockers` issues that each block every one of `blocked` issues: `blockers * blocked` new blocks.
fn dense_run(blockers: usize, blocked: usize) -> Vec<Value> {
    let targets: Vec<Value> = (0..blocked)
        .map(|n| relation("blocks", &format!("K{n}")))
        .collect();
    let blocking = (0..blockers).map(|n| {
        with(
            finding(&format!("D{n}"), "Decide"),
            json!({ "relations": targets }),
        )
    });
    let others = (0..blocked).map(|n| finding(&format!("K{n}"), "Work"));
    blocking.chain(others).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_that_adds_more_relations_than_the_bound_is_refused_and_changes_nothing() {
    let board = start().await;
    board.project("DEM").await;

    let failure = board
        .failure(
            &board.human(),
            "issue.import",
            json!({ "source": "linter", "issues": dense_run(21, 50) }),
        )
        .await;

    assert_eq!(
        failure,
        json!({ "_tag": "TooManyRelations", "limit": 1000 })
    );
    let listed = board
        .ok(&board.human(), "issue.list", json!({ "source": "linter" }))
        .await;
    assert_eq!(listed["items"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_that_adds_exactly_the_bound_of_relations_is_imported_within_the_hang_guard() {
    let board = start().await;
    board.project("DEM").await;

    let answer = import(&board, dense_run(20, 50)).await;

    assert_eq!(answer["created"]["count"], 70, "{answer}");
}

mod in_process {
    use std::sync::Arc;

    use acid_cat_core::{Outcome, Session};
    use quadratique_server::app::{application, board_loads_on_this_thread};
    use quadratique_server::domain::{Caller, WorkingCopy};
    use quadratique_server::store::{Author, Call, Store, StoreError};
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    use super::dense_run;
    use crate::support::within;

    const HUMAN: &str = r#"{"kind":"human","name":"sam"}"#;

    async fn board_loads_on_the_writer_thread(store: &Store) -> usize {
        let call = Call::new(Author::new(HUMAN).expect("an author"), "test.count");
        store
            .write(call, |_| Ok::<_, StoreError>(board_loads_on_this_thread()))
            .await
            .expect("the count is read")
            .value
    }

    #[tokio::test]
    async fn a_run_that_adds_no_block_loads_no_board() {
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
        let cancel = CancellationToken::new();
        let created = within(
            "project.create",
            session.invoke(
                "project.create",
                json!({ "key": "DEM", "name": "Demo" }),
                &cancel,
            ),
        )
        .await;
        assert!(matches!(created, Outcome::Value(_)), "{created:?}");
        let import = |findings| {
            session.invoke(
                "issue.import",
                json!({ "project": "DEM", "source": "linter", "issues": findings }),
                &cancel,
            )
        };

        for (run, findings, loads) in [
            ("a run without relations", dense_run(0, 30), 0),
            ("a run whose blocks are new", dense_run(2, 30), 1),
            ("the same run again", dense_run(2, 30), 0),
        ] {
            let before = board_loads_on_the_writer_thread(&store).await;
            let imported = within(run, import(findings)).await;
            assert!(matches!(imported, Outcome::Value(_)), "{run}: {imported:?}");
            assert_eq!(
                board_loads_on_the_writer_thread(&store).await - before,
                loads,
                "{run}"
            );
        }
    }

    #[tokio::test]
    async fn a_run_with_hundreds_of_blocks_loads_the_board_once() {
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
        let cancel = CancellationToken::new();
        let created = within(
            "project.create",
            session.invoke(
                "project.create",
                json!({ "key": "DEM", "name": "Demo" }),
                &cancel,
            ),
        )
        .await;
        assert!(matches!(created, Outcome::Value(_)), "{created:?}");
        let before = board_loads_on_the_writer_thread(&store).await;

        let imported = within(
            "issue.import",
            session.invoke(
                "issue.import",
                json!({ "project": "DEM", "source": "linter", "issues": dense_run(10, 30) }),
                &cancel,
            ),
        )
        .await;

        assert!(matches!(imported, Outcome::Value(_)), "{imported:?}");
        assert_eq!(board_loads_on_the_writer_thread(&store).await - before, 1);
    }
}
