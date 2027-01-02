use std::collections::{BTreeMap, BTreeSet};

use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;
use serde_json::json;

use super::backend::{Cells, SqlBackend};
use super::bundle::Bundle;
use super::commit_id::{permute28, unpermute28};
use super::engine::RusqliteBackend;
use super::migrate::{MIGRATIONS, Migration};
use super::readiness::ReadinessGraph;
use super::snapshot::{
    RETAINED_HOT_SNAPSHOTS, load_snapshot_at, prune_hot_snapshots, read_snapshot,
};
use super::{
    AsOf, Author, Call, ColumnFilter, GitLanding, ImportedLink, IssueColumn, IssueFields,
    IssueFilter, NewIssue, Project, ProjectChanges, SavedViewRecord, Store, StoreError, Subject,
    Workflow, WorkflowStatus, export_store, import_store, read_recorded, verify_store,
};

fn project(key: &str) -> Project {
    Project {
        key: key.into(),
        name: format!("Project {key}"),
        repository: None,
        default_branch: "main".into(),
        extra: "{}".into(),
        workflow: Workflow {
            statuses: vec![
                WorkflowStatus {
                    key: "backlog".into(),
                    name: "Backlog".into(),
                    category: "backlog".into(),
                },
                WorkflowStatus {
                    key: "todo".into(),
                    name: "Todo".into(),
                    category: "unstarted".into(),
                },
                WorkflowStatus {
                    key: "in-progress".into(),
                    name: "In Progress".into(),
                    category: "started".into(),
                },
                WorkflowStatus {
                    key: "in-review".into(),
                    name: "In Review".into(),
                    category: "started".into(),
                },
                WorkflowStatus {
                    key: "done".into(),
                    name: "Done".into(),
                    category: "completed".into(),
                },
            ],
            moves:
                r#"{"claim":"in-progress","review":"in-review","merge":"done","release":"todo"}"#
                    .into(),
        },
        ..Project::default()
    }
}

const HUMAN: &str = r#"{"kind":"human","name":"sam"}"#;

fn human_author() -> Author {
    Author::new(HUMAN).expect("an author")
}

fn open_store() -> (tempfile::TempDir, std::path::PathBuf, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("workspace.sqlite");
    let store = Store::open(&path).expect("open sqlite store");
    (dir, path, store)
}

async fn create(store: &Store, key: &str) -> Result<Option<String>, StoreError> {
    let project = project(key);
    let written = store
        .write(Call::new(human_author(), "project.create"), move |tx| {
            tx.create_project(&project)
        })
        .await?;
    Ok(written.commit.map(|commit| commit.hash))
}

fn newer_migrations() -> Vec<Migration> {
    let mut migrations = MIGRATIONS.to_vec();
    migrations.push(Migration {
        version: migrations.len() as i64 + 1,
        name: "synthetic future schema",
        apply: |_| Ok(()),
        upcast_patch: Ok,
        migrate_snapshot: Ok,
    });
    migrations
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_at_the_current_version_opens_without_writing() {
    let (_directory, path, store) = open_store();
    create(&store, "DEM").await.expect("the project");
    let before = store
        .read(AsOf::Now, |view| view.history(&Subject::Board, None, 100))
        .await
        .expect("history before reopen");
    drop(store);

    let store = Store::open(&path).expect("the store reopens");
    let after = store
        .read(AsOf::Now, |view| view.history(&Subject::Board, None, 100))
        .await
        .expect("history after reopen");
    assert_eq!(after.items, before.items);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_newer_than_the_binary_is_refused_and_left_as_it_was() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.sqlite");
    let newer = newer_migrations();
    let store = Store::open_with(&path, &newer).expect("a store of a newer binary");
    create(&store, "DEM").await.expect("write succeeds");
    let before_bytes = std::fs::read(&path).expect("read sqlite bytes");
    drop(store);

    let refused = Store::open(&path).err();
    assert!(
        matches!(
            &refused,
            Some(StoreError::NewerStore { found, known, .. })
                if *found == super::SCHEMA_VERSION + 1 && *known == super::SCHEMA_VERSION
        ),
        "{refused:?}"
    );
    assert_eq!(std::fs::read(&path).expect("re-read sqlite"), before_bytes);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_is_read_without_writing_and_a_newer_schema_lists_no_repository() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.sqlite");
    assert!(read_recorded(&path).expect("no store").is_none());
    assert!(!path.exists(), "reading created a store");

    let store = Store::open(&path).expect("the store opens");
    let mut bound = project("REP");
    bound.repository = Some("/somewhere/.git".into());
    store
        .write(Call::new(human_author(), "project.create"), move |tx| {
            tx.create_project(&bound)
        })
        .await
        .expect("the project is created");
    create(&store, "NONE")
        .await
        .expect("a project without a repository");
    let recorded = read_recorded(&path)
        .expect("the store reads")
        .expect("a store");
    assert_eq!(recorded.schema, super::SCHEMA_VERSION);
    assert_eq!(
        recorded.repositories,
        vec![std::path::PathBuf::from("/somewhere/.git")]
    );
    drop(store);

    let newer_path = directory.path().join("newer.sqlite");
    drop(Store::open_with(&newer_path, &newer_migrations()).expect("a store of a newer binary"));
    let recorded = read_recorded(&newer_path)
        .expect("the store reads")
        .expect("a store");
    assert_eq!(recorded.schema, super::SCHEMA_VERSION + 1);
    assert!(recorded.repositories.is_empty());
}

const KILLED_WRITER: &str = "QUADRATIQUE_TEST_KILLED_WRITER";
const KILLED_WRITER_TEST: &str = "store::tests::a_store_ended_with_sigkill_while_a_write_is_in_flight_keeps_every_answered_write";

fn write_until_killed(path: &str) -> ! {
    use std::io::Write;

    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    runtime.block_on(async {
        let store = Store::open(path).expect("the store opens");
        create(&store, "DEM").await.expect("the answered write");
        println!("answered");
        let (paused, _resume) = store.pause_before_commit();
        let writer = store.clone();
        let _in_flight = tokio::spawn(async move { create(&writer, "ABC").await });
        tokio::task::spawn_blocking(move || paused.recv())
            .await
            .expect("the waiting thread")
            .expect("the write pauses before commit");
        println!("paused");
        std::io::stdout().flush().expect("flush stdout");
        std::future::pending::<()>().await;
    });
    unreachable!("the parent ends this process")
}

#[test]
fn a_store_ended_with_sigkill_while_a_write_is_in_flight_keeps_every_answered_write() {
    use std::io::BufRead;

    if let Ok(path) = std::env::var(KILLED_WRITER) {
        write_until_killed(&path);
    }
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.sqlite");
    let mut child = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args([
            "--exact",
            KILLED_WRITER_TEST,
            "--nocapture",
            "--test-threads=1",
        ])
        .env(KILLED_WRITER, &path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the writer process starts");
    let output = child.stdout.take().expect("the writer's output");
    let (lines, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(output)
            .lines()
            .map_while(Result::ok)
        {
            let _ = lines.send(line);
        }
    });
    let mut answered = false;
    loop {
        let line = seen
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the writer reaches its in-flight write");
        answered |= line.ends_with("answered");
        if line.ends_with("paused") {
            break;
        }
    }

    child.kill().expect("SIGKILL reaches the writer");
    child.wait().expect("the writer ends");

    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let store = Store::open(&path).expect("the store of a killed writer opens");
    let (dem, abc) = runtime
        .block_on(store.read(AsOf::Now, |view| {
            Ok::<_, StoreError>((
                view.project("DEM")?.is_some(),
                view.project("ABC")?.is_some(),
            ))
        }))
        .expect("reads");
    assert!(answered);
    assert!(dem, "answered write DEM must survive SIGKILL");
    assert!(!abc, "uncommitted write ABC must roll back on SIGKILL");
    drop(store);
    let report = verify_store(&path).expect("store verifies cleanly after SIGKILL");
    assert_eq!(report.head_seq, 1);
    assert!(report.full_replay_verified);
}

#[tokio::test]
async fn saved_view_ids_are_never_given_twice() {
    let (_directory, _path, store) = open_store();
    let view = |id: String, name: &str| SavedViewRecord {
        id,
        name: name.into(),
        project: None,
        filter: String::new(),
    };
    store
        .write(Call::new(human_author(), "view.save"), move |tx| {
            let first = tx.new_saved_view_id()?;
            let second = tx.new_saved_view_id()?;
            tx.replace_saved_views(&[view(second, "B"), view(first, "A")])
        })
        .await
        .expect("two views");
    store
        .write(Call::new(human_author(), "view.delete"), move |tx| {
            let third = tx.new_saved_view_id()?;
            tx.replace_saved_views(&[view(third, "C")])
        })
        .await
        .expect("the views replaced");
    let list = store
        .read(AsOf::Now, |view| view.saved_views())
        .await
        .expect("the views");
    assert_eq!(list.revision, 2);
    let ids: Vec<(String, String)> = list.views.into_iter().map(|v| (v.id, v.name)).collect();
    assert_eq!(ids, [("v3".to_owned(), "C".to_owned())]);
}

async fn filtered_board() -> (tempfile::TempDir, Store, String) {
    let (directory, _path, store) = open_store();
    let commit = store
        .write(Call::new(human_author(), "test.board"), move |tx| {
            tx.create_project(&project("DEM"))?;
            let issues = [
                ("Fix the login", "todo", 1, None, 1.0, &["bug", "ui"][..]),
                (
                    "Write the docs",
                    "in-progress",
                    2,
                    Some("DEM-1"),
                    2.0,
                    &["docs"],
                ),
                ("Ship it", "done", 1, None, 3.0, &["bug"]),
                ("Plan the next", "todo", 0, None, 4.5, &[]),
            ];
            for (title, status, priority, parent, order, labels) in issues {
                tx.create_issue(&NewIssue {
                    project: "DEM".into(),
                    title: title.into(),
                    status: status.into(),
                    priority,
                    parent: parent.map(Into::into),
                    order: Some(order),
                    labels: labels.iter().map(|label| label.to_string()).collect(),
                    created_by: HUMAN.into(),
                    ..NewIssue::default()
                })?;
            }
            Ok::<_, StoreError>(())
        })
        .await
        .expect("the board is written")
        .commit
        .expect("board commit")
        .hash;
    (directory, store, commit)
}

fn column(column: IssueColumn, op: &str, values: serde_json::Value) -> ColumnFilter {
    ColumnFilter {
        column,
        none_of: op == "!=",
        values: values.as_array().expect("an array of values").clone(),
    }
}

async fn ids_of(store: &Store, as_of: AsOf, columns: Vec<ColumnFilter>) -> Vec<String> {
    let filter = IssueFilter {
        columns,
        ..IssueFilter::default()
    };
    store
        .read(as_of, move |view| view.issues(&filter, None, 10))
        .await
        .expect("the issues")
        .items
        .into_iter()
        .map(|issue| issue.id)
        .collect()
}

#[tokio::test]
async fn the_query_filters_on_an_enum_a_string_an_integer_and_a_number_column() {
    let (_directory, store, first_commit) = filtered_board().await;
    store
        .write(Call::new(human_author(), "issue.update"), |tx| {
            tx.set_status("DEM-1", "done")
        })
        .await
        .expect("follow-up mutation makes first_commit historical");

    let cases = [
        (
            vec![column(
                IssueColumn::Category,
                "!=",
                json!(["completed", "canceled"]),
            )],
            vec!["DEM-1", "DEM-2", "DEM-4"],
        ),
        (
            vec![column(IssueColumn::Category, "=", json!(["started"]))],
            vec!["DEM-2"],
        ),
        (
            vec![column(IssueColumn::Status, "=", json!(["todo"]))],
            vec!["DEM-1", "DEM-4"],
        ),
        (
            vec![column(IssueColumn::Title, "=", json!(["Ship it"]))],
            vec!["DEM-3"],
        ),
        (
            vec![column(IssueColumn::Parent, "=", json!(["DEM-1"]))],
            vec!["DEM-2"],
        ),
        (
            vec![column(IssueColumn::Parent, "!=", json!(["DEM-1"]))],
            vec!["DEM-1", "DEM-3", "DEM-4"],
        ),
        (
            vec![column(IssueColumn::Priority, "=", json!([1]))],
            vec!["DEM-1", "DEM-3"],
        ),
        (
            vec![column(IssueColumn::Priority, "!=", json!([0, 1]))],
            vec!["DEM-2"],
        ),
        (
            vec![column(IssueColumn::Order, "=", json!([4.5, 1]))],
            vec!["DEM-1", "DEM-4"],
        ),
        (
            vec![
                column(IssueColumn::Id, "!=", json!(["DEM-2"])),
                column(IssueColumn::Project, "=", json!(["DEM"])),
            ],
            vec!["DEM-1", "DEM-3", "DEM-4"],
        ),
        (
            vec![column(IssueColumn::Revision, "=", json!([1]))],
            vec!["DEM-1", "DEM-2", "DEM-3", "DEM-4"],
        ),
        (
            vec![
                column(IssueColumn::Priority, "=", json!([1])),
                column(
                    IssueColumn::Category,
                    "!=",
                    json!(["completed", "canceled"]),
                ),
            ],
            vec!["DEM-1"],
        ),
    ];
    for (columns, expected) in cases {
        let described = format!("{columns:?}");
        assert_eq!(
            ids_of(&store, AsOf::Commit(first_commit.clone()), columns).await,
            expected,
            "historical filter failed: {described}"
        );
    }

    let (_dir2, live_store, _) = filtered_board().await;
    assert_eq!(
        ids_of(
            &live_store,
            AsOf::Now,
            vec![column(
                IssueColumn::Category,
                "!=",
                json!(["completed", "canceled"]),
            )],
        )
        .await,
        vec!["DEM-1", "DEM-2", "DEM-4"]
    );
}

#[tokio::test]
async fn the_query_filters_on_labels_any_of_every_one_of_and_none_of() {
    let (_directory, store, first_commit) = filtered_board().await;
    store
        .write(Call::new(human_author(), "issue.update"), |tx| {
            tx.set_labels("DEM-1", &[])
        })
        .await
        .expect("follow-up label change");
    let labels = |op, values| column(IssueColumn::Labels, op, values);

    for (cols, expected) in [
        (
            vec![labels("=", json!(["ui", "docs"]))],
            vec!["DEM-1", "DEM-2"],
        ),
        (
            vec![labels("=", json!(["bug"])), labels("=", json!(["ui"]))],
            vec!["DEM-1"],
        ),
        (vec![labels("!=", json!(["bug", "docs"]))], vec!["DEM-4"]),
        (
            vec![labels("!=", json!(["ui", "docs"]))],
            vec!["DEM-3", "DEM-4"],
        ),
        (
            vec![labels("=", json!(["bug"])), labels("!=", json!(["ui"]))],
            vec!["DEM-3"],
        ),
    ] {
        assert_eq!(
            ids_of(&store, AsOf::Commit(first_commit.clone()), cols).await,
            expected
        );
    }
    let (_dir2, live_store, _) = filtered_board().await;
    assert_eq!(
        ids_of(
            &live_store,
            AsOf::Now,
            vec![labels("=", json!(["ui", "docs"]))]
        )
        .await,
        vec!["DEM-1", "DEM-2"]
    );
}

#[tokio::test]
async fn a_page_of_a_label_filter_holds_only_matches_and_its_cursor_goes_on_among_them() {
    let (_directory, store, _) = filtered_board().await;
    let filter = IssueFilter {
        columns: vec![column(IssueColumn::Labels, "!=", json!(["ui", "docs"]))],
        ..IssueFilter::default()
    };
    let (first, second) = store
        .read(AsOf::Now, move |view| {
            let first = view.issues(&filter, None, 1)?;
            let second = view.issues(&filter, first.next_cursor.as_deref(), 1)?;
            Ok::<_, StoreError>((first, second))
        })
        .await
        .expect("the pages");
    let ids = |page: &super::Page<super::IssueRecord>| {
        page.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&first), ["DEM-3"]);
    assert!(first.next_cursor.is_some());
    assert_eq!(ids(&second), ["DEM-4"]);
    assert_eq!(second.next_cursor, None);
}

