<script lang="ts">
  import type { PerioSiteReadingPayload } from '../api/types';
  import {
    UNDER_THRESHOLD_MARK,
    pendingCell,
    perioCalFigure,
    perioCell,
    signedMm,
    siteOrder,
    type PendingSite,
    type PerioBand,
    type PerioSiteName,
  } from './perioGrid';
  import type { ProbeCondition, ProbeSite, ProbeState } from './probePath';

  type Props = {
    current: ProbeSite | null;
    next: ProbeSite | null;
    probe: ProbeState | null;
    reversed: boolean;
    readings: PerioSiteReadingPayload[];
    missing: ReadonlySet<number>;
    pending: ReadonlyMap<string, PendingSite>;
    blocked: boolean;
    onkey: (key: string) => void;
    ondepth: (mm: number) => void;
    ontogglestep: () => void;
    oncondition: (condition: ProbeCondition) => void;
    onfocusite: (tooth: number, site: PerioSiteName) => void;
    onclose: () => void;
  };

  let {
    current,
    next,
    probe,
    reversed,
    readings,
    missing,
    pending,
    blocked,
    onkey,
    ondepth,
    ontogglestep,
    oncondition,
    onfocusite,
    onclose,
  }: Props = $props();

  let tenPlus = $state(false);

  const currentBand = $derived<PerioBand>(
    current !== null && (current.site === 'DL' || current.site === 'L' || current.site === 'ML')
      ? 'lingual'
      : 'buccal',
  );

  const tripletSites = $derived<readonly PerioSiteName[]>(
    current === null ? [] : siteOrder(current.tooth, currentBand),
  );

  const focusedCell = $derived.by(() => {
    if (current === null) return null;
    return pendingCell(
      perioCell(current.tooth, current.site, missing, readings),
      pending.get(`${current.tooth}:${current.site}`),
    );
  });

  const step = $derived(probe?.step ?? 'depth');
  const negative = $derived(probe?.negative === true);

  $effect(() => {
    if (step !== 'depth') tenPlus = false;
  });

  function tapDigit(digit: number) {
    if (blocked || current === null) return;
    if (step === 'depth' && tenPlus) {
      tenPlus = false;
      ondepth(10 + digit);
      return;
    }
    onkey(String(digit));
  }

  function tapTenPlus() {
    if (blocked || step !== 'depth') return;
    tenPlus = !tenPlus;
  }

  function formatDepth(): string {
    if (focusedCell === null) return '—';
    if (focusedCell.depthMm !== null) return `${focusedCell.depthMm} mm`;
    if (focusedCell.underThreshold) return UNDER_THRESHOLD_MARK;
    return '—';
  }
</script>

