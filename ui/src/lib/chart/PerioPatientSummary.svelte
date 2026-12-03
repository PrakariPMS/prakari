<script lang="ts">
  import type { PerioThresholds } from './perioGrid';
  import {
    formatTenthsPercent,
    type GumHealthSummary,
    type PatientFocusArea,
    type PatientProgressSummary,
  } from './perioPatient';

  type Props = {
    summary: GumHealthSummary;
    focusAreas: readonly PatientFocusArea[];
    thresholds: PerioThresholds;
    stageSummary?: string | null;
    progress?: PatientProgressSummary | null;
    activeRegionId?: string | null;
    showGuide?: boolean;
    onpickregion?: (area: PatientFocusArea) => void;
    onprintpatient?: () => void;
  };

  let {
    summary,
    focusAreas,
    thresholds,
    stageSummary = null,
    progress = null,
    activeRegionId = null,
    showGuide = true,
    onpickregion,
    onprintpatient,
  }: Props = $props();

  const healthyMax = $derived(Math.max(1, thresholds.warnMm - 1));
  const watchMax = $derived(Math.max(thresholds.warnMm, thresholds.alertMm - 1));
  const watchRange = $derived(
    thresholds.warnMm === watchMax ? `${thresholds.warnMm} mm` : `${thresholds.warnMm}–${watchMax} mm`,
  );

  const bleedingLine = $derived.by(() => {
    if (summary.measuredCount === 0 && summary.bleedingCount === 0) return 'No gum measurements recorded yet.';
    if (summary.bleedingCount === 0) return 'No bleeding noted during probing — a great sign of calm, healthy gums.';
    const pct = formatTenthsPercent(summary.bleedingPctTenths);
    return `Bleeding in ${summary.bleedingCount} ${summary.bleedingCount === 1 ? 'spot' : 'spots'} (${pct}) — a sign of active gum inflammation (goal: under 10%).`;
  });

  const buildupLine = $derived.by(() => {
    if (summary.plaqueCount === 0 && summary.calculusCount === 0) return null;
    const items: string[] = [];
    if (summary.plaqueCount > 0) items.push(`soft plaque at ${summary.plaqueCount} ${summary.plaqueCount === 1 ? 'spot' : 'spots'}`);
    if (summary.calculusCount > 0) items.push(`hardened tartar at ${summary.calculusCount} ${summary.calculusCount === 1 ? 'spot' : 'spots'}`);
    return `Buildup noted: ${items.join(' and ')}. Focus gentle brushing and flossing in those zones.`;
  });
</script>

