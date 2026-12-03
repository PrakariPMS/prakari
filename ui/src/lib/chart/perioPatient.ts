import type {
  PerioComparisonPayload,
  PerioMaintenanceStatusPayload,
  PerioSiteReadingPayload,
  PerioToothReadingPayload,
} from '../api/types.ts';
import {
  DEFAULT_PERIO_THRESHOLDS,
  depthBand,
  mobilityOf,
  perioCell,
  siteOrder,
  type DepthBand,
  type PerioThresholds,
} from './perioGrid.ts';
import { romanStage } from './perioSummary.ts';

export type GumHealthSummary = {
  measuredCount: number;
  healthyCount: number;
  watchCount: number;
  deepCount: number;
  healthyPct: number;
  watchPct: number;
  deepPct: number;
  bleedingCount: number;
  bleedingPctTenths: number | null;
  plaqueCount: number;
  calculusCount: number;
  worstDepthMm: number | null;
};

export type FocusRegionId =
  | 'upper-right-back'
  | 'upper-front'
  | 'upper-left-back'
  | 'lower-left-back'
  | 'lower-front'
  | 'lower-right-back';

export type PatientFocusArea = {
  id: FocusRegionId;
  label: string;
  teeth: number[];
  teethRange: string;
  primaryTooth: number;
  worstDepthMm: number | null;
  watchCount: number;
  deepCount: number;
  bleedingCount: number;
  buildupCount: number;
  dominantSide: 'cheek' | 'tongue' | 'both' | null;
  severity: 'alert' | 'warn' | 'bleeding';
  summary: string;
};

export type ToothPatientDetail = {
  tooth: number;
  friendlyName: string;
  missing: boolean;
  worstDepthMm: number | null;
  worstSide: 'cheek' | 'tongue' | null;
  band: DepthBand;
  statusHeadline: string;
  cheekDepths: Array<{ site: string; depthMm: number | null; underThreshold: boolean; bleeding: boolean }>;
  tongueDepths: Array<{ site: string; depthMm: number | null; underThreshold: boolean; bleeding: boolean }>;
  findings: string[];
};

export type PatientProgressSummary = {
  previousDate: string;
  currentDate: string;
  improvedSites: number;
  worsenedSites: number;
  unchangedSites: number;
  comparedSites: number;
  previousBleedingPctTenths: number | null;
  currentBleedingPctTenths: number | null;
  headline: string;
};

const REGIONS: readonly { id: FocusRegionId; label: string; teeth: readonly number[] }[] = [
  { id: 'upper-right-back', label: 'Upper back right', teeth: [1, 2, 3, 4, 5] },
  { id: 'upper-front', label: 'Upper front', teeth: [6, 7, 8, 9, 10, 11] },
  { id: 'upper-left-back', label: 'Upper back left', teeth: [12, 13, 14, 15, 16] },
  { id: 'lower-left-back', label: 'Lower back left', teeth: [17, 18, 19, 20, 21] },
  { id: 'lower-front', label: 'Lower front', teeth: [22, 23, 24, 25, 26, 27] },
  { id: 'lower-right-back', label: 'Lower back right', teeth: [28, 29, 30, 31, 32] },
];

const TOOTH_POSITION_NAMES = [
  'front incisor',
  'side incisor',
  'canine',
  'first premolar',
  'second premolar',
  'first molar',
  'second molar',
  'wisdom tooth',
] as const;

export function friendlyToothName(tooth: number): string {
  if (tooth < 1 || tooth > 32) return `Tooth #${tooth}`;
  let quadrant: string;
  let offsetFromMidline: number;
  if (tooth <= 8) {
    quadrant = 'Upper right';
    offsetFromMidline = 8 - tooth;
  } else if (tooth <= 16) {
    quadrant = 'Upper left';
    offsetFromMidline = tooth - 9;
  } else if (tooth <= 24) {
    quadrant = 'Lower left';
    offsetFromMidline = 24 - tooth;
  } else {
    quadrant = 'Lower right';
    offsetFromMidline = tooth - 25;
  }
  const kind = TOOTH_POSITION_NAMES[offsetFromMidline] ?? 'tooth';
  return `${quadrant} ${kind} (#${tooth})`;
}

export function formatTenthsPercent(tenths: number | null): string {
  if (tenths === null) return '—';
  const rounded = Math.round(tenths / 10);
  if (tenths > 0 && rounded === 0) return '<1%';
  return `${rounded}%`;
}

