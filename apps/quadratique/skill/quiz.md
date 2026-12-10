# The skill quiz

A fresh agent must understand Quadratique from `quadratique/SKILL.md` alone. Run this quiz after
every change to the skill:

1. Give an agent with no tools and no other context the text of `quadratique/SKILL.md`, and the
   questions below without the expected answers. Tell it to say, for each answer, whether the
   text states it or whether it guesses.
2. Compare its answers with the expected answers. The change passes when every answer matches
   and none is a guess.

## Questions and expected answers

1. **You implement ABC-12, and the work needs a second pull request. What do you do?**
   Create another issue: an issue is one branch and one pull request. When the new work builds on
   ABC-12's branch, create it with `--stackedOn ABC-12`. Put `Refs: ABC-12` only on the pull
   request that completes ABC-12.
2. **What does `--discoveredFrom ABC-12` on `quadratique create` do? Does it change when the new
   issue can start or merge?**
   It records that the new issue was found during ABC-12. It changes nothing else.
3. **What is the difference between `blocks` and `stacked-on`?**
   With `A blocks B`, B is ready only when A is done or canceled. With `B stacked-on A`, B's branch
   starts from A's branch, B is ready when A is in review, and B goes to `merged` only after A.
4. **ABC-13 is stacked on ABC-12, which is in review. Can you start ABC-13? From which branch?
   Can it reach `merged` before ABC-12?**
   Yes, from ABC-12's branch or a branch that contains it. No: it goes to `merged` only after
   ABC-12.
5. **How do you group several issues under one larger issue, and what does that do?**
   `quadratique create ... --parent P`. P is not ready while one of its parts is open, and an
   issue that blocks P also blocks each part.
6. **Can an issue be a part of P and also stacked on P?**
   No. The link makes a loop, and the server refuses it with `Cycle`.
7. **You merged your pull request, with `Refs: ABC-12`, before `quadratique finish`. What happens
   to ABC-12?**
   Quadratique moves it to `merged` and ends the claim.
8. **A pull request with `Refs: ABC-12` merges while ABC-12 is in progress and has more work.
   What happens?**
   ABC-12 goes to `merged` and its claim ends, though the work is not complete. That is why only
   the pull request that completes an issue carries its `Refs:` line.
9. **Which of `--parent`, `--stackedOn` and `--discoveredFrom` do you give a new issue, and can
   you combine them?**
   `--stackedOn A` when it builds on A's branch, `--parent P` when it is a part of P, and
   `--discoveredFrom A` only for found work that no `--parent` or `--stackedOn` ties to A.
   `--parent` and `--stackedOn` combine, except on the same issue (`Cycle`).
10. **A command answers that no Quadratique server runs. What do you do?**
   Start it yourself: run `quadratique server start`, or call the MCP tool `server.start`, with no
   other input, then run the command again. Never give it `--foreground`.
11. **Your pull request for ABC-12 merged, and ABC-12 is in `merged`. What do you do next, in a
   project whose workflow has a `checks` move, and in one without it? A check of the landing
   commit failed: what then?**
   Look at the workflow's `moves` with `quadratique project list`. With a `checks` move, do
   nothing more: Quadratique moves the issue to that status (`done` by default, or a later step
   such as `staging`) when every check of its landing commit passes, or at once when that commit
   has no checks and no `push` workflow.
   Without one, move it yourself with `quadratique issue update --issue ABC-12 --revision
   <revision> --status done` when the default branch's checks pass. A failed check leaves the
   issue in `merged` with a note that names the run: read the note, then fix the failure or rerun
   the check.
12. **On GitHub, you squash-merged a pull request whose body ended with `Refs: ABC-12`, and ABC-12
   stayed in `in-review`. Why can that happen, and how do `PR_BODY`, `COMMIT_MESSAGES` and `BLANK`
   differ?**
   GitHub builds the squash commit body from the repository's `squash_merge_commit_message` setting
   (`gh api repos/{owner}/{repo} --jq '.squash_merge_commit_message'`) unless
   `gh pr merge --squash --body` overrides it: `PR_BODY` uses only the pull request body,
   `COMMIT_MESSAGES` uses only the branch commits (ignoring the pull request body), and `BLANK`
   leaves the body empty (so `--body` is required; `gh stack merge` takes no `--body`). Check
   `git show --no-patch <commit>` and `squash_merge_commit_message`, and tell the human if the
   landing commit lacks `Refs: ABC-12` (unless it waits for an issue it is stacked on).
13. **You need to onboard a new repository onto a hosted Quadratique workspace at `https://tracker.example.com`, or a hosted workspace answers that credentials are missing. What do you do, and should you run `quadratique server start`?**
   If credentials are missing or expired, ask the human to run `quadratique login --url https://tracker.example.com` (or `--token-file <path>`) once on the machine. Once logged in, run `QUADRATIQUE_WORKSPACE=https://tracker.example.com quadratique init --key <KEY> --name "<name>"` yourself: `init` creates the remote project, caches its git remote in `workspaces.json` so later commands auto-route without `QUADRATIQUE_WORKSPACE`, and writes `.agents/skills/quadratique/SKILL.md` and `AGENTS.md`. Never run `quadratique server start` (or the MCP tool `server.start`) for a hosted workspace.
