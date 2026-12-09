<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ChartHeaderPayload, ChartNotePayload, ChartVisitPayload, MedicalHistoryPayload } from '../api/types';
  import {
    ALERT_SHORT_MINIMUM,
    bannerChips,
    chipTitle,
    fitAlertRow,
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
    tools: Snippet | null;
    onback: () => void;
    onmenu: () => void;
  };

  type AppliedFit = {
    keys: string[];
    forms: Array<'full' | 'short'>;
    limits: Array<number | null>;
    rowOne: number[];
    rowTwo: number[];
    width: number | null;
  };

  type ChipSegment = { key: string; alerts: BannerChip[] | null; chip: BannerChip | null };

  let { header, history, summary, notes = null, visit, visitAbsenceKnown, birthDate, today, timeZone, menuKey, menuShortcut, showMenu, tools, onback, onmenu }: Props =
    $props();

  const COMPACT_TOOLS = '(max-width: 1439px)';
  const CHIP_GAP = 4;

  let bar = $state<HTMLElement | null>(null);
  let compact = $state(typeof window !== 'undefined' && window.matchMedia(COMPACT_TOOLS).matches);
  let fit = $state<AppliedFit>({ keys: [], forms: [], limits: [], rowOne: [], rowTwo: [], width: null });
  let applied: AppliedFit = { keys: [], forms: [], limits: [], rowOne: [], rowTwo: [], width: null };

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
  const chips = $derived(bannerChips({ history, headerAlerts: header?.medical_alerts ?? [], summary, notes, today, timeZone }));
  const fitMatches = $derived(fit.keys.length === chips.length && chips.every((chip, index) => fit.keys[index] === chip.key));
  const rowOneChips = $derived(fitMatches ? fit.rowOne.map((index) => chips[index]).filter((chip): chip is BannerChip => chip !== undefined) : chips);
  const rowTwoChips = $derived(
    fitMatches ? fit.rowTwo.map((index) => chips[index]).filter((chip): chip is BannerChip => chip !== undefined) : [],
  );

  function copyFit(source: AppliedFit): AppliedFit {
    return {
      keys: [...source.keys],
      forms: [...source.forms],
      limits: [...source.limits],
      rowOne: [...source.rowOne],
      rowTwo: [...source.rowTwo],
      width: source.width,
    };
  }

  function sameFit(next: AppliedFit): boolean {
    if (next.width !== applied.width || next.keys.length !== applied.keys.length) return false;
    if (next.rowOne.length !== applied.rowOne.length || next.rowTwo.length !== applied.rowTwo.length) return false;
    for (let index = 0; index < next.keys.length; index += 1) {
      if (next.keys[index] !== applied.keys[index] || next.forms[index] !== applied.forms[index] || next.limits[index] !== applied.limits[index]) {
        return false;
      }
    }
    for (let index = 0; index < next.rowOne.length; index += 1) if (next.rowOne[index] !== applied.rowOne[index]) return false;
    for (let index = 0; index < next.rowTwo.length; index += 1) if (next.rowTwo[index] !== applied.rowTwo[index]) return false;
    return true;
  }

  function naturalWidth(pill: HTMLElement, text: string): number {
    const probe = pill.cloneNode(true);
    if (!(probe instanceof HTMLElement)) return pill.offsetWidth;
    const face = probe.querySelector('.pill-label');
    if (face) face.textContent = text;
    probe.style.width = 'auto';
    probe.style.minWidth = 'max-content';
    probe.style.maxWidth = 'none';
    probe.style.position = 'absolute';
    probe.style.visibility = 'hidden';
    probe.style.flex = 'none';
    const host = document.createElement('div');
    host.style.position = 'absolute';
    host.style.width = '0';
    host.style.height = '0';
    host.style.overflow = 'hidden';
    host.appendChild(probe);
    document.body.appendChild(host);
    try {
      return probe.offsetWidth;
    } finally {
      host.remove();
    }
  }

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

  function faceOf(chip: BannerChip): { text: string; limit: number | null } {
    const index = chips.findIndex((item) => item.key === chip.key);
    if (!fitMatches || index < 0) return { text: chip.text, limit: null };
    const limit = fit.limits[index];
    return { text: fit.forms[index] === 'short' ? chip.short : chip.text, limit: limit ?? null };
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
    const listed = chips;
    const toolsAreShort = compact;
    if (node === null) return;
    let live = true;
    const measure = () => {
      if (!live) return;
      if (toolsAreShort !== compact) return;
      const roomBox = node.querySelector<HTMLElement>('[data-testid="banner-chips"]');
      if (roomBox === null || roomBox.clientWidth === 0) return;
      const pills = new Map<string, HTMLElement>();
      for (const pill of node.querySelectorAll<HTMLElement>('.chip-pill')) {
        const key = pill.dataset.chipKey;
        if (key) pills.set(key, pill);
      }
      if (listed.length !== pills.size || listed.some((chip) => !pills.has(chip.key) || pills.get(chip.key)?.offsetWidth === 0)) return;
      const fullWidths = listed.map((chip) => naturalWidth(pills.get(chip.key) as HTMLElement, chip.text));
      const shortWidths = listed.map((chip) => naturalWidth(pills.get(chip.key) as HTMLElement, chip.short));
      const shrinkable = listed.map((chip) => chip.kind === 'alert' || chip.kind === 'alert-unknown');
      const fitted = fitAlertRow(fullWidths, shortWidths, shrinkable, CHIP_GAP, roomBox.clientWidth);
      const next = copyFit({
        keys: listed.map((chip) => chip.key),
        forms: fitted.form,
        limits: fitted.limits,
        rowOne: fitted.rowOne,
        rowTwo: fitted.rowTwo,
        width: node.clientWidth,
      });
      if (sameFit(next)) return;
      applied = next;
      fit = copyFit(next);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    const roomBox = node.querySelector('[data-testid="banner-chips"]');
    if (roomBox !== null) observer.observe(roomBox);
    const fonts = typeof document !== 'undefined' ? document.fonts : undefined;
    if (fonts?.ready) {
      void fonts.ready.then(() => {
        if (live) measure();
      });
    }
    return () => {
      live = false;
      observer.disconnect();
    };
  });
