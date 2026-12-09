//! The git check of the `stacked-on` branch rule. It runs only for a decision that needs it:
//! whether the caller can start an issue stacked on a base in review, in the repository or remote
//! that the base's project is bound to and that the caller works in.

use std::collections::{BTreeMap, BTreeSet};

use super::board::Board;
use super::{Context, Refused};
use crate::domain::{Caller, IssueId, STACKED_ON};
use crate::store::AsOf;

pub(super) enum Scope {
    Issue(IssueId),
    Every,
}

pub(super) async fn verified(context: &Context, scope: Scope) -> Result<Caller, Refused> {
    let mut caller = context.caller.clone();
    let copy = &caller.working_copy;
    let asking = caller.clone();
    let (local_bases, remote_bases): (Vec<String>, BTreeMap<String, BTreeSet<String>>) = context
        .read(AsOf::Now, move |view| {
            if !view.has_relation_kind(STACKED_ON)? {
                return Ok((Vec::new(), BTreeMap::new()));
            }
            let board = Board::load(view)?;
            let canonical;
            let issues = match &scope {
                Scope::Issue(id) => {
                    let Some(record) = view.issue(id)? else {
                        return Ok((Vec::new(), BTreeMap::new()));
                    };
                    canonical = record.id;
                    Some(std::slice::from_ref(&canonical))
                }
                Scope::Every => None,
            };
            let local = board
                .branches_to_check(issues, &asking)
                .into_iter()
                .collect();
            let remote = board.remote_branches_to_check(issues, &asking);
            Ok((local, remote))
        })
        .await?;

    if !context.git().is_remote()
        && let (Some(repository), Some(branch)) =
            (copy.repository.as_deref(), copy.branch.as_deref())
        && !local_bases.is_empty()
    {
        let contained = context
            .git()
            .contained_branches(repository, branch, &local_bases)
            .await
            .unwrap_or_default();
        caller.working_copy.contains = Some(contained);
        return Ok(caller);
    }

    if !remote_bases.is_empty() {
        let (Some(remote), Some(head_sha)) = (copy.remote.as_deref(), copy.head.as_deref()) else {
            return Ok(caller);
        };
        let mut contained = BTreeSet::new();
        for (project_key, branches) in remote_bases {
            let list: Vec<String> = branches.into_iter().collect();
            if let Ok(found) = context
                .git()
                .contained_remote_branches(&project_key, remote, head_sha, &list)
                .await
            {
                contained.extend(found);
            }
        }
        caller.working_copy.contains = Some(contained);
    }

    Ok(caller)
}
