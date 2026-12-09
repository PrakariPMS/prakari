import { perioScopeLabel } from '../labels.ts';
import { COL_W, toothArt } from './geometry.ts';

export type PerioSiteName = 'DB' | 'B' | 'MB' | 'DL' | 'L' | 'ML';

export type PerioBand = 'buccal' | 'lingual';

export const BUCCAL_SITES = ['DB', 'B', 'MB'] as const satisfies readonly PerioSiteName[];

export const LINGUAL_SITES = ['DL', 'L', 'ML'] as const satisfies readonly PerioSiteName[];

const SILHOUETTE_PAD = 2;

function legendText(buccal: readonly PerioSiteName[], lingual: readonly PerioSiteName[]): string {
  return `${buccal.join(' ')} / ${lingual.join(' ')}`;
}

export const PERIO_LEGEND_RIGHT = `Your Right · ${legendText(BUCCAL_SITES, LINGUAL_SITES)}`;

export const PERIO_LEGEND_LEFT = `Your Left · ${legendText([...BUCCAL_SITES].reverse(), [...LINGUAL_SITES].reverse())}`;

export const UNDER_THRESHOLD_LABEL = 'assessed, exact depth not recorded under threshold protocol';
export const PENDING_NOTE = 'not saved yet';
export const UNDER_THRESHOLD_MARK = '\u2013';
export const PERIO_CAL_FORMULA = 'CAL = depth + recession; recession positive apical';

export function carriedLegend(from: string): string {
  return `grey italic = carried from the ${from} exam, not remeasured`;
}

function carriedNote(from: string): string {
  return `carried from ${from} exam, not remeasured`;
}

export const PERIO_SECONDARY_LEGEND =
  'Rec/CAL below · dot=BOP · ring=pus · sq=plq · dia=calc';

const WARN_FROM_MM = 4;
const ALERT_FROM_MM = 6;
const MESIAL_ON_LEFT_FROM = 9;
const MESIAL_ON_LEFT_THROUGH = 24;

export type PerioThresholds = {
  warnMm: number;
  alertMm: number;
};

export const DEFAULT_PERIO_THRESHOLDS: PerioThresholds = {
  warnMm: WARN_FROM_MM,
  alertMm: ALERT_FROM_MM,
};

export function perioThresholdLegend(thresholds: PerioThresholds = DEFAULT_PERIO_THRESHOLDS): string {
  return `Thresholds: warn ≥ ${thresholds.warnMm} mm · alert ≥ ${thresholds.alertMm} mm`;
}

export type DepthBand = 'empty' | 'neutral' | 'warn' | 'alert';

export const UPPER_TEETH = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16] as const;

export const LOWER_TEETH = [32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17] as const;

export type PerioArchName = 'upper' | 'lower';

export type PerioArchLayout = {
  arch: PerioArchName;
  teeth: readonly number[];
  above: PerioBand;
  below: PerioBand;
  aboveLabel: string;
  belowLabel: string;
};

export type PerioColumnRow = { kind: 'sites'; band: PerioBand } | { kind: 'face' };

export type PerioSilhouetteFrame = {
  viewBox: string;
  width: number;
  height: number;
};

export type PerioSilhouetteFrames = {
  upper: PerioSilhouetteFrame;
  lower: PerioSilhouetteFrame;
};

export type PerioFocus = {
  tooth: number;
  site: PerioSiteName;
};

export type PerioFocusPlace = {
  row: number;
  column: number;
};

export type PerioFocusGrid = Array<Array<PerioFocus | null>>;

export type PerioArrow = 'ArrowLeft' | 'ArrowRight' | 'ArrowUp' | 'ArrowDown';

export type ToothSpan = { first: number; last: number };

export type ValueOrigin = 'measured' | 'carried';

export type PerioReading = {
  tooth: number;
  site: string;
  depth_mm: number | null;
  under_threshold?: boolean;
  bleeding: boolean;
  suppuration?: boolean;
  recession_mm?: number | null;
  cal_mm?: number | null;
  cal_inconsistent?: boolean;
  furcation?: number | null;
  mgj_mm?: number | null;
  mucogingival_defect?: boolean;
  plaque?: boolean;
  calculus?: boolean;
  depth_provenance?: ValueOrigin;
  recession_provenance?: ValueOrigin;
  bleeding_provenance?: ValueOrigin;
};

