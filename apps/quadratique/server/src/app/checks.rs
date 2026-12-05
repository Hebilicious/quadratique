//! The `checks` move: an issue in the workflow's `merge` status goes to its `checks` status once
//! every check of the commits that landed it on the default branch passes.

use std::collections::BTreeMap;

use super::board::{self, Board};
use super::lifecycle::apply;
use super::{Context, Refused, model};
use crate::domain::{Actor, Caller, Event, Failure, Outcome, WorkingCopy, decide};
use crate::git::checks::Check;
use crate::store::{AsOf, IssueFields, Store};

const PASSED: &str = "git.checks";
const FAILED: &str = "git.checks.failed";
const MOST_EVIDENCE: usize = 20_000;
const MOST_REASON: usize = 500;
const NOTES_READ: usize = 1_000;

/// An issue in the `merge` status of a project with a `checks` move, and the default branch tips
/// that landed it: the commits whose checks decide.
#[derive(Debug, Clone)]
pub(crate) struct Waiting {
    pub issue: String,
    pub commits: Vec<String>,
}

/// The issues of `project` that wait for checks; none when its workflow has no `checks` move.
pub(crate) async fn waiting(store: &Store, project: &str) -> Result<Vec<Waiting>, Refused> {
    let project = project.to_owned();
    server(store)
        .read(AsOf::Now, move |view| {
            let record = board::project(view, &project)?;
            let workflow = model::workflow(&record.workflow)?;
            if workflow.moves.checks.is_none() {
                return Ok(Vec::new());
            }
            let mut commits: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for landing in view.git_landings(&project)? {
                let landed = commits.entry(landing.issue).or_default();
                if !landed.contains(&landing.landed_in) {
                    landed.push(landing.landed_in);
                }
            }
            let mut waiting = Vec::new();
            for (issue, commits) in commits {
                let Some(record) = view.issue(&issue)? else {
                    continue;
                };
                if record.project == project && record.status == workflow.moves.merge {
                    waiting.push(Waiting { issue, commits });
                }
            }
            Ok(waiting)
        })
        .await
}

/// Every check of `commits` passed: move the issue to the `checks` status, and add the commits and
/// the runs to its evidence.
pub(crate) async fn passed(
    store: &Store,
    project: &str,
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
    let (project, issue) = (project.to_owned(), issue.to_owned());
    let context = server(store);
    let caller = context.caller.clone();
    context
        .write(PASSED, Some(at_most(&said, MOST_REASON)), move |tx| {
            let record = board::issue(tx, &issue)?;
            let domain_project = model::domain_project(&board::project(tx, &record.project)?)?;
            let Some(status) = domain_project.workflow.moves.checks.clone() else {
                return Ok(());
            };
            if record.project != project || record.status != domain_project.workflow.moves.merge {
                return Ok(());
            }
            let domain_issue = Board::load(tx)?.issue(&record)?;
            match decide(&Event::Advance { status }, &domain_issue, &caller, &domain_project) {
                Ok(Outcome::Changed(change)) => {
                    apply(tx, &issue, &change, None)?;
                    let evidence = match record.evidence.as_deref() {
                        Some(earlier) if !earlier.is_empty() => format!("{earlier}\n\n{said}"),
                        _ => said,
                    };
                    tx.update_fields(
                        &issue,
                        &IssueFields {
                            evidence: Some(Some(at_most(&evidence, MOST_EVIDENCE))),
                            ..IssueFields::default()
                        },
                    )?;
                    Ok(())
                }
                Ok(Outcome::Unchanged | Outcome::LeftForHuman)
                | Err(Failure::HumanOnly | Failure::Held { .. } | Failure::BaseNotMerged { .. }) => {
                    Ok(())
                }
                Err(failure) => Err(failure.into()),
            }
        })
        .await?;
    Ok(())
}

/// A check of `commit` failed: the issue stays, and gets a note that names each failed run, once.
pub(crate) async fn failed(
    store: &Store,
    issue: &str,
    commit: &str,
    failed: &[Check],
) -> Result<(), Refused> {
    let note = format!(
        "A check of commit {commit}, which landed this issue on the default branch, failed: {}. \
         The issue stays here until every check of that commit passes: fix it, or rerun the check.",
        listed(failed)
    );
    let issue = issue.to_owned();
    let context = server(store);
    let author = serde_json::to_string(&context.caller.actor).map_err(Refused::defect)?;
    context
        .write(FAILED, Some(at_most(&note, MOST_REASON)), move |tx| {
            let notes = tx.notes(&issue, NOTES_READ)?;
            if notes.iter().any(|earlier| earlier.text == note) {
                return Ok(());
            }
            tx.add_note(&issue, &at_most(&note, MOST_EVIDENCE), &author)?;
            Ok(())
        })
        .await?;
    Ok(())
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

fn at_most(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((cut, _)) => text[..cut].to_owned(),
        None => text.to_owned(),
    }
}

fn server(store: &Store) -> Context {
    Context::new(
        store.clone(),
        Caller {
            actor: Actor::server(),
            working_copy: WorkingCopy::default(),
        },
    )
}
