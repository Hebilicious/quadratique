use super::{
    AsOf, Author, Call, ColumnFilter, IssueColumn, NewIssue, Project, Store, StoreError, Subject,
    Workflow, WorkflowStatus,
};

fn project(key: &str) -> Project {
    Project {
        key: key.into(),
        name: format!("Project {key}"),
        repository: None,
        default_branch: "main".into(),
        extra: "{}".into(),
        workflow: Workflow {
            statuses: vec![WorkflowStatus {
                key: "todo".into(),
                name: "Todo".into(),
                category: "unstarted".into(),
            }],
            moves: r#"{"claim":"todo","review":"todo","merge":"todo","release":"todo"}"#.into(),
        },
        ..Project::default()
    }
}

async fn create(store: &Store, key: &str) -> Result<Option<String>, StoreError> {
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#)?;
    let project = project(key);
    let written = store
        .write(Call::new(author, "project.create"), move |tx| {
            tx.create_project(&project)
        })
        .await?;
    Ok(written.commit.map(|commit| commit.hash))
}

#[tokio::test]
async fn a_commit_whose_indexing_fails_once_reaches_the_history_and_the_subscribers() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let store = Store::open(directory.path().join("workspace.db")).expect("the store opens");
    let mut commits = store.subscribe();

    store.fail_next_index();
    let written = create(&store, "DEM").await;

    let history = store
        .read(AsOf::Now, |view| view.history(&Subject::Board, None, 10))
        .await
        .expect("the history is readable");
    let hash = written
        .expect("the durable write succeeds")
        .expect("a commit");
    assert_eq!(
        history.items.first().map(|change| &change.commit),
        Some(&hash)
    );
    let published = commits
        .try_recv()
        .expect("the commit reached the subscriber");
    assert_eq!(published.hash, hash);
    assert_eq!(published.projects, vec!["DEM".to_owned()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_never_sees_a_commit_that_its_history_does_not_list_yet() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let store = Store::open(directory.path().join("workspace.db")).expect("the store opens");
    create(&store, "DEM")
        .await
        .expect("the first project is created");
    let (sealed, resume) = store.pause_after_next_seal();
    let writing = tokio::spawn({
        let store = store.clone();
        async move { create(&store, "ABC").await }
    });
    tokio::task::spawn_blocking(move || sealed.recv_timeout(std::time::Duration::from_secs(60)))
        .await
        .expect("the wait for the seal ends")
        .expect("the write is sealed");

    let seen = store
        .read(AsOf::Now, |view| {
            let project = view.project("ABC")?.is_some();
            let history = view.history(&Subject::Project("ABC".into()), None, 10)?;
            Ok::<_, StoreError>((project, !history.items.is_empty()))
        })
        .await;
    resume.send(()).expect("the writer waits");
    writing
        .await
        .expect("the write's task ends")
        .expect("the second project is created");

    let (project, listed) = seen.expect("the read succeeds");
    assert_eq!(
        project, listed,
        "the read sees the project: {project}, its history lists the commit: {listed}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_made_before_notes_were_a_list_keeps_its_notes_text_as_the_first_note() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(BEFORE_IMPORTED_ISSUES)).expect("the store opens");
    legacy_create(&store, "DEM").await;
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author, "issue.create"), |tx| {
            tx.connection.execute_batch(
                "UPDATE projects SET next_number = 2 WHERE key = 'DEM'; \
                 INSERT INTO issues (id, project, number, title, status, priority, sort_order, \
                 notes, created_by, created_at, updated_at) \
                 VALUES ('DEM-1', 'DEM', 1, 'Old issue', 'todo', 0, 1.0, 'Written before the list.', \
                 '{\"kind\":\"human\",\"name\":\"sam\"}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'); \
                 DROP TABLE notes; PRAGMA user_version = 0",
            )?;
            Ok::<_, StoreError>(())
        })
        .await
        .expect("an issue as a store before the change wrote it");
    let before = newest_commit(&store).await;
    drop(store);

    let store = Store::open(&path).expect("the store made before the change opens");

    let notes = store
        .read(AsOf::Now, |view| view.notes("DEM-1", 50))
        .await
        .expect("the notes");
    let texts: Vec<&str> = notes.iter().map(|note| note.text.as_str()).collect();
    assert_eq!(texts, ["Written before the list."]);
    let then = store
        .read(AsOf::Commit(before), |view| view.notes("DEM-1", 50))
        .await
        .expect("the notes as of a commit before the change");
    assert!(then.is_empty(), "{then:?}");
}

#[tokio::test]
async fn a_store_made_before_findings_opens_with_issues_that_have_no_source_and_takes_one() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(BEFORE_STABLE_IDS)).expect("the store opens");
    legacy_create(&store, "DEM").await;
    legacy_issue(&store, "DEM", "Old issue").await;
    raw(
        &store,
        "DROP TABLE sources; DROP TABLE imported_links; DROP TABLE imported_relations; \
         PRAGMA user_version = 0",
    )
    .await;
    let before = store
        .read(AsOf::Now, |view| view.history(&Subject::Board, None, 1))
        .await
        .expect("the history")
        .items[0]
        .commit
        .clone();
    drop(store);

    let store = Store::open(&path).expect("the store made before the change opens");

    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author, "issue.import"), |tx| {
            tx.set_source("DEM-1", "linter", "L204 f:49f3eaf2628a1f35")
        })
        .await
        .expect("the old issue takes a source");
    let now = store
        .read(AsOf::Now, |view| view.source("DEM-1"))
        .await
        .expect("the source");
    assert_eq!(
        now.map(|source| source.key),
        Some("L204 f:49f3eaf2628a1f35".to_owned())
    );
    let then = store
        .read(AsOf::Commit(before), |view| view.source("DEM-1"))
        .await
        .expect("the source as of a commit before the change");
    assert_eq!(then, None);
}

const TEST_COLUMN: super::migrate::Migration = super::migrate::Migration {
    name: "test only: issues take a mood",
    sql: "ALTER TABLE issues ADD COLUMN mood TEXT",
};

/// The migrations of a binary one schema newer than this one.
fn newer_migrations() -> Vec<super::migrate::Migration> {
    let mut migrations = super::migrate::MIGRATIONS.to_vec();
    migrations.push(TEST_COLUMN);
    migrations
}

/// The migrations of a binary that knew only the first `count` of them.
fn first_migrations(count: usize) -> &'static [super::migrate::Migration] {
    &super::migrate::MIGRATIONS[..count]
}

const SAVED_VIEWS: usize = 2;
const BEFORE_STABLE_IDS: usize = 5;

fn insert_legacy_project(
    connection: &doltlite::Connection,
    project: &Project,
) -> Result<(), StoreError> {
    super::engine::execute(
        connection,
        "INSERT INTO projects (key, name, repository, default_branch, moves, extra) \
         VALUES (?, ?, ?, ?, ?, ?)",
        &[
            project.key.as_str().into(),
            project.name.as_str().into(),
            super::engine::text_param(project.repository.as_deref()),
            project.default_branch.as_str().into(),
            project.workflow.moves.as_str().into(),
            project.extra.as_str().into(),
        ],
    )?;
    for (position, status) in project.workflow.statuses.iter().enumerate() {
        super::engine::execute(
            connection,
            "INSERT INTO statuses (project, key, name, category, position) VALUES (?, ?, ?, ?, ?)",
            &[
                project.key.as_str().into(),
                status.key.as_str().into(),
                status.name.as_str().into(),
                status.category.as_str().into(),
                (position as i64).into(),
            ],
        )?;
    }
    Ok(())
}

