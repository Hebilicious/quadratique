use acid_cat_core::CapabilityDefinition;
use serde::Serialize;

use super::{Context, Refused, finish_without_failures};
use crate::catalog;
use crate::domain::{Actor, ActorKind};
use crate::store::AsOf;

const REFERENCE: &str = "\
The command reference; the skill `quadratique` gives the workflow. Every command prints JSON: one issue under `issue`, a list under `items`. `quadratique <command> --help` lists its flags. Issue ids look like ABC-12.

Workspaces
- Local repositories talk to the local server (`quadratique server start` when none runs); repositories whose git remote matches a saved hosted workspace auto-route remotely, and both coexist on one machine. Never run `server start` for a hosted workspace.
- Hosted login is run once per machine by the human (`quadratique login --url <url>`, or `--token-file <path>`). Once logged in, onboard a new repository yourself with `QUADRATIQUE_WORKSPACE=<url> quadratique init --key ABC --name \"...\"` (or `quadratique init` for local mode). If a remote matches multiple workspaces, set `QUADRATIQUE_WORKSPACE=<url>`.

Issues
- `quadratique issue list`: filter with `--where field=a,b` or `field!=a,b` (repeatable), `--claim mine`, `--ready`, `--assignee`, `--text`, `--asOf`. `--claim mine` lists your session's claims from every worktree (without a session id, your name's in this worktree); act on each from any worktree. `notReady` says why an issue is not ready: `category` (backlog, started or finished: only an unstarted issue is ready), `blocked` (an open issue in `blockedBy` blocks it or a parent), `children` (open parts), `assigned` (to someone else), `claimed` (someone else holds it), `mine` (you hold it), `stacked` (an issue it is stacked on, in `blockedBy`, is back before review).
- `quadratique ready`: what you can start now, your role's first, then by priority (1 urgent to 4 low, 0 none last).
- `quadratique show --issue ABC-12`: the issue with its notes and links. `quadratique history query --issue ABC-12`: its changes.
- `quadratique create --title \"...\" --description \"...\" --acceptance \"...\" --priority 2` (`--acceptance` is required), with `--stackedOn A`, `--parent P`, `--discoveredFrom A`, or `--assignee '{\"kind\":\"human\"}'`.
- `quadratique issue link --issue A --kind blocks --target B`, or `--kind stacked-on` (B on A). On `stacked`: wait while A is before review (your claim stays yours); remove the link if A is canceled; while A is in review, work from a branch that contains A's. B reaches merged only after A (`BaseNotMerged`).

Work
- `quadratique claim --issue ABC-12`: atomic; prints the issue. `Held` (exit code 1): someone else holds it. `NotReady`: what it waits on.
- `quadratique issue update --issue ABC-12 --revision <revision>` with `--notes` (appended), `--description` or `--acceptance` (replaced), `--status`, `--priority`. On `Stale`, `show` and write again.
- `quadratique finish --issue ABC-12 --evidence \"...\"`: on a feature branch, the issue goes to review and stays yours until the merge. Repeat `--issue` to finish several, all or none: a refusal is `NotFinished`, with the original under `failure`. `quadratique issue finish` takes one issue and answers it whole. Commits end with `Refs: ABC-12`, so Quadratique sees the merge, even a squash.
- `quadratique release --issue ABC-12 --reason \"...\"` gives a claim back.
- After the merge, with a `checks` move (`quadratique project list`): Quadratique moves the issue when its landing commit's checks pass. Without one, move it to `done` when they pass. A failed check: read its note, fix or rerun.
- `quadratique issue import`: issues with a `source` come from another system; its next complete import finishes the ones gone and reopens the ones back.

Keep tasks in Quadratique only, never in the repository's files.";

#[derive(Serialize)]
pub(super) struct Instructions {
    text: String,
    actor: Actor,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree: Option<String>,
}

pub(super) fn instructions() -> CapabilityDefinition<Context> {
    catalog::workspace_instructions::<Context>()
        .run(|(), call| async move { finish_without_failures(give_instructions(call.context()).await) })
        .untyped()
}

async fn give_instructions(context: &Context) -> Result<Instructions, Refused> {
    let caller = context.caller.clone();
    let working_copy = caller.working_copy.clone();
    let project = context
        .read(AsOf::Now, move |view| {
            Ok(super::board::bound_project(view, &working_copy)?.map(|project| project.key))
        })
        .await?;
    Ok(Instructions {
        text: format!(
            "{}\n\n{REFERENCE}",
            whereabouts(&caller.actor, project.as_deref())
        ),
        actor: caller.actor,
        project,
        branch: caller.working_copy.branch,
        worktree: caller.working_copy.worktree,
    })
}

fn whereabouts(actor: &Actor, project: Option<&str>) -> String {
    let kind = match actor.kind {
        ActorKind::Human => "the human",
        ActorKind::Agent => "an agent",
    };
    match project {
        Some(project) => format!(
            "You are {name} ({kind}). This repository is the project {project}.",
            name = actor.name
        ),
        None => format!(
            "You are {name} ({kind}). No project has this repository: run `quadratique init --key ABC --name \"...\"` (prefix `QUADRATIQUE_WORKSPACE=<url>` for a hosted workspace), run `quadratique project create --key ABC --name \"...\"`, or give `--project` to each command that takes it.",
            name = actor.name
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::REFERENCE;
    use crate::domain::{
        Actor, Caller, Category, Issue, NotReadyReason, Readiness, WorkingCopy, readiness,
    };

    fn every_reason() -> [NotReadyReason; 7] {
        let every = [
            NotReadyReason::Category,
            NotReadyReason::Blocked,
            NotReadyReason::Children,
            NotReadyReason::Stacked,
            NotReadyReason::Assigned,
            NotReadyReason::Claimed,
            NotReadyReason::Mine,
        ];
        for reason in every {
            match reason {
                NotReadyReason::Category
                | NotReadyReason::Blocked
                | NotReadyReason::Children
                | NotReadyReason::Stacked
                | NotReadyReason::Assigned
                | NotReadyReason::Claimed
                | NotReadyReason::Mine => {}
            }
        }
        every
    }

    fn meaning(name: &str) -> &'static str {
        let opening = format!("`{name}` (");
        let start = REFERENCE
            .find(&opening)
            .map(|at| at + opening.len())
            .unwrap_or_else(|| panic!("the reference names `{name}` without its meaning"));
        let length = REFERENCE[start..].find(')').expect("a closed meaning");
        &REFERENCE[start..start + length]
    }

    #[test]
    fn a_backlog_issue_is_not_ready_for_its_category_and_the_reference_says_so() {
        let backlog = Issue {
            id: "DEM-1".into(),
            status: "backlog".into(),
            category: Category::Backlog,
            revision: 1,
            claim: None,
            assignee: None,
            bases: Vec::new(),
        };
        let caller = Caller {
            actor: Actor::without_header(),
            working_copy: WorkingCopy::default(),
        };

        let Readiness::NotReady { reasons, .. } = readiness(&backlog, &[], &caller) else {
            panic!("a backlog issue is ready");
        };
        assert_eq!(reasons, vec![NotReadyReason::Category]);
        assert!(
            meaning("category").contains("backlog"),
            "{}",
            meaning("category")
        );
    }

    #[test]
    fn the_reference_says_what_each_not_ready_reason_means() {
        for reason in every_reason() {
            let name = serde_json::to_value(reason).expect("a reason serializes");
            let name = name.as_str().expect("a reason is a string");
            assert!(!meaning(name).is_empty(), "`{name}` has an empty meaning");
        }
    }
}
