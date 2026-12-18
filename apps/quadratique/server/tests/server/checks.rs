use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use quadratique_server::git::checks::{Check, Checks, Found, State};
use quadratique_server::git::watcher::{Checking, Watcher};
use quadratique_server::store::{
    AsOf, Author, Call, IssueRecord, NewIssue, Project, Store, StoreError, Workflow, WorkflowStatus,
};
use tempfile::TempDir;

use crate::repository::{Repository, git};
use crate::support::{HANG_GUARD, within};

const GIT_LIMIT: Duration = Duration::from_secs(3);
const WEB_ADDRESS: &str = "https://github.com/demo/parser";
const CODE: &[(&str, &str)] = &[
    ("todo", "unstarted"),
    ("in-progress", "started"),
    ("in-review", "started"),
    ("merged", "started"),
    ("done", "completed"),
    ("canceled", "canceled"),
];
const FINISHED: &[(&str, &str)] = &[
    ("todo", "unstarted"),
    ("in-progress", "started"),
    ("in-review", "started"),
    ("merged", "completed"),
    ("done", "completed"),
];
const PIPELINE: &[(&str, &str)] = &[
    ("todo", "unstarted"),
    ("in-progress", "started"),
    ("in-review", "started"),
    ("merged", "started"),
    ("staging", "started"),
    ("production", "started"),
    ("done", "completed"),
];

