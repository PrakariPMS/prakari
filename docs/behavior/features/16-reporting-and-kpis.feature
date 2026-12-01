# language: en
#
# Workflow:  W16 - Reporting, KPIs and financial truth
# Priority:  P0 (a practice cannot manage what the software reports incorrectly)
# Fixture:   Twelve months of data for one location, 2 dentists and 3 hygienists.
#            ADA reference points: collections at or above 98% of adjusted production,
#            overhead at or below 63%, case acceptance 75-80% of presentations,
#            hygiene producing at least 25-30% of production, 90% of hygiene patients pre-appointed,
#            cancellations and no-shows at or below 5%.
# How to run: ask for each report, then reconcile it to a transaction-level export.

@P0 @reporting @workflow-16
Feature: Reporting, KPIs and financial truth

  Every PMS ships a dashboard. The question is whether the same number appears twice, whether the
  definition is written down, and whether the number can be traced back to individual
  transactions.

  Background:
    Given the practice "Cedar Ridge Family Dental" has 12 months of completed treatment
    And the signed-in user is the practice owner

  @smoke
  @W16-01
  Scenario: Report production three ways without ambiguity
    Given the practice completed 1,200,000 USD in fees last year with 180,000 USD in PPO write-offs
    When the owner opens the production report
    Then gross production, adjustments and net production are shown as separate labeled figures
    And each figure states whether it is based on fees, allowed amounts or collections
    And net production equals gross production less adjustments

  @W16-02
  Scenario: Age accounts receivable by responsible party
    Given 240,000 USD of receivables split between patients and insurers
    When the owner opens the AR aging report
    Then balances appear in 0-30, 31-60, 61-90 and 90+ day buckets
    And patient and insurance balances are separated
    And the total reconciles to the general ledger export
    And the report shows days in AR with the calculation method stated

  @W16-03
  Scenario: Drill from a number to the transactions behind it
    Given the production report shows 98,400 USD for Dr. Rao in October
    When the owner clicks that figure
    Then the individual procedures that make up the total are listed
    And each line shows patient, date, code, tooth, fee and adjustment
    And the sum of the listed lines equals the reported figure exactly

  @W16-04
  Scenario: Report hygiene performance without inflating it
    Given 3 hygienists completed 640 appointments last quarter
    When the owner opens the hygiene report
    Then it shows hygiene production as a share of total practice production
    And it shows hygiene reappointment rate, failed appointments and chair utilization
    And it shows the number of patients seen per available hygiene hour
    And each rate names its numerator and denominator

  @W16-05
  Scenario: Measure recall and reactivation effectiveness
    Given the practice contacted 180 overdue patients last month
    When the owner opens the recall effectiveness report
    Then it shows patients contacted, appointments scheduled, appointments completed and production generated
    And it separates patients overdue for hygiene from patients with unscheduled treatment
    And the report can be filtered by the staff member who made contact

  @W16-06
  Scenario: Show new patients and where they came from
    Given 62 new patients were seen last month
    When the owner opens the new patient report
    Then patients are counted by first visit, not by record creation date
    And each patient carries one structured source
    And the source totals equal the new patient total

  @W16-07
  Scenario: Produce the same number twice
    Given the owner ran the collections report yesterday for October
    When the same report is run today for the same period with no new postings
    Then the total is identical
    And the report shows when the data was last refreshed
    And a closed accounting period cannot change retroactively without a visible adjustment entry

  @W16-08
  Scenario: Export anything that appears on screen
    Given a report is displayed with 14 columns
    When the owner exports it
    Then the export contains the same rows and columns as the screen
    And the export is a usable CSV or spreadsheet, not a PDF screenshot
    And patient identifiers are included only for users with permission to see them

  @W16-09
  Scenario: Give each role only the reports it should see
    Given an associate dentist has reporting access but not ownership access
    When the associate opens the reporting area
    Then the associate sees their own production and their own patients
    And practice-wide profit, payroll and owner compensation reports are not available
    And the restriction is enforced by permission rather than by asking nicely
