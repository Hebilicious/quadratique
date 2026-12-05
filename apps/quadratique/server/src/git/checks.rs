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
    /// Every check passed, or the commit has none.
    Passed(Vec<Check>),
    /// At least one check failed: those.
    Failed(Vec<Check>),
    /// A check still runs, or GitHub does not know the commit yet: look again later.
    Waiting,
}

impl Verdict {
    pub fn of(found: Found) -> Verdict {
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
        }
    }

    #[test]
    fn a_commit_without_checks_passes() {
        assert_eq!(Verdict::of(Found::Checks(vec![])), Verdict::Passed(vec![]));
    }

    #[test]
    fn one_failed_check_fails_even_while_others_run() {
        let failed = check("test", State::Failed);
        let verdict = Verdict::of(Found::Checks(vec![
            check("lint", State::Running),
            failed.clone(),
        ]));
        assert_eq!(verdict, Verdict::Failed(vec![failed]));
    }

    #[test]
    fn a_running_check_or_an_unknown_commit_waits() {
        let running = Found::Checks(vec![
            check("lint", State::Passed),
            check("test", State::Running),
        ]);
        assert_eq!(Verdict::of(running), Verdict::Waiting);
        assert_eq!(Verdict::of(Found::Unknown), Verdict::Waiting);
    }

    #[test]
    fn check_runs_and_statuses_read_their_states() {
        let run = |status: &str, conclusion: Option<&str>| {
            Check::from(CheckRun {
                name: "ci".into(),
                status: status.into(),
                conclusion: conclusion.map(str::to_owned),
                html_url: None,
            })
            .state
        };
        assert_eq!(run("completed", Some("success")), State::Passed);
        assert_eq!(run("completed", Some("skipped")), State::Passed);
        assert_eq!(run("completed", Some("failure")), State::Failed);
        assert_eq!(run("completed", Some("cancelled")), State::Failed);
        assert_eq!(run("in_progress", None), State::Running);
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
    }
}
