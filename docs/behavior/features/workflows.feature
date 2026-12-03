Feature: Deterministic workflow rules, dry-run preview, explainability, and in-app alerts

  @W24-01
  Scenario: Owner configures a rule from a dental recipe, runs dry-run preview, activates, pauses, and exports/imports a portable rule pack
    Given a signed-in owner with setup.office permission
    When the owner opens Workflows via Setup -> Workflows
    And selects a shipped dental workflow recipe and runs Preview (Dry Run)
    Then the preview reports matched cohort counts with zero writes to commands or workflow runs
    When the owner saves the draft rule, activates it, pauses and resumes it, and exports and re-imports a JSON rule pack
    Then imported rules always land in Draft state with structured conflict and dependency warnings

  @W24-02
  Scenario: Check-in premedication workflow alert fires deterministically on arrival and records an explainability trace
    Given an active check-in premedication alert rule and a patient with an active premedication risk flag
    When the patient's appointment is marked arrived
    Then a deterministic in-app alert banner displays immediately without any external LLM call
    And staff can acknowledge the alert and inspect the full explainability trace in Run History
