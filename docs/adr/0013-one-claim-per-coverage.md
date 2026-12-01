# ADR 0013: One claim per coverage, and the write-off waits for the last payer

- Status: Accepted
- Date: 2026-11-16
- Decider: project owner (through the director, PK-534)

## Context

A claim has one coverage, frozen in its `created` event, and one lifecycle. The write-off posts when the claim is adjudicated. About fifteen scenarios need a second payer, denials, corrected claims, partial payment, underpayment and recoupment.

## Decision

1. A claim has exactly one coverage. A second payer is a new claim with `follows_claim_id`. It bills the next payer what the earlier claim left to the patient (patient plus anything left open at close) and never bills the write-off. Its lines account for the procedure fee less what earlier payers paid, so its EOB restates the procedure's write-off.
2. A corrected claim is a new claim with `replaces_claim_id`. The old claim closes by a `replaced` event.
3. The lifecycle gains two states, `rejected` (never entered adjudication) and `denied` (adjudicated, pays nothing), with the payer's code, text and, for a denial, the appeal deadline. The table is in `docs/design/claims-cob.md` and `docs/data-model.md`.
4. An EOB may leave an amount open with the payer. The claim then stays `adjudicated` and takes further EOBs against the remainder.
5. A contractual write-off is held, not posted, while a later payer is or will be open, and the held amount is provisional. The last payer's EOB keys its payment and the patient responsibility it states; the final write-off is the fee less all insurance paid less that patient responsibility. It may be above the held amount (the later payer shows a further contractual adjustment) or below it (the later payer pays more than the patient portion; the excess reduces the write-off and never becomes patient credit). It posts once, in one entry, when the last claim of the chain closes. Closing the follow claim without an EOB posts the held amount unchanged. With no later coverage it posts at adjudication, as before.
6. The follow claim is created when the earlier claim closes.
7. The expected payer amount is frozen on the claim line at creation. A variance is computed, not stored.
8. A recoupment is its own money row and journal entry, dated the day it is posted. It is not a negative receipt and not a claim state.
9. The ledger splits a balance three ways: patient owes, awaiting insurance, write-off pending.
10. Per procedure, insurance paid by all payers plus write-off plus patient responsibility equals the fee, each zero or more. A payment that would take insurance paid above the fee is refused. Which allowed fee governs between two in-network plans is not computed: staff key what the EOB says. Not modelled: a per-plan COB method (a secondary's expected amount stays null) and returning money to a secondary that paid above its own allowed fee.

Amended 2026-11-23 (PK-784): decision 9 reads, before a claim is submitted the payer's reserve for a charge is shown apart from the patient's figure as an insurance estimate and a write-off estimate with a basis (Estimate, or Unknown where terms, coverage or a fee are unknown and the whole amount stays with the patient), read from the same function the payment allocation uses; so the ledger splits a balance into patient owes, insurance estimate, write-off estimate, awaiting insurance and write-off pending. The sentences are in `docs/data-model.md` and `docs/design/command-menu.md`.

Amended 2026-11-23 (PK-789): decision 9 reads, after a claim is submitted the patient still owes the frozen line's patient portion, the portion they owed before the claim was submitted, until the EOB replaces it; the insurer's part of the reserve is awaiting insurance and its write-off part stays a write-off estimate. So the ledger splits a balance into the same five amounts in every claim state, from the one receivable split in `src/receipts.rs` (`split_receivables`), whose sentences by state are in `docs/data-model.md` and `docs/design/claims-cob.md` rule 7. The text of W10-03, that a statement "does not demand payment of an amount still in adjudication", is read as the insurer's part. A claim line with no frozen expected amount (unknown terms) still shows all of its open amount as awaiting insurance, and a procedure on a closed claim shows all of its open amount as the patient's.

Amended 2026-11-23 (PK-789, allocation): the payment allocation and applied credit take what the patient owes on each charge from the same receivable split, read for the responsible person who holds each charge's receivable, so the first pass of a patient payment never allocates more to a charge than the ledger says the patient owes on it. A claim that replaces a rejected or denied one re-bills the same payer and is not a follow: it takes the row of its own state and the patient keeps the frozen line's patient portion. While a follow is pending the patient owes nothing on its charges and a payment taken then is filled by the second pass.

Amended 2026-11-16 (director, PK-534): decisions 1 and 5 reworded, 10 added. The first text refused a secondary EOB that paid into the primary's write-off or restated the allowed amount; that is now accepted.

Amended 2026-11-23 (owner, PK-782): decision 5 stands for insurance money, which never becomes patient credit. An EOB line whose write-off plus paid exceeds the charge's open receivable no longer refuses the whole EOB while the patient has payments applied to that charge: `post_eob` moves the patient's excess to patient credit after the biller confirms the figure (`docs/design/claims-cob.md` rule 9). It is refused only when no patient payment is left to move.

Amended 2026-11-24 (director, PK-794): decision 7 reads, the plan estimate, the ledger's reserve, the Claims card, completed chart items, and claim creation (including replacement and draft refreeze) share one definition of what is already used in each benefit year (`benefit_year::used_before`), taken in the order: claim lines first (for the annual maximum, per procedure the larger of standing net carrier payments less recoupments and the frozen `expected_cents` of an active line with no EOB; for the deductible, per procedure the frozen `expected_deductible_cents` of active lines without an EOB, lines with standing net carrier payments, or adjudicated $0-paid lines; each seeded from the latest in-year `benefits_confirmed` verification when one exists and counting work serviced on or after `verified_on`), then unclaimed completed procedures in service-date then plan order (`coverage::unclaimed_year_shares`), then open plan items. At claim creation, replacement and draft refreeze, `expected_cents` and `expected_deductible_cents` are figured per benefit year from `used_before` (leaving out the claimed procedures so refreezing or re-claiming never double-counts them) plus the takes of earlier unclaimed completed procedures sorting before the first claimed one, and apply plan frequency limits (`frequency_limit::reached`, freezing both at 0 when reached and terms are known). Only `expected_cents` and `expected_deductible_cents` on the claim line are frozen (at creation, replacement and draft refreeze); a later verification or plan change never reprices a submitted claim.
- ADA COB guidance: write-offs should not be posted until all plans have paid.
- NAIC Model 120: with two negotiated-fee plans the allowable expense is the highest negotiated fee; COB neither raises nor lowers what the provider agreed to accept.
- Industry COB practice: write-offs are finalized after all claims are adjudicated; a primary write-off is adjusted up or down when secondary payment would take total payments above the fee.
- Industry sources disagree on which allowed fee governs (lowest, highest, or the primary's); the ADA declines to choose.

## Alternatives considered

- **One claim with lines per payer.** Breaks the status column and the frozen payload. Rejected.
- **Post the write-off at the primary and reverse it if the secondary changes it.** Produces the phantom credit W6-08 forbids. Rejected.
- **Create the secondary at the primary's adjudication.** A claim with a remainder would then share its procedures with a second active claim. Rejected.
- **A negative receipt for a recoupment.** The schema forbids non-positive receipts and allocations, and the rule protects every other read. Rejected.

## Consequences

- The schema is edited directly (ADR 0003). After the first release the states, the event names and payload keys, the meaning of a follow line's `fee_cents` (fee less earlier payers' payments), and the claim a write-off line is tied to are all expensive to change.
- A secondary EOB may raise or lower the held write-off. An insurance payment above the fee cannot be keyed.
- A write-off line is tied to the earlier claim up to the amount that claim held and to the follow claim for anything above it. Reports read the payer from the line; a reduction shows as a smaller write-off on the earlier payer, not a negative line.
- Money owed back to a secondary that paid above its own allowed fee has no posting path.
- A posted EOB still cannot be corrected from either side. That needs its own decision (C18). The patient credit an EOB displaced is never moved back by a later recoupment or correction; the biller applies or refunds it.
