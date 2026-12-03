import { findingLabel } from './findingLabels.ts';

export type Material =
  | 'amalgam'
  | 'composite'
  | 'gold'
  | 'porcelain_ceramic'
  | 'porcelain_fused_to_metal'
  | 'glass_ionomer'
  | 'temporary'
  | 'unknown';

export type AlloyGrade = 'high_noble' | 'noble' | 'base';

export type MissingReason =
  | 'extracted'
  | 'congenital'
  | 'exfoliated'
  | 'periodontal'
  | 'caries'
  | 'trauma'
  | 'unknown'
  | 'other';

export type FindingType =
  | 'existing_restoration'
  | 'existing_sealant'
  | 'existing_crown'
  | 'existing_veneer'
  | 'existing_root_canal'
  | 'existing_post_core'
  | 'existing_implant'
  | 'existing_bridge_retainer'
  | 'existing_pontic'
  | 'existing_other'
  | 'existing_denture_full'
  | 'existing_denture_partial'
  | 'caries'
  | 'defective_restoration'
  | 'fracture'
  | 'impacted'
  | 'unerupted'
  | 'periapical_lesion'
  | 'condition_other'
  | 'missing'
  | 'present';

export interface AnatomicalTargetInput {
  numbering_system: string | null;
  tooth: string | null;
  surfaces: string | null;
  region_kind: string | null;
  region: string | null;
}

export interface RecordedFinding {
  chart_id: string;
  finding_type: FindingType;
  observed_on: string;
  target: AnatomicalTargetInput | null;
  material: Material | null;
  alloy: AlloyGrade | null;
  label: string | null;
  missing_reason: MissingReason | null;
  missing_tooth_override?: string;
}

export interface PlannedItem {
  procedure_code_id: string;
  phase: number;
  target: AnatomicalTargetInput | null;
  material: Material | null;
  alloy: AlloyGrade | null;
}

export interface CompletedProcedure {
  chart_id: string;
  procedure_code_id: string;
  service_date: string;
  provider_id: string;
  office_id: string;
  target: AnatomicalTargetInput;
  plan_item_id: string | null;
  material: Material | null;
  alloy: AlloyGrade | null;
  missing_tooth_override?: string;
  appointment_id?: string;
}

export type PerioSite = 'DB' | 'B' | 'MB' | 'DL' | 'L' | 'ML';

export interface ToothRange {
  first: number;
  last: number;
}

export interface PerioEntry {
  teeth: ToothRange;
  sites: PerioSite[];
  depth_mm: number | null;
  under_threshold?: boolean;
  bleeding: boolean | null;
  suppuration?: boolean;
  recession_mm?: number;
  fill_empty_only?: boolean;
  furcation?: number;
  mobility?: number;
  mgj_mm?: number;
  mucogingival_defect?: boolean;
  plaque?: boolean;
  calculus?: boolean;
}

export interface WrittenSite {
  tooth: number;
  site: PerioSite;
  depth_mm: number | null;
  under_threshold: boolean;
  bleeding: boolean | null;
  suppuration: boolean | null;
  recession_mm: number | null;
}

export interface NewPerioExam {
  chart_id: string;
  exam_on: string;
  entries: PerioEntry[];
  expected_revision?: number;
  resolve_conflict?: boolean;
}

export interface CarriedPerioExam {
  chart_id: string;
  exam_on: string;
  from_exam_id: string;
}

export type ClinicalStream = { procedure: string } | { finding: string } | { perio_exam: string };

export type CoreCommand =
  | { command: 'record_finding'; input: RecordedFinding }
  | { command: 'plan_items'; items: PlannedItem[] }
  | { command: 'record_completed_procedure'; input: CompletedProcedure }
  | { command: 'complete_procedure'; input: CompletedProcedure }
  | { command: 'record_perio_readings'; input: NewPerioExam }
  | { command: 'carry_forward_perio_exam'; input: CarriedPerioExam }
  | { command: 'undo'; undone_command_id: string; reason: string }
  | { command: 'enter_in_error'; stream: ClinicalStream; reason: string };

export type ToothClass = 'anterior' | 'premolar' | 'molar';

export type ProcedureKey =
  | 'resin'
  | 'amalgam'
  | 'crown'
  | 'root_canal'
  | 'extraction'
  | 'sealant'
  | 'implant'
  | 'bridge_retainer'
  | 'bridge_pontic'
  | 'scaling'
  | 'prophy'
  | 'perio_maintenance';

export type TreatmentArea =
  | 'none'
  | 'mouth'
  | 'arch'
  | 'quadrant'
  | 'sextant'
  | 'tooth'
  | 'tooth_range'
  | 'surface';

export interface CodeInfo {
  id: string;
  label: string;
  treatmentArea: TreatmentArea | null;
  surfaceCount: number | null;
}

export interface CodeShape {
  surfaceCount: number;
  toothClass: ToothClass | null;
  material: Material | null;
}

export interface CodeLookup {
  forKey(key: ProcedureKey, shape: CodeShape): CodeInfo | null;
  byNumber(word: string): CodeInfo | null;
}

export interface PlannedItemRef {
  planItemId: string;
  procedureCodeId: string;
  target: AnatomicalTargetInput;
  label: string;
}

export interface EntryRef {
  stream: ClinicalStream;
  commandId: string;
  tooth: string | null;
  surfaces: string | null;
  kind: string;
  material: Material | null;
  label: string;
  isLastByUser: boolean;
}

export interface QuickLineContext {
  selection: number[];
  perioTab: boolean;
  chartId: string;
  today: string;
  entryDate?: string;
  providerId: string;
  officeId: string;
  visitAppointmentId?: string | null;
  codeEdition: string;
  codes: CodeLookup;
  plannedItems?: PlannedItemRef[];
  entries?: EntryRef[];
  selectedEntry?: EntryRef | null;
}

export interface ParseIssue {
  code: string;
  message: string;
  token?: string;
}

export interface ParseWarning {
  code: string;
  message: string;
}

export type LineState = 'plan' | 'done' | 'existing' | 'condition' | 'missing' | 'perio' | 'delete';

export type ParseResult =
  | {
      ok: true;
      state: LineState;
      preview: string;
      commands: CoreCommand[];
      warnings: ParseWarning[];
      confirm: boolean;
    }
  | { ok: false; errors: ParseIssue[]; warnings: ParseWarning[] };

export const DEFAULT_PHASE = 1;
export const DEFAULT_UNDO_REASON = 'Undone from the chart quick line';

interface Concept {
  id: string;
  name: string;
  keys: string[];
  words: string[];
  procedure?: ProcedureKey | 'bridge';
  existing?: FindingType;
  condition?: FindingType;
  impliedMaterial?: Material;
  planMaterial?: boolean;
}

const CONCEPTS: Concept[] = [
  { id: 'resin', name: 'resin', keys: ['r'], words: ['resin'], procedure: 'resin', existing: 'existing_restoration', impliedMaterial: 'composite' },
  { id: 'amalgam', name: 'amalgam', keys: ['a'], words: [], procedure: 'amalgam', existing: 'existing_restoration', impliedMaterial: 'amalgam' },
  { id: 'restoration', name: 'restoration', keys: [], words: ['restoration', 'filling'], existing: 'existing_restoration' },
  { id: 'crown', name: 'crown', keys: ['c'], words: ['crown'], procedure: 'crown', existing: 'existing_crown', planMaterial: true },
  { id: 'root_canal', name: 'root canal', keys: ['rc'], words: ['rootcanal', 'root-canal', 'endo'], procedure: 'root_canal', existing: 'existing_root_canal' },
  { id: 'extraction', name: 'extraction', keys: ['x'], words: ['extraction', 'extract'], procedure: 'extraction' },
  { id: 'sealant', name: 'sealant', keys: ['s'], words: ['sealant'], procedure: 'sealant', existing: 'existing_sealant' },
  { id: 'bridge', name: 'bridge', keys: ['b'], words: ['bridge'], procedure: 'bridge', planMaterial: true },
  { id: 'implant', name: 'implant', keys: ['i'], words: ['implant'], procedure: 'implant', existing: 'existing_implant' },
  { id: 'veneer', name: 'veneer', keys: [], words: ['veneer'], existing: 'existing_veneer' },
  { id: 'post_core', name: 'post and core', keys: [], words: ['post', 'postcore'], existing: 'existing_post_core' },
  { id: 'retainer', name: 'bridge retainer', keys: [], words: ['retainer'], existing: 'existing_bridge_retainer' },
  { id: 'pontic', name: 'pontic', keys: [], words: ['pontic'], existing: 'existing_pontic' },
  { id: 'other', name: 'other', keys: [], words: ['other'], existing: 'existing_other', condition: 'condition_other' },
  { id: 'denture', name: 'full denture', keys: [], words: ['denture'], existing: 'existing_denture_full' },
  { id: 'partial', name: 'partial denture', keys: [], words: ['partial'], existing: 'existing_denture_partial' },
  { id: 'present', name: 'present', keys: [], words: ['present'], existing: 'present' },
  { id: 'caries', name: 'caries', keys: [], words: ['caries', 'decay'], condition: 'caries' },
  { id: 'defective', name: 'defective restoration', keys: [], words: ['defective'], condition: 'defective_restoration' },
  { id: 'fracture', name: 'fracture', keys: [], words: ['fracture', 'fx'], condition: 'fracture' },
  { id: 'impacted', name: 'impacted', keys: [], words: ['impacted'], condition: 'impacted' },
  { id: 'unerupted', name: 'unerupted', keys: [], words: ['unerupted'], condition: 'unerupted' },
  { id: 'lesion', name: 'periapical lesion', keys: [], words: ['lesion', 'periapical', 'pa'], condition: 'periapical_lesion' },
  { id: 'scaling', name: 'scaling', keys: [], words: ['scaling', 'scal', 'srp'], procedure: 'scaling' },
  { id: 'prophy', name: 'prophy', keys: [], words: ['prophy', 'cleaning'], procedure: 'prophy' },
  { id: 'perio_maintenance', name: 'perio maintenance', keys: [], words: ['maintenance', 'maint', 'pm'], procedure: 'perio_maintenance' },
];

