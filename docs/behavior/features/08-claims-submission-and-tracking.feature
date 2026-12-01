# language: en
#
# Workflow:  W8 - Claim creation, scrubbing, submission and tracking
# Priority:  P0
# Fixture:   Dr. Rao, NPI 1234567890, group NPI 0987654321, tax ID on file.
#            Delta Dental PPO timely filing is 90 days from date of service.
#            Completed treatment: D2740 on tooth 14 (1,450 fee, 1,180 allowed) and
#            D2950 on tooth 14 (350 fee, 285 allowed).
# How to run: complete the procedures in the chart and follow the claim to the payer.

@P0 @insurance @claims @workflow-08
Feature: Claim creation, scrubbing, submission and tracking

  Most denied dental claims are not denied on clinical grounds. They are denied because a tooth
  number was missing, a narrative was absent, a code did not exist on the date of service, or the
  claim went out after the filing deadline.

  Background:
    Given the practice "Cedar Ridge Family Dental" bills Delta Dental PPO electronically
    And the signed-in user is the billing coordinator

  @smoke
  @W8-01
  Scenario: Create a claim from completed clinical procedures
    Given Dr. Rao completed D2740 and D2950 on tooth 14 for a Delta Dental PPO patient on 2026-11-10
    When the claim is generated
    Then the claim includes both codes with tooth number 14 and the surface for the buildup
    And it includes the treating dentist NPI, billing entity NPI, tax ID and place of service 11
    And it includes the subscriber and patient identifiers exactly as verified with the payer
    And the claim total equals the sum of the procedures less the contractual write-off

  @W8-02
  Scenario: Block a claim that is missing the tooth number
    Given D2740 is posted without a tooth number
    When the billing coordinator submits the claim
    Then the scrubber stops the claim before transmission
    And it names the tooth number field as the reason
    And the claim can be corrected on the same screen without recreating it

  @W8-03
  Scenario: Require documentation for scaling and root planing
    Given D4341 is completed on all four quadrants
    When the claim is generated
    Then the scrubber requires a quadrant designation for each procedure
    And it requires a narrative or periodontal chart attachment per the payer rule
    And the claim cannot be transmitted until the attachment is linked

  @W8-04
  Scenario: Reject a code that was not valid on the date of service
    Given a CDT 2027 code is used on a claim with a 2026-11-10 date of service
    When the claim is scrubbed
    Then the system rejects the code as not effective for that date
    And it suggests the code that is valid for the date of service

  @W8-05
  Scenario: Warn before missing a payer filing deadline
    Given the payer's filing limit is configured as 90 days from the date of service
    And a procedure was completed on 2026-03-02 and never billed
    When the coordinator tries to submit the claim on 2026-09-15
    Then the system warns that the claim is 197 days old and outside the payer's filing limit
    And it requires an override with a reason before submission
    And the claim appears on an aged unbilled report going forward

  @W8-06
  Scenario: Batch submission with per-claim acknowledgment
    Given 40 claims are queued for submission
    When the batch is transmitted
    Then each claim shows a payer acknowledgment status of accepted or rejected
    And rejected claims show the payer's rejection code and description in plain language
    And accepted claims move to an awaiting payment status with the submission date

  @W8-07
  Scenario: Keep acknowledgment separate from adjudication
    Given a claim received a positive acknowledgment last week
    When the coordinator reviews the claim
    Then the claim is described as acknowledged, not approved
    And no payment is expected or posted on the strength of the acknowledgment alone
    And a claim that was rejected at acknowledgment is listed as never having entered adjudication

  @W8-08
  Scenario: Submit a claim with an attachment
    Given a crown claim requires a pre-operative radiograph
    When the coordinator attaches the image and submits the claim
    Then the attachment is transmitted or made retrievable by the payer through the clearinghouse
    And the claim records which attachment was sent
    And a missing attachment produces a visible failure rather than a silent one

  @W8-09
  Scenario: Generate the secondary claim from the primary remittance
    Given Delta Dental paid 732.50 USD on a 1,465.00 USD allowed amount
    And the patient has secondary coverage through Aetna
    When the primary remittance is posted
    Then a secondary claim is created automatically for the remaining patient liability
    And it carries the primary payer's paid amount and allowed amount
    And it does not include the contractual write-off as a billable charge

  @W8-10
  Scenario: Resubmit a denied claim as a corrected claim
    Given a claim was denied because the wrong tooth number was submitted
    When the coordinator corrects tooth 14 to tooth 15 and resubmits
    Then the resubmission is marked as a replacement claim, not a duplicate
    And the original denial, the correction and the resubmission are linked in one history
    And the resubmission date drives the appeal and filing clocks

  @W8-11
  Scenario: Track claim status without calling the payer
    Given 25 claims have been awaiting payment for more than 21 days
    When the coordinator runs a claim status check
    Then each claim shows the payer's current status and last action date
    And claims in process, pended for information, or denied are separated into worklists
    And the status history is retained rather than overwritten

  @W8-12
  Scenario: Move an attachment through more than one channel
    Given a payer does not accept attachments inside the 837D claim
    When the coordinator sends a periapical image and a narrative with the claim
    Then the system can route the attachment through the practice's attachment service
    And it records which channel was used for which payer
    And when the payer supports the HIPAA adopted attachment transaction, the same attachment can be sent as a standard electronic attachment instead
    And a failed attachment transmission is visible as a failed claim, not as a sent claim
