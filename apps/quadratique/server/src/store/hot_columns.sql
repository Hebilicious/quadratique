ALTER TABLE issues ADD COLUMN last_claim_branch TEXT;
ALTER TABLE issues ADD COLUMN last_claim_seq INTEGER;
ALTER TABLE issues ADD COLUMN last_landing_seq INTEGER;
ALTER TABLE projects ADD COLUMN bound_since INTEGER;

CREATE TABLE IF NOT EXISTS commit_deltas (
  seq   INTEGER PRIMARY KEY,
  delta TEXT NOT NULL
);

INSERT OR IGNORE INTO dolt_ignore (pattern, ignored) VALUES ('commit_deltas', 1);
