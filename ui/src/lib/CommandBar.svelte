<script lang="ts">
  import WorkingNote from './WorkingNote.svelte';
  import type { Snippet } from 'svelte';

  type Props = {
    children: Snippet;
    patientLabel: string;
    chartNumber: string | null;
    patientId: string | null;
    working: boolean;
    notice?: string | null;
  };

  let { children, patientLabel, chartNumber, patientId, working, notice = null }: Props = $props();
  let root = $state<HTMLDivElement | null>(null);

  $effect(() => {
    const node = root;
    const parent = node?.parentElement ?? null;
    if (node === null || parent === null) return;
    const apply = () => {
      const space = Math.ceil(node.getBoundingClientRect().height);
      parent.style.setProperty('--command-bar-offset', `${space}px`);
    };
    apply();
    const observer = new ResizeObserver(apply);
    observer.observe(node);
    return () => {
      observer.disconnect();
      parent.style.removeProperty('--command-bar-offset');
    };
  });
</script>

<div class="command-bar" data-testid="command-bar" data-working={working ? 'true' : undefined} bind:this={root}>
  {#if notice !== null}
    <p class="clock-skew" data-testid="clock-skew" role="status">{notice}</p>
  {/if}
  <div class="patient-chip" class:none={patientId === null} data-testid="current-patient" data-patient-id={patientId ?? ''}>
    <span class="patient-name" data-testid="current-patient-name" title={patientLabel}>{patientLabel}</span>
    {#if chartNumber !== null && chartNumber !== ''}
      <span class="patient-chart mono" data-testid="current-patient-chart">{chartNumber}</span>
    {/if}
  </div>
  {@render children()}
  <div class="working-slot">
    {#if working}
      <WorkingNote testid="menu-working" />
    {/if}
  </div>
</div>

<style>
  .command-bar {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 4;
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) 64px;
    grid-template-rows: auto auto 44px;
    column-gap: var(--space-3);
    padding: 0 var(--space-3);
    align-items: center;
    background: var(--surface);
    border-top: 1px solid var(--hairline);
  }

  .clock-skew {
    grid-row: 1;
    grid-column: 1 / -1;
    margin: 0;
    font-size: var(--text-xs);
    line-height: 16px;
    text-align: center;
    color: var(--ink);
  }

  .patient-chip {
    grid-row: 3;
    grid-column: 1;
    max-width: min(320px, 28vw);
    min-width: 0;
    overflow: hidden;
    align-self: stretch;
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding-right: var(--space-3);
    border-right: 1px solid var(--hairline);
    color: var(--ink);
  }

  .patient-chip.none {
    color: var(--muted);
  }

  .patient-name {
    font-size: var(--text-base);
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }

  .patient-chart {
    font-size: var(--text-sm);
    color: var(--muted);
    flex: none;
  }

  .working-slot {
    grid-row: 3;
    grid-column: 3;
    text-align: right;
  }
</style>
