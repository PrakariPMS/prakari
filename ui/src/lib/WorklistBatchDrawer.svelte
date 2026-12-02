<script lang="ts">
  import type {
    BatchActionSpecPayload,
    BatchContactOutcomePayload,
    BatchContactPurposePayload,
    BatchMessageChannelPayload,
    BatchMessagePurposePayload,
    BatchSkipReasonPayload,
    TaskPriorityPayload,
  } from './api/types';
  import { allowedActions, type BatchDrawerState } from './worklistBatchState';
  import { displayName } from './time';

  type Props = {
    drawer: BatchDrawerState;
    sourceTitle: string;
    privacy: boolean;
    officeId: string | null;
    onclose: () => void;
    onedit: () => void;
    onpreview: (action: BatchActionSpecPayload) => void;
    onexecute: (action: BatchActionSpecPayload, previewHash: string) => void;
  };

  let {
    drawer,
    sourceTitle,
    privacy,
    officeId,
    onclose,
    onedit,
    onpreview,
    onexecute,
  }: Props = $props();

  let actionKind = $state<'record_outreach' | 'queue_message' | 'create_staff_task'>('record_outreach');
  let contactPurpose = $state<BatchContactPurposePayload>('recall');
  let contactOutcome = $state<BatchContactOutcomePayload>('left_message');
  let messageChannel = $state<BatchMessageChannelPayload>('sms');
  let messagePurpose = $state<BatchMessagePurposePayload>('appointment_reminders');
  let messagePayload = $state('');
  let taskTitle = $state('');
  let taskNotes = $state('');
  let taskPriority = $state<TaskPriorityPayload>('important');
  let taskDueOn = $state('');
  let validationError = $state<string | null>(null);

  const actions = $derived(allowedActions(drawer));
  const busy = $derived(drawer.phase === 'previewing' || drawer.phase === 'executing');

  function currentActionSpec(): BatchActionSpecPayload | null {
    if (actionKind === 'record_outreach') {
      return {
        kind: 'record_outreach',
        purpose: contactPurpose,
        outcome: contactOutcome,
      };
    }
    if (actionKind === 'queue_message') {
      if (messagePayload.trim() === '') {
        validationError = 'Enter a message before previewing.';
        return null;
      }
      return {
        kind: 'queue_message',
        channel: messageChannel,
        purpose: messagePurpose,
        payload: messagePayload.trim(),
      };
    }
    if (taskTitle.trim() === '') {
      validationError = 'Enter a task title before previewing.';
      return null;
    }
    return {
      kind: 'create_staff_task',
      title: taskTitle.trim(),
      notes: taskNotes.trim() === '' ? null : taskNotes.trim(),
      priority: taskPriority,
      assigned_user_id: null,
      assigned_role_id: null,
      due_on: taskDueOn.trim() === '' ? null : taskDueOn.trim(),
      office_id: officeId,
    };
  }

  function submitPreview(event: Event): void {
    event.preventDefault();
    validationError = null;
    const spec = currentActionSpec();
    if (spec !== null) onpreview(spec);
  }

  function confirmExecute(): void {
    if (drawer.preview === null) return;
    validationError = null;
    const spec = currentActionSpec();
    if (spec !== null) onexecute(spec, drawer.preview.preview_hash);
  }

  function skipReasonLabel(reason: BatchSkipReasonPayload): string {
    switch (reason) {
      case 'outreach_stop':
        return 'Outreach stop';
      case 'consent_revoked':
        return 'Consent revoked';
      case 'no_consent':
        return 'No consent';
      case 'missing_contact_point':
        return 'Missing contact';
      case 'channel_preference':
        return 'Channel preference';
      case 'deceased':
        return 'Deceased';
      case 'duplicate_patient':
        return 'Duplicate patient';
      case 'missing_patient':
        return 'No patient link';
    }
  }

  function patientLabel(name: string | null): string {
    if (name === null) return 'Office';
    return displayName(name, privacy);
  }
</script>

<div
  class="drawer-layer"
  data-testid="worklist-batch-drawer"
  data-phase={drawer.phase}
  role="dialog"
  aria-label="Batch action"
