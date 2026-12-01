<script lang="ts">
  import { NOTHING_RECORDED, SELECT_A_TOOTH, type PanelColumn, type PanelRow } from './toothPanel';

  type Props = {
    title: string;
    columns: PanelColumn[];
    selectedEntryId: string | null;
    onselect: (entryId: string) => void;
  };

  let { title, columns, selectedEntryId, onselect }: Props = $props();
</script>

{#snippet rowBody(row: PanelRow)}
  <span class="swatch k-{row.state}" aria-hidden="true"></span>
  <span class="lines">
    <span class="lead" class:tag={row.state === 'planned'}>{row.lead}</span><span class="sep">{' · '}</span><span class="what">{row.what}</span>{#if row.by !== null}<span class="sep">{' · '}</span><span class="by">{row.by}</span>{/if}
  </span>
{/snippet}

<section class="panel-card tooth-panel" data-testid="tooth-panel" aria-labelledby="tooth-panel-title" aria-live="polite">
  <h2 class="panel-title" id="tooth-panel-title" data-testid="tooth-panel-title">{title === '' ? 'Tooth' : title}</h2>
  {#if title === ''}
    <p class="prompt" data-testid="tooth-panel-empty">{SELECT_A_TOOTH}</p>
  {:else}
    <div class="columns">
      {#each columns as column (column.key)}
        <div class="column" class:empty={column.rows.length === 0} data-testid={`tooth-panel-${column.key}`}>
          <h3 class="column-title">{column.title}</h3>
          {#if column.rows.length === 0}
            <p class="none">{NOTHING_RECORDED}</p>
          {:else}
            <ul>
              {#each column.rows as row (row.key)}
                {@const entryId = row.entryId}
                <li data-testid="tooth-panel-row" data-state={row.state}>
                  {#if entryId !== null}
                    <button
                      type="button"
                      class="row"
                      class:on={entryId === selectedEntryId}
                      data-entry-id={entryId}
                      title={row.text}
                      onclick={() => onselect(entryId)}
                    >
                      {@render rowBody(row)}
                    </button>
                  {:else}
                    <span class="row" title={row.text}>
                      {@render rowBody(row)}
                    </span>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</section>

<style>
  .tooth-panel {
    padding: 10px var(--space-3);
    display: flex;
    gap: var(--space-3);
    min-width: 0;
    min-height: 0;
  }

  .prompt {
    flex: 1 1 auto;
    margin: 0;
    color: var(--muted);
  }

  .tooth-panel > .panel-title {
    flex: 0 0 64px;
    margin: 0;
    line-height: 16px;
  }

  .columns {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    align-items: flex-start;
    gap: var(--space-4);
    padding-right: 4px;
    overflow: auto;
  }

  .column {
    flex: 1 1 0;
    min-width: 0;
  }

  .column.empty {
    flex: 0 0 auto;
  }

  .column-title {
    margin: 0 0 2px;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .none {
    margin: 0;
    color: var(--muted);
    font-size: var(--text-sm);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li + li {
    margin-top: var(--space-1);
  }

  .row {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    width: calc(100% + 8px);
    padding: 2px 4px;
    margin-left: -4px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--ink);
    font: inherit;
    text-align: left;
  }

  button.row:hover {
    background: var(--hover);
  }

  button.row.on {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .lines {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    column-gap: 4px;
    min-width: 0;
    flex: 1 1 auto;
  }

  .sep {
    display: none;
  }

  .what {
    grid-row: 1;
    grid-column: 1 / -1;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    overflow-wrap: anywhere;
    font-size: var(--text-sm);
    font-weight: 600;
    line-height: 15px;
  }

  .lead,
  .by {
    grid-row: 2;
    color: var(--secondary);
    font-size: var(--text-xs);
    line-height: 14px;
    font-variant-numeric: tabular-nums;
  }

  .lead {
    white-space: nowrap;
  }

  .by {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .by::before {
    content: '· ';
  }

  .lead.tag {
    color: var(--planned-ink);
    font-weight: 700;
    letter-spacing: 0.04em;
  }

  .swatch {
    flex: none;
    margin-top: 3px;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    background: var(--tooth);
    border: 1px solid var(--tooth-line);
  }

  .swatch.k-existing {
    background: var(--fill-existing);
    border-color: var(--fill-existing);
  }

  .swatch.k-completed {
    background: var(--fill-completed);
    border-color: var(--fill-completed);
  }

  .swatch.k-planned {
    border: 1.2px dashed var(--hatch-planned);
    background:
      repeating-linear-gradient(135deg, var(--hatch-planned) 0 1px, transparent 1px 3.5px),
      var(--pat-planned-bg);
  }

  .swatch.k-condition {
    border-color: var(--cond-dot);
    background:
      radial-gradient(circle, var(--cond-dot) 0.8px, transparent 1px) 0 0 / 3.5px 3.5px,
      var(--pat-cond-bg);
  }

  .swatch.k-note {
    border-color: var(--secondary);
    background: transparent;
    border-radius: 50%;
  }
</style>
