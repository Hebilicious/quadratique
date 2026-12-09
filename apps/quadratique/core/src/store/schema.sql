CREATE TABLE IF NOT EXISTS meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS projects (
  id             INTEGER PRIMARY KEY,
  key            TEXT NOT NULL UNIQUE,
  name           TEXT NOT NULL,
  repository     TEXT UNIQUE,
  remote         TEXT UNIQUE,
  default_branch TEXT NOT NULL,
  moves          TEXT NOT NULL,
  extra          TEXT NOT NULL DEFAULT '{}',
  next_number    INTEGER NOT NULL DEFAULT 1,
  bound_since    INTEGER
);

CREATE TABLE IF NOT EXISTS project_old_keys (
  key        TEXT PRIMARY KEY,
  project_id INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS statuses (
  project_id INTEGER NOT NULL,
  key        TEXT NOT NULL,
  name       TEXT NOT NULL,
  category   TEXT NOT NULL CHECK (category IN ('backlog', 'unstarted', 'started', 'completed', 'canceled')),
  position   INTEGER NOT NULL,
  PRIMARY KEY (project_id, key)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS issues (
  id                INTEGER PRIMARY KEY,
  project_id        INTEGER NOT NULL,
  number            INTEGER NOT NULL,
  title             TEXT NOT NULL,
  status            TEXT NOT NULL,
  priority          INTEGER NOT NULL DEFAULT 0,
  assignee          TEXT,
  parent_id         INTEGER,
  milestone         TEXT,
  sort_order        REAL NOT NULL,
  due               TEXT,
  description       TEXT,
  acceptance        TEXT,
  evidence          TEXT,
  labels            TEXT NOT NULL DEFAULT '[]',
  claim_holder      TEXT,
  claim_key         TEXT,
  claim_branch      TEXT,
  claim_worktree    TEXT,
  claim_machine     TEXT,
  claim_since       TEXT,
  last_claim_branch TEXT,
  last_claim_seq    INTEGER,
  last_landing_seq  INTEGER,
  revision          INTEGER NOT NULL DEFAULT 1,
  client_key        TEXT,
  client_request    TEXT,
  created_by        TEXT NOT NULL,
  created_at        TEXT NOT NULL,
  updated_at        TEXT NOT NULL,
  UNIQUE (project_id, number)
);
CREATE INDEX IF NOT EXISTS issues_by_order ON issues (sort_order, project_id, number);
CREATE INDEX IF NOT EXISTS issues_by_parent ON issues (parent_id) WHERE parent_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS issues_by_client_key ON issues (client_key) WHERE client_key IS NOT NULL;

CREATE TABLE IF NOT EXISTS notes (
  issue_id INTEGER NOT NULL,
  number   INTEGER NOT NULL,
  text     TEXT NOT NULL,
  author   TEXT NOT NULL,
  at       TEXT NOT NULL,
  PRIMARY KEY (issue_id, number)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS relations (
  source_id INTEGER NOT NULL,
  kind      TEXT NOT NULL CHECK (kind IN ('blocks', 'related', 'duplicate', 'discovered-from', 'stacked-on')),
  target_id INTEGER NOT NULL,
  PRIMARY KEY (source_id, kind, target_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS relations_by_target ON relations (target_id);

CREATE TABLE IF NOT EXISTS sources (
  issue_id          INTEGER PRIMARY KEY,
  project_id        INTEGER NOT NULL,
  name              TEXT NOT NULL,
  key               TEXT NOT NULL,
  finished_evidence TEXT,
  UNIQUE (project_id, name, key)
);

CREATE TABLE IF NOT EXISTS imported_links (
  issue_id INTEGER NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  PRIMARY KEY (issue_id, kind, id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS imported_relations (
  source_id INTEGER NOT NULL,
  kind      TEXT NOT NULL CHECK (kind IN ('blocks', 'related', 'duplicate')),
  target_id INTEGER NOT NULL,
  PRIMARY KEY (source_id, kind, target_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS git_landings (
  issue_id   INTEGER NOT NULL,
  git_commit TEXT NOT NULL,
  project_id INTEGER NOT NULL,
  branch     TEXT,
  landed_in  TEXT NOT NULL,
  PRIMARY KEY (issue_id, git_commit)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS held_merges (
  issue_id INTEGER PRIMARY KEY
);

CREATE TABLE IF NOT EXISTS saved_views (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  project_id  INTEGER,
  project_key TEXT,
  filter      TEXT NOT NULL,
  position    INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS saved_view_state (
  one      INTEGER PRIMARY KEY CHECK (one = 1),
  next_id  INTEGER NOT NULL,
  revision INTEGER NOT NULL
);
INSERT OR IGNORE INTO saved_view_state (one, next_id, revision) VALUES (1, 1, 0);

CREATE TABLE IF NOT EXISTS events (
  seq            INTEGER PRIMARY KEY,
  commit_id      TEXT NOT NULL,
  schema_version INTEGER NOT NULL,
  at             TEXT NOT NULL,
  author         TEXT NOT NULL,
  operation      TEXT NOT NULL,
  reason         TEXT,
  branch         TEXT,
  worktree       TEXT,
  patch          TEXT NOT NULL,
  changed_delta  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS imported_commits (
  commit_id TEXT PRIMARY KEY,
  seq       INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS event_subjects (
  issue_id INTEGER NOT NULL,
  seq      INTEGER NOT NULL,
  PRIMARY KEY (issue_id, seq)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS event_project_subjects (
  project_id INTEGER NOT NULL,
  seq        INTEGER NOT NULL,
  PRIMARY KEY (project_id, seq)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS snapshots (
  seq            INTEGER PRIMARY KEY,
  schema_version INTEGER NOT NULL,
  chunk_count    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS snapshot_chunks (
  seq  INTEGER NOT NULL,
  idx  INTEGER NOT NULL,
  data BLOB NOT NULL,
  PRIMARY KEY (seq, idx)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS git_watch (
  project_id     INTEGER PRIMARY KEY,
  repository     TEXT NOT NULL,
  default_branch TEXT NOT NULL,
  tip            TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS git_upstream (
  project_id INTEGER PRIMARY KEY,
  tip        TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS git_work (
  project_id INTEGER NOT NULL,
  branch     TEXT NOT NULL,
  tip        TEXT NOT NULL,
  PRIMARY KEY (project_id, branch)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS claim_starts (
  issue_id   INTEGER PRIMARY KEY,
  claim_key  TEXT NOT NULL,
  since      TEXT NOT NULL,
  repository TEXT NOT NULL,
  tip        TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS users (
  id           TEXT PRIMARY KEY,
  login        TEXT NOT NULL UNIQUE,
  email        TEXT,
  display_name TEXT,
  role         TEXT NOT NULL CHECK (role IN ('admin', 'member')),
  created_at   TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS allowlist (
  login      TEXT PRIMARY KEY,
  role       TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('admin', 'member')),
  invited_by TEXT,
  created_at TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS oauth_sessions (
  id           TEXT PRIMARY KEY,
  user_id      TEXT NOT NULL,
  token_hash   TEXT NOT NULL UNIQUE,
  created_at   TEXT NOT NULL,
  expires_at   TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  user_agent   TEXT,
  revoked_at   TEXT
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS oauth_sessions_by_user ON oauth_sessions (user_id);

CREATE TABLE IF NOT EXISTS auth_tokens (
  id         TEXT PRIMARY KEY,
  user_id    TEXT,
  label      TEXT NOT NULL,
  token_hash TEXT NOT NULL UNIQUE,
  created_at TEXT NOT NULL,
  expires_at TEXT,
  revoked_at TEXT
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS auth_tokens_by_user ON auth_tokens (user_id);

CREATE TABLE IF NOT EXISTS ws_tickets (
  id             TEXT PRIMARY KEY,
  token_hash     TEXT NOT NULL UNIQUE,
  principal_kind TEXT NOT NULL,
  principal_id   TEXT NOT NULL,
  session_id     TEXT,
  token_id       TEXT,
  actor_name     TEXT NOT NULL,
  expires_at     TEXT NOT NULL,
  used_at        TEXT
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS oauth_states (
  state_hash    TEXT PRIMARY KEY,
  redirect_to   TEXT,
  code_verifier TEXT NOT NULL,
  expires_at    TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS device_codes (
  device_code_hash TEXT PRIMARY KEY,
  user_code        TEXT NOT NULL UNIQUE,
  status           TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'denied')),
  user_id          TEXT,
  token_label      TEXT,
  interval_secs    INTEGER NOT NULL,
  last_polled_at   TEXT,
  created_at       TEXT NOT NULL,
  expires_at       TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS webhook_deliveries (
  forge       TEXT NOT NULL,
  delivery_id TEXT NOT NULL,
  received_at TEXT NOT NULL,
  PRIMARY KEY (forge, delivery_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS oauth_sessions_expires ON oauth_sessions (expires_at);
CREATE INDEX IF NOT EXISTS ws_tickets_expires ON ws_tickets (expires_at);
CREATE INDEX IF NOT EXISTS ws_tickets_by_token ON ws_tickets (token_id);
CREATE INDEX IF NOT EXISTS oauth_states_expires ON oauth_states (expires_at);
CREATE INDEX IF NOT EXISTS device_codes_expires ON device_codes (expires_at);
CREATE INDEX IF NOT EXISTS device_codes_by_user ON device_codes (user_id);
CREATE INDEX IF NOT EXISTS webhook_deliveries_received ON webhook_deliveries (received_at);

CREATE UNIQUE INDEX IF NOT EXISTS auth_tokens_active_label
  ON auth_tokens (coalesce(user_id, ''), label)
  WHERE revoked_at IS NULL;
