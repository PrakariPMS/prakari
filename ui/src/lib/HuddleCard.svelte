<script lang="ts">
  import type { MorningHuddlePayload } from './api/types';
  import { formatBasisPoints, huddleFlagLabel } from './menu/analytics';
  import { formatCents } from './menu/ledger';
  import { shortDate } from './time';

  type Props = {
    huddle: MorningHuddlePayload;
    onclose: () => void;
    onchangeday?: () => void;
    onopenpatient?: (patientId: string) => void;
  };

  let { huddle, onclose, onchangeday, onopenpatient }: Props = $props();

  const productionRatioPct = $derived(
    huddle.scheduled_production_cents !== null &&
      huddle.daily_production_goal_cents !== null &&
      huddle.daily_production_goal_cents > 0
      ? Math.round((huddle.scheduled_production_cents / huddle.daily_production_goal_cents) * 100)
      : null,
  );

  function clockText(localDatetime: string): string {
    const timePart = localDatetime.split('T')[1] ?? localDatetime;
    return timePart.slice(0, 5);
  }
</script>

<div class="layer" data-testid="huddle-card" role="dialog" aria-label="Morning huddle">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div class="title-group">
        <h2 data-testid="huddle-title">
          Morning huddle · {huddle.office_name} · {shortDate(huddle.date)}
        </h2>
      </div>
      <div class="head-actions">
        {#if onchangeday}
          <button type="button" class="tool-btn" data-testid="huddle-day-btn" onclick={onchangeday}>
            Day… <kbd>t</kbd>
          </button>
        {/if}
        <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
      </div>
    </div>

    <div class="metrics" data-testid="huddle-summary">
      <div class="metric">
        <span class="label muted">Scheduled</span>
        <span class="value" data-testid="huddle-scheduled-count">
          {huddle.scheduled_count} ({huddle.confirmed_count} confirmed · {huddle.unconfirmed_count} unconfirmed)
        </span>
      </div>
      <div class="metric">
        <span class="label muted">Production vs. goal</span>
        <span class="value" data-testid="huddle-production">
          {huddle.scheduled_production_cents === null ? '—' : formatCents(huddle.scheduled_production_cents)}
          {#if huddle.daily_production_goal_cents !== null}
            / {formatCents(huddle.daily_production_goal_cents)}
            {#if productionRatioPct !== null}
              ({productionRatioPct}%)
            {/if}
          {/if}
        </span>
      </div>
      <div class="metric">
        <span class="label muted">Utilization</span>
        <span class="value" data-testid="huddle-utilization">
          {formatBasisPoints(huddle.utilization_pct_bp)} ({huddle.booked_minutes} / {huddle.available_minutes} min · {huddle.open_minutes} open)
        </span>
      </div>
      <div class="metric">
        <span class="label muted">Balances due</span>
        <span class="value" data-testid="huddle-balances">
          {formatCents(huddle.total_patient_balance_cents)}
        </span>
      </div>
    </div>

    <div class="badges muted" data-testid="huddle-counts">
      <span>ASAP: {huddle.asap_count}</span>
      <span>Medical alerts: {huddle.medical_alert_count}</span>
      <span>Verify coverage: {huddle.verify_coverage_count}</span>
      <span>Missing forms: {huddle.missing_forms_count}</span>
      <span>Labs ready: {huddle.lab_ready_count}</span>
      <span>Labs overdue: {huddle.lab_overdue_count}</span>
      <span>Reliability watch: {huddle.low_reliability_count}</span>
    </div>

    <h3>Yesterday · {shortDate(huddle.yesterday.date)}</h3>
    <table data-testid="huddle-yesterday">
      <thead>
        <tr>
          <th>Completed visits</th>
          <th>Cancelled</th>
          <th>No-shows</th>
          <th class="right">Completed net production</th>
        </tr>
      </thead>
      <tbody>
        <tr>
          <td>{huddle.yesterday.completed_count}</td>
          <td>{huddle.yesterday.cancelled_count}</td>
          <td>{huddle.yesterday.no_show_count}</td>
          <td class="right">{formatCents(huddle.yesterday.completed_production_cents)}</td>
        </tr>
      </tbody>
    </table>

    {#if huddle.provider_summaries.length > 0}
      <h3>Providers today</h3>
      <table data-testid="huddle-providers">
        <thead>
          <tr>
            <th>Provider</th>
            <th class="right">Visits</th>
            <th class="right">Booked min</th>
          </tr>
        </thead>
        <tbody>
          {#each huddle.provider_summaries as provider (provider.provider_id)}
            <tr data-testid="huddle-provider-row">
              <td>{provider.provider_name}</td>
              <td class="right">{provider.appointment_count}</td>
              <td class="right">{provider.booked_minutes}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    <h3>Follow-up highlights</h3>
    {#if huddle.highlights.length === 0}
      <p class="muted" data-testid="huddle-no-highlights">No visit flags requiring follow-up today.</p>
    {:else}
      <table data-testid="huddle-highlights">
        <thead>
          <tr>
            <th>Time</th>
            <th>Patient</th>
            <th>Confirmation</th>
            <th>Flags</th>
            <th class="right">Balance</th>
          </tr>
        </thead>
        <tbody>
          {#each huddle.highlights as item (item.appointment_id)}
            <tr data-testid="huddle-highlight-row">
              <td>{clockText(item.starts_local)}</td>
              <td>
                {#if onopenpatient}
                  <button
                    type="button"
                    class="patient-link"
                    onclick={() => onopenpatient(item.patient_id)}
                  >
                    {item.patient_name}
                  </button>
                {:else}
                  {item.patient_name}
                {/if}
              </td>
              <td>{item.confirmation}</td>
              <td>{item.flags.map(huddleFlagLabel).join(' · ')}</td>
              <td class="right">{item.balance_cents === null ? '—' : formatCents(item.balance_cents)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    <p class="keys muted"><kbd>t</kbd> Day… · <kbd>p</kbd> Print · <kbd>Esc</kbd> Close</p>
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
    width: min(920px, 100%);
    max-height: calc(100vh - 12vh - 16px);
    overflow: auto;
    padding: 0 16px 16px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
    color: var(--ink);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 0 8px;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .tool-btn {
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
    color: var(--ink);
    padding: 4px 10px;
    font-size: var(--text-sm);
    cursor: pointer;
  }

  h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h3 {
    margin: 16px 0 6px;
    font-size: var(--text-sm);
    font-weight: 650;
    text-transform: uppercase;
    color: var(--secondary);
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-lg);
    line-height: 1;
    cursor: pointer;
  }

  .metrics {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 8px;
    margin-top: 8px;
  }

  .metric {
    padding: 8px 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .label {
    font-size: var(--text-sm);
  }

  .value {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .badges {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    margin-top: 10px;
    font-size: var(--text-sm);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 5px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
    font-variant-numeric: tabular-nums;
  }

  th {
    color: var(--secondary);
    font-weight: 600;
    font-size: var(--text-sm);
  }

  .right {
    text-align: right;
  }

  .patient-link {
    border: 0;
    padding: 0;
    background: transparent;
    color: var(--ink);
    text-decoration: underline;
    cursor: pointer;
    font: inherit;
  }

  .keys {
    margin: 16px 0 0;
    font-size: var(--text-sm);
  }

  .muted {
    color: var(--secondary);
  }

  @media print {
    :global(.app-shell:has(> [data-print-host]) > :not([data-print-host])) {
      display: none;
    }

    .layer {
      position: static;
      padding: 0;
    }

    .scrim,
    .close,
    .head-actions,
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
