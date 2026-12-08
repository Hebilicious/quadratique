use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

const RATE_LIMIT_BUFFER_SECS: u64 = 5;
const MIN_RATE_LIMIT_PAUSE_SECS: u64 = 60;
const MAX_RATE_LIMIT_PAUSE_SECS: u64 = 3600;
const SECONDARY_RATE_LIMIT_PAUSE: Duration = Duration::from_secs(300);

pub type GiveChecks = dyn Fn(&str, &str) -> Result<Found, ChecksError> + Send + Sync;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChecksError {
    RateLimited {
        retry_after: Duration,
        message: String,
    },
    Other(String),
}

impl ChecksError {
    pub fn message(&self) -> &str {
        match self {
            ChecksError::RateLimited { message, .. } | ChecksError::Other(message) => message,
        }
    }
}

#[derive(Clone)]
pub enum Checks {
    GitHub,
    Given(Arc<GiveChecks>),
}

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

impl Checks {
    pub async fn of(
        &self,
        web_address: &str,
        commit: &str,
        default_branch: &str,
        limit: Duration,
    ) -> Result<Found, ChecksError> {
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
) -> Result<Found, ChecksError> {
    let repository = web_address
        .strip_prefix("https://github.com/")
        .ok_or_else(|| {
            ChecksError::Other(format!("{web_address} is not a repository of github.com"))
        })?;
    let Some(suites) = gh(
        &format!("repos/{repository}/commits/{commit}/check-suites?per_page=100"),
        limit,
    )
    .await?
    else {
        return Ok(Found::Unknown);
    };
    let suites: Vec<CheckSuites> = read("check suites", &suites).map_err(ChecksError::Other)?;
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
        read("check runs", &runs).map_err(ChecksError::Other)?
    };
    let Some(statuses) = gh(
        &format!("repos/{repository}/commits/{commit}/status?per_page=100"),
        limit,
    )
    .await?
    else {
        return Ok(Found::Unknown);
    };
    let statuses: Vec<CombinedStatus> =
        read("commit statuses", &statuses).map_err(ChecksError::Other)?;
    let checks = checks_from(&suite_ids, runs, statuses);
    Ok(Found::Checks(checks))
}

fn branch_suite_ids(suites: Vec<CheckSuites>, branch: &str) -> Vec<u64> {
    suites
        .into_iter()
        .flat_map(|page| page.check_suites)
        .filter(|suite| suite.head_branch.as_deref() == Some(branch))
        .map(|suite| suite.id)
        .collect()
}

