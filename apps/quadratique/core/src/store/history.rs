use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::backend::{Cells, SqlValue};
use super::bundle::{
    ClaimRow, ImportedLinkRow, IssueFieldsDiff, IssuePatch, Patch, ProjectPatch, ProjectRow,
};
use super::error::StoreError;
use super::json;
use super::snapshot::replay_issue_details;
use super::types::{Change, FieldChange, Page, Subject};
use super::view::View;

#[derive(Clone, Copy)]
struct FieldSpec {
    name: &'static str,
}

const ISSUE_DIFF_FIELDS: &[FieldSpec] = &[
    FieldSpec { name: "project" },
    FieldSpec { name: "title" },
    FieldSpec { name: "status" },
    FieldSpec { name: "priority" },
    FieldSpec { name: "assignee" },
    FieldSpec { name: "parent" },
    FieldSpec { name: "milestone" },
    FieldSpec { name: "order" },
    FieldSpec { name: "due" },
    FieldSpec {
        name: "description",
    },
    FieldSpec { name: "acceptance" },
    FieldSpec { name: "evidence" },
    FieldSpec { name: "revision" },
    FieldSpec { name: "createdBy" },
    FieldSpec { name: "createdAt" },
    FieldSpec { name: "updatedAt" },
    FieldSpec { name: "claim" },
    FieldSpec { name: "labels" },
];

fn has_field_change(fields: &IssueFieldsDiff, name: &str) -> bool {
    match name {
        "project" => fields.project_id.is_some(),
        "title" => fields.title.is_some(),
        "status" => fields.status.is_some(),
        "priority" => fields.priority.is_some(),
        "assignee" => fields.assignee.is_some(),
        "parent" => fields.parent_id.is_some(),
        "milestone" => fields.milestone.is_some(),
        "order" => fields.sort_order.is_some(),
        "due" => fields.due.is_some(),
        "description" => fields.description.is_some(),
        "acceptance" => fields.acceptance.is_some(),
        "evidence" => fields.evidence.is_some(),
        "revision" => fields.revision.is_some(),
        "createdBy" => fields.created_by.is_some(),
        "createdAt" => fields.created_at.is_some(),
        "updatedAt" => fields.updated_at.is_some(),
        "claim" => fields.claim.is_some(),
        "labels" => fields.labels.is_some(),
        _ => false,
    }
}

pub(crate) fn patch_issue_field_names(patch: &Patch, issue_id: i64) -> Vec<String> {
    let mut names = Vec::new();
    let mut push = |name: &str| {
        if !names.iter().any(|existing| existing == name) {
            names.push(name.to_owned());
        }
    };
    for ip in &patch.issues {
        match ip {
            IssuePatch::Create { issue } if issue.slim.id == issue_id => {
                push("project");
                push("title");
                push("status");
                push("priority");
                if issue.slim.assignee.is_some() {
                    push("assignee");
                }
                if issue.slim.parent_id.is_some() {
                    push("parent");
                }
                if issue.slim.milestone.is_some() {
                    push("milestone");
                }
                push("order");
                if issue.slim.due.is_some() {
                    push("due");
                }
                if issue.description.is_some() {
                    push("description");
                }
                if issue.acceptance.is_some() {
                    push("acceptance");
                }
                if issue.evidence.is_some() {
                    push("evidence");
                }
                push("revision");
                push("createdBy");
                push("createdAt");
                push("updatedAt");
                if issue.slim.claim.is_some() {
                    push("claim");
                }
                if !issue.slim.labels.is_empty() {
                    push("labels");
                }
            }
            IssuePatch::Update { id, fields } if *id == issue_id => {
                for spec in ISSUE_DIFF_FIELDS {
                    if has_field_change(fields, spec.name) {
                        push(spec.name);
                    }
                }
            }
            IssuePatch::Delete { issue } if issue.slim.id == issue_id => {
                push("project");
                push("title");
                push("status");
            }
            _ => {}
        }
    }
    if patch
        .notes
        .iter()
        .any(|d| d.after.as_ref().is_some_and(|n| n.issue_id == issue_id))
    {
        push("notes");
    }
    if patch
        .sources
        .iter()
        .any(|d| d.before.is_none() && d.after.as_ref().is_some_and(|s| s.issue_id == issue_id))
    {
        push("source");
    }
    if patch
        .imported_links_added
        .iter()
        .chain(&patch.imported_links_removed)
        .any(|l| l.issue_id == issue_id)
    {
        push("links");
    }
    if patch
        .relations_added
        .iter()
        .chain(&patch.relations_removed)
        .any(|r| r.source_id == issue_id || r.target_id == issue_id)
    {
        push("relations");
    }
    names
}

