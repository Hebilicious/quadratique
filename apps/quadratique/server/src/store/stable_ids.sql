CREATE TABLE projects_v6 (
  id             INTEGER PRIMARY KEY,
  key            TEXT NOT NULL UNIQUE,
  name           TEXT NOT NULL,
  repository     TEXT UNIQUE,
  default_branch TEXT NOT NULL,
  moves          TEXT NOT NULL,
  extra          TEXT NOT NULL DEFAULT '{}',
  next_number    INTEGER NOT NULL DEFAULT 1
);

INSERT INTO projects_v6 (id, key, name, repository, default_branch, moves, extra, next_number)
  SELECT ROW_NUMBER() OVER (ORDER BY key), key, name, repository, default_branch, moves, extra, next_number
  FROM projects;

CREATE TABLE IF NOT EXISTS project_old_keys (
  key        TEXT PRIMARY KEY,
  project_id INTEGER NOT NULL
);

CREATE TABLE statuses_v6 (
  project_id INTEGER NOT NULL,
  key        TEXT NOT NULL,
  name       TEXT NOT NULL,
  category   TEXT NOT NULL CHECK (category IN ('backlog', 'unstarted', 'started', 'completed', 'canceled')),
  position   INTEGER NOT NULL,
  PRIMARY KEY (project_id, key)
);

INSERT INTO statuses_v6 (project_id, key, name, category, position)
  SELECT p.id, s.key, s.name, s.category, s.position
  FROM statuses s
  JOIN projects_v6 p ON p.key = s.project;

CREATE TEMP TABLE _issue_id_map (
  old_id     TEXT PRIMARY KEY,
  new_id     INTEGER NOT NULL,
  project_id INTEGER NOT NULL
);

INSERT INTO _issue_id_map (old_id, new_id, project_id)
  SELECT i.id, ROW_NUMBER() OVER (ORDER BY i.project, i.number), p.id
  FROM issues i
  JOIN projects_v6 p ON p.key = i.project;

CREATE TABLE issues_v6 (
  id             INTEGER PRIMARY KEY,
  project_id     INTEGER NOT NULL,
  number         INTEGER NOT NULL,
  title          TEXT NOT NULL,
  status         TEXT NOT NULL,
  priority       INTEGER NOT NULL DEFAULT 0,
  assignee       TEXT,
  parent_id      INTEGER,
  milestone      TEXT,
  sort_order     REAL NOT NULL,
  due            TEXT,
  description    TEXT,
  acceptance     TEXT,
  evidence       TEXT,
  claim_holder   TEXT,
  claim_key      TEXT,
  claim_branch   TEXT,
  claim_worktree TEXT,
  claim_since    TEXT,
  revision       INTEGER NOT NULL DEFAULT 1,
  client_key     TEXT UNIQUE,
  client_request TEXT,
  created_by     TEXT NOT NULL,
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL,
  UNIQUE (project_id, number)
);

INSERT INTO issues_v6 (
  id, project_id, number, title, status, priority, assignee, parent_id, milestone,
  sort_order, due, description, acceptance, evidence, claim_holder, claim_key,
  claim_branch, claim_worktree, claim_since, revision, client_key, client_request,
  created_by, created_at, updated_at
)
  SELECT
    m.new_id, m.project_id, i.number, i.title, i.status, i.priority, i.assignee, pm.new_id, i.milestone,
    i.sort_order, i.due, i.description, i.acceptance, i.evidence, i.claim_holder, i.claim_key,
    i.claim_branch, i.claim_worktree, i.claim_since, i.revision, i.client_key, i.client_request,
    i.created_by, i.created_at, i.updated_at
  FROM issues i
  JOIN _issue_id_map m ON m.old_id = i.id
  LEFT JOIN _issue_id_map pm ON pm.old_id = i.parent;

CREATE TABLE notes_v6 (
  issue_id INTEGER NOT NULL,
  number   INTEGER NOT NULL,
  text     TEXT NOT NULL,
  author   TEXT NOT NULL,
  at       TEXT NOT NULL,
  PRIMARY KEY (issue_id, number)
);

INSERT INTO notes_v6 (issue_id, number, text, author, at)
  SELECT m.new_id, n.number, n.text, n.author, n.at
  FROM notes n
  JOIN _issue_id_map m ON m.old_id = n.issue;

CREATE TABLE labels_v6 (
  issue_id INTEGER NOT NULL,
  label    TEXT NOT NULL,
  PRIMARY KEY (issue_id, label)
);

