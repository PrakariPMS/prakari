# language: en
#
# Workflow:  W23 - Daily Exceptions hub, custom worklists, and batch outreach
# Priority:  P1 (start-of-day exception triage, custom cohorts, and safe bulk follow-up)
# Fixture:   An active practice day with front desk, clinical, and owner roles, visits, claims, and tasks.
# How to run: open Daily Exceptions, filter by category, resolve exceptions via Take Action, and adjust thresholds.

@P1 @operations @exceptions @workflow-23
Feature: Daily Exceptions hub and Take-Action dispatch

  Staff start the day in one prioritized exception hub grouped into Urgent, Important,
  and FYI sections, jump directly into Take Action to clear exceptions, and admins
  tune severity thresholds per category without code changes.

  Background:
    Given the practice "Cedar Ridge Family Dental" is open for the day

  @smoke
  @W23-01
  Scenario: Open Daily Exceptions, group by severity, filter by category, and clear exceptions via Take Action
    Given the signed-in user is front desk staff
    And an unconfirmed visit and an overdue staff task exist for the office
    When the front desk user opens Daily Exceptions from the rail or command menu
    Then exceptions are grouped into Urgent, Important, and FYI sections with live counts
    And filtering by category narrows the list to that category
    When the front desk user takes action to confirm the unconfirmed visit and complete the overdue task
    Then both resolved exceptions disappear from Daily Exceptions on refresh

  @W23-02
  Scenario: Scope Daily Exceptions by role permissions and reclassify live when an admin updates thresholds
    Given an overdue staff task and open billing exceptions exist in the office
    When a clinical-only hygienist opens Daily Exceptions
    Then billing, claims, payment plan, and integration exceptions are hidden
    And the threshold configuration panel is not offered
    When an owner with office setup permission updates the overdue staff task thresholds
    Then open overdue tasks immediately reclassify into their updated severity section

  @W23-03
  Scenario: Save a custom worklist with chosen columns, reopen it from Worklists, and export CSV
    Given the signed-in user is front desk staff
    When the front desk user opens the Unconfirmed worklist, selects a subset of columns, and saves it as a named worklist
    Then the saved worklist appears in the Worklists picker
    And reopening the saved worklist renders only the selected columns and exports CSV cleanly

  @W23-04
  Scenario: Preview a guardrailed batch action with opted-out patients skipped, enforce batch cap, and execute safely
    Given the signed-in user is front desk staff
    And one patient on the Unconfirmed worklist has an active outreach stop
    When the front desk user opens Batch action and runs dry-run preview for outreach contact logging
    Then the preview displays exact eligible and skipped counts and lists the opted-out patient under skipped reasons
    And when the eligible count exceeds the practice batch size cap the confirm action is blocked with a cap warning
    When the cohort fits within the batch cap and the user confirms execution
    Then eligible patients are logged atomically and the execution summary reports succeeded and skipped counts