function findConcept(word: string): Concept | null {
  return CONCEPTS.find((c) => c.keys.includes(word) || c.words.includes(word)) ?? null;
}

const conceptById = (id: string): Concept => CONCEPTS.find((c) => c.id === id) as Concept;

function conceptKinds(c: Concept): string[] {
  const kinds: string[] = [];
  if (c.procedure && c.procedure !== 'bridge') kinds.push(c.procedure);
  if (c.existing) kinds.push(c.existing);
  if (c.condition) kinds.push(c.condition);
  return kinds;
}

const MATERIAL_WORDS: Record<string, Material> = {
  amalgam: 'amalgam',
  composite: 'composite',
  gold: 'gold',
  porcelain: 'porcelain_ceramic',
  ceramic: 'porcelain_ceramic',
  pfm: 'porcelain_fused_to_metal',
  porcelain_fused_to_metal: 'porcelain_fused_to_metal',
  'glass-ionomer': 'glass_ionomer',
  ionomer: 'glass_ionomer',
  gi: 'glass_ionomer',
  temp: 'temporary',
  temporary: 'temporary',
  unknown: 'unknown',
};

const ALLOY_WORDS: Record<string, AlloyGrade> = {
  'high-noble': 'high_noble',
  high_noble: 'high_noble',
  highnoble: 'high_noble',
  noble: 'noble',
  base: 'base',
};

const takesAlloy = (m: Material | null) => m === 'gold' || m === 'porcelain_fused_to_metal';

const FINDING_TAKES_MATERIAL: FindingType[] = ['existing_restoration', 'existing_crown', 'existing_veneer'];

type FindingScope = 'surfaces' | 'whole_tooth' | 'either' | 'arch';

function findingScope(t: FindingType): FindingScope {
  switch (t) {
    case 'existing_restoration':
    case 'existing_sealant':
    case 'caries':
    case 'defective_restoration':
      return 'surfaces';
    case 'existing_other':
    case 'fracture':
    case 'condition_other':
      return 'either';
    case 'existing_denture_full':
    case 'existing_denture_partial':
      return 'arch';
    default:
      return 'whole_tooth';
  }
}

type ChartState = 'plan' | 'done' | 'existing' | 'condition' | 'missing';

const MISSING_REASONS: Record<string, MissingReason> = {
  extracted: 'extracted',
  congenital: 'congenital',
  exfoliated: 'exfoliated',
  perio: 'periodontal',
  trauma: 'trauma',
};

const CONDITION_WORD_REASONS: Record<string, MissingReason> = {
  caries: 'caries',
  decay: 'caries',
  other: 'other',
};

const STATE_LETTERS: Record<string, ChartState> = { p: 'plan', d: 'done', e: 'existing', c: 'condition', m: 'missing' };
const STATE_WORDS: Record<string, ChartState> = {
  plan: 'plan',
  planned: 'plan',
  done: 'done',
  existing: 'existing',
  condition: 'condition',
  missing: 'missing',
};

const UNIVERSAL = 'universal';
const FIRST_TOOTH = 1;
const LAST_TOOTH = 32;
const MIN_DEPTH_MM = 0;
const MAX_DEPTH_MM = 15;
const MAX_RECESSION_MM = 15;
const RECESSION_VALUE = /^-?\d+$/;
const PERIO_NUMBER = /^(?:-0*[1-9]\d*|\d+)$/;

const isAnterior = (n: number) => (n >= 6 && n <= 11) || (n >= 22 && n <= 27);
const PREMOLARS = [4, 5, 12, 13, 20, 21, 28, 29];

function toothClass(n: number): ToothClass {
  if (isAnterior(n)) return 'anterior';
  return PREMOLARS.includes(n) ? 'premolar' : 'molar';
}

const archOf = (n: number) => (n <= 16 ? 'upper' : 'lower');
const QUADRANTS = ['upper_right', 'upper_left', 'lower_left', 'lower_right'];
const quadrantOf = (n: number) => QUADRANTS[n <= 8 ? 0 : n <= 16 ? 1 : n <= 24 ? 2 : 3];
const SEXTANTS = ['upper_right', 'upper_anterior', 'upper_left', 'lower_left', 'lower_anterior', 'lower_right'];
const sextantOf = (n: number) => SEXTANTS[n <= 16 ? (n <= 5 ? 0 : n <= 11 ? 1 : 2) : n <= 21 ? 3 : n <= 27 ? 4 : 5];

interface Region {
  kind: 'arch' | 'quadrant' | 'sextant' | 'whole_mouth';
  region: string | null;
}

const NO_DATE = '0001-01-01';

function entryOn(ctx: QuickLineContext): string {
  if (ctx.entryDate === undefined) return ctx.today;
  return ctx.entryDate === '' ? NO_DATE : ctx.entryDate;
}

function visitLink(ctx: QuickLineContext): { appointment_id?: string } {
  const visitId = ctx.visitAppointmentId ?? null;
  if (visitId === null || entryOn(ctx) !== ctx.today) return {};
  return { appointment_id: visitId };
}

export function carriesVisitLink(command: CoreCommand): boolean {
  if (command.command !== 'record_completed_procedure' && command.command !== 'complete_procedure') return false;
  return command.input.appointment_id !== undefined;
}

const QUADRANT_TOKENS: Record<string, string> = { ur: 'upper_right', ul: 'upper_left', ll: 'lower_left', lr: 'lower_right' };

const REGION_TOKENS: Record<string, Region> = {
  ...Object.fromEntries(Object.entries(QUADRANT_TOKENS).map(([token, region]) => [token, { kind: 'quadrant', region }])),
  ...Object.fromEntries(QUADRANTS.map((region, index) => [`q${index + 1}`, { kind: 'quadrant', region }])),
  ...Object.fromEntries(SEXTANTS.map((region, index) => [`s${index + 1}`, { kind: 'sextant', region }])),
  upper: { kind: 'arch', region: 'upper' },
  lower: { kind: 'arch', region: 'lower' },
};

function regionOfToken(word: string): Region | null {
  return Object.hasOwn(REGION_TOKENS, word) ? REGION_TOKENS[word] : null;
}

function regionLabel(r: Region): string {
  switch (r.kind) {
    case 'quadrant':
      return { upper_right: 'UR', upper_left: 'UL', lower_left: 'LL', lower_right: 'LR' }[r.region as string] as string;
    case 'sextant':
      return `sextant S${SEXTANTS.indexOf(r.region as string) + 1}`;
    case 'arch':
      return `${r.region} arch`;
    default:
      return 'whole mouth';
  }
}

type Slot = 'M' | 'O' | 'D' | 'B' | 'L';
const SLOT_ORDER: Slot[] = ['M', 'O', 'D', 'B', 'L'];
const SLOT_OF_LETTER: Record<string, Slot> = { m: 'M', o: 'O', i: 'O', d: 'D', b: 'B', f: 'B', l: 'L' };

function surfaceString(slots: Set<Slot>, tooth: number): string | null {
  if (slots.size === 0) return null;
  const front = isAnterior(tooth);
  return SLOT_ORDER.filter((s) => slots.has(s))
    .map((s) => (front ? (s === 'O' ? 'I' : s === 'B' ? 'F' : s) : s))
    .join('');
}

function slotsOfString(text: string | null): Set<Slot> {
  const out = new Set<Slot>();
  for (const ch of (text ?? '').toLowerCase()) if (ch in SLOT_OF_LETTER) out.add(SLOT_OF_LETTER[ch]);
  return out;
}

const toothTarget = (tooth: number, surfaces: string | null): AnatomicalTargetInput => ({
  numbering_system: UNIVERSAL,
  tooth: String(tooth),
  surfaces,
  region_kind: null,
  region: null,
});

const regionTarget = (r: Region): AnatomicalTargetInput => ({
  numbering_system: null,
  tooth: null,
  surfaces: null,
  region_kind: r.kind,
  region: r.region,
});

const emptyTarget = (): AnatomicalTargetInput => ({
  numbering_system: null,
  tooth: null,
  surfaces: null,
  region_kind: null,
  region: null,
});

function teethLabel(teeth: number[]): string {
  const out: string[] = [];
  let i = 0;
  while (i < teeth.length) {
    let j = i;
    while (j + 1 < teeth.length && teeth[j + 1] === teeth[j] + 1) j++;
    if (j - i >= 2) out.push(`#${teeth[i]}–${teeth[j]}`);
    else for (let k = i; k <= j; k++) out.push(`#${teeth[k]}`);
    i = j + 1;
  }
  return out.join(', ');
}

interface Tok {
  text: string;
  lower: string;
  index: number;
  used: boolean;
}

function tokenize(input: string): Tok[] {
  const out: Tok[] = [];
  for (const m of input.matchAll(/[^\s,]+/g)) {
    out.push({ text: m[0], lower: m[0].toLowerCase(), index: m.index as number, used: false });
  }
  return out;
}

const TOOTH_TOKEN = /^\d+(-\d+)?$/;
const PHASE_TOKEN = /^ph([1-9])$/;

function teethOfToken(word: string): number[] | null {
  const m = /^(\d+)(?:-(\d+))?$/.exec(word) as RegExpExecArray;
  let a = Number(m[1]);
  let b = m[2] === undefined ? a : Number(m[2]);
  if (a > b) [a, b] = [b, a];
  if (a < FIRST_TOOTH || b > LAST_TOOTH) return null;
  const out: number[] = [];
  for (let n = a; n <= b; n++) out.push(n);
  return out;
}

const issue = (code: string, message: string, token?: string): ParseIssue =>
  token === undefined ? { code, message } : { code, message, token };

