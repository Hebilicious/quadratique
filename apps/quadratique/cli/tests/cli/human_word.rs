//! Rule 4 of `docs/decisions/0002-claims-of-agents-that-ended.md` on the command line: an agent
//! moves an issue assigned to the human, or releases another agent's claim before review, with
//! the human's words and its confidence.

use crate::support::{Home, Repository};

const WORDS: &str = "Yes, MIT. Close it.";

#[test]
fn rule_4_an_agent_on_the_command_line_moves_an_issue_assigned_to_the_human_only_at_high_confidence()
 {
    let home = Home::started();
    let repository = Repository::new();
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "DEM", "--name", "Demo"])
        .run()
        .ok();
    let created = home
        .quadratique(&repository.root)
        .args([
            "create",
            "--title",
            "Choose the license",
            "--acceptance",
            "The human chose a license.",
            "--assignee",
            r#"{"kind":"human"}"#,
        ])
        .run()
        .ok();
    let issue = created["issue"]["id"].as_str().expect("an issue id");
    let agent = |args: &[&str]| {
        home.quadratique(&repository.root)
            .env("CLAUDECODE", "1")
            .args(args)
            .run()
    };
    let revision = || {
        home.quadratique(&repository.root)
            .args(["show", "--issue", issue])
            .run()
            .ok()["issue"]["revision"]
            .to_string()
    };

    let refused = agent(&[
        "issue",
        "update",
        "--issue",
        issue,
        "--revision",
        &revision(),
        "--status",
        "done",
    ]);
    assert_eq!(refused.code, 1, "{refused:?}");
    assert_eq!(refused.json()["_tag"], "HumanOnly", "{refused:?}");

    let left = agent(&[
        "issue",
        "update",
        "--issue",
        issue,
        "--revision",
        &revision(),
        "--status",
        "done",
        "--humanWords",
        WORDS,
        "--confidence",
        "medium",
    ])
    .ok();
    assert_eq!(left["leftForHuman"], true, "{left}");
    assert_eq!(left["issue"]["status"], "todo", "{left}");

    let moved = agent(&[
        "issue",
        "update",
        "--issue",
        issue,
        "--revision",
        &revision(),
        "--status",
        "done",
        "--humanWords",
        WORDS,
        "--confidence",
        "high",
    ])
    .ok();
    assert_eq!(moved["issue"]["status"], "done", "{moved}");

    let too_long = "w".repeat(401);
    let refused = agent(&[
        "issue",
        "update",
        "--issue",
        issue,
        "--revision",
        &revision(),
        "--humanWords",
        &too_long,
        "--confidence",
        "high",
    ]);
    assert_ne!(refused.code, 0, "{refused:?}");
    let refused = agent(&[
        "issue",
        "update",
        "--issue",
        issue,
        "--revision",
        &revision(),
        "--humanWords",
        WORDS,
        "--confidence",
        "certain",
    ]);
    assert_ne!(refused.code, 0, "{refused:?}");
}

#[test]
fn rule_4_the_skill_says_the_words_are_what_the_human_said_to_the_agent_in_this_session() {
    let skill = include_str!("../../../skill/quadratique/SKILL.md");
    let lines: Vec<&str> = skill
        .lines()
        .filter(|line| line.contains("--humanWords"))
        .collect();
    assert!(!lines.is_empty(), "the skill must mention --humanWords");
    for line in lines {
        assert!(line.contains("said to you in this session"), "{line}");
    }
}

#[test]
fn rule_4_the_old_name_issue_close_takes_the_humans_words_as_issue_finish_does() {
    let home = Home::started();
    let repository = Repository::new();
    let worktree = repository.worktree("audit");
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "DEM", "--name", "Demo"])
        .run()
        .ok();
    let decision = |title: &str| {
        let issue = home
            .quadratique(&repository.root)
            .args(["create", "--title", title, "--acceptance", "It is done."])
            .run()
            .ok()["issue"]["id"]
            .as_str()
            .expect("an issue id")
            .to_owned();
        home.quadratique(&worktree)
            .env("CLAUDECODE", "1")
            .args(["claim", "--issue", &issue])
            .run()
            .ok();
        let revision = home
            .quadratique(&repository.root)
            .args(["show", "--issue", &issue])
            .run()
            .ok()["issue"]["revision"]
            .to_string();
        home.quadratique(&repository.root)
            .args([
                "issue",
                "update",
                "--issue",
                &issue,
                "--revision",
                &revision,
                "--assignee",
                r#"{"kind":"human"}"#,
            ])
            .run()
            .ok();
        issue
    };
    let finish = |verb: &str, issue: &str| {
        home.quadratique(&worktree)
            .env("CLAUDECODE", "1")
            .args([
                "issue",
                verb,
                "--issue",
                issue,
                "--evidence",
                "read it",
                "--humanWords",
                WORDS,
                "--confidence",
                "high",
            ])
            .run()
            .ok()
    };

    let closed = finish("close", &decision("Through the old name"));
    let finished = finish("finish", &decision("Through the new name"));

    for answer in [&closed, &finished] {
        assert_eq!(answer["issue"]["status"], "in-review", "{answer}");
        let note = answer["issue"]["notes"][0]["text"]
            .as_str()
            .expect("a note");
        assert!(
            note.contains(&format!("with high confidence: \"{WORDS}\"")),
            "{note}"
        );
    }
}

