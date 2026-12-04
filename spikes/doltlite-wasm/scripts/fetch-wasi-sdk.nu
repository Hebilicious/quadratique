#!/usr/bin/env nu
# Downloads wasi-sdk (clang, wasm-ld, wasi-libc sysroot) into <worktree>/.tmp/wasi-sdk.
# Nothing is installed system-wide.

const VERSION = 34

def main [] {
    let root = (git rev-parse --show-toplevel)
    let dest = ($root | path join .tmp wasi-sdk)
    if ($dest | path join bin clang | path exists) {
        print $dest
        return
    }
    mkdir ($root | path join .tmp download)
    let tarball = ($root | path join .tmp download $"wasi-sdk-($VERSION).0-x86_64-linux.tar.gz")
    ^curl -fsSL -o $tarball $"https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-($VERSION)/wasi-sdk-($VERSION).0-x86_64-linux.tar.gz"
    mkdir $dest
    ^tar -xzf $tarball -C $dest --strip-components=1
    print $dest
}
