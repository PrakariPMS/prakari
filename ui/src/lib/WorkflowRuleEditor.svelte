<script lang="ts">
  import {
    DENTAL_WORKFLOW_RECIPES,
    WORKFLOW_EVENT_OPTIONS,
    WORKFLOW_FIELD_OPTIONS,
    type CriteriaOperator,
    type LeafPredicateSpec,
    type WorkflowActionSpec,
    type WorkflowPreviewPayload,
    type WorkflowRecipe,
    type WorkflowRuleSpec,
  } from './menu/workflows';

  type Props = {
    officeId: string | null;
    busy: boolean;
    preview: WorkflowPreviewPayload | null;
    previewError: string | null;
    onpreview: (spec: WorkflowRuleSpec) => void;
    onsave: (draft: {
      slug: string;
      name: string;
      description: string | null;
      office_id: string | null;
      debounce_seconds: number;
      max_recursion_depth: number;
      spec: WorkflowRuleSpec;
    }) => void;
    oncancel: () => void;
  };

  let { officeId, busy, preview, previewError, onpreview, onsave, oncancel }: Props = $props();

  let slug = $state('checkin-premedication-alert');
  let name = $state('Check-in Premedication Alert');
  let description = $state(
    'Immediately displays an urgent clinical banner at check-in when an arriving patient has an active premedication risk flag.',
  );
  let scopeToOffice = $state(false);
  let triggerKind = $state<'domain_event' | 'schedule'>('domain_event');
  let eventType = $state('appointment.arrived');
  let cohort = $state<
    | 'unscheduled_accepted_plan'
    | 'aged_open_claim'
    | 'due_recall'
    | 'overdue_lab_case'
    | 'unconfirmed_visit'
  >('unscheduled_accepted_plan');
  let minDaysElapsed = $state(7);
  let combinator = $state<'all' | 'any' | 'none'>('all');
  let predicates = $state<Array<{ field: string; op: CriteriaOperator; rawValue: string }>>([
    { field: 'has_premed_flag', op: 'eq', rawValue: 'true' },
  ]);
  let actionKind = $state<
    | 'in_app_alert'
    | 'create_staff_task'
    | 'queue_patient_message'
    | 'generate_document'
    | 'propose_record_write'
  >('in_app_alert');
  let actionTitle = $state('Premedication Required Before Seating');
  let actionBody = $state(
    'Confirm prophylactic antibiotic premedication was taken prior to seating.',
  );
  let actionSeverity = $state<'fyi' | 'important' | 'urgent'>('urgent');
  let actionChannel = $state<'sms' | 'email' | 'phone'>('sms');
  let actionPurpose = $state<'appointment_reminders' | 'recall' | 'marketing'>('recall');
  let actionTemplateKey = $state('workflow_template');
  let actionDelayMinutes = $state(0);

  function parseValue(raw: string): unknown {
    const trimmed = raw.trim();
    if (trimmed === 'true') return true;
    if (trimmed === 'false') return false;
    if (/^-?\d+$/.test(trimmed)) return Number(trimmed);
    return trimmed;
  }

  function applyRecipe(recipe: WorkflowRecipe): void {
    slug = recipe.slug;
    name = recipe.name;
    description = recipe.description;
    if (recipe.spec.trigger.kind === 'domain_event') {
      triggerKind = 'domain_event';
      eventType = recipe.spec.trigger.event_types[0] ?? 'appointment.arrived';
    } else {
      triggerKind = 'schedule';
      cohort = recipe.spec.trigger.cohort;
      minDaysElapsed = recipe.spec.trigger.min_days_elapsed;
    }
    const c = recipe.spec.criteria;
    let leaves: LeafPredicateSpec[] = [];
    if ('all' in c) {
      combinator = 'all';
      leaves = c.all.filter((n): n is LeafPredicateSpec => 'field' in n);
    } else if ('any' in c) {
      combinator = 'any';
      leaves = c.any.filter((n): n is LeafPredicateSpec => 'field' in n);
    } else if ('none' in c) {
      combinator = 'none';
      leaves = c.none.filter((n): n is LeafPredicateSpec => 'field' in n);
    } else {
      combinator = 'all';
      leaves = [c];
    }
    predicates = leaves.map((leaf) => ({
      field: leaf.field,
      op: leaf.op,
      rawValue: leaf.value === undefined || leaf.value === null ? '' : String(leaf.value),
    }));
    const first = recipe.spec.actions[0];
    if (first) {
      actionKind = first.kind;
      actionDelayMinutes = first.delay_minutes ?? 0;
      if (first.kind === 'in_app_alert') {
        actionSeverity = first.severity;
        actionTitle = first.title;
        actionBody = first.body;
      } else if (first.kind === 'create_staff_task') {
        actionSeverity = first.priority;
        actionTitle = first.title;
        actionBody = first.notes ?? '';
      } else if (first.kind === 'queue_patient_message') {
        actionChannel = first.channel;
        actionPurpose = first.purpose;
        actionTemplateKey = first.template_key;
        actionBody = first.body;
      } else if (first.kind === 'generate_document') {
        actionTemplateKey = first.template_key;
        actionTitle = first.title;
      } else if (first.kind === 'propose_record_write') {
        actionTitle = first.proposed_action;
        actionBody = first.summary;
      }
    }
  }

  function buildSpec(): WorkflowRuleSpec {
    const leafNodes: LeafPredicateSpec[] = predicates.map((p) => {
      if (p.op === 'is_missing' || p.op === 'is_present') {
        return { field: p.field, op: p.op };
      }
      return { field: p.field, op: p.op, value: parseValue(p.rawValue) };
    });
    const criteria =
      combinator === 'all'
        ? { all: leafNodes }
        : combinator === 'any'
          ? { any: leafNodes }
          : { none: leafNodes };
    const delay = actionDelayMinutes > 0 ? actionDelayMinutes : null;
    let action: WorkflowActionSpec;
    if (actionKind === 'in_app_alert') {
      action = {
        kind: 'in_app_alert',
        severity: actionSeverity,
        title: actionTitle.trim() || 'Workflow Alert',
        body: actionBody.trim() || 'Review patient record.',
        delay_minutes: delay,
      };
    } else if (actionKind === 'create_staff_task') {
      action = {
        kind: 'create_staff_task',
        title: actionTitle.trim() || 'Workflow Follow-Up Task',
        notes: actionBody.trim() || null,
        priority: actionSeverity,
        due_in_days: 2,
        delay_minutes: delay,
      };
    } else if (actionKind === 'queue_patient_message') {
      action = {
        kind: 'queue_patient_message',
        channel: actionChannel,
        purpose: actionPurpose,
        template_key: actionTemplateKey.trim() || 'workflow_message',
        body: actionBody.trim() || 'Please contact our office.',
        delay_minutes: delay,
      };
    } else if (actionKind === 'generate_document') {
      action = {
        kind: 'generate_document',
        document_kind: 'letter',
        template_key: actionTemplateKey.trim() || 'workflow_letter',
        title: actionTitle.trim() || 'Workflow Document',
        delay_minutes: delay,
      };
    } else {
      action = {
        kind: 'propose_record_write',
        proposed_action: actionTitle.trim() || 'update_record',
        summary: actionBody.trim() || 'Proposed record update awaiting human approval',
        payload: {},
        delay_minutes: delay,
      };
    }
    return {
      trigger:
        triggerKind === 'domain_event'
          ? { kind: 'domain_event', event_types: [eventType] }
          : { kind: 'schedule', cohort, min_days_elapsed: Math.max(0, Number(minDaysElapsed) || 0) },
      criteria,
      actions: [action],
    };
  }

  function addPredicate(): void {
    predicates = [...predicates, { field: 'has_outreach_stop', op: 'eq', rawValue: 'false' }];
  }

  function removePredicate(index: number): void {
    predicates = predicates.filter((_, i) => i !== index);
  }

  function submitDraft(): void {
    onsave({
      slug: slug.trim(),
      name: name.trim(),
      description: description.trim() || null,
      office_id: scopeToOffice ? officeId : null,
      debounce_seconds: 0,
      max_recursion_depth: 3,
      spec: buildSpec(),
    });
  }
