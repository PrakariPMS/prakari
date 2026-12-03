import type { PerioCoveragePayload, SummaryPerioExamPayload, SummaryWorstSitePayload } from '../api/types.ts';

export const NO_PERIO_EXAM = 'No perio exam recorded.';
export const PERIO_NOT_AVAILABLE = 'Perio summary is not available.';

export type PerioFigures = {
  examId: string;
  examOn: string;
  worstDepthMm: number | null;
  worstSite: string | null;
  worstCalMm: number | null;
  worstCalSite: string | null;
  bleedingSites: number;
  plaqueSites: number;
  plaqueTenths: number | null;
  calculusSites: number;
  calculusTenths: number | null;
  sitesAssessed: number;
  sitesEligible: number;
  bleedingTenths: number | null;
  coverage: PerioCoveragePayload;
  worstMobility: number | null;
  mobilityTeeth: number[];
  worstFurcation: number | null;
  furcationSites: string[];
  stage: number | null;
  grade: string | null;
};

function siteName(site: SummaryWorstSitePayload | null): string | null {
  return site === null ? null : `#${site.tooth} ${site.site}`;
}

export function summaryFigures(exams: readonly SummaryPerioExamPayload[]): PerioFigures[] {
  return exams.map((exam) => ({
    examId: exam.id,
    examOn: exam.exam_on,
    worstDepthMm: exam.worst_depth_mm,
    worstSite: siteName(exam.worst_site),
    worstCalMm: exam.worst_cal_mm,
    worstCalSite: siteName(exam.worst_cal_site),
    bleedingSites: exam.bleeding_sites,
    plaqueSites: exam.plaque_sites,
    plaqueTenths: exam.plaque_pct_tenths,
    calculusSites: exam.calculus_sites,
    calculusTenths: exam.calculus_pct_tenths,
    sitesAssessed: exam.sites_assessed,
    sitesEligible: exam.sites_eligible,
    bleedingTenths: exam.bleeding_pct_tenths,
    coverage: exam.coverage,
    worstMobility: exam.worst_mobility,
    mobilityTeeth: exam.mobility_teeth,
    worstFurcation: exam.worst_furcation,
    furcationSites: exam.furcation_sites.map((site) => `#${site.tooth} ${site.site}`),
    stage: exam.stage,
    grade: exam.grade,
  }));
}

const ROMAN_STAGES = ['I', 'II', 'III', 'IV'];
const FACT_SEPARATOR = ' · ';

export function romanStage(stage: number): string {
  return ROMAN_STAGES[stage - 1] ?? String(stage);
}

export function perioFacts(exams: readonly PerioFigures[]): string | null {
  const latest = exams[0];
  if (latest === undefined) return null;
  const staged = exams.find((exam) => exam.stage !== null);
  const parts: string[] = [];
  if (latest.worstMobility !== null) {
    parts.push(`Mobility ${latest.worstMobility}`, latest.mobilityTeeth.map((tooth) => `#${tooth}`).join(', '));
  }
  if (latest.worstFurcation !== null) parts.push(`Furcation ${latest.worstFurcation}`, latest.furcationSites.join(', '));
  if (staged !== undefined && staged.stage !== null) {
    const dated = staged === latest ? '' : ` (${staged.examOn})`;
    parts.push(`Stage ${romanStage(staged.stage)}${staged.grade === null ? dated : ''}`);
    if (staged.grade !== null) parts.push(`Grade ${staged.grade}${dated}`);
  }
  return parts.length === 0 ? null : parts.join(FACT_SEPARATOR);
}

const TENTHS_PER_PERCENT = 10;
const NO_SCORE = '–';

export function percentScore(tenths: number | null): string {
  if (tenths === null) return NO_SCORE;
  return `${Math.trunc(tenths / TENTHS_PER_PERCENT)}.${tenths % TENTHS_PER_PERCENT}%`;
}

export function bleedingScore(figures: PerioFigures): string {
  return percentScore(figures.bleedingTenths);
}

export function plaqueScore(figures: PerioFigures): string {
  return percentScore(figures.plaqueTenths);
}

export function calculusScore(figures: PerioFigures): string {
  return percentScore(figures.calculusTenths);
}

export function siteCountDetail(count: number, assessed: number): string {
  const denom = Math.max(assessed, count);
  return `${count}/${denom} sites`;
}

export function bleedingDetail(figures: PerioFigures): string {
  const counts = `${figures.bleedingSites}/${figures.sitesAssessed} probed sites`;
  return figures.coverage === 'partial' ? `${counts}${FACT_SEPARATOR}partial` : counts;
}

export function sparkPoints(values: readonly (number | null)[], width: number, height: number, ceiling: number): string {
  if (values.length === 0) return '';
  const step = values.length === 1 ? 0 : width / (values.length - 1);
  const top = Math.max(ceiling, 1);
  return values
    .flatMap((value, index) => {
      if (value === null) return [];
      const x = values.length === 1 ? width / 2 : index * step;
      const y = height - (Math.min(value, top) / top) * height;
      return [`${Math.round(x * 10) / 10},${Math.round(y * 10) / 10}`];
    })
    .join(' ');
}
