use std::collections::{BTreeMap, BTreeSet};

use acid_cat_core::CapabilityDefinition;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::board::{self, Board, caller_project};
use super::lifecycle::release_held_on;
use super::model::IssueIds;
use super::{Context, Refused, finish, model, retyped};
use crate::catalog;
use crate::domain::{
    Category, Failure, ImportedIssue, MAX_RELATIONS_ADDED_IN_ONE_IMPORT, RelationChange, Step,
    Workflow, create_status, may_reach, step,
};
use crate::store::{ImportedLink, IssueFields, NewIssue, SourceRecord, Tx};

const OPERATION: &str = "issue.import";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ImportInput {
    project: Option<String>,
    source: String,
    issues: Vec<ImportedIssue>,
    #[serde(default = "complete_by_default")]
    complete: bool,
}

fn complete_by_default() -> bool {
    true
}

#[derive(Serialize)]
pub(super) struct Imported {
    created: IssueIds,
    updated: IssueIds,
    reopened: IssueIds,
    finished: IssueIds,
    left: IssueIds,
}

#[derive(Default)]
struct Outcomes {
    created: Vec<String>,
    updated: Vec<String>,
    reopened: Vec<String>,
    finished: Vec<String>,
    left: Vec<String>,
}

pub(super) fn import() -> CapabilityDefinition<Context> {
    catalog::issue_import::<Context>()
        .run(|input, call| async move { finish(import_run(call.context(), retyped(input)?).await) })
        .untyped()
}

async fn import_run(context: &Context, input: ImportInput) -> Result<Imported, Refused> {
    refuse_duplicate_keys(&input.issues)?;
    let caller = context.caller.clone();
    let author = serde_json::to_string(&caller.actor).map_err(Refused::defect)?;
    let written = context
        .write(OPERATION, None, move |tx| {
            let project = caller_project(tx, input.project.as_deref(), &caller)?;
            let import = Import {
                project: project.key.clone(),
                workflow: model::workflow(&project.workflow)?,
                source: input.source,
                author,
            };
            import.apply(tx, &input.issues, input.complete)
        })
        .await?;
    let outcomes = written.value;
    Ok(Imported {
        created: IssueIds::of(outcomes.created),
        updated: IssueIds::of(outcomes.updated),
        reopened: IssueIds::of(outcomes.reopened),
        finished: IssueIds::of(outcomes.finished),
        left: IssueIds::of(outcomes.left),
    })
}

fn refuse_duplicate_keys(issues: &[ImportedIssue]) -> Result<(), Refused> {
    let mut seen = BTreeSet::new();
    for imported in issues {
        if !seen.insert(imported.key.as_str()) {
            return Err(Refused::Failure(
                json!({ "_tag": "DuplicateKey", "key": imported.key }),
            ));
        }
    }
    Ok(())
}

struct Import {
    project: String,
    workflow: Workflow,
    source: String,
    author: String,
}

impl Import {
    fn apply(
        &self,
        tx: &mut Tx<'_>,
        issues: &[ImportedIssue],
        complete: bool,
    ) -> Result<Outcomes, Refused> {
        let existing: BTreeMap<String, SourceRecord> = tx
            .sources(&self.project, &self.source)?
            .into_iter()
            .map(|source| (source.key.clone(), source))
            .collect();
        let mut outcomes = Outcomes::default();
        for imported in issues {
            let issue = existing.get(&imported.key);
            let category = issue.map(category).transpose()?;
            match (step(category, true, complete), issue) {
                (Step::Create, _) => outcomes.created.push(self.create(tx, imported)?),
                (Step::Update, Some(issue)) => {
                    if self.update(tx, &issue.issue, imported)? {
                        outcomes.updated.push(issue.issue.clone());
                    } else {
                        outcomes.left.push(issue.issue.clone());
                    }
                }
                (Step::Reopen, Some(issue)) => {
                    tx.set_status(&issue.issue, &self.unstarted())?;
                    forget_finish(tx, issue)?;
                    self.update(tx, &issue.issue, imported)?;
                    outcomes.reopened.push(issue.issue.clone());
                }
                (_, Some(issue)) => outcomes.left.push(issue.issue.clone()),
                (_, None) => {}
            }
        }
        let reported: BTreeSet<&str> = issues
            .iter()
            .map(|imported| imported.key.as_str())
            .collect();
        let mut gone = Vec::new();
        for (key, issue) in &existing {
            if reported.contains(key.as_str()) {
                continue;
            }
            if step(Some(category(issue)?), false, complete) == Step::Finish {
                gone.push(issue.issue.clone());
            }
        }
        self.finish_gone(tx, gone, &mut outcomes)?;
        self.keep_relations(tx, issues, &mut outcomes)?;
        Ok(outcomes)
    }

