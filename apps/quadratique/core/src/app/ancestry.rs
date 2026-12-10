//! The git check of the `stacked-on` branch rule. It runs only for a decision that needs it:
//! whether the caller can start an issue stacked on a base in review, in the repository that
//! the base's project is bound to and that the caller works in.

use std::collections::BTreeSet;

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
    let (Some(repository), Some(branch)) = (copy.repository.clone(), copy.branch.clone()) else {
        return Ok(caller);
    };
    let asking = caller.clone();
    let bases: Vec<String> = context
        .read(AsOf::Now, move |view| {
            if !view.has_relation_kind(STACKED_ON)? {
                return Ok(BTreeSet::new());
            }
            let board = Board::load(view)?;
            let canonical;
            let issues = match &scope {
                Scope::Issue(id) => {
                    let Some(record) = view.issue(id)? else {
                        return Ok(BTreeSet::new());
                    };
                    canonical = record.id;
                    Some(std::slice::from_ref(&canonical))
                }
                Scope::Every => None,
            };
            Ok(board.branches_to_check(issues, &asking))
        })
        .await?
        .into_iter()
        .collect();
    if bases.is_empty() {
        return Ok(caller);
    }
    let contained = context
        .git()
        .contained_branches(&repository, &branch, &bases)
        .await
        .unwrap_or_default();
    caller.working_copy.contains = Some(contained);
    Ok(caller)
}
