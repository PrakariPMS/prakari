# language: en
#
# Workflow:  W2 - Appointment scheduling and chair utilization
# Priority:  P0
# Fixture:   6 operatories (Op 1-6), Dr. Rao and Dr. Ortega, hygienists Kim and Tasha.
#            Hygiene columns run 8:00-17:00, doctor columns 8:00-17:00 with a 12:00-13:00 block.
#            Daily production goal is 9,500 USD.
# How to run: build a realistic week, then try to break it.

@P0 @scheduling @workflow-02
Feature: Appointment scheduling and chair utilization

  The schedule is the practice's factory floor. It has to model time the way the practice actually
  sells it: provider time, chair time, and the production each slot is expected to generate.

  Background:
    Given the practice "Cedar Ridge Family Dental" has 6 operatories and 5 providers
    And the signed-in user is a scheduling coordinator

  @smoke
  @W2-01
  Scenario: Book an appointment from an appointment type with a default duration
    Given the appointment type "New patient exam, comprehensive" defaults to 60 minutes with Dr. Rao
    When the coordinator books that type for a new patient
    Then the appointment appears in Dr. Rao's column for 60 minutes in an available operatory
    And the appointment is linked to the new patient exam procedure code D0150
    And the appointment shows the patient's insurance plan on the schedule entry

  @W2-02
  Scenario: Detect a double booking of the same provider
    Given Dr. Rao already has a crown seat at 9:00 in operatory 3
    When the coordinator attempts another Dr. Rao appointment at 9:15 in operatory 4
    Then the system warns that Dr. Rao is already committed
    And the coordinator can either pick another time or override with a reason
    And the override reason is stored on the appointment

  @W2-03
  Scenario: Model doctor time inside a hygiene appointment
    Given a 60 minute hygiene appointment is booked with Kim
    When the coordinator adds a doctor exam to the same visit
    Then the exam occupies 10 minutes of Dr. Rao's column inside that hour
    And Dr. Rao's column remains bookable outside those 10 minutes
    And the hygiene appointment still counts as one visit for the patient

  @W2-04
  Scenario: Schedule to a daily production goal
    Given the practice sets a daily production goal of 9,500 USD
    When the coordinator fills a day with scheduled appointments
    Then the schedule shows scheduled production for the day against the goal
    And scheduled production is calculated from the fee or allowed amount of the attached procedures
    And the day view updates as appointments are added, moved or cancelled

  @W2-05
  Scenario: Protect same-day emergency access
    Given the practice reserves 9:00-9:40 daily for emergencies in operatory 1
    When a patient with acute pain calls at 8:30
    Then the coordinator can book the emergency slot without an override
    And if the slot is used, the system shows the next protected emergency slot
    And the emergency visit is tagged so it can be reported separately from scheduled work

  @W2-06
  Scenario: Handle a provider running late
    Given Dr. Ortega is 25 minutes behind at 10:00
    When the coordinator shifts the remaining morning appointments
    Then downstream appointments move without creating overlaps
    And the patients who are affected appear on a call list with their phone numbers
    And no appointment silently loses its attached procedure codes

  @W2-07
  Scenario: Book a recurring hygiene visit
    Given a healthy adult patient is due every 6 months
    When the coordinator books the next prophy at the end of the current visit
    Then the appointment is created 6 months out at the same interval
    And the patient is removed from the recall due list for that interval
    And the appointment is flagged if the patient's insurance plan changes before the visit

  @W2-08
  Scenario: Respect operatory capability constraints
    Given operatory 6 is the only room with a CBCT unit and nitrous
    When the coordinator books a surgical extraction requiring nitrous
    Then only operatory 6 is offered for that appointment type
    And the system prevents booking that appointment type into an incapable room

  @W2-09
  Scenario: Show a patient's full visit history when booking
    Given a patient has not been seen for 26 months
    When the coordinator opens the booking screen for that patient
    Then the last visit date, last hygienist, last radiographs and any unscheduled treatment are visible
    And the coordinator can book from the unscheduled treatment list without leaving the screen

  @W2-10
  Scenario: Handle a same-day add-on
    Given a patient is in the chair for a prophy at 14:00
    When the dentist diagnoses a cracked tooth and wants a same-day crown prep
    Then the coordinator can extend the appointment or add a second appointment the same day
    And the operatory and provider remain consistent with who is actually treating
    And the production goal for the day recalculates immediately

  @W2-11
  Scenario: Close the day without orphaned appointments
    Given the practice closes for a staff training day
    When the office manager blocks the day
    Then all affected appointments are listed before anything is changed
    And each affected patient can be moved, cancelled with a reason, or left with a task
    And the audit log records who blocked the day and when
