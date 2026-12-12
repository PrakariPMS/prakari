<script lang="ts">
  import type {
    KpiComparisonPayload,
    OfficePayload,
    PracticeScorecardTrendsPayload,
    SetAnalyticsGoalsRequest,
  } from './api/types';
  import GoalsChart from './GoalsChart.svelte';
  import { newIdempotencyKey } from './idempotency';
  import {
    INVALID_GOAL_AMOUNT,
    INVALID_NO_SHOW_LIMIT,
    INVALID_PERCENT_TARGET,
    formatAnalyticsCents,
    formatBasisPoints,
    formatDeltaBp,
    formatDeltaCents,
    formatDeltaCount,
  } from './menu/analytics';
  import type { MenuContribution } from './menu/shell';
  import { toolbarMenuCap } from './toolbarCaps';
  import { onApplePlatform } from './undoKey';

  type Props = {
    trends: PracticeScorecardTrendsPayload | null;
    loading: boolean;
    error: string | null;
    selectedPeriod: string;
    offices: readonly OfficePayload[];
    selectedOfficeId: string | null;
    permissions: readonly string[];
    canEditGoals: boolean;
    menuOpen: boolean;
    onback: () => void;
    onperiodchange: (period: string) => void;
    onofficechange: (officeId: string | null) => void;
    onsavegoals: (body: SetAnalyticsGoalsRequest) => Promise<void>;
    onmenu: () => void;
    onmenucontribution: (contribution: MenuContribution | null) => void;
  };

  let {
    trends,
    loading,
    error,
    selectedPeriod,
    offices,
    selectedOfficeId,
    permissions,
    canEditGoals,
    menuOpen,
    onback,
    onperiodchange,
    onofficechange,
    onsavegoals,
    onmenu,
    onmenucontribution,
  }: Props = $props();

  const PERIOD_OPTIONS = [
    { id: 'last_6_months', label: 'Last 6 months' },
    { id: 'last_12_months', label: 'Last 12 months' },
    { id: 'this_quarter', label: 'This quarter' },
    { id: 'last_quarter', label: 'Last quarter' },
    { id: 'trailing_90_days', label: 'Trailing 90 days' },
    { id: 'this_month', label: 'This month' },
    { id: 'last_month', label: 'Last month' },
    { id: 'this_year', label: 'This year' },
    { id: 'last_year', label: 'Last year' },
  ] as const;

  const menuCap = toolbarMenuCap(onApplePlatform());

  let editorOpen = $state(false);
  let savingGoals = $state(false);
  let goalError = $state<string | null>(null);

  let monthlyProdDollars = $state('');
  let collectionRatePct = $state('');
  let caseAcceptancePct = $state('');
  let hygieneReapptPct = $state('');
  let scheduleUtilPct = $state('');
  let noShowMaxPct = $state('');

  const scorecard = $derived(trends?.scorecard ?? null);
  const months = $derived(trends?.months ?? []);
  const monthLabels = $derived(months.map((m) => m.label));

  $effect(() => {
    onmenucontribution({
      run: {},
      ctx: () => ({
        officeId: selectedOfficeId ?? offices[0]?.id ?? null,
        permissions,
        officePermissions: permissions,
        screen: 'home',
      }),
      loading: () => loading,
    });
    return () => onmenucontribution(null);
  });

  function openEditor(): void {
    const goals = scorecard?.goals;
    monthlyProdDollars =
      goals?.monthly_production_goal_cents === null || goals?.monthly_production_goal_cents === undefined
        ? ''
        : Math.round(goals.monthly_production_goal_cents / 100).toLocaleString('en-US');
    collectionRatePct =
      goals?.collection_rate_target_pct === null || goals?.collection_rate_target_pct === undefined
        ? ''
        : String(goals.collection_rate_target_pct);
    caseAcceptancePct =
      goals?.case_acceptance_target_pct === null || goals?.case_acceptance_target_pct === undefined
        ? ''
        : String(goals.case_acceptance_target_pct);
    hygieneReapptPct =
      goals?.hygiene_reappointment_target_pct === null || goals?.hygiene_reappointment_target_pct === undefined
        ? ''
        : String(goals.hygiene_reappointment_target_pct);
    scheduleUtilPct =
      goals?.schedule_utilization_target_pct === null || goals?.schedule_utilization_target_pct === undefined
        ? ''
        : String(goals.schedule_utilization_target_pct);
    noShowMaxPct =
      goals?.no_show_rate_max_pct === null || goals?.no_show_rate_max_pct === undefined
        ? ''
        : String(goals.no_show_rate_max_pct);
    goalError = null;
    editorOpen = true;
  }

  function parseOptionalPct(raw: string, allowZero: boolean, errMsg: string): number | null {
    const trimmed = raw.trim();
    if (trimmed === '') return null;
    const n = Number(trimmed);
    const min = allowZero ? 0 : 1;
    if (!Number.isInteger(n) || n < min || n > 100) {
      throw new Error(errMsg);
    }
    return n;
  }

  async function submitGoals(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    goalError = null;
    let body: SetAnalyticsGoalsRequest;
    try {
      const trimmedDollars = monthlyProdDollars.trim();
      let monthly_production_goal_cents: number | null = null;
      if (trimmedDollars !== '' && trimmedDollars !== '0') {
        const dollars = Number(trimmedDollars.replaceAll(',', '').replace(/^\$/, ''));
        const cents = Math.round(dollars * 100);
        if (!Number.isFinite(dollars) || cents <= 0 || cents > 10_000_000_000) {
          throw new Error(INVALID_GOAL_AMOUNT);
        }
        monthly_production_goal_cents = cents;
      }
      body = {
        idempotency_key: newIdempotencyKey(),
        monthly_production_goal_cents,
        collection_rate_target_pct: parseOptionalPct(collectionRatePct, false, INVALID_PERCENT_TARGET),
        case_acceptance_target_pct: parseOptionalPct(caseAcceptancePct, false, INVALID_PERCENT_TARGET),
        hygiene_reappointment_target_pct: parseOptionalPct(hygieneReapptPct, false, INVALID_PERCENT_TARGET),
        schedule_utilization_target_pct: parseOptionalPct(scheduleUtilPct, false, INVALID_PERCENT_TARGET),
        no_show_rate_max_pct: parseOptionalPct(noShowMaxPct, true, INVALID_NO_SHOW_LIMIT),
      };
    } catch (err) {
      goalError = err instanceof Error ? err.message : 'Invalid goal input.';
      return;
    }

    savingGoals = true;
    try {
      await onsavegoals(body);
      editorOpen = false;
    } catch (err) {
      goalError = err instanceof Error ? err.message : 'Could not save goals.';
    } finally {
      savingGoals = false;
    }
  }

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
      current: kpi.current === null ? '—' : formatAnalyticsCents(kpi.current),
      prior: kpi.prior === null ? '—' : formatAnalyticsCents(kpi.prior),
      delta: formatDeltaCents(kpi.delta),
      target: kpi.target === null ? '—' : formatAnalyticsCents(kpi.target),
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
    if (scorecard === null) return [];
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

  function formatSummaryMoney(cents: number | null | undefined): string {
    return cents === null || cents === undefined ? '—' : formatAnalyticsCents(cents);
  }
