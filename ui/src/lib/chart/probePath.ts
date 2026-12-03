import type { PerioSiteReadingPayload } from '../api/types.ts';
import { sitesFor, type PerioBand, type PerioSiteName } from './perioGrid.ts';
import type { PerioEntry } from './quickLine.ts';

export type ProbeSite = { tooth: number; site: PerioSiteName };

export type ProbeStep = 'depth' | 'recession';

export type ProbeState = {
  target: ProbeSite;
  step: ProbeStep;
  negative: boolean;
  last: ProbeSite | null;
  ended: boolean;
};

export type ProbePass = { band: PerioBand; first: number; last: number };

export type ProbeScriptId = 'standard' | 'arch_bl' | 'quadrant' | 'custom';

export type ProbeScript = {
  id: ProbeScriptId;
  customPasses?: readonly ProbePass[];
};

export type ProbeContext = {
  skipped: ReadonlySet<number>;
  alternate: boolean;
  reversed: boolean;
  script?: ProbeScript | ProbeScriptId;
};

export type ProbePost =
  | { part: 'depth'; tooth: number; site: PerioSiteName; mm: number }
  | { part: 'under'; tooth: number; site: PerioSiteName }
  | { part: 'recession'; tooth: number; site: PerioSiteName; mm: number }
  | {
      part: 'bleeding' | 'suppuration' | 'mucogingival_defect' | 'plaque' | 'calculus';
      tooth: number;
      site: PerioSiteName;
    };

export type ProbeOutcome = {
  state: ProbeState;
  reversed: boolean;
  post: ProbePost | null;
  leave: boolean;
  handled: boolean;
};

export const STANDARD_PASSES: readonly ProbePass[] = [
  { band: 'buccal', first: 1, last: 16 },
  { band: 'lingual', first: 16, last: 1 },
  { band: 'lingual', first: 17, last: 32 },
  { band: 'buccal', first: 32, last: 17 },
];

export const ARCH_BL_PASSES: readonly ProbePass[] = [
  { band: 'buccal', first: 1, last: 16 },
  { band: 'lingual', first: 1, last: 16 },
  { band: 'buccal', first: 32, last: 17 },
  { band: 'lingual', first: 32, last: 17 },
];

export const QUADRANT_PASSES: readonly ProbePass[] = [
  { band: 'buccal', first: 1, last: 8 },
  { band: 'lingual', first: 8, last: 1 },
  { band: 'buccal', first: 9, last: 16 },
  { band: 'lingual', first: 16, last: 9 },
  { band: 'buccal', first: 17, last: 24 },
  { band: 'lingual', first: 24, last: 17 },
  { band: 'buccal', first: 25, last: 32 },
  { band: 'lingual', first: 32, last: 25 },
];

export const PROBE_SCRIPTS: readonly { id: ProbeScriptId; label: string }[] = [
  { id: 'standard', label: 'Standard full-mouth' },
  { id: 'arch_bl', label: 'Arch buccal then lingual' },
  { id: 'quadrant', label: 'Quadrant by quadrant' },
  { id: 'custom', label: 'Custom sequence' },
];

const UPPER_RIGHT_LAST = 8;
const UPPER_LEFT_LAST = 16;
const LOWER_LEFT_LAST = 24;
export const PAST_EXAM_REFUSAL = 'A past perio exam is read-only. Choose the new exam to enter readings.';
export const FINISHED_EXAM_REFUSAL = 'This exam is finished. Revise it with a reason.';
const DIGIT = /^[0-9]$/;
const DIRECTION_ARROWS = { forward: '→', reversed: '←' } as const;

function towardMidline(tooth: number, ascending: boolean): boolean {
  if (tooth <= UPPER_RIGHT_LAST) return ascending;
  if (tooth <= UPPER_LEFT_LAST) return !ascending;
  if (tooth <= LOWER_LEFT_LAST) return ascending;
  return !ascending;
}