</script>

<div class="wf-editor" data-testid="workflow-rule-editor">
  <section class="wf-recipes">
    <h4>Start from a dental recipe</h4>
    <div class="recipe-grid">
      {#each DENTAL_WORKFLOW_RECIPES as recipe (recipe.id)}
        <button
          type="button"
          class="recipe-btn"
          data-testid={`workflow-recipe-${recipe.slug}`}
          onclick={() => applyRecipe(recipe)}
        >
          <span class="recipe-cat">{recipe.category}</span>
          <strong>{recipe.name}</strong>
          <span class="recipe-desc">{recipe.description}</span>
        </button>
      {/each}
    </div>
  </section>

  <section class="wf-form-grid">
    <label>
      Rule name
      <input type="text" data-testid="workflow-name-input" bind:value={name} />
    </label>
    <label>
      Rule slug
      <input type="text" data-testid="workflow-slug-input" bind:value={slug} />
    </label>
    <label class="full">
      Description
      <input type="text" data-testid="workflow-desc-input" bind:value={description} />
    </label>
    {#if officeId !== null}
      <label class="inline">
        <input type="checkbox" bind:checked={scopeToOffice} />
        Restrict rule to active office only
      </label>
    {/if}
  </section>

  <section class="wf-section">
    <h4>1. Trigger</h4>
    <div class="row-controls">
      <select data-testid="workflow-trigger-kind" bind:value={triggerKind}>
        <option value="domain_event">Domain event</option>
        <option value="schedule">Scheduled time-elapsed cohort</option>
      </select>
      {#if triggerKind === 'domain_event'}
        <select data-testid="workflow-event-type" bind:value={eventType}>
          {#each WORKFLOW_EVENT_OPTIONS as opt (opt.value)}
            <option value={opt.value}>{opt.label}</option>
          {/each}
        </select>
      {:else}
        <select data-testid="workflow-schedule-cohort" bind:value={cohort}>
          <option value="unscheduled_accepted_plan">Accepted unscheduled treatment</option>
          <option value="aged_open_claim">Aged open insurance claim</option>
          <option value="due_recall">Due recall</option>
          <option value="overdue_lab_case">Overdue lab case</option>
          <option value="unconfirmed_visit">Unconfirmed visit</option>
        </select>
        <label class="inline">
          Min days
          <input type="number" min="0" max="3650" bind:value={minDaysElapsed} />
        </label>
      {/if}
    </div>
  </section>

  <section class="wf-section">
    <div class="section-head">
      <h4>2. Criteria ({combinator.toUpperCase()})</h4>
      <div class="row-controls">
        <select data-testid="workflow-combinator" bind:value={combinator}>
          <option value="all">ALL (AND)</option>
          <option value="any">ANY (OR)</option>
          <option value="none">NONE (NOT)</option>
        </select>
        <button type="button" class="mini" data-testid="workflow-add-predicate" onclick={addPredicate}>
          + Condition
        </button>
      </div>
    </div>
    {#each predicates as pred, index (index)}
      <div class="row-controls pred-row" data-testid="workflow-predicate-row">
        <select bind:value={pred.field}>
          {#each WORKFLOW_FIELD_OPTIONS as f (f.value)}
            <option value={f.value}>{f.label}</option>
          {/each}
        </select>
        <select bind:value={pred.op}>
          <option value="eq">=</option>
          <option value="neq">!=</option>
          <option value="gt">&gt;</option>
          <option value="gte">&gt;=</option>
          <option value="lt">&lt;</option>
          <option value="lte">&lt;=</option>
          <option value="contains">contains</option>
          <option value="is_present">is present</option>
          <option value="is_missing">is missing</option>
        </select>
        {#if pred.op !== 'is_missing' && pred.op !== 'is_present'}
          <input type="text" bind:value={pred.rawValue} placeholder="Value" />
        {/if}
        <button type="button" class="mini" onclick={() => removePredicate(index)}>Remove</button>
      </div>
    {/each}
  </section>

  <section class="wf-section">
    <h4>3. Action</h4>
    <div class="wf-form-grid">
      <label>
        Action type
        <select data-testid="workflow-action-kind" bind:value={actionKind}>
          <option value="in_app_alert">In-app clinical/front-desk alert</option>
          <option value="create_staff_task">Create staff task</option>
          <option value="queue_patient_message">Queue patient message</option>
          <option value="generate_document">Generate document draft</option>
          <option value="propose_record_write">Propose record write (requires approval)</option>
        </select>
      </label>
      <label>
        Delay (minutes, 0 = immediate)
        <input type="number" min="0" bind:value={actionDelayMinutes} />
      </label>
      {#if actionKind === 'in_app_alert' || actionKind === 'create_staff_task'}
        <label>
          Priority / Severity
          <select bind:value={actionSeverity}>
            <option value="fyi">FYI</option>
            <option value="important">Important</option>
            <option value="urgent">Urgent</option>
          </select>
        </label>
      {/if}
      {#if actionKind === 'queue_patient_message'}
        <label>
          Channel
          <select bind:value={actionChannel}>
            <option value="sms">SMS</option>
            <option value="email">Email</option>
            <option value="phone">Phone</option>
          </select>
        </label>
        <label>
          Purpose
          <select bind:value={actionPurpose}>
            <option value="appointment_reminders">Appointment reminders</option>
            <option value="recall">Recall</option>
            <option value="marketing">Marketing</option>
          </select>
        </label>
      {/if}
      <label class="full">
        Title / Action name
        <input type="text" data-testid="workflow-action-title" bind:value={actionTitle} />
      </label>
      <label class="full">
        Message / Notes / Summary
        <input type="text" data-testid="workflow-action-body" bind:value={actionBody} />
      </label>
    </div>
  </section>

  <div class="editor-footer">
    <button
      type="button"
      class="btn"
      data-testid="workflow-preview-btn"
      disabled={busy}
      onclick={() => onpreview(buildSpec())}
    >
      Preview (Dry Run)
    </button>
    <button
      type="button"
      class="btn primary"
      data-testid="workflow-save-draft-btn"
      disabled={busy}
      onclick={submitDraft}
    >
      Save Draft Rule
    </button>
    <button type="button" class="btn" disabled={busy} onclick={oncancel}>Cancel</button>
  </div>

  {#if previewError}
    <p class="err" data-testid="workflow-preview-error">{previewError}</p>
  {/if}

  {#if preview}
    <div class="preview-box" data-testid="workflow-preview-results">
      <strong>
        Dry-run preview (zero writes): {preview.matched_count} matched of {preview.evaluated_count} evaluated
      </strong>
      {#if preview.samples.length === 0}
        <p class="muted">No sample entities matched in the current dataset.</p>
      {:else}
        <ul>
          {#each preview.samples.slice(0, 5) as sample (sample.entity_id)}
            <li data-testid="workflow-preview-sample">
              <span class="mono">{sample.entity_kind}:{sample.entity_id}</span>
              · {sample.matched ? 'MATCH' : 'skip'}
              · {sample.planned_actions.length} planned action(s)
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}
</div>

<style>
  .wf-editor {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 12px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--ink);
  }
  .recipe-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(210px, 1fr));
    gap: 8px;
  }
  .recipe-btn {
    text-align: left;
    padding: 8px 10px;
    border: 1px solid var(--hairline);
    border-radius: 5px;
    background: var(--surface);
    color: var(--ink);
    display: flex;
    flex-direction: column;
    gap: 3px;
    cursor: pointer;
  }
  .recipe-cat {
    font-size: var(--text-xs);
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--secondary);
  }
  .recipe-desc {
    font-size: var(--text-sm);
    color: var(--secondary);
  }
  .wf-form-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px 12px;
  }
  .wf-form-grid label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--text-sm);
  }
  .wf-form-grid label.full {
    grid-column: 1 / -1;
  }
  .wf-form-grid label.inline,
  .row-controls label.inline {
    flex-direction: row;
    align-items: center;
    gap: 6px;
  }
  .wf-section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .section-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .row-controls {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }
  input,
  select {
    padding: 5px 8px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    font-size: var(--text-base);
    background: var(--surface);
    color: var(--ink);
  }
  .editor-footer {
    display: flex;
    gap: 8px;
  }
  .btn,
  .mini {
    padding: 6px 12px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--surface);
    color: var(--ink);
    cursor: pointer;
    font-size: var(--text-base);
  }
  .btn.primary {
    background: var(--accent);
    color: var(--on-accent);
    border-color: var(--accent);
  }
  .preview-box {
    padding: 10px;
    border-radius: 4px;
    background: var(--surface);
    border: 1px solid var(--accent);
    font-size: var(--text-base);
  }
  .err {
    color: var(--alert);
    font-size: var(--text-base);
  }
  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  h4 {
    margin: 0;
    font-size: var(--text-base);
  }
</style>
