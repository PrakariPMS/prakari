# language: en
#
# Workflow:  W10 - Patient estimates, payments, statements and collections
# Priority:  P0 (patient collections are the largest single source of uncollected revenue in most practices)
# Fixture:   Crown and buildup case: practice fee 1,800.00, allowed 1,465.00, insurance 732.50,
#            patient 732.50. Self-pay patient with a 2,400.00 treatment plan.
#            Membership plan at 349 USD per year.
# How to run: take the patient from estimate to paid in one sitting and watch the ledger.

@P0 @financial @ledger @workflow-10
Feature: Patient estimates, payments, statements and collections

  A patient who is quoted 400 USD and billed 900 USD does not blame the insurance company. The
  estimate, the collection at the chair and the statement have to tell one story.

  Background:
    Given the practice "Cedar Ridge Family Dental" collects patient portions at the time of service
    And the signed-in user is a front desk coordinator with payment posting rights

  @smoke
  @W10-01
  Scenario: Produce an estimate the patient can act on
    Given a Delta Dental PPO patient is scheduled for D2740 and D2950 on tooth 14
    And benefits are verified with a 50 percent coinsurance on major services and the deductible met
    When the coordinator prepares the estimate
    Then the estimate shows the practice fee of 1,800.00 USD
    And the contractual write-off of 335.00 USD
    And the estimated insurance payment of 732.50 USD
    And the patient portion of 732.50 USD
    And the estimate states what it is based on and when the benefits were verified

  @W10-02
  Scenario: Collect at the time of service and close the balance
    Given the patient portion for today's crown and buildup is 732.50 USD
    When the patient pays 400.00 USD on a card and 332.50 USD from an HSA card
    Then both payments are recorded separately with their tender types
    And the receipt shows the total collected and the remaining balance
    And the ledger shows zero patient balance after the insurance payment is posted

  @W10-03
  Scenario: Show insurance pending separately from patient responsibility
    Given a claim has been submitted but no remittance has arrived
    When the patient views their statement
    Then the amount awaiting insurance is shown separately from the amount the patient owes
    And the statement does not demand payment of an amount still in adjudication
    And the statement shows the date the claim was submitted

  @W10-04
  Scenario: Set up a payment plan with scheduled charges
    Given an orthodontic case totals 5,800.00 USD
    When the coordinator sets up a plan with 1,000.00 USD down and 24 monthly payments of 200.00 USD
    Then the ledger shows the down payment, the plan balance and each scheduled date
    And the plan balance reduces automatically as each payment posts
    And a missed payment appears on a collections worklist rather than failing silently

  @W10-05
  Scenario: Administer an in-house membership plan
    Given an uninsured patient enrolls in the practice membership plan for 349.00 USD per year
    When the membership is activated
    Then the patient's prophies, exams and bitewings are covered by the plan at zero patient charge
    And other treatment is discounted by the configured percentage
    And no insurance claim is generated for plan-covered services
    And the renewal date and payment status are tracked

  @W10-06
  Scenario: Provide a good faith estimate to a self-pay patient
    Given an uninsured patient schedules 2,400.00 USD of treatment 6 days from now
    When the coordinator generates a good faith estimate
    Then a written estimate is produced showing the items, codes and expected charges
    And it is delivered within 1 business day of scheduling, because the service is 3 to 9 business days away
    And a copy is retained with the date it was provided
    And the good faith estimate is stored separately from any insurance predetermination

  @W10-07
  Scenario: Refund an overpayment without leaving a phantom credit
    Given a patient paid 732.50 USD and the payer later paid the full allowed amount
    When the account shows a 732.50 USD credit
    Then the credit appears on a credit balance report with the reason
    And a refund can be issued with a method, date and approval
    And the ledger returns to zero with the refund documented

  @W10-08
  Scenario: Age patient balances without mixing them with insurance balances
    Given a patient balance of 480.00 USD from a visit 75 days ago
    And an insurance balance of 1,200.00 USD from a claim 40 days old
    When the office manager opens the accounts receivable aging report
    Then patient and insurance balances appear in separate aging buckets
    And the totals reconcile to the ledger
    And a patient statement cycle can be run on the patient balances alone

  @W10-09
  Scenario: Post third-party financing as a payment, not as a discount
    Given a patient is approved for 4,200.00 USD through an external financing partner
    When the approval is posted
    Then the ledger shows a payment of 4,200.00 USD with the financing partner as the source
    And the patient's remaining balance is reduced by that amount
    And production and collections reporting treat it as collected revenue
