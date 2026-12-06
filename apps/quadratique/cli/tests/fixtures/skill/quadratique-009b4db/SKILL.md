---
name: quadratique
description: Work with Quadratique, the issue tracker of this repository. Use before a session changes any file, when turning a plan or a PRD into issues, when picking, claiming or implementing work, when asking for a review, and after a merge.
---

# Quadratique

Quadratique holds every task of this repository as an issue: what to do, who holds it, on which branch, and how it ended. Run `quadratique` from the worktree where the work happens: it reads the project, the branch and the worktree from there. Answers are JSON: one issue under `issue`, a list under `items`. This skill names the commands of the usual path; `quadratique instructions` lists them all, for a command that is not here.

When a command or a tool answers that no Quadratique server runs, start it yourself: run `quadratique server start`, or call the MCP tool `server.start`, with no other input. Then run the command again. Never give it `--foreground`.

## Issues, links and statuses

An issue is one branch and one pull request. Work that needs another pull request is another issue.

Links between issues:

- `quadratique create ... --parent P` (later: `quadratique issue update --parent P`): the issue is a part of P. P is not ready while one of its parts is open; its own pull request, when it needs one, comes after its parts. An issue that blocks P also blocks each part.
- `quadratique issue link --issue A --kind blocks --target B`: B is ready only when A is done or canceled.
- `quadratique create ... --stackedOn A` (later: `quadratique issue link --issue B --kind stacked-on --target A`): B's branch starts from A's branch. B is ready when A is in review, for a caller whose branch contains A's branch. B goes to `merged` only after A. B is not ready while A is before review or canceled.
- `quadratique create ... --discoveredFrom A`: records that the issue was found during A. It changes nothing else.
- A link that makes a loop is refused with `Cycle`, and the `create` that asked for it creates nothing. For example, an issue cannot be stacked on its own parent: the parent waits for the part, and the part's branch starts from the parent's.

Which one, for new work: `--stackedOn A` when it builds on A's branch; `--parent P` when it is a part of P (both together, except on P itself); `--discoveredFrom A` only for found work that no `--parent` or `--stackedOn` ties to A.

Statuses, in the default workflow (a project can rename them):

1. `todo`: ready to start. `claim` moves it to `in-progress`, and the claim is yours.
2. `in-progress`: `finish` moves it to `in-review`, and the claim stays yours.
3. `in-review`: when a commit with `Refs: ABC-12`, or the claim's branch with commits made after the claim, lands on the default branch, Quadratique moves the issue to `merged` and ends the claim. A `Refs:` commit does this in every status, also before `finish`. Thus put `Refs:` only on the pull request that completes the issue.
4. `merged`: the work is on the default branch. What moves it on is the project's `checks` move, in `moves` of its workflow (`quadratique project list`):
   - `checks: "done"` (the default): when every check of the commit that landed the issue on the default branch passes, Quadratique moves the issue to `done` and adds the commit and the runs to its evidence. Quadratique reads the checks from GitHub, with the signed-in `gh`. A check that fails leaves the issue in `merged`, with a note that names the commit and the failed run. Checks that still run leave it in `merged` until they end. Only that commit counts: a later commit on the default branch moves nothing. When that commit has files in `.github/workflows`, the issue waits until GitHub Actions has run for it; when it has no workflow files and no checks, the issue moves at once.
   - `checks` that names a later step, such as `staging` in `merged`, `staging`, `production`, `done`: Quadratique moves the issue to that step the same way. You move it through the steps after it.
   - no `checks` move: the issue stays in `merged` until you move it.

An issue nobody will do goes to `canceled`. `release` by the holder ends the claim and moves the issue back to `todo`; another agent's `release` of an issue in review frees the claim and leaves the status.

## Before a session changes anything

The session's work has an issue before any file changes.

1. The issue the human names comes first.
2. Otherwise `quadratique issue list --claim mine`: your session's claims; act on each from any worktree. Read its notes, a reviewer may have sent it back.
3. Otherwise the first of `quadratique ready` that fits the task. When none fits, create one with `quadratique create --title "<the outcome>" --description "<what, why>" --acceptance "<checkable criteria, one per line>"` and tell the human its id.

## From a plan or a PRD to issues

One issue per change that can be reviewed and merged on its own, written for an implementer who never saw the conversation: `quadratique create --title "<the outcome>" --description "<what, why, the plan's path>" --acceptance "<checkable criteria, one per line, with the command that proves each>" --priority <1 urgent to 4 low>`.