export function gumHealthSummary(
  readings: readonly PerioSiteReadingPayload[],
  absentTeeth: readonly number[],
  thresholds: PerioThresholds = DEFAULT_PERIO_THRESHOLDS,
): GumHealthSummary {
  const missing = new Set(absentTeeth);
  let healthyCount = 0;
  let watchCount = 0;
  let deepCount = 0;
  let bleedingCount = 0;
  let plaqueCount = 0;
  let calculusCount = 0;
  let worstDepthMm: number | null = null;
  let assessedForBleeding = 0;

  for (const reading of readings) {
    if (missing.has(reading.tooth)) continue;
    if (reading.depth_provenance === 'carried' && reading.bleeding_provenance === 'carried') continue;
    const isMeasured =
      reading.depth_provenance !== 'carried' && (reading.depth_mm !== null || reading.under_threshold === true);
    if (isMeasured) {
      assessedForBleeding += 1;
      if (reading.depth_mm === null) {
        healthyCount += 1;
      } else {
        if (worstDepthMm === null || reading.depth_mm > worstDepthMm) worstDepthMm = reading.depth_mm;
        const band = depthBand(reading.depth_mm, thresholds);
        if (band === 'alert') deepCount += 1;
        else if (band === 'warn') watchCount += 1;
        else healthyCount += 1;
      }
    }
    if (reading.bleeding && reading.bleeding_provenance !== 'carried') bleedingCount += 1;
    if (reading.plaque) plaqueCount += 1;
    if (reading.calculus) calculusCount += 1;
  }

  const measuredCount = healthyCount + watchCount + deepCount;
  const healthyPct = measuredCount === 0 ? 0 : Math.round((healthyCount / measuredCount) * 100);
  const deepPct = measuredCount === 0 ? 0 : Math.round((deepCount / measuredCount) * 100);
  const watchPct = measuredCount === 0 ? 0 : Math.max(0, 100 - healthyPct - deepPct);
  const bleedingDenom = Math.max(assessedForBleeding, bleedingCount);
  const bleedingPctTenths = bleedingDenom === 0 ? null : Math.round((bleedingCount * 1000) / bleedingDenom);

  return {
    measuredCount,
    healthyCount,
    watchCount,
    deepCount,
    healthyPct,
    watchPct,
    deepPct,
    bleedingCount,
    bleedingPctTenths,
    plaqueCount,
    calculusCount,
    worstDepthMm,
  };
}

function formatTeethRange(teeth: readonly number[]): string {
  if (teeth.length === 0) return '';
  if (teeth.length === 1) return `#${teeth[0]}`;
  const sorted = [...teeth].sort((a, b) => a - b);
  return `#${sorted[0]}–#${sorted[sorted.length - 1]}`;
}

function isBuccalSite(site: string): boolean {
  return site === 'DB' || site === 'B' || site === 'MB';
}