async fn legacy_create(store: &Store, key: &str) {
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    let project = project(key);
    store
        .write(Call::new(author, "project.create"), move |tx| {
            insert_legacy_project(tx.connection, &project)
        })
        .await
        .expect("the legacy project");
}

async fn legacy_issue(store: &Store, project: &str, title: &str) -> String {
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    let project = project.to_owned();
    let title = title.to_owned();
    store
        .write(Call::new(author, "issue.create"), move |tx| {
            let row = tx
                .row(
                    "UPDATE projects SET next_number = next_number + 1 WHERE key = ? RETURNING next_number - 1",
                    &[project.as_str().into()],
                )?
                .expect("the legacy project row");
            let number = super::engine::Cells(&row).int(0);
            let id = format!("{project}-{number}");
            let now = tx.now().to_owned();
            super::engine::execute(
                tx.connection,
                "INSERT INTO issues (id, project, number, title, status, priority, sort_order, \
                 created_by, created_at, updated_at) VALUES (?, ?, ?, ?, 'todo', 0, ?, ?, ?, ?)",
                &[
                    id.as_str().into(),
                    project.as_str().into(),
                    number.into(),
                    title.as_str().into(),
                    (number as f64).into(),
                    r#"{"kind":"human","name":"sam"}"#.into(),
                    now.as_str().into(),
                    now.as_str().into(),
                ],
            )?;
            Ok::<_, StoreError>(id)
        })
        .await
        .expect("the legacy issue")
        .value
}

async fn issue(store: &Store, title: &str) {
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    let title = title.to_owned();
    store
        .write(Call::new(author, "issue.create"), move |tx| {
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title,
                status: "todo".into(),
                created_by: r#"{"kind":"human","name":"sam"}"#.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("the issue is created");
}

async fn raw(store: &Store, sql: &'static str) {
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author, "test.raw"), move |tx| {
            tx.connection.execute_batch(sql).map_err(StoreError::from)
        })
        .await
        .expect("the raw write");
}

async fn version_and_head(store: &Store) -> (i64, String, String) {
    store
        .read(AsOf::Now, |view| {
            let version = view.row("PRAGMA user_version", &[])?.expect("a version");
            let head = view
                .row("SELECT committer, message FROM dolt_log LIMIT 1", &[])?
                .expect("a commit");
            Ok::<_, StoreError>((
                super::engine::Cells(&version).int(0),
                super::engine::Cells(&head).text(0),
                super::engine::Cells(&head).text(1),
            ))
        })
        .await
        .expect("the version and the newest commit")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_made_before_schema_versions_is_adopted_and_migrated_to_the_current_version_keeping_its_rows()
 {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(BEFORE_IMPORTED_ISSUES)).expect("the store opens");
    legacy_create(&store, "DEM").await;
    legacy_issue(&store, "DEM", "First").await;
    legacy_issue(&store, "DEM", "Second").await;
    raw(&store, "DROP TABLE git_upstream; PRAGMA user_version = 0").await;
    drop(store);

    let store = Store::open(&path).expect("the store made before versions opens");

    let (version, committer, _) = version_and_head(&store).await;
    assert_eq!(version, super::SCHEMA_VERSION);
    assert!(committer.starts_with("quadratique"), "{committer}");
    let migrations = super::migrate::MIGRATIONS.len();
    let newest: Vec<String> = newest_messages(&store, migrations).await;
    let mut expected: Vec<String> = super::migrate::numbered(super::migrate::MIGRATIONS)
        .map(|(version, migration)| {
            format!("store.migrate schema version {version}: {}", migration.name)
        })
        .collect();
    expected.reverse();
    assert_eq!(newest, expected);
    let titles = store
        .read(AsOf::Now, |view| {
            view.issues(&super::IssueFilter::default(), None, 10)
        })
        .await
        .expect("the issues")
        .items
        .into_iter()
        .map(|issue| issue.title)
        .collect::<Vec<_>>();
    assert_eq!(titles, ["First", "Second"]);
    let upstream = store
        .read(AsOf::Now, |view| {
            view.rows("SELECT count(*) FROM git_upstream", &[])
        })
        .await;
    assert!(upstream.is_ok(), "{upstream:?}");
}

/// The operation and reason of the newest `count` commits, newest first.
async fn newest_messages(store: &Store, count: usize) -> Vec<String> {
    store
        .read(AsOf::Now, move |view| {
            view.rows(&format!("SELECT message FROM dolt_log LIMIT {count}"), &[])
        })
        .await
        .expect("the newest commits")
        .iter()
        .map(|row| {
            let message = super::message::Message::decode(&super::engine::Cells(row).text(0))
                .expect("a message of this store");
            format!(
                "{} {}",
                message.operation,
                message.reason.unwrap_or_default()
            )
        })
        .collect()
}

const COMMITS_AND_CHANGES: &str = "SELECT commit_hash FROM dolt_log \
     UNION ALL SELECT 'changed ' || table_name FROM dolt_status";

async fn commits_and_changes(store: &Store) -> Vec<String> {
    store
        .read(AsOf::Now, |view| view.rows(COMMITS_AND_CHANGES, &[]))
        .await
        .expect("the commits")
        .iter()
        .map(|row| super::engine::Cells(row).text(0))
        .collect()
}

