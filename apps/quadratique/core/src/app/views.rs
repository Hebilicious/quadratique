//! The human's saved views of the web app. The web target's caller is always the human, so the
//! views of a data folder are the human's.

use acid_cat_core::{CapabilityDefinition, Defect, Emitted, EventDefinition, Subscription};
use futures::StreamExt;
use futures::stream::BoxStream;
use serde::Serialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    Context, Refused, emitted, finish, finish_without_failures, model, next_commit_or_revoked,
};
use crate::catalog::{self, ViewRenameInput, ViewSaveInput};
use crate::domain::Actor;
use crate::store::{
    AsOf, Commit, CommitEvent, CommitReceiver, Kind, SavedViewList, SavedViewRecord, Tx, View,
};

/// The catalog's maximum of saved views: every write and every `view.changed` carries all of them.
const MOST_VIEWS: usize = 100;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedView {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    filter: String,
}

impl From<SavedViewRecord> for SavedView {
    fn from(record: SavedViewRecord) -> SavedView {
        SavedView {
            id: record.id,
            name: record.name,
            project: record.project,
            filter: record.filter,
        }
    }
}

#[derive(Serialize)]
pub(super) struct SavedViews {
    revision: i64,
    items: Vec<SavedView>,
}

impl From<SavedViewList> for SavedViews {
    fn from(list: SavedViewList) -> SavedViews {
        SavedViews {
            revision: list.revision,
            items: list.views.into_iter().map(SavedView::from).collect(),
        }
    }
}

fn saved_views(view: &View<'_>) -> Result<SavedViews, Refused> {
    Ok(SavedViews::from(view.saved_views()?))
}

/// Names are the same when they are once trimmed and lowercased.
fn same_name(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn name_taken(view: &SavedViewRecord) -> Refused {
    Refused::Failure(json!({ "_tag": "NameTaken", "view": view.id }))
}

fn too_many_views() -> Refused {
    Refused::Failure(json!({ "_tag": "TooManyViews", "most": MOST_VIEWS }))
}

pub(super) fn list() -> CapabilityDefinition<Context> {
    catalog::view_list::<Context>()
        .run(|(), call| async move {
            finish_without_failures(call.context().read(AsOf::Now, saved_views).await)
        })
        .untyped()
}

pub(super) fn save() -> CapabilityDefinition<Context> {
    catalog::view_save::<Context>()
        .run(|input, call| async move {
            finish(written(call.context(), "view.save", move |tx| save_view(tx, input)).await)
        })
        .untyped()
}

/// Creates a view, or replaces the filters of the view the page named: never a view the page did
/// not mean, since both are checked against the list in this transaction.
fn save_view(tx: &mut Tx<'_>, input: ViewSaveInput) -> Result<(), Refused> {
    let mut views = tx.saved_views()?.views;
    let name = input.name.trim().to_owned();
    match input.replace {
        Some(id) => {
            let Some(replaced) = views.iter_mut().find(|view| view.id == id) else {
                return Err(Refused::not_found(Kind::View, &id));
            };
            if !same_name(&replaced.name, &name) {
                return Err(Refused::Failure(
                    json!({ "_tag": "Renamed", "view": id, "name": replaced.name }),
                ));
            }
            replaced.project = input.project;
            replaced.filter = input.filter;
        }
        None => {
            if let Some(named) = views.iter().find(|view| same_name(&view.name, &name)) {
                return Err(name_taken(named));
            }
            if views.len() >= MOST_VIEWS {
                return Err(too_many_views());
            }
            views.push(SavedViewRecord {
                id: tx.new_saved_view_id()?,
                name,
                project: input.project,
                filter: input.filter,
            });
        }
    }
    Ok(tx.replace_saved_views(&views)?)
}

pub(super) fn rename() -> CapabilityDefinition<Context> {
    catalog::view_rename::<Context>()
        .run(|input, call| async move {
            finish(
                written(call.context(), "view.rename", move |tx| {
                    rename_view(tx, input)
                })
                .await,
            )
        })
        .untyped()
}

fn rename_view(tx: &mut Tx<'_>, input: ViewRenameInput) -> Result<(), Refused> {
    let mut views = tx.saved_views()?.views;
    if !views.iter().any(|view| view.id == input.view) {
        return Err(Refused::not_found(Kind::View, &input.view));
    }
    let name = input.name.trim();
    if let Some(taken) = views
        .iter()
        .find(|view| view.id != input.view && same_name(&view.name, name))
    {
        return Err(name_taken(taken));
    }
    for view in views.iter_mut().filter(|view| view.id == input.view) {
        name.clone_into(&mut view.name);
    }
    Ok(tx.replace_saved_views(&views)?)
}

pub(super) fn delete() -> CapabilityDefinition<Context> {
    catalog::view_delete::<Context>()
        .run(|input, call| async move {
            finish_without_failures(
                written(call.context(), "view.delete", move |tx| {
                    let mut views = tx.saved_views()?.views;
                    views.retain(|view| view.id != input.view);
                    Ok(tx.replace_saved_views(&views)?)
                })
                .await,
            )
        })
        .untyped()
}

async fn written<F>(context: &Context, operation: &str, work: F) -> Result<SavedViews, Refused>
where
    F: for<'c> FnOnce(&mut Tx<'c>) -> Result<(), Refused> + Send + 'static,
{
    context
        .write(operation, None, move |tx| {
            work(tx)?;
            saved_views(tx)
        })
        .await
        .map(|written| written.value)
}

