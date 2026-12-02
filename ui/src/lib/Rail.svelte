<script lang="ts">
  import type {
    CancelledVisitPayload,
    DayBookPayload,
    MonthOpeningsPayload,
    ShortNoticePayload,
  } from './api/types';
  import type { AttentionQueue, QueueSummary } from './attention';
  import { WEEKDAY_INITIALS, monthDayAriaLabel, monthGrid, monthLabel, shiftMonth } from './month';
  import { reviewsLineFor } from './menu/breakglass';
  import type { ReviewCounts } from './menu/breakglass';
  import type { ExceptionsBadgeCounts } from './menu/exceptions';
  import { shiftDate } from './time';
  import { formatCents } from './menu/ledger';
  import { asapLabel, unscheduledLabel } from './unscheduled';

  type Props = {
    book: DayBookPayload;
    date: string;
    closedDates: readonly string[];
    monthOpenings?: MonthOpeningsPayload | null;
    ondate: (date: string) => void;
    today: boolean;
    queues: readonly QueueSummary[];
    activeQueue: AttentionQueue | null;
    cancelled: readonly CancelledVisitPayload[];
    asap: readonly ShortNoticePayload[];
    privacy: boolean;
    canRebook: boolean;
    reviewCounts: ReviewCounts;
    exceptionBadge?: ExceptionsBadgeCounts | null;
    permissions: readonly string[];
    onreviews: () => void;
    onexceptions?: () => void;
    onrecall: () => void;
    onqueue: (queue: AttentionQueue | null) => void;
    onchoosecancelled: (row: CancelledVisitPayload) => void;
    onchooseasap: (row: ShortNoticePayload) => void;
  };

  let {
    book,
    date,
    closedDates,
    monthOpenings = null,
    ondate,
    today,
    queues,
    activeQueue,
    cancelled,
    asap,
    privacy,
    canRebook,
    reviewCounts,
    exceptionBadge = null,
    permissions,
    onreviews,
    onexceptions,
    onrecall,
    onqueue,
    onchoosecancelled,
    onchooseasap,
  }: Props = $props();

  let monthRoot: HTMLElement | undefined = $state();
  let focusDate = $state<string | null>(null);
  const shownMonth = $derived(date.length >= 7 ? date.slice(0, 7) : '');
  const matchingOpenings = $derived(
    monthOpenings !== null &&
      monthOpenings.office_id === book.office_id &&
      monthOpenings.month === shownMonth
      ? monthOpenings.days
      : null,
  );
  const openingsByDate = $derived(
    matchingOpenings === null
      ? new Map<string, { closed: boolean; openSlots: number; dots: number }>()
      : new Map(
          matchingOpenings.map((entry) => [
            entry.date,
            { closed: entry.closed, openSlots: entry.open_slots, dots: entry.dots },
          ]),
        ),
  );
  const closed = $derived.by(() => {
    const next = new Set(closedDates);
    if (matchingOpenings !== null) {
      for (const entry of matchingOpenings) {
        if (entry.closed) next.add(entry.date);
      }
    }
    return next;
  });
  const cells = $derived(date === '' ? [] : monthGrid(date, closed));
  const reviewsText = $derived(reviewsLineFor(reviewCounts, permissions));
  const percent = $derived(Math.round(book.utilization.ratio * 100));
  const open = $derived.by(() => {
    const minutes = book.utilization.open_minutes;
    return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, '0')}m`;
  });

  const dayStep: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: 7, ArrowUp: -7 };

  function moveDay(event: KeyboardEvent) {
    if (event.shiftKey || event.ctrlKey || event.metaKey || event.altKey) return;
    const delta = dayStep[event.key];
    if (delta === undefined) return;
    event.preventDefault();
    event.stopPropagation();
    const next = shiftDate(date, delta);
    focusDate = next;
    ondate(next);
  }

  $effect(() => {
    const wanted = focusDate;
    const root = monthRoot;
    if (wanted === null || wanted !== date || root === undefined) return;
    const node = root.querySelector(`[data-testid="mini-month-day"][data-date="${wanted}"]`);
    if (node instanceof HTMLElement) node.focus();
  });
</script>

<aside class="rail" aria-label="Day overview">
  <section class="stats month" bind:this={monthRoot} aria-label="Month">
    <div class="month-head">
      <h3 class="panel-title">{date === '' ? '' : monthLabel(date)}</h3>
      <div class="month-nav">
        <button type="button" class="btn icon" aria-label="Previous month" data-testid="mini-month-prev" onclick={() => ondate(shiftMonth(date, -1))}>‹</button>
        <button type="button" class="btn icon" aria-label="Next month" data-testid="mini-month-next" onclick={() => ondate(shiftMonth(date, 1))}>›</button>
      </div>
    </div>
    <div class="weekdays" aria-hidden="true">
      {#each WEEKDAY_INITIALS as initial, index (`${initial}-${index}`)}
        <span>{initial}</span>
      {/each}
    </div>
    <div class="days">
      {#each cells as cell (cell.date)}
        {@const info = cell.inMonth ? (openingsByDate.get(cell.date) ?? null) : null}
        {@const dots = info ? info.dots : 0}
        <button
          type="button"
          class="day"
          data-testid="mini-month-day"
          data-date={cell.date}
          data-state={cell.state}
          tabindex={cell.state === 'selected' ? 0 : -1}
          aria-current={cell.state === 'selected' ? 'date' : undefined}
          aria-label={monthDayAriaLabel(cell.date, info ? info.openSlots : null, dots)}
          onclick={() => ondate(cell.date)}
          onkeydown={moveDay}
        >
          <span class="day-num">{cell.day}</span>
          {#if dots > 0}
            <span class="dots" data-testid="mini-month-dots" data-dots={dots} aria-hidden="true">
              {#each Array(dots) as _, dotIndex (dotIndex)}
                <span class="dot"></span>
              {/each}
            </span>
          {/if}
        </button>
      {/each}
    </div>
  </section>
  <section class="stats">
    <h3 class="panel-title">{today ? 'Today' : 'This day'}</h3>
    <div class="stat">
      <span>Chair utilization</span>
      <span class="mono value" data-testid="utilization">{percent}%</span>
    </div>
    <div class="stat">
      <span>Open chair time</span>
      <span class="mono value" data-testid="open-chair-time">{open}</span>
    </div>
    {#if book.production}
      <div
        class="stat"
        data-testid="scheduled-production"
        data-scheduled={book.production.scheduled_cents}
        data-goal={book.production.goal_cents}
      >
        <span>Scheduled production</span>
        <span class="mono value">{formatCents(book.production.scheduled_cents)} of {formatCents(book.production.goal_cents)}</span>
      </div>
    {/if}
    {#if book.cancelled_production_cents > 0}
      <div
        class="stat"
        data-testid="cancelled-production"
        data-cents={book.cancelled_production_cents}
      >
        <span>Lost to cancellations</span>
        <span class="mono value">{formatCents(book.cancelled_production_cents)}</span>
      </div>
    {/if}
  </section>
  <section class="stats" aria-label="Needs attention">
    <h3 class="panel-title">Needs attention</h3>
    {#each queues as entry (entry.queue)}
      <button
        type="button"
        class="btn row"
        class:on={activeQueue === entry.queue}
        aria-pressed={activeQueue === entry.queue}
        disabled={entry.count === 0 && activeQueue !== entry.queue}
        data-testid="attention-queue"
        data-queue={entry.queue}
        data-count={entry.count}
        onclick={() => onqueue(activeQueue === entry.queue ? null : entry.queue)}
      >
        <span>{entry.label}</span>
        <span class="mono">{entry.count}</span>
      </button>
    {/each}
    {#if reviewsText !== null}
      <button
        type="button"
        class="btn row"
        data-testid="reviews-line"
        data-pending={reviewCounts.pending}
        data-overdue={reviewCounts.overdue}
        onclick={onreviews}
      >
        <span>{reviewsText}</span>
      </button>
    {/if}
    {#if onexceptions && permissions.includes('schedule.view')}
      <button
        type="button"
        class="btn row"
        data-testid="daily-exceptions-open"
        data-urgent={exceptionBadge?.urgent ?? 0}
        data-total={exceptionBadge?.total ?? 0}
        onclick={onexceptions}
      >
        <span>Daily exceptions</span>
        {#if exceptionBadge !== null}
          <span
            class="mono"
            class:urgent-count={exceptionBadge.urgent > 0}
            data-testid="daily-exceptions-badge"
          >
            {exceptionBadge.urgent > 0 ? `${exceptionBadge.urgent} urgent` : exceptionBadge.total}
          </span>
        {/if}
      </button>
    {/if}
  </section>
  <section class="stats" aria-label="Unscheduled and ASAP">
    <h3 class="panel-title">Unscheduled</h3>
    {#if cancelled.length === 0}
      <p class="empty" data-testid="unscheduled-empty">No cancelled visits.</p>
    {/if}
    {#each cancelled as row (row.appointment_id)}
      <button
        type="button"
        class="btn row"
        disabled={!canRebook}
        title={canRebook ? undefined : 'Needs schedule.book'}
        data-testid="unscheduled-row"
        data-appointment={row.appointment_id}
        data-rebook={row.allowed_actions.includes('rebook')}
        onclick={() => onchoosecancelled(row)}
      >{unscheduledLabel(row, privacy)}</button>
    {/each}
    <h3 class="panel-title">ASAP</h3>
    {#if asap.length === 0}
      <p class="empty" data-testid="asap-empty">No ASAP visits.</p>
    {/if}
    {#each asap as row (row.appointment_id)}
      <button
        type="button"
        class="btn row"
        data-testid="asap-row"
        data-appointment={row.appointment_id}
        onclick={() => onchooseasap(row)}
      >{asapLabel(row)}</button>
    {/each}
  </section>
  <section class="stats">
    <h3 class="panel-title">Recall</h3>
    <button type="button" class="btn" data-testid="recall-open" onclick={onrecall}>Recall list</button>
  </section>
</aside>

<style>
  .rail {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .stats {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }

  .stat {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    font-size: 12px;
    color: var(--secondary);
  }

  .btn {
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: 13px;
    font-weight: 500;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    height: auto;
    min-height: 32px;
    padding: 4px 10px;
    text-align: left;
  }

  .urgent-count {
    color: var(--danger);
    font-weight: 600;
  }

  .btn.on {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .btn.icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    padding: 0;
  }

  .month-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .month-head .panel-title {
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .month-nav {
    display: inline-flex;
    gap: 4px;
  }

  .weekdays,
  .days {
    display: grid;
    grid-template-columns: repeat(7, 26px);
    justify-content: space-between;
    gap: 2px 0;
  }

  .weekdays {
    font-size: 11px;
    font-weight: 600;
    color: var(--muted);
    text-align: center;
  }

  .day {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    width: 26px;
    height: 30px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font-size: 12px;
    font-weight: 500;
  }

  .day-num {
    line-height: 1;
  }

  .dots {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 2px;
    height: 4px;
  }

  .dot {
    width: 3px;
    height: 3px;
    border-radius: 50%;
    background: var(--muted);
  }

  .day[data-state='selected'] .dot {
    background: var(--on-accent);
  }

  .day[data-state='selected'] {
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 700;
  }

  .day[data-state='closed'] {
    color: var(--muted);
  }

  .day[data-state='outside'] {
    color: var(--day-out);
  }

  .day:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .btn:disabled {
    color: var(--muted);
  }

  .empty {
    margin: 0;
    font-size: 12px;
    color: var(--muted);
  }

  .value {
    font-size: 12px;
    font-weight: 500;
    color: var(--ink);
  }
</style>
