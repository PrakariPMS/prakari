<script lang="ts">
  import OverlayCard from './OverlayCard.svelte';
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

<OverlayCard
  testid="reviews-card"
  ariaLabel={REVIEWS_TITLE}
  title={REVIEWS_TITLE}
  titleTestid="reviews-title"
  headAlign="center"
  {onclose}
>
  {#snippet headerActions()}
    {#if busy}<WorkingNote testid="reviews-working" text="Working…" />{/if}
  {/snippet}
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
    {#if canReview}<kbd>r</kbd> Mark reviewed · {/if}{#if canFlag}<kbd>f</kbd> Flag · {/if}{#if canUndo}<kbd>u</kbd> Undo my last review · {/if}<kbd>j</kbd>/<kbd>k</kbd> Move · <kbd>Esc</kbd> Close
  </p>
</OverlayCard>

<style>
  p {
    margin: 0;
  }

  .uses {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .uses li {
    padding: 8px;
    border-bottom: 1px solid var(--hairline);
    border-radius: 6px;
  }

  .uses li.highlighted {
    background: var(--hover);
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
