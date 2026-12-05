use serde_json::{Value, json};

use crate::support::{Running, Who, ids, start};

/// Four issues in two projects: DEM-1 (priority 1, open), DEM-2 (priority 1, done), ABC-1 (priority 1, open)
/// and ABC-2 (priority 2, a part of ABC-1).
async fn two_projects() -> Running {
    let board = start().await;
    board.project("DEM").await;
    let elsewhere = Who {
        repository: Some(board.other_repository()),
        ..board.human()
    };
    board
        .ok(
            &elsewhere,
            "project.create",
            json!({ "key": "ABC", "name": "Project ABC" }),
        )
        .await;
    let issue = |project: &str, title: &str, priority: i64| json!({ "project": project, "title": title, "priority": priority, "acceptance": "It is done." });
    board.issue_with(issue("DEM", "Fix the login", 1)).await;
    let done = board.issue_with(issue("DEM", "Ship the fix", 1)).await;
    board.issue_with(issue("ABC", "Port the parser", 1)).await;
    let mut part = issue("ABC", "Port the lexer", 2);
    part["parent"] = json!("ABC-1");
    board.issue_with(part).await;
    let revision = board.get(&done).await["revision"].clone();
    board
        .ok(
            &board.human(),
            "issue.update",
            json!({ "issue": done, "revision": revision, "status": "done" }),
        )
        .await;
    board
}

async fn listed(board: &Running, filters: Value) -> Vec<Value> {
    board
        .ok(&board.human(), "issue.list", json!({ "where": filters }))
        .await["items"]
        .as_array()
        .expect("items")
        .clone()
}

fn sorted_ids<'a>(items: impl Iterator<Item = &'a Value>) -> Vec<String> {
    let mut found: Vec<String> = items
        .map(|item| item["id"].as_str().expect("an id").to_owned())
        .collect();
    found.sort();
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn where_lists_the_open_priority_1_issues_of_every_project() {
    let board = two_projects().await;

    let items = listed(
        &board,
        json!([
            { "field": "priority", "op": "=", "values": [1] },
            { "field": "category", "op": "!=", "values": ["completed", "canceled"] },
        ]),
    )
    .await;

    let mut found = ids(&Value::Array(items));
    found.sort();
    assert_eq!(found, ["ABC-1", "DEM-1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_field_of_where_keeps_the_issues_with_its_values_and_drops_them_with_not() {
    let board = two_projects().await;
    let every = listed(&board, json!([])).await;
    assert_eq!(every.len(), 4);
    let fields = [
        "category",
        "id",
        "order",
        "parent",
        "priority",
        "project",
        "revision",
        "status",
        "title",
        "updatedAt",
    ];

    for field in fields {
        for issue in &every {
            let Some(value) = issue.get(field) else {
                continue;
            };
            let kept = listed(
                &board,
                json!([{ "field": field, "op": "=", "values": [value] }]),
            )
            .await;
            let dropped = listed(
                &board,
                json!([{ "field": field, "op": "!=", "values": [value] }]),
            )
            .await;

            assert!(
                kept.iter().any(|each| each["id"] == issue["id"]),
                "{field} = {value} keeps {}",
                issue["id"]
            );
            assert!(
                kept.iter().all(|each| each.get(field) == Some(value)),
                "{field} = {value}: {kept:?}"
            );
            assert_eq!(
                sorted_ids(dropped.iter()),
                sorted_ids(every.iter().filter(|each| each.get(field) != Some(value))),
                "{field} != {value} keeps every other issue, those without the field included"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_most_filters_where_takes_run_with_every_other_filter_and_one_more_is_refused() {
    let board = two_projects().await;
    let labels: Vec<String> = (0..20).map(|index| format!("label{index}")).collect();
    // Half the filters are on labels, each a subquery of the store's query.
    let filters = |count: usize| -> Vec<Value> {
        (0..count)
            .map(|index| match index % 2 {
                0 => json!({ "field": "priority", "op": "!=", "values": [3] }),
                _ => json!({ "field": "labels", "op": "!=", "values": labels }),
            })
            .collect()
    };
    let longest_text = "a ".repeat(100);

    let most = board
        .call(
            &board.human(),
            "issue.list",
            json!({ "where": filters(500), "text": longest_text.trim_end() }),
        )
        .await;
    let one_more = board
        .client(&board.human())
        .invoke("issue.list", &json!({ "where": filters(501) }))
        .await;

    // Of the four issues, only "Port the parser" has an "a".
    assert_eq!(ids(&most.expect("the listing")["items"]), ["ABC-1"]);
    assert!(
        matches!(&one_more, acid_cat_core::Outcome::CallFailure(failure) if failure.kind == acid_cat_core::Kind::InvalidInput),
        "{one_more:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn where_on_labels_keeps_any_of_every_one_of_or_none_of_them_page_by_page() {
    let board = start().await;
    board.project("DEM").await;
    for (title, labels) in [
        ("Serve the page", json!(["web", "ui"])),
        ("Draw the board", json!(["web"])),
        ("Watch the refs", json!(["server"])),
        ("Write the docs", json!([])),
    ] {
        board
            .issue_with(json!({ "title": title, "labels": labels, "acceptance": "It is done." }))
            .await;
    }
    let ids_of = |items: Vec<Value>| sorted_ids(items.iter());

    let any_of = listed(
        &board,
        json!([{ "field": "labels", "op": "=", "values": ["ui", "server"] }]),
    )
    .await;
    let every_one_of = listed(
        &board,
        json!([
            { "field": "labels", "op": "=", "values": ["web"] },
            { "field": "labels", "op": "=", "values": ["ui"] },
        ]),
    )
    .await;
    let none_of = listed(
        &board,
        json!([{ "field": "labels", "op": "!=", "values": ["web", "server"] }]),
    )
    .await;

    assert_eq!(ids_of(any_of), ["DEM-1", "DEM-3"]);
    assert_eq!(ids_of(every_one_of), ["DEM-1"]);
    assert_eq!(ids_of(none_of), ["DEM-4"]);
    let unrelated_kept = listed(
        &board,
        json!([{ "field": "labels", "op": "!=", "values": ["ui", "server"] }]),
    )
    .await;
    assert_eq!(ids_of(unrelated_kept), ["DEM-2", "DEM-4"]);

    let web = json!([{ "field": "labels", "op": "=", "values": ["web"] }]);
    let first = board
        .ok(
            &board.human(),
            "issue.list",
            json!({ "where": web, "limit": 1 }),
        )
        .await;
    let second = board
        .ok(
            &board.human(),
            "issue.list",
            json!({ "where": web, "limit": 1, "cursor": first["nextCursor"] }),
        )
        .await;
    assert_eq!(ids(&first["items"]), ["DEM-1"]);
    assert_eq!(ids(&second["items"]), ["DEM-2"]);
    assert_eq!(second.get("nextCursor"), None);

    let labels_input = board
        .client(&board.human())
        .invoke("issue.list", &json!({ "labels": ["web"] }))
        .await;
    assert!(
        matches!(&labels_input, acid_cat_core::Outcome::CallFailure(failure) if failure.kind == acid_cat_core::Kind::InvalidInput),
        "{labels_input:?}"
    );
}