struct HistoryEntry {
    seq: i64,
    project_id: i64,
    issue_id: i64,
    project: String,
    issue: String,
    commit_id: String,
    schema_version: i64,
    at: String,
    author: String,
    operation: String,
    reason: Option<String>,
    branch: Option<String>,
    worktree: Option<String>,
    patch: String,
}

impl View<'_> {
    pub fn history(
        &self,
        subject: &Subject,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        match subject {
            Subject::Issue(id) => self.history_issue(id, cursor, limit),
            Subject::Project(key) => self.history_project(key, cursor, limit),
            Subject::Board => self.history_board(cursor, limit),
        }
    }

    fn history_issue(
        &self,
        id: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        let Some(issue_id) = self.resolve_snapshot_or_live_issue_id(id)? else {
            return Ok(Page {
                items: Vec::new(),
                next_cursor: None,
            });
        };
        let mut conditions = vec!["s.issue_id = ?".to_owned()];
        let mut params: Vec<SqlValue> = vec![issue_id.into()];
        if let Some(bound) = self.bound() {
            conditions.push("s.seq <= ?".into());
            params.push(bound.into());
        }
        if let Some(cursor) = cursor {
            let (seq, _, _) = parse_history_cursor(cursor)?;
            conditions.push("s.seq < ?".into());
            params.push(seq.into());
        }
        params.push(SqlValue::from(limit as i64 + 1));
        let sql = format!(
            "SELECT e.seq, COALESCE(i.project_id, 0), s.issue_id, COALESCE(p.key, ''), \
             COALESCE(p.key || '-' || i.number, ''), e.commit_id, e.schema_version, \
             e.at, e.author, e.operation, e.reason, e.branch, e.worktree, e.patch \
             FROM event_subjects s \
             JOIN events e ON e.seq = s.seq \
             LEFT JOIN issues i ON i.id = s.issue_id \
             LEFT JOIN projects p ON p.id = i.project_id \
             WHERE {} ORDER BY s.seq DESC LIMIT ?",
            conditions.join(" AND ")
        );
        self.build_history_page(&sql, &params, limit)
    }

    fn history_project(
        &self,
        key: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        let Some(project_id) = self.resolve_project_id(key)? else {
            return Ok(Page {
                items: Vec::new(),
                next_cursor: None,
            });
        };
        self.history_from_union(Some(project_id), cursor, limit)
    }

    fn history_board(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        self.history_from_union(None, cursor, limit)
    }

    fn history_from_union(
        &self,
        filter_project_id: Option<i64>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        let mut conditions = Vec::new();
        let mut params: Vec<SqlValue> = Vec::new();
        if let Some(project_id) = filter_project_id {
            conditions.push("u.project_id = ?".to_owned());
            params.push(project_id.into());
        }
        if let Some(bound) = self.bound() {
            conditions.push("u.seq <= ?".to_owned());
            params.push(bound.into());
        }
        if let Some(cursor) = cursor {
            let (seq, project_id, issue_id) = parse_history_cursor(cursor)?;
            conditions.push(
                "(u.seq < ? OR (u.seq = ? AND (u.project_id > ? OR (u.project_id = ? AND u.issue_id > ?))))"
                    .to_owned(),
            );
            params.extend([
                seq.into(),
                seq.into(),
                project_id.into(),
                project_id.into(),
                issue_id.into(),
            ]);
        }
        let where_clause = if conditions.is_empty() {
            "1".to_owned()
        } else {
            conditions.join(" AND ")
        };
        params.push(SqlValue::from(limit as i64 + 1));
        let sql = format!(
            "SELECT u.seq, u.project_id, u.issue_id, COALESCE(p.key, ''), \
             COALESCE(pi.key || '-' || i.number, ''), e.commit_id, e.schema_version, \
             e.at, e.author, e.operation, e.reason, e.branch, e.worktree, e.patch \
             FROM ( \
               SELECT ps.seq AS seq, ps.project_id AS project_id, 0 AS issue_id \
               FROM event_project_subjects ps \
               UNION ALL \
               SELECT s.seq AS seq, i.project_id AS project_id, s.issue_id AS issue_id \
               FROM event_subjects s JOIN issues i ON i.id = s.issue_id \
             ) u \
             JOIN events e ON e.seq = u.seq \
             LEFT JOIN projects p ON p.id = u.project_id \
             LEFT JOIN issues i ON i.id = u.issue_id \
             LEFT JOIN projects pi ON pi.id = i.project_id \
             WHERE {where_clause} \
             ORDER BY u.seq DESC, u.project_id ASC, u.issue_id ASC \
             LIMIT ?"
        );
        self.build_history_page(&sql, &params, limit)
    }

    fn build_history_page(
        &self,
        sql: &str,
        params: &[SqlValue],
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        let mut entries = self
            .rows(sql, params)?
            .iter()
            .map(entry_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        let next_cursor = if entries.len() > limit {
            entries.truncate(limit);
            entries
                .last()
                .map(|e| format!("h:{}:{}:{}", e.seq, e.project_id, e.issue_id))
        } else {
            None
        };

        let mut items = Vec::with_capacity(entries.len());
        let mut patch_cache: BTreeMap<i64, Patch> = BTreeMap::new();
        for entry in entries {
            let patch = if let Some(cached) = patch_cache.get(&entry.seq) {
                cached
            } else {
                let decoded = self.decode_patch(entry.schema_version, &entry.patch)?;
                patch_cache.insert(entry.seq, decoded);
                patch_cache.get(&entry.seq).expect("just inserted")
            };
            let fields = if entry.issue_id == 0 {
                self.project_field_changes(entry.seq, entry.project_id, patch)?
            } else {
                self.issue_field_changes(entry.seq, entry.issue_id, patch)?
            };
            items.push(Change {
                commit: entry.commit_id,
                at: entry.at,
                author: entry.author,
                operation: entry.operation,
                reason: entry.reason,
                branch: entry.branch,
                worktree: entry.worktree,
                project: entry.project,
                issue: (entry.issue_id != 0).then_some(entry.issue),
                fields,
            });
        }
        Ok(Page { items, next_cursor })
    }

    fn project_field_changes(
        &self,
        seq: i64,
        project_id: i64,
        patch: &Patch,
    ) -> Result<Vec<FieldChange>, StoreError> {
        for change in &patch.projects {
            match change {
                ProjectPatch::Create { project } if project.id == project_id => {
                    return Ok(project_row_field_changes(project, true));
                }
                ProjectPatch::Update { id, fields: diff } if *id == project_id => {
                    let mut fields = Vec::new();
                    if let Some(k) = &diff.key {
                        fields.push(fc(
                            "key",
                            Some(json::string(&k.before)),
                            Some(json::string(&k.after)),
                        ));
                    }
                    if let Some(n) = &diff.name {
                        fields.push(fc(
                            "name",
                            Some(json::string(&n.before)),
                            Some(json::string(&n.after)),
                        ));
                    }
                    if let Some(r) = &diff.repository {
                        fields.push(fc(
                            "repository",
                            r.before.as_deref().map(json::string),
                            r.after.as_deref().map(json::string),
                        ));
                    }
                    if let Some(r) = &diff.remote {
                        fields.push(fc(
                            "remote",
                            r.before.as_deref().map(json::string),
                            r.after.as_deref().map(json::string),
                        ));
                    }
                    if let Some(b) = &diff.default_branch {
                        fields.push(fc(
                            "defaultBranch",
                            Some(json::string(&b.before)),
                            Some(json::string(&b.after)),
                        ));
                    }
                    if let Some(e) = &diff.extra {
                        fields.push(fc("extra", Some(e.before.clone()), Some(e.after.clone())));
                    }
                    if diff.statuses.is_some() || diff.moves.is_some() {
                        let (before_row, after_row) = self.replay_project_at(project_id, seq)?;
                        fields.push(fc(
                            "workflow",
                            before_row.map(|p| render_workflow(&p.moves, &p.statuses)),
                            after_row.map(|p| render_workflow(&p.moves, &p.statuses)),
                        ));
                    }
                    return Ok(fields);
                }
                ProjectPatch::Delete { project } if project.id == project_id => {
                    return Ok(project_row_field_changes(project, false));
                }
                _ => {}
            }
        }
        Ok(Vec::new())
    }

    fn replay_project_at(
        &self,
        project_id: i64,
        seq: i64,
    ) -> Result<(Option<ProjectRow>, Option<ProjectRow>), StoreError> {
        let rows = self.rows(
            "SELECT e.schema_version, e.patch FROM event_project_subjects ps \
             JOIN events e ON e.seq = ps.seq \
             WHERE ps.project_id = ? AND ps.seq <= ? ORDER BY ps.seq ASC",
            &[project_id.into(), seq.into()],
        )?;
        let mut state: BTreeMap<i64, ProjectRow> = BTreeMap::new();
        let mut before_target = None;
        for (idx, row) in rows.iter().enumerate() {
            let cells = Cells(row);
            let patch = self.decode_patch(cells.int(0), &cells.text(1))?;
            if idx + 1 == rows.len() {
                before_target = state.get(&project_id).cloned();
            }
            super::bundle::apply_project_patches(&mut state, &patch.projects, true)?;
        }
        let after_target = state.get(&project_id).cloned();
        Ok((before_target, after_target))
    }

    fn issue_field_changes(
        &self,
        seq: i64,
        issue_id: i64,
        patch: &Patch,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let mut fields = Vec::new();

        for ip in &patch.issues {
            match ip {
                IssuePatch::Create { issue } if issue.slim.id == issue_id => {
                    let proj = self.project_key_or_default(issue.slim.project_id)?;
                    fields.push(fc("project", None, Some(json::string(&proj))));
                    fields.push(fc("title", None, Some(json::string(&issue.slim.title))));
                    fields.push(fc("status", None, Some(json::string(&issue.slim.status))));
                    fields.push(fc("priority", None, Some(issue.slim.priority.to_string())));
                    if let Some(assignee) = &issue.slim.assignee {
                        fields.push(fc("assignee", None, Some(assignee.clone())));
                    }
                    if let Some(parent_id) = issue.slim.parent_id {
                        let par = self.issue_display_or_default(parent_id)?;
                        fields.push(fc("parent", None, Some(json::string(&par))));
                    }
                    if let Some(milestone) = &issue.slim.milestone {
                        fields.push(fc("milestone", None, Some(json::string(milestone))));
                    }
                    fields.push(fc(
                        "order",
                        None,
                        Some(serde_json::Value::from(issue.slim.sort_order).to_string()),
                    ));
                    if let Some(due) = &issue.slim.due {
                        fields.push(fc("due", None, Some(json::string(due))));
                    }
                    if let Some(desc) = &issue.description {
                        fields.push(fc("description", None, Some(json::string(desc))));
                    }
                    if let Some(acc) = &issue.acceptance {
                        fields.push(fc("acceptance", None, Some(json::string(acc))));
                    }
                    if let Some(ev) = &issue.evidence {
                        fields.push(fc("evidence", None, Some(json::string(ev))));
                    }
                    fields.push(fc("revision", None, Some(issue.slim.revision.to_string())));
                    fields.push(fc("createdBy", None, Some(issue.slim.created_by.clone())));
                    fields.push(fc(
                        "createdAt",
                        None,
                        Some(json::string(&issue.slim.created_at)),
                    ));
                    fields.push(fc(
                        "updatedAt",
                        None,
                        Some(json::string(&issue.slim.updated_at)),
                    ));
                    if let Some(claim) = &issue.slim.claim {
                        fields.push(fc("claim", None, Some(render_claim(claim))));
                    }
                    if !issue.slim.labels.is_empty() {
                        fields.push(fc(
                            "labels",
                            None,
                            Some(serde_json::Value::from(issue.slim.labels.clone()).to_string()),
                        ));
                    }
                }
                IssuePatch::Update { id, fields: diff } if *id == issue_id => {
                    if let Some(p) = &diff.project_id {
                        let b = self.project_key_or_default(p.before)?;
                        let a = self.project_key_or_default(p.after)?;
                        fields.push(fc(
                            "project",
                            Some(json::string(&b)),
                            Some(json::string(&a)),
                        ));
                    }
                    if let Some(t) = &diff.title {
                        fields.push(fc(
                            "title",
                            Some(json::string(&t.before)),
                            Some(json::string(&t.after)),
                        ));
                    }
                    if let Some(s) = &diff.status {
                        fields.push(fc(
                            "status",
                            Some(json::string(&s.before)),
                            Some(json::string(&s.after)),
                        ));
                    }
                    if let Some(p) = &diff.priority {
                        fields.push(fc(
                            "priority",
                            Some(p.before.to_string()),
                            Some(p.after.to_string()),
                        ));
                    }
                    if let Some(a) = &diff.assignee {
                        fields.push(fc("assignee", a.before.clone(), a.after.clone()));
                    }
                    if let Some(p) = &diff.parent_id {
                        let b = p
                            .before
                            .map(|id| self.issue_display_or_default(id))
                            .transpose()?
                            .map(|s| json::string(&s));
                        let a = p
                            .after
                            .map(|id| self.issue_display_or_default(id))
                            .transpose()?
                            .map(|s| json::string(&s));
                        fields.push(fc("parent", b, a));
                    }
                    if let Some(m) = &diff.milestone {
                        fields.push(fc(
                            "milestone",
                            m.before.as_deref().map(json::string),
                            m.after.as_deref().map(json::string),
                        ));
                    }
                    if let Some(o) = &diff.sort_order {
                        fields.push(fc(
                            "order",
                            Some(serde_json::Value::from(o.before).to_string()),
                            Some(serde_json::Value::from(o.after).to_string()),
                        ));
                    }
                    if let Some(d) = &diff.due {
                        fields.push(fc(
                            "due",
                            d.before.as_deref().map(json::string),
                            d.after.as_deref().map(json::string),
                        ));
                    }
                    if let Some(d) = &diff.description {
                        fields.push(fc(
                            "description",
                            d.before.as_deref().map(json::string),
                            d.after.as_deref().map(json::string),
                        ));
                    }
                    if let Some(a) = &diff.acceptance {
                        fields.push(fc(
                            "acceptance",
                            a.before.as_deref().map(json::string),
                            a.after.as_deref().map(json::string),
                        ));
                    }
                    if let Some(e) = &diff.evidence {
                        fields.push(fc(
                            "evidence",
                            e.before.as_deref().map(json::string),
                            e.after.as_deref().map(json::string),
                        ));
                    }
                    if let Some(r) = &diff.revision {
                        fields.push(fc(
                            "revision",
                            Some(r.before.to_string()),
                            Some(r.after.to_string()),
                        ));
                    }
                    if let Some(c) = &diff.created_by {
                        fields.push(fc(
                            "createdBy",
                            Some(c.before.clone()),
                            Some(c.after.clone()),
                        ));
                    }
                    if let Some(c) = &diff.created_at {
                        fields.push(fc(
                            "createdAt",
                            Some(json::string(&c.before)),
                            Some(json::string(&c.after)),
                        ));
                    }
                    if let Some(u) = &diff.updated_at {
                        fields.push(fc(
                            "updatedAt",
                            Some(json::string(&u.before)),
                            Some(json::string(&u.after)),
                        ));
                    }
                    if let Some(c) = &diff.claim {
                        fields.push(fc(
                            "claim",
                            c.before.as_ref().map(render_claim),
                            c.after.as_ref().map(render_claim),
                        ));
                    }
                    if let Some(l) = &diff.labels {
                        fields.push(fc(
                            "labels",
                            Some(serde_json::Value::from(l.before.clone()).to_string()),
                            Some(serde_json::Value::from(l.after.clone()).to_string()),
                        ));
                    }
                }
                _ => {}
            }
        }

        for delta in &patch.notes {
            if let Some(note) = &delta.after
                && note.issue_id == issue_id
                && delta.before.is_none()
            {
                fields.push(fc("notes", None, Some(json::string(&note.text))));
            }
        }
        for delta in &patch.sources {
            if delta.before.is_none()
                && let Some(src) = &delta.after
                && src.issue_id == issue_id
            {
                fields.push(fc(
                    "source",
                    None,
                    Some(json::text(&json!({ "name": src.name, "key": src.key }))),
                ));
            }
        }

        let links_touched = patch
            .imported_links_added
            .iter()
            .chain(&patch.imported_links_removed)
            .any(|l| l.issue_id == issue_id);
        if links_touched {
            let details = replay_issue_details(
                self.backend(),
                issue_id,
                seq,
                self.current_schema(),
                self.migrations(),
            )?;
            let after: BTreeSet<ImportedLinkRow> = details.imported_links.into_iter().collect();
            let mut before = after.clone();
            for link in &patch.imported_links_added {
                if link.issue_id == issue_id {
                    before.remove(link);
                }
            }
            for link in &patch.imported_links_removed {
                if link.issue_id == issue_id {
                    before.insert(link.clone());
                }
            }
            fields.push(fc("links", render_links(&before), render_links(&after)));
        }

        for rel in &patch.relations_added {
            if rel.source_id == issue_id || rel.target_id == issue_id {
                let rendered = self.render_relation(issue_id, rel)?;
                fields.push(fc("relations", None, Some(rendered)));
            }
        }
        for rel in &patch.relations_removed {
            if rel.source_id == issue_id || rel.target_id == issue_id {
                let rendered = self.render_relation(issue_id, rel)?;
                fields.push(fc("relations", Some(rendered), None));
            }
        }

        Ok(fields)
    }

    fn render_relation(
        &self,
        issue_id: i64,
        rel: &super::bundle::RelationRow,
    ) -> Result<String, StoreError> {
        let (direction, other_id) = if rel.source_id == issue_id {
            ("outgoing", rel.target_id)
        } else {
            ("incoming", rel.source_id)
        };
        let other = self.issue_display_or_default(other_id)?;
        Ok(json::text(&json!({
            "kind": rel.kind,
            "direction": direction,
            "issue": other,
        })))
    }

    fn project_key_or_default(&self, project_id: i64) -> Result<String, StoreError> {
        Ok(self.live_project_key(project_id)?.unwrap_or_default())
    }

    fn issue_display_or_default(&self, issue_id: i64) -> Result<String, StoreError> {
        Ok(self.live_issue_display_id(issue_id)?.unwrap_or_default())
    }
}