fn checks_from(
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

#[cfg(test)]
fn on_branch(
    suites: Vec<CheckSuites>,
    runs: Vec<CheckRuns>,
    statuses: Vec<CombinedStatus>,
    branch: &str,
) -> Vec<Check> {
    let suite_ids = branch_suite_ids(suites, branch);
    checks_from(&suite_ids, runs, statuses)
}

/// serde's message quotes the value it could not read, which must not reach a log.
fn read<T: serde::de::DeserializeOwned>(what: &str, body: &[u8]) -> Result<T, String> {
    serde_json::from_slice(body)
        .map_err(|_| format!("GitHub's {what} are not in the form this server reads"))
}

#[derive(Deserialize)]
struct CheckSuites {
    check_suites: Vec<CheckSuite>,
}

#[derive(Deserialize)]
struct CheckSuite {
    id: u64,
    head_branch: Option<String>,
}

#[derive(Deserialize)]
struct SuiteId {
    id: u64,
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
    check_suite: SuiteId,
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

#[derive(Deserialize)]
struct RateLimitResponse {
    resources: RateLimitResources,
}

#[derive(Deserialize)]
struct RateLimitResources {
    core: RateLimitBucket,
}

#[derive(Deserialize)]
struct RateLimitBucket {
    remaining: u64,
    reset: u64,
}

async fn run_gh(args: &[&str], limit: Duration) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), String> {
    let mut child = Command::new("gh")
        .args(args)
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
    match finished {
        Ok(output) => output.map_err(|error| format!("gh failed: {error}")),
        Err(_) => {
            let _ = child.kill().await;
            Err(format!("gh api took more than {limit:?}"))
        }
    }
}

fn is_rate_limited(stderr: &str) -> bool {
    stderr.to_ascii_lowercase().contains("rate limit")
}

fn retry_after_from_bucket(bucket: &RateLimitBucket, now_unix_secs: u64) -> Duration {
    if bucket.remaining > 0 {
        return SECONDARY_RATE_LIMIT_PAUSE;
    }
    let wait_secs = bucket
        .reset
        .saturating_sub(now_unix_secs)
        .saturating_add(RATE_LIMIT_BUFFER_SECS)
        .clamp(MIN_RATE_LIMIT_PAUSE_SECS, MAX_RATE_LIMIT_PAUSE_SECS);
    Duration::from_secs(wait_secs)
}

/// GitHub does not charge `GET /rate_limit` against the core quota, so querying it after a 403
/// gives the exact reset time without consuming another request.
async fn rate_limit_retry_after(limit: Duration) -> Duration {
    let Ok((status, out, _)) = run_gh(
        &[
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            "rate_limit",
        ],
        limit,
    )
    .await
    else {
        return SECONDARY_RATE_LIMIT_PAUSE;
    };
    if !status.success() {
        return SECONDARY_RATE_LIMIT_PAUSE;
    }
    let Ok(response) = read::<RateLimitResponse>("rate limit", &out) else {
        return SECONDARY_RATE_LIMIT_PAUSE;
    };
    let now_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    retry_after_from_bucket(&response.resources.core, now_unix_secs)
}

async fn gh(path: &str, limit: Duration) -> Result<Option<Vec<u8>>, ChecksError> {
    let (status, out, err) = run_gh(
        &[
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            "--paginate",
            "--slurp",
            path,
        ],
        limit,
    )
    .await
    .map_err(ChecksError::Other)?;
    if status.success() {
        return Ok(Some(out));
    }
    let message = String::from_utf8_lossy(&err);
    if message.contains("No commit found for SHA") {
        return Ok(None);
    }
    if is_rate_limited(&message) {
        let retry_after = rate_limit_retry_after(limit).await;
        return Err(ChecksError::RateLimited {
            retry_after,
            message: format!(
                "gh api {path} hit GitHub rate limit; pausing checks for {}s",
                retry_after.as_secs()
            ),
        });
    }
    Err(ChecksError::Other(format!(
        "gh api {path} failed ({status})"
    )))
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
        let names: Vec<String> = on_branch(suites, runs, statuses, "main")
            .into_iter()
            .map(|check| check.name)
            .collect();
        assert_eq!(names, ["ci", "deploy"]);
    }

    #[test]
    fn an_answer_github_did_not_give_is_refused_without_its_values() {
        let refused = read::<Vec<CheckRuns>>("check runs", br#"{"check_runs":"SECRET"}"#)
            .err()
            .unwrap();
        assert!(!refused.contains("SECRET"), "{refused}");
    }

    #[test]
    fn rate_limit_errors_are_detected_from_gh_stderr() {
        assert!(is_rate_limited(
            "gh: API rate limit exceeded for user ID 123 (HTTP 403)"
        ));
        assert!(is_rate_limited(
            "gh: You have exceeded a secondary rate limit (HTTP 403)"
        ));
        assert!(!is_rate_limited("gh: Not Found (HTTP 404)"));
    }

    #[test]
    fn retry_after_uses_reset_when_exhausted_and_secondary_pause_otherwise() {
        assert_eq!(
            retry_after_from_bucket(
                &RateLimitBucket {
                    remaining: 0,
                    reset: 1_900,
                },
                1_000,
            ),
            Duration::from_secs(905)
        );
        assert_eq!(
            retry_after_from_bucket(
                &RateLimitBucket {
                    remaining: 0,
                    reset: 1_010,
                },
                1_000,
            ),
            Duration::from_secs(MIN_RATE_LIMIT_PAUSE_SECS)
        );
        assert_eq!(
            retry_after_from_bucket(
                &RateLimitBucket {
                    remaining: 0,
                    reset: 9_000,
                },
                1_000,
            ),
            Duration::from_secs(MAX_RATE_LIMIT_PAUSE_SECS)
        );
        assert_eq!(
            retry_after_from_bucket(
                &RateLimitBucket {
                    remaining: 4_000,
                    reset: 2_500,
                },
                1_000,
            ),
            SECONDARY_RATE_LIMIT_PAUSE
        );
    }
}
