<script lang="ts">
  import { historyLabel, historyShortLabel, stopsNewestFirst } from './historyControl';
  import type { TimelineStop } from './timeline';
  import Timeline from './Timeline.svelte';

  type Props = {
    open?: boolean;
    stops: readonly TimelineStop[];
    current: string;
    today: string;
    lastUpdated?: string | null;
    align?: 'left' | 'right';
    onchoose: (date: string) => void;
  };

  let {
    open = $bindable(false),
    stops,
    current,
    today,
    lastUpdated = null,
    align = 'left',
    onchoose,
  }: Props = $props();

  let index = $state(0);
  let triggerEl = $state<HTMLButtonElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);
  let syncedFor = '';

  const newest = $derived(stopsNewestFirst(stops));
  const past = $derived(current !== today);
  const accessibleLabel = $derived(historyLabel(current, today, lastUpdated));
  const label = $derived(historyShortLabel(current, today, lastUpdated));
  const activeId = $derived(newest[index] ? `chart-stop-${newest[index].date}` : undefined);

  function close() {
    open = false;
    triggerEl?.focus();
  }

  function choose(date: string) {
    open = false;
    onchoose(date);
    triggerEl?.focus();
  }

  function toggle() {
    open = !open;
  }

  function onTriggerKey(event: KeyboardEvent) {
    if (event.key === 'ArrowDown' && !open) {
      event.preventDefault();
      event.stopPropagation();
      open = true;
      return;
    }
    if (event.key === 'Escape' && open) {
      event.preventDefault();
      event.stopPropagation();
      close();
    }
  }

  function onBackKey(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !open) return;
    event.preventDefault();
    event.stopPropagation();
    close();
  }

  function onListKey(event: KeyboardEvent) {
    if (event.key === 'Tab' || event.key === '[' || event.key === ']') return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'ArrowDown') {
      if (newest.length === 0) return;
      index = Math.min(index + 1, newest.length - 1);
      return;
    }
    if (event.key === 'ArrowUp') {
      index = Math.max(index - 1, 0);
      return;
    }
    if (event.key === 'Enter') {
      const stop = newest[index];
      if (stop) choose(stop.date);
      return;
    }
    if (event.key === 'Escape') close();
  }

  $effect(() => {
    if (!open) {
      syncedFor = '';
      return;
    }
    const key = `${current}\n${newest.map((stop) => stop.date).join('\n')}`;
    if (syncedFor !== key) {
      syncedFor = key;
      const found = newest.findIndex((stop) => stop.date === current);
      index = found < 0 ? 0 : found;
    }
    if (listEl && document.activeElement !== listEl) listEl.focus();
  });
</script>

<div class="history" data-past={past ? 'true' : 'false'}>
  {#if past}
    <button type="button" class="back-today" data-testid="chart-back-to-today" onclick={() => choose(today)} onkeydown={onBackKey}>
      Back to today
    </button>
  {/if}
  <div class="picker">
    <button
      type="button"
      class="trigger"
      class:past
      bind:this={triggerEl}
      data-testid="chart-history"
      data-date={current}
      data-today={today}
      data-past={past ? 'true' : 'false'}
      aria-label={accessibleLabel}
      title={accessibleLabel}
      aria-haspopup="listbox"
      aria-expanded={open}
      aria-controls="chart-history-menu"
      onclick={toggle}
      onkeydown={onTriggerKey}
    >
      <span class="label">{label}</span>
      <svg class="caret" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 9l6 6 6-6"></path></svg>
    </button>
    {#if open}
      <button type="button" class="scrim" tabindex="-1" aria-label="Close chart history" onclick={close}></button>
      <div
        id="chart-history-menu"
        class="menu"
        class:align-right={align === 'right'}
        role="listbox"
        tabindex="0"
        aria-label="Chart dates"
        aria-activedescendant={activeId}
        data-testid="chart-history-menu"
        bind:this={listEl}
        onkeydown={onListKey}
        onpointerdown={(event) => event.stopPropagation()}
      >
        <Timeline stops={newest} {current} active={index} onchoose={choose} />
      </div>
    {/if}
  </div>
</div>

<style>
  .history {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .picker {
    position: relative;
  }

  .trigger,
  .back-today {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 24px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
    cursor: pointer;
  }

  .trigger {
    position: relative;
    z-index: 8;
  }

  .back-today {
    position: relative;
    z-index: 8;
    font-weight: 500;
  }

  .trigger:hover,
  .back-today:hover {
    border-color: var(--accent);
    color: var(--ink);
  }

  .trigger.past {
    background: var(--warn-fill);
    color: var(--warn-ink);
    border-color: var(--warn-ink);
  }

  .trigger.past:hover {
    background: var(--warn-fill);
  }

  .label {
    font-variant-numeric: tabular-nums;
  }

  .caret {
    flex: 0 0 auto;
  }

  .scrim {
    position: fixed;
    z-index: 6;
    inset: 0;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    cursor: default;
  }

  .menu {
    position: absolute;
    z-index: 7;
    top: calc(100% + var(--space-1));
    left: 0;
    right: auto;
    display: flex;
    flex-direction: column;
    min-width: 196px;
    max-height: 280px;
    overflow: auto;
    padding: 4px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .menu.align-right {
    left: auto;
    right: 0;
  }

  .menu:focus {
    outline: none;
  }
</style>
