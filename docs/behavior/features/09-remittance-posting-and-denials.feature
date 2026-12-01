# language: en
#
# Workflow:  W9 - Remittance posting, denial management and reconciliation
# Priority:  P0
# Fixture:   Claim for D2740 (fee 1,450, allowed 1,180) and D2950 (fee 350, allowed 285) on tooth 14.
#            Allowed total 1,465.00. Payer pays 50 percent: 732.50. Write-off total 335.00.
#            Patient responsibility 732.50.
# How to run: post a real 835 file and check the ledger line by line.

@P0 @insurance @remittance @workflow-09
Feature: Remittance posting and denial management

  Posting is where the money either lands correctly or quietly disappears into an adjustment
  nobody questions. The test is whether a remittance can be posted without arithmetic by hand and
  whether an underpayment surfaces on its own.

  Background:
    Given a completed crown and buildup claim for 1,800.00 USD in fees on tooth 14
    And the payer allows 1,465.00 USD and pays 732.50 USD at 50 percent coinsurance
    And the signed-in user is the billing coordinator

  @smoke
  @W9-01
  Scenario: Auto-post an electronic remittance to the patient ledger
    Given an 835 remittance arrives for the crown claim
    When the remittance is posted
    Then the ledger shows a contractual write-off of 335.00 USD
    And an insurance payment of 732.50 USD
    And a patient responsibility of 732.50 USD
    And the claim is closed
    And the patient balance equals 732.50 USD with no manual calculation

  @W9-02
  Scenario: Detect an underpayment against the contracted fee
    Given Delta Dental's contracted allowed amount for D2740 is 1,180.00 USD
    When a remittance pays 690.00 USD and reports an allowed amount of 1,180.00 USD
    Then the system flags a 42.50 USD variance from the expected 50 percent coinsurance
    And the variance is placed on a payer variance worklist with the claim and the contract reference
    And the claim is not closed as fully paid

  @W9-03
  Scenario: Turn a denial into a tracked task
    Given a claim for D4341 is denied with reason "documentation not submitted"
    When the denial is posted
    Then a task is created with the patient, claim, denial reason and appeal deadline
    And the task is assigned to a role, not to an individual's memory
    And the denial reason is stored as a code plus the payer's plain-language description
    And the denial can be reported by reason to find repeat offenders

  @W9-04
  Scenario: Handle a partial payment correctly
    Given a 1,465.00 USD claim is paid at 400.00 USD with 300.00 USD marked patient responsibility
    When the remittance is posted
    Then the remaining 765.00 USD stays open on the claim
    And the patient responsibility is transferred to the ledger without duplicating the open balance
    And the claim does not show as paid in full

  @W9-05
  Scenario: Post a recoupment or negative remittance
    Given a payer recoups 120.00 USD from a previously paid claim
    When the negative remittance is posted
    Then the ledger shows a negative insurance payment with the recoupment reason
    And the patient's balance is recalculated rather than left understated
    And the adjustment appears in the month it was posted, not backdated silently

  @W9-06
  Scenario: Bill the secondary payer after the primary pays
    Given the primary paid 732.50 USD of a 1,465.00 USD allowed amount
    And the patient has secondary coverage that pays 50 percent of the remaining balance
    When the secondary claim is submitted and paid
    Then the secondary payment of 366.25 USD is posted
    And the patient responsibility is reduced to 366.25 USD
    And the ledger history shows both payers and the order in which they paid

  @W9-07
  Scenario: Find cash that never made it to a patient
    Given 3 remittances were posted this week
    When the office manager runs the unapplied and unmatched payment report
    Then every payment is either matched to a claim or listed as unapplied with the reason
    And the total posted insurance payments equal the total of the remittance files received
    And a payment posted to the wrong patient can be reversed with a full audit trail

  @W9-08
  Scenario: Reconcile the deposit at the end of the day
    Given the day's patient payments were 4,215.00 USD across card, cash and check
    When the office manager closes the day
    Then the closing report separates payments by tender type
    And it shows any difference between posted payments and the deposit amount
    And the close cannot be completed while an unresolved difference exists without a recorded explanation

  @W9-09
  Scenario: Do not treat a predetermination response as a payment or a denial
    Given a payer returns a remittance line with claim status 25, predetermination pricing only
    When the remittance is posted
    Then the line is recorded as a predetermination response, not as a paid claim
    And it is not recorded as a denial
    And the linked treatment plan is updated with the approved amounts
    And the patient ledger is unchanged