pub(crate) fn fc(field: &str, before: Option<String>, after: Option<String>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        before,
        after,
    }
}

fn render_claim(claim: &ClaimRow) -> String {
    let holder: serde_json::Value =
        serde_json::from_str(&claim.holder).unwrap_or(serde_json::Value::Null);
    let mut object = serde_json::Map::new();
    object.insert("holder".into(), holder);
    object.insert("branch".into(), json!(claim.branch));
    object.insert("worktree".into(), json!(claim.worktree));
    if let Some(machine) = &claim.machine {
        object.insert("machine".into(), json!(machine));
    }
    object.insert("since".into(), json!(claim.since));
    json::text(&serde_json::Value::Object(object))
}

fn render_links(links: &BTreeSet<ImportedLinkRow>) -> Option<String> {
    if links.is_empty() {
        return None;
    }
    let items: Vec<serde_json::Value> = links
        .iter()
        .map(|l| json!({ "kind": l.kind, "id": l.id }))
        .collect();
    Some(json::text(&serde_json::Value::from(items)))
}

fn render_workflow(moves: &str, statuses: &[super::bundle::WorkflowStatus]) -> String {
    let statuses: Vec<serde_json::Value> = statuses
        .iter()
        .map(|s| json!({ "key": s.key, "name": s.name, "category": s.category }))
        .collect();
    let moves: serde_json::Value = serde_json::from_str(moves).unwrap_or(serde_json::Value::Null);
    json::text(&json!({ "statuses": statuses, "moves": moves }))
}

