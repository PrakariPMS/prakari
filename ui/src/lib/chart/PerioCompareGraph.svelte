<script lang="ts">
  import type { PerioComparisonPayload } from '../api/types';
  import { shortDate } from '../time';
  import { DEFAULT_PERIO_THRESHOLDS, PERIO_ZOOMS, toothInZoom, type PerioThresholds, type PerioZoom } from './perioGrid';
  import { patientProgressSummary } from './perioPatient';

  type Props = {
    comparison: PerioComparisonPayload;
    open: boolean;
    zoom?: PerioZoom;
    thresholds?: PerioThresholds;
    bleeding?: { previousPctTenths: number | null; currentPctTenths: number | null };
    onzoomchange?: (zoom: PerioZoom) => void;
    onclose?: () => void;
  };

  type CompareMetric = 'pd' | 'cal';

  type GraphPoint = {
    key: string;
    label: string;
    previousValue: number | null;
    currentValue: number | null;
  };

  const MAX_SITE_POINTS = 36;
  const WIDTH = 880;
  const HEIGHT = 210;
  const PAD_LEFT = 56;
  const PAD_RIGHT = 124;
  const PAD_TOP = 18;
  const PAD_BOTTOM = 38;
  const PLOT_W = WIDTH - PAD_LEFT - PAD_RIGHT;
  const PLOT_H = HEIGHT - PAD_TOP - PAD_BOTTOM;

  let {
    comparison,
    open,
    zoom = 'full',
    thresholds = DEFAULT_PERIO_THRESHOLDS,
    bleeding,
    onzoomchange,
    onclose,
  }: Props = $props();
  let metric = $state<CompareMetric>('pd');

  const previousDate = $derived(comparison.previous ? shortDate(comparison.previous.exam_on) : '');
  const currentDate = $derived(shortDate(comparison.exam_on));
  const healthyTopMm = $derived(Math.max(1, thresholds.warnMm - 1));
  const progress = $derived(
    previousDate !== '' ? patientProgressSummary(comparison, previousDate, currentDate, bleeding) : null,
  );

  const metricName = $derived(metric === 'cal' ? 'Clinical attachment level (CAL)' : 'Probing depth (PD)');
  const metricShort = $derived(metric === 'cal' ? 'CAL' : 'PD');

  const measuredSites = $derived(
    comparison.sites.filter((site) => {
      if (!toothInZoom(site.tooth, zoom)) return false;
      if (metric === 'cal') {
        return site.cal_mm !== null || site.previous_cal_mm !== null;
      }
      return (
        (site.depth_state === 'measured' && site.depth_mm !== null) ||
        (site.previous_depth_state === 'measured' && site.previous_depth_mm !== null)
      );
    }),
  );

  const aggregatedByTooth = $derived(zoom === 'full' && measuredSites.length > MAX_SITE_POINTS);

  const points = $derived.by((): GraphPoint[] => {
    const pickPrev = (site: (typeof measuredSites)[number]) =>
      metric === 'cal'
        ? site.previous_cal_mm
        : site.previous_depth_state === 'measured'
          ? site.previous_depth_mm
          : null;
    const pickCurr = (site: (typeof measuredSites)[number]) =>
      metric === 'cal'
        ? site.cal_mm
        : site.depth_state === 'measured'
          ? site.depth_mm
          : null;

    if (!aggregatedByTooth) {
      return measuredSites.map((site) => ({
        key: `${site.tooth}-${site.site}`,
        label: `${site.tooth}/${site.site}`,
        previousValue: pickPrev(site),
        currentValue: pickCurr(site),
      }));
    }
    const byTooth = new Map<number, { prev: number[]; curr: number[] }>();
    for (const site of measuredSites) {
      const bucket = byTooth.get(site.tooth) ?? { prev: [], curr: [] };
      const prev = pickPrev(site);
      const curr = pickCurr(site);
      if (prev !== null) bucket.prev.push(prev);
      if (curr !== null) bucket.curr.push(curr);
      byTooth.set(site.tooth, bucket);
    }
    const avg = (values: number[]) =>
      values.length === 0 ? null : Math.round((values.reduce((sum, v) => sum + v, 0) / values.length) * 10) / 10;
    return [...byTooth.entries()]
      .sort(([left], [right]) => left - right)
      .map(([tooth, bucket]) => ({
        key: `tooth-${tooth}`,
        label: `#${tooth}`,
        previousValue: avg(bucket.prev),
        currentValue: avg(bucket.curr),
      }));
  });

  const granularityLabel = $derived(
    aggregatedByTooth
      ? `Tooth means (${points.length} teeth · zoom to a quadrant for individual sites)`
      : `Individual sites (${points.length})`,
  );

  const maxPd = $derived.by(() => {
    let highest = 8;
    for (const point of points) {
      if (point.previousValue !== null && point.previousValue > highest) highest = Math.ceil(point.previousValue);
      if (point.currentValue !== null && point.currentValue > highest) highest = Math.ceil(point.currentValue);
    }
    return Math.min(20, Math.max(8, highest + 1));
  });

  const yTicks = $derived.by(() => {
    const step = maxPd > 10 ? 3 : 2;
    const ticks: number[] = [];
    for (let mm = 0; mm <= maxPd; mm += step) ticks.push(mm);
    if (ticks[ticks.length - 1] !== maxPd) ticks.push(maxPd);
    return ticks;
  });

  function xOf(index: number): number {
    if (points.length <= 1) return PAD_LEFT + PLOT_W / 2;
    return PAD_LEFT + (index / (points.length - 1)) * PLOT_W;
  }

  function yOf(mm: number): number {
    return PAD_TOP + PLOT_H - (mm / maxPd) * PLOT_H;
  }

  function pathFor(pick: (point: GraphPoint) => number | null): string {
    const segments: string[] = [];
    let drawing = false;
    points.forEach((point, index) => {
      const value = pick(point);
      if (value === null) {
        drawing = false;
        return;
      }
      const command = drawing ? 'L' : 'M';
      segments.push(`${command} ${xOf(index).toFixed(1)} ${yOf(value).toFixed(1)}`);
      drawing = true;
    });
    return segments.join(' ');
  }

  function diamondPoints(cx: number, cy: number, radius = 4.5): string {
    return `${cx.toFixed(1)},${(cy - radius).toFixed(1)} ${(cx + radius).toFixed(1)},${cy.toFixed(1)} ${cx.toFixed(1)},${(cy + radius).toFixed(1)} ${(cx - radius).toFixed(1)},${cy.toFixed(1)}`;
  }

  const previousPath = $derived(pathFor((point) => point.previousValue));
  const currentPath = $derived(pathFor((point) => point.currentValue));
  const lastPreviousY = $derived.by(() => {
    for (let index = points.length - 1; index >= 0; index -= 1) {
      const value = points[index]?.previousValue;
      if (value !== null && value !== undefined) return yOf(value);
    }
    return PAD_TOP + PLOT_H / 2 + 12;
  });
  const lastCurrentY = $derived.by(() => {
    for (let index = points.length - 1; index >= 0; index -= 1) {
      const value = points[index]?.currentValue;
      if (value !== null && value !== undefined) return yOf(value);
    }
    return PAD_TOP + PLOT_H / 2 - 12;
  });
  const labelOffsets = $derived.by(() => {
    const gap = Math.abs(lastCurrentY - lastPreviousY);
    if (gap >= 14) return { current: lastCurrentY, previous: lastPreviousY };
    const mid = (lastCurrentY + lastPreviousY) / 2;
    return lastCurrentY <= lastPreviousY
      ? { current: mid - 8, previous: mid + 8 }
      : { current: mid + 8, previous: mid - 8 };
  });
  const xLabelStride = $derived(points.length <= 14 ? 1 : Math.ceil(points.length / 14));