export function focusAreas(
  readings: readonly PerioSiteReadingPayload[],
  absentTeeth: readonly number[],
  thresholds: PerioThresholds = DEFAULT_PERIO_THRESHOLDS,
): PatientFocusArea[] {
  const missing = new Set(absentTeeth);
  const areas: PatientFocusArea[] = [];

  for (const region of REGIONS) {
    const regionTeeth = new Set(region.teeth);
    const affectedTeeth = new Set<number>();
    const toothScore = new Map<number, number>();
    let worstDepthMm: number | null = null;
    let watchCount = 0;
    let deepCount = 0;
    let bleedingCount = 0;
    let buildupCount = 0;
    let cheekHits = 0;
    let tongueHits = 0;

    for (const reading of readings) {
      if (missing.has(reading.tooth) || !regionTeeth.has(reading.tooth)) continue;
      if (reading.depth_provenance === 'carried' && reading.bleeding_provenance === 'carried') continue;
      const depth = reading.depth_provenance === 'carried' ? null : reading.depth_mm;
      const band = depthBand(depth, thresholds);
      const bleeding = reading.bleeding && reading.bleeding_provenance !== 'carried';
      const buildup = Boolean(reading.plaque || reading.calculus);

      if (band === 'alert') deepCount += 1;
      else if (band === 'warn') watchCount += 1;
      if (bleeding) bleedingCount += 1;
      if (buildup) buildupCount += 1;

      if (band === 'alert' || band === 'warn' || bleeding) {
        affectedTeeth.add(reading.tooth);
        if (depth !== null && (worstDepthMm === null || depth > worstDepthMm)) worstDepthMm = depth;
        if (isBuccalSite(reading.site)) cheekHits += 1;
        else tongueHits += 1;
        const weight = (band === 'alert' ? 100 : band === 'warn' ? 20 : 0) + (depth ?? 0) + (bleeding ? 5 : 0);
        toothScore.set(reading.tooth, (toothScore.get(reading.tooth) ?? 0) + weight);
      }
    }

    if (affectedTeeth.size === 0) continue;
    const teethList = [...affectedTeeth].sort((a, b) => a - b);
    const primaryTooth = [...toothScore.entries()].sort((a, b) => b[1] - a[1] || a[0] - b[0])[0]?.[0] ?? teethList[0];
    const severity: PatientFocusArea['severity'] =
      deepCount > 0 ? 'alert' : watchCount > 0 ? 'warn' : 'bleeding';
    const dominantSide: PatientFocusArea['dominantSide'] =
      cheekHits > 0 && tongueHits > 0
        ? 'both'
        : cheekHits > 0
          ? 'cheek'
          : tongueHits > 0
            ? 'tongue'
            : null;

    const parts: string[] = [];
    if (deepCount > 0 && worstDepthMm !== null) parts.push(`deep pockets up to ${worstDepthMm} mm`);
    else if (watchCount > 0 && worstDepthMm !== null) parts.push(`pockets up to ${worstDepthMm} mm`);
    if (bleedingCount > 0) parts.push('bleeding');
    if (buildupCount > 0) parts.push('buildup');
    if (dominantSide === 'tongue') parts.push('tongue side');
    else if (dominantSide === 'cheek') parts.push('cheek side');

    areas.push({
      id: region.id,
      label: region.label,
      teeth: teethList,
      teethRange: formatTeethRange(teethList),
      primaryTooth,
      worstDepthMm,
      watchCount,
      deepCount,
      bleedingCount,
      buildupCount,
      dominantSide,
      severity,
      summary: parts.join(' · '),
    });
  }

  return areas
    .sort((a, b) => {
      const rank = (s: PatientFocusArea['severity']) => (s === 'alert' ? 0 : s === 'warn' ? 1 : 2);
      return (
        rank(a.severity) - rank(b.severity) ||
        (b.worstDepthMm ?? 0) - (a.worstDepthMm ?? 0) ||
        b.bleedingCount - a.bleedingCount
      );
    })
    .slice(0, 4);
}

export function plainStageSummary(stage: number | null, grade: string | null): string | null {
  if (stage === null) return null;
  const stageDescriptions: Record<number, string> = {
    1: 'Early gum disease with minimal support loss — responds well to thorough cleaning and daily home care.',
    2: 'Moderate gum disease with early support loss — targeted cleaning and regular maintenance help keep gums stable.',
    3: 'Advanced gum disease with deeper pockets — periodontal treatment and closer maintenance visits protect tooth support.',
    4: 'Severe gum disease affecting tooth support — coordinated periodontal care helps protect long-term stability.',
  };
  const gradeDescriptions: Record<string, string> = {
    A: 'Slow expected progression.',
    B: 'Moderate expected progression.',
    C: 'Faster progression risk — closer follow-up recommended.',
  };
  const base = stageDescriptions[stage] ?? 'Periodontal condition recorded by your care team.';
  const gradeNote = grade !== null && gradeDescriptions[grade] ? ` ${gradeDescriptions[grade]}` : '';
  const heading = grade !== null ? `Stage ${romanStage(stage)}, Grade ${grade}` : `Stage ${romanStage(stage)}`;
  return `${heading}: ${base}${gradeNote}`;
}

