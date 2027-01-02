# Quadratique verification map

This directory is the maintained source for verifying user-facing behavior in Quadratique. Read this index before driving the app, then follow the matching feature files.

## Baseline preconditions

- Web bundle built (`moon run quadratique-web:build`) and debug binary built (`cargo build --manifest-path apps/quadratique/Cargo.toml --bin quadratique`).
- Isolated `QUADRATIQUE_HOME` created outside any git working tree with mode `0700`.
- Server started with `DISPLAY= WAYLAND_DISPLAY= QUADRATIQUE_HOME="$RUN_HOME" ./apps/quadratique/target/debug/quadratique server start --ui 0`.
- Doctor check passes (`server status` reports `"running": true`, database under `$RUN_HOME`, web UI returns `200`, Chromium shows `Live` with `0` console/page errors).
- Never drive a user's live `~/.local/share/quadratique` server or production workspace during verification.

## Driving conventions

- Prefer ARIA roles and accessible names over CSS selectors or coordinates.
- Verify both light and dark color schemes (`prefers-color-scheme`) on UI changes.
- Verify desktop (`1440×900`) and narrow (`1024×768` or `390×844`) viewports when layout changes.
- Open every captured screenshot with `read_file` and inspect rendered pixels before citing it.
- Keep proof artifacts in `--out` after server/temp-home cleanup.

## Proof and skip reporting

- UI proof includes rendered screenshots (and optional WebM recording) showing the app identity, driven state, and zero console/page errors.
- CLI proof includes the command, stdout/stderr, and exit code.
- Mutation proof confirms persistence via a reload or second read-only view.
- Never weaken a journey or assertion to make a failure pass; record unmet preconditions under the feature's `Gotchas`.

## Feature entry contract

Each feature file starts with an H1 title and one summary paragraph, followed by four H2 sections in order: `Sub-features`, `How to get to it (user POV)`, `Driving it with playwright-cli / verify-ui.mjs`, and `Gotchas`.

## Features

- [Board view](./board.md) covers 7-column 1440×900 layout, horizontal scrolling, card metadata, drag/keyboard moves, and light/dark themes.
- [List and filters](./list-and-filters.md) covers list rows, ViewBar search, status/priority/label/named-human assignee filters, grouping, and saved views.
- [Issue detail and Markdown](./issue-detail-and-markdown.md) covers XSS-safe Markdown rendering, clickable issue keys, due dates (including neutral resolved state), milestones, inline edits, and peek.
- [Now view](./now-view.md) covers multi-founder human assignments, review/merge queues, and active agent worktrees.
- [CLI and projects](./cli-and-projects.md) covers `--noRemote`, explicit `--remote` non-auto-bind, optional `moves.merge`, and `QUADRATIQUE_TOKEN` auth.
