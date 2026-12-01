# language: en
#
# Workflow:  W7 - Predetermination and prior authorization
# Priority:  P1 (P0 for any practice doing implants, ortho, bridges or full-mouth cases)
# Fixture:   Practice rule: predetermination required for any planned treatment above 500 USD
#            per patient per phase. Payer responses expire after 12 months.
# How to run: send a real predetermination for a three-unit bridge and follow it to the claim.

@P1 @insurance @predetermination @workflow-07
Feature: Predetermination and prior authorization

  On a 6,000 USD case, an unconfirmed predetermination is not paperwork. It is the difference
  between a case the patient can afford and a write-off the practice eats.

  Background:
    Given the practice "Cedar Ridge Family Dental" requires predetermination above 500 USD
    And 12 month expiry is configured for payer responses
    And the signed-in user is the treatment coordinator

  @smoke
  @W7-01
  Scenario: Generate a predetermination request from a treatment plan
    Given a plan for teeth 12 to 14 includes D6740, D6750 and D6751 totalling 4,850 USD
    When the coordinator creates a predetermination request
    Then the request contains the planned codes, tooth numbers, surfaces and fees
    And it attaches the radiographs and a narrative
    And it records the date sent, the payer and the submitted amount
    And the plan status changes to "awaiting predetermination"

  @W7-02
  Scenario: Track the payer response as structured data
    Given a predetermination was submitted to Delta Dental on 2026-11-03
    When the response arrives approving 3,100 USD with a 50 percent coinsurance on the pontic
    Then the response is recorded with the approved amount, the patient portion and the expiry date
    And the treatment plan is updated to show the approved figures next to the estimated figures
    And the coordinator can see which line items were reduced and why

  @W7-03
  Scenario: Convert an approved predetermination into a claim
    Given a predetermination was approved for D2740 on tooth 14 at 590 USD
    When the crown is seated and the procedure is completed
    Then the claim is created from the completed procedure
    And the system links the claim to the predetermination reference
    And a warning appears if the completed code, tooth or fee differs from what was approved

  @W7-04
  Scenario: Handle an expired approval
    Given a predetermination was approved on 2025-10-01 and expires on 2026-10-01
    When the patient schedules the crown on 2026-11-15
    Then the system flags the approval as expired before the appointment
    And it offers to resubmit rather than presenting the old approval as current

  @W7-05
  Scenario: Do not let an unapproved large case slip through
    Given a plan for a full upper arch of implants totals 18,400 USD
    When the coordinator tries to book the surgical appointment without a predetermination
    Then the system warns that the practice rule requires predetermination above 500 USD
    And the appointment can only proceed with a manager override that records a reason
    And the case appears on an exceptions report

  @W7-06
  Scenario: Work the outstanding predetermination list
    Given 14 predeterminations are outstanding with payers
    When the coordinator opens the predetermination aging report
    Then each request shows days outstanding, payer and amount
    And requests past the payer's stated turnaround are highlighted
    And the report links directly to the patient and the plan so follow-up takes one click
