use crate::support::{Home, Repository};

const REVIEW_RUN: &str = include_str!("../../../server/tests/fixtures/import/review.json");

#[test]
fn issue_import_reads_the_issues_from_the_command_line_and_records_them_once() {
    let home = Home::started();
    let repository = Repository::new();
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "IMP", "--name", "Imports"])
        .run()
        .ok();

    let imported = home
        .quadratique(&repository.root)
        .args([
            "issue", "import", "--source", "linter", "--issues", REVIEW_RUN,
        ])
        .run()
        .ok();

    assert_eq!(imported["created"]["count"], 5, "{imported}");
    let listed = home
        .quadratique(&repository.root)
        .args(["issue", "list", "--source", "linter", "--json"])
        .run()
        .ok();
    assert_eq!(
        listed["items"].as_array().map(Vec::len),
        Some(5),
        "{listed}"
    );
}

/// An import as large as the one in QUA-100: 622 issues, about 600 KB, more than Linux lets one argument carry
/// (128 KiB), so only standard input can give it.
fn large_import() -> String {
    let issues: Vec<serde_json::Value> = (0..622)
        .map(|index| {
            serde_json::json!({
                "key": format!("S{index:04}"),
                "title": format!("Issue {index} of a large import"),
                "description": format!("Issue {index}. {}", "A sentence of the issue. ".repeat(40)),
            })
        })
        .collect();
    serde_json::to_string(&issues).expect("the issues are JSON")
}

#[test]
fn issue_import_reads_an_import_larger_than_one_argument_from_standard_input() {
    let home = Home::started();
    let repository = Repository::new();
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "IMP", "--name", "Imports"])
        .run()
        .ok();
    let issues = large_import();
    assert!(
        issues.len() > 590_000,
        "the import is {} bytes",
        issues.len()
    );

    let mut process = home
        .quadratique(&repository.root)
        .args(["issue", "import", "--source", "slice", "--issues", "-"])
        .spawn_interactive();
    let writing = {
        let mut stdin = process.stdin_handle();
        std::thread::spawn(move || {
            std::io::Write::write_all(&mut stdin, issues.as_bytes())
                .expect("the issues are written");
        })
    };
    let imported = process.finish().ok();
    writing.join().expect("the writer ends");

    assert_eq!(imported["created"]["count"], 622, "{imported}");
}
