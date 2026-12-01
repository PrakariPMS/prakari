# language: en
#
# Workflow:  W20 - Integration surface: imaging, clearinghouse, payments, messaging, API
# Priority:  P1 (P0 if the practice uses intraoral scanners, CBCT, or a patient communication platform)
# Fixture:   Imaging: intraoral sensor, panoramic, CBCT. Clearinghouse: one primary plus one backup.
#            Payments: integrated terminal. Messaging: two-way SMS. Analytics: nightly data feed.
# How to run: bring your own devices and your own vendor list to the demo.

@P1 @integration @api @workflow-20
Feature: Integrations and the API surface

  Every dental practice runs six to twelve other products around its PMS. The PMS is either the
  system of record those products write into, or it is a dead end that forces double entry.

  Background:
    Given the practice "Cedar Ridge Family Dental" runs imaging, payments, messaging and analytics tools
    And the signed-in user is the practice owner with an IT advisor

  @smoke
  @W20-01
  Scenario: Bridge imaging to the patient and the tooth
    Given a periapical image is captured in the imaging software for tooth 14
    When the image is saved
    Then it appears in the PMS attached to the patient and tooth 14 without a manual import
    And it can be attached to a claim from the same screen
    And a CBCT volume for implant planning is retrievable from the patient record

  @W20-02
  Scenario: Use a documented, supported API
    Given the practice wants its analytics vendor to read production and appointment data nightly
    When the vendor integrates
    Then the vendor authenticates with scoped credentials rather than a shared administrator login
    And there is a published API reference with versioning and a sandbox
    And reads are rate limited and logged per client
    And writes are idempotent so a retry cannot create a duplicate appointment or payment

  @W20-03
  Scenario: Recover from a clearinghouse outage
    Given the primary clearinghouse is unavailable for 6 hours
    When claims are submitted during the outage
    Then claims are queued rather than lost
    And the queue is visible with a status for each claim
    And a secondary clearinghouse can be configured for continuity
    And claims are not submitted twice when the primary returns

  @W20-04
  Scenario: Reconcile integrated payments to the ledger
    Given a patient pays 340.00 USD on the integrated terminal
    When the payment is approved
    Then the payment posts to the patient's ledger automatically with the processor reference
    And the settlement report from the processor matches the posted payments for the day
    And a declined or reversed transaction never appears as collected revenue

  @W20-05
  Scenario: Keep patient messaging inside the record
    Given a patient texts the practice to reschedule
    When the message is received
    Then the conversation is stored against the patient record
    And it can be converted into a rescheduled appointment without re-keying
    And message content is included in the audit and retention rules

  @W20-06
  Scenario: Book online within the practice's rules
    Given a new patient books online for a new patient exam
    When the appointment is created
    Then only appointment types and times the practice has released are offered
    And the booking respects provider availability, operatory capability and insurance network status
    And the patient completes the required forms before arrival
    And the appointment appears on the practice schedule immediately

  @W20-07
  Scenario: Fail loudly when an integration breaks
    Given an integration stops syncing on Tuesday
    When the practice opens the integration status page
    Then the last successful sync time is visible for each integration
    And a failure raises a notification to a named role rather than failing silently
    And the practice can see which records were not synced and re-run them
