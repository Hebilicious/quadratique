use serde::Deserialize;
use serde::de::DeserializeOwned;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Unknown,
    Checks(Vec<Check>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: State,
    pub url: Option<String>,
    pub from_actions: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Passed,
    Failed,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Passed { commit: String, checks: Vec<Check> },
    Failed { commit: String, checks: Vec<Check> },
    Waiting { running: bool },
}

impl Verdict {
    /// GitHub has no answer that says a commit will get no checks: GitHub Actions makes its check
    /// runs some seconds after the push.
    pub fn of(commit: String, found: Found, expects_actions: bool) -> Verdict {
        let Found::Checks(checks) = found else {
            return Verdict::Waiting { running: false };
        };
        let failed: Vec<Check> = checks
            .iter()
            .filter(|check| check.state == State::Failed)
            .cloned()
            .collect();
        if !failed.is_empty() {
            Verdict::Failed {
                commit,
                checks: failed,
            }
        } else if checks.iter().any(|check| check.state == State::Running) {
            Verdict::Waiting { running: true }
        } else if expects_actions && !checks.iter().any(|check| check.from_actions) {
            Verdict::Waiting { running: false }
        } else {
            Verdict::Passed { commit, checks }
        }
    }
}

#[derive(Deserialize)]
pub struct CheckSuites {
    pub check_suites: Vec<CheckSuite>,
}

#[derive(Deserialize)]
pub struct CheckSuite {
    pub id: u64,
    pub head_branch: Option<String>,
}

#[derive(Deserialize)]
pub struct SuiteId {
    pub id: u64,
}

