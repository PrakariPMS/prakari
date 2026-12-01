# language: en
#
# Workflow:  W4 - Reminders, cancellations, no-shows and waitlist backfill
# Priority:  P0 (an empty chair is revenue that never comes back)
# Fixture:   Reminder cadence 14 days, 3 days, 1 day; two-way text enabled; unconfirmed
#            appointments are flagged 24 hours out; late cancellation fee 75 USD after 24 hours.
# How to run: test with a real phone number and watch what the patient actually receives.

@P0 @reminders @workflow-04
Feature: Reminders, confirmations and waitlist backfill

  A reminder that arrives at the wrong time, or asks the patient to call a number nobody answers,
  costs more than no reminder at all. The test is whether the loop closes without a human
  remembering to check.

  Background:
    Given the practice "Cedar Ridge Family Dental" sends reminders at 14 days, 3 days and 1 day
    And two-way text messaging is enabled
    And the signed-in user is a scheduling coordinator

  @smoke
  @W4-01
  Scenario: Send the configured reminder cadence
    Given a patient has a hygiene appointment on 2026-11-24
    When the reminder schedule runs for that patient
    Then a reminder is sent on 2026-11-10, 2026-11-21 and 2026-11-23
    And each reminder names the practice, date, time and provider
    And each outbound message is logged with the delivery status

  @W4-02
  Scenario: Record a confirmation from the patient's reply
    Given a patient receives a reminder text
    When the patient replies "C"
    Then the appointment is marked confirmed with the reply timestamp
    And no further reminders are sent for that appointment
    And a reply of "2" instead reschedules rather than confirming

  @W4-03
  Scenario: Escalate an unconfirmed appointment
    Given an appointment is not confirmed 24 hours before the visit
    When the confirmation check runs
    Then the appointment appears on an unconfirmed call list for staff
    And the patient receives one final outreach attempt
    And the appointment is not silently left as confirmed

  @W4-04
  Scenario: Offer a cancelled slot to the waitlist automatically
    Given a patient cancels a 10:00 crown seat tomorrow
    And three patients are on the waitlist who need at least 60 minutes with Dr. Rao
    When the cancellation is saved
    Then the system identifies waitlist patients whose needs fit the open time
    And it offers the slot in a defined order
    And the first patient to accept is booked and removed from the waitlist
    And the slot is not double-offered after acceptance

  @W4-05
  Scenario: Apply a late cancellation policy consistently
    Given the practice charges 75 USD for cancellations inside 24 hours
    When a patient cancels 4 hours before a 90 minute appointment
    Then the fee is posted to the ledger as a patient charge with a code and a note
    And the fee is not sent to the insurance carrier
    And the fee can be waived by a manager with a recorded reason

  @W4-06
  Scenario: Require a deposit for a long appointment
    Given the practice requires a 200 USD deposit for appointments longer than 2 hours
    When a patient books a 3 hour implant consultation and surgery
    Then the appointment is held only after the deposit is collected
    And the deposit is applied to the patient's balance at the visit
    And the policy is stated in the confirmation the patient receives

  @W4-07
  Scenario: Measure no-shows without punishing the front desk
    Given 1,000 appointments were scheduled last quarter and 62 were no-shows
    When the office manager opens the no-show report
    Then the no-show rate is 6.2 percent
    And the report can be filtered by provider, appointment type, day of week and patient
    And repeat no-show patients are identifiable for a policy conversation

  @W4-08
  Scenario: Keep outreach compliant
    Given a patient has opted out of marketing messages but not of appointment reminders
    When a recall campaign is sent
    Then that patient receives no marketing message
    And the patient still receives appointment reminders
    And every opt-out is stored with a timestamp and honored across channels
