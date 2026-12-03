<script lang="ts">
  import type { PerioMaintenanceStatusPayload } from '../api/types';
  import { shortDate } from '../time';
  import {
    NO_PERIO_EXAM,
    PERIO_NOT_AVAILABLE,
    bleedingDetail,
    bleedingScore,
    calculusScore,
    perioFacts,
    plaqueScore,
    siteCountDetail,
    sparkPoints,
    type PerioFigures,
  } from './perioSummary';

  type Props = {
    exams: PerioFigures[] | null;
    maintenance?: PerioMaintenanceStatusPayload | null;
    today?: string;
    onopen: () => void;
  };

  let { exams, maintenance = null, today = '', onopen }: Props = $props();

  const maintenanceOffer = $derived.by(() => {
    if (maintenance === null || !maintenance.active_perio || maintenance.recommended_code === null) return null;
    const parts = [
      `Maintenance: offer ${maintenance.recommended_code}`,
      `${maintenance.recall_default_months}-month recall`,
    ];
    if (
      maintenance.maintenance_payable_on !== null &&
      today !== '' &&
      today < maintenance.maintenance_payable_on
    ) {
      parts.push(`payable ${shortDate(maintenance.maintenance_payable_on)}`);
    }
    return parts.join(' · ');
  });

  const shown = $derived(exams ?? []);

  const SPARK_W = 240;
  const SPARK_H = 28;
  const DEPTH_CEILING = 10;
  const TENTHS_CEILING = 1000;

  const latest = $derived(shown[0] ?? null);
  const facts = $derived(perioFacts(shown));
  const oldestFirst = $derived([...shown].reverse());
  const depthLine = $derived(sparkPoints(oldestFirst.map((exam) => exam.worstDepthMm), SPARK_W, SPARK_H, DEPTH_CEILING));
  const bleedingLine = $derived(sparkPoints(oldestFirst.map((exam) => exam.bleedingTenths), SPARK_W, SPARK_H, TENTHS_CEILING));

  function mm(value: number | null): string {
    return value === null ? '–' : String(value);
  }
</script>

