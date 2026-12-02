# language: en
#
# Workflow:  W22 - Staff tasks and follow-up ownership
# Priority:  P1 (every follow-up needs a clear owner, due date, and completion history)
# Fixture:   An active practice day with front desk, clinician, and owner roles and patients.
# How to run: create a task, reassign or snooze it, watch overdue lists, and complete it.

@P1 @operations @tasks @workflow-22
Feature: Staff tasks and follow-up ownership

  Front desk and clinical coordinators track callbacks, insurance checks, lab follow-ups,
  and office reminders as explicit, owned, audited tasks instead of sticky notes.

  Background:
    Given the practice "Cedar Ridge Family Dental" is open for the day
    And the signed-in user is front desk staff

  @smoke
  @W22-01
  Scenario: Create a patient-linked task with due date, priority, and assignee
    Given a patient is selected
    When the front desk user creates an urgent task assigned to themselves with a due date
    Then the task appears in My Tasks with its priority, due date, and patient link
    And opening the patient from the task shows the open task on the Patient card

  @W22-02
  Scenario: Reassign a task, snooze an overdue task, and view the overdue worklist
    Given an overdue task and an upcoming task are assigned to the front desk user
    When the front desk user reassigns the upcoming task to another staff member
    Then the reassigned task moves out of My Tasks and shows the new owner in All Office Tasks
    When the front desk user snoozes the overdue task until tomorrow
    Then the snoozed task leaves the Overdue tab and appears under Snoozed
    And remaining overdue tasks appear in both the Overdue tab and the Overdue tasks worklist report

  @W22-03
  Scenario: Complete a task with a note, inspect history, reopen it, and enforce read-only permissions
    Given an open task linked to a patient
    When the front desk user completes the task with a completion note
    Then the task leaves open and overdue views
    And the completion note and who completed it appear in Completed tasks and on the Patient card
    When the front desk user reopens the completed task
    Then the task returns to open views
    And a read-only user without patient.edit can view tasks but cannot create or mutate them