export type PerioCell = {
  tooth: number;
  site: PerioSiteName;
  depthMm: number | null;
  underThreshold: boolean;
  bleeding: boolean;
  suppuration: boolean;
  recessionMm: number | null;
  calMm: number | null;
  calInconsistent: boolean;
  furcation: number | null;
  mgjMm: number | null;
  mucogingivalDefect: boolean;
  plaque: boolean;
  calculus: boolean;
  depthCarried: boolean;
  recessionCarried: boolean;
  bleedingCarried: boolean;
  carried: boolean;
  missing: boolean;
  pending: boolean;
};

export type SurfaceObservationRow = {
  tooth: number;
  surface: 'facial' | 'lingual';
  mm: number;
  label: string;
};

export type PendingSite = { depthMm: number | null; underThreshold: boolean };

export function perioLayout(): readonly PerioArchLayout[] {
  return [
    {
      arch: 'upper',
      teeth: UPPER_TEETH,
      above: 'buccal',
      below: 'lingual',
      aboveLabel: 'Upper buccal',
      belowLabel: 'Upper lingual',
    },
    {
      arch: 'lower',
      teeth: LOWER_TEETH,
      above: 'lingual',
      below: 'buccal',
      aboveLabel: 'Lower lingual',
      belowLabel: 'Lower buccal',
    },
  ];
}

export function sitesFor(band: PerioBand): readonly PerioSiteName[] {
  return band === 'buccal' ? BUCCAL_SITES : LINGUAL_SITES;
}

export function perioColumnRows(arch: PerioArchLayout): readonly PerioColumnRow[] {
  return [
    { kind: 'sites', band: arch.above },
    { kind: 'face' },
    { kind: 'sites', band: arch.below },
  ];
}

function tenthDown(value: number): number {
  return Math.floor(value * 10 + 1e-6) / 10;
}

function tenthUp(value: number): number {
  return Math.ceil(value * 10 - 1e-6) / 10;
}

function facialExtent(teeth: readonly number[]): { top: number; bottom: number } {
  let top = Infinity;
  let bottom = -Infinity;
  for (const tooth of teeth) {
    const art = toothArt(String(tooth), null);
    if (!art) continue;
    if (art.facialSpan.top < top) top = art.facialSpan.top;
    if (art.facialSpan.bottom > bottom) bottom = art.facialSpan.bottom;
  }
  return { top, bottom };
}

function silhouetteFrame(y: number, width: number, height: number): PerioSilhouetteFrame {
  return { viewBox: `0 ${y} ${width} ${height}`, width, height };
}

export function perioSilhouetteFrames(): PerioSilhouetteFrames {
  const upper = facialExtent(UPPER_TEETH);
  const lower = facialExtent(LOWER_TEETH);
  const height = tenthUp(Math.max(upper.bottom - upper.top, lower.bottom - lower.top) + SILHOUETTE_PAD * 2);
  const width = COL_W;
  return {
    upper: silhouetteFrame(tenthDown(upper.bottom + SILHOUETTE_PAD - height), width, height),
    lower: silhouetteFrame(tenthDown(lower.top - SILHOUETTE_PAD), width, height),
  };
}

export function perioFocusGrid(missing: ReadonlySet<number>): PerioFocusGrid {
  const rows: PerioFocusGrid = [];
  for (const arch of perioLayout()) {
    for (const part of perioColumnRows(arch)) {
      if (part.kind !== 'sites') continue;
      const row: Array<PerioFocus | null> = [];
      for (const tooth of arch.teeth) {
        for (const site of siteOrder(tooth, part.band)) {
          row.push(missing.has(tooth) ? null : { tooth, site });
        }
      }
      rows.push(row);
    }
  }
  return rows;
}

export function firstPerioFocus(grid: PerioFocusGrid): PerioFocusPlace | null {
  for (let row = 0; row < grid.length; row += 1) {
    const cells = grid[row] ?? [];
    for (let column = 0; column < cells.length; column += 1) {
      if (cells[column]) return { row, column };
    }
  }
  return null;
}

