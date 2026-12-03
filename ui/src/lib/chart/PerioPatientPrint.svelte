<script lang="ts">
  import type {
    PerioComparisonPayload,
    PerioExamPayload,
    PerioMaintenanceStatusPayload,
  } from '../api/types';
  import { shortDate } from '../time';
  import {
    LOWER_TEETH,
    UPPER_TEETH,
    depthBand,
    type PerioThresholds,
  } from './perioGrid';
  import {
    focusAreas,
    formatTenthsPercent,
    gumHealthSummary,
    homeCareTips,
    maintenanceCadenceLine,
    patientProgressSummary,
    plainStageSummary,
  } from './perioPatient';

  type Props = {
    patientName: string;
    exam: PerioExamPayload;
    absentTeeth: readonly number[];
    thresholds: PerioThresholds;
    today: string;
    comparison?: PerioComparisonPayload | null;
    compareBleeding?: { previousPctTenths: number | null; currentPctTenths: number | null };
    maintenance?: PerioMaintenanceStatusPayload | null;
  };

  let {
    patientName,
    exam,
    absentTeeth,
    thresholds,
    today,
    comparison = null,
    compareBleeding,
    maintenance = null,
  }: Props = $props();

  const missing = $derived(new Set(absentTeeth));
  const summary = $derived(gumHealthSummary(exam.sites, absentTeeth, thresholds));
  const areas = $derived(focusAreas(exam.sites, absentTeeth, thresholds));
  const stageText = $derived(plainStageSummary(exam.stage, exam.grade));
  const tips = $derived(homeCareTips(exam.sites, absentTeeth, thresholds));
  const cadence = $derived(maintenanceCadenceLine(maintenance));
  const progress = $derived(
    comparison !== null && comparison.previous !== null
      ? patientProgressSummary(comparison, shortDate(comparison.previous.exam_on), shortDate(exam.exam_on), compareBleeding)
      : null,
  );
  const healthyMax = $derived(Math.max(1, thresholds.warnMm - 1));
  const watchMax = $derived(Math.max(thresholds.warnMm, thresholds.alertMm - 1));
  const watchRange = $derived(
    thresholds.warnMm === watchMax ? `${thresholds.warnMm} mm` : `${thresholds.warnMm}–${watchMax} mm`,
  );

  type ToothTile = {
    tooth: number;
    missing: boolean;
    worstDepthMm: number | null;
    band: 'empty' | 'neutral' | 'warn' | 'alert';
    bleeding: boolean;
    changeDir: 'improved' | 'worsened' | null;
  };

  function archTiles(teeth: readonly number[]): ToothTile[] {
    return teeth.map((tooth) => {
      if (missing.has(tooth)) {
        return { tooth, missing: true, worstDepthMm: null, band: 'empty', bleeding: false, changeDir: null };
      }
      let worst: number | null = null;
      let bleeding = false;
      for (const site of exam.sites) {
        if (site.tooth !== tooth) continue;
        if (site.depth_provenance !== 'carried' && site.depth_mm !== null) {
          if (worst === null || site.depth_mm > worst) worst = site.depth_mm;
        }
        if (site.bleeding && site.bleeding_provenance !== 'carried') bleeding = true;
      }
      const cmp = comparison?.teeth.find((row) => row.tooth === tooth) ?? null;
      const delta = cmp && cmp.compared > 0 ? cmp.mean_change_tenths : null;
      const changeDir = delta === null || delta === 0 ? null : delta < 0 ? 'improved' : 'worsened';
      return {
        tooth,
        missing: false,
        worstDepthMm: worst,
        band: depthBand(worst, thresholds),
        bleeding,
        changeDir,
      };
    });
  }

  const upperTiles = $derived(archTiles(UPPER_TEETH));
  const lowerTiles = $derived(archTiles(LOWER_TEETH));
</script>

