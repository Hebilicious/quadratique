# CLI and projects

The `quadratique` CLI creates and manages git-bound, remote-only, and non-git projects, supports optional `moves.merge` workflows, and authenticates headlessly via `QUADRATIQUE_WORKSPACE` + `QUADRATIQUE_TOKEN`.

## Sub-features

- `project-no-remote` creates an unbound project via `--noRemote` even inside another git repo.
- `project-explicit-remote` skips auto-binding `working_copy.repository` when `--remote` differs from `working_copy.remote`, binds it when matching, and rejects invalid remotes.
- `workflow-optional-merge` accepts workflows without `moves.merge` (when `moves.checks` is absent) and refuses `checks` without `merge`.
- `cli-token-env` authenticates directly with `QUADRATIQUE_WORKSPACE` + `QUADRATIQUE_TOKEN` without `workspaces.json`.

## How to get to it (user POV)

- Run `quadratique project create ...`, `quadratique project update ...`, and `quadratique issue list` in a terminal.

## Driving it with playwright-cli / verify-ui.mjs

Preconditions:

- Isolated local server running on `QUADRATIQUE_HOME="$RUN_HOME"`.

- **Create unbound project inside a git repo.** Run `QUADRATIQUE_HOME="$RUN_HOME" ./apps/quadratique/target/debug/quadratique project create --key BIZ --name "Business" --noRemote`. Exit code `0`; output omits `repository` and `remote`.
- **Create foreign-remote project inside a git repo.** Run `QUADRATIQUE_HOME="$RUN_HOME" ./apps/quadratique/target/debug/quadratique project create --key AST --name "Astrometry" --remote https://github.com/observerly/astrometry`. Exit code `0`; output sets `remote` and omits `repository`.
- **Verify `IssueSummary` fields.** Create an issue with `--milestone "Launch" --due 2030-06-15`, then run `issue list --project BIZ`. Output includes `milestone` and `due` directly on the summary item.
- **Proof.** Record commands, exit codes, and JSON output (verified also in the Web UI list/board).

## Gotchas

- Never set `QUADRATIQUE_HOME` inside a git working tree; the server refuses it with exit status `5`.
- Never log or echo raw `QUADRATIQUE_TOKEN` values in proof transcripts.
