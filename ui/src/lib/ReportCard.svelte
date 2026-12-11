<script lang="ts">
  import type { ReportPayload, SavedWorklistPayload, SortDirPayload } from './api/types';
  import OverlayCard from './OverlayCard.svelte';
  import { generatedLine, reportSubtitle, reportTable } from './menu/reports';

  export type SaveWorklistDraft = {
    name: string;
    columns: string[];
    sortColumn: string | null;
    sortDir: SortDirPayload;
    shared: boolean;
  };

  type Props = {
    report: ReportPayload;
    timeZone: string;
    highlightedKey: string | null;
    filterable: boolean;
    savedWorklist?: SavedWorklistPayload | null;
    canSaveWorklist?: boolean;
    canRetireWorklist?: boolean;
    canRunBatch?: boolean;
    savingWorklist?: boolean;
    onclose: () => void;
    onexport?: () => void;
    onsaveworklist?: (draft: SaveWorklistDraft) => Promise<boolean>;
    onretireworklist?: () => void;
    onopenbatch?: () => void;
  };

  let {
    report,
    timeZone,
    highlightedKey,
    filterable,
    savedWorklist = null,
    canSaveWorklist = false,
    canRetireWorklist = false,
    canRunBatch = false,
    savingWorklist = false,
    onclose,
    onexport,
    onsaveworklist,
    onretireworklist,
    onopenbatch,
  }: Props = $props();

  const table = $derived(reportTable(report));
  const subtitle = $derived(reportSubtitle(report));

  type BarEntry = {
    key: string;
    label: string;
    display: string;
    pct: number;
  };

  type BarSummary = {
    metricLabel: string;
    entries: BarEntry[];
  };

  const barSummary = $derived.by((): BarSummary | null => {
    if (
      report.drilled ||
      report.rows.length < 2 ||
      report.rows.length > 24 ||
      table.rows.length !== report.rows.length
    ) {
      return null;
    }
    const numericColIndex = report.columns.findIndex((col, idx) => {
      if (idx === 0) return false;
      if (col.kind !== 'money' && col.kind !== 'count' && col.kind !== 'percent') return false;
      let positives = 0;
      for (const row of report.rows) {
        const cell = row.cells[idx] ?? null;
        if (typeof cell === 'number' && Number.isFinite(cell) && cell > 0) {
          positives += 1;
        }
      }
      return positives >= 2;
    });
    if (numericColIndex < 0) return null;
    const rawValues = report.rows.map((row) => {
      const cell = row.cells[numericColIndex] ?? null;
      return typeof cell === 'number' && Number.isFinite(cell) ? Math.max(0, cell) : 0;
    });
    const maxVal = Math.max(...rawValues);
    if (maxVal <= 0) return null;
    const entries: BarEntry[] = report.rows.map((row, index) => {
      const value = rawValues[index] ?? 0;
      const formatted = table.rows[index];
      return {
        key: row.key,
        label: formatted?.cells[0] ?? row.key,
        display: formatted?.cells[numericColIndex] ?? '',
        pct: Math.round((value / maxVal) * 100),
      };
    });
    return {
      metricLabel: report.columns[numericColIndex]?.label ?? '',
      entries,
    };
  });
  let panel = $state<HTMLDivElement | null>(null);
  let saveOpen = $state(false);
  let draftName = $state('');
  let selectedColumns = $state<string[]>([]);
  let sortColumn = $state('');
  let sortDir = $state<SortDirPayload>('asc');
  let shared = $state(false);
  let saveError = $state<string | null>(null);

  $effect(() => {
    panel?.querySelector('[data-highlighted="true"]')?.scrollIntoView({ block: 'nearest' });
  });

  function openSaveBuilder(): void {
    saveOpen = !saveOpen;
    if (saveOpen) {
      draftName = savedWorklist ? `${savedWorklist.name} copy` : report.title;
      selectedColumns = report.columns.map((column) => column.key);
      sortColumn = report.columns[0]?.key ?? '';
      sortDir = 'asc';
      shared = false;
      saveError = null;
    }
  }

  function toggleColumn(key: string): void {
    if (selectedColumns.includes(key)) {
      selectedColumns = selectedColumns.filter((entry) => entry !== key);
    } else {
      selectedColumns = [...selectedColumns, key];
    }
  }

  async function submitSave(event: Event): Promise<void> {
    event.preventDefault();
    if (!onsaveworklist) return;
    if (draftName.trim() === '') {
      saveError = 'Enter a worklist name.';
      return;
    }
    if (selectedColumns.length === 0) {
      saveError = 'Select at least one column.';
      return;
    }
    saveError = null;
    const ok = await onsaveworklist({
      name: draftName.trim(),
      columns: selectedColumns,
      sortColumn: sortColumn === '' ? null : sortColumn,
      sortDir,
      shared,
    });
    if (ok) saveOpen = false;
  }
