<script lang="ts">
  import type { ChartEstimatePayload } from './api/types';
  import {
    ESTIMATE_DISCLAIMER,
    NO_ESTIMATE_ITEMS,
    UNCONFIRMED_BENEFITS_WARNING,
    calculatedLine,
    estimateBasisNotes,
    estimateCoverages,
    estimatePhases,
    estimateTotals,
    hasUnconfirmedCoverage,
  } from './menu/estimate';
  import PatientIdentityBanner from './PatientIdentityBanner.svelte';

  type Props = {
    estimate: ChartEstimatePayload;
    name: string;
    birthDate?: string | null;
    chartNumber: string | null;
    timeZone: string;
    onclose: () => void;
  };

  let { estimate, name, birthDate = null, chartNumber, timeZone, onclose }: Props = $props();

  const patientHeader = $derived(chartNumber !== null && chartNumber !== '' ? `${name} · ${chartNumber}` : name);
  const coverages = $derived(estimateCoverages(estimate.coverages));
  const unconfirmed = $derived(hasUnconfirmedCoverage(estimate.coverages));
  const calculated = $derived(calculatedLine(estimate.calculated_at, timeZone));
  const phases = $derived(estimatePhases(estimate.lines));
  const totals = $derived(estimateTotals(estimate));
  const basisNotes = $derived(estimateBasisNotes(estimate.lines));
</script>

<div class="layer" data-testid="estimate-card" data-print-host role="dialog" aria-label="Treatment estimate">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <h2 data-testid="estimate-title">Treatment estimate</h2>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>
    <p class="patient" data-testid="estimate-patient">{patientHeader}</p>
    <PatientIdentityBanner {name} {birthDate} {chartNumber} />
    {#if coverages.length > 0}
      <ul class="coverages" data-testid="estimate-coverages">
        {#each coverages as coverage (coverage.id)}
          <li>
            <span data-testid="estimate-coverage">{coverage.text}</span>
            {#if coverage.annualMax !== null}
              <p class="accumulator" data-testid="estimate-annual-max">{coverage.annualMax}</p>
            {/if}
            {#if coverage.familyAnnualMax !== null}
              <p class="accumulator" data-testid="estimate-family-annual-max">{coverage.familyAnnualMax}</p>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    {#if unconfirmed}
      <p class="warning" data-testid="estimate-unconfirmed-warning" role="alert">{UNCONFIRMED_BENEFITS_WARNING}</p>
    {/if}
    <p class="muted" data-testid="estimate-calculated">{calculated}</p>
    {#if phases.length === 0}
      <p class="muted empty" data-testid="estimate-empty">{NO_ESTIMATE_ITEMS}</p>
    {:else}
      <table data-testid="estimate-table">
        <thead>
          <tr>
            <th data-column="procedure">Procedure</th>
            <th class="right" data-column="fee">Practice fee</th>
            <th class="right" data-column="allowed">Allowed</th>
            <th class="right" data-column="writeoff">Write-off</th>
            <th class="right" data-column="insurer">Insurance</th>
            <th class="right" data-column="patient">Patient</th>
          </tr>
        </thead>
        <tbody>
          {#each phases as phase (phase.phase)}
            <tr class="phase" data-testid="estimate-phase" data-phase={phase.phase}>
              <th colspan="6">{phase.heading}</th>
            </tr>
            {#each phase.rows as row (row.id)}
              <tr data-testid="estimate-line" data-plan-item-id={row.id}>
                <td data-column="procedure">{row.procedure}</td>
                <td class="right mono" data-column="fee">{row.fee}</td>
                <td class="right mono" data-column="allowed">{row.allowed}</td>
                <td class="right mono" data-column="writeoff">{row.writeoff}</td>
                <td class="right mono" data-column="insurer">{row.insurer}</td>
                <td class="right mono" data-column="patient">{row.patient}</td>
              </tr>
            {/each}
          {/each}
          <tr class="total" data-testid="estimate-totals">
            <td data-column="procedure">Total</td>
            <td class="right mono" data-column="fee">{totals.fee}</td>
            <td class="right mono" data-column="allowed">{totals.allowed}</td>
            <td class="right mono" data-column="writeoff">{totals.writeoff}</td>
            <td class="right mono" data-column="insurer">{totals.insurer}</td>
            <td class="right mono" data-column="patient">{totals.patient}</td>
          </tr>
        </tbody>
      </table>
    {/if}
    {#if basisNotes.length > 0}
      <div class="basis" data-testid="estimate-basis">
        {#each basisNotes as note (note)}
          <p class="muted">{note}</p>
        {/each}
      </div>
    {/if}
    <p class="disclaimer muted" data-testid="estimate-disclaimer">{ESTIMATE_DISCLAIMER}</p>
    <p class="keys muted"><kbd>c</kbd> Correct annual max · <kbd>p</kbd> Print · <kbd>?</kbd> Keys · <kbd>Esc</kbd> Close</p>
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

  .coverages {
    margin: 4px 0 6px;
    padding: 0;
    list-style: none;
  }

  .coverages li {
    color: var(--secondary);
  }

  .accumulator {
    margin: 2px 0 0;
    color: var(--ink);
  }

  .warning {
    margin: 6px 0 8px;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--chip-warn-border);
    border-radius: var(--radius-card);
    background: var(--warn-fill);
    color: var(--warn-ink);
    font-weight: 600;
  }

  .basis {
    margin-top: 10px;
  }

  .empty,
  .disclaimer,
  .keys {
    margin-top: 12px;
  }

  .muted {
    color: var(--secondary);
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

  tr.phase th {
    padding-top: 10px;
    font-size: var(--text-sm);
    font-weight: 650;
    text-transform: uppercase;
    color: var(--secondary);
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
