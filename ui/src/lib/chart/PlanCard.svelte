<script lang="ts">
  import type { ChartSummaryPayload } from '../api/types';
  import { NO_PLAN, PLAN_NOT_AVAILABLE, perioDiagnosisText, planFooter, planPhases } from './planCard';

  type Props = { summary: ChartSummaryPayload | null; held: readonly string[]; today: string };

  let { summary, held, today }: Props = $props();

  const canDecide = $derived(held.includes('plan.write'));
  const diagnosis = $derived(summary === null ? null : perioDiagnosisText(summary));
  const phases = $derived(summary?.plan ? planPhases(summary.plan, summary.predeterminations, today) : []);
  const footer = $derived(summary === null ? [] : planFooter(summary, today));
</script>

<section class="panel-card plan" data-testid="plan-card" aria-labelledby="plan-title">
  <h2 class="panel-title" id="plan-title">Plan, estimate and lab</h2>
  {#if diagnosis !== null}
    <p class="perio-diagnosis" data-testid="plan-perio-diagnosis">{diagnosis}</p>
  {/if}
  {#if summary === null}
    <p class="empty" data-testid="plan-empty">{PLAN_NOT_AVAILABLE}</p>
  {:else}
    {#if phases.length === 0}
      <p class="empty" data-testid="plan-empty">{NO_PLAN}</p>
    {/if}
    {#each phases as phase (phase.phase)}
      {#if phases.length > 1}
        <h3 class="phase" data-testid="plan-phase" data-phase={phase.phase}>{phase.heading}</h3>
        {#if phase.estimate !== null}
          <p class="phase-estimate" data-testid="plan-phase-estimate" data-phase={phase.phase}>{phase.estimate}</p>
        {/if}
      {/if}
      <ul class="items">
        {#each phase.lines as line (line.key)}
          <li data-testid="plan-item" data-state={line.state} data-dimmed={canDecide ? undefined : 'true'}>
            <span class="what">{line.text}{#if line.mark !== null}{' '}<span class="basis" data-testid="basis-mark" data-kind={line.mark.word === 'unknown' ? 'unknown' : undefined} title={line.mark.title} aria-label={line.mark.title}>{line.mark.word}</span>{/if}</span>
            <span class="state" data-state={line.state}>
              <span class="label">{line.stateText}</span>
            </span>
            {#if line.predeterminationNote !== null}
              <span class="predet-note" data-testid="plan-item-predet" data-reduced={line.predeterminationReduced ? 'true' : undefined}>{line.predeterminationNote}</span>
            {/if}
            {#if line.optionNote !== null}
              <span class="declined-note" data-testid="plan-option">{line.optionNote}</span>
            {/if}
            {#if line.declinedNote !== null}
              <span class="declined-note" data-testid="plan-declined">{line.declinedNote}</span>
            {/if}
          </li>
        {/each}
      </ul>
    {/each}
    {#if footer.length > 0}
      <ul class="footer" data-testid="plan-footer">
        {#each footer as line (line.key)}
          <li data-key={line.key} data-testid={line.testId} data-warning={line.warning ? 'true' : undefined}>{line.text}</li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<style>
  .empty {
    margin: 0;
    color: var(--muted);
  }

  .perio-diagnosis {
    margin: 0 0 var(--space-2);
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .phase {
    margin: var(--space-2) 0 var(--space-1);
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .phase-estimate {
    margin: 0 0 var(--space-1);
    color: var(--secondary);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  .items,
  .footer {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  .items li {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .items li[data-dimmed='true'] {
    opacity: 0.55;
  }

  .declined-note,
  .predet-note {
    flex-basis: 100%;
    color: var(--muted);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .predet-note {
    color: var(--secondary);
    font-variant-numeric: tabular-nums;
  }

  .predet-note[data-reduced='true'] {
    color: var(--warn-ink);
    font-weight: 600;
  }

  .what {
    flex: 1 1 0;
    min-width: 0;
    overflow-wrap: anywhere;
    line-height: 1.1;
    font-variant-numeric: tabular-nums;
  }

  .basis {
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .basis[data-kind='unknown'] {
    color: var(--muted);
    border-bottom: 1px dashed var(--muted);
  }

  .state {
    flex: none;
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: 500;
    line-height: 18px;
    font-variant-numeric: tabular-nums;
  }

  .state[data-state='accepted'],
  .state[data-state='completed'] {
    color: var(--secondary);
    font-weight: 600;
  }

  .state[data-state='declined'] {
    padding: 0 6px;
    border: 1px solid var(--chip-border);
    border-radius: var(--chip-radius);
    background: var(--chip-bg);
    color: var(--muted);
  }

  .state[data-state='declined'] .label {
    text-decoration: line-through;
  }

  .footer li[data-warning='true'] {
    color: var(--warn-ink);
    font-weight: 600;
  }

  .footer {
    margin-top: var(--space-3);
    padding-top: var(--space-2);
    border-top: 1px solid var(--hairline);
    color: var(--secondary);
    font-size: var(--text-sm);
  }
</style>
