# language: en
#
# Workflow:  W14 - Prescribing, medication history and medical alerts
# Priority:  P0 (patient safety and, for controlled substances, licensure)
# Fixture:   Patient with documented penicillin anaphylaxis, hypertension and pregnancy.
#            Practice e-prescribes through Surescripts; EPCS enabled for controlled substances.
# How to run: write three prescriptions, one of which should be stopped by the system.

@P0 @clinical @prescriptions @workflow-14
Feature: Prescribing, medication history and medical alerts

  Dentistry writes a small number of prescriptions that can do a large amount of harm. The system
  has to know the patient's allergies, the patient's other medications and the rules for
  controlled substances before the prescription leaves the practice.

  Background:
    Given the practice "Cedar Ridge Family Dental" has e-prescribing enabled
    And the signed-in user is a dentist with prescribing rights

  @smoke
  @W14-01
  Scenario: Prescribe an antibiotic and transmit it electronically
    Given a patient needs amoxicillin 500 mg three times daily for 7 days after an extraction
    When the dentist writes the prescription and selects the patient's pharmacy
    Then the prescription is transmitted electronically with drug, strength, directions, quantity and refills
    And the transmission status is recorded as sent, accepted or failed
    And the prescription appears in the patient's medication history with the prescriber and date

  @W14-02
  Scenario: Stop a prescription the patient is allergic to
    Given the patient's record documents a penicillin allergy with an anaphylaxis reaction
    When the dentist selects amoxicillin
    Then the system blocks the order or requires an explicit override
    And the alert names the documented allergy and the reaction
    And an override requires a reason that is stored in the record

  @W14-03
  Scenario: Check the medication list for interactions
    Given the patient takes warfarin daily
    When the dentist prescribes ibuprofen 600 mg
    Then the system warns about an increased bleeding risk
    And it offers alternative analgesia
    And the warning and the dentist's decision are recorded

  @W14-04
  Scenario: Meet controlled substance requirements
    Given the practice is in a state that requires electronic prescribing of controlled substances
    When the dentist prescribes hydrocodone for post-operative pain
    Then the prescription requires the dentist's second authentication factor
    And the system records the identity of the prescriber who signed it
    And the prescription is transmitted electronically rather than printed
    And a prescription drug monitoring program check is prompted or recorded before transmission

  @W14-05
  Scenario: Adapt prescribing to pregnancy
    Given the patient is recorded as pregnant
    When the dentist prescribes a category D medication
    Then the system warns about the pregnancy risk
    And the warning is visible before the order is signed

  @W14-06
  Scenario: Reconcile medications at the visit
    Given the patient reports two new medications since the last visit
    When the medical history is reviewed at check-in
    Then the new medications are added with the date and the source
    And the patient confirms the full medication list
    And the reconciliation is documented as part of the visit record

  @W14-07
  Scenario: Handle a refill request without a phone call
    Given a pharmacy requests a refill of chlorhexidine
    When the request reaches the practice
    Then it appears in a worklist with the patient, drug and original prescription
    And the dentist can approve, deny or modify it with one action
    And the response is transmitted back to the pharmacy with a status

  @W14-08
  Scenario: Keep prescribing auditable
    Given a prescription was written 14 months ago
    When the office manager reviews the prescribing report
    Then the report shows the prescriber, the patient, the drug, the quantity and the date
    And it flags controlled substance prescriptions for review
    And the record cannot be altered after transmission, only annotated
