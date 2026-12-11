<script lang="ts">
  import type { FamilyStatementPayload, LedgerPayload } from './api/types';
  import { shortDate } from './time';
  import { CARD_STALE_NOTICE } from './menu/claims';
  import { dayGroups, ledgerHeader, paymentPlanView, receiptLine, tenderCell, unchargedRows } from './menu/ledger';
  import OverlayCard from './OverlayCard.svelte';
  import Statement from './Statement.svelte';
  import PatientIdentityBanner from './PatientIdentityBanner.svelte';

  type Props = {
    ledger: LedgerPayload;
    familyStatement?: FamilyStatementPayload | null;
    name: string;
    birthDate?: string | null;
    chartNumber?: string | null;
    officeName: string;
    timeZone: string;
    today: string;
    receipt: boolean;
    highlightedKey: string | null;
    stale?: boolean;
    onclose: () => void;
  };

  let { ledger, familyStatement = null, name, birthDate = null, chartNumber = null, officeName, timeZone, today, receipt, highlightedKey, stale = false, onclose }: Props = $props();

  const header = $derived(ledgerHeader(ledger, timeZone));
  const collected = $derived(receipt ? receiptLine(ledger, today) : null);
  const uncharged = $derived(unchargedRows(ledger));
  const plan = $derived(paymentPlanView(ledger));
  const groups = $derived(dayGroups(ledger, highlightedKey));
  const hasWaiveableFee = $derived(ledger.rows.some((row) => (row.allowed_actions ?? []).includes('waive')));
</script>

<OverlayCard
  testid="ledger-card"
  ariaLabel="Patient ledger"
  title={name}
  titleTestid="ledger-name"
  headAlign="center"
  printable
  printHost
  printStatementOnly
  {onclose}
>
    <PatientIdentityBanner {name} {birthDate} {chartNumber} />
    {#if stale}
      <p class="stale-notice" data-testid="card-stale" role="alert">{CARD_STALE_NOTICE}</p>
    {/if}
    <p class="summary" data-testid="ledger-header">{header}</p>
    {#if collected !== null}
      <p class="receipt" data-testid="ledger-receipt">{collected}</p>
    {/if}
    {#if uncharged.length > 0}
      <h3>Not yet charged</h3>
      <table data-testid="ledger-uncharged">
        <thead>
          <tr><th>Code</th><th>Tooth</th><th>Surfaces</th><th>Provider</th><th>Fee</th></tr>
        </thead>
        <tbody>
          {#each uncharged as row (row.id)}
            <tr data-testid="ledger-uncharged-row" data-procedure-id={row.id}>
              <td data-field="code">{row.code}</td>
              <td data-field="tooth">{row.tooth}</td>
              <td data-field="surfaces">{row.surfaces}</td>
              <td data-field="provider">{row.provider}</td>
              <td data-field="fee">{row.fee}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    {#if plan !== null}
      <div data-testid="ledger-payment-plan">
        <h3>Payment plan</h3>
        <p class="summary" data-testid="payment-plan-summary">{plan.summary}</p>
        <table data-testid="payment-plan-installments">
          <thead>
            <tr><th>Installment</th><th>Due</th><th>Scheduled</th><th>Paid</th><th>Standing</th></tr>
          </thead>
          <tbody>
            {#each plan.installments as installment (installment.position)}
              <tr
                data-testid="payment-plan-row"
                data-position={installment.position}
                data-kind={installment.kind}
                data-standing={installment.standing}
              >
                <td data-field="kind">{installment.label}</td>
                <td data-field="due">{installment.due}</td>
                <td data-field="amount">{installment.amount}</td>
                <td data-field="paid">{installment.paid}</td>
                <td data-field="standing" class:missed={installment.standing === 'missed'}>{installment.standingLabel}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    <h3>Activity</h3>
    {#if groups.length === 0}
      <p class="muted" data-testid="ledger-empty">Nothing has been charged or paid yet.</p>
    {:else}
      {#each groups as group (group.date)}
        <h4 data-testid="ledger-day">{shortDate(group.date)}</h4>
        <table>
          <tbody>
            {#each group.rows as row}
              <tr data-testid="ledger-row" data-kind={row.label} data-payer={row.payer ?? ''} data-entry-id={row.id} data-highlighted={row.highlighted ? 'true' : 'false'} class:highlighted={row.highlighted}>
                <td data-field="kind">{row.label}</td>
                <td data-field="code">{row.code}</td>
                <td data-field="tooth">{row.tooth}</td>
                <td data-field="surfaces">{row.surfaces}</td>
                <td data-field="provider">{row.provider}</td>
                <td data-field="tender">{tenderCell(row.payer, row.tender)}</td>
                <td data-field="amount">{row.amount}</td>
                <td data-field="reason">{row.reason ?? ''}</td>
                <td data-field="state">{row.reversed ? 'reversed' : ''}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/each}
    {/if}
    <p class="keys muted"><kbd>c</kbd> Post charges · <kbd>p</kbd> Take payment · {#if plan === null}<kbd>n</kbd> Payment plan{:else}<kbd>e</kbd> End plan{/if} · <kbd>r</kbd> Refund · <kbd>u</kbd> Un-apply · {#if ledger.applicable_credit_cents > 0}<kbd>a</kbd> Apply credit · {/if}{#if hasWaiveableFee}<kbd>w</kbd> Waive late fee · {/if}<kbd>j</kbd>/<kbd>k</kbd> Row · <kbd>x</kbd> Reverse · <kbd>s</kbd> Statement · <kbd>f</kbd> Family statement · <kbd>Esc</kbd> Close</p>
    <Statement {ledger} {familyStatement} {name} {officeName} {timeZone} {today} />
</OverlayCard>

<style>
  h3,
  h4 {
    margin: 16px 0 6px;
    font-size: 12px;
    font-weight: 650;
    color: var(--secondary);
  }

  h3 {
    text-transform: uppercase;
  }

  h4 {
    margin-top: 10px;
  }

  p {
    margin: 0;
  }

  .summary {
    font-weight: 600;
  }

  .receipt {
    margin-top: 8px;
    padding: 8px 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    font-weight: 600;
  }

  .missed {
    color: var(--alert);
    font-weight: 600;
  }

  th,
  td {
    padding: 4px 8px;
  }
</style>
