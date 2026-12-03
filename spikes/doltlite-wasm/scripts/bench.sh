#!/usr/bin/env bash
# Local measurements against a running `wrangler dev --port 8799`: N doltlite writes (one issue
# and one dolt_commit each) in a fresh Durable Object, then N rows of a plain action log.
# Wall time per request is measured by curl on this machine; it includes HTTP and workerd overhead.
set -euo pipefail
N="${1:-50}"
BASE="${BASE:-http://localhost:8799}"
OBJECT="bench-$(date +%s)"

time_requests() { # method path count -> mean milliseconds
  for _ in $(seq "$3"); do
    curl -s -o /dev/null -w '%{time_total}\n' -X "$1" "$BASE$2"
  done | awk '{ total += $1 } END { printf "%.2f", 1000 * total / NR }'
}

curl -s -XPOST "$BASE/do/$OBJECT/write" >/dev/null # first write creates the store and the schema
curl -s -XPOST "$BASE/do/$OBJECT/reset-stats" >/dev/null
DOLT_MS=$(time_requests POST "/do/$OBJECT/write" "$N")
STATS=$(curl -s "$BASE/do/$OBJECT/stats")
ACTION_ROWS=$(curl -s -XPOST "$BASE/do/$OBJECT/action" | jq .rows_written)
ACTION_MS=$(time_requests POST "/do/$OBJECT/action" "$N")
BASELINE_MS=$(time_requests GET "/do/$OBJECT/stats" "$N")

jq -n --argjson n "$N" --argjson stats "$STATS" \
  --arg dolt "$DOLT_MS" --arg action "$ACTION_MS" --arg baseline "$BASELINE_MS" --argjson actionRows "$ACTION_ROWS" '{
  writes: $n,
  mean_ms_per_request: { doltlite_write_and_commit: ($dolt|tonumber), action_log_insert: ($action|tonumber), empty_request: ($baseline|tonumber) },
  per_doltlite_write: {
    storage_rows_written: ($stats.vfs.storage_rows_written / $n),
    bytes_written_by_vfs: ($stats.vfs.bytes_written / $n | floor),
    vfs_writes: ($stats.vfs.writes / $n)
  },
  per_action_log_insert: { storage_rows_written: $actionRows },
  durable_object_storage_bytes_after: $stats.durable_object_storage_bytes,
  store_file_bytes_after: ($stats.files | map(select(.[0] == "do:/store"))[0][1]),
  wasm_memory_bytes: $stats.wasm_memory_bytes,
  sqlite_memory_highwater: $stats.sqlite_memory_highwater
}'