#[test]
fn rule_4_the_commands_over_several_issues_take_no_humans_words() {
    let home = Home::started();
    let repository = Repository::new();
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "DEM", "--name", "Demo"])
        .run()
        .ok();
    for command in [
        &["finish"][..],
        &["close"][..],
        &["issues", "finish"][..],
        &["issues", "close"][..],
    ] {
        for flags in [
            &["--humanWords", WORDS, "--confidence", "high"][..],
            &["--confidence", "high"][..],
        ] {
            let mut args: Vec<&str> = command.to_vec();
            args.extend(["--issue", "DEM-1", "--evidence", "read it"]);
            args.extend(flags);
            let refused = home
                .quadratique(&repository.root)
                .env("CLAUDECODE", "1")
                .args(&args)
                .run();
            assert_eq!(refused.code, 3, "{args:?}: {refused:?}");
            assert_eq!(refused.stdout, "", "{args:?}: {refused:?}");
            let said = refused.stderr.trim_end();
            assert_eq!(said.lines().count(), 1, "{args:?}: {refused:?}");
            assert!(said.contains(flags[0]), "{args:?}: {said}");
        }
    }
}

#[test]
fn rule_4_an_agent_on_the_command_line_releases_another_agents_in_progress_claim_on_the_humans_words()
 {
    let home = Home::started();
    let repository = Repository::new();
    let worker_a = repository.worktree("dead-worker");
    let worker_b = repository.worktree("cleanup");
    home.quadratique(&repository.root)
        .args(["project", "create", "--key", "DEM", "--name", "Demo"])
        .run()
        .ok();
    let issue = home
        .quadratique(&repository.root)
        .args([
            "create",
            "--title",
            "Stuck performance work",
            "--acceptance",
            "Benchmarks pass.",
        ])
        .run()
        .ok()["issue"]["id"]
        .as_str()
        .expect("an issue id")
        .to_owned();
    home.quadratique(&worker_a)
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_SESSION_ID", "dead-session")
        .args(["claim", "--issue", &issue])
        .run()
        .ok();

    let other_agent = |args: &[&str]| {
        home.quadratique(&worker_b)
            .env("ANTIGRAVITY_AGENT", "1")
            .env("ANTIGRAVITY_CONVERSATION_ID", "cleanup-session")
            .args(args)
            .run()
    };

    let refused = other_agent(&["release", "--issue", &issue, "--reason", "looks stale"]);
    assert_eq!(refused.code, 1, "{refused:?}");
    assert_eq!(refused.json()["_tag"], "Held", "{refused:?}");

    let left = other_agent(&[
        "release",
        "--issue",
        &issue,
        "--reason",
        "checking stale claim",
        "--humanWords",
        "maybe later",
        "--confidence",
        "low",
    ])
    .ok();
    assert_eq!(left["leftForHuman"], true, "{left}");
    assert_eq!(left["issue"]["status"], "in-progress", "{left}");

    let released = other_agent(&[
        "release",
        "--issue",
        &issue,
        "--reason",
        "Owner approved releasing dead worker claim",
        "--humanWords",
        "go ahead",
        "--confidence",
        "high",
    ])
    .ok();
    assert_eq!(released["issue"]["status"], "todo", "{released}");
    assert!(released.get("leftForHuman").is_none(), "{released}");
    assert!(released["issue"].get("claim").is_none(), "{released}");

    let shown = home
        .quadratique(&repository.root)
        .args(["show", "--issue", &issue])
        .run()
        .ok()["issue"]
        .clone();
    let notes = shown["notes"].as_array().expect("notes");
    assert_eq!(notes.len(), 3, "{shown}");
    let freed = notes[1]["text"].as_str().expect("freed note");
    assert!(freed.contains("branch dead-worker"), "{freed}");
    assert!(freed.contains("moved to todo"), "{freed}");
    assert!(
        freed.contains("Reason: Owner approved releasing dead worker claim"),
        "{freed}"
    );
    let words = notes[2]["text"].as_str().expect("words note");
    assert!(
        words.contains("with high confidence: \"go ahead\""),
        "{words}"
    );
}