export function movePerioFocus(grid: PerioFocusGrid, place: PerioFocusPlace, key: PerioArrow): PerioFocusPlace {
  const row = grid[place.row];
  if (!row) return place;
  if (key === 'ArrowLeft' || key === 'ArrowRight') {
    const step = key === 'ArrowRight' ? 1 : -1;
    let column = place.column + step;
    while (column >= 0 && column < row.length) {
      if (row[column]) return { row: place.row, column };
      column += step;
    }
    return place;
  }
  const step = key === 'ArrowDown' ? 1 : -1;
  let nextRow = place.row + step;
  while (nextRow >= 0 && nextRow < grid.length) {
    if (grid[nextRow]?.[place.column]) return { row: nextRow, column: place.column };
    nextRow += step;
  }
  return place;
}

export function depthBand(
  depthMm: number | null,
  thresholds: PerioThresholds = DEFAULT_PERIO_THRESHOLDS,
): DepthBand {
  if (depthMm === null) return 'empty';
  if (depthMm >= thresholds.alertMm) return 'alert';
  if (depthMm >= thresholds.warnMm) return 'warn';
  return 'neutral';
}

export function siteOrder(tooth: number, band: PerioBand): readonly PerioSiteName[] {
  const sites = sitesFor(band);
  if (tooth >= MESIAL_ON_LEFT_FROM && tooth <= MESIAL_ON_LEFT_THROUGH) return [sites[2], sites[1], sites[0]];
  return sites;
}

function permanentTeethWhere(
  teeth: readonly { tooth: string; presence: { kind: string } }[],
  absent: (kind: string) => boolean,
): number[] {
  const numbers: number[] = [];
  for (const tooth of teeth) {
    if (!absent(tooth.presence.kind)) continue;
    if (!/^[1-9]\d*$/.test(tooth.tooth)) continue;
    const number = Number(tooth.tooth);
    if (number < 1 || number > 32) continue;
    numbers.push(number);
  }
  return numbers;
}

export function missingPermanentTeeth(
  teeth: readonly { tooth: string; presence: { kind: string } }[],
): number[] {
  return permanentTeethWhere(teeth, (kind) => kind === 'missing');
}

export function perioAbsentTeeth(
  teeth: readonly { tooth: string; presence: { kind: string } }[],
): number[] {
  return permanentTeethWhere(teeth, (kind) => kind !== 'erupted' && kind !== 'implant');
}

const MISSING_TOOTH_SENTENCE = 'That tooth is shown missing. Choose a tooth that is present.';
const NO_READINGS_KINDS: Record<string, string> = { pontic: 'a pontic', unerupted: 'unerupted' };

export function noReadingsReasons(
  absent: readonly number[],
  teeth: readonly { tooth: string; presence: { kind: string } }[],
): Record<number, string> {
  const reasons: Record<number, string> = {};
  for (const tooth of absent) {
    const kind = teeth.find((item) => item.tooth === String(tooth))?.presence.kind ?? '';
    const named = NO_READINGS_KINDS[kind];
    reasons[tooth] = named === undefined ? MISSING_TOOTH_SENTENCE : `#${tooth} is ${named} and takes no perio readings.`;
  }
  return reasons;
}

export function implantTeeth(
  teeth: readonly { tooth: string; presence: { kind: string } }[],
): number[] {
  return permanentTeethWhere(teeth, (kind) => kind === 'implant');
}

export function perioAbsentFor(
  pastExamAbsent: readonly number[] | null,
  onPerioTab: boolean,
  chartTeeth: readonly { tooth: string; presence: { kind: string } }[],
): readonly number[] {
  return onPerioTab && pastExamAbsent !== null ? pastExamAbsent : perioAbsentTeeth(chartTeeth);
}

export function indexPerioReadings(
  readings: readonly PerioReading[],
): Map<string, PerioReading> {
  const indexed = new Map<string, PerioReading>();
  for (const item of readings) indexed.set(`${item.tooth}:${item.site}`, item);
  return indexed;
}

