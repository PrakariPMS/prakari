<script lang="ts">
  import type { GoodFaithReadPayload } from './api/types';
  import { formatCents } from './menu/ledger';
  import {
    CMS_DISCLAIMER,
    GOOD_FAITH_TITLE,
    NO_ESTIMATE_GIVEN,
    SEPARATELY_SCHEDULED_DISCLAIMER,
    SEPARATELY_SCHEDULED_HEADING,
    changedNotice,
    copyDates,
    coverageNotice,
    itemRows,
    statusLine,
  } from './menu/goodFaith';
  import PatientIdentityBanner from './PatientIdentityBanner.svelte';

  type Props = {
    read: GoodFaithReadPayload;
    name: string;
    birthDate?: string | null;
    chartNumber?: string | null;
    onclose: () => void;
  };

  let { read, name, birthDate = null, chartNumber = null, onclose }: Props = $props();

  const status = $derived(statusLine(read));
  const changed = $derived(changedNotice(read));
  const coverage = $derived(coverageNotice(read));
  const copy = $derived(read.latest);
  const dates = $derived(copy === null ? null : copyDates(copy));
  const visitRows = $derived(copy === null ? [] : itemRows(copy, 'visit'));
  const separateRows = $derived(copy === null ? [] : itemRows(copy, 'separate'));
</script>

<div class="layer" data-testid="gfe-card" data-print-host role="dialog" aria-label="Good faith estimate">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <h2 data-testid="gfe-title">Good faith estimate</h2>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>
    <p class="patient" data-testid="gfe-patient">{name}</p>
    <PatientIdentityBanner {name} birthDate={birthDate ?? copy?.patient_birth_date ?? null} {chartNumber} />
    <p data-testid="gfe-status">{status}</p>
    {#if coverage !== null}
      <p class="notice" data-testid="gfe-coverage">{coverage}</p>
    {/if}
    {#if changed !== null}
      <p class="warning" data-testid="gfe-changed" role="alert">{changed}</p>
    {/if}
    {#if copy === null || dates === null}
      <p class="muted empty" data-testid="gfe-empty">{NO_ESTIMATE_GIVEN}</p>
    {:else}
      <section class="copy" data-testid="gfe-copy" data-estimate-id={copy.id}>
        <h3 data-testid="gfe-copy-title">{GOOD_FAITH_TITLE}</h3>
        <dl>
          <dt>Patient</dt>
          <dd data-testid="gfe-copy-patient">{copy.patient_name}</dd>
          <dt>Patient Date of Birth</dt>
          <dd data-testid="gfe-copy-birth">{dates.birth}</dd>
          <dt>Primary Service or Item Requested/Scheduled</dt>
          <dd data-testid="gfe-copy-service">{copy.primary_service}</dd>
          <dt>Date the Primary Service or Item will be provided</dt>
          <dd data-testid="gfe-copy-service-date">{dates.service}</dd>
          <dt>Date of Good Faith Estimate</dt>
          <dd data-testid="gfe-copy-given">{dates.given}</dd>
          <dt>Provider Name</dt>
          <dd data-testid="gfe-copy-practice">{copy.practice_name}</dd>
          <dt>Street Address</dt>
          <dd data-testid="gfe-copy-address">{copy.office_address}</dd>
          <dt>National Provider Identifier</dt>
          <dd data-testid="gfe-copy-npi">{copy.billing_npi}</dd>
          <dt>Taxpayer Identification Number</dt>
          <dd data-testid="gfe-copy-tax-id">{copy.tax_id}</dd>
        </dl>
        <table data-testid="gfe-table">
          <thead>
            <tr>
              <th>Service/Item</th>
              <th>Diagnosis Code (if required for the calculation of the GFE)</th>
              <th>Service/Procedure Code</th>
              <th class="right">Quantity</th>
              <th class="right">Expected Cost</th>
            </tr>
          </thead>
          <tbody>
            {#each visitRows as row (row.id)}
              <tr data-testid="gfe-line" data-plan-item-id={row.id}>
                <td data-column="service">{row.service}</td>
                <td data-column="diagnosis">{row.diagnosis}</td>
                <td data-column="code">{row.code}</td>
                <td class="right" data-column="quantity">{row.quantity}</td>
                <td class="right mono" data-column="cost">{row.cost}</td>
              </tr>
            {/each}
            <tr class="total" data-testid="gfe-total">
              <td colspan="4">Total Estimated Cost</td>
              <td class="right mono" data-column="cost">{formatCents(copy.total_cents)}</td>
            </tr>
          </tbody>
        </table>
        {#if separateRows.length > 0}
          <h4 data-testid="gfe-separate-heading">{SEPARATELY_SCHEDULED_HEADING}</h4>
          <p data-testid="gfe-separate-disclaimer">{SEPARATELY_SCHEDULED_DISCLAIMER}</p>
          <ul data-testid="gfe-separate">
            {#each separateRows as row (row.id)}
              <li data-testid="gfe-separate-line" data-plan-item-id={row.id}>{row.code} · {row.service}</li>
            {/each}
          </ul>
        {/if}
        <h4>Disclaimer</h4>
        <div data-testid="gfe-disclaimer">
          {#each CMS_DISCLAIMER as paragraph (paragraph)}
            <p>{paragraph}</p>
          {/each}
        </div>
      </section>
    {/if}
    <p class="keys muted"><kbd>n</kbd> Give estimate · <kbd>p</kbd> Print · <kbd>?</kbd> Keys · <kbd>Esc</kbd> Close</p>
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 8vh 16px 16px;
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: color-mix(in srgb, var(--ink) 35%, transparent);
    cursor: default;
  }

  .panel {
    position: relative;
    z-index: 1;
    width: min(880px, 100%);
    max-height: calc(100vh - 12vh - 16px);
    overflow: auto;
    padding: 0 16px 16px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 0 8px;
  }

  h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h3 {
    margin: 16px 0 8px;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h4 {
    margin: 16px 0 4px;
    font-size: var(--text-base);
    font-weight: 650;
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-xl);
    line-height: 1;
  }

  p {
    margin: 0 0 4px;
  }

  .patient {
    font-weight: 600;
  }

  .notice,
  .warning {
    margin: 6px 0 8px;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--chip-warn-border);
    border-radius: var(--radius-card);
    background: var(--warn-fill);
    color: var(--warn-ink);
    font-weight: 600;
  }

  .empty,
  .keys {
    margin-top: 12px;
  }

  .muted {
    color: var(--secondary);
  }

  dl {
    margin: 8px 0 0;
  }

  dt {
    font-weight: 650;
  }

  dd {
    margin: 0 0 8px;
    color: var(--secondary);
  }

  ul {
    margin: 4px 0 0;
    padding-left: 18px;
  }

  table {
    width: 100%;
    margin-top: 12px;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 4px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
  }

  th {
    color: var(--secondary);
    font-weight: 600;
    vertical-align: bottom;
  }

  .right {
    text-align: right;
  }

  .total {
    font-weight: 650;
  }

  @media print {
    .layer {
      position: static;
      padding: 0;
    }

    .scrim,
    .close,
    .keys {
      display: none;
    }

    .panel {
      width: 100%;
      max-height: none;
      overflow: visible;
      border: 0;
      box-shadow: none;
      padding: 0;
    }
  }
</style>
