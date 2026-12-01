<script lang="ts">
  import type { ReportPayload } from './api/types';
  import { generatedLine, reportSubtitle, reportTable } from './menu/reports';

  type Props = {
    report: ReportPayload;
    timeZone: string;
    highlightedKey: string | null;
    filterable: boolean;
    onclose: () => void;
  };

  let { report, timeZone, highlightedKey, filterable, onclose }: Props = $props();

  const table = $derived(reportTable(report));
  const subtitle = $derived(reportSubtitle(report));
  let panel = $state<HTMLDivElement | null>(null);

  $effect(() => {
    panel?.querySelector('[data-highlighted="true"]')?.scrollIntoView({ block: 'nearest' });
  });
</script>

<div class="layer" data-testid="report-card" data-print-host data-drilled={report.drilled} role="dialog" aria-label={report.title}>
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel" bind:this={panel}>
    <div class="head">
      <h2 data-testid="report-title" data-report={report.name}>{report.title}</h2>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>
    {#if subtitle !== ''}
      <p class="muted" data-testid="report-subtitle">{subtitle}</p>
    {/if}
    <p class="muted" data-testid="report-generated">{generatedLine(report, timeZone)}</p>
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
    <p class="keys muted"><kbd>j</kbd>/<kbd>k</kbd> Row · <kbd>Enter</kbd> Open row ·{#if report.drilled} <kbd>Backspace</kbd> Back ·{/if} <kbd>o</kbd> Patient · <kbd>t</kbd> Period… ·{#if filterable} <kbd>f</kbd> Filter… ·{/if} <kbd>p</kbd> Print · <kbd>x</kbd> Export CSV · <kbd>?</kbd> Keys · <kbd>Esc</kbd> Close</p>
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
    background: rgba(18, 21, 28, 0.35);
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
    box-shadow: 0 16px 40px rgba(16, 24, 40, 0.16);
    font-size: 13px;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 0 8px;
  }

  h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: 20px;
    line-height: 1;
  }

  p {
    margin: 0 0 4px;
  }

  .keys {
    margin-top: 16px;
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

  small {
    display: block;
    font-weight: 400;
  }

  .right {
    text-align: right;
  }

  tr.highlighted td {
    background: var(--hairline);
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

    tr.highlighted td {
      background: transparent;
    }
  }
</style>