export function isValidProbePass(pass: ProbePass): boolean {
  if (pass.band !== 'buccal' && pass.band !== 'lingual') return false;
  if (!Number.isInteger(pass.first) || !Number.isInteger(pass.last)) return false;
  if (pass.first < 1 || pass.first > 32 || pass.last < 1 || pass.last > 32) return false;
  const sameArch = (pass.first <= 16 && pass.last <= 16) || (pass.first >= 17 && pass.last >= 17);
  return sameArch;
}

export function passesForScript(script: ProbeScript | ProbeScriptId = 'standard'): readonly ProbePass[] {
  const id: ProbeScriptId = typeof script === 'string' ? script : script.id;
  if (id === 'arch_bl') return ARCH_BL_PASSES;
  if (id === 'quadrant') return QUADRANT_PASSES;
  if (id === 'custom' && typeof script !== 'string' && script.customPasses && script.customPasses.length > 0) {
    const valid = script.customPasses.filter(isValidProbePass);
    if (valid.length > 0) return valid;
  }
  return STANDARD_PASSES;
}

export function formatPassLabel(pass: ProbePass): string {
  const arch = pass.first <= 16 ? 'Upper' : 'Lower';
  return `${arch} ${pass.band} ${pass.first}→${pass.last}`;
}

function buildPath(passes: readonly ProbePass[]): readonly ProbeSite[] {
  const path: ProbeSite[] = [];
  const seen = new Set<string>();
  for (const pass of passes) {
    const ascending = pass.first <= pass.last;
    const step = ascending ? 1 : -1;
    for (let tooth = pass.first; tooth !== pass.last + step; tooth += step) {
      const sites = sitesFor(pass.band);
      const ordered = towardMidline(tooth, ascending) ? sites : [...sites].reverse();
      for (const site of ordered) {
        const k = `${tooth}:${site}`;
        if (!seen.has(k)) {
          seen.add(k);
          path.push({ tooth, site });
        }
      }
    }
  }
  return path;
}

const STANDARD_FULL_PATH = buildPath(STANDARD_PASSES);
const ARCH_BL_FULL_PATH = buildPath(ARCH_BL_PASSES);
const QUADRANT_FULL_PATH = buildPath(QUADRANT_PASSES);

function fullPathFor(script: ProbeScript | ProbeScriptId = 'standard'): readonly ProbeSite[] {
  const id: ProbeScriptId = typeof script === 'string' ? script : script.id;
  if (id === 'standard') return STANDARD_FULL_PATH;
  if (id === 'arch_bl') return ARCH_BL_FULL_PATH;
  if (id === 'quadrant') return QUADRANT_FULL_PATH;
  return buildPath(passesForScript(script));
}

function key(site: ProbeSite): string {
  return `${site.tooth}:${site.site}`;
}

export function probePath(
  skipped: ReadonlySet<number>,
  script: ProbeScript | ProbeScriptId = 'standard',
): ProbeSite[] {
  return fullPathFor(script).filter((site) => !skipped.has(site.tooth));
}

export function skippedTeeth(
  absent: readonly number[],
  implants: readonly number[],
  skipImplants: boolean,
): Set<number> {
  return new Set(skipImplants ? [...absent, ...implants] : absent);
}

export function nextSite(
  from: ProbeSite,
  skipped: ReadonlySet<number>,
  reversed: boolean,
  script: ProbeScript | ProbeScriptId = 'standard',
): ProbeSite | null {
  const path = fullPathFor(script);
  const start = path.findIndex((site) => site.tooth === from.tooth && site.site === from.site);
  if (start === -1) return null;
  const step = reversed ? -1 : 1;
  for (let index = start + step; index >= 0 && index < path.length; index += step) {
    const site = path[index];
    if (!skipped.has(site.tooth)) return site;
  }
  return null;
}

