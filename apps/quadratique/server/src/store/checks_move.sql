-- A project whose workflow has a `done` status after its `merge` status gets the move
-- `checks: "done"`. The moves stay canonical JSON: keys sorted, and "checks" sorts first.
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
