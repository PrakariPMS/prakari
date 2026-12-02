<script lang="ts">
  import type {
    ExceptionActionPayload,
    ExceptionItemPayload,
    ExceptionKindPayload,
    ExceptionSeverityPayload,
    ExceptionThresholdUpdateRequest,
  } from './api/types';
  import {
    itemKeyOf,
    visibleItemsOf,
    type ExceptionsCardState,
  } from './exceptionsCardState';
  import {
    EXCEPTION_SEVERITIES,
    buildThresholdUpdates,
    categoryMetaOf,
    draftsFromThresholds,
    exceptionActionLabel,
    visibleCategoriesFor,
    type ThresholdDrafts,
  } from './menu/exceptions';
  import { displayName } from './time';

  type Props = {
    card: ExceptionsCardState;
    officeName: string;
    privacy: boolean;
    permissions: readonly string[];
    canEditThresholds: boolean;
    onclose: () => void;
    onrefresh: () => void;
    onfilter: (kind: ExceptionKindPayload | null) => void;
    ontogglesettings: () => void;
    onselect: (itemKey: string) => void;
    ontakeaction: (item: ExceptionItemPayload, action?: ExceptionActionPayload) => void;
    onsavethresholds: (updates: ExceptionThresholdUpdateRequest[]) => void;
  };

  let {
    card,
    officeName,
    privacy,
    permissions,
    canEditThresholds,
    onclose,
    onrefresh,
    onfilter,
    ontogglesettings,
    onselect,
    ontakeaction,
    onsavethresholds,
  }: Props = $props();

  const busy = $derived(card.phase === 'loading' || card.phase === 'posting');
  const allItems = $derived(card.feed?.items ?? []);
  const visibleItems = $derived(visibleItemsOf(card));
  const presentKinds = $derived(new Set(allItems.map((item) => item.kind)));
  const categories = $derived(visibleCategoriesFor(permissions, presentKinds));

  let drafts = $state<ThresholdDrafts>({} as ThresholdDrafts);
  let draftError = $state<string | null>(null);

  $effect(() => {
    drafts = draftsFromThresholds(card.thresholds);
    draftError = null;
  });

  function countForKind(kind: ExceptionKindPayload): number {
    let count = 0;
    for (const item of allItems) {
      if (item.kind === kind) count += 1;
    }
    return count;
  }

  function itemsForSeverity(severity: ExceptionSeverityPayload): readonly ExceptionItemPayload[] {
    return visibleItems.filter((item) => item.severity === severity);
  }

  function summaryText(item: ExceptionItemPayload): string {
    if (!privacy || item.patient_name === null) return item.summary;
    const masked = displayName(item.patient_name, true);
    return item.summary.replace(item.patient_name, masked);
  }

  function submitThresholds(event: Event): void {
    event.preventDefault();
    const result = buildThresholdUpdates(card.thresholds, drafts);
    if ('error' in result) {
      draftError = result.error;
      return;
    }
    draftError = null;
    onsavethresholds(result.updates);
  }
</script>

<div
  class="layer"
  data-testid="daily-exceptions-card"
  data-phase={card.phase}
  role="dialog"
  aria-label="Daily exceptions"