</script>

<section
  class="compare-graph"
  class:open
  data-testid="perio-compare-graph"
  data-zoom={zoom}
  data-metric={metric}
  data-granularity={aggregatedByTooth ? 'tooth-mean' : 'site'}
  aria-label={`${metricName} comparison graph in millimeters: ${previousDate} versus ${currentDate}`}
>
  <div class="graph-head">
    <h2 class="graph-title" data-testid="perio-compare-graph-title">{metricName} comparison in millimeters (mm)</h2>
    <div class="graph-controls">
      <div class="graph-zoom" role="group" aria-label="Comparison metric">
        <button
          type="button"
          class="graph-zoom-btn"
          class:active={metric === 'pd'}
          data-testid="perio-compare-metric-pd"
          aria-pressed={metric === 'pd'}
          onclick={() => (metric = 'pd')}
        >
          PD
        </button>
        <button
          type="button"
          class="graph-zoom-btn"
          class:active={metric === 'cal'}
          data-testid="perio-compare-metric-cal"
          aria-pressed={metric === 'cal'}
          onclick={() => (metric = 'cal')}
        >
          CAL
        </button>
      </div>
      {#if onzoomchange}
        <div class="graph-zoom" role="group" aria-label="Graph quadrant zoom">
          {#each PERIO_ZOOMS as item (item.id)}
            <button
              type="button"
              class="graph-zoom-btn"
              class:active={zoom === item.id}
              data-testid={`perio-compare-zoom-${item.id}`}
              aria-pressed={zoom === item.id}
              onclick={() => onzoomchange(item.id)}
            >
              {item.label}
            </button>
          {/each}
        </div>
      {/if}
      {#if onclose}
        <button type="button" class="graph-close" data-testid="perio-compare-graph-close" onclick={onclose}>
          Close <kbd>Esc</kbd>
        </button>
      {/if}
    </div>
  </div>

  {#if progress !== null}
    <p class="progress-headline" data-testid="perio-compare-progress">{progress.headline}</p>
  {/if}

  <div class="graph-legend" data-testid="perio-compare-graph-legend">
    <span class="legend-metric">Measure: <strong>{metricShort} (millimeters, mm)</strong></span>
    <span class="legend-granularity" data-testid="perio-compare-granularity">{granularityLabel}</span>
    <span class="legend-item" data-testid="perio-compare-legend-previous">
      <svg class="legend-swatch" width="28" height="14" viewBox="0 0 28 14" aria-hidden="true">
        <line x1="2" y1="7" x2="26" y2="7" class="series-previous" stroke-dasharray="6 4"></line>
        <circle cx="14" cy="7" r="3.5" class="marker-previous"></circle>
      </svg>
      <span>{previousDate} (baseline · dashed, hollow circle)</span>
    </span>
    <span class="legend-item" data-testid="perio-compare-legend-current">
      <svg class="legend-swatch" width="28" height="14" viewBox="0 0 28 14" aria-hidden="true">
        <line x1="2" y1="7" x2="26" y2="7" class="series-current"></line>
        <polygon points="14,3 18,7 14,11 10,7" class="marker-current"></polygon>
      </svg>
      <span>{currentDate} (current · solid, filled diamond)</span>
    </span>
  </div>

  <svg
    class="graph-svg"
    viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
    role="img"
    aria-label={`Line graph of ${metricShort} in millimeters comparing ${previousDate} and ${currentDate}`}
    data-testid="perio-compare-graph-svg"
  >
    <title>{metricShort} (millimeters) comparison: {previousDate} (dashed, hollow circle) vs {currentDate} (solid, filled diamond)</title>

    {#if metric === 'pd'}
      <g class="healthy-zone-group" data-testid="perio-compare-healthy-zone" data-max-mm={String(healthyTopMm)}>
        <rect
          x={PAD_LEFT}
          y={yOf(healthyTopMm)}
          width={PLOT_W}
          height={yOf(0) - yOf(healthyTopMm)}
          class="healthy-zone"
        ></rect>
        <line
          x1={PAD_LEFT}
          y1={yOf(healthyTopMm)}
          x2={PAD_LEFT + PLOT_W}
          y2={yOf(healthyTopMm)}
          class="healthy-zone-line"
        ></line>
        <text
          x={PAD_LEFT + PLOT_W - 6}
          y={yOf(healthyTopMm) + 12}
          text-anchor="end"
          class="healthy-zone-label"
        >
          Healthy zone (1–{healthyTopMm} mm)
        </text>
      </g>
    {/if}

    {#each yTicks as mm (mm)}
      {@const y = yOf(mm)}
      <line x1={PAD_LEFT} y1={y} x2={PAD_LEFT + PLOT_W} y2={y} class="grid-line"></line>
      <text x={PAD_LEFT - 8} y={y + 4} text-anchor="end" class="axis-tick">{mm} mm</text>
    {/each}

    <line x1={PAD_LEFT} y1={PAD_TOP} x2={PAD_LEFT} y2={PAD_TOP + PLOT_H} class="axis-line"></line>
    <line x1={PAD_LEFT} y1={PAD_TOP + PLOT_H} x2={PAD_LEFT + PLOT_W} y2={PAD_TOP + PLOT_H} class="axis-line"></line>
    <text x="12" y={PAD_TOP + PLOT_H / 2} transform={`rotate(-90 12 ${PAD_TOP + PLOT_H / 2})`} text-anchor="middle" class="axis-label">
      {metricShort} (mm)
    </text>

    {#if previousPath !== ''}
      <path
        d={previousPath}
        class="series-previous"
        stroke-dasharray="6 4"
        data-testid="perio-compare-series-previous"
        data-exam-date={previousDate}
      ></path>
    {/if}
    {#if currentPath !== ''}
      <path
        d={currentPath}
        class="series-current"
        stroke-dasharray="none"
        data-testid="perio-compare-series-current"
        data-exam-date={currentDate}
      ></path>
    {/if}

    {#each points as point, index (point.key)}
      {@const cx = xOf(index)}
      {#if point.previousValue !== null}
        <circle
          {cx}
          cy={yOf(point.previousValue)}
          r="4"
          class="marker-previous"
          data-testid="perio-compare-marker-previous"
          data-site={point.label}
          data-pd={metric === 'pd' ? String(point.previousValue) : undefined}
          data-cal={metric === 'cal' ? String(point.previousValue) : undefined}
        ></circle>
      {/if}
      {#if point.currentValue !== null}
        <polygon
          points={diamondPoints(cx, yOf(point.currentValue))}
          class="marker-current"
          data-testid="perio-compare-marker-current"
          data-site={point.label}
          data-pd={metric === 'pd' ? String(point.currentValue) : undefined}
          data-cal={metric === 'cal' ? String(point.currentValue) : undefined}
        ></polygon>
      {/if}
      {#if index % xLabelStride === 0 || index === points.length - 1}
        <text x={cx} y={PAD_TOP + PLOT_H + 16} text-anchor="middle" class="axis-tick">{point.label}</text>
      {/if}
    {/each}

    <text
      x={PAD_LEFT + PLOT_W + 8}
      y={labelOffsets.previous + 4}
      class="series-label previous-label"
      data-testid="perio-compare-series-label-previous"
    >
      {previousDate}
    </text>
    <text
      x={PAD_LEFT + PLOT_W + 8}
      y={labelOffsets.current + 4}
      class="series-label current-label"
      data-testid="perio-compare-series-label-current"
    >
      {currentDate}
    </text>
  </svg>
</section>

<style>
  .compare-graph {
    display: none;
    background: var(--surface);
    color: var(--ink);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    padding: var(--space-3);
  }

  .compare-graph.open {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: var(--space-2);
  }

  .graph-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .graph-controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .graph-zoom {
    display: inline-flex;
    flex-wrap: wrap;
    gap: var(--space-1);
  }

  .graph-zoom-btn {
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--ground);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    padding: 2px var(--space-2);
    cursor: pointer;
  }

  .graph-zoom-btn.active {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-weight: 700;
  }

  .legend-granularity {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .graph-title {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--ink);
  }

  .progress-headline {
    margin: 0;
    padding: var(--space-1) var(--space-2);
    border-radius: var(--radius-card);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    color: var(--accent-ink);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .healthy-zone {
    fill: var(--done-fill);
    opacity: 0.7;
  }

  .healthy-zone-line {
    stroke: var(--secondary);
    stroke-width: 1;
    stroke-dasharray: 3 3;
    opacity: 0.6;
  }

  .healthy-zone-label {
    fill: var(--secondary);
    font-family: var(--font-ui);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .graph-close {
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--ground);
    color: var(--ink);
    font-size: var(--text-sm);
    padding: var(--space-1) var(--space-2);
  }

  .graph-legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  .legend-metric {
    color: var(--ink);
  }

  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  .legend-swatch {
    flex: none;
  }

  .graph-svg {
    display: block;
    width: 100%;
    height: auto;
    max-height: 220px;
  }

  .grid-line {
    stroke: var(--hairline);
    stroke-width: 1;
  }

  .axis-line {
    stroke: var(--muted);
    stroke-width: 1;
  }

  .axis-tick,
  .axis-label {
    fill: var(--secondary);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .series-previous {
    fill: none;
    stroke: var(--secondary);
    stroke-width: 2;
  }

  .series-current {
    fill: none;
    stroke: var(--accent);
    stroke-width: 2.5;
  }

  .marker-previous {
    fill: var(--surface);
    stroke: var(--secondary);
    stroke-width: 2;
  }

  .marker-current {
    fill: var(--accent);
    stroke: var(--surface);
    stroke-width: 1;
  }

  .series-label {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .previous-label {
    fill: var(--secondary);
  }

  .current-label {
    fill: var(--accent-ink);
  }

  @media print {
    .compare-graph {
      display: block;
      margin: var(--space-2) 0 0;
      padding: var(--space-1) 0 0;
      border: 0;
      border-top: 1px solid currentColor;
      border-radius: 0;
      background: transparent;
      color: currentColor;
    }

    .graph-close,
    .graph-zoom {
      display: none;
    }

    .graph-svg {
      max-height: 145px;
    }

    .series-previous,
    .series-current,
    .axis-line {
      stroke: currentColor;
    }

    .marker-previous {
      fill: var(--surface);
      stroke: currentColor;
    }

    .marker-current {
      fill: currentColor;
      stroke: var(--surface);
    }

    .axis-tick,
    .axis-label,
    .series-label,
    .graph-title,
    .graph-legend,
    .legend-metric,
    .progress-headline,
    .healthy-zone-label {
      fill: currentColor;
      color: currentColor;
    }

    .progress-headline {
      background: transparent;
      border: 0;
      padding: 0;
    }

    .healthy-zone {
      fill: none;
    }

    .healthy-zone-line {
      stroke: currentColor;
    }
  }
</style>