export function readingFor(
  readings: readonly PerioReading[],
  tooth: number,
  site: string,
): PerioReading | null {
  return readings.find((item) => item.tooth === tooth && item.site === site) ?? null;
}

export function perioCell(
  tooth: number,
  site: PerioSiteName,
  missing: ReadonlySet<number>,
  readings: readonly PerioReading[] | ReadonlyMap<string, PerioReading>,
): PerioCell {
  if (missing.has(tooth)) {
    return { tooth, site, depthMm: null, underThreshold: false, bleeding: false, suppuration: false, recessionMm: null, calMm: null, calInconsistent: false, furcation: null, mgjMm: null, mucogingivalDefect: false, plaque: false, calculus: false, depthCarried: false, recessionCarried: false, bleedingCarried: false, carried: false, missing: true, pending: false };
  }
  const reading = 'get' in readings ? (readings.get(`${tooth}:${site}`) ?? null) : readingFor(readings, tooth, site);
  const bleeding = reading?.bleeding ?? false;
  const depthCarried = reading?.depth_provenance === 'carried';
  const bleedingCarried = reading?.bleeding_provenance === 'carried';
  return {
    tooth,
    site,
    depthMm: reading?.depth_mm ?? null,
    underThreshold: reading?.under_threshold ?? false,
    bleeding,
    suppuration: reading?.suppuration ?? false,
    recessionMm: reading?.recession_mm ?? null,
    calMm: reading?.cal_mm ?? null,
    calInconsistent: reading?.cal_inconsistent ?? false,
    furcation: reading?.furcation ?? null,
    mgjMm: reading?.mgj_mm ?? null,
    mucogingivalDefect: reading?.mucogingival_defect ?? false,
    plaque: reading?.plaque ?? false,
    calculus: reading?.calculus ?? false,
    depthCarried,
    recessionCarried: reading?.recession_provenance === 'carried',
    bleedingCarried,
    carried: depthCarried || (bleeding && bleedingCarried),
    missing: false,
    pending: false,
  };
}

function pendingCal(cell: PerioCell, depthMm: number | null): Pick<PerioCell, 'calMm' | 'calInconsistent'> {
  const measuredRecession = cell.recessionCarried ? null : cell.recessionMm;
  if (depthMm === null || measuredRecession === null) return { calMm: null, calInconsistent: false };
  const sum = depthMm + measuredRecession;
  return sum < 0 ? { calMm: null, calInconsistent: true } : { calMm: sum, calInconsistent: false };
}

export function pendingCell(cell: PerioCell, pending: PendingSite | undefined): PerioCell {
  if (pending === undefined || cell.missing) return cell;
  const figure = pending.depthMm !== null || pending.underThreshold;
  if (!figure) return { ...cell, pending: true };
  return {
    ...cell,
    depthMm: pending.depthMm,
    underThreshold: pending.underThreshold,
    depthCarried: false,
    carried: cell.bleeding && cell.bleedingCarried,
    ...pendingCal(cell, pending.depthMm),
    pending: true,
  };
}

export function perioCellLabel(cell: PerioCell, carriedFrom: string | null = null): string {
  const place = `Tooth ${cell.tooth} ${cell.site}`;
  if (cell.missing) return `${place}, tooth absent`;
  const parts = [place, cell.depthMm !== null ? `${cell.depthMm} mm` : cell.underThreshold ? UNDER_THRESHOLD_LABEL : 'not measured'];
  if (cell.bleeding) parts.push('bleeding');
  if (cell.suppuration) parts.push('suppuration');
  if (cell.furcation !== null) parts.push(`furcation ${cell.furcation}`);
  if (cell.mgjMm !== null) parts.push(`MGJ ${cell.mgjMm} mm`);
  if (cell.mucogingivalDefect) parts.push('mucogingival defect');
  if (carriedFrom !== null && cell.carried) parts.push(carriedNote(carriedFrom));
  if (cell.pending) parts.push(PENDING_NOTE);
  return parts.join(', ');
}

export function perioRecessionLabel(cell: PerioCell, carriedFrom: string | null = null): string {
  const label = `Tooth ${cell.tooth} ${cell.site} recession`;
  return carriedFrom !== null && cell.recessionCarried ? `${label}, ${carriedNote(carriedFrom)}` : label;
}

