#!/usr/bin/env nu
# wrangler's build command: worker-build (installed into <worktree>/.tmp/tools) builds the wasm
# module and its JavaScript shim into build/.

def main [] {
    let root = (git rev-parse --show-toplevel)
    let tools = ($root | path join .tmp tools)
    let worker_build = ($tools | path join bin worker-build)
    ^nu ($env.FILE_PWD | path join fetch-wasi-sdk.nu) o> /dev/null
    if not ($worker_build | path exists) {
        ^cargo install --quiet --root $tools worker-build --version 0.9.0 --locked
    }
    ^$worker_build --release
}