    fn unstarted(&self) -> String {
        match create_status(&self.workflow, None) {
            Ok(status) => status,
            Err(_) => self.workflow.moves.release.clone(),
        }
    }

    fn create(&self, tx: &mut Tx<'_>, imported: &ImportedIssue) -> Result<String, Refused> {
        let created = tx.create_issue(&NewIssue {
            project: self.project.clone(),
            title: imported.title.clone(),
            status: self.unstarted(),
            priority: imported.priority.unwrap_or(0),
            labels: imported.labels.clone().unwrap_or_default(),
            assignee: imported
                .assignee
                .as_ref()
                .map(model::assignee_text)
                .transpose()?,
            description: imported.description.clone(),
            created_by: self.author.clone(),
            ..NewIssue::default()
        })?;
        let id = created.id().to_owned();
        tx.set_source(&id, &self.source, &imported.key)?;
        if let Some(links) = &imported.links {
            tx.set_imported_links(&id, &stored_links(links))?;
        }
        Ok(id)
    }

    fn update(&self, tx: &mut Tx<'_>, id: &str, imported: &ImportedIssue) -> Result<bool, Refused> {
        let mut changed = tx.update_fields(
            id,
            &IssueFields {
                title: Some(imported.title.clone()),
                description: imported.description.clone().map(Some),
                priority: imported.priority,
                assignee: imported
                    .assignee
                    .as_ref()
                    .map(|assignee| model::assignee_text(assignee).map(Some))
                    .transpose()?,
                ..IssueFields::default()
            },
        )?;
        if let Some(labels) = &imported.labels {
            changed |= tx.set_labels(id, labels)?;
        }
        if let Some(links) = &imported.links {
            changed |= tx.set_imported_links(id, &stored_links(links))?;
        }
        Ok(changed)
    }

    /// Finishes the issues that the import lacks, each only once every issue it is
    /// stacked on is merged: finishing one may let another finish, so it tries again until
    /// nothing more finishes. The issues still refused are left as they are.
    fn finish_gone(
        &self,
        tx: &mut Tx<'_>,
        mut pending: Vec<String>,
        outcomes: &mut Outcomes,
    ) -> Result<(), Refused> {
        if pending.is_empty() {
            return Ok(());
        }
        let Some(completed) = self.workflow.first_of(Category::Completed).cloned() else {
            return Err(Refused::Failure(
                json!({ "_tag": "NoCompletedStatus", "project": self.project }),
            ));
        };
        loop {
            let board = Board::load(tx)?;
            let tried = pending.len();
            let mut refused = Vec::new();
            for id in pending {
                let issue = board.issue(&board::issue(tx, &id)?)?;
                match may_reach(&issue, &self.workflow, &completed) {
                    Ok(()) => {
                        self.finish(tx, &id, &completed)?;
                        outcomes.finished.push(id);
                    }
                    Err(Failure::BaseNotMerged { .. }) => refused.push(id),
                    Err(failure) => return Err(failure.into()),
                }
            }
            let finished_any = refused.len() < tried;
            pending = refused;
            if pending.is_empty() || !finished_any {
                outcomes.left.extend(pending);
                return Ok(());
            }
        }
    }

    fn finish(&self, tx: &mut Tx<'_>, id: &str, completed: &str) -> Result<(), Refused> {
        let evidence = format!(
            "The complete import of {} at {} by {} no longer holds this issue.",
            self.source,
            tx.now(),
            model::actor(&self.author)?.name,
        );
        tx.set_status(id, completed)?;
        tx.clear_claim(id)?;
        tx.end_held_merge(id)?;
        tx.update_fields(
            id,
            &IssueFields {
                evidence: Some(Some(evidence.clone())),
                ..IssueFields::default()
            },
        )?;
        tx.set_finished_evidence(id, Some(&evidence))?;
        release_held_on(tx, id)
    }

