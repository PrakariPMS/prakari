<script lang="ts">
  import { formatAnalyticsCents, formatBasisPoints } from './menu/analytics';

  export type ChartSeries = {
    key: string;
    label: string;
    tone: 'primary' | 'secondary' | 'alert';
    values: readonly (number | null)[];
  };

  type Props = {
    title: string;
    subtitle?: string | null;
    headline?: string | null;
    delta?: string | null;
    footnote?: string | null;
    testid?: string;
    mode: 'bars' | 'line';
    labels: readonly string[];
    series: readonly ChartSeries[];
    targetValue?: number | null;
    targetLabel?: string | null;
    targetDirection?: 'min' | 'max';
    unit: 'cents' | 'bp' | 'count';
  };

  let {
    title,
    subtitle = null,
    headline = null,
    delta = null,
    footnote = null,
    testid,
    mode,
    labels,
    series,
    targetValue = null,
    targetLabel = null,
    targetDirection = 'min',
    unit,
  }: Props = $props();

  const W = 500;
  const H = 176;
  const PAD_L = 56;
  const PAD_R = 14;
  const PAD_T = 14;
  const PAD_B = 26;
  const PLOT_W = W - PAD_L - PAD_R;
  const PLOT_H = H - PAD_T - PAD_B;

  let activeIndex = $state<number | null>(null);

  function formatVal(value: number | null): string {
    if (value === null) return '—';
    if (unit === 'cents') return formatAnalyticsCents(value);
    if (unit === 'bp') return formatBasisPoints(value);
    return String(value);
  }

  function formatAxis(value: number): string {
    if (unit === 'cents') {
      const dollars = Math.round(value / 100);
      const absDollars = Math.abs(dollars);
      const sign = dollars < 0 ? '-' : '';
      if (absDollars >= 1_000_000) {
        const m = absDollars / 1_000_000;
        return `${sign}$${Number.isInteger(m) ? m : m.toFixed(1)}M`;
      }
      if (absDollars >= 1000) {
        const k = absDollars / 1000;
        return `${sign}$${Number.isInteger(k) ? k : k.toFixed(1)}k`;
      }
      return `${sign}$${absDollars.toLocaleString('en-US')}`;
    }
    if (unit === 'bp') return `${Math.round(value / 100)}%`;
    return String(Math.round(value));
  }

  function niceUpper(rawMax: number): number {
    if (unit === 'bp') {
      if (rawMax <= 10000) return 10000;
      return Math.ceil(rawMax / 2500) * 2500;
    }
    if (rawMax <= 0) return unit === 'cents' ? 100_000 : 10;
    const mag = 10 ** Math.floor(Math.log10(rawMax));
    const norm = rawMax / mag;
    let nice = 1;
    if (norm > 5) nice = 10;
    else if (norm > 2.5) nice = 5;
    else if (norm > 1.2) nice = 2.5;
    else if (norm > 1) nice = 1.2;
    return Math.ceil(nice * mag);
  }

  const allValues = $derived.by(() => {
    const vals: number[] = [];
    for (const s of series) {
      for (const v of s.values) {
        if (v !== null) vals.push(v);
      }
    }
    return vals;
  });

  const hasAnyData = $derived(allValues.length > 0);

  const bounds = $derived.by(() => {
    const rawMax = Math.max(
      0,
      ...allValues,
      targetValue ?? 0,
    );
    const rawMin = Math.min(0, ...allValues);
    const max = niceUpper(rawMax);
    const min = rawMin < 0 ? -niceUpper(Math.abs(rawMin)) : 0;
    return { min, max: max <= min ? min + 1 : max };
  });

  function yFor(val: number): number {
    const { min, max } = bounds;
    const clamped = Math.max(min, Math.min(max, val));
    const ratio = (clamped - min) / (max - min);
    return PAD_T + PLOT_H - ratio * PLOT_H;
  }

  const baselineY = $derived(yFor(0));

  const ticks = $derived.by(() => {
    const { min, max } = bounds;
    const mid = (min + max) / 2;
    return [min, mid, max];
  });

  function xCenter(index: number): number {
    const count = Math.max(1, labels.length);
    const slot = PLOT_W / count;
    return PAD_L + slot * (index + 0.5);
  }

  function shortLabel(full: string, index: number): string {
    const [mon, yr] = full.split(' ');
    if (!yr) return full;
    if (index === 0 || mon === 'Jan') return `${mon} '${yr.slice(-2)}`;
    return mon;
  }

  function buildSegments(values: readonly (number | null)[]): string[] {
    const segments: string[] = [];
    let current = '';
    for (let i = 0; i < values.length; i += 1) {
      const val = values[i];
      if (val === null) {
        if (current !== '') {
          segments.push(current);
          current = '';
        }
        continue;
      }
      const x = xCenter(i).toFixed(1);
      const y = yFor(val).toFixed(1);
      current += current === '' ? `M ${x} ${y}` : ` L ${x} ${y}`;
    }
    if (current !== '') segments.push(current);
    return segments;
  }

  function isOffTarget(val: number): boolean {
    if (targetValue === null) return false;
    return targetDirection === 'max' ? val > targetValue : val < targetValue;
  }

  function toneClass(tone: ChartSeries['tone']): string {
    if (tone === 'secondary') return 'tone-secondary';
    if (tone === 'alert') return 'tone-alert';
    return 'tone-primary';
  }

  const slotWidth = $derived(PLOT_W / Math.max(1, labels.length));
  const barGroupWidth = $derived(Math.min(36, Math.max(8, slotWidth * 0.64)));
  const singleBarWidth = $derived(barGroupWidth / Math.max(1, series.length) - (series.length > 1 ? 1.5 : 0));
  const targetY = $derived(targetValue !== null ? yFor(targetValue) : null);

  const labelStep = $derived(labels.length > 9 ? 2 : 1);
