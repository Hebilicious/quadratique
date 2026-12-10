use super::backend::{Cells, SqlRow, text_param};
use super::error::StoreError;
use super::tx::Tx;
use super::view::View;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWatch {
    pub repository: String,
    pub default_branch: String,
    pub tip: String,
    pub upstream: Option<String>,
    pub work: Vec<GitWork>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWork {
    pub branch: String,
    pub tip: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedWork {
    pub issue: String,
    pub branch: String,
    pub since: String,
    pub tip_at_start: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimStart {
    pub issue: String,
    pub claim_key: String,
    pub since: String,
    pub repository: String,
    pub tip: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitLanding {
    pub issue: String,
    pub git_commit: String,
    pub project: String,
    pub branch: Option<String>,
    pub landed_in: String,
}

impl View<'_> {
    pub fn git_watch(&self, project: &str) -> Result<Option<GitWatch>, StoreError> {
        let Some(project_id) = self.resolve_project_id(project)? else {
            return Ok(None);
        };
        let Some(row) = self.row(
            "SELECT repository, default_branch, tip FROM git_watch WHERE project_id = ?",
            &[project_id.into()],
        )?
        else {
            return Ok(None);
        };
        let cells = Cells(&row);
        let upstream = self
            .row(
                "SELECT tip FROM git_upstream WHERE project_id = ?",
                &[project_id.into()],
            )?
            .map(|row| Cells(&row).text(0));
        let work = self
            .rows(
                "SELECT branch, tip FROM git_work WHERE project_id = ? ORDER BY branch",
                &[project_id.into()],
            )?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                GitWork {
                    branch: cells.text(0),
                    tip: cells.text(1),
                }
            })
            .collect();
        Ok(Some(GitWatch {
            repository: cells.text(0),
            default_branch: cells.text(1),
            tip: cells.text(2),
            upstream,
            work,
        }))
    }

    pub fn git_landed(&self, issue: &str, git_commit: &str) -> Result<bool, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(issue)? else {
            return Ok(false);
        };
        if let Some(details) = self.issue_details(issue_id)? {
            return Ok(details
                .git_landings
                .iter()
                .any(|l| l.git_commit == git_commit));
        }
        Ok(self
            .row(
                "SELECT 1 FROM git_landings WHERE issue_id = ? AND git_commit = ?",
                &[issue_id.into(), git_commit.into()],
            )?
            .is_some())
    }

    pub fn git_landings(&self, project: &str) -> Result<Vec<GitLanding>, StoreError> {
        let Some(project_id) = self.resolve_project_id(project)? else {
            return Ok(Vec::new());
        };
        self.landings_from_rows(&self.rows(
            "SELECT p.key || '-' || i.number, g.git_commit, p.key, g.branch, g.landed_in \
             FROM git_landings g \
             JOIN issues i ON i.id = g.issue_id \
             JOIN projects p ON p.id = g.project_id \
             WHERE g.project_id = ? ORDER BY p.key, i.number, g.git_commit",
            &[project_id.into()],
        )?)
    }

    /// The commits that landed `issue`, in this view.
    pub fn landings_of(&self, issue: &str) -> Result<Vec<GitLanding>, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(issue)? else {
            return Ok(Vec::new());
        };
        if let Some(snapshot) = self.historical_snapshot() {
            let details = self.issue_details(issue_id)?.unwrap_or_default();
            let Some(slim) = snapshot.issues.get(&issue_id) else {
                return Ok(Vec::new());
            };
            let Some(proj) = snapshot.projects.get(&slim.project_id) else {
                return Ok(Vec::new());
            };
            let issue_display = format!("{}-{}", proj.key, slim.number);
            let mut out = Vec::with_capacity(details.git_landings.len());
            for row in details.git_landings {
                let landed_project = snapshot
                    .projects
                    .get(&row.project_id)
                    .map(|p| p.key.clone())
                    .or_else(|| self.live_project_key(row.project_id).ok().flatten())
                    .unwrap_or_else(|| proj.key.clone());
                out.push(GitLanding {
                    issue: issue_display.clone(),
                    git_commit: row.git_commit,
                    project: landed_project,
                    branch: row.branch,
                    landed_in: row.landed_in,
                });
            }
            return Ok(out);
        }
        self.landings_from_rows(&self.rows(
            "SELECT p.key || '-' || i.number, g.git_commit, p.key, g.branch, g.landed_in \
             FROM git_landings g \
             JOIN issues i ON i.id = g.issue_id \
             JOIN projects p ON p.id = g.project_id \
             WHERE g.issue_id = ? ORDER BY g.git_commit",
            &[issue_id.into()],
        )?)
    }

    fn landings_from_rows(&self, rows: &[SqlRow]) -> Result<Vec<GitLanding>, StoreError> {
        Ok(rows
            .iter()
            .map(|row| {
                let cells = Cells(row);
                GitLanding {
                    issue: cells.text(0),
                    git_commit: cells.text(1),
                    project: cells.text(2),
                    branch: cells.opt_text(3),
                    landed_in: cells.text(4),
                }
            })
            .collect())
    }

    pub fn claimed_work(
        &self,
        project: &str,
        repository: &str,
    ) -> Result<Vec<ClaimedWork>, StoreError> {
        let Some(project_id) = self.resolve_project_id(project)? else {
            return Ok(Vec::new());
        };
        Ok(self
            .rows(
                "SELECT p.key || '-' || i.number, i.claim_branch, i.claim_since, c.tip \
                 FROM issues i \
                 JOIN projects p ON p.id = i.project_id \
                 JOIN claim_starts c ON c.issue_id = i.id AND c.claim_key = i.claim_key \
                 AND c.since = i.claim_since \
                 WHERE i.project_id = ? AND c.repository = ? ORDER BY i.number",
                &[project_id.into(), repository.into()],
            )?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                ClaimedWork {
                    issue: cells.text(0),
                    branch: cells.text(1),
                    since: cells.text(2),
                    tip_at_start: cells.text(3),
                }
            })
            .collect())
    }

    pub fn held_merges(&self) -> Result<Vec<String>, StoreError> {
        if let Some(snapshot) = self.historical_snapshot() {
            let mut items: Vec<(&str, i64, String)> = snapshot
                .held_merges
                .iter()
                .filter_map(|id| {
                    let slim = snapshot.issues.get(id)?;
                    let proj = snapshot.projects.get(&slim.project_id)?;
                    Some((
                        proj.key.as_str(),
                        slim.number,
                        format!("{}-{}", proj.key, slim.number),
                    ))
                })
                .collect();
            items.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
            return Ok(items.into_iter().map(|(_, _, id)| id).collect());
        }
        Ok(self
            .rows(
                "SELECT p.key || '-' || i.number FROM held_merges h \
                 JOIN issues i ON i.id = h.issue_id \
                 JOIN projects p ON p.id = i.project_id \
                 ORDER BY p.key, i.number",
                &[],
            )?
            .iter()
            .map(|row| Cells(row).text(0))
            .collect())
    }
}