export function perioCalFigure(cell: PerioCell): { text: string; label: string } {
  if (cell.calInconsistent) {
    const recession = cell.recessionMm === null ? '' : signedMm(cell.recessionMm).replace('-', '\u2212');
    return { text: '!', label: `Tooth ${cell.tooth} ${cell.site} CAL, inconsistent: depth ${cell.depthMm}, recession ${recession}` };
  }
  return { text: signedMm(cell.calMm), label: `Tooth ${cell.tooth} ${cell.site} CAL` };
}

export function mobilityOf(teeth: readonly { tooth: number; mobility: number | null }[], tooth: number): number | null {
  return teeth.find((item) => item.tooth === tooth)?.mobility ?? null;
}

function signedSurfaceMm(value: number): string {
  if (value > 0) return `+${value}`;
  if (value < 0) return `−${-value}`;
  return '0';
}

export function surfaceObservationRows(
  teeth: readonly {
    tooth: number;
    surface_observations?: {
      facial_max_recession_mm: number | null;
      lingual_max_recession_mm: number | null;
      scope: string;
    };
  }[],
): SurfaceObservationRow[] {
  const rows: SurfaceObservationRow[] = [];
  for (const row of teeth) {
    const obs = row.surface_observations;
    if (!obs) continue;
    if (obs.facial_max_recession_mm !== null) {
      rows.push({
        tooth: row.tooth,
        surface: 'facial',
        mm: obs.facial_max_recession_mm,
        label: `#${row.tooth}: Facial max rec ${signedSurfaceMm(obs.facial_max_recession_mm)} mm (${perioScopeLabel(obs.scope)})`,
      });
    }
    if (obs.lingual_max_recession_mm !== null) {
      rows.push({
        tooth: row.tooth,
        surface: 'lingual',
        mm: obs.lingual_max_recession_mm,
        label: `#${row.tooth}: Lingual max rec ${signedSurfaceMm(obs.lingual_max_recession_mm)} mm (${perioScopeLabel(obs.scope)})`,
      });
    }
  }
  return rows;
}

export function signedMm(value: number | null): string {
  return value === null ? '' : String(value);
}

export function skipMissingEntries<T extends { teeth: ToothSpan }>(
  entries: readonly T[],
  missing: ReadonlySet<number>,
): T[] {
  const kept: T[] = [];
  for (const entry of entries) {
    if (entry.teeth.first > entry.teeth.last) continue;
    let start: number | null = null;
    for (let tooth = entry.teeth.first; tooth <= entry.teeth.last; tooth += 1) {
      if (missing.has(tooth)) {
        if (start !== null) {
          kept.push({ ...entry, teeth: { first: start, last: tooth - 1 } });
          start = null;
        }
      } else if (start === null) {
        start = tooth;
      }
    }
    if (start !== null) kept.push({ ...entry, teeth: { first: start, last: entry.teeth.last } });
  }
  return kept;
}

export function missingTeethInSpans(
  spans: readonly ToothSpan[],
  missing: ReadonlySet<number>,
): number[] {
  const found = new Set<number>();
  for (const span of spans) {
    for (let tooth = span.first; tooth <= span.last; tooth += 1) {
      if (missing.has(tooth)) found.add(tooth);
    }
  }
  return [...found].sort((left, right) => left - right);
}

export type PerioZoom = 'full' | 'ur' | 'ul' | 'll' | 'lr';

export const PERIO_ZOOMS: readonly { id: PerioZoom; label: string }[] = [
  { id: 'full', label: 'Full mouth' },
  { id: 'ur', label: 'UR 1–8' },
  { id: 'ul', label: 'UL 9–16' },
  { id: 'll', label: 'LL 17–24' },
  { id: 'lr', label: 'LR 25–32' },
];

export type PerioOverlaySide = 'buccal' | 'lingual' | 'deepest';

export const PERIO_OVERLAY_SIDES: readonly { id: PerioOverlaySide; label: string; shortLabel: string }[] = [
  { id: 'buccal', label: 'Cheek side (buccal)', shortLabel: 'Cheek' },
  { id: 'lingual', label: 'Tongue side (lingual)', shortLabel: 'Tongue' },
  { id: 'deepest', label: 'Deepest side (cheek or tongue)', shortLabel: 'Deepest' },
];