fn commits_and_changes_in(path: &std::path::Path) -> Vec<String> {
    let connection = super::engine::open_reader(path).expect("a reader");
    super::engine::query(&connection, COMMITS_AND_CHANGES, &[])
        .expect("the commits")
        .iter()
        .map(|row| super::engine::Cells(row).text(0))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_at_the_current_version_opens_without_writing() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store = Store::open(&path).expect("the store opens");
    create(&store, "DEM").await.expect("the project");
    let before = commits_and_changes(&store).await;
    drop(store);

    let store = Store::open(&path).expect("the store reopens");

    assert_eq!(commits_and_changes(&store).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_newer_than_the_binary_is_refused_and_left_as_it_was() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store = Store::open_with(&path, &newer_migrations()).expect("a store of a newer binary");
    let before = commits_and_changes(&store).await;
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
    assert_eq!(commits_and_changes_in(&path), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_issue_and_its_history_read_as_of_a_commit_before_a_new_column() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store = Store::open(&path).expect("the store opens");
    create(&store, "DEM").await.expect("the project");
    issue(&store, "Before the column").await;
    let before = store
        .read(AsOf::Now, |view| view.history(&Subject::Board, None, 1))
        .await
        .expect("the history")
        .items[0]
        .commit
        .clone();
    drop(store);
    let store = Store::open_with(&path, &newer_migrations()).expect("the store migrates");
    raw(
        &store,
        "UPDATE issues SET mood = 'calm', title = 'After the column'",
    )
    .await;

    let then = store
        .read(AsOf::Commit(before.clone()), move |view| {
            let issue = view.issue("DEM-1")?.expect("the issue then");
            let mood = view.row(
                &format!("SELECT mood FROM {} WHERE id = 1", view.table("issues")),
                &[],
            )?;
            let history = view.history(&Subject::Issue("DEM-1".into()), None, 10)?;
            Ok::<_, StoreError>((issue, mood, history))
        })
        .await
        .expect("the reads as of a commit before the column");
    let now = store
        .read(AsOf::Now, |view| {
            view.history(&Subject::Issue("DEM-1".into()), None, 10)
        })
        .await
        .expect("the history now");

    let (issue, mood, history) = then;
    assert_eq!(issue.title, "Before the column");
    assert_eq!(
        mood.map(|row| super::engine::Cells(&row).value(0)),
        Some(doltlite::Value::Null)
    );
    assert_eq!(history.items.len(), 1, "{history:?}");
    let operations: Vec<&str> = now
        .items
        .iter()
        .map(|change| change.operation.as_str())
        .collect();
    assert_eq!(operations, ["test.raw", "issue.create"], "{now:?}");
}

fn commit_outside_the_store(path: &std::path::Path, sql: &str, operation: &str, at: &str) {
    let connection = doltlite::Connection::open(path).expect("the store file");
    connection
        .execute_batch(&format!("{sql}; PRAGMA user_version = 0"))
        .expect("the change");
    let message = super::message::Message {
        operation: operation.into(),
        actor: r#"{"kind":"human","name":"sam"}"#.into(),
        reason: None,
        branch: None,
        worktree: None,
        at: at.into(),
    }
    .encode();
    connection
        .query_row(
            "SELECT dolt_commit('-Am', ?, '--author', 'sam <actor@quadratique.local>')",
            &[message.into()],
        )
        .expect("a commit the index has not seen");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_an_older_binary_left_unindexed_reaches_the_history_when_the_store_migrates() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(BEFORE_IMPORTED_ISSUES)).expect("the store opens");
    legacy_create(&store, "DEM").await;
    drop(store);
    commit_outside_the_store(
        &path,
        "UPDATE projects SET name = 'Renamed' WHERE key = 'DEM'",
        "project.update",
        "2026-11-20T12:00:00.000Z",
    );

    let store = Store::open(&path).expect("the store migrates");

    let history = store
        .read(AsOf::Now, |view| {
            view.history(&Subject::Project("DEM".into()), None, 10)
        })
        .await
        .expect("the history");
    let operations: Vec<&str> = history
        .items
        .iter()
        .map(|change| change.operation.as_str())
        .collect();
    assert_eq!(operations, ["project.update", "project.create"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_migration_commit_comes_after_its_parent_even_when_the_clock_is_behind() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(BEFORE_IMPORTED_ISSUES)).expect("the store opens");
    legacy_create(&store, "DEM").await;
    drop(store);
    let future = "2999-01-01T00:00:00.000Z";
    commit_outside_the_store(
        &path,
        "UPDATE projects SET name = 'Renamed' WHERE key = 'DEM'",
        "project.update",
        future,
    );

    let store = Store::open(&path).expect("the store migrates");

    let migrations = super::migrate::MIGRATIONS.len();
    let times = store
        .read(AsOf::Now, move |view| {
            view.rows(
                &format!(
                    "SELECT at FROM commit_index ORDER BY seq DESC LIMIT {}",
                    migrations + 1
                ),
                &[],
            )
        })
        .await
        .expect("the migration commits and the commit before them")
        .iter()
        .map(|row| super::engine::Cells(row).text(0))
        .collect::<Vec<_>>();
    assert_eq!(times.last().map(String::as_str), Some(future));
    assert!(times.windows(2).all(|pair| pair[0] > pair[1]), "{times:?}");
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
        let (sealed, _resume) = store.pause_after_next_seal();
        let writer = store.clone();
        let _in_flight = tokio::spawn(async move { create(&writer, "ABC").await });
        tokio::task::spawn_blocking(move || sealed.recv())
            .await
            .expect("the waiting thread")
            .expect("the write is sealed");
        println!("sealed");
        std::io::stdout()
            .flush()
            .expect("the parent reads the lines");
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
    let path = directory.path().join("workspace.db");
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
        if line.ends_with("sealed") {
            break;
        }
    }

    child.kill().expect("SIGKILL reaches the writer");
    child.wait().expect("the writer ends");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let store = Store::open(&path).expect("the store of a killed writer opens");

    let (projects, history) = runtime
        .block_on(store.read(AsOf::Now, |view| {
            let projects =
                ["DEM", "ABC"].map(|key| view.project(key).map(|project| project.is_some()));
            let history = view.history(&Subject::Board, None, 10)?;
            Ok::<_, StoreError>((projects, history))
        }))
        .expect("the reads");
    let listed: Vec<&str> = history
        .items
        .iter()
        .flat_map(|change| change.project.as_str().split(','))
        .collect();
    assert!(answered);
    assert!(
        matches!(projects[0], Ok(true)),
        "the answered write is lost"
    );
    assert!(listed.contains(&"DEM"), "{listed:?}");
    let in_flight = matches!(projects[1], Ok(true));
    assert_eq!(in_flight, listed.contains(&"ABC"), "{listed:?}");
}

#[tokio::test]
async fn a_store_is_read_without_writing_and_a_newer_schema_lists_no_repository() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    assert!(super::read_recorded(&path).expect("no store").is_none());
    assert!(!path.exists(), "reading created a store");

    let store = Store::open(&path).expect("the store opens");
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    let mut bound = project("REP");
    bound.repository = Some("/somewhere/.git".into());
    store
        .write(Call::new(author, "project.create"), move |tx| {
            tx.create_project(&bound)
        })
        .await
        .expect("the project is created");
    create(&store, "NONE")
        .await
        .expect("a project without a repository");
    let recorded = super::read_recorded(&path)
        .expect("the store reads")
        .expect("a store");
    assert_eq!(recorded.schema, super::SCHEMA_VERSION);
    assert_eq!(
        recorded.repositories,
        vec![std::path::PathBuf::from("/somewhere/.git")]
    );
    drop(store);

    let newer = directory.path().join("newer.db");
    drop(Store::open_with(&newer, &newer_migrations()).expect("a store of a newer binary"));
    let recorded = super::read_recorded(&newer)
        .expect("the store reads")
        .expect("a store");
    assert_eq!(recorded.schema, super::SCHEMA_VERSION + 1);
    assert!(recorded.repositories.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_of_the_previous_schema_takes_saved_views_in_one_store_commit_and_keeps_every_record()
 {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store = Store::open_with(&path, first_migrations(SAVED_VIEWS - 1))
        .expect("a store before saved views");
    legacy_create(&store, "DEM").await;
    legacy_issue(&store, "DEM", "Before saved views").await;
    legacy_issue(&store, "DEM", "Claimed before saved views").await;
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author.clone(), "issue.update"), |tx| {
            tx.connection.execute_batch(
                "INSERT INTO notes (issue, number, text, author, at) \
                 VALUES ('DEM-1', 1, 'A note before the migration', '{\"kind\":\"human\",\"name\":\"sam\"}', '2026-01-01T00:00:00Z'); \
                 UPDATE issues SET claim_holder = '{\"kind\":\"agent\",\"name\":\"fixer\"}', \
                 claim_key = 'fixer', claim_branch = 'fix', claim_worktree = '/code/fix', \
                 claim_since = '2026-01-01T00:00:00Z' WHERE id = 'DEM-2';",
            )?;
            Ok::<_, StoreError>(())
        })
        .await
        .expect("a note and a claim");
    let commits_before = commits_and_changes(&store).await;
    assert_eq!(version_and_head(&store).await.0, SAVED_VIEWS as i64 - 1);
    drop(store);

    let store = Store::open_with(&path, first_migrations(SAVED_VIEWS)).expect("the store migrates");

    let commits_after = commits_and_changes(&store).await;
    assert_eq!(
        commits_after.len(),
        commits_before.len() + 1,
        "{commits_before:?} then {commits_after:?}"
    );
    assert_eq!(&commits_after[1..], &commits_before[..]);
    assert_eq!(
        newest_messages(&store, 1).await,
        [format!(
            "store.migrate schema version {SAVED_VIEWS}: saved views"
        )]
    );
    assert_eq!(version_and_head(&store).await.0, SAVED_VIEWS as i64);
    let (views, notes, claim) = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>((
                view.saved_views()?,
                view.notes("DEM-1", 10)?,
                view.issue("DEM-2")?.expect("the claimed issue").claim,
            ))
        })
        .await
        .expect("the records after the migration");
    assert_eq!(views.views, []);
    assert_eq!(views.revision, 0);
    assert_eq!(
        notes
            .iter()
            .map(|note| note.text.as_str())
            .collect::<Vec<_>>(),
        ["A note before the migration"]
    );
    let claim = claim.expect("the claim");
    assert_eq!(
        (claim.branch.as_str(), claim.worktree.as_str()),
        ("fix", "/code/fix")
    );

    drop(store);
    let store = Store::open(&path).expect("the store migrates to the current schema");
    let history_before = store
        .read(AsOf::Now, |view| view.history(&Subject::Board, None, 50))
        .await
        .expect("the history before the saved view");
    let written = store
        .write(Call::new(author, "view.save"), |tx| {
            let id = tx.new_saved_view_id()?;
            tx.replace_saved_views(&[super::SavedViewRecord {
                id,
                name: "Ready".into(),
                project: Some("DEM".into()),
                filter: "ready=true".into(),
            }])
        })
        .await;
    assert!(written.is_ok(), "{written:?}");
    let history = store
        .read(AsOf::Now, |view| view.history(&Subject::Board, None, 50))
        .await
        .expect("the history");
    assert_eq!(
        history.items, history_before.items,
        "a saved view is no change of the board"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_with_saved_views_is_refused_by_the_build_before_them_and_left_as_it_was() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store = Store::open(&path).expect("the store opens");
    create(&store, "DEM").await.expect("the project");
    let before = commits_and_changes(&store).await;
    drop(store);

    let refused = Store::open_with(&path, first_migrations(SAVED_VIEWS - 1)).err();

    assert!(
        matches!(
            &refused,
            Some(StoreError::NewerStore { found, known, .. })
                if *found == super::SCHEMA_VERSION && *known == SAVED_VIEWS as i64 - 1
        ),
        "{refused:?}"
    );
    assert_eq!(commits_and_changes_in(&path), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_with_saved_views_loses_the_table_of_browser_imports_in_one_store_commit_and_keeps_its_views()
 {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(SAVED_VIEWS)).expect("a store with saved views");
    legacy_create(&store, "DEM").await;
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author, "view.save"), |tx| {
            tx.connection.execute_batch(
                "INSERT INTO saved_views (id, name, project, filter, position) \
                 VALUES ('v1', 'Ready', 'DEM', 'ready=true', 0); \
                 UPDATE saved_view_state SET next_id = 2, revision = 1;",
            )?;
            Ok::<_, StoreError>(())
        })
        .await
        .expect("a saved view");
    raw(
        &store,
        "INSERT INTO saved_view_imports (source, old, view) VALUES ('browser', 'old', 'v1')",
    )
    .await;
    let views_before = store
        .read(AsOf::Now, |view| view.saved_views())
        .await
        .expect("the saved views before");
    let commits_before = commits_and_changes(&store).await;
    drop(store);

    let store =
        Store::open_with(&path, first_migrations(SAVED_VIEWS + 1)).expect("the store migrates");

    let commits_after = commits_and_changes(&store).await;
    assert_eq!(
        commits_after.len(),
        commits_before.len() + 1,
        "{commits_before:?} then {commits_after:?}"
    );
    assert_eq!(&commits_after[1..], &commits_before[..]);
    assert_eq!(
        newest_messages(&store, 1).await,
        [format!(
            "store.migrate schema version {}: no imports of a browser's saved views",
            SAVED_VIEWS + 1
        )]
    );
    assert_eq!(version_and_head(&store).await.0, SAVED_VIEWS as i64 + 1);
    let (views, imports) = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>((
                view.saved_views()?,
                view.rows(
                    "SELECT count(*) FROM sqlite_master WHERE name = 'saved_view_imports'",
                    &[],
                )?,
            ))
        })
        .await
        .expect("the store after the migration");
    assert_eq!(views, views_before);
    assert_eq!(super::engine::Cells(&imports[0]).int(0), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_view_ids_are_never_given_twice() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let store = Store::open(directory.path().join("workspace.db")).expect("the store opens");
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    let view = |id: String, name: &str| super::SavedViewRecord {
        id,
        name: name.into(),
        project: None,
        filter: String::new(),
    };
    store
        .write(Call::new(author.clone(), "view.save"), move |tx| {
            let first = tx.new_saved_view_id()?;
            let second = tx.new_saved_view_id()?;
            tx.replace_saved_views(&[view(second, "B"), view(first, "A")])
        })
        .await
        .expect("two views");
    store
        .write(Call::new(author, "view.delete"), move |tx| {
            let third = tx.new_saved_view_id()?;
            tx.replace_saved_views(&[view(third, "C")])
        })
        .await
        .expect("the views replaced");
    let list = store
        .read(AsOf::Now, |view| view.saved_views())
        .await
        .expect("the views");
    assert_eq!(
        list.revision, 2,
        "each changing write raises the revision once"
    );
    let ids: Vec<(String, String)> = list
        .views
        .into_iter()
        .map(|view| (view.id, view.name))
        .collect();
    assert_eq!(ids, [("v3".to_owned(), "C".to_owned())]);
}

