<script lang="ts">
  import { tintFor } from './layout';
  import { displayName } from './time';
  import type { WeekDay } from './views';

  type Props = {
    days: WeekDay[];
    today: string;
    privacy: boolean;
    loading: boolean;
    onopen: (date: string, appointmentId?: string) => void;
  };

  let { days, today, privacy, loading, onopen }: Props = $props();

  function weekday(date: string): string {
    const [year, month, day] = date.split('-').map(Number);
    return new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', weekday: 'short' }).format(
      new Date(Date.UTC(year, month - 1, day)),
    );
  }

  function dayOfMonth(date: string): string {
    return String(Number(date.slice(8, 10)));
  }
</script>

<div class="week" data-testid="week-view" aria-busy={loading}>
  {#each days as day (day.date)}
    <section class="day" class:today={day.date === today} data-testid="week-day" data-date={day.date}>
      <button
        type="button"
        class="head"
        data-testid="week-day-open"
        aria-label="Open {weekday(day.date)} {dayOfMonth(day.date)}"
        onclick={() => onopen(day.date)}
      >
        <span class="wd">{weekday(day.date)}</span>
        <span class="dom tnum">{dayOfMonth(day.date)}</span>
        <span class="count">{day.cards.length} {day.cards.length === 1 ? 'visit' : 'visits'}</span>
      </button>
      <ul class="list">
        {#each day.cards as card (card.appointmentId)}
          {@const tint = tintFor(card.color)}
          <li class="item">
            <button
              type="button"
              class="chip"
              class:grey={card.status === 'no-show' || card.status === 'completed'}
              data-testid="week-card"
              data-appointment-id={card.appointmentId}
              style:--fill={tint.fill}
              style:--ink={tint.ink}
              style:--border={tint.border}
              onclick={() => onopen(day.date, card.appointmentId)}
            >
              <span class="mono time">{card.range}</span>
              <span class="name">{displayName(card.patientName, privacy)}</span>
            </button>
          </li>
        {/each}
      </ul>
    </section>
  {/each}
</div>

<style>
  .week {
    position: absolute;
    inset: 0;
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(150px, 1fr);
    overflow: auto;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }

  .day {
    display: flex;
    flex-direction: column;
    min-width: 0;
    border-right: 1px solid var(--hairline);
  }

  .day:last-child {
    border-right: 0;
  }

  .head {
    display: flex;
    align-items: baseline;
    gap: 6px;
    height: 48px;
    padding: 0 10px;
    border: 0;
    border-bottom: 1px solid var(--hairline);
    background: var(--surface);
    color: var(--ink);
    text-align: left;
    cursor: pointer;
  }

  .head:hover {
    background: #eef0f4;
  }

  .today .head {
    color: var(--accent-ink);
    background: var(--accent-soft);
  }

  .wd {
    font-weight: 600;
    font-size: 13px;
  }

  .dom {
    font-size: 13px;
  }

  .count {
    margin-left: auto;
    font-size: 12px;
    color: var(--muted);
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .item {
    display: flex;
  }

  .chip {
    display: flex;
    flex-direction: column;
    gap: 1px;
    width: 100%;
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--fill);
    color: var(--ink);
    font: inherit;
    font-size: 12px;
    text-align: left;
    cursor: pointer;
  }

  .chip:hover,
  .chip:focus-visible {
    border-color: var(--accent);
    outline: none;
  }

  .chip.grey {
    opacity: 0.6;
  }

  .time {
    font-size: 11px;
  }

  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