export function previousSite(
  from: ProbeSite,
  skipped: ReadonlySet<number>,
  reversed: boolean,
  script: ProbeScript | ProbeScriptId = 'standard',
): ProbeSite | null {
  return nextSite(from, skipped, !reversed, script);
}

export function upcomingSite(
  state: ProbeState,
  skipped: ReadonlySet<number>,
  reversed: boolean,
  script: ProbeScript | ProbeScriptId = 'standard',
): ProbeSite | null {
  if (state.ended) return null;
  return nextSite(state.target, skipped, reversed, script);
}

export function resumeSite(
  state: ProbeState | null,
  readings: readonly Pick<PerioSiteReadingPayload, 'tooth' | 'site' | 'depth_mm' | 'under_threshold' | 'depth_provenance'>[],
  skipped: ReadonlySet<number>,
  script: ProbeScript | ProbeScriptId = 'standard',
): ProbeSite | null {
  if (state?.last && !skipped.has(state.last.tooth)) return state.last;
  const measured = new Set<string>();
  for (const reading of readings) {
    if ((reading.depth_mm !== null || reading.under_threshold) && reading.depth_provenance !== 'carried') {
      measured.add(`${reading.tooth}:${reading.site}`);
    }
  }
  const activePath = probePath(skipped, script);
  let lastMeasured: ProbeSite | null = null;
  for (const site of activePath) {
    if (measured.has(key(site))) lastMeasured = site;
  }
  return lastMeasured ?? activePath[0] ?? null;
}

export function probeCueText(
  current: ProbeSite | null,
  next: ProbeSite | null,
  reversed: boolean,
  ended = false,
): string {
  if (current === null) return '';
  const arrow = reversed ? DIRECTION_ARROWS.reversed : DIRECTION_ARROWS.forward;
  const currentLabel = `Current #${current.tooth} ${current.site}`;
  if (ended || next === null) return `${currentLabel} ${arrow} End of path`;
  return `${currentLabel} ${arrow} Next #${next.tooth} ${next.site}`;
}

export function focusProbe(state: ProbeState | null, site: ProbeSite): ProbeState {
  if (state !== null && key(state.target) === key(site)) return state;
  return { target: site, step: 'depth', negative: false, last: state?.last ?? null, ended: false };
}

export function jumpTarget(tooth: number, site: PerioSiteName, skipped: ReadonlySet<number>): ProbeSite | null {
  return skipped.has(tooth) ? null : { tooth, site };
}

export function probeStatus(state: ProbeState, reversed: boolean, block: string): string {
  const place = `#${state.target.tooth} ${state.target.site}`;
  if (block !== '') return `Probe · ${place} · ${block} · Esc ends`;
  const arrow = reversed ? DIRECTION_ARROWS.reversed : DIRECTION_ARROWS.forward;
  const recession = state.negative ? 'recession -' : 'recession';
  const step = state.ended ? 'end of path' : state.step === 'recession' ? recession : 'depth';
  return `Probe · ${place} · ${step} · ${arrow} · Esc ends`;
}

function advanced(state: ProbeState, context: ProbeContext): ProbeState {
  const next = nextSite(state.target, context.skipped, context.reversed, context.script);
  if (next === null) return { ...state, step: 'depth', negative: false, ended: true };
  return { ...state, target: next, step: 'depth', negative: false, ended: false };
}

function afterReading(state: ProbeState, context: ProbeContext, posted: ProbeSite): ProbeState {
  const marked = { ...state, last: posted };
  if (!context.alternate) return advanced(marked, context);
  return { ...marked, step: 'recession', negative: false };
}

function result(state: ProbeState, context: ProbeContext, extra: Partial<ProbeOutcome> = {}): ProbeOutcome {
  return { state, reversed: context.reversed, post: null, leave: false, handled: true, ...extra };
}

function flipped(state: ProbeState, context: ProbeContext): ProbeOutcome {
  const reversed = !context.reversed;
  if (!state.ended) return result(state, context, { reversed });
  const back = nextSite(state.target, context.skipped, reversed, context.script) ?? state.target;
  return result({ ...state, target: back, ended: false }, context, { reversed });
}