INSERT INTO labels_v6 (issue_id, label)
  SELECT m.new_id, l.label
  FROM labels l
  JOIN _issue_id_map m ON m.old_id = l.issue;

CREATE TABLE relations_v6 (
  source_id INTEGER NOT NULL,
  kind      TEXT NOT NULL CHECK (kind IN ('blocks', 'related', 'duplicate', 'discovered-from', 'stacked-on')),
  target_id INTEGER NOT NULL,
  PRIMARY KEY (source_id, kind, target_id)
);

INSERT INTO relations_v6 (source_id, kind, target_id)
  SELECT ms.new_id, r.kind, mt.new_id
  FROM relations r
  JOIN _issue_id_map ms ON ms.old_id = r.source
  JOIN _issue_id_map mt ON mt.old_id = r.target;

CREATE TABLE sources_v6 (
  issue_id          INTEGER PRIMARY KEY,
  project_id        INTEGER NOT NULL,
  name              TEXT NOT NULL,
  key               TEXT NOT NULL,
  finished_evidence TEXT,
  UNIQUE (project_id, name, key)
);

INSERT INTO sources_v6 (issue_id, project_id, name, key, finished_evidence)
  SELECT m.new_id, m.project_id, s.name, s.key, s.finished_evidence
  FROM sources s
  JOIN _issue_id_map m ON m.old_id = s.issue;

CREATE TABLE imported_links_v6 (
  issue_id INTEGER NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  PRIMARY KEY (issue_id, kind, id)
);

INSERT INTO imported_links_v6 (issue_id, kind, id)
  SELECT m.new_id, l.kind, l.id
  FROM imported_links l
  JOIN _issue_id_map m ON m.old_id = l.issue;

CREATE TABLE imported_relations_v6 (
  source_id INTEGER NOT NULL,
  kind      TEXT NOT NULL CHECK (kind IN ('blocks', 'related', 'duplicate')),
  target_id INTEGER NOT NULL,
  PRIMARY KEY (source_id, kind, target_id)
);

INSERT INTO imported_relations_v6 (source_id, kind, target_id)
  SELECT ms.new_id, r.kind, mt.new_id
  FROM imported_relations r
  JOIN _issue_id_map ms ON ms.old_id = r.source
  JOIN _issue_id_map mt ON mt.old_id = r.target;

CREATE TABLE git_landings_v6 (
  issue_id   INTEGER NOT NULL,
  git_commit TEXT NOT NULL,
  project_id INTEGER NOT NULL,
  branch     TEXT,
  landed_in  TEXT NOT NULL,
  PRIMARY KEY (issue_id, git_commit)
);

INSERT INTO git_landings_v6 (issue_id, git_commit, project_id, branch, landed_in)
  SELECT m.new_id, g.git_commit, m.project_id, g.branch, g.landed_in
  FROM git_landings g
  JOIN _issue_id_map m ON m.old_id = g.issue;

CREATE TABLE held_merges_v6 (
  issue_id INTEGER PRIMARY KEY
);

INSERT INTO held_merges_v6 (issue_id)
  SELECT m.new_id
  FROM held_merges h
  JOIN _issue_id_map m ON m.old_id = h.issue;

CREATE TABLE saved_views_v6 (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  project_id  INTEGER,
  project_key TEXT,
  filter      TEXT NOT NULL,
  position    INTEGER NOT NULL
);

INSERT INTO saved_views_v6 (id, name, project_id, project_key, filter, position)
  SELECT sv.id, sv.name, p.id, CASE WHEN p.id IS NULL THEN sv.project ELSE NULL END, sv.filter, sv.position
  FROM saved_views sv
  LEFT JOIN projects_v6 p ON p.key = sv.project;

CREATE TABLE git_watch_v6 (
  project_id     INTEGER PRIMARY KEY,
  repository     TEXT NOT NULL,
  default_branch TEXT NOT NULL,
  tip            TEXT NOT NULL
);

INSERT INTO git_watch_v6 (project_id, repository, default_branch, tip)
  SELECT p.id, g.repository, g.default_branch, g.tip
  FROM git_watch g
  JOIN projects_v6 p ON p.key = g.project;

CREATE TABLE git_upstream_v6 (
  project_id INTEGER PRIMARY KEY,
  tip        TEXT NOT NULL
);

