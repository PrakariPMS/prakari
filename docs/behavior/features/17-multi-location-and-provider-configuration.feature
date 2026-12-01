# language: en
#
# Workflow:  W17 - Multi-location and multi-provider configuration
# Priority:  P2 for a single office today, P0 the day a second location opens
# Fixture:   Two locations: Cedar Ridge Main and Cedar Ridge North. Dr. Rao works at both.
#            Main bills under group NPI A and North under group NPI B with different tax IDs.
#            Delta Dental pays a different fee schedule at each location.
# How to run: configure the second location and try to produce a wrong claim or a wrong report.

@P2 @administration @multi-location @workflow-17
Feature: Multi-location and multi-provider configuration

  Practices grow by adding a second location long before they think of themselves as a group. The
  system either supports that natively or it forces duplicate patient records and a spreadsheet to
  hold the truth.

  Background:
    Given the practice operates two locations under separate billing entities
    And Dr. Rao is credentialed at both locations
    And the signed-in user is the practice administrator

  @W17-01
  Scenario: Keep one patient record across locations
    Given a patient was treated at Cedar Ridge Main last year
    When the patient books at Cedar Ridge North
    Then the same patient record is used, with the full clinical and financial history
    And the appointment is attributed to the North location
    And no duplicate patient record is created

  @W17-02
  Scenario: Apply the location's fee schedule and billing entity
    Given Delta Dental allows 1,180 USD for D2740 at Main and 1,240 USD at North
    When a crown is completed at North
    Then the North fee schedule applies
    And the claim carries the North group NPI and tax ID
    And the write-off is calculated from the North allowed amount

  @W17-03
  Scenario: Schedule a provider across two locations without conflicts
    Given Dr. Rao is booked at Main on Monday and Tuesday and at North on Thursday
    When the coordinator tries to book Dr. Rao at Main on Thursday morning
    Then the system warns that the provider is scheduled at another location
    And the coordinator can override only if travel time is not required by the practice policy
    And the provider's column at each location reflects only that location's hours

  @W17-04
  Scenario: Report by location and consolidated
    Given both locations completed production last month
    When the administrator opens the production report
    Then the report can be grouped by location, by provider and by provider within location
    And a consolidated total is available
    And inter-location transfers of patients and revenue are visible rather than double counted

  @W17-05
  Scenario: Scope staff permissions to a location
    Given a front desk coordinator works only at North
    When that coordinator signs in
    Then patient records and schedules at Main are not accessible
    And the restriction applies to search results as well as to direct record access
    And an attempt to open a Main record is logged

  @W17-06
  Scenario: Keep provider compensation data straight
    Given Dr. Rao is paid a percentage of collections at each location
    When the monthly provider report is produced
    Then collections are attributed to the location where the service was performed
    And adjustments and refunds reduce the correct provider's collections
    And the report can be exported for payroll without manual allocation

  @W17-07
  Scenario: Add a new location without breaking the existing one
    Given a third location is opened with its own NPI, fee schedules and schedule templates
    When the location is configured
    Then existing locations' fee schedules, templates and reports are unchanged
    And new users can be assigned to the new location only
    And consolidated reporting includes the new location from its first day of operation
