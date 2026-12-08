use super::delta::{self, ChangedDelta};
use super::engine::{Cells, execute, query, query_one};
use super::error::StoreError;
use super::message::Message;
use super::migrate::schema_version;
use super::view::is_schema_crossing;
use doltlite::{Connection, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Subjects {
    V6 {
        issues: BTreeSet<(i64, i64)>,
        projects: BTreeSet<i64>,
    },
    Legacy {
        issues: BTreeSet<String>,
        projects: BTreeSet<String>,
    },
}

impl Default for Subjects {
    fn default() -> Self {
        Subjects::V6 {
            issues: BTreeSet::new(),
            projects: BTreeSet::new(),
        }
    }
}

impl Subjects {
    pub(crate) fn empty(v6: bool) -> Self {
        if v6 {
            Subjects::V6 {
                issues: BTreeSet::new(),
                projects: BTreeSet::new(),
            }
        } else {
            Subjects::Legacy {
                issues: BTreeSet::new(),
                projects: BTreeSet::new(),
            }
        }
    }

    pub(crate) fn display(
        &self,
        connection: &Connection,
    ) -> Result<(Vec<String>, Vec<String>), StoreError> {
        match self {
            Subjects::V6 { issues, projects } => {
                let view = super::view::View::now(connection);
                let mut issue_ids = Vec::with_capacity(issues.len());
                for &(_, issue_id) in issues {
                    if let Some(id) = view.live_issue_display_id(issue_id)? {
                        issue_ids.push(id);
                    }
                }
                let mut project_keys = Vec::with_capacity(projects.len());
                for &project_id in projects {
                    if let Some(key) = view.live_project_key(project_id)? {
                        project_keys.push(key);
                    }
                }
                Ok((issue_ids, project_keys))
            }
            Subjects::Legacy { issues, projects } => Ok((
                issues.iter().cloned().collect(),
                projects.iter().cloned().collect(),
            )),
        }
    }
}

pub(crate) fn project_of(issue: &str) -> &str {
    issue.rsplit_once('-').map_or(issue, |(project, _)| project)
}

pub(crate) fn subjects(
    connection: &Connection,
    from: &str,
    to: &str,
) -> Result<Subjects, StoreError> {
    if schema_version(connection)? >= 6 {
        v6_subjects(connection, from, to)
    } else {
        legacy_subjects(connection, from, to)
    }
}

fn v6_subjects(connection: &Connection, from: &str, to: &str) -> Result<Subjects, StoreError> {
    let refs = [Value::from(from), Value::from(to)];
    let int_column = |sql: &str| -> Result<Vec<i64>, StoreError> {
        Ok(query(connection, sql, &refs)?
            .iter()
            .flat_map(|row| {
                (0..row.values().len())
                    .filter_map(|index| match row.values()[index] {
                        Value::Integer(value) => Some(value),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect())
    };
    let mut issues: BTreeSet<(i64, i64)> = BTreeSet::new();
    let mut bare_issues: BTreeSet<i64> = BTreeSet::new();
    for row in query(
        connection,
        "SELECT to_id, to_project_id, from_id, from_project_id FROM dolt_diff_issues(?1, ?2)",
        &refs,
    )? {
        let cells = Cells(&row);
        if let (Value::Integer(id), Value::Integer(pid)) = (cells.value(0), cells.value(1)) {
            issues.insert((pid, id));
        }
        if let (Value::Integer(id), Value::Integer(pid)) = (cells.value(2), cells.value(3)) {
            issues.insert((pid, id));
        }
    }
    bare_issues.extend(int_column(
        "SELECT to_issue_id, from_issue_id FROM dolt_diff_labels(?1, ?2)",
    )?);
    bare_issues.extend(int_column(
        "SELECT to_source_id, to_target_id, from_source_id, from_target_id FROM dolt_diff_relations(?1, ?2)",
    )?);
    for table in ["git_landings", "notes"] {
        match int_column(&format!(
            "SELECT to_issue_id, from_issue_id FROM dolt_diff_{table}(?1, ?2)"
        )) {
            Ok(ids) => bare_issues.extend(ids),
            Err(error) if error.is_missing_table(table) => {}
            Err(error) => return Err(error),
        }
    }
    for issue_id in bare_issues {
        if let Some(project_id) = issue_project_id(connection, issue_id, from, to)? {
            issues.insert((project_id, issue_id));
        }
    }
    let mut projects: BTreeSet<i64> = BTreeSet::new();
    projects.extend(int_column(
        "SELECT to_id, from_id FROM dolt_diff_projects(?1, ?2) \
         WHERE diff_type <> 'modified' OR from_key IS NOT to_key OR from_name IS NOT to_name \
         OR from_repository IS NOT to_repository OR from_default_branch IS NOT to_default_branch \
         OR from_moves IS NOT to_moves OR from_extra IS NOT to_extra",
    )?);
    projects.extend(int_column(
        "SELECT to_project_id, from_project_id FROM dolt_diff_statuses(?1, ?2)",
    )?);
    match int_column(
        "SELECT to_project_id, from_project_id FROM dolt_diff_project_old_keys(?1, ?2)",
    ) {
        Ok(ids) => projects.extend(ids),
        Err(error) if error.is_missing_table("project_old_keys") => {}
        Err(error) => return Err(error),
    }
    Ok(Subjects::V6 { issues, projects })
}

fn issue_project_id(
    connection: &Connection,
    issue_id: i64,
    from: &str,
    to: &str,
) -> Result<Option<i64>, StoreError> {
    if let Some(row) = query_one(
        connection,
        "SELECT project_id FROM issues WHERE id = ?",
        &[issue_id.into()],
    )? {
        return Ok(Some(Cells(&row).int(0)));
    }
    for commit in [to, from] {
        if let Ok(Some(row)) = query_one(
            connection,
            &format!("SELECT project_id FROM dolt_at_issues('{commit}') WHERE id = ?"),
            &[issue_id.into()],
        ) {
            return Ok(Some(Cells(&row).int(0)));
        }
    }
    Ok(None)
}

fn legacy_subjects(connection: &Connection, from: &str, to: &str) -> Result<Subjects, StoreError> {
    let refs = [Value::from(from), Value::from(to)];
    let column = |sql: &str| -> Result<Vec<String>, StoreError> {
        Ok(query(connection, sql, &refs)?
            .iter()
            .flat_map(|row| {
                let cells = Cells(row);
                (0..row.values().len())
                    .filter_map(|index| cells.opt_text(index))
                    .collect::<Vec<_>>()
            })
            .collect())
    };
    let mut issues = BTreeSet::new();
    let mut projects = BTreeSet::new();
    issues.extend(column(
        "SELECT to_id, from_id FROM dolt_diff_issues(?1, ?2)",
    )?);
    issues.extend(column(
        "SELECT to_issue, from_issue FROM dolt_diff_labels(?1, ?2)",
    )?);
    issues.extend(column(
        "SELECT to_source, to_target, from_source, from_target FROM dolt_diff_relations(?1, ?2)",
    )?);
    for table in ["git_landings", "notes"] {
        match column(&format!(
            "SELECT to_issue, from_issue FROM dolt_diff_{table}(?1, ?2)"
        )) {
            Ok(ids) => issues.extend(ids),
            Err(error) if error.is_missing_table(table) => {}
            Err(error) => return Err(error),
        }
    }
    projects.extend(column(
        "SELECT to_key, from_key FROM dolt_diff_projects(?1, ?2) \
         WHERE diff_type <> 'modified' OR from_name IS NOT to_name \
         OR from_repository IS NOT to_repository OR from_default_branch IS NOT to_default_branch \
         OR from_moves IS NOT to_moves OR from_extra IS NOT to_extra",
    )?);
    projects.extend(column(
        "SELECT to_project, from_project FROM dolt_diff_statuses(?1, ?2)",
    )?);
    Ok(Subjects::Legacy { issues, projects })
}

pub(crate) fn record(
    connection: &Connection,
    parent: &str,
    hash: &str,
    message: &str,
    at: &str,
    subjects: &Subjects,
) -> Result<i64, StoreError> {
    execute(
        connection,
        "INSERT INTO commit_index (hash, parent, at, message) VALUES (?, ?, ?, ?)",
        &[hash.into(), parent.into(), at.into(), message.into()],
    )?;
    let seq = connection.last_insert_rowid();
    match subjects {
        Subjects::V6 { issues, projects } => {
            for &(project_id, issue_id) in issues {
                execute(
                    connection,
                    "INSERT INTO commit_subjects (seq, project_id, issue_id) VALUES (?, ?, ?)",
                    &[seq.into(), project_id.into(), issue_id.into()],
                )?;
            }
            for &project_id in projects {
                execute(
                    connection,
                    "INSERT INTO commit_subjects (seq, project_id, issue_id) VALUES (?, ?, 0)",
                    &[seq.into(), project_id.into()],
                )?;
            }
        }
        Subjects::Legacy { issues, projects } => {
            for issue in issues {
                execute(
                    connection,
                    "INSERT INTO commit_subjects (seq, project, issue) VALUES (?, ?, ?)",
                    &[seq.into(), project_of(issue).into(), issue.as_str().into()],
                )?;
            }
            for project in projects {
                execute(
                    connection,
                    "INSERT INTO commit_subjects (seq, project, issue) VALUES (?, ?, '')",
                    &[seq.into(), project.as_str().into()],
                )?;
            }
        }
    }
    Ok(seq)
}

pub(crate) struct RecordedCommit {
    pub(crate) seq: i64,
    pub(crate) subjects: Subjects,
    pub(crate) delta: Option<Arc<ChangedDelta>>,
}

pub(crate) struct CommitMeta<'a> {
    pub(crate) parent: &'a str,
    pub(crate) hash: &'a str,
    pub(crate) message: &'a str,
    pub(crate) at: &'a str,
    pub(crate) operation: &'a str,
    pub(crate) reason: Option<&'a str>,
}

pub(crate) fn record_commit(
    connection: &Connection,
    first: bool,
    meta: &CommitMeta<'_>,
) -> Result<RecordedCommit, StoreError> {
    let version = schema_version(connection)?;
    let v6 = version >= 6;
    let v7 = version >= 7;
    let schema_crossing = is_schema_crossing(meta.operation, meta.reason);
    let subjects = if first || schema_crossing {
        Subjects::empty(v6)
    } else {
        subjects(connection, meta.parent, meta.hash)?
    };
    let seq = record(
        connection,
        meta.parent,
        meta.hash,
        meta.message,
        meta.at,
        &subjects,
    )?;
    let delta = if v7 && !first && !schema_crossing && meta.operation != "store.migrate" {
        let computed = delta::compute(
            connection,
            meta.parent,
            meta.hash,
            &subjects,
            meta.operation,
        )?;
        delta::record(connection, seq, &computed)?;
        Some(Arc::new(computed))
    } else {
        None
    };
    Ok(RecordedCommit {
        seq,
        subjects,
        delta,
    })
}

pub(crate) fn head(connection: &Connection) -> Result<String, StoreError> {
    let row = query_one(connection, "SELECT dolt_hashof('HEAD')", &[])?
        .ok_or_else(|| StoreError::Engine("the database has no HEAD".into()))?;
    Ok(Cells(&row).text(0))
}

pub(crate) fn last_at(connection: &Connection) -> Result<Option<String>, StoreError> {
    Ok(query_one(
        connection,
        "SELECT at FROM commit_index ORDER BY seq DESC LIMIT 1",
        &[],
    )?
    .and_then(|row| Cells(&row).opt_text(0)))
}

pub(crate) struct Recorded {
    pub(crate) seq: i64,
    pub(crate) hash: String,
    pub(crate) message: String,
    pub(crate) subjects: Subjects,
    pub(crate) delta: Option<Arc<ChangedDelta>>,
}

pub(crate) fn catch_up(connection: &Connection) -> Result<Vec<Recorded>, StoreError> {
    let last = query_one(
        connection,
        "SELECT hash FROM commit_index ORDER BY seq DESC LIMIT 1",
        &[],
    )?
    .map(|row| Cells(&row).text(0));
    if last.as_deref() == Some(head(connection)?.as_str()) {
        return Ok(Vec::new());
    }
    let mut missing = Vec::new();
    for row in query(connection, "SELECT commit_hash, message FROM dolt_log", &[])? {
        let cells = Cells(&row);
        let hash = cells.text(0);
        let message = cells.text(1);
        if Some(&hash) == last.as_ref() || !Message::is_ours(&message) {
            break;
        }
        missing.push((hash, message));
    }
    connection.execute_batch("BEGIN IMMEDIATE")?;
    let outcome = (|| {
        let mut recorded = Vec::new();
        let mut first = last.is_none();
        for (hash, message) in missing.iter().rev() {
            let parent = query_one(
                connection,
                "SELECT parent_hash FROM dolt_commit_ancestors WHERE commit_hash = ? AND parent_index = 0",
                &[hash.as_str().into()],
            )?
            .map(|row| Cells(&row).text(0))
            .unwrap_or_default();
            let decoded = Message::decode(message)?;
            let outcome = record_commit(
                connection,
                first,
                &CommitMeta {
                    parent: &parent,
                    hash,
                    message,
                    at: &decoded.at,
                    operation: &decoded.operation,
                    reason: decoded.reason.as_deref(),
                },
            )?;
            first = false;
            recorded.push(Recorded {
                seq: outcome.seq,
                hash: hash.clone(),
                message: message.clone(),
                subjects: outcome.subjects,
                delta: outcome.delta,
            });
        }
        Ok(recorded)
    })();
    match outcome {
        Ok(recorded) => {
            connection.execute_batch("COMMIT")?;
            Ok(recorded)
        }
        Err(error) => {
            let _ = connection.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}
