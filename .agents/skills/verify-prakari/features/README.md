# Prakari verification map

This directory is the maintained source for verifying the user-facing behavior of Prakari inside an isolated Apple Container. Read this index before driving the app, then use the matching feature file as the recipe.

## Baseline preconditions

- Build the Linux/arm64 Apple Container image with `.agents/skills/verify-prakari/scripts/verify-prakari build` whenever Rust, SQL schema, or UI source changed.
- Launch a fresh isolated container with `.agents/skills/verify-prakari/scripts/verify-prakari launch --run-id "$RUN_ID" --mode demo` (or `--mode db` for `prakari-admin` database flows).
- Run `.agents/skills/verify-prakari/scripts/verify-prakari doctor --run-id "$RUN_ID"` and require `DOCTOR PASS` with matching `git_rev`, expected `mode`, HTTP `200` on `/`, and writable `ARTIFACTS`.
- Save all proof files under `/tmp/prakari-verify-artifacts/$RUN_ID/<feature>/` (outside the container).
- Never drive a server or container that was not started for this `$RUN_ID`.

## Driving conventions

- Start every recipe from the baseline demo state unless its preconditions specify `--mode db` or a specific role.
- Prefer Prakari's keyboard shortcuts (`Control+Space`, `/`, single-letter menu keys, `Esc`) and stable handles (`data-testid`, ARIA roles/names) over CSS positions or coordinates.
- Treat every command as literal; keep quoted labels, test IDs, and flags unchanged.
- Drive the browser through `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID"`.
- Drive on-box CLI commands through `.agents/skills/verify-prakari/scripts/verify-prakari admin --run-id "$RUN_ID"`.
- Verify API side effects through `.agents/skills/verify-prakari/scripts/verify-prakari api --run-id "$RUN_ID"`.
- Run `.agents/skills/verify-prakari/scripts/verify-prakari cleanup --run-id "$RUN_ID"` after every pass (including failed attempts). Cleanup removes the container and browser session while retaining all proof artifacts.

## Proof and skip reporting

- Capture the user action and the resulting state, not only the final screen.
- UI proof includes an accessibility snapshot (`snapshot`), a screenshot (`screenshot`), and an empty `errors` check with Prakari UI identity visible.
- CLI proof includes the exact `prakari-admin` command, stdout, stderr, and exit code.
- Mutation proof includes a read-only second view (reopened card/screen or API read-back) proving the stored value persisted.
- Record the feature ID and entry point used with every artifact.
- Report any unreachable path with the attempted command and the unmet precondition (for example missing role permission).
- Do not report a skipped entry point as verified through a different path.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the user-visible behavior. It then uses exactly four H2 sections in this order:

1. `Sub-features` lists short IDs with one line for each behavior.
2. `How to get to it (user POV)` lists every user entry point.
3. `Driving it with verify-prakari` starts with `Preconditions:` and uses labeled bullets pairing each user action with an exact command and observable result.
4. `Gotchas` lists traps that can waste or invalidate a verification run.

Keep implementation details out of the map. Name only user paths, stable handles, required state, commands, and observable proof.

## Features

- [Sign-in and Day Book](./sign-in-and-day-book.md) covers demo role sign-in, Day Book schedule view, `Control+Space` command menu, patient search (`/`), and sign-out.
- [Patient chart and treatment plan](./patient-chart-and-plan.md) covers opening Marisol Vega's chart, odontogram/Perio tabs, quick-line entry, and PlanCard review/decisions.
- [Patient ledger and payments](./ledger-and-payments.md) covers opening the Ledger card, taking a payment by keyboard, balance reconciliation, and Day End deposit.
- [Claims and remittance](./claims-and-remittance.md) covers opening the Claims card, viewing claim lines and statuses, creating/submitting claims, and posting EOBs.
- [Reports, worklists, and prakari-admin CLI](./reports-and-admin.md) covers `Control+Space t` reports, `Control+Space g w` worklists, drill-down, CSV export, and `prakari-admin` inside the container.
