# language: en
#
# Workflow:  W18 - Security, access control and audit trail
# Priority:  P0 (HIPAA obligation and the single most common breach finding)
# Fixture:   Roles: owner, dentist, hygienist, front desk, billing, IT administrator.
#            HIPAA Security Rule technical safeguards and 6 year documentation retention.
# How to run: ask for a live audit trail, not a screenshot of a settings page.

@P0 @compliance @security @workflow-18
Feature: Security, access control and audit trail

  A dental record contains more identity theft material than most bank accounts. The test is not
  whether the vendor says HIPAA compliant. The test is whether the system can show who opened
  which record, when, and what they changed.

  Background:
    Given the practice "Cedar Ridge Family Dental" is a HIPAA covered entity
    And the signed-in user is the practice owner acting as security officer

  @smoke
  @W18-01
  Scenario: Enforce role-based access to clinical and financial data
    Given a billing coordinator role exists without clinical permissions
    When a user with that role opens a patient record
    Then insurance, ledger and appointment data is visible
    And clinical notes, perio charts and images are not
    And the system does not reveal the existence of restricted content in search results

  @W18-02
  Scenario: Produce a real audit trail for one patient record
    Given a patient's record was viewed and edited 40 times in the last 30 days
    When the security officer opens the audit log for that patient
    Then each entry shows the user, the date and time, the action and the field changed
    And edits show the prior value and the new value
    And views, prints and exports are logged, not only edits
    And the log cannot be edited or deleted by any user, including an administrator

  @W18-03
  Scenario: Detect a bulk export of patient data
    Given a user exports a list of 1,850 patients at 22:40 on a Sunday
    When the export occurs
    Then the export is logged with the user, record count and fields exported
    And an alert is raised to the security officer above a configured threshold
    And the export cannot be disabled by the same user who performs it

  @W18-04
  Scenario: Require a second factor for remote access
    Given a dentist signs in from a new device outside the practice network
    When the credentials are accepted
    Then a second authentication factor is required
    And the session is recorded with device and location
    And the security officer can review and revoke active sessions

  @W18-05
  Scenario: Lock an unattended workstation
    Given a workstation is left idle at the front desk for 10 minutes
    When the idle timeout is reached
    Then the session locks and requires re-authentication
    And any unsaved clinical entry is preserved or safely discarded with a warning
    And the timeout is configurable within a permitted range

  @W18-06
  Scenario: Handle an emergency access exception
    Given a hygienist needs to view a record outside their normal permissions during an emergency
    When the hygienist uses break-glass access
    Then access is granted only with a recorded reason
    And the access is flagged for review by the security officer
    And the break-glass event appears in the monthly access review

  @W18-07
  Scenario: Revoke access the moment an employee leaves
    Given a staff member is terminated at 9:15
    When the administrator disables the account
    Then active sessions are terminated immediately
    And the account cannot sign in from any device
    And the former employee's historical audit entries remain intact

  @W18-08
  Scenario: Show evidence behind the compliance claim
    Given the vendor states the system is HIPAA compliant and SOC 2 audited
    When the owner requests documentation
    Then the system provides a current SOC 2 Type II report or equivalent independent attestation
    And it lists subcontractors that touch protected health information
    And it provides a signed business associate agreement
    And it states encryption in transit and at rest, backup frequency and tested recovery time
    And it states the breach notification commitment in hours, not business days
