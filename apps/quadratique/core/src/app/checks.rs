use std::collections::BTreeMap;

use super::advance::advance_issue;
use super::board::{self, Board};
use super::landings::{Watched, server, still_bound};
use super::{Refused, at_most, model};
use crate::git::checks::{Check, Verdict};
use crate::store::{AsOf, IssueFields, Store, View};

const PASSED: &str = "git.checks";
pub const CHECKS_FAILED_OPERATION: &str = "git.checks.failed";
const MOST_EVIDENCE: usize = 20_000;
const MOST_REASON: usize = 500;
const NOTES_READ: usize = 1_000;

#[derive(Debug, Clone)]
pub struct Waiting {
    pub issue: String,
    pub landed: Vec<String>,
}

pub async fn waiting(store: &Store, project: &str) -> Result<Vec<Waiting>, Refused> {
    let project = project.to_owned();
    server(store, None)
        .read(AsOf::Now, move |view| {
            let record = board::project(view, &project)?;
            let workflow = model::workflow(&record.workflow)?;
            if workflow.moves.checks.is_none() {
                return Ok(Vec::new());
            }
            let mut landed: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for landing in view.git_landings(&project)? {
                landed
                    .entry(landing.issue)
                    .or_default()
                    .push(landing.git_commit);
            }
            let mut waiting = Vec::new();
            for (issue, landed) in landed {
                let Some(record) = view.issue(&issue)? else {
                    continue;
                };
                if record.project == project && workflow.is_merge(&record.status) {
                    waiting.push(Waiting { issue, landed });
                }
            }
            Ok(waiting)
        })
        .await
}

pub async fn passed(
    store: &Store,
    project: &Watched,
    issue: &str,
    passed: &[(String, Vec<Check>)],
) -> Result<(), Refused> {
    let said = passed
        .iter()
        .map(|(commit, checks)| match checks.is_empty() {
            true => format!("commit {commit} on the default branch has no checks"),
            false => format!(
                "every check of commit {commit} on the default branch passed: {}",
                listed(checks)
            ),
        })
        .collect::<Vec<_>>()
        .join("; ");
    let (project, issue) = (project.clone(), issue.to_owned());
    let context = server(store, None);
    let caller = context.caller.clone();
    context
        .write(PASSED, Some(at_most(&said, MOST_REASON)), move |tx| {
            if !still_bound(tx, &project)? {
                return Ok(());
            }
            let record = board::issue(tx, &issue)?;
            let domain_project = model::domain_project(&board::project(tx, &record.project)?)?;
            let Some(status) = domain_project.workflow.moves.checks.clone() else {
                return Ok(());
            };
            if record.project != project.key || !domain_project.workflow.is_merge(&record.status) {
                return Ok(());
            }
            let domain_issue = Board::load(tx)?.issue(&record)?;
            if advance_issue(tx, &issue, &domain_issue, &caller, &domain_project, &status)? {
                let evidence = with_earlier(record.evidence.as_deref(), &said);
                tx.update_fields(
                    &issue,
                    &IssueFields {
                        evidence: Some(Some(evidence)),
                        ..IssueFields::default()
                    },
                )?;
            }
            Ok(())
        })
        .await?;
    Ok(())
}

pub async fn settle_issue<'a>(
    store: &Store,
    project: &Watched,
    issue: &str,
    commits: impl IntoIterator<Item = &'a String>,
    verdicts: &BTreeMap<String, Verdict>,
    mut settled: bool,
) -> Result<(), Refused> {
    let mut all_passed = Vec::new();
    for commit in commits {
        match verdicts.get(commit).cloned() {
            Some(Verdict::Passed { commit, checks }) => all_passed.push((commit, checks)),
            Some(Verdict::Failed { commit, checks }) => {
                settled = false;
                failed(store, project, issue, &commit, &checks).await?;
            }
            Some(Verdict::Waiting { .. }) | None => settled = false,
        }
    }
    if settled {
        passed(store, project, issue, &all_passed).await?;
    }
    Ok(())
}

pub async fn failed(
    store: &Store,
    project: &Watched,
    issue: &str,
    commit: &str,
    failed: &[Check],
) -> Result<(), Refused> {
    let note = at_most(
        &format!(
            "A check of commit {commit}, which landed this issue on the default branch, failed: {}. \
             The issue stays here until every check of that commit passes: fix it, or rerun the check.",
            listed(failed)
        ),
        MOST_EVIDENCE,
    );
    let (project, issue) = (project.clone(), issue.to_owned());
    let context = server(store, None);
    let author = serde_json::to_string(&context.caller.actor).map_err(Refused::defect)?;
    context
        .write(
            CHECKS_FAILED_OPERATION,
            Some(at_most(&note, MOST_REASON)),
            move |tx| {
                if !still_bound(tx, &project)? || !waits_for_checks(tx, &project.key, &issue)? {
                    return Ok(());
                }
                let notes = tx.notes(&issue, NOTES_READ)?;
                if notes.iter().any(|earlier| earlier.text == note) {
                    return Ok(());
                }
                tx.add_note(&issue, &note, &author)?;
                Ok(())
            },
        )
        .await?;
    Ok(())
}

fn waits_for_checks(view: &View<'_>, project: &str, issue: &str) -> Result<bool, Refused> {
    let record = board::issue(view, issue)?;
    let workflow = model::workflow(&board::project(view, &record.project)?.workflow)?;
    Ok(record.project == project
        && workflow.moves.checks.is_some()
        && workflow.is_merge(&record.status))
}

fn listed(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|check| match &check.url {
            Some(url) => format!("{} ({url})", check.name),
            None => check.name.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The earlier evidence, then `said`. When both do not fit, the earlier evidence is cut, so the
/// evidence always names the commit and the runs.
fn with_earlier(earlier: Option<&str>, said: &str) -> String {
    let said = at_most(said, MOST_EVIDENCE);
    match earlier.filter(|earlier| !earlier.is_empty()) {
        None => said,
        Some(earlier) => {
            let room = MOST_EVIDENCE.saturating_sub(said.chars().count() + 2);
            if room == 0 {
                said
            } else {
                format!("{}\n\n{said}", at_most(earlier, room))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MOST_EVIDENCE, with_earlier};

    #[test]
    fn the_evidence_keeps_the_checks_and_cuts_the_earlier_text_when_both_do_not_fit() {
        assert_eq!(with_earlier(None, "checks"), "checks");
        assert_eq!(with_earlier(Some("tests"), "checks"), "tests\n\nchecks");
        let long = "e".repeat(MOST_EVIDENCE);
        let evidence = with_earlier(Some(&long), "checks");
        assert_eq!(evidence.chars().count(), MOST_EVIDENCE);
        assert!(
            evidence.ends_with("\n\nchecks"),
            "{}",
            &evidence[evidence.len() - 20..]
        );
    }
}
