<script lang="ts">
  import { ApiError, readRecallDue, readRecallUnbooked, recordRecallContact } from './api/api';
  import type { DueRecallPayload } from './api/types';
  import { failureText } from './failureText';
  import { newIdempotencyKey } from './idempotency';
  import { MenuCancel, menu } from './menu/controller';
  import { runRecallOutcome } from './menu/recallOutcome';
  import {
    countedFromText,
    lastContactText,
    nextVisitText,
    overdueText,
    recallIntervalText,
    recallKindLabel,
    viewTitle,
    type RecallView,
  } from './recall';
  import { displayName } from './time';

  type Props = {
    view: RecallView;
    refresh: number;
    privacy: boolean;
    canBook: boolean;
    canRecordContact: boolean;
    onview: (view: RecallView) => void;
    onclose: () => void;
    onbook: (row: DueRecallPayload, booked: () => void) => void;
    onhighlight: (bookable: boolean | null) => void;
    onnotice: (text: string) => void;
    onsignedout: () => void;
  };

  let { view, refresh, privacy, canBook, canRecordContact, onview, onclose, onbook, onhighlight, onnotice, onsignedout }: Props = $props();

  const VIEWS: RecallView[] = ['due', 'unbooked'];

  let rows = $state<DueRecallPayload[]>([]);
  let highlight = $state(0);
  let listEl = $state<HTMLElement | null>(null);

  export function move(delta: 1 | -1): void {
    if (rows.length === 0) return;
    highlight = Math.min(Math.max(highlight + delta, 0), rows.length - 1);
  }

  $effect(() => {
    onhighlight(loading ? null : (rows[highlight]?.bookable ?? null));
  });

  $effect(() => {
    void highlight;
    void rows;
    if (loading) return;
    listEl?.querySelector('[data-highlighted="true"]')?.scrollIntoView({ block: 'nearest' });
  });

  export function bookHighlighted(): void {
    const row = rows[highlight];
    if (row !== undefined && row.bookable && canBook) book(row);
  }

  function book(row: DueRecallPayload): void {
    onbook(row, () => void recordBooked(row));
  }

  async function recordBooked(row: DueRecallPayload): Promise<void> {
    if (!canRecordContact) return;
    try {
      await recordRecallContact(row.patient_id, { idempotency_key: newIdempotencyKey(), outcome: 'booked' });
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) onsignedout();
      else onnotice(failureText(error));
      return;
    }
    keptChart = row.chart_id;
    contacted += 1;
  }

  let loading = $state(true);
  let failure = $state('');
  let contacted = $state(0);
  let keptChart: string | null = null;

  export async function recordOutcome(): Promise<void> {
    const row = rows[highlight];
    if (row === undefined || loading) return;
    try {
      const notice = await runRecallOutcome({
        menu,
        patientName: displayName(row.patient_name, privacy),
        record: async (outcome) => {
          try {
            await recordRecallContact(row.patient_id, { idempotency_key: newIdempotencyKey(), outcome });
          } finally {
            keptChart = row.chart_id;
            contacted += 1;
          }
        },
      });
      onnotice(notice);
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) onsignedout();
      else onnotice(failureText(error));
    }
  }

  $effect(() => {
    const wanted = view;
    void refresh;
    void contacted;
    let current = true;
    loading = true;
    const read = wanted === 'due' ? readRecallDue : readRecallUnbooked;
    read()
      .then((listed) => {
        if (!current) return;
        const kept = keptChart;
        keptChart = null;
        rows = listed;
        highlight = Math.max(0, listed.findIndex((row) => row.chart_id === kept));
        failure = '';
      })
      .catch((error: unknown) => {
        if (!current) return;
        if (error instanceof ApiError && error.status === 401) {
          onsignedout();
          return;
        }
        failure = 'The recall list could not be loaded.';
      })
      .finally(() => {
        if (current) loading = false;
      });
    return () => {
      current = false;
    };
  });
</script>

<section class="recall" bind:this={listEl} data-testid="recall-list" data-view={view} aria-busy={loading}>
  <header class="head">
    <h2 class="title">Recall</h2>
    <div class="seg" role="group" aria-label="Recall view">
      {#each VIEWS as option (option)}
        <button
          type="button"
          class="btn"
          class:on={view === option}
          aria-pressed={view === option}
          data-testid="recall-view-{option}"
          onclick={() => onview(option)}
        >{viewTitle(option)}</button>
      {/each}
    </div>
    <button type="button" class="btn" data-testid="recall-close" onclick={onclose}>Back to schedule</button>
  </header>

  {#if failure}
    <p class="notice" role="alert">{failure}</p>
  {:else if !loading && rows.length === 0}
    <p class="empty" data-testid="recall-empty">Nobody is due.</p>
  {:else}
    <table class="table">
      <thead>
        <tr>
          <th>Patient</th>
          <th>Plan</th>
          <th>Due</th>
          <th>Overdue</th>
          <th>Next visit</th>
          <th>Last contact</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        {#each rows as row, index (row.chart_id)}
          {@const countedFrom = countedFromText(row)}
          <tr
            class:hi={index === highlight}
            data-testid="recall-row"
            data-patient={row.patient_name}
            data-bookable={row.bookable}
            data-highlighted={index === highlight}
            data-recall-kind={row.recall_kind}
            data-interval-months={row.interval_months}
          >
            <td data-testid="recall-patient">{displayName(row.patient_name, privacy)}</td>
            <td data-testid="recall-plan">
              <span data-testid="recall-kind">{recallKindLabel(row.recall_kind)}</span>
              <span class="meta" data-testid="recall-interval">{recallIntervalText(row.interval_months)}</span>
            </td>
            <td>
              <span class="mono" data-testid="recall-due-date">{row.due_date}</span>
              {#if countedFrom !== null}
                <span class="meta" data-testid="recall-counted-from">{countedFrom}</span>
              {/if}
            </td>
            <td data-testid="recall-overdue">{overdueText(row.months_overdue)}</td>
            <td data-testid="recall-next-visit">{nextVisitText(row)}</td>
            <td data-testid="recall-last-contact">{lastContactText(row.last_contact)}</td>
            <td>
              {#if row.bookable && canBook}
                <button type="button" class="btn" data-testid="recall-book" onclick={() => book(row)}>Book</button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</section>

<style>
  .recall {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow-y: auto;
    padding: 12px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .title {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
  }

  .seg {
    display: inline-flex;
    flex: 1 1 auto;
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

  .seg .btn {
    border-radius: 0;
  }

  .seg .btn:first-child {
    border-radius: 8px 0 0 8px;
  }

  .seg .btn:last-child {
    border-radius: 0 8px 8px 0;
    border-left: 0;
  }

  .btn.on {
    background: var(--accent);
    border-color: var(--accent);
    color: #ffffff;
  }

  .table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }

  th,
  td {
    padding: 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
  }

  tr.hi {
    background: var(--accent-soft);
  }

  .empty,
  .notice {
    margin: 0;
    font-size: 13px;
    color: var(--secondary);
  }

  .meta {
    display: block;
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  @media (max-width: 900px) {
    tbody tr {
      scroll-margin-bottom: calc(var(--command-bar-offset) + var(--space-3));
    }
  }
</style>