function fail(errors: ParseIssue[], warnings: ParseWarning[] = []): ParseResult {
  return { ok: false, errors, warnings };
}

const uniq = <T>(xs: T[]): T[] => xs.filter((x, i) => xs.indexOf(x) === i);

interface Scan {
  states: ChartState[];
  reasons: MissingReason[];
  typedTeeth: number[];
  toothTokens: string[];
  region: Region | null;
  alloys: AlloyGrade[];
  materials: Material[];
  phases: number[];
  rest: Tok[];
  errors: ParseIssue[];
}

function scan(toks: Tok[], leadingStateLetter: boolean): Scan {
  const s: Scan = { states: [], reasons: [], typedTeeth: [], toothTokens: [], region: null, alloys: [], materials: [], phases: [], rest: [], errors: [] };
  const states: ChartState[] = [];

  if (leadingStateLetter && toks.length > 0 && toks[0].lower in STATE_LETTERS) {
    states.push(STATE_LETTERS[toks[0].lower]);
    toks[0].used = true;
  }
  for (const t of toks) {
    if (t.used) continue;
    if (t.lower in STATE_WORDS) {
      states.push(STATE_WORDS[t.lower]);
      t.used = true;
    } else if (t.lower in MISSING_REASONS) {
      states.push('missing');
      s.reasons.push(MISSING_REASONS[t.lower]);
      t.used = true;
    }
  }
  if (states.includes('missing')) {
    for (const t of toks) {
      if (t.used || !(t.lower in CONDITION_WORD_REASONS)) continue;
      s.reasons.push(CONDITION_WORD_REASONS[t.lower]);
      t.used = true;
    }
  }
  s.states = uniq(states);
  const missing = s.states.length === 1 && s.states[0] === 'missing';

  const teeth: number[] = [];
  const regions: Region[] = [];
  for (const t of toks) {
    if (t.used) continue;
    const region = regionOfToken(t.lower);
    if (TOOTH_TOKEN.test(t.lower)) {
      const range = teethOfToken(t.lower);
      if (range === null) s.errors.push(issue('bad_tooth', `"${t.text}" is not a tooth (1-32).`, t.text));
      else {
        teeth.push(...range);
        s.toothTokens.push(t.lower);
      }
    } else if (missing && t.lower === 'unknown') {
      s.reasons.push('unknown');
    } else if (region) {
      regions.push(region);
    } else if (t.lower in ALLOY_WORDS) {
      s.alloys.push(ALLOY_WORDS[t.lower]);
    } else if (t.lower in MATERIAL_WORDS) {
      s.materials.push(MATERIAL_WORDS[t.lower]);
    } else if (PHASE_TOKEN.test(t.lower)) {
      const matched = PHASE_TOKEN.exec(t.lower) as RegExpExecArray;
      s.phases.push(Number(matched[1]));
    } else {
      s.rest.push(t);
      continue;
    }
    t.used = true;
  }
  s.typedTeeth = uniq(teeth).sort((a, b) => a - b);
  s.alloys = uniq(s.alloys);
  s.materials = uniq(s.materials);
  s.phases = uniq(s.phases);
  s.reasons = uniq(s.reasons);
  if (regions.length > 1) s.errors.push(issue('several_regions', 'Give one region target.'));
  s.region = regions[0] ?? null;
  return s;
}

interface Rest {
  slots: Set<Slot>;
  concepts: { concept: Concept; tok: Tok }[];
  numbered: { info: CodeInfo; tok: Tok }[];
  label: string;
  unknown: Tok[];
}

function classifyRest(rest: Tok[], ctx: QuickLineContext, lookupNumbers: boolean): Rest {
  const out: Rest = { slots: new Set(), concepts: [], numbered: [], label: '', unknown: [] };
  let body = rest;
  const otherAt = body.findIndex((t) => t.lower === 'other');
  if (otherAt >= 0) {
    out.label = body
      .slice(otherAt + 1)
      .map((t) => t.text)
      .join(' ');
    body = body.slice(0, otherAt + 1);
  }
  const last = body[body.length - 1];
  for (const t of body) {
    if (t === last && (t.lower === 'b' || t.lower === 'i')) {
      out.concepts.push({ concept: findConcept(t.lower) as Concept, tok: t });
    } else if (/^[moidbfl]+$/.test(t.lower)) {
      for (const ch of t.lower) out.slots.add(SLOT_OF_LETTER[ch]);
    } else if (findConcept(t.lower)) {
      out.concepts.push({ concept: findConcept(t.lower) as Concept, tok: t });
    } else {
      const info = lookupNumbers ? ctx.codes.byNumber(t.lower) : null;
      if (info) out.numbered.push({ info, tok: t });
      else out.unknown.push(t);
    }
  }
  return out;
}

const unknownErrors = (toks: Tok[]) =>
  toks.map((t) => issue('unknown_word', `"${t.text}" is not a state, tooth, surface, procedure, finding type or material.`, t.text));

type TargetKind = 'tooth' | 'whole_mouth' | 'arch' | 'quadrant' | 'sextant';

function targetKind(t: AnatomicalTargetInput): TargetKind | null {
  if (t.tooth !== null) return 'tooth';
  const k = t.region_kind;
  return k === 'whole_mouth' || k === 'arch' || k === 'quadrant' || k === 'sextant' ? k : null;
}

function areaAccepts(area: TreatmentArea, kind: TargetKind): boolean {
  switch (area) {
    case 'none':
    case 'mouth':
      return kind === 'whole_mouth';
    case 'arch':
    case 'quadrant':
    case 'sextant':
      return kind === area;
    default:
      return kind === 'tooth';
  }
}

function anatomyWarnings(info: CodeInfo, target: AnatomicalTargetInput | null, where: string): ParseWarning[] {
  const out: ParseWarning[] = [];
  const kind = target ? targetKind(target) : null;
  const surfaces = target ? slotsOfString(target.surfaces).size : 0;
  const area = info.treatmentArea;
  if (area !== null) {
    const needsTooth = area === 'tooth' || area === 'tooth_range' || area === 'surface';
    if (kind !== null && !areaAccepts(area, kind)) {
      out.push({ code: 'target_not_for_treatment_area', message: `${where}: ${info.label} is a ${area.replace('_', ' ')} code, but the target is ${kind.replace('_', ' ')}.` });
    } else if (kind === null && needsTooth) {
      out.push({ code: 'tooth_target_missing', message: `${where}: ${info.label} needs a tooth.` });
    }
    if (area === 'surface' && kind === 'tooth' && surfaces === 0) {
      out.push({ code: 'surfaces_missing', message: `${where}: ${info.label} is a per-surface code but no surfaces were given.` });
    }
    if (area !== 'surface' && surfaces > 0) {
      out.push({ code: 'surfaces_not_expected', message: `${where}: ${info.label} does not take surfaces.` });
    }
  }
  const surfaceCodeWithoutSurfaces = area === 'surface' && surfaces === 0;
  if (info.surfaceCount !== null && surfaces !== info.surfaceCount && !surfaceCodeWithoutSurfaces) {
    out.push({ code: 'surface_count_mismatch', message: `${where}: ${info.label} expects ${info.surfaceCount} surface${info.surfaceCount === 1 ? '' : 's'}, ${surfaces} given.` });
  }
  return out;
}

export function parse(input: string, ctx: QuickLineContext): ParseResult {
  const toks = tokenize(input);
  if (toks.length === 0) return fail([issue('empty', 'Type a line, for example 14 mod r.')]);
  if (ctx.perioTab) return parsePerio(toks, ctx);
  if (DELETE_WORDS.includes(toks[0].lower)) return parseDelete(toks, input, ctx);
  return parseEntryLine(toks, input, ctx);
}

function parseEntryLine(toks: Tok[], input: string, ctx: QuickLineContext): ParseResult {
  const cut = toks.findIndex((t, k) => k > 0 && REASON_WORDS.includes(t.lower));
  if (cut < 0) return parseEntry(toks, ctx);
  const reason = toks[cut + 1] ? input.slice(toks[cut + 1].index).trim() : '';
  if (reason === '') {
    return fail([issue('reason_text_required', 'Type the reason after reason, for example d 16 crown reason lost filling history.')]);
  }
  const result = parseEntry(toks.slice(0, cut), ctx);
  if (!result.ok) return result;
  if (result.commands.some((command) => command.command === 'plan_items')) {
    return fail([issue('reason_not_allowed', 'A reason applies to an entry on a tooth shown missing, not to a plan line.')]);
  }
  return {
    ...result,
    preview: `${result.preview} (reason: ${reason})`,
    commands: result.commands.map((command) => withMissingToothReason(command, reason)),
  };
}

function withMissingToothReason(command: CoreCommand, reason: string): CoreCommand {
  if (command.command === 'record_finding') {
    return { command: 'record_finding', input: { ...command.input, missing_tooth_override: reason } };
  }
  if (command.command === 'record_completed_procedure' || command.command === 'complete_procedure') {
    return { command: command.command, input: { ...command.input, missing_tooth_override: reason } };
  }
  return command;
}

const PRESENCE_FINDING_TYPES: string[] = ['missing', 'present', 'existing_implant', 'existing_pontic', 'unerupted', 'impacted'];

const PRESENCE_CHART_EFFECTS: Array<string | null> = ['implant', 'pontic', 'extraction'];

export function presenceMarkCodeIds(codes: readonly { id: string; chartEffect: string | null }[]): Set<string> {
  return new Set(codes.filter((code) => PRESENCE_CHART_EFFECTS.includes(code.chartEffect)).map((code) => code.id));
}

