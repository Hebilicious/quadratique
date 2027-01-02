# List and filters

The list view groups issues with dense scannable rows and lets humans filter by free text, status/category, priority, labels, named human or role assignees, claim state, and readiness, and save reusable views.

## Sub-features

- `list-rows` displays priority, status, issue id, title, labels, milestone, due badge, assignee, and claim inline.
- `list-search` filters across id, title, labels, milestone, assignee, and claim metadata via the search input or `/`.
- `list-assignee-filter` offers `Any human`, each named `human:<user>`, and agent roles in the Assignee select and encodes the filter in the URL query.
- `list-grouping` switches grouping (`Status`, `Priority`, `Milestone`, `Assignee`, etc.) without N+1 detail fetches when summaries carry milestones.

## How to get to it (user POV)

- Click a project or `All projects` in the left sidebar.
- Press `/` to focus search or use the ViewBar dropdowns and menus.
- Navigate directly to `/projects/<KEY>?assignee=human%3A<user>`.

## Driving it with playwright-cli / verify-ui.mjs

Preconditions:

- Isolated server running with issues carrying milestones, due dates (overdue, soon, later, and resolved), labels, and named `human:<user>` assignees.

- **Open list view.** Click `role=link[name="All projects"]` or the project link. Every row shows its metadata cleanly without text collisions.
- **Filter by named human.** Open `role=combobox[name="Assignee"]` and choose `Assigned to <user>`. URL updates with `assignee=human%3A<user>` and only matching rows remain.
- **Search metadata.** Fill `role=searchbox[name="Search"]` with a milestone or label word; matching issues stay visible and `Clear` button appears.
- **Reload persistence.** Reload the page and confirm the filtered URL query restores the same rows.
- **Proof.** Capture and inspect `list-light-1440.png` and `list-filtered-1440.png`.

## Gotchas

- Pressing `/` while an input is focused types `/` instead of focusing search.
- Completed or canceled issues with past due dates must render neutral `Due <date>`, never red `Overdue`.
