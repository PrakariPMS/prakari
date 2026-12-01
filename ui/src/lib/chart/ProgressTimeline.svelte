<script lang="ts">
  import type { ChartEntryPayload, ChartNotePayload } from '../api/types';
  import { buildProgressTimeline, type ProgressFilter } from './progressTimeline';

  type Props = {
    entries: readonly ChartEntryPayload[];
    notes: readonly ChartNotePayload[] | null;
    timeZone: string;
    viewedDay: string | null;
    selectedTeeth: readonly (string | number)[];
    selectedEntryId: string | null;
    onselectentry: (entryId: string) => void;
    onsplitview: () => void;
  };

  let {
    entries,
    notes,
    timeZone,
    viewedDay,
    selectedTeeth,
    selectedEntryId,
    onselectentry,
    onsplitview,
  }: Props = $props();

  let filter = $state<ProgressFilter>('all');

  const rows = $derived(
    buildProgressTimeline({
      entries,
      notes,
      timeZone,
      viewedDay,
      filter,
      selectedTeeth,
    }),
  );

  const toothFilterLabel = $derived(
    selectedTeeth.length === 0
      ? 'Selected tooth'
      : selectedTeeth.length === 1
        ? `Tooth #${selectedTeeth[0]}`
        : `Teeth (${selectedTeeth.length})`,
  );
</script>

<section class="panel-card timeline" data-testid="progress-timeline" aria-labelledby="progress-timeline-title">
  <div class="head">
    <h2 class="panel-title" id="progress-timeline-title">Progress timeline</h2>
    <div class="filters" role="tablist" aria-label="Filter progress timeline">
      <button type="button" class="chip" class:active={filter === 'all'} role="tab" aria-selected={filter === 'all'} data-testid="timeline-filter-all" onclick={() => (filter = 'all')}>All</button>
      <button type="button" class="chip" class:active={filter === 'tooth'} role="tab" aria-selected={filter === 'tooth'} data-testid="timeline-filter-tooth" onclick={() => (filter = 'tooth')}>{toothFilterLabel}</button>
      <button type="button" class="chip" class:active={filter === 'notes'} role="tab" aria-selected={filter === 'notes'} data-testid="timeline-filter-notes" onclick={() => (filter = 'notes')}>Notes</button>
      <button type="button" class="chip" class:active={filter === 'planned'} role="tab" aria-selected={filter === 'planned'} data-testid="timeline-filter-planned" onclick={() => (filter = 'planned')}>Planned</button>
      <button type="button" class="chip" class:active={filter === 'completed'} role="tab" aria-selected={filter === 'completed'} data-testid="timeline-filter-completed" onclick={() => (filter = 'completed')}>Completed</button>
    </div>
    <button type="button" class="mode-btn" data-testid="timeline-split-toggle" onclick={onsplitview}>Split view</button>
  </div>

  {#if filter === 'tooth' && selectedTeeth.length === 0}
    <p class="empty" data-testid="timeline-empty">Select a tooth on the odontogram to filter by tooth.</p>
  {:else if rows.length === 0}
    <p class="empty" data-testid="timeline-empty">No matching chart entries or notes.</p>
  {:else}
    <ul class="list" data-testid="timeline-list">
      {#each rows as row (row.id)}
        <li class="item" data-testid="timeline-row" data-kind={row.kind} data-state={row.state}>
          {#if row.entryId !== null}
            <button
              type="button"
              class="row-btn"
              class:selected={row.entryId === selectedEntryId}
              data-entry-id={row.entryId}
              onclick={() => row.entryId !== null && onselectentry(row.entryId)}
            >
              <span class="date mono">{row.dateLabel}</span>
              <span class="badge s-{row.state}">{row.badge}</span>
              {#if row.target !== ''}
                <span class="target mono">{row.target}</span>
              {/if}
              <span class="title">{row.title}</span>
              {#if row.meta !== ''}
                <span class="meta">{row.meta}</span>
              {/if}
            </button>
          {:else}
            <div class="row-note">
              <span class="date mono">{row.dateLabel}</span>
              <span class="badge s-note" class:unsigned={row.unsigned}>{row.unsigned ? 'Unsigned' : 'Note'}</span>
              {#if row.target !== ''}
                <span class="target mono">{row.target}</span>
              {/if}
              <span class="title">{row.title}</span>
              {#if row.meta !== ''}
                <span class="meta">{row.meta}</span>
              {/if}
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .timeline {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    padding: var(--space-2) var(--space-3);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .head .panel-title {
    margin: 0;
    margin-right: var(--space-1);
  }

  .filters {
    display: inline-flex;
    flex-wrap: wrap;
    gap: var(--space-1);
  }

  .chip,
  .mode-btn {
    height: 24px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 999px;
    background: var(--ground);
    color: var(--secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
  }

  .chip.active {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent-ink);
  }

  .mode-btn {
    margin-left: auto;
    border-radius: 6px;
    background: var(--surface);
  }

  .mode-btn:hover,
  .chip:hover {
    border-color: var(--accent);
  }

  .empty {
    margin: var(--space-2) 0;
    font-size: var(--text-sm);
    color: var(--muted);
  }

  .list {
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .row-btn,
  .row-note {
    width: 100%;
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-size: var(--text-sm);
    text-align: left;
  }

  .row-btn {
    cursor: pointer;
  }

  .row-btn:hover {
    background: var(--ground);
  }

  .row-btn.selected {
    background: var(--accent-soft);
  }

  .date {
    flex: none;
    width: 84px;
    font-size: var(--text-xs);
    color: var(--muted);
  }

  .badge {
    flex: none;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: var(--text-xs);
    font-weight: 650;
    background: var(--ground);
    color: var(--secondary);
  }

  .badge.s-planned {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .badge.s-condition,
  .badge.unsigned {
    background: var(--warn-fill);
    color: var(--warn-ink);
  }

  .target {
    flex: none;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--secondary);
  }

  .title {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    flex: none;
    max-width: 240px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--text-xs);
    color: var(--muted);
  }
</style>
