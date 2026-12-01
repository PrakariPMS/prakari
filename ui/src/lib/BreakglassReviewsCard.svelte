<script lang="ts">
  import WorkingNote from './WorkingNote.svelte';
  import { REVIEWS_TITLE } from './menu/breakglass';
  import type { ReviewRowView } from './menu/breakglass';

  type Props = {
    rows: readonly ReviewRowView[];
    canReview: boolean;
    canFlag: boolean;
    canUndo: boolean;
    busy: boolean;
    onclose: () => void;
  };

  let { rows, canReview, canFlag, canUndo, busy, onclose }: Props = $props();
</script>

<div class="layer" data-testid="reviews-card" role="dialog" aria-label={REVIEWS_TITLE}>
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <h2 data-testid="reviews-title">{REVIEWS_TITLE}</h2>
      {#if busy}<WorkingNote testid="reviews-working" text="Working…" />{/if}
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>
    {#if rows.length === 0}
      <p class="muted" data-testid="reviews-empty">No break-glass uses are waiting for review.</p>
    {:else}
      <ul class="uses">
        {#each rows as row (row.id)}
          <li data-testid="review-row" data-use-id={row.id} data-highlighted={row.highlighted ? 'true' : 'false'} data-overdue={row.overdue ? 'true' : 'false'} class:highlighted={row.highlighted}>
            <div class="line">
              <span class="mono" data-field="when">{row.when}</span>
              <span data-field="user">{row.user}</span>
              <span data-field="patient">{row.patient}</span>
              <span data-field="reason">{row.reason}</span>
              {#if row.overdue}<span class="chip" data-field="overdue">Overdue</span>{/if}
            </div>
            <p class="note" data-field="note">{row.note}</p>
          </li>
        {/each}
      </ul>
    {/if}
    <p class="keys muted" data-testid="reviews-keys">
      {#if canReview}<kbd>r</kbd> Mark reviewed · {/if}{#if canFlag}<kbd>f</kbd> Flag · {/if}{#if canUndo}<kbd>u</kbd> Undo my last review · {/if}<kbd>j</kbd>/<kbd>k</kbd> Move · <kbd>Esc</kbd> Close card
    </p>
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
    margin: 0;
  }

  .keys {
    margin-top: 16px;
  }

  .muted {
    color: var(--secondary);
  }

  .uses {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .uses li {
    padding: 6px 8px;
    border: 1px solid transparent;
    border-radius: 8px;
  }

  .uses li.highlighted {
    border-color: var(--secondary);
    font-weight: 600;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
  }

  .note {
    margin-top: 4px;
    font-weight: 400;
    color: var(--secondary);
  }

  .chip {
    padding: 1px 8px;
    border: 1px solid var(--warn-ink);
    border-radius: 999px;
    background: var(--warn-fill);
    color: var(--warn-ink);
    font-size: 11px;
    font-weight: 650;
  }
</style>
