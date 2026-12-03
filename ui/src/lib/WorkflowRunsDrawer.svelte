<script lang="ts">
  import type { WorkflowRunPayload } from './api/types';
  import { WORKFLOW_RUN_STATUS_LABELS } from './menu/workflows';

  type Props = {
    runs: readonly WorkflowRunPayload[];
  };

  let { runs }: Props = $props();
  let selectedRunId = $state<string | null>(null);

  const selected = $derived(
    runs.find((r) => r.id === selectedRunId) ?? runs[0] ?? null,
  );

  function parseTrace(raw: string): Record<string, unknown> {
    try {
      const parsed = JSON.parse(raw);
      return typeof parsed === 'object' && parsed !== null ? (parsed as Record<string, unknown>) : {};
    } catch {
      return {};
    }
  }

  function extractPredicates(
    trace: Record<string, unknown>,
  ): Array<{ field: string; op: string; observed: unknown; expected?: unknown; matched: boolean }> {
    const initial = trace.initial_evaluation as
      | { predicates?: Array<{ field: string; op: string; observed: unknown; expected?: unknown; matched: boolean }> }
      | undefined;
    return Array.isArray(initial?.predicates) ? initial.predicates : [];
  }

  function extractNotes(trace: Record<string, unknown>): string[] {
    const out: string[] = [];
    const initial = trace.initial_evaluation as { notes?: string[] } | undefined;
    const recheck = trace.live_recheck as { notes?: string[] } | undefined;
    if (Array.isArray(initial?.notes)) out.push(...initial.notes);
    if (Array.isArray(recheck?.notes)) out.push(...recheck.notes);
    return out;
  }
</script>

<div class="runs-drawer" data-testid="workflow-runs-drawer">
  {#if runs.length === 0}
    <p class="muted" data-testid="workflow-runs-empty">No workflow runs recorded yet.</p>
  {:else}
    <div class="runs-split">
      <div class="runs-list">
        <table>
          <thead>
            <tr>
              <th>Rule</th>
              <th>Outcome</th>
              <th>Trigger</th>
              <th>Started</th>
            </tr>
          </thead>
          <tbody>
            {#each runs as run (run.id)}
              <tr
                data-testid="workflow-run-row"
                data-run-id={run.id}
                class:selected={selected?.id === run.id}
                onclick={() => (selectedRunId = run.id)}
              >
                <td>{run.rule_name}</td>
                <td>{WORKFLOW_RUN_STATUS_LABELS[run.status] ?? run.status}</td>
                <td class="mono">{run.trigger_event_id ?? run.dedupe_key}</td>
                <td class="mono">{run.started_at}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      {#if selected}
        {@const trace = parseTrace(selected.trace_json)}
        {@const predicates = extractPredicates(trace)}
        {@const notes = extractNotes(trace)}
        <div class="trace-panel" data-testid="workflow-explainability-trace">
          <h4>Explainability Trace · {selected.rule_name}</h4>
          <p class="muted mono">
            Run {selected.id} · Outcome: {WORKFLOW_RUN_STATUS_LABELS[selected.status] ?? selected.status}
            {#if selected.trigger_cursor !== null}
              · Event cursor #{selected.trigger_cursor}
            {/if}
          </p>
          {#if selected.error_message}
            <p class="err" data-testid="workflow-run-error">{selected.error_message}</p>
          {/if}
          {#if notes.length > 0}
            <ul class="notes-list">
              {#each notes as note, i (i)}
                <li>{note}</li>
              {/each}
            </ul>
          {/if}

          <h5>Evaluated Criteria</h5>
          {#if predicates.length === 0}
            <p class="muted">No leaf predicates evaluated.</p>
          {:else}
            <table class="mini-table">
              <thead>
                <tr>
                  <th>Field</th>
                  <th>Op</th>
                  <th>Observed</th>
                  <th>Expected</th>
                  <th>Match</th>
                </tr>
              </thead>
              <tbody>
                {#each predicates as pred, idx (idx)}
                  <tr data-testid="workflow-trace-predicate">
                    <td class="mono">{pred.field}</td>
                    <td class="mono">{pred.op}</td>
                    <td class="mono">{JSON.stringify(pred.observed)}</td>
                    <td class="mono">{pred.expected === undefined ? '—' : JSON.stringify(pred.expected)}</td>
                    <td>{pred.matched ? 'Yes' : 'No'}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}

          <h5>Executed Steps ({selected.steps.length})</h5>
          {#each selected.steps as step (step.id)}
            <div class="step-box" data-testid="workflow-trace-step">
              <strong>#{step.step_index + 1} {step.action_kind}</strong> · {step.status}
              {#if step.error_message}
                <span class="err"> — {step.error_message}</span>
              {/if}
              <pre class="mono">{step.output_json}</pre>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .runs-drawer {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .runs-split {
    display: grid;
    grid-template-columns: 1fr 1.2fr;
    gap: 12px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-base);
  }
  th,
  td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--hairline);
    text-align: left;
  }
  tr.selected {
    background: var(--accent-soft);
  }
  tbody tr {
    cursor: pointer;
  }
  .trace-panel {
    border: 1px solid var(--hairline);
    border-radius: 6px;
    padding: 10px 12px;
    background: var(--ground);
  }
  .step-box {
    padding: 6px 8px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--surface);
    margin-bottom: 6px;
    font-size: var(--text-sm);
  }
  pre {
    margin: 4px 0 0;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  .err {
    color: var(--alert);
  }
  .muted {
    color: var(--secondary);
  }
  h4,
  h5 {
    margin: 6px 0;
  }
</style>
