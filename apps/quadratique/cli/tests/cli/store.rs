use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use crate::support::{Home, outside};

fn import_stdin(home: &Home, work_dir: &Path, args: &[&str], bundle: &str) -> Value {
    let mut proc = home.quadratique(work_dir).args(args).spawn_interactive();
    proc.stdin_handle()
        .write_all(bundle.as_bytes())
        .expect("write stdin");
    proc.finish().ok()
}

fn seed_demo_board(home: &Home, work_dir: &Path) {
    let ok = |args: &[&str]| home.quadratique(work_dir).args(args).run().ok();
    ok(&["project", "create", "--key", "DEM", "--name", "Demo"]);
    ok(&[
        "issue",
        "create",
        "--project",
        "DEM",
        "--title",
        "Initial title",
        "--acceptance",
        "Initial title is testable",
    ]);
    ok(&[
        "issue",
        "update",
        "--issue",
        "DEM-1",
        "--revision",
        "1",
        "--title",
        "Updated title",
    ]);
}

#[test]
fn store_export_import_and_verify_round_trip_via_files_and_stdio() {
    let source = Home::started();
    let work = outside();
    let ok = |args: &[&str]| source.quadratique(work.path()).args(args).run().ok();

    seed_demo_board(&source, work.path());
    let hist = ok(&["history", "query", "--issue", "DEM-1"]);
    let commit = hist["items"]
        .as_array()
        .and_then(|items| items.get(1))
        .and_then(|item| item["commit"].as_str())
        .expect("initial issue.create commit")
        .to_owned();

    let verified_running = source
        .quadratique(work.path())
        .args(["store", "verify"])
        .run()
        .ok();
    assert_eq!(verified_running["fullReplayVerified"], true);
    assert_eq!(verified_running["snapshotTailVerified"], true);
    assert_eq!(verified_running["eventCount"], 3);

    let bundle_path = work.path().join("export.jsonl");
    let bundle_str = bundle_path.display().to_string();
    let file_export = source
        .quadratique(work.path())
        .args(["store", "export", &bundle_str])
        .run()
        .ok();
    assert_eq!(file_export["eventCount"], 3);
    assert_eq!(file_export["projectCount"], 1);
    assert_eq!(file_export["issueCount"], 1);

    let busy_import = source
        .quadratique(work.path())
        .args(["store", "import", &bundle_str, "--force"])
        .run();
    assert_ne!(busy_import.code, 0, "{busy_import:?}");
    assert!(
        busy_import.stderr.contains("quadratique server stop"),
        "{busy_import:?}"
    );

    ok(&["server", "stop"]);

    let dest_a = Home::new();
    let imported = dest_a
        .quadratique(work.path())
        .args(["store", "import", &bundle_str])
        .run()
        .ok();
    assert_eq!(imported["eventCount"], 3);
    assert_eq!(imported["issueCount"], 1);

    let without_force = dest_a
        .quadratique(work.path())
        .args(["store", "import", &bundle_str])
        .run();
    assert_ne!(without_force.code, 0, "{without_force:?}");
    assert!(
        without_force.stderr.contains("--force"),
        "{without_force:?}"
    );

    let verified_a = dest_a
        .quadratique(work.path())
        .args(["store", "verify"])
        .run()
        .ok();
    assert_eq!(verified_a["fullReplayVerified"], true);
    assert_eq!(verified_a["headSeq"], 3);

    let streamed_default = source
        .quadratique(work.path())
        .args(["store", "export"])
        .run();
    assert_eq!(streamed_default.code, 0, "{streamed_default:?}");
    let streamed_dash = source
        .quadratique(work.path())
        .args(["--json", "store", "export", "--output", "-"])
        .run();
    assert_eq!(streamed_dash.code, 0, "{streamed_dash:?}");
    assert_eq!(streamed_default.stdout, streamed_dash.stdout);
    let line_count = streamed_default.stdout.lines().count();
    assert_eq!(line_count, 5, "meta + state + 3 events = 5 lines");

    let dest_b = Home::new();
    import_stdin(
        &dest_b,
        work.path(),
        &["store", "import"],
        &streamed_default.stdout,
    );
    import_stdin(
        &dest_b,
        work.path(),
        &["store", "import", "--input", "-", "--force"],
        &streamed_dash.stdout,
    );

    dest_b.start_server(&[]);
    let old = dest_b
        .quadratique(work.path())
        .args(["issue", "get", "--issue", "DEM-1", "--asOf", &commit[..7]])
        .run()
        .ok();
    assert_eq!(old["issue"]["title"], "Initial title");
    let current = dest_b
        .quadratique(work.path())
        .args(["issue", "get", "--issue", "DEM-1"])
        .run()
        .ok();
    assert_eq!(current["issue"]["title"], "Updated title");
}

