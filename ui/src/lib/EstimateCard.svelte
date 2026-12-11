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
  import OverlayCard from './OverlayCard.svelte';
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

<OverlayCard
  testid="estimate-card"
  ariaLabel="Treatment estimate"
  title="Treatment estimate"
  titleTestid="estimate-title"
  headAlign="center"
  printable
  printHost
  {onclose}
>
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
                <td class="right tnum" data-column="fee">{row.fee}</td>
                <td class="right tnum" data-column="allowed">{row.allowed}</td>
                <td class="right tnum" data-column="writeoff">{row.writeoff}</td>
                <td class="right tnum" data-column="insurer">{row.insurer}</td>
                <td class="right tnum" data-column="patient">{row.patient}</td>
              </tr>
            {/each}
          {/each}
          <tr class="total" data-testid="estimate-totals">
            <td data-column="procedure">Total</td>
            <td class="right tnum" data-column="fee">{totals.fee}</td>
            <td class="right tnum" data-column="allowed">{totals.allowed}</td>
            <td class="right tnum" data-column="writeoff">{totals.writeoff}</td>
            <td class="right tnum" data-column="insurer">{totals.insurer}</td>
            <td class="right tnum" data-column="patient">{totals.patient}</td>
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
</OverlayCard>

<style>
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

  table {
    margin-top: 12px;
  }

  th,
  td {
    padding: 4px 8px;
  }

  th {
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
</style>