>
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="drawer">
    <div class="head">
      <div>
        <h3>Batch action · {sourceTitle}</h3>
        <p class="muted">
          Always previews eligible and skipped patients before writing any records.
        </p>
      </div>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>

    {#if validationError !== null}
      <p class="error" role="alert" data-testid="batch-validation-error">{validationError}</p>
    {/if}
    {#if drawer.error !== null}
      <p class="error" role="alert" data-testid="batch-error">{drawer.error}</p>
    {/if}

    {#if drawer.phase === 'configuring' || drawer.phase === 'error'}
      <form class="form" onsubmit={submitPreview} data-testid="batch-config-form">
        <label class="field">
          <span>Action</span>
          <select bind:value={actionKind} data-testid="batch-action-kind" disabled={busy}>
            <option value="record_outreach">Record outreach contact</option>
            <option value="queue_message">Queue consent-checked message</option>
            <option value="create_staff_task">Create staff task</option>
          </select>
        </label>

        {#if actionKind === 'record_outreach'}
          <div class="row-fields">
            <label class="field">
              <span>Purpose</span>
              <select bind:value={contactPurpose} data-testid="batch-outreach-purpose" disabled={busy}>
                <option value="recall">Recall</option>
                <option value="treatment">Treatment</option>
              </select>
            </label>
            <label class="field">
              <span>Outcome</span>
              <select bind:value={contactOutcome} data-testid="batch-outreach-outcome" disabled={busy}>
                <option value="left_message">Left message</option>
                <option value="will_call">Will call</option>
                <option value="no_answer">No answer</option>
                <option value="booked">Booked</option>
                <option value="declined">Declined</option>
              </select>
            </label>
          </div>
        {:else if actionKind === 'queue_message'}
          <div class="row-fields">
            <label class="field">
              <span>Channel</span>
              <select bind:value={messageChannel} data-testid="batch-message-channel" disabled={busy}>
                <option value="sms">SMS</option>
                <option value="email">Email</option>
                <option value="phone">Phone</option>
              </select>
            </label>
            <label class="field">
              <span>Purpose</span>
              <select bind:value={messagePurpose} data-testid="batch-message-purpose" disabled={busy}>
                <option value="appointment_reminders">Appointment reminders</option>
                <option value="recall">Recall</option>
                <option value="marketing">Marketing</option>
              </select>
            </label>
          </div>
          <label class="field">
            <span>Message</span>
            <textarea
              rows="3"
              bind:value={messagePayload}
              placeholder="Reminder: please confirm your upcoming visit."
              data-testid="batch-message-payload"
              disabled={busy}
            ></textarea>
          </label>
        {:else}
          <label class="field">
            <span>Task title</span>
            <input
              type="text"
              bind:value={taskTitle}
              placeholder="Follow up with patient"
              data-testid="batch-task-title"
              disabled={busy}
            />
          </label>
          <div class="row-fields">
            <label class="field">
              <span>Priority</span>
              <select bind:value={taskPriority} data-testid="batch-task-priority" disabled={busy}>
                <option value="urgent">Urgent</option>
                <option value="important">Important</option>
                <option value="fyi">FYI</option>
              </select>
            </label>
            <label class="field">
              <span>Due date (optional)</span>
              <input
                type="text"
                bind:value={taskDueOn}
                placeholder="YYYY-MM-DD"
                data-testid="batch-task-due"
                disabled={busy}
              />
            </label>
          </div>
          <label class="field">
            <span>Notes (optional)</span>
            <input
              type="text"
              bind:value={taskNotes}
              data-testid="batch-task-notes"
              disabled={busy}
            />
          </label>
        {/if}

        <div class="actions">
          <button type="button" class="btn" onclick={onclose}>Cancel</button>
          <button type="submit" class="btn primary" data-testid="batch-preview-btn" disabled={busy}>
            Preview batch
          </button>
        </div>
      </form>
    {:else if drawer.phase === 'previewing'}
      <p class="muted" data-testid="batch-loading">Calculating eligible cohort and consent checks…</p>
    {:else if (drawer.phase === 'preview_ready' || drawer.phase === 'executing') && drawer.preview !== null}
      {@const preview = drawer.preview}
      <div class="summary" data-testid="batch-preview-summary">
        <div class="metric">
          <span class="muted">Matched</span>
          <strong class="mono" data-testid="batch-total-matched">{preview.total_matched}</strong>
        </div>
        <div class="metric">
          <span class="muted">Eligible</span>
          <strong class="mono" data-testid="batch-eligible-count">{preview.eligible_count}</strong>
        </div>
        <div class="metric">
          <span class="muted">Batch cap</span>
          <strong class="mono" data-testid="batch-max-cap">{preview.max_batch_size}</strong>
        </div>
        <div class="metric">
          <span class="muted">Skipped</span>
          <strong class="mono" data-testid="batch-skipped-count">{preview.skipped.length}</strong>
        </div>
      </div>

      {#if preview.exceeds_cap}
        <p class="error cap-warning" role="alert" data-testid="batch-cap-warning">
          Eligible count ({preview.eligible_count}) exceeds the practice batch cap ({preview.max_batch_size}). Narrow your worklist filter before executing.
        </p>
      {/if}

      {#if preview.eligible.length > 0}
        <h4>Eligible ({preview.eligible.length})</h4>
        <table data-testid="batch-eligible-table">
          <thead>
            <tr>
              <th>Patient</th>
              <th>Summary</th>
            </tr>
          </thead>
          <tbody>
            {#each preview.eligible.slice(0, 10) as row (row.row_key)}
              <tr data-testid="batch-eligible-row" data-patient-id={row.patient_id ?? ''}>
                <td>{patientLabel(row.patient_name)}</td>
                <td class="muted">{row.summary}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}

      {#if preview.skipped.length > 0}
        <h4>Skipped ({preview.skipped.length})</h4>
        <table data-testid="batch-skipped-table">
          <thead>
            <tr>
              <th>Patient</th>
              <th>Reason</th>
              <th>Detail</th>
            </tr>
          </thead>
          <tbody>
            {#each preview.skipped as row (`${row.row_key}-${row.reason}`)}
              <tr
                data-testid="batch-skipped-row"
                data-patient-id={row.patient_id ?? ''}
                data-reason={row.reason}
              >
                <td>{patientLabel(row.patient_name)}</td>
                <td><span class="badge">{skipReasonLabel(row.reason)}</span></td>
                <td class="muted">{row.detail}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}

      <div class="actions">
        <button type="button" class="btn" data-testid="batch-edit-btn" disabled={busy} onclick={onedit}>
          Edit action
        </button>
        <button
          type="button"
          class="btn primary"
          data-testid="batch-execute-btn"
          disabled={busy || !actions.includes('execute')}
          onclick={confirmExecute}
        >
          {drawer.phase === 'executing'
            ? 'Running batch…'
            : `Confirm & run (${preview.eligible_count})`}
        </button>
      </div>
    {:else if drawer.phase === 'done' && drawer.result !== null}
      {@const result = drawer.result}
      <div class="summary" data-testid="batch-result-summary">
        <div class="metric">
          <span class="muted">Succeeded</span>
          <strong class="mono" data-testid="batch-result-succeeded">{result.succeeded}</strong>
        </div>
        <div class="metric">
          <span class="muted">Outreach stop</span>
          <strong class="mono" data-testid="batch-result-outreach-stop">
            {result.skipped_outreach_stop}
          </strong>
        </div>
        <div class="metric">
          <span class="muted">Consent skipped</span>
          <strong class="mono" data-testid="batch-result-consent">{result.skipped_consent}</strong>
        </div>
        <div class="metric">
          <span class="muted">Missing contact</span>
          <strong class="mono" data-testid="batch-result-missing-contact">
            {result.skipped_missing_contact}
          </strong>
        </div>
      </div>
      <p class="muted">Batch execution complete and audited per patient.</p>
      <div class="actions">
        <button type="button" class="btn primary" data-testid="batch-done-close" onclick={onclose}>
          Done
        </button>
      </div>
    {/if}
  </div>
</div>

<style>
  .drawer-layer {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    justify-content: flex-end;
    align-items: stretch;
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: color-mix(in srgb, var(--ink) 35%, transparent);
    cursor: default;
  }

  .drawer {
    position: relative;
    z-index: 1;
    width: min(560px, 100%);
    height: 100vh;
    overflow: auto;
    padding: 16px;
    background: var(--surface);
    border-left: 1px solid var(--hairline);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  h3 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h4 {
    margin: 8px 0 4px;
    font-size: var(--text-base);
    font-weight: 600;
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

  .form {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .row-fields {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--text-sm);
  }

  .field input,
  .field select,
  .field textarea {
    padding: 6px 8px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }

  .summary {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 8px;
    padding: 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
  }

  .metric {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: var(--text-sm);
  }

  .cap-warning {
    padding: 8px 10px;
    border: 1px solid var(--danger);
    border-radius: 6px;
  }

  .error {
    margin: 0;
    color: var(--danger);
    font-size: var(--text-sm);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-sm);
  }

  th,
  td {
    padding: 5px 6px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
    vertical-align: top;
  }

  th {
    color: var(--secondary);
    font-weight: 600;
  }

  .badge {
    display: inline-block;
    padding: 1px 6px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    font-size: var(--text-sm);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 8px;
  }

  .btn {
    padding: 6px 12px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .btn:disabled {
    opacity: 0.5;
  }

  .muted {
    color: var(--secondary);
  }
</style>
