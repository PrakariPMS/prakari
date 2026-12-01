# language: en
#
# Workflow:  W6 - Fee schedules and PPO contract management
# Priority:  P0 (this is where a practice's margin is won or lost, quietly)
# Fixture:   Practice UCR for D2740 is 1,450 USD. Delta Dental PPO allowed is 1,180 USD.
#            MetLife allowed is 1,240 USD. Aetna is out of network. Guardian fee change
#            effective 2026-07-01 lowers D2740 from 1,210 to 1,160 USD.
# How to run: import three fee schedules and try to make the write-off math wrong.

@P0 @insurance @fees @workflow-06
Feature: Fee schedules and PPO contract management

  A dental practice sells the same crown at three different prices to three different payers. The
  system has to know which price applies and post the difference as a contractual write-off, not
  as a discount that distorts production reporting.

  Background:
    Given the practice "Cedar Ridge Family Dental" maintains a UCR fee schedule
    And it maintains contracted fee schedules for Delta Dental PPO, MetLife and Guardian
    And the signed-in user is the office manager

  @smoke
  @W6-01
  Scenario: Apply the contracted fee instead of the practice fee
    Given Dr. Rao plans D2740 on tooth 14 for a Delta Dental PPO patient
    And the practice fee is 1,450 USD and the Delta contracted fee is 1,180 USD
    When the treatment plan is priced
    Then the plan shows a practice fee of 1,450.00 USD
    And it shows a contractual write-off of 270.00 USD
    And the insurance estimate is calculated on the 1,180.00 USD allowed amount
    And the patient is never asked to pay the 270.00 USD difference

  @W6-02
  Scenario: Keep production reporting separate from contractual write-offs
    Given the practice completes 10 crowns at a 1,450 USD fee for Delta patients
    When the monthly report is produced
    Then gross production is 14,500.00 USD
    And contractual write-offs are 2,700.00 USD
    And net or adjusted production is 11,800.00 USD
    And the report labels each figure rather than showing one ambiguous "production" number

  @W6-03
  Scenario: Apply a mid-year contract change only going forward
    Given Guardian lowers its D2740 allowed amount from 1,210 to 1,160 USD effective 2026-07-01
    When a crown is completed on 2026-06-28
    Then the 1,210 USD allowed amount applies
    When a crown is completed on 2026-07-02
    Then the 1,160 USD allowed amount applies
    And the historical claim for 2026-06-28 is unchanged

  @W6-04
  Scenario: Stop a fee increase from silently breaking contracts
    Given the practice raises its UCR fee for D2740 from 1,450 to 1,525 USD
    When the fee change is saved with an effective date
    Then the Delta, MetLife and Guardian contracted fees are unchanged
    And the system shows which payers now reimburse a smaller share of the practice fee
    And existing treatment plans on file are not repriced retroactively

  @W6-05
  Scenario: Warn before balance billing an in-network patient
    Given a patient is in network with MetLife at a 1,240 USD allowed amount for D2740
    When a staff member tries to set the patient portion using the 1,450 USD practice fee
    Then the system warns that the patient cannot be billed above the contracted amount
    And the attempt is blocked or requires a manager override with a reason

  @W6-06
  Scenario: Report where the write-offs are going
    Given a quarter of completed procedures across four payers
    When the office manager opens the PPO write-off report
    Then write-offs are shown by payer, by code and by provider
    And the report compares contracted fees to UCR fees so fee renegotiation can be prioritized
    And the report total reconciles to the adjustment totals in the general ledger export

  @W6-07
  Scenario: Handle a provider who is credentialed with only some payers
    Given a new associate is credentialed with Delta Dental but not yet with MetLife
    When a MetLife patient is booked with the associate
    Then the system shows that the provider is out of network for that plan
    And the estimate reflects out-of-network benefits rather than in-network ones

  @W6-08
  Scenario: Do not post the write-off until every plan has paid
    Given a patient has primary Delta Dental and secondary Aetna coverage
    And the Delta contracted fee for D2740 is 1,180.00 USD
    When the primary pays 590.00 USD
    Then the claim still shows the full fee and the full allowed amount
    And no contractual write-off is posted while a secondary plan remains unpaid
    When the secondary pays its share
    Then the write-off posts once, as a single adjustment
    And the patient balance reflects both payments without a phantom credit

  @W6-09
  Scenario: Handle a contracted fee that exceeds the practice fee
    Given the practice fee for D2950 is 285.00 USD
    And a payer contract specifies 310.00 USD for the same code
    When the procedure is completed for an in-network patient
    Then the billed fee is the contracted 310.00 USD, not the lower practice fee
    And there is no negative write-off
    And the estimate and the claim agree on the billed amount
