<script lang="ts">
  import { shortDate } from '../time';
  import type { TimelineStop } from './timeline';

  type Props = {
    stops: readonly TimelineStop[];
    current: string;
    active: number;
    onchoose: (date: string) => void;
  };

  let { stops, current, active, onchoose }: Props = $props();
</script>

{#each stops as stop, i (stop.date)}
  <button
    type="button"
    class="stop"
    class:current={stop.date === current}
    class:pinned={stop.pinned}
    id={`chart-stop-${stop.date}`}
    tabindex="-1"
    role="option"
    data-testid="timeline-stop"
    data-date={stop.date}
    data-current={stop.date === current ? 'true' : 'false'}
    data-pinned={stop.pinned ? 'true' : 'false'}
    data-active={i === active ? 'true' : 'false'}
    aria-selected={i === active}
    aria-current={stop.date === current ? 'true' : undefined}
    onclick={() => onchoose(stop.date)}
  >
    <span class="mark" aria-hidden="true"></span>
    <span class="mono date">{shortDate(stop.date)}</span>
    {#if stop.pinned}
      <span class="pin">Today</span>
    {/if}
  </button>
{/each}

<style>
  .stop {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-height: 32px;
    padding: 0 8px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font-size: 13px;
    font-weight: 500;
    text-align: left;
  }

  .stop:hover,
  .stop[data-active='true'] {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .mark {
    width: 8px;
    height: 8px;
    flex: 0 0 auto;
    border-radius: 50%;
    border: 2px solid var(--muted);
    background: var(--surface);
  }

  .pinned .mark {
    background: var(--accent);
    border-color: var(--accent);
  }

  .current {
    font-weight: 700;
  }

  .current .mark {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }

  .date {
    font-size: 12px;
  }

  .pin {
    margin-left: auto;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--accent-ink);
  }
</style>
