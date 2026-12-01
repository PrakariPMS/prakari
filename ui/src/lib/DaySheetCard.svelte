<script lang="ts">
  import type { DaySheetPayload } from './api/types';
  import { shortDate } from './time';
  import { daySheetBlocks, daySheetSummary } from './menu/daySheet';

  type Props = {
    sheet: DaySheetPayload;
    officeName: string;
    onclose: () => void;
  };

  let { sheet, officeName, onclose }: Props = $props();

  const blocks = $derived(daySheetBlocks(sheet));
  const summary = $derived(daySheetSummary(sheet));
</script>

<div class="layer" data-testid="daysheet-card" role="dialog" aria-label="Day sheet">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <h2 data-testid="daysheet-title" data-day={sheet.day}>Day sheet · {officeName} · {shortDate(sheet.day)}</h2>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>
    {#each blocks as block (block.id)}
      <h3>{block.title}</h3>
      <table data-testid="daysheet-block" data-block={block.id}>
        <tbody>
          {#each block.lines as line (line.id)}
            <tr data-testid="daysheet-line">
              <td data-field="label">{line.label}</td>
              <td data-field="count">{line.count}</td>
              <td data-field="detail">{line.detail}</td>
              <td data-field="amount">{line.amount}</td>
            </tr>
          {/each}
          <tr class="total">
            <td colspan="3">Total</td>
            <td data-testid="daysheet-total">{block.total}</td>
          </tr>
        </tbody>
      </table>
    {/each}
    <table class="summary">
      <tbody>
        <tr><td>Net production</td><td data-testid="daysheet-net">{summary.net}</td></tr>
        <tr><td>Undeposited</td><td data-testid="daysheet-undeposited">{summary.undeposited}</td></tr>
        <tr><td>Undeposited bank</td><td data-testid="daysheet-undeposited-bank">{summary.undepositedBank}</td></tr>
        <tr><td>Undeposited card</td><td data-testid="daysheet-undeposited-card">{summary.undepositedCard}</td></tr>
        <tr><td>Books</td><td data-testid="daysheet-closed">{summary.closed}</td></tr>
      </tbody>
    </table>
    <p class="keys muted"><kbd>p</kbd> Print · <kbd>t</kbd> Day… · <kbd>Esc</kbd> Close</p>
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

  h3 {
    margin: 16px 0 6px;
    font-size: 12px;
    font-weight: 650;
    text-transform: uppercase;
    color: var(--secondary);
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
    margin: 0;
  }

  .keys {
    margin-top: 16px;
  }

  .muted {
    color: var(--secondary);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  .summary {
    margin-top: 16px;
    font-weight: 650;
  }

  td {
    padding: 4px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
  }

  td:last-child {
    text-align: right;
  }

  .total {
    font-weight: 650;
  }

  @media print {
    :global(.app-shell:has(> [data-testid='daysheet-card']) > :not([data-testid='daysheet-card'])) {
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
  }
</style>
