# language: en
#
# Workflow:  W21 - End-of-day close, reconciliation and period lock
# Priority:  P0 (a day that closes wrong is a month that reports wrong)
# Fixture:   A normal day: 34 patients, 21,480 USD in production, 9,120 USD in patient payments,
#            three insurance checks posted, two cards settlements.
# How to run: close a day, then try to change yesterday without anyone noticing.

@P0 @financial @close @workflow-21
Feature: End-of-day close and period lock

  The front desk closes the day under time pressure, at the end of a long day, with a patient
  waiting. The system has to make the correct close the easy one.

  Background:
    Given the practice "Cedar Ridge Family Dental" closes its day at 17:30
    And the signed-in user is the office manager

  @smoke
  @W21-01
  Scenario: Produce a day sheet that reconciles
    Given the day's production, patient payments, insurance payments and adjustments are posted
    When the office manager runs the day sheet
    Then it shows charges, payments by tender type, adjustments and net production
    And the totals equal the sum of the underlying transactions
    And it can be printed or exported for the daily deposit

  @W21-02
  Scenario: Reconcile the deposit against posted payments
    Given the card processor settled 6,240.00 USD and the practice posted 6,255.00 USD in card payments
    When the office manager reconciles the deposit
    Then the 15.00 USD difference is shown explicitly
    And a reason must be recorded before the day can be closed
    And the discrepancy appears on a variance report rather than being absorbed silently

  @W21-03
  Scenario: Block a close with unposted work
    Given two insurance checks are sitting unposted and one claim was never submitted
    When the office manager attempts to close the day
    Then the close is blocked or warns with the specific items listed
    And each item links to the record that needs attention
    And the manager can close with an override that names the outstanding items and the owner

  @W21-04
  Scenario: Lock a closed period
    Given yesterday's day was closed
    When a staff member tries to edit a payment from yesterday
    Then the edit is refused
    And a correction can be posted today with today's date and a reference to the original entry
    And the original entry remains visible in the audit history

  @W21-05
  Scenario: Reopen a day with authorization and evidence
    Given a payment was posted to the wrong patient yesterday
    When the office manager reopens the day
    Then the reason for reopening is recorded with the manager's identity
    And the correction is logged separately from the original posting
    And the reopening is visible on a management exceptions report

  @W21-06
  Scenario: Close the month with an insurance reconciliation
    Given the month has 312 claims submitted and 268 remittances posted
    When the month is closed
    Then the report shows claims submitted, paid, denied and still outstanding
    And insurance AR ties to the aging report
    And patient statements for the month can be generated from the closed period

  @W21-07
  Scenario: Recover the truth after a staffing change
    Given the previous office manager left without documenting the close process
    When the owner reviews the last three months
    Then each day's close shows who closed it and when
    And any reopen events and overrides are listed
    And a discrepancy can be traced to the specific transaction and the user who entered it
