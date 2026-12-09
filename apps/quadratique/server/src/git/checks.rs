use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub type GiveChecks = dyn Fn(&str, &str) -> Result<Found, String> + Send + Sync;

#[derive(Clone)]
pub enum Checks {
    GitHub,
    Given(Arc<GiveChecks>),
}

pub use quadratique_core::git::checks::{Check, Found, State, Verdict};
use quadratique_core::git::checks::{
    CheckRuns, CheckSuites, CombinedStatus, branch_suite_ids, checks_from, parse_github_json,
};

impl Checks {
    pub async fn of(
        &self,
        web_address: &str,
        commit: &str,
        default_branch: &str,
        limit: Duration,
    ) -> Result<Found, String> {
        match self {
            Checks::Given(given) => given(web_address, commit),
            Checks::GitHub => from_github(web_address, commit, default_branch, limit).await,
        }
    }
}

/// Only the check runs of the check suites that GitHub made for `default_branch` count: the same
/// commit can also carry the runs of a push to another branch.
async fn from_github(
    web_address: &str,
    commit: &str,
    default_branch: &str,
    limit: Duration,
) -> Result<Found, String> {
    let repository = web_address
        .strip_prefix("https://github.com/")
        .ok_or_else(|| format!("{web_address} is not a repository of github.com"))?;
    let Some(suites) = gh(
        &format!("repos/{repository}/commits/{commit}/check-suites?per_page=100"),
        limit,
    )
    .await?
    else {
        return Ok(Found::Unknown);
    };
    let suites: Vec<CheckSuites> = parse_github_json("check suites", &suites)?;
    let suite_ids = branch_suite_ids(suites, default_branch);
    let runs: Vec<CheckRuns> = if suite_ids.is_empty() {
        Vec::new()
    } else {
        let Some(runs) = gh(
            &format!("repos/{repository}/commits/{commit}/check-runs?per_page=100"),
            limit,
        )
        .await?
        else {
            return Ok(Found::Unknown);
        };
        parse_github_json("check runs", &runs)?
    };
    let Some(statuses) = gh(
        &format!("repos/{repository}/commits/{commit}/status?per_page=100"),
        limit,
    )
    .await?
    else {
        return Ok(Found::Unknown);
    };
    let statuses: Vec<CombinedStatus> = parse_github_json("commit statuses", &statuses)?;
    let checks = checks_from(&suite_ids, runs, statuses);
    Ok(Found::Checks(checks))
}

async fn gh(path: &str, limit: Duration) -> Result<Option<Vec<u8>>, String> {
    let mut child = Command::new("gh")
        .args([
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            "--paginate",
            "--slurp",
            path,
        ])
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