<section class="panel-card perio" data-testid="perio-card" aria-labelledby="perio-card-title">
  <div class="head">
    <h2 class="panel-title" id="perio-card-title">Perio</h2>
    {#if latest !== null}
      <p class="exam" data-testid="perio-card-exam">Latest exam {latest.examOn}</p>
    {/if}
    <button type="button" class="open" data-testid="perio-card-open" aria-keyshortcuts="p" onclick={onopen}>
      Open<kbd aria-hidden="true">P</kbd>
    </button>
  </div>
  {#if exams === null}
    <p class="empty" data-testid="perio-card-empty">{PERIO_NOT_AVAILABLE}</p>
  {:else if latest === null}
    <p class="empty" data-testid="perio-card-empty">{NO_PERIO_EXAM}</p>
    {#if maintenanceOffer !== null}
      <p class="facts" data-testid="perio-maintenance-offer">{maintenanceOffer}</p>
    {/if}
  {:else}
    <div class="figures">
      <div class="figure" data-testid="perio-worst">
        <span class="label">Depth</span>
        <span class="value"><span data-testid="perio-worst-value">{mm(latest.worstDepthMm)}</span><span class="unit">mm</span></span>
        <span class="detail">{#if latest.worstSite === null}Not recorded{:else}worst <span data-testid="perio-worst-site">{latest.worstSite}</span>{/if}</span>
      </div>
      <div class="figure" data-testid="perio-bop">
        <span class="label">BOP</span>
        <span class="value"><span data-testid="perio-bop-value">{bleedingScore(latest)}</span></span>
        <span class="detail" data-testid="perio-bop-sites">{bleedingDetail(latest)}</span>
      </div>
      <div class="figure" data-testid="perio-cal">
        <span class="label">CAL</span>
        <span class="value"><span data-testid="perio-cal-value">{mm(latest.worstCalMm)}</span><span class="unit">mm</span></span>
        <span class="detail">{#if latest.worstCalSite === null}Not recorded{:else}worst <span data-testid="perio-cal-site">{latest.worstCalSite}</span>{/if}</span>
      </div>
      <div class="figure" data-testid="perio-sites">
        <span class="label">Sites</span>
        <span class="value"><span data-testid="perio-sites-value">{latest.sitesAssessed}</span><span class="unit">/{latest.sitesEligible}</span></span>
        <span class="detail">probed</span>
      </div>
      <div class="figure" data-testid="perio-plaque">
        <span class="label">Plaque</span>
        <span class="value"><span data-testid="perio-plaque-value">{plaqueScore(latest)}</span></span>
        <span class="detail" data-testid="perio-plaque-sites">{siteCountDetail(latest.plaqueSites, latest.sitesAssessed)}</span>
      </div>
      <div class="figure" data-testid="perio-calculus">
        <span class="label">Calculus</span>
        <span class="value"><span data-testid="perio-calculus-value">{calculusScore(latest)}</span></span>
        <span class="detail" data-testid="perio-calculus-sites">{siteCountDetail(latest.calculusSites, latest.sitesAssessed)}</span>
      </div>
    </div>
    {#if facts !== null}
      <p class="facts" data-testid="perio-card-facts">{facts}</p>
    {/if}
    {#if maintenanceOffer !== null}
      <p class="facts" data-testid="perio-maintenance-offer">{maintenanceOffer}</p>
    {/if}
    {#if shown.length >= 2}
      <div class="trend" data-testid="perio-trend">
        <svg width="100%" height={SPARK_H} viewBox="0 0 {SPARK_W} {SPARK_H}" preserveAspectRatio="none" aria-hidden="true">
          <polyline class="depth" points={depthLine}></polyline>
          <polyline class="bleeding" points={bleedingLine}></polyline>
        </svg>
        <ol class="dates">
          {#each oldestFirst as exam (exam.examId)}
            <li>{exam.examOn}</li>
          {/each}
        </ol>
        <p class="key"><span class="swatch depth"></span>Worst depth <span class="swatch bleeding"></span>BOP %</p>
      </div>
    {:else}
      <p class="muted-line" data-testid="perio-trend-empty">A trend needs two or more exams.</p>
    {/if}
  {/if}
</section>

<style>
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: var(--space-2);
  }

  .open {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 8px;
    border: 1px solid var(--hairline);
    border-radius: 7px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .open:hover {
    background: var(--hover);
  }

  .open kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 16px;
    height: 16px;
    padding: 0 3px;
    border: 1px solid var(--hairline);
    border-bottom-width: 2px;
    border-radius: 4px;
    background: var(--kbd-bg);
    font-family: var(--font-mono);
    font-size: 10px;
  }

  .empty {
    margin: 0;
    color: var(--muted);
  }

  .exam {
    flex: 1;
    margin: 0 var(--space-2);
    color: var(--secondary);
    font-size: var(--text-sm);
  }

  .figures {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: var(--space-2);
  }

  .figure {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .label {
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: 16px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    white-space: nowrap;
  }

  .value {
    font-size: var(--text-fig);
    font-weight: 600;
    line-height: 28px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .unit {
    margin-left: 2px;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .detail {
    color: var(--secondary);
    font-size: var(--text-xs);
    line-height: 16px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-variant-numeric: tabular-nums;
  }

  .facts {
    margin: var(--space-2) 0 0;
    color: var(--secondary);
    font-size: var(--text-xs);
    line-height: 16px;
    overflow-wrap: anywhere;
  }

  .trend {
    margin-top: var(--space-2);
    padding-top: var(--space-2);
    border-top: 1px solid var(--hairline);
  }

  .trend svg {
    display: block;
  }

  polyline {
    fill: none;
    stroke-width: 1.5;
    stroke-linejoin: round;
    stroke-linecap: round;
    vector-effect: non-scaling-stroke;
  }

  polyline.depth {
    stroke: var(--ink);
  }

  polyline.bleeding {
    stroke: var(--secondary);
    stroke-dasharray: 4 3;
  }

  .dates {
    display: flex;
    justify-content: space-between;
    margin: var(--space-1) 0 0;
    padding: 0;
    list-style: none;
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: 16px;
    font-variant-numeric: tabular-nums;
  }

  .key {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: var(--space-1) 0 0;
    color: var(--secondary);
    font-size: var(--text-xs);
    line-height: 16px;
  }

  .swatch {
    display: inline-block;
    width: 14px;
    border-top: 1.5px solid var(--ink);
  }

  .swatch.bleeding {
    margin-left: var(--space-2);
    border-top: 1.5px dashed var(--secondary);
  }

  @media (max-width: 1439px) {
    .figures {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      row-gap: var(--space-3);
    }
  }
</style>
