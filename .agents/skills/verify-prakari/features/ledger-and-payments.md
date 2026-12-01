# Patient ledger and payments

The patient ledger displays charges, insurance pending amounts, payments, write-offs, and patient balance, and lets front desk or billing staff collect payments by tender type and record Day End deposits.

## Sub-features

- `ledger-open` opens the current patient's Ledger card with balance summary and chronological ledger rows.
- `payment-take` records a patient payment by tender (`Card`, `Cash`, `Check`, `HSA`, `Financing`) with confirmation and updates the balance.
- `ledger-persistence` shows the posted payment row and reduced balance after closing and reopening the Ledger card.
- `day-end-deposit` opens `Control+Space d d` as Office Manager to reconcile undeposited funds.

## How to get to it (user POV)

- Sign in as `Stock Front Desk`, `Billing`, or `Office Manager`.
- Select a patient via `/` and open their ledger via `Control+Space p l`.
- Press `p` inside the open Ledger card to take a payment, `s` for statement/print, or `Esc` to close.
- Press `Control+Space d d` (Office Manager) for Day End deposit.

## Driving it with verify-prakari

Preconditions:

- Demo container is healthy (`doctor --run-id "$RUN_ID"` returns `DOCTOR PASS`).
- Browser is signed in as `Front desk` (`find role button click --name "Front desk" --exact`, or `Office manager` for deposit steps).

- **Select patient and open Ledger card.** Search `Marisol` via `/`, select her, and open the ledger. Run `.agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" press '/'`, `... wait '[data-testid="menu-filter"]'`, `... keyboard type 'Marisol'`, `... wait --text 'Marisol Vega'`, `... press 'Enter'`, `... press 'Control+Space'`, `... press 'p'`, `... press 'l'`, and `... wait '[data-testid="ledger-card"]'`. The Ledger dialog opens showing `[data-testid="ledger-name"]` and `[data-testid="ledger-header"]`.
- **Record a payment.** Press `p` on the Ledger card, choose `Card` (`c`), type `25.00`, confirm with `Enter`. Run `... press 'p'`, `... wait '[data-testid="command-menu"]'`, `... press 'c'`, `... keyboard type '25.00'`, `... press 'Enter'`, `... wait '[data-testid="menu-confirm"]'`, and `... press 'Enter'`. `[data-testid="ledger-receipt"]` confirms the payment and `[data-testid="ledger-header"]` reflects the updated balance.
- **Confirm persistence.** Close the Ledger card (`... press 'Escape'`) and reopen it (`... press 'Control+Space'`, `... press 'p'`, `... press 'l'`, `... wait '[data-testid="ledger-card"]'`). The `$25.00` payment row remains visible in `[data-testid="ledger-row"]`.
- **Proof.** Capture ARIA snapshot and screenshot. Run `mkdir -p "$ARTIFACTS/ledger-and-payments"`, `... snapshot > "$ARTIFACTS/ledger-and-payments/ledger.aria.txt"`, and `... screenshot "$ARTIFACTS/ledger-and-payments/ledger.png"`. Both show Marisol Vega's Ledger card, updated header balance, and the posted `$25.00` payment row.

## Gotchas

- The Ledger card owns the keyboard while open: press `p` directly (without `Control+Space`) to start Take payment, and `Esc` to close.
- A payment requires explicit confirmation before posting; do not stop at the amount step.
- Day End deposit (`d d`) requires `money.deposit` (`Office Manager`); `Stock Front Desk` sees it dimmed.
