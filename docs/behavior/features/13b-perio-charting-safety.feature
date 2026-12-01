# PROPOSED, PRODUCT-AGNOSTIC acceptance criteria; not a claim about any vendor.
# Adapt the vocabulary and step definitions to the implementation. The values,
# permissions, clinical protocol, thresholds, retention and collaboration modes
# below are test fixtures or configurable product policies, not clinical or legal
# mandates. Intended use and clinician review determine any regulatory analysis.
#
# Site keys use Universal tooth numbers: MB = mesiobuccal, B = midbuccal,
# DB = distobuccal, ML = mesiolingual, L = midlingual, DL = distolingual.
# "B" is the middle facial site; "L" is the middle lingual site. PD is pocket
# depth in mm; GM is signed gingival margin in mm; CAL is clinical attachment
# level in mm. This fixture uses positive GM for apical recession and negative GM
# for a coronal margin, so same-site CAL = PD + GM. Do not silently apply this
# convention to an integration using the opposite sign. A zero is a measured
# value; blank is unavailable, never zero. A surface-maximum margin is not a
# same-site margin. Negative calculated CAL is held unavailable for review.
#
# BOP, suppuration, plaque and calculus have observed-yes, observed-no and
# unknown states at each site. Unknown includes not assessed and unrecorded;
# other reasons for missing PD are stored separately. A copied value keeps
# carried-forward-unverified provenance until actually remeasured. Calculated
# visit statistics use observations made at that visit, not unverified copies.
# Six-site BOP percent = 100 * observed-yes / (observed-yes + observed-no),
# rounded to one decimal place using decimal half-up; display coverage as
# assessed / eligible sites and label partial coverage. No denominator means
# unavailable, not 0%. The four-site marginal index is a different measure.
#
# E0 is an immutable finalized baseline; E1 is a new draft with no entered
# measurements. Unless a scenario states otherwise, E0 contains tooth 3/MB
# PD 4, GM +1, BOP yes and tooth 3/B PD 3, GM 0, BOP no; all other findings
# are unknown. E0's tooth snapshot is: 2 absent, 3 present, 4 implant, 5 present,
# 6 present. After E0, tooth 5 is recorded as extracted. E1 snapshots 2 and 5
# absent, 3 and 6 present, and 4 as implant. Tooth 3 has a clinically applicable
# buccal furcation; the fixture permits mobility at tooth level and MGJ at sites.
#
# Default E1 session: skip absent sites, include implant sites; order 3/MB, 3/B,
# 3/DB, 3/ML, 3/L, 3/DL, then 4/MB through 4/DL in the same site order,
# then 6/MB through 6/DL. Auto-advance is enabled after a PD entry; active
# target is 3/MB; PD alert threshold is >= 4 mm. PD accepts integers 0..19 and
# GM accepts integers -19..19 in this fixture. Triplets map in displayed order.
# An optional input modality may be simulated by injecting deterministic
# recognition or device events; these scenarios do not measure recognition
# accuracy or prescribe a vendor's command grammar. A write is committed only
# after server acknowledgement. All fixture identifiers and dates are synthetic.
#
# Dependencies: site-aware chart and calculation engine; simulated voice/device
# adapters where selected; role and audit service; an export/print destination;
# a controllable connection and clock; and two test clients for concurrency.
# Cases selecting an optional capability or policy apply only if that capability
# or policy is in scope. In all other deployments, adapt or mark them out of scope.