export function toothPatientDetail(
  tooth: number,
  readings: readonly PerioSiteReadingPayload[],
  absentTeeth: readonly number[],
  mobilityRows: readonly PerioToothReadingPayload[],
  thresholds: PerioThresholds = DEFAULT_PERIO_THRESHOLDS,
): ToothPatientDetail {
  const missing = new Set(absentTeeth);
  const friendlyName = friendlyToothName(tooth);
  if (missing.has(tooth)) {
    return {
      tooth,
      friendlyName,
      missing: true,
      worstDepthMm: null,
      worstSide: null,
      band: 'empty',
      statusHeadline: 'No gum measurements on this tooth',
      cheekDepths: [],
      tongueDepths: [],
      findings: ['This tooth is recorded as absent or has no periodontal measurements on this exam.'],
    };
  }

  const buccalCells = siteOrder(tooth, 'buccal').map((site) => perioCell(tooth, site, missing, readings));
  const lingualCells = siteOrder(tooth, 'lingual').map((site) => perioCell(tooth, site, missing, readings));
  const allCells = [...buccalCells, ...lingualCells];

  let worstDepthMm: number | null = null;
  let worstSide: 'cheek' | 'tongue' | null = null;
  let bleedingSpots = 0;
  let suppurationSpots = 0;
  let maxRecession: number | null = null;
  let maxFurcation: number | null = null;
  let cheekBuildup = false;
  let tongueBuildup = false;
  let measuredAny = false;

  for (const cell of allCells) {
    const isCheek = isBuccalSite(cell.site);
    if (cell.depthMm !== null) {
      measuredAny = true;
      if (worstDepthMm === null || cell.depthMm > worstDepthMm) {
        worstDepthMm = cell.depthMm;
        worstSide = isCheek ? 'cheek' : 'tongue';
      }
    } else if (cell.underThreshold) {
      measuredAny = true;
    }
    if (cell.bleeding) bleedingSpots += 1;
    if (cell.suppuration) suppurationSpots += 1;
    if (cell.recessionMm !== null && cell.recessionMm > 0 && (maxRecession === null || cell.recessionMm > maxRecession)) {
      maxRecession = cell.recessionMm;
    }
    if (cell.furcation !== null && cell.furcation > 0 && (maxFurcation === null || cell.furcation > maxFurcation)) {
      maxFurcation = cell.furcation;
    }
    if (cell.plaque || cell.calculus) {
      if (isCheek) cheekBuildup = true;
      else tongueBuildup = true;
    }
  }

  const band = worstDepthMm !== null ? depthBand(worstDepthMm, thresholds) : measuredAny ? 'neutral' : 'empty';
  const statusHeadline =
    band === 'alert'
      ? `Deep gum pocket (${worstDepthMm} mm) — needs targeted care`
      : band === 'warn'
        ? `Area to watch (${worstDepthMm} mm pocket)`
        : band === 'neutral'
          ? bleedingSpots > 0
            ? 'Healthy pocket depth with gum bleeding'
            : 'Healthy gum measurements'
          : 'Not measured on this exam';

  const findings: string[] = [];
  if (band === 'alert' && worstDepthMm !== null) {
    findings.push(
      `Deepest pocket is ${worstDepthMm} mm on the ${worstSide ?? 'cheek'} side (healthy gums measure 1–${thresholds.warnMm - 1} mm). Deep spaces are hard for a toothbrush or floss to reach alone.`,
    );
  } else if (band === 'warn' && worstDepthMm !== null) {
    findings.push(
      `Deepest pocket is ${worstDepthMm} mm on the ${worstSide ?? 'cheek'} side — slightly deeper than the healthy 1–${thresholds.warnMm - 1} mm range.`,
    );
  }
  if (bleedingSpots > 0) {
    findings.push(
      `Gums bled in ${bleedingSpots} of 6 measured ${bleedingSpots === 1 ? 'spot' : 'spots'} — a sign of active gum inflammation.`,
    );
  }
  if (suppurationSpots > 0) {
    findings.push('Fluid or signs of active infection were noted around this tooth.');
  }
  if (maxRecession !== null) {
    findings.push(`Gumline has pulled back up to ${maxRecession} mm, exposing part of the tooth root.`);
  }
  if (cheekBuildup || tongueBuildup) {
    const where =
      cheekBuildup && tongueBuildup
        ? 'cheek and tongue sides'
        : cheekBuildup
          ? 'cheek side'
          : 'tongue side';
    findings.push(`Plaque or tartar buildup noted on the ${where} — focus gentle brushing and flossing here.`);
  }
  const mobility = mobilityOf(mobilityRows, tooth);
  if (mobility !== null && mobility > 0) {
    const mobWords: Record<number, string> = {
      1: 'Slight tooth movement noted during exam.',
      2: 'Noticeable tooth movement noted during exam.',
      3: 'Significant looseness noted in this tooth.',
    };
    findings.push(mobWords[mobility] ?? `Tooth mobility level ${mobility} noted.`);
  }
  if (maxFurcation !== null) {
    findings.push(`Pocket reaches the area where the roots branch (grade ${maxFurcation}).`);
  }
  if (findings.length === 0 && measuredAny) {
    findings.push(`All measured spots around this tooth are in the healthy 1–${thresholds.warnMm - 1} mm range with no bleeding.`);
  }

  return {
    tooth,
    friendlyName,
    missing: false,
    worstDepthMm,
    worstSide,
    band,
    statusHeadline,
    cheekDepths: buccalCells.map((cell) => ({
      site: cell.site,
      depthMm: cell.depthMm,
      underThreshold: cell.underThreshold,
      bleeding: cell.bleeding,
    })),
    tongueDepths: lingualCells.map((cell) => ({
      site: cell.site,
      depthMm: cell.depthMm,
      underThreshold: cell.underThreshold,
      bleeding: cell.bleeding,
    })),
    findings,
  };
}