</script>

<div class="goals-page" data-testid="practice-goals-view">
  <header class="bar" data-testid="goals-bar">
    <div class="left">
      <button
        type="button"
        class="btn back-btn"
        data-testid="goals-back"
        aria-keyshortcuts="Escape"
        onclick={onback}
      >
        ← Schedule <kbd aria-hidden="true">Esc</kbd>
      </button>
      <span class="title-pill">Practice analytics</span>
      {#if offices.length > 1}
        <label class="sr-only" for="goals-office-select">Office scope</label>
        <select
          id="goals-office-select"
          class="select"
          data-testid="goals-office"
          value={selectedOfficeId ?? ''}
          onchange={(event) => {
            const val = event.currentTarget.value;
            onofficechange(val === '' ? null : val);
          }}
        >
          <option value="">All offices</option>
          {#each offices as office (office.id)}
            <option value={office.id}>{office.name}</option>
          {/each}
        </select>
      {:else if offices[0]}
        <span class="office-label">{offices[0].name}</span>
      {/if}
    </div>

    <div class="right">
      <label class="period-picker">
        <span class="muted">Period</span>
        <select
          class="select"
          data-testid="scorecard-period"
          value={selectedPeriod}
          onchange={(event) => onperiodchange((event.currentTarget as HTMLSelectElement).value)}
        >
          {#each PERIOD_OPTIONS as option (option.id)}
            <option value={option.id}>{option.label}</option>
          {/each}
        </select>
      </label>

      {#if canEditGoals}
        <button
          type="button"
          class="btn"
          class:on={editorOpen}
          data-testid="scorecard-edit-goals"
          onclick={() => (editorOpen ? (editorOpen = false) : openEditor())}
        >
          {editorOpen ? 'Close goals' : 'Set goals'}
        </button>
      {/if}

      <button type="button" class="btn print-hide" onclick={() => window.print()}>Print</button>

      <button
        type="button"
        class="btn print-hide"
        aria-haspopup="dialog"
        aria-expanded={menuOpen}
        aria-controls="command-menu"
        aria-keyshortcuts="Meta+K Control+K"
        onclick={onmenu}
      >
        Menu <kbd aria-hidden="true">{menuCap}</kbd>
      </button>
    </div>
  </header>

  <main class="content" data-testid="scorecard-card">
    {#if editorOpen && canEditGoals}
      <form class="goals-editor panel-card print-hide" data-testid="goals-editor" onsubmit={(event) => void submitGoals(event)}>
        <div class="editor-head">
          <h2>Monthly practice goals</h2>
          <p class="muted">Leave any target blank to clear it. Production is compared per calendar month.</p>
        </div>
        {#if goalError}
          <p class="editor-error" role="alert" data-testid="goals-editor-error">{goalError}</p>
        {/if}
        <div class="editor-grid">
          <label class="field">
            <span>Monthly production goal ($)</span>
            <input type="text" inputmode="decimal" bind:value={monthlyProdDollars} placeholder="e.g. 85,000" disabled={savingGoals} />
          </label>
          <label class="field">
            <span>Collection rate target (%)</span>
            <input type="text" inputmode="numeric" bind:value={collectionRatePct} placeholder="e.g. 98" disabled={savingGoals} />
          </label>
          <label class="field">
            <span>Case acceptance target (%)</span>
            <input type="text" inputmode="numeric" bind:value={caseAcceptancePct} placeholder="e.g. 75" disabled={savingGoals} />
          </label>
          <label class="field">
            <span>Hygiene reappointment target (%)</span>
            <input type="text" inputmode="numeric" bind:value={hygieneReapptPct} placeholder="e.g. 90" disabled={savingGoals} />
          </label>
          <label class="field">
            <span>Booked utilization target (%)</span>
            <input type="text" inputmode="numeric" bind:value={scheduleUtilPct} placeholder="e.g. 85" disabled={savingGoals} />
          </label>
          <label class="field">
            <span>No-show rate limit (%)</span>
            <input type="text" inputmode="numeric" bind:value={noShowMaxPct} placeholder="e.g. 4" disabled={savingGoals} />
          </label>
        </div>
        <div class="editor-actions">
          <button type="button" class="btn" onclick={() => (editorOpen = false)} disabled={savingGoals}>Cancel</button>
          <button type="submit" class="btn primary" data-testid="goals-save" disabled={savingGoals}>
            {savingGoals ? 'Saving…' : 'Save goals'}
          </button>
        </div>
      </form>
    {/if}

    {#if error}
      <div class="status-banner error" role="alert" data-testid="goals-error">{error}</div>
    {/if}

    {#if scorecard === null && loading}
      <div class="loading-box panel-card" data-testid="goals-loading">Loading practice analytics and trend graphs…</div>
    {:else if scorecard !== null}
      <div class="summary-head">
        <div>
          <h1 data-testid="scorecard-title">Practice analytics · {scorecard.period.label}</h1>
          <p class="subtitle muted" data-testid="scorecard-prior-period">
            Compared to {scorecard.prior_period.label}
          </p>
        </div>
        {#if loading}
          <span class="refresh-badge muted">Updating…</span>
        {/if}
      </div>

      <div class="charts-grid" data-testid="goals-charts">
        <div class="span-wide">
          <GoalsChart
            testid="goals-chart-production"
            title="Production & collections"
            subtitle="Monthly net production{scorecard.includes_financial ? ' vs net collections' : ''}"
            headline={formatSummaryMoney(scorecard.net_production_cents.current)}
            delta={`vs prior ${formatDeltaCents(scorecard.net_production_cents.delta)}`}
            mode="bars"
            unit="cents"
            labels={monthLabels}
            series={scorecard.includes_financial
              ? [
                  {
                    key: 'net_prod',
                    label: 'Net production',
                    tone: 'primary',
                    values: months.map((m) => m.net_production_cents),
                  },
                  {
                    key: 'net_coll',
                    label: 'Net collections',
                    tone: 'secondary',
                    values: months.map((m) => m.net_collections_cents),
                  },
                ]
              : [
                  {
                    key: 'net_prod',
                    label: 'Net production',
                    tone: 'primary',
                    values: months.map((m) => m.net_production_cents),
                  },
                ]}
            targetValue={scorecard.goals.monthly_production_goal_cents}
            targetLabel={scorecard.goals.monthly_production_goal_cents === null
              ? null
              : `${formatAnalyticsCents(scorecard.goals.monthly_production_goal_cents)}/mo`}
            footnote={scorecard.includes_financial
              ? 'Ledger figures begin at the practice cutover unless full historical lines were imported.'
              : null}
          />
        </div>

        {#if scorecard.includes_financial}
          <GoalsChart
            testid="goals-chart-collection-rate"
            title="Collection rate"
            subtitle="Net collections / net production"
            headline={formatBasisPoints(scorecard.collection_rate_bp.current)}
            delta={`vs prior ${formatDeltaBp(scorecard.collection_rate_bp.delta)}`}
            mode="line"
            unit="bp"
            labels={monthLabels}
            series={[
              {
                key: 'collection_rate',
                label: 'Collection rate',
                tone: 'primary',
                values: months.map((m) => m.collection_rate_bp),
              },
            ]}
            targetValue={scorecard.collection_rate_bp.target}
            targetLabel={scorecard.collection_rate_bp.target === null
              ? null
              : formatBasisPoints(scorecard.collection_rate_bp.target)}
          />
        {/if}

        <GoalsChart
          testid="goals-chart-case-acceptance"
          title="Case acceptance"
          subtitle="Accepted / presented treatment value"
          headline={formatBasisPoints(scorecard.case_acceptance_rate_bp.current)}
          delta={`vs prior ${formatDeltaBp(scorecard.case_acceptance_rate_bp.delta)}`}
          mode="line"
          unit="bp"
          labels={monthLabels}
          series={[
            {
              key: 'case_acceptance',
              label: 'Case acceptance',
              tone: 'primary',
              values: months.map((m) => m.case_acceptance_rate_bp),
            },
          ]}
          targetValue={scorecard.case_acceptance_rate_bp.target}
          targetLabel={scorecard.case_acceptance_rate_bp.target === null
            ? null
            : formatBasisPoints(scorecard.case_acceptance_rate_bp.target)}
          footnote={scorecard.case_acceptance_presented_cents.current !== null
            ? `Presented ${formatSummaryMoney(scorecard.case_acceptance_presented_cents.current)} · Accepted ${formatSummaryMoney(scorecard.case_acceptance_accepted_cents.current)}`
            : null}
        />

        <GoalsChart
          testid="goals-chart-hygiene"
          title="Hygiene reappointment"
          subtitle="Completed hygiene visits with follow-up booked"
          headline={formatBasisPoints(scorecard.hygiene_reappointment_bp.current)}
          delta={`vs prior ${formatDeltaBp(scorecard.hygiene_reappointment_bp.delta)}`}
          mode="line"
          unit="bp"
          labels={monthLabels}
          series={[
            {
              key: 'hygiene_reappointment',
              label: 'Reappointment',
              tone: 'secondary',
              values: months.map((m) => m.hygiene_reappointment_bp),
            },
          ]}
          targetValue={scorecard.hygiene_reappointment_bp.target}
          targetLabel={scorecard.hygiene_reappointment_bp.target === null
            ? null
            : formatBasisPoints(scorecard.hygiene_reappointment_bp.target)}
          footnote={`Hygiene production share: ${formatBasisPoints(scorecard.hygiene_production_share_bp.current)}`}
        />

        <GoalsChart
          testid="goals-chart-utilization"
          title="Schedule utilization"
          subtitle="Booked and completed minutes vs open hours"
          headline={formatBasisPoints(scorecard.schedule_utilization_bp.current)}
          delta={`Completed ${formatBasisPoints(scorecard.completed_utilization_bp.current)}`}
          mode="line"
          unit="bp"
          labels={monthLabels}
          series={[
            {
              key: 'booked_util',
              label: 'Booked',
              tone: 'primary',
              values: months.map((m) => m.schedule_utilization_bp),
            },
            {
              key: 'completed_util',
              label: 'Completed',
              tone: 'secondary',
              values: months.map((m) => m.completed_utilization_bp),
            },
          ]}
          targetValue={scorecard.schedule_utilization_bp.target}
          targetLabel={scorecard.schedule_utilization_bp.target === null
            ? null
            : `${formatBasisPoints(scorecard.schedule_utilization_bp.target)} booked`}
        />

        <GoalsChart
          testid="goals-chart-no-shows"
          title="No-show rate"
          subtitle="Missed visits / total visits"
          headline={formatBasisPoints(scorecard.no_show_rate_bp.current)}
          delta={`vs prior ${formatDeltaBp(scorecard.no_show_rate_bp.delta)}`}
          mode="line"
          unit="bp"
          labels={monthLabels}
          series={[
            {
              key: 'no_show',
              label: 'No-show rate',
              tone: 'primary',
              values: months.map((m) => m.no_show_rate_bp),
            },
          ]}
          targetValue={scorecard.no_show_rate_bp.target}
          targetLabel={scorecard.no_show_rate_bp.target === null
            ? null
            : `${formatBasisPoints(scorecard.no_show_rate_bp.target)} max`}
          targetDirection="max"
        />

        <GoalsChart
          testid="goals-chart-new-patients"
          title="New patients"
          subtitle="Patients with first completed visit"
          headline={scorecard.new_patients_count.current === null ? '—' : String(scorecard.new_patients_count.current)}
          delta={`vs prior ${formatDeltaCount(scorecard.new_patients_count.delta)}`}
          mode="bars"
          unit="count"
          labels={monthLabels}
          series={[
            {
              key: 'new_patients',
              label: 'New patients',
              tone: 'primary',
              values: months.map((m) => m.new_patients_count),
            },
          ]}
        />
      </div>

      <div class="bottom-grid">
        <section class="panel-card table-card">
          <h2>Period scorecard comparison</h2>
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
        </section>

        <section class="snapshots-col">
          <div class="panel-card">
            <h2>Active patient base</h2>
            <table class="mini-table">
              <tbody>
                <tr>
                  <td>Active patient retention</td>
                  <td class="right tnum">{formatBasisPoints(scorecard.active_patient_retention_bp.current)}</td>
                </tr>
                <tr>
                  <td>Active patients</td>
                  <td class="right tnum">
                    {scorecard.active_patients_count.current === null
                      ? '—'
                      : scorecard.active_patients_count.current}
                  </td>
                </tr>
              </tbody>
            </table>
          </div>

          {#if scorecard.includes_financial}
            <div class="panel-card">
              <h2>Accounts receivable snapshot</h2>
              <table class="mini-table" data-testid="scorecard-ar">
                <tbody>
                  <tr>
                    <td>Total AR</td>
                    <td class="right tnum" data-testid="scorecard-ar-total">
                      {scorecard.ar_total_cents === null ? '—' : formatAnalyticsCents(scorecard.ar_total_cents)}
                    </td>
                  </tr>
                  <tr>
                    <td>AR over 90 days</td>
                    <td class="right tnum" data-testid="scorecard-ar-over-90">
                      {scorecard.ar_over_90_cents === null ? '—' : formatAnalyticsCents(scorecard.ar_over_90_cents)}
                      {#if scorecard.ar_over_90_pct_bp !== null}
                        ({formatBasisPoints(scorecard.ar_over_90_pct_bp)})
                      {/if}
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
          {/if}
        </section>
      </div>

      <p class="keys muted print-hide"><kbd>t</kbd> Period… · <kbd>p</kbd> Print · <kbd>Esc</kbd> Back to schedule</p>
    {/if}
  </main>
</div>

<style>
  .goals-page {
    min-height: 100vh;
    display: flex;
    flex-direction: column;
    background: var(--ground);
    color: var(--ink);
  }

  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--space-2) var(--space-4);
    min-height: 56px;
    padding: var(--space-2) var(--space-4);
    background: var(--surface);
    border-bottom: 1px solid var(--hairline);
  }

  .left,
  .right {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  @media (max-width: 899px) {
    .bar {
      padding: var(--space-2) var(--space-3);
      gap: var(--space-2);
    }

    .right {
      flex: 1 0 100%;
      justify-content: space-between;
      padding-top: var(--space-2);
      border-top: 1px solid var(--hairline);
    }
  }

  @media (any-pointer: coarse), (max-width: 899px) {
    .btn kbd {
      display: none;
    }
  }

  .title-pill {
    font-size: var(--text-lg);
    font-weight: 700;
    padding: 0 var(--space-1);
  }

  .office-label {
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .period-picker {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    font-size: var(--text-sm);
  }

  .btn,
  .select {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-base);
    font-weight: 500;
  }

  .btn:hover {
    background: var(--hover);
  }

  .btn.on {
    background: var(--accent-soft);
    color: var(--accent-ink);
    border-color: var(--accent-line);
  }

  .btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .btn:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .btn kbd {
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .content {
    width: 100%;
    max-width: 1360px;
    margin: 0 auto;
    padding: var(--space-4);
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }

  .summary-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .summary-head h1 {
    margin: 0;
    font-size: var(--text-xl);
    font-weight: 700;
  }

  .subtitle {
    margin: 2px 0 0;
    font-size: var(--text-sm);
  }

  .muted {
    color: var(--secondary);
  }

  .goals-editor {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  .editor-head h2,
  .table-card h2,
  .snapshots-col h2 {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 650;
  }

  .editor-head p {
    margin: 2px 0 0;
    font-size: var(--text-sm);
  }

  .editor-error,
  .status-banner.error {
    margin: 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--alert-border);
    border-radius: var(--radius-card);
    background: var(--alert-bg);
    color: var(--alert);
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .editor-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: var(--space-3);
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  .field input {
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-variant-numeric: tabular-nums;
  }

  .editor-actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
  }

  .charts-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--space-4);
  }

  .span-wide {
    grid-column: 1 / -1;
  }

  .bottom-grid {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(260px, 1fr);
    gap: var(--space-4);
    align-items: start;
  }

  .table-card h2,
  .snapshots-col h2 {
    margin-bottom: var(--space-2);
  }

  .snapshots-col {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 6px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
    font-size: var(--text-base);
    font-variant-numeric: tabular-nums;
  }

  th {
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .right {
    text-align: right;
  }

  .keys {
    margin: 0;
    font-size: var(--text-sm);
  }

  .keys kbd {
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--surface);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .loading-box {
    color: var(--secondary);
    text-align: center;
    padding: var(--space-6);
  }

  @media (max-width: 960px) {
    .charts-grid,
    .bottom-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media print {
    .print-hide,
    .back-btn {
      display: none;
    }
  }
</style>
