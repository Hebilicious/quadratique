# Issue detail and Markdown

Issue detail renders structured descriptions, acceptance criteria, notes, and evidence as XSS-safe Markdown with clickable issue keys, alongside editable sidebar properties (status, priority, named human or role assignee, parent, milestone, due date, labels) and live claim state.

## Sub-features

- `detail-markdown` renders h1–h6 headings, unordered/ordered task checklists, fenced/inline code, quotes, pipe tables, safe links, bold/italic (including underscore identifiers), and clickable in-app issue links with zero raw HTML execution.
- `detail-due-milestone` renders milestone pills and due date badges (`overdue`/`soon`/`later`, neutral when completed or canceled).
- `detail-assignee` lists `Nobody`, `You`, known workspace humans, and known agent roles, persisting edits across reloads.
- `detail-peek` opens the side peek from list/board via `Space`.

## How to get to it (user POV)

- Click any issue ID link in the list, board, `/now`, or Markdown body.
- Press `Enter` on a focused card/row, or `Space` to peek.
- Navigate directly to `/issues/<ID>`.

## Driving it with playwright-cli / verify-ui.mjs

Preconditions:

- Seeded issue with rich Markdown (headings, checkboxes, fenced HTML snippet, pipe table, `**QUADRATIQUE_TOKEN**`, and a reference to another issue key like `OBS-2`), milestone, due date, and named human assignee.

- **Open detail.** Click the issue link. Verify topbar breadcrumb shows project name, headings/tables/checkboxes render properly, literal HTML stays escaped text (0 injected `<img>`/`<script>`), and `OBS-2` renders as a clickable `.issue-link`.
- **Follow in-app issue key.** Click the `OBS-2` link inside Markdown; URL navigates to `/issues/OBS-2` without a full reload.
- **Inspect dark & light detail.** Capture both light and dark detail pages (`detail-light-1440.png`, `detail-dark-1440.png`) and inspect with `read_file`.

## Gotchas

- Never use `v-html` or `innerHTML`; raw HTML strings in Markdown must always appear verbatim as text nodes.
- On the full issue page (`mode === 'page'`), the issue ID appears in the topbar `<h1>` rather than duplicated in `.issue-kicker`.
