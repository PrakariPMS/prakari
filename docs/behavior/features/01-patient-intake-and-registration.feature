# language: en
#
# Workflow:  W1 - New patient intake and registration
# Priority:  P0 (a patient cannot be seen or billed without it)
# Fixture:   Cedar Ridge Family Dental. One location, 6 operatories, 2 general dentists,
#            3 hygienists, 1,850 active patients, CDT 2026, in network with Delta Dental PPO,
#            Cigna DPPO, MetLife, Aetna and Guardian.
# How to run: create each patient below in a clean database using only what a front-desk
#            coordinator can do. Do not let the vendor's implementation team pre-load data.
# Pass rule: every Then line must be observable in the UI or in an export. "We can do that
#            with a workaround" is a Partial, not a Pass.

@P0 @intake @workflow-01
Feature: New patient intake and registration

  A practice's first impression and its first billing risk are created in the same five minutes.
  Registration must capture enough to schedule, verify benefits, treat safely and bill correctly,
  without the patient filling the same form twice.

  Background:
    Given the practice "Cedar Ridge Family Dental" is open with CDT 2026 loaded
    And the signed-in user is a front desk coordinator without clinical edit rights

  @smoke
  @W1-01
  Scenario: Convert an online new patient request into a patient record
    Given a prospective patient submits a web request for a new patient exam
    And the request includes name, date of birth, mobile number, email, chief concern and insurance card photos
    When the coordinator accepts the request into the schedule
    Then a patient record exists with the submitted demographics
    And the insurance card images are attached to the patient record
    And the appointment is booked as a new patient exam with the requested provider
    And no field that the patient already supplied has to be typed again

  @W1-02
  Scenario: Prevent a duplicate patient record
    Given a patient "Maya Chen" exists with date of birth 1991-04-12 and mobile 555-0142
    When the coordinator starts a new patient with the same last name and date of birth
    Then the system shows the existing matching record before saving
    And the coordinator must merge, open the existing record, or explicitly override
    And an override is recorded in the audit log with the reason

  @W1-03
  Scenario: Capture the guarantor separately from the patient
    Given an adult patient arrives with two children who will also be treated
    When the coordinator registers the family
    Then each child has its own clinical record and date of birth
    And all three records point to one guarantor responsible for the balance
    And a statement for the family can be produced once, not three times

  @W1-04
  Scenario: Capture coordination of benefits at registration
    Given a new patient reports Delta Dental as primary and Aetna through a spouse as secondary
    When the coordinator records both plans
    Then the record stores subscriber name, member ID, group number and payer for each plan
    And the record stores the patient's relationship to each subscriber
    And the system asks which plan is primary rather than assuming the first one entered

  @W1-05
  Scenario: Register a minor with a legal guardian
    Given a 9 year old patient is booked for a prophy and sealants
    When the coordinator completes registration
    Then a guardian is recorded as the responsible party and the consent signer
    And the guardian's contact details are used for reminders
    And the record cannot be saved without a guardian for a patient under 18

  @W1-06
  Scenario: Capture consent and financial policy with evidence
    Given a new patient completes the HIPAA acknowledgment, financial policy and treatment consent
    When the coordinator files the completed forms
    Then each signed form is stored as a dated, signed document linked to the patient
    And the signature captures at least the signer name, timestamp and IP address or device
    And the coordinator can see at a glance which required forms are still missing

  @W1-07
  Scenario: Record communication consent and preference
    Given a patient asks to be contacted by text only, never by voicemail
    When the coordinator saves the preference
    Then reminders for that patient are sent by text only
    And the preference is stored with the date it was captured
    And a marketing message cannot be sent to a patient who declined marketing consent

  @W1-08
  Scenario: Capture referral source without free-text chaos
    Given a new patient says they were referred by "Dr. Patel" and found the practice on Google
    When the coordinator records the source
    Then the source is stored as a structured value, not only a note
    And the new patient report can count patients by referral source for the month

  @W1-09
  Scenario: Update insurance after the patient's employer changes plans
    Given an existing patient was seen in March under MetLife
    When the patient reports a new Guardian plan in June
    Then a new coverage record is added with an effective date
    And the March claim remains attached to the MetLife coverage
    And eligibility checks from June onward use the Guardian plan

  @W1-10
  Scenario: Keep clinical history private from a billing-only role
    Given the coordinator has billing rights but no clinical rights
    When the coordinator opens a patient record
    Then appointment, insurance and balance information is visible
    And clinical notes and uploaded radiographs are not readable
    And the attempted access is written to the audit log

  @W1-11
  Scenario: Merge two duplicate patient records without losing clinical or financial history
    Given two duplicate patient records exist for the same person with separate clinical, form, and financial history
    When an office manager previews both records side by side, chooses the surviving record, and confirms the merge with a reason
    Then the surviving record shows the combined clinical, form, and financial history with unchanged balances
    And stale links to the merged record display a redirect banner naming the surviving record with a one-step jump
    And a staff member without patient merge permission never sees the merge control and cannot execute a merge
