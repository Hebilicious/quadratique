use crate::support::{Home, Repository};

/// The exit code of a command whose input the catalog refuses.
const INVALID_INPUT: i32 = 3;

#[test]
fn issue_list_where_lists_the_open_priority_1_issues_of_every_project() {
    let home = Home::started();
    for (key, repository) in [("DEM", Repository::new()), ("ABC", Repository::new())] {
        let quadratique = || home.quadratique(&repository.root);
        quadratique()
            .args(["project", "create", "--key", key, "--name", key])
            .run()
            .ok();
        let issues = [
            ("Urgent", "1", None),
            ("Urgent and done", "1", Some("done")),
            ("Urgent and canceled", "1", Some("canceled")),
            ("High", "2", None),
        ];
        for (title, priority, status) in issues {
            let created = quadratique()
                .args([
                    "create",
                    "--title",
                    title,
                    "--acceptance",
                    "It is done.",
                    "--priority",
                    priority,
                ])
                .run()
                .ok();
            let Some(status) = status else {
                continue;
            };
            let id = created["issue"]["id"].as_str().expect("an id");
            let revision = created["issue"]["revision"].to_string();
            quadratique()
                .args([
                    "issue",
                    "update",
                    "--issue",
                    id,
                    "--revision",
                    &revision,
                    "--status",
                    status,
                ])
                .run()
                .ok();
        }
    }
    let repository = Repository::new();

    let listed = home
        .quadratique(&repository.root)
        .args([
            "issue",
            "list",
            "--where",
            "priority=1",
            "--where",
            "category!=completed,canceled",
        ])
        .run()
        .ok();
    let refused = home
        .quadratique(&repository.root)
        .args(["issue", "list", "--where", "ready=true"])
        .run();

    let mut found: Vec<&str> = listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|issue| issue["id"].as_str().expect("an id"))
        .collect();
    found.sort_unstable();
    assert_eq!(found, ["ABC-1", "DEM-1"], "{listed}");
    assert_eq!(refused.code, INVALID_INPUT, "{refused:?}");
    assert!(refused.stderr.contains("ready"), "{refused:?}");
}