export function missingToothHint(commands: CoreCommand[], missing: ReadonlySet<number>, presenceCodes: ReadonlySet<string>): string {
  const shown = new Set<number>();
  for (const command of commands) {
    if (command.command === 'record_finding') {
      if (PRESENCE_FINDING_TYPES.includes(command.input.finding_type)) continue;
      if (command.input.missing_tooth_override !== undefined) continue;
      addMissingTooth(shown, command.input.target, missing);
    } else if (command.command === 'record_completed_procedure' || command.command === 'complete_procedure') {
      if (command.input.missing_tooth_override !== undefined) continue;
      if (presenceCodes.has(command.input.procedure_code_id)) continue;
      addMissingTooth(shown, command.input.target, missing);
    }
  }
  const teeth = [...shown].sort((a, b) => a - b).map((tooth) => `#${tooth}`);
  if (teeth.length === 0) return '';
  if (teeth.length === 1) return `Tooth ${teeth[0]} is shown missing. Add reason <why> to chart on it anyway.`;
  return `Teeth ${teeth.join(', ')} are shown missing. Add reason <why> to chart on them anyway.`;
}

function addMissingTooth(shown: Set<number>, target: AnatomicalTargetInput | null, missing: ReadonlySet<number>) {
  if (target?.tooth == null) return;
  const tooth = Number(target.tooth);
  if (missing.has(tooth)) shown.add(tooth);
}

export const CODE_NOT_IN_FORCE_MESSAGE = 'That code was not valid on the date of service. Choose a code that was.';

export function firstEffectiveByCode(
  codes: readonly { id: string; firstEffectiveFrom: string | null }[],
): ReadonlyMap<string, string | null> {
  return new Map(codes.map((code) => [code.id, code.firstEffectiveFrom]));
}

export function codeNotInForceBlock(commands: CoreCommand[], firstEffective: ReadonlyMap<string, string | null>): string {
  for (const command of commands) {
    if (command.command !== 'record_completed_procedure' && command.command !== 'complete_procedure') continue;
    const { procedure_code_id: codeId, service_date: serviceDate } = command.input;
    if (!firstEffective.has(codeId)) continue;
    const first = firstEffective.get(codeId) ?? null;
    if (first === null || first > serviceDate) return CODE_NOT_IN_FORCE_MESSAGE;
  }
  return '';
}

const DELETE_WORDS = ['delete', 'remove'];
const REASON_WORDS = ['reason', 'because'];
const BLEEDING_WORDS = ['bop', 'bleeding'];
const SUPPURATION_WORDS = ['sup', 'suppuration'];
const UNDER_WORDS = ['under', 'u'];
const RECESSION_WORDS = ['rec', 'recession'];
const MOBILITY_WORDS = ['mob', 'mobility'];
const FURCATION_WORDS = ['furc', 'furcation'];
const MGJ_WORDS = ['mgj'];
const MGD_WORDS = ['mg', 'mgd', 'mucogingival'];
const PLAQUE_WORDS = ['plq', 'plaque'];
const CALCULUS_WORDS = ['calc', 'calculus'];
const MAX_MGJ_MM = 15;
const MIN_GRADE = 0;
const MAX_GRADE = 3;

const FURCATION_SITES: Record<number, PerioSite[]> = Object.fromEntries([
  ...[1, 2, 3, 14, 15, 16].map((tooth) => [tooth, ['B', 'ML', 'DL']]),
  ...[17, 18, 19, 30, 31, 32].map((tooth) => [tooth, ['B', 'L']]),
  ...[5, 12].map((tooth) => [tooth, ['MB', 'DB']]),
]);

const PERIO_ORDER: PerioSite[] = ['DB', 'B', 'MB', 'DL', 'L', 'ML'];
const PERIO_SITE_TOKENS: Record<string, PerioSite[]> = {
  b: ['DB', 'B', 'MB'],
  l: ['DL', 'L', 'ML'],
  db: ['DB'],
  mb: ['MB'],
  dl: ['DL'],
  ml: ['ML'],
  bm: ['B'],
  lm: ['L'],
};

function perioEntry(
  teeth: ToothRange,
  sites: PerioSite[],
  depth: number | null,
  under: boolean,
  bleeding: boolean | null,
  suppuration: boolean,
  recession: number | null,
  band: boolean,
  furcation: number | null,
  mgj: number | null = null,
  mucogingivalDefect = false,
  plaque = false,
  calculus = false,
): PerioEntry {
  const entry: PerioEntry = { teeth, sites, depth_mm: depth, bleeding };
  if (under) entry.under_threshold = true;
  if (suppuration) entry.suppuration = true;
  if (recession !== null) entry.recession_mm = recession;
  if (band) entry.fill_empty_only = true;
  if (furcation !== null) entry.furcation = furcation;
  if (mgj !== null) entry.mgj_mm = mgj;
  if (mucogingivalDefect) entry.mucogingival_defect = true;
  if (plaque) entry.plaque = true;
  if (calculus) entry.calculus = true;
  return entry;
}

export function perioWhat(entry: PerioEntry): string {
  return [
    entry.depth_mm !== null ? `depth ${entry.depth_mm} mm` : null,
    entry.under_threshold ? 'under threshold' : null,
    entry.bleeding ? 'bleeding' : null,
    entry.suppuration ? 'suppuration' : null,
    entry.recession_mm !== undefined ? `recession ${entry.recession_mm} mm` : null,
    entry.furcation !== undefined ? `furcation ${entry.furcation}` : null,
    entry.mgj_mm !== undefined ? `MGJ ${entry.mgj_mm} mm` : null,
    entry.mucogingival_defect ? 'mucogingival defect' : null,
    entry.plaque ? 'plaque' : null,
    entry.calculus ? 'calculus' : null,
  ]
    .filter(Boolean)
    .join(', ');
}

export function perioReportPreview(preview: string, commands: readonly CoreCommand[], written: readonly WrittenSite[]): string {
  const entries = commands.flatMap((command) => (command.command === 'record_perio_readings' ? command.input.entries : []));
  if (!entries.some((entry) => entry.fill_empty_only === true) || written.length === 0) return preview;
  const parts = ['depth_mm', 'bleeding', 'suppuration', 'recession_mm'] as const;
  const labels = { depth_mm: 'depth', bleeding: 'bleeding', suppuration: 'suppuration', recession_mm: 'recession' };
  const teeth = new Map<number, Map<PerioSite, PerioEntry[]>>();
  for (const entry of entries) {
    for (let tooth = entry.teeth.first; tooth <= entry.teeth.last; tooth++) {
      const sites = teeth.get(tooth) ?? new Map<PerioSite, PerioEntry[]>();
      teeth.set(tooth, sites);
      for (const site of entry.sites) sites.set(site, [...(sites.get(site) ?? []), entry]);
    }
  }
  let anyKept = false;
  const reports = [...teeth].sort(([a], [b]) => a - b).map(([tooth, sites]) => {
    const groups = new Map<string, { sites: PerioSite[]; text: string; kept: number }>();
    for (const site of PERIO_ORDER.filter((site) => sites.has(site))) {
      const asked = sites.get(site)!;
      const rows = written.filter((row) => row.tooth === tooth && row.site === site);
      const values = Object.fromEntries(parts.map((part) => [part, rows.findLast((row) => row[part] !== null)?.[part] ?? null]));
      const underWritten = rows.some((row) => row.under_threshold);
      const keptParts = parts.filter((part) => asked.some((entry) => entry[part] !== null && entry[part] !== undefined) && values[part] === null).map((part) => labels[part]);
      const underKept = !underWritten && values.depth_mm === null && asked.some((entry) => entry.under_threshold === true);
      const kept = underKept ? [...new Set(['depth', ...keptParts])] : keptParts;
      if (kept.length > 0) anyKept = true;
      const text = [
        values.depth_mm !== null ? `depth ${values.depth_mm} mm` : null,
        underWritten ? 'under threshold' : null,
        values.bleeding !== null ? (values.bleeding ? 'bleeding' : 'no bleeding') : null,
        values.suppuration !== null ? (values.suppuration ? 'suppuration' : 'no suppuration') : null,
        values.recession_mm !== null ? `recession ${values.recession_mm} mm` : null,
      ].filter(Boolean).join(', ');
      const keptText = kept.length > 0 ? `${kept.join(', ')} kept` : '';
      const description = text ? `${text}${keptText ? ` (${keptText})` : ''}` : keptText;
      const key = JSON.stringify([values, underWritten, kept]);
      const group = groups.get(key) ?? { sites: [], text: description, kept: kept.length };
      group.sites.push(site);
      groups.set(key, group);
    }
    return `#${tooth} ${[...groups.values()].sort((a, b) => a.kept - b.kept).map((group) => `${group.sites.join(', ')}: ${group.text}`).join('; ')}`;
  });
  return anyKept ? `Perio ${reports.join('; ')}` : preview;
}

function furcationSiteIssue(teeth: readonly number[], sites: ReadonlySet<PerioSite>): { site: PerioSite } | ParseIssue {
  const found = new Set<PerioSite>();
  for (const tooth of teeth) {
    const own = FURCATION_SITES[tooth] ?? [];
    const candidates = own.filter((site) => sites.has(site));
    if (own.length === 0) return issue('no_furcation', `Tooth ${tooth} has no furcation.`);
    if (candidates.length === 0) {
      return issue('no_furcation', `Tooth ${tooth} has no furcation at ${PERIO_ORDER.filter((site) => sites.has(site)).join('/')}.`);
    }
    if (candidates.length > 1) {
      return issue('furcation_site_ambiguous', `Name one site: #${tooth} has furcations at ${candidates.join(' and ')}.`);
    }
    found.add(candidates[0]);
  }
  if (found.size > 1) {
    return issue('furcation_site_ambiguous', `Name one site: the teeth have furcations at ${[...found].join(' and ')}.`);
  }
  return { site: [...found][0] };
}

