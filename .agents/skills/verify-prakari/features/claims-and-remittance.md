# Claims and remittance

The Claims card lets billing staff inspect submitted, acknowledged, denied, and adjudicated insurance claims, create new claims from unclaimed procedures, post EOB remittances, and record payer refusals or recoupments.

## Sub-features

- `claims-open` opens the current patient's Claims card with claim history, line breakdown, and status notes.
- `claims-navigate` moves across claims with `j`/`k` and updates the highlighted claim detail panel.
- `claims-eob` posts an EOB on a submitted/acknowledged claim with `e` (refusing invalid lines such as `allowed < paid`).
- `claims-recoup` records an insurance recoupment on a paid claim line with `b` and reflects it on the Ledger card.

## How to get to it (user POV)

- Sign in as `Billing` (or `Dr. Naomi Abernathy` / `Office Manager` where permitted).
- Select a patient with seeded claims (such as Marisol Vega `C-1001` or Cora Kovacs `C-1030`) via `/`.
- Open the Claims card via `Control+Space p c`.
- Use card keys `j`/`k` to select a claim, `n` new claim, `s` submit, `e` post EOB, `r` payer refused, `c` close, `b` payer took money back, and `Esc` to close.

## Driving it with verify-prakari

Preconditions:

- Demo container is healthy (`doctor --run-id "$RUN_ID"` returns `DOCTOR PASS`).
- Browser is signed in as `Billing` (holds `claim.view`, `claim.prepare`, `claim.adjudicate`, `claim.post_payment`).

- **Open Claims card for Cora Kovacs.** Find `Cora` via `/` and open Claims. Run `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" press '/'`, `... wait '[data-testid="menu-filter"]'`, `... keyboard type 'Cora'`, `... wait --text 'Cora Kovacs'`, `... press 'Enter'`, `... press 'Control+Space'`, `... press 'p'`, `... press 'c'`, and `... wait '[data-testid="claims-card"]'`. The Claims dialog opens showing `[data-testid="claims-name"]` and `[data-testid="claim-row"]` entries.
- **Inspect claim detail and status note.** Read `[data-testid="claim-detail"]` and `[data-testid="claim-line"]`. The acknowledged claim displays `Acknowledged, not approved` in `[data-testid="claim-status-note"]` and its frozen fee/allowed/expected columns.
- **Verify Claims API matches UI.** Authenticate as Billing (`01JD0000000000000000000014`) via `verify-prakari api` and read `/api/patients/<patient_id>/claims`. The JSON payload matches the claim status and line amounts rendered on screen.
- **Proof.** Capture ARIA snapshot and screenshot. Run `mkdir -p "$ARTIFACTS/claims-and-remittance"`, `... snapshot > "$ARTIFACTS/claims-and-remittance/claims.aria.txt"`, and `... screenshot "$ARTIFACTS/claims-and-remittance/claims.png"`. Both show the Claims card, claim status note, and line table.

## Gotchas

- `Billing` intentionally lacks `chart.view`; do not try to open the clinical chart while signed in as `Billing`.
- While the Claims card is open, card keys (`j`, `k`, `e`, `s`, `r`, `b`, `c`, `n`) are pressed directly without `Control+Space`.
- An EOB line must balance (`write_off + paid + patient + open == owed`) and have `allowed >= paid`; violating either returns HTTP `409` with a plain-English toast.