/// The operations whose commits change the saved views.
pub fn is_view_operation(operation: &str) -> bool {
    operation.starts_with("view.")
}

#[derive(Serialize)]
pub struct ChangedPayload {
    commit: String,
    at: String,
    author: Actor,
    operation: String,
    revision: i64,
    items: Vec<SavedView>,
}

pub(super) fn event() -> EventDefinition<Context> {
    catalog::view_changed::<Context>()
        .subscribe(|_, subscription| emitted(follow(subscription)))
        .untyped()
}

fn follow(
    subscription: Subscription<Context>,
) -> BoxStream<'static, Result<Emitted<ChangedPayload>, Defect>> {
    let context = subscription.context_arc();
    let commits = match context.store() {
        Ok(store) => store.subscribe(),
        Err(refused) => {
            return futures::stream::once(async move { Err(Defect::new(format!("{refused:?}"))) })
                .boxed();
        }
    };
    let revoked = context.revocation().cloned();
    futures::stream::unfold((commits, revoked), |(mut commits, revoked)| async move {
        let commit = next_view_commit(&mut commits, revoked.as_ref()).await?;
        let emitted =
            project_view_changed(&commit)?.map_err(|refused| Defect::new(format!("{refused:?}")));
        Some((emitted, (commits, revoked)))
    })
    .boxed()
}

async fn next_view_commit(
    commits: &mut CommitReceiver,
    revoked: Option<&CancellationToken>,
) -> Option<Commit> {
    loop {
        match next_commit_or_revoked(commits, revoked).await {
            Some(CommitEvent::Commit(commit)) if is_view_operation(&commit.operation) => {
                return Some(*commit);
            }
            Some(CommitEvent::Commit(_)) => {}
            Some(CommitEvent::Lagged(_)) | None => return None,
        }
    }
}

pub fn project_view_changed(commit: &Commit) -> Option<Result<Emitted<ChangedPayload>, Refused>> {
    let list = commit
        .delta
        .as_ref()
        .and_then(|delta| delta.saved_views.clone())?;
    let views = SavedViews::from(list);
    let author = match model::actor(&commit.author) {
        Ok(author) => author,
        Err(err) => return Some(Err(err)),
    };
    let payload = ChangedPayload {
        author,
        commit: commit.hash.clone(),
        at: commit.at.clone(),
        operation: commit.operation.clone(),
        revision: views.revision,
        items: views.items,
    };
    Some(Ok(Emitted::new(payload)
        .event_id(&commit.hash)
        .timestamp(&commit.at)))
}

#[cfg(test)]
mod tests {
    use super::same_name;

    #[test]
    fn names_are_the_same_once_trimmed_and_lowercased() {
        assert!(same_name(" Web ", "wEB"));
    }
}
