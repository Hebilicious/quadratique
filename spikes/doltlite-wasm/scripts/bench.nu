#!/usr/bin/env nu
# Local measurements against a running `wrangler dev --port 8799`: N doltlite writes (one issue
# and one dolt_commit each) in a fresh Durable Object, then N rows of a plain action log.
# Wall time per request is measured by curl on this machine; it includes HTTP and workerd overhead.

# The mean wall time of `count` requests, in milliseconds.
def time-requests [base: string, method: string, path: string, count: int]: nothing -> float {
    1..$count
    | each { ^curl -s -o /dev/null -w '%{time_total}' -X $method $"($base)($path)" | into float }
    | math avg
    | $in * 1000
    | math round --precision 2
}

def main [n: int = 50] {
    let base = ($env.BASE? | default "http://localhost:8799")
    let object = $"bench-(date now | format date '%s')"

    ^curl -s -XPOST $"($base)/do/($object)/write" o> /dev/null # first write creates the store and the schema
    ^curl -s -XPOST $"($base)/do/($object)/reset-stats" o> /dev/null
    let dolt_ms = (time-requests $base POST $"/do/($object)/write" $n)
    let stats = (^curl -s $"($base)/do/($object)/stats" | from json)
    let action_rows = (^curl -s -XPOST $"($base)/do/($object)/action" | from json | get rows_written)
    let action_ms = (time-requests $base POST $"/do/($object)/action" $n)
    let baseline_ms = (time-requests $base GET $"/do/($object)/stats" $n)

    {
        writes: $n
        mean_ms_per_request: {
            doltlite_write_and_commit: $dolt_ms
            action_log_insert: $action_ms
            empty_request: $baseline_ms
        }
        per_doltlite_write: {
            storage_rows_written: ($stats.vfs.storage_rows_written / $n)
            bytes_written_by_vfs: ($stats.vfs.bytes_written / $n | math floor)
            vfs_writes: ($stats.vfs.writes / $n)
        }
        per_action_log_insert: { storage_rows_written: $action_rows }
        durable_object_storage_bytes_after: $stats.durable_object_storage_bytes
        store_file_bytes_after: ($stats.files | where {|file| $file.0 == "do:/store" } | get --optional 0.1)
        wasm_memory_bytes: $stats.wasm_memory_bytes
        sqlite_memory_highwater: $stats.sqlite_memory_highwater
    }
    | to json
    | print
}