function steppedBack(state: ProbeState, context: ProbeContext): ProbeOutcome {
  const base = { ...state, step: 'depth' as const, negative: false, ended: false };
  if (state.ended) return result(base, context);
  const previous = previousSite(state.target, context.skipped, context.reversed, context.script);
  return result(previous === null ? base : { ...base, target: previous }, context);
}

function toggled(
  state: ProbeState,
  context: ProbeContext,
  part: ProbeCondition,
): ProbeOutcome {
  if (state.last === null) return result(state, context);
  return result(state, context, { post: { part, tooth: state.last.tooth, site: state.last.site } });
}

function atRecession(state: ProbeState, context: ProbeContext, pressed: string): ProbeOutcome {
  const { tooth, site } = state.target;
  if (pressed === '-') return result({ ...state, negative: true }, context);
  if (pressed === ' ') return result(advanced(state, context), context);
  if (!DIGIT.test(pressed)) return result(state, context);
  const digit = Number(pressed);
  const mm = state.negative && digit !== 0 ? -digit : digit;
  return result(advanced(state, context), context, { post: { part: 'recession', tooth, site, mm } });
}

function atDepth(state: ProbeState, context: ProbeContext, pressed: string): ProbeOutcome {
  const { tooth, site } = state.target;
  if (pressed === ' ') return result(advanced(state, context), context);
  if (pressed === 'u') {
    return result(afterReading(state, context, state.target), context, { post: { part: 'under', tooth, site } });
  }
  const mm = Number(pressed);
  return result(afterReading(state, context, state.target), context, { post: { part: 'depth', tooth, site, mm } });
}

export function probeDepth(state: ProbeState, mm: number, context: ProbeContext): ProbeOutcome {
  if (state.ended || !Number.isInteger(mm) || mm < 0 || mm > 15) return result(state, context);
  const { tooth, site } = state.target;
  return result(afterReading(state, context, state.target), context, { post: { part: 'depth', tooth, site, mm } });
}

export function toggleProbeStep(state: ProbeState): ProbeState {
  return {
    ...state,
    step: state.step === 'depth' ? 'recession' : 'depth',
    negative: false,
  };
}

export function probeKey(state: ProbeState, pressed: string, context: ProbeContext): ProbeOutcome {
  const unclaimed = { ...result(state, context), handled: false };
  if (pressed === 'Escape') return result(state, context, { leave: true });
  if (pressed === 'r') return flipped(state, context);
  if (pressed === 'Backspace') return steppedBack(state, context);
  if (pressed === 'b') return toggled(state, context, 'bleeding');
  if (pressed === 's') return toggled(state, context, 'suppuration');
  if (pressed === 'm') return toggled(state, context, 'mucogingival_defect');
  if (pressed === 'q') return toggled(state, context, 'plaque');
  if (pressed === 'c') return toggled(state, context, 'calculus');
  const entry = DIGIT.test(pressed) || pressed === ' ' || pressed === 'u';
  if (state.step === 'recession' && pressed === '-') return atRecession(state, context, pressed);
  if (!entry) return unclaimed;
  if (state.ended) return result(state, context);
  return state.step === 'recession' ? atRecession(state, context, pressed) : atDepth(state, context, pressed);
}

export type ProbeReading = Pick<
  PerioSiteReadingPayload,
  'tooth' | 'site' | 'bleeding' | 'suppuration' | 'mucogingival_defect' | 'plaque' | 'calculus' | 'bleeding_provenance'
>;

export type ProbeCondition = 'bleeding' | 'suppuration' | 'mucogingival_defect' | 'plaque' | 'calculus';

export type ProbePending = ReadonlyMap<string, boolean>;

export type ProbeEntry = { entries: PerioEntry[]; preview: string; posted: ProbePending };

