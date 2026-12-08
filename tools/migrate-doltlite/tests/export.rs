use std::fs::{self, File};
use std::io::BufReader;
use std::process::Command;

use doltlite::{Connection, Value};
use quadratique_migrate_doltlite::{
    BUNDLE_FORMAT, BUNDLE_VERSION, Bundle, ExportError, FullState, IssuePatch, ProjectPatch,
    TARGET_SCHEMA_VERSION, export_store,
};
use serde_json::json;

const ACTOR_HUMAN: &str = r#"{"harness":"quadratique","kind":"human","name":"heb"}"#;
const ACTOR_AGENT: &str =
    r#"{"harness":"codex","kind":"agent","name":"codex@m9","role":"builder"}"#;
const ACTOR_STORE: &str = r#"{"harness":"quadratique","kind":"agent","name":"quadratique"}"#;

const V1_SCHEMA: &str = "
CREATE TABLE projects (
  key            TEXT PRIMARY KEY,
  name           TEXT NOT NULL,
  repository     TEXT UNIQUE,
  default_branch TEXT NOT NULL,
  moves          TEXT NOT NULL,
  extra          TEXT NOT NULL DEFAULT '{}',
  next_number    INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE statuses (
  project  TEXT NOT NULL,
  key      TEXT NOT NULL,
  name     TEXT NOT NULL,
  category TEXT NOT NULL CHECK (category IN ('backlog', 'unstarted', 'started', 'completed', 'canceled')),
  position INTEGER NOT NULL,
  PRIMARY KEY (project, key)
);
CREATE TABLE issues (
  id             TEXT PRIMARY KEY,
  project        TEXT NOT NULL,
  number         INTEGER NOT NULL,
  title          TEXT NOT NULL,
  status         TEXT NOT NULL,
  priority       INTEGER NOT NULL DEFAULT 0,
  assignee       TEXT,
  parent         TEXT,
  milestone      TEXT,
  sort_order     REAL NOT NULL,
  due            TEXT,
  description    TEXT,
  acceptance     TEXT,
  notes          TEXT,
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
  UNIQUE (project, number)
);
CREATE TABLE notes (
  issue  TEXT NOT NULL,
  number INTEGER NOT NULL,
  text   TEXT NOT NULL,
  author TEXT NOT NULL,
  at     TEXT NOT NULL,
  PRIMARY KEY (issue, number)
);
CREATE TABLE labels (
  issue TEXT NOT NULL,
  label TEXT NOT NULL,
  PRIMARY KEY (issue, label)
);
CREATE TABLE relations (
  source TEXT NOT NULL,
  kind   TEXT NOT NULL CHECK (kind IN ('blocks', 'related', 'duplicate', 'discovered-from', 'stacked-on')),
  target TEXT NOT NULL,
  PRIMARY KEY (source, kind, target)
);
CREATE TABLE sources (
  issue             TEXT PRIMARY KEY,
  project           TEXT NOT NULL,
  tool              TEXT NOT NULL,
  key               TEXT NOT NULL,
  decision          INTEGER NOT NULL DEFAULT 0,
  finished_evidence TEXT,
  UNIQUE (project, tool, key)
);
CREATE TABLE finding_links (
  issue TEXT NOT NULL,
  kind  TEXT NOT NULL,
  id    TEXT NOT NULL,
  PRIMARY KEY (issue, kind, id)
);
CREATE TABLE finding_blocks (
  source TEXT NOT NULL,
  target TEXT NOT NULL,
  PRIMARY KEY (source, target)
);
CREATE TABLE git_landings (
  issue      TEXT NOT NULL,
  git_commit TEXT NOT NULL,
  project    TEXT NOT NULL,
  branch     TEXT,
  landed_in  TEXT NOT NULL,
  PRIMARY KEY (issue, git_commit)
);
CREATE TABLE held_merges (
  issue TEXT PRIMARY KEY
);
";

const V2_SAVED_VIEWS: &str = "
CREATE TABLE saved_views (
  id       TEXT PRIMARY KEY,
  name     TEXT NOT NULL,
  project  TEXT,
  filter   TEXT NOT NULL,
  position INTEGER NOT NULL
);
CREATE TABLE saved_view_state (
  next_id  INTEGER NOT NULL,
  revision INTEGER NOT NULL
);
INSERT INTO saved_view_state (next_id, revision) VALUES (1, 0);
CREATE TABLE saved_view_imports (
  source TEXT NOT NULL,
  old    TEXT NOT NULL,
  view   TEXT NOT NULL,
  PRIMARY KEY (source, old)
);
";

const V3_DROP_SAVED_VIEW_IMPORTS: &str = "DROP TABLE saved_view_imports";

const V4_IMPORTED_ISSUES: &str = "
ALTER TABLE sources RENAME COLUMN tool TO name;
ALTER TABLE sources DROP COLUMN decision;
ALTER TABLE finding_links RENAME TO imported_links;
CREATE TABLE imported_relations (
  source TEXT NOT NULL,
  kind   TEXT NOT NULL CHECK (kind IN ('blocks', 'related', 'duplicate')),
  target TEXT NOT NULL,
  PRIMARY KEY (source, kind, target)
);
INSERT INTO imported_relations (source, kind, target) SELECT source, 'blocks', target FROM finding_blocks;
DROP TABLE finding_blocks;
";

const V5_CHECKS_MOVE: &str = r#"
UPDATE projects
SET moves = '{"checks":"done",' || substr(moves, 2)
WHERE json_extract(moves, '$.checks') IS NULL
  AND EXISTS (
    SELECT 1
    FROM statuses AS done, statuses AS merge
    WHERE done.project = projects.key
      AND merge.project = projects.key
      AND done.key = 'done'
      AND done.category <> 'canceled'
      AND merge.key = json_extract(projects.moves, '$.merge')
      AND done.position > merge.position
  );
"#;

const V6_STABLE_IDS: &str = "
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
CREATE TABLE project_old_keys (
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
  FROM statuses s JOIN projects_v6 p ON p.key = s.project;
CREATE TEMP TABLE _issue_id_map (
  old_id     TEXT PRIMARY KEY,
  new_id     INTEGER NOT NULL,
  project_id INTEGER NOT NULL
);
INSERT INTO _issue_id_map (old_id, new_id, project_id)
  SELECT i.id, ROW_NUMBER() OVER (ORDER BY i.project, i.number), p.id
  FROM issues i JOIN projects_v6 p ON p.key = i.project;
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
  FROM notes n JOIN _issue_id_map m ON m.old_id = n.issue;
CREATE TABLE labels_v6 (
  issue_id INTEGER NOT NULL,
  label    TEXT NOT NULL,
  PRIMARY KEY (issue_id, label)
);
INSERT INTO labels_v6 (issue_id, label)
  SELECT m.new_id, l.label
  FROM labels l JOIN _issue_id_map m ON m.old_id = l.issue;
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
  FROM sources s JOIN _issue_id_map m ON m.old_id = s.issue;
CREATE TABLE imported_links_v6 (
  issue_id INTEGER NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  PRIMARY KEY (issue_id, kind, id)
);
INSERT INTO imported_links_v6 (issue_id, kind, id)
  SELECT m.new_id, l.kind, l.id
  FROM imported_links l JOIN _issue_id_map m ON m.old_id = l.issue;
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
  FROM git_landings g JOIN _issue_id_map m ON m.old_id = g.issue;
CREATE TABLE held_merges_v6 (
  issue_id INTEGER PRIMARY KEY
);
INSERT INTO held_merges_v6 (issue_id)
  SELECT m.new_id FROM held_merges h JOIN _issue_id_map m ON m.old_id = h.issue;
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
  FROM saved_views sv LEFT JOIN projects_v6 p ON p.key = sv.project;
DROP TABLE temp._issue_id_map;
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
";

const V7_HOT_COLUMNS: &str = "
ALTER TABLE issues ADD COLUMN last_claim_branch TEXT;
ALTER TABLE issues ADD COLUMN last_claim_seq INTEGER;
ALTER TABLE issues ADD COLUMN last_landing_seq INTEGER;
ALTER TABLE projects ADD COLUMN bound_since INTEGER;
";

struct FixtureDb {
    conn: Connection,
    next_ms: u64,
}

impl FixtureDb {
    fn open(path: &std::path::Path) -> Self {
        Self {
            conn: Connection::open(path).expect("open fixture db"),
            next_ms: 1,
        }
    }

    fn exec(&self, sql: &str) {
        self.conn.execute_batch(sql).expect("execute SQL batch");
    }

    fn commit(&mut self, operation: &str, actor: &str, reason: Option<&str>) -> String {
        let secs = self.next_ms;
        self.next_ms += 1;
        let at = format!("2026-12-08T12:00:{secs:02}.000Z");
        let actor_val: serde_json::Value = serde_json::from_str(actor).unwrap();
        let body = json!({
            "operation": operation,
            "actor": actor_val,
            "reason": reason,
            "branch": null,
            "worktree": null,
            "at": at,
        });
        let msg = format!("{operation}\n\n{body}");
        let row = self
            .conn
            .query_row(
                "SELECT dolt_commit('-Am', ?, '--author', 'fixture <actor@quadratique.local>')",
                &[Value::from(msg)],
            )
            .expect("dolt_commit")
            .expect("commit hash");
        match row.get(0).unwrap() {
            Value::Text(hash) => hash.clone(),
            other => panic!("unexpected hash value: {other:?}"),
        }
    }

    fn open_v1(path: &std::path::Path) -> Self {
        let mut db = Self::open(path);
        db.migrate(1, V1_SCHEMA, "schema version 1: the first schema");
        db
    }

    fn migrate(&mut self, version: i64, sql: &str, reason: &str) {
        self.exec(sql);
        self.exec(&format!("PRAGMA user_version = {version}"));
        self.commit("store.migrate", ACTOR_STORE, Some(reason));
    }

    fn project_id(&self, key: &str) -> i64 {
        self.conn
            .query_row("SELECT id FROM projects WHERE key = ?", &[key.into()])
            .unwrap()
            .unwrap()
            .get(0)
            .unwrap()
            .as_i64()
            .unwrap()
    }

    fn insert_v1_project(&self, key: &str, repo: Option<&str>) {
        self.conn
            .execute(
                "INSERT INTO projects (key, name, repository, default_branch, moves, extra, next_number) \
                 VALUES (?, ?, ?, 'main', '{\"claim\":\"in-progress\",\"finish\":\"in-review\",\"merge\":\"merged\"}', '{}', 1)",
                &[
                    key.into(),
                    format!("Project {key}").into(),
                    repo.map_or(Value::Null, Value::from),
                ],
            )
            .unwrap();
        for (pos, (skey, sname, cat)) in [
            ("todo", "Todo", "unstarted"),
            ("in-progress", "In progress", "started"),
            ("in-review", "In review", "started"),
            ("merged", "Merged", "started"),
            ("done", "Done", "completed"),
        ]
        .into_iter()
        .enumerate()
        {
            self.conn
                .execute(
                    "INSERT INTO statuses (project, key, name, category, position) VALUES (?, ?, ?, ?, ?)",
                    &[key.into(), skey.into(), sname.into(), cat.into(), (pos as i64).into()],
                )
                .unwrap();
        }
    }
}

#[test]
fn exports_v1_store_and_backfills_hot_columns_with_reversible_replay() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("v1.db");
    let mut db = FixtureDb::open_v1(&db_path);

    db.insert_v1_project("DEM", Some("/tmp/repo"));
    db.commit("project.create", ACTOR_HUMAN, None);

    db.exec(
        "UPDATE projects SET next_number = 3 WHERE key = 'DEM';
         INSERT INTO issues (id, project, number, title, status, priority, sort_order, description, client_key, created_by, created_at, updated_at)
         VALUES ('DEM-1', 'DEM', 1, 'First', 'todo', 1, 1.0, 'First body', 'k1', '{\"kind\":\"human\"}', '2026-12-08T12:00:01Z', '2026-12-08T12:00:01Z'),
                ('DEM-2', 'DEM', 2, 'Second', 'todo', 2, 2.0, NULL, NULL, '{\"kind\":\"human\"}', '2026-12-08T12:00:01Z', '2026-12-08T12:00:01Z');
         INSERT INTO labels (issue, label) VALUES ('DEM-1', 'bug'), ('DEM-1', 'cli');
         INSERT INTO notes (issue, number, text, author, at) VALUES ('DEM-1', 1, 'initial note', '{\"kind\":\"human\"}', '2026-12-08T12:00:02Z');
         INSERT INTO relations (source, kind, target) VALUES ('DEM-1', 'blocks', 'DEM-2');
         INSERT INTO sources (issue, project, tool, key, decision, finished_evidence) VALUES ('DEM-1', 'DEM', 'sonarqube', 'SQ-1', 1, 'clean');
         INSERT INTO finding_links (issue, kind, id) VALUES ('DEM-1', 'url', 'https://example.test/1');
         INSERT INTO finding_blocks (source, target) VALUES ('DEM-1', 'DEM-2');",
    );
    db.commit("issue.create", ACTOR_HUMAN, None);

    db.exec(
        "UPDATE issues SET status = 'in-progress', claim_holder = '{\"name\":\"codex@m9\"}', claim_key = 'ck1', \
         claim_branch = 'dem-1-fix', claim_worktree = '/tmp/wt', claim_since = '2026-12-08T12:00:04Z', revision = 2 WHERE id = 'DEM-1'",
    );
    let claim_seq = 4;
    db.commit("issue.claim", ACTOR_AGENT, None);

    db.exec(
        "UPDATE issues SET status = 'merged', claim_holder = NULL, claim_key = NULL, claim_branch = NULL, \
         claim_worktree = NULL, claim_since = NULL, revision = 3 WHERE id = 'DEM-1';
         INSERT INTO git_landings (issue, git_commit, project, branch, landed_in) VALUES ('DEM-1', 'abcdef1', 'DEM', 'dem-1-fix', 'main');
         INSERT INTO held_merges (issue) VALUES ('DEM-2');",
    );
    let landing_seq = 5;
    db.commit("git.merged", ACTOR_STORE, None);
    drop(db);

    let bundle = export_store(&db_path).expect("export v1 store");
    assert_eq!(bundle.meta.format, BUNDLE_FORMAT);
    assert_eq!(bundle.meta.version, BUNDLE_VERSION);
    assert_eq!(bundle.meta.schema_version, TARGET_SCHEMA_VERSION);
    assert_eq!(bundle.meta.source_engine, "doltlite");
    assert_eq!(bundle.meta.source_schema_version, 1);
    assert_eq!(bundle.meta.event_count, 5);

    assert_eq!(bundle.state.projects.len(), 1);
    let proj = bundle.state.projects.values().next().unwrap();
    assert_eq!(proj.key, "DEM");
    assert_eq!(proj.bound_since, Some(2));
    assert_eq!(proj.statuses.len(), 5);

    let dem1 = bundle
        .state
        .issues
        .values()
        .find(|issue| issue.number == 1)
        .unwrap();
    assert_eq!(dem1.labels, vec!["bug", "cli"]);
    assert_eq!(dem1.last_claim_branch.as_deref(), Some("dem-1-fix"));
    assert_eq!(dem1.last_claim_seq, Some(claim_seq));
    assert_eq!(dem1.last_landing_seq, Some(landing_seq));
    assert_eq!(bundle.state.notes.len(), 1);
    assert_eq!(bundle.state.relations.len(), 1);
    assert_eq!(bundle.state.sources[&dem1.id].name, "sonarqube");
    assert_eq!(bundle.state.imported_links.len(), 1);
    assert_eq!(bundle.state.imported_relations.len(), 1);
    assert_eq!(bundle.state.git_landings.len(), 1);
    assert_eq!(bundle.state.held_merges.len(), 1);

    let out_path = dir.path().join("v1.jsonl");
    quadratique_migrate_doltlite::export_path(&db_path, &out_path).unwrap();
    let parsed = Bundle::read_jsonl(BufReader::new(File::open(&out_path).unwrap())).unwrap();
    assert_eq!(parsed, bundle);
}

#[test]
fn exports_full_v1_through_v7_migration_chain_including_renames() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("chain.db");
    let mut db = FixtureDb::open_v1(&db_path);

    db.insert_v1_project("FOO", None);
    db.insert_v1_project("TAKEN", None);
    db.commit("project.create", ACTOR_HUMAN, None);

    db.exec(
        "UPDATE projects SET next_number = 2 WHERE key = 'FOO';
         INSERT INTO issues (id, project, number, title, status, priority, sort_order, created_by, created_at, updated_at)
         VALUES ('FOO-1', 'FOO', 1, 'Alpha', 'todo', 1, 1.0, '{\"kind\":\"human\"}', '2026-12-08T12:00:02Z', '2026-12-08T12:00:02Z');
         INSERT INTO sources (issue, project, tool, key, decision, finished_evidence) VALUES ('FOO-1', 'FOO', 'lint', 'L-1', 0, NULL);
         INSERT INTO finding_links (issue, kind, id) VALUES ('FOO-1', 'url', 'https://example.test/lint/1');
         INSERT INTO finding_blocks (source, target) VALUES ('FOO-1', 'FOO-1');",
    );
    db.commit("issue.create", ACTOR_HUMAN, None);

    db.migrate(2, V2_SAVED_VIEWS, "schema version 2: saved views");

    db.exec(
        "INSERT INTO saved_views (id, name, project, filter, position) VALUES ('v1', 'Foo view', 'FOO', '{\"status\":\"todo\"}', 0);
         UPDATE saved_view_state SET next_id = 2, revision = 1;",
    );
    db.commit("view.save", ACTOR_HUMAN, None);

    db.migrate(
        3,
        V3_DROP_SAVED_VIEW_IMPORTS,
        "schema version 3: drop saved_view_imports",
    );
    db.migrate(4, V4_IMPORTED_ISSUES, "schema version 4: imported issues");
    db.migrate(5, V5_CHECKS_MOVE, "schema version 5: checks move");
    db.migrate(6, V6_STABLE_IDS, "schema version 6: stable internal ids");

    let taken_id = db.project_id("TAKEN");
    let foo_id = db.project_id("FOO");

    db.exec(&format!(
        "UPDATE projects SET key = 'BAR' WHERE id = {foo_id};
         INSERT INTO project_old_keys (key, project_id) VALUES ('FOO', {foo_id});"
    ));
    db.commit("project.rename", ACTOR_HUMAN, Some("Rebrand"));

    db.exec(&format!(
        "UPDATE projects SET key = 'TAKEN2' WHERE id = {taken_id};
         UPDATE projects SET key = 'TAKEN' WHERE id = {foo_id};
         INSERT INTO project_old_keys (key, project_id) VALUES ('BAR', {foo_id});"
    ));
    db.commit("project.rename", ACTOR_HUMAN, Some("Take key"));

    db.exec(
        "UPDATE issues SET claim_holder = '{\"name\":\"codex@m9\"}', claim_key = 'k2', claim_branch = 'taken-1-x', \
         claim_worktree = '/tmp/wt', claim_since = '2026-12-08T12:00:11Z', revision = 2 WHERE number = 1;",
    );
    db.commit("issue.claim", ACTOR_AGENT, None);

    db.exec(V7_HOT_COLUMNS);
    db.exec(
        "UPDATE issues SET last_claim_branch = 'taken-1-x', last_claim_seq = 12 WHERE number = 1;",
    );
    db.migrate(7, "", "schema version 7: materialize hot columns");
    drop(db);

    let bundle = export_store(&db_path).expect("export v1..v7 store");
    assert_eq!(bundle.meta.source_schema_version, 7);
    assert_eq!(bundle.meta.event_count, 13);

    let foo_proj = &bundle.state.projects[&foo_id];
    assert_eq!(foo_proj.key, "TAKEN");
    assert_eq!(foo_proj.old_keys, vec!["BAR", "FOO"]);
    assert!(foo_proj.moves.contains("\"checks\":\"done\""));
    assert_eq!(bundle.state.saved_views.views[0].project_id, Some(foo_id));
    assert_eq!(bundle.state.saved_views.views[0].project_key, None);
    assert_eq!(bundle.state.imported_links.len(), 1);

    let proj_create_event = &bundle.events[1];
    assert_eq!(proj_create_event.operation, "project.create");
    let created_project_ids: Vec<i64> = proj_create_event
        .patch
        .projects
        .iter()
        .map(|p| match p {
            ProjectPatch::Create { project } => project.id,
            other => panic!("expected ProjectPatch::Create, got {other:?}"),
        })
        .collect();
    assert_eq!(created_project_ids.len(), 2);
    assert!(created_project_ids.contains(&foo_id));
    assert!(created_project_ids.contains(&taken_id));

    let issue_create_event = &bundle.events[2];
    assert_eq!(issue_create_event.operation, "issue.create");
    let issue = bundle.state.issues.values().next().unwrap();
    assert_eq!(
        issue_create_event.patch.issues,
        vec![IssuePatch::Create {
            issue: Box::new(quadratique_migrate_doltlite::IssueRow {
                revision: 1,
                claim: None,
                last_claim_branch: None,
                last_claim_seq: None,
                ..issue.clone()
            })
        }]
    );
    assert_eq!(
        issue_create_event.patch.sources[0]
            .after
            .as_ref()
            .map(|s| s.name.as_str()),
        Some("lint")
    );
    assert_eq!(issue_create_event.patch.imported_links_added.len(), 1);
    assert_eq!(issue_create_event.patch.imported_relations_added.len(), 1);

    let v4_migrate_event = &bundle.events[6];
    assert_eq!(v4_migrate_event.operation, "store.migrate");
    assert!(v4_migrate_event.patch.sources.is_empty());
    assert!(v4_migrate_event.patch.imported_links_added.is_empty());

    let checks_event = &bundle.events[7];
    assert_eq!(checks_event.operation, "store.migrate");
    assert!(!checks_event.patch.projects.is_empty());

    let v6_migrate_event = &bundle.events[8];
    assert_eq!(v6_migrate_event.operation, "store.migrate");
    assert!(v6_migrate_event.patch.projects.is_empty());
    assert!(v6_migrate_event.patch.issues.is_empty());

    assert_eq!(issue.last_claim_branch.as_deref(), Some("taken-1-x"));
    assert_eq!(issue.last_claim_seq, Some(12));

    let mut replay = FullState::default();
    for event in &bundle.events {
        replay.apply_forward(&event.patch).unwrap();
    }
    assert_eq!(replay, bundle.state);
}

