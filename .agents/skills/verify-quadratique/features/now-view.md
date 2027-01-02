# Now view

The `/now` view summarizes everything needing human attention (human assignments and issues waiting for review or merge) alongside every active agent session and its claimed branch/worktree.

## Sub-features

- `now-human-queues` distinguishes named `human:<user>` assignments (`Needs human input` / `Human assignments`) from unnamed single-human mode (`Waits on you` / `Assigned to you`).
- `now-review-queue` lists issues in review/merge with claim holder and branch.
- `now-agents` groups active agent claims by holder with branch, worktree, and relative duration.

## How to get to it (user POV)

- Click `Now` in the left sidebar.
- Press `g` then `m` (or `g` then `i` for waiting).
- Navigate directly to `/now`.

## Driving it with playwright-cli / verify-ui.mjs

Preconditions:

- Seeded workspace with at least one named human assignment, one issue in `in-review`, and one active agent claim.

- **Open `/now`.** Click `role=link[name="Now"]`. Confirm human assignments display `@user` badges, review items show claim holder + branch, and active agent cards show worktree and `since ...`.
- **Open issue from `/now`.** Click an issue link and confirm navigation to `/issues/<ID>`.
- **Proof.** Capture and inspect `now-light-1440.png` and `now-dark-1440.png`.

## Gotchas

- When no named `human:<user>` assignees exist, headings stay `Waits on you` and `Assigned to you` (asserted by `e2e/now.e2e.ts`).
