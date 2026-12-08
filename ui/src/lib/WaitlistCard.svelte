<script lang="ts">
  import type { WaitlistBoardPayload, WaitlistEntryPayload, WaitlistOfferPayload } from './api/types';
  import { visitCardRange } from './time';

  export type WaitlistRowRef =
    | { kind: 'offer'; offer: WaitlistOfferPayload }
    | { kind: 'entry'; entry: WaitlistEntryPayload };

  type Props = {
    board: WaitlistBoardPayload;
    officeName: string;
    highlightedKey: string | null;
    onclose: () => void;
    onhighlight: (key: string) => void;
    onadd: () => void;
    onaccept: (offer: WaitlistOfferPayload) => void;
    ondecline: (offer: WaitlistOfferPayload) => void;
    onremove: (entry: WaitlistEntryPayload) => void;
  };

  let {
    board,
    officeName,
    highlightedKey,
    onclose,
    onhighlight,
    onadd,
    onaccept,
    ondecline,
    onremove,
  }: Props = $props();

  const activeOfferCount = $derived(
    board.offers.filter((offer) => offer.allowed_actions.includes('accept')).length,
  );

  function statusLabel(status: string): string {
    if (status === 'offered') return 'Offered';
    if (status === 'queued') return 'Queued';
    if (status === 'accepted') return 'Accepted';
    if (status === 'declined') return 'Declined';
    if (status === 'superseded') return 'Superseded';
    return status;
  }

  function offerKey(offer: WaitlistOfferPayload): string {
    return `offer:${offer.id}`;
  }

  function entryKey(entry: WaitlistEntryPayload): string {
    return `entry:${entry.id}`;
  }
</script>

<div class="layer" data-testid="waitlist-card" role="dialog" aria-label="Waitlist">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2>Waitlist · {officeName}</h2>
        <p class="muted" data-testid="waitlist-summary">
          {board.entries.length} waiting · {activeOfferCount} active {activeOfferCount === 1 ? 'offer' : 'offers'}
        </p>
      </div>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>

    <h3>Cancelled-slot offers</h3>
    {#if board.offers.length === 0}
      <p class="muted" data-testid="waitlist-offers-empty">No cancelled-slot offers yet.</p>
    {:else}
      <table data-testid="waitlist-offers">
        <thead>
          <tr>
            <th>Order</th>
            <th>Patient</th>
            <th>Slot</th>
            <th>Provider</th>
            <th>Chair</th>
            <th>Status</th>
            <th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each board.offers as offer (offer.id)}
            {@const key = offerKey(offer)}
            {@const highlighted = highlightedKey === key}
            <tr
              data-testid="waitlist-offer-row"
              data-offer-id={offer.id}
              data-offer-order={offer.offer_order}
              data-status={offer.status}
              data-highlighted={highlighted ? 'true' : 'false'}
              class:highlighted
              onclick={() => onhighlight(key)}
            >
              <td data-field="order">#{offer.offer_order}</td>
              <td data-field="patient">{offer.patient_name}</td>
              <td data-field="slot" class="mono">{offer.starts_local.slice(0, 10)} {visitCardRange(offer.starts_local, offer.ends_local)}</td>
              <td data-field="provider">{offer.provider_name ?? 'Any provider'}</td>
              <td data-field="chair">{offer.operatory_name ?? '—'}</td>
              <td data-field="status">{statusLabel(offer.status)}</td>
              <td class="actions">
                {#if offer.allowed_actions.includes('accept')}
                  <button type="button" class="action primary" data-testid="waitlist-accept" onclick={() => onaccept(offer)}>Accept</button>
                  <button type="button" class="action" data-testid="waitlist-decline" onclick={() => ondecline(offer)}>Decline</button>
                {:else}
                  <span class="muted">—</span>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    <h3>Waiting list</h3>
    {#if board.entries.length === 0}
      <p class="muted" data-testid="waitlist-entries-empty">No patients are on the waitlist.</p>
    {:else}
      <table data-testid="waitlist-entries">
        <thead>
          <tr>
            <th>Patient</th>
            <th>Provider</th>
            <th>Minutes</th>
            <th>Priority</th>
            <th>Notes</th>
            <th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each board.entries as entry (entry.id)}
            {@const key = entryKey(entry)}
            {@const highlighted = highlightedKey === key}
            <tr
              data-testid="waitlist-entry-row"
              data-entry-id={entry.id}
              data-patient-id={entry.patient_id}
              data-priority={entry.priority}
              data-highlighted={highlighted ? 'true' : 'false'}
              class:highlighted
              onclick={() => onhighlight(key)}
            >
              <td data-field="patient">{entry.patient_name}</td>
              <td data-field="provider">{entry.provider_name ?? 'Any provider'}</td>
              <td data-field="minutes" class="tnum">{entry.needed_minutes} min</td>
              <td data-field="priority">{entry.priority === 'urgent' ? 'Urgent' : 'Normal'}</td>
              <td data-field="notes">{entry.notes ?? '—'}</td>
              <td class="actions">
                <button type="button" class="action" data-testid="waitlist-remove" onclick={() => onremove(entry)}>Remove</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    <div class="foot">
      <button type="button" class="action" data-testid="waitlist-add" onclick={onadd}>Add patient <kbd>a</kbd></button>
      <p class="keys muted">
        <kbd>y</kbd> Accept offer · <kbd>d</kbd> Decline offer · <kbd>r</kbd> Remove · <kbd>j</kbd>/<kbd>k</kbd> Row · <kbd>Esc</kbd> Close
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
    padding: 8vh 16px 16px;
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
    width: min(920px, 100%);
    max-height: calc(100vh - 12vh - 16px);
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
    padding: 16px 0 8px;
  }

  h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h3 {
    margin: 16px 0 6px;
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--secondary);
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

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 6px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
  }

  th {
    color: var(--secondary);
    font-weight: 600;
  }

  tr.highlighted td {
    background: var(--hairline);
  }

  .actions {
    display: flex;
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
    justify-content: space-between;
    gap: 12px;
    margin-top: 16px;
  }

  .keys {
    margin: 0;
  }

  .muted {
    color: var(--secondary);
  }
</style>