#[test]
fn exports_v1_through_v5_preserves_pre_v4_source_names_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("v5.db");
    let mut db = FixtureDb::open_v1(&db_path);

    db.insert_v1_project("FOO", None);
    db.commit("project.create", ACTOR_HUMAN, None);

    db.exec(
        "UPDATE projects SET next_number = 2 WHERE key = 'FOO';
         INSERT INTO issues (id, project, number, title, status, priority, sort_order, created_by, created_at, updated_at)
         VALUES ('FOO-1', 'FOO', 1, 'Alpha', 'todo', 1, 1.0, '{\"kind\":\"human\"}', '2026-12-08T12:00:02Z', '2026-12-08T12:00:02Z');
         INSERT INTO sources (issue, project, tool, key, decision, finished_evidence) VALUES ('FOO-1', 'FOO', 'lint', 'L-1', 0, NULL);
         INSERT INTO finding_links (issue, kind, id) VALUES ('FOO-1', 'url', 'https://example.test/lint/1');
         INSERT INTO finding_blocks (source, target) VALUES ('FOO-1', 'FOO-1');",
    );
    db.commit("issue.create", ACTOR_HUMAN, None);

    db.migrate(2, V2_SAVED_VIEWS, "schema version 2: saved views");
    db.migrate(
        3,
        V3_DROP_SAVED_VIEW_IMPORTS,
        "schema version 3: drop saved_view_imports",
    );
    db.migrate(4, V4_IMPORTED_ISSUES, "schema version 4: imported issues");
    db.migrate(5, V5_CHECKS_MOVE, "schema version 5: checks move");
    drop(db);

    let bundle = export_store(&db_path).expect("export v1..v5 store");
    assert_eq!(bundle.meta.source_schema_version, 5);

    let issue_create_event = &bundle.events[2];
    assert_eq!(issue_create_event.operation, "issue.create");
    assert_eq!(
        issue_create_event.patch.sources[0]
            .after
            .as_ref()
            .map(|s| s.name.as_str()),
        Some("lint")
    );
    assert_eq!(issue_create_event.patch.imported_links_added.len(), 1);
    assert_eq!(issue_create_event.patch.imported_relations_added.len(), 1);

    let v4_migrate_event = &bundle.events[5];
    assert_eq!(v4_migrate_event.operation, "store.migrate");
    assert!(v4_migrate_event.patch.sources.is_empty());
    assert!(v4_migrate_event.patch.imported_links_added.is_empty());
    assert!(v4_migrate_event.patch.imported_relations_added.is_empty());
}

