<script lang="ts">
  import type { HistoryEntryPayload, MedicalHistoryPayload } from '../api/types';
  import type { SummaryConditionPayload as SummaryCondition } from '../api/types';
  import {
    acknowledgmentText,
    activeEntries,
    activeFlags,
    entryText,
    latestAcknowledgment,
    latestVital,
    medicationMetaText,
    NOT_REVIEWED,
    reviewText,
    riskLineText,
    statusText,
    supersededText,
    vitalsText,
  } from './historyCard';

  type Props = {
    history: MedicalHistoryPayload;
    conditions: SummaryCondition[] | null;
    timeZone: string;
    today: string;
  };

  let { history, conditions, timeZone, today }: Props = $props();

  const lists: { testid: string; title: string; entries: HistoryEntryPayload[]; showMeta: boolean }[] = $derived([
    { testid: 'history-allergies', title: 'Allergies', entries: activeEntries(history.allergies), showMeta: false },
    { testid: 'history-medications', title: 'Medications', entries: activeEntries(history.medications), showMeta: true },
  ]);
  const risk = $derived(activeFlags(history.risk_flags));
  const vital = $derived(latestVital(history.vitals));
  const latestAck = $derived(latestAcknowledgment(history));
</script>

<section class="panel-card history" data-testid="history-card" aria-labelledby="history-title">
  <h2 class="panel-title" id="history-title">Medical</h2>
  {#if history.allergy_status !== 'has_allergies'}
    <p class="status" data-testid="history-allergy-status" data-status={history.allergy_status}>
      {statusText(history.allergy_status)}
    </p>
  {/if}
  <dl class="facts">
    {#each lists as list (list.testid)}
      <dt>{list.title}</dt>
      <dd>
        {#if list.entries.length === 0}
          <span class="none">None</span>
        {:else}
          <ul class="entries" data-testid={list.testid}>
            {#each list.entries as entry (entry.id)}
              <li data-testid="history-entry" data-entry-id={entry.id}>
                <span class="line" data-testid="history-entry-text">{entryText(entry)}</span>
                {#if list.showMeta}
                  <span class="meta" data-testid="history-entry-meta">{medicationMetaText(entry)}</span>
                {/if}
                {#each entry.superseded as version (version.superseded_at + version.reason)}
                  <span class="was" data-testid="history-superseded">{supersededText(version, timeZone)}</span>
                {/each}
              </li>
            {/each}
          </ul>
        {/if}
      </dd>
    {/each}
    <dt>Risk</dt>
    <dd>
      {#if risk.length === 0}
        <span class="none" data-testid="history-risk-none">None</span>
      {:else}
        <span class="line" data-testid="history-risk">{riskLineText(history.risk_flags, history.premed_taken_today, timeZone)}</span>
      {/if}
    </dd>
    <dt>Vitals</dt>
    <dd>
      <span class:none={vital === null} class:line={vital !== null} data-testid="history-vitals" title={vital?.recorded_by}>
        {vitalsText(vital, today, timeZone)}
      </span>
    </dd>
    {#if conditions !== null}
      <dt>Conditions</dt>
      <dd>
        {#if conditions.length === 0}
          <span class="none" data-testid="history-conditions-none">Not recorded</span>
        {:else}
          <ul class="entries" data-testid="history-conditions">
            {#each conditions as condition (condition.name + (condition.recorded_on ?? ''))}
              <li><span class="line">{condition.name}</span></li>
            {/each}
          </ul>
        {/if}
      </dd>
    {/if}
  </dl>
  <div class="review">
    {#if history.last_review === null}
      <span class="pill" data-kind="warning" data-testid="history-review">{NOT_REVIEWED}</span>
    {:else}
      <p class="reviewed" data-testid="history-review">{reviewText(history.last_review, timeZone)}</p>
    {/if}
    {#if latestAck !== null}
      <p class="reviewed ack" data-testid="history-acknowledgment">{acknowledgmentText(latestAck, timeZone)}</p>
    {/if}
  </div>
</section>

<style>
  .status {
    margin: 0;
    font-weight: 600;
  }

  .facts {
    display: grid;
    grid-template-columns: 88px minmax(0, 1fr);
    column-gap: var(--space-3);
    row-gap: var(--space-2);
    margin: 0;
  }

  .status + .facts {
    margin-top: var(--space-3);
  }

  dt {
    color: var(--secondary);
    font-size: var(--text-sm);
  }

  dd {
    margin: 0;
    min-width: 0;
  }

  .none {
    color: var(--muted);
  }

  .entries {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  .line,
  .meta,
  .was {
    display: block;
    overflow-wrap: anywhere;
  }

  .line {
    font-weight: 600;
  }

  .meta {
    color: var(--secondary);
    font-size: var(--text-sm);
    line-height: 16px;
  }

  .was {
    color: var(--muted);
    font-size: var(--text-sm);
    line-height: 16px;
  }

  .review {
    margin-top: var(--space-3);
    padding-top: var(--space-3);
    border-top: 1px solid var(--hairline);
  }

  .reviewed {
    margin: 0;
    color: var(--secondary);
    font-size: var(--text-sm);
    line-height: 16px;
  }

  .ack {
    margin-top: var(--space-1);
  }
</style>
