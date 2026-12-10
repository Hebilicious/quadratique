//! The human's saved views: named filters of the web app, in their order, kept with the issues so
//! that they follow the person across ports and browsers.

use serde::{Deserialize, Serialize};

use super::backend::{Cells, SqlValue, text_param};
use super::error::StoreError;
use super::tx::Tx;
use super::view::View;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedViewRecord {
    pub id: String,
    pub name: String,
    pub project: Option<String>,
    pub filter: String,
}

/// Every saved view, and the revision of that list: it grows with each commit that changes the
/// list, so a page keeps the newest list it was given whatever order the answers come in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedViewList {
    pub revision: i64,
    pub views: Vec<SavedViewRecord>,
}

impl View<'_> {
    pub fn saved_views(&self) -> Result<SavedViewList, StoreError> {
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot.to_saved_view_list());
        }
        let views = self
            .rows(
                "SELECT sv.id, sv.name, COALESCE(p.key, sv.project_key), sv.filter \
                 FROM saved_views sv \
                 LEFT JOIN projects p ON p.id = sv.project_id \
                 ORDER BY sv.position",
                &[],
            )?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                SavedViewRecord {
                    id: cells.text(0),
                    name: cells.text(1),
                    project: cells.opt_text(2),
                    filter: cells.text(3),
                }
            })
            .collect();
        Ok(SavedViewList {
            revision: self.saved_view_state()?.1,
            views,
        })
    }

    fn saved_view_state(&self) -> Result<(i64, i64), StoreError> {
        let row = self
            .row("SELECT next_id, revision FROM saved_view_state", &[])?
            .ok_or_else(|| StoreError::Engine("saved_view_state has no row".into()))?;
        let cells = Cells(&row);
        Ok((cells.int(0), cells.int(1)))
    }
}

impl Tx<'_> {
    /// A saved view id that no view of this store had: ids are never reused, so a page that shows
    /// a deleted view cannot rename or delete a newer one.
    pub fn new_saved_view_id(&mut self) -> Result<String, StoreError> {
        self.track_saved_views()?;
        let (next, _) = self.saved_view_state()?;
        self.execute(
            "UPDATE saved_view_state SET next_id = ?",
            &[(next + 1).into()],
        )?;
        Ok(format!("v{next}"))
    }

    /// Replaces the saved views with `views`, in that order, and raises the revision by one. A list
    /// equal to the current one changes nothing.
    pub fn replace_saved_views(&mut self, views: &[SavedViewRecord]) -> Result<(), StoreError> {
        if self.saved_views()?.views == views {
            return Ok(());
        }
        self.track_saved_views()?;
        self.execute("DELETE FROM saved_views", &[])?;
        for (position, view) in views.iter().enumerate() {
            let resolved = view
                .project
                .as_deref()
                .map(|key| self.resolve_project_id(key))
                .transpose()?
                .flatten();
            let (project_id, project_key) = match (resolved, view.project.as_deref()) {
                (Some(id), _) => (id.into(), SqlValue::Null),
                (None, Some(key)) => (SqlValue::Null, text_param(Some(key))),
                (None, None) => (SqlValue::Null, SqlValue::Null),
            };
            self.execute(
                "INSERT INTO saved_views (id, name, project_id, project_key, filter, position) VALUES (?, ?, ?, ?, ?, ?)",
                &[
                    view.id.as_str().into(),
                    view.name.as_str().into(),
                    project_id,
                    project_key,
                    view.filter.as_str().into(),
                    (position as i64).into(),
                ],
            )?;
        }
        self.execute("UPDATE saved_view_state SET revision = revision + 1", &[])?;
        Ok(())
    }
}