function gradeAfter(toks: Tok[], at: number, word: string, name: string, noun: string, grades: number[], errors: ParseIssue[]): void {
  const value = toks[at + 1];
  if (value === undefined || !PERIO_NUMBER.test(value.lower)) {
    errors.push(issue(`${name}_required`, `Give the ${noun} 0 to ${MAX_GRADE} after ${word}, for example ${word} 2.`, toks[at].text));
    return;
  }
  const grade = Number(value.lower);
  if (grade < MIN_GRADE || grade > MAX_GRADE) {
    errors.push(issue(`${name}_out_of_range`, `${noun[0].toUpperCase()}${noun.slice(1)} ${value.lower} is outside ${MIN_GRADE} to ${MAX_GRADE}.`, value.text));
    return;
  }
  grades.push(grade);
}

export interface ProbeJump {
  tooth: number;
  site: PerioSite;
}

const MIN_JUMP_TOOTH = 1;
const MAX_JUMP_TOOTH = 32;

export function probeJumpOf(input: string): ProbeJump | null {
  const toks = tokenize(input);
  if (toks.length !== 2 || !/^\d+$/.test(toks[0].lower)) return null;
  const tooth = Number(toks[0].lower);
  const sites = PERIO_SITE_TOKENS[toks[1].lower];
  if (tooth < MIN_JUMP_TOOTH || tooth > MAX_JUMP_TOOTH || sites === undefined || sites.length !== 1) return null;
  return { tooth, site: sites[0] };
}

export interface SurfaceRecessionCommand {
  tooth: number;
  surface: 'facial' | 'lingual';
  max_recession_mm: number;
  preview: string;
}

const SURFACE_RECESSION_PATTERN = /^(\d{1,2})\s+(facial|lingual)\s+max\s+(?:rec|recession)\s+([+-]?\d+)$/i;

export function surfaceRecessionOf(input: string): SurfaceRecessionCommand | ParseIssue | null {
  const match = SURFACE_RECESSION_PATTERN.exec(input.trim());
  if (match === null) return null;
  const tooth = Number(match[1]);
  const surface = match[2].toLowerCase() as 'facial' | 'lingual';
  const mm = Number(match[3]);
  if (tooth < MIN_JUMP_TOOTH || tooth > MAX_JUMP_TOOTH) {
    return issue('bad_tooth', `"${match[1]}" is not a tooth (1-32).`, match[1]);
  }
  if (Math.abs(mm) > MAX_RECESSION_MM) {
    return issue('recession_out_of_range', `Recession ${mm} mm is outside -${MAX_RECESSION_MM} to ${MAX_RECESSION_MM}.`, match[3]);
  }
  const signed = mm > 0 ? `+${mm}` : String(mm);
  const label = surface === 'facial' ? 'Facial' : 'Lingual';
  return {
    tooth,
    surface,
    max_recession_mm: mm,
    preview: `Perio #${tooth}: ${label} max rec ${signed} mm (surface-level observation)`,
  };
}

function parsePerio(toks: Tok[], ctx: QuickLineContext): ParseResult {
  const errors: ParseIssue[] = [];
  let i = 0;
  const teeth: number[] = [];
  while (i < toks.length && TOOTH_TOKEN.test(toks[i].lower)) {
    const range = teethOfToken(toks[i].lower);
    if (range === null) errors.push(issue('bad_tooth', `"${toks[i].text}" is not a tooth (1-32).`, toks[i].text));
    else teeth.push(...range);
    i++;
  }
  const sites = new Set<PerioSite>();
  const bandSites = new Set<PerioSite>();
  const namedSites = new Set<PerioSite>();
  const depths: number[] = [];
  let under = false;
  const recessions: number[] = [];
  let bleeding: boolean | null = null;
  let suppuration = false;
  let recessionWords = 0;
  const mobilities: number[] = [];
  const furcations: number[] = [];
  const mgjs: number[] = [];
  let mgjWords = 0;
  let mucogingivalDefect = false;
  let plaque = false;
  let calculus = false;
  let mobilityWords = 0;
  let furcationWords = 0;
  for (; i < toks.length; i++) {
    const t = toks[i];
    if (t.lower in PERIO_SITE_TOKENS) {
      const expansion = PERIO_SITE_TOKENS[t.lower];
      const bucket = expansion.length > 1 ? bandSites : namedSites;
      expansion.forEach((s) => {
        sites.add(s);
        bucket.add(s);
      });
    } else if (BLEEDING_WORDS.includes(t.lower)) bleeding = true;
    else if (SUPPURATION_WORDS.includes(t.lower)) suppuration = true;
    else if (UNDER_WORDS.includes(t.lower)) under = true;
    else if (MGD_WORDS.includes(t.lower)) mucogingivalDefect = true;
    else if (PLAQUE_WORDS.includes(t.lower)) plaque = true;
    else if (CALCULUS_WORDS.includes(t.lower)) calculus = true;
    else if (MGJ_WORDS.includes(t.lower)) {
      mgjWords++;
      const value = toks[i + 1];
      if (value === undefined || !PERIO_NUMBER.test(value.lower)) {
        errors.push(issue('mgj_required', 'Give MGJ in mm after mgj, for example mgj 2.', t.text));
      } else mgjs.push(Number(value.lower));
      i++;
    } else if (RECESSION_WORDS.includes(t.lower)) {
      recessionWords++;
      const value = toks[i + 1];
      if (value === undefined || !RECESSION_VALUE.test(value.lower)) {
        errors.push(issue('recession_required', 'Give the recession in mm after rec, for example rec 2 or rec -1.', t.text));
      } else recessions.push(Number(value.lower));
      i++;
    } else if (MOBILITY_WORDS.includes(t.lower)) {
      mobilityWords++;
      gradeAfter(toks, i, t.text, 'mobility', 'mobility', mobilities, errors);
      i++;
    } else if (FURCATION_WORDS.includes(t.lower)) {
      furcationWords++;
      gradeAfter(toks, i, t.text, 'furcation', 'furcation', furcations, errors);
      i++;
    } else if (PERIO_NUMBER.test(t.lower)) depths.push(Number(t.lower));
    else errors.push(...unknownErrors([t]));
  }
  let chosen = uniq(teeth).sort((a, b) => a - b);
  if (chosen.length === 0) chosen = [...ctx.selection].sort((a, b) => a - b);
  if (chosen.length === 0) errors.push(issue('tooth_required', 'Select a tooth or type its number.'));
  const mobilityOnly =
    mobilityWords > 0 &&
    depths.length === 0 &&
    !under &&
    bleeding === null &&
    !suppuration &&
    recessionWords === 0 &&
    furcationWords === 0 &&
    mgjWords === 0 &&
    !mucogingivalDefect &&
    !plaque &&
    !calculus;
  if (sites.size === 0 && !mobilityOnly) errors.push(issue('no_sites', 'Name a site: b (DB, B, MB), l (DL, L, ML), db, mb, bm, dl, ml or lm.'));
  if (under && depths.length > 0) errors.push(issue('under_with_depth', 'Give a depth or under, not both.'));
  if (depths.length > 1) errors.push(issue('several_depths', 'Give one depth in mm.'));
  const depth = depths.length === 1 ? depths[0] : null;
  if (depth !== null && (depth < MIN_DEPTH_MM || depth > MAX_DEPTH_MM)) {
    errors.push(issue('depth_out_of_range', `Depth ${depth} mm is outside ${MIN_DEPTH_MM} to ${MAX_DEPTH_MM}.`));
  }
  if (recessions.length > 1) errors.push(issue('several_recessions', 'Give one recession in mm.'));
  const recession = recessions.length === 1 ? recessions[0] : null;
  if (recession !== null && Math.abs(recession) > MAX_RECESSION_MM) {
    errors.push(issue('recession_out_of_range', `Recession ${recession} mm is outside -${MAX_RECESSION_MM} to ${MAX_RECESSION_MM}.`));
  }
  if (mgjs.length > 1) errors.push(issue('several_mgjs', 'Give one MGJ in mm.'));
  const mgj = mgjs.length === 1 ? mgjs[0] : null;
  if (mgj !== null && (mgj < 0 || mgj > MAX_MGJ_MM)) {
    errors.push(issue('mgj_out_of_range', `MGJ ${mgj} mm is outside 0 to ${MAX_MGJ_MM}.`));
  }
  if (mobilities.length > 1) errors.push(issue('several_mobilities', 'Give one mobility, 0 to 3.'));
  if (furcations.length > 1) errors.push(issue('several_furcations', 'Give one furcation, 0 to 3.'));
  const mobility = mobilities.length === 1 ? mobilities[0] : null;
  const nothingNamed =
    depths.length === 0 &&
    !under &&
    bleeding === null &&
    !suppuration &&
    recessionWords === 0 &&
    mobilityWords === 0 &&
    furcationWords === 0 &&
    mgjWords === 0 &&
    !mucogingivalDefect &&
    !plaque &&
    !calculus;
  if (nothingNamed && sites.size > 0) {
    errors.push(issue('nothing_to_set', 'Give a depth in mm, under, bop, sup, rec N, furc N, mob N, mgj N or mgd.'));
  }
  let furcation: number | null = null;
  let furcationSite: PerioSite | null = null;
  if (furcations.length === 1 && sites.size > 0 && chosen.length > 0 && errors.length === 0) {
    const resolved = furcationSiteIssue(chosen, sites);
    if ('site' in resolved) {
      furcation = furcations[0];
      furcationSite = resolved.site;
    } else errors.push(resolved);
  }
  if (errors.length) return fail(errors);

  const orderedSites = PERIO_ORDER.filter((s) => sites.has(s));
  const bandOnly = PERIO_ORDER.filter((s) => bandSites.has(s) && !namedSites.has(s));
  const named = PERIO_ORDER.filter((s) => namedSites.has(s));
  const bandPart = depth !== null || under || bleeding !== null || suppuration || recession !== null;
  const mgPart = mgj !== null || mucogingivalDefect || plaque || calculus;
  const sitePart = bandPart || mgPart;
  const rides = furcationSite !== null && named.length === 1 && named[0] === furcationSite;
  const entries: PerioEntry[] = [];
  let runStart = 0;
  for (let k = 1; k <= chosen.length; k++) {
    if (k === chosen.length || chosen[k] !== chosen[k - 1] + 1) {
      const teeth = { first: chosen[runStart], last: chosen[k - 1] };
      if (bandOnly.length > 0 && bandPart) entries.push(perioEntry(teeth, bandOnly, depth, under, bleeding, suppuration, recession, true, null));
      if (bandOnly.length > 0 && mgPart) entries.push(perioEntry(teeth, bandOnly, null, false, null, false, null, false, null, mgj, mucogingivalDefect, plaque, calculus));
      if (named.length > 0 && (sitePart || rides)) {
        entries.push(perioEntry(teeth, named, depth, under, bleeding, suppuration, recession, false, rides ? furcation : null, mgj, mucogingivalDefect, plaque, calculus));
      }
      if (furcationSite !== null && !rides) {
        entries.push(perioEntry(teeth, [furcationSite], null, false, null, false, null, false, furcation));
      }
      if (mobility !== null) entries.push({ teeth, sites: [], depth_mm: null, bleeding: null, mobility });
      runStart = k;
    }
  }
  const siteLabel = sitePart ? orderedSites.join('/') : (furcationSite ?? '');
  const what = perioWhat(perioEntry({ first: chosen[0], last: chosen[0] }, [], depth, under, bleeding, suppuration, recession, false, furcation, mgj, mucogingivalDefect));
  const preview =
    `Perio ${teethLabel(chosen)}${siteLabel === '' ? '' : ` ${siteLabel}`}` +
    `${what === '' ? '' : `: ${what}`}` +
    `${mobility === null ? '' : `${what === '' ? ': ' : '; '}mobility ${mobility}`}`;
  const command: CoreCommand = {
    command: 'record_perio_readings',
    input: { chart_id: ctx.chartId, exam_on: ctx.today, entries },
  };
  return { ok: true, state: 'perio', preview, commands: [command], warnings: [], confirm: false };
}

