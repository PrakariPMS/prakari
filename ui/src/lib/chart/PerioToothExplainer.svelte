<script lang="ts">
  import type { PerioThresholds } from './perioGrid';
  import type { ToothPatientDetail } from './perioPatient';

  type Props = {
    detail: ToothPatientDetail;
    thresholds: PerioThresholds;
    onclose: () => void;
  };

  let { detail, thresholds, onclose }: Props = $props();

  const GAUGE_MAX_MM = 10;
  const healthyEdgePct = $derived(Math.min(100, ((thresholds.warnMm - 1) / GAUGE_MAX_MM) * 100));
  const depthPct = $derived(
    detail.worstDepthMm === null ? 0 : Math.min(100, (detail.worstDepthMm / GAUGE_MAX_MM) * 100),
  );

  function fmtDepth(item: { depthMm: number | null; underThreshold: boolean }): string {
    if (item.depthMm !== null) return `${item.depthMm} mm`;
    if (item.underThreshold) return `1–${Math.max(1, thresholds.warnMm - 1)} mm`;
    return '—';
  }
</script>

<section
  class="tooth-explainer"
  data-testid="perio-tooth-explainer"
  data-tooth={String(detail.tooth)}
  aria-label={`Explanation for ${detail.friendlyName}`}
>
  <div class="explainer-head">
    <div class="title-block">
      <h3 class="tooth-name" data-testid="perio-explainer-title">{detail.friendlyName}</h3>
      <span class={`status-pill band-${detail.band}`} data-testid="perio-explainer-status">
        {detail.statusHeadline}
      </span>
    </div>
    <button
      type="button"
      class="close-btn"
      data-testid="perio-explainer-close"
      onclick={onclose}
    >
      Close
    </button>
  </div>

  {#if !detail.missing && detail.worstDepthMm !== null}
    <div class="gauge-block" data-testid="perio-explainer-gauge">
      <div class="gauge-labels">
        <span>Deepest pocket: <strong>{detail.worstDepthMm} mm</strong> ({detail.worstSide === 'tongue' ? 'tongue side' : 'cheek side'})</span>
        <span class="gauge-ref">Healthy goal: 1–{Math.max(1, thresholds.warnMm - 1)} mm</span>
      </div>
      <div class="gauge-track" role="img" aria-label={`Deepest pocket ${detail.worstDepthMm} mm out of ${GAUGE_MAX_MM} mm scale`}>
        <div class={`gauge-fill band-${detail.band}`} style:width={`${depthPct}%`}></div>
        <div class="gauge-healthy-mark" style:left={`${healthyEdgePct}%`} title={`Healthy up to ${Math.max(1, thresholds.warnMm - 1)} mm`}></div>
      </div>
    </div>
  {/if}

  <ul class="findings-list" data-testid="perio-explainer-findings">
    {#each detail.findings as line, index (index)}
      <li>{line}</li>
    {/each}
  </ul>

  {#if !detail.missing}
    <div class="sides-grid">
      <div class="side-box">
        <span class="side-title">Cheek side (outside)</span>
        <div class="side-values">
          {#each detail.cheekDepths as item (item.site)}
            <span class="site-chip" class:bleeding={item.bleeding}>
              {fmtDepth(item)}{#if item.bleeding} · bled{/if}
            </span>
          {/each}
        </div>
      </div>
      <div class="side-box">
        <span class="side-title">Tongue side (inside)</span>
        <div class="side-values">
          {#each detail.tongueDepths as item (item.site)}
            <span class="site-chip" class:bleeding={item.bleeding}>
              {fmtDepth(item)}{#if item.bleeding} · bled{/if}
            </span>
          {/each}
        </div>
      </div>
    </div>
  {/if}
</section>

<style>
  .tooth-explainer {
    background: var(--surface);
    border: 1px solid var(--accent-line);
    border-radius: var(--radius-panel);
    padding: var(--space-3) var(--space-4);
    color: var(--ink);
    font-family: var(--font-ui);
    font-size: var(--text-base);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    box-shadow: var(--shadow);
  }

  .explainer-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .title-block {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .tooth-name {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 700;
    color: var(--ink);
  }

  .status-pill {
    display: inline-flex;
    align-items: center;
    padding: 2px var(--space-2);
    border-radius: var(--chip-radius);
    font-size: var(--text-sm);
    font-weight: 600;
    background: var(--chip-bg);
    border: 1px solid var(--chip-border);
    color: var(--secondary);
  }

  .status-pill.band-warn {
    background: var(--warn-fill);
    border-color: var(--chip-warn-border);
    color: var(--warn-ink);
  }

  .status-pill.band-alert {
    background: var(--alert-bg);
    border-color: var(--alert-border);
    color: var(--alert);
  }

  .close-btn {
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--surface);
    color: var(--ink);
    font-family: var(--font-ui);
    font-size: var(--text-sm);
    padding: var(--space-1) var(--space-2);
    cursor: pointer;
  }

  .close-btn:hover {
    background: var(--hover);
  }

  .gauge-block {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  .gauge-labels {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: var(--space-2);
    font-size: var(--text-sm);
    color: var(--secondary);
    font-variant-numeric: tabular-nums;
  }

  .gauge-labels strong {
    color: var(--ink);
  }

  .gauge-ref {
    color: var(--muted);
  }

  .gauge-track {
    position: relative;
    height: 10px;
    border-radius: var(--chip-radius);
    background: var(--ground);
    border: 1px solid var(--hairline);
    overflow: hidden;
  }

  .gauge-fill {
    height: 100%;
    background: var(--secondary);
  }

  .gauge-fill.band-warn {
    background: var(--warn-ink);
  }

  .gauge-fill.band-alert {
    background: var(--alert);
  }

  .gauge-healthy-mark {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--ink);
  }

  .findings-list {
    margin: 0;
    padding-left: var(--space-4);
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    color: var(--ink);
    font-size: var(--text-base);
    line-height: 1.4;
  }

  .sides-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--space-3);
    padding-top: var(--space-1);
    border-top: 1px solid var(--hairline);
  }

  .side-box {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  .side-title {
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .side-values {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
  }

  .site-chip {
    padding: 2px var(--space-2);
    border-radius: var(--chip-radius);
    background: var(--chip-bg);
    border: 1px solid var(--chip-border);
    font-size: var(--text-xs);
    color: var(--ink);
    font-variant-numeric: tabular-nums;
  }

  .site-chip.bleeding {
    background: var(--alert-bg);
    border-color: var(--alert-border);
    color: var(--alert);
    font-weight: 600;
  }
</style>
