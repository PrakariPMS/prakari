<script lang="ts">
  import type { PatientMergePreviewPayload, PatientMergeSidePayload } from './api/types';
  import { formatCents } from './menu/ledger';
  import { NOT_SET, contactLabel, valueOrDash } from './menu/patientCard';
  import { displayName } from './time';

  type Props = {
    preview: PatientMergePreviewPayload;
    privacy: boolean;
    busy: boolean;
    error: string | null;
    onswap: () => void;
    onconfirm: (reason: string) => void;
    onclose: () => void;
  };

  let { preview, privacy, busy, error, onswap, onconfirm, onclose }: Props = $props();

  let reason = $state('');
  let validationError = $state<string | null>(null);

  const name = (full: string) => displayName(full, privacy);

  function coveragesText(side: PatientMergeSidePayload): string {
    return side.active_coverages.length > 0 ? side.active_coverages.join(', ') : NOT_SET;
  }

  function handleClose(): void {
    if (!busy) onclose();
  }

  function handleSubmit(event: SubmitEvent): void {
    event.preventDefault();
    if (busy || !preview.can_merge) return;
    const trimmed = reason.trim();
    if (trimmed === '') {
      validationError = 'Enter a reason for merging these records.';
      return;
    }
    validationError = null;
    onconfirm(trimmed);
  }
</script>