#[test]
fn unmigrated_doltlite_ctld_is_refused_cleanly_across_commands() {
    let home = Home::new();
    let work = outside();
    let legacy = home.path().join("workspace.db");
    std::fs::write(&legacy, b"CTLD\x00\x00\x00\x01doltlite-store").expect("write CTLD");

    for args in [
        &["store", "export"][..],
        &["store", "verify"][..],
        &["server", "start"][..],
    ] {
        let run = home.quadratique(work.path()).args(args).run();
        assert_ne!(run.code, 0, "{args:?}: {run:?}");
        let combined = format!("{}\n{}", run.stdout, run.stderr);
        assert!(
            combined.contains("quadratique-migrate-doltlite")
                && combined.contains("quadratique store import"),
            "{args:?} did not print migration command: {combined}"
        );
    }

    let skills = home
        .quadratique(work.path())
        .args(["upgrade", "--skills"])
        .run()
        .ok();
    let err_text = skills["skills"]["error"].as_str().unwrap_or("");
    assert!(
        err_text.contains("quadratique-migrate-doltlite")
            && err_text.contains("quadratique store import"),
        "{skills}"
    );
}

#[test]
fn imported_doltlite_40_hex_commit_hashes_resolve_via_as_of_prefix() {
    let source = Home::started();
    let work = outside();
    seed_demo_board(&source, work.path());
    source
        .quadratique(work.path())
        .args(["server", "stop"])
        .run()
        .ok();

    let exported = source
        .quadratique(work.path())
        .args(["store", "export"])
        .run();
    assert_eq!(exported.code, 0, "{exported:?}");
    let doltlite_hashes = [
        "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "2222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "3333333ccccccccccccccccccccccccccccccccc",
    ];
    let mut lines: Vec<Value> = exported
        .stdout
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("jsonl line"))
        .collect();
    lines[0]["source_engine"] = json!("doltlite");
    lines[0]["source_schema_version"] = json!(7);
    lines[0]["head_commit_id"] = json!(doltlite_hashes[2]);
    for (idx, hash) in doltlite_hashes.iter().enumerate() {
        lines[2 + idx]["commit_id"] = json!(hash);
    }
    let rewritten = lines
        .iter()
        .map(|v| serde_json::to_string(v).expect("encode"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";

    let imported_home = Home::new();
    let parsed = import_stdin(
        &imported_home,
        work.path(),
        &["store", "import"],
        &rewritten,
    );
    assert_eq!(parsed["sourceEngine"], "doltlite");
    assert_eq!(parsed["sourceSchemaVersion"], 7);
    assert_eq!(parsed["headCommitId"], doltlite_hashes[2]);

    imported_home.start_server(&[]);
    let at_dolt_prefix = imported_home
        .quadratique(work.path())
        .args(["issue", "get", "--issue", "DEM-1", "--asOf", "2222222"])
        .run()
        .ok();
    assert_eq!(at_dolt_prefix["issue"]["title"], "Initial title");
}

#[test]
fn store_export_refuses_to_overwrite_the_active_store_directly_or_through_links() {
    let home = Home::started();
    let work = outside();
    seed_demo_board(&home, work.path());
    home.quadratique(work.path())
        .args(["server", "stop"])
        .run()
        .ok();

    let db_path = home.path().join("workspace.sqlite");
    let symlink_path = work.path().join("alias.sqlite");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&db_path, &symlink_path).expect("symlink to workspace.sqlite");
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&db_path, &symlink_path)
        .expect("symlink to workspace.sqlite");
    let hardlink_path = home.path().join("hardlink.sqlite");
    std::fs::hard_link(&db_path, &hardlink_path).expect("hardlink to workspace.sqlite");

    for target in [&db_path, &symlink_path, &hardlink_path] {
        let refused = home
            .quadratique(work.path())
            .args(["store", "export", &target.display().to_string()])
            .run();
        assert_ne!(refused.code, 0, "{}: {refused:?}", target.display());
        assert!(
            refused.stderr.contains("overwrite"),
            "{}: {refused:?}",
            target.display()
        );
    }

    let verified = home
        .quadratique(work.path())
        .args(["store", "verify"])
        .run()
        .ok();
    assert_eq!(verified["fullReplayVerified"], true);
    assert_eq!(verified["eventCount"], 3);
}