fn moves(checks: Option<&str>) -> String {
    let checks = checks.map_or(String::new(), |status| format!(r#","checks":"{status}""#));
    format!(
        r#"{{"claim":"in-progress","merge":"merged","release":"todo","review":"in-review"{checks}}}"#
    )
}

fn check(name: &str, state: State) -> Check {
    Check {
        name: name.into(),
        state,
        url: Some(format!("{WEB_ADDRESS}/actions/runs/{name}")),
        from_actions: true,
    }
}

#[derive(Default)]
struct GitHubState {
    responses: BTreeMap<String, Found>,
    calls: Vec<String>,
    branches: Vec<(String, String)>,
}

#[derive(Clone, Default)]
struct GitHub(Arc<Mutex<GitHubState>>);

impl GitHub {
    fn set(&self, commit: &str, checks: Vec<Check>) {
        self.0
            .lock()
            .expect("the table")
            .responses
            .insert(commit.to_owned(), Found::Checks(checks));
    }

    fn calls(&self) -> Vec<String> {
        self.0.lock().expect("the table").calls.clone()
    }

    fn branches(&self) -> Vec<(String, String)> {
        self.0.lock().expect("the table").branches.clone()
    }

    fn clear_calls(&self) {
        let mut guard = self.0.lock().expect("the table");
        guard.calls.clear();
        guard.branches.clear();
    }

    fn checks(&self) -> Checks {
        let state = Arc::clone(&self.0);
        Checks::Given(Arc::new(
            move |web_address: &str, commit: &str, branch: &str| {
                assert_eq!(web_address, WEB_ADDRESS);
                let mut guard = state.lock().expect("the table");
                guard.calls.push(commit.to_owned());
                guard.branches.push((commit.to_owned(), branch.to_owned()));
                Ok(guard
                    .responses
                    .get(commit)
                    .cloned()
                    .unwrap_or(Found::Unknown))
            },
        ))
    }
}

struct Board {
    store: Store,
    repository: Repository,
    github: GitHub,
    watcher: Watcher,
    _directory: TempDir,
}

fn author() -> Author {
    Author::new(r#"{"kind":"human","name":"sam"}"#).expect("a valid actor")
}

impl Board {
    async fn open(statuses: &[(&str, &str)], checks: Option<&str>) -> Board {
        Board::open_every(statuses, checks, Duration::ZERO).await
    }

    async fn open_every(statuses: &[(&str, &str)], checks: Option<&str>, every: Duration) -> Board {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let store =
            Store::open(directory.path().join("workspace.sqlite")).expect("the store opens");
        let repository = Repository::new();
        git(
            &repository.root,
            &["remote", "add", "origin", &format!("{WEB_ADDRESS}.git")],
        );
        git(
            &repository.root,
            &["config", "branch.main.remote", "origin"],
        );
        git(
            &repository.root,
            &["config", "branch.main.merge", "refs/heads/main"],
        );
        let project = Project {
            key: "ABC".into(),
            name: "Project ABC".into(),
            repository: Some(repository.common_dir()),
            default_branch: "main".into(),
            extra: "{}".into(),
            workflow: Workflow {
                statuses: statuses
                    .iter()
                    .map(|(key, category)| WorkflowStatus {
                        key: (*key).into(),
                        name: (*key).into(),
                        category: (*category).into(),
                    })
                    .collect(),
                moves: moves(checks),
            },
            ..Project::default()
        };
        store
            .write(Call::new(author(), "project.create"), move |tx| {
                tx.create_project(&project)
            })
            .await
            .expect("the project is created");
        let github = GitHub::default();
        git(
            &repository.root,
            &["update-ref", "refs/remotes/origin/main", "HEAD"],
        );
        let watcher = Watcher::start_checking(
            store.clone(),
            HANG_GUARD * 10,
            GIT_LIMIT,
            HANG_GUARD,
            Checking {
                checks: github.checks(),
                every,
            },
        );
        within("the first look", watcher.look()).await;
        Board {
            store,
            repository,
            github,
            watcher,
            _directory: directory,
        }
    }

    async fn issue_in_review(&self) -> String {
        let issue = NewIssue {
            project: "ABC".into(),
            title: "Parse the headers".into(),
            status: "in-review".into(),
            created_by: r#"{"kind":"human","name":"sam"}"#.into(),
            ..NewIssue::default()
        };
        self.store
            .write(Call::new(author(), "issue.create"), move |tx| {
                tx.create_issue(&issue)
                    .map(|created| created.id().to_owned())
            })
            .await
            .expect("the issue is created")
            .value
    }

    fn land(&self, issue: &str) -> String {
        let landing = self.commit_unpushed(issue);
        self.push_origin_main();
        landing
    }

    fn commit_unpushed(&self, issue: &str) -> String {
        self.repository.commit(
            &self.repository.root,
            "parser.rs",
            &format!("Parse the headers\n\nRefs: {issue}"),
        )
    }

    fn push_origin_main(&self) {
        self.push_ref("refs/remotes/origin/main");
    }

    fn push_ref(&self, remote_ref: &str) {
        git(&self.repository.root, &["update-ref", remote_ref, "main"]);
    }

    fn land_with_workflows(&self, issue: &str, files: &[(&str, &str)]) -> String {
        for (relative, contents) in files {
            let path = self.repository.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("the file's parent folder");
            }
            std::fs::write(&path, contents).expect("the workflow file");
            git(&self.repository.root, &["add", relative]);
        }
        let message = format!("Add workflows\n\nRefs: {issue}");
        git(
            &self.repository.root,
            &["commit", "--quiet", "--message", &message],
        );
        let landing = self.repository.tip(&self.repository.root, "HEAD");
        self.push_origin_main();
        landing
    }

    fn land_with_a_workflow(&self, issue: &str) -> String {
        self.land_with_workflows(
            issue,
            &[(".github/workflows/ci.yml", "name: CI\non: push\njobs: {}\n")],
        )
    }

    async fn look(&self) {
        within("a look", self.watcher.look()).await;
    }

    async fn issue(&self, id: &str) -> (IssueRecord, Vec<String>) {
        let id = id.to_owned();
        self.store
            .read(AsOf::Now, move |view| {
                let record = view.issue(&id)?.expect("the issue exists");
                let notes = view.notes(&id, 50)?;
                Ok::<_, StoreError>((record, notes.into_iter().map(|note| note.text).collect()))
            })
            .await
            .expect("the issue is readable")
    }

    async fn status(&self, id: &str) -> String {
        self.issue(id).await.0.status
    }

    async fn stop(self) {
        within("the watcher's stop", self.watcher.stop()).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_issue_whose_landing_commit_has_every_check_green_moves_to_done_with_evidence() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land(&issue);
    board.github.set(
        &landing,
        vec![check("ci", State::Passed), check("lint", State::Passed)],
    );

    board.look().await;

    let (record, _) = board.issue(&issue).await;
    assert_eq!(record.status, "done");
    let evidence = record.evidence.expect("the move adds evidence");
    assert!(evidence.contains(&landing), "{evidence}");
    for run in ["ci", "lint"] {
        assert!(
            evidence.contains(&format!("{WEB_ADDRESS}/actions/runs/{run}")),
            "{evidence}"
        );
    }
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_check_leaves_the_issue_merged_with_a_note_and_a_newer_green_commit_does_not_move_it()
 {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land(&issue);
    board.github.set(
        &landing,
        vec![check("ci", State::Failed), check("lint", State::Passed)],
    );

    board.look().await;
    board.look().await;

    let (record, notes) = board.issue(&issue).await;
    assert_eq!(record.status, "merged");
    assert_eq!(notes.len(), 1, "one note, however many looks: {notes:?}");
    assert!(notes[0].contains(&landing), "{}", notes[0]);
    assert!(
        notes[0].contains(&format!("{WEB_ADDRESS}/actions/runs/ci")),
        "{}",
        notes[0]
    );
    assert!(!notes[0].contains("runs/lint"), "{}", notes[0]);

    let newer = board
        .repository
        .commit(&board.repository.root, "readme.md", "Fix the build");
    board.push_origin_main();
    board.github.set(&newer, vec![check("ci", State::Passed)]);
    board.look().await;

    assert_eq!(board.status(&issue).await, "merged");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_commit_with_no_workflows_and_no_checks_moves_the_issue_to_done() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land(&issue);
    board.github.set(&landing, vec![]);

    board.look().await;

    let (record, _) = board.issue(&issue).await;
    assert_eq!(record.status, "done");
    let evidence = record.evidence.expect("the move adds evidence");
    assert!(evidence.contains(&landing), "{evidence}");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_commit_with_workflows_waits_for_a_run_of_github_actions() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land_with_a_workflow(&issue);
    board.github.set(&landing, vec![]);

    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");

    let other_app = Check {
        from_actions: false,
        ..check("Workers Builds", State::Passed)
    };
    board.github.set(&landing, vec![other_app.clone()]);
    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");

    board
        .github
        .set(&landing, vec![other_app, check("ci", State::Passed)]);
    board.look().await;
    assert_eq!(board.status(&issue).await, "done");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn running_checks_leave_the_issue_merged_and_the_next_look_moves_it() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land(&issue);
    board.github.set(
        &landing,
        vec![check("ci", State::Running), check("lint", State::Passed)],
    );

    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");

    board.github.set(
        &landing,
        vec![check("ci", State::Passed), check("lint", State::Passed)],
    );
    board.look().await;

    assert_eq!(board.status(&issue).await, "done");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_commit_unknown_to_github_leaves_the_issue_merged() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    board.land(&issue);

    board.look().await;

    assert_eq!(board.status(&issue).await, "merged");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_with_no_checks_move_keeps_the_issue_merged_after_its_checks_pass() {
    let board = Board::open(CODE, None).await;
    let issue = board.issue_in_review().await;
    let landing = board.land(&issue);
    board.github.set(&landing, vec![check("ci", State::Passed)]);

    board.look().await;
    board.look().await;

    assert_eq!(board.status(&issue).await, "merged");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checks_move_to_staging_moves_the_issue_to_staging_and_nothing_moves_it_further() {
    let board = Board::open(PIPELINE, Some("staging")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land(&issue);
    board.github.set(&landing, vec![check("ci", State::Passed)]);

    board.look().await;
    assert_eq!(board.status(&issue).await, "staging");

    board.look().await;
    assert_eq!(board.status(&issue).await, "staging");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_that_github_s_main_lacks_waits_even_with_green_checks() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.commit_unpushed(&issue);
    board
        .github
        .set(&landing, vec![check("feature ci", State::Passed)]);

    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");

    board.push_origin_main();
    board.look().await;
    assert_eq!(board.status(&issue).await, "done");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_landing_commit_decides_when_a_newer_commit_reaches_github_in_the_same_push() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.commit_unpushed(&issue);
    let newer = board
        .repository
        .commit(&board.repository.root, "readme.md", "Fix the build");
    board.push_origin_main();
    board.github.set(&landing, vec![check("ci", State::Failed)]);
    board.github.set(&newer, vec![check("ci", State::Passed)]);

    board.look().await;

    let (record, notes) = board.issue(&issue).await;
    assert_eq!(record.status, "merged");
    assert!(
        notes.iter().any(|note| note.contains(&landing)),
        "{notes:?}"
    );
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_commit_of_a_merged_branch_is_judged_once_on_the_merge_commit() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let feature = board.repository.worktree("parse-headers");
    let first = board.repository.commit(
        &feature,
        "parser.rs",
        &format!("Parse the headers\n\nRefs: {issue}"),
    );
    let second = board.repository.commit(
        &feature,
        "lexer.rs",
        &format!("Read the header names\n\nRefs: {issue}"),
    );
    board
        .repository
        .commit(&board.repository.root, "readme.md", "Say what it parses");
    let merge = board
        .repository
        .merge(&["--no-ff", "-m", "Merge parse-headers", "parse-headers"]);
    board.push_origin_main();
    board
        .github
        .set(&first, vec![check("feature ci", State::Passed)]);
    board
        .github
        .set(&second, vec![check("feature ci", State::Passed)]);
    board.github.set(&merge, vec![check("ci", State::Failed)]);

    board.look().await;

    let (record, notes) = board.issue(&issue).await;
    assert_eq!(record.status, "merged");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(&merge), "{notes:?}");

    board.github.set(&merge, vec![check("ci", State::Passed)]);
    board.look().await;

    let (record, _) = board.issue(&issue).await;
    assert_eq!(record.status, "done");
    let evidence = record.evidence.expect("the move adds evidence");
    assert_eq!(evidence.matches(&merge).count(), 1, "{evidence}");
    assert!(
        !evidence.contains(&first) && !evidence.contains(&second),
        "{evidence}"
    );
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tracked_remote_branch_counts_when_default_branch_tracks_another_branch() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    git(
        &board.repository.root,
        &["config", "branch.main.merge", "refs/heads/bartering"],
    );
    board.push_ref("refs/remotes/origin/bartering");
    let landing = board.commit_unpushed(&issue);
    board.push_origin_main();
    board.github.set(&landing, vec![check("ci", State::Passed)]);

    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");
    assert!(board.github.branches().is_empty());

    board.push_ref("refs/remotes/origin/bartering");
    board.look().await;
    assert_eq!(board.status(&issue).await, "done");
    assert_eq!(board.github.branches(), vec![(landing, "bartering".into())]);
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_fall_back_to_default_branch_when_merge_config_is_unset_or_not_a_head() {
    let board = Board::open(CODE, Some("done")).await;
    git(
        &board.repository.root,
        &["config", "--unset", "branch.main.merge"],
    );
    let first = board.issue_in_review().await;
    let first_landing = board.land(&first);
    board
        .github
        .set(&first_landing, vec![check("ci", State::Passed)]);

    board.look().await;
    assert_eq!(board.status(&first).await, "done");
    assert_eq!(
        board.github.branches(),
        vec![(first_landing, "main".into())]
    );

    board.github.clear_calls();
    git(
        &board.repository.root,
        &["config", "branch.main.merge", "refs/tags/v1"],
    );
    let second = board.issue_in_review().await;
    let second_landing = board.land(&second);
    board
        .github
        .set(&second_landing, vec![check("ci", State::Passed)]);

    board.look().await;
    assert_eq!(board.status(&second).await, "done");
    assert_eq!(
        board.github.branches(),
        vec![(second_landing, "main".into())]
    );

    board.github.clear_calls();
    git(
        &board.repository.root,
        &["config", "branch.main.merge", "refs/heads/"],
    );
    let third = board.issue_in_review().await;
    let third_landing = board.land(&third);
    board
        .github
        .set(&third_landing, vec![check("ci", State::Passed)]);

    board.look().await;
    assert_eq!(board.status(&third).await, "done");
    assert_eq!(
        board.github.branches(),
        vec![(third_landing, "main".into())]
    );
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tracked_remote_branch_uses_configured_non_origin_remote() {
    let board = Board::open(CODE, Some("done")).await;
    git(
        &board.repository.root,
        &["remote", "add", "upstream", &format!("{WEB_ADDRESS}.git")],
    );
    git(
        &board.repository.root,
        &["config", "branch.main.remote", "upstream"],
    );
    git(
        &board.repository.root,
        &["config", "branch.main.merge", "refs/heads/release/v2"],
    );
    let issue = board.issue_in_review().await;
    let landing = board.commit_unpushed(&issue);
    board.push_ref("refs/remotes/upstream/release/v2");
    board.github.set(&landing, vec![check("ci", State::Passed)]);

    board.look().await;
    assert_eq!(board.status(&issue).await, "done");
    assert_eq!(
        board.github.branches(),
        vec![(landing, "release/v2".into())]
    );
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_check_adds_no_note_once_the_issue_left_merged() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    board.land(&issue);
    board.look().await;
    let id = issue.clone();
    board
        .store
        .write(Call::new(author(), "issue.update"), move |tx| {
            tx.set_status(&id, "done")
        })
        .await
        .expect("the human moves the issue");
    let landing = board.repository.tip(&board.repository.root, "HEAD");
    board.github.set(&landing, vec![check("ci", State::Failed)]);

    board.look().await;

    let (record, notes) = board.issue(&issue).await;
    assert_eq!(record.status, "done");
    assert!(notes.is_empty(), "{notes:?}");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_completed_merge_status_moves_on_to_the_checks_status() {
    let board = Board::open(FINISHED, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land(&issue);
    board.github.set(&landing, vec![check("ci", State::Passed)]);

    board.look().await;

    assert_eq!(board.status(&issue).await, "done");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_commit_with_only_non_push_workflows_and_no_checks_moves_to_done() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land_with_workflows(
        &issue,
        &[
            (
                ".github/workflows/dalari.yml",
                "name: Dalari\non:\n  workflow_dispatch:\njobs: {}\n",
            ),
            (
                ".github/workflows/pr.yaml",
                "name: PR\non: [pull_request, schedule, release]\njobs: {}\n",
            ),
            (".github/workflows/README.md", "not a workflow\n"),
            (
                ".github/workflows/templates/ci.yml",
                "name: Ignored nested\non: push\njobs: {}\n",
            ),
        ],
    );
    board.github.set(&landing, vec![]);

    board.look().await;

    let (record, _) = board.issue(&issue).await;
    assert_eq!(record.status, "done");
    let evidence = record.evidence.expect("the move adds evidence");
    assert!(evidence.contains(&landing), "{evidence}");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn push_workflows_in_list_and_mapping_forms_wait_for_github_actions() {
    let board = Board::open(CODE, Some("done")).await;

    for workflow in [
        (".github/workflows/ci.yml", "on: [pull_request, push]\n"),
        (
            ".github/workflows/ci.yaml",
            "\"on\":\n  push:\n    branches: [main]\n",
        ),
    ] {
        let issue = board.issue_in_review().await;
        let landing = board.land_with_workflows(&issue, &[workflow]);
        board.github.set(&landing, vec![]);
        board.look().await;
        assert_eq!(board.status(&issue).await, "merged");

        board.github.set(&landing, vec![check("ci", State::Passed)]);
        board.look().await;
        assert_eq!(board.status(&issue).await, "done");
    }
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_workflow_file_fails_safe_and_waits_for_github_actions() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let landing = board.land_with_workflows(
        &issue,
        &[
            (".github/workflows/manual.yml", "on: workflow_dispatch\n"),
            (".github/workflows/broken.yml", "on: [push\n"),
        ],
    );
    board.github.set(&landing, vec![]);

    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");

    board.github.set(&landing, vec![check("ci", State::Passed)]);
    board.look().await;
    assert_eq!(board.status(&issue).await, "done");
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_commit_is_not_polled_again_before_its_cooldown_elapses() {
    let board = Board::open_every(CODE, Some("done"), Duration::from_secs(60)).await;
    let issue = board.issue_in_review().await;
    let landing = board.land_with_a_workflow(&issue);
    board.github.set(&landing, vec![]);

    board.look().await;
    board.look().await;

    assert_eq!(board.status(&issue).await, "merged");
    assert_eq!(board.github.calls(), vec![landing]);
    board.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_passed_commit_of_a_multi_commit_issue_is_not_queried_again_while_another_waits() {
    let board = Board::open(CODE, Some("done")).await;
    let issue = board.issue_in_review().await;
    let first = board.land(&issue);
    let second = board.repository.commit(
        &board.repository.root,
        "lexer.rs",
        &format!("Finish headers\n\nRefs: {issue}"),
    );
    board.push_origin_main();
    board.github.set(&first, vec![check("ci", State::Passed)]);
    board.github.set(&second, vec![check("ci", State::Running)]);

    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");
    assert_eq!(
        board
            .github
            .calls()
            .iter()
            .filter(|commit| *commit == &first)
            .count(),
        1
    );

    board.github.clear_calls();
    board.look().await;
    assert_eq!(board.status(&issue).await, "merged");
    assert_eq!(board.github.calls(), vec![second.clone()]);

    board.github.clear_calls();
    board.github.set(&second, vec![check("ci", State::Passed)]);
    board.look().await;
    let (record, _) = board.issue(&issue).await;
    assert_eq!(record.status, "done");
    assert_eq!(board.github.calls(), vec![second.clone()]);
    let evidence = record.evidence.expect("the move adds evidence");
    assert!(
        evidence.contains(&first) && evidence.contains(&second),
        "{evidence}"
    );
    board.stop().await;
}
