# Spike QUA-124: doltlite as wasm in a Durable Object

Throwaway code. Nothing in the shipped server, CLI or web app uses it.

doltlite 0.51.13's C amalgamation (`vendor/doltlite.c` of the `doltlite` crate) is compiled with
wasi-sdk's clang and linked into a workers-rs Worker. The SQLite OS layer is replaced by two VFSes
written in Rust (`src/vfs.rs`):

- `mem`: files in isolate memory.
- `do`: the same in-memory copy, written through to the Durable Object's synchronous SQL storage
  in 16 KiB blocks (`vfs_files`, `vfs_blocks`), and loaded back when the object starts.

## Toolchain

- Rust 1.99.1 through proto (`.prototools`); `rust-toolchain.toml` adds the `wasm32-unknown-unknown`
  target, which `proto install rust` installs.
- wasi-sdk 34 (clang 23, wasm-ld, wasi-libc), downloaded into `<worktree>/.tmp/wasi-sdk` by
  `scripts/fetch-wasi-sdk.sh`. Needed because the system clang has no wasm libc headers or sysroot,
  and doltlite calls libc (`snprintf`, `strtod`, `qsort`, `localtime`, math). The object is built for
  `wasm32-wasip1` and wasi-libc's `libc.a` is linked statically; `src/wasi_stubs.rs` defines the ten
  WASI functions libc imports, so the final module imports only wasm-bindgen glue.
- zlib: doltlite 0.51.13 does not call zlib (no `inflate`/`deflate` in the amalgamation), so none is
  linked; the crate's `-lz` is only a link flag.
- worker-build 0.9.0 (installed into `<worktree>/.tmp/tools` by `scripts/build.sh`) and wrangler
  4.170.0 (local `node_modules`).

C defines changed from the crate's `build.rs`: `SQLITE_THREADSAFE=0`, `SQLITE_OS_OTHER=1`,
`DOLTLITE_ENABLE_REMOTES=0` (remotes need sockets), `SQLITE_OMIT_LOAD_EXTENSION`, `SQLITE_TEMP_STORE=3`.

## Run

```sh
cd spikes/doltlite-wasm
pnpm install
pnpm dev                                   # wrangler dev --port 8799, builds with scripts/build.sh
curl -s localhost:8799/mem | jq            # step 2: schema, dolt_commit, dolt_log, as-of read
curl -s -XPOST localhost:8799/do/p1/write  # step 3: one issue + dolt_commit in Durable Object p1
# stop wrangler dev (Ctrl-C), start it again, then:
curl -s localhost:8799/do/p1/read | jq     # the commits and issues come back from storage
./scripts/bench.sh 50                      # step 4, local only
```

Local state lives in `.wrangler/state` (git ignores it).
