#!/usr/bin/env bash
# Downloads wasi-sdk (clang, wasm-ld, wasi-libc sysroot) into <worktree>/.tmp/wasi-sdk.
# Nothing is installed system-wide.
set -euo pipefail
VERSION=34
ROOT="$(git rev-parse --show-toplevel)"
DEST="$ROOT/.tmp/wasi-sdk"
[ -x "$DEST/bin/clang" ] && { echo "$DEST"; exit 0; }
mkdir -p "$ROOT/.tmp/download"
TARBALL="$ROOT/.tmp/download/wasi-sdk-$VERSION.0-x86_64-linux.tar.gz"
curl -fsSL -o "$TARBALL" \
  "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-$VERSION/wasi-sdk-$VERSION.0-x86_64-linux.tar.gz"
mkdir -p "$DEST"
tar -xzf "$TARBALL" -C "$DEST" --strip-components=1
echo "$DEST"
