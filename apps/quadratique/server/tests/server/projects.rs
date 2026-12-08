use serde_json::{Value, json};

use quadratique_server::web::WEB_BASE;

use crate::support::{Running, Who, call, start};

fn default_workflow() -> Value {
    json!({
        "statuses": [
            { "key": "backlog", "name": "Backlog", "category": "backlog" },
            { "key": "todo", "name": "Todo", "category": "unstarted" },
            { "key": "in-progress", "name": "In progress", "category": "started" },
            { "key": "in-review", "name": "In review", "category": "started" },
            { "key": "merged", "name": "Merged", "category": "started" },
            { "key": "done", "name": "Done", "category": "completed" },
            { "key": "canceled", "name": "Canceled", "category": "canceled" },
        ],
        "moves": { "claim": "in-progress", "review": "in-review", "merge": "merged", "release": "todo", "checks": "done" },
    })
}

fn other_repository(board: &Running) -> Who {
    Who {
        repository: Some(board.other_repository()),
        ..board.human()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_human_changes_a_project_and_project_update_refuses_other_callers_and_bound_repositories()
 {
    let board = start().await;
    let created = board.project("DEM").await;
    assert_eq!(created["workflow"], default_workflow());
    assert_eq!(created["defaultBranch"], "main");

    let mut deployed = default_workflow();
    deployed["statuses"].as_array_mut().unwrap().insert(
        5,
        json!({ "key": "deployed", "name": "Deployed", "category": "started" }),
    );
    deployed["statuses"][3]["name"] = json!("Review");
    let updated = board
        .ok(
            &board.human(),
            "project.update",
            json!({ "project": "DEM", "workflow": deployed, "extra": { "team": "parser" }, "reason": "A deploy step." }),
        )
        .await;
    assert_eq!(updated["workflow"], deployed);
    assert_eq!(updated["extra"], json!({ "team": "parser" }));
    let listed = board.ok(&board.human(), "project.list", json!({})).await;
    assert_eq!(listed["items"][0]["workflow"], deployed);

    let failure = board
        .failure(
            &board.agent("meddler"),
            "project.update",
            json!({ "project": "DEM", "name": "Mine" }),
        )
        .await;
    assert_eq!(failure, json!({ "_tag": "HumanOnly" }));

    let failure = board
        .failure(
            &board.human(),
            "project.update",
            json!({ "project": "NOPE", "name": "Nope" }),
        )
        .await;
    assert_eq!(
        failure,
        json!({ "_tag": "NotFound", "kind": "project", "id": "NOPE" })
    );

    let web = Who {
        repository: None,
        worktree: None,
        branch: None,
        ..board.human()
    };
    let failure = board
        .failure(
            &web,
            "project.update",
            json!({ "project": "DEM", "bindRepository": true }),
        )
        .await;
    assert_eq!(failure, json!({ "_tag": "NoWorkingCopy" }));

    board
        .ok(
            &other_repository(&board),
            "project.create",
            json!({ "key": "SITE", "name": "Site" }),
        )
        .await;
    let failure = board
        .failure(
            &board.human(),
            "project.update",
            json!({ "project": "SITE", "bindRepository": true }),
        )
        .await;
    assert_eq!(
        failure,
        json!({ "_tag": "RepositoryBound", "project": "DEM" })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn project_create_refuses_a_taken_key_and_a_repository_bound_to_another_project() {
    let board = start().await;
    board.project("DEM").await;
    let failure = board
        .failure(
            &other_repository(&board),
            "project.create",
            json!({ "key": "DEM", "name": "Again" }),
        )
        .await;
    assert_eq!(failure, json!({ "_tag": "KeyReserved", "project": "DEM" }));

    let failure = board
        .failure(
            &board.human(),
            "project.create",
            json!({ "key": "TWIN", "name": "Twin" }),
        )
        .await;
    assert_eq!(
        failure,
        json!({ "_tag": "RepositoryBound", "project": "DEM" })
    );

    let listed = board.ok(&board.human(), "project.list", json!({})).await;
    assert_eq!(listed["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(listed["items"][0]["repository"], board.repository());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_whose_checks_status_is_not_after_its_merge_status_is_refused() {
    let board = start().await;
    board.project("DEM").await;
    let mut workflow = default_workflow();
    workflow["moves"]["checks"] = json!("in-review");

    let failure = board
        .failure(
            &board.human(),
            "project.update",
            json!({ "project": "DEM", "workflow": workflow }),
        )
        .await;

    assert_eq!(
        failure,
        json!({ "_tag": "InvalidMove", "move": "checks", "status": "in-review", "problem": "order" })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn project_rename_changes_ids_in_one_commit_keeps_old_key_lookups_and_enforces_human_and_claims()
 {
    let board = start().await;
    board.project("FOO").await;
    let first = board.issue("First").await;
    let _second = board
        .issue_with(json!({ "title": "Second", "acceptance": "Done", "parent": first }))
        .await;
    let third = board.issue("Third").await;
    board
        .ok(
            &board.human(),
            "issue.link",
            json!({ "issue": first, "kind": "blocks", "target": third }),
        )
        .await;
    let page = board.page(WEB_BASE).await;
    call(
        &page,
        "view.save",
        json!({ "name": "Foo view", "project": "FOO", "filter": "ready=true" }),
    )
    .await
    .expect("view.save succeeds");

    let agent_refused = board
        .failure(
            &board.agent("worker"),
            "project.rename",
            json!({ "project": "FOO", "key": "BAR" }),
        )
        .await;
    assert_eq!(agent_refused, json!({ "_tag": "HumanOnly" }));

    board
        .ok(
            &board.agent("worker"),
            "issue.claim",
            json!({ "issue": "FOO-2" }),
        )
        .await;
    let claims_refused = board
        .failure(
            &board.human(),
            "project.rename",
            json!({ "project": "FOO", "key": "BAR" }),
        )
        .await;
    assert_eq!(
        claims_refused,
        json!({ "_tag": "ClaimsHeld", "issues": ["FOO-2"] })
    );
    let noop_rename = board
        .ok(
            &board.human(),
            "project.rename",
            json!({ "project": "FOO", "key": "FOO" }),
        )
        .await;
    assert_eq!(noop_rename["key"], "FOO");
    assert_eq!(noop_rename.get("oldKeys"), None);
    board
        .ok(
            &board.agent("worker"),
            "issue.release",
            json!({ "issue": "FOO-2" }),
        )
        .await;

    let renamed = board
        .ok(
            &board.human(),
            "project.rename",
            json!({ "project": "FOO", "key": "BAR", "reason": "Rebrand" }),
        )
        .await;
    assert_eq!(renamed["key"], "BAR");
    assert_eq!(renamed["oldKeys"], json!(["FOO"]));
    assert_eq!(renamed.get("takenFrom"), None);

    let got_by_old = board
        .ok(&board.human(), "issue.get", json!({ "issue": "FOO-1" }))
        .await;
    assert_eq!(got_by_old["issue"]["id"], "BAR-1");
    assert_eq!(got_by_old["issue"]["project"], "BAR");
    assert_eq!(got_by_old["issue"]["relations"][0]["issue"], "BAR-3");

    let got_child = board
        .ok(&board.human(), "issue.get", json!({ "issue": "FOO-2" }))
        .await;
    assert_eq!(got_child["issue"]["id"], "BAR-2");
    assert_eq!(got_child["issue"]["parent"], "BAR-1");

    let views = call(&page, "view.list", json!({}))
        .await
        .expect("view.list succeeds");
    assert_eq!(views["items"][0]["project"], "BAR");

    let self_link = board
        .failure(
            &board.human(),
            "issue.link",
            json!({ "issue": "FOO-1", "kind": "related", "target": "BAR-1" }),
        )
        .await;
    assert_eq!(self_link, json!({ "_tag": "SelfLink" }));

    let history = board
        .ok(&board.human(), "history.query", json!({ "project": "FOO" }))
        .await;
    let rename_commits: Vec<_> = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["operation"] == "project.rename")
        .collect();
    assert_eq!(rename_commits.len(), 1, "{history}");
    assert_eq!(rename_commits[0]["project"], "BAR");
    assert_eq!(rename_commits[0]["reason"], "Rebrand");
    assert_eq!(
        rename_commits[0]["fields"][0],
        json!({ "field": "key", "before": "\"FOO\"", "after": "\"BAR\"" })
    );

    let restored = board
        .ok(
            &board.human(),
            "project.rename",
            json!({ "project": "BAR", "key": "FOO" }),
        )
        .await;
    assert_eq!(restored["key"], "FOO");
    assert_eq!(restored["oldKeys"], json!(["BAR"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn key_reservation_and_dangerously_take_key_cover_current_and_old_keys() {
    let board = start().await;
    board.project("FOO").await;
    board
        .ok(
            &board.human(),
            "project.rename",
            json!({ "project": "FOO", "key": "BAR" }),
        )
        .await;
    board
        .ok(
            &Who {
                repository: None,
                ..board.human()
            },
            "project.create",
            json!({ "key": "BAZ", "name": "Project BAZ" }),
        )
        .await;

    for reserved_key in ["FOO", "BAR"] {
        let on_create = board
            .failure(
                &other_repository(&board),
                "project.create",
                json!({ "key": reserved_key, "name": "Conflict" }),
            )
            .await;
        assert_eq!(
            on_create,
            json!({ "_tag": "KeyReserved", "project": "BAR" })
        );

        let on_rename = board
            .failure(
                &board.human(),
                "project.rename",
                json!({ "project": "BAZ", "key": reserved_key }),
            )
            .await;
        assert_eq!(
            on_rename,
            json!({ "_tag": "KeyReserved", "project": "BAR" })
        );
    }

    let agent_take = board
        .failure(
            &board.agent("worker"),
            "project.create",
            json!({ "key": "FOO", "name": "Sneak", "dangerously-take-key": true }),
        )
        .await;
    assert_eq!(agent_take, json!({ "_tag": "HumanOnly" }));

    board
        .issue_with(json!({ "project": "BAR", "title": "Held", "acceptance": "Done" }))
        .await;
    board
        .ok(
            &board.agent("worker"),
            "issue.claim",
            json!({ "issue": "BAR-1" }),
        )
        .await;
    let claims_on_loser = board
        .failure(
            &other_repository(&board),
            "project.create",
            json!({ "key": "FOO", "name": "Take", "dangerously-take-key": true }),
        )
        .await;
    assert_eq!(
        claims_on_loser,
        json!({ "_tag": "ClaimsHeld", "issues": ["BAR-1"] })
    );
    board
        .ok(
            &board.agent("worker"),
            "issue.release",
            json!({ "issue": "BAR-1" }),
        )
        .await;

    let took_old = board
        .ok(
            &other_repository(&board),
            "project.create",
            json!({ "key": "FOO", "name": "New Foo", "dangerously-take-key": true }),
        )
        .await;
    assert_eq!(took_old["key"], "FOO");
    assert_eq!(took_old["takenFrom"], "BAR");

    let renamed_take_current = board
        .ok(
            &board.human(),
            "project.rename",
            json!({ "project": "BAZ", "key": "BAR", "dangerously-take-key": true }),
        )
        .await;
    assert_eq!(renamed_take_current["key"], "BAR");
    assert_eq!(renamed_take_current["takenFrom"], "BAR2");
    let loser_issue = board.get("BAR2-1").await;
    assert_eq!(loser_issue["id"], "BAR2-1");
    assert_eq!(loser_issue["title"], "Held");
    let new_foo_issue = board
        .issue_with(json!({ "project": "FOO", "title": "After take", "acceptance": "Done" }))
        .await;
    assert_eq!(new_foo_issue, "FOO-1");
    assert_eq!(board.get("FOO-1").await["project"], "FOO");
}
