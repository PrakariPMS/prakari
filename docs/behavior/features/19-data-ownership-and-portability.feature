# language: en
#
# Workflow:  W19 - Data ownership, export and migration
# Priority:  P0 (the decision you cannot reverse is the one made in year 3, not year 1)
# Fixture:   A source system holding 12 years of records: 2,100 patients, 41,000 procedures,
#            380,000 ledger transactions, 19,000 images, 6,400 clinical notes, 12,000 appointments.
# How to run: ask for a sample export of your own data before signing, and reconcile it.

@P0 @compliance @data @workflow-19
Feature: Data ownership, export and migration

  Software that will not give your data back is not a practice management system. It is a hostage
  situation with a monthly invoice. This is the cheapest thing to test and the most expensive
  thing to get wrong.

  Background:
    Given the practice "Cedar Ridge Family Dental" is evaluating a system before signing a contract
    And the practice has 12 years of history in its current system
    And the signed-in user is the practice owner

  @smoke
  @W19-01
  Scenario: Export the complete patient record set on request
    Given the practice requests a full export of its own data
    Then the export includes patient demographics, guardians, insurance coverage and history
    And it includes appointments, treatment plans, completed procedures with tooth and surface
    And it includes clinical notes, periodontal charts, medical history and consents
    And it includes the full ledger: charges, payments, adjustments, write-offs, refunds and aging
    And it includes images with their patient, tooth, date and procedure associations
    And the export arrives in a documented, machine-readable format with a data dictionary

  @W19-02
  Scenario: Reconcile an export against the source system
    Given the source system reports 2,100 patients, 41,000 procedures and 380,000 ledger transactions
    When the export is produced and counted
    Then record counts match by category, or every exception is listed with a reason
    And the sum of all ledger entries equals the source system's accounts receivable total
    And the reconciliation report is produced by the vendor, not assembled by the practice

  @W19-03
  Scenario: Do not lose the meaning of the data in the file
    Given images are exported as image files
    When the practice opens the export
    Then each image is still associated with the correct patient, tooth and date of service
    And clinical notes retain their author, date and any addenda
    And procedure codes remain identifiable even if the receiving system uses different internal identifiers

  @W19-04
  Scenario: Migrate in without inventing history
    Given the practice moves 12 years of data into the new system
    When the migration is complete
    Then historical procedures are visible in the chart with their original dates
    And historical patient balances are carried as opening balances, not as fabricated procedures
    And insurance claim history is retained for reference even where it cannot be resubmitted
    And the migration produces an exception report for records that could not be converted

  @W19-05
  Scenario: Keep access during the transition
    Given the practice has moved to the new system
    When staff need to look up a note from 3 years ago
    Then historical records remain readable in the new system or through a defined read-only period
    And the read-only period and its cost are stated in the contract
    And the practice is not required to keep paying a full subscription to read its own history

  @W19-06
  Scenario: Confirm the exit terms before signing
    Given the practice is negotiating the contract
    When the owner reviews the data terms
    Then the contract states that the practice owns its data
    And it states the export format, the turnaround time and any export fee
    And it states that export is available on request during the term, not only at termination
    And it states that export is not conditioned on resolving a billing dispute

  @W19-07
  Scenario: Test the export before the decision, not after
    Given the practice is at final evaluation stage
    When the practice requests a sample export of its own test data
    Then the vendor produces it within the stated timeframe
    And the practice can open and query it without vendor software
    And the exercise is repeated for at least one competitor so the answers are comparable
