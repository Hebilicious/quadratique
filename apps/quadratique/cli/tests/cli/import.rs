use crate::support::{Home, Repository};

const REVIEW_RUN: &str = include_str!("../../../server/tests/fixtures/findings/review.json");

#[test]
fn findings_import_reads_a_run_from_the_command_line_and_records_it_once() {
    let home = Home::new();
    let repository = Repository::new();
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "FND", "--name", "Findings"])
        .run()
        .ok();

    let imported = home
        .quadratique(&repository.root)
        .args([
            "findings",
            "import",
            "--tool",
            "linter",
            "--findings",
            REVIEW_RUN,
        ])
        .run()
        .ok();

    assert_eq!(imported["created"]["count"], 5, "{imported}");
    let listed = home
        .quadratique(&repository.root)
        .args(["issue", "list", "--tool", "linter", "--json"])
        .run()
        .ok();
    assert_eq!(
        listed["items"].as_array().map(Vec::len),
        Some(5),
        "{listed}"
    );
}

/// A run as large as the one in QUA-100: 622 findings, about 600 KB, more than Linux lets one argument carry
/// (128 KiB), so only standard input can give it.
fn large_run() -> String {
    let findings: Vec<serde_json::Value> = (0..622)
        .map(|index| {
            serde_json::json!({
                "key": format!("S{index:04}"),
                "title": format!("Finding {index} of a large run"),
                "description": format!("Finding {index}. {}", "A sentence of the finding. ".repeat(36)),
            })
        })
        .collect();
    serde_json::to_string(&findings).expect("the findings are JSON")
}

#[test]
fn findings_import_reads_a_run_larger_than_one_argument_from_standard_input() {
    let home = Home::new();
    let repository = Repository::new();
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "FND", "--name", "Findings"])
        .run()
        .ok();
    let run = large_run();
    assert!(run.len() > 590_000, "the run is {} bytes", run.len());

    let mut process = home
        .quadratique(&repository.root)
        .args(["findings", "import", "--tool", "slice", "--findings", "-"])
        .spawn_interactive();
    let writing = {
        let mut stdin = process.stdin_handle();
        std::thread::spawn(move || {
            std::io::Write::write_all(&mut stdin, run.as_bytes()).expect("the run is written");
        })
    };
    let imported = process.finish().ok();
    writing.join().expect("the writer ends");

    assert_eq!(imported["created"]["count"], 622, "{imported}");
}