#[derive(Deserialize)]
pub struct CheckRuns {
    pub check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
pub struct CheckRun {
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub html_url: Option<String>,
    pub app: Option<App>,
    pub check_suite: SuiteId,
}

#[derive(Deserialize)]
pub struct App {
    pub slug: String,
}

impl From<CheckRun> for Check {
    fn from(run: CheckRun) -> Check {
        let state = match (run.status.as_str(), run.conclusion.as_deref()) {
            ("completed", Some("success" | "neutral" | "skipped")) => State::Passed,
            ("completed", _) => State::Failed,
            _ => State::Running,
        };
        Check {
            name: run.name,
            state,
            url: run.html_url,
            from_actions: run.app.is_some_and(|app| app.slug == "github-actions"),
        }
    }
}

#[derive(Deserialize)]
pub struct CombinedStatus {
    pub statuses: Vec<CommitStatus>,
}

#[derive(Deserialize)]
pub struct CommitStatus {
    pub context: String,
    pub state: String,
    pub target_url: Option<String>,
}

impl From<CommitStatus> for Check {
    fn from(status: CommitStatus) -> Check {
        let state = match status.state.as_str() {
            "success" => State::Passed,
            "pending" => State::Running,
            _ => State::Failed,
        };
        Check {
            name: status.context,
            state,
            url: status.target_url.filter(|url| !url.is_empty()),
            from_actions: false,
        }
    }
}

pub fn branch_suite_ids(suites: Vec<CheckSuites>, branch: &str) -> Vec<u64> {
    suites
        .into_iter()
        .flat_map(|page| page.check_suites)
        .filter(|suite| suite.head_branch.as_deref() == Some(branch))
        .map(|suite| suite.id)
        .collect()
}

pub fn checks_from(
    suite_ids: &[u64],
    runs: Vec<CheckRuns>,
    statuses: Vec<CombinedStatus>,
) -> Vec<Check> {
    let mut checks: Vec<Check> = runs
        .into_iter()
        .flat_map(|page| page.check_runs)
        .filter(|run| suite_ids.contains(&run.check_suite.id))
        .map(Check::from)
        .collect();
    checks.extend(
        statuses
            .into_iter()
            .flat_map(|page| page.statuses)
            .map(Check::from),
    );
    checks
}

/// serde's message quotes the value it could not read, which must not reach a log.
pub fn parse_github_json<T: DeserializeOwned>(what: &str, body: &[u8]) -> Result<T, String> {
    serde_json::from_slice(body)
        .map_err(|_| format!("GitHub's {what} are not in the form this server reads"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "c0ffee";

    fn passed(checks: Vec<Check>) -> Verdict {
        Verdict::Passed {
            commit: C.into(),
            checks,
        }
    }

    fn failed_on(checks: Vec<Check>) -> Verdict {
        Verdict::Failed {
            commit: C.into(),
            checks,
        }
    }

    fn check(name: &str, state: State) -> Check {
        Check {
            name: name.into(),
            state,
            url: None,
            from_actions: true,
        }
    }

    #[test]
    fn a_commit_without_checks_passes_only_when_it_has_no_workflows() {
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(vec![]), false),
            passed(vec![])
        );
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(vec![]), true),
            Verdict::Waiting { running: false }
        );
    }

    #[test]
    fn a_commit_with_workflows_waits_for_a_run_of_github_actions() {
        let other_app = Check {
            from_actions: false,
            ..check("Workers Builds", State::Passed)
        };
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(vec![other_app.clone()]), true),
            Verdict::Waiting { running: false }
        );
        let both = vec![other_app, check("ci", State::Passed)];
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(both.clone()), true),
            passed(both)
        );
    }

    #[test]
    fn one_failed_check_fails_even_while_others_run() {
        let failed = Check {
            from_actions: false,
            ..check("deploy", State::Failed)
        };
        let verdict = Verdict::of(C.into(), Found::Checks(vec![failed.clone()]), true);
        assert_eq!(verdict, failed_on(vec![failed.clone()]));
        let verdict = Verdict::of(
            C.into(),
            Found::Checks(vec![check("lint", State::Running), failed.clone()]),
            true,
        );
        assert_eq!(verdict, failed_on(vec![failed]));
    }

    #[test]
    fn a_running_check_or_an_unknown_commit_waits() {
        let running = Found::Checks(vec![
            check("lint", State::Passed),
            check("test", State::Running),
        ]);
        assert_eq!(
            Verdict::of(C.into(), running, true),
            Verdict::Waiting { running: true }
        );
        assert_eq!(
            Verdict::of(C.into(), Found::Unknown, false),
            Verdict::Waiting { running: false }
        );
    }

    #[test]
    fn check_runs_and_statuses_read_their_states_and_their_app() {
        let run = |status: &str, conclusion: Option<&str>, app: &str| {
            Check::from(CheckRun {
                name: "ci".into(),
                status: status.into(),
                conclusion: conclusion.map(str::to_owned),
                html_url: None,
                app: Some(App { slug: app.into() }),
                check_suite: SuiteId { id: 1 },
            })
        };
        let state = |status, conclusion| run(status, conclusion, "github-actions").state;
        assert_eq!(state("completed", Some("success")), State::Passed);
        assert_eq!(state("completed", Some("skipped")), State::Passed);
        assert_eq!(state("completed", Some("failure")), State::Failed);
        assert_eq!(state("completed", Some("cancelled")), State::Failed);
        assert_eq!(state("in_progress", None), State::Running);
        assert!(run("queued", None, "github-actions").from_actions);
        assert!(!run("queued", None, "cloudflare-workers-and-pages").from_actions);
        let status = |state: &str| {
            Check::from(CommitStatus {
                context: "deploy".into(),
                state: state.into(),
                target_url: Some(String::new()),
            })
        };
        assert_eq!(status("success").state, State::Passed);
        assert_eq!(status("pending").state, State::Running);
        assert_eq!(status("error").state, State::Failed);
        assert_eq!(status("error").url, None);
        assert!(!status("success").from_actions);
    }

    #[test]
    fn only_the_runs_of_the_default_branch_s_suites_count_and_pages_join() {
        let suites: Vec<CheckSuites> = serde_json::from_str(
            r#"[{"check_suites":[{"id":1,"head_branch":"main"},{"id":2,"head_branch":"parse-headers"}]},
                {"check_suites":[{"id":3,"head_branch":"v1.0.0"}]}]"#,
        )
        .unwrap();
        let run = |name: &str, suite: u64| {
            format!(
                r#"{{"name":"{name}","status":"completed","conclusion":"success","html_url":null,"app":{{"slug":"github-actions"}},"check_suite":{{"id":{suite}}}}}"#
            )
        };
        let runs: Vec<CheckRuns> = serde_json::from_str(&format!(
            r#"[{{"check_runs":[{},{}]}},{{"check_runs":[{}]}}]"#,
            run("ci", 1),
            run("feature ci", 2),
            run("publish", 3)
        ))
        .unwrap();
        let statuses: Vec<CombinedStatus> = serde_json::from_str(
            r#"[{"statuses":[{"context":"deploy","state":"success","target_url":null}]}]"#,
        )
        .unwrap();
        let ids = branch_suite_ids(suites, "main");
        let names: Vec<String> = checks_from(&ids, runs, statuses)
            .into_iter()
            .map(|check| check.name)
            .collect();
        assert_eq!(names, ["ci", "deploy"]);
    }

    #[test]
    fn an_answer_github_did_not_give_is_refused_without_its_values() {
        let refused =
            parse_github_json::<Vec<CheckRuns>>("check runs", br#"{"check_runs":"SECRET"}"#)
                .err()
                .unwrap();
        assert!(!refused.contains("SECRET"), "{refused}");
    }
}