>
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2>Daily exceptions · {officeName}</h2>
        <p class="muted" data-testid="exceptions-summary">
          {#if card.feed !== null}
            <span data-testid="exceptions-count-urgent">{card.feed.urgent_count}</span> urgent ·
            <span data-testid="exceptions-count-important">{card.feed.important_count}</span> important ·
            <span data-testid="exceptions-count-fyi">{card.feed.fyi_count}</span> FYI
          {:else if card.phase === 'loading'}
            Loading daily exceptions…
          {:else}
            Threshold configuration
          {/if}
        </p>
      </div>
      <div class="head-actions">
        {#if card.feed !== null}
          <button
            type="button"
            class="action"
            data-testid="exceptions-refresh"
            disabled={busy}
            onclick={onrefresh}
          >
            Refresh <kbd>r</kbd>
          </button>
        {/if}
        {#if canEditThresholds}
          <button
            type="button"
            class="action"
            class:primary={card.settingsOpen}
            data-testid="exceptions-thresholds-toggle"
            disabled={busy}
            onclick={ontogglesettings}
          >
            Thresholds <kbd>t</kbd>
          </button>
        {/if}
        <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
      </div>
    </div>

    {#if card.error !== null}
      <p class="error" role="alert" data-testid="exceptions-error">{card.error}</p>
    {/if}

    {#if card.settingsOpen && canEditThresholds}
      <form
        class="thresholds"
        data-testid="exceptions-thresholds-panel"
        onsubmit={submitThresholds}
      >
        <div class="thresholds-head">
          <h3>Severity thresholds</h3>
          <p class="muted">
            Changes apply immediately across the practice and reclassify open exceptions.
          </p>
        </div>
        {#if draftError !== null}
          <p class="error" role="alert" data-testid="exceptions-thresholds-error">{draftError}</p>
        {/if}
        <table class="thresholds-table" data-testid="exceptions-thresholds-table">
          <thead>
            <tr>
              <th>Category</th>
              <th>Rule</th>
              <th>FYI</th>
              <th>Important</th>
              <th>Urgent</th>
            </tr>
          </thead>
          <tbody>
            {#each card.thresholds as row (row.kind)}
              {@const meta = categoryMetaOf(row.kind)}
              {@const draft = drafts[row.kind]}
              {#if draft}
                <tr data-testid="threshold-row-{row.kind}">
                  <td>{meta.label}</td>
                  <td class="muted">{meta.unitLabel}</td>
                  <td>
                    <input
                      type="number"
                      min="0"
                      class="threshold-input mono"
                      aria-label="{meta.label} FYI threshold"
                      data-testid="threshold-{row.kind}-fyi"
                      disabled={busy}
                      bind:value={draft.fyi}
                    />
                  </td>
                  <td>
                    <input
                      type="number"
                      min="0"
                      class="threshold-input mono"
                      aria-label="{meta.label} Important threshold"
                      data-testid="threshold-{row.kind}-important"
                      disabled={busy}
                      bind:value={draft.important}
                    />
                  </td>
                  <td>
                    <input
                      type="number"
                      min="0"
                      class="threshold-input mono"
                      aria-label="{meta.label} Urgent threshold"
                      data-testid="threshold-{row.kind}-urgent"
                      disabled={busy}
                      bind:value={draft.urgent}
                    />
                  </td>
                </tr>
              {/if}
            {/each}
          </tbody>
        </table>
        <div class="thresholds-actions">
          <button
            type="submit"
            class="action primary"
            data-testid="exceptions-thresholds-save"
            disabled={busy}
          >
            Save thresholds
          </button>
        </div>
      </form>
    {/if}

    {#if card.feed !== null}
      <div class="chips" role="group" aria-label="Filter by category" data-testid="exceptions-chips">
        <button
          type="button"
          class="chip"
          class:active={card.kindFilter === null}
          aria-pressed={card.kindFilter === null}
          data-testid="exceptions-chip-all"
          disabled={busy}
          onclick={() => onfilter(null)}
        >
          All ({allItems.length})
        </button>
        {#each categories as category (category.kind)}
          {@const count = countForKind(category.kind)}
          <button
            type="button"
            class="chip"
            class:active={card.kindFilter === category.kind}
            aria-pressed={card.kindFilter === category.kind}
            data-testid="exceptions-chip-{category.kind}"
            disabled={busy}
            onclick={() => onfilter(card.kindFilter === category.kind ? null : category.kind)}
          >
            {category.shortLabel} ({count})
          </button>
        {/each}
      </div>

      {#if visibleItems.length === 0}
        <p class="muted" data-testid="exceptions-empty">No exceptions match this filter.</p>
      {:else}
        {#each EXCEPTION_SEVERITIES as group (group.id)}
          {@const rows = itemsForSeverity(group.id)}
          <section
            class="severity-section"
            data-testid="exceptions-section-{group.id}"
            data-count={rows.length}
            aria-label={group.label}
          >
            <div class="section-head">
              <span class="badge severity-{group.id}">{group.label}</span>
              <span class="mono muted" data-testid="exceptions-section-count-{group.id}">
                {rows.length}
              </span>
            </div>
            {#if rows.length === 0}
              <p class="muted section-empty">None</p>
            {:else}
              <table>
                <thead>
                  <tr>
                    <th>Category</th>
                    <th>Exception</th>
                    <th>Patient</th>
                    <th>Actions</th>
                  </tr>
                </thead>
                <tbody>
                  {#each rows as item (itemKeyOf(item))}
                    {@const key = itemKeyOf(item)}
                    {@const highlighted = card.selectedKey === key}
                    <tr
                      data-testid="exception-row"
                      data-kind={item.kind}
                      data-severity={item.severity}
                      data-target-id={item.target_id}
                      data-highlighted={highlighted ? 'true' : 'false'}
                      class:highlighted
                      onclick={() => onselect(key)}
                    >
                      <td data-field="kind">{categoryMetaOf(item.kind).shortLabel}</td>
                      <td data-field="summary">{summaryText(item)}</td>
                      <td data-field="patient">
                        {#if item.patient_name !== null}
                          {displayName(item.patient_name, privacy)}
                        {:else}
                          <span class="muted">Office</span>
                        {/if}
                      </td>
                      <td class="actions">
                        {#if item.allowed_actions.length > 0}
                          <button
                            type="button"
                            class="action primary"
                            data-testid="exception-take-action"
                            data-action={item.allowed_actions[0]}
                            disabled={busy}
                            onclick={(event) => {
                              event.stopPropagation();
                              ontakeaction(item, item.allowed_actions[0]);
                            }}
                          >
                            {exceptionActionLabel(item.allowed_actions[0])}
                          </button>
                          {#each item.allowed_actions.slice(1) as secondary (secondary)}
                            <button
                              type="button"
                              class="action"
                              data-testid="exception-secondary-action"
                              data-action={secondary}
                              disabled={busy}
                              onclick={(event) => {
                                event.stopPropagation();
                                ontakeaction(item, secondary);
                              }}
                            >
                              {exceptionActionLabel(secondary)}
                            </button>
                          {/each}
                        {:else}
                          <span class="muted">View only</span>
                        {/if}
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {/if}
          </section>
        {/each}
      {/if}
    {:else if card.phase === 'loading'}
      <p class="muted" data-testid="exceptions-loading">Loading exceptions…</p>
    {/if}

    <div class="foot">
      <p class="keys muted">
        <kbd>j</kbd>/<kbd>k</kbd> Row · <kbd>Enter</kbd> Take action · <kbd>r</kbd> Refresh
        {#if canEditThresholds}
          · <kbd>t</kbd> Thresholds
        {/if}
        · <kbd>Esc</kbd> Close
      </p>
    </div>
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
    padding: 6vh 16px 16px;
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: color-mix(in srgb, var(--ink) 35%, transparent);
    cursor: default;
  }

  .panel {
    position: relative;
    z-index: 1;
    width: min(1080px, 100%);
    max-height: calc(100vh - 10vh - 16px);
    overflow: auto;
    padding: 0 16px 16px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 0 8px;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h3 {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 650;
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-xl);
    line-height: 1;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 8px 0 14px;
  }

  .chip {
    padding: 4px 10px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .chip.active {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .severity-section {
    margin-bottom: 14px;
  }

  .section-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 6px;
  }

  .section-empty {
    margin: 4px 0 8px;
    font-size: var(--text-sm);
  }

  .badge {
    display: inline-block;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: var(--text-sm);
    font-weight: 600;
    border: 1px solid var(--hairline);
  }

  .severity-urgent {
    color: var(--danger);
    border-color: var(--danger);
  }

  .severity-important {
    color: var(--accent);
    border-color: var(--accent);
  }

  .severity-fyi {
    color: var(--secondary);
  }

  .thresholds {
    margin: 8px 0 16px;
    padding: 12px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
  }

  .thresholds-head {
    margin-bottom: 8px;
  }

  .thresholds-head p {
    margin: 2px 0 0;
    font-size: var(--text-sm);
  }

  .threshold-input {
    width: 72px;
    padding: 3px 6px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .thresholds-actions {
    display: flex;
    justify-content: flex-end;
    margin-top: 10px;
  }

  .error {
    margin: 8px 0;
    color: var(--danger);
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
    vertical-align: top;
  }

  th {
    color: var(--secondary);
    font-weight: 600;
    font-size: var(--text-sm);
  }

  tr.highlighted td {
    background: var(--hairline);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .action {
    padding: 3px 8px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .action.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    margin-top: 12px;
  }

  .keys {
    margin: 0;
    font-size: var(--text-sm);
  }

  .muted {
    color: var(--secondary);
  }
</style>
