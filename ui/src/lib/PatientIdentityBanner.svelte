<script lang="ts">
  import { shortDate } from './time';

  type Props = {
    name: string;
    birthDate?: string | null;
    chartNumber?: string | null;
    compact?: boolean;
  };

  let { name, birthDate = null, chartNumber = null, compact = false }: Props = $props();

  const formattedDob = $derived(
    birthDate !== null && birthDate !== '' ? `DOB ${shortDate(birthDate)}` : null,
  );
  const formattedChart = $derived(
    chartNumber !== null && chartNumber !== '' ? `Chart #${chartNumber}` : null,
  );
  const parts = $derived([
    name,
    ...(formattedDob !== null ? [formattedDob] : []),
    ...(formattedChart !== null ? [formattedChart] : []),
  ]);
</script>

<div
  class="identity-banner"
  class:compact
  data-testid="patient-identity-banner"
  data-patient-name={name}
  data-patient-dob={birthDate ?? ''}
  data-patient-chart={chartNumber ?? ''}
  aria-label={parts.join(' · ')}
>
  <span class="name">{name}</span>
  {#if formattedDob !== null}
    <span class="sep" aria-hidden="true">·</span>
    <span class="meta dob">{formattedDob}</span>
  {/if}
  {#if formattedChart !== null}
    <span class="sep" aria-hidden="true">·</span>
    <span class="meta chart">{formattedChart}</span>
  {/if}
</div>

<style>
  .identity-banner {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--space-1);
    padding: var(--space-1) var(--space-2);
    margin: 0 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--bg);
    color: var(--ink);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  .identity-banner.compact {
    margin: var(--space-1) 0 0;
    font-size: var(--text-xs);
  }

  .name {
    font-weight: 600;
  }

  .sep {
    color: var(--muted);
  }

  .meta {
    color: var(--secondary);
  }

  .chart {
    font-family: var(--font-mono);
  }
</style>
