# ADR 0008: Every lifecycle is one explicit transition function

- Status: Accepted
- Date: 2026-11-07
- Decider: project owner

## Context

An audit on 2026-11-07 found no explicit transition table in the core. Each lifecycle (appointment, claim, journal entry, plan item, procedure, finding, perio exam, deactivation, break-glass review) checks the current state in its command functions, appends an event, and lets the projector apply the event whatever the state was. The same rule is repeated in several modules and in the UI. Four bugs followed from this: a claim could be adjudicated without being submitted, a closed claim still blocked clinical corrections, a journal reversal could itself be reversed, and nothing stopped a second charge for one procedure or two procedures completing one plan item.

## Decision

1. Each lifecycle has one state type, one event or action type, and one function `transition(state, event, ctx) -> Result<next state, refusal>`. `ctx` carries only the facts a rule needs, such as the building day or whether a link already exists.
2. Commands call `transition` before they append. The projector calls the same `transition` when it applies an event, so an event the rules refuse cannot change a projection row. Replay folds events through it, so the projection equals replay by construction.
3. The state is stored on the projection row, not derived by scanning events.
4. State names are defined once, in the lifecycle's module. Other modules import them. A schema CHECK lists the allowed values.
5. Reads that a client needs, such as which actions are allowed now, come from `allowed_actions(state, ctx)`, which is derived from `transition`. The UI shows what the core reports and holds no lifecycle rules of its own.
6. `docs/data-model.md` shows each lifecycle as a table of state × event → next state or refusal.
7. Tests enumerate every (state, event) pair for each lifecycle. A property test checks that an action is allowed exactly when `transition` succeeds.
8. A journal entry has no edit action, only reverse: a correction is a new entry that reverses the original.

## Consequences

- A rule change is one edit, and the table test shows its whole effect.
- The projector can now refuse an event. A refusal there is a bug in a command, so it fails loudly instead of being applied.
- The conversion touches most write paths. It is split into one task per lifecycle (PK-175 and the tasks filed with this ADR).
- A plan-version undo is its own transition. `current` with no later event on the plan becomes `dropped`, and the projector removes the row. `dropped` is not a stored status. Supersede and restore do not stand in for that undo. Where a transition reads context, the table test enumerates that context too.

## Amendment 2026-11-16: which state is a lifecycle, and the registry that lists them

- Date: 2026-11-16
- Decider: project owner, on the architect's recommendation (PK-546)

9. **Server test for "is it a lifecycle".** A stored column whose value a command changes and on which a command's acceptance depends is a lifecycle, and decisions 1 to 7 apply in full. A state computed from other stored facts (receipt voided, note signed, lockout, period close, in-force dates) stays derived, but exactly one function derives it, and commands, readers and `allowed_actions` all call that function.
10. **Subsets are predicates.** A set of states used outside the table is a method on the state type with an exhaustive `match` (no `_`). SQL gets the set from `prakari_rules::sql_names::sql_names(State::ALL, State::predicate)`, which returns the quoted list. No status literal appears in SQL outside the lifecycle's module and its projector.
11. **Anything a client acts on has `allowed_actions`.** A lifecycle with no client action says so in the registry.
12. **UI test.** UI state becomes a table in a `.ts` file with a table test when it survives an `await` or a keypress with more than two states, or when it decides who receives a key. Everything else stays local `$state`.
13. **The UI never derives permission to act from a status string.** Status is for labels, colour and grouping. Offering a server action reads `allowed_actions`.
14. **`docs/lifecycles.tsv` lists every machine and every exemption; `scripts/lifecycles` checks it in the gate.**

Leaving derived state derived is correct: storing "voided" beside the journal entry, or "signed" beside two event ids, creates a second fact that can disagree with the first. The cost of derivation is duplicated derivation, and decision 9 removes that.