async fn retitle(store: &Store, times: usize) {
    for time in 0..times {
        let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
        let sql = format!("UPDATE issues SET title = 'Title {time}' WHERE id = 1");
        store
            .write(Call::new(author, "test.retitle"), move |tx| {
                tx.connection.execute_batch(&sql).map_err(StoreError::from)
            })
            .await
            .expect("the title changes");
    }
}

/// Every commit of `dolt_log` with its message, the issue's title as of `then`, and the issue's history.
async fn everything_kept(store: &Store, then: &str) -> (Vec<String>, String, Vec<String>) {
    let log = store
        .read(AsOf::Now, |view| {
            view.rows("SELECT commit_hash || ' ' || message FROM dolt_log", &[])
        })
        .await
        .expect("the log")
        .iter()
        .map(|row| super::engine::Cells(row).text(0))
        .collect();
    let history = store
        .read(AsOf::Now, |view| {
            view.history(&Subject::Issue("DEM-1".into()), None, 100)
        })
        .await
        .expect("the history")
        .items
        .into_iter()
        .map(|change| change.commit)
        .collect();
    (log, title_as_of(store, then).await, history)
}

async fn title_as_of(store: &Store, commit: &str) -> String {
    store
        .read(AsOf::Commit(commit.to_owned()), |view| {
            Ok::<_, StoreError>(view.issue("DEM-1")?.expect("the issue then").title)
        })
        .await
        .expect("the read as of the commit")
}

/// The hash of the newest commit, read without the history, which needs the current schema.
async fn newest_commit(store: &Store) -> String {
    store
        .read(AsOf::Now, |view| {
            let head = view
                .row("SELECT commit_hash FROM dolt_log LIMIT 1", &[])?
                .expect("a commit");
            Ok::<_, StoreError>(super::engine::Cells(&head).text(0))
        })
        .await
        .expect("the newest commit")
}

