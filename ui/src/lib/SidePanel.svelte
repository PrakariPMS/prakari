<script lang="ts">
  import type { AppointmentPayload, DayBookPayload } from './api/types';
  import { displayName, visitTimes } from './time';
  import { formatCents } from './menu/ledger';
  import { alertPills, balanceText, identityParts, labCallText, labText, planBlock, visitProvider } from './visitDetail';
  import { reliabilityBreakdownText, reliabilityPillText } from './reliability';
  import { footerActions, visitTrack } from './visitTrack';
  import PatientIdentityBanner from './PatientIdentityBanner.svelte';

  type Props = {
    book: DayBookPayload;
    card: AppointmentPayload | null;
    privacy: boolean;
    onopenchart: (chartId: string) => void;
    onaction: (route: string) => void;
  };

  let { book, card, privacy, onopenchart, onaction }: Props = $props();

  const planned = $derived(card ? planBlock(card.items) : null);
  const reliabilityPill = $derived(card ? reliabilityPillText(card.reliability, privacy) : null);

  const detail = $derived.by(() => {
    if (!card) return null;
    const operatory = book.operatories.find((entry) => entry.id === card.operatory_id);
    return {
      times: visitTimes(card.starts_local, card.ends_local, book.timezone),
      chair: operatory?.name ?? 'No operatory',
      typeName: card.appointment_type?.name ?? null,
      provider: visitProvider(card.provider_segments),
      identity: identityParts(card, book.date),
      pills: alertPills(card.alerts, card.medical_alert),
      steps: visitTrack({ confirmation: card.confirmation, flow: card.flow, status: card.status }),
      footer: footerActions(card.allowed_actions, operatory?.name ?? null),
    };
  });
</script>