function parseDelete(all: Tok[], input: string, ctx: QuickLineContext): ParseResult {
  all[0].used = true;
  const cut = all.findIndex((t, k) => k > 0 && REASON_WORDS.includes(t.lower));
  const head = cut >= 0 ? all.slice(0, cut) : all;
  const reason = cut >= 0 && all[cut + 1] ? input.slice(all[cut + 1].index).trim() : '';
  const s = scan(head, false);
  const errors = [...s.errors];
  if (!s.states.every((st) => st === 'missing')) {
    errors.push(issue('state_not_allowed', 'A delete line names the entry; state words other than missing do not apply.'));
  }
  const r = classifyRest(s.rest, ctx, false);
  errors.push(...unknownErrors(r.unknown));
  if (errors.length) return fail(errors);

  const kinds: string[] | null = r.concepts.length
    ? uniq(r.concepts.flatMap((c) => conceptKinds(c.concept)))
    : s.states.includes('missing')
      ? ['missing']
      : null;
  const material = s.materials[0] ?? null;
  const descriptive = s.typedTeeth.length > 0 || r.slots.size > 0 || material !== null || kinds !== null;

  let entry: EntryRef | null = null;
  if (!descriptive) {
    entry = ctx.selectedEntry ?? null;
    if (!entry) return fail([issue('no_entry_selected', 'Select the entry to delete, or describe it, for example delete 14 mo amalgam.')]);
  } else {
    const pool = [...(ctx.entries ?? [])];
    if (ctx.selectedEntry && !pool.some((e) => e.commandId === ctx.selectedEntry?.commandId)) pool.push(ctx.selectedEntry);
    const matches = pool.filter((e) => {
      if (s.typedTeeth.length && !s.typedTeeth.some((t) => String(t) === e.tooth)) return false;
      if (r.slots.size) {
        const have = slotsOfString(e.surfaces);
        if (have.size !== r.slots.size || ![...r.slots].every((x) => have.has(x))) return false;
      }
      if (material && e.material !== material) return false;
      if (kinds && !kinds.includes(e.kind)) return false;
      return true;
    });
    if (matches.length === 0) return fail([issue('no_matching_entry', 'No chart entry matches that description.')]);
    entry = matches.length === 1 ? matches[0] : (matches.find((e) => e.commandId === ctx.selectedEntry?.commandId) ?? null);
    if (!entry) return fail([issue('ambiguous_entry', `${matches.length} entries match. Select the one to delete.`)]);
  }

  if (entry.isLastByUser) {
    return {
      ok: true,
      state: 'delete',
      preview: `Undo your last entry: ${entry.label}`,
      commands: [{ command: 'undo', undone_command_id: entry.commandId, reason: reason || DEFAULT_UNDO_REASON }],
      warnings: [],
      confirm: false,
    };
  }
  if (!reason) {
    return fail([issue('reason_required', `${entry.label} is not your last entry, so it is marked entered in error. Add a reason: reason <why>.`)]);
  }
  return {
    ok: true,
    state: 'delete',
    preview: `Mark entered in error: ${entry.label} (reason: ${reason})`,
    commands: [{ command: 'enter_in_error', stream: entry.stream, reason }],
    warnings: [],
    confirm: false,
  };
}

function parseEntry(toks: Tok[], ctx: QuickLineContext): ParseResult {
  const s = scan(toks, true);
  const errors = [...s.errors];
  if (s.states.length > 1) errors.push(issue('conflicting_states', `The line says both ${s.states.join(' and ')}.`));
  const state: ChartState = s.states[0] ?? 'plan';
  const r = classifyRest(s.rest, ctx, state === 'plan' || state === 'done');
  errors.push(...unknownErrors(r.unknown));

  const distinct = uniq(r.concepts.map((c) => c.concept.id));
  if (distinct.length > 1) errors.push(issue('conflicting_types', `The line names more than one type: ${distinct.join(', ')}.`));
  if (s.materials.length > 1) errors.push(issue('conflicting_materials', `The line names more than one material: ${s.materials.join(', ')}.`));
  if (s.alloys.length > 1) errors.push(issue('conflicting_alloys', 'The line names more than one alloy grade.'));
  if (s.reasons.length > 1) errors.push(issue('conflicting_reasons', 'The line names more than one missing reason.'));
  if (r.numbered.length > 1 || (r.numbered.length && r.concepts.length)) errors.push(issue('conflicting_types', 'The line names more than one procedure.'));
  if (s.phases.length > 1) errors.push(issue('conflicting_phases', 'The line names more than one phase.'));
  if (s.phases.length > 0 && state !== 'plan') errors.push(issue('phase_needs_plan', 'A phase applies to a planned item only.'));
  if (errors.length) return fail(errors);

  const alloy = s.alloys[0] ?? null;
  let concept = r.concepts[0]?.concept ?? null;
  const explicitMaterial = s.materials[0] ?? null;

  if (state === 'missing') return finishMissing(s, r, ctx, concept, alloy, explicitMaterial);

  const bareMaterialNamesRestoration = !concept && r.numbered.length === 0 && (explicitMaterial === 'amalgam' || explicitMaterial === 'composite');
  if (bareMaterialNamesRestoration) {
    concept = conceptById(explicitMaterial === 'amalgam' ? 'amalgam' : 'resin');
  }

  const teeth = s.typedTeeth.length ? s.typedTeeth : s.region ? [] : [...ctx.selection].sort((a, b) => a - b);

  const implied = concept?.impliedMaterial ?? null;
  if (implied && explicitMaterial && implied !== explicitMaterial) {
    return fail([issue('material_conflict', `${concept?.name} is ${implied}; the line also says ${explicitMaterial}.`)]);
  }
  const material: Material | null = explicitMaterial ?? implied;
  if (alloy && !takesAlloy(material)) {
    return fail([issue('alloy_needs_metal', `An alloy grade applies only to gold or porcelain fused to metal${material ? `, not ${material.replace(/_/g, ' ')}` : ''}.`)]);
  }

  if (state === 'existing' || state === 'condition') {
    return finishFinding(state, s, r, ctx, concept, teeth, material, alloy);
  }
  return finishProcedure(state, s, r, ctx, concept, teeth, explicitMaterial, material, alloy, s.phases[0] ?? null);
}

function finishMissing(s: Scan, r: Rest, ctx: QuickLineContext, concept: Concept | null, alloy: AlloyGrade | null, material: Material | null): ParseResult {
  const errors: ParseIssue[] = [];
  const teeth = s.typedTeeth.length ? s.typedTeeth : [...ctx.selection].sort((a, b) => a - b);
  if (teeth.length === 0) errors.push(issue('tooth_required', 'Select a tooth or type its number.'));
  if (concept || r.numbered.length) errors.push(issue('type_not_allowed', 'A missing tooth takes no procedure or finding type.'));
  if (r.slots.size) errors.push(issue('surfaces_not_allowed', 'Missing is a whole-tooth finding: surfaces are not allowed.'));
  if (material) errors.push(issue('material_not_allowed', 'Missing takes no material.'));
  if (alloy) errors.push(issue('alloy_needs_metal', 'An alloy grade applies only to gold or porcelain fused to metal.'));
  if (s.region) errors.push(issue('region_not_allowed', 'Missing is recorded per tooth.'));
  if (errors.length) return fail(errors);
  const reason = s.reasons[0] ?? null;
  const commands: CoreCommand[] = teeth.map((t) => ({
    command: 'record_finding',
    input: {
      chart_id: ctx.chartId,
      finding_type: 'missing',
      observed_on: entryOn(ctx),
      target: toothTarget(t, null),
      material: null,
      alloy: null,
      label: null,
      missing_reason: reason,
    },
  }));
  const preview = `Missing ${teethLabel(teeth)}${reason ? ` (${reason})` : ''}`;
  return { ok: true, state: 'missing', preview, commands, warnings: [], confirm: false };
}