@proposed
Feature: Safe and clinically intelligible periodontal charting
  The team needs a reproducible site-level record and reliable workflows
  so that a clinician can chart, review, compare and communicate findings
  without confusing absent, unassessed, copied and newly measured data.

  Background:
    Given synthetic patients "P-A" and "P-B" have separate records
    And examiner "Dr Lee" can view and edit periodontal exams for "P-A" but cannot access "P-B"
    And "P-A" has finalized baseline exam "E0" dated "2026-01-12" with the baseline fixture
    And a new draft exam "E1" dated "2026-11-13" is open for "P-A" with the default E1 session fixture

  Rule: Preserve site-specific measurements and make missing data explicit

    @W13b-01
    Scenario: Store a triplet at the three explicit facial sites
      When Dr Lee enters the PD triplet "3 4 5" starting at tooth 3/MB
      Then E1 stores newly measured PD 3 at 3/MB, 4 at 3/B, and 5 at 3/DB
      And the active PD target is 3/ML
      And no lingual PD value is created by that triplet

    @W13b-02
    Scenario Outline: Reject measurements outside the configured input range
      When Dr Lee enters <value> mm for <measure> at 3/MB
      Then the entry is rejected with the configured allowed range for <measure>
      And the value at 3/MB remains unavailable and the active target remains 3/MB
      Examples:
        | measure | value |
        | PD      | -1    |
        | PD      | 20    |
        | GM      | -20   |
        | GM      | 20    |

    @W13b-03
    Scenario: Distinguish a measured zero from an unavailable value
      When Dr Lee records PD 0 at 3/MB and leaves 3/B unrecorded
      Then 3/MB shows "0 mm, measured" and 3/B shows "unavailable"
      And the export retains 0 for 3/MB and an explicit missing state for 3/B

    @W13b-04
    Scenario Outline: Calculate CAL with the declared signed-margin convention
      Given E1 has newly measured PD 5 mm at 3/MB
      When Dr Lee records GM <margin> mm at 3/MB
      Then the chart shows CAL <cal> mm at 3/MB
      And it identifies the formula as "PD + GM; apical positive"
      Examples:
        | margin | cal |
        | +2     | 7   |
        | -2     | 3   |

    @W13b-05
    Scenario: Do not calculate CAL when a same-site input is missing
      Given E1 has newly measured PD 5 mm and unavailable GM at 3/MB
      When Dr Lee views CAL at 3/MB
      Then CAL is unavailable and the missing GM is identified
      And the chart does not display CAL 5 mm or CAL 0 mm

    @W13b-06
    Scenario: Flag an inconsistent negative calculated CAL for review
      Given E1 has newly measured PD 1 mm at 3/MB
      When Dr Lee records GM -2 mm at 3/MB
      Then CAL is unavailable with an inconsistent-input warning
      And the original PD 1 mm and GM -2 mm remain visible for correction

    @W13b-07
    Scenario: Do not turn a surface maximum into six site-specific values
      Given E1 records the maximum facial recession on tooth 3 as +2 mm with surface-maximum scope
      And E1 has newly measured PD 5 mm at 3/MB and no site-specific GM at 3/MB
      When Dr Lee views CAL at 3/MB
      Then CAL is unavailable because same-site GM is missing
      And the facial maximum remains labeled as a surface-level observation

    @W13b-08
    Scenario: Keep different findings in their correct site or tooth scope
      When Dr Lee records suppuration yes at 3/MB, BOP no at 3/MB, mobility grade 1 at tooth 3, and buccal furcation grade 2 at tooth 3
      Then those four findings are stored with their respective types and scopes
      And recording suppuration does not change BOP from no to yes

    @W13b-09
    Scenario: Reject a furcation where the configured anatomy has none
      Given tooth 6 is configured as a canine without an applicable buccal furcation
      When Dr Lee attempts to record buccal furcation grade 2 at tooth 6
      Then the entry is rejected with an explanation that the furcation is not applicable
      And tooth 6 has no furcation grade

    @W13b-10
    Scenario: Block entry at an absent tooth without an implant
      Given tooth 2 is absent with no implant in E1's tooth snapshot
      When Dr Lee attempts to enter PD 4 at 2/MB
      Then the system refuses the entry and explains that the site is not eligible
      And E1 contains no measurement for 2/MB

  Rule: Compute bleeding statistics with the correct scope and denominator

    @W13b-11
    Scenario: Calculate a complete six-site BOP score
      Given E1's BOP score scope is teeth 3 and 6, with 12 eligible sites
      And BOP is yes at 3/MB, 3/B and 6/DL and no at the other 9 sites
      When Dr Lee views the six-site BOP score
      Then the score is "25.0%" with "3 bleeding / 12 assessed" and "12/12 sites assessed"
      And the score is labeled complete for the selected scope

    @W13b-12
    Scenario: Label a score calculated from a partial assessment
      Given E1's BOP score scope is teeth 3 and 6, with 12 eligible sites
      And BOP is yes at 3 sites, no at 5 other sites, and unknown at 4 other sites
      When Dr Lee views the six-site BOP score
      Then the score is "37.5%" with "3 bleeding / 8 assessed" and "8/12 sites assessed"
      And the score is labeled partial and unknown sites are not counted as no

    @W13b-13
    Scenario: Round a halfway bleeding percentage using the configured rule
      Given E1's BOP score scope is teeth 3, 4 and 6, with 18 eligible sites
      And BOP is yes at 1 site, no at 15 other sites, and unknown at 2 other sites
      When Dr Lee views the six-site BOP score
      Then the score is "6.3%" from "1 bleeding / 16 assessed" using decimal half-up rounding to one place
      And it is labeled partial with "16/18 sites assessed"

    @W13b-14
    Scenario: Do not calculate a score with no assessed sites
      Given E1's BOP score scope is teeth 3 and 6, with 12 eligible sites
      And BOP is unknown at all 12 sites
      When Dr Lee views the six-site BOP score
      Then the score is unavailable with "0/12 sites assessed"
      And the chart does not show 0.0%

    @W13b-15
    Scenario: Keep a marginal bleeding index distinct from six-site BOP
      Given E1 has a six-site BOP score of 25.0% from 3 of 12 assessed sites
      And E1 has a separately recorded four-site marginal index of 50.0% from 4 of 8 assessed sites
      When Dr Lee opens the score summary
      Then both scores show their distinct measurement methods and denominators
      And neither score replaces or is labeled as the other

    @W13b-16
    Scenario: Preserve a threshold-recording protocol without inventing depths
      Given E1 uses the documented protocol "assess six sites; record PD values of at least 4 mm"
      And the clinician records that 3/B was assessed and below the recording threshold without measuring an exact depth
      When Dr Lee views or exports 3/B PD
      Then 3/B is labeled "assessed, exact depth not recorded under threshold protocol"
      And no numeric PD is invented for 3/B

  Rule: Configure predictable navigation and efficient entry

    @W13b-17
    Scenario: Skip absent teeth while retaining an implant when configured
      Given the default E1 session skips absent teeth and includes implants
      And the active target is 3/DL
      When Dr Lee enters PD 3
      Then the next active target is 4/MB
      And tooth 2 and tooth 5 are not eligible targets in this session

    @W13b-18
    Scenario: Skip an implant only when the implant skip option is enabled
      Given the E1 session is changed to skip implants as well as absent teeth
      And the active target is 3/DL
      When Dr Lee enters PD 3
      Then the next active target is 6/MB
      And no measurement is added to tooth 4

    @W13b-19
    Scenario: Preserve the historical tooth status after a later extraction
      When Dr Lee opens E0 and E1 side by side
      Then E0 shows tooth 5 as present in its original snapshot
      And E1 shows tooth 5 as absent in its own snapshot
      And the later extraction does not alter E0

    @W13b-20
    Scenario: Reverse traversal within the configured ordered path
      Given the active target is 3/DB and reverse traversal is selected
      When Dr Lee enters PD 4
      Then PD 4 is stored at 3/DB and the next active target is 3/B

    @W13b-21
    Scenario: Alternate PD and GM at each site
      Given E1 uses the configured "alternate PD then GM at each site" entry mode
      And the active target is PD at 3/MB
      When Dr Lee enters PD 5 and then GM +2
      Then PD 5 and GM +2 are stored at 3/MB
      And the next target is PD at 3/B

    @W13b-22
    Scenario: Jump explicitly to a named tooth and site
      When Dr Lee selects tooth 6, lingual, distal
      And Dr Lee enters PD 4
      Then PD 4 is stored at 6/DL and not at the previous target 3/MB
      And the active target follows 6/DL in the configured session path or reports end of path

    @W13b-23
    Scenario: Apply a condition only to explicitly selected cells
      Given Dr Lee selects 3/MB, 3/B, and 3/DB as a multi-cell selection
      When Dr Lee applies BOP yes to the selection
      Then BOP is yes at those 3 sites
      And BOP at 3/ML, 3/L, and 3/DL remains unknown

    @W13b-24
    Scenario: Do not apply a delayed condition to an unintended tooth
      Given delayed BOP entry is enabled and its visible target frame contains tooth 3 only
      When a voice command requests "bleeding tooth 6 distal lingual"
      Then the command is held for explicit target confirmation or rejected with an explanation
      And no BOP value changes for tooth 3 or tooth 6

    @W13b-25
    Scenario: Highlight a configured depth threshold without assigning a diagnosis
      Given the PD alert threshold is 4 mm
      When Dr Lee records PD 4 at 3/MB and PD 3 at 3/B
      Then 3/MB has an alert and 3/B does not
      And neither result alone creates a periodontitis diagnosis

  Rule: Associate voice and device events with the correct session and site

    @W13b-26
    Scenario: Commit an unambiguous spoken triplet in displayed site order
      Given voice capture is enabled for P-A E1 and the target is 3/MB
      And the configured recognizer returns the supported triplet "3 4 5" as unambiguous
      When the voice adapter submits that recognized triplet
      Then E1 stores newly measured PD 3 at 3/MB, 4 at 3/B, and 5 at 3/DB
      And the displayed interpretation identifies those three target sites
      And the next active target is 3/ML

    @W13b-27
    Scenario: Require confirmation for an ambiguous voice result
      Given voice capture is enabled for P-A E1 and the target is 3/MB
      And the recognizer marks the result as ambiguous between "3" and "4"
      When the voice adapter submits that result
      Then neither value is committed and the active target remains 3/MB
      And the chart asks Dr Lee to confirm or correct the interpretation

    @W13b-28
    Scenario: Correct a voice entry without altering the baseline
      Given a voice entry has committed newly measured PD 5 at E1 3/MB
      When Dr Lee corrects that entry to PD 4 at E1 3/MB
      Then E1 shows PD 4 at 3/MB and E0 still shows PD 4 at 3/MB
      And the correction is attributed to Dr Lee with the prior and replacement E1 values

    @W13b-29
    Scenario: Stop voice capture when switching patients
      Given voice capture is active for P-A E1
      And Dr Lee is also authorized to open P-B for this scenario
      When Dr Lee switches from P-A to P-B
      Then voice capture is paused before P-B is opened
      And no later utterance is written to either patient until capture is explicitly restarted in a confirmed session

    @W13b-30
    Scenario: Report an unsupported voice command without losing existing data
      Given E1 has a committed PD 4 at 3/MB
      And "record bone loss" is unsupported by the configured voice adapter
      When the adapter receives the command "record bone loss"
      Then the system reports that the command is unsupported and offers manual entry
      And the committed PD 4 at 3/MB is unchanged

    @W13b-31
    Scenario: Apply sequential probe events to their explicit site targets
      Given an authorized device session is bound to P-A E1 and target 3/MB
      When the device sends event "d-1" for 3/MB with PD 3 and then event "d-2" for 3/B with PD 4
      Then E1 stores newly measured PD 3 at 3/MB and PD 4 at 3/B
      And both entries identify the device as their input source
      And the next active target is 3/DB

    @W13b-32
    Scenario: Hold an out-of-sequence device event instead of shifting it to another site
      Given an authorized device session is bound to P-A E1 and target 3/MB
      When the device sends event "d-3" for 3/DB with PD 5
      Then event "d-3" is held for target reconciliation and is not written to 3/MB or 3/DB
      And the active target remains 3/MB

    @W13b-33
    Scenario: Process a retried device event exactly once
      Given an authorized device session is bound to P-A E1 and target 3/MB
      When the device sends event "d-4" for 3/MB with PD 4 and repeats event "d-4" after an acknowledgement timeout
      Then E1 contains one committed observation from event "d-4" at 3/MB
      And the active target has advanced only once to 3/B

    @W13b-34
    Scenario: Prevent a device event from crossing patient sessions
      Given an authorized device session is bound to P-A E1 and target 3/MB
      When a device event addressed to P-B is submitted to that session
      Then the event is rejected for a patient-session mismatch
      And neither P-A E1 nor P-B is changed by the event

    @W13b-35
    Scenario: Pause safely when microphone permission is revoked
      Given voice capture is active for P-A E1 and E1 has PD 4 committed at 3/MB
      When microphone permission is revoked
      Then capture stops and a visible error explains how to resume after permission is restored
      And the committed PD 4 remains unchanged

  Rule: Preserve clinically meaningful history and comparison

    @W13b-36
    Scenario: Carry forward values without presenting them as new measurements
      Given E1 was initialized from E0 using the configured copy option for PD, GM and BOP instead of the default blank values
      When Dr Lee views E1 at 3/MB
      Then E1 3/MB shows PD 4, GM +1 and BOP yes with carried-forward-unverified provenance
      And those values are excluded from E1 newly measured statistics until actually remeasured
      And E0 remains unchanged

    @W13b-37
    Scenario: Compare the same site's two newly measured values
      Given E1 has newly measured PD 6 at 3/MB
      When Dr Lee compares E1 with E0 using E0 as the baseline
      Then the comparison labels E0 PD as 4 mm and E1 PD as 6 mm at 3/MB
      And it shows the signed change as +2 mm with the dates and units

    @W13b-38
    Scenario: Do not calculate a change when a comparison value is unavailable
      Given E0 has no recorded PD at 3/DB and E1 has newly measured PD 5 at 3/DB
      When Dr Lee compares E1 with E0 at 3/DB
      Then the change is unavailable and the missing E0 PD is identified
      And the comparison does not show a change of +5 mm

    @W13b-39
    Scenario: Make comparison graphics understandable without color alone
      Given E1 has newly measured PD 6 at 3/MB and E0 has PD 4 at 3/MB
      When Dr Lee opens the comparison graph
      Then each exam has a visible date and a distinct line style or marker as well as color
      And the legend identifies PD, millimeters and the two exam dates

    @W13b-40
    Scenario: Finalize an incomplete exam only with an explicit completeness indication
      Given E1 has PD 5 at 3/MB and remaining eligible site measurements are unrecorded
      And the configured policy permits finalizing incomplete exams after acknowledgement
      When Dr Lee finishes E1 and acknowledges its incomplete status
      Then E1 is finalized with its unrecorded sites still unavailable
      And the finalized record visibly identifies the exam as incomplete

  Rule: Treat staging and grading as clinician-reviewed decision support

    @W13b-41
    Scenario: Do not diagnose periodontitis from one pocket or a BOP score
      Given E1 has PD 7 at 3/MB and a partial BOP score of 37.5%
      And no clinician has established a periodontitis diagnosis
      When Dr Lee opens the diagnostic support panel
      Then the panel does not assign a periodontitis diagnosis, stage or grade
      And it identifies that diagnostic assessment by a clinician is needed

    @W13b-42
    Scenario: Expose missing inputs before any stage or grade suggestion
      Given a clinician has recorded a periodontitis diagnosis for P-A
      And E1 lacks usable attachment or radiographic evidence and smoking and diabetes status are unknown
      When Dr Lee requests staging and grading support
      Then no definitive stage or grade is assigned
      And the panel lists the missing evidence and risk-factor status for clinician review

    @W13b-43
    Scenario: Do not count an extraction as periodontal tooth loss without a cause
      Given tooth 5 is absent in E1 and its extraction cause is unknown
      And a clinician has recorded a periodontitis diagnosis for P-A
      When Dr Lee reviews the evidence for staging
      Then tooth 5 is labeled "cause unknown" and is not counted as a periodontitis-related loss
      And Dr Lee can record a supported cause separately without changing E0

  Rule: Protect patient records and preserve traceable corrections

    @W13b-44
    Scenario: Produce a patient-specific report with explicit coverage and source
      Given E1 has PD 5 at 3/MB and the six-site BOP score is partial at "3 bleeding / 8 assessed"
      When Dr Lee generates the E1 patient report for P-A
      Then the report identifies P-A, E1, the exam date, the 3/MB measurement and its units
      And the BOP result is labeled partial with "8/12 sites assessed"
      And the report contains no information from P-B

    @W13b-45
    Scenario: Export a signed margin without changing its clinical meaning
      Given E1 has newly measured PD 5 and GM +2 at 3/MB under the apical-positive convention
      And the configured receiving format uses an apical-negative margin convention
      When Dr Lee exports E1 to that format
      Then the exported 3/MB PD is 5 mm and GM is -2 mm
      And the export identifies the destination convention and preserves the 7 mm CAL meaning

    @W13b-46
    Scenario: Deny an unauthorized patient chart request
      When Dr Lee requests P-B's periodontal exam directly by its identifier
      Then access is denied without revealing P-B's periodontal measurements
      And the attempted access is recorded under the configured security-audit policy

    @W13b-47
    Scenario: Amend a finalized result with a traceable correction
      Given E0 is finalized and the configured policy allows an authorized amendment with a reason
      And the audit clock is fixed at "2026-11-13T10:00:00Z"
      When Dr Lee amends E0 3/MB PD from 4 to 5 mm with reason "transcription correction"
      Then the current amended view shows PD 5 and the original finalized version still shows PD 4
      And the audit record includes P-A, E0, 3/MB, Dr Lee, "2026-11-13T10:00:00Z", reason "transcription correction", before value 4 and after value 5

    @W13b-48
    Scenario: Enforce a configured no-delete policy for finalized exams
      Given the configured policy forbids deletion of finalized exams
      When Dr Lee requests deletion of E0
      Then the deletion is denied with the policy reason
      And E0 and its historical versions remain available to authorized users

    @W13b-49
    Scenario: Record an authorized deletion under a policy that permits it
      Given the configured policy permits Dr Lee to delete draft E1 with a reason
      And the audit clock is fixed at "2026-11-13T10:00:00Z"
      When Dr Lee deletes E1 with reason "duplicate draft"
      Then E1 is no longer shown as an active exam
      And the audit record identifies P-A, E1, Dr Lee, "2026-11-13T10:00:00Z", deletion and reason "duplicate draft"
      And the audit record is retained according to the configured retention policy

    @W13b-50
    Scenario: Deny editing when only review permission is granted
      Given user "Reviewer" has permission to view but not edit P-A periodontal exams
      When Reviewer attempts to change E1 3/MB PD to 6
      Then the change is denied and E1 3/MB PD remains unavailable
      And Reviewer can still view E0

    @W13b-51
    Scenario: Merge disjoint concurrent edits when the merge policy is enabled
      Given clients A and B open E1 at the same saved revision with 3/MB and 3/B PD unavailable
      And both users are authorized and automatic merging of disjoint site edits is enabled
      When client A commits PD 4 at 3/MB and client B commits PD 5 at 3/B from that revision
      Then the latest E1 revision contains PD 4 at 3/MB and PD 5 at 3/B
      And both writes are attributed to their respective actors

    @W13b-52
    Scenario: Detect conflicting edits to the same site without silent overwrite
      Given clients A and B open E1 at the same saved revision with 3/MB PD unavailable
      And both users are authorized and the conflict-detection policy is enabled
      When client A commits PD 4 at 3/MB and client B attempts to commit PD 6 at 3/MB from the stale revision
      Then client B receives a conflict showing the committed 4 and attempted 6
      And the latest E1 value remains 4 until an authorized user explicitly resolves the conflict

    @W13b-53
    Scenario: Keep an unacknowledged entry available for retry after connection failure
      Given E1 has a server-acknowledged PD 4 at 3/MB and the active target is 3/B
      And the client prepares PD 5 at 3/B with unique operation id "op-1"
      When the connection fails before a server acknowledgement is received
      Then the client labels PD 5 as pending and does not claim it is saved
      When the connection is restored and operation "op-1" is retried and acknowledged
      Then E1 has exactly one committed PD 5 at 3/B and retains PD 4 at 3/MB

    @W13b-54
    Scenario: Restrict report sharing to an authorized recipient
      Given the sharing feature is enabled and E1 is a saved P-A exam
      And recipient "Specialist S" is authorized for the selected referral workflow
      When Dr Lee shares only the selected E1 report with Specialist S through that workflow
      Then the shared artifact identifies P-A and E1 and excludes P-B
      And the delivery record identifies the actor, recipient, selected exam and outcome

  Rule: Support accessible and operatory-friendly interaction

    @W13b-55
    Scenario: Complete a measurement using the keyboard alone
      Given keyboard entry and visible focus are enabled
      When Dr Lee uses only the keyboard to focus 3/MB and enters PD 4
      Then E1 stores PD 4 at 3/MB and visible focus moves to 3/B
      And no pointer action is required for that entry

    @W13b-56
    Scenario: Expose site, value and condition to assistive technology
      Given E1 has newly measured PD 4 and BOP yes at 3/MB
      When an assistive technology user focuses 3/MB
      Then the accessible label identifies tooth 3, mesiobuccal, PD 4 mm and BOP yes
      And the condition is conveyed with text or a symbol as well as color