export const PERIO_OVERLAY_LEGEND =
  'Overlay: solid line = GM · dashed line = MGJ · vertical bars = PD (mm, bordered by threshold)';

export function perioOverlayLegend(side: PerioOverlaySide = 'buccal'): string {
  const sideLabel = PERIO_OVERLAY_SIDES.find((item) => item.id === side)?.label ?? 'Cheek side (buccal)';
  return `Overlay (${sideLabel}): solid line = GM · dashed line = MGJ · vertical bars = PD (mm, bordered by threshold)`;
}

function deeperCell(buccal: PerioCell, lingual: PerioCell): PerioCell {
  const bDepth = buccal.depthMm ?? -1;
  const lDepth = lingual.depthMm ?? -1;
  if (lDepth > bDepth) return lingual;
  if (bDepth > lDepth) return buccal;
  if (lingual.bleeding && !buccal.bleeding) return lingual;
  if (buccal.bleeding && !lingual.bleeding) return buccal;
  const bRec = buccal.recessionMm ?? -Infinity;
  const lRec = lingual.recessionMm ?? -Infinity;
  if (lRec > bRec) return lingual;
  return buccal;
}

export function overlayCellsForTooth(
  side: PerioOverlaySide,
  buccalCells: readonly PerioCell[],
  lingualCells: readonly PerioCell[],
): PerioCell[] {
  if (side === 'buccal') return [...buccalCells];
  if (side === 'lingual') return [...lingualCells];
  return buccalCells.map((buccal, index) => {
    const lingual = lingualCells[index];
    return lingual ? deeperCell(buccal, lingual) : buccal;
  });
}

export function toothInZoom(tooth: number, zoom: PerioZoom): boolean {
  if (zoom === 'full') return true;
  if (zoom === 'ur') return tooth >= 1 && tooth <= 8;
  if (zoom === 'ul') return tooth >= 9 && tooth <= 16;
  if (zoom === 'll') return tooth >= 17 && tooth <= 24;
  return tooth >= 25 && tooth <= 32;
}

export function perioLayoutForZoom(zoom: PerioZoom): readonly PerioArchLayout[] {
  const full = perioLayout();
  if (zoom === 'full') return full;
  if (zoom === 'ur' || zoom === 'ul') {
    const upper = full[0];
    return [{ ...upper, teeth: upper.teeth.filter((tooth) => toothInZoom(tooth, zoom)) }];
  }
  const lower = full[1];
  return [{ ...lower, teeth: lower.teeth.filter((tooth) => toothInZoom(tooth, zoom)) }];
}

export function perioFocusGridForLayout(
  layout: readonly PerioArchLayout[],
  missing: ReadonlySet<number>,
): PerioFocusGrid {
  const rows: PerioFocusGrid = [];
  for (const arch of layout) {
    for (const part of perioColumnRows(arch)) {
      if (part.kind !== 'sites') continue;
      const row: Array<PerioFocus | null> = [];
      for (const tooth of arch.teeth) {
        for (const site of siteOrder(tooth, part.band)) {
          row.push(missing.has(tooth) ? null : { tooth, site });
        }
      }
      rows.push(row);
    }
  }
  return rows;
}

export type AnatomicalPdBar = {
  site: PerioSiteName;
  x: number;
  width: number;
  y: number;
  height: number;
  depthMm: number;
  band: DepthBand;
};

export type AnatomicalToothOverlay = {
  cejY: number;
  bars: AnatomicalPdBar[];
  gmPoints: string;
  mgjPoints: string;
  connected: boolean;
};

export type AnatomicalGmConnect = {
  leftGmY?: number | null;
  rightGmY?: number | null;
};