<div class="layer" data-testid="patient-merge-card" role="dialog" aria-label="Merge duplicate patient">
  <button class="scrim" type="button" aria-label="Close" disabled={busy} onclick={handleClose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2>Merge duplicate patient</h2>
        <p class="subtitle">
          Merging marks the source record as merged and carries future visits, charts, billing balances, recall, and external IDs into the surviving record. This cannot be undone.
        </p>
      </div>
      <button class="close" type="button" aria-label="Close" disabled={busy} onclick={handleClose}>×</button>
    </div>

    <div class="toolbar">
      <button
        class="swap-btn"
        type="button"
        data-testid="merge-swap-button"
        disabled={busy}
        onclick={onswap}
      >
        Swap direction (S)
      </button>
    </div>

    <div class="grid" data-testid="merge-preview-grid">
      <section class="side source" data-testid="merge-side-source">
        <div class="side-tag">Source (will be merged)</div>
        <h3 data-testid="merge-source-name">{name(preview.source.display_name)}</h3>
        <dl class="facts">
          <dt>Born</dt>
          <dd data-testid="merge-source-dob">{valueOrDash(preview.source.birth_date)}</dd>
          <dt>Chart</dt>
          <dd data-testid="merge-source-chart">{valueOrDash(preview.source.chart_number)}</dd>
          <dt>Mobile</dt>
          <dd data-testid="merge-source-mobile">{contactLabel(preview.source.mobile_phone)}</dd>
          <dt>Email</dt>
          <dd data-testid="merge-source-email">{valueOrDash(preview.source.email)}</dd>
          <dt>Open balance</dt>
          <dd data-testid="merge-source-balance">{formatCents(preview.source.balance_cents)}</dd>
          <dt>Credit</dt>
          <dd data-testid="merge-source-credit">{formatCents(preview.source.credit_cents)}</dd>
          <dt>Active coverages</dt>
          <dd data-testid="merge-source-coverages">{coveragesText(preview.source)}</dd>
          <dt>Upcoming appointments</dt>
          <dd data-testid="merge-source-appointments">{preview.source.future_appointments_count}</dd>
          <dt>Charts</dt>
          <dd data-testid="merge-source-charts">{preview.source.charts_count}</dd>
          <dt>Documents</dt>
          <dd data-testid="merge-source-documents">{preview.source.documents_count}</dd>
          <dt>Open claims</dt>
          <dd data-testid="merge-source-claims">{preview.source.open_claims_count}</dd>
          <dt>Open lab cases</dt>
          <dd data-testid="merge-source-lab-cases">{preview.source.open_lab_cases_count}</dd>
        </dl>
      </section>

      <section class="side target" data-testid="merge-side-target">
        <div class="side-tag surviving">Target (surviving record)</div>
        <h3 data-testid="merge-target-name">{name(preview.target.display_name)}</h3>
        <dl class="facts">
          <dt>Born</dt>
          <dd data-testid="merge-target-dob">{valueOrDash(preview.target.birth_date)}</dd>
          <dt>Chart</dt>
          <dd data-testid="merge-target-chart">{valueOrDash(preview.target.chart_number)}</dd>
          <dt>Mobile</dt>
          <dd data-testid="merge-target-mobile">{contactLabel(preview.target.mobile_phone)}</dd>
          <dt>Email</dt>
          <dd data-testid="merge-target-email">{valueOrDash(preview.target.email)}</dd>
          <dt>Open balance</dt>
          <dd data-testid="merge-target-balance">{formatCents(preview.target.balance_cents)}</dd>
          <dt>Credit</dt>
          <dd data-testid="merge-target-credit">{formatCents(preview.target.credit_cents)}</dd>
          <dt>Active coverages</dt>
          <dd data-testid="merge-target-coverages">{coveragesText(preview.target)}</dd>
          <dt>Upcoming appointments</dt>
          <dd data-testid="merge-target-appointments">{preview.target.future_appointments_count}</dd>
          <dt>Charts</dt>
          <dd data-testid="merge-target-charts">{preview.target.charts_count}</dd>
          <dt>Documents</dt>
          <dd data-testid="merge-target-documents">{preview.target.documents_count}</dd>
          <dt>Open claims</dt>
          <dd data-testid="merge-target-claims">{preview.target.open_claims_count}</dd>
          <dt>Open lab cases</dt>
          <dd data-testid="merge-target-lab-cases">{preview.target.open_lab_cases_count}</dd>
        </dl>
      </section>
    </div>

    {#if preview.blocking_conflicts.length > 0}
      <div class="alert" role="alert" data-testid="merge-blocking-conflicts">
        <strong>Merge blocked</strong>
        <ul>
          {#each preview.blocking_conflicts as conflict (conflict.code)}
            <li data-testid="merge-conflict-item" data-conflict-code={conflict.code}>{conflict.message}</li>
          {/each}
        </ul>
      </div>
    {/if}

    {#if error !== null || validationError !== null}
      <div class="alert" role="alert" data-testid="merge-error">{error ?? validationError}</div>
    {/if}

    <form class="footer" onsubmit={handleSubmit}>
      <label class="reason-field">
        <span>Reason for merge</span>
        <input
          type="text"
          data-testid="merge-reason-input"
          placeholder="e.g. Duplicate registration created at front desk"
          bind:value={reason}
          disabled={busy || !preview.can_merge}
          oninput={() => {
            if (validationError !== null && reason.trim() !== '') validationError = null;
          }}
        />
      </label>
      <div class="actions">
        <button
          class="secondary-btn"
          type="button"
          data-testid="merge-cancel-button"
          disabled={busy}
          onclick={handleClose}
        >
          Cancel
        </button>
        <button
          class="primary-btn"
          type="submit"
          data-testid="merge-confirm-button"
          disabled={busy || !preview.can_merge || reason.trim() === ''}
        >
          {busy ? 'Merging…' : 'Confirm merge'}
        </button>
      </div>
    </form>
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: 42;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 6vh 16px 16px;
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
    max-height: calc(100vh - 10vh - 16px);
    overflow: auto;
    padding: 16px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
    color: var(--ink);
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding-bottom: 12px;
  }

  h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  .subtitle {
    margin: 4px 0 0;
    color: var(--secondary);
    line-height: 1.4;
  }

  .close {
    width: 32px;
    height: 32px;
    flex-shrink: 0;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-xl);
    line-height: 1;
    cursor: pointer;
  }

  .toolbar {
    display: flex;
    justify-content: flex-end;
    margin-bottom: 10px;
  }

  .swap-btn,
  .secondary-btn,
  .primary-btn {
    padding: 6px 12px;
    border-radius: 6px;
    font-size: var(--text-base);
    font-weight: 600;
    cursor: pointer;
  }

  .swap-btn,
  .secondary-btn {
    border: 1px solid var(--hairline);
    background: var(--surface);
    color: var(--ink);
  }

  .primary-btn {
    border: 1px solid var(--accent);
    background: var(--accent);
    color: var(--on-accent);
  }

  button:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }

  .side {
    padding: 12px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
  }

  .side.target {
    background: var(--accent-soft);
  }

  .side-tag {
    font-size: var(--text-xs);
    font-weight: 650;
    text-transform: uppercase;
    color: var(--secondary);
    letter-spacing: 0.03em;
  }

  .side-tag.surviving {
    color: var(--accent-ink);
  }

  h3 {
    margin: 4px 0 10px;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 14px;
    margin: 0;
  }

  dt {
    color: var(--secondary);
  }

  dd {
    margin: 0;
    word-break: break-word;
  }

  .alert {
    margin-top: 12px;
    padding: 10px 12px;
    border: 1px solid var(--alert-border);
    border-radius: 6px;
    background: var(--alert-bg);
    color: var(--alert);
  }

  .alert ul {
    margin: 6px 0 0;
    padding-left: 18px;
  }

  .footer {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--hairline);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .reason-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-weight: 600;
  }

  .reason-field input {
    padding: 8px 10px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    font-size: var(--text-base);
    background: var(--surface);
    color: var(--ink);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
