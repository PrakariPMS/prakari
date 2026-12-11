<script lang="ts">
  import type { WebIntakeRequestPayload } from './api/types';
  import OverlayCard from './OverlayCard.svelte';
  import { phoneLabel } from './menu/register';
  import { reliabilityBreakdownText, reliabilityPillText } from './reliability';

  type Props = {
    requests: readonly WebIntakeRequestPayload[];
    officeName: string;
    highlightedId: string | null;
    onclose: () => void;
    onhighlight: (id: string) => void;
    onaccept: (request: WebIntakeRequestPayload) => void;
    ondecline: (request: WebIntakeRequestPayload) => void;
  };

  let {
    requests,
    officeName,
    highlightedId,
    onclose,
    onhighlight,
    onaccept,
    ondecline,
  }: Props = $props();

  function cardSummary(row: WebIntakeRequestPayload): string {
    if (row.has_card_front && row.has_card_back) return 'Front + back';
    if (row.has_card_front) return 'Front';
    if (row.has_card_back) return 'Back';
    return 'None';
  }

  function contactText(row: WebIntakeRequestPayload): string {
    const parts: string[] = [];
    if (row.mobile_phone !== null) parts.push(phoneLabel(row.mobile_phone));
    if (row.email !== null) parts.push(row.email);
    return parts.length === 0 ? '—' : parts.join(' · ');
  }
</script>

<OverlayCard testid="intake-requests-card" ariaLabel="Intake requests" width="1040px" {onclose}>
  {#snippet heading()}
    <h2>Intake requests · {officeName}</h2>
    <p class="muted" data-testid="intake-requests-summary">
      {requests.length} pending {requests.length === 1 ? 'request' : 'requests'}
    </p>
  {/snippet}

    {#if requests.length === 0}
      <p class="muted" data-testid="intake-requests-empty">No pending web intake requests.</p>
    {:else}
      <table data-testid="intake-requests-table">
        <thead>
          <tr>
            <th>Patient</th>
            <th>DOB</th>
            <th>Contact</th>
            <th>Chief concern</th>
            <th>Requested visit</th>
            <th>Insurance card</th>
            <th>Forms</th>
            <th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each requests as item (item.id)}
            {@const highlighted = highlightedId === item.id}
            <tr
              data-testid="intake-request-row"
              data-request-id={item.id}
              data-highlighted={highlighted ? 'true' : 'false'}
              class:highlighted
              onclick={() => onhighlight(item.id)}
            >
              <td data-field="patient">
                <div>{item.first_name} {item.last_name}</div>
                {#if item.matched_patient_reliability !== null && item.matched_patient_reliability.effective_misses > 0}
                  <div
                    class="muted"
                    data-testid="intake-request-reliability"
                    title={reliabilityBreakdownText(item.matched_patient_reliability)}
                  >
                    {reliabilityPillText(item.matched_patient_reliability, false)}
                  </div>
                {/if}
              </td>
              <td data-field="dob" class="mono">{item.birth_date}</td>
              <td data-field="contact">{contactText(item)}</td>
              <td data-field="concern">{item.chief_concern ?? '—'}</td>
              <td data-field="visit">
                {item.requested_appointment_type_name}
                {#if item.requested_provider_name !== null}
                  · {item.requested_provider_name}
                {/if}
              </td>
              <td data-field="cards">
                {#if item.insurance_plan_name !== null}
                  {item.insurance_plan_name} ·
                {/if}
                <span data-testid="intake-request-cards-badge">{cardSummary(item)}</span>
              </td>
              <td data-field="forms">{item.pre_arrival_forms_completed ? 'Completed' : 'Pending'}</td>
              <td class="actions">
                {#if item.allowed_actions.includes('accept')}
                  <button
                    type="button"
                    class="action primary"
                    data-testid="intake-request-accept"
                    onclick={() => onaccept(item)}
                  >
                    Accept &amp; book
                  </button>
                {/if}
                {#if item.allowed_actions.includes('decline')}
                  <button
                    type="button"
                    class="action"
                    data-testid="intake-request-decline"
                    onclick={() => ondecline(item)}
                  >
                    Decline
                  </button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    <div class="foot">
      <p class="keys muted">
        <kbd>a</kbd> Accept &amp; book · <kbd>d</kbd> Decline · <kbd>j</kbd>/<kbd>k</kbd> Row · <kbd>Esc</kbd> Close
      </p>
    </div>
</OverlayCard>

<style>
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
    justify-content: flex-end;
    gap: 12px;
    margin-top: 16px;
  }

  .keys {
    margin: 0;
  }
</style>
