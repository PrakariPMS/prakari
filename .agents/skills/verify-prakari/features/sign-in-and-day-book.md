# Sign-in and Day Book

Sign-in and Day Book let staff enter the practice under a named role, inspect the day's multi-operatory schedule, open the keyboard-first command menu, find a patient, and sign out cleanly.

## Sub-features

- `demo-sign-in` signs in as a seeded demo role and loads the role's default screen.
- `day-book-schedule` displays the active office's date bar, operatory columns, and scheduled visits.
- `command-menu-open` opens the `Control+Space` root command menu and navigates submenus by one-letter keys.
- `patient-search` finds a seeded patient via `/` or `Find patient` and sets them as the current patient.
- `sign-out` ends the session and returns to the sign-in screen.

## How to get to it (user POV)

- Open Prakari in the browser and pick a role button on the demo sign-in list (or enter login + password in `--mode db`).
- Press `Control+Space` (or click the top-bar Menu control) anywhere on the Day Book to open the root command menu.
- Press `/` or click `Find patient` on the Day Book top bar to search patients.
- Open the account menu (`data-testid="account-button"`) or press `Control+Space q` to sign out.

## Driving it with verify-prakari

Preconditions:

- An isolated demo container is running (`launch --run-id "$RUN_ID" --mode demo`) and `doctor --run-id "$RUN_ID"` returns `DOCTOR PASS`.
- `URL` and `ARTIFACTS` are exported from `launch`.

- **Open sign-in screen.** Navigate to the container URL. Run `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" open "$URL"` and `... wait '[data-testid="demo-roles"]'`. The demo role picker renders with role buttons (`Front desk`, `Dentist`, `Hygienist`, `Billing`, `Treatment coordinator`, `Office manager`, `Owner`, etc.).
- **Sign in as Front desk.** Choose the `Front desk` demo role (`Stock Front Desk`). Run `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" find role button click --name "Front desk" --exact` and `... wait '[data-testid="daybook-bar"]'`. The Day Book header loads with today's date (`[data-testid="date-label"]`) and the scheduled visits grid.
- **Open root command menu.** Press `Control+Space`. Run `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" press 'Control+Space'` and `... wait '[data-testid="command-menu"]'`. The centered Command menu dialog opens titled `Schedule` with single-letter rows (`f` Find patient, `p` Patient, `o` Find opening, `g` Go to, `t` Reports, `d` Day end).
- **Dismiss menu and search patient.** Press `Escape`, then `/` to open patient search, type `Marisol` with real keystrokes, wait for `Marisol Vega`, and select her. Run `... press 'Escape'`, `... press '/'`, `... wait '[data-testid="menu-filter"]'`, `... keyboard type 'Marisol'`, `... wait --text 'Marisol Vega'`, and `... press 'Enter'`. Marisol Vega (`C-1001`) becomes the current patient.
- **Verify session via API.** Read `/api/mode` and check browser console errors. Run `.agents/skills/verify-prakari/scripts/verify-prakari api --run-id "$RUN_ID" /api/mode` and `... browser --run-id "$RUN_ID" errors`. `/api/mode` returns `"mode":"demo"` and `errors` is empty.
- **Proof.** Capture snapshot and screenshot of the loaded Day Book. Run `mkdir -p "$ARTIFACTS/sign-in-and-day-book"`, `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" snapshot > "$ARTIFACTS/sign-in-and-day-book/daybook.aria.txt"`, and `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" screenshot "$ARTIFACTS/sign-in-and-day-book/daybook.png"`. Both artifacts show the Day Book bar, date, and schedule.

## Gotchas

- `GET /api/session` returns HTTP `401` before sign-in; use `GET /api/mode` for unauthenticated liveness checks.
- Roles without `schedule.view` (`Owner`, `Outside accountant`, `Technical support`) do not see the operatory grid; sign in as `Front desk`, `Dentist`, or `Treatment coordinator` for schedule checks.
- Press `Control+Space` (never bare `Space`) to open the root command menu.
- Wait for `[data-testid="daybook-bar"]` after clicking a demo role rather than using a fixed sleep.
- Use `keyboard type` (real keystrokes), not `fill`, inside the `Command menu` filter (`[data-testid="menu-filter"]`), because the menu controller listens to capture-phase keydown events to trigger patient search queries.
