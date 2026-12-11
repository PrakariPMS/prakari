<script lang="ts">
  import type { MorningHuddlePayload } from './api/types';
  import OverlayCard from './OverlayCard.svelte';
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

<OverlayCard
  testid="huddle-card"
  ariaLabel="Morning huddle"
  title={`Morning huddle · ${huddle.office_name} · ${shortDate(huddle.date)}`}
  titleTestid="huddle-title"
  width="920px"
  headAlign="center"
  printable
  {onclose}
>
  {#snippet headerActions()}
    {#if onchangeday}
      <button type="button" class="tool-btn" data-testid="huddle-day-btn" onclick={onchangeday}>
        Day… <kbd>t</kbd>
      </button>
    {/if}
  {/snippet}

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
</OverlayCard>

<style>
  .tool-btn {
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
    color: var(--ink);
    padding: 4px 10px;
    font-size: var(--text-sm);
    cursor: pointer;
  }

  h3 {
    margin: 16px 0 6px;
    font-size: var(--text-sm);
    font-weight: 650;
    text-transform: uppercase;
    color: var(--secondary);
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

  th,
  td {
    padding: 5px 8px;
    font-variant-numeric: tabular-nums;
  }

  th {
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
</style>
