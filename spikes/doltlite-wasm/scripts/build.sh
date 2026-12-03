#!/usr/bin/env bash
# wrangler's build command: worker-build (installed into <worktree>/.tmp/tools) builds the wasm
# module and its JavaScript shim into build/.
set -euo pipefail
ROOT="$(git rev-parse --show-toplevel)"
TOOLS="$ROOT/.tmp/tools"
"$(dirname "$0")/fetch-wasi-sdk.sh" >/dev/null
if [ ! -x "$TOOLS/bin/worker-build" ]; then
  cargo install --quiet --root "$TOOLS" worker-build --version 0.9.0 --locked
fi
"$TOOLS/bin/worker-build" --release
