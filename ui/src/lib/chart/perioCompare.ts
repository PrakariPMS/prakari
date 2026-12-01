import type {
  PerioComparedSitePayload,
  PerioComparedToothPayload,
  PerioComparisonCountsPayload,
  PerioComparisonPayload,
  PerioDepthStatePayload,
} from '../api/types.ts';
import { shortDate } from '../time.ts';
import { UNDER_THRESHOLD_LABEL, UNDER_THRESHOLD_MARK, type PerioCell, type PerioSiteName } from './perioGrid.ts';

export const NO_EXAM_TO_COMPARE = 'No perio exam to compare.';
export const NO_PREVIOUS_EXAM_TO_COMPARE = 'No earlier exam with measured values to compare with.';
export const EXAM_IN_ERROR_NOTHING_TO_COMPARE = 'This exam was entered in error; there is nothing to compare.';
export const COMPARE_READ_FAILED = 'The comparison could not be read.';

const MINUS = '−';
const NOT_RECORDED = 'not recorded';
const TOOTH_ABSENT = 'tooth absent';
const TOOTH_CHANGED = 'tooth changed';
const CARRIED_NOTE = 'carried, not remeasured';

export type CompareDates = { shown: string; previous: string };

export type ComparedSites = ReadonlyMap<string, PerioComparedSitePayload>;

export type PreviousFigure = { text: string; carried: boolean };

export type ChangeDirection = 'improved' | 'unchanged' | 'worsened';

export function changeDirection(change: number | null): ChangeDirection | null {
  if (change === null) return null;
  if (change < 0) return 'improved';
  if (change > 0) return 'worsened';
  return 'unchanged';
}

export function directionSymbol(direction: ChangeDirection | null): string {
  if (direction === 'improved') return '↓';
  if (direction === 'worsened') return '↑';
  if (direction === 'unchanged') return '=';
  return '';
}

export function directionWord(direction: ChangeDirection | null): string {
  if (direction === 'improved') return 'improved (shallower)';
  if (direction === 'worsened') return 'worsened (deeper)';
  if (direction === 'unchanged') return 'unchanged (same)';
  return '';
}

export function compareBlock(previousOn: string): string {
  return `Comparing with the ${shortDate(previousOn)} exam. Turn Compare off to enter readings.`;
}

export function compareDates(comparison: PerioComparisonPayload): CompareDates | null {
  if (comparison.previous === null) return null;
  return { shown: comparison.exam_on, previous: comparison.previous.exam_on };
}

export function comparedSites(comparison: PerioComparisonPayload): ComparedSites {
  return new Map(comparison.sites.map((site) => [`${site.tooth}:${site.site}`, site]));
}

export function comparedSite(sites: ComparedSites, tooth: number, site: PerioSiteName): PerioComparedSitePayload | null {
  return sites.get(`${tooth}:${site}`) ?? null;
}

export function countsLine(counts: PerioComparisonCountsPayload): string {
  return `${counts.compared} of ${counts.sites_eligible} sites compared · ${counts.deeper} deeper · ${counts.shallower} shallower · ${counts.unchanged} same`;
}

export function compareLegend(dates: CompareDates): string {
  return `PD mm: ${shortDate(dates.shown)}; under it ${shortDate(dates.previous)}; change; by each tooth number: mean change`;
}

export function toothChange(tenths: number | null): string {
  if (tenths === null) return '';
  const sign = tenths > 0 ? '+' : tenths < 0 ? MINUS : '';
  const absolute = Math.abs(tenths);
  return `${sign}${Math.floor(absolute / 10)}.${absolute % 10}`;
}

export function toothChangeLabel(tooth: PerioComparedToothPayload): string {
  if (tooth.compared === 0) return `Tooth ${tooth.tooth}, no change shown`;
  return `Tooth ${tooth.tooth}, mean probing depth change ${toothChange(tooth.mean_change_tenths)} mm over ${tooth.compared} compared sites`;
}

export function signedChange(change: number | null): string {
  if (change === null) return '';
  if (change > 0) return `+${change}`;
  if (change < 0) return `${MINUS}${-change}`;
  return '0';
}

export function depthWords(state: PerioDepthStatePayload, depthMm: number | null): string {
  switch (state) {
    case 'measured':
      return `${depthMm} mm`;
    case 'under':
      return UNDER_THRESHOLD_LABEL;
    case 'carried':
      return depthMm === null ? `${UNDER_THRESHOLD_LABEL}, ${CARRIED_NOTE}` : `${depthMm} mm ${CARRIED_NOTE}`;
    case 'not_recorded':
      return NOT_RECORDED;
    case 'tooth_absent':
      return TOOTH_ABSENT;
    case 'tooth_differs':
      return TOOTH_CHANGED;
  }
}

export function previousFigure(site: PerioComparedSitePayload): PreviousFigure {
  switch (site.previous_depth_state) {
    case 'measured':
      return { text: String(site.previous_depth_mm), carried: false };
    case 'under':
      return { text: UNDER_THRESHOLD_MARK, carried: false };
    case 'carried':
      return { text: site.previous_depth_mm === null ? UNDER_THRESHOLD_MARK : String(site.previous_depth_mm), carried: true };
    case 'not_recorded':
    case 'tooth_absent':
    case 'tooth_differs':
      return { text: '', carried: false };
  }
}

function changeWords(change: number | null): string {
  if (change === null) return 'unavailable';
  return `${signedChange(change)} mm`;
}

function placeOf(site: PerioComparedSitePayload): string {
  return `Tooth ${site.tooth} ${site.site}`;
}

export function compareCellLabel(site: PerioComparedSitePayload, dates: CompareDates, conditions: readonly string[] = []): string {
  const previous = `${depthWords(site.previous_depth_state, site.previous_depth_mm)} on ${shortDate(dates.previous)}`;
  const shown = `${depthWords(site.depth_state, site.depth_mm)} on ${shortDate(dates.shown)}`;
  const base = [`${placeOf(site)}, probing depth ${previous}`, shown, `change ${changeWords(site.change_mm)}`].join(', ');
  return conditions.length === 0 ? base : `${base}; this exam: ${conditions.join(', ')}`;
}

export function compareStatus(site: PerioComparedSitePayload, dates: CompareDates): string {
  const change = site.change_mm === null ? 'no change shown' : `change ${changeWords(site.change_mm)}`;
  return [
    'Compare',
    `#${site.tooth} ${site.site}`,
    `${shortDate(dates.previous)}: ${depthWords(site.previous_depth_state, site.previous_depth_mm)}`,
    `${shortDate(dates.shown)}: ${depthWords(site.depth_state, site.depth_mm)}`,
    change,
  ].join(' · ');
}

export function cellConditions(cell: PerioCell): string[] {
  const conditions: string[] = [];
  if (cell.bleeding) conditions.push('bleeding');
  if (cell.suppuration) conditions.push('suppuration');
  if (cell.furcation !== null) conditions.push(`furcation ${cell.furcation}`);
  if (cell.mgjMm !== null) conditions.push(`MGJ ${cell.mgjMm} mm`);
  if (cell.mucogingivalDefect) conditions.push('mucogingival defect');
  return conditions;
}