<article class="patient-print" data-testid="perio-patient-report" aria-label="Patient gum health summary">
  <header class="print-head" data-testid="perio-patient-report-head">
    <div>
      <h1 class="print-title">Your Gum Health Summary</h1>
      <p class="print-meta">
        <strong>{patientName || 'Patient'}</strong> · Exam {shortDate(exam.exam_on)}
        {#if comparison?.previous}
          · Compared with {shortDate(comparison.previous.exam_on)}
        {/if}
      </p>
    </div>
    <p class="print-date">Printed {shortDate(today)}</p>
  </header>

  {#if progress !== null}
    <p class="print-progress" data-testid="perio-patient-report-progress">{progress.headline}</p>
  {/if}

  <section class="print-overview" data-testid="perio-patient-report-overview">
    <div class="overview-left">
      <h2 class="section-heading">Overall Gum Health</h2>
      {#if summary.measuredCount > 0}
        <div class="print-bar">
          {#if summary.healthyCount > 0}
            <span class="seg seg-healthy" style:flex-grow={summary.healthyCount}></span>
          {/if}
          {#if summary.watchCount > 0}
            <span class="seg seg-watch" style:flex-grow={summary.watchCount}></span>
          {/if}
          {#if summary.deepCount > 0}
            <span class="seg seg-deep" style:flex-grow={summary.deepCount}></span>
          {/if}
        </div>
        <p class="counts-line">
          <strong>{summary.healthyCount}</strong> healthy (1–{healthyMax} mm · {summary.healthyPct}%) ·
          <strong>{summary.watchCount}</strong> watch ({watchRange} · {summary.watchPct}%) ·
          <strong>{summary.deepCount}</strong> deep ({thresholds.alertMm}+ mm · {summary.deepPct}%)
        </p>
      {:else}
        <p class="counts-line">No pocket measurements recorded on this exam.</p>
      {/if}
      <p class="plain-copy">
        {#if summary.bleedingCount === 0}
          No bleeding noted during your exam — a strong sign of calm, healthy gums.
        {:else}
          Bleeding in <strong>{summary.bleedingCount}</strong> {summary.bleedingCount === 1 ? 'spot' : 'spots'} ({formatTenthsPercent(summary.bleedingPctTenths)}) — a sign of active gum inflammation (goal: under 10%).
        {/if}
      </p>
      {#if stageText !== null}
        <p class="stage-copy">{stageText}</p>
      {/if}
    </div>

    <div class="overview-guide" data-testid="perio-patient-report-guide">
      <h2 class="section-heading">What the Numbers Mean</h2>
      <div class="guide-row">
        <div class="guide-col">
          <svg viewBox="0 0 64 56" class="guide-svg" aria-hidden="true">
            <rect x="20" y="6" width="24" height="20" rx="5" class="svg-crown"></rect>
            <path d="M23 26 L26 50 L38 50 L41 26 Z" class="svg-root"></path>
            <path d="M4 28 Q16 24 22 27 L22 52 L4 52 Z" class="svg-gum-healthy"></path>
            <path d="M60 28 Q48 24 42 27 L42 52 L60 52 Z" class="svg-gum-healthy"></path>
            <line x1="21" y1="26" x2="21" y2="32" class="svg-probe"></line>
          </svg>
          <strong>1–{healthyMax} mm</strong>
          <span>Healthy gums</span>
        </div>
        <div class="guide-col">
          <svg viewBox="0 0 64 56" class="guide-svg" aria-hidden="true">
            <rect x="20" y="6" width="24" height="20" rx="5" class="svg-crown"></rect>
            <path d="M23 26 L26 50 L38 50 L41 26 Z" class="svg-root"></path>
            <path d="M4 28 Q14 25 18 30 L21 38 L22 52 L4 52 Z" class="svg-gum-watch"></path>
            <path d="M60 28 Q48 24 42 27 L42 52 L60 52 Z" class="svg-gum-healthy"></path>
            <line x1="20" y1="27" x2="20" y2="39" class="svg-probe"></line>
          </svg>
          <strong>{watchRange}</strong>
          <span>Area to watch</span>
        </div>
        <div class="guide-col">
          <svg viewBox="0 0 64 56" class="guide-svg" aria-hidden="true">
            <rect x="20" y="6" width="24" height="20" rx="5" class="svg-crown"></rect>
            <path d="M23 26 L26 50 L38 50 L41 26 Z" class="svg-root"></path>
            <path d="M4 31 Q13 28 16 34 L21 47 L22 52 L4 52 Z" class="svg-gum-deep"></path>
            <path d="M60 28 Q48 24 42 27 L42 52 L60 52 Z" class="svg-gum-healthy"></path>
            <line x1="19" y1="29" x2="19" y2="47" class="svg-probe"></line>
          </svg>
          <strong>{thresholds.alertMm}+ mm</strong>
          <span>Deep pocket</span>
        </div>
      </div>
    </div>
  </section>

  <section class="print-arches" data-testid="perio-patient-report-arches">
    <div class="arch-orient">
      <span>Your Right</span>
      <span>Deepest pocket per tooth (mm) · ● bleeding{#if comparison?.previous} · ↓ improved · ↑ deeper{/if}</span>
      <span>Your Left</span>
    </div>

    <div class="arch-row">
      <span class="arch-label">Upper</span>
      <div class="tiles">
        {#each upperTiles as tile (tile.tooth)}
          <div class={`tile band-${tile.band}`} class:missing={tile.missing}>
            <span class="tile-tooth">{tile.tooth}</span>
            <span class="tile-depth">{tile.missing ? '×' : tile.worstDepthMm !== null ? tile.worstDepthMm : '–'}</span>
            <span class="tile-marks">
              {#if tile.bleeding}●{/if}{#if tile.changeDir === 'improved'}↓{:else if tile.changeDir === 'worsened'}↑{/if}
            </span>
          </div>
        {/each}
      </div>
    </div>

    <div class="arch-row">
      <span class="arch-label">Lower</span>
      <div class="tiles">
        {#each lowerTiles as tile (tile.tooth)}
          <div class={`tile band-${tile.band}`} class:missing={tile.missing}>
            <span class="tile-tooth">{tile.tooth}</span>
            <span class="tile-depth">{tile.missing ? '×' : tile.worstDepthMm !== null ? tile.worstDepthMm : '–'}</span>
            <span class="tile-marks">
              {#if tile.bleeding}●{/if}{#if tile.changeDir === 'improved'}↓{:else if tile.changeDir === 'worsened'}↑{/if}
            </span>
          </div>
        {/each}
      </div>
    </div>
  </section>

  <section class="print-bottom">
    <div class="bottom-col" data-testid="perio-patient-report-focus">
      <h2 class="section-heading">Areas to Focus On</h2>
      {#if areas.length === 0}
        <p class="plain-copy">No problem areas flagged — all measured spots look healthy.</p>
      {:else}
        <ul class="bullet-list">
          {#each areas as area (area.id)}
            <li><strong>{area.label} ({area.teethRange}):</strong> {area.summary}</li>
          {/each}
        </ul>
      {/if}
    </div>

    <div class="bottom-col" data-testid="perio-patient-report-tips">
      <h2 class="section-heading">Home Care &amp; Next Steps</h2>
      <ul class="bullet-list">
        {#each tips as tip, index (index)}
          <li>{tip}</li>
        {/each}
      </ul>
      <p class="cadence-copy" data-testid="perio-patient-report-cadence">
        {cadence ?? 'Keep up regular hygiene visits and ask your care team if you have any questions about these measurements.'}
      </p>
    </div>
  </section>
</article>

<style>
  .patient-print {
    display: none;
  }

  @media print {
    .patient-print {
      display: flex;
      flex-direction: column;
      gap: var(--space-3);
      color: var(--ink);
      background: var(--surface);
      font-family: var(--font-ui);
      font-size: var(--text-sm);
      line-height: 1.35;
    }

    .print-head {
      display: flex;
      justify-content: space-between;
      align-items: baseline;
      border-bottom: 2px solid currentColor;
      padding-bottom: var(--space-2);
    }

    .print-title {
      margin: 0;
      font-size: var(--text-xl);
      font-weight: 700;
    }

    .print-meta,
    .print-date {
      margin: var(--space-1) 0 0;
      font-size: var(--text-sm);
    }

    .print-progress {
      margin: 0;
      padding: var(--space-2) var(--space-3);
      border: 1.5px solid currentColor;
      border-radius: var(--radius-card);
      font-size: var(--text-base);
      font-weight: 600;
    }

    .print-overview {
      display: grid;
      grid-template-columns: 1.4fr 1fr;
      gap: var(--space-4);
      align-items: start;
    }

    .section-heading {
      margin: 0 0 var(--space-1);
      font-size: var(--text-xs);
      font-weight: 700;
      letter-spacing: 0.04em;
      text-transform: uppercase;
    }

    .print-bar {
      display: flex;
      height: 12px;
      border: 1px solid currentColor;
      border-radius: var(--chip-radius);
      overflow: hidden;
      gap: 1px;
      margin-bottom: var(--space-1);
    }

    .seg {
      display: block;
      min-width: 4px;
    }

    .seg-healthy {
      background: var(--done-fill);
    }

    .seg-watch {
      background: var(--warn-fill);
      border-left: 1px solid currentColor;
      border-right: 1px solid currentColor;
    }

    .seg-deep {
      background: currentColor;
    }

    .counts-line,
    .plain-copy,
    .stage-copy,
    .cadence-copy {
      margin: var(--space-1) 0 0;
      font-size: var(--text-sm);
    }

    .stage-copy,
    .cadence-copy {
      padding: var(--space-1) var(--space-2);
      border-left: 2px solid currentColor;
      font-weight: 600;
    }

    .overview-guide {
      border: 1px solid currentColor;
      border-radius: var(--radius-card);
      padding: var(--space-2);
    }

    .guide-row {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: var(--space-2);
      text-align: center;
    }

    .guide-col {
      display: flex;
      flex-direction: column;
      align-items: center;
      font-size: var(--text-xs);
    }

    .guide-svg {
      width: 44px;
      height: 38px;
    }

    .svg-crown {
      fill: var(--surface);
      stroke: currentColor;
      stroke-width: 1.2;
    }

    .svg-root {
      fill: var(--ground);
      stroke: currentColor;
      stroke-width: 1.2;
    }

    .svg-gum-healthy {
      fill: var(--done-fill);
      stroke: currentColor;
      stroke-width: 1;
    }

    .svg-gum-watch {
      fill: var(--warn-fill);
      stroke: currentColor;
      stroke-width: 1;
    }

    .svg-gum-deep {
      fill: var(--alert-bg);
      stroke: currentColor;
      stroke-width: 1.5;
    }

    .svg-probe {
      stroke: currentColor;
      stroke-width: 2;
    }

    .print-arches {
      display: flex;
      flex-direction: column;
      gap: var(--space-2);
      border-top: 1px solid currentColor;
      border-bottom: 1px solid currentColor;
      padding: var(--space-2) 0;
    }

    .arch-orient {
      display: flex;
      justify-content: space-between;
      font-size: var(--text-xs);
      font-weight: 600;
    }

    .arch-row {
      display: grid;
      grid-template-columns: 48px minmax(0, 1fr);
      align-items: center;
      gap: var(--space-2);
    }

    .arch-label {
      font-size: var(--text-xs);
      font-weight: 700;
      text-transform: uppercase;
    }

    .tiles {
      display: grid;
      grid-template-columns: repeat(16, minmax(0, 1fr));
      gap: 3px;
    }

    .tile {
      border: 1px solid var(--hairline);
      border-radius: var(--radius-card);
      padding: var(--space-1) 2px;
      display: flex;
      flex-direction: column;
      align-items: center;
      font-variant-numeric: tabular-nums;
    }

    .tile.missing {
      border-style: dashed;
      opacity: 0.55;
    }

    .tile.band-warn {
      border: 1.5px solid currentColor;
      font-weight: 700;
    }

    .tile.band-alert {
      border: 2.5px solid currentColor;
      background: var(--done-fill);
      font-weight: 800;
    }

    .tile-tooth {
      font-size: var(--text-xs);
    }

    .tile-depth {
      font-size: var(--text-base);
      font-weight: 700;
    }

    .tile-marks {
      font-size: var(--text-xs);
      min-height: 12px;
    }

    .print-bottom {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: var(--space-4);
    }

    .bullet-list {
      margin: 0;
      padding-left: var(--space-4);
      display: flex;
      flex-direction: column;
      gap: var(--space-1);
    }
  }
</style>
