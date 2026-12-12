<script lang="ts">
  import { onMount, tick } from 'svelte';
  import {
    MAX_YEAR,
    MIN_YEAR,
    MONTH_NAMES,
    parseScheduleDate,
    setDateYearMonth,
  } from './dateJump';
  import { WEEKDAY_INITIALS, monthGrid, shiftMonth } from './month';
  import { shiftDate } from './time';

  type Props = {
    date: string;
    today: string;
    closedDates?: readonly string[];
    onselect: (date: string) => void;
    onclose: (restoreFocus: boolean) => void;
  };

  let { date, today, closedDates = [], onselect, onclose }: Props = $props();

  let popoverEl: HTMLDivElement | undefined = $state();
  let inputEl: HTMLInputElement | undefined = $state();
  let yearInputEl: HTMLInputElement | undefined = $state();
  let draftDate = $state(untrackInitialDate());
  let text = $state(untrackInitialDate());
  let yearText = $state(untrackInitialDate().slice(0, 4));
  let error = $state('');

  function untrackInitialDate(): string {
    return date;
  }

  const effectiveToday = $derived(today !== '' ? today : draftDate);
  const draftYear = $derived(Number(draftDate.slice(0, 4)) || MIN_YEAR);
  const draftMonth = $derived(Number(draftDate.slice(5, 7)) || 1);
  const closedSet = $derived(new Set(closedDates));
  const cells = $derived(draftDate === '' ? [] : monthGrid(draftDate, closedSet));

  onMount(() => {
    inputEl?.focus();
    inputEl?.select();
  });

  function syncFromDate(next: string) {
    draftDate = next;
    text = next;
    yearText = next.slice(0, 4);
    error = '';
  }

  function onTextInput() {
    error = '';
    const parsed = parseScheduleDate(text, effectiveToday, date);
    if (parsed.ok) {
      draftDate = parsed.value;
      yearText = parsed.value.slice(0, 4);
    }
  }

  function onYearInput(event: Event & { currentTarget: HTMLInputElement }) {
    error = '';
    yearText = event.currentTarget.value;
    if (/^\d{4}$/.test(yearText)) {
      const year = Number(yearText);
      if (year >= MIN_YEAR && year <= MAX_YEAR) {
        const next = setDateYearMonth(draftDate, year, draftMonth);
        draftDate = next;
        text = next;
      }
    }
  }

  function onMonthChange(event: Event & { currentTarget: HTMLSelectElement }) {
    error = '';
    const month = Number(event.currentTarget.value);
    if (month >= 1 && month <= 12) {
      syncFromDate(setDateYearMonth(draftDate, draftYear, month));
    }
  }

  function stepMonth(delta: number) {
    syncFromDate(shiftMonth(draftDate, delta));
  }

  function submitForm() {
    if (document.activeElement === yearInputEl) {
      const year = Number(yearText);
      if (!/^\d{4}$/.test(yearText) || year < MIN_YEAR || year > MAX_YEAR) {
        error = `Choose a year between ${MIN_YEAR} and ${MAX_YEAR}.`;
        yearInputEl?.focus();
        return;
      }
      const next = setDateYearMonth(draftDate, year, draftMonth);
      syncFromDate(next);
      onselect(next);
      return;
    }
    const parsed = parseScheduleDate(text, effectiveToday, date);
    if (!parsed.ok) {
      error = parsed.message;
      inputEl?.focus();
      return;
    }
    onselect(parsed.value);
  }

  function onSubmit(event: SubmitEvent) {
    event.preventDefault();
    submitForm();
  }

  function onSelectKeyDown(event: KeyboardEvent) {
    if (event.key === 'Enter' && !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      event.stopPropagation();
      submitForm();
    }
  }

  async function focusDayButton(targetDate: string) {
    await tick();
    const button = popoverEl?.querySelector(
      `[data-testid="date-picker-day"][data-date="${targetDate}"]`,
    );
    if (button instanceof HTMLElement) button.focus();
  }

  const dayStep: Record<string, number> = {
    ArrowRight: 1,
    ArrowLeft: -1,
    ArrowDown: 7,
    ArrowUp: -7,
  };

  function onDayKeyDown(event: KeyboardEvent, cellDate: string) {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      event.stopPropagation();
      onselect(cellDate);
      return;
    }
    if (event.key === 'PageUp' || event.key === 'PageDown') {
      event.preventDefault();
      event.stopPropagation();
      const dir = event.key === 'PageUp' ? -1 : 1;
      const next = event.shiftKey
        ? setDateYearMonth(cellDate, draftYear + dir, draftMonth)
        : shiftMonth(cellDate, dir);
      syncFromDate(next);
      void focusDayButton(next);
      return;
    }
    const delta = dayStep[event.key];
    if (delta === undefined || event.shiftKey) return;
    event.preventDefault();
    event.stopPropagation();
    const next = shiftDate(cellDate, delta);
    syncFromDate(next);
    void focusDayButton(next);
  }

  function onPopoverKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onclose(true);
      return;
    }
    if (!event.ctrlKey && !event.metaKey && !event.altKey) {
      event.stopPropagation();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="date-popover"
  role="dialog"
  tabindex="-1"
  aria-label="Choose schedule date"
  data-testid="date-picker-popover"
  data-keeps-focus
  bind:this={popoverEl}
  onclick={(event) => event.stopPropagation()}
  onkeydown={onPopoverKeyDown}
>
  <form class="date-form" onsubmit={onSubmit} novalidate>
    <div class="input-row">
      <label class="sr-only" for="schedule-date-input">Schedule date</label>
      <input
        id="schedule-date-input"
        bind:this={inputEl}
        bind:value={text}
        type="text"
        class="date-input"
        data-testid="date-picker-input"
        aria-label="Schedule date"
        placeholder="YYYY-MM-DD"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        oninput={onTextInput}
      />
    </div>

    {#if error !== ''}
      <div class="date-error" role="alert" data-testid="date-picker-error">{error}</div>
    {/if}

    <div class="ym-row">
      <button
        type="button"
        class="btn icon nav-btn"
        aria-label="Previous month"
        data-testid="date-picker-prev-month"
        onclick={() => stepMonth(-1)}
      >‹</button>
      <label class="sr-only" for="schedule-date-month">Month</label>
      <select
        id="schedule-date-month"
        class="month-select"
        aria-label="Month"
        data-testid="date-picker-month"
        value={String(draftMonth)}
        onchange={onMonthChange}
        onkeydown={onSelectKeyDown}
      >
        {#each MONTH_NAMES as name, index (name)}
          <option value={String(index + 1)}>{name}</option>
        {/each}
      </select>
      <label class="sr-only" for="schedule-date-year">Year</label>
      <input
        id="schedule-date-year"
        bind:this={yearInputEl}
        type="number"
        class="year-input"
        aria-label="Year"
        data-testid="date-picker-year"
        min={MIN_YEAR}
        max={MAX_YEAR}
        step="1"
        inputmode="numeric"
        value={yearText}
        oninput={onYearInput}
      />
      <button
        type="button"
        class="btn icon nav-btn"
        aria-label="Next month"
        data-testid="date-picker-next-month"
        onclick={() => stepMonth(1)}
      >›</button>
    </div>

    <div class="weekdays" aria-hidden="true">
      {#each WEEKDAY_INITIALS as initial, index (`${initial}-${index}`)}
        <span>{initial}</span>
      {/each}
    </div>

    <div class="days">
      {#each cells as cell (cell.date)}
        <button
          type="button"
          class="day"
          data-testid="date-picker-day"
          data-date={cell.date}
          data-state={cell.state}
          tabindex={cell.date === draftDate ? 0 : -1}
          aria-current={cell.date === draftDate ? 'date' : undefined}
          aria-label={cell.date}
          onclick={() => onselect(cell.date)}
          onkeydown={(event) => onDayKeyDown(event, cell.date)}
        >
          {cell.day}
        </button>
      {/each}
    </div>

    <div class="footer">
      <button
        type="button"
        class="btn"
        data-testid="date-picker-today"
        disabled={!today}
        onclick={() => {
          if (today) onselect(today);
        }}
      >Today</button>
      <button type="submit" class="btn primary" data-testid="date-picker-go">Go</button>
    </div>
  </form>
</div>

<style>
  .date-popover {
    position: absolute;
    top: calc(100% + 6px);
    left: 0;
    z-index: 40;
    width: 276px;
    padding: 12px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--ink);
  }

  .date-form {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .input-row {
    display: flex;
  }

  .date-input,
  .month-select,
  .year-input {
    height: 32px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-base);
  }

  .date-input {
    width: 100%;
    padding: 0 10px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }

  .ym-row {
    display: grid;
    grid-template-columns: 28px minmax(0, 1fr) 72px 28px;
    gap: 6px;
    align-items: center;
  }

  .month-select {
    padding: 0 6px;
    min-width: 0;
  }

  .year-input {
    padding: 0 8px;
    text-align: center;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }

  .date-input:focus-visible,
  .month-select:focus-visible,
  .year-input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
  }

  .btn:hover:not(:disabled) {
    background: var(--hover);
  }

  .btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .btn.icon.nav-btn {
    width: 28px;
    height: 30px;
    padding: 0;
    font-size: var(--text-lg);
  }

  .btn.primary {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--on-accent);
  }

  .btn.primary:hover:not(:disabled) {
    background: var(--accent-ink);
  }

  .date-error {
    padding: 6px 8px;
    border: 1px solid var(--alert-border);
    border-radius: var(--radius-card);
    background: var(--alert-bg);
    color: var(--alert);
    font-size: var(--text-sm);
    line-height: 1.35;
  }

  .weekdays,
  .days {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 2px;
    text-align: center;
  }

  .weekdays {
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: 600;
    padding: 2px 0;
  }

  .day {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 28px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
    cursor: pointer;
  }

  .day:hover {
    background: var(--hover);
  }

  .day[data-state='outside'] {
    color: var(--day-out);
  }

  .day[data-state='closed'] {
    color: var(--muted);
  }

  .day[data-state='selected'] {
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  .day[data-state='selected']:hover {
    background: var(--accent);
  }

  .day:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 4px;
    border-top: 1px solid var(--hairline);
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }
</style>