<section class="patient-summary" data-testid="perio-patient-summary" aria-label="Gum health overview">
  <div class="summary-top">
    <div class="summary-main">
      <div class="summary-head">
        <h3 class="summary-title">Your Gum Health at a Glance</h3>
        {#if onprintpatient}
          <button
            type="button"
            class="print-btn"
            data-testid="perio-print-patient-btn"
            onclick={onprintpatient}
          >
            Print patient summary
          </button>
        {/if}
      </div>

      {#if progress !== null}
        <p class="progress-banner" data-testid="perio-patient-progress">{progress.headline}</p>
      {/if}

      {#if summary.measuredCount > 0}
        <div class="health-bar-block" data-testid="perio-gum-health-bar">
          <div class="health-bar" role="img" aria-label={`${summary.healthyCount} healthy, ${summary.watchCount} watch, ${summary.deepCount} deep pockets`}>
            {#if summary.healthyCount > 0}
              <span
                class="seg seg-healthy"
                style:flex-grow={summary.healthyCount}
                data-testid="perio-bar-healthy"
              ></span>
            {/if}
            {#if summary.watchCount > 0}
              <span
                class="seg seg-watch"
                style:flex-grow={summary.watchCount}
                data-testid="perio-bar-watch"
              ></span>
            {/if}
            {#if summary.deepCount > 0}
              <span
                class="seg seg-deep"
                style:flex-grow={summary.deepCount}
                data-testid="perio-bar-deep"
              ></span>
            {/if}
          </div>
          <div class="bar-counts">
            <span class="count-item" data-testid="perio-count-healthy">
              <span class="dot dot-healthy" aria-hidden="true"></span>
              <strong>{summary.healthyCount}</strong> healthy (1–{healthyMax} mm · {summary.healthyPct}%)
            </span>
            <span class="count-item" data-testid="perio-count-watch">
              <span class="dot dot-watch" aria-hidden="true"></span>
              <strong>{summary.watchCount}</strong> watch ({watchRange} · {summary.watchPct}%)
            </span>
            <span class="count-item" data-testid="perio-count-deep">
              <span class="dot dot-deep" aria-hidden="true"></span>
              <strong>{summary.deepCount}</strong> deep ({thresholds.alertMm}+ mm · {summary.deepPct}%)
            </span>
          </div>
        </div>
      {/if}

      <p class="plain-line" data-testid="perio-patient-bleeding">{bleedingLine}</p>
      {#if buildupLine !== null}
        <p class="plain-line" data-testid="perio-patient-buildup">{buildupLine}</p>
      {/if}
      {#if stageSummary !== null}
        <p class="stage-line" data-testid="perio-patient-stage">{stageSummary}</p>
      {/if}

      {#if focusAreas.length > 0}
        <div class="focus-block" data-testid="perio-focus-areas">
          <span class="block-label">Areas to focus on (click to inspect):</span>
          <div class="focus-chips">
            {#each focusAreas as area (area.id)}
              <button
                type="button"
                class={`focus-chip severity-${area.severity}`}
                class:active={activeRegionId === area.id}
                data-testid={`perio-focus-area-${area.id}`}
                onclick={() => onpickregion?.(area)}
              >
                <span class="chip-name">{area.label} ({area.teethRange})</span>
                <span class="chip-detail">{area.summary}</span>
              </button>
            {/each}
          </div>
        </div>
      {/if}
    </div>

    {#if showGuide}
      <aside class="pocket-guide" data-testid="perio-pocket-guide" aria-label="What the numbers mean">
        <div class="guide-title">What the numbers mean</div>
        <div class="guide-diagrams">
          <figure class="guide-item">
            <svg viewBox="0 0 64 56" class="guide-svg" aria-hidden="true">
              <rect x="20" y="6" width="24" height="20" rx="5" class="svg-crown"></rect>
              <path d="M23 26 L26 50 L38 50 L41 26 Z" class="svg-root"></path>
              <path d="M4 28 Q16 24 22 27 L22 52 L4 52 Z" class="svg-gum-healthy"></path>
              <path d="M60 28 Q48 24 42 27 L42 52 L60 52 Z" class="svg-gum-healthy"></path>
              <line x1="21" y1="26" x2="21" y2="32" class="svg-probe-healthy"></line>
            </svg>
            <figcaption>
              <strong>1–{healthyMax} mm</strong>
              <span>Healthy, snug gums</span>
            </figcaption>
          </figure>
          <figure class="guide-item">
            <svg viewBox="0 0 64 56" class="guide-svg" aria-hidden="true">
              <rect x="20" y="6" width="24" height="20" rx="5" class="svg-crown"></rect>
              <path d="M23 26 L26 50 L38 50 L41 26 Z" class="svg-root"></path>
              <path d="M4 28 Q14 25 18 30 L21 38 L22 52 L4 52 Z" class="svg-gum-watch"></path>
              <path d="M60 28 Q48 24 42 27 L42 52 L60 52 Z" class="svg-gum-healthy"></path>
              <line x1="20" y1="27" x2="20" y2="39" class="svg-probe-watch"></line>
            </svg>
            <figcaption>
              <strong>{watchRange}</strong>
              <span>Watch · early pocket</span>
            </figcaption>
          </figure>
          <figure class="guide-item">
            <svg viewBox="0 0 64 56" class="guide-svg" aria-hidden="true">
              <rect x="20" y="6" width="24" height="20" rx="5" class="svg-crown"></rect>
              <path d="M23 26 L26 50 L38 50 L41 26 Z" class="svg-root"></path>
              <path d="M4 31 Q13 28 16 34 L21 47 L22 52 L4 52 Z" class="svg-gum-deep"></path>
              <path d="M60 28 Q48 24 42 27 L42 52 L60 52 Z" class="svg-gum-healthy"></path>
              <line x1="19" y1="29" x2="19" y2="47" class="svg-probe-deep"></line>
            </svg>
            <figcaption>
              <strong>{thresholds.alertMm}+ mm</strong>
              <span>Deep · harder to clean</span>
            </figcaption>
          </figure>
        </div>
        <p class="guide-note">
          Click any tooth below to see a plain-English summary. Red dot = bleeding (inflammation); solid line across teeth = gumline.
        </p>
      </aside>
    {/if}
  </div>
</section>

<style>
  .patient-summary {
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    padding: var(--space-3) var(--space-4);
    color: var(--ink);
    font-family: var(--font-ui);
    font-size: var(--text-base);
    box-shadow: var(--shadow);
  }

  .summary-top {
    display: grid;
    grid-template-columns: minmax(0, 1.5fr) minmax(250px, 1fr);
    gap: var(--space-4);
    align-items: start;
  }

  .summary-main {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-width: 0;
  }

  .summary-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .summary-title {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 700;
    color: var(--ink);
  }

  .print-btn {
    border: 1px solid var(--accent);
    border-radius: var(--radius-card);
    background: var(--accent);
    color: var(--on-accent);
    font-family: var(--font-ui);
    font-size: var(--text-sm);
    font-weight: 600;
    padding: var(--space-1) var(--space-3);
    cursor: pointer;
  }

  .print-btn:hover {
    background: var(--accent-ink);
    border-color: var(--accent-ink);
  }

  .progress-banner {
    margin: 0;
    padding: var(--space-2) var(--space-3);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    border-radius: var(--radius-card);
    color: var(--accent-ink);
    font-size: var(--text-base);
    font-weight: 600;
  }

  .health-bar-block {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .health-bar {
    display: flex;
    height: 12px;
    border-radius: var(--chip-radius);
    overflow: hidden;
    background: var(--ground);
    border: 1px solid var(--hairline);
    gap: 2px;
  }

  .seg {
    min-width: 4px;
    display: block;
  }

  .seg-healthy {
    background: var(--done-border);
  }

  .seg-watch {
    background: var(--warn-ink);
  }

  .seg-deep {
    background: var(--alert);
  }

  .bar-counts {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
    font-size: var(--text-sm);
    color: var(--secondary);
    font-variant-numeric: tabular-nums;
  }

  .count-item {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  .count-item strong {
    color: var(--ink);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: var(--chip-radius);
    display: inline-block;
    flex: none;
  }

  .dot-healthy {
    background: var(--done-border);
    border: 1px solid var(--secondary);
  }

  .dot-watch {
    background: var(--warn-ink);
  }

  .dot-deep {
    background: var(--alert);
  }

  .plain-line,
  .stage-line {
    margin: 0;
    font-size: var(--text-base);
    color: var(--secondary);
    line-height: 1.4;
  }

  .stage-line {
    padding: var(--space-2) var(--space-3);
    background: var(--ground);
    border-left: 3px solid var(--hairline);
    border-radius: var(--radius-card);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .focus-block {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin-top: var(--space-1);
  }

  .block-label {
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .focus-chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .focus-chip {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: var(--space-1) var(--space-3);
    border-radius: var(--radius-card);
    border: 1px solid var(--hairline);
    background: var(--ground);
    color: var(--ink);
    font-family: var(--font-ui);
    font-size: var(--text-sm);
    text-align: left;
    cursor: pointer;
  }

  .focus-chip.severity-alert {
    background: var(--alert-bg);
    border-color: var(--alert-border);
    color: var(--alert);
  }

  .focus-chip.severity-warn {
    background: var(--warn-fill);
    border-color: var(--chip-warn-border);
    color: var(--warn-ink);
  }

  .focus-chip.active {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .chip-name {
    font-weight: 600;
  }

  .chip-detail {
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .pocket-guide {
    background: var(--ground);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    padding: var(--space-2) var(--space-3);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .guide-title {
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .guide-diagrams {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-2);
  }

  .guide-item {
    margin: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-1);
    text-align: center;
  }

  .guide-svg {
    width: 56px;
    height: 48px;
    display: block;
  }

  .svg-crown {
    fill: var(--tooth);
    stroke: var(--tooth-line);
    stroke-width: 1.5;
  }

  .svg-root {
    fill: var(--root);
    stroke: var(--tooth-line);
    stroke-width: 1.5;
  }

  .svg-gum-healthy {
    fill: var(--done-fill);
    stroke: var(--secondary);
    stroke-width: 1;
  }

  .svg-gum-watch {
    fill: var(--warn-fill);
    stroke: var(--warn-ink);
    stroke-width: 1;
  }

  .svg-gum-deep {
    fill: var(--alert-bg);
    stroke: var(--alert);
    stroke-width: 1;
  }

  .svg-probe-healthy {
    stroke: var(--ink);
    stroke-width: 2;
    stroke-linecap: round;
  }

  .svg-probe-watch {
    stroke: var(--warn-ink);
    stroke-width: 2.5;
    stroke-linecap: round;
  }

  .svg-probe-deep {
    stroke: var(--alert);
    stroke-width: 2.5;
    stroke-linecap: round;
  }

  .guide-item figcaption {
    display: flex;
    flex-direction: column;
    font-size: var(--text-xs);
    line-height: 1.3;
    color: var(--secondary);
  }

  .guide-item figcaption strong {
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .guide-note {
    margin: 0;
    font-size: var(--text-xs);
    color: var(--secondary);
    line-height: 1.35;
  }

  @media (max-width: 1100px) {
    .summary-top {
      grid-template-columns: 1fr;
    }
  }
</style>
