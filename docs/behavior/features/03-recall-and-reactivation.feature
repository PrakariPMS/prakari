# language: en
#
# Workflow:  W3 - Hygiene recall and patient reactivation
# Priority:  P0 (recall is the practice's annuity; hygiene is typically a quarter or more of production)
# Fixture:   1,850 active patients. Hygiene intervals: 6 months for healthy adults, 3-4 months for
#            periodontal maintenance, 9-12 months for low-risk adults, 6 months for children.
#            Reactivation threshold: no visit in 18 months.
# How to run: seed the due list from existing data, then test the rules that decide who is due.

@P0 @recall @workflow-03
Feature: Hygiene recall and patient reactivation

  Recall is not one report. It is a set of per-patient rules that decide who is due, who is
  overdue, who has already booked, and who has quietly left the practice.

  Background:
    Given the practice "Cedar Ridge Family Dental" tracks 1,850 active patients
    And the recall rules are 6 months for adult prophy, 3 months for periodontal maintenance, 6 months for children and 12 months for low-risk adults
    And the signed-in user is the hygiene coordinator

  @smoke
  @W3-01
  Scenario: Build a due list that respects each patient's interval
    Given a healthy adult had a prophy on 2026-02-10 with a 6 month interval
    And a periodontal maintenance patient was last seen on 2026-08-01 with a 3 month interval
    And a low-risk adult was last seen on 2025-10-15 with a 12 month interval
    When the coordinator opens the hygiene recall due list for 2026-11-10
    Then the periodontal patient is due
    Then the low-risk adult is not yet due
    And the healthy adult becomes due on 2026-08-10 and is shown as 3 months overdue

  @W3-02
  Scenario: Exclude patients who already have a future appointment
    Given a patient is overdue for hygiene and has a prophy booked on 2026-12-02
    When the coordinator runs the due list
    Then that patient does not appear as needing to be contacted
    And the patient still appears in a separate view of patients with future appointments

  @W3-03
  Scenario: Distinguish "not scheduled" from "declined"
    Given a patient was told they are due and said they will call later
    When the coordinator records the contact outcome as "will call"
    Then the patient stays on the due list with the contact date and outcome
    And a patient who explicitly declined recall is removed from outreach but not deleted
    And the practice can report both groups separately

  @W3-04
  Scenario: Handle a perio patient whose interval changes
    Given a patient was on a 6 month interval
    And the dentist documents a new diagnosis of moderate periodontitis and sets a 3 month interval
    When the recall system next calculates due dates
    Then the patient's next due date is recalculated from the diagnosis date, not the last prophy
    And the reminder and recall code reflect periodontal maintenance rather than adult prophy

  @W3-05
  Scenario: Assign recall patients to the right hygienist
    Given a patient has seen hygienist Kim for the last four visits
    When the patient is booked from the recall list
    Then the appointment defaults to Kim's column
    And the patient can still be booked with another hygienist without losing the preference

  @W3-06
  Scenario: Reactivate patients who have left
    Given a patient's last completed visit was 2024-12-01 and no future appointment exists
    When the coordinator runs the reactivation list for 18 months inactive
    Then the patient appears with last visit date, last provider, lifetime production and unscheduled treatment value
    And the patient is excluded if they have moved, died or asked not to be contacted, with a stored reason

  @W3-07
  Scenario: Measure recall performance honestly
    Given 210 hygiene appointments were completed last month
    And 180 of those patients left with a future hygiene appointment
    When the office manager opens the hygiene reappointment report
    Then the reappointment rate is 85.7 percent
    And the report states the denominator it used for that calculation
    And the number can be traced to a list of the individual appointments

  @W3-08
  Scenario: Do not lose patients who cancel their recall visit
    Given a patient cancels a hygiene appointment two days before the visit
    When the cancellation is recorded with reason "schedule conflict"
    Then the patient returns to the recall due list immediately
    And the patient is offered the next available hygiene openings
    And the lost production is shown on the day the appointment was cancelled

  @W3-09
  Scenario: Recall a patient whose insurance changed
    Given a patient on a 6 month recall switched from Delta Dental to Cigna last month
    When the recall reminder is generated
    Then the reminder is generated normally
    And the appointment is flagged for eligibility verification before the visit