function finishFinding(
  state: 'existing' | 'condition',
  s: Scan,
  r: Rest,
  ctx: QuickLineContext,
  concept: Concept | null,
  teeth: number[],
  material: Material | null,
  alloy: AlloyGrade | null,
): ParseResult {
  const errors: ParseIssue[] = [];
  const warnings: ParseWarning[] = [];
  if (!concept) {
    const options = CONCEPTS.filter((c) => (state === 'existing' ? c.existing : c.condition)).map((c) => c.keys[0] ?? c.words[0]);
    return fail([issue('type_required', `Choose a ${state} type: ${options.join(' ')}.`)]);
  }
  if (concept.id === 'extraction') {
    return fail([issue('extraction_is_a_plan', 'x plans an extraction. To record a tooth that is gone, use missing (or extracted).')]);
  }
  const bridge = concept.id === 'bridge';
  const findingType = state === 'existing' ? concept.existing : concept.condition;
  if (!bridge && !findingType) {
    return fail([issue('type_not_for_state', `${concept.name} is not ${state === 'existing' ? 'an existing' : 'a condition'} type.`)]);
  }
  if (bridge) {
    if (state !== 'existing') return fail([issue('type_not_for_state', 'A bridge is recorded as existing or planned.')]);
    if (material) errors.push(issue('material_not_allowed', 'Existing bridge retainers and pontics take no material.'));
    if (r.slots.size) errors.push(issue('surfaces_not_allowed', 'A bridge is whole-tooth: surfaces are not allowed.'));
    const span = bridgeSpan(teeth, s.toothTokens);
    if (!span.ok) errors.push(...span.errors);
    if (errors.length || !span.ok) return fail(errors);
    const units: { tooth: number; type: FindingType }[] = [
      { tooth: span.lo, type: 'existing_bridge_retainer' },
      ...span.pontics.map((tooth) => ({ tooth, type: 'existing_pontic' as FindingType })),
      { tooth: span.hi, type: 'existing_bridge_retainer' },
    ];
    const commands: CoreCommand[] = units.map((u) => ({
      command: 'record_finding',
      input: { chart_id: ctx.chartId, finding_type: u.type, observed_on: entryOn(ctx), target: toothTarget(u.tooth, null), material: null, alloy: null, label: null, missing_reason: null },
    }));
    return {
      ok: true,
      state,
      preview: `Existing bridge: retainers #${span.lo}, #${span.hi}, pontic ${teethLabel(span.pontics)}`,
      commands,
      warnings,
      confirm: false,
    };
  }

  const type = findingType as FindingType;
  const scope = findingScope(type);
  const takesMaterial = FINDING_TAKES_MATERIAL.includes(type);
  if (material && !takesMaterial) errors.push(issue('material_not_allowed', `${findingLabel(type)} takes no material.`));
  const label = r.label.trim();
  if ((type === 'existing_other' || type === 'condition_other') && label === '') {
    errors.push(issue('label_required', 'Other needs a label: say what it is after the word other.'));
  }

  let recordMaterial: Material | null = null;
  const recordAlloy: AlloyGrade | null = takesMaterial && takesAlloy(material) ? alloy : null;
  if (takesMaterial) {
    recordMaterial = material ?? 'unknown';
    if (!material) warnings.push({ code: 'material_unknown', message: `No material given: ${findingLabel(type)} recorded as unknown.` });
  }

  const targets: AnatomicalTargetInput[] = [];
  let surfaceText = '';
  let where: string;
  if (scope === 'arch') {
    if (s.typedTeeth.length) errors.push(issue('arch_target_required', `${findingLabel(type)} is recorded on an arch: say upper or lower, not a tooth.`));
    if (!s.region || s.region.kind !== 'arch') errors.push(issue('arch_target_required', `${findingLabel(type)} needs upper or lower.`));
    else targets.push(regionTarget(s.region));
    if (r.slots.size) errors.push(issue('surfaces_not_allowed', `${findingLabel(type)} takes no surfaces.`));
    where = s.region ? regionLabel(s.region) : '';
  } else {
    if (s.region) errors.push(issue('region_not_allowed', 'Region targets are for planned and done lines.'));
    if (teeth.length === 0) errors.push(issue('tooth_required', 'Select a tooth or type its number.'));
    if (scope === 'surfaces' && r.slots.size === 0) errors.push(issue('surfaces_required', `${findingLabel(type)} needs at least one surface.`));
    if (scope === 'whole_tooth' && r.slots.size) errors.push(issue('surfaces_not_allowed', `${findingLabel(type)} is a whole-tooth finding: surfaces are not allowed.`));
    for (const t of teeth) targets.push(toothTarget(t, surfaceString(r.slots, t)));
    if (r.slots.size && teeth.length) surfaceText = surfaceString(r.slots, teeth[0]) ?? '';
    where = teethLabel(teeth);
  }
  if (errors.length) return fail(errors, warnings);

  const commands: CoreCommand[] = targets.map((target) => ({
    command: 'record_finding',
    input: {
      chart_id: ctx.chartId,
      finding_type: type,
      observed_on: entryOn(ctx),
      target,
      material: recordMaterial,
      alloy: recordAlloy,
      label: label === '' ? null : label,
      missing_reason: null,
    },
  }));
  const words = [
    state === 'existing' ? 'Existing' : null,
    recordMaterial && recordMaterial !== 'unknown' ? materialPhrase(recordMaterial, recordAlloy) : null,
    findingLabel(type) + (label ? `: ${label}` : ''),
    surfaceText || null,
    where,
  ].filter(Boolean);
  const preview = (words.join(' ') as string).replace(/^./, (c) => c.toUpperCase());
  return { ok: true, state, preview, commands, warnings, confirm: false };
}

function materialPhrase(m: Material, alloy: AlloyGrade | null): string {
  const base = m === 'porcelain_fused_to_metal' ? 'PFM' : m.replace(/_/g, ' ');
  return alloy ? `${base} ${alloy.replace('_', ' ')}` : base;
}

export const BRIDGE_MESSAGES = {
  needsSpan: 'A bridge needs a span, for example 3-5.',
  oneArch: 'A bridge spans one arch.',
  needsPontic: 'A bridge needs at least one pontic between its retainers.',
  takesSpan: 'A bridge takes a span like 3-7.',
} as const;

function bridgeSpan(teeth: number[], toothTokens: string[]): { ok: true; lo: number; hi: number; pontics: number[] } | { ok: false; errors: ParseIssue[] } {
  if (teeth.length < 2) return { ok: false, errors: [issue('bridge_needs_span', BRIDGE_MESSAGES.needsSpan)] };
  const lo = teeth[0];
  const hi = teeth[teeth.length - 1];
  const fromSelection = toothTokens.length === 0;
  if (archOf(lo) !== archOf(hi)) return { ok: false, errors: [issue('bridge_one_arch', BRIDGE_MESSAGES.oneArch)] };
  if (hi - lo < 2) return { ok: false, errors: [issue('bridge_needs_pontic', BRIDGE_MESSAGES.needsPontic)] };
  const typedAsList = toothTokens.length > 0 && !(toothTokens.length === 1 && toothTokens[0].includes('-'));
  const selectedWithGap = fromSelection && teeth.length > 2 && teeth.some((tooth, i) => i > 0 && tooth !== teeth[i - 1] + 1);
  if (typedAsList || selectedWithGap) return { ok: false, errors: [issue('bridge_takes_span', BRIDGE_MESSAGES.takesSpan)] };
  const pontics: number[] = [];
  for (let t = lo + 1; t < hi; t++) pontics.push(t);
  return { ok: true, lo, hi, pontics };
}

function phaseText(phase: number | null): string {
  return phase === null ? '' : ` · phase ${phase}`;
}

