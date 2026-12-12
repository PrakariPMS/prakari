<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ChartHeaderPayload, ChartNotePayload, ChartVisitPayload, MedicalHistoryPayload } from '../api/types';
  import {
    ALERT_SHORT_MINIMUM,
    bannerChips,
    chipTitle,
    identityParts,
    identityResponsible,
    nameTitle,
    NO_VISIT_TODAY,
    visitChip,
    visitChipShort,
    visitText,
    whoTitleForWidth,
    type BannerChip,
  } from './banner';
  import type { ChartSummaryPayload } from '../api/types';

  type Props = {
    header: ChartHeaderPayload | null;
    history: MedicalHistoryPayload | null;
    summary: ChartSummaryPayload | null;
    notes?: ChartNotePayload[] | null;
    visit: ChartVisitPayload | null;
    visitAbsenceKnown: boolean;
    birthDate: string | null;
    today: string;
    timeZone: string;
    menuKey: string;
    menuShortcut: string;
    showMenu: boolean;
    tabs?: Snippet | null;
    dateControl?: Snippet | null;
    onback: () => void;
    onmenu: () => void;
  };

  type ChipSegment = { key: string; alerts: BannerChip[] | null; chip: BannerChip | null };

  let { header, history, summary, notes = null, visit, visitAbsenceKnown, birthDate, today, timeZone, menuKey, menuShortcut, showMenu, tabs = null, dateControl = null, onback, onmenu }: Props =
    $props();

  const COMPACT_TOOLS = '(max-width: 1439px)';

  let bar = $state<HTMLElement | null>(null);
  let compact = $state(typeof window !== 'undefined' && window.matchMedia(COMPACT_TOOLS).matches);
  let fitWidth = $state<number | null>(null);
  let appliedWidth: number | null = null;

  const resolvedBirthDate = $derived(summary?.identity?.birth_date ?? header?.birth_date ?? birthDate);
  const identityBase = $derived(
    identityParts({
      birthDate: resolvedBirthDate,
      today,
      preferredName: summary?.identity?.preferred_name ?? null,
      chartNumber: header?.chart_number ?? null,
      responsible: null,
    }),
  );
  const responsibleLine = $derived(identityResponsible(summary?.identity?.responsible_party ?? null));
  const identityLine = $derived(
    responsibleLine === null ? identityBase.join(' · ') : `${identityBase.join(' · ')} · ${responsibleLine}`,
  );
  const whoTitle = $derived(whoTitleForWidth(nameTitle(summary?.identity ?? null), responsibleLine, compact));
  const visitLong = $derived(visitChip(summary?.visit ?? null, visit, visitAbsenceKnown, timeZone, today));
  const visitShort = $derived(visitChipShort(summary?.visit ?? null, visit, timeZone, today));
  const visitShown = $derived(compact && visitLong !== null ? visitShort : visitLong);
  const visitTitle = $derived(visitText(summary?.visit ?? null, visit, timeZone, today));
  const hasVisitToday = $derived(header !== null && visitShown !== null && visitShown !== NO_VISIT_TODAY);
  const chips = $derived(bannerChips({ history, headerAlerts: header?.medical_alerts ?? [], summary, notes, today, timeZone }));

  function orderedRow(run: BannerChip[], leadWithAlerts: boolean): BannerChip[] {
    if (!leadWithAlerts) return run;
    return [...run.filter((chip) => chip.kind === 'alert'), ...run.filter((chip) => chip.kind !== 'alert')];
  }

  function segmentsOf(run: BannerChip[]): ChipSegment[] {
    const segments: ChipSegment[] = [];
    for (const chip of run) {
      const last = segments.at(-1);
      if (chip.kind === 'alert' && last?.alerts) {
        last.alerts.push(chip);
        continue;
      }
      if (chip.kind === 'alert') segments.push({ key: `alerts-${chip.key}`, alerts: [chip], chip: null });
      else segments.push({ key: chip.key, alerts: null, chip });
    }
    return segments;
  }

  $effect(() => {
    if (typeof window === 'undefined') return;
    const query = window.matchMedia(COMPACT_TOOLS);
    const apply = () => {
      compact = query.matches;
    };
    apply();
    query.addEventListener('change', apply);
    return () => query.removeEventListener('change', apply);
  });

  $effect(() => {
    const node = bar;
    if (node === null) return;
    const measure = () => {
      const width = node.clientWidth;
      if (width === appliedWidth) return;
      appliedWidth = width;
      fitWidth = width;
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  });
</script>

{#snippet pillFace(chip: BannerChip)}
  <span
    class="pill chip-pill"
    data-kind={chip.kind}
    data-testid={chip.testid}
    data-chip-key={chip.key}
    title={chipTitle(chip)}
    aria-label={chip.kind === 'alert' || chip.kind === 'alert-unknown' ? chip.text : undefined}
  >
    <span class="pill-label">{chip.text}</span>
  </span>
{/snippet}

{#snippet chipRun(run: BannerChip[], leadWithAlerts: boolean)}
  {#each segmentsOf(orderedRow(run, leadWithAlerts)) as segment (segment.key)}
    {#if segment.alerts}
      <span class="alerts" data-testid="chart-alert">
        {#each segment.alerts as chip (chip.key)}
          {@render pillFace(chip)}
        {/each}
      </span>
    {:else if segment.chip}
      {@render pillFace(segment.chip)}
    {/if}
  {/each}
{/snippet}

<header
  class="bar"
  data-testid="chart-banner"
  data-fit-width={fitWidth}
  data-alert-minimum={ALERT_SHORT_MINIMUM}
  bind:this={bar}
>
  <div class="top-row">
    <button type="button" class="key-button" data-testid="chart-back" aria-keyshortcuts="Escape" onclick={onback}>
      Back<kbd aria-hidden="true">Esc</kbd>
    </button>
    {#if header}
      <div
        class="who"
        title={whoTitle}
        data-testid="patient-identity-banner"
        data-patient-name={header.patient_name}
        data-patient-dob={resolvedBirthDate ?? ''}
        data-patient-chart={header.chart_number ?? ''}
      >
        <h1 class="name" data-testid="chart-patient">{header.patient_name}</h1>
        <p class="identity" data-testid="banner-identity" aria-label={identityLine}>
          {identityBase.join(' · ')}{#if responsibleLine}<span class="identity-responsible">{` · ${responsibleLine}`}</span>{/if}
        </p>
      </div>
    {/if}
    <div class="top-actions">
      {#if tabs}
        {@render tabs()}
      {/if}
      {#if showMenu}
        <button
          type="button"
          class="key-button"
          data-testid="chart-menu"
          aria-label="Menu"
          title={`Menu (${menuKey})`}
          aria-keyshortcuts={menuShortcut}
          onclick={onmenu}
        >
          <span class="menu-word">Menu</span><kbd aria-hidden="true">{menuKey}</kbd>
        </button>
      {/if}
    </div>
  </div>
  {#if chips.length > 0 || hasVisitToday || dateControl !== null}
    <div class="meta-row">
      <div class="chips" class:has-chips={chips.length > 0} data-testid="banner-chips">
        {@render chipRun(chips, true)}
      </div>
      {#if hasVisitToday || dateControl !== null}
        <div class="meta-tools">
          {#if hasVisitToday && visitLong !== null}
            <span
              class="visit"
              data-testid="banner-visit"
              aria-label={visitLong}
              title={visitTitle}>{visitShown}</span
            >
          {/if}
          {#if dateControl}
            {@render dateControl()}
          {/if}
        </div>
      {/if}
    </div>
  {:else}
    <div class="chips" data-testid="banner-chips"></div>
  {/if}
</header>

<style>
  .bar {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-2) var(--space-3);
    background: var(--surface);
    border-bottom: 1px solid var(--hairline);
  }

  .top-row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-height: 34px;
    min-width: 0;
  }

  .who {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    column-gap: var(--space-2);
    row-gap: 0;
  }

  .name {
    margin: 0;
    font-size: 18px;
    font-weight: 700;
    line-height: 24px;
    letter-spacing: -0.015em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 100%;
  }

  .identity {
    margin: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 100%;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  .top-actions {
    flex: none;
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .meta-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
    padding-top: var(--space-2);
    border-top: 1px solid var(--hairline);
    min-width: 0;
  }

  .chips {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .chips:not(.has-chips) {
    display: none;
  }

  .alerts {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .chip-pill {
    flex: none;
    min-width: 0;
    max-width: 100%;
    padding: 0 8px;
  }

  .chip-pill[data-kind='alert'],
  .chip-pill[data-kind='alert-unknown'] {
    overflow: hidden;
  }

  .pill-label {
    display: block;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta-tools {
    flex: none;
    margin-left: auto;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .visit {
    padding: 0 4px;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .key-button {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-base);
    font-weight: 500;
  }

  .key-button:hover {
    background: var(--hover);
  }

  .key-button kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-bottom-width: 2px;
    border-radius: 5px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 500;
  }

  @media (max-width: 1439px) {
    .identity-responsible {
      display: none;
    }
  }

  @media (any-pointer: coarse), (max-width: 899px) {
    .key-button kbd {
      display: none;
    }
  }
</style>
