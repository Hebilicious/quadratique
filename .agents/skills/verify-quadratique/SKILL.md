---
name: verify-quadratique
description: Drive the real Quadratique server, CLI, and Web UI in Chromium to verify user-facing behavior and capture inspected visual proof (screenshots and video) before hand-offs. Use after any Web UI, CSS, layout, Markdown, CLI, or server change, and before every hand-off of a change a human can see or use.
---

# Verify Quadratique

Drive the real compiled `quadratique` binary and `apps/quadratique/web/dist` bundle against a disposable `QUADRATIQUE_HOME`, exercise the affected user flows in Chromium, and inspect rendered screenshots/video before handing off. Type checks, unit tests, and green CI prove code invariants; this skill proves what the human actually sees and clicks.

## Launch

Build the web app and debug binary once (a debug build serves `apps/quadratique/web/dist` from disk, so web-only edits need only `moon run quadratique-web:build`):

```sh
moon run quadratique-web:build
cargo build --manifest-path apps/quadratique/Cargo.toml --bin quadratique
```

Start an isolated local server using a disposable `QUADRATIQUE_HOME` **outside any git working tree** (the server refuses a `QUADRATIQUE_HOME` inside a git repository and requires mode `0700`):

```sh
RUN_HOME=$(mktemp -d /tmp/quadratique-verify-XXXXXX)
chmod 700 "$RUN_HOME"
START_JSON=$(DISPLAY= WAYLAND_DISPLAY= QUADRATIQUE_HOME="$RUN_HOME" \
  ./apps/quadratique/target/debug/quadratique server start --ui 0)
PAIR_LINK=$(printf '%s' "$START_JSON" | jq -r '.link')
WEB_URL=$(printf '%s' "$START_JSON" | jq -r '.web')
```

Ready means `server start` exited `0` with `"started": true`, `web` is reachable, and opening `PAIR_LINK` in Chromium strips `#pair=...` from the URL and shows `role=status` with text `Live`.

## Doctor

Run before driving whenever anything looks off:

```sh
STATUS=$(QUADRATIQUE_HOME="$RUN_HOME" ./apps/quadratique/target/debug/quadratique server status)
printf '%s\n' "$STATUS" | jq '{running, pid, database, ui, web}'
```

Confirm:
- `running` is `true` and `database` starts with `$RUN_HOME/`.
- `curl -s -o /dev/null -w '%{http_code}\n' "$WEB_URL"` prints `200`.
- `playwright-cli -s=verify-quadratique console` (or the helper script's error log) reports `0` console errors and `0` uncaught page errors.

## Drive

Use the automated helper script for repeatable multi-view visual verification + WebM recording, or `playwright-cli` for interactive debugging.

### Option A: All-in-one visual & behavioral verification helper

```sh
node .agents/skills/verify-quadratique/scripts/verify-ui.mjs \
  --out .tmp/verify-quadratique/$(date +%Y%m%d-%H%M%S)
```

Pass `--video` to also record a WebM walkthrough (`walkthrough.webm`) alongside the PNG captures.

### Option B: Interactive `playwright-cli` session

```sh
playwright-cli -s=verify-quadratique open "$PAIR_LINK"
playwright-cli -s=verify-quadratique resize 1440 900
playwright-cli -s=verify-quadratique snapshot
playwright-cli -s=verify-quadratique click 'role=link[name="Board"]'
playwright-cli -s=verify-quadratique screenshot --filename=.tmp/verify-quadratique/board-1440.png
```

Prefer ARIA roles and accessible names (`role=link[name="Board"]`, `role=region[name="Done"]`, `role=searchbox[name="Search"]`, `role=combobox[name="Assignee"]`) and route paths (`/projects/<KEY>`, `/projects/<KEY>/board`, `/issues/<ID>`, `/now`) over CSS selectors or coordinates.

## Evidence

- Store proof artifacts in `.tmp/verify-quadratique/<run-id>/` (or a persisted conversation artifact folder when embedding in a hand-off reply).
- Exercise real user paths (pairing via `#pair=`, clicking links, using ViewBar filters, opening issue detail, switching light/dark themes) — never internal setters or test-only bypasses.
- Capture both the action and the resulting state (and verify CLI/store mutations through a second view or read-only command).
- **Mandatory visual inspection before hand-off:** Open EVERY captured screenshot with `read_file` and inspect the actual pixels for clipping, overlap, cramped text, broken contrast (light and dark themes), dead controls, or layout drift. Fix any defect found and re-capture before handing off.
- **Embed visual proof in hand-off replies** for UI changes using Markdown image syntax with absolute paths (`![caption](/abs/path/to/file.png)`), and attach the video path if recorded.

## Cleanup

Always stop only the server started for this run and remove its disposable `QUADRATIQUE_HOME` (never kill by process name, and never delete the proof directory):

```sh
playwright-cli -s=verify-quadratique close 2>/dev/null || true
QUADRATIQUE_HOME="$RUN_HOME" ./apps/quadratique/target/debug/quadratique server stop || true
rm -rf "$RUN_HOME"
```

After cleanup, verify the proof artifacts still exist at the output directory before citing them.

## Helpers

- [`scripts/verify-ui.mjs`](scripts/verify-ui.mjs) — launches an isolated server on a disposable `QUADRATIQUE_HOME`, seeds realistic engineering + non-git business projects (with Markdown, due dates including overdue/soon/later/resolved, milestones, named `human:<user>` assignees, and an active agent claim), pairs Chromium, drives Board (1440×900 light/dark + 1024×768 scroll), List + ViewBar filters, Issue Detail + Markdown, and `/now`, verifies zero console/page errors and 7-column 1440px viewport fit, tears down the server and temp home, and leaves all PNG/WebM evidence in `--out <dir>`.

## Feature map

Read [`features/README.md`](features/README.md) before driving and cover every mapped entry point affected by your change:

- [`features/board.md`](features/board.md)
- [`features/list-and-filters.md`](features/list-and-filters.md)
- [`features/issue-detail-and-markdown.md`](features/issue-detail-and-markdown.md)
- [`features/now-view.md`](features/now-view.md)
- [`features/cli-and-projects.md`](features/cli-and-projects.md)