#[tokio::test]
async fn a_page_of_a_column_filter_holds_only_matches_and_its_cursor_goes_on_among_them() {
    let (_directory, store, _) = filtered_board().await;
    let filter = IssueFilter {
        columns: vec![column(IssueColumn::Priority, "=", json!([1]))],
        ..IssueFilter::default()
    };
    let (first, second) = store
        .read(AsOf::Now, move |view| {
            let first = view.issues(&filter, None, 1)?;
            let second = view.issues(&filter, first.next_cursor.as_deref(), 1)?;
            Ok::<_, StoreError>((first, second))
        })
        .await
        .expect("the pages");
    let ids = |page: &super::Page<super::IssueRecord>| {
        page.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&first), ["DEM-1"]);
    assert!(first.next_cursor.is_some());
    assert_eq!(ids(&second), ["DEM-3"]);
    assert_eq!(second.next_cursor, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn hot_columns_track_live_writes_without_extra_revisions() {
    let (_directory, _path, store) = open_store();
    let mut initial = project("DEM");
    initial.repository = Some("/repo/a".into());
    let create_seq = store
        .write(Call::new(human_author(), "project.create"), move |tx| {
            tx.create_project(&initial)
        })
        .await
        .expect("create DEM")
        .commit
        .expect("create commit")
        .seq;

    store
        .write(Call::new(human_author(), "issue.create"), |tx| {
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "One".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Two".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("create issues");

    store
        .write(Call::new(human_author(), "project.update"), |tx| {
            tx.update_project(
                "DEM",
                &ProjectChanges {
                    name: Some("Renamed project".into()),
                    repository: Some(Some("/repo/a".into())),
                    ..ProjectChanges::default()
                },
            )
        })
        .await
        .expect("same-repo update");
    assert_eq!(
        store
            .read(AsOf::Now, |view| view.bound_since("DEM"))
            .await
            .expect("bound_since"),
        Some(create_seq)
    );

    store
        .write(Call::new(human_author(), "project.update"), |tx| {
            tx.update_project(
                "DEM",
                &ProjectChanges {
                    repository: Some(None),
                    ..ProjectChanges::default()
                },
            )
        })
        .await
        .expect("unbind repo");
    assert_eq!(
        store
            .read(AsOf::Now, |view| view.bound_since("DEM"))
            .await
            .expect("unbound"),
        None
    );

    let rebind_seq = store
        .write(Call::new(human_author(), "project.update"), |tx| {
            tx.update_project(
                "DEM",
                &ProjectChanges {
                    repository: Some(Some("/repo/b".into())),
                    ..ProjectChanges::default()
                },
            )
        })
        .await
        .expect("rebind repo")
        .commit
        .expect("rebind commit")
        .seq;
    assert_eq!(
        store
            .read(AsOf::Now, |view| view.bound_since("DEM"))
            .await
            .expect("rebound"),
        Some(rebind_seq)
    );

    let claim1 = store
        .write(Call::new(human_author(), "issue.claim"), |tx| {
            tx.take_claim(
                "DEM-1",
                r#"{"kind":"agent","name":"a"}"#,
                "a",
                "dem-1-a",
                "/w/a",
                None,
            )
        })
        .await
        .expect("claim 1")
        .commit
        .expect("claim1 commit")
        .seq;
    store
        .write(Call::new(human_author(), "issue.release"), |tx| {
            tx.clear_claim("DEM-1")
        })
        .await
        .expect("release 1");
    assert_eq!(
        store
            .read(AsOf::Now, |view| view.last_claim("DEM-1"))
            .await
            .expect("last claim kept"),
        Some(("dem-1-a".into(), claim1))
    );

    let before_rev = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>(view.issue("DEM-2")?.expect("DEM-2").revision)
        })
        .await
        .expect("before revision");
    let landing_seq = store
        .write(Call::new(human_author(), "git.merged"), |tx| {
            tx.record_git_landing(&GitLanding {
                issue: "DEM-2".into(),
                git_commit: "def5678".into(),
                project: "DEM".into(),
                branch: Some("dem-2-b".into()),
                landed_in: "main".into(),
            })
        })
        .await
        .expect("landing 2")
        .commit
        .expect("landing commit")
        .seq;
    let (landing, revision) = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>((
                view.last_landing("DEM-2")?,
                view.issue("DEM-2")?.expect("DEM-2").revision,
            ))
        })
        .await
        .expect("read landing & revision");
    assert_eq!(landing, Some(landing_seq));
    assert_eq!(revision, before_rev);
}