fn removed(collected: &str) -> u64 {
    collected
        .split(' ')
        .next()
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| panic!("a count of removed chunks in {collected:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_a_store_collects_its_garbage_and_keeps_every_commit_and_as_of_read() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store = Store::open(&path).expect("the store opens");
    store.collect_every(u32::MAX);
    create(&store, "DEM").await.expect("the project");
    issue(&store, "First title").await;
    let created = newest_commit(&store).await;
    retitle(&store, 40).await;
    let before = everything_kept(&store, &created).await;
    drop(store);
    let size_before = std::fs::metadata(&path).expect("the store file").len();

    let store = Store::open(&path).expect("the store reopens");

    let size_after = std::fs::metadata(&path).expect("the store file").len();
    assert!(
        size_after < size_before,
        "{size_after} bytes after, {size_before} before"
    );
    let after = everything_kept(&store, &created).await;
    assert_eq!(after, before);
    assert_eq!(after.1, "First title");
    assert_eq!(after.2.len(), 41);
    let collected = store.collect_garbage().await.expect("a collection");
    assert_eq!(
        removed(&collected),
        0,
        "the open collected everything: {collected}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_writer_collects_again_after_every_so_many_commits() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let store = Store::open(directory.path().join("workspace.db")).expect("the store opens");
    store.collect_every(8);
    create(&store, "DEM").await.expect("the project");
    issue(&store, "First title").await;

    retitle(&store, 6).await;

    // Jobs run in order, so the collection after the eighth commit since the open has run before this one.
    let collected = store.collect_garbage().await.expect("a collection");
    assert_eq!(removed(&collected), 0, "{collected}");
    retitle(&store, 1).await;
    let collected = store.collect_garbage().await.expect("a collection");
    assert!(removed(&collected) > 0, "{collected}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_that_runs_during_a_collection_answers_from_its_snapshot_and_the_next_read_sees_the_store()
 {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let store = Store::open(directory.path().join("workspace.db")).expect("the store opens");
    store.collect_every(u32::MAX);
    create(&store, "DEM").await.expect("the project");
    issue(&store, "First title").await;
    let created = newest_commit(&store).await;
    retitle(&store, 20).await;
    let (began, on_began) = std::sync::mpsc::channel();
    let (collected, on_collected) = std::sync::mpsc::channel::<()>();
    let reading = tokio::spawn({
        let store = store.clone();
        let created = created.clone();
        async move {
            store
                .read(AsOf::Now, move |view| {
                    let read = |view: &super::View<'_>| {
                        let title = view.issue("DEM-1")?.expect("the issue").title;
                        let then = view
                            .row(
                                &format!(
                                    "SELECT title FROM dolt_at_issues('{created}') WHERE id = 1"
                                ),
                                &[],
                            )?
                            .map(|row| super::engine::Cells(&row).text(0));
                        let history = view
                            .history(&Subject::Issue("DEM-1".into()), None, 100)?
                            .items
                            .len();
                        Ok::<_, StoreError>((title, then, history))
                    };
                    let first = read(view)?;
                    let _ = began.send(());
                    let _ = on_collected.recv_timeout(std::time::Duration::from_secs(60));
                    let second = read(view)?;
                    Ok::<_, StoreError>((first, second))
                })
                .await
        }
    });
    tokio::task::spawn_blocking(move || on_began.recv_timeout(std::time::Duration::from_secs(60)))
        .await
        .expect("the wait for the read ends")
        .expect("the read began");

    let collection = store.collect_garbage().await;
    let _ = collected.send(());

    let collection = collection.expect("the collection runs while the read is open");
    assert!(removed(&collection) > 0, "{collection}");
    let (first, second) = reading
        .await
        .expect("the read ends")
        .expect("the read answers");
    assert_eq!(first, second);
    assert_eq!(first.0, "Title 19");
    assert_eq!(first.1.as_deref(), Some("First title"));
    assert_eq!(title_as_of(&store, &created).await, "First title");
    retitle(&store, 1).await;
    let now = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>(view.issue("DEM-1")?.expect("the issue").title)
        })
        .await
        .expect("a read after the collection");
    assert_eq!(now, "Title 0");
}

/// The schema version before the imported-issues migration.
const BEFORE_IMPORTED_ISSUES: usize = 3;

#[tokio::test(flavor = "multi_thread")]
async fn the_imported_issues_migration_renames_the_import_tables_and_keeps_every_history_readable()
{
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store = Store::open_with(&path, first_migrations(BEFORE_IMPORTED_ISSUES))
        .expect("a store of the previous schema");
    legacy_create(&store, "DEM").await;
    legacy_issue(&store, "DEM", "Imported").await;
    legacy_issue(&store, "DEM", "Blocked").await;
    legacy_issue(&store, "DEM", "By hand").await;
    raw(
        &store,
        "INSERT INTO sources (issue, project, tool, key, decision) VALUES ('DEM-1', 'DEM', 'linter', 'K1', 1); \
         INSERT INTO finding_links (issue, kind, id) VALUES ('DEM-1', 'fact', 'a.b'); \
         INSERT INTO relations (source, kind, target) VALUES ('DEM-1', 'blocks', 'DEM-2'); \
         INSERT INTO finding_blocks (source, target) VALUES ('DEM-1', 'DEM-2')",
    )
    .await;
    drop(store);

    let store = Store::open(&path).expect("the store migrates");

    let (version, _, _) = version_and_head(&store).await;
    assert_eq!(version, super::SCHEMA_VERSION);
    let source = store
        .read(AsOf::Now, |view| view.source("DEM-1"))
        .await
        .expect("the source")
        .expect("DEM-1 keeps its source");
    assert_eq!(
        (source.name.as_str(), source.key.as_str()),
        ("linter", "K1")
    );
    let kept = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>((
                view.imported_links("DEM-1")?,
                view.imported_relations("DEM", "linter")?,
            ))
        })
        .await
        .expect("the links and relations");
    assert_eq!(kept.0.len(), 1, "{kept:?}");
    assert_eq!(
        kept.1,
        vec![("DEM-1".to_owned(), "blocks".to_owned(), "DEM-2".to_owned())]
    );
    for subject in [Subject::Board, Subject::Issue("DEM-3".into())] {
        store
            .read(AsOf::Now, move |view| view.history(&subject, None, 50))
            .await
            .expect("the history reads across the migration");
    }
    let imported = store
        .read(AsOf::Now, |view| {
            view.history(&Subject::Issue("DEM-1".into()), None, 50)
        })
        .await
        .expect("the history of the imported issue");
    // A commit before the migration still shows that the issue took a source, with its key; the
    // name was in a column of another name then, so that commit shows it empty.
    let source_added: Vec<Option<String>> = imported
        .items
        .iter()
        .flat_map(|change| change.fields.iter())
        .filter(|field| field.field == "source")
        .map(|field| field.after.clone())
        .collect();
    assert_eq!(
        source_added,
        [Some(r#"{"key":"K1","name":""}"#.to_owned())],
        "{imported:?}"
    );
}

/// Four issues of DEM, with a workflow of three categories, to filter on each kind of field.
async fn filtered_board() -> (tempfile::TempDir, Store) {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let store = Store::open(directory.path().join("workspace.db")).expect("the store opens");
    let mut project = project("DEM");
    project.workflow.statuses = [
        ("todo", "unstarted"),
        ("doing", "started"),
        ("done", "completed"),
    ]
    .into_iter()
    .map(|(key, category)| WorkflowStatus {
        key: key.into(),
        name: key.into(),
        category: category.into(),
    })
    .collect();
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author.clone(), "test.board"), move |tx| {
            tx.create_project(&project)?;
            let issues = [
                ("Fix the login", "todo", 1, None, 1.0, &["bug", "ui"][..]),
                ("Write the docs", "doing", 2, Some("DEM-1"), 2.0, &["docs"]),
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
                    created_by: r#"{"kind":"human","name":"sam"}"#.into(),
                    ..NewIssue::default()
                })?;
            }
            Ok::<_, StoreError>(())
        })
        .await
        .expect("the board is written");
    (directory, store)
}