Group the parts of a large outcome under one issue with `--parent`. Order them with `blocks` when B starts only after A is done, or `stacked-on` when B builds on A's branch. A decision only the human can make is its own issue (`--assignee '{"kind":"human"}'`) that blocks what depends on it. Done when every part of the plan has an issue, `quadratique ready` lists exactly what can start now, and the human has the ids.

## Implementing an issue

1. Create the branch and worktree as `AGENTS.md` says. From inside it: `quadratique claim --issue ABC-12`, which prints the whole issue with its `revision`. On `Held`, take another.
2. Work to the acceptance criteria. Notes for the next person: `quadratique issue update --issue ABC-12 --revision <revision> --notes "..."`; on `Stale`, `quadratique show --issue ABC-12` and write again. Other work you find: check `quadratique issue list --text "words"`, then `quadratique create --title "..." --description "..." --acceptance "..."` with `--stackedOn ABC-12` when it builds on this branch, else `--discoveredFrom ABC-12`: it is an issue of its own, with its own branch. When you cannot know the outcome yet, the acceptance says what must be known or decided for the issue to be done.
3. Commit with `Refs: ABC-12` as the last line: this branch is the pull request that completes ABC-12. A pull request's body carries the same line: a squash merge may keep only that body.
4. `quadratique finish --issue ABC-12 --evidence "..."`: per acceptance criterion the command and what it printed, and the commit. The issue is now in review and still yours. Repeat `--issue` to finish several at once: the answer lists them under `items`; a refusal is `NotFinished`, which changes none.
5. Ask for the review as `AGENTS.md` says, with the issue, the branch and the evidence.
6. While it waits, you may go on with the next issue on a branch from this one: create it with `--stackedOn ABC-12` (or link an existing one with `quadratique issue link --issue ABC-13 --kind stacked-on --target ABC-12`), then claim it from that branch. If ABC-12 goes back to work, keep your claim on ABC-13 and merge ABC-12's new commits into your branch before you go on.

## After the review

- Changes requested: first `quadratique issue update --issue ABC-12 --revision <revision> --status in-progress`, so the board shows you at work. Then change, commit, `finish` with the new evidence, and ask again.
- Accepted: merge as `AGENTS.md` says; after a merge on GitHub, `git fetch`. Quadratique sees the merge and moves the issue to `merged`, which gives it a new `revision`. `quadratique show --issue ABC-12` waits up to 2 seconds for the repository: while it still says review, run it again; if it stays there, it waits for an issue it is stacked on to merge (nothing to do), or the commit on the default branch lacks `Refs: ABC-12`: tell the human. Then look at the project's workflow (`quadratique project list`):
  - With a `checks` move: do nothing more. Quadratique moves the issue when the checks of its landing commit pass. If no workflow runs for that commit (path filters, `[skip ci]`), the issue stays in `merged`: move it by hand.
  - Without a `checks` move: when the default branch's checks pass, or at once when it has none, `quadratique issue update --issue ABC-12 --revision <revision from that show> --status done`.
  - A check failed: the issue stays in `merged` with a note that names the run. Read the note, and fix the failure in a new issue, or rerun the check when it failed for a reason outside the code. With a `checks` move, the issue moves when every check of its landing commit passes.
- A claim left by an agent that ended: for feedback, add a note. In review, any agent may free it: `quadratique release --issue ABC-12 --reason "..."`. In progress, only its holder's session or the human may: ask one of them.

## Importing issues from another system

`quadratique issue import --source <name> --issues - < issues.json` keeps the issues of another system, such as a linter or an error tracker, in Quadratique: each issue it gives has a `key` there; a new key becomes an issue, an imported key updates its issue, and a complete import finishes the issues whose key is gone. `--issues -` reads the JSON array from standard input; give it that way, because a large import does not fit in one command-line argument. `quadratique issue import --help` describes the rest. The MCP tools do not offer the import.

## Blocked

With a human in the session, ask there. Unattended, create the question as an issue for the human that blocks yours, then `quadratique release --issue ABC-12 --reason "..."`.

An issue assigned to the human moves only when what the human said to you in this session about it settles its acceptance without interpretation: `quadratique issue update --issue ABC-12 --revision <revision> --status done --humanWords "<their words, quoted>" --confidence high`. Otherwise ask the human.