    /// Makes the relations that imports made from each issue of this import that states its
    /// `relations` (and is not canceled) the ones it states now: removes the others, adds the new
    /// ones, and never touches a relation made by hand. Refuses the whole import when a relation
    /// names the issue itself or a key the source does not have, when it adds more than the limit,
    /// and when a new `blocks` would make issues wait on each other.
    fn keep_relations(
        &self,
        tx: &mut Tx<'_>,
        issues: &[ImportedIssue],
        outcomes: &mut Outcomes,
    ) -> Result<(), Refused> {
        let by_key: BTreeMap<String, SourceRecord> = tx
            .sources(&self.project, &self.source)?
            .into_iter()
            .map(|source| (source.key.clone(), source))
            .collect();
        let mut stating = BTreeSet::new();
        let mut wanted = BTreeSet::new();
        for imported in issues {
            let Some(relations) = &imported.relations else {
                continue;
            };
            let Some(issue) = by_key.get(&imported.key) else {
                continue;
            };
            if category(issue)? == Category::Canceled {
                continue;
            }
            stating.insert(issue.issue.clone());
            for relation in relations {
                if relation.key == imported.key {
                    return Err(Refused::Failure(
                        json!({ "_tag": "SelfLink", "key": relation.key }),
                    ));
                }
                let Some(target) = by_key.get(&relation.key) else {
                    return Err(Refused::Failure(
                        json!({ "_tag": "UnknownKey", "key": relation.key }),
                    ));
                };
                wanted.insert((
                    issue.issue.clone(),
                    relation.kind.clone(),
                    target.issue.clone(),
                ));
            }
        }
        let made: BTreeSet<(String, String, String)> = tx
            .imported_relations(&self.project, &self.source)?
            .into_iter()
            .filter(|(source, _, _)| stating.contains(source))
            .collect();
        let mut changed = BTreeSet::new();
        for (source, kind, target) in made.difference(&wanted) {
            tx.remove_relation(source, kind, target)?;
            changed.insert(source.clone());
        }
        let added: Vec<&(String, String, String)> = wanted.difference(&made).collect();
        if added.len() > MAX_RELATIONS_ADDED_IN_ONE_IMPORT {
            return Err(Refused::Failure(
                json!({ "_tag": "TooManyRelations", "limit": MAX_RELATIONS_ADDED_IN_ONE_IMPORT }),
            ));
        }
        let waits: Vec<RelationChange> = added
            .iter()
            .filter_map(|(source, kind, target)| RelationChange::link(source, kind, target))
            .collect();
        if !waits.is_empty() {
            Board::load(tx)?.check_all(&waits)?;
        }
        for (source, kind, target) in added {
            if tx.add_imported_relation(source, kind, target)? {
                changed.insert(source.clone());
            }
        }
        outcomes.left.retain(|id| {
            let now_updated = changed.contains(id);
            if now_updated {
                outcomes.updated.push(id.clone());
            }
            !now_updated
        });
        Ok(())
    }
}

fn forget_finish(tx: &mut Tx<'_>, source: &SourceRecord) -> Result<(), Refused> {
    let Some(written) = &source.finished_evidence else {
        return Ok(());
    };
    let current = tx.issue(&source.issue)?.and_then(|issue| issue.evidence);
    if current.as_ref() == Some(written) {
        tx.update_fields(
            &source.issue,
            &IssueFields {
                evidence: Some(None),
                ..IssueFields::default()
            },
        )?;
    }
    tx.set_finished_evidence(&source.issue, None)?;
    Ok(())
}

fn category(source: &SourceRecord) -> Result<Category, Refused> {
    source
        .category
        .as_deref()
        .and_then(model::category)
        .ok_or_else(|| {
            Refused::defect(format!(
                "{} is in a status its workflow lacks",
                source.issue
            ))
        })
}

fn stored_links(links: &[crate::domain::Link]) -> Vec<ImportedLink> {
    links
        .iter()
        .map(|link| ImportedLink {
            kind: link.kind.clone(),
            id: link.id.clone(),
        })
        .collect()
}
