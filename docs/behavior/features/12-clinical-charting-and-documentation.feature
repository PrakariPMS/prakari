# language: en
#
# Workflow:  W12 - Clinical charting, procedure capture and clinical notes
# Priority:  P0 (this is the legal record and the source of every charge)
# Fixture:   Universal tooth numbering 1-32, primary teeth A-T. Mixed dentition patient age 9.
#            Existing conditions: crown on 19, implant on 30, missing 1 and 16.
# How to run: chart a real visit and then try to correct it.

@P0 @clinical @charting @workflow-12
Feature: Clinical charting, procedure capture and clinical notes

  The chart is simultaneously the clinical history, the consent record and the billing source. If
  a procedure can be completed without appearing correctly in all three, the practice has a
  compliance problem and a revenue problem at the same time.

  Background:
    Given the practice "Cedar Ridge Family Dental" uses Universal tooth numbering
    And the signed-in user is a licensed dentist

  @smoke
  @W12-01
  Scenario: Chart existing conditions and completed treatment distinctly
    Given a patient has a crown on tooth 19, an implant on tooth 30 and teeth 1 and 16 are missing
    When the dentist charts the mouth
    Then existing conditions are visually distinct from treatment completed in this practice
    And each condition is tied to a tooth and a date
    And the chart can be viewed as it existed on a chosen past date

  @W12-02
  Scenario: Post a procedure with the detail a claim requires
    Given the dentist completes a composite on the mesial-occlusal surface of tooth 3
    When the procedure is posted to the chart
    Then the procedure records D2392, tooth 3, surfaces MO and the treating provider
    And the fee is taken from the correct fee schedule for the patient's plan
    And the procedure appears in the ledger and on the next claim without re-entry

  @W12-03
  Scenario: Prevent a procedure from being posted to a missing tooth
    Given tooth 16 is charted as missing
    When a staff member posts a crown to tooth 16
    Then the system warns that the tooth is recorded as missing
    And the posting requires an explicit override with a reason
    And the override is written to the audit log

  @W12-04
  Scenario: Write a note that satisfies a records request
    Given the dentist completes an exam, four bitewings and a prophy
    When the dentist saves the visit note
    Then the note follows a structured format with subjective, objective, assessment and plan sections
    And it records the teeth and procedures discussed, the findings and the recommendations
    And it is attributed to the treating provider with a date and time
    And it cannot be edited after signature without an addendum

  @W12-05
  Scenario: Correct a signed note without erasing it
    Given a signed note states the wrong tooth for a restoration
    When the dentist issues a correction
    Then the original text remains visible
    And the correction is dated, attributed and explained
    And the chart history shows both versions in sequence

  @W12-06
  Scenario: Attach an image to a tooth and a procedure
    Given a periapical radiograph of tooth 14 is taken before a crown
    When the image is attached to tooth 14 and to the crown procedure
    Then the image opens from the tooth in the chart
    And the image is available to attach to the claim
    And the image carries the acquisition date, the provider and the tooth

  @W12-07
  Scenario: Chart a mixed dentition pediatric patient
    Given a 9 year old patient has primary molars and erupting permanent first molars
    When the dentist charts sealants on teeth 3, 14, 19 and 30
    Then the chart distinguishes primary from permanent teeth
    And D1351 is posted to the correct permanent teeth
    And the prophylaxis code reflects the patient's age and dentition

  @W12-08
  Scenario: Keep the medical history current and visible
    Given a patient reports a new penicillin allergy and a new daily blood thinner
    When the medical history is updated
    Then the allergy appears as an alert on the chart, the prescription screen and the appointment
    And the previous medical history version is retained with the date it was superseded
    And the patient's signature or acknowledgment of the update is recorded

  @W12-09
  Scenario: Make the record defensible when a patient disputes care
    Given a patient questions a charge for a procedure completed 8 months ago
    When the office manager pulls the record
    Then the note, the chart state, the radiograph, the consent and the claim are retrievable together
    And every view and edit of that record is traceable to a named user and a timestamp

  @W12-10
  Scenario: Say an entry is recorded only once the chart shows it
    Given the dentist records a finding on a tooth
    When the system confirms that the entry was recorded
    Then the chart already shows the new entry on that tooth
    And if the chart cannot be read again the confirmation still appears, with its undo
    And the chart says it could not be loaded and the entry form keeps the error it was given

  @W12-11
  Scenario: Close a choice that was built from chart data when the chart is replaced
    Given the dentist has opened the choices for an entry, a tooth or a perio reading
    When the chart is read again and replaces what the choices were built from
    Then the choices close and are not rebuilt, so no row moves under the next key
    And opening them again shows the current entries
    And a list of one tooth's entries that is already open stays open and shows the new entries
