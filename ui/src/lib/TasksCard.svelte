<script lang="ts">
  import type { StaffTaskPayload, TaskPriorityPayload } from './api/types';
  import { TASK_TABS, type TaskTab, type TasksCardState } from './tasksCardState';
  import { displayName } from './time';

  type Props = {
    state: TasksCardState;
    officeName: string;
    privacy: boolean;
    canWrite: boolean;
    onclose: () => void;
    onswitchtab: (tab: TaskTab) => void;
    onselect: (taskId: string) => void;
    onnew: () => void;
    onopenpatient: (task: StaffTaskPayload) => void;
    oncomplete: (task: StaffTaskPayload) => void;
    onreassign: (task: StaffTaskPayload) => void;
    onsnooze: (task: StaffTaskPayload) => void;
    onreopen: (task: StaffTaskPayload) => void;
    oncancel: (task: StaffTaskPayload) => void;
  };

  let {
    state,
    officeName,
    privacy,
    canWrite,
    onclose,
    onswitchtab,
    onselect,
    onnew,
    onopenpatient,
    oncomplete,
    onreassign,
    onsnooze,
    onreopen,
    oncancel,
  }: Props = $props();

  const busy = $derived(state.phase === 'loading' || state.phase === 'posting');

  function priorityLabel(priority: TaskPriorityPayload): string {
    if (priority === 'urgent') return 'Urgent';
    if (priority === 'important') return 'Important';
    return 'FYI';
  }

  function assigneeLabel(task: StaffTaskPayload): string {
    if (task.assigned_user_name) return task.assigned_user_name;
    if (task.assigned_role_name) return `Role: ${task.assigned_role_name}`;
    return 'Unassigned';
  }

  function patientLabel(task: StaffTaskPayload): string {
    if (task.patient_name) return displayName(task.patient_name, privacy);
    return 'Office';
  }
</script>

