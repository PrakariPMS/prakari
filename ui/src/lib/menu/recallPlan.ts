import type { RecallKindPayload, RecallPlanPayload } from '../api/types.ts';
import { recallIntervalWords, recallKindLabel } from '../recall.ts';
import { MenuCancel, type SelectOpts } from './controller.ts';
import type { SelectOption } from './model.ts';
import { NoteRefused } from './notes.ts';
import type { TypedKind } from './parsers.ts';

export class RecallPlanRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'RecallPlanRefused';
  }
}

export type RecallPlanBody = {
  interval_months: number | null;
  kind: RecallKindPayload;
  restart: boolean;
};

export type RecallPlanFlow = {
  menu: {
    select(options: readonly SelectOption[], opts?: SelectOpts): Promise<string | readonly string[]>;
    typed(prompt: string, spec: TypedKind & { optional?: never; confirms?: true }): Promise<string>;
    wait<T>(read: Promise<T>): Promise<T>;
  };
  patientName: string;
  read(): Promise<RecallPlanPayload>;
  save(body: RecallPlanBody): Promise<void>;
};

export const PROMPT_RECALL_KIND = 'Recall kind';
export const PROMPT_RECALL_INTERVAL = 'Recall interval';
export const PROMPT_RECALL_MONTHS = 'Recall interval (months)';
export const PROMPT_RECALL_START = 'Recall start date';
export const PROMPT_SET_RECALL_PLAN = 'Set recall plan';
export const RECALL_INTERVAL_REFUSAL = 'Enter the recall interval as 1 to 60 months.';

const MIN_MONTHS = 1;
const MAX_MONTHS = 60;
const PRESET_MONTHS = new Set([3, 4, 6, 9, 12]);
const DEFAULT_INTERVAL = 'default';
const OTHER_INTERVAL = 'other';
const KEEP_START = 'keep';
const RESTART_TODAY = 'restart';
const CONFIRM = 'confirm';
const SEPARATOR = ' \u00B7 ';

const KIND_OPTIONS: readonly SelectOption[] = [
  { id: 'prophy', label: 'Prophy', key: 'p', glyph: 'calendar' },
  { id: 'perio_maintenance', label: 'Periodontal maintenance', key: 'm', glyph: 'calendar' },
];

const INTERVAL_OPTIONS: readonly SelectOption[] = [
  { id: '3', label: '3 months', key: '3', glyph: 'clock' },
  { id: '4', label: '4 months', key: '4', glyph: 'clock' },
  { id: '6', label: '6 months', key: '6', glyph: 'clock' },
  { id: '9', label: '9 months', key: '9', glyph: 'clock' },
  { id: '12', label: '12 months', key: '1', glyph: 'clock' },
  { id: DEFAULT_INTERVAL, label: 'Practice default', key: 'd', glyph: 'calendar' },
  { id: OTHER_INTERVAL, label: 'Other months\u2026', key: 't', glyph: 'rows' },
];

const START_OPTIONS: readonly SelectOption[] = [
  { id: KEEP_START, label: 'Keep last visit date', key: 'k', glyph: 'calendar' },
  { id: RESTART_TODAY, label: 'Restart from today', key: 'r', glyph: 'sun' },
];

async function pick(flow: RecallPlanFlow, options: readonly SelectOption[], opts: SelectOpts): Promise<string> {
  const chosen = await flow.menu.select(options, opts);
  if (typeof chosen !== 'string') throw new MenuCancel();
  return chosen;
}

function initialIntervalId(months: number | null): string {
  if (months === null) return DEFAULT_INTERVAL;
  return PRESET_MONTHS.has(months) ? String(months) : OTHER_INTERVAL;
}

export function recallPlanSentence(patientName: string, body: RecallPlanBody): string {
  const restart = body.restart ? 'restarting from today' : 'keeping last visit date';
  const summary = [recallKindLabel(body.kind), recallIntervalWords(body.interval_months), restart].join(SEPARATOR);
  return `Set recall plan for ${patientName}: ${summary}?`;
}

async function askInterval(flow: RecallPlanFlow, current: number | null): Promise<number | null> {
  const chosen = await pick(flow, INTERVAL_OPTIONS, {
    prompt: PROMPT_RECALL_INTERVAL,
    initial: initialIntervalId(current),
  });
  if (chosen === DEFAULT_INTERVAL) return null;
  if (chosen !== OTHER_INTERVAL) return Number(chosen);
  const raw = await flow.menu.typed(PROMPT_RECALL_MONTHS, { kind: 'number' });
  const months = Number(raw);
  if (!Number.isInteger(months) || months < MIN_MONTHS || months > MAX_MONTHS) {
    throw new RecallPlanRefused(RECALL_INTERVAL_REFUSAL);
  }
  return months;
}

export async function runRecallPlan(flow: RecallPlanFlow): Promise<string> {
  const current = await flow.menu.wait(flow.read());
  const kind = (await pick(flow, KIND_OPTIONS, {
    prompt: PROMPT_RECALL_KIND,
    initial: current.kind,
  })) as RecallKindPayload;
  const interval_months = await askInterval(flow, current.interval_months);
  const startChoice = await pick(flow, START_OPTIONS, {
    prompt: PROMPT_RECALL_START,
    initial: KEEP_START,
    ...(current.from === null ? {} : { note: `Current restart date: ${current.from}` }),
  });
  const body: RecallPlanBody = {
    interval_months,
    kind,
    restart: startChoice === RESTART_TODAY,
  };
  const confirmed = await flow.menu.select(
    [{ id: CONFIRM, label: recallPlanSentence(flow.patientName, body), key: 'y', glyph: 'check' }],
    { prompt: PROMPT_SET_RECALL_PLAN, confirms: true },
  );
  if (typeof confirmed !== 'string') throw new MenuCancel();
  await flow.save(body);
  return `Updated recall plan for ${flow.patientName}.`;
}
