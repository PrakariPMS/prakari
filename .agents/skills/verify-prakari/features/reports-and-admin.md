# Reports, worklists, and prakari-admin CLI

Reports and worklists provide live financial, production, clinical, and security tables in a shared keyboard-driven card with period/filter controls, drill-down, patient jump, and CSV export; `prakari-admin` provides on-box backup, export, and practice configuration inside the container.

## Sub-features

- `reports-index` opens `Control+Space t` showing only reports permitted for the signed-in role.
- `production-drill` opens Production (`t p`), drills into a provider row (`Enter`), and returns (`Backspace`).
- `worklists-open` opens `Control+Space g w` (such as Unconfirmed `u` or Predeterminations `q`) and jumps to a patient (`o`).
- `report-csv-export` exports a report as CSV (`x` or `GET /api/reports/<name>?format=csv`) and logs it in `exports` (`t x`).
- `admin-cli` runs `prakari-admin` subcommands (`backup`, `export`, `lab`, `holiday`) inside the isolated container.

## How to get to it (user POV)

- Press `Control+Space t` on any screen to open the Reports menu, then press a report letter (`p` Production, `i` AR aging, `x` Exports, `q` Predeterminations, `l` Close history).
- Press `Control+Space g w` to open the Worklists menu.
- Inside an open Report card, press `j`/`k` to move rows, `Enter` to drill, `Backspace` to return, `t` period, `f` filter, `o` open patient, `x` export CSV, `p` print, or `Esc` to close.
- Run `prakari-admin <subcommand> --db <path> ...` on the server host/container.

## Driving it with verify-prakari

Preconditions:

- Demo container is healthy (`doctor --run-id "$RUN_ID"` returns `DOCTOR PASS`).
- Browser is signed in as `Office manager` (`find role button click --name "Office manager" --exact`) for financial/security reports (or `Treatment coordinator` / `Billing` for `predeterminations`).

- **Open Production report.** Press `Control+Space t p`. Run `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" press 'Control+Space'`, `... press 't'`, `... wait '[data-testid="command-menu"]'`, `... press 'p'`, and `... wait '[data-testid="report-card"]'`. `[data-testid="report-title"]` reads `Production` with `[data-testid="report-table"]`, totals, and definitions.
- **Drill into a provider row and return.** Press `Enter` on a highlighted provider row (`... press 'Enter'`, `... wait '[data-testid="report-card"][data-drilled="true"]'`), then press `Backspace` (`... press 'Backspace'`, `... wait '[data-testid="report-card"][data-drilled="false"]'`). Drill lines match the provider row and Backspace restores the summary.
- **Export CSV and verify audit.** Press `x` on the open report card (or call `api --run-id "$RUN_ID" '/api/reports/production?format=csv'`). CSV text returns matching screen rows and `Control+Space t x` lists the export in `Exports` (when signed in with `security.audit_view`).
- **Verify `prakari-admin` inside a `--mode db` container.** Launch a `--mode db` run (`launch --run-id "$DB_RUN" --mode db`), run `.agents/skills/verify-prakari/scripts/verify-prakari admin --run-id "$DB_RUN" export --db /var/lib/prakari/practice.sqlite --to /var/lib/prakari/exports/check`, and verify exit code `0` plus `dictionary.md` and `reconciliation.txt` inside the container.
- **Proof.** Capture report snapshot and screenshot. Run `mkdir -p "$ARTIFACTS/reports-and-admin"`, `... snapshot > "$ARTIFACTS/reports-and-admin/production.aria.txt"`, and `... screenshot "$ARTIFACTS/reports-and-admin/production.png"`.

## Gotchas

- Report index visibility is strictly permission-gated: roles without `report.financial` never see financial reports and direct `GET /api/reports/<name>` returns `404` (with a `denied` audit row).
- `prakari-admin` operates on `--db <file>`, not an in-memory `--demo-every-day` server; always use `--mode db` when verifying `prakari-admin` commands.
- `prakari-admin export` requires `--to` to be a new or empty directory inside the container.
