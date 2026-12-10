use std::collections::{BTreeMap, BTreeSet};

use acid_cat_core::CapabilityDefinition;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::board::{self, Board, caller_project};
use super::lifecycle::apply;
use super::model::{self, IssueIds};
use super::ports::AdvanceGitError;
use super::{Context, Refused, at_most, finish, retyped};
use crate::catalog;
use crate::domain::{Caller, Event, Failure, Issue, Outcome, Project, decide};
use crate::store::{AsOf, Tx};

const OPERATION: &str = "issue.advance";
const MOST_TEXT: usize = 500;

#[derive(Deserialize)]
pub(super) struct AdvanceInput {
    project: Option<String>,
    commit: String,
    status: String,
    reason: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Advanced {
    moved: IssueIds,
    left: IssueIds,
}

pub(super) fn advance() -> CapabilityDefinition<Context> {
    catalog::issue_advance::<Context>()
        .run(|input, call| async move { finish(advance_to(call.context(), retyped(input)?).await) })
        .untyped()
}

async fn advance_to(context: &Context, input: AdvanceInput) -> Result<Advanced, Refused> {
    let caller = context.caller.clone();
    let (project, status) = (input.project.clone(), input.status.clone());
    let (key, candidates) = context
        .read(AsOf::Now, move |view| {
            let project = caller_project(view, project.as_deref(), &caller)?;
            let workflow = model::workflow(&project.workflow)?;
            workflow.after_merge(&status)?;
            if project.repository.is_none() && project.remote.is_none() {
                return Ok((None, BTreeSet::new()));
            }
            let board = Board::load(view)?;
            let mut candidates = BTreeSet::new();
            for landing in view.git_landings(&project.key)? {
                let record = board::issue(view, &landing.issue)?;
                let issue = board.issue(&record)?;
                if !issue.category.is_resolved() && workflow.is_before(&issue.status, &status) {
                    candidates.insert(landing.git_commit);
                }
            }
            Ok((Some(project.key), candidates))
        })
        .await?;
    let Some(key) = key else {
        return Err(not_in_repository(&input.commit));
    };
    let confirmed = context
        .git()
        .confirm_deployed(&key, &input.commit, &candidates)
        .await
        .map_err(advance_git_error)?;
    let reason = reason(&input);
    let caller = context.caller.clone();
    let written = context
        .write(OPERATION, Some(reason), move |tx| {
            let project = board::project(tx, &key)?;
            if (project.repository.as_deref() != Some(confirmed.binding.as_str())
                && project.remote.as_deref() != Some(confirmed.binding.as_str()))
                || project.default_branch != confirmed.default_branch
            {
                return Err(Refused::Failure(
                    json!({ "_tag": "RepositoryChanged", "project": key }),
                ));
            }
            let domain_project = model::domain_project(&project)?;
            let workflow = &domain_project.workflow;
            workflow.after_merge(&input.status)?;
            let mut landed_up_to: BTreeMap<String, bool> = BTreeMap::new();
            for landing in tx.git_landings(&key)? {
                let in_history = confirmed.reachable.contains(&landing.git_commit);
                *landed_up_to.entry(landing.issue).or_insert(true) &= in_history;
            }
            let (mut moved, mut left) = (Vec::new(), Vec::new());
            let board = Board::load(tx)?;
            for (id, every_landing_deployed) in landed_up_to {
                let issue = board.issue(&board::issue(tx, &id)?)?;
                if issue.category.is_resolved() || !workflow.is_before(&issue.status, &input.status)
                {
                    continue;
                }
                if every_landing_deployed
                    && advance_issue(tx, &id, &issue, &caller, &domain_project, &input.status)?
                {
                    moved.push(id);
                } else {
                    left.push(id);
                }
            }
            Ok(Advanced {
                moved: IssueIds::of(moved),
                left: IssueIds::of(left),
            })
        })
        .await?;
    Ok(written.value)
}

/// Moves `issue` to `status` after its merge when the rules let `caller` move it; `false` when it
/// stays.
pub(super) fn advance_issue(
    tx: &mut Tx<'_>,
    id: &str,
    issue: &Issue,
    caller: &Caller,
    project: &Project,
    status: &str,
) -> Result<bool, Refused> {
    let event = Event::Advance {
        status: status.to_owned(),
    };
    match decide(&event, issue, caller, project) {
        Ok(Outcome::Changed(change)) => {
            apply(tx, id, &change, None)?;
            Ok(true)
        }
        Ok(Outcome::Unchanged | Outcome::LeftForHuman)
        | Err(Failure::HumanOnly | Failure::Held { .. } | Failure::BaseNotMerged { .. }) => {
            Ok(false)
        }
        Err(failure) => Err(failure.into()),
    }
}

fn advance_git_error(error: AdvanceGitError) -> Refused {
    match error {
        AdvanceGitError::NotInRepository { commit } => not_in_repository(&commit),
        AdvanceGitError::NotOnDefaultBranch { commit } => {
            Refused::Failure(json!({ "_tag": "NotOnDefaultBranch", "commit": commit }))
        }
        AdvanceGitError::ScanFailed(problem) => Refused::Failure(
            json!({ "_tag": "ScanFailed", "problem": at_most(&problem, MOST_TEXT) }),
        ),
        AdvanceGitError::NoWatcher => {
            Refused::defect("this context has no ref watcher to look with")
        }
    }
}

fn reason(input: &AdvanceInput) -> String {
    let said = match &input.reason {
        Some(reason) => format!(
            "to {} at git commit {}: {reason}",
            input.status, input.commit
        ),
        None => format!("to {} at git commit {}", input.status, input.commit),
    };
    at_most(&said, MOST_TEXT)
}

fn not_in_repository(commit: &str) -> Refused {
    Refused::Failure(json!({ "_tag": "NotInRepository", "commit": commit }))
}