fn entry_from_row(row: &super::backend::SqlRow) -> Result<HistoryEntry, StoreError> {
    let cells = Cells(row);
    Ok(HistoryEntry {
        seq: cells.int(0),
        project_id: cells.int(1),
        issue_id: cells.int(2),
        project: cells.text(3),
        issue: cells.text(4),
        commit_id: cells.text(5),
        schema_version: cells.int(6),
        at: cells.text(7),
        author: cells.text(8),
        operation: cells.text(9),
        reason: cells.opt_text(10),
        branch: cells.opt_text(11),
        worktree: cells.opt_text(12),
        patch: cells.text(13),
    })
}

fn parse_history_cursor(cursor: &str) -> Result<(i64, i64, i64), StoreError> {
    let mut parts = cursor.splitn(4, ':');
    let (Some("h"), Some(seq), Some(project), Some(issue)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(StoreError::BadCursor);
    };
    let seq: i64 = seq.parse().map_err(|_| StoreError::BadCursor)?;
    let project_id: i64 = project.parse().map_err(|_| StoreError::BadCursor)?;
    let issue_id: i64 = issue.parse().map_err(|_| StoreError::BadCursor)?;
    Ok((seq, project_id, issue_id))
}

fn project_row_field_changes(project: &ProjectRow, created: bool) -> Vec<FieldChange> {
    let entry = |field: &str, value: String| {
        if created {
            fc(field, None, Some(value))
        } else {
            fc(field, Some(value), None)
        }
    };
    let mut fields = vec![
        entry("key", json::string(&project.key)),
        entry("name", json::string(&project.name)),
    ];
    if let Some(repo) = &project.repository {
        fields.push(entry("repository", json::string(repo)));
    }
    if let Some(remote) = &project.remote {
        fields.push(entry("remote", json::string(remote)));
    }
    fields.push(entry(
        "defaultBranch",
        json::string(&project.default_branch),
    ));
    fields.push(entry("extra", project.extra.clone()));
    fields.push(entry(
        "workflow",
        render_workflow(&project.moves, &project.statuses),
    ));
    fields
}
