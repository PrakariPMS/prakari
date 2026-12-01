<script lang="ts">
  import type { ChartSummaryPayload } from '../api/types';
  import { BOOK_LABEL, GLANCE_TITLE, atAGlance } from './glance';

  type Props = {
    summary: ChartSummaryPayload | null;
    held: readonly string[];
    today: string;
    onbook: () => void;
  };

  let { summary, held, today, onbook }: Props = $props();

  const model = $derived(atAGlance(summary, held, today));
</script>

<section class="panel-card glance-card" data-testid="glance-card" aria-labelledby="glance-title">
  <div class="head">
    <h2 class="panel-title" id="glance-title">{GLANCE_TITLE}</h2>
    {#if model.recall !== null}
      <p class="recall" data-testid="glance-recall" title={model.recall.title} data-warning={model.recall.warning ? 'true' : undefined}>{model.recall.text}</p>
    {/if}
  </div>
  <div class="grid">
    {#each model.figures as figure (figure.key)}
      <div class="fig" data-testid={`glance-${figure.key}`}>
        <span class="label">{figure.label}</span>
        <span class="value" class:quiet={figure.quiet} data-testid={`glance-${figure.key}-value`} title={figure.title}>{figure.value}</span>
        {#if figure.detail !== ''}
          <span class="detail" data-testid={`glance-${figure.key}-detail`}>{figure.detail}</span>
        {/if}
        {#if figure.key === 'next-visit' && model.book}
          <button type="button" class="book" data-testid="glance-book" aria-keyshortcuts="b" onclick={onbook}>{BOOK_LABEL} <kbd>B</kbd></button>
        {/if}
      </div>
    {/each}
  </div>
</section>

<style>
  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .head .panel-title {
    margin: 0;
  }

  .recall {
    margin: 0;
    color: var(--muted);
    font-size: var(--text-sm);
    white-space: nowrap;
  }

  .recall[data-warning] {
    color: var(--warn-ink);
    font-weight: 600;
  }

  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    margin: var(--space-2) -14px calc(var(--space-3) * -1);
    border-top: 1px solid var(--hairline);
  }

  .fig {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    min-width: 0;
    padding: 10px 14px;
  }

  .fig:nth-child(odd) {
    border-right: 1px solid var(--hairline);
  }

  .fig:nth-child(-n + 2) {
    border-bottom: 1px solid var(--hairline);
  }

  .label {
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .value {
    color: var(--ink);
    font-size: var(--text-xl);
    font-weight: 600;
    line-height: 28px;
    font-variant-numeric: tabular-nums;
  }

  .value.quiet {
    color: var(--muted);
    font-size: var(--text-lg);
    font-weight: 500;
  }

  .detail {
    color: var(--secondary);
    font-size: var(--text-sm);
  }

  .book {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    margin-top: 2px;
    padding: 0 8px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .book:hover {
    background: var(--hover);
  }

  .book kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-bottom-width: 2px;
    border-radius: 5px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 500;
  }
</style>