#[test]
fn refuses_non_ctld_files() {
    let dir = tempfile::tempdir().unwrap();
    let sqlite_path = dir.path().join("plain.sqlite");
    fs::write(&sqlite_path, b"SQLite format 3\0extra bytes").unwrap();
    assert!(matches!(
        export_store(&sqlite_path),
        Err(ExportError::NotDoltlite { .. })
    ));

    let short_path = dir.path().join("short.db");
    fs::write(&short_path, b"CTL").unwrap();
    assert!(matches!(
        export_store(&short_path),
        Err(ExportError::NotDoltlite { .. })
    ));
}

#[test]
fn exports_empty_fresh_v7_store() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("empty.db");
    let mut db = FixtureDb::open(&db_path);
    db.exec(V1_SCHEMA);
    db.exec(V2_SAVED_VIEWS);
    db.exec(V3_DROP_SAVED_VIEW_IMPORTS);
    db.exec(V4_IMPORTED_ISSUES);
    db.exec(V5_CHECKS_MOVE);
    db.exec(V6_STABLE_IDS);
    db.migrate(7, V7_HOT_COLUMNS, "schema version 7: current");
    drop(db);

    let bundle = export_store(&db_path).expect("export empty store");
    assert_eq!(bundle.meta.event_count, 1);
    assert!(bundle.state.projects.is_empty());
    assert!(bundle.state.issues.is_empty());
    assert_eq!(bundle.state.seq, 1);
}

#[test]
fn cli_exports_to_file_stdout_and_refuses_same_path() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("cli.db");
    drop(FixtureDb::open_v1(&db_path));

    let bin = env!("CARGO_BIN_EXE_quadratique-migrate-doltlite");
    let out_path = dir.path().join("out.jsonl");
    let status = Command::new(bin)
        .args([db_path.to_str().unwrap(), out_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");

    let stdout_run = Command::new(bin)
        .args([db_path.to_str().unwrap(), "-"])
        .output()
        .unwrap();
    assert!(stdout_run.status.success(), "{stdout_run:?}");
    let file_bytes = fs::read(&out_path).unwrap();
    assert_eq!(stdout_run.stdout, file_bytes);

    let same_path = Command::new(bin)
        .args([db_path.to_str().unwrap(), db_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!same_path.status.success());
}