INSERT INTO git_upstream_v6 (project_id, tip)
  SELECT p.id, g.tip
  FROM git_upstream g
  JOIN projects_v6 p ON p.key = g.project;

CREATE TABLE git_work_v6 (
  project_id INTEGER NOT NULL,
  branch     TEXT NOT NULL,
  tip        TEXT NOT NULL,
  PRIMARY KEY (project_id, branch)
);

INSERT INTO git_work_v6 (project_id, branch, tip)
  SELECT p.id, g.branch, g.tip
  FROM git_work g
  JOIN projects_v6 p ON p.key = g.project;

CREATE TABLE claim_starts_v6 (
  issue_id   INTEGER PRIMARY KEY,
  claim_key  TEXT NOT NULL,
  since      TEXT NOT NULL,
  repository TEXT NOT NULL,
  tip        TEXT NOT NULL
);

INSERT INTO claim_starts_v6 (issue_id, claim_key, since, repository, tip)
  SELECT m.new_id, c.claim_key, c.since, c.repository, c.tip
  FROM claim_starts c
  JOIN _issue_id_map m ON m.old_id = c.issue;

CREATE TABLE commit_subjects_v6 (
  seq        INTEGER NOT NULL,
  project_id INTEGER NOT NULL,
  issue_id   INTEGER NOT NULL,
  PRIMARY KEY (seq, project_id, issue_id)
);

INSERT OR IGNORE INTO commit_subjects_v6 (seq, project_id, issue_id)
  SELECT s.seq, m.project_id, m.new_id
  FROM commit_subjects s
  JOIN _issue_id_map m ON m.old_id = s.issue
  WHERE s.issue <> '';

INSERT OR IGNORE INTO commit_subjects_v6 (seq, project_id, issue_id)
  SELECT s.seq, p.id, 0
  FROM commit_subjects s
  JOIN projects_v6 p ON p.key = s.project
  WHERE s.issue = '';

DROP TABLE temp._issue_id_map;

DROP TABLE commit_subjects;
DROP TABLE claim_starts;
DROP TABLE git_work;
DROP TABLE git_upstream;
DROP TABLE git_watch;
DROP TABLE saved_views;
DROP TABLE held_merges;
DROP TABLE git_landings;
DROP TABLE imported_relations;
DROP TABLE imported_links;
DROP TABLE sources;
DROP TABLE relations;
DROP TABLE labels;
DROP TABLE notes;
DROP TABLE issues;
DROP TABLE statuses;
DROP TABLE projects;

ALTER TABLE projects_v6 RENAME TO projects;
ALTER TABLE statuses_v6 RENAME TO statuses;
ALTER TABLE issues_v6 RENAME TO issues;
ALTER TABLE notes_v6 RENAME TO notes;
ALTER TABLE labels_v6 RENAME TO labels;
ALTER TABLE relations_v6 RENAME TO relations;
ALTER TABLE sources_v6 RENAME TO sources;
ALTER TABLE imported_links_v6 RENAME TO imported_links;
ALTER TABLE imported_relations_v6 RENAME TO imported_relations;
ALTER TABLE git_landings_v6 RENAME TO git_landings;
ALTER TABLE held_merges_v6 RENAME TO held_merges;
ALTER TABLE saved_views_v6 RENAME TO saved_views;
ALTER TABLE git_watch_v6 RENAME TO git_watch;
ALTER TABLE git_upstream_v6 RENAME TO git_upstream;
ALTER TABLE git_work_v6 RENAME TO git_work;
ALTER TABLE claim_starts_v6 RENAME TO claim_starts;
ALTER TABLE commit_subjects_v6 RENAME TO commit_subjects;

CREATE INDEX IF NOT EXISTS issues_by_order ON issues (sort_order, project_id, number);
CREATE INDEX IF NOT EXISTS issues_by_parent ON issues (parent_id);
CREATE INDEX IF NOT EXISTS labels_by_label ON labels (label);
CREATE INDEX IF NOT EXISTS relations_by_target ON relations (target_id);
CREATE INDEX IF NOT EXISTS commit_subjects_by_issue ON commit_subjects (issue_id, seq);
CREATE INDEX IF NOT EXISTS commit_subjects_by_project ON commit_subjects (project_id, seq);

INSERT OR IGNORE INTO dolt_ignore (pattern, ignored) VALUES ('commit_index', 1), ('commit_subjects', 1),
  ('git_watch', 1), ('git_upstream', 1), ('git_work', 1), ('claim_starts', 1);
