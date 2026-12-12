<script lang="ts">
  import { untrack } from 'svelte';
  import type { PerioComparisonPayload, PerioSiteReadingPayload, PerioToothReadingPayload } from '../api/types';
  import { toothArt, type ToothArt } from './geometry';
  import {
    cellConditions,
    changeDirection,
    compareCellLabel,
    compareDates,
    compareLegend,
    compareStatus,
    comparedSite,
    comparedSites,
    countsLine,
    directionSymbol,
    directionWord,
    previousFigure,
    signedChange,
    toothChange,
    toothChangeLabel,
  } from './perioCompare';
  import {
    DEFAULT_PERIO_THRESHOLDS,
    PERIO_CAL_FORMULA,
    PERIO_LEGEND_LEFT,
    PERIO_LEGEND_RIGHT,
    PERIO_OVERLAY_SIDES,
    PERIO_SECONDARY_LEGEND,
    PERIO_ZOOMS,
    anatomicalToothOverlay,
    carriedLegend,
    PENDING_NOTE,
    depthBand,
    UNDER_THRESHOLD_MARK,
    firstPerioFocus,
    indexPerioReadings,
    movePerioFocus,
    overlayCellsForTooth,
    perioCalFigure,
    pendingCell,
    perioCell,
    perioCellLabel,
    perioOverlayLegend,
    perioRecessionLabel,
    perioColumnRows,
    perioFocusGridForLayout,
    perioLayoutForZoom,
    perioSilhouetteFrames,
    perioThresholdLegend,
    signedMm,
    siteOrder,
    surfaceObservationRows,
    toothGmY,
    type PerioArchName,
    type PendingSite,
    type PerioCell,
    type PerioBand,
    type PerioFocusPlace,
    type PerioOverlaySide,
    type PerioSiteName,
    type PerioThresholds,
    type PerioZoom,
  } from './perioGrid';
  import {
    PROBE_SCRIPTS,
    STANDARD_PASSES,
    focusProbe,
    formatPassLabel,
    jumpTarget,
    nextSite,
    probeCueText,
    probeDepth,
    probeKey,
    probeStatus,
    resumeSite,
    skippedTeeth,
    toggleProbeStep,
    upcomingSite,
    type ProbeCondition,
    type ProbePass,
    type ProbePost,
    type ProbeScript,
    type ProbeScriptId,
    type ProbeSite,
    type ProbeState,
  } from './probePath';
  import { shortDate } from '../time';
  import PerioPad from './PerioPad.svelte';
  import PerioPatientSummary from './PerioPatientSummary.svelte';
  import PerioToothExplainer from './PerioToothExplainer.svelte';
  import {
    focusAreas,
    gumHealthSummary,
    patientProgressSummary,
    plainStageSummary,
    toothPatientDetail,
    type PatientFocusArea,
  } from './perioPatient';

  export type SiteHistoryRow = {
    examId: string;
    examOn: string;
    depthMm: number | null;
    underThreshold: boolean;
    recessionMm: number | null;
    calMm: number | null;
    bleeding: boolean;
    plaque: boolean;
    calculus: boolean;
  };

  type Props = {
    absentTeeth: readonly number[];
    readings: PerioSiteReadingPayload[];
    carriedFrom?: string | null;
    comparison?: PerioComparisonPayload | null;
    compareBleeding?: { previousPctTenths: number | null; currentPctTenths: number | null };
    mobilityRows?: PerioToothReadingPayload[];
    readonly?: boolean;
    selected?: readonly string[];
    implantTeeth?: readonly number[];
    skipImplants?: boolean;
    alternateRecession?: boolean;
    probeScript?: ProbeScript;
    zoom?: PerioZoom;
    overlay?: boolean;
    overlaySide?: PerioOverlaySide;
    patientView?: boolean;
    stage?: number | null;
    grade?: string | null;
    thresholds?: PerioThresholds;
    canEditThresholds?: boolean;
    thresholdError?: string;
    siteHistory?: readonly SiteHistoryRow[];
    siteHistoryLoading?: boolean;
    reversed?: boolean;
    probeBlock?: string;
    printNotes?: readonly string[];
    pending?: ReadonlyMap<string, PendingSite>;
    examKey?: string;
    onprobe?: (post: ProbePost) => void;
    onprobecondition?: (condition: ProbeCondition) => void;
    onprobestatus?: (text: string) => void;
    onprobeleave?: () => void;
    onscriptchange?: (script: ProbeScript) => void;
    onthresholdchange?: (thresholds: PerioThresholds) => void;
    oninspectsite?: (site: ProbeSite | null) => void;
    onselect?: (tooth: number, site: PerioSiteName) => void;
    oncontext?: (tooth: number, site: PerioSiteName, event: MouseEvent) => void;
    onprintpatient?: () => void;
  };

  let {
    absentTeeth,
    readings,
    carriedFrom = null,
    comparison = null,
    compareBleeding,
    mobilityRows = [],
    readonly = false,
    selected = [],
    implantTeeth = [],
    skipImplants = false,
    alternateRecession = false,
    probeScript = { id: 'standard' },
    zoom = $bindable<PerioZoom>('full'),
    overlay = $bindable(false),
    overlaySide = $bindable<PerioOverlaySide>('buccal'),
    patientView = $bindable(false),
    stage = null,
    grade = null,
    thresholds = DEFAULT_PERIO_THRESHOLDS,
    canEditThresholds = false,
    thresholdError = '',
    siteHistory = [],
    siteHistoryLoading = false,
    reversed = $bindable(false),
    probeBlock = '',
    printNotes = [],
    pending = new Map(),
    examKey = '',
    onprobe,
    onprobecondition,
    onprobestatus,
    onprobeleave,
    onscriptchange,
    onthresholdchange,
    oninspectsite,
    onselect,
    oncontext,
    onprintpatient,
  }: Props = $props();

  const frames = perioSilhouetteFrames();
  const missing = $derived(new Set(absentTeeth));
  const readingsByKey = $derived(indexPerioReadings(readings));
  const selectedSet = $derived(new Set(selected));
  const mobilityByTooth = $derived(new Map(mobilityRows.map((row) => [row.tooth, row.mobility])));
  const comparisonToothByNum = $derived(
    comparison === null ? null : new Map(comparison.teeth.map((row) => [row.tooth, row])),
  );
  const layout = $derived(perioLayoutForZoom(zoom));
  const focusGrid = $derived(perioFocusGridForLayout(layout, missing));
  const focusSpotByKey = $derived.by(() => {
    const spots = new Map<string, PerioFocusPlace>();
    for (let row = 0; row < focusGrid.length; row += 1) {
      const cells = focusGrid[row] ?? [];
      for (let column = 0; column < cells.length; column += 1) {
        const cell = cells[column];
        if (cell) spots.set(`${cell.tooth}:${cell.site}`, { row, column });
      }
    }
    return spots;
  });
  let chosen = $state<PerioFocusPlace | null>(null);

  const active = $derived.by(() => {
    if (chosen && focusGrid[chosen.row]?.[chosen.column]) return chosen;
    return firstPerioFocus(focusGrid);
  });

  const compareOn = $derived(comparison === null ? null : compareDates(comparison));
  const compared = $derived(comparison === null ? null : comparedSites(comparison));
  const surfaceObservations = $derived(surfaceObservationRows(mobilityRows));

  let probe = $state<ProbeState | null>(null);
  let probing = $state(false);
  let keyBlocked = $state(false);
  let customEditorOpen = $state(false);
  let thresholdEditorOpen = $state(false);
  let siteHistoryOpen = $state(false);
  let explainedTooth = $state<number | null>(null);
  let activeRegionId = $state<string | null>(null);
  let savedOverlay = false;
  let savedOverlaySide: PerioOverlaySide = 'buccal';

  const patientSummary = $derived(
    patientView ? gumHealthSummary(readings, absentTeeth, thresholds) : null,
  );
  const patientFocusAreas = $derived(
    patientView ? focusAreas(readings, absentTeeth, thresholds) : [],
  );
  const patientStageSummary = $derived(
    patientView ? plainStageSummary(stage, grade) : null,
  );
  const patientProgress = $derived(
    patientView && comparison !== null && compareOn !== null
      ? patientProgressSummary(comparison, shortDate(compareOn.previous), shortDate(compareOn.shown), compareBleeding)
      : null,
  );
  const activeFocusTeeth = $derived.by(() => {
    if (!patientView || activeRegionId === null) return new Set<number>();
    const found = patientFocusAreas.find((area) => area.id === activeRegionId);
    return new Set(found?.teeth ?? []);
  });
  const explainedDetail = $derived(
    patientView && explainedTooth !== null
      ? toothPatientDetail(explainedTooth, readings, absentTeeth, mobilityRows, thresholds)
      : null,
  );

  function togglePatientView() {
    if (!patientView) {
      savedOverlay = overlay;
      savedOverlaySide = overlaySide;
      patientView = true;
      overlay = true;
      overlaySide = 'deepest';
      siteHistoryOpen = false;
      thresholdEditorOpen = false;
      probing = false;
      return;
    }
    patientView = false;
    explainedTooth = null;
    activeRegionId = null;
    overlay = savedOverlay;
    overlaySide = savedOverlaySide;
  }

  function pickFocusRegion(area: PatientFocusArea) {
    activeRegionId = area.id;
    explainedTooth = area.primaryTooth;
  }

  function inspectToothForPatient(tooth: number) {
    if (!patientView || missing.has(tooth)) return;
    explainedTooth = explainedTooth === tooth ? null : tooth;
    const region = patientFocusAreas.find((area) => area.teeth.includes(tooth));
    activeRegionId = explainedTooth === null ? null : (region?.id ?? null);
  }

  function archBandLabel(arch: PerioArchName, bandName: PerioBand): string {
    const archWord = arch === 'upper' ? 'Upper' : 'Lower';
    if (!patientView) return `${archWord} ${bandName}`;
    return bandName === 'buccal' ? `${archWord} · Cheek side` : `${archWord} · Tongue side`;
  }
  let draftWarnMm = $state(DEFAULT_PERIO_THRESHOLDS.warnMm);
  let draftAlertMm = $state(DEFAULT_PERIO_THRESHOLDS.alertMm);
  const PERIO_NATURAL_WIDTH = 938;
  let gridScrollEl = $state<HTMLDivElement | null>(null);
  let gridInnerEl = $state<HTMLDivElement | null>(null);
  let gridScrollWidth = $state(0);
  let gridNaturalHeight = $state(0);
  let coarsePointer = $state(
    typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia('(any-pointer: coarse)').matches
      : false,
  );
  let padOpen = $state(
    typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia('(pointer: coarse)').matches
      : false,
  );
  const gridScale = $derived(
    coarsePointer && zoom === 'full' && gridScrollWidth > 0 && gridScrollWidth < PERIO_NATURAL_WIDTH
      ? gridScrollWidth / PERIO_NATURAL_WIDTH
      : 1,
  );

  $effect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(any-pointer: coarse)');
    coarsePointer = mq.matches;
    const onChange = (event: MediaQueryListEvent) => {
      coarsePointer = event.matches;
    };
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  });

  $effect(() => {
    const outer = gridScrollEl;
    const inner = gridInnerEl;
    if (!outer || !inner || typeof ResizeObserver === 'undefined') return;
    const measure = () => {
      const nextW = Math.floor(outer.clientWidth);
      const prevW = untrack(() => gridScrollWidth);
      if (Math.abs(nextW - prevW) >= 2) gridScrollWidth = nextW;
      const nextH = inner.offsetHeight;
      const prevH = untrack(() => gridNaturalHeight);
      if (nextH !== prevH) gridNaturalHeight = nextH;
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(outer);
    observer.observe(inner);
    return () => observer.disconnect();
  });
  const skipped = $derived(skippedTeeth(absentTeeth, implantTeeth, skipImplants));

  const activeSite = $derived.by((): ProbeSite | null => {
    if (probe !== null) return probe.target;
    if (active === null) return null;
    const cell = focusGrid[active.row]?.[active.column];
    return cell ? { tooth: cell.tooth, site: cell.site } : null;
  });

  const upcoming = $derived.by((): ProbeSite | null => {
    if (readonly || probeBlock !== '') return null;
    if (probe !== null) return upcomingSite(probe, skipped, reversed, probeScript);
    if (activeSite === null) return null;
    return nextSite(activeSite, skipped, reversed, probeScript);
  });

  const probeCue = $derived(
    probeCueText(activeSite, upcoming, reversed, probe?.ended === true),
  );

  const resumeTarget = $derived.by((): ProbeSite | null => {
    if (readonly) return null;
    return resumeSite(probe, readings, skipped, probeScript);
  });

  const customPasses = $derived<readonly ProbePass[]>(
    probeScript.customPasses && probeScript.customPasses.length > 0
      ? probeScript.customPasses
      : STANDARD_PASSES,
  );

  function selectScript(id: ProbeScriptId) {
    if (id === 'custom') {
      customEditorOpen = true;
      onscriptchange?.({ id: 'custom', customPasses: customPasses.map((pass) => ({ ...pass })) });
      return;
    }
    customEditorOpen = false;
    onscriptchange?.({ id });
  }

  function updateCustomPasses(nextPasses: ProbePass[]) {
    onscriptchange?.({ id: 'custom', customPasses: nextPasses });
  }

  function flipCustomPass(index: number) {
    const next = customPasses.map((pass, i) =>
      i === index ? { ...pass, first: pass.last, last: pass.first } : { ...pass },
    );
    updateCustomPasses(next);
  }

  function moveCustomPass(index: number, delta: -1 | 1) {
    const target = index + delta;
    if (target < 0 || target >= customPasses.length) return;
    const next = customPasses.map((pass) => ({ ...pass }));
    const [item] = next.splice(index, 1);
    next.splice(target, 0, item);
    updateCustomPasses(next);
  }

  function openThresholdEditor() {
    draftWarnMm = thresholds.warnMm;
    draftAlertMm = thresholds.alertMm;
    thresholdEditorOpen = !thresholdEditorOpen;
  }

  function submitThresholds(event: SubmitEvent) {
    event.preventDefault();
    onthresholdchange?.({ warnMm: Number(draftWarnMm), alertMm: Number(draftAlertMm) });
  }

  export function resumeProbe(): boolean {
    const target = resumeTarget;
    if (target === null) return false;
    return focusCell(target.tooth, target.site);
  }

  let seenExamKey = '';

  $effect(() => {
    const key = examKey;
    if (seenExamKey !== '' && key !== seenExamKey) {
      probe = null;
      explainedTooth = null;
      activeRegionId = null;
    }
    seenExamKey = key;
  });

  function statusText(): string {
    if (!probing || probe === null) return '';
    if (comparison !== null && compareOn !== null && compared !== null && !keyBlocked) {
      const place = comparedSite(compared, probe.target.tooth, probe.target.site);
      if (place !== null) return compareStatus(place, compareOn);
    }
    return probeStatus(probe, reversed, probeBlock);
  }

  $effect(() => {
    onprobestatus?.(statusText());
  });

  $effect(() => {
    if (siteHistoryOpen) {
      oninspectsite?.(activeSite);
    } else {
      oninspectsite?.(null);
    }
  });

  function focusCell(tooth: number, site: PerioSiteName): boolean {
    const spot = focusSpot(tooth, site);
    if (!spot) return false;
    chosen = spot;
    document
      .querySelector<HTMLButtonElement>(`[data-perio-cell="${spot.row}:${spot.column}"]`)
      ?.focus({ preventScroll: true });
    return true;
  }

  export function probeAt(tooth: number, site: PerioSiteName): boolean {
    const target = jumpTarget(tooth, site, new Set(absentTeeth));
    return target !== null && focusCell(target.tooth, target.site);
  }

  function onProbeFocus(tooth: number, site: PerioSiteName) {
    probe = focusProbe(probe, { tooth, site });
    probing = true;
    keyBlocked = false;
  }

  function onGridFocusOut(event: FocusEvent) {
    const next = event.relatedTarget;
    if (
      next instanceof Element &&
      (next.closest('[data-perio-cell]') !== null || next.closest('[data-testid="perio-pad"]') !== null)
    ) {
      return;
    }
    probing = false;
  }

  function ensureProbe(): ProbeState | null {
    if (probe !== null) return probe;
    if (activeSite === null) return null;
    probe = focusProbe(null, activeSite);
    probing = true;
    return probe;
  }

  function handlePadKey(key: string) {
    const state = ensureProbe();
    if (state === null) return;
    const outcome = probeKey(state, key, {
      skipped,
      alternate: alternateRecession,
      reversed,
      script: probeScript,
    });
    if (!outcome.handled) return;
    if (probeBlock !== '' && !outcome.leave) {
      keyBlocked = true;
      return;
    }
    probe = outcome.state;
    reversed = outcome.reversed;
    probing = true;
    if (outcome.leave) {
      onprobeleave?.();
      return;
    }
    if (outcome.post) onprobe?.(outcome.post);
    const spot = focusSpot(outcome.state.target.tooth, outcome.state.target.site);
    if (spot) chosen = spot;
  }

  function handlePadDepth(mm: number) {
    const state = ensureProbe();
    if (state === null || probeBlock !== '') return;
    const outcome = probeDepth(state, mm, {
      skipped,
      alternate: alternateRecession,
      reversed,
      script: probeScript,
    });
    probe = outcome.state;
    reversed = outcome.reversed;
    probing = true;
    if (outcome.post) onprobe?.(outcome.post);
    const spot = focusSpot(outcome.state.target.tooth, outcome.state.target.site);
    if (spot) chosen = spot;
  }

  function handlePadToggleStep() {
    const state = ensureProbe();
    if (state === null || probeBlock !== '') return;
    probe = toggleProbeStep(state);
    probing = true;
  }

  function handlePadCondition(condition: ProbeCondition) {
    if (probeBlock !== '') {
      keyBlocked = true;
      return;
    }
    if (selected.length > 0) {
      onprobecondition?.(condition);
      return;
    }
    const state = ensureProbe();
    if (state === null) return;
    if (state.last !== null) {
      const key =
        condition === 'bleeding'
          ? 'b'
          : condition === 'suppuration'
            ? 's'
            : condition === 'plaque'
              ? 'q'
              : condition === 'calculus'
                ? 'c'
                : 'm';
      handlePadKey(key);
      return;
    }
    onprobe?.({ part: condition, tooth: state.target.tooth, site: state.target.site });
  }

  function handlePadFocusSite(tooth: number, site: PerioSiteName) {
    probe = focusProbe(probe, { tooth, site });
    probing = true;
    const spot = focusSpot(tooth, site);
    if (spot) chosen = spot;
  }

  function ownsKey(event: KeyboardEvent): boolean {
    if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return false;
    const claimsSelection = event.key === 'Escape' || event.key === 'Backspace';
    return !(claimsSelection && selected.length > 0);
  }

  function onProbeKey(event: KeyboardEvent) {
    if (probe === null || !ownsKey(event)) return;
    if ((event.key === 'b' || event.key === 's' || event.key === 'm' || event.key === 'q' || event.key === 'c') && selected.length > 0) {
      event.preventDefault();
      if (probeBlock === '') {
        onprobecondition?.(
          event.key === 'b'
            ? 'bleeding'
            : event.key === 's'
              ? 'suppuration'
              : event.key === 'q'
                ? 'plaque'
                : event.key === 'c'
                  ? 'calculus'
                  : 'mucogingival_defect',
        );
      }
      return;
    }
    const outcome = probeKey(probe, event.key, {
      skipped,
      alternate: alternateRecession,
      reversed,
      script: probeScript,
    });
    if (!outcome.handled) return;
    event.preventDefault();
    if (probeBlock !== '' && !outcome.leave) {
      keyBlocked = true;
      return;
    }
    probe = outcome.state;
    reversed = outcome.reversed;
    if (outcome.leave) {
      onprobeleave?.();
      return;
    }
    if (outcome.post) onprobe?.(outcome.post);
    focusCell(outcome.state.target.tooth, outcome.state.target.site);
  }

  function onProbeKeyUp(event: KeyboardEvent) {
    if (event.key === ' ' && probe !== null && ownsKey(event)) event.preventDefault();
  }

  export function focusActive() {
    if (!active) return;
    document
      .querySelector<HTMLButtonElement>(`[data-perio-cell="${active.row}:${active.column}"]`)
      ?.focus({ preventScroll: true });
  }

  function drawn(tooth: number): { art: ToothArt; viewBox: string } | null {
    const art = toothArt(String(tooth), null);
    if (!art) return null;
    const frame = tooth <= 16 ? frames.upper : frames.lower;
    return { art, viewBox: frame.viewBox };
  }

  function labelOf(cell: PerioCell, from: string | null): string {
    const place = compared === null ? null : comparedSite(compared, cell.tooth, cell.site);
    if (place === null || compareOn === null || cell.missing) return perioCellLabel(cell, from);
    const label = compareCellLabel(place, compareOn, cellConditions(cell));
    return cell.pending ? `${label}, ${PENDING_NOTE}` : label;
  }

  function focusSpot(tooth: number, site: PerioSiteName): PerioFocusPlace | null {
    return focusSpotByKey.get(`${tooth}:${site}`) ?? null;
  }

  function cellOf(tooth: number, site: PerioSiteName): PerioCell {
    return pendingCell(perioCell(tooth, site, missing, readingsByKey), pending.get(`${tooth}:${site}`));
  }

  function tabIndexOf(spot: PerioFocusPlace | null, cellMissing: boolean): number {
    if (cellMissing || !spot || !active) return -1;
    return active.row === spot.row && active.column === spot.column ? 0 : -1;
  }

  function onArrow(event: KeyboardEvent, spot: PerioFocusPlace) {
    const key = event.key;
    if (key !== 'ArrowLeft' && key !== 'ArrowRight' && key !== 'ArrowUp' && key !== 'ArrowDown') return;
    const next = movePerioFocus(focusGrid, spot, key);
    if (next.row === spot.row && next.column === spot.column) return;
    event.preventDefault();
    chosen = next;
    document
      .querySelector<HTMLButtonElement>(`[data-perio-cell="${next.row}:${next.column}"]`)
      ?.focus({ preventScroll: true });
  }
  function overlayCellsOf(tooth: number, side: PerioOverlaySide): PerioCell[] {
    const buccal = siteOrder(tooth, 'buccal').map((site) => cellOf(tooth, site));
    const lingual = siteOrder(tooth, 'lingual').map((site) => cellOf(tooth, site));
    return overlayCellsForTooth(side, buccal, lingual);
  }
</script>

{#snippet band(tooth: number, name: PerioBand)}
  {@const bandCells = siteOrder(tooth, name).map((site) => cellOf(tooth, site))}
  <div class="trio" data-band={name}>
    {#each bandCells as cell (cell.site)}
      {@const site = cell.site}
      {@const key = `${tooth}:${site}`}
      {@const isPicked = selectedSet.has(key)}
      {@const spot = focusSpot(tooth, site)}
      {@const isCurrent = probing && probe !== null && probe.target.tooth === tooth && probe.target.site === site}
      {@const isNext = upcoming !== null && upcoming.tooth === tooth && upcoming.site === site}
      <button
        type="button"
        class="cell band-{depthBand(cell.depthMm, thresholds)}"
        class:missing={cell.missing}
        class:picked={isPicked}
        class:probe-current={isCurrent}
        class:probe-next={isNext}
        aria-pressed={isPicked}
        disabled={cell.missing}
        tabindex={tabIndexOf(spot, cell.missing)}
        data-perio-cell={spot ? `${spot.row}:${spot.column}` : undefined}
        data-testid={`perio-site-${tooth}-${site}`}
        data-depth-band={depthBand(cell.depthMm, thresholds)}
        data-probe-current={isCurrent ? 'true' : undefined}
        data-probe-next={isNext ? 'true' : undefined}
        data-depth={cell.depthMm === null ? '' : String(cell.depthMm)}
        data-under={cell.underThreshold ? 'true' : 'false'}
        data-bleeding={cell.bleeding ? 'true' : 'false'}
        data-suppuration={cell.suppuration ? 'true' : 'false'}
        data-missing={cell.missing ? 'true' : 'false'}
        data-furcation={cell.furcation === null ? '' : String(cell.furcation)}
        data-mgj={cell.mgjMm === null ? '' : String(cell.mgjMm)}
        data-mgd={cell.mucogingivalDefect ? 'true' : 'false'}
        data-plaque={cell.plaque ? 'true' : 'false'}
        data-calculus={cell.calculus ? 'true' : 'false'}
        data-carried={cell.carried ? 'true' : 'false'}
        data-pending={cell.pending ? 'true' : undefined}
        aria-label={labelOf(cell, carriedFrom)}
        onclick={(event) => {
          if (patientView) {
            inspectToothForPatient(tooth);
            return;
          }
          event.currentTarget.focus({ preventScroll: true });
          onselect?.(tooth, site);
        }}
        oncontextmenu={(event) => {
          if (patientView) return;
          event.preventDefault();
          oncontext?.(tooth, site, event);
        }}
        onfocus={() => {
          if (patientView) return;
          if (spot) chosen = spot;
          onProbeFocus(tooth, site);
        }}
        onkeydown={(event) => {
          if (patientView) return;
          if (spot) onArrow(event, spot);
          onProbeKey(event);
        }}
        onkeyup={onProbeKeyUp}
      >
        {#if !patientView}
          <span class="site">{site}</span>
        {/if}
        {#if cell.mucogingivalDefect || cell.mgjMm !== null}
          <span class="mgd" data-testid={`perio-mgd-${tooth}-${site}`} aria-hidden="true">{cell.mucogingivalDefect ? 'M' : ''}{cell.mgjMm !== null ? cell.mgjMm : ''}</span>
        {/if}
        <span class="depth" class:carried={cell.depthCarried}>{cell.depthMm !== null ? cell.depthMm : cell.underThreshold ? UNDER_THRESHOLD_MARK : '\u00a0'}</span>
        {#if cell.bleeding}
          <span class="bleed" class:carried={cell.bleedingCarried} data-testid={`perio-bleed-${tooth}-${site}`} aria-label="Bleeding"></span>
        {/if}
        {#if cell.suppuration}
          <span class="pus" data-testid={`perio-pus-${tooth}-${site}`} aria-label="Suppuration"></span>
        {/if}
        {#if cell.plaque}
          <span class="plaque-mark" data-testid={`perio-plaque-${tooth}-${site}`} aria-label="Plaque"></span>
        {/if}
        {#if cell.calculus}
          <span class="calc-mark" data-testid={`perio-calculus-${tooth}-${site}`} aria-label="Calculus"></span>
        {/if}
        {#if cell.furcation !== null}
          <span class="furc" data-testid={`perio-furc-${tooth}-${site}`} aria-label={`Furcation ${cell.furcation}`}>{cell.furcation}</span>
        {/if}
      </button>
    {/each}
  </div>
  {#if !patientView}
  {#if compareOn !== null && compared !== null}
    {#each ['prev', 'change'] as row (row)}
      <div class="secondary" data-row={row} aria-hidden="true">
        {#each siteOrder(tooth, name) as site (site)}
          {@const place = missing.has(tooth) ? null : comparedSite(compared, tooth, site)}
          {@const figure = place === null ? null : previousFigure(place)}
          {@const direction = row === 'change' ? changeDirection(place?.change_mm ?? null) : null}
          {#if row === 'change'}
            <span class="change-slot" data-change-direction={direction ?? undefined} title={directionWord(direction)}>
              {#if direction !== null}
                <span class="dir-mark" data-testid={`perio-dir-${tooth}-${site}`}>{directionSymbol(direction)}</span>
              {/if}
              <span
                class="figure"
                data-change-direction={direction ?? undefined}
                data-testid={`perio-change-${tooth}-${site}`}
              >{signedChange(place?.change_mm ?? null)}</span>
            </span>
          {:else}
            <span
              class="figure"
              class:carried={figure?.carried === true}
              data-state={place?.previous_depth_state ?? ''}
              data-carried={figure?.carried === true ? 'true' : 'false'}
              data-testid={`perio-prev-${tooth}-${site}`}
            >{figure?.text ?? ''}</span>
          {/if}
        {/each}
      </div>
    {/each}
  {:else}
    {#each ['rec', 'cal'] as row (row)}
      <div class="secondary" data-row={row}>
        {#each bandCells as cell (cell.site)}
          {@const site = cell.site}
          {@const cal = perioCalFigure(cell)}
          {@const calSeverity = row === 'cal' && !cell.calInconsistent ? depthBand(cell.calMm, thresholds) : 'empty'}
          <span
            class="figure"
            class:inconsistent={row === 'cal' && cell.calInconsistent}
            class:cal-warn={calSeverity === 'warn'}
            class:cal-alert={calSeverity === 'alert'}
            class:carried={row === 'rec' && cell.recessionCarried}
            data-carried={row === 'rec' && cell.recessionCarried ? 'true' : 'false'}
            data-cal-band={row === 'cal' ? calSeverity : undefined}
            data-testid={`perio-${row}-${tooth}-${site}`}
            aria-label={row === 'rec' ? perioRecessionLabel(cell, carriedFrom) : cal.label}
          >{row === 'rec' ? signedMm(cell.recessionMm) : cal.text}</span>
        {/each}
      </div>
    {/each}
  {/if}
  {/if}
{/snippet}

{#snippet face(tooth: number, arch: PerioArchName, archTeeth: readonly number[], toothIndex: number)}
  {@const drawing = drawn(tooth)}
  {@const frame = arch === 'upper' ? frames.upper : frames.lower}
  {@const mobility = missing.has(tooth) ? null : (mobilityByTooth.get(tooth) ?? null)}
  {@const overlayCells = overlay ? overlayCellsOf(tooth, overlaySide) : []}
  {@const leftNeighbor = toothIndex > 0 ? archTeeth[toothIndex - 1] : null}
  {@const rightNeighbor = toothIndex + 1 < archTeeth.length ? archTeeth[toothIndex + 1] : null}
  {@const leftGmY = overlay && leftNeighbor !== null && !missing.has(leftNeighbor)
    ? toothGmY(arch, frame, overlayCellsOf(leftNeighbor, overlaySide).at(-1))
    : null}
  {@const rightGmY = overlay && rightNeighbor !== null && !missing.has(rightNeighbor)
    ? toothGmY(arch, frame, overlayCellsOf(rightNeighbor, overlaySide)[0])
    : null}
  {@const anatomical = overlay
    ? anatomicalToothOverlay(tooth, arch, frame, overlayCells, missing.has(tooth), thresholds, { leftGmY, rightGmY })
    : null}
  <div class="face" class:lower={arch === 'lower'}>
    <div class="art" style:aspect-ratio="{frame.width} / {frame.height}">
      {#if drawing}
        <svg
          class="silhouette"
          class:ghost={missing.has(tooth)}
          data-testid={`perio-silhouette-${tooth}`}
          viewBox={drawing.viewBox}
          preserveAspectRatio={arch === 'upper' ? 'xMidYMax meet' : 'xMidYMin meet'}
          aria-hidden="true"
        >
          {#each drawing.art.roots as root, index (index)}
            <path class="root" d={root}></path>
          {/each}
          <path class="crown" d={drawing.art.crown}></path>
          {#if drawing.art.facialGrooves}
            <path class="groove" d={drawing.art.facialGrooves}></path>
          {/if}
          <path class="crown-line" d={drawing.art.crown}></path>
          {#if anatomical}
            <g class="anatomical-overlay" data-testid={`perio-overlay-${tooth}`} data-overlay-side={overlaySide}>
              <line
                x1="2"
                y1={anatomical.cejY}
                x2={frame.width - 2}
                y2={anatomical.cejY}
                class="overlay-cej"
              ></line>
              {#each anatomical.bars as bar (bar.site)}
                <rect
                  x={bar.x}
                  y={bar.y}
                  width={bar.width}
                  height={bar.height}
                  rx="1"
                  class={`overlay-pd overlay-pd-${bar.band}`}
                  data-testid={`perio-overlay-pd-${tooth}-${bar.site}`}
                  data-depth={String(bar.depthMm)}
                ></rect>
              {/each}
              {#if anatomical.gmPoints !== ''}
                <polyline
                  points={anatomical.gmPoints}
                  class="overlay-gm"
                  data-testid={`perio-overlay-gm-${tooth}`}
                  data-connected={anatomical.connected ? 'true' : 'false'}
                ></polyline>
              {/if}
              {#if anatomical.mgjPoints !== ''}
                <polyline
                  points={anatomical.mgjPoints}
                  class="overlay-mgj"
                  data-testid={`perio-overlay-mgj-${tooth}`}
                ></polyline>
              {/if}
            </g>
          {/if}
        </svg>
      {/if}
    </div>
    <div class="number">
      {#if patientView && !missing.has(tooth)}
        <button
          type="button"
          class="tooth-inspect-btn"
          data-testid={`perio-patient-tooth-${tooth}`}
          aria-pressed={explainedTooth === tooth}
          onclick={() => inspectToothForPatient(tooth)}
        >
          {tooth}
        </button>
      {:else}
        {tooth}
      {/if}
      {#if compareOn !== null && !missing.has(tooth)}
        {@const row = comparisonToothByNum?.get(tooth) ?? null}
        {#if row !== null}
          {#if patientView}
            {@const delta = row.mean_change_tenths}
            {#if row.compared > 0 && delta !== null && delta !== 0}
              <span
                class="patient-tooth-delta"
                class:improved={delta < 0}
                class:worsened={delta > 0}
                data-testid={`perio-patient-change-${tooth}`}
                data-change-direction={delta < 0 ? 'improved' : 'worsened'}
                aria-label={delta < 0 ? `Tooth ${tooth} improved` : `Tooth ${tooth} deepened`}
              >
                {delta < 0 ? '↓' : '↑'}
              </span>
            {/if}
          {:else}
            <span class="tooth-change" class:blank={row.compared === 0} data-testid={`perio-tooth-change-${tooth}`} aria-label={toothChangeLabel(row)}>{toothChange(row.mean_change_tenths)}</span>
          {/if}
        {/if}
      {/if}
    </div>
    {#if mobility !== null}
      <div class="mobility" data-testid={`perio-mob-${tooth}`} aria-label={`Tooth ${tooth} mobility ${mobility}`}>{mobility}</div>
    {/if}
  </div>
{/snippet}

<div
  class="perio"
  class:readonly
  class:patient-view={patientView}
  class:quadrant-zoom={zoom !== 'full'}
  data-testid="perio-grid"
  data-readonly={readonly ? 'true' : 'false'}
  data-patient-view={patientView ? 'true' : 'false'}
  data-compare={compareOn !== null ? 'true' : 'false'}
  data-probe-script={probeScript.id}
  data-zoom={zoom}
  data-overlay={overlay ? 'true' : 'false'}
  data-overlay-side={overlay ? overlaySide : undefined}
  aria-label="Perio"
  onfocusout={onGridFocusOut}
>
  <div class="view-bar" data-testid="perio-view-bar">
    <div class="zoom-group" role="group" aria-label="Quadrant zoom">
      {#each PERIO_ZOOMS as item (item.id)}
        <button
          type="button"
          class="probe-bar-btn"
          class:active-toggle={zoom === item.id}
          data-testid={`perio-zoom-${item.id}`}
          aria-pressed={zoom === item.id}
          onclick={() => (zoom = item.id)}
        >
          {item.label}
        </button>
      {/each}
    </div>
    <div class="view-actions">
      <button
        type="button"
        class="probe-bar-btn"
        class:active-toggle={patientView}
        data-testid="perio-patient-view-toggle"
        aria-pressed={patientView}
        onclick={togglePatientView}
      >
        {patientView ? 'Clinical view' : 'Patient view'}
      </button>
      {#if !patientView}
        <button
          type="button"
          class="probe-bar-btn"
          class:active-toggle={siteHistoryOpen}
          data-testid="perio-longitudinal-toggle"
          aria-expanded={siteHistoryOpen}
          onclick={() => (siteHistoryOpen = !siteHistoryOpen)}
        >
          {siteHistoryOpen ? 'Hide site history' : 'Site history'}
        </button>
        {#if canEditThresholds}
          <button
            type="button"
            class="probe-bar-btn"
            class:active-toggle={thresholdEditorOpen}
            data-testid="perio-thresholds-toggle"
            aria-expanded={thresholdEditorOpen}
            onclick={openThresholdEditor}
          >
            Thresholds ({thresholds.warnMm}/{thresholds.alertMm} mm)
          </button>
        {/if}
      {/if}
      <button
        type="button"
        class="probe-bar-btn"
        class:active-toggle={overlay}
        data-testid="perio-overlay-toggle"
        aria-pressed={overlay}
        onclick={() => (overlay = !overlay)}
      >
        {overlay ? 'Hide anatomical overlay' : 'Anatomical overlay'}
      </button>
      {#if overlay}
        <div class="zoom-group" role="group" aria-label="Overlay surface" data-testid="perio-overlay-side-group">
          {#each PERIO_OVERLAY_SIDES as item (item.id)}
            <button
              type="button"
              class="probe-bar-btn"
              class:active-toggle={overlaySide === item.id}
              data-testid={`perio-overlay-side-${item.id}`}
              aria-pressed={overlaySide === item.id}
              title={item.label}
              onclick={() => (overlaySide = item.id)}
            >
              {item.shortLabel}
            </button>
          {/each}
        </div>
      {/if}
    </div>
  </div>
  {#if canEditThresholds && thresholdEditorOpen}
    <form class="threshold-editor" data-testid="perio-thresholds-editor" onsubmit={submitThresholds}>
      <label class="threshold-field">
        <span>Warn ≥ (mm)</span>
        <input
          type="number"
          min="1"
          max="14"
          data-testid="perio-threshold-warn-input"
          bind:value={draftWarnMm}
        />
      </label>
      <label class="threshold-field">
        <span>Alert ≥ (mm)</span>
        <input
          type="number"
          min="2"
          max="15"
          data-testid="perio-threshold-alert-input"
          bind:value={draftAlertMm}
        />
      </label>
      <button type="submit" class="probe-bar-btn active-toggle" data-testid="perio-threshold-save">
        Save thresholds
      </button>
      {#if thresholdError !== ''}
        <span class="threshold-error" data-testid="perio-threshold-error" role="alert">{thresholdError}</span>
      {/if}
    </form>
  {/if}
  {#if siteHistoryOpen}
    <section
      class="site-history-drawer"
      data-testid="perio-longitudinal"
      aria-label="Longitudinal site history"
    >
      <div class="site-history-head">
        <strong data-testid="perio-longitudinal-title">
          {#if activeSite}
            Longitudinal history · #{activeSite.tooth} {activeSite.site} (up to 6 exams)
          {:else}
            Select a site to inspect history
          {/if}
        </strong>
        <button
          type="button"
          class="probe-bar-btn"
          data-testid="perio-longitudinal-close"
          onclick={() => (siteHistoryOpen = false)}
        >
          Close
        </button>
      </div>
      {#if siteHistoryLoading}
        <p class="site-history-empty">Loading site history…</p>
      {:else if siteHistory.length === 0}
        <p class="site-history-empty" data-testid="perio-longitudinal-empty">No dated exams recorded for this site.</p>
      {:else}
        <table class="site-history-table" data-testid="perio-longitudinal-table">
          <thead>
            <tr>
              <th>Exam date</th>
              <th>PD</th>
              <th>Rec</th>
              <th>CAL</th>
              <th>BOP</th>
              <th>Plaque</th>
              <th>Calculus</th>
            </tr>
          </thead>
          <tbody>
            {#each siteHistory as row (row.examId)}
              <tr data-testid={`perio-longitudinal-row-${row.examOn}`}>
                <td>{row.examOn}</td>
                <td>{row.depthMm !== null ? `${row.depthMm} mm` : row.underThreshold ? UNDER_THRESHOLD_MARK : '—'}</td>
                <td>{row.recessionMm !== null ? `${signedMm(row.recessionMm)} mm` : '—'}</td>
                <td>{row.calMm !== null ? `${row.calMm} mm` : '—'}</td>
                <td>{row.bleeding ? 'Yes' : '—'}</td>
                <td>{row.plaque ? 'Yes' : '—'}</td>
                <td>{row.calculus ? 'Yes' : '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>
  {/if}
  {#if !readonly && !patientView}
    <div class="probe-bar" data-testid="perio-probe-bar">
      <label class="probe-script-control">
        <span class="probe-bar-label">Script</span>
        <select
          class="probe-script-select"
          data-testid="perio-script-select"
          aria-label="Probing script"
          value={probeScript.id}
          onchange={(event) => selectScript(event.currentTarget.value as ProbeScriptId)}
        >
          {#each PROBE_SCRIPTS as item (item.id)}
            <option value={item.id}>{item.label}</option>
          {/each}
        </select>
      </label>
      {#if probeScript.id === 'custom'}
        <button
          type="button"
          class="probe-bar-btn"
          data-testid="perio-custom-toggle"
          aria-expanded={customEditorOpen}
          onclick={() => (customEditorOpen = !customEditorOpen)}
        >
          {customEditorOpen ? 'Hide passes' : 'Edit passes'}
        </button>
      {/if}
      {#if probeCue !== ''}
        <span class="probe-cue" data-testid="perio-probe-cue" role="status" aria-live="polite">{probeCue}</span>
      {/if}
      <button
        type="button"
        class="probe-bar-btn"
        data-testid="perio-pad-toggle"
        aria-pressed={padOpen}
        onclick={() => (padOpen = !padOpen)}
      >
        {padOpen ? 'Hide pad' : 'Touch pad'}
      </button>
      <button
        type="button"
        class="probe-bar-btn probe-resume-btn"
        data-testid="perio-probe-resume"
        disabled={resumeTarget === null}
        onclick={() => resumeProbe()}
      >
        Resume{#if resumeTarget} #{resumeTarget.tooth} {resumeTarget.site}{/if}
      </button>
    </div>
    {#if probeScript.id === 'custom' && customEditorOpen}
      <div class="custom-passes" data-testid="perio-custom-passes" role="region" aria-label="Custom probing passes">
        {#each customPasses as pass, index (`${pass.band}-${pass.first}-${pass.last}-${index}`)}
          <div class="custom-pass-row" data-testid={`perio-custom-pass-${index}`}>
            <span class="custom-pass-label">{index + 1}. {formatPassLabel(pass)}</span>
            <button
              type="button"
              class="probe-bar-btn"
              data-testid={`perio-custom-pass-flip-${index}`}
              onclick={() => flipCustomPass(index)}
            >
              Flip
            </button>
            <button
              type="button"
              class="probe-bar-btn"
              data-testid={`perio-custom-pass-up-${index}`}
              disabled={index === 0}
              onclick={() => moveCustomPass(index, -1)}
            >
              Up
            </button>
            <button
              type="button"
              class="probe-bar-btn"
              data-testid={`perio-custom-pass-down-${index}`}
              disabled={index === customPasses.length - 1}
              onclick={() => moveCustomPass(index, 1)}
            >
              Down
            </button>
          </div>
        {/each}
      </div>
    {/if}
  {/if}
  <div class="perio-workspace">
    <div class="perio-grid-scroll" bind:this={gridScrollEl} class:is-scaled={gridScale < 1}>
      <div
        class="perio-scale-box"
        style:height={gridScale < 1 && gridNaturalHeight > 0 ? `${Math.ceil(gridNaturalHeight * gridScale)}px` : undefined}
      >
        <div
          class="perio-scale-inner"
          bind:this={gridInnerEl}
          style:width={gridScale < 1 ? `${PERIO_NATURAL_WIDTH}px` : undefined}
          style:transform={gridScale < 1 ? `scale(${gridScale})` : undefined}
        >
      {#if patientView && patientSummary !== null}
        <PerioPatientSummary
          summary={patientSummary}
          focusAreas={patientFocusAreas}
          {thresholds}
          stageSummary={patientStageSummary}
          progress={patientProgress}
          {activeRegionId}
          onpickregion={pickFocusRegion}
          {onprintpatient}
        />
        {#if explainedDetail !== null}
          <PerioToothExplainer
            detail={explainedDetail}
            {thresholds}
            onclose={() => {
              explainedTooth = null;
              activeRegionId = null;
            }}
          />
        {/if}
        <div class="patient-orientation" data-testid="perio-patient-orientation">
          <span>Your Right</span>
          {#if compareOn !== null}
            <span class="patient-compare-key" data-testid="perio-patient-compare-key">↓ Improved · ↑ Deeper</span>
          {/if}
          <span>Your Left</span>
        </div>
      {:else}
      <div class="legend-row">
    <div class="legend" data-testid="perio-legend" data-half="right">{PERIO_LEGEND_RIGHT}</div>
    <div class="legend" data-testid="perio-legend" data-half="left">{PERIO_LEGEND_LEFT}</div>
    {#if comparison !== null && compareOn !== null}
      <div class="legend secondary-legend" data-testid="perio-compare-counts">{countsLine(comparison.counts)}</div>
      <div class="legend formula-legend" data-testid="perio-compare-legend">{compareLegend(compareOn)}</div>
    {:else}
      <div class="legend secondary-legend" data-testid="perio-secondary-legend">{PERIO_SECONDARY_LEGEND}</div>
      <div class="legend formula-legend" data-testid="perio-cal-formula">{PERIO_CAL_FORMULA}</div>
    {/if}
    {#if printNotes.length > 0}
      <div class="print-notes" data-testid="perio-print-notes">
        {#each printNotes as note, index (index)}
          <p>{note}</p>
        {/each}
      </div>
    {/if}
        {#if carriedFrom !== null}
          <div class="legend carried-legend" data-testid="perio-carried-legend">{carriedLegend(carriedFrom)}</div>
        {/if}
        <div class="legend threshold-legend" data-testid="perio-threshold-legend">
          {perioThresholdLegend(thresholds)}
        </div>
        {#if overlay}
          <div class="legend overlay-legend" data-testid="perio-overlay-legend">{perioOverlayLegend(overlaySide)}</div>
        {/if}
      </div>
  {#if surfaceObservations.length > 0}
    <div class="surface-observations" data-testid="perio-surface-observations" role="note">
      {#each surfaceObservations as obs (`${obs.tooth}-${obs.surface}`)}
        <span class="surface-obs-item" data-testid={`perio-surface-obs-${obs.tooth}-${obs.surface}`}>{obs.label}</span>
      {/each}
    </div>
  {/if}
      {/if}
  {#each layout as arch (arch.arch)}
    <section class="arch" data-testid={`perio-arch-${arch.arch}`}>
      <div class="row-labels">
        <span data-testid="perio-row-label">{archBandLabel(arch.arch, arch.above)}</span>
        <span data-testid="perio-row-label">{archBandLabel(arch.arch, arch.below)}</span>
      </div>
      {#each arch.teeth as tooth, toothIndex (tooth)}
        <div
          class="column"
          class:missing={missing.has(tooth)}
          class:explained={patientView && explainedTooth === tooth}
          class:focus-region={patientView && activeFocusTeeth.has(tooth)}
          data-testid={`perio-tooth-${tooth}`}
          data-missing={missing.has(tooth) ? 'true' : 'false'}
        >
          {#if missing.has(tooth)}
            <span class="strike" data-testid={`perio-missing-${tooth}`}></span>
          {/if}
          {#each perioColumnRows(arch) as part (part.kind === 'sites' ? part.band : 'face')}
            {#if part.kind === 'face'}
              {@render face(tooth, arch.arch, arch.teeth, toothIndex)}
            {:else}
              {@render band(tooth, part.band)}
            {/if}
          {/each}
        </div>
      {/each}
    </section>
  {/each}
        </div>
      </div>
    </div>
    {#if !readonly && !patientView && padOpen}
      <PerioPad
        current={activeSite}
        next={upcoming}
        {probe}
        {reversed}
        {readings}
        {missing}
        {pending}
        blocked={probeBlock !== ''}
        onkey={handlePadKey}
        ondepth={handlePadDepth}
        ontogglestep={handlePadToggleStep}
        oncondition={handlePadCondition}
        onfocusite={handlePadFocusSite}
        onclose={() => (padOpen = false)}
      />
    {/if}
  </div>
</div>

<style>
  .perio {
    --perio-neutral: var(--surface);
    --perio-neutral-ink: var(--ink);
    --perio-warn: var(--warn-fill);
    --perio-warn-ink: var(--warn-ink);
    --perio-warn-line: color-mix(in srgb, var(--warn-ink) 45%, var(--warn-fill));
    --perio-alert: var(--alert-bg);
    --perio-alert-ink: var(--alert);
    --perio-alert-line: var(--alert-border);
    --perio-bleed: #b5523a;
    --perio-pus: var(--perio-warn-ink);
    --perio-secondary: var(--muted);
    --perio-carried: var(--muted);
    --perio-hairline: var(--hairline);
    --perio-focus: var(--accent);
    --perio-ghost: var(--ghost);
    --perio-missing: var(--done-fill);
    --perio-tooth: var(--tooth);
    --perio-root: var(--root);
    --perio-line: var(--tooth-line);
    --perio-groove: var(--groove);
    --perio-site: var(--muted);
    --perio-readonly-ink: var(--muted);
    --perio-readonly-wash: color-mix(in srgb, var(--ground) 82%, var(--done-fill));
    --perio-cell-h: 28px;
    flex: 1 1 0;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 4px 12px;
  }

  @media (prefers-color-scheme: dark) {
    .perio {
      --perio-bleed: #e08a72;
      --perio-readonly-wash: color-mix(in srgb, var(--ground) 70%, #1a1e27);
    }
  }

  .legend-row,
  .arch {
    display: grid;
    grid-template-columns: 7rem repeat(16, minmax(0, 1fr));
    column-gap: 3px;
  }

  .perio.quadrant-zoom .legend-row,
  .perio.quadrant-zoom .arch {
    grid-template-columns: 7rem repeat(8, minmax(0, 1fr));
    min-width: 0;
  }

  .perio.quadrant-zoom .legend[data-half='right'],
  .perio.quadrant-zoom .legend[data-half='left'],
  .perio.quadrant-zoom .secondary-legend,
  .perio.quadrant-zoom .formula-legend,
  .perio.quadrant-zoom .carried-legend,
  .perio.quadrant-zoom .threshold-legend,
  .perio.quadrant-zoom .overlay-legend {
    grid-column: 2 / 10;
  }

  .threshold-legend {
    grid-column: 2 / 18;
    grid-row: 4;
  }

  .overlay-legend {
    grid-column: 2 / 18;
    grid-row: 5;
  }

  .view-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .threshold-editor {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    background: var(--surface);
    border: 1px dashed var(--hairline);
    border-radius: var(--radius-card);
    font-family: var(--font-ui);
    font-size: var(--text-xs);
    color: var(--ink);
  }

  .threshold-field {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  .threshold-field input {
    width: 3.5rem;
    padding: 2px var(--space-1);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--ground);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .threshold-error {
    color: var(--alert);
    font-weight: 600;
  }

  .secondary[data-row='cal'] .figure.cal-warn {
    color: var(--perio-warn-ink);
    font-weight: 700;
  }

  .secondary[data-row='cal'] .figure.cal-alert {
    color: var(--perio-alert-ink);
    font-weight: 700;
    text-decoration: underline;
  }

  .view-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    font-family: var(--font-ui);
    font-size: var(--text-xs);
    color: var(--ink);
  }

  .zoom-group {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
  }

  .active-toggle {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-weight: 700;
  }

  .overlay-cej {
    stroke: var(--muted);
    stroke-width: 0.75;
    stroke-dasharray: 2 2;
    vector-effect: non-scaling-stroke;
  }

  .overlay-pd {
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
  }

  .overlay-pd-neutral {
    fill: var(--accent-soft);
    stroke: var(--accent);
  }

  .overlay-pd-warn {
    fill: var(--perio-warn);
    stroke: var(--perio-warn-ink);
    stroke-dasharray: 3 1.5;
  }

  .overlay-pd-alert {
    fill: var(--perio-alert);
    stroke: var(--perio-alert-ink);
    stroke-width: 1.75;
  }

  .overlay-gm {
    fill: none;
    stroke: var(--ink);
    stroke-width: 1.75;
    stroke-linecap: round;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .overlay-mgj {
    fill: none;
    stroke: var(--accent);
    stroke-width: 1.5;
    stroke-dasharray: 3 2;
    stroke-linecap: round;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .arch {
    flex: 0 1 auto;
    min-height: 0;
    grid-template-rows: minmax(0, 1fr);
    align-items: stretch;
  }

  .arch + .arch {
    margin-top: auto;
  }

  @media screen {
    .legend-row,
    .arch {
      min-width: 938px;
    }
  }

  .legend {
    min-width: 0;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.02em;
    color: var(--perio-site);
  }

  .legend[data-half='right'] {
    grid-column: 2 / 10;
  }

  .legend[data-half='left'] {
    grid-column: 10 / 18;
  }

  .secondary-legend {
    grid-column: 2 / 10;
    grid-row: 2;
    font-family: var(--font-ui);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0;
  }

  .formula-legend {
    grid-column: 10 / 18;
    grid-row: 2;
    font-family: var(--font-ui);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0;
  }

  .carried-legend {
    grid-column: 2 / 18;
    grid-row: 3;
    font-style: italic;
  }

  .row-labels {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 4px;
    min-height: 0;
    font-family: var(--font-ui);
    font-size: 0.75rem;
    font-weight: 600;
    color: var(--secondary);
  }

  .row-labels span {
    line-height: var(--perio-cell-h);
  }

  .row-labels span:last-child {
    margin-bottom: calc(2 * (11px + 2px));
  }

  .column {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    min-height: 0;
    height: 100%;
  }

  .face {
    flex: 0 1 auto;
    min-height: 0;
    width: 100%;
    display: flex;
    flex-direction: column;
  }

  .face.lower {
    flex-direction: column-reverse;
  }

  .art {
    flex: 0 1 auto;
    min-height: 0;
    width: 100%;
  }

  .perio.patient-view .row-labels span:last-child {
    margin-bottom: 0;
  }

  .patient-orientation {
    display: flex;
    justify-content: space-between;
    padding: 0 var(--space-2) 0 7rem;
    font-family: var(--font-ui);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .perio.patient-view .cell.band-neutral {
    background: var(--ground);
    color: var(--muted);
    border-color: var(--hairline);
    font-weight: 400;
  }

  .perio.patient-view .cell {
    padding: 4px 0;
  }

  .perio.patient-view .column.focus-region {
    background: var(--accent-soft);
    border-radius: var(--radius-card);
  }

  .perio.patient-view .column.explained {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    border-radius: var(--radius-card);
    z-index: 2;
  }

  .tooth-inspect-btn {
    appearance: none;
    border: 0;
    padding: 0 var(--space-1);
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
    border-radius: var(--radius-card);
  }

  .tooth-inspect-btn:hover {
    background: var(--hover);
  }

  .patient-tooth-delta {
    margin-left: 2px;
    font-weight: 700;
  }

  .patient-tooth-delta.improved {
    color: var(--accent-ink);
  }

  .patient-tooth-delta.worsened {
    color: var(--alert);
  }

  .silhouette {
    display: block;
    width: 100%;
    height: 100%;
    overflow: visible;
  }

  .root {
    fill: var(--perio-root);
    stroke: var(--perio-line);
    stroke-width: 1;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .crown {
    fill: var(--perio-tooth);
    stroke: none;
  }

  .crown-line {
    fill: none;
    stroke: var(--perio-line);
    stroke-width: 1;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .groove {
    fill: none;
    stroke: var(--perio-groove);
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
  }

  .silhouette.ghost .crown,
  .silhouette.ghost .root {
    fill: none;
  }

  .silhouette.ghost .root,
  .silhouette.ghost .crown-line,
  .silhouette.ghost .groove {
    stroke: var(--perio-ghost);
    opacity: 0.55;
  }

  .trio {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 1px;
    flex: 0 0 auto;
  }

  .cell {
    position: relative;
    box-sizing: border-box;
    width: 100%;
    height: var(--perio-cell-h);
    min-width: 0;
    margin: 0;
    padding: 7px 0 5px;
    overflow: hidden;
    appearance: none;
    border: 1px solid var(--perio-hairline);
    border-radius: 3px;
    background: var(--surface);
    color: var(--perio-neutral-ink);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 600;
    line-height: 14px;
    text-align: center;
    cursor: pointer;
  }

  .cell[data-pending='true']::after {
    content: '';
    position: absolute;
    inset: 0;
    border: 2px dashed var(--perio-neutral-ink);
    border-width: 2px 0;
    border-radius: 2px;
    pointer-events: none;
  }

  .cell:focus {
    outline: 2px solid var(--perio-focus);
    outline-offset: 1px;
    z-index: 2;
  }

  .cell.probe-next {
    outline: 2px dashed var(--perio-focus);
    outline-offset: -2px;
  }

  .cell.probe-next::before {
    content: '▸';
    position: absolute;
    left: 1px;
    top: 0;
    font-size: var(--text-xs);
    line-height: 1;
    color: var(--perio-focus);
    pointer-events: none;
  }

  .probe-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    font-family: var(--font-ui);
    font-size: var(--text-xs);
    color: var(--ink);
  }

  .perio-workspace {
    flex: 1 1 0;
    min-height: 0;
    display: flex;
    align-items: flex-start;
    gap: var(--space-2);
  }

  .perio-grid-scroll {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
  }

  .perio-scale-box {
    flex: 1 1 auto;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .perio-scale-inner {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .perio-grid-scroll.is-scaled {
    overflow-x: hidden;
  }

  .perio-grid-scroll.is-scaled .perio-scale-box {
    flex: 0 0 auto;
    display: block;
    width: 100%;
    overflow: hidden;
  }

  .perio-grid-scroll.is-scaled .perio-scale-inner {
    flex: none;
    transform-origin: top left;
  }

  @media (max-width: 1199px), (any-pointer: coarse) and (max-width: 1400px) {
    .perio-workspace {
      flex-direction: column;
      align-items: stretch;
    }

    .perio-grid-scroll {
      flex: 0 0 auto;
      width: 100%;
    }
  }

  .probe-script-control {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  .probe-bar-label {
    color: var(--secondary);
    font-weight: 600;
  }

  .probe-script-select,
  .probe-bar-btn {
    padding: 2px var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .probe-bar-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .probe-cue {
    font-family: var(--font-mono);
    font-weight: 600;
    color: var(--accent-ink);
    background: var(--accent-soft);
    padding: 2px var(--space-2);
    border-radius: var(--radius-control);
  }

  .probe-resume-btn {
    margin-left: auto;
  }

  .custom-passes {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    background: var(--surface);
    border: 1px dashed var(--hairline);
    border-radius: var(--radius-card);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--ink);
  }

  .custom-pass-row {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  .custom-pass-label {
    font-weight: 600;
  }

  .cell.picked {
    outline: 2px solid var(--perio-focus);
    outline-offset: -2px;
  }

  .band-neutral {
    background: var(--perio-neutral);
    color: var(--perio-neutral-ink);
  }

  .band-warn {
    background: var(--perio-warn);
    color: var(--perio-warn-ink);
    border-color: var(--perio-warn-line);
  }

  .band-alert {
    background: var(--perio-alert);
    color: var(--perio-alert-ink);
    border-color: var(--perio-alert-line);
  }

  .site,
  .mgd {
    position: absolute;
    top: 1px;
    font-size: 7px;
    line-height: 8px;
  }

  .site {
    left: 0;
    right: 0;
    font-weight: 500;
    letter-spacing: -0.03em;
    color: var(--perio-site);
  }

  .mgd {
    right: 1px;
    font-weight: 700;
    color: var(--perio-warn-ink);
  }

  .depth {
    display: block;
    height: 14px;
    line-height: 14px;
  }

  .number {
    flex: 0 0 auto;
    height: 13px;
    min-height: 0;
    overflow: hidden;
    text-align: center;
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 600;
    line-height: 13px;
    color: var(--ink);
    white-space: nowrap;
  }

  .tooth-change {
    display: inline-block;
    height: 13px;
    margin-left: 0.3em;
    font-weight: 400;
    line-height: 13px;
    vertical-align: top;
    color: var(--perio-secondary);
  }

  .tooth-change.blank {
    margin-left: 0;
  }

  .column.missing .cell,
  .cell:disabled {
    background: var(--perio-missing);
    color: var(--perio-ghost);
    border-color: var(--perio-hairline);
    cursor: default;
  }

  .mobility {
    flex: 0 0 auto;
    text-align: center;
    font-family: var(--font-mono);
    font-size: 10px;
    line-height: 12px;
    color: var(--perio-secondary);
  }

  .furc {
    position: absolute;
    left: 0;
    bottom: 1px;
    font-family: var(--font-mono);
    font-size: 7px;
    line-height: 7px;
    color: var(--perio-secondary);
  }

  .column.missing .number,
  .column.missing .site {
    color: var(--perio-ghost);
  }

  .strike {
    position: absolute;
    z-index: 1;
    left: 50%;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--chart-missing);
    pointer-events: none;
  }

  .bleed {
    position: absolute;
    right: 0;
    bottom: 2px;
    width: 4px;
    height: 4px;
    border-radius: 50%;
    background: var(--perio-bleed);
  }

  .bleed.carried {
    box-sizing: border-box;
    border: 1.5px solid var(--perio-bleed);
    background: transparent;
  }

  .depth.carried,
  .figure.carried {
    font-style: italic;
    color: var(--perio-carried);
  }

  .pus {
    position: absolute;
    left: calc(50% - 2px);
    bottom: 2px;
    box-sizing: border-box;
    width: 4px;
    height: 4px;
    border-radius: 50%;
    border: 1px solid var(--perio-pus);
    background: transparent;
  }

  .plaque-mark {
    position: absolute;
    left: 2px;
    top: 2px;
    box-sizing: border-box;
    width: 4px;
    height: 4px;
    border: 1px solid var(--ink);
    background: transparent;
  }

  .calc-mark {
    position: absolute;
    left: 2px;
    bottom: 2px;
    width: 4px;
    height: 4px;
    transform: rotate(45deg);
    background: var(--secondary);
  }

  .site-history-drawer {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    padding: var(--space-2);
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    font-family: var(--font-ui);
    font-size: var(--text-xs);
    color: var(--ink);
  }

  .site-history-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .site-history-empty {
    margin: 0;
    color: var(--secondary);
  }

  .site-history-table {
    width: 100%;
    border-collapse: collapse;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .site-history-table th,
  .site-history-table td {
    padding: 2px var(--space-2);
    border-bottom: 1px solid var(--hairline);
    text-align: left;
  }

  .site-history-table th {
    color: var(--secondary);
    font-weight: 600;
  }

  .secondary {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 1px;
  }

  .figure,
  .change-slot {
    min-height: 11px;
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 400;
    line-height: 11px;
    text-align: center;
  }

  .figure {
    display: block;
    color: var(--perio-secondary);
  }

  .change-slot {
    display: flex;
    align-items: center;
    justify-content: center;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    border-radius: 2px;
    color: var(--perio-secondary);
  }

  .change-slot .dir-mark {
    flex: 0 0 auto;
    color: inherit;
  }

  .change-slot .figure {
    display: inline-block;
    flex: 0 0 auto;
    color: inherit;
  }

  .change-slot[data-change-direction='improved'],
  .change-slot[data-change-direction='improved'] .figure,
  .perio.readonly .change-slot[data-change-direction='improved'],
  .perio.readonly .change-slot[data-change-direction='improved'] .figure {
    background: var(--accent-soft);
    color: var(--accent-ink);
    box-shadow: inset 0 -1px 0 var(--accent-ink);
  }

  .change-slot[data-change-direction='worsened'],
  .change-slot[data-change-direction='worsened'] .figure,
  .perio.readonly .change-slot[data-change-direction='worsened'],
  .perio.readonly .change-slot[data-change-direction='worsened'] .figure {
    background: var(--warn-fill);
    color: var(--warn-ink);
    box-shadow: inset 0 -1px 0 var(--warn-ink);
  }

  .change-slot[data-change-direction='unchanged'] {
    color: var(--perio-secondary);
  }

  .surface-observations {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .surface-obs-item {
    font-weight: 600;
  }

  .secondary[data-row='cal'] .figure {
    font-style: italic;
  }

  .secondary[data-row='cal'] .figure.inconsistent {
    font-style: normal;
    font-weight: 700;
    color: var(--warn-ink);
  }

  .column.missing .figure {
    color: var(--perio-ghost);
  }

  .perio.readonly {
    background: var(--perio-readonly-wash);
    border-radius: 8px;
  }

  .perio.readonly .cell,
  .perio.readonly .figure,
  .perio.readonly .number,
  .perio.readonly .legend,
  .perio.readonly .row-labels {
    color: var(--perio-readonly-ink);
  }

  .perio.readonly .tooth-change {
    color: var(--perio-readonly-ink);
  }

  .perio.readonly .band-warn {
    background: color-mix(in srgb, var(--perio-warn) 60%, var(--surface));
  }

  .perio.readonly .band-alert {
    background: color-mix(in srgb, var(--perio-alert) 60%, var(--surface));
  }

  .perio.readonly .silhouette {
    opacity: 0.55;
  }

  .print-notes {
    display: none;
  }

  @media print {
    .perio,
    .perio.readonly {
      --perio-neutral: #fff;
      --perio-neutral-ink: #000;
      --perio-warn: #fff;
      --perio-warn-ink: #000;
      --perio-warn-line: #888;
      --perio-alert: #fff;
      --perio-alert-ink: #000;
      --perio-alert-line: #000;
      --perio-bleed: #000;
      --perio-pus: #000;
      --perio-secondary: #000;
      --perio-carried: #000;
      --perio-hairline: #888;
      --perio-ghost: #000;
      --perio-missing: #fff;
      --perio-site: #000;
      --perio-readonly-ink: #000;
      --perio-readonly-wash: #fff;
      flex: none;
      overflow: visible;
      padding: 0;
      background: #fff;
      border-radius: 0;
    }

    .legend-row,
    .arch {
      grid-template-columns: 4.5rem repeat(16, minmax(0, 1fr));
    }

    .perio-scale-box {
      height: auto !important;
      overflow: visible !important;
    }

    .perio-scale-inner {
      width: auto !important;
      transform: none !important;
    }

    .row-labels {
      font-size: 10px;
    }

    .art,
    .carried-legend,
    .perio:not([data-compare='true']) .secondary-legend,
    .perio:not([data-compare='true']) .formula-legend {
      display: none;
    }

    .print-notes {
      display: block;
      grid-column: 2 / 18;
      grid-row: 2;
      font-family: var(--font-ui);
      font-size: 10px;
      line-height: 12px;
      color: #000;
    }

    .print-notes p {
      margin: 0;
    }

    .cell,
    .perio.readonly .cell {
      background: #fff;
      color: #000;
      font-weight: 400;
    }

    .cell:focus,
    .cell.picked,
    .cell.probe-next {
      outline: none;
    }

    .cell.probe-next::before,
    .probe-bar,
    .view-bar,
    .threshold-editor,
    .site-history-drawer,
    .custom-passes {
      display: none;
    }

    .plaque-mark {
      border-color: currentColor;
    }

    .calc-mark {
      background: currentColor;
    }

    .perio[data-overlay='true'] .art {
      display: block;
    }

    .overlay-pd-neutral {
      fill: transparent;
      stroke: currentColor;
      stroke-width: 1;
    }

    .overlay-pd-warn {
      fill: transparent;
      stroke: currentColor;
      stroke-width: 1.5;
      stroke-dasharray: 3 1.5;
    }

    .overlay-pd-alert {
      fill: currentColor;
      stroke: currentColor;
      stroke-width: 2;
    }

    .overlay-gm,
    .overlay-mgj,
    .overlay-cej {
      stroke: currentColor;
    }

    .cell.band-warn,
    .cell.band-alert {
      font-weight: 800;
    }

    .cell.band-alert {
      border: 2px solid #000;
      padding: 5px 0;
    }

    .cell.band-alert .site {
      top: 0;
    }

    .depth.carried,
    .figure.carried {
      font-style: italic;
      text-decoration: underline;
    }

    .bleed {
      box-sizing: border-box;
      width: 4px;
      height: 4px;
      border: 2px solid #000;
      background: transparent;
    }

    .bleed.carried {
      border-width: 1px;
    }

    .pus {
      border-radius: 0;
      border-color: #000;
    }

    .strike {
      width: 0;
      border-left: 1px solid #000;
      background: none;
    }

    .column.missing .cell {
      background: #fff;
    }

    .number,
    .mobility,
    .furc,
    .mgd,
    .row-labels,
    .legend,
    .figure,
    .change-slot,
    .change-slot[data-change-direction='improved'],
    .change-slot[data-change-direction='improved'] .figure,
    .change-slot[data-change-direction='worsened'],
    .change-slot[data-change-direction='worsened'] .figure,
    .change-slot[data-change-direction='unchanged'],
    .perio.readonly .change-slot[data-change-direction='improved'],
    .perio.readonly .change-slot[data-change-direction='improved'] .figure,
    .perio.readonly .change-slot[data-change-direction='worsened'],
    .perio.readonly .change-slot[data-change-direction='worsened'] .figure,
    .tooth-change {
      color: #000;
      background: transparent;
      box-shadow: none;
    }
  }
</style>