function finishProcedure(
  state: 'plan' | 'done',
  s: Scan,
  r: Rest,
  ctx: QuickLineContext,
  conceptIn: Concept | null,
  teeth: number[],
  explicitMaterial: Material | null,
  material: Material | null,
  alloy: AlloyGrade | null,
  phase: number | null,
): ParseResult {
  let concept = conceptIn;
  const warnings: ParseWarning[] = [];
  const verb = state === 'plan' ? 'Plan' : 'Done';
  const numbered = r.numbered[0]?.info ?? null;

  const bareDoneLine = state === 'done' && !concept && !numbered && r.slots.size === 0 && !s.region;
  if (bareDoneLine && explicitMaterial === null && !alloy) {
    return completePlanned(teeth, ctx);
  }
  if (bareDoneLine) {
    const hasPlan = teeth.some((t) => (ctx.plannedItems ?? []).some((p) => p.target.tooth === String(t)));
    if (hasPlan) {
      return fail([issue('material_comes_from_plan_item', 'Completing a planned item takes its material and alloy from the plan. To record new work with a material, name the procedure, for example d 14 c pfm.')]);
    }
    return fail([issue('done_needs_procedure', 'A done line needs a procedure type: d 14 crown pfm.')]);
  }

  if (concept?.id === 'restoration') {
    if (material === 'amalgam') concept = conceptById('amalgam');
    else if (material === 'composite') concept = conceptById('resin');
    else return fail([issue('type_required', 'A restoration plan needs resin or amalgam (r or a).')]);
  }
  if (!concept && !numbered) {
    return fail([issue('type_required', 'Choose a procedure: r a c rc x s b i, or a word such as scaling or prophy.')]);
  }
  if (concept && concept.id !== 'bridge' && !concept.procedure) {
    return fail([issue('type_not_for_state', `${concept.name} is a finding. Use e (existing) or c (condition), or a procedure key.`)]);
  }

  const key = concept ? (concept.procedure as string) : 'number';
  const name = concept ? concept.name : (numbered as CodeInfo).label;

  const errors: ParseIssue[] = [];
  const planMaterial = !!concept?.planMaterial;
  if (explicitMaterial && !planMaterial && explicitMaterial !== concept?.impliedMaterial) {
    errors.push(issue('material_not_allowed', `${name} takes no material.`));
  } else if (alloy && !planMaterial) {
    errors.push(issue('alloy_needs_metal', `${name} takes no alloy grade.`));
  }
  if (errors.length) return fail(errors);
  const itemMaterial: Material | null = planMaterial ? explicitMaterial : null;
  const itemAlloy: AlloyGrade | null = planMaterial ? alloy : null;
  const surfaceCount = r.slots.size;
  const matPhrase = itemMaterial ? materialPhrase(itemMaterial, itemAlloy) : null;

  if (concept?.id === 'bridge') {
    if (state === 'done') return fail([issue('bridge_not_done', 'A bridge is planned or existing. To complete one, complete each planned unit.')]);
    if (r.slots.size) return fail([issue('surfaces_not_allowed', 'A bridge is whole-tooth: surfaces are not allowed.')]);
    const span = bridgeSpan(teeth, s.toothTokens);
    if (!span.ok) return fail(span.errors);
    const parts: { tooth: number; key: ProcedureKey }[] = [
      { tooth: span.lo, key: 'bridge_retainer' },
      ...span.pontics.map((tooth) => ({ tooth, key: 'bridge_pontic' as ProcedureKey })),
      { tooth: span.hi, key: 'bridge_retainer' },
    ];
    const items: PlannedItem[] = [];
    for (const p of parts) {
      const info = ctx.codes.forKey(p.key, { surfaceCount: 0, toothClass: toothClass(p.tooth), material: itemMaterial });
      if (!info) return fail([issue('no_code', `No code is mapped for ${p.key.replace('_', ' ')} on #${p.tooth}.`)]);
      const target = toothTarget(p.tooth, null);
      warnings.push(...anatomyWarnings(info, target, `#${p.tooth}`));
      items.push({ procedure_code_id: info.id, phase: phase ?? DEFAULT_PHASE, target, material: itemMaterial, alloy: itemAlloy });
    }
    const preview = `Plan ${[matPhrase, 'bridge'].filter(Boolean).join(' ')}: retainers #${span.lo}, #${span.hi}, pontic ${teethLabel(span.pontics)}${phaseText(phase)}`;
    return { ok: true, state, preview, commands: [{ command: 'plan_items', items }], warnings, confirm: false };
  }

  interface Unit {
    info: CodeInfo;
    target: AnatomicalTargetInput | null;
    where: string;
    surfaces: string | null;
  }
  const units: Unit[] = [];
  const lookup = (tooth: number | null): CodeInfo | null =>
    numbered ?? ctx.codes.forKey(key as ProcedureKey, { surfaceCount, toothClass: tooth === null ? null : toothClass(tooth), material: itemMaterial });
  const noCode = (tooth: number | null) =>
    fail([issue('no_code', `No code is mapped for ${name}${tooth === null ? '' : ` on #${tooth}`}${surfaceCount ? ` with ${surfaceCount} surface${surfaceCount === 1 ? '' : 's'}` : ''}.`)]);

  if (s.region) {
    const info = lookup(null);
    if (!info) return noCode(null);
    if (s.typedTeeth.length) warnings.push({ code: 'teeth_ignored', message: `Teeth ignored: an explicit ${s.region.kind} ${regionLabel(s.region)} was given.` });
    units.push({ info, target: regionTarget(s.region), where: regionLabel(s.region), surfaces: null });
  } else if (teeth.length === 0) {
    const info = lookup(null);
    if (!info) return noCode(null);
    if (info.treatmentArea === 'none' || info.treatmentArea === 'mouth') {
      units.push({ info, target: regionTarget({ kind: 'whole_mouth', region: null }), where: 'whole mouth', surfaces: null });
    } else if (info.treatmentArea === null) {
      units.push({ info, target: state === 'done' ? emptyTarget() : null, where: '', surfaces: null });
    } else {
      const needs = ['arch', 'quadrant', 'sextant'].includes(info.treatmentArea) ? `give a ${info.treatmentArea} or select a tooth in it` : 'select the teeth';
      return fail([issue('tooth_required', `${info.label} is a ${info.treatmentArea.replace('_', ' ')} code: ${needs}.`)]);
    }
  } else {
    const seen = new Set<string>();
    for (const t of teeth) {
      const info = lookup(t);
      if (!info) return noCode(t);
      const area = info.treatmentArea;
      let target: AnatomicalTargetInput;
      let where: string;
      let surfaces: string | null = null;
      if (area === 'arch' || area === 'quadrant' || area === 'sextant') {
        const region: Region = { kind: area, region: area === 'arch' ? archOf(t) : area === 'quadrant' ? quadrantOf(t) : sextantOf(t) };
        target = regionTarget(region);
        where = regionLabel(region);
      } else if (area === 'none' || area === 'mouth') {
        target = regionTarget({ kind: 'whole_mouth', region: null });
        where = 'whole mouth';
        if (!seen.has('teeth_ignored')) warnings.push({ code: 'teeth_ignored', message: `${info.label} covers the whole mouth; the teeth were ignored.` });
        seen.add('teeth_ignored');
      } else {
        surfaces = surfaceString(r.slots, t);
        target = toothTarget(t, surfaces);
        where = `#${t}`;
      }
      const dedupe = `${info.id}|${JSON.stringify(target)}`;
      if (seen.has(dedupe)) continue;
      seen.add(dedupe);
      units.push({ info, target, where, surfaces });
    }
  }

  units.forEach((u, idx) => warnings.push(...anatomyWarnings(u.info, u.target, u.where || `item ${idx + 1}`)));

  const toothNumbers = units.flatMap((u) => (u.target && u.target.tooth !== null ? [Number(u.target.tooth)] : []));
  const whereText = toothNumbers.length ? teethLabel(toothNumbers) : uniq(units.map((u) => u.where)).filter(Boolean).join(', ');
  const surfaceLabel = units.find((u) => u.surfaces)?.surfaces ?? null;
  const preview = `${[verb, matPhrase, name, surfaceLabel, whereText].filter(Boolean).join(' ')}${phaseText(phase)}`;

  if (state === 'plan') {
    const items: PlannedItem[] = units.map((u) => ({ procedure_code_id: u.info.id, phase: phase ?? DEFAULT_PHASE, target: u.target, material: itemMaterial, alloy: itemAlloy }));
    return { ok: true, state, preview, commands: [{ command: 'plan_items', items }], warnings, confirm: false };
  }
  const commands: CoreCommand[] = units.map((u) => ({
    command: 'record_completed_procedure',
    input: {
      chart_id: ctx.chartId,
      procedure_code_id: u.info.id,
      service_date: entryOn(ctx),
      provider_id: ctx.providerId,
      office_id: ctx.officeId,
      target: u.target ?? emptyTarget(),
      plan_item_id: null,
      material: itemMaterial,
      alloy: itemAlloy,
      ...visitLink(ctx),
    },
  }));
  return { ok: true, state, preview, commands, warnings, confirm: false };
}

function completePlanned(teeth: number[], ctx: QuickLineContext): ParseResult {
  if (teeth.length === 0) return fail([issue('tooth_required', 'Which tooth? Type its number, or add a procedure to record work done today.')]);
  const errors: ParseIssue[] = [];
  const found: PlannedItemRef[] = [];
  for (const t of teeth) {
    const matches = (ctx.plannedItems ?? []).filter((p) => p.target.tooth === String(t));
    if (matches.length === 0) errors.push(issue('no_planned_item', `No planned item on #${t}. Add a procedure to record work done today, for example d ${t} r.`));
    else if (matches.length > 1) errors.push(issue('several_planned_items', `Several planned items on #${t}. Add a procedure key to pick one.`));
    else found.push(matches[0]);
  }
  if (errors.length) return fail(errors);
  const commands: CoreCommand[] = found.map((p) => ({
    command: 'complete_procedure',
    input: {
      chart_id: ctx.chartId,
      procedure_code_id: p.procedureCodeId,
      service_date: entryOn(ctx),
      provider_id: ctx.providerId,
      office_id: ctx.officeId,
      target: p.target,
      plan_item_id: p.planItemId,
      material: null,
      alloy: null,
      ...visitLink(ctx),
    },
  }));
  return {
    ok: true,
    state: 'done',
    preview: `Complete planned ${found.map((p) => `${p.label} ${teethLabel([Number(p.target.tooth)])}`).join('; ')}`,
    commands,
    warnings: [],
    confirm: true,
  };
}

export const QUICK_LINE_VOCABULARY: readonly string[] = Object.freeze([...new Set([
  ...CONCEPTS.flatMap((concept) => [...concept.keys, ...concept.words]),
  ...Object.keys(MATERIAL_WORDS),
  ...Object.keys(ALLOY_WORDS),
  ...Object.keys(STATE_LETTERS),
  ...Object.keys(STATE_WORDS),
  ...Object.keys(MISSING_REASONS),
  ...Object.keys(REGION_TOKENS),
  ...Object.keys(PERIO_SITE_TOKENS),
  ...DELETE_WORDS,
  ...REASON_WORDS,
  ...BLEEDING_WORDS,
  ...SUPPURATION_WORDS,
  ...UNDER_WORDS,
  ...RECESSION_WORDS,
  ...MOBILITY_WORDS,
  ...FURCATION_WORDS,
])].sort());

export function completeWord(text: string, caret: number): { text: string; caret: number } | null {
  let start = caret;
  let end = caret;
  while (start > 0 && !/\s/.test(text[start - 1])) start--;
  while (end < text.length && !/\s/.test(text[end])) end++;
  const prefix = text.slice(start, caret).toLowerCase();
  if (prefix === '') return null;
  const matches = QUICK_LINE_VOCABULARY.filter((word) => word.startsWith(prefix));
  if (matches.length !== 1) return null;
  const word = matches[0];
  if (text.slice(start, end) === word) return null;
  return { text: text.slice(0, start) + word + text.slice(end), caret: start + word.length };
}