</script>

<section class="chart-card" data-testid={testid}>
  <div class="card-head">
    <div class="title-block">
      <h3>{title}</h3>
      {#if subtitle}
        <p class="sub">{subtitle}</p>
      {/if}
    </div>
    <div class="stat-block">
      {#if headline}
        <span class="headline tnum">{headline}</span>
      {/if}
      {#if delta}
        <span class="delta tnum">{delta}</span>
      {/if}
    </div>
  </div>

  <div class="legend-row">
    <div class="legend-items">
      {#each series as item (item.key)}
        <span class="legend-item">
          <span class={`swatch ${toneClass(item.tone)}`}></span>
          <span>{item.label}</span>
        </span>
      {/each}
      {#if targetLabel}
        <span class="legend-item">
          <span class="swatch-target"></span>
          <span>Goal {targetLabel}</span>
        </span>
      {/if}
    </div>
    {#if activeIndex !== null && labels[activeIndex]}
      <span class="hover-readout tnum" data-testid="chart-hover-readout">
        {labels[activeIndex]}:
        {#each series as item, sIdx (item.key)}
          {#if sIdx > 0} · {/if}
          {series.length > 1 ? `${item.label} ` : ''}{formatVal(item.values[activeIndex] ?? null)}
        {/each}
      </span>
    {/if}
  </div>

  {#if labels.length === 0 || !hasAnyData}
    <div class="empty-plot" data-testid="chart-empty">No valid data in this period</div>
  {:else}
    <svg
      class="plot"
      viewBox={`0 0 ${W} ${H}`}
      role="img"
      aria-label={`${title} trend graph`}
      onmouseleave={() => (activeIndex = null)}
    >
      {#each ticks as tick, idx (idx)}
        {@const ty = yFor(tick)}
        <line
          class="grid-line"
          x1={PAD_L}
          y1={ty}
          x2={W - PAD_R}
          y2={ty}
        />
        <text
          class="axis-text y-label tnum"
          x={PAD_L - 8}
          y={ty + 3.5}
          text-anchor="end"
        >{formatAxis(tick)}</text>
      {/each}

      {#if targetY !== null}
        <line
          class="target-line"
          x1={PAD_L}
          y1={targetY}
          x2={W - PAD_R}
          y2={targetY}
        />
      {/if}

      {#if mode === 'bars'}
        {#each series as item, sIdx (item.key)}
          {#each item.values as val, idx (idx)}
            {#if val !== null}
              {@const groupLeft = xCenter(idx) - barGroupWidth / 2}
              {@const x = groupLeft + sIdx * (singleBarWidth + (series.length > 1 ? 1.5 : 0))}
              {@const y = val >= 0 ? yFor(val) : baselineY}
              {@const barH = Math.max(1.5, Math.abs(yFor(val) - baselineY))}
              <rect
                class={`bar ${toneClass(item.tone)}`}
                class:off-target={sIdx === 0 && isOffTarget(val)}
                class:active={activeIndex === idx}
                x={x}
                y={y}
                width={Math.max(2, singleBarWidth)}
                height={barH}
                rx="2"
              />
            {/if}
          {/each}
        {/each}
      {:else}
        {#each series as item (item.key)}
          {#each buildSegments(item.values) as d, segIdx (segIdx)}
            <path class={`line-path ${toneClass(item.tone)}`} d={d} fill="none" />
          {/each}
          {#each item.values as val, idx (idx)}
            {#if val !== null}
              <circle
                class={`dot ${toneClass(item.tone)}`}
                class:off-target={targetDirection === 'max' && isOffTarget(val)}
                class:active={activeIndex === idx}
                cx={xCenter(idx)}
                cy={yFor(val)}
                r={activeIndex === idx ? 4.5 : 3.2}
              />
            {/if}
          {/each}
        {/each}
      {/if}

      {#each labels as fullLabel, idx (idx)}
        {#if idx % labelStep === 0 || idx === labels.length - 1}
          <text
            class="axis-text x-label"
            class:active={activeIndex === idx}
            x={xCenter(idx)}
            y={H - 7}
            text-anchor="middle"
          >{shortLabel(fullLabel, idx)}</text>
        {/if}
        <rect
          class="hit-slot"
          x={PAD_L + idx * slotWidth}
          y={PAD_T}
          width={slotWidth}
          height={PLOT_H}
          role="button"
          tabindex="0"
          aria-label={`${fullLabel}: ${series.map((s) => `${s.label} ${formatVal(s.values[idx] ?? null)}`).join(', ')}`}
          onmouseenter={() => (activeIndex = idx)}
          onfocus={() => (activeIndex = idx)}
          onblur={() => {
            if (activeIndex === idx) activeIndex = null;
          }}
        />
      {/each}
    </svg>
  {/if}

  {#if footnote}
    <p class="footnote">{footnote}</p>
  {/if}
</section>

<style>
  .chart-card {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3) var(--space-4);
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }

  .card-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .title-block h3 {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 650;
    color: var(--ink);
  }

  .sub {
    margin: 2px 0 0;
    font-size: var(--text-xs);
    color: var(--muted);
  }

  .stat-block {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    text-align: right;
  }

  .headline {
    font-size: var(--text-lg);
    font-weight: 700;
    color: var(--ink);
  }

  .delta {
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .legend-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--space-2);
    min-height: 18px;
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .legend-items {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-3);
  }

  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .swatch {
    width: 10px;
    height: 10px;
    border-radius: 2px;
    background: var(--accent);
  }

  .swatch.tone-secondary {
    background: var(--role-hygienist);
  }

  .swatch.tone-alert {
    background: var(--alert);
  }

  .swatch-target {
    width: 12px;
    height: 0;
    border-top: 2px dashed var(--warn-ink);
  }

  .hover-readout {
    color: var(--ink);
    font-weight: 600;
  }

  .empty-plot {
    display: flex;
    align-items: center;
    justify-content: center;
    height: 148px;
    border: 1px dashed var(--hairline);
    border-radius: var(--radius-card);
    color: var(--muted);
    font-size: var(--text-sm);
  }

  .plot {
    width: 100%;
    height: auto;
    display: block;
    overflow: visible;
  }

  .grid-line {
    stroke: var(--hairline);
    stroke-width: 1;
  }

  .target-line {
    stroke: var(--warn-ink);
    stroke-width: 1.5;
    stroke-dasharray: 4 3;
  }

  .axis-text {
    fill: var(--muted);
    font-size: var(--text-xs);
  }

  .axis-text.active {
    fill: var(--ink);
    font-weight: 600;
  }

  .bar {
    fill: var(--accent);
    opacity: 0.9;
  }

  .bar.tone-secondary {
    fill: var(--role-hygienist);
  }

  .bar.tone-alert {
    fill: var(--alert);
  }

  .bar.active {
    opacity: 1;
  }

  .line-path {
    stroke: var(--accent);
    stroke-width: 2.25;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .line-path.tone-secondary {
    stroke: var(--role-hygienist);
  }

  .line-path.tone-alert {
    stroke: var(--alert);
  }

  .dot {
    fill: var(--accent);
    stroke: var(--surface);
    stroke-width: 1.5;
  }

  .dot.tone-secondary {
    fill: var(--role-hygienist);
  }

  .dot.tone-alert,
  .dot.off-target {
    fill: var(--alert);
  }

  .hit-slot {
    fill: transparent;
    cursor: pointer;
    outline: none;
  }

  .footnote {
    margin: 0;
    font-size: var(--text-xs);
    color: var(--muted);
  }
</style>
