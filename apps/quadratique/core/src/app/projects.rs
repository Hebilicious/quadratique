use std::collections::BTreeSet;

use acid_cat_core::{CallFailure, CapabilityDefinition, Kind as CallKind, RunError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{Board, all_issues};
use super::lifecycle::release_held;
use super::model::{self, Project, ProjectWriteResult};
use super::{Context, Refused, finish, finish_without_failures, retyped};
use crate::catalog;
use crate::domain::{Failure, Workflow, check_project_update};
use crate::store::{self, AsOf, IssueFilter, Kind, ProjectChanges, Tx};

#[derive(Serialize)]
pub(super) struct ProjectList {
    items: Vec<Project>,
}

pub(super) fn list() -> CapabilityDefinition<Context> {
    catalog::project_list::<Context>()
        .run(|(), call| async move { finish_without_failures(list_projects(call.context()).await) })
        .untyped()
}

async fn list_projects(context: &Context) -> Result<ProjectList, Refused> {
    context
        .read(AsOf::Now, |view| {
            let items = view
                .projects()?
                .iter()
                .map(Project::of)
                .collect::<Result<_, _>>()?;
            Ok(ProjectList { items })
        })
        .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateInput {
    key: String,
    name: String,
    default_branch: Option<String>,
    remote: Option<String>,
    #[serde(default)]
    no_remote: bool,
    extra: Option<Value>,
    #[serde(rename = "dangerously-take-key", default)]
    dangerously_take_key: bool,
}

pub(super) fn create(default_workflow: Workflow) -> CapabilityDefinition<Context> {
    catalog::project_create::<Context>()
        .run(move |input, call| {
            let workflow = default_workflow.clone();
            async move {
                let input: CreateInput = retyped(input)?;
                if input.no_remote && input.remote.is_some() {
                    return Err(RunError::CallFailure(CallFailure::new(
                        CallKind::InvalidInput,
                        "`noRemote` and `remote` exclude each other: give one of them.",
                    )));
                }
                finish(create_project(call.context(), input, &workflow).await)
            }
        })
        .untyped()
}

async fn create_project(
    context: &Context,
    input: CreateInput,
    workflow: &Workflow,
) -> Result<ProjectWriteResult, Refused> {
    if input.dangerously_take_key && !context.caller.is_human() {
        return Err(Failure::HumanOnly.into());
    }
    let take_key = input.dangerously_take_key;
    let project = new_project(context, input, workflow).await?;
    project_written(context, "project.create", None, move |tx| {
        if take_key {
            refuse_key_owner_claims(tx, &project.key, None)?;
        }
        let taken_from = tx.create_project_taking_key(&project, take_key)?;
        Ok((project.key, taken_from))
    })
    .await
}

async fn new_project(
    context: &Context,
    input: CreateInput,
    workflow: &Workflow,
) -> Result<store::Project, Refused> {
    let explicit_remote = input.remote.map(normalize_explicit_remote).transpose()?;
    let repository = if input.no_remote
        || context.caller.actor.principal.is_some()
        || explicit_remote
            .as_deref()
            .is_some_and(|remote| context.caller.working_copy.remote.as_deref() != Some(remote))
    {
        None
    } else {
        context.caller.working_copy.repository.clone()
    };
    let default_branch = input
        .default_branch
        .or_else(|| {
            repository
                .as_deref()
                .and_then(|repository| context.git().default_branch(repository))
        })
        .unwrap_or_else(|| "main".into());
    let remote = match explicit_remote {
        Some(remote) => Some(remote),
        None => {
            resolve_remote(
                context,
                None,
                !input.no_remote,
                repository.as_deref(),
                Some(&default_branch),
                None,
            )
            .await?
        }
    };
    Ok(store::Project {
        key: input.key,
        name: input.name,
        repository,
        remote,
        default_branch,
        extra: input
            .extra
            .unwrap_or_else(|| Value::Object(Default::default()))
            .to_string(),
        workflow: model::stored_workflow(workflow)?,
        ..store::Project::default()
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RenameInput {
    project: String,
    key: String,
    #[serde(rename = "dangerously-take-key", default)]
    dangerously_take_key: bool,
    reason: Option<String>,
}

pub(super) fn rename() -> CapabilityDefinition<Context> {
    catalog::project_rename::<Context>()
        .run(|input, call| async move { finish(rename_project(call.context(), retyped(input)?).await) })
        .untyped()
}

async fn rename_project(
    context: &Context,
    input: RenameInput,
) -> Result<ProjectWriteResult, Refused> {
    if !context.caller.is_human() {
        return Err(Failure::HumanOnly.into());
    }
    let reason = input.reason.clone();
    project_written(context, "project.rename", reason, move |tx| {
        let Some(current) = tx.project(&input.project)? else {
            return Err(Refused::not_found(Kind::Project, &input.project));
        };
        if current.key != input.key {
            refuse_if_claims_held(tx, current.id)?;
            if input.dangerously_take_key {
                refuse_key_owner_claims(tx, &input.key, Some(current.id))?;
            }
        }
        let taken_from = tx.rename_project(&current.key, &input.key, input.dangerously_take_key)?;
        Ok((input.key, taken_from))
    })
    .await
}

fn refuse_if_claims_held(tx: &Tx<'_>, project_id: i64) -> Result<(), Refused> {
    let issues = tx.held_claim_issues(project_id)?;
    if !issues.is_empty() {
        return Err(Failure::ClaimsHeld { issues }.into());
    }
    Ok(())
}

fn refuse_key_owner_claims(
    tx: &Tx<'_>,
    key: &str,
    self_project_id: Option<i64>,
) -> Result<(), Refused> {
    if let Some(owner) = tx.key_owner(key)?
        && self_project_id != Some(owner.project_id)
    {
        refuse_if_claims_held(tx, owner.project_id)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateInput {
    project: String,
    name: Option<String>,
    default_branch: Option<String>,
    #[serde(default)]
    bind_repository: bool,
    remote: Option<String>,
    #[serde(default)]
    preserve_bound_since: bool,
    workflow: Option<Workflow>,
    extra: Option<Value>,
    reason: Option<String>,
}

pub(super) fn update() -> CapabilityDefinition<Context> {
    catalog::project_update::<Context>()
        .run(|input, call| async move { finish(update_project(call.context(), retyped(input)?).await) })
        .untyped()
}

async fn update_project(context: &Context, input: UpdateInput) -> Result<Project, Refused> {
    if !context.caller.is_human() {
        return Err(Failure::HumanOnly.into());
    }
    let repository = if context.caller.actor.principal.is_some() {
        None
    } else {
        match (
            input.bind_repository,
            &context.caller.working_copy.repository,
        ) {
            (false, _) => None,
            (true, Some(repository)) => Some(repository.clone()),
            (true, None) => return Err(Failure::NoWorkingCopy.into()),
        }
    };
    let remote = resolve_remote(
        context,
        input.remote,
        input.bind_repository,
        repository.as_deref(),
        input.default_branch.as_deref(),
        Some(&input.project),
    )
    .await?;
    let reason = input.reason.clone();
    let result = project_written(context, "project.update", reason, move |tx| {
        let Some(current) = tx.project(&input.project)? else {
            return Err(Refused::not_found(Kind::Project, &input.project));
        };
        let current_rules = model::domain_project(&current)?;
        let mut proposed = current_rules.clone();
        if let Some(workflow) = &input.workflow {
            proposed.workflow = workflow.clone();
        }
        if let Some(branch) = &input.default_branch {
            proposed.default_branch = branch.clone();
        }
        if let Some(repository) = &repository {
            proposed.repository = Some(repository.clone());
        }
        if let Some(remote) = &remote {
            proposed.remote = Some(remote.clone());
        }
        let filter = IssueFilter {
            project: Some(current.key.clone()),
            ..IssueFilter::default()
        };
        let issues = all_issues(tx, &filter)?
            .iter()
            .map(model::domain_issue)
            .collect::<Result<Vec<_>, _>>()?;
        check_project_update(&current_rules, &proposed, &issues)?;
        tx.update_project(
            &current.key,
            &ProjectChanges {
                name: input.name,
                default_branch: input.default_branch,
                repository: repository.map(Some),
                remote: remote.map(Some),
                preserve_bound_since: input.preserve_bound_since,
                extra: input.extra.map(|extra| extra.to_string()),
            },
        )?;
        if let Some(workflow) = &input.workflow {
            let before = Board::load(tx)?.out_of_order(&current.key);
            tx.replace_workflow(&current.key, &model::stored_workflow(workflow)?)?;
            keep_stacks_in_order(tx, &current.key, &before)?;
        }
        Ok((current.key, None))
    })
    .await?;
    Ok(result.project)
}

/// A new workflow may not put a stacked issue at the `merge` status or later ahead of a base
/// where the current workflow had them in order; a pair already out of order stays allowed. A
/// held landing whose bases now count as merged moves on.
fn keep_stacks_in_order(
    tx: &mut Tx<'_>,
    project: &str,
    before: &BTreeSet<(String, String)>,
) -> Result<(), Refused> {
    let after = Board::load(tx)?.out_of_order(project);
    let mut issues: Vec<String> = after
        .difference(before)
        .map(|(issue, _)| issue.clone())
        .collect();
    issues.dedup();
    if !issues.is_empty() {
        return Err(Failure::MergedBeforeBase { issues }.into());
    }
    let held = tx.held_merges()?;
    release_held(tx, held)
}

fn normalize_explicit_remote(raw: String) -> Result<String, Refused> {
    crate::git::remote::normalize_remote(&raw)
        .ok_or_else(|| Failure::InvalidRemote { remote: raw }.into())
}

async fn resolve_remote(
    context: &Context,
    explicit: Option<String>,
    detect: bool,
    repository: Option<&str>,
    default_branch: Option<&str>,
    project_key: Option<&str>,
) -> Result<Option<String>, Refused> {
    if let Some(raw) = explicit {
        return normalize_explicit_remote(raw).map(Some);
    }
    if !detect {
        return Ok(None);
    }
    match (&context.caller.working_copy.remote, repository) {
        (Some(remote), _) => Ok(Some(remote.clone())),
        (None, Some(repo)) => {
            let branch = match (default_branch, project_key) {
                (Some(branch), _) => branch.to_owned(),
                (None, Some(key)) => {
                    let key = key.to_owned();
                    context
                        .read(AsOf::Now, move |view| {
                            Ok(view.project(&key)?.map(|p| p.default_branch))
                        })
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| "main".into())
                }
                (None, None) => "main".into(),
            };
            Ok(context.git().canonical_remote(repo, &branch).await)
        }
        (None, None) => Ok(None),
    }
}

async fn project_written<F>(
    context: &Context,
    operation: &str,
    reason: Option<String>,
    work: F,
) -> Result<ProjectWriteResult, Refused>
where
    F: for<'c> FnOnce(&mut Tx<'c>) -> Result<(String, Option<String>), Refused> + Send + 'static,
{
    context
        .write(operation, reason, move |tx| {
            let (key, taken_from) = work(tx)?;
            match tx.project(&key)? {
                Some(project) => Ok(ProjectWriteResult {
                    project: Project::of(&project)?,
                    taken_from,
                }),
                None => Err(Refused::not_found(Kind::Project, &key)),
            }
        })
        .await
        .map(|written| written.value)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::app::tests::StubDriver;
    use crate::domain::{Actor, Caller, WorkingCopy};

    #[test]
    fn no_remote_binds_neither_the_repository_nor_the_remote_of_the_working_copy() {
        let context = Context::new(
            crate::store::Store::from_driver(std::sync::Arc::new(StubDriver)),
            Caller {
                actor: Actor::human(Some("sam")),
                working_copy: WorkingCopy {
                    repository: Some("/code/demo/.git".into()),
                    remote: Some("https://github.com/Org/Demo".into()),
                    ..WorkingCopy::default()
                },
            },
        );
        let workflow = crate::app::catalog::default_workflow().expect("the default workflow");
        let bound = |input: Value| {
            let input = serde_json::from_value(input).expect("an input");
            let project = futures::executor::block_on(new_project(&context, input, &workflow))
                .expect("a project");
            (project.repository, project.remote)
        };
        assert_eq!(
            bound(json!({ "key": "DEM", "name": "Demo" })),
            (
                Some("/code/demo/.git".into()),
                Some("https://github.com/Org/Demo".into())
            )
        );
        assert_eq!(
            bound(json!({ "key": "BIZ", "name": "Business", "noRemote": true })),
            (None, None)
        );
    }

    #[test]
    fn explicit_remote_does_not_auto_bind_an_unrelated_working_copy_repository() {
        let workflow = crate::app::catalog::default_workflow().expect("the default workflow");
        let run = |working_copy: WorkingCopy, input: Value| {
            let context = Context::new(
                crate::store::Store::from_driver(std::sync::Arc::new(StubDriver)),
                Caller {
                    actor: Actor::human(Some("sam")),
                    working_copy,
                },
            );
            let input = serde_json::from_value(input).expect("an input");
            futures::executor::block_on(new_project(&context, input, &workflow))
        };

        let observatory = WorkingCopy {
            repository: Some("/code/observatory/.git".into()),
            remote: Some("https://github.com/observerly/observatory".into()),
            ..WorkingCopy::default()
        };

        let different = run(
            observatory.clone(),
            json!({
                "key": "AST",
                "name": "Astrometry",
                "remote": "https://github.com/observerly/astrometry"
            }),
        )
        .expect("different remote succeeds without binding cwd repo");
        assert_eq!(different.repository, None);
        assert_eq!(
            different.remote.as_deref(),
            Some("https://github.com/observerly/astrometry")
        );

        let matching = run(
            observatory.clone(),
            json!({
                "key": "OBS",
                "name": "Observatory",
                "remote": "git@github.com:observerly/observatory.git"
            }),
        )
        .expect("matching remote keeps working copy repository");
        assert_eq!(
            matching.repository.as_deref(),
            Some("/code/observatory/.git")
        );
        assert_eq!(
            matching.remote.as_deref(),
            Some("https://github.com/observerly/observatory")
        );

        let local_only = WorkingCopy {
            repository: Some("/code/local/.git".into()),
            remote: None,
            ..WorkingCopy::default()
        };
        let from_local_only = run(
            local_only,
            json!({
                "key": "AST",
                "name": "Astrometry",
                "remote": "https://github.com/observerly/astrometry"
            }),
        )
        .expect("explicit remote from local-only repo does not bind it");
        assert_eq!(from_local_only.repository, None);
        assert_eq!(
            from_local_only.remote.as_deref(),
            Some("https://github.com/observerly/astrometry")
        );

        let invalid = run(
            observatory,
            json!({
                "key": "BAD",
                "name": "Bad",
                "remote": "file:///tmp/not-a-forge.git"
            }),
        );
        assert!(matches!(
            invalid,
            Err(Refused::Failure(ref value)) if value["_tag"] == "InvalidRemote"
        ));
    }
}