fn column(column: IssueColumn, op: &str, values: serde_json::Value) -> ColumnFilter {
    ColumnFilter {
        column,
        none_of: op == "!=",
        values: values.as_array().expect("an array of values").clone(),
    }
}

async fn ids_of(store: &Store, columns: Vec<ColumnFilter>) -> Vec<String> {
    let filter = super::IssueFilter {
        columns,
        ..super::IssueFilter::default()
    };
    store
        .read(AsOf::Now, move |view| view.issues(&filter, None, 10))
        .await
        .expect("the issues")
        .items
        .into_iter()
        .map(|issue| issue.id)
        .collect()
}

#[tokio::test]
async fn the_query_filters_on_an_enum_a_string_an_integer_and_a_number_column() {
    let (_directory, store) = filtered_board().await;
    let cases = [
        (
            vec![column(
                IssueColumn::Category,
                "!=",
                serde_json::json!(["completed", "canceled"]),
            )],
            vec!["DEM-1", "DEM-2", "DEM-4"],
        ),
        (
            vec![column(
                IssueColumn::Category,
                "=",
                serde_json::json!(["started"]),
            )],
            vec!["DEM-2"],
        ),
        (
            vec![column(
                IssueColumn::Status,
                "=",
                serde_json::json!(["todo"]),
            )],
            vec!["DEM-1", "DEM-4"],
        ),
        (
            vec![column(
                IssueColumn::Title,
                "=",
                serde_json::json!(["Ship it"]),
            )],
            vec!["DEM-3"],
        ),
        (
            vec![column(
                IssueColumn::Parent,
                "=",
                serde_json::json!(["DEM-1"]),
            )],
            vec!["DEM-2"],
        ),
        (
            vec![column(
                IssueColumn::Parent,
                "!=",
                serde_json::json!(["DEM-1"]),
            )],
            vec!["DEM-1", "DEM-3", "DEM-4"],
        ),
        (
            vec![column(IssueColumn::Priority, "=", serde_json::json!([1]))],
            vec!["DEM-1", "DEM-3"],
        ),
        (
            vec![column(
                IssueColumn::Priority,
                "!=",
                serde_json::json!([0, 1]),
            )],
            vec!["DEM-2"],
        ),
        (
            vec![column(IssueColumn::Order, "=", serde_json::json!([4.5, 1]))],
            vec!["DEM-1", "DEM-4"],
        ),
        (
            vec![
                column(IssueColumn::Id, "!=", serde_json::json!(["DEM-2"])),
                column(IssueColumn::Project, "=", serde_json::json!(["DEM"])),
            ],
            vec!["DEM-1", "DEM-3", "DEM-4"],
        ),
        (
            vec![column(IssueColumn::Revision, "=", serde_json::json!([1]))],
            vec!["DEM-1", "DEM-2", "DEM-3", "DEM-4"],
        ),
        (
            vec![
                column(IssueColumn::Priority, "=", serde_json::json!([1])),
                column(
                    IssueColumn::Category,
                    "!=",
                    serde_json::json!(["completed", "canceled"]),
                ),
            ],
            vec!["DEM-1"],
        ),
    ];
    for (columns, expected) in cases {
        let described = format!("{columns:?}");
        assert_eq!(ids_of(&store, columns).await, expected, "{described}");
    }
}

#[tokio::test]
async fn the_query_filters_on_labels_any_of_every_one_of_and_none_of() {
    use serde_json::json;
    let (_directory, store) = filtered_board().await;
    let labels = |op, values| column(IssueColumn::Labels, op, values);
    assert_eq!(
        ids_of(&store, vec![labels("=", json!(["ui", "docs"]))]).await,
        ["DEM-1", "DEM-2"]
    );
    assert_eq!(
        ids_of(
            &store,
            vec![labels("=", json!(["bug"])), labels("=", json!(["ui"]))]
        )
        .await,
        ["DEM-1"]
    );
    assert_eq!(
        ids_of(&store, vec![labels("!=", json!(["bug", "docs"]))]).await,
        ["DEM-4"]
    );
    assert_eq!(
        ids_of(&store, vec![labels("!=", json!(["ui", "docs"]))]).await,
        ["DEM-3", "DEM-4"]
    );
    assert_eq!(
        ids_of(
            &store,
            vec![labels("=", json!(["bug"])), labels("!=", json!(["ui"]))]
        )
        .await,
        ["DEM-3"]
    );
}

#[tokio::test]
async fn a_page_of_a_label_filter_holds_only_matches_and_its_cursor_goes_on_among_them() {
    let (_directory, store) = filtered_board().await;
    let filter = super::IssueFilter {
        columns: vec![column(
            IssueColumn::Labels,
            "!=",
            serde_json::json!(["ui", "docs"]),
        )],
        ..super::IssueFilter::default()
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
        page.items
            .iter()
            .map(|issue| issue.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&first), ["DEM-3"]);
    assert!(first.next_cursor.is_some());
    assert_eq!(ids(&second), ["DEM-4"]);
    assert_eq!(second.next_cursor, None);
}

#[tokio::test]
async fn a_page_of_a_column_filter_holds_only_matches_and_its_cursor_goes_on_among_them() {
    let (_directory, store) = filtered_board().await;
    let filter = super::IssueFilter {
        columns: vec![column(IssueColumn::Priority, "=", serde_json::json!([1]))],
        ..super::IssueFilter::default()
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
        page.items
            .iter()
            .map(|issue| issue.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&first), ["DEM-1"]);
    assert!(first.next_cursor.is_some());
    assert_eq!(ids(&second), ["DEM-3"]);
    assert_eq!(second.next_cursor, None);
}

const BEFORE_CHECKS_MOVE: usize = 4;

fn workflow_project(key: &str, statuses: &[(&str, &str)], merge: &str) -> Project {
    Project {
        workflow: Workflow {
            statuses: statuses
                .iter()
                .map(|(key, category)| WorkflowStatus {
                    key: (*key).into(),
                    name: (*key).into(),
                    category: (*category).into(),
                })
                .collect(),
            moves: format!(
                r#"{{"claim":"doing","merge":"{merge}","release":"todo","review":"review"}}"#
            ),
        },
        ..project(key)
    }
}