</script>

{#snippet pillFace(chip: BannerChip)}
  {@const face = faceOf(chip)}
  <span
    class="pill chip-pill"
    data-kind={chip.kind}
    data-testid={chip.testid}
    data-chip-key={chip.key}
    title={chipTitle(chip)}
    aria-label={chip.kind === 'alert' || chip.kind === 'alert-unknown' ? chip.text : undefined}
    style:width={face.limit === null ? undefined : `${face.limit}px`}
    style:min-width={face.limit === null ? undefined : `${face.limit}px`}
    style:max-width={face.limit === null ? undefined : `${face.limit}px`}
  >
    <span class="pill-label">{face.text}</span>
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
  class:stacked={rowTwoChips.length > 0}
  data-testid="chart-banner"
  data-fit-width={fit.width}
  data-alert-minimum={ALERT_SHORT_MINIMUM}
  bind:this={bar}
>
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
  <div class="chips" data-testid="banner-chips">
    {@render chipRun(rowOneChips, true)}
  </div>
  <div class="tools">
    {#if tools}
      {@render tools()}
    {/if}
    {#if header && visitShown !== null}
      <span
        class="visit"
        class:none={visitShown === NO_VISIT_TODAY}
        data-testid="banner-visit"
        aria-label={visitLong}
        title={visitTitle}>{visitShown}</span
      >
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
  {#if rowTwoChips.length > 0}
    <div class="chips overflow" data-testid="banner-overflow">
      {@render chipRun(rowTwoChips, false)}
    </div>
  {/if}
</header>

<style>
  .bar {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    row-gap: var(--space-2);
    align-items: center;
    gap: var(--space-2);
    min-height: 52px;
    padding: var(--space-2) var(--space-3);
    background: var(--surface);
    border-bottom: 1px solid var(--hairline);
  }

  .who {
    flex: none;
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
  }

  .name {
    margin: 0;
    font-size: 18px;
    font-weight: 700;
    line-height: 24px;
    letter-spacing: -0.015em;
    white-space: nowrap;
  }

  .identity {
    margin: 0;
    white-space: nowrap;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  .chips,
  .alerts {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .alerts {
    flex: none;
    flex-wrap: nowrap;
    min-width: max-content;
  }

  .chip-pill {
    flex: none;
    min-width: max-content;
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

  .chips {
    flex: 1 1 0;
    flex-wrap: nowrap;
  }

  .overflow {
    flex: 1 0 100%;
    flex-wrap: wrap;
    min-width: 0;
  }

  .tools {
    flex: none;
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .visit {
    padding: 0 4px;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .visit.none {
    color: var(--muted);
    font-weight: 500;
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
    .menu-word,
    .identity-responsible {
      display: none;
    }
  }
</style>
