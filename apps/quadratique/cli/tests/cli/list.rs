use crate::support::{Home, Repository};

/// The exit code of a command whose input the catalog refuses.
const INVALID_INPUT: i32 = 3;

#[test]
fn issue_list_where_lists_the_open_priority_1_issues_of_every_project() {
    let home = Home::started();
    let mut ids = Vec::new();
    for (key, repository) in [("DEM", Repository::new()), ("ABC", Repository::new())] {
        let quadratique = || home.quadratique(&repository.root);
        quadratique()
            .args(["project", "create", "--key", key, "--name", key])
            .run()
            .ok();
        for (title, priority) in [("Urgent", "1"), ("Urgent and done", "1"), ("High", "2")] {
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
            ids.push(created["issue"]["id"].as_str().expect("an id").to_owned());
        }
        let done = &ids[ids.len() - 2];
        let revision =
            quadratique().args(["show", "--issue", done]).run().ok()["issue"]["revision"]
                .to_string();
        quadratique()
            .args([
                "issue",
                "update",
                "--issue",
                done,
                "--revision",
                &revision,
                "--status",
                "done",
            ])
            .run()
            .ok();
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
