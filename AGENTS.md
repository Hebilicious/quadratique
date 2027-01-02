We use Quadratique for issues: every task is an issue there. Use the `quadratique` skill (`.agents/skills/quadratique/SKILL.md`) for anything about tasks.

## Branches and pull requests

- One branch and one worktree per issue: `git worktree add .worktrees/<branch> -b <branch> main`. Never work on `main`.
- Titles are semantic, `type: subject` (`feat`, `fix`, `docs`, `test`, `chore`, …; `!` for a breaking change). The pull request becomes the squash commit on `main`.
- Open the pull request with `gh pr create --base main`. Its body ends with `Refs: <issue id>`.
- When the work splits into layers that a reviewer can read one at a time, use `gh stack` (see `.agents/skills/gh-stack`): one issue, one branch and one pull request for each layer, in one worktree. Each layer's pull request is based on the layer below it. Open the layers' pull requests with `gh stack submit`, never `gh pr create`: a pull request that `gh pr create` opens is not in the stack on GitHub.
- Merge a stack with `gh stack merge <top pull request> --yes --squash`, never one layer with `gh pr merge`: GitHub does not merge one pull request of a stack by itself.
- Before you ask for the review, verify the change as [Verification](#verification) says.
- Merge only after the human accepts it: `gh pr merge <number> --squash --auto` merges it once the required Linux check passes (`.github/workflows/ci-macos.yml` runs optional macOS checks). Those checks are not strict, so a branch needs no rebase just because `main` moved; rebase (with `--force-with-lease`) only to resolve a conflict.
- A merge ends with `main` and `origin/main` at the same commit. Then remove the worktree.

## No code for earlier releases

Quadratique supports only its current release: people upgrade the command line, the server, the web app and the skill together. Never add code that detects, talks to, or imports from an earlier release: an older server or control version, an earlier file layout, or data a browser kept. The only upgrade paths are the store's schema migrations, `init` replacing an earlier skill text, and the narrow exceptions recorded in [decision 0006](docs/decisions/0006-multiplayer-architecture.md):

- versioned patch and snapshot upcasters for reading the immutable append-only event log (live current-state tables still rename on every migration, as below);
- the one-time `CTLD` header check that refuses an unmigrated `workspace.db` and prints the standalone `quadratique-migrate-doltlite` + `store import` command;
- portable `store export` / `store import` in the current release's bundle format.

When a rename changes what the store holds (a table, a column, a value), a schema migration renames it in the live store tables too, so their names match the code's. Never keep an old name in live tables to avoid a migration.

## The skill and the store

A change to the Quadratique skill (`apps/quadratique/skill/quadratique/SKILL.md`) passes the quiz in `apps/quadratique/skill/quiz.md` before review.

A change to the skill text also adds the SHA-256 of the new text at the end of `SKILL_MD` in `apps/quadratique/cli/src/shipped.rs`, and keeps the text on `main` as `apps/quadratique/cli/tests/fixtures/skill/quadratique-<commit>/SKILL.md`, where `<commit>` is the commit that wrote that text. A new schema migration of the store adds its row to `SCHEMA_RELEASES` in `apps/quadratique/cli/src/upgrade/mod.rs`, with the release that will ship it. The tests of `quadratique-cli` fail until both are there.

## Verification

Verify each change against what it must do. Do not hunt for edge cases until a reviewer finds nothing: a new reviewer always finds a new edge case, and each fix adds code that the next reviewer attacks. These checks run on this machine, before review. They are not CI.

1. **Acceptance checks first.** Before you write code, write down what done means as checks that run: tests, or commands with the output that they must give. Each check comes from the issue's acceptance or from what the user asked for. Two checks apply to each change: the change adds no duplication, and a change that deletes a test names the check that still covers each removed assertion.
2. **Design before code.** For a change that crosses a function boundary or more than one part (server, command line, web app, catalog), sketch at least two designs that differ in their shape, not in details. Choose the one that needs the least code.
3. **No comments.** Before review, run [`no-comments`](.agents/skills/no-comments/SKILL.md) on the change.
4. **Verify against the checks.** An agent that did not write the code runs the change as a user would, on the parent commit and on the head, and gives `PASS`, `PASS+NOTES` or `FAIL` for each check. Green CI is not a verdict. For any change with a user-facing UI or CLI surface, also run [`verify-quadratique`](.agents/skills/verify-quadratique/SKILL.md), inspect every captured screenshot with your own eyes, fix any visual defect found, and attach/embed the inspected visual proof (screenshots and/or video) in the hand-off.
5. **An adversarial pass, only when the change needs it.** Most changes need only the verifier of step 4. When you run it, give the diff, the issue and what the user asked for to a panel of two or three different models, in parallel and one time, with Codex among them. Each reviewer tries to break the change. A finding has the command that it ran, the output, and how that output breaks what was asked. Leave out style, and risks that need a future change. When two models find the same failure, it is likely real.
6. **Triage each finding.** Fix it, or dismiss it with a reason. Dismiss a finding that needs an unusual setup that no user is likely to have. Then check only the diff of the fixes, one time.
7. **Attack the premise.** When two fixes rest on the same premise, stop. Write the premise down, and test it before you write another fix.
8. **Encode what repeats.** When the same manual step or the same fix comes back, make a script, a test or a Moon task do it, in its own pull request.
9. **Hand off.** Before the hand-off, an agent that did not write the code checks the whole change for duplication; triage its findings as step 6 says. Then hand off the pull request with the result of each check, each finding, and what you fixed or dismissed, and why. List each document that the change updates (`README.md`, `apps/quadratique/README.md`, `docs/`, the skill), and the search you ran to find them, or say why none needed it.

Give each round of work to a new subagent, with the full scope in its brief: what the user asked for, the acceptance checks, the earlier findings, and the branch.

## Windows

Windows is not supported yet. When something breaks only on Windows (a build, a lint, a test, the Windows CI job), do not fix it: create an issue with `--milestone "Windows support"` that names the failure and the run, and go on. A failure only in the Windows CI job does not block a merge.