export function conditionKey(site: ProbeSite, condition: ProbeCondition): string {
  return `${site.tooth}:${site.site}:${condition}`;
}

function entryAt(tooth: number, site: PerioSiteName, extra: Partial<PerioEntry>): PerioEntry {
  return { teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: null, bleeding: null, ...extra };
}

function conditionStored(readings: readonly ProbeReading[], post: ProbeSite, condition: ProbeCondition): boolean {
  const reading = readings.find((item) => item.tooth === post.tooth && item.site === post.site);
  if (reading === undefined) return false;
  if (condition === 'suppuration') return reading.suppuration;
  if (condition === 'mucogingival_defect') return reading.mucogingival_defect;
  if (condition === 'plaque') return reading.plaque;
  if (condition === 'calculus') return reading.calculus;
  return reading.bleeding && reading.bleeding_provenance !== 'carried';
}

function conditionNow(
  readings: readonly ProbeReading[],
  pending: ProbePending,
  post: ProbeSite,
  condition: ProbeCondition,
): boolean {
  return pending.get(conditionKey(post, condition)) ?? conditionStored(readings, post, condition);
}

export function confirmedPending(pending: ProbePending, readings: readonly ProbeReading[]): ProbePending {
  const kept = new Map<string, boolean>();
  for (const [key, value] of pending) {
    const [tooth, site, condition] = key.split(':');
    const stored = conditionStored(readings, { tooth: Number(tooth), site: site as PerioSiteName }, condition as ProbeCondition);
    if (stored !== value) kept.set(key, value);
  }
  return kept.size === pending.size ? pending : kept;
}

function conditionEntry(post: ProbeSite, condition: ProbeCondition, value: boolean): PerioEntry {
  if (condition === 'bleeding') return entryAt(post.tooth, post.site, { bleeding: value });
  if (condition === 'suppuration') return entryAt(post.tooth, post.site, { suppuration: value });
  if (condition === 'plaque') return entryAt(post.tooth, post.site, { plaque: value });
  if (condition === 'calculus') return entryAt(post.tooth, post.site, { calculus: value });
  return entryAt(post.tooth, post.site, { mucogingival_defect: value });
}

function conditionWord(condition: ProbeCondition): string {
  return condition === 'mucogingival_defect' ? 'mucogingival defect' : condition;
}

export function probeEntry(post: ProbePost, readings: readonly ProbeReading[], pending: ProbePending = new Map()): ProbeEntry {
  const place = `#${post.tooth} ${post.site}`;
  if (post.part === 'depth') {
    return { entries: [entryAt(post.tooth, post.site, { depth_mm: post.mm })], preview: `Perio ${place}: depth ${post.mm} mm`, posted: new Map() };
  }
  if (post.part === 'under') {
    return { entries: [entryAt(post.tooth, post.site, { under_threshold: true })], preview: `Perio ${place}: under threshold`, posted: new Map() };
  }
  if (post.part === 'recession') {
    return {
      entries: [entryAt(post.tooth, post.site, { recession_mm: post.mm })],
      preview: `Perio ${place}: recession ${post.mm} mm`,
      posted: new Map(),
    };
  }
  const value = !conditionNow(readings, pending, post, post.part);
  const word = conditionWord(post.part);
  return {
    posted: new Map([[conditionKey(post, post.part), value]]),
    entries: [conditionEntry(post, post.part, value)],
    preview: `Perio ${place}: ${value ? word : `${word} cleared`}`,
  };
}

export function selectedConditionEntries(condition: ProbeCondition, cells: readonly ProbeSite[]): ProbeEntry {
  const places = cells.map((cell) => `#${cell.tooth} ${cell.site}`).join(', ');
  const word = conditionWord(condition);
  return {
    entries: cells.map((cell) => conditionEntry(cell, condition, true)),
    preview: `Perio ${places}: ${word}`,
    posted: new Map(cells.map((cell): [string, boolean] => [conditionKey(cell, condition), true])),
  };
}
