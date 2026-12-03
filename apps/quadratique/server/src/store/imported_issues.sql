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