function parseFrameTop(viewBox: string): number {
  const parts = viewBox.trim().split(/\s+/);
  const parsed = Number(parts[1]);
  return Number.isFinite(parsed) ? parsed : 0;
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

function gmMetrics(arch: PerioArchName, frame: PerioSilhouetteFrame): { yMin: number; yMax: number; cejY: number; apicalDir: number; pxPerMm: number } {
  const y0 = parseFrameTop(frame.viewBox);
  return {
    yMin: y0 + 1,
    yMax: y0 + frame.height - 1,
    cejY: arch === 'upper' ? y0 + frame.height * 0.56 : y0 + frame.height * 0.44,
    apicalDir: arch === 'upper' ? -1 : 1,
    pxPerMm: (frame.height * 0.48) / 12,
  };
}

export function toothGmY(arch: PerioArchName, frame: PerioSilhouetteFrame, cell: PerioCell | undefined): number | null {
  if (!cell || cell.missing || (cell.recessionMm === null && cell.depthMm === null)) return null;
  const { yMin, yMax, cejY, apicalDir, pxPerMm } = gmMetrics(arch, frame);
  return clamp(cejY + apicalDir * (cell.recessionMm ?? 0) * pxPerMm, yMin, yMax);
}

export function anatomicalToothOverlay(
  tooth: number,
  arch: PerioArchName,
  frame: PerioSilhouetteFrame,
  cells: readonly PerioCell[],
  missing: boolean,
  thresholds: PerioThresholds = DEFAULT_PERIO_THRESHOLDS,
  connect?: AnatomicalGmConnect,
): AnatomicalToothOverlay | null {
  if (missing || cells.length === 0) return null;
  const { yMin, yMax, cejY, apicalDir, pxPerMm } = gmMetrics(arch, frame);
  const slotWidth = frame.width / cells.length;
  const barWidth = Math.max(4, slotWidth * 0.42);

  const bars: AnatomicalPdBar[] = [];
  const gmPointsList: Array<{ x: number; y: number }> = [];
  const mgjCoords: string[] = [];
  let hasGmSignal = false;

  cells.forEach((cell, index) => {
    const cx = slotWidth * (index + 0.5);
    const recession = cell.recessionMm ?? 0;
    const gmY = clamp(cejY + apicalDir * recession * pxPerMm, yMin, yMax);
    if (cell.recessionMm !== null || cell.depthMm !== null) {
      hasGmSignal = true;
      gmPointsList.push({ x: cx, y: gmY });
    }
    if (cell.depthMm !== null && cell.depthMm > 0) {
      const pdEndY = clamp(gmY + apicalDir * cell.depthMm * pxPerMm, yMin, yMax);
      const top = Math.min(gmY, pdEndY);
      const barH = Math.max(1.5, Math.abs(pdEndY - gmY));
      bars.push({
        site: cell.site,
        x: cx - barWidth / 2,
        width: barWidth,
        y: top,
        height: barH,
        depthMm: cell.depthMm,
        band: depthBand(cell.depthMm, thresholds),
      });
    }
    if (cell.mgjMm !== null) {
      const mgjY = clamp(gmY + apicalDir * cell.mgjMm * pxPerMm, yMin, yMax);
      mgjCoords.push(`${cx.toFixed(1)},${mgjY.toFixed(1)}`);
    }
  });

  if (bars.length === 0 && !hasGmSignal && mgjCoords.length === 0) return null;

  let connected = false;
  const gmCoords: string[] = [];
  if (hasGmSignal && gmPointsList.length > 0) {
    if (connect?.leftGmY !== null && connect?.leftGmY !== undefined) {
      const midY = (connect.leftGmY + gmPointsList[0].y) / 2;
      gmCoords.push(`-1.5,${midY.toFixed(1)}`);
      connected = true;
    }
    for (const pt of gmPointsList) {
      gmCoords.push(`${pt.x.toFixed(1)},${pt.y.toFixed(1)}`);
    }
    if (connect?.rightGmY !== null && connect?.rightGmY !== undefined) {
      const midY = (gmPointsList[gmPointsList.length - 1].y + connect.rightGmY) / 2;
      gmCoords.push(`${(frame.width + 1.5).toFixed(1)},${midY.toFixed(1)}`);
      connected = true;
    }
  }

  return {
    cejY,
    bars,
    gmPoints: gmCoords.join(' '),
    mgjPoints: mgjCoords.join(' '),
    connected,
  };
}
