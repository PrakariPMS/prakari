<script lang="ts">
  import type { DaySheetPayload } from './api/types';
  import OverlayCard from './OverlayCard.svelte';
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

<OverlayCard testid="daysheet-card" ariaLabel="Day sheet" headAlign="center" printable {onclose}>
  {#snippet heading()}
    <h2 data-testid="daysheet-title" data-day={sheet.day}>Day sheet · {officeName} · {shortDate(sheet.day)}</h2>
  {/snippet}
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
</OverlayCard>

<style>
  h3 {
    margin: 16px 0 6px;
    font-size: 12px;
    font-weight: 650;
    text-transform: uppercase;
    color: var(--secondary);
  }

  p {
    margin: 0;
  }

  .summary {
    margin-top: 16px;
    font-weight: 650;
  }

  td {
    padding: 4px 8px;
  }

  td:last-child {
    text-align: right;
  }

  .total {
    font-weight: 650;
  }
</style>
