<script lang="ts">
  import type {
    PatientFormsPayload,
    PatientReliabilityPayload,
    RegistrationPayload,
    StaffTaskPayload,
    WorkflowAlertPayload,
  } from './api/types';
  import { reliabilityBreakdownText, reliabilityPillText } from './reliability';
  import {
    NOT_SET,
    contactLabel,
    coverageRows,
    formRows,
    incomingReferralRows,
    personRows,
    responsibleRole,
    valueOrDash,
    verificationHistoryRows,
  } from './menu/patientCard';
  import { displayName, serverNow, todayIn } from './time';

  type Props = {
    card: RegistrationPayload;
    forms: PatientFormsPayload;
    reliability?: PatientReliabilityPayload | null;
    tasks?: readonly StaffTaskPayload[];
    workflowAlerts?: readonly WorkflowAlertPayload[];
    canWriteTasks?: boolean;
    privacy: boolean;
    timeZone: string;
    onmerge: () => void;
    onopenmerged: (targetPatientId: string) => void;
    onacknowledgealert?: (alert: WorkflowAlertPayload) => void;
    onnewtask?: () => void;
    oncompletetask?: (task: StaffTaskPayload) => void;
    onreassigntask?: (task: StaffTaskPayload) => void;
    onsnoozetask?: (task: StaffTaskPayload) => void;
    onreopentask?: (task: StaffTaskPayload) => void;
    onclose: () => void;
  };

  let {
    card,
    forms,
    reliability = null,
    tasks = [],
    workflowAlerts = [],
    canWriteTasks = false,
    privacy,
    timeZone,
    onmerge,
    onopenmerged,
    onacknowledgealert,
    onnewtask,
    oncompletetask,
    onreassigntask,
    onsnoozetask,
    onreopentask,
    onclose,
  }: Props = $props();

  const name = (full: string) => displayName(full, privacy);
  const today = $derived(todayIn(timeZone, serverNow()));
  const rows = $derived(coverageRows(card.coverage, name, today));
  const verifications = $derived(verificationHistoryRows(card.coverage));
  const person = $derived(personRows(card, timeZone));
  const intakeForms = $derived(formRows(forms, name));
  const incomingReferrals = $derived(incomingReferralRows(card.incoming_referrals));
  const mergedInto = $derived(card.merged_into);
  const canMerge = $derived(card.allowed_actions.includes('merge') && mergedInto === null);
  const reliabilityPill = $derived(reliabilityPillText(reliability, privacy));
  const openTasks = $derived(tasks.filter((task) => task.actionable || task.snoozed_until !== null));
  const completedTasks = $derived(tasks.filter((task) => task.completed_at !== null));

  function taskAssignee(task: StaffTaskPayload): string {
    if (task.assigned_user_name) return task.assigned_user_name;
    if (task.assigned_role_name) return `Role: ${task.assigned_role_name}`;
    return 'Unassigned';
  }
</script>