</script>

<OverlayCard
  testid="report-card"
  ariaLabel={report.title}
  width="920px"
  headAlign="center"
  printable
  printHost
  drilled={report.drilled}
  bind:panelEl={panel}
  {onclose}
>
  {#snippet heading()}
    <div class="title-wrap">
      <h2 data-testid="report-title" data-report={report.name}>{report.title}</h2>
      {#if savedWorklist !== null}
        <span class="saved-badge print-hide" data-testid="report-saved-badge">
          Saved · {savedWorklist.shared ? 'Shared' : 'Personal'}
        </span>
      {/if}
    </div>
  {/snippet}
  {#snippet headerActions()}
    {#if !report.drilled && canSaveWorklist && onsaveworklist}
      <button
        type="button"
        class="tool-btn"
        class:active={saveOpen}
        data-testid="report-save-worklist"
        onclick={openSaveBuilder}
      >
        Save as worklist
      </button>
    {/if}
    {#if !report.drilled && canRunBatch && onopenbatch}
      <button
        type="button"
        class="tool-btn primary"
        data-testid="report-batch-action"
        onclick={onopenbatch}
      >
        Batch action <kbd>b</kbd>
      </button>
    {/if}
    {#if onexport}
      <button
        type="button"
        class="tool-btn"
        data-testid="report-export-csv"
        onclick={onexport}
      >
        Export CSV
      </button>
    {/if}
    {#if savedWorklist !== null && canRetireWorklist && onretireworklist}
      <button
        type="button"
        class="tool-btn"
        data-testid="report-retire-worklist"
        onclick={onretireworklist}
      >
        Retire
      </button>
    {/if}
  {/snippet}

    {#if saveOpen}
      <form class="save-panel print-hide" data-testid="save-worklist-panel" onsubmit={(event) => void submitSave(event)}>
        {#if saveError !== null}
          <p class="error" role="alert" data-testid="save-worklist-error">{saveError}</p>
        {/if}
        <div class="save-grid">
          <label class="save-field">
            <span>Worklist name</span>
            <input
              type="text"
              bind:value={draftName}
              data-testid="save-worklist-name"
              disabled={savingWorklist}
            />
          </label>
          <label class="save-field">
            <span>Sort by</span>
            <select bind:value={sortColumn} data-testid="save-worklist-sort-col" disabled={savingWorklist}>
              <option value="">Default order</option>
              {#each report.columns as column (column.key)}
                <option value={column.key}>{column.label}</option>
              {/each}
            </select>
          </label>
          <label class="save-field">
            <span>Direction</span>
            <select bind:value={sortDir} data-testid="save-worklist-sort-dir" disabled={savingWorklist}>
              <option value="asc">Ascending</option>
              <option value="desc">Descending</option>
            </select>
          </label>
        </div>
        <div class="col-picker" role="group" aria-label="Columns" data-testid="save-worklist-columns">
          <span class="muted">Columns:</span>
          {#each report.columns as column (column.key)}
            <label class="col-check">
              <input
                type="checkbox"
                checked={selectedColumns.includes(column.key)}
                data-testid="save-worklist-col-{column.key}"
                disabled={savingWorklist}
                onchange={() => toggleColumn(column.key)}
              />
              <span>{column.label}</span>
            </label>
          {/each}
        </div>
        <div class="save-foot">
          <label class="col-check">
            <input
              type="checkbox"
              bind:checked={shared}
              data-testid="save-worklist-shared"
              disabled={savingWorklist}
            />
            <span>Share with practice</span>
          </label>
          <div class="save-actions">
            <button type="button" class="tool-btn" onclick={() => (saveOpen = false)}>Cancel</button>
            <button
              type="submit"
              class="tool-btn primary"
              data-testid="save-worklist-submit"
              disabled={savingWorklist}
            >
              {savingWorklist ? 'Saving…' : 'Save worklist'}
            </button>
          </div>
        </div>
      </form>
    {/if}

    {#if subtitle !== ''}
      <p class="muted" data-testid="report-subtitle">{subtitle}</p>
    {/if}
    <p class="muted" data-testid="report-generated">{generatedLine(report, timeZone)}</p>
    {#if barSummary !== null}
      <div class="bar-strip" data-testid="report-bar-strip" aria-label={barSummary.metricLabel}>
        <div class="bar-strip-head muted">{barSummary.metricLabel}</div>
        <div class="bar-strip-rows">
          {#each barSummary.entries as entry (entry.key)}
            <div class="bar-row">
              <span class="bar-label">{entry.label}</span>
              <svg class="bar-track" viewBox="0 0 100 6" preserveAspectRatio="none" aria-hidden="true">
                <rect class="bar-bg" x="0" y="0" width="100" height="6" rx="1" />
                <rect class="bar-fill" x="0" y="0" width={entry.pct} height="6" rx="1" />
              </svg>
              <span class="bar-value right">{entry.display}</span>
            </div>
          {/each}
        </div>
      </div>
    {/if}
    <table data-testid="report-table">
      <thead>
        <tr>
          {#each table.columns as column (column.key)}
            <th class:right={column.right} data-testid="report-column" data-column={column.key}>
              <span data-field="label">{column.label}</span>
              {#if column.basis !== null}
                <small data-field="basis">{column.basis}</small>
              {/if}
            </th>
          {/each}
        </tr>
      </thead>
      <tbody>
        {#each table.rows as row (row.key)}
          <tr data-testid="report-row" data-key={row.key} data-highlighted={row.key === highlightedKey ? 'true' : 'false'} class:highlighted={row.key === highlightedKey}>
            {#each row.cells as cell, index (index)}
              <td class:right={table.columns[index]?.right} data-column={table.columns[index]?.key}>{cell}</td>
            {/each}
          </tr>
        {/each}
        {#if table.totals !== null}
          <tr class="total" data-testid="report-totals">
            {#each table.totals as cell, index (index)}
              <td class:right={table.columns[index]?.right} data-column={table.columns[index]?.key}>{cell}</td>
            {/each}
          </tr>
        {/if}
      </tbody>
    </table>
    {#if table.rows.length === 0}
      <p class="muted" data-testid="report-empty">Nothing to report for this period.</p>
    {/if}
    {#if report.definitions.length > 0}
      <dl data-testid="report-definitions">
        {#each report.definitions as definition (definition.term)}
          <dt>{definition.term}</dt>
          <dd>{definition.text}</dd>
        {/each}
      </dl>
    {/if}
    <p class="keys muted"><kbd>j</kbd>/<kbd>k</kbd> Row · <kbd>Enter</kbd> Open row ·{#if report.drilled} <kbd>Backspace</kbd> Back ·{/if} <kbd>o</kbd> Patient · <kbd>t</kbd> Period… ·{#if filterable} <kbd>f</kbd> Filter… ·{/if}{#if !report.drilled && canRunBatch} <kbd>b</kbd> Batch ·{/if} <kbd>p</kbd> Print · <kbd>x</kbd> Export CSV · <kbd>?</kbd> Keys · <kbd>Esc</kbd> Close</p>
</OverlayCard>

<style>
  .title-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .saved-badge {
    padding: 1px 6px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  .tool-btn {
    padding: 4px 10px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .tool-btn.primary,
  .tool-btn.active {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .save-panel {
    margin: 6px 0 12px;
    padding: 10px 12px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .save-grid {
    display: grid;
    grid-template-columns: 2fr 1fr 1fr;
    gap: 8px;
  }

  .save-field {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: var(--text-sm);
  }

  .save-field input,
  .save-field select {
    padding: 4px 8px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }

  .col-picker {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    font-size: var(--text-sm);
  }

  .col-check {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: var(--text-sm);
  }

  .save-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .save-actions {
    display: flex;
    gap: 6px;
  }

  .error {
    color: var(--danger);
    margin: 0;
  }

  p {
    margin: 0 0 4px;
  }

  .bar-strip {
    margin-top: 12px;
    padding: 8px 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
  }

  .bar-strip-head {
    margin-bottom: 6px;
    font-weight: 600;
  }

  .bar-strip-rows {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .bar-row {
    display: grid;
    grid-template-columns: minmax(90px, 160px) 1fr minmax(60px, 110px);
    align-items: center;
    gap: 8px;
  }

  .bar-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bar-track {
    width: 100%;
    height: 6px;
    display: block;
  }

  .bar-bg {
    fill: var(--hairline);
  }

  .bar-fill {
    fill: var(--ink);
  }

  .bar-value {
    font-variant-numeric: tabular-nums;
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

  small {
    display: block;
    font-weight: 400;
  }

  .right {
    text-align: right;
  }

  .total {
    font-weight: 650;
  }

  dl {
    margin: 16px 0 0;
  }

  dt {
    font-weight: 650;
  }

  dd {
    margin: 0 0 8px;
    color: var(--secondary);
  }
</style>
