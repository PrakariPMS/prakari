# language: en
#
# Workflow:  W5 - Eligibility and benefits verification
# Priority:  P0 (every estimate, every claim and every patient conversation depends on it)
# Fixture:   Delta Dental PPO is in network. Aetna DPPO is out of network for Dr. Ortega.
#            Typical plan: 1,500 USD annual maximum, 50 USD deductible, 100% diagnostic and
#            preventive, 80% basic, 50% major, 2 prophies and 1 bitewing set per 12 months.
# How to run: use a test patient on a real plan and compare the screen to the payer portal.

@P0 @insurance @eligibility @workflow-05
Feature: Insurance eligibility and benefits verification

  A benefits breakdown is only useful if it is structured, dated and attached to the patient it
  belongs to. Free-text notes copied from a phone call cannot drive an estimate.

  Background:
    Given the practice "Cedar Ridge Family Dental" is in network with Delta Dental PPO
    And the signed-in user is the insurance coordinator

  @smoke
  @W5-01
  Scenario: Verify benefits electronically and store the result
    Given a patient has an appointment in 3 days with Delta Dental PPO
    When the coordinator requests eligibility for that appointment
    Then the response is stored against the patient and the appointment
    And the stored benefits include annual maximum, amount used, deductible, remaining deductible, coverage percentages by category and frequency limitations
    And the record shows the payer name, response date, and the payer's reference or trace number
    And the coordinator can see the raw response for audit purposes

  @W5-02
  Scenario: Fail visibly when the payer does not return usable benefits
    Given the payer returns "eligibility confirmed" without benefit amounts
    When the coordinator runs verification
    Then the appointment is flagged "benefits not confirmed" rather than "verified"
    And the system creates a task to verify by phone or portal
    And no estimate is presented to the patient as final until the gap is closed

  @W5-03
  Scenario: Separate what electronic verification can and cannot confirm
    Given a patient needs a bridge on tooth 19 and an implant on tooth 30
    When eligibility is verified electronically
    Then the system records the annual maximum, deductible and coinsurance it did receive
    And it shows the plan questions it could not answer, such as missing tooth clause, waiting periods, pre-existing conditions and alternate benefit provisions
    And those open questions are attached to the treatment plan rather than assumed away

  @W5-04
  Scenario: Detect that coverage changed since the last visit
    Given a patient was verified as Delta Dental PPO active on 2026-05-01
    When the patient returns on 2026-11-10 and verification reports the plan terminated 2026-09-30
    Then the system shows both the prior and current verification results with dates
    And the appointment is flagged as self-pay until new coverage is confirmed
    And the prior verification remains in the record as history

  @W5-05
  Scenario: Choose the right fee schedule from network status
    Given Dr. Rao is in network with Delta Dental PPO at an allowed fee of 1,180 USD for D2740
    And Dr. Ortega is out of network with Aetna, whose UCR allowance is 1,320 USD for the same code
    When a crown is planned for a Delta patient with Dr. Rao
    Then the estimate uses the Delta contracted fee of 1,180 USD
    When the same crown is planned for an Aetna patient with Dr. Ortega
    Then the estimate uses the UCR fee and does not create a contractual write-off

  @W5-06
  Scenario: Verify a whole day in one batch
    Given 24 patients are scheduled tomorrow
    When the overnight batch verification runs
    Then each appointment is marked verified, failed, or not supported by the payer electronically
    And failures are grouped into a single worklist with the payer and reason
    And the batch result is dated so staff know how fresh the data is

  @W5-07
  Scenario: Handle a capitation (DHMO) plan correctly
    Given a patient is enrolled in a DHMO plan with a monthly capitation payment to the practice
    When the patient is scheduled for a prophy and a composite
    Then the system applies the DHMO fee schedule, where covered procedures are zero to the patient
    And the claim is generated as a capitation encounter rather than a fee-for-service claim
    And the patient is not billed for a covered procedure

  @W5-08
  Scenario: Re-verify when the patient arrives with a new card
    Given a patient arrives with an unfamiliar card from a different payer
    When the coordinator scans the card at check-in
    Then the new plan can be verified without overwriting the prior coverage record
    And the coverage effective date determines which plan applies to today's date of service

  @W5-09
  Scenario: Track the annual maximum the payer will not tell you
    Given the payer's electronic response does not return the amount of annual maximum already used
    When 1,465.00 USD of allowed treatment is completed and paid this benefit year
    Then the system maintains its own accumulator for the patient and the family
    And the next estimate subtracts the accumulated amount from the annual maximum
    And the accumulator can be corrected manually against an EOB, with the correction and its source recorded
    And the estimate states whether the remaining maximum came from the payer or from the practice's own records

  @W5-10
  Scenario: Apply coordination of benefits in the right order
    Given a child is covered by the mother's plan and the father's plan
    And both parents share joint custody with no court decree specifying order
    When the coordinator records both plans
    Then the system applies the birthday rule and identifies the parent with the earlier birthday in the calendar year as primary
    And a Medicaid plan, if present, is placed last
    And the order is shown on the treatment estimate and on the claim
