# language: en
#
# Workflow:  W15 - Laboratory cases and specialist referrals
# Priority:  P1 (P0 for any practice that seats crowns, bridges, dentures or implants)
# Fixture:   Three-unit bridge on teeth 12-14 from an outside lab with a 10 business day turnaround.
#            Lab due date must skip weekends and the Thanksgiving holiday.
# How to run: send a case out, then simulate the lab being late.

@P1 @clinical @labs @referrals @workflow-15
Feature: Laboratory cases and specialist referrals

  A crown that is not back from the lab on the day it is needed turns a 45 minute seat appointment
  into a wasted operatory hour and an unhappy patient. The lab case has to be a tracked object,
  not a note in the chart.

  Background:
    Given the practice "Cedar Ridge Family Dental" works with an outside crown and bridge laboratory
    And the lab's turnaround for a three-unit bridge is 10 business days
    And the signed-in user is a dental assistant or treatment coordinator

  @smoke
  @W15-01
  Scenario: Create a lab case from a crown preparation
    Given the dentist prepares teeth 12, 13 and 14 for a three-unit bridge
    When the assistant creates the lab case
    Then the case records the patient, the teeth, the material, the shade and the prescribing dentist
    And it records the impression or scan date and the method used
    And it shows a due date calculated from the lab's turnaround in business days
    And the case is linked to the seat appointment

  @W15-02
  Scenario: Calculate the due date around non-working days
    Given the case is sent on the Friday before Thanksgiving with a 10 business day turnaround
    When the due date is calculated
    Then weekends and the configured holiday are excluded
    And the due date is shown on the case and on the schedule for the seat appointment
    And attempting to schedule the seat before the due date produces a warning

  @W15-03
  Scenario: Track the case through each stage
    Given the case has been sent to the lab
    When the lab acknowledges receipt and later ships the case
    Then the case records sent, received at lab, shipped and received at practice dates
    And the current stage is visible without opening the chart
    And a case with no stage change for 5 business days appears on an exception list

  @W15-04
  Scenario: Catch a late case before the patient arrives
    Given a case is due today and has not been marked received
    When the assistant runs the daily lab check against tomorrow's schedule
    Then the case appears as overdue with the lab contact and the patient's phone number
    And the seat appointment can be moved or converted to a try-in from the same screen
    And the patient can be notified without leaving the workflow

  @W15-05
  Scenario: Reconcile lab invoices to cases
    Given the lab invoices 780.00 USD for the bridge
    When the invoice is recorded against the case
    Then the case shows the lab cost and the margin against the crown fee
    And a case without an invoice after 30 days appears on a reconciliation list
    And lab costs can be reported by provider, lab and month

  @W15-06
  Scenario: Refer a patient to a specialist with the records attached
    Given the dentist refers the patient to an endodontist for tooth 19
    When the referral is created
    Then the referral records the recipient, the reason, the tooth and the urgency
    And the relevant radiograph, note and insurance details are attached or shared
    And the referral status is tracked as sent, scheduled, completed or lost

  @W15-07
  Scenario: Close the loop on an outgoing referral
    Given the specialist completed the root canal and sent a report
    When the report is filed against the patient
    Then the referral is closed with the completion date
    And the treatment plan is updated to reflect the completed endodontic work
    And open referrals older than 60 days appear on a follow-up list

  @W15-08
  Scenario: Record an incoming referral from another practice
    Given a general dentist refers a patient for an implant consultation
    When the patient is registered
    Then the referring provider is recorded as a structured referral source
    And a consult report can be sent back to that provider
    And the referral counts in the new patient source report
