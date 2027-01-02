# Board view

The board displays one column per workflow status in workflow order, allowing humans to scan issue density, due dates, milestones, assignees, and claims, and move cards by keyboard or drag-and-drop.

## Sub-features

- `board-1440-fit` renders all 7 default workflow columns fully in viewport at `1440×900` without horizontal overflow.
- `board-narrow-scroll` keeps columns legible and horizontally scrollable below `1440px` or with >7 columns.
- `board-card-hierarchy` shows status icon, issue id, priority bars, title, milestone, due state, assignee, and active claim cleanly without overlapping or clipping.
- `board-move` moves a card between columns via `Shift+L`/`Shift+H` or drag-and-drop and persists across reload and list view.
- `board-themes` maintains readable contrast in both light and dark color schemes.

## How to get to it (user POV)

- Click the `Board` link in the top view switch from any project or `All projects`.
- Press `Mod+B` from a list view.
- Navigate directly to `/projects/<KEY>/board` or `/all/board`.

## Driving it with playwright-cli / verify-ui.mjs

Preconditions:

- Isolated server running with a seeded project containing issues across `Backlog`, `Todo`, `In progress`, `In review`, `Merged`, `Done`, and `Canceled`.
- Browser paired via `PAIR_LINK` and showing status `Live`.

- **Open 1440×900 board.** Resize to `1440×900` and click `role=link[name="Board"]`. All 7 column regions (`Backlog` through `Canceled`) appear in order and `Done` and `Canceled` fit 100% inside the viewport (`boundingBox.x + width <= 1440`).
- **Verify dark theme.** Emulate `colorScheme: "dark"` (or run `verify-ui.mjs`) and capture `board-dark-1440.png`. Surfaces, cards, column counters, and badges stay crisp and high-contrast.
- **Verify narrow scroll.** Resize to `1024×768` and confirm `.board` has `scrollWidth > clientWidth` while column titles and cards remain uncrushed; capture `board-1024.png`.
- **Keyboard move.** Press `j` to focus a card in `Todo`, press `Shift+L`, confirm it moves into `In progress`, reload, and confirm persistence.
- **Proof.** Capture and inspect `board-light-1440.png`, `board-dark-1440.png`, and `board-1024.png`.

## Gotchas

- `e2e/board.e2e.ts` enforces `toBeInViewport({ ratio: 1 })` on `Done` and `Canceled` at `1440×900`; widening column minimums beyond `(100% - 6 * gap) / 7` breaks this invariant.
- Unpaired browser sessions show only the pairing sentence until the `#pair=` link is visited once.
