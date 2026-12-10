# quadratique-migrate-doltlite

One-shot migration CLI that exports a Quadratique `0.x` DoltLite `workspace.db` into a portable JSONL bundle (current state and full commit history) for Quadratique `1.0.0` SQLite import.

## Requirements

- Rust toolchain
- A C compiler and zlib development files (compiles `doltlite` from source; on Debian/Ubuntu: `sudo apt install build-essential zlib1g-dev`)

## Install

```sh
cargo install quadratique-migrate-doltlite
```

## Usage

```sh
quadratique-migrate-doltlite ~/.local/share/quadratique/workspace.db bundle.jsonl
quadratique store import bundle.jsonl
```

Your original `workspace.db` stays untouched as a backup. Pass `-` as the second argument to write the bundle to standard output (`quadratique-migrate-doltlite ~/.local/share/quadratique/workspace.db - | quadratique store import`).
