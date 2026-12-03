We use Quadratique for issues: every task is an issue there. Use the `quadratique` skill (`.agents/skills/quadratique/SKILL.md`) for anything about tasks.

## Branches and pull requests

- One branch and one worktree per issue: `git worktree add .worktrees/<branch> -b <branch> main`. Never work on `main`.
- Titles are semantic, `type: subject` (`feat`, `fix`, `docs`, `test`, `chore`, …; `!` for a breaking change). The pull request becomes the squash commit on `main`.
- Open the pull request with `gh pr create --base main`. Its body ends with `Refs: <issue id>`.
- When the work splits into layers that a reviewer can read one at a time, use `gh stack` (see `.agents/skills/gh-stack`): one issue, one branch and one pull request for each layer, in one worktree. Each layer's pull request is based on the layer below it. Open the layers' pull requests with `gh stack submit`, never `gh pr create`: a pull request that `gh pr create` opens is not in the stack on GitHub.
- Merge a stack with `gh stack merge <top pull request> --yes --squash`, never one layer with `gh pr merge`: GitHub does not merge one pull request of a stack by itself.
- Merge only after the human accepts it: `gh pr merge <number> --squash --auto` merges it once the required Linux and macOS checks pass. Those checks are not strict, so a branch needs no rebase just because `main` moved; rebase (with `--force-with-lease`) only to resolve a conflict.
- A merge ends with `main` and `origin/main` at the same commit. Then remove the worktree.

## No code for earlier releases

Quadratique supports only its current release: people upgrade the command line, the server, the web app and the skill together. Never add code that detects, talks to, or imports from an earlier release: an older server or control version, an earlier file layout, or data a browser kept. The only upgrade paths are the store's schema migrations and `init` replacing an earlier skill text.

When a rename changes what the store holds (a table, a column, a value), a schema migration renames it in the store too, so the store's names match the code's. Never keep an old name in the store to avoid a migration.

## The skill

A change to the Quadratique skill (`apps/quadratique/skill/quadratique/SKILL.md`) passes the quiz in `apps/quadratique/skill/quiz.md` before review.

## Windows

Windows is not supported yet. When something breaks only on Windows (a build, a lint, a test, the Windows CI job), do not fix it: create an issue with `--milestone "Windows support"` that names the failure and the run, and go on. A failure only in the Windows CI job does not block a merge.