<aside class="pad" data-testid="perio-pad" aria-label="Perio touch entry pad">
  <div class="pad-head">
    <div class="pad-focus" data-testid="perio-pad-focus">
      {#if current !== null}
        <span class="pad-tooth">Tooth #{current.tooth}</span>
        <span class="pad-surface">{currentBand === 'buccal' ? 'Buccal' : 'Lingual'} · {current.site}</span>
      {:else}
        <span class="pad-tooth">No active tooth</span>
      {/if}
    </div>
    <button type="button" class="pad-close" data-testid="perio-pad-close" onclick={onclose} aria-label="Hide touch pad">
      Hide
    </button>
  </div>

  {#if current !== null}
    <div class="pad-triplet" role="group" aria-label="Focused tooth sites">
      {#each tripletSites as site (site)}
        {@const cell = pendingCell(
          perioCell(current.tooth, site, missing, readings),
          pending.get(`${current.tooth}:${site}`),
        )}
        <button
          type="button"
          class="triplet-btn"
          class:active={site === current.site}
          data-testid={`perio-pad-site-${site}`}
          aria-pressed={site === current.site}
          onclick={() => onfocusite(current.tooth, site)}
        >
          <span class="triplet-name">{site}</span>
          <span class="triplet-val">
            {cell.depthMm !== null ? cell.depthMm : cell.underThreshold ? UNDER_THRESHOLD_MARK : '·'}
          </span>
        </button>
      {/each}
    </div>

    <div class="pad-metrics" data-testid="perio-pad-metrics">
      <div class="metric">
        <span class="metric-label">PD</span>
        <span class="metric-value" data-testid="perio-pad-pd">{formatDepth()}</span>
      </div>
      <div class="metric">
        <span class="metric-label">Rec</span>
        <span class="metric-value" data-testid="perio-pad-rec">
          {focusedCell?.recessionMm !== null && focusedCell?.recessionMm !== undefined
            ? `${signedMm(focusedCell.recessionMm)} mm`
            : '—'}
        </span>
      </div>
      <div class="metric">
        <span class="metric-label">CAL</span>
        <span class="metric-value" data-testid="perio-pad-cal">
          {focusedCell ? perioCalFigure(focusedCell).text || '—' : '—'}
        </span>
      </div>
    </div>

    <div class="pad-next" data-testid="perio-pad-next">
      {#if next !== null}
        Next: #{next.tooth} {next.site} ({reversed ? '←' : '→'})
      {:else}
        End of path ({reversed ? '←' : '→'})
      {/if}
    </div>
  {/if}

  <div class="pad-mode">
    <button
      type="button"
      class="mode-btn"
      class:armed={step === 'recession'}
      data-testid="perio-pad-recession"
      aria-pressed={step === 'recession'}
      disabled={blocked}
      onclick={ontogglestep}
    >
      {step === 'recession' ? 'Step: Recession' : 'Step: Depth'}
    </button>
    <button
      type="button"
      class="mode-btn"
      class:armed={negative}
      data-testid="perio-pad-negative"
      aria-pressed={negative}
      disabled={blocked || step !== 'recession'}
      onclick={() => onkey('-')}
    >
      − Neg
    </button>
  </div>

  <div class="pad-digits" role="group" aria-label="Millimeter keypad">
    {#each [1, 2, 3, 4, 5, 6, 7, 8, 9, 0] as digit (digit)}
      {@const disabled = blocked || (step === 'depth' && tenPlus && digit > 5)}
      <button
        type="button"
        class="digit-btn"
        data-testid={`perio-pad-digit-${digit}`}
        {disabled}
        onclick={() => tapDigit(digit)}
      >
        {step === 'depth' && tenPlus && digit <= 5 ? 10 + digit : digit}
      </button>
    {/each}
    <button
      type="button"
      class="digit-btn"
      class:armed={tenPlus}
      data-testid="perio-pad-ten-plus"
      aria-pressed={tenPlus}
      disabled={blocked || step !== 'depth'}
      onclick={tapTenPlus}
    >
      10+
    </button>
    <button
      type="button"
      class="digit-btn"
      data-testid="perio-pad-under"
      disabled={blocked || step !== 'depth'}
      onclick={() => onkey('u')}
    >
      Under
    </button>
  </div>

  <div class="pad-conditions" role="group" aria-label="Site conditions">
    <button
      type="button"
      class="cond-btn"
      data-testid="perio-pad-bleeding"
      disabled={blocked}
      onclick={() => oncondition('bleeding')}
    >
      Bleeding
    </button>
    <button
      type="button"
      class="cond-btn"
      data-testid="perio-pad-suppuration"
      disabled={blocked}
      onclick={() => oncondition('suppuration')}
    >
      Suppuration
    </button>
    <button
      type="button"
      class="cond-btn"
      data-testid="perio-pad-mgd"
      disabled={blocked}
      onclick={() => oncondition('mucogingival_defect')}
    >
      MG defect
    </button>
    <button
      type="button"
      class="cond-btn"
      data-testid="perio-pad-plaque"
      disabled={blocked}
      onclick={() => oncondition('plaque')}
    >
      Plaque
    </button>
    <button
      type="button"
      class="cond-btn"
      data-testid="perio-pad-calculus"
      disabled={blocked}
      onclick={() => oncondition('calculus')}
    >
      Calculus
    </button>
  </div>

  <div class="pad-nav" role="group" aria-label="Probe navigation">
    <button
      type="button"
      class="nav-btn"
      data-testid="perio-pad-prev"
      disabled={blocked}
      onclick={() => onkey('Backspace')}
    >
      Prev
    </button>
    <button
      type="button"
      class="nav-btn"
      data-testid="perio-pad-skip"
      disabled={blocked}
      onclick={() => onkey(' ')}
    >
      Skip / Next
    </button>
    <button
      type="button"
      class="nav-btn"
      class:armed={reversed}
      data-testid="perio-pad-reverse"
      aria-pressed={reversed}
      disabled={blocked}
      onclick={() => onkey('r')}
    >
      Reverse {reversed ? '←' : '→'}
    </button>
  </div>
</aside>

<style>
  .pad {
    flex: 0 0 264px;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-2);
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    font-family: var(--font-ui);
    color: var(--ink);
  }

  .pad-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .pad-focus {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .pad-tooth {
    font-size: var(--text-sm);
    font-weight: 700;
    color: var(--ink);
  }

  .pad-surface {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .pad-close {
    min-height: 36px;
    padding: var(--space-1) var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .pad-triplet {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-1);
  }

  .triplet-btn {
    min-height: 44px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .triplet-btn.active {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-weight: 700;
  }

  .triplet-name {
    color: var(--secondary);
  }

  .triplet-val {
    font-size: var(--text-sm);
    font-weight: 700;
  }

  .pad-metrics {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-1);
    padding: var(--space-1);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--ground);
  }

  .metric {
    display: flex;
    flex-direction: column;
    align-items: center;
  }

  .metric-label {
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .metric-value {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 700;
    color: var(--ink);
  }

  .pad-next {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--secondary);
    text-align: center;
  }

  .pad-mode,
  .pad-nav {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--space-1);
  }

  .pad-nav {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }

  .pad-digits {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-1);
  }

  .pad-conditions {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-1);
  }

  .digit-btn,
  .mode-btn,
  .cond-btn,
  .nav-btn {
    min-height: 44px;
    padding: var(--space-1);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-weight: 600;
    cursor: pointer;
  }

  .cond-btn,
  .mode-btn,
  .nav-btn {
    font-family: var(--font-ui);
    font-size: var(--text-xs);
  }

  .armed {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  button:disabled {
    opacity: 0.45;
    cursor: default;
  }

  @media (max-width: 1199px), (any-pointer: coarse) and (max-width: 1400px) {
    .pad {
      flex: 0 0 auto;
      width: 100%;
    }
  }

  @media print {
    .pad {
      display: none;
    }
  }
</style>
