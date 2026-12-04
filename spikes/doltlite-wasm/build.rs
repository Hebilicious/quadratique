//! Compiles doltlite's C amalgamation for wasm with wasi-sdk's clang and links wasi-libc statically.
//!
//! The object is built for `wasm32-wasip1` (the only libc wasi-sdk ships) and linked into the
//! `wasm32-unknown-unknown` cdylib that workers-rs builds. The few WASI imports libc still makes
//! are defined in `src/wasi_stubs.rs`, so the final module imports nothing but wasm-bindgen's glue.

use std::path::PathBuf;
use std::process::Command;

const DOLTLITE_VERSION: &str = "0.51.13";

fn main() {
    let target = std::env::var("TARGET").unwrap();
    if !target.starts_with("wasm32") {
        panic!("this spike only builds for wasm32-unknown-unknown, not {target}");
    }

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let wasi_sdk = std::env::var("WASI_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest.join("../../.tmp/wasi-sdk"));
    let clang = wasi_sdk.join("bin/clang");
    let ar = wasi_sdk.join("bin/llvm-ar");
    let sysroot = wasi_sdk.join("share/wasi-sysroot");
    assert!(clang.exists(), "{} missing: run `nu scripts/fetch-wasi-sdk.nu`", clang.display());

    let source = find_doltlite_source();
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-env-changed=WASI_SDK");
    println!("cargo:rerun-if-env-changed=DOLTLITE_CFLAGS");

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let object = out.join("doltlite.o");
    let version = format!("-DDOLTLITE_VERSION=\"v{DOLTLITE_VERSION}\"");
    let mut cc = Command::new(&clang);
    cc.arg("--target=wasm32-wasip1")
        .arg(format!("--sysroot={}", sysroot.display()))
        .args(["-O2", "-w", "-c"])
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .arg(version)
        .args([
            // The defines of the doltlite crate's own build.rs ...
            "-DDOLTLITE_PROLLY=1",
            "-DSQLITE_ENABLE_MATH_FUNCTIONS",
            "-DSQLITE_ENABLE_FTS5",
            "-DSQLITE_ENABLE_RTREE",
            "-DSQLITE_ENABLE_DBSTAT_VTAB",
            "-DSQLITE_ENABLE_COLUMN_METADATA",
            // ... changed for a Worker: one thread, no OS layer (the VFS comes from Rust),
            // no remotes (they need sockets) and no extension loading.
            "-DSQLITE_THREADSAFE=0",
            "-DSQLITE_OS_OTHER=1",
            "-DDOLTLITE_ENABLE_REMOTES=0",
            "-DSQLITE_OMIT_LOAD_EXTENSION",
            "-DSQLITE_TEMP_STORE=3",
        ]);
    if let Ok(extra) = std::env::var("DOLTLITE_CFLAGS") {
        cc.args(extra.split_whitespace());
    }
    run(&mut cc);
    run(Command::new(&ar).arg("crs").arg(out.join("libdoltlite.a")).arg(&object));

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=doltlite");
    println!(
        "cargo:rustc-link-search=native={}",
        sysroot.join("lib/wasm32-wasip1").display()
    );
    println!("cargo:rustc-link-lib=static=c");
}

fn find_doltlite_source() -> PathBuf {
    if let Ok(path) = std::env::var("DOLTLITE_C") {
        return PathBuf::from(path);
    }
    let cargo_home = std::env::var("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap()).join(".cargo"));
    let registry = cargo_home.join("registry/src");
    for index in std::fs::read_dir(&registry).expect("no cargo registry").flatten() {
        let candidate: PathBuf = index
            .path()
            .join(format!("doltlite-{DOLTLITE_VERSION}/vendor/doltlite.c"));
        if candidate.exists() {
            return candidate;
        }
    }
    panic!(
        "doltlite-{DOLTLITE_VERSION} is not in {}: run `cargo fetch` in apps/quadratique/server, or set DOLTLITE_C",
        registry.display()
    );
}

fn run(command: &mut Command) {
    let status = command.status().expect("spawn");
    assert!(status.success(), "{command:?} failed");
}
