<script lang="ts">
  import { needsPermission } from '../labels';
  import type { ContextRow } from './contextRows';

  type Props = {
    x: number;
    y: number;
    rows: ContextRow[];
    onchoose: (row: ContextRow) => void;
    onclose: () => void;
  };

  let { x, y, rows, onchoose, onclose }: Props = $props();
  let index = $state(0);
  let menuEl = $state<HTMLDivElement | null>(null);

  function isUnavailable(row: ContextRow | undefined): boolean {
    return row?.dimmed === true || row?.disabled === true;
  }

  function highlightIndex(listed: readonly ContextRow[], from: number): number {
    if (listed.length === 0) return -1;
    const start = Math.max(0, Math.min(from, listed.length - 1));
    for (let offset = 0; offset < listed.length; offset += 1) {
      const at = (start + offset) % listed.length;
      if (!isUnavailable(listed[at])) return at;
    }
    return -1;
  }

  function stepEnabled(listed: readonly ContextRow[], from: number, delta: 1 | -1): number {
    for (let offset = 1; offset <= listed.length; offset += 1) {
      const at = (from + delta * offset + listed.length * offset) % listed.length;
      if (!isUnavailable(listed[at])) return at;
    }
    return -1;
  }

  const activeIndex = $derived(highlightIndex(rows, index));

  $effect(() => {
    rows;
    index = 0;
    menuEl?.focus();
  });

  function onMenuKey(event: KeyboardEvent) {
    if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    if (rows.length === 0) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      event.stopPropagation();
      index = stepEnabled(rows, activeIndex, 1);
      return;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      event.stopPropagation();
      index = stepEnabled(rows, activeIndex, -1);
      return;
    }
    if (event.key === 'Enter') {
      event.preventDefault();
      event.stopPropagation();
      const row = activeIndex >= 0 ? rows[activeIndex] : undefined;
      if (row) onchoose(row);
      return;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onclose();
    }
  }
</script>

<button type="button" class="scrim" aria-label="Close menu" onclick={onclose}></button>
<div
  class="menu"
  role="menu"
  tabindex="0"
  data-testid="chart-context-menu"
  style:left="{x}px"
  style:top="{y}px"
  bind:this={menuEl}
  onkeydown={onMenuKey}
>
  {#each rows as row, i (row.id)}
    <button
      type="button"
      role="menuitem"
      class="row"
      class:dimmed={isUnavailable(row)}
      disabled={row.disabled === true}
      data-testid="context-row"
      data-row={row.id}
      data-active={i === activeIndex ? 'true' : 'false'}
      onclick={() => {
        if (row.disabled !== true) onchoose(row);
      }}
    >
      <span class="label">{row.label}</span>
      {#if row.permission}
        <span class="hint">{needsPermission(row.permission)}</span>
      {/if}
      {#if row.disabled === true && row.reason}
        <span class="hint">{row.reason}</span>
      {/if}
    </button>
  {/each}
</div>

<style>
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
    position: fixed;
    z-index: 7;
    display: flex;
    flex-direction: column;
    min-width: 180px;
    max-height: 320px;
    overflow: auto;
    padding: 4px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .menu:focus {
    outline: none;
  }

  button[role='menuitem'] {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font-size: 13px;
    font-weight: 600;
    text-align: left;
  }

  button[role='menuitem'].dimmed {
    color: var(--muted);
  }

  button[role='menuitem'][data-active='true'] {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .hint {
    color: var(--muted);
    font-size: 12px;
    font-weight: 400;
  }
</style>