impl Tx<'_> {
    pub fn save_git_watch(&mut self, project: &str, watch: &GitWatch) -> Result<(), StoreError> {
        let project_id = self.require_project_id(project)?;
        self.execute(
            "DELETE FROM git_work WHERE project_id = ?",
            &[project_id.into()],
        )?;
        self.execute(
            "DELETE FROM git_upstream WHERE project_id = ?",
            &[project_id.into()],
        )?;
        if let Some(upstream) = &watch.upstream {
            self.execute(
                "INSERT INTO git_upstream (project_id, tip) VALUES (?, ?)",
                &[project_id.into(), upstream.as_str().into()],
            )?;
        }
        self.execute(
            "INSERT INTO git_watch (project_id, repository, default_branch, tip) VALUES (?, ?, ?, ?) \
             ON CONFLICT (project_id) DO UPDATE SET repository = excluded.repository, \
             default_branch = excluded.default_branch, tip = excluded.tip",
            &[
                project_id.into(),
                watch.repository.as_str().into(),
                watch.default_branch.as_str().into(),
                watch.tip.as_str().into(),
            ],
        )?;
        for work in &watch.work {
            self.execute(
                "INSERT INTO git_work (project_id, branch, tip) VALUES (?, ?, ?)",
                &[
                    project_id.into(),
                    work.branch.as_str().into(),
                    work.tip.as_str().into(),
                ],
            )?;
        }
        Ok(())
    }

    pub fn record_claim_start(&mut self, start: &ClaimStart) -> Result<bool, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(&start.issue)? else {
            return Ok(false);
        };
        Ok(self.execute(
            "INSERT OR REPLACE INTO claim_starts (issue_id, claim_key, since, repository, tip) \
             SELECT id, claim_key, claim_since, ?, ? FROM issues \
             WHERE id = ? AND claim_key = ? AND claim_since = ?",
            &[
                start.repository.as_str().into(),
                start.tip.as_str().into(),
                issue_id.into(),
                start.claim_key.as_str().into(),
                start.since.as_str().into(),
            ],
        )? == 1)
    }

    pub fn record_git_landing(&mut self, landing: &GitLanding) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(&landing.issue)?;
        let project_id = self.require_project_id(&landing.project)?;
        self.track_landing(issue_id, &landing.git_commit)?;
        self.track_issue(issue_id)?;
        let inserted = self.execute(
            "INSERT OR IGNORE INTO git_landings (issue_id, git_commit, project_id, branch, landed_in) \
             VALUES (?, ?, ?, ?, ?)",
            &[
                issue_id.into(),
                landing.git_commit.as_str().into(),
                project_id.into(),
                text_param(landing.branch.as_deref()),
                landing.landed_in.as_str().into(),
            ],
        )? == 1;
        if inserted {
            self.execute(
                "UPDATE issues SET last_landing_seq = ? WHERE id = ?",
                &[self.next_seq().into(), issue_id.into()],
            )?;
        }
        Ok(inserted)
    }

    pub fn hold_merge(&mut self, issue: &str) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(issue)?;
        self.track_held_merge(issue_id)?;
        Ok(self.execute(
            "INSERT OR IGNORE INTO held_merges (issue_id) VALUES (?)",
            &[issue_id.into()],
        )? == 1)
    }

    pub fn end_held_merge(&mut self, issue: &str) -> Result<bool, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(issue)? else {
            return Ok(false);
        };
        self.track_held_merge(issue_id)?;
        Ok(self.execute(
            "DELETE FROM held_merges WHERE issue_id = ?",
            &[issue_id.into()],
        )? == 1)
    }
}