#[tokio::test]
async fn the_checks_move_migration_gives_done_only_to_a_workflow_with_done_after_its_merge_status()
{
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(BEFORE_CHECKS_MOVE)).expect("the store opens");
    let projects = [
        workflow_project(
            "DEF",
            &[
                ("todo", "unstarted"),
                ("doing", "started"),
                ("review", "started"),
                ("merged", "started"),
                ("done", "completed"),
                ("canceled", "canceled"),
            ],
            "merged",
        ),
        workflow_project(
            "SHP",
            &[
                ("todo", "unstarted"),
                ("doing", "started"),
                ("review", "started"),
                ("shipped", "completed"),
            ],
            "shipped",
        ),
        workflow_project(
            "FIN",
            &[
                ("todo", "unstarted"),
                ("doing", "started"),
                ("review", "started"),
                ("finished", "completed"),
                ("done", "completed"),
            ],
            "finished",
        ),
        workflow_project(
            "DON",
            &[
                ("todo", "unstarted"),
                ("doing", "started"),
                ("review", "started"),
                ("done", "completed"),
            ],
            "done",
        ),
    ];
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author, "project.create"), move |tx| {
            for project in &projects {
                insert_legacy_project(tx.connection, project)?;
            }
            Ok::<_, StoreError>(())
        })
        .await
        .expect("the projects as a store before the change wrote them");
    drop(store);

    let store = Store::open(&path).expect("the store made before the change opens");

    let moves = store
        .read(AsOf::Now, |view| {
            Ok::<_, StoreError>(
                view.projects()?
                    .into_iter()
                    .map(|project| (project.key, project.workflow.moves))
                    .collect::<Vec<_>>(),
            )
        })
        .await
        .expect("the projects");
    assert_eq!(
        moves,
        [
            (
                "DEF".to_owned(),
                r#"{"checks":"done","claim":"doing","merge":"merged","release":"todo","review":"review"}"#
                    .to_owned()
            ),
            (
                "DON".to_owned(),
                r#"{"claim":"doing","merge":"done","release":"todo","review":"review"}"#.to_owned()
            ),
            (
                "FIN".to_owned(),
                r#"{"checks":"done","claim":"doing","merge":"finished","release":"todo","review":"review"}"#
                    .to_owned()
            ),
            (
                "SHP".to_owned(),
                r#"{"claim":"doing","merge":"shipped","release":"todo","review":"review"}"#
                    .to_owned()
            ),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_stable_ids_migration_gives_projects_and_issues_stable_ids_and_keeps_every_record() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let store =
        Store::open_with(&path, first_migrations(BEFORE_STABLE_IDS)).expect("the store opens");
    legacy_create(&store, "DEM").await;
    legacy_create(&store, "SEC").await;
    legacy_issue(&store, "DEM", "Root").await;
    legacy_issue(&store, "DEM", "Child").await;
    legacy_issue(&store, "DEM", "Landed").await;
    legacy_issue(&store, "SEC", "Other").await;
    raw(
        &store,
        "UPDATE issues SET parent = 'DEM-1', \
         claim_holder = '{\"kind\":\"agent\",\"name\":\"fixer\"}', \
         claim_key = 'fixer', claim_branch = 'dem-2-fix', claim_worktree = '/w/fix', \
         claim_since = '2026-01-01T00:00:00Z' WHERE id = 'DEM-2'; \
         INSERT INTO notes (issue, number, text, author, at) VALUES ('DEM-1', 1, 'First note', '{\"kind\":\"human\",\"name\":\"sam\"}', '2026-01-01T00:00:00Z'); \
         INSERT INTO labels (issue, label) VALUES ('DEM-1', 'bug'), ('DEM-2', 'ui'); \
         INSERT INTO relations (source, kind, target) VALUES ('DEM-1', 'blocks', 'DEM-2'); \
         INSERT INTO sources (issue, project, name, key, finished_evidence) VALUES ('DEM-1', 'DEM', 'linter', 'L1', 'fixed'); \
         INSERT INTO imported_links (issue, kind, id) VALUES ('DEM-1', 'fact', 'rule.1'); \
         INSERT INTO imported_relations (source, kind, target) VALUES ('DEM-1', 'blocks', 'DEM-2'); \
         INSERT INTO git_landings (issue, git_commit, project, branch, landed_in) VALUES ('DEM-3', 'c0ffee1', 'DEM', 'dem-3-work', 'main0'); \
         INSERT INTO held_merges (issue) VALUES ('DEM-2'); \
         INSERT INTO saved_views (id, name, project, filter, position) VALUES ('v1', 'Demo', 'DEM', 'ready=true', 0), ('v2', 'Ghost', 'NOPE', '', 1); \
         UPDATE saved_view_state SET next_id = 3, revision = 1; \
         INSERT INTO git_watch (project, repository, default_branch, tip) VALUES ('DEM', '/r/.git', 'main', 'tip1'); \
         INSERT INTO git_upstream (project, tip) VALUES ('DEM', 'up1'); \
         INSERT INTO git_work (project, branch, tip) VALUES ('DEM', 'dem-2-fix', 'tip2'); \
         INSERT INTO claim_starts (issue, claim_key, since, repository, tip) VALUES ('DEM-2', 'fixer', '2026-01-01T00:00:00Z', '/r/.git', 'start1')",
    )
    .await;
    drop(store);

    let store = Store::open(&path).expect("the v5 store migrates to v6");

    let (version, _, _) = version_and_head(&store).await;
    assert_eq!(version, super::SCHEMA_VERSION);
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    store
        .write(Call::new(author.clone(), "project.rename"), |tx| {
            tx.rename_project("DEM", "PRD", false)
        })
        .await
        .expect("DEM renames to PRD");
    let mut replacement = project("DEM");
    replacement.name = "New DEM".into();
    store
        .write(Call::new(author, "project.create"), move |tx| {
            tx.create_project_taking_key(&replacement, true)
        })
        .await
        .expect("a new project takes the old key DEM");

    let checked = store
        .read(AsOf::Now, |view| {
            let prd = view.project("PRD")?.expect("PRD");
            let dem1 = view.issue("PRD-1")?.expect("PRD-1");
            let dem2 = view.issue("PRD-2")?.expect("PRD-2");
            let notes = view.notes("PRD-1", 10)?;
            let relations = view.relations("PRD-1")?;
            let landings = view.landings_of("PRD-3")?;
            let held = view.held_merges()?;
            let source = view.source("PRD-1")?.expect("source");
            let links = view.imported_links("PRD-1")?;
            let imported_rels = view.imported_relations("PRD", "linter")?;
            let watch = view.git_watch("PRD")?.expect("git_watch");
            let claimed = view.claimed_work("PRD", "/r/.git")?;
            let views = view.saved_views()?;
            let history = view.history(&Subject::Project("PRD".into()), None, 50)?;
            Ok::<_, StoreError>((
                prd.key,
                dem1.labels,
                dem2.parent,
                dem2.claim.expect("claim").branch,
                notes.len(),
                relations.len(),
                landings.len(),
                held,
                source.key,
                links.len(),
                imported_rels,
                watch.upstream,
                claimed,
                views.views,
                history.items.len(),
            ))
        })
        .await
        .expect("every migrated table reads after rename and key takeover");
    assert_eq!(checked.0, "PRD");
    assert_eq!(checked.1, ["bug"]);
    assert_eq!(checked.2.as_deref(), Some("PRD-1"));
    assert_eq!(checked.3, "dem-2-fix");
    assert_eq!(checked.4, 1);
    assert_eq!(checked.5, 1);
    assert_eq!(checked.6, 1);
    assert_eq!(checked.7, ["PRD-2"]);
    assert_eq!(checked.8, "L1");
    assert_eq!(checked.9, 1);
    assert_eq!(
        checked.10,
        [("PRD-1".to_owned(), "blocks".to_owned(), "PRD-2".to_owned())]
    );
    assert_eq!(checked.11.as_deref(), Some("up1"));
    assert_eq!(checked.12.len(), 1);
    assert_eq!(checked.12[0].issue, "PRD-2");
    assert_eq!(checked.13[0].project.as_deref(), Some("PRD"));
    assert_eq!(checked.13[1].project.as_deref(), Some("NOPE"));
    assert!(checked.14 >= 5, "{}", checked.14);
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_7_backfills_hot_columns_and_preserves_pre_v7_as_of() {
    const BEFORE_HOT_COLUMNS: usize = 6;
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("workspace.db");
    let v6 = Store::open_with(&path, first_migrations(BEFORE_HOT_COLUMNS)).expect("the v6 store");
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    let mut initial = project("DEM");
    initial.repository = Some("/repo/one".into());
    let create_seq = v6
        .write(Call::new(author.clone(), "project.create"), move |tx| {
            tx.create_project(&initial)
        })
        .await
        .expect("project DEM")
        .commit
        .expect("create commit")
        .seq;
    v6.write(Call::new(author.clone(), "issue.create"), |tx| {
        tx.create_issue(&NewIssue {
            project: "DEM".into(),
            title: "First".into(),
            status: "todo".into(),
            created_by: r#"{"kind":"human","name":"sam"}"#.into(),
            ..NewIssue::default()
        })?;
        tx.create_issue(&NewIssue {
            project: "DEM".into(),
            title: "Second".into(),
            status: "todo".into(),
            created_by: r#"{"kind":"human","name":"sam"}"#.into(),
            ..NewIssue::default()
        })
    })
    .await
    .expect("issues created");
    let claim_commit = v6
        .write(Call::new(author.clone(), "issue.claim"), |tx| {
            tx.take_claim(
                "DEM-1",
                r#"{"kind":"agent","name":"worker"}"#,
                "worker",
                "dem-1-work",
                "/wt/1",
            )
        })
        .await
        .expect("claim DEM-1")
        .commit
        .expect("claim commit");
    let pre_v7_before_rebind = claim_commit.hash.clone();
    v6.write(Call::new(author.clone(), "issue.release"), |tx| {
        tx.clear_claim("DEM-1")
    })
    .await
    .expect("release DEM-1");
    let rebind_commit = v6
        .write(Call::new(author.clone(), "project.update"), |tx| {
            tx.update_project(
                "DEM",
                &super::ProjectChanges {
                    repository: Some(Some("/repo/two".into())),
                    ..super::ProjectChanges::default()
                },
            )
        })
        .await
        .expect("rebind DEM")
        .commit
        .expect("rebind commit");
    let landing_commit = v6
        .write(Call::new(author, "git.merged"), |tx| {
            tx.record_git_landing(&super::GitLanding {
                issue: "DEM-2".into(),
                git_commit: "abc1234".into(),
                project: "DEM".into(),
                branch: Some("dem-2-branch".into()),
                landed_in: "main9".into(),
            })
        })
        .await
        .expect("record landing")
        .commit
        .expect("landing commit");
    let claim_seq = claim_commit.seq;
    let rebind_seq = rebind_commit.seq;
    let landing_seq = landing_commit.seq;
    drop(v6);

    let v7 = Store::open(&path).expect("v6 migrates cleanly to v7");
    let (version, _, _) = version_and_head(&v7).await;
    assert_eq!(version, super::SCHEMA_VERSION);

    let (
        raw_bound,
        raw_claim,
        raw_landing,
        bound_since,
        last_claim,
        last_landing,
        has_migrate_subject,
    ) = v7
        .read(AsOf::Now, |view| {
            let bound_row = view
                .row("SELECT bound_since FROM projects WHERE key = 'DEM'", &[])?
                .expect("DEM project");
            let issue1_row = view
                .row(
                    "SELECT i.last_claim_branch, i.last_claim_seq FROM issues i \
                     JOIN projects p ON p.id = i.project_id WHERE p.key = 'DEM' AND i.number = 1",
                    &[],
                )?
                .expect("DEM-1");
            let issue2_row = view
                .row(
                    "SELECT i.last_landing_seq FROM issues i \
                     JOIN projects p ON p.id = i.project_id WHERE p.key = 'DEM' AND i.number = 2",
                    &[],
                )?
                .expect("DEM-2");
            let history = view.history(&Subject::Board, None, 100)?;
            let has_migrate = history
                .items
                .iter()
                .any(|change| change.operation == "store.migrate");
            Ok::<_, StoreError>((
                super::engine::Cells(&bound_row).opt_int(0),
                (
                    super::engine::Cells(&issue1_row).opt_text(0),
                    super::engine::Cells(&issue1_row).opt_int(1),
                ),
                super::engine::Cells(&issue2_row).opt_int(0),
                view.bound_since("DEM")?,
                view.last_claim("DEM-1")?,
                view.last_landing("DEM-2")?,
                has_migrate,
            ))
        })
        .await
        .expect("v7 read");

    assert_eq!(raw_bound, Some(rebind_seq));
    assert_eq!(raw_claim, (Some("dem-1-work".into()), Some(claim_seq)));
    assert_eq!(raw_landing, Some(landing_seq));
    assert_eq!(bound_since, Some(rebind_seq));
    assert_eq!(last_claim, Some(("dem-1-work".into(), claim_seq)));
    assert_eq!(last_landing, Some(landing_seq));
    assert!(!has_migrate_subject);

    let pre_v7_bound = v7
        .read(AsOf::Commit(pre_v7_before_rebind), |view| {
            view.bound_since("DEM")
        })
        .await
        .expect("historical pre-v7 bound_since");
    assert_eq!(pre_v7_bound, Some(create_seq));
}

#[tokio::test(flavor = "multi_thread")]
async fn hot_columns_track_live_writes_without_extra_revisions() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let store = Store::open(directory.path().join("workspace.sqlite")).expect("open v7 store");
    let author = Author::new(r#"{"kind":"human","name":"sam"}"#).expect("an author");
    let mut initial = project("DEM");
    initial.repository = Some("/repo/a".into());
    let create_seq = store
        .write(Call::new(author.clone(), "project.create"), move |tx| {
            tx.create_project(&initial)
        })
        .await
        .expect("create DEM")
        .commit
        .expect("create commit")
        .seq;

    store
        .write(Call::new(author.clone(), "issue.create"), |tx| {
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "One".into(),
                status: "todo".into(),
                created_by: r#"{"kind":"human","name":"sam"}"#.into(),
                ..NewIssue::default()
            })?;
            tx.create_issue(&NewIssue {
                project: "DEM".into(),
                title: "Two".into(),
                status: "todo".into(),
                created_by: r#"{"kind":"human","name":"sam"}"#.into(),
                ..NewIssue::default()
            })
        })
        .await
        .expect("create issues");

    store
        .write(Call::new(author.clone(), "project.update"), |tx| {
            tx.update_project(
                "DEM",
                &super::ProjectChanges {
                    name: Some("Renamed project".into()),
                    repository: Some(Some("/repo/a".into())),
                    ..super::ProjectChanges::default()
                },
            )
        })
        .await
        .expect("same-repo update");
    let still_initial = store
        .read(AsOf::Now, |view| view.bound_since("DEM"))
        .await
        .expect("read bound_since");
    assert_eq!(still_initial, Some(create_seq));

    store
        .write(Call::new(author.clone(), "project.update"), |tx| {
            tx.update_project(
                "DEM",
                &super::ProjectChanges {
                    repository: Some(None),
                    ..super::ProjectChanges::default()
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
        .write(Call::new(author.clone(), "project.update"), |tx| {
            tx.update_project(
                "DEM",
                &super::ProjectChanges {
                    repository: Some(Some("/repo/b".into())),
                    ..super::ProjectChanges::default()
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
        .write(Call::new(author.clone(), "issue.claim"), |tx| {
            tx.take_claim(
                "DEM-1",
                r#"{"kind":"agent","name":"a"}"#,
                "a",
                "dem-1-a",
                "/w/a",
            )
        })
        .await
        .expect("claim 1")
        .commit
        .expect("claim1 commit")
        .seq;
    store
        .write(Call::new(author.clone(), "issue.release"), |tx| {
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
        .write(Call::new(author, "git.merged"), |tx| {
            tx.record_git_landing(&super::GitLanding {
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
