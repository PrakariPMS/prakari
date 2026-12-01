# language: en
#
# Workflow:  W13 - Periodontal charting and periodontal maintenance
# Priority:  P1 (P0 for any practice that treats periodontal disease rather than referring it)
# Fixture:   Full mouth charting, 6 sites per tooth, 28 teeth = 168 sites.
#            SRP D4341 requires 4+ teeth per quadrant with attachment loss.
#            D4910 is payable only after active therapy, typically 8-12 weeks later.
# How to run: chart a real perio patient and try to bill SRP and maintenance correctly.

@P1 @clinical @perio @workflow-13
Feature: Periodontal charting and periodontal maintenance

  Periodontal disease is the one condition where the chart drives the code, the code drives the
  claim, and the claim is frequently denied for documentation that the chart should have produced
  automatically.

  Background:
    Given the practice "Cedar Ridge Family Dental" treats moderate to severe periodontitis
    And the signed-in user is a hygienist with perio charting rights

  @smoke
  @W13-01
  Scenario: Chart a complete periodontal exam
    Given a patient has 28 erupted teeth
    When the hygienist charts probing depths at six sites per tooth
    Then the chart stores 168 probing depth measurements
    And it records recession, clinical attachment level, bleeding on probing, suppuration, mobility, furcation involvement and mucogingival defects per tooth
    And the chart calculates clinical attachment level from probing depth and recession rather than requiring manual entry
    And the chart shows bleeding on probing as a percentage of sites

  @W13-02
  Scenario: Recommend scaling and root planing from the chart
    Given quadrants 1 through 4 each have at least four teeth with attachment loss of 4 mm or more
    When the hygienist finalizes the chart
    Then the system proposes D4341 for each qualifying quadrant
    And it does not propose D4341 for a quadrant that does not meet the threshold
    And the dentist can accept or override the suggestion with a documented reason

  @W13-03
  Scenario: Attach the periodontal chart to the claim
    Given a claim for D4341 on four quadrants is created
    When the claim is submitted
    Then the periodontal chart for the date of service is attached automatically
    And the attachment is a dated, tooth-specific document rather than a generic note
    And the claim records that the attachment was sent

  @W13-04
  Scenario: Compare this chart to the last one
    Given the patient was charted 4 months ago with a mean probing depth of 4.1 mm
    When today's chart is completed with a mean probing depth of 3.2 mm
    Then the system shows the change per site and per tooth
    And it highlights sites that improved, stayed the same or worsened
    And the comparison can be printed for the patient

  @W13-05
  Scenario: Keep prophylaxis and periodontal maintenance from being confused
    Given a patient completed SRP 10 weeks ago
    When the hygienist posts the maintenance visit
    Then the system offers D4910 rather than D1110
    And it warns if D1110 is selected for a patient with an active periodontal diagnosis
    And the recall interval defaults to the periodontal interval rather than 6 months

  @W13-06
  Scenario: Enforce the interval between active therapy and maintenance
    Given a payer requires at least 8 weeks between SRP and the first D4910
    And SRP was completed 5 weeks ago
    When a D4910 is posted today
    Then the system warns that the payer interval has not been met
    And it shows the date the maintenance visit becomes payable
    And the warning is recorded with the claim if the practice proceeds anyway

  @W13-07
  Scenario: Record staging and grading
    Given the dentist diagnoses stage III grade B periodontitis
    When the diagnosis is saved
    Then the stage and grade are stored as structured values with the diagnosis date
    And the diagnosis is visible on the chart, the treatment plan and the referral letter
    And a change in stage over time is reportable
