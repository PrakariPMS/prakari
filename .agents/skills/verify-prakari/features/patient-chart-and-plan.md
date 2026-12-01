# Patient chart and treatment plan

The patient chart displays a patient's odontogram, periodontal exam tab, clinical banner, and phased treatment plan card, and lets clinicians record new planned items via the quick line and accept or decline items with confirmation.

## Sub-features

- `chart-open` opens a patient's chart (such as Marisol Vega `C-1001`) from the Day Book.
- `chart-tabs` switches between the odontogram (`Chart`) and periodontal (`Perio`) tabs.
- `plan-card` renders phased plan items, totals, lab status, and predetermination status.
- `quick-line-plan` adds a planned procedure via the bottom quick line (`Space`) with live preview and Undo toast.
- `plan-decision` accepts or declines open plan items (`Control+Space r a` / `r d`) with price confirmation.

## How to get to it (user POV)

- Sign in as a clinical or coordinator role (`Dr. Naomi Abernathy`, `Hannah Brooks, RDH`, or `Treatment Coordinator`).
- Select a patient via `/` and open their chart via `Control+Space p v` (or click a visit's chart action on the Day Book).
- Focus the quick line on the chart by pressing `Space` outside an input, type a line such as `plan 14 d2740`, and press `Enter`.
- Press `Control+Space r a` to accept or `Control+Space r d` to decline open plan items.

## Driving it with verify-prakari

Preconditions:

- Demo container is healthy (`doctor --run-id "$RUN_ID"` returns `DOCTOR PASS`).
- Browser is signed in as `Dentist` (`find role button click --name "Dentist" --exact`, Dr. Naomi Abernathy — holds `chart.view`, `chart.record`, `plan.write`, `patient.view`).

- **Open Marisol Vega's chart.** Search `Marisol`, select her, and open the chart. Run `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" press '/'`, `... wait '[data-testid="menu-filter"]'`, `... keyboard type 'Marisol'`, `... wait --text 'Marisol Vega'`, `... press 'Enter'`, `... press 'Control+Space'`, `... press 'p'`, `... press 'v'`, and `... wait '[data-testid="chart"]'`. The chart renders with `[data-testid="chart-board"]`, `[data-testid="plan-card"]`, and `[data-testid="quick-line"]`.
- **Inspect PlanCard and Perio tab.** Switch to Perio and back to Chart. Run `... click '[data-testid="perio-tab"]'`, verify perio content is visible, then `... click '[data-testid="chart-tab"]'`. Both clinical views load with zero console errors.
- **Record a planned item via quick line.** Focus the quick line, enter a planned restoration, and commit. Run `... click '[data-testid="quick-line"]'`, `... fill '[data-testid="quick-line"]' 'plan 19 d2740'`, `... press 'Enter'`, and `... wait '[data-testid="chart-toast"]'`. The chart toast confirms `Recorded:` with an Undo control and `[data-testid="plan-card"]` lists the new `#19` item.
- **Confirm persistence.** Reload the page (`... reload` and `... wait '[data-testid="plan-card"]'`). The new `#19` planned item remains on `[data-testid="plan-card"]`.
- **Proof.** Capture ARIA snapshot and screenshot. Run `mkdir -p "$ARTIFACTS/patient-chart-and-plan"`, `... snapshot > "$ARTIFACTS/patient-chart-and-plan/chart.aria.txt"`, and `... screenshot "$ARTIFACTS/patient-chart-and-plan/chart.png"`. Both artifacts identify Marisol Vega's chart and the persisted `#19` plan item.

## Gotchas

- `Stock Front Desk` and `Billing` do not hold `chart.view`; opening a chart with those roles is dimmed/refused by design.
- Bare `Space` focuses the quick line only when focus is outside inputs and not on a Perio grid cell.
- Plan acceptance/decline requires explicit confirmation (`Enter` on the confirm row); always assert the resulting `[data-testid="plan-item"]` `data-state` after confirmation.