<aside class="panel" aria-label="Selected appointment" data-testid="side-panel">
  {#if card && detail}
    <div class="scroll">
      <section class="head">
        <h2 class="name" data-testid="panel-name">{displayName(card.patient_name, privacy)}</h2>
        <button type="button" class="chart" data-testid="open-chart" aria-keyshortcuts="Enter" onclick={() => onopenchart(card.chart_id)}>
          Chart <kbd aria-hidden="true">Enter</kbd>
        </button>
      </section>
      <p class="identity" data-testid="panel-identity">{#each detail.identity as part, index (`${part.text}:${index}`)}{#if index > 0}{' · '}{/if}{#if part.mono}<span class="mono" data-testid="panel-chart">{part.text}</span>{:else}<span>{part.text}</span>{/if}{/each}</p>
      <PatientIdentityBanner
        compact
        name={displayName(card.patient_name, privacy)}
        birthDate={card.birth_date}
        chartNumber={card.chart_number}
      />
      {#if card.balance_cents !== null}
        <p class="identity" data-testid="panel-balance">{balanceText(card.balance_cents)}</p>
      {/if}
      {#if card.lab !== null}
        <p class="identity" data-testid="panel-lab">{labText(card.lab, book.date)}</p>
        {#if card.lab.overdue}
          {@const callLine = labCallText(card.lab, privacy)}
          {#if callLine !== null}
            <p class="identity" data-testid="panel-lab-call">{callLine}</p>
          {/if}
        {/if}
      {/if}
      {#if card.verify_coverage}
        <p class="identity" data-testid="panel-verify-coverage">Verify eligibility</p>
      {/if}
      {#if card.upcoming_coverage !== null}
        <p class="identity" data-testid="panel-upcoming-coverage">Upcoming · {card.upcoming_coverage.plan_name} from {card.upcoming_coverage.effective_from}</p>
      {/if}
      {#if card.missing_forms_count !== null && card.missing_forms_count > 0}
        <p class="identity" data-testid="panel-forms-missing">Forms missing · {card.missing_forms_count}</p>
      {/if}
      {#if card.out_of_network_plan !== null}
        <p class="identity" data-testid="panel-out-of-network">Out of network · {card.out_of_network_plan}</p>
      {/if}
      {#if card.deposit !== null}
        <p class="identity" data-testid="panel-deposit" data-deposit-status={card.deposit.status}>
          {#if card.deposit.status === 'pending_deposit'}
            Deposit required · {formatCents(card.deposit.required_cents)} (unheld)
          {:else if card.deposit.status === 'held'}
            Deposit held · {formatCents(card.deposit.collected_cents)}
          {:else if card.deposit.status === 'applied'}
            Deposit applied · {formatCents(card.deposit.collected_cents)}
          {:else}
            Deposit refunded
          {/if}
        </p>
        <p class="identity" data-testid="panel-deposit-policy">
          {card.deposit.confirmation_text ?? card.deposit.policy_notice}
        </p>
      {/if}
      {#if reliabilityPill !== null && card.reliability !== null}
        <p
          class="identity"
          data-testid="panel-reliability"
          title={reliabilityBreakdownText(card.reliability)}
        >
          {reliabilityPill}
        </p>
      {/if}
      {#if detail.pills.length > 0}
        <div class="alerts">
          {#each detail.pills as pill, index (`${pill}:${index}`)}
            <span class="pill" data-kind="alert" data-testid="panel-alert">{pill}</span>
          {/each}
        </div>
      {/if}

      <section class="block">
        <h3 class="panel-title">Visit</h3>
        <dl class="kv">
          <dt>Time</dt>
          <dd data-testid="panel-time"><span class="mono" data-testid="panel-range">{detail.times.range}</span>{' · '}<span class="tnum muted" data-testid="panel-minutes">{detail.times.minutes} min</span></dd>
          <dt>Chair</dt>
          <dd data-testid="panel-chair">{detail.chair}{#if detail.typeName}<span class="muted">{' · '}{detail.typeName}</span>{/if}</dd>
          <dt>Provider</dt>
          <dd>{detail.provider === '' ? 'No provider' : detail.provider}</dd>
        </dl>
        <ol class="track" data-testid="visit-track">
          {#each detail.steps as step (step.id)}
            <li data-state={step.state} data-step={step.id}>
              <span class="mark"></span>
              <span class="step-label">{step.label}</span>
            </li>
          {/each}
        </ol>
      </section>
      {#if planned}
        <section class="block">
          <h3 class="panel-title">Planned for this visit</h3>
          <ul class="plan">
            {#each planned.lines as line, index (`${line}:${index}`)}
              <li data-testid="plan-line">{line}</li>
            {/each}
          </ul>
          {#if planned.estimate !== null || planned.mark !== null}
            <p class="estimate" data-testid="patient-estimate" aria-label={planned.estimate === null ? undefined : 'Patient estimate'}>Patient{#if planned.estimate !== null}{' '}{planned.estimate}{/if}{#if planned.mark !== null}{' '}{/if}{#if planned.mark !== null}<span class="basis" data-testid="basis-mark" data-kind={planned.mark.word === 'unknown' ? 'unknown' : undefined} title={planned.mark.title} aria-label={planned.mark.title}>{planned.mark.word}</span>{/if}</p>
          {/if}
        </section>
      {/if}
    </div>
    {#if detail.footer.primary !== null || detail.footer.secondary !== null}
      <div class="foot">
        {#if detail.footer.secondary !== null}
          <button type="button" class="action" data-testid="visit-secondary" data-action={detail.footer.secondary.id} onclick={() => detail?.footer.secondary && onaction(detail.footer.secondary.route)}>
            {detail.footer.secondary.label}
          </button>
        {/if}
        {#if detail.footer.primary !== null}
          <button type="button" class="action primary" data-testid="visit-primary" data-action={detail.footer.primary.id} onclick={() => detail?.footer.primary && onaction(detail.footer.primary.route)}>
            {detail.footer.primary.label}
          </button>
        {/if}
      </div>
    {/if}
  {:else}
    <p class="placeholder">Select a visit to see its details.</p>
  {/if}
</aside>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
    overflow: hidden;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }

  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  .placeholder {
    margin: 0;
    padding: 16px;
    color: var(--muted);
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
    padding: 16px 16px 0;
  }

  .name {
    margin: 0;
    min-width: 0;
    font-size: 18px;
    font-weight: 700;
    letter-spacing: -0.015em;
    line-height: 24px;
  }

  .chart {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: 13px;
    font-weight: 500;
  }

  .chart:hover {
    background: var(--hover);
  }

  .identity {
    margin: 4px 0 0;
    padding: 0 16px;
    font-size: 12px;
    line-height: 16px;
    color: var(--secondary);
  }

  .alerts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    padding: 12px 16px 0;
  }

  .alerts :global(.pill) {
    max-width: 100%;
    height: auto;
    min-height: 24px;
    white-space: normal;
  }

  .block {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 12px;
    padding: 12px 16px;
    border-top: 1px solid var(--hairline);
  }

  .kv {
    display: grid;
    grid-template-columns: 76px 1fr;
    gap: 6px 8px;
    margin: 0;
    font-size: 13px;
  }

  .kv dt {
    color: var(--muted);
  }

  .kv dd {
    margin: 0;
    font-weight: 500;
  }

  .muted {
    color: var(--muted);
    font-weight: 400;
  }

  .plan {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
  }

  .estimate {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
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

  .track {
    display: flex;
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
  }

  .track li {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .track li::before {
    content: '';
    position: absolute;
    top: 4px;
    right: 50%;
    left: -50%;
    height: 2px;
    background: var(--hairline);
  }

  .track li:first-child::before {
    display: none;
  }

  .mark {
    position: relative;
    z-index: 1;
    width: 10px;
    height: 10px;
    box-sizing: border-box;
    border: 2px solid var(--chip-border);
    border-radius: 50%;
    background: var(--surface);
  }

  .track li[data-state='done'] .mark {
    border-color: var(--accent);
    background: var(--accent);
  }

  .track li[data-state='done']::before,
  .track li[data-state='current']::before {
    background: var(--accent);
  }

  .track li[data-state='current'] .mark {
    border-color: var(--accent);
    background: var(--surface);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }

  .step-label {
    font-size: 11px;
    line-height: 13px;
    text-align: center;
    color: var(--muted);
  }

  .track li[data-state='done'] .step-label {
    color: var(--secondary);
  }

  .track li[data-state='current'] .step-label {
    color: var(--ink);
    font-weight: 600;
  }

  .foot {
    flex: none;
    display: flex;
    gap: 8px;
    padding: 12px;
    border-top: 1px solid var(--hairline);
    background: var(--panel-foot);
  }

  .action {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 36px;
    padding: 0 12px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: 13px;
    font-weight: 600;
  }

  .action.primary {
    margin-left: auto;
    border-color: var(--accent);
    background: var(--accent);
    color: var(--on-accent);
  }

  .action:hover {
    background: var(--hover);
  }

  .action.primary:hover {
    background: var(--accent-ink);
  }

  kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-bottom-width: 2px;
    border-radius: 4px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
  }
</style>