<div class="layer" data-testid="patient-card" role="dialog" aria-label="Patient details">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div class="head-title">
        <h2 data-testid="patient-card-name">{name(card.display_name)}</h2>
        {#if reliabilityPill !== null && reliability !== null}
          <span
            class="reliability-pill"
            data-testid="patient-card-reliability"
            title={reliabilityBreakdownText(reliability)}
          >
            {reliabilityPill}
          </span>
        {/if}
      </div>
      <div class="head-actions">
        {#if canMerge}
          <button
            class="merge-btn"
            type="button"
            data-testid="patient-card-merge-button"
            onclick={onmerge}
          >
            Merge duplicate patient
          </button>
        {/if}
        <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
      </div>
    </div>
    {#if workflowAlerts.length > 0}
      <div class="wf-alert-stack" role="alert" data-testid="patient-workflow-alerts">
        {#each workflowAlerts as alert (alert.id)}
          <div class="wf-alert-banner" data-testid="workflow-alert-banner" data-severity={alert.severity}>
            <div>
              <strong>{alert.title}</strong>
              <span> — {alert.body}</span>
            </div>
            {#if onacknowledgealert && alert.allowed_actions.includes('acknowledge')}
              <button
                type="button"
                class="wf-ack-btn"
                data-testid="workflow-alert-ack-btn"
                onclick={() => onacknowledgealert(alert)}
              >
                Acknowledge
              </button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
    {#if mergedInto !== null}
      <div class="merged-banner" role="alert" data-testid="patient-merged-banner">
        <div class="merged-banner-copy">
          <strong data-testid="patient-merged-title">Merged into {name(mergedInto.display_name)}</strong>
          <span class="muted" data-testid="patient-merged-reason">{mergedInto.reason}</span>
        </div>
        <button
          class="merged-jump"
          type="button"
          data-testid="patient-merged-jump"
          onclick={() => onopenmerged(mergedInto.patient_id)}
        >
          Open surviving record (G)
        </button>
      </div>
    {/if}
    <dl class="facts">
      <dt>Chart</dt>
      <dd data-testid="patient-card-chart">{valueOrDash(card.chart_number)}</dd>
      <dt>Goes by</dt>
      <dd data-testid="patient-card-goes-by">{person.goesBy}</dd>
      <dt>Sex</dt>
      <dd data-testid="patient-card-sex">{person.sex}</dd>
      <dt>Language</dt>
      <dd data-testid="patient-card-language">{person.language}</dd>
      <dt>Provider of record</dt>
      <dd data-testid="patient-card-provider">{person.provider}</dd>
      <dt>Recall plan</dt>
      <dd data-testid="patient-card-recall">{person.recall}</dd>
      <dt>Referral source</dt>
      <dd data-testid="patient-card-referral">{person.referral}</dd>
      <dt>Outreach</dt>
      <dd data-testid="patient-card-outreach">{person.outreach}</dd>
      <dt>Contact</dt>
      <dd data-testid="patient-card-communication">{person.communication}</dd>
      <dt>Marketing</dt>
      <dd data-testid="patient-card-marketing">{person.marketing}</dd>
      <dt>Born</dt>
      <dd data-testid="patient-card-birth">{valueOrDash(card.birth_date)}</dd>
      <dt>Mobile</dt>
      <dd data-testid="patient-card-mobile">{contactLabel(card.mobile_phone)}</dd>
      <dt>Email</dt>
      <dd data-testid="patient-card-email">{valueOrDash(card.email)}</dd>
    </dl>
    <h3>Responsible party</h3>
    {#if card.responsible_party === null}
      <p data-testid="patient-card-responsible">{NOT_SET}</p>
    {:else}
      <p data-testid="patient-card-responsible">
        <span data-testid="patient-card-responsible-name">{name(card.responsible_party.display_name)}</span>
        <span class="muted" data-testid="patient-card-responsible-role">{responsibleRole(card.responsible_party)}</span>
        <span class="muted" data-testid="patient-card-responsible-mobile">{contactLabel(card.responsible_party.mobile_phone)}</span>
      </p>
    {/if}
    <h3>Coverage</h3>
    {#if rows.length === 0}
      <p class="muted" data-testid="patient-card-no-coverage">No coverage on file.</p>
    {:else}
      <table data-testid="patient-card-coverage">
        <thead>
          <tr>
            <th>Plan</th><th>Order</th><th>Subscriber</th><th>Relationship</th><th>Member</th><th>Group</th><th>From</th><th>To</th><th>Status</th><th>Card</th><th>Verified</th>
          </tr>
        </thead>
        <tbody>
          {#each rows as row (row.id)}
            <tr data-testid="coverage-row" data-coverage-id={row.id}>
              <td data-field="plan">{row.plan}</td>
              <td data-field="order">{row.order}</td>
              <td data-field="subscriber">{row.subscriber}</td>
              <td data-field="relationship">{row.relationship}</td>
              <td data-field="member">{row.member}</td>
              <td data-field="group">{row.group}</td>
              <td data-field="from">{row.from}</td>
              <td data-field="to">{row.to}</td>
              <td data-field="status">{row.status}</td>
              <td data-field="card">
                {#if row.hasCard}
                  <span data-testid="coverage-card-badge">Card on file</span>
                {:else}
                  {NOT_SET}
                {/if}
              </td>
              <td data-field="verified">{row.verified}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    {#if verifications.length > 0}
      <h3>Verification history</h3>
      <table data-testid="patient-card-verifications">
        <thead>
          <tr>
            <th>Plan</th><th>Outcome</th><th>Verified</th><th>Terminated</th><th>Source</th><th>Reference</th>
          </tr>
        </thead>
        <tbody>
          {#each verifications as entry (entry.id)}
            <tr data-testid="verification-row" data-verification-id={entry.id} data-coverage-id={entry.coverageId}>
              <td data-field="plan">{entry.plan}</td>
              <td data-field="outcome">{entry.outcome}</td>
              <td data-field="verified">{entry.verifiedOn}</td>
              <td data-field="terminated">{entry.terminatedOn}</td>
              <td data-field="source">{entry.source}</td>
              <td data-field="reference">{entry.reference}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    <h3>Forms</h3>
    <dl class="facts" data-testid="patient-card-forms">
      {#each intakeForms as form (form.formType)}
        <dt>{form.label}</dt>
        <dd class:muted={form.missing} data-testid="patient-card-form-{form.formType}">{form.statusText}</dd>
      {/each}
    </dl>
    {#if incomingReferrals.length > 0}
      <h3>Incoming referrals</h3>
      <table data-testid="patient-card-incoming-referrals">
        <thead>
          <tr>
            <th>Referring provider</th><th>Reason</th><th>Received</th><th>Consult report</th>
          </tr>
        </thead>
        <tbody>
          {#each incomingReferrals as entry (entry.id)}
            <tr data-testid="incoming-referral-row" data-referral-id={entry.id}>
              <td data-field="provider">{entry.provider}</td>
              <td data-field="reason">{entry.reason}</td>
              <td data-field="received">{entry.receivedOn}</td>
              <td data-field="consult">{entry.consultStatus}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    <div class="section-head">
      <h3>Follow-up tasks</h3>
      {#if canWriteTasks && onnewtask}
        <button type="button" class="task-btn" data-testid="patient-card-new-task" onclick={onnewtask}>
          New task
        </button>
      {/if}
    </div>
    {#if openTasks.length === 0}
      <p class="muted" data-testid="patient-card-no-tasks">No open follow-up tasks.</p>
    {:else}
      <table data-testid="patient-card-tasks">
        <thead>
          <tr>
            <th>Priority</th><th>Task</th><th>Assignee</th><th>Due</th><th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each openTasks as task (task.id)}
            <tr data-testid="patient-task-row" data-task-id={task.id} data-overdue={task.overdue ? 'true' : 'false'}>
              <td data-field="priority">{task.priority === 'urgent' ? 'Urgent' : task.priority === 'important' ? 'Important' : 'FYI'}</td>
              <td data-field="title">
                {task.title}
                {#if task.snoozed_until}
                  <span class="muted"> · Snoozed until {task.snoozed_until}</span>
                {/if}
              </td>
              <td data-field="assignee">{taskAssignee(task)}</td>
              <td data-field="due">{task.due_on ?? NOT_SET}</td>
              <td class="task-actions">
                {#if canWriteTasks && oncompletetask && task.allowed_actions.includes('complete')}
                  <button type="button" class="task-btn" data-testid="patient-task-complete" onclick={() => oncompletetask(task)}>Complete</button>
                {/if}
                {#if canWriteTasks && onreassigntask && task.allowed_actions.includes('assign')}
                  <button type="button" class="task-btn" data-testid="patient-task-reassign" onclick={() => onreassigntask(task)}>Reassign</button>
                {/if}
                {#if canWriteTasks && onsnoozetask && task.allowed_actions.includes('snooze')}
                  <button type="button" class="task-btn" data-testid="patient-task-snooze" onclick={() => onsnoozetask(task)}>Snooze</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    {#if completedTasks.length > 0}
      <h3>Completed tasks</h3>
      <table data-testid="patient-card-completed-tasks">
        <thead>
          <tr>
            <th>Task</th><th>Completed by</th><th>Note</th><th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each completedTasks as task (task.id)}
            <tr data-testid="patient-completed-task-row" data-task-id={task.id}>
              <td data-field="title">{task.title}</td>
              <td data-field="completed-by">{task.completed_by_name ?? NOT_SET}</td>
              <td data-field="note">{task.completion_note ?? NOT_SET}</td>
              <td class="task-actions">
                {#if canWriteTasks && onreopentask && task.allowed_actions.includes('reopen')}
                  <button type="button" class="task-btn" data-testid="patient-task-reopen" onclick={() => onreopentask(task)}>Reopen</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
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
    background: rgba(18, 21, 28, 0.35);
    cursor: default;
  }

  .panel {
    position: relative;
    z-index: 1;
    width: min(880px, 100%);
    max-height: calc(100vh - 12vh - 16px);
    overflow: auto;
    padding: 0 16px 16px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: 0 16px 40px rgba(16, 24, 40, 0.16);
    font-size: 13px;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 0 8px;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .head-title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .reliability-pill {
    padding: 2px 8px;
    border: 1px solid var(--hairline);
    border-radius: var(--chip-radius);
    background: var(--ground);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 500;
    white-space: nowrap;
  }

  .merge-btn,
  .merged-jump {
    padding: 6px 10px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 600;
    cursor: pointer;
    white-space: nowrap;
  }

  .merged-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin: 0 0 12px;
    padding: 10px 12px;
    border: 1px solid var(--accent);
    border-radius: 8px;
    background: var(--accent-soft);
  }

  .merged-banner-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .merged-jump {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--on-accent);
  }

  h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
  }

  h3 {
    margin: 16px 0 6px;
    font-size: 12px;
    font-weight: 650;
    color: var(--secondary);
    text-transform: uppercase;
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: 20px;
    line-height: 1;
  }

  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 16px;
    margin: 0;
  }

  dt {
    color: var(--secondary);
  }

  dd {
    margin: 0;
  }

  p {
    margin: 0;
    display: flex;
    gap: 12px;
    flex-wrap: wrap;
  }

  .muted {
    color: var(--secondary);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 4px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
  }

  th {
    color: var(--secondary);
    font-weight: 600;
  }
  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .task-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .task-btn {
    padding: 2px 8px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
  }
</style>
