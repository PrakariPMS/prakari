<script lang="ts">
  import type { KpiComparisonPayload, PracticeScorecardPayload } from './api/types';
  import {
    formatBasisPoints,
    formatDeltaBp,
    formatDeltaCents,
    formatDeltaCount,
  } from './menu/analytics';
  import { formatCents } from './menu/ledger';

  type Props = {
    scorecard: PracticeScorecardPayload;
    selectedPeriod: string;
    canEditGoals: boolean;
    onclose: () => void;
    onperiodchange: (period: string) => void;
    oneditgoals?: () => void;
  };

  let { scorecard, selectedPeriod, canEditGoals, onclose, onperiodchange, oneditgoals }: Props =
    $props();

  const PERIOD_OPTIONS = [
    { id: 'this_month', label: 'This month' },
    { id: 'last_month', label: 'Last month' },
    { id: 'this_quarter', label: 'This quarter' },
    { id: 'last_quarter', label: 'Last quarter' },
    { id: 'trailing_90_days', label: 'Trailing 90 days' },
    { id: 'last_12_months', label: 'Last 12 months' },
    { id: 'this_year', label: 'This year' },
    { id: 'last_year', label: 'Last year' },
  ] as const;

  type KpiRow = {
    id: string;
    label: string;
    current: string;
    prior: string;
    delta: string;
    target: string;
  };

  function moneyRow(id: string, label: string, kpi: KpiComparisonPayload): KpiRow {
    return {
      id,
      label,
      current: kpi.current === null ? '—' : formatCents(kpi.current),
      prior: kpi.prior === null ? '—' : formatCents(kpi.prior),
      delta: formatDeltaCents(kpi.delta),
      target: kpi.target === null ? '—' : formatCents(kpi.target),
    };
  }

  function percentRow(id: string, label: string, kpi: KpiComparisonPayload): KpiRow {
    return {
      id,
      label,
      current: formatBasisPoints(kpi.current),
      prior: formatBasisPoints(kpi.prior),
      delta: formatDeltaBp(kpi.delta),
      target: formatBasisPoints(kpi.target),
    };
  }

  function countRow(id: string, label: string, kpi: KpiComparisonPayload): KpiRow {
    return {
      id,
      label,
      current: kpi.current === null ? '—' : String(kpi.current),
      prior: kpi.prior === null ? '—' : String(kpi.prior),
      delta: formatDeltaCount(kpi.delta),
      target: kpi.target === null ? '—' : String(kpi.target),
    };
  }

  const rows = $derived.by((): KpiRow[] => {
    const list: KpiRow[] = [
      moneyRow('gross_production', 'Gross production', scorecard.gross_production_cents),
      moneyRow('net_production', 'Net production', scorecard.net_production_cents),
    ];
    if (scorecard.includes_financial) {
      list.push(
        moneyRow('net_collections', 'Net collections', scorecard.net_collections_cents),
        percentRow('collection_rate', 'Collection rate', scorecard.collection_rate_bp),
      );
    }
    list.push(
      percentRow('case_acceptance_rate', 'Case acceptance rate', scorecard.case_acceptance_rate_bp),
      percentRow('hygiene_reappointment', 'Hygiene reappointment', scorecard.hygiene_reappointment_bp),
      percentRow(
        'hygiene_production_share',
        'Hygiene production share',
        scorecard.hygiene_production_share_bp,
      ),
      percentRow('schedule_utilization', 'Booked utilization', scorecard.schedule_utilization_bp),
      percentRow('completed_utilization', 'Completed utilization', scorecard.completed_utilization_bp),
      percentRow('no_show_rate', 'No-show rate', scorecard.no_show_rate_bp),
      countRow('new_patients', 'New patients', scorecard.new_patients_count),
      percentRow(
        'active_patient_retention',
        'Active patient retention',
        scorecard.active_patient_retention_bp,
      ),
      countRow('active_patients', 'Active patients', scorecard.active_patients_count),
    );
    return list;
  });
</script>

<div class="layer" data-testid="scorecard-card" role="dialog" aria-label="Practice scorecard">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div class="title-group">
        <h2 data-testid="scorecard-title">Practice scorecard · {scorecard.period.label}</h2>
        <p class="subtitle muted" data-testid="scorecard-prior-period">
          Compared to {scorecard.prior_period.label}
        </p>
      </div>
      <div class="head-actions">
        <label class="period-picker">
          <span class="muted">Period</span>
          <select
            data-testid="scorecard-period"
            value={selectedPeriod}
            onchange={(event) => onperiodchange((event.currentTarget as HTMLSelectElement).value)}
          >
            {#each PERIOD_OPTIONS as option (option.id)}
              <option value={option.id}>{option.label}</option>
            {/each}
          </select>
        </label>
        {#if canEditGoals && oneditgoals}
          <button
            type="button"
            class="tool-btn"
            data-testid="scorecard-edit-goals"
            onclick={oneditgoals}
          >
            Set goals
          </button>
        {/if}
        <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
      </div>
    </div>

    <table data-testid="scorecard-table">
      <thead>
        <tr>
          <th>Metric</th>
          <th class="right">Current</th>
          <th class="right">Prior</th>
          <th class="right">Delta</th>
          <th class="right">Target</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as row (row.id)}
          <tr data-testid="scorecard-row" data-metric={row.id}>
            <td>{row.label}</td>
            <td class="right" data-field="current">{row.current}</td>
            <td class="right" data-field="prior">{row.prior}</td>
            <td class="right" data-field="delta">{row.delta}</td>
            <td class="right" data-field="target">{row.target}</td>
          </tr>
        {/each}
      </tbody>
    </table>

    {#if scorecard.includes_financial}
      <h3>Accounts receivable snapshot</h3>
      <table data-testid="scorecard-ar">
        <tbody>
          <tr>
            <td>Total AR</td>
            <td class="right" data-testid="scorecard-ar-total">
              {scorecard.ar_total_cents === null ? '—' : formatCents(scorecard.ar_total_cents)}
            </td>
          </tr>
          <tr>
            <td>AR over 90 days</td>
            <td class="right" data-testid="scorecard-ar-over-90">
              {scorecard.ar_over_90_cents === null ? '—' : formatCents(scorecard.ar_over_90_cents)}
              {#if scorecard.ar_over_90_pct_bp !== null}
                ({formatBasisPoints(scorecard.ar_over_90_pct_bp)})
              {/if}
            </td>
          </tr>
        </tbody>
      </table>
    {/if}

    <p class="keys muted"><kbd>t</kbd> Period… · <kbd>p</kbd> Print · <kbd>Esc</kbd> Close</p>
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
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 0 8px;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .period-picker {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-sm);
  }

  .period-picker select {
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
    color: var(--ink);
    padding: 4px 8px;
    font: inherit;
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

  .subtitle {
    margin: 2px 0 0;
    font-size: var(--text-sm);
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

  table {
    width: 100%;
    margin-top: 8px;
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