<div class="layer" data-testid="tasks-card" data-phase={state.phase} role="dialog" aria-label="Staff tasks">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2>Staff tasks · {officeName}</h2>
        <p class="muted" data-testid="tasks-summary">
          {state.tasks.length} {state.tasks.length === 1 ? 'task' : 'tasks'}
        </p>
      </div>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>

    <div class="tabs" role="tablist" aria-label="Task views" data-testid="tasks-tabs">
      {#each TASK_TABS as tab (tab.id)}
        <button
          type="button"
          role="tab"
          class="tab"
          class:active={state.tab === tab.id}
          aria-selected={state.tab === tab.id}
          data-testid="tasks-tab-{tab.id}"
          disabled={state.phase === 'posting'}
          onclick={() => onswitchtab(tab.id)}
        >
          {tab.label} <kbd>{tab.key}</kbd>
        </button>
      {/each}
    </div>

    {#if state.error !== null}
      <p class="error" role="alert" data-testid="tasks-error">{state.error}</p>
    {/if}

    {#if state.phase === 'loading' && state.tasks.length === 0}
      <p class="muted" data-testid="tasks-loading">Loading tasks…</p>
    {:else if state.tasks.length === 0}
      <p class="muted" data-testid="tasks-empty">No tasks in this view.</p>
    {:else}
      <table data-testid="tasks-table">
        <thead>
          <tr>
            <th>Priority</th>
            <th>Task</th>
            <th>Patient / Link</th>
            <th>Assignee</th>
            <th>Due</th>
            <th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each state.tasks as task (task.id)}
            {@const highlighted = state.selectedId === task.id}
            <tr
              data-testid="task-row"
              data-task-id={task.id}
              data-priority={task.priority}
              data-overdue={task.overdue ? 'true' : 'false'}
              data-highlighted={highlighted ? 'true' : 'false'}
              class:highlighted
              onclick={() => onselect(task.id)}
            >
              <td data-field="priority">
                <span class="badge priority-{task.priority}" data-testid="task-priority-badge">
                  {priorityLabel(task.priority)}
                </span>
              </td>
              <td data-field="title">
                <div class="task-title">{task.title}</div>
                {#if task.notes}
                  <div class="muted note-line">{task.notes}</div>
                {/if}
                {#if task.snoozed_until}
                  <div class="muted note-line" data-field="snoozed-until">
                    Snoozed until {task.snoozed_until}
                  </div>
                {/if}
                {#if task.completed_at}
                  <div class="muted note-line" data-field="completed-info">
                    Completed by {task.completed_by_name ?? 'staff'}{task.completion_note ? ` · ${task.completion_note}` : ''}
                  </div>
                {/if}
              </td>
              <td data-field="patient">
                {#if task.patient_id !== null}
                  <button
                    type="button"
                    class="link-btn"
                    data-testid="task-open-patient"
                    onclick={(event) => {
                      event.stopPropagation();
                      onopenpatient(task);
                    }}
                  >
                    {patientLabel(task)}
                  </button>
                {:else}
                  <span class="muted">Office</span>
                {/if}
              </td>
              <td data-field="assignee">{assigneeLabel(task)}</td>
              <td data-field="due" class="mono">
                {#if task.due_on}
                  <span class:overdue-text={task.overdue}>{task.due_on}</span>
                  {#if task.overdue}
                    <span class="badge overdue-badge" data-testid="task-overdue-badge">Overdue</span>
                  {/if}
                {:else}
                  <span class="muted">—</span>
                {/if}
              </td>
              <td class="actions">
                {#if canWrite && task.allowed_actions.includes('complete')}
                  <button
                    type="button"
                    class="action primary"
                    data-testid="task-complete"
                    disabled={busy}
                    onclick={(event) => {
                      event.stopPropagation();
                      oncomplete(task);
                    }}
                  >
                    Complete
                  </button>
                {/if}
                {#if canWrite && task.allowed_actions.includes('assign')}
                  <button
                    type="button"
                    class="action"
                    data-testid="task-reassign"
                    disabled={busy}
                    onclick={(event) => {
                      event.stopPropagation();
                      onreassign(task);
                    }}
                  >
                    Reassign
                  </button>
                {/if}
                {#if canWrite && task.allowed_actions.includes('snooze')}
                  <button
                    type="button"
                    class="action"
                    data-testid="task-snooze"
                    disabled={busy}
                    onclick={(event) => {
                      event.stopPropagation();
                      onsnooze(task);
                    }}
                  >
                    Snooze
                  </button>
                {/if}
                {#if canWrite && task.allowed_actions.includes('reopen')}
                  <button
                    type="button"
                    class="action"
                    data-testid="task-reopen"
                    disabled={busy}
                    onclick={(event) => {
                      event.stopPropagation();
                      onreopen(task);
                    }}
                  >
                    Reopen
                  </button>
                {/if}
                {#if canWrite && task.allowed_actions.includes('cancel')}
                  <button
                    type="button"
                    class="action"
                    data-testid="task-cancel"
                    disabled={busy}
                    onclick={(event) => {
                      event.stopPropagation();
                      oncancel(task);
                    }}
                  >
                    Cancel
                  </button>
                {/if}
                {#if !canWrite}
                  <span class="muted">—</span>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    <div class="foot">
      {#if canWrite}
        <button type="button" class="action primary" data-testid="tasks-new" disabled={busy} onclick={onnew}>
          New task <kbd>n</kbd>
        </button>
      {:else}
        <span class="muted">Read-only</span>
      {/if}
      <p class="keys muted">
        <kbd>1</kbd>–<kbd>6</kbd> View · <kbd>j</kbd>/<kbd>k</kbd> Row · <kbd>o</kbd> Patient · <kbd>c</kbd> Complete · <kbd>r</kbd> Reassign · <kbd>s</kbd> Snooze · <kbd>p</kbd> Reopen · <kbd>x</kbd> Cancel · <kbd>Esc</kbd> Close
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
    width: min(1040px, 100%);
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

  .tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 8px 0 12px;
  }

  .tab {
    padding: 4px 10px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .tab.active {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .error {
    margin: 8px 0;
    color: var(--danger);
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
    vertical-align: top;
  }

  th {
    color: var(--secondary);
    font-weight: 600;
  }

  tr.highlighted td {
    background: var(--hairline);
  }

  .task-title {
    font-weight: 600;
  }

  .note-line {
    font-size: var(--text-sm);
    margin-top: 2px;
  }

  .badge {
    display: inline-block;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: var(--text-sm);
    font-weight: 600;
    border: 1px solid var(--hairline);
  }

  .priority-urgent {
    color: var(--danger);
    border-color: var(--danger);
  }

  .priority-important {
    color: var(--accent);
    border-color: var(--accent);
  }

  .priority-fyi {
    color: var(--secondary);
  }

  .overdue-text {
    color: var(--danger);
    font-weight: 600;
  }

  .overdue-badge {
    margin-left: 6px;
    color: var(--danger);
    border-color: var(--danger);
  }

  .link-btn {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--accent);
    text-decoration: underline;
    cursor: pointer;
    font: inherit;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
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
