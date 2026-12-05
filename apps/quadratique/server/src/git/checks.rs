//! The checks of a commit on GitHub: its check runs and its commit statuses, read with the `gh`
//! command line that the person signed in.
//!
//! Only the name, the state and the web address of each check leave this module: never a token,
//! and never the raw answer of the API.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Gives the checks of a commit from the repository's web address and the commit.
pub type GiveChecks = dyn Fn(&str, &str) -> Result<Found, String> + Send + Sync;

/// How the server reads the checks of a commit.
#[derive(Clone)]
pub enum Checks {
    /// From GitHub, with `gh api`.
    GitHub,
    /// From a function, for tests: the repository's web address and the commit give the checks.
    Given(Arc<GiveChecks>),
}

/// What the checks of one commit say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// GitHub does not know the commit yet, for example before a push.
    Unknown,
    /// The checks of the commit, maybe none.
    Checks(Vec<Check>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: State,
    /// The page of the run, when GitHub gives one.
    pub url: Option<String>,
    /// A check run of GitHub Actions.
    pub from_actions: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Passed,
    Failed,
    Running,
}

/// The verdict on the checks of one commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Every check passed, or the commit has none and no workflow that would make one.
    Passed(Vec<Check>),
    /// At least one check failed: those.
    Failed(Vec<Check>),
    /// A check still runs, GitHub does not know the commit yet, or the commit has workflows and
    /// GitHub Actions has made no check run for it yet: look again later.
    Waiting,
}

impl Verdict {
    /// The verdict on `found`, the checks of a commit; `has_workflows` when the commit has files
    /// in `.github/workflows`.
    ///
    /// GitHub has no answer that says a commit will get no checks: GitHub Actions makes its check
    /// runs some seconds after the push, all the workflows of the push at once. So a commit with
    /// workflows waits until a run of GitHub Actions is there, and only a commit without
    /// workflows passes with no checks at all. A commit whose workflows never run for it (path
    /// filters, `[skip ci]`) waits until a person moves its issue.
    pub fn of(found: Found, has_workflows: bool) -> Verdict {
        let Found::Checks(checks) = found else {
            return Verdict::Waiting;
        };
        let failed: Vec<Check> = checks
            .iter()
            .filter(|check| check.state == State::Failed)
            .cloned()
            .collect();
        if !failed.is_empty() {
            Verdict::Failed(failed)
        } else if has_workflows && !checks.iter().any(|check| check.from_actions) {
            Verdict::Waiting
        } else if checks.iter().any(|check| check.state == State::Running) {
            Verdict::Waiting
        } else {
            Verdict::Passed(checks)
        }
    }
}

impl Checks {
    /// The checks of `commit` in the GitHub repository at `web_address`
    /// (`https://github.com/<owner>/<name>`).
    pub async fn of(
        &self,
        web_address: &str,
        commit: &str,
        limit: Duration,
    ) -> Result<Found, String> {
        match self {
            Checks::Given(given) => given(web_address, commit),
            Checks::GitHub => from_github(web_address, commit, limit).await,
        }
    }
}

async fn from_github(web_address: &str, commit: &str, limit: Duration) -> Result<Found, String> {
    let repository = web_address
        .strip_prefix("https://github.com/")
        .ok_or_else(|| format!("{web_address} is not a repository of github.com"))?;
    let runs = gh(
        &format!("repos/{repository}/commits/{commit}/check-runs?per_page=100"),
        limit,
    )
    .await?;
    let Some(runs) = runs else {
        return Ok(Found::Unknown);
    };
    let statuses = gh(
        &format!("repos/{repository}/commits/{commit}/status?per_page=100"),
        limit,
    )
    .await?;
    let Some(statuses) = statuses else {
        return Ok(Found::Unknown);
    };
    let runs: CheckRuns =
        serde_json::from_slice(&runs).map_err(|error| format!("GitHub's check runs: {error}"))?;
    let statuses: CombinedStatus = serde_json::from_slice(&statuses)
        .map_err(|error| format!("GitHub's commit statuses: {error}"))?;
    let mut checks: Vec<Check> = runs.check_runs.into_iter().map(Check::from).collect();
    checks.extend(statuses.statuses.into_iter().map(Check::from));
    Ok(Found::Checks(checks))
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    name: String,
    status: String,
    conclusion: Option<String>,
    html_url: Option<String>,
    app: Option<App>,
}

#[derive(Deserialize)]
struct App {
    slug: String,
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
struct CombinedStatus {
    statuses: Vec<CommitStatus>,
}

#[derive(Deserialize)]
struct CommitStatus {
    context: String,
    state: String,
    target_url: Option<String>,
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

/// The body of `gh api <path>`; `None` when GitHub answers that the commit is not there.
async fn gh(path: &str, limit: Duration) -> Result<Option<Vec<u8>>, String> {
    let mut child = Command::new("gh")
        .args(["api", "--method", "GET", path])
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("gh could not start: {error}"))?;
    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        unreachable!("both streams are piped");
    };
    let finished = tokio::time::timeout(limit, async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let (read_out, read_err, status) = tokio::join!(
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err),
            child.wait()
        );
        read_out?;
        read_err?;
        Ok::<_, std::io::Error>((status?, out, err))
    })
    .await;
    let (status, out, err) = match finished {
        Ok(output) => output.map_err(|error| format!("gh failed: {error}"))?,
        Err(_) => {
            let _ = child.kill().await;
            return Err(format!("gh api took more than {limit:?}"));
        }
    };
    if status.success() {
        return Ok(Some(out));
    }
    let message = String::from_utf8_lossy(&err);
    if message.contains("No commit found for SHA") {
        return Ok(None);
    }
    Err(format!("gh api {path} failed ({status})"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
            Verdict::of(Found::Checks(vec![]), false),
            Verdict::Passed(vec![])
        );
        assert_eq!(Verdict::of(Found::Checks(vec![]), true), Verdict::Waiting);
    }

    #[test]
    fn a_commit_with_workflows_waits_for_a_run_of_github_actions() {
        let other_app = Check {
            from_actions: false,
            ..check("Workers Builds", State::Passed)
        };
        assert_eq!(
            Verdict::of(Found::Checks(vec![other_app.clone()]), true),
            Verdict::Waiting
        );
        let both = vec![other_app, check("ci", State::Passed)];
        assert_eq!(
            Verdict::of(Found::Checks(both.clone()), true),
            Verdict::Passed(both)
        );
    }

    #[test]
    fn one_failed_check_fails_even_while_others_run() {
        let failed = Check {
            from_actions: false,
            ..check("deploy", State::Failed)
        };
        let verdict = Verdict::of(Found::Checks(vec![failed.clone()]), true);
        assert_eq!(verdict, Verdict::Failed(vec![failed.clone()]));
        let verdict = Verdict::of(
            Found::Checks(vec![check("lint", State::Running), failed.clone()]),
            true,
        );
        assert_eq!(verdict, Verdict::Failed(vec![failed]));
    }

    #[test]
    fn a_running_check_or_an_unknown_commit_waits() {
        let running = Found::Checks(vec![
            check("lint", State::Passed),
            check("test", State::Running),
        ]);
        assert_eq!(Verdict::of(running, true), Verdict::Waiting);
        assert_eq!(Verdict::of(Found::Unknown, false), Verdict::Waiting);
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
}