export function homeCareTips(
  readings: readonly PerioSiteReadingPayload[],
  absentTeeth: readonly number[],
  thresholds: PerioThresholds = DEFAULT_PERIO_THRESHOLDS,
): string[] {
  const missing = new Set(absentTeeth);
  let tongueBuildup = 0;
  let cheekBuildup = 0;
  let backPockets = 0;
  let frontBleeding = 0;
  const backTeeth = new Set([1, 2, 3, 4, 5, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 28, 29, 30, 31, 32]);

  for (const r of readings) {
    if (missing.has(r.tooth)) continue;
    const isCheek = isBuccalSite(r.site);
    if (r.plaque || r.calculus) {
      if (isCheek) cheekBuildup += 1;
      else tongueBuildup += 1;
    }
    if (backTeeth.has(r.tooth) && r.depth_mm !== null && r.depth_mm >= thresholds.warnMm) backPockets += 1;
    if (!backTeeth.has(r.tooth) && r.bleeding) frontBleeding += 1;
  }

  const tips: string[] = [];
  if (tongueBuildup > 0) {
    tips.push('Spend extra time along the inside (tongue side) gumline where buildup tends to collect.');
  } else if (cheekBuildup > 0) {
    tips.push('Angle your toothbrush bristles gently toward the cheek-side gumline to clear plaque.');
  }
  if (backPockets > 0) {
    tips.push('Clean carefully around the back molars with floss or interdental brushes each day.');
  }
  if (frontBleeding > 0) {
    tips.push('Gentle daily flossing around bleeding areas helps calm gum inflammation within 1–2 weeks.');
  }
  if (tips.length === 0) {
    tips.push('Keep up gentle twice-daily brushing along the gumline and daily cleaning between teeth.');
  }
  return tips;
}

export function patientProgressSummary(
  comparison: PerioComparisonPayload,
  previousDate: string,
  currentDate: string,
  bleeding?: { previousPctTenths: number | null; currentPctTenths: number | null },
): PatientProgressSummary {
  const improvedSites = comparison.counts.shallower;
  const worsenedSites = comparison.counts.deeper;
  const unchangedSites = comparison.counts.unchanged;
  const comparedSites = comparison.counts.compared;
  const previousBleedingPctTenths = bleeding?.previousPctTenths ?? null;
  const currentBleedingPctTenths = bleeding?.currentPctTenths ?? null;

  const parts: string[] = [];
  if (improvedSites > 0) parts.push(`${improvedSites} ${improvedSites === 1 ? 'pocket' : 'pockets'} shrank`);
  if (worsenedSites > 0) parts.push(`${worsenedSites} deepened`);
  if (improvedSites === 0 && worsenedSites === 0 && comparedSites > 0) {
    parts.push(`all ${comparedSites} compared spots stayed stable`);
  }

  if (previousBleedingPctTenths !== null && currentBleedingPctTenths !== null) {
    const prevStr = formatTenthsPercent(previousBleedingPctTenths);
    const currStr = formatTenthsPercent(currentBleedingPctTenths);
    if (currentBleedingPctTenths < previousBleedingPctTenths) {
      parts.push(`bleeding dropped from ${prevStr} to ${currStr}`);
    } else if (currentBleedingPctTenths > previousBleedingPctTenths) {
      parts.push(`bleeding rose from ${prevStr} to ${currStr}`);
    }
  }

  const headline =
    parts.length === 0
      ? `Comparing ${currentDate} with ${previousDate}.`
      : `Since ${previousDate}: ${parts.join(', ')}.`;

  return {
    previousDate,
    currentDate,
    improvedSites,
    worsenedSites,
    unchangedSites,
    comparedSites,
    previousBleedingPctTenths,
    currentBleedingPctTenths,
    headline,
  };
}

export function maintenanceCadenceLine(maintenance: PerioMaintenanceStatusPayload | null): string | null {
  if (maintenance === null || !maintenance.active_perio) return null;
  return `Recommended gum maintenance visits: every ${maintenance.recall_default_months} months to help keep pockets stable.`;
}
