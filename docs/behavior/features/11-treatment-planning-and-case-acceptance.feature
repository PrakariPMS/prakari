# language: en
#
# Workflow:  W11 - Treatment planning, case presentation and acceptance tracking
# Priority:  P0 (diagnosed but unscheduled treatment is the largest pool of latent revenue in a practice)
# Fixture:   Three phase plan: phase 1 SRP four quadrants and re-evaluation, phase 2 crown on 14,
#            phase 3 implant on 30. Phase totals 980.00, 1,180.00 and 2,690.00.
# How to run: present a plan, accept part of it, decline part of it, and audit what the system says happened.

@P0 @clinical @treatment-plan @workflow-11
Feature: Treatment planning and case acceptance

  A treatment plan is a clinical document, a financial document and a sales document at the same
  time. If the system cannot say what was presented, what was accepted and what is still
  unscheduled, the practice is guessing about its own pipeline.

  Background:
    Given the practice "Cedar Ridge Family Dental" treats an adult patient with periodontal disease
    And the patient has a 1,500.00 USD annual maximum with 400.00 USD remaining and the deductible met
    And the signed-in user is the dentist or treatment coordinator

  @smoke
  @W11-01
  Scenario: Build a phased plan with tooth-specific procedures
    Given the dentist diagnoses generalized moderate periodontitis and a fractured cusp on tooth 14
    When the dentist adds D4341 to all four quadrants, D2740 on tooth 14 and D6010 on tooth 30
    Then the plan groups the procedures into phases with a sequence and a target date for each phase
    And each procedure carries a tooth number, the applicable CDT code and the practice fee
    And the plan total is shown for the whole case and for each phase

  @W11-02
  Scenario: Show the patient their responsibility phase by phase
    Given phase 1 totals 980.00 USD with 80 percent coverage and 150.00 USD of annual maximum remaining
    When the coordinator presents phase 1
    Then the plan shows the insurance estimate, the contractual write-off and the patient portion per phase
    And the annual maximum remaining is applied to the phase, not spread across the whole case
    And the plan states what happens to later phases once the annual maximum is exhausted

  @W11-03
  Scenario: Record what the patient actually accepted
    Given the patient accepts phase 1 and phase 2 and defers phase 3
    When the coordinator records the decision
    Then phase 1 and phase 2 are marked accepted with the acceptance date
    And phase 3 is marked deferred with a follow-up date and a reason
    And the accepted dollar amount is 2,160.00 USD and the deferred amount is 2,690.00 USD

  @W11-04
  Scenario: Keep acceptable alternatives visible
    Given tooth 30 can be treated with an implant, a bridge or an extraction
    When the dentist records all three options
    Then the plan shows each option with its own fee and expected longevity note
    And the patient's chosen option is recorded as the one accepted
    And the declined options remain in the record for the consent discussion

  @W11-05
  Scenario: Count case acceptance the same way twice
    Given 40,000.00 USD of treatment was presented last month
    And 22,000.00 USD was accepted, of which 18,000.00 USD has been scheduled
    When the office manager opens the case acceptance report
    Then the report shows presented, accepted and scheduled amounts separately
    And the acceptance rate is 55 percent on a dollar basis with the formula stated on the report
    And the same report can show acceptance by patient count rather than dollars

  @W11-06
  Scenario: Produce the unscheduled treatment list
    Given 26 patients have accepted treatment that has not been scheduled
    When the office manager opens the unscheduled treatment report
    Then each patient appears with the treatment value, the date accepted and the assigned follow-up owner
    And the total unscheduled value is shown
    And the list can be filtered by provider, procedure type and days since acceptance

  @W11-07
  Scenario: Do not let a frequency limitation become a surprise
    Given the patient had a crown on tooth 14 five years ago and the payer replaces crowns once in 10 years
    When the dentist plans a new crown on tooth 14
    Then the plan shows that the payer will deny the replacement for frequency
    And the estimate shows the full fee as a patient responsibility
    And the patient-facing estimate explains why insurance will not pay

  @W11-08
  Scenario: Convert an accepted plan into scheduled visits
    Given phase 1 is accepted
    When the coordinator schedules phase 1
    Then the appointments are created from the plan with the correct appointment types and durations
    And the procedures remain linked to the plan rather than becoming orphan charges
    And completing the procedures updates the plan status automatically

  @W11-09
  Scenario: Accepting every offered item is refused whole when one can no longer be accepted
    Given the coordinator has chosen all of the offered plan items and the confirmation shows their total
    And one of those items was completed since the list was read
    When the coordinator confirms
    Then the system refuses with the sentence that the plan item is already completed
    And none of the items in the request is accepted, including those that could have been
    And the plan shows the items that are still open
    And choosing again offers only the items that are still open with their own total

  @W11-10
  Scenario: An item declined elsewhere while the confirmation is showing is still accepted
    Given the coordinator has chosen one plan item and the confirmation is showing
    And someone else declines that item
    When the coordinator confirms
    Then the item is accepted, because a declined item can be accepted
    And no refusal is shown

  @W11-11
  Scenario: A decision whose fee or patient portion changed since it was shown is refused and nothing is recorded
    Given the coordinator has chosen one plan item and the confirmation shows its fee and its patient portion
    And the patient's coverage changed so that the patient portion is different
    When the coordinator confirms
    Then the system refuses with the sentence that the fee or estimate changed since it was shown
    And the item is neither accepted nor declined and no estimate is stored for it
    And the plan shows the item with the current figures
    And choosing the item again shows the current figures and confirming then accepts it

  @W11-12
  Scenario: Declining is refused for a changed figure in the same way as accepting
    Given the coordinator has chosen to decline one plan item and the confirmation shows its figures
    And the fee for that procedure changed
    When the coordinator confirms
    Then the system refuses with the sentence that the fee or estimate changed since it was shown
    And no decline is recorded for the item

  @W11-13
  Scenario: A decision that carries the figures it was shown is accepted when nothing changed
    Given the confirmation shows an item's fee and its patient portion
    And the chart has a fee schedule override or a secondary coverage
    When the coordinator confirms
    Then the item is accepted and no refusal is shown
    And the figures sent are the ones the plan shows for the item

  @W11-14
  Scenario: A figure that was shown as none and now exists is not a change
    Given the plan shows an item with no fee because no fee schedule lists its code
    And a fee is then entered for that code
    When the coordinator confirms the decision
    Then the item is accepted and no refusal is shown

  @W11-15
  Scenario: Repeating a decision that was already recorded gives the first answer even though the figures changed
    Given the coordinator's accept or decline of an item was recorded
    And the fee or the patient portion of that item has changed since
    When the same request is sent again
    Then the system returns the answer of the first request
    And no second decision is recorded for the item