#[test]
fn permute28_is_bijective_and_unambiguous() {
    let mask = 0x0FFF_FFFFu32;
    let mut seen = BTreeSet::new();
    for seq in (0u32..5000).chain([mask - 2, mask - 1, mask]) {
        let p = permute28(seq);
        assert!(p <= mask);
        assert_eq!(unpermute28(p), seq);
        assert!(seen.insert(p), "duplicate permute28 for {seq}");
    }
}

#[tokio::test]
async fn commit_prefix_resolution_and_collision_returns_unknown_commit() {
    let (dir, path, store) = open_store();
    let c1 = store
        .write(Call::new(human_author(), "project.create"), |tx| {
            tx.create_project(&project("DEM"))
        })
        .await
        .expect("proj")
        .commit
        .expect("commit 1");
    store
        .write(Call::new(human_author(), "issue.create"), |tx| {
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "First".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("issue");

    assert_eq!(
        store
            .read(AsOf::Commit(c1.hash[..7].to_owned()), |view| Ok::<
                _,
                StoreError,
            >(
                view.projects()?.len()
            ))
            .await
            .expect("7-char native prefix"),
        1
    );
    assert!(matches!(
        store
            .read(AsOf::Commit(c1.hash[..6].to_owned()), |view| Ok::<
                _,
                StoreError,
            >(
                view.projects()?.len()
            ))
            .await,
        Err(StoreError::UnknownCommit(_))
    ));
    drop(store);

    let mut bundle_bytes = Vec::new();
    export_store(&path, &mut bundle_bytes).expect("export");
    let mut bundle = Bundle::read_jsonl(bundle_bytes.as_slice()).expect("parse bundle");
    let native_prefix = &c1.hash[..7];
    let diff_char = if &c1.hash[7..8] == "0" { "1" } else { "0" };
    let colliding = format!("{native_prefix}{diff_char}{}", "a".repeat(32));
    bundle.events[1].commit_id = colliding.clone();
    bundle.meta.head_commit_id = Some(colliding.clone());
    let mut mutated_bundle = Vec::new();
    bundle
        .write_jsonl(&mut mutated_bundle)
        .expect("rewrite bundle");

    let imported_path = dir.path().join("colliding.sqlite");
    import_store(mutated_bundle.as_slice(), &imported_path, false).expect("import");

    let imported = Store::open(&imported_path).expect("reopen imported");
    let collided = imported
        .read(AsOf::Commit(native_prefix.to_owned()), |view| {
            view.projects()
        })
        .await;
    assert!(
        matches!(collided, Err(StoreError::UnknownCommit(_))),
        "expected collision on {native_prefix} to return UnknownCommit, got {collided:?}"
    );
    assert_eq!(
        imported
            .read(AsOf::Commit(c1.hash[..8].to_owned()), |view| Ok::<
                _,
                StoreError,
            >(
                view.issues(&IssueFilter::default(), None, 10)?.items.len()
            ))
            .await
            .expect("8-char prefix disambiguates native commit"),
        0
    );
    assert_eq!(
        imported
            .read(AsOf::Commit(colliding[..8].to_owned()), |view| Ok::<
                _,
                StoreError,
            >(
                view.issues(&IssueFilter::default(), None, 10)?.items.len()
            ))
            .await
            .expect("8-char prefix disambiguates imported commit"),
        1
    );
}

#[tokio::test]
async fn as_of_time_binary_search_handles_before_exact_between_and_after_head() {
    let (_dir, _path, store) = open_store();
    let base: Timestamp = "2025-01-01T12:00:00Z".parse().expect("ts");

    store.date_next_commit(base);
    store
        .write(Call::new(human_author(), "project.create"), |tx| {
            tx.create_project(&project("DEM"))
        })
        .await
        .expect("create project");

    store.date_next_commit(base + SignedDuration::from_secs(10));
    store
        .write(Call::new(human_author(), "issue.create"), |tx| {
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "T1".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("create issue");

    for step in 2i64..=6 {
        store.date_next_commit(base + SignedDuration::from_secs(step * 10));
        let title = format!("T{step}");
        store
            .write(Call::new(human_author(), "issue.update"), move |tx| {
                tx.update_fields(
                    "DEM-1",
                    &IssueFields {
                        title: Some(title),
                        ..IssueFields::default()
                    },
                )
            })
            .await
            .expect("update");
    }

    let before = store
        .read(AsOf::Time("2025-01-01T11:59:59Z".into()), |view| {
            Ok::<_, StoreError>((view.projects()?.len(), view.commit().map(str::to_owned)))
        })
        .await
        .expect("before");
    assert_eq!(before, (0, None));

    let exact_3 = store
        .read(AsOf::Time("2025-01-01T12:00:30Z".into()), |view| {
            Ok::<_, StoreError>(view.issue("DEM-1")?.map(|i| i.title))
        })
        .await
        .expect("exact 3");
    assert_eq!(exact_3.as_deref(), Some("T3"));

    let between_2_and_3 = store
        .read(AsOf::Time("2025-01-01T12:00:25Z".into()), |view| {
            Ok::<_, StoreError>(view.issue("DEM-1")?.map(|i| i.title))
        })
        .await
        .expect("between");
    assert_eq!(between_2_and_3.as_deref(), Some("T2"));

    let after_head = store
        .read(AsOf::Time("2025-01-01T12:05:00Z".into()), |view| {
            Ok::<_, StoreError>(view.issue("DEM-1")?.map(|i| i.title))
        })
        .await
        .expect("after head");
    assert_eq!(after_head.as_deref(), Some("T6"));
}

#[tokio::test]
async fn as_of_tiers_cover_live_reverse_snapshot_forward_and_deep_past_oldest() {
    let (_dir, path, store) = open_store();
    store.snapshot_every(5);

    let mut hashes = Vec::new();
    let c1 = store
        .write(Call::new(human_author(), "project.create"), |tx| {
            tx.create_project(&project("DEM"))
        })
        .await
        .expect("proj")
        .commit
        .expect("c1");
    hashes.push(c1.hash);

    let c2 = store
        .write(Call::new(human_author(), "issue.create"), |tx| {
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Step 2".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("issue")
        .commit
        .expect("c2");
    hashes.push(c2.hash);

    for seq in 3..=43 {
        let title = format!("Step {seq}");
        let commit = store
            .write(Call::new(human_author(), "issue.update"), move |tx| {
                tx.update_fields(
                    "DEM-1",
                    &IssueFields {
                        title: Some(title),
                        ..IssueFields::default()
                    },
                )
            })
            .await
            .expect("update")
            .commit
            .expect("commit");
        assert_eq!(commit.seq, seq);
        hashes.push(commit.hash);
    }

    let reader = RusqliteBackend::open_reader(&path).expect("reader");
    let retained: Vec<i64> = reader
        .query("SELECT seq FROM snapshots ORDER BY seq ASC", &[])
        .expect("snapshots query")
        .iter()
        .map(|row| Cells(row).int(0))
        .collect();
    assert_eq!(retained, vec![25, 30, 35, 40]);
    assert_eq!(RETAINED_HOT_SNAPSHOTS, 4);

    let oldest_snapshot = retained[0] as usize;
    let head_seq = 43usize;
    assert!(head_seq - 36 < super::snapshot::REVERSE_PATCH_FAST_PATH_LIMIT as usize);
    for (tier, seq, expected) in [
        ("forward_from_genesis", 3usize, "Step 3"),
        (
            "reverse_past_oldest_snapshot",
            oldest_snapshot - 4,
            "Step 21",
        ),
        ("snapshot_plus_forward", oldest_snapshot + 1, "Step 26"),
        ("reverse_fast_path_from_head", head_seq - 7, "Step 36"),
        ("live_head", head_seq, "Step 43"),
    ] {
        let title = store
            .read(AsOf::Commit(hashes[seq - 1].clone()), |view| {
                Ok::<_, StoreError>(view.issue("DEM-1")?.map(|i| i.title))
            })
            .await
            .expect("read tier");
        assert_eq!(
            title.as_deref(),
            Some(expected),
            "{tier} mismatch at seq {seq}"
        );
    }
    let proj_only = store
        .read(AsOf::Commit(hashes[0].clone()), |view| {
            Ok::<_, StoreError>(view.issue("DEM-1")?.is_some())
        })
        .await
        .expect("seq 1");
    assert!(!proj_only);
}

#[tokio::test]
async fn snapshot_chunks_over_one_mib_and_pruning() {
    let (_dir, path, store) = open_store();
    store.snapshot_every(1);

    store
        .write(Call::new(human_author(), "project.create"), |tx| {
            tx.create_project(&project("DEM"))
        })
        .await
        .expect("proj");

    let chunk_commit = store
        .write(Call::new(human_author(), "issue.bulk"), |tx| {
            const ALPHABET: &[u8] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
            let mut next_token = || {
                let mut s = String::with_capacity(600);
                for _ in 0..60 {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    let mut chunk = state;
                    for _ in 0..10 {
                        s.push(ALPHABET[(chunk as usize) & 63] as char);
                        chunk >>= 6;
                    }
                }
                s
            };
            for i in 0..3500 {
                tx.create_issue(&NewIssue {
                    project: "DEM".into(),
                    title: format!("Issue {i} {}", next_token()),
                    status: "todo".into(),
                    created_by: HUMAN.into(),
                    ..NewIssue::default()
                })?;
            }
            Ok::<_, StoreError>(())
        })
        .await
        .expect("bulk insert")
        .commit
        .expect("bulk commit");

    let reader = RusqliteBackend::open_reader(&path).expect("reader");
    let chunk_count = reader
        .query_one(
            "SELECT chunk_count FROM snapshots WHERE seq = ?",
            &[chunk_commit.seq.into()],
        )
        .expect("query snapshot")
        .map(|r| Cells(&r).int(0))
        .expect("snapshot written");
    assert!(
        chunk_count >= 2,
        "expected > 1 MiB compressed snapshot split across >= 2 chunks, got {chunk_count}"
    );
    let loaded = read_snapshot(&reader, chunk_commit.seq, super::SCHEMA_VERSION, MIGRATIONS)
        .expect("read multi-chunk snapshot")
        .expect("present");
    assert_eq!(loaded.issues.len(), 3500);

    for i in 1..=5 {
        store
            .write(Call::new(human_author(), "issue.update"), move |tx| {
                tx.update_fields(
                    "DEM-1",
                    &IssueFields {
                        title: Some(format!("Trimmed {i}")),
                        ..IssueFields::default()
                    },
                )
            })
            .await
            .expect("trim write");
    }

    let remaining_seqs: Vec<i64> = reader
        .query("SELECT seq FROM snapshots ORDER BY seq ASC", &[])
        .expect("remaining snapshots")
        .iter()
        .map(|r| Cells(r).int(0))
        .collect();
    assert_eq!(remaining_seqs.len(), RETAINED_HOT_SNAPSHOTS);
    assert!(!remaining_seqs.contains(&chunk_commit.seq));
    let orphan_chunks = reader
        .query_one(
            "SELECT count(*) FROM snapshot_chunks WHERE seq = ?",
            &[chunk_commit.seq.into()],
        )
        .expect("orphan check")
        .map(|r| Cells(&r).int(0))
        .unwrap_or(0);
    assert_eq!(orphan_chunks, 0, "pruning must delete old snapshot_chunks");
}

#[tokio::test]
async fn historical_details_notes_links_landings_and_text_search_tiers() {
    let (_dir, _path, store) = open_store();

    let mid = store
        .write(Call::new(human_author(), "setup"), |tx| {
            tx.create_project(&project("DEM"))?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "First".into(),
                status: "in-review".into(),
                description: Some("initial secret phrase".into()),
                acceptance: Some("acc 1".into()),
                labels: vec!["alpha".into()],
                notes: Some("note 1".into()),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            tx.set_imported_links(
                "DEM-1",
                &[ImportedLink {
                    kind: "github".into(),
                    id: "1".into(),
                }],
            )?;
            tx.record_git_landing(&GitLanding {
                issue: "DEM-1".into(),
                git_commit: "aaa1111".into(),
                project: "DEM".into(),
                branch: Some("dem-1-feat".into()),
                landed_in: "main".into(),
            })?;
            tx.hold_merge("DEM-1")?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Second".into(),
                status: "todo".into(),
                description: Some("untouched deep body".into()),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            let id = tx.new_saved_view_id()?;
            tx.replace_saved_views(&[SavedViewRecord {
                id,
                name: "Saved 1".into(),
                project: Some("DEM".into()),
                filter: "status=todo".into(),
            }])
        })
        .await
        .expect("setup")
        .commit
        .expect("mid commit");

    store
        .write(Call::new(human_author(), "mutate"), |tx| {
            tx.update_fields(
                "DEM-1",
                &IssueFields {
                    description: Some(Some("updated secret phrase".into())),
                    acceptance: Some(Some("acc 2".into())),
                    evidence: Some(Some("ev 2".into())),
                    ..IssueFields::default()
                },
            )?;
            tx.set_labels("DEM-1", &["beta".into()])?;
            tx.add_note("DEM-1", "note 2", HUMAN)?;
            tx.set_imported_links(
                "DEM-1",
                &[ImportedLink {
                    kind: "github".into(),
                    id: "2".into(),
                }],
            )?;
            tx.record_git_landing(&GitLanding {
                issue: "DEM-1".into(),
                git_commit: "bbb2222".into(),
                project: "DEM".into(),
                branch: Some("dem-1-feat".into()),
                landed_in: "main".into(),
            })?;
            tx.end_held_merge("DEM-1")?;
            tx.replace_saved_views(&[])
        })
        .await
        .expect("mutate");

    store
        .read(AsOf::Commit(mid.hash), |view| {
            let issue = view.issue("DEM-1")?.expect("DEM-1");
            assert_eq!(issue.description.as_deref(), Some("initial secret phrase"));
            assert_eq!(issue.acceptance.as_deref(), Some("acc 1"));
            assert_eq!(issue.evidence, None);
            assert_eq!(issue.labels, vec!["alpha"]);

            let notes = view.notes("DEM-1", 50)?;
            assert_eq!(
                notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
                vec!["note 1"]
            );
            let links = view.imported_links("DEM-1")?;
            assert_eq!(
                links,
                vec![ImportedLink {
                    kind: "github".into(),
                    id: "1".into()
                }]
            );
            let landings = view.landings_of("DEM-1")?;
            assert_eq!(
                landings
                    .iter()
                    .map(|l| l.git_commit.as_str())
                    .collect::<Vec<_>>(),
                vec!["aaa1111"]
            );
            assert_eq!(view.held_merges()?, vec!["DEM-1"]);
            let saved = view.saved_views()?;
            assert_eq!(saved.views.len(), 1);
            assert_eq!(saved.views[0].name, "Saved 1");

            let live_shortcut = view.issues(
                &IssueFilter {
                    text: Some("untouched deep".into()),
                    ..IssueFilter::default()
                },
                None,
                10,
            )?;
            assert_eq!(
                live_shortcut
                    .items
                    .iter()
                    .map(|i| i.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["DEM-2"]
            );

            let replayed_old = view.issues(
                &IssueFilter {
                    text: Some("initial secret".into()),
                    ..IssueFilter::default()
                },
                None,
                10,
            )?;
            assert_eq!(
                replayed_old
                    .items
                    .iter()
                    .map(|i| i.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["DEM-1"]
            );

            let live_leak = view.issues(
                &IssueFilter {
                    text: Some("updated secret".into()),
                    ..IssueFilter::default()
                },
                None,
                10,
            )?;
            assert!(
                live_leak.items.is_empty(),
                "historical --text leaked live text"
            );
            Ok::<_, StoreError>(())
        })
        .await
        .expect("historical assertions");
}

#[tokio::test]
async fn readiness_graph_tracks_resolved_blockers_and_rolls_back_cleanly() {
    let (_dir, path, store) = open_store();

    store
        .write(Call::new(human_author(), "setup"), |tx| {
            tx.create_project(&project("DEM"))?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Blocked".into(),
                status: "backlog".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Blocker".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Stacked".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            tx.take_claim(
                "DEM-2",
                r#"{"kind":"agent","name":"a"}"#,
                "a",
                "dem-2-a",
                "/w/a",
                None,
            )?;
            tx.add_relation("DEM-2", "blocks", "DEM-1")?;
            tx.add_relation("DEM-3", "stacked-on", "DEM-2")?;
            Ok::<_, StoreError>(())
        })
        .await
        .expect("setup");

    let aborted = store
        .write(Call::new(human_author(), "abort"), |tx| {
            tx.set_status("DEM-2", "done")?;
            tx.add_relation("DEM-1", "blocks", "DEM-3")?;
            Err::<(), StoreError>(StoreError::Closed)
        })
        .await;
    assert!(aborted.is_err());

    let (graph, has_stacked) = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>((view.graph()?, view.has_relation_kind("stacked-on")?))
        })
        .await
        .expect("read cached graph");
    assert!(has_stacked);
    let reader = RusqliteBackend::open_reader(&path).expect("reader");
    let hydrated = ReadinessGraph::hydrate(&reader)
        .expect("hydrate")
        .to_graph();
    assert_eq!(graph, hydrated);

    store
        .write(Call::new(human_author(), "finish"), |tx| {
            tx.clear_claim("DEM-2")?;
            tx.set_status("DEM-2", "done")
        })
        .await
        .expect("resolve blocker");
    let updated_graph = store
        .read(AsOf::Now, |view| view.graph())
        .await
        .expect("read updated graph");
    let dem2 = updated_graph
        .issues
        .iter()
        .find(|n| n.id == "DEM-2")
        .expect("DEM-2");
    assert_eq!(dem2.category.as_deref(), Some("completed"));
    assert_eq!(dem2.last_claim_branch.as_deref(), Some("dem-2-a"));
    assert_eq!(dem2.claim_branch, None);
    let freshly_hydrated = ReadinessGraph::hydrate(&reader)
        .expect("hydrate")
        .to_graph();
    assert_eq!(updated_graph, freshly_hydrated);
}

#[tokio::test]
async fn export_import_verify_and_tamper_detection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let src_path = dir.path().join("src.sqlite");
    let store = Store::open(&src_path).expect("open");
    store
        .write(Call::new(human_author(), "setup"), |tx| {
            tx.create_project(&project("DEM"))?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Exported".into(),
                status: "todo".into(),
                labels: vec!["x".into()],
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            Ok::<_, StoreError>(())
        })
        .await
        .expect("write");
    drop(store);

    let verify_src = verify_store(&src_path).expect("verify src");
    assert!(verify_src.full_replay_verified);
    assert!(verify_src.snapshot_tail_verified);

    let mut bundle = Vec::new();
    let exported = export_store(&src_path, &mut bundle).expect("export");
    assert_eq!(exported.event_count, 1);

    let dst_path = dir.path().join("dst.sqlite");
    let imported = import_store(bundle.as_slice(), &dst_path, false).expect("import");
    assert_eq!(imported.event_count, 1);
    assert_eq!(imported.issue_count, 1);
    assert!(matches!(
        import_store(bundle.as_slice(), &dst_path, false),
        Err(StoreError::StoreExists(_))
    ));
    import_store(bundle.as_slice(), &dst_path, true).expect("force import");
    verify_store(&dst_path).expect("verify dst");

    let backend = RusqliteBackend::open_writer(&dst_path).expect("raw writer");
    backend
        .execute("UPDATE issues SET title = 'Tampered' WHERE id = 1", &[])
        .expect("tamper");
    drop(backend);
    assert!(
        matches!(verify_store(&dst_path), Err(StoreError::Corrupt(_))),
        "tampered live table must fail verification"
    );
}

#[tokio::test]
async fn force_import_removes_stale_sqlite_sidecar_files() {
    let (_dir, src_path, store) = open_store();
    store
        .write(Call::new(human_author(), "project.create"), |tx| {
            tx.create_project(&project("DEM"))
        })
        .await
        .expect("proj");
    drop(store);

    let mut bundle = Vec::new();
    export_store(&src_path, &mut bundle).expect("export");

    let dst_dir = tempfile::tempdir().expect("dst tempdir");
    let dst_path = dst_dir.path().join("workspace.sqlite");
    import_store(bundle.as_slice(), &dst_path, false).expect("initial import");

    let sidecars: Vec<_> = ["-journal", "-wal", "-shm"]
        .into_iter()
        .map(|suffix| std::path::PathBuf::from(format!("{}{suffix}", dst_path.display())))
        .collect();
    for sidecar in &sidecars {
        std::fs::write(sidecar, b"corrupt sidecar bytes").expect("write stale sidecar");
    }

    import_store(bundle.as_slice(), &dst_path, true).expect("force import");
    for sidecar in &sidecars {
        assert!(
            !sidecar.exists(),
            "stale sidecar {} remained",
            sidecar.display()
        );
    }
    let verified = verify_store(&dst_path).expect("verify after sidecar cleanup");
    assert!(verified.full_replay_verified);
    let reopened = Store::open(&dst_path).expect("reopen clean db");
    let projects = reopened
        .read(AsOf::Now, |view| view.projects())
        .await
        .expect("projects");
    assert_eq!(projects.len(), 1);
}

#[tokio::test]
async fn imported_bundle_normalizes_event_timestamps_for_as_of_time() {
    let (dir, src_path, store) = open_store();
    store
        .write(Call::new(human_author(), "project.create"), |tx| {
            tx.create_project(&project("DEM"))
        })
        .await
        .expect("proj");
    store
        .write(Call::new(human_author(), "issue.create"), |tx| {
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Second commit".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("issue");
    drop(store);

    let mut raw_bundle = Vec::new();
    export_store(&src_path, &mut raw_bundle).expect("export");
    let mut bundle = Bundle::read_jsonl(raw_bundle.as_slice()).expect("parse bundle");
    bundle.events[0].at = "2026-03-04T05:06:07Z".to_owned();
    bundle.events[1].at = "2026-03-04T05:06:07.001Z".to_owned();
    let mut normalized_input = Vec::new();
    bundle
        .write_jsonl(&mut normalized_input)
        .expect("encode bundle");

    let imported_path = dir.path().join("imported.sqlite");
    import_store(normalized_input.as_slice(), &imported_path, false).expect("import");

    let imported = Store::open(&imported_path).expect("open imported");
    let at_seq_1 = imported
        .read(AsOf::Time("2026-03-04T05:06:07Z".to_owned()), |view| {
            Ok::<_, StoreError>((
                view.projects()?.len(),
                view.issues(&IssueFilter::default(), None, 10)?.items.len(),
            ))
        })
        .await
        .expect("asOf seq 1");
    assert_eq!(at_seq_1, (1, 0));

    let at_seq_2 = imported
        .read(AsOf::Time("2026-03-04T05:06:07.001Z".to_owned()), |view| {
            Ok::<_, StoreError>((
                view.projects()?.len(),
                view.issues(&IssueFilter::default(), None, 10)?.items.len(),
            ))
        })
        .await
        .expect("asOf seq 2");
    assert_eq!(at_seq_2, (1, 1));
}

#[tokio::test]
async fn history_as_of_resolves_taken_project_key_from_historical_snapshot() {
    let (_dir, _path, store) = open_store();
    let early = store
        .write(Call::new(human_author(), "setup.old"), |tx| {
            tx.create_project(&project("FOO"))?;
            tx.create_issue(&NewIssue {
                project: "FOO".into(),
                title: "Original issue".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("early")
        .commit
        .expect("early commit");

    store
        .write(Call::new(human_author(), "project.rename"), |tx| {
            tx.rename_project("FOO", "BAR", false)
        })
        .await
        .expect("rename");

    store
        .write(Call::new(human_author(), "take.key"), |tx| {
            tx.create_project_taking_key(&project("FOO"), true)?;
            tx.create_issue(&NewIssue {
                project: "FOO".into(),
                title: "Replacement issue".into(),
                status: "todo".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("take key");

    let (old_proj_hist, old_issue_hist, renamed_hist) = store
        .read(AsOf::Commit(early.hash), |view| {
            Ok::<_, StoreError>((
                view.history(&Subject::Project("FOO".into()), None, 20)?,
                view.history(&Subject::Issue("FOO-1".into()), None, 20)?,
                view.history(&Subject::Project("BAR".into()), None, 20)?,
            ))
        })
        .await
        .expect("historical queries");

    assert_eq!(old_proj_hist.items.len(), 2);
    assert!(
        old_proj_hist
            .items
            .iter()
            .all(|item| item.operation == "setup.old")
    );
    assert_eq!(
        old_proj_hist
            .items
            .iter()
            .filter(|item| item.issue.is_none())
            .count(),
        1
    );
    assert_eq!(
        old_proj_hist
            .items
            .iter()
            .filter(|item| item.issue.is_some())
            .count(),
        1
    );
    assert_eq!(old_issue_hist.items.len(), 1);
    assert_eq!(old_issue_hist.items[0].operation, "setup.old");
    assert_eq!(renamed_hist.items, old_proj_hist.items);

    let live_foo_hist = store
        .read(AsOf::Now, |view| {
            view.history(&Subject::Project("FOO".into()), None, 20)
        })
        .await
        .expect("live query");
    assert!(!live_foo_hist.items.is_empty());
    assert!(
        live_foo_hist
            .items
            .iter()
            .all(|item| item.operation == "take.key")
    );
}

fn mark_extra_v2(extra: &str) -> Result<String, StoreError> {
    let mut val: serde_json::Value =
        serde_json::from_str(extra).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert("migrated_tag".into(), serde_json::Value::from(2));
    }
    super::json::canonical("extra", &val.to_string())
}

fn mark_project_obj_extra(project: &mut serde_json::Value) -> Result<(), StoreError> {
    if let Some(extra) = project.get("extra").and_then(|v| v.as_str()) {
        let updated = mark_extra_v2(extra)?;
        project["extra"] = serde_json::Value::String(updated);
    }
    Ok(())
}

fn apply_v2(backend: &dyn SqlBackend) -> Result<(), StoreError> {
    for row in backend.query("SELECT id, extra FROM projects ORDER BY id", &[])? {
        let c = Cells(&row);
        let id = c.int(0);
        let updated = mark_extra_v2(&c.text(1))?;
        backend.execute(
            "UPDATE projects SET extra = ? WHERE id = ?",
            &[updated.into(), id.into()],
        )?;
    }
    Ok(())
}

fn upcast_patch_v2(mut val: serde_json::Value) -> Result<serde_json::Value, StoreError> {
    if let Some(projects) = val.get_mut("projects").and_then(|v| v.as_array_mut()) {
        for p in projects {
            match p.get("op").and_then(|v| v.as_str()) {
                Some("create") | Some("delete") => {
                    if let Some(proj) = p.get_mut("project") {
                        mark_project_obj_extra(proj)?;
                    }
                }
                Some("update") => {
                    if let Some(extra_diff) = p.get_mut("extra").and_then(|v| v.as_object_mut()) {
                        for side in ["before", "after"] {
                            if let Some(raw) = extra_diff.get(side).and_then(|v| v.as_str()) {
                                let marked = mark_extra_v2(raw)?;
                                extra_diff.insert(side.into(), serde_json::Value::String(marked));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(val)
}

fn migrate_snapshot_v2(mut val: serde_json::Value) -> Result<serde_json::Value, StoreError> {
    if let Some(projects) = val.get_mut("projects").and_then(|v| v.as_object_mut()) {
        for proj in projects.values_mut() {
            mark_project_obj_extra(proj)?;
        }
    }
    Ok(val)
}

#[derive(Debug, Clone)]
enum GenOp {
    RenameProject(String),
    CreateIssue(String, Vec<String>),
    UpdateTitle(usize, String),
    SetStatus(usize, &'static str),
    SetLabels(usize, Vec<String>),
    TakeClaim(usize, String),
    ClearClaim(usize),
    AddNote(usize, String),
    AddRelation(usize, usize),
    RemoveRelation(usize, usize),
}

fn arb_op() -> impl Strategy<Value = GenOp> {
    let status = prop_oneof![
        Just("backlog"),
        Just("todo"),
        Just("in-progress"),
        Just("in-review"),
        Just("done"),
    ];
    let labels = prop::collection::vec(
        prop_oneof![
            Just("a".to_owned()),
            Just("b".to_owned()),
            Just("c".to_owned())
        ],
        0..=2,
    );
    prop_oneof![
        "[A-Z]{3,5}".prop_map(GenOp::RenameProject),
        ("[a-z ]{3,12}", labels.clone()).prop_map(|(t, l)| GenOp::CreateIssue(t, l)),
        (0usize..6, "[a-z ]{3,12}").prop_map(|(i, t)| GenOp::UpdateTitle(i, t)),
        (0usize..6, status).prop_map(|(i, s)| GenOp::SetStatus(i, s)),
        (0usize..6, labels).prop_map(|(i, l)| GenOp::SetLabels(i, l)),
        (0usize..6, "[a-z]{3,6}").prop_map(|(i, b)| GenOp::TakeClaim(i, b)),
        (0usize..6).prop_map(GenOp::ClearClaim),
        (0usize..6, "[a-z]{3,10}").prop_map(|(i, n)| GenOp::AddNote(i, n)),
        (0usize..6, 0usize..6).prop_map(|(a, b)| GenOp::AddRelation(a, b)),
        (0usize..6, 0usize..6).prop_map(|(a, b)| GenOp::RemoveRelation(a, b)),
    ]
}

async fn run_op(store: &Store, op: GenOp, known_issues: &mut Vec<String>, proj_key: &mut String) {
    let pick = |idx: usize, issues: &[String]| -> Option<String> {
        if issues.is_empty() {
            None
        } else {
            Some(issues[idx % issues.len()].clone())
        }
    };
    match op {
        GenOp::RenameProject(new_key) => {
            let cur = proj_key.clone();
            let nk = new_key.clone();
            if store
                .write(Call::new(human_author(), "project.rename"), move |tx| {
                    tx.rename_project(&cur, &nk, false).map(|_| ())
                })
                .await
                .is_ok()
            {
                *proj_key = new_key;
            }
        }
        GenOp::CreateIssue(title, labels) => {
            let pk = proj_key.clone();
            let res = store
                .write(Call::new(human_author(), "issue.create"), move |tx| {
                    tx.create_issue(&NewIssue {
                        project: pk,
                        title,
                        status: "todo".into(),
                        labels,
                        created_by: HUMAN.into(),
                        ..NewIssue::default()
                    })
                })
                .await;
            if let Ok(written) = res
                && let super::IssueCreated::Created(id) = written.value
            {
                known_issues.push(id);
            }
        }
        GenOp::UpdateTitle(idx, title) => {
            if let Some(id) = pick(idx, known_issues) {
                let _ = store
                    .write(Call::new(human_author(), "issue.update"), move |tx| {
                        tx.update_fields(
                            &id,
                            &IssueFields {
                                title: Some(title),
                                ..IssueFields::default()
                            },
                        )
                    })
                    .await;
            }
        }
        GenOp::SetStatus(idx, status) => {
            if let Some(id) = pick(idx, known_issues) {
                let _ = store
                    .write(Call::new(human_author(), "issue.update"), move |tx| {
                        tx.set_status(&id, status)
                    })
                    .await;
            }
        }
        GenOp::SetLabels(idx, labels) => {
            if let Some(id) = pick(idx, known_issues) {
                let _ = store
                    .write(Call::new(human_author(), "issue.update"), move |tx| {
                        tx.set_labels(&id, &labels)
                    })
                    .await;
            }
        }
        GenOp::TakeClaim(idx, branch) => {
            if let Some(id) = pick(idx, known_issues) {
                let _ = store
                    .write(Call::new(human_author(), "issue.claim"), move |tx| {
                        tx.take_claim(
                            &id,
                            r#"{"kind":"agent","name":"a"}"#,
                            "a",
                            &branch,
                            "/w/a",
                            None,
                        )
                    })
                    .await;
            }
        }
        GenOp::ClearClaim(idx) => {
            if let Some(id) = pick(idx, known_issues) {
                let _ = store
                    .write(Call::new(human_author(), "issue.release"), move |tx| {
                        tx.clear_claim(&id)
                    })
                    .await;
            }
        }
        GenOp::AddNote(idx, text) => {
            if let Some(id) = pick(idx, known_issues) {
                let _ = store
                    .write(Call::new(human_author(), "issue.note"), move |tx| {
                        tx.add_note(&id, &text, HUMAN)
                    })
                    .await;
            }
        }
        GenOp::AddRelation(a, b) => {
            if let (Some(src), Some(tgt)) = (pick(a, known_issues), pick(b, known_issues))
                && src != tgt
            {
                let _ = store
                    .write(Call::new(human_author(), "issue.link"), move |tx| {
                        tx.add_relation(&src, "blocks", &tgt)
                    })
                    .await;
            }
        }
        GenOp::RemoveRelation(a, b) => {
            if let (Some(src), Some(tgt)) = (pick(a, known_issues), pick(b, known_issues)) {
                let _ = store
                    .write(Call::new(human_author(), "issue.unlink"), move |tx| {
                        tx.remove_relation(&src, "blocks", &tgt)
                    })
                    .await;
            }
        }
    }
}

fn synthetic_v1_v2_migrations() -> (Vec<Migration>, Vec<Migration>) {
    let v1_migrations = MIGRATIONS[..1].to_vec();
    let mut v2_migrations = v1_migrations.clone();
    v2_migrations.push(Migration {
        version: 2,
        name: "tag projects v2",
        apply: apply_v2,
        upcast_patch: upcast_patch_v2,
        migrate_snapshot: migrate_snapshot_v2,
    });
    (v1_migrations, v2_migrations)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn replay_equivalence_across_synthetic_v1_to_v2_migration(
        pre_ops in prop::collection::vec(arb_op(), 3..=10),
        post_ops in prop::collection::vec(arb_op(), 2..=8),
    ) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async move {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("workspace.sqlite");
            let (v1_migrations, v2_migrations) = synthetic_v1_v2_migrations();

            let store_v1 = Store::open_with(&path, &v1_migrations).expect("open v1");
            store_v1.snapshot_every(2);
            let mut known = Vec::new();
            let mut cur_proj = "DEM".to_owned();
            store_v1
                .write(Call::new(human_author(), "project.create"), |tx| {
                    tx.create_project(&project("DEM"))
                })
                .await
                .expect("create DEM");

            let mut expected_v1_snaps: BTreeMap<i64, _> = BTreeMap::new();
            let snap_now = |s: &Store| {
                let reader = RusqliteBackend::open_reader(s.path()).expect("reader");
                super::snapshot::read_live_slim_state(&reader).expect("live slim")
            };
            let init_snap = snap_now(&store_v1);
            expected_v1_snaps.insert(init_snap.seq, init_snap);

            for op in pre_ops {
                run_op(&store_v1, op, &mut known, &mut cur_proj).await;
                let s = snap_now(&store_v1);
                expected_v1_snaps.insert(s.seq, s);
            }
            drop(store_v1);

            let store_v2 = Store::open_with(&path, &v2_migrations).expect("upgrade to v2");
            store_v2.snapshot_every(2);
            let mut expected_v2_snaps = BTreeMap::new();
            for (seq, mut s) in expected_v1_snaps {
                for proj in s.projects.values_mut() {
                    proj.extra = mark_extra_v2(&proj.extra).expect("mark oracle");
                }
                s.schema_version = 2;
                expected_v2_snaps.insert(seq, s);
            }
            let post_mig = snap_now(&store_v2);
            expected_v2_snaps.insert(post_mig.seq, post_mig);

            for op in post_ops {
                run_op(&store_v2, op, &mut known, &mut cur_proj).await;
                let s = snap_now(&store_v2);
                expected_v2_snaps.insert(s.seq, s);
            }

            let reader = RusqliteBackend::open_reader(&path).expect("reader");
            let head_seq = expected_v2_snaps.keys().copied().max().unwrap_or(0);
            for (seq, expected) in &expected_v2_snaps {
                let replayed = load_snapshot_at(&reader, *seq, head_seq, 2, &v2_migrations)
                    .expect("load_snapshot_at across v1->v2");
                assert_eq!(&replayed, expected, "mismatch at seq {seq}");
            }

            drop(reader);
            drop(store_v2);
            let raw = RusqliteBackend::open_writer(&path).expect("writer");
            prune_hot_snapshots(&raw, 0).expect("clear snapshots");
            for (seq, expected) in &expected_v2_snaps {
                let replayed = load_snapshot_at(&raw, *seq, head_seq, 2, &v2_migrations)
                    .expect("load_snapshot_at from seq 0 across v1->v2");
                assert_eq!(&replayed, expected, "seq-0 replay mismatch at seq {seq}");
            }
        });
    }
}

struct CountingSqlBackend {
    inner: RusqliteBackend,
    rows_read: std::sync::atomic::AtomicUsize,
}

impl SqlBackend for CountingSqlBackend {
    fn query(
        &self,
        sql: &str,
        params: &[super::backend::SqlValue],
    ) -> Result<Vec<super::backend::SqlRow>, StoreError> {
        let rows = self.inner.query(sql, params)?;
        self.rows_read
            .fetch_add(rows.len(), std::sync::atomic::Ordering::SeqCst);
        Ok(rows)
    }

    fn query_one(
        &self,
        sql: &str,
        params: &[super::backend::SqlValue],
    ) -> Result<Option<super::backend::SqlRow>, StoreError> {
        let row = self.inner.query_one(sql, params)?;
        if row.is_some() {
            self.rows_read
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(row)
    }

    fn execute(&self, sql: &str, params: &[super::backend::SqlValue]) -> Result<usize, StoreError> {
        self.inner.execute(sql, params)
    }

    fn execute_batch(&self, sql: &str) -> Result<(), StoreError> {
        self.inner.execute_batch(sql)
    }

    fn last_insert_rowid(&self) -> i64 {
        self.inner.last_insert_rowid()
    }

    fn run_in_transaction(
        &self,
        work: &mut dyn FnMut(&dyn SqlBackend) -> Result<(), super::backend::TxFailure>,
    ) -> Result<(), StoreError> {
        self.inner.run_in_transaction(work)
    }
}

#[tokio::test]
async fn readiness_graph_live_queries_match_sql_and_bound_row_reads() {
    use quadratique_core::store::{AssigneeFilter, ClaimFilter, StoreCore, View};
    use std::sync::atomic::Ordering;

    let (dir, path, store) = open_store();
    for key in ["ALP", "BET"] {
        create(&store, key).await.expect("create project");
    }

    type SeedSpec<'a> = (
        &'a str,
        &'a str,
        &'a str,
        f64,
        Option<&'a str>,
        Option<&'a str>,
    );
    let specs: &[SeedSpec<'_>] = &[
        ("ALP", "backlog item", "backlog", -0.0, None, None),
        (
            "ALP",
            "started item",
            "in-progress",
            0.0,
            Some(r#"{"kind":"human"}"#),
            Some("feat-a"),
        ),
        (
            "ALP",
            "human decision",
            "todo",
            0.0,
            Some(r#"{"kind":"human","user":"usr_1"}"#),
            None,
        ),
        (
            "ALP",
            "agent todo",
            "todo",
            1.0,
            Some(r#"{"kind":"agent","role":"dev"}"#),
            None,
        ),
        (
            "BET",
            "completed claimed",
            "done",
            0.0,
            None,
            Some("feat-b"),
        ),
        (
            "BET",
            "in review",
            "in-review",
            2.0,
            Some(r#"{"kind":"human"}"#),
            None,
        ),
    ];

    for (proj, title, status, order, assignee, branch) in specs {
        let proj = (*proj).to_owned();
        let title = (*title).to_owned();
        let status = (*status).to_owned();
        let order = *order;
        let assignee = assignee.map(str::to_owned);
        let branch = branch.map(str::to_owned);
        store
            .write(Call::new(human_author(), "issue.create"), move |tx| {
                let created = tx.create_issue(&NewIssue {
                    project: proj,
                    title,
                    status,
                    assignee,
                    order: Some(order),
                    created_by: HUMAN.into(),
                    ..NewIssue::default()
                })?;
                if let Some(branch) = branch {
                    tx.take_claim(created.id(), HUMAN, "sam", &branch, "/tmp", None)?;
                }
                Ok::<_, StoreError>(())
            })
            .await
            .expect("seed issue");
    }

    let sql_reader = RusqliteBackend::open_reader(&path).expect("reader");
    let filters = [
        IssueFilter::default(),
        IssueFilter {
            project: Some("BET".into()),
            ..IssueFilter::default()
        },
        IssueFilter {
            claim: Some(ClaimFilter::Any),
            ..IssueFilter::default()
        },
        IssueFilter {
            assignee: Some(AssigneeFilter::AnyHuman),
            columns: vec![ColumnFilter {
                column: IssueColumn::Category,
                none_of: true,
                values: vec![json!("completed"), json!("canceled")],
            }],
            ..IssueFilter::default()
        },
        IssueFilter {
            columns: vec![ColumnFilter {
                column: IssueColumn::Category,
                none_of: false,
                values: vec![json!("started")],
            }],
            ..IssueFilter::default()
        },
    ];

    for filter in &filters {
        for limit in [2usize, 100] {
            let mut cursor: Option<String> = None;
            loop {
                let f = filter.clone();
                let c = cursor.clone();
                let cached = store
                    .read(AsOf::Now, move |v| v.issues(&f, c.as_deref(), limit))
                    .await
                    .expect("cached query");
                let direct_view = View::resolve(
                    &sql_reader,
                    None,
                    MIGRATIONS.len() as i64,
                    MIGRATIONS,
                    &AsOf::Now,
                )
                .expect("direct view");
                let direct = direct_view
                    .issues(filter, cursor.as_deref(), limit)
                    .expect("direct query");
                assert_eq!(cached.items, direct.items, "mismatch on {filter:?}");
                assert_eq!(cached.next_cursor, direct.next_cursor);
                cursor = cached.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
        }
    }

    let empty_filter = IssueFilter {
        project: Some("NONEXISTENT".into()),
        ..IssueFilter::default()
    };
    let bad_cursor_err = store
        .read(AsOf::Now, move |v| {
            v.issues(&empty_filter, Some("not-a-cursor"), 10)
        })
        .await
        .expect_err("invalid cursor must still error when empty");
    assert!(matches!(bad_cursor_err, StoreError::BadCursor));
    drop(sql_reader);
    drop(store);

    let budget_path = dir.path().join("budget.sqlite");
    let backend = CountingSqlBackend {
        inner: RusqliteBackend::open_writer(&budget_path).expect("budget writer"),
        rows_read: std::sync::atomic::AtomicUsize::new(0),
    };
    let mut core = StoreCore::open(backend, &budget_path, MIGRATIONS).expect("core open");
    core.write(&Call::new(human_author(), "project.create"), |tx| {
        tx.create_project(&project("BIG"))
    })
    .expect("project");
    core.write(&Call::new(human_author(), "issue.bulk"), |tx| {
        for i in 0..1000 {
            let is_active = i < 5;
            tx.create_issue(&NewIssue {
                project: "BIG".into(),
                title: format!("Issue {i}"),
                status: if is_active { "in-progress" } else { "backlog" }.into(),
                assignee: is_active.then(|| r#"{"kind":"human"}"#.into()),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
        }
        Ok::<_, StoreError>(())
    })
    .expect("seed 1000 issues");

    core.backend().rows_read.store(0, Ordering::SeqCst);
    for filter in [
        IssueFilter {
            claim: Some(ClaimFilter::Any),
            ..IssueFilter::default()
        },
        IssueFilter {
            assignee: Some(AssigneeFilter::AnyHuman),
            columns: vec![ColumnFilter {
                column: IssueColumn::Category,
                none_of: true,
                values: vec![json!("completed"), json!("canceled")],
            }],
            ..IssueFilter::default()
        },
        IssueFilter {
            columns: vec![ColumnFilter {
                column: IssueColumn::Category,
                none_of: false,
                values: vec![json!("started")],
            }],
            ..IssueFilter::default()
        },
    ] {
        let _page = core
            .read(&AsOf::Now, |v| v.issues(&filter, None, 100))
            .expect("/now query");
    }
    let now_rows_read = core.backend().rows_read.swap(0, Ordering::SeqCst);
    assert!(
        now_rows_read <= 20,
        "expected bounded /now rows read on 1000-issue store, got {now_rows_read}"
    );

    let all_page = core
        .read(&AsOf::Now, |v| v.issues(&IssueFilter::default(), None, 50))
        .expect("/all page");
    assert_eq!(all_page.items.len(), 50);
    assert!(all_page.next_cursor.is_some());
    let all_rows_read = core.backend().rows_read.load(Ordering::SeqCst);
    assert!(
        all_rows_read <= 55,
        "expected paginated /all rows read <= 55, got {all_rows_read}"
    );
}

#[test]
fn fresh_v2_store_initializes_empty_and_imports_v1_and_v2_bundles_cleanly() {
    use quadratique_core::store::migrate::schema_version;
    use quadratique_core::store::transfer::{export_backend_bytes_with, prepare_import_bytes_with};
    use quadratique_core::store::{StoreCore, read_head_seq};

    let (v1_migrations, v2_migrations) = synthetic_v1_v2_migrations();

    let dir = tempfile::tempdir().expect("tempdir");

    let v1_path = dir.path().join("v1.sqlite");
    let mut v1_core = StoreCore::open(
        RusqliteBackend::open_writer(&v1_path).expect("v1 writer"),
        &v1_path,
        &v1_migrations,
    )
    .expect("open v1");
    v1_core
        .write(&Call::new(human_author(), "project.create"), |tx| {
            tx.create_project(&project("MIG"))
        })
        .expect("create MIG");
    v1_core
        .write(&Call::new(human_author(), "issue.create"), |tx| {
            tx.create_issue(&NewIssue {
                project: "MIG".into(),
                title: "Exported from v1".into(),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })
        })
        .expect("create MIG-1");
    let (v1_bundle_bytes, v1_export) = v1_core.export_bundle(false).expect("export v1");
    assert_eq!(v1_export.schema_version, 1);
    assert_eq!(v1_export.event_count, 2);

    let tampered_v1 = String::from_utf8(v1_bundle_bytes.clone())
        .expect("utf8")
        .replacen("\"Exported from v1\"", "\"Tampered state title\"", 1);
    let tamper_err = prepare_import_bytes_with(tampered_v1.as_bytes(), false, 2, &v2_migrations)
        .expect_err("tampered v1 bundle state must be rejected during v1->v2 upcast");
    assert!(
        tamper_err
            .to_string()
            .contains("does not match upcasted bundle state"),
        "unexpected error: {tamper_err}"
    );

    let fresh_v2_path = dir.path().join("fresh-v2.sqlite");
    let mut fresh_v2 = StoreCore::open(
        RusqliteBackend::open_writer(&fresh_v2_path).expect("fresh v2 writer"),
        &fresh_v2_path,
        &v2_migrations,
    )
    .expect("open fresh v2");
    assert_eq!(
        schema_version(fresh_v2.backend()).expect("schema version"),
        2
    );
    assert_eq!(
        read_head_seq(fresh_v2.backend()).expect("head seq"),
        0,
        "fresh v2 store must start with 0 events so non-force import succeeds"
    );

    let upcasted_v1_bundle = prepare_import_bytes_with(&v1_bundle_bytes, false, 2, &v2_migrations)
        .expect("upcast v1 bundle to v2");
    assert_eq!(upcasted_v1_bundle.meta.schema_version, 2);
    assert_eq!(upcasted_v1_bundle.state.schema_version, 2);
    let import_report = fresh_v2
        .import_bundle(&upcasted_v1_bundle, false)
        .expect("non-force import into fresh v2 store succeeds");
    assert_eq!(import_report.schema_version, 2);
    assert_eq!(import_report.event_count, 2);
    assert_eq!(
        fresh_v2
            .verify()
            .expect("verify upcasted v2 store")
            .schema_version,
        2
    );
    let imported_projects = fresh_v2
        .read(&AsOf::Now, |view| view.projects())
        .expect("read imported projects");
    assert_eq!(
        imported_projects[0].extra,
        mark_extra_v2("{}").expect("expected v2 extra")
    );

    let (v2_bundle_bytes, v2_export) = fresh_v2.export_bundle(true).expect("export v2 bundle");
    assert_eq!(v2_export.schema_version, 2);
    let v2_roundtrip = prepare_import_bytes_with(&v2_bundle_bytes, true, 2, &v2_migrations)
        .expect("parse v2 bundle");
    assert_eq!(v2_roundtrip.meta.schema_version, 2);

    let mut v3_bundle_bytes = Vec::new();
    let (v3_bytes, _) = export_backend_bytes_with(
        fresh_v2.backend(),
        2,
        3,
        &[
            v2_migrations[0],
            v2_migrations[1],
            Migration {
                version: 3,
                name: "noop v3",
                apply: |_| Ok(()),
                upcast_patch: Ok,
                migrate_snapshot: Ok,
            },
        ],
        false,
    )
    .expect("export synthetic v3");
    v3_bundle_bytes.extend_from_slice(&v3_bytes);
    let err = prepare_import_bytes_with(&v3_bundle_bytes, false, 2, &v2_migrations)
        .expect_err("v3 bundle must be rejected by v2 binary");
    assert!(
        err.to_string()
            .contains("unsupported bundle schema_version 3"),
        "unexpected error: {err}"
    );
}

#[test]
fn schema_integrity_and_hot_query_explain_plans() {
    use quadratique_core::store::StoreCore;
    use quadratique_core::store::backend::SqlValue;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("plans.sqlite");
    let mut core = StoreCore::open(
        RusqliteBackend::open_writer(&path).expect("writer"),
        &path,
        MIGRATIONS,
    )
    .expect("open store");
    core.write(&Call::new(human_author(), "project.create"), |tx| {
        tx.create_project(&project("PLN"))
    })
    .expect("create project");
    core.write(&Call::new(human_author(), "issue.bulk"), |tx| {
        let parent = tx.create_issue(&NewIssue {
            project: "PLN".into(),
            title: "Parent".into(),
            client_key: Some("ck-parent".into()),
            created_by: HUMAN.into(),
            ..NewIssue::default()
        })?;
        for i in 0..100 {
            let child = tx.create_issue(&NewIssue {
                project: "PLN".into(),
                title: format!("Issue {i}"),
                parent: (i < 5).then(|| parent.id().to_owned()),
                client_key: Some(format!("ck-{i}")),
                created_by: HUMAN.into(),
                ..NewIssue::default()
            })?;
            if i == 0 {
                tx.add_note(child.id(), "note", HUMAN)?;
                tx.add_relation(child.id(), "blocks", parent.id())?;
            }
        }
        Ok::<_, StoreError>(())
    })
    .expect("seed issues");

    let backend = core.backend();
    for i in 0..30 {
        let uid = format!("usr_{}", i % 5);
        let ts = format!("2026-01-{:02}T00:00:00Z", (i % 28) + 1);
        backend
            .execute(
                "INSERT INTO oauth_sessions (id, user_id, token_hash, created_at, expires_at, last_seen_at) \
                 VALUES (?1, ?2, ?3, ?4, ?4, ?4)",
                &[
                    SqlValue::Text(format!("sess_{i}")),
                    SqlValue::Text(uid.clone()),
                    SqlValue::Text(format!("sess_hash_{i}")),
                    SqlValue::Text(ts.clone()),
                ],
            )
            .expect("seed oauth_sessions");
        backend
            .execute(
                "INSERT INTO auth_tokens (id, user_id, label, token_hash, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                &[
                    SqlValue::Text(format!("tok_{i}")),
                    SqlValue::Text(uid.clone()),
                    SqlValue::Text(format!("lbl-{i}")),
                    SqlValue::Text(format!("tok_hash_{i}")),
                    SqlValue::Text(ts.clone()),
                ],
            )
            .expect("seed auth_tokens");
        backend
            .execute(
                "INSERT INTO ws_tickets (id, token_hash, principal_kind, principal_id, token_id, actor_name, expires_at) \
                 VALUES (?1, ?2, 'user', ?3, ?4, 'alice', ?5)",
                &[
                    SqlValue::Text(format!("wst_{i}")),
                    SqlValue::Text(format!("wst_hash_{i}")),
                    SqlValue::Text(uid.clone()),
                    SqlValue::Text(format!("tok_{i}")),
                    SqlValue::Text(ts.clone()),
                ],
            )
            .expect("seed ws_tickets");
        backend
            .execute(
                "INSERT INTO device_codes (device_code_hash, user_code, status, user_id, interval_secs, created_at, expires_at) \
                 VALUES (?1, ?2, 'pending', ?3, 5, ?4, ?4)",
                &[
                    SqlValue::Text(format!("dc_hash_{i}")),
                    SqlValue::Text(format!("CODE-{i:04}")),
                    SqlValue::Text(uid),
                    SqlValue::Text(ts.clone()),
                ],
            )
            .expect("seed device_codes");
        backend
            .execute(
                "INSERT INTO webhook_deliveries (forge, delivery_id, received_at) VALUES ('github', ?1, ?2)",
                &[SqlValue::Text(format!("deliv_{i}")), SqlValue::Text(ts)],
            )
            .expect("seed webhook_deliveries");
    }
    backend
        .execute("ANALYZE", &[])
        .expect("analyze tables for query planner");

    let integrity = backend
        .query_one("PRAGMA integrity_check", &[])
        .expect("integrity_check")
        .expect("row");
    assert_eq!(Cells(&integrity).text(0), "ok");
    let fk_violations = backend
        .query("PRAGMA foreign_key_check", &[])
        .expect("foreign_key_check");
    assert!(fk_violations.is_empty(), "{fk_violations:?}");

    let explain = |sql: &str, params: &[SqlValue]| -> String {
        backend
            .query(&format!("EXPLAIN QUERY PLAN {sql}"), params)
            .unwrap_or_else(|e| panic!("EXPLAIN failed for {sql}: {e}"))
            .iter()
            .map(|row| Cells(row).text(3))
            .collect::<Vec<_>>()
            .join(" | ")
    };

    let indexed_lookups: &[(&str, Vec<SqlValue>, &str)] = &[
        (
            "SELECT id FROM issues WHERE project_id = ?1 AND number = ?2",
            vec![SqlValue::Integer(1), SqlValue::Integer(1)],
            "SEARCH issues USING",
        ),
        (
            "SELECT id FROM issues WHERE parent_id = ?1",
            vec![SqlValue::Integer(1)],
            "INDEX issues_by_parent",
        ),
        (
            "SELECT id FROM issues WHERE client_key = ?1",
            vec![SqlValue::Text("ck-parent".into())],
            "INDEX issues_by_client_key",
        ),
        (
            "SELECT id FROM issues ORDER BY sort_order, project_id, number LIMIT 50",
            vec![],
            "USING COVERING INDEX issues_by_order",
        ),
        (
            "SELECT source_id FROM relations WHERE target_id = ?1",
            vec![SqlValue::Integer(1)],
            "INDEX relations_by_target",
        ),
        (
            "SELECT number, text FROM notes WHERE issue_id = ?1 ORDER BY number",
            vec![SqlValue::Integer(2)],
            "SEARCH notes USING PRIMARY KEY",
        ),
        (
            "SELECT seq FROM event_subjects WHERE issue_id = ?1",
            vec![SqlValue::Integer(1)],
            "SEARCH event_subjects USING PRIMARY KEY",
        ),
        (
            "SELECT seq FROM event_project_subjects WHERE project_id = ?1",
            vec![SqlValue::Integer(1)],
            "SEARCH event_project_subjects USING PRIMARY KEY",
        ),
        (
            "SELECT id FROM oauth_sessions WHERE token_hash = ?1",
            vec![SqlValue::Text("hash".into())],
            "SEARCH oauth_sessions USING",
        ),
        (
            "SELECT id FROM oauth_sessions WHERE user_id = ?1",
            vec![SqlValue::Text("usr_1".into())],
            "INDEX oauth_sessions_by_user",
        ),
        (
            "SELECT id FROM oauth_sessions WHERE expires_at < ?1",
            vec![SqlValue::Text("2026-01-01T00:00:00Z".into())],
            "INDEX oauth_sessions_expires",
        ),
        (
            "SELECT id FROM auth_tokens WHERE token_hash = ?1",
            vec![SqlValue::Text("hash".into())],
            "SEARCH auth_tokens USING",
        ),
        (
            "SELECT id FROM auth_tokens WHERE user_id = ?1",
            vec![SqlValue::Text("usr_1".into())],
            "INDEX auth_tokens_by_user",
        ),
        (
            "SELECT id FROM ws_tickets WHERE token_hash = ?1",
            vec![SqlValue::Text("hash".into())],
            "SEARCH ws_tickets USING",
        ),
        (
            "SELECT id FROM ws_tickets WHERE token_id = ?1",
            vec![SqlValue::Text("tok_1".into())],
            "INDEX ws_tickets_by_token",
        ),
        (
            "SELECT device_code_hash FROM device_codes WHERE user_code = ?1",
            vec![SqlValue::Text("ABCD-EFGH".into())],
            "SEARCH device_codes USING",
        ),
        (
            "SELECT device_code_hash FROM device_codes WHERE user_id = ?1",
            vec![SqlValue::Text("usr_1".into())],
            "INDEX device_codes_by_user",
        ),
        (
            "SELECT delivery_id FROM webhook_deliveries WHERE received_at < ?1",
            vec![SqlValue::Text("2026-01-01T00:00:00Z".into())],
            "INDEX webhook_deliveries_received",
        ),
    ];

    for (sql, params, expected_plan) in indexed_lookups {
        let plan = explain(sql, params);
        assert!(
            plan.contains(expected_plan),
            "unexpected query plan for `{sql}`:\n  got: {plan}\n  expected to contain: {expected_plan}"
        );
        if !sql.contains("ORDER BY sort_order") {
            assert!(
                plan.contains("SEARCH "),
                "point/range lookup `{sql}` must use SEARCH, got: {plan}"
            );
        }
        assert!(
            !plan.contains("USE TEMP B-TREE FOR ORDER BY"),
            "query `{sql}` regressed to a temp B-tree sort: {plan}"
        );
    }
}
